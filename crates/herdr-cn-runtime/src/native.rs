//! Bounded, read-only indexing of the CLI's own local metadata. No prompt,
//! transcript, provider or command line is returned to a mod or copied into a
//! team. A UUID from the UI is never itself proof of project membership.
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use uuid::Uuid;

pub(crate) fn reserved(db: &Connection, agent: &str) -> Result<HashSet<String>> {
    let mut q = db.prepare(
        "SELECT json_extract(target,'$.session'), json_extract(target,'$.source.mode'),
                json_extract(target,'$.source.id')
           FROM sessions WHERE json_extract(target,'$.member.agent')=?
             AND status NOT IN ('retired','failed','exited','offline','closed')",
    )?;
    let mut ids = HashSet::new();
    let mut rows = q.query([agent])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if !id.is_empty() {
            ids.insert(id.to_ascii_lowercase());
        }
        if row.get::<_, Option<String>>(1)?.as_deref() == Some("resume") {
            ids.insert(row.get(2)?);
        }
    }
    Ok(ids)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub updated: u64,
    pub busy: bool,
}

fn valid_id(value: &str) -> Option<String> {
    let id = Uuid::parse_str(value).ok()?;
    (!id.is_nil() && value.eq_ignore_ascii_case(&id.to_string())).then(|| id.to_string())
}

fn same_dir(candidate: &str, expected: &Path) -> bool {
    let path = Path::new(candidate);
    path.is_absolute() && path.canonicalize().is_ok_and(|v| v == expected)
}

fn files(dir: &Path, folders: bool) -> Vec<PathBuf> {
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return vec![];
    }
    let mut found = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|t| if folders { t.is_dir() } else { t.is_file() })
        })
        .take(8192)
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    found.sort_unstable_by(|a, b| b.cmp(a));
    found
}

// JSONL may contain arbitrary message content. Deserialize only the fields
// needed to match native identity. Stop after the first project-scoped record.
#[derive(Deserialize)]
struct Header {
    #[serde(rename = "sessionId")]
    session: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    payload: Option<Meta>,
    #[serde(rename = "isSidechain")]
    sidechain: Option<bool>,
}
#[derive(Deserialize)]
struct Meta {
    id: Option<String>,
    cwd: Option<String>,
    source: Option<String>,
}

fn read_metadata(path: &Path, project: &Path, claude: bool) -> Option<Session> {
    let stem = path.file_stem()?.to_str()?;
    let id = if claude {
        valid_id(stem)?
    } else {
        let stem = stem.strip_prefix("rollout-")?;
        valid_id(stem.get(stem.len().checked_sub(36)?..)?)?
    };
    let f = File::open(path).ok()?;
    let updated = f
        .metadata()
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    for line in BufReader::new(f.take(512 * 1024)).split(b'\n').take(48) {
        let Ok(data) = serde_json::from_slice::<Header>(&line.ok()?) else {
            continue;
        };
        if data.sidechain == Some(true) {
            return None;
        }
        let (actual, cwd) = if claude {
            let (Some(actual), Some(cwd)) = (data.session, data.cwd) else {
                continue;
            };
            (actual, cwd)
        } else {
            if data.kind.as_deref() != Some("session_meta") {
                continue;
            }
            let meta = data.payload?;
            if meta.source.as_deref().is_some_and(|s| s != "cli") {
                return None;
            }
            (meta.id?, meta.cwd?)
        };
        return (actual.eq_ignore_ascii_case(&id) && same_dir(&cwd, project)).then_some(Session {
            id,
            updated,
            busy: false,
        });
    }
    None
}

fn codex_index(db: &Path, project: &Path) -> Result<Vec<Session>> {
    let db = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.pragma_update(None, "trusted_schema", false)?;
    let mut stmt=db.prepare("SELECT id,cwd,updated_at FROM threads WHERE archived=0 AND source='cli' ORDER BY updated_at DESC LIMIT 8192")?;
    let mut rows = stmt.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let Some(id) = valid_id(&row.get::<_, String>(0)?) else {
            continue;
        };
        if same_dir(&row.get::<_, String>(1)?, project) {
            result.push(Session {
                id,
                updated: row.get::<_, i64>(2)?.max(0) as u64,
                busy: false,
            });
        }
    }
    Ok(result)
}

fn claude_busy(home: &Path) -> HashSet<String> {
    files(&home.join("sessions"), false)
        .into_iter()
        .filter_map(|path| {
            if path.extension()? != "json" || path.file_stem()?.to_str()?.parse::<u32>().is_err() {
                return None;
            }
            let rec: Header = serde_json::from_reader(File::open(path).ok()?.take(65536)).ok()?;
            valid_id(&rec.session?)
        })
        .collect()
}

// Codex 0.179 holds an exclusive native writer lock for the active UUID,
// including when it runs in a terminal outside Herdr. Never create or remove
// its lock files. A stale unheld file alone does not mean a live writer.
fn codex_busy(home: &Path, id: &str) -> bool {
    let path = home.join("thread-writer-locks").join(format!("{id}.lock"));
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Ok(meta) if meta.is_file() => File::open(path)
            .and_then(|f| f.try_lock_shared().map_err(std::io::Error::from))
            .is_err(),
        _ => true,
    }
}

/// A source is only usable in the same CLI home and canonical working directory.
pub fn sessions(agent: &str, home: &Path, cwd: &Path) -> Result<Vec<Session>> {
    ensure!(
        home.is_absolute() && cwd.is_absolute() && cwd.is_dir(),
        "Invalid session directory"
    );
    let project = cwd.canonicalize()?;
    let mut indexed: HashMap<String, Session> = HashMap::new();
    let claude = agent == "claude";
    let paths = if claude {
        let slug = cwd
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        files(&home.join("projects").join(slug), false)
    } else {
        ensure!(agent == "codex", "Unknown agent");
        // Paginated Codex builds may no longer have a JSONL for each thread.
        // Prefer the official local index when its schema is recognized.
        let state = files(home, false)
            .into_iter()
            .filter_map(|p| {
                if p.extension()? != "sqlite" {
                    return None;
                }
                let version = p
                    .file_stem()?
                    .to_str()?
                    .strip_prefix("state_")?
                    .parse::<u32>()
                    .ok()?;
                Some((version, p))
            })
            .max_by_key(|(v, _)| *v);
        if let Some((_, db)) = state
            && let Ok(mut found) = codex_index(&db, &project)
        {
            for item in &mut found {
                item.busy = codex_busy(home, &item.id);
            }
            return Ok(found);
        }
        let mut dirs = vec![home.join("sessions")];
        for _ in 0..3 {
            dirs = dirs
                .into_iter()
                .flat_map(|dir| files(&dir, true))
                .take(1024)
                .collect();
        }
        dirs.into_iter()
            .flat_map(|dir| files(&dir, false))
            .take(4096)
            .collect()
    };
    for path in paths {
        if path.extension().is_some_and(|v| v == "jsonl")
            && let Some(item) = read_metadata(&path, &project, claude)
        {
            indexed.insert(item.id.clone(), item);
        }
    }
    if claude {
        for id in claude_busy(home) {
            if let Some(item) = indexed.get_mut(&id) {
                item.busy = true;
            }
        }
    } else {
        for item in indexed.values_mut() {
            item.busy = codex_busy(home, &item.id);
        }
    }
    let mut list = indexed.into_values().collect::<Vec<_>>();
    list.sort_unstable_by_key(|s| std::cmp::Reverse(s.updated));
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    #[test]
    fn source_reservation_is_atomic_survives_reopen_and_only_counts_originals() {
        use crate::{
            scheduler,
            store::{Store, target},
        };
        let tmp = TempDir::new().unwrap();
        let mut s = Store::open(tmp.path()).unwrap();
        s.teams_only = true;
        let id = Uuid::new_v4().to_string();
        let source = json!({"mode":"resume","id":id});
        s.request(
            &json!({"op":"save_crew","crew":{"id":"dev","name":"Dev","members":[
                {"id":"a","agent":"codex","role":"Dev"},{"id":"b","agent":"codex","role":"Reviewer"}
            ]}}),
        )
        .unwrap();
        let template = s.request(&json!({"op":"templates"})).unwrap()["crews"][0].clone();
        let mut req = json!({"op":"team_create","operation_id":"native-choice","space":"s1","project":tmp.path(),
            "name":"Demo","template":template,"sources":{"a":source,"b":source}});
        assert!(s.request(&req).is_err());
        assert!(reserved(&s.db, "codex").unwrap().is_empty());
        req["sources"] = json!({"absent":source});
        assert!(s.request(&req).is_err());
        req["sources"] = json!({"a":{"mode":"resume","id":"--last"}});
        assert!(s.request(&req).is_err());
        req["sources"] = json!({"a":source,"b":{"mode":"fork","id":id}});
        let team = s.request(&req).unwrap();
        assert_eq!(team, s.request(&req).unwrap());
        let mut snapshot =
            json!({"op":"team_snapshot","space":"s1","project":tmp.path(),"id":team["id"]});
        let data = s.request(&snapshot).unwrap();
        assert_eq!(template, data["team"]["crew"]);
        let owner = data["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["member"] == "a")
            .unwrap()["owner"]
            .as_str()
            .unwrap();
        let t = target(&s.db, owner).unwrap();
        assert_eq!(serde_json::to_value(t.source).unwrap(), source);
        assert!(t.session.is_empty() && t.terminal.is_empty());
        assert_eq!(
            reserved(&s.db, "codex").unwrap(),
            HashSet::from([id.clone()])
        );
        drop(s);
        let mut s = Store::open(tmp.path()).unwrap();
        s.teams_only = true;
        scheduler::recover(&mut s).unwrap();
        snapshot["op"] = json!("team_add");
        snapshot["operation_id"] = json!("native-append");
        snapshot["member"] = json!({"id":"c","agent":"codex","role":"Dev"});
        snapshot["expected_crew"] = template;
        snapshot["sources"] = json!({"c":source});
        assert!(s.request(&snapshot).is_err());
        snapshot["sources"]["c"]["mode"] = json!("fork");
        s.request(&snapshot).unwrap();
        assert_eq!(
            s.request(&json!({"op":"templates"})).unwrap()["crews"][0],
            snapshot["expected_crew"]
        );
    }

    #[test]
    fn claude_metadata_checks_workspace_uuid_sidechains_and_live_registry() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("same project");
        fs::create_dir(&project).unwrap();
        let slug = project
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let folder = tmp.path().join("projects").join(slug);
        fs::create_dir_all(&folder).unwrap();
        let id = Uuid::new_v4().to_string();
        for (file, meta) in [
            (
                id.clone(),
                json!({"cwd":project,"sessionId":id,"message":{"content":"ignored"}}),
            ),
            (
                Uuid::new_v4().to_string(),
                json!({"cwd":project,"sessionId":id}),
            ),
        ] {
            fs::write(
                folder.join(format!("{file}.jsonl")),
                format!("{{}}\n{meta}"),
            )
            .unwrap();
        }
        for (cwd, side) in [(tmp.path(), false), (&project, true)] {
            let other = Uuid::new_v4();
            fs::write(
                folder.join(format!("{other}.jsonl")),
                json!({"cwd":cwd,"sessionId":other.to_string(),"isSidechain":side}).to_string(),
            )
            .unwrap();
        }
        fs::create_dir(tmp.path().join("sessions")).unwrap();
        fs::write(
            tmp.path().join("sessions/123.json"),
            json!({"sessionId":id}).to_string(),
        )
        .unwrap();
        let list = sessions("claude", tmp.path(), &project).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, id);
        assert!(list[0].busy);
    }

    #[test]
    fn codex_rollout_and_read_only_index_exclude_other_workspaces_and_desktop_sessions() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().join("project");
        fs::create_dir(&project).unwrap();
        let folder = tmp.path().join("sessions/2026/10/01");
        fs::create_dir_all(&folder).unwrap();
        let id = Uuid::new_v4().to_string();
        fs::write(
            folder.join(format!("rollout-2026-10-01-{id}.jsonl")),
            json!({"type":"session_meta","payload":{"id":id,"cwd":project,"source":"cli"}})
                .to_string(),
        )
        .unwrap();
        assert_eq!(sessions("codex", tmp.path(), &project).unwrap()[0].id, id);
        let locks = tmp.path().join("thread-writer-locks");
        fs::create_dir_all(&locks).unwrap();
        let file = File::create(locks.join(format!("{id}.lock"))).unwrap();
        file.try_lock().unwrap();
        assert!(sessions("codex", tmp.path(), &project).unwrap()[0].busy);
        drop(file);
        assert!(!sessions("codex", tmp.path(), &project).unwrap()[0].busy);
        let db = Connection::open(tmp.path().join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT, cwd TEXT, updated_at INTEGER, archived INTEGER, source TEXT);").unwrap();
        for (cwd, archived, origin) in [
            (&project as &Path, 0, "cli"),
            (&project, 1, "cli"),
            (&project, 0, "vscode"),
            (tmp.path(), 0, "cli"),
        ] {
            db.execute(
                "INSERT INTO threads VALUES(?,?,123,?,?)",
                rusqlite::params![Uuid::new_v4().to_string(), cwd.to_str(), archived, origin],
            )
            .unwrap();
        }
        let list = sessions("codex", tmp.path(), &project).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].updated, 123);
        assert_ne!(list[0].id, id);
        assert_eq!(
            db.query_row("SELECT count(*) FROM threads", [], |r| r.get::<_, u32>(0))
                .unwrap(),
            4
        );
    }
}
