//! Bounded, read-only indexing of the CLI's own local metadata. No prompt,
//! transcript, provider or command line is returned to a mod or copied into a
//! team. A UUID from the UI is never itself proof of project membership.
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use uuid::Uuid;

pub(crate) fn reserved(db: &Connection, agent: &str) -> Result<HashSet<String>> {
    session_ids(db, agent, None)
}

// Historical membership is a ranking hint only. A fork does not claim
// its parent, and the reservation check remains global across workspaces.
pub(crate) fn session_ids(
    db: &Connection,
    agent: &str,
    space: Option<&str>,
) -> Result<HashSet<String>> {
    let mut ids = HashSet::new();
    visit_ids(db, agent, space, |id| {
        ids.insert(id.to_ascii_lowercase());
        false
    })?;
    Ok(ids)
}

// A launch transaction only needs to know whether one ID has an owner.
// Share the picker rules, without allocating every other ID for each role.
pub(crate) fn is_reserved(db: &Connection, agent: &str, id: &str) -> Result<bool> {
    visit_ids(db, agent, None, |candidate| {
        candidate.eq_ignore_ascii_case(id)
    })
}

fn visit_ids(
    db: &Connection,
    agent: &str,
    space: Option<&str>,
    mut matches: impl FnMut(&str) -> bool,
) -> Result<bool> {
    let sql = if space.is_some() {
        "SELECT json_extract(s.target,'$.session'), json_extract(s.target,'$.source.mode'),
                json_extract(s.target,'$.source.id')
           FROM sessions s JOIN missions m ON m.id=s.mission
          WHERE json_extract(s.target,'$.member.agent')=?1 AND json_extract(m.doc,'$.space')=?2"
    } else {
        "SELECT json_extract(target,'$.session'), json_extract(target,'$.source.mode'),
                json_extract(target,'$.source.id')
           FROM sessions WHERE status NOT IN ('retired','failed','exited','offline','closed')
             AND json_extract(target,'$.member.agent')=?"
    };
    let mut q = db.prepare_cached(sql)?;
    let mut rows = if let Some(space) = space {
        q.query([agent, space])?
    } else {
        q.query([agent])?
    };
    while let Some(row) = rows.next()? {
        let id = row.get_ref(0)?.as_str()?;
        if (!id.is_empty() && matches(id))
            || (row.get_ref(1)?.as_str_or_null()? == Some("resume")
                && matches(row.get_ref(2)?.as_str()?))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    /// Display metadata only. Never used for ownership, lookup or CLI arguments.
    pub name: String,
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

// JSONL may contain arbitrary message content. Deserialize only explicit
// identity and title fields, never a prompt, a message or a tool result.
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

fn display_name(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty() && s.len() <= 16 * 1024).then(|| {
        s.replace(
            |c: char| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            },
            " ",
        )
    })
}

// Keep only complete lines. A cut through a transcript or a tool's output
// must not turn a nested JSON object into a standalone title record.
fn jsonl_window(mut file: &File, start: u64, end: u64) -> std::io::Result<Vec<u8>> {
    let size = file.metadata()?.len();
    let offset = start.saturating_sub(1);
    file.seek(SeekFrom::Start(offset))?;
    let mut data = Vec::new();
    file.take(end - offset).read_to_end(&mut data)?;
    if start != 0 {
        let cut = data
            .iter()
            .position(|&b| b == b'\n')
            .map_or(data.len(), |i| i + 1);
        data.drain(..cut);
    }
    if end < size {
        let cut = data.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        data.truncate(cut);
    }
    Ok(data)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeTitle {
    #[serde(default, rename = "type")]
    kind: String,
    session_id: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
}

fn claude_name(file: &File, id: &str) -> Option<String> {
    // Claude appends renamed titles. Scan bounded head and tail windows,
    // preferring a custom title even when a later AI title exists.
    const WINDOW: u64 = 64 * 1024;
    let size = file.metadata().ok()?.len();
    let mut custom = None;
    let mut ai = None;
    let head = if size > WINDOW * 2 { WINDOW } else { size };
    for (start, end) in [(0, head), (size.saturating_sub(WINDOW).max(head), size)] {
        if start >= end {
            break;
        }
        let data = jsonl_window(file, start, end).ok()?;
        for line in data.split(|&b| b == b'\n') {
            if !std::str::from_utf8(line).is_ok_and(|s| s.contains("Title\"")) {
                continue;
            }
            let Ok(title) = serde_json::from_slice::<ClaudeTitle>(line) else {
                continue;
            };
            if title
                .session_id
                .as_ref()
                .is_some_and(|v| !v.eq_ignore_ascii_case(id))
            {
                continue;
            }
            match title.kind.as_str() {
                "custom-title" => custom = title.custom_title.as_deref().and_then(display_name),
                "ai-title" => ai = title.ai_title.as_deref().and_then(display_name),
                _ => {}
            }
        }
    }
    custom.or(ai)
}

#[derive(Deserialize)]
struct CodexTitle {
    id: String,
    thread_name: String,
}

fn codex_renames(home: &Path) -> HashMap<String, String> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let path = home.join("session_index.jsonl");
    let mut names = HashMap::new();
    if let Ok(meta) = path.symlink_metadata()
        && meta.is_file()
        && let Ok(f) = File::open(path)
        && let Ok(data) = jsonl_window(&f, meta.len().saturating_sub(LIMIT), meta.len())
    {
        for line in data.split(|&b| b == b'\n') {
            if let Ok(row) = serde_json::from_slice::<CodexTitle>(line)
                && let Some(id) = valid_id(&row.id)
                && let Some(name) = display_name(&row.thread_name)
            {
                // Append-only index. A rename never creates an eligible row.
                names.insert(id, name);
            }
        }
    }
    names
}

fn read_metadata(path: &Path, project: &Path, claude: bool, names: bool) -> Option<Session> {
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
    for line in BufReader::new((&f).take(512 * 1024)).split(b'\n').take(48) {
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
        if !actual.eq_ignore_ascii_case(&id) || !same_dir(&cwd, project) {
            return None;
        }
        return Some(Session {
            name: if claude && names {
                claude_name(&f, &id).unwrap_or_default()
            } else {
                String::new()
            },
            id,
            updated,
            busy: false,
        });
    }
    None
}

fn codex_index(
    db: &Path,
    project: &Path,
    renames: &HashMap<String, String>,
    only: Option<&str>,
) -> Result<Vec<Session>> {
    let names = only.is_none();
    let db = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.pragma_update(None, "trusted_schema", false)?;
    // Older stores only have title. Current ones can also store a distinct
    // explicit name and millisecond timestamps. Only interpolate fixed tokens.
    let schema = db.prepare("SELECT * FROM threads LIMIT 0")?;
    let columns = schema.column_names().collect::<Vec<_>>();
    let name = if names && columns.contains(&"name") {
        "name"
    } else {
        "NULL"
    };
    let title = if !names || !columns.contains(&"title") {
        "NULL"
    } else if columns.contains(&"first_user_message") {
        "NULLIF(title, first_user_message)"
    } else {
        "title"
    };
    let updated = match (
        columns.contains(&"updated_at_ms"),
        columns.contains(&"updated_at"),
    ) {
        (true, true) => "COALESCE(updated_at_ms, updated_at * 1000, 0)",
        (true, false) => "COALESCE(updated_at_ms, 0)",
        (_, true) => "COALESCE(updated_at * 1000, 0)",
        _ => "CAST(0 AS INTEGER)",
    };
    let archived = if columns.contains(&"archived") {
        "archived=0"
    } else {
        "archived_at IS NULL"
    };
    // A role probe already has the exact candidate UUID. Do not scan a whole
    // project or touch other threads' locks just to validate that one ID.
    let select = if names {
        "ORDER BY 3 DESC, id LIMIT 8192"
    } else {
        "AND id IN (?1, upper(?1))"
    };
    let mut stmt = db.prepare(&format!(
        "SELECT id,cwd,{updated},{name},{title} FROM threads WHERE {archived} AND source='cli' {select}"
    ))?;
    let mut rows = stmt.query(rusqlite::params_from_iter(only))?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let Some(id) = valid_id(&row.get::<_, String>(0)?) else {
            continue;
        };
        if same_dir(&row.get::<_, String>(1)?, project) {
            let timestamp = row.get::<_, i64>(2)?.max(0) as u64;
            let label = |i: usize| {
                row.get::<_, String>(i)
                    .ok()
                    .as_deref()
                    .and_then(display_name)
            };
            result.push(Session {
                name: label(3)
                    .or_else(|| renames.get(&id).cloned())
                    .or_else(|| label(4))
                    .unwrap_or_default(),
                id,
                updated: timestamp / 1000,
                busy: false,
            });
        }
    }
    Ok(result)
}

// Claude may leave sessions/<pid>.json after an abrupt exit. Only disregard
// it on positive evidence of exit. Permission errors and PID reuse must
// remain conservative. Never modify the registry or signal the process.
#[cfg(unix)]
fn process_exited(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only tests for a single positive PID.
    pid > 0
        && unsafe { libc::kill(pid, 0) } == -1
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(windows)]
fn process_exited(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    if pid == 0 {
        return false;
    }
    // SAFETY: request only wait access, poll without blocking, then close
    // our own handle. Terminated processes may still have an open handle.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_INVALID_PARAMETER;
        }
        let exited = WaitForSingleObject(handle, 0) == WAIT_OBJECT_0;
        CloseHandle(handle);
        exited
    }
}

#[derive(Deserialize)]
struct ClaudeRegistration {
    #[serde(rename = "sessionId")]
    session: String,
    #[serde(default)]
    pid: serde_json::Value,
    #[serde(rename = "startedAt", default)]
    started_at: serde_json::Value,
}

fn registration(path: &Path) -> Option<ClaudeRegistration> {
    serde_json::from_reader(File::open(path).ok()?.take(65536)).ok()
}

/// Resolve only a Core-observed Claude PID, never an arbitrary registration
/// in the same folder. Missing or contradictory evidence remains unknown.
pub fn claude_process_session(home: &Path, pid: u32, created_ms: Option<u64>) -> Option<String> {
    let dir = home.join("sessions");
    let path = dir.join(format!("{pid}.json"));
    if pid == 0
        || !dir.symlink_metadata().ok()?.is_dir()
        || !path.symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let rec = registration(&path)?;
    if rec.pid.as_u64() != Some(u64::from(pid))
        || process_exited(pid)
        || matches!((rec.started_at.as_u64(), created_ms), (Some(start), Some(created)) if start < created)
    {
        return None;
    }
    valid_id(&rec.session)
}

fn claude_busy(home: &Path) -> HashSet<String> {
    files(&home.join("sessions"), false)
        .into_iter()
        .filter_map(|path| {
            if path.extension()? != "json" {
                return None;
            }
            let pid = path.file_stem()?.to_str()?.parse::<u32>().ok()?;
            let rec = registration(&path)?;
            let id = valid_id(&rec.session)?;
            if (rec.pid.is_null() || rec.pid.as_u64() == Some(u64::from(pid)))
                && process_exited(pid)
            {
                return None;
            }
            Some(id)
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
    scan(agent, home, cwd, None)
}

/// Startup checks identity and availability only, without reading display titles.
pub fn check_session(agent: &str, home: &Path, cwd: &Path, id: &str) -> Result<Option<Session>> {
    Ok(scan(agent, home, cwd, Some(id))?
        .into_iter()
        .find(|s| s.id == id))
}

fn claude_project(home: &Path, cwd: &Path) -> PathBuf {
    // Windows canonicalize() uses verbatim paths. Claude derives its slug
    // from the ordinary drive or UNC spelling returned by the CLI.
    let cwd = cwd.to_string_lossy();
    let unc;
    let ordinary = if let Some(suffix) = cwd.strip_prefix(r"\\?\UNC\") {
        unc = format!(r"\\{suffix}");
        &unc
    } else {
        cwd.strip_prefix(r"\\?\").unwrap_or(&cwd)
    };
    let slug = ordinary
        .trim_end_matches(['\\', '/'])
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();
    home.join("projects").join(slug)
}

// process.cwd() resolves e.g. /tmp -> /private/tmp on macOS. Search that
// directory first and keep valid histories stored under the literal alias.
fn claude_projects(home: &Path, cwd: &Path, real: &Path) -> Vec<PathBuf> {
    let mut paths = vec![claude_project(home, real), claude_project(home, cwd)];
    paths.dedup();
    paths
}

/// After check_session, decide whether --name is safe. A blank picker label
/// alone isn't proof: the bounded picker can miss a rename in the middle.
/// Preserve existing names on incomplete reads, malformed or large histories.
pub fn claude_untitled(home: &Path, cwd: &Path, id: &str) -> bool {
    const LIMIT: u64 = 8 * 1024 * 1024;
    if !home.is_absolute() || !cwd.is_absolute() || valid_id(id).is_none() {
        return false;
    }
    let Ok(real) = cwd.canonicalize() else {
        return false;
    };
    let mut candidate = None;
    for dir in claude_projects(home, cwd, &real) {
        match dir.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(meta) if meta.is_dir() => {}
            _ => return false,
        }
        let path = dir.join(format!("{id}.jsonl"));
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(meta) if candidate.is_none() && meta.is_file() && meta.len() <= LIMIT => {
                candidate = Some(path);
            }
            // Two histories with this UUID may have different titles.
            _ => return false,
        }
    }
    let Some(path) = candidate else { return false };
    if !read_metadata(&path, &real, true, false).is_some_and(|row| row.id == id) {
        return false;
    }
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut reader = BufReader::new(file.take(LIMIT + 1));
    let mut line = Vec::new();
    let mut matched = false;
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Err(_) => return false,
            Ok(0) => return matched && reader.get_ref().limit() > 0,
            Ok(_) => {}
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(row) = serde_json::from_slice::<ClaudeTitle>(&line) else {
            return false;
        };
        if let Some(session) = &row.session_id {
            if !session.eq_ignore_ascii_case(id) {
                continue;
            }
            matched = true;
        }
        if [row.custom_title, row.ai_title]
            .into_iter()
            .flatten()
            .any(|s| !s.trim().is_empty())
        {
            return false;
        }
    }
}

fn scan(agent: &str, home: &Path, cwd: &Path, only: Option<&str>) -> Result<Vec<Session>> {
    let names = only.is_none();
    ensure!(
        home.is_absolute() && cwd.is_absolute() && cwd.is_dir(),
        "Invalid session directory"
    );
    let project = cwd.canonicalize()?;
    let mut indexed: HashMap<String, Session> = HashMap::new();
    let mut renames = HashMap::new();
    let claude = agent == "claude";
    let paths = if claude {
        claude_projects(home, cwd, &project)
            .into_iter()
            .flat_map(|dir| files(&dir, false))
            .collect::<Vec<_>>()
    } else {
        ensure!(agent == "codex", "Unknown agent");
        if names {
            renames = codex_renames(home);
        }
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
            && let Ok(mut found) = codex_index(&db, &project, &renames, only)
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
        // A permission change checks each Claude UUID before and after exit.
        // Avoid opening every transcript in the project on each pass. Keep
        // files()'s symlink filtering and read_metadata's identity checks.
        if let Some(id) = only
            && !path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| if claude { Some(s) } else { s.get(s.len().checked_sub(36)?..) })
                .is_some_and(|s| s.eq_ignore_ascii_case(id))
        {
            continue;
        }
        if path.extension().is_some_and(|v| v == "jsonl")
            && let Some(mut item) = read_metadata(&path, &project, claude, names)
        {
            if let Some(name) = renames.remove(&item.id) {
                item.name = name;
            }
            if claude {
                indexed.entry(item.id.clone()).or_insert(item);
            } else {
                indexed.insert(item.id.clone(), item);
            }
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
    list.sort_unstable_by(|a, b| b.updated.cmp(&a.updated).then(a.id.cmp(&b.id)));
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    #[test]
    fn workspace_history_includes_exited_roles_but_not_fork_parents_or_other_spaces() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("schema-v1.sql")).unwrap();
        for space in ["s1", "s2"] {
            db.execute(
                "INSERT INTO missions VALUES(?,0,'running',?)",
                [space, &json!({"space":space}).to_string()],
            )
            .unwrap();
            for (member, agent, mode, status) in [
                ("a", "claude", "resume", "exited"),
                ("b", "claude", "fork", "offline"),
                ("c", "codex", "resume", "new"),
            ] {
                let session = format!("{space}-{member}");
                let target = json!({"member":{"agent":agent},"session":session,
                    "source":{"mode":mode,"id":format!("parent-{session}")}});
                db.execute("INSERT INTO sessions(owner,mission,task,member,target,status) VALUES(?,?,'',?,?,?)",
                    [session.as_str(),space,member,&target.to_string(),status]).unwrap();
            }
        }
        assert_eq!(
            session_ids(&db, "claude", Some("s2")).unwrap(),
            HashSet::from(["s2-a".into(), "parent-s2-a".into(), "s2-b".into()])
        );
        assert!(reserved(&db, "claude").unwrap().is_empty());
        assert!(reserved(&db, "codex").unwrap().contains("parent-s1-c"));
        for agent in ["claude", "codex"] {
            let all = reserved(&db, agent).unwrap();
            for id in ["s1-a", "s2-b", "S2-C", "parent-s1-c", "parent-s2-b"] {
                assert_eq!(
                    is_reserved(&db, agent, id).unwrap(),
                    all.contains(&id.to_ascii_lowercase())
                );
            }
        }
    }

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
        assert_eq!(t.team_name, "Demo");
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
        let registry = tmp.path().join("sessions");
        fs::create_dir(&registry).unwrap();
        let live = registry.join(format!("{}.json", std::process::id()));
        fs::write(&live, json!({"sessionId":id}).to_string()).unwrap();
        let list = sessions("claude", tmp.path(), &project).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, id);
        assert!(list[0].busy);
        assert_eq!(
            check_session("claude", tmp.path(), &project, &id)
                .unwrap()
                .unwrap(),
            list[0]
        );
        for file in files(&folder, false) {
            let stem = file.file_stem().unwrap().to_str().unwrap();
            if stem != id {
                assert!(
                    check_session("claude", tmp.path(), &project, stem)
                        .unwrap()
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn claude_registry_after_exit_releases_both_picker_and_start_without_changing_files() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path();
        let project = home.join("project");
        fs::create_dir(&project).unwrap();
        let slug = project
            .to_string_lossy()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let folder = home.join("projects").join(slug);
        fs::create_dir_all(&folder).unwrap();
        let id = Uuid::new_v4().to_string();
        let transcript = folder.join(format!("{id}.jsonl"));
        let metadata = json!({"cwd":project,"sessionId":id}).to_string();
        fs::write(&transcript, &metadata).unwrap();
        let registry = home.join("sessions");
        fs::create_dir(&registry).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let stale = registry.join(format!("{}.json", child.id()));
        let record = json!({"sessionId":id,"pid":child.id()}).to_string();
        fs::write(&stale, &record).unwrap();
        assert!(child.wait().unwrap().success());
        drop(child);
        let check = |expected| {
            let listed = sessions("claude", home, &project).unwrap();
            let verified = check_session("claude", home, &project, &id)
                .unwrap()
                .unwrap();
            assert_eq!(listed[0].busy, expected);
            assert_eq!(verified.busy, expected);
        };
        check(false);
        let live = registry.join(format!("{}.json", std::process::id()));
        fs::write(&live, json!({"sessionId":id}).to_string()).unwrap();
        check(true);
        fs::remove_file(live).unwrap();
        check(false);
        assert_eq!(fs::read_to_string(&stale).unwrap(), record);
        assert_eq!(fs::read_to_string(transcript).unwrap(), metadata);
        // Legacy entries may omit the PID, but a contradictory one must
        // never let us ignore a possible live writer.
        fs::write(&stale, json!({"sessionId":id}).to_string()).unwrap();
        check(false);
        fs::write(
            &stale,
            json!({"sessionId":id,"pid":std::process::id()}).to_string(),
        )
        .unwrap();
        check(true);
        assert!(!process_exited(0));
    }

    #[test]
    fn claude_workspace_slug_strips_windows_verbatim_prefixes() {
        let home = Path::new("home");
        for (canonical, literal) in [
            (r"\\?\C:\Work Space\demo", r"C:\Work Space\demo"),
            (r"\\?\UNC\server\Share\demo", r"\\server\Share\demo"),
        ] {
            assert_eq!(
                claude_project(home, Path::new(canonical)),
                claude_project(home, Path::new(literal))
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn claude_workspace_symlink_prefers_real_directory_and_preserves_legacy_names() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let actual = home.join("实际 project");
        let alias = home.join("workspace link");
        fs::create_dir(&actual).unwrap();
        std::os::unix::fs::symlink(&actual, &alias).unwrap();
        let real_dir = claude_project(&home, &actual);
        let legacy_dir = claude_project(&home, &alias);
        fs::create_dir_all(&real_dir).unwrap();
        fs::create_dir_all(&legacy_dir).unwrap();
        let write = |dir: &Path, cwd: &Path, id: &str, name: &str| {
            let mut content = json!({"cwd":cwd,"sessionId":id,"type":"user"}).to_string();
            if !name.is_empty() {
                content.push('\n');
                content.push_str(
                    &json!({"sessionId":id,"type":"custom-title","customTitle":name}).to_string(),
                );
            }
            fs::write(dir.join(format!("{id}.jsonl")), content).unwrap();
        };
        let real = Uuid::new_v4().to_string();
        let legacy = Uuid::new_v4().to_string();
        let collision = Uuid::new_v4().to_string();
        let wrong = Uuid::new_v4().to_string();
        write(&real_dir, &actual, &real, "");
        write(&legacy_dir, &alias, &legacy, "旧目录");
        write(&real_dir, &actual, &collision, "实际标题");
        write(&legacy_dir, &alias, &collision, "重复标题");
        write(&legacy_dir, &home, &wrong, "");
        let list = sessions("claude", &home, &alias).unwrap();
        assert_eq!(list.len(), 3);
        assert!(
            list.iter()
                .any(|s| s.id == collision && s.name == "实际标题")
        );
        assert!(list.iter().any(|s| s.id == legacy && s.name == "旧目录"));
        assert!(
            check_session("claude", &home, &alias, &real)
                .unwrap()
                .is_some()
        );
        assert!(
            check_session("claude", &home, &alias, &wrong)
                .unwrap()
                .is_none()
        );
        assert!(claude_untitled(&home, &alias, &real));
        assert!(!claude_untitled(&home, &alias, &legacy));
        assert!(!claude_untitled(&home, &alias, &wrong));
        write(&real_dir, &actual, &collision, "");
        assert!(!claude_untitled(&home, &alias, &collision));
        write(&legacy_dir, &alias, &collision, "");
        assert!(!claude_untitled(&home, &alias, &collision));
    }

    #[test]
    fn claude_registration_identifies_only_the_matching_live_process() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path();
        let pid = std::process::id();
        let id = Uuid::new_v4().to_string();
        let dir = home.join("sessions");
        fs::create_dir(&dir).unwrap();
        let path = dir.join(format!("{pid}.json"));
        let check = || claude_process_session(home, pid, Some(10));
        assert_eq!(check(), None);
        for record in [
            json!({"sessionId":id}),
            json!({"pid":pid+1,"sessionId":id}),
            json!({"pid":pid,"sessionId":id,"startedAt":2}),
            json!({"pid":pid,"sessionId":"invalid"}),
        ] {
            fs::write(&path, record.to_string()).unwrap();
            assert_eq!(check(), None);
        }
        fs::write(
            &path,
            json!({"pid":pid,"sessionId":id,"startedAt":11}).to_string(),
        )
        .unwrap();
        assert_eq!(check(), Some(id));
    }

    #[test]
    fn auto_name_requires_an_intact_title_free_claude_history() {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path();
        let dir = claude_project(home, home);
        fs::create_dir_all(&dir).unwrap();
        let id = Uuid::new_v4().to_string();
        let path = dir.join(format!("{id}.jsonl"));
        let can_name = || claude_untitled(home, home, &id);
        assert!(!can_name());
        let header = json!({"type":"user","sessionId":id,"cwd":home,
            "message":{"customTitle":"nested content is not a title"}});
        fs::write(&path, header.to_string()).unwrap();
        assert!(can_name());
        let long_line = json!({"type":"assistant","message":"x".repeat(70_000)});
        let renamed = json!({"type":"custom-title","sessionId":id,"customTitle":"保留"});
        let generated = json!({"type":"ai-title","sessionId":id,"aiTitle":"自动生成"});
        for middle in [renamed.to_string(), generated.to_string(), "{".into()] {
            fs::write(
                &path,
                format!("{header}\n{long_line}\n{middle}\n{long_line}"),
            )
            .unwrap();
            assert!(!can_name());
        }
        fs::write(&path, header.to_string()).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(9 * 1024 * 1024)
            .unwrap();
        assert!(!can_name());
    }

    #[test]
    fn title_windows_exclude_partial_lines_and_keep_exact_boundaries() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("titles.jsonl");
        fs::write(&path, "xx{}\n123\n{}xx").unwrap();
        let file = File::open(path).unwrap();
        assert_eq!(jsonl_window(&file, 2, 11).unwrap(), b"123\n");
        assert_eq!(jsonl_window(&file, 5, 9).unwrap(), b"123\n");
        assert_eq!(jsonl_window(&file, 5, 13).unwrap(), b"123\n{}xx");
    }

    #[test]
    fn claude_titles_prefer_matching_renames_without_echoing_messages() {
        let tmp = TempDir::new().unwrap();
        let project = tmp.path().canonicalize().unwrap();
        let id = Uuid::new_v4().to_string();
        let path = tmp.path().join(format!("{id}.jsonl"));
        let header =
            json!({"cwd":project, "sessionId":id, "type":"user", "message":{"content":"private"}});
        let read = || read_metadata(&path, &project, true, true).unwrap().name;
        fs::write(&path, header.to_string()).unwrap();
        assert!(read().is_empty());
        let generated = json!({"type":"ai-title","aiTitle":"自动命名","sessionId":id});
        fs::write(&path, format!("{header}\n{generated}")).unwrap();
        assert_eq!(read(), "自动命名");
        let first = json!({"type":"custom-title","customTitle":"旧名称","sessionId":id});
        let title = "中文长标题".repeat(128);
        let last = json!({"type":"custom-title","customTitle":title,"sessionId":id});
        let other = json!({"type":"custom-title","customTitle":"wrong","sessionId":Uuid::new_v4().to_string()});
        let unrelated = json!({"type":"message","customTitle":"untrusted","sessionId":id});
        let large = "x".repeat(1024 * 1024);
        fs::write(
            &path,
            format!("{header}\n{first}\n{large}\n{last}\n{generated}\n{other}\n{unrelated}"),
        )
        .unwrap();
        assert_eq!(read(), title);
    }

    #[test]
    fn codex_names_never_match_a_different_id_or_make_an_ineligible_session_visible() {
        let tmp = TempDir::new().unwrap();
        let cwd = tmp.path().join("project");
        fs::create_dir(&cwd).unwrap();
        let db = Connection::open(tmp.path().join("state_7.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id TEXT, cwd TEXT, updated_at_ms INTEGER,
            archived_at INTEGER, source TEXT, name TEXT, title TEXT, first_user_message TEXT);",
        )
        .unwrap();
        let mut ids = vec![];
        for (folder, name, title) in [
            (&cwd as &Path, Some("同名"), Some("old")),
            (&cwd, None, Some("stale")),
            (&cwd, None, Some("自动命名")),
            (&cwd, None, None),
            (tmp.path(), None, Some("wrong project")),
        ] {
            let id = Uuid::new_v4().to_string();
            db.execute(
                "INSERT INTO threads VALUES(?,?,10500,NULL,'cli',?,?,'private')",
                rusqlite::params![id, folder.to_str(), name, title],
            )
            .unwrap();
            ids.push(id);
        }
        let index = [(0, "stale"), (1, "old"), (1, "同名"), (4, "跨项目")]
            .iter()
            .map(|&(i, name)| json!({"id":ids[i],"thread_name":name}).to_string())
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(tmp.path().join("session_index.jsonl"), index).unwrap();
        let list = sessions("codex", tmp.path(), &cwd).unwrap();
        assert_eq!(list.len(), 4);
        for (id, expected) in ids.iter().zip(["同名", "同名", "自动命名", ""]) {
            let session = list.iter().find(|s| s.id == *id).unwrap();
            assert_eq!(session.name, expected);
            assert_eq!(session.updated, 10);
        }
        assert!(
            check_session("codex", tmp.path(), &cwd, &ids[4])
                .unwrap()
                .is_none()
        );
        assert!(
            check_session("codex", tmp.path(), &cwd, &ids[1])
                .unwrap()
                .unwrap()
                .name
                .is_empty()
        );
        db.execute_batch(
            "ALTER TABLE threads ADD COLUMN updated_at INTEGER;
            UPDATE threads SET updated_at_ms=NULL, updated_at=25, title=first_user_message;",
        )
        .unwrap();
        let list = sessions("codex", tmp.path(), &cwd).unwrap();
        assert_eq!(list.len(), 4);
        assert!(list.iter().all(|s| s.updated == 25 && s.name != "private"));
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
        fs::write(
            tmp.path().join("session_index.jsonl"),
            json!({"id":id,"thread_name":"本地改名"}).to_string(),
        )
        .unwrap();
        assert_eq!(
            sessions("codex", tmp.path(), &project).unwrap()[0].name,
            "本地改名"
        );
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
