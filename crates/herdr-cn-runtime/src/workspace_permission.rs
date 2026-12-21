//! Only a successful create/add can remember the user's choice. A role
//! edit, a team-wide change or a retry never grants workspace consent.
use crate::{
    Permission,
    model::{field, id, required},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;

const CHANGED: &str =
    "工作区权限已变更，请重新核对 / Workspace permissions changed. Review the selection.";

struct Saved {
    permission: String,
    revision: String,
    resolved: Vec<u8>,
}

fn saved(db: &Connection, req: &Value) -> Result<Option<Saved>> {
    Ok(db.query_row(
        "SELECT permission,revision,resolved FROM workspace_permissions WHERE space=? AND project=?",
        params![field(req,"space"),field(req,"project")],
        |row| Ok(Saved {permission: row.get(0)?, revision: row.get(1)?, resolved: row.get(2)?})
    ).optional()?)
}

pub(crate) fn snapshot(db: &Connection, req: &Value, result: &mut Value) -> Result<()> {
    if req["space"].is_string()
        && req["project"].is_string()
        && let Some(pref) = saved(db, req)?
    {
        result["workspace_permission"] =
            json!({"permission":pref.permission,"revision":pref.revision});
    }
    Ok(())
}

pub(crate) fn reset(db: &Connection, req: &Value) -> Result<Value> {
    let changed = db.execute(
        "DELETE FROM workspace_permissions WHERE space=? AND project=? AND revision=?",
        params![
            required(req, "space")?,
            field(req, "project"),
            required(req, "workspace_choice")?
        ],
    )?;
    ensure!(changed == 1, CHANGED);
    Ok(json!({}))
}

// This runs in the same transaction as creating the team or adding its
// member. An unconfirmed launch must present the *current* stored grant.
pub(crate) fn authorize(db: &Connection, req: &Value, mode: Permission) -> Result<()> {
    let Some(expected) = req.get("workspace_choice") else {
        return super::teams::confirm_launch(req, mode);
    };
    let space = required(req, "space")?;
    let project = field(req, "project");
    ensure!(
        space == field(req, "space") && Path::new(project).is_absolute(),
        CHANGED
    );
    let previous = saved(db, req)?;
    ensure!(
        expected.as_str() == Some(previous.as_ref().map_or("", |s| s.revision.as_str())),
        CHANGED
    );
    let root = Path::new(project).canonicalize()?;
    ensure!(root.is_dir(), CHANGED);
    let resolved = root.as_os_str().as_encoded_bytes();
    let permission = serde_json::to_value(mode)?;
    let same = previous.is_some_and(|s| s.permission == permission && s.resolved == resolved);
    // A role can explicitly start elsewhere. Never extend a remembered
    // grant to that folder, including worktrees outside the project.
    let custom = req["op"] == "team_add"
        && ["cwd", "worktree"].iter().any(|k| {
            let dir = field(&req["member"], k);
            !dir.is_empty() && dir != project
        });
    let redirects = req["member"]["args"].as_array().is_some_and(|args| {
        args.iter().filter_map(Value::as_str).any(|arg| {
            matches!(arg.split('=').next(), Some("--cd" | "--cwd" | "--worktree"))
                || (req["member"]["agent"] == "codex" && arg.starts_with("-C"))
                || (req["member"]["agent"] == "claude" && arg.starts_with("-w"))
        })
    });
    if !same || custom || redirects {
        super::teams::confirm_launch(req, mode)?;
    }
    if !same {
        db.execute("INSERT INTO workspace_permissions(space,project,resolved,permission,revision) VALUES(?,?,?,?,?)
          ON CONFLICT(space,project) DO UPDATE SET resolved=excluded.resolved,
          permission=excluded.permission,revision=excluded.revision",
          params![space,project,resolved,permission.as_str(),id()])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::store::Store;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    fn defaults(store: &mut Store, scope: &Value) -> Value {
        store
            .request(&json!({"op":"templates","space":scope["space"],"project":scope["project"]}))
            .unwrap()["workspace_permission"]
            .clone()
    }

    #[test]
    fn migrate_v1_keeps_rows_and_backup_without_inferring_consent() {
        let root = TempDir::new().unwrap();
        let dir = root.path().join("mission");
        std::fs::create_dir(&dir).unwrap();
        let db = rusqlite::Connection::open(dir.join("missions.sqlite3")).unwrap();
        db.execute_batch(include_str!("schema-v1.sql")).unwrap();
        db.execute(
            "INSERT INTO missions(id,created,state,doc) VALUES('old',1,'paused',?)",
            [json!({"permission":"full","space":"s1","project":root.path()}).to_string()],
        )
        .unwrap();
        drop(db);
        let mut store = Store::open(root.path()).unwrap();
        let path = std::fs::read_dir(dir.join("backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let backup = rusqlite::Connection::open(path).unwrap();
        for (connection, version) in [(&backup, 1), (&store.db, crate::SCHEMA_VERSION)] {
            assert_eq!(
                connection
                    .query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
                    .unwrap(),
                version
            );
            assert_eq!(
                connection
                    .query_row(
                        "SELECT json_extract(doc,'$.permission') FROM missions WHERE id='old'",
                        [],
                        |r| r.get::<_, String>(0)
                    )
                    .unwrap(),
                "full"
            );
        }
        assert!(defaults(&mut store, &json!({"space":"s1","project":root.path()})).is_null());
    }

    #[cfg(unix)]
    #[test]
    fn remembered_permission_does_not_follow_redirected_project_symlinks() {
        let root = TempDir::new().unwrap();
        let other = TempDir::new().unwrap();
        let link = root.path().join("project");
        std::os::unix::fs::symlink(root.path(), &link).unwrap();
        let mut store = Store::open(root.path()).unwrap();
        let mut create = json!({"op":"team_create","origin":"p1","name":"Demo","space":"s1",
            "project":link,"permission":"full","confirm_full":true,"workspace_choice":""});
        store.request(&create).unwrap();
        create["workspace_choice"] = defaults(&mut store, &create)["revision"].clone();
        create.as_object_mut().unwrap().remove("confirm_full");
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(other.path(), &link).unwrap();
        assert!(store.request(&create).is_err());
    }

    #[test]
    fn folder_change_keeps_existing_team_defaults_separate() {
        let home = TempDir::new().unwrap();
        let other = TempDir::new().unwrap();
        let mut store = Store::open(home.path()).unwrap();
        let original = json!({"op":"team_create","origin":"p","space":"s1","name":"First",
            "project":home.path(),"permission":"full","confirm_full":true,"workspace_choice":""});
        store.request(&original).unwrap();
        let saved = defaults(&mut store, &original);
        let mut next = json!({"op":"team_create","origin":"p","space":"s1","name":"Second",
            "project":other.path(),"permission":"inherit","workspace_choice":""});
        assert!(defaults(&mut store, &next).is_null());
        store.request(&next).unwrap();
        assert_eq!(defaults(&mut store, &next)["permission"], "inherit");
        assert_eq!(defaults(&mut store, &original), saved);
        next["workspace_choice"] = saved["revision"].clone();
        next["permission"] = json!("full");
        assert!(store.request(&next).is_err());
    }

    #[test]
    fn workspace_consent_is_atomic_scoped_revocable_and_survives_reopen() {
        let root = TempDir::new().unwrap();
        let mut store = Store::open(root.path()).unwrap();
        let mut create = json!({"op":"team_create","origin":"p1","name":"Demo","space":"s1",
            "project":root.path(),"permission":"full","workspace_choice":""});
        assert!(store.request(&create).is_err());
        assert!(defaults(&mut store, &create).is_null());
        create["confirm_full"] = json!(true);
        create["sources"] = json!({"missing":{"id":"bad"}});
        assert!(store.request(&create).is_err());
        assert!(defaults(&mut store, &create).is_null());
        create.as_object_mut().unwrap().remove("sources");
        let team = store.request(&create).unwrap();
        drop(store);
        let mut store = Store::open(root.path()).unwrap();
        let saved = defaults(&mut store, &create);
        assert_eq!(saved["permission"], "full");
        create.as_object_mut().unwrap().remove("confirm_full");
        assert!(store.request(&create).is_err()); // stale form
        create["workspace_choice"] = saved["revision"].clone();
        store.request(&create).unwrap();
        for (field, value) in [("space", json!("s2")), ("project", json!(store.root))] {
            let mut other = create.clone();
            other[field] = value;
            assert!(defaults(&mut store, &other).is_null());
            assert!(store.request(&other).is_err());
        }
        let snap = json!({"op":"team_snapshot","space":"s1","project":root.path(),"id":team["id"]});
        let data = store.request(&snap).unwrap();
        assert_eq!(data["workspace_permission"], saved);
        let mut add = json!({"op":"team_add","space":"s1","project":root.path(),"id":team["id"],
            "permission":"full","workspace_choice":saved["revision"],"expected_crew":data["team"]["crew"],
            "member":{"id":"dev","agent":"claude","role":"Developer"}});
        add["member"]["cwd"] = json!(store.root);
        assert!(store.request(&add).is_err());
        add["member"]["cwd"] = json!("");
        add["member"]["args"] = json!(["--worktree=elsewhere"]);
        assert!(store.request(&add).is_err());
        add["member"]["args"] = json!([]);
        store.request(&add).unwrap();
        assert_eq!(
            store.request(&snap).unwrap()["conversations"][0]["permission"],
            "full"
        );
        let mut change = create.clone();
        change["permission"] = json!("collaboration");
        store.request(&change).unwrap();
        assert!(store.request(&create).is_err());
        let mut reset = json!({"op":"workspace_permission_reset","space":"s1","project":root.path(),
            "workspace_choice":saved["revision"]});
        assert!(store.request(&reset).is_err());
        reset["workspace_choice"] = defaults(&mut store, &create)["revision"].clone();
        store.request(&reset).unwrap();
        assert!(defaults(&mut store, &create).is_null());
        assert!(store.request(&create).is_err());
        assert_eq!(
            store.request(&snap).unwrap()["conversations"][0]["permission"],
            "full"
        );
    }
}
