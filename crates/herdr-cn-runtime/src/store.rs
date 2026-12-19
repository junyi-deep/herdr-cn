use crate::{SCHEMA_VERSION, Target, model::*};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, MAIN_DB, OptionalExtension, Params, Row, params};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    time::Duration,
};

pub struct Store {
    pub db: Connection,
    pub root: PathBuf,
    _owner: File,
    pub updating: bool,
    pub busy: bool,
    pub diagnostic: String,
    pub teams_only: bool,
    pub role_poll: crate::teams::RolePoll,
}

impl Store {
    pub fn open(home: &Path) -> Result<Self> {
        let root = home.join("mission");
        ensure!(
            root.is_absolute(),
            "应用目录必须是绝对路径 / Use an absolute application directory"
        );
        fs::create_dir_all(root.join("spool"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        }
        let owner = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("owner.lock"))?;
        owner.try_lock().context("已有调度器或目录不可锁定 / Another scheduler owns this data directory or locking is unavailable")?;
        let path = root.join("missions.sqlite3");
        let existed = path.exists();
        let db = Connection::open(&path)?;
        db.busy_timeout(Duration::from_secs(2))?;
        let health:String = db.query_row("PRAGMA quick_check(1)",[],|r| r.get(0))
            .context("无法检查数据库，请保留原文件并检查备份 / Cannot check database, preserve original files and inspect backups")?;
        ensure!(
            health == "ok",
            "数据库损坏，请从备份恢复 / Corruption in {}: {health}",
            path.display()
        );
        let version: u32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(
            version <= SCHEMA_VERSION,
            "数据库版本过新，已禁止降级写入 / Newer schema {version}. Downgrade refused"
        );
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA trusted_schema=OFF;")?;
        let mut store = Self {
            db,
            root,
            _owner: owner,
            updating: false,
            busy: false,
            diagnostic: String::new(),
            teams_only: false,
            role_poll: Default::default(),
        };
        if version < SCHEMA_VERSION {
            if existed {
                store.backup()?;
            }
            let tx = store.db.transaction()?;
            tx.execute_batch(include_str!("schema.sql"))?;
            tx.commit()?;
        }
        Ok(store)
    }

    pub fn backup(&self) -> Result<PathBuf> {
        let dir = self.root.join("backups");
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("missions-{}-{}.sqlite3", now(), id()));
        self.db
            .backup(MAIN_DB, &path, None::<fn(rusqlite::backup::Progress)>)?;
        Ok(path)
    }

    pub fn prepare_update(&mut self) -> Result<()> {
        ensure!(
            !self.busy,
            "正在核对会话或投递，请稍后重试 / Session operation in progress. Retry soon"
        );
        let pending:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM messages q JOIN missions m ON m.id=q.mission WHERE q.state IN ('delivering','written','received','uncertain') AND (?=0 OR json_extract(m.doc,'$.space') IS NOT NULL))",[self.teams_only],|r|r.get(0))?;
        ensure!(
            !pending,
            "请先核对未确认的消息 / Resolve outstanding deliveries before updating"
        );
        if !self.teams_only {
            for m in active(&self.db)? {
                ensure!(
                    !m.tasks.iter().any(|t| t.state.running()),
                    "请等待任务完成或手动处置 / Finish or resolve active tasks ({})",
                    m.goal
                );
            }
        }
        self.backup()?;
        self.updating = true;
        Ok(())
    }

    pub fn request(&mut self, req: &Value) -> Result<Value> {
        let op = required(req, "op")?;
        if self.teams_only {
            ensure!(
                matches!(
                    op,
                    "teams"
                        | "templates"
                        | "team_snapshot"
                        | "team_create"
                        | "team_add"
                        | "team_retry"
                        | "team_chat"
                        | "team_ack"
                        | "backup"
                        | "save_crew"
                        | "delete_crew"
                        | "copy_crew"
                ) && req.get("mission").is_none(),
                "请使用工作区小队 / Use workspace teams"
            );
        }
        match op {
            "teams" | "templates" | "team_snapshot" => {
                return crate::teams::read(&self.db, req, &self.diagnostic);
            }
            "snapshot" => return snapshot(&self.db, req, &self.diagnostic),
            "attention" => {
                let count: i64 =
                    self.db
                        .query_row(&format!("SELECT count(*) FROM ({ATTENTION})"), [], |r| {
                            r.get(0)
                        })?;
                return Ok(json!({"count":count}));
            }
            _ if self.updating => anyhow::bail!("升级中，已停止派发 / Dispatch frozen for update"),
            "backup" => return Ok(json!({"path":self.backup()?})),
            _ => {}
        }
        let raw = req.to_string();
        ensure!(
            raw.len() <= 2 * 1024 * 1024,
            "请求过大 / Request exceeds 2 MiB"
        );
        let tx = self.db.transaction()?;
        let key = field(req, "operation_id");
        if !key.is_empty()
            && let Some((prior, result)) = tx
                .query_row(
                    "SELECT request,result FROM operations WHERE id=?",
                    [key],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
        {
            ensure!(
                prior == raw,
                "操作标识冲突 / Operation ID already used with different parameters"
            );
            return Ok(serde_json::from_str(&result)?);
        }
        let result = crate::commands::apply(&tx, req)?;
        if !key.is_empty() {
            tx.execute(
                "INSERT INTO operations VALUES(?,?,?)",
                params![key, raw, result.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(result)
    }
}

pub fn list<T>(
    db: &Connection,
    sql: &str,
    args: impl Params,
    f: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    Ok(db
        .prepare_cached(sql)?
        .query_map(args, f)?
        .collect::<Result<_, _>>()?)
}

pub fn active(db: &Connection) -> Result<Vec<Mission>> {
    list(
        db,
        "SELECT doc FROM missions WHERE state NOT IN ('cancelled','completed')
            AND json_array_length(doc,'$.tasks') > 0 ORDER BY rowid",
        [],
        |r| r.get::<_, String>(0),
    )?
    .into_iter()
    .map(|s| Ok(serde_json::from_str(&s)?))
    .collect()
}

pub fn load(db: &Connection, id: &str) -> Result<Mission> {
    let doc: String = db
        .query_row("SELECT doc FROM missions WHERE id=?", [id], |r| r.get(0))
        .context("找不到任务组 / Mission not found")?;
    Ok(serde_json::from_str(&doc)?)
}
pub fn save(db: &Connection, m: &Mission) -> Result<()> {
    db.execute("INSERT INTO missions VALUES(?,?,?,?) ON CONFLICT(id) DO UPDATE SET doc=excluded.doc,state=excluded.state",
        params![m.id,m.created,m.state(),serde_json::to_string(m)?])?;
    Ok(())
}

pub fn target(db: &Connection, owner: &str) -> Result<Target> {
    Ok(serde_json::from_str(&db.query_row(
        "SELECT target FROM sessions WHERE owner=?",
        [owner],
        |r| r.get::<_, String>(0),
    )?)?)
}

// '@' is excluded by valid_id, so team messages cannot alias a user task.
pub const TEAM_NOTE: &str = "@team";

pub fn has_chat(db: &Connection, mission: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE mission=? AND task=?)",
        params![mission, TEAM_NOTE],
        |r| r.get(0),
    )?)
}

pub fn new_route(
    db: &Connection,
    m: &Mission,
    task: &str,
    member: &str,
    terminal: &str,
    session: &str,
) -> Result<String> {
    let mut person = m.crew.member(member)?.clone();
    if task == TEAM_NOTE && person.cwd.is_empty() {
        person.cwd = m.project.clone();
    }
    let t = Target {
        mission: m.id.clone(),
        task: task.into(),
        member: person,
        ownership: id(),
        terminal: terminal.into(),
        session: session.into(),
        bound: !terminal.is_empty(),
    };
    db.execute(
        "INSERT INTO sessions(owner,mission,task,member,target,status) VALUES(?,?,?,?,?,'new')",
        params![
            t.ownership,
            t.mission,
            t.task,
            t.member.id,
            serde_json::to_string(&t)?
        ],
    )?;
    Ok(t.ownership)
}

pub struct Post<'a> {
    pub mission: &'a str,
    pub task: &'a str,
    pub owner: &'a str,
    pub kind: &'a str,
    pub sender: &'a str,
    pub recipient: &'a str,
    pub body: &'a str,
    pub reply: &'a str,
    pub state: &'a str,
}
pub fn post(db: &Connection, p: Post<'_>) -> Result<String> {
    let key = id();
    db.execute("INSERT INTO messages(id,mission,task,owner,kind,sender,recipient,body,reply_to,state,created) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        params![key,p.mission,p.task,(!p.owner.is_empty()).then_some(p.owner),p.kind,p.sender,p.recipient,p.body,p.reply,p.state,now()])?;
    Ok(key)
}
pub fn event(
    db: &Connection,
    mission: &str,
    task: &str,
    reply: &str,
    body: &str,
    error: bool,
) -> Result<()> {
    post(
        db,
        Post {
            mission,
            task,
            owner: "",
            kind: if error { "error" } else { "event" },
            sender: "system",
            recipient: "user",
            body,
            reply,
            state: "recorded",
        },
    )?;
    Ok(())
}

pub fn message(db: &Connection, id: &str) -> Result<Value> {
    db.query_row("SELECT * FROM messages WHERE id=?", [id], message_row)
        .context("消息不存在 / Message not found")
}

pub(crate) fn message_row(r: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id":r.get::<_,String>("id")?,"mission":r.get::<_,String>("mission")?,"task":r.get::<_,String>("task")?,
        "owner":r.get::<_,Option<String>>("owner")?,"kind":r.get::<_,String>("kind")?,
        "sender":r.get::<_,String>("sender")?,"recipient":r.get::<_,String>("recipient")?,
        "body":r.get::<_,String>("body")?,"reply_to":r.get::<_,String>("reply_to")?,
        "state":r.get::<_,String>("state")?,"error":r.get::<_,String>("error")?,
        "created":r.get::<_,i64>("created")?,"attempt":r.get::<_,i64>("attempt")?,
        "tries":r.get::<_,i64>("tries")?,
        "terminal":r.get::<_,Option<String>>("terminal").unwrap_or_default()
    }))
}

// A failed task and the failed delivery that caused it count once.
const ATTENTION: &str =
    "SELECT mission,task FROM messages WHERE state IN ('open','uncertain','failed')
    UNION SELECT m.id,json_extract(t.value,'$.id') FROM missions m,json_each(m.doc,'$.tasks') t
    WHERE m.state IN ('interrupted','failed','paused','waiting_user')
        AND json_extract(t.value,'$.state') IN ('interrupted','failed')";

pub fn templates(db: &Connection) -> Result<Vec<Value>> {
    Ok(
        list(db, "SELECT doc FROM crews ORDER BY rowid DESC", [], |r| {
            r.get::<_, String>(0)
        })?
        .into_iter()
        .map(|s| serde_json::from_str::<Value>(&s))
        .collect::<Result<Vec<_>, _>>()?,
    )
}

fn snapshot(db: &Connection, req: &Value, diagnostic: &str) -> Result<Value> {
    let crews = templates(db)?;
    let missions = list(
        db,
        &format!(
            "WITH attention AS ({ATTENTION}), tally AS
        (SELECT mission,count(*) AS total FROM attention GROUP BY mission)
        SELECT id,json_extract(doc,'$.goal'),
            CASE WHEN state='paused' AND json_array_length(doc,'$.tasks')=0 THEN 'draft' ELSE state END,
            created,coalesce(tally.total,0)
        FROM missions LEFT JOIN tally ON tally.mission=missions.id ORDER BY missions.rowid DESC"
        ),
        [],
        |r| {
            Ok(
                json!({"id":r.get::<_,String>(0)?,"goal":r.get::<_,String>(1)?,"state":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?,"attention":r.get::<_,i64>(4)?}),
            )
        },
    )?;
    // Local panel selection can outlive a backup restore.
    let key = missions
        .iter()
        .find(|m| field(m, "id") == field(req, "mission"))
        .or_else(|| missions.first())
        .map(|m| field(m, "id"))
        .unwrap_or("");
    let mut out = json!({"crews":crews,"missions":missions,"diagnostic":diagnostic,"mission":null,"tasks":[],"questions":[],"unresolved":[],"feed":[],"more":false});
    if key.is_empty() {
        return Ok(out);
    }
    let mut m = load(db, key)?;
    let mut tasks = Vec::new();
    for t in &m.tasks {
        let mut info = serde_json::to_value(t)?;
        let (terminal, session, status) = if t.owner.is_empty() {
            (String::new(), String::new(), String::new())
        } else {
            db.query_row("SELECT json_extract(target,'$.terminal'),json_extract(target,'$.session'),status FROM sessions WHERE owner=?",[&t.owner],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?
        };
        info["terminal"] = json!(terminal);
        info["session"] = json!(session);
        info["status"] = json!(status);
        tasks.push(info);
    }
    let state = if !m.cancelled && m.tasks.is_empty() {
        "draft"
    } else {
        m.state()
    };
    m.tasks.clear();
    out["mission"] = serde_json::to_value(&m)?;
    out["mission"].as_object_mut().unwrap().remove("tasks");
    out["mission"]["state"] = json!(state);
    out["conversations"] = json!(list(db,
        "SELECT member,status,json_extract(target,'$.terminal'),json_extract(target,'$.session'),
         (SELECT state FROM messages WHERE owner=s.owner AND kind='message' ORDER BY seq DESC LIMIT 1)
         FROM sessions s WHERE mission=? AND task=?",params![key,TEAM_NOTE],
        |r|Ok(json!({"member":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?,
            "terminal":r.get::<_,String>(2)?,"session":r.get::<_,String>(3)?,"delivery":r.get::<_,Option<String>>(4)?})))?);
    out["tasks"] = json!(tasks);
    let limit = req["size"].as_i64().unwrap_or(50).clamp(1, 200);
    let offset = req["page"]
        .as_i64()
        .unwrap_or(0)
        .max(0)
        .saturating_mul(limit);
    let mut feed = list(
        db,
        "SELECT messages.*,(SELECT json_extract(target,'$.terminal') FROM sessions WHERE owner=messages.owner) AS terminal
        FROM messages WHERE mission=?1 AND (?2='' OR task=?2) AND (?3='' OR kind=?3)
        AND (?6='' OR sender=?6 OR recipient=?6) ORDER BY seq DESC LIMIT ?4 OFFSET ?5",
        params![
            key,
            field(req, "task"),
            field(req, "kind"),
            limit + 1,
            offset,
            field(req,"member")
        ],
        message_row,
    )?;
    out["more"] = json!(feed.len() as i64 > limit);
    feed.truncate(limit as usize);
    out["feed"] = json!(feed);
    out["questions"] = json!(list(
        db,
        "SELECT * FROM messages WHERE mission=? AND state='open' ORDER BY seq",
        [key],
        message_row
    )?);
    out["unresolved"] = json!(list(
        db,
        "SELECT * FROM messages WHERE mission=? AND state IN ('failed','uncertain') ORDER BY seq DESC",
        [key],
        message_row
    )?);
    Ok(out)
}
