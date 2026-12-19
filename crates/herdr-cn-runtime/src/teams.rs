//! Workspace teams share schema v1's message log and ownership tokens. They
//! have no task graph. An initialize intent starts a terminal with no input.
use crate::{
    DeliveryError, Member, Probe, Receipt, Target,
    commands::{check_members, crew, route},
    model::*,
    scheduler::{Action, update_route, verify_receipt},
    store::*,
};
use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    path::Path,
    time::{Duration, Instant},
};

fn scoped(db: &Connection, req: &Value) -> Result<Mission> {
    let m = load(db, required(req, "id")?)?;
    ensure!(
        m.space == required(req, "space")?
            && m.project == required(req, "project")?
            && !m.cancelled
            && m.tasks.is_empty(),
        "小队不属于当前工作区 / Team does not belong to this workspace"
    );
    Ok(m)
}

pub fn read(db: &Connection, req: &Value, diagnostic: &str) -> Result<Value> {
    let mut out = json!({"crews":templates(db)?,"diagnostic":diagnostic});
    match required(req, "op")? {
        "templates" => return Ok(out),
        "teams" => {
            out["teams"] = json!(list(
                db,
                "SELECT id,json_extract(doc,'$.goal'),json_extract(doc,'$.project'),created
                   FROM missions WHERE json_extract(doc,'$.space')=?1 AND state='paused'
                   AND (?2='' OR json_extract(doc,'$.project')=?2) ORDER BY rowid DESC",
                params![required(req, "space")?, field(req, "project")],
                |r| Ok(
                    json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,
                    "space":req["space"],"project":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?})
                )
            )?);
            return Ok(out);
        }
        _ => {}
    }
    let m = scoped(db, req)?;
    out["team"] = json!({"id":m.id,"name":m.goal,"space":m.space,"project":m.project,"crew":m.crew,"created":m.created});
    out["conversations"] = json!(list(db,
        "SELECT s.member,s.status,s.owner,json_extract(s.target,'$.terminal'),json_extract(s.target,'$.session'),q.error,s.checked
           FROM sessions s JOIN messages q ON s.owner=q.owner AND q.kind='initialize'
          WHERE s.mission=? AND s.task=? AND s.status!='retired' ORDER BY s.rowid",
        params![m.id,TEAM_NOTE], |r| {
            let status:String = r.get(1)?;
            let ready = !matches!(status.as_str(),"initializing"|"disconnected"|"failed"|"uncertain"|"exited");
            // Never mount a saved terminal number until the route has been checked
            // against the current Core, including after an application restart.
            let checked = r.get::<_,i64>(6)? > 0;
            Ok(json!({"member":r.get::<_,String>(0)?,"owner":r.get::<_,String>(2)?,
                "terminal":if ready && checked {r.get::<_,String>(3)?} else {String::new()},
                "session":r.get::<_,String>(4)?,"error":r.get::<_,String>(5)?,
                "status":if ready && !checked {"initializing"} else {&status},
                "retryable":matches!(status.as_str(),"failed"|"exited")}))
        })?);
    let limit = req["size"].as_i64().unwrap_or(50).clamp(1, 200);
    let offset = req["page"]
        .as_i64()
        .unwrap_or(0)
        .max(0)
        .saturating_mul(limit);
    let mut feed = list(db,"SELECT * FROM messages WHERE mission=? AND kind NOT IN ('initialize','received','processed')
        ORDER BY seq DESC LIMIT ? OFFSET ?",params![m.id,limit+1,offset],message_row)?;
    out["more"] = json!(feed.len() as i64 > limit);
    feed.truncate(limit as usize);
    for entry in &mut feed {
        // An actual report reply is always a UUID. A group key only joins the
        // outgoing copies for display, never their delivery or acknowledgement.
        if entry["sender"] == "user"
            && entry["kind"] == "message"
            && let Some((kind, key)) = field(entry, "reply_to").split_once(':')
            && matches!(kind, "broadcast" | "multi")
        {
            let (key, broadcast) = (json!(key), kind == "broadcast");
            entry["group"] = key;
            entry["broadcast"] = json!(broadcast);
        }
    }
    out["feed"] = Value::Array(feed);
    Ok(out)
}

fn initialize(db: &Connection, m: &Mission, member: &Member) -> Result<()> {
    ensure!(
        matches!(member.agent.as_str(), "claude" | "codex") && !member.role.trim().is_empty(),
        "请选择角色与智能体 / Choose a role and agent"
    );
    let owner = new_route(db, m, TEAM_NOTE, &member.id, "", "")?;
    db.execute(
        "UPDATE sessions SET status='initializing' WHERE owner=?",
        [&owner],
    )?;
    post(
        db,
        Post {
            mission: &m.id,
            task: TEAM_NOTE,
            owner: &owner,
            kind: "initialize",
            sender: "system",
            recipient: &member.id,
            body: "",
            reply: "",
            state: "pending",
        },
    )?;
    Ok(())
}

pub fn mutate(db: &Connection, v: &Value) -> Result<Value> {
    let op = required(v, "op")?;
    if op == "team_create" {
        let name = required(v, "name")?;
        let space = required(v, "space")?;
        let project = required(v, "project")?;
        let crew = if v["template"].is_null() {
            Crew {
                id: id(),
                name: name.into(),
                members: Vec::new(),
            }
        } else {
            let c = crew(db, required(&v["template"], "id")?)?;
            ensure!(
                serde_json::to_value(&c)? == v["template"],
                "模板已变更，请重新选择 / Template changed"
            );
            c.validate()?;
            c
        };
        let mut m = Mission::draft(&json!({"goal":name,"project":project}), crew)?;
        m.space = space.into();
        save(db, &m)?;
        event(db, &m.id, TEAM_NOTE, "", "已创建小队 / Team created", false)?;
        for member in &m.crew.members {
            initialize(db, &m, member)?;
        }
        return Ok(json!({"id":m.id}));
    }
    let mut m = scoped(db, v)?;
    match op {
        "team_add" => {
            check_members(&m, v)?;
            let member: Member = serde_json::from_value(v["member"].clone())?;
            m.crew.members.push(member.clone());
            m.crew.validate()?;
            save(db, &m)?;
            initialize(db, &m, &member)?;
            event(
                db,
                &m.id,
                TEAM_NOTE,
                "",
                &format!("@{0} 已加入小队 / @{0} joined the team", member.id),
                false,
            )?;
        }
        "team_retry" => {
            let member = m.crew.member(required(v, "member")?)?;
            let t = current(db, &m, &member.id)?;
            ensure!(
                v.get("owner").is_none() || v["owner"] == t.ownership,
                "会话已变更 / Session changed"
            );
            ensure!(db.execute("UPDATE sessions SET status='retired' WHERE owner=? AND status IN ('failed','exited')",[&t.ownership])?==1,
                "仅能重建启动失败或已退出的会话 / Only failed or exited sessions can be initialized again");
            // A new route never inherits pending input or the old CLI's report key.
            db.execute(
                "UPDATE messages SET state='cancelled' WHERE owner=? AND state='pending'",
                [&t.ownership],
            )?;
            initialize(db, &m, member)?;
            event(
                db,
                &m.id,
                TEAM_NOTE,
                "",
                &format!("重新初始化 @{0} / Initializing @{0}", member.id),
                false,
            )?;
        }
        "team_ack" => {
            let key = required(v, "message")?;
            let msg = message(db, key)?;
            ensure!(
                field(&msg, "mission") == m.id
                    && field(&msg, "task") == TEAM_NOTE
                    && field(&msg, "kind") == "message",
                "消息不属于当前小队 / Message outside team"
            );
            let t = target(db, required(&msg, "owner")?)?;
            ensure!(
                m.crew.member(&t.member.id)?.id == field(&msg, "recipient")
                    && t.mission == m.id
                    && t.ownership == field(&msg, "owner"),
                "消息路由已变更 / Message route mismatch"
            );
            ensure!(
                db.execute(
                    "UPDATE messages SET state='cancelled' WHERE id=? AND state='uncertain'",
                    [key]
                )? == 1,
                "消息状态已变更 / Delivery changed"
            );
        }
        "team_chat" => {
            check_members(&m, v)?;
            let body = required(v, "body")?;
            let recipients: Vec<String> = serde_json::from_value(v["recipients"].clone())?;
            ensure!(
                (1..=64).contains(&recipients.len()),
                "请选择收件人 / Choose recipients"
            );
            let group = if recipients[0] == "*" {
                format!("broadcast:{}", id())
            } else if recipients.len() > 1 {
                format!("multi:{}", id())
            } else {
                String::new()
            };
            let mut seen = HashSet::new();
            for to in &recipients {
                ensure!(
                    seen.insert(to) && (to != "*" || recipients.len() == 1),
                    "收件人重复或混用 / Invalid recipients"
                );
                route(db, &m, TEAM_NOTE, "user", to, body, &group)?;
            }
        }
        _ => bail!("未知操作 / Unknown team operation"),
    }
    Ok(json!({"id":m.id}))
}

pub fn validate_route(db: &Connection, m: &Mission, t: &Target) -> Result<()> {
    let mut expected = m.crew.member(&t.member.id)?.clone();
    if expected.cwd.is_empty() {
        expected.cwd = m.project.clone();
    }
    ensure!(!m.space.is_empty() && !m.cancelled && m.tasks.is_empty()
        && t.mission==m.id && t.member==expected && t.task==TEAM_NOTE && !t.bound
        && db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE owner=? AND mission=? AND task=? AND member=? AND status!='retired')",
            params![t.ownership,m.id,TEAM_NOTE,t.member.id],|r|r.get::<_,bool>(0))?,
            "角色会话归属不符 / Invalid or stale team route");
    Ok(())
}

fn current(db: &Connection, m: &Mission, member: &str) -> Result<Target> {
    let owner: String = db.query_row(
        "SELECT owner FROM sessions WHERE mission=? AND member=? AND task=? AND status!='retired'",
        params![m.id, member, TEAM_NOTE],
        |r| r.get(0),
    )?;
    let t = target(db, &owner)?;
    ensure!(
        t.member.id == member && t.ownership == owner,
        "角色会话已变更 / Role session changed"
    );
    validate_route(db, m, &t)?;
    Ok(t)
}

pub fn recipient(db: &Connection, m: &Mission, member: &str) -> Result<String> {
    let t = current(db, m, member)?;
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE owner=? AND state='uncertain')",
            [&t.ownership],
            |r| r.get::<_, bool>(0)
        )?,
        "请先核对 @{member} 的投递 / Check the uncertain delivery first"
    );
    Ok(t.ownership)
}

// Reconcile an interrupted initialization with a label-based probe. A lost
// launch receipt never puts the initialize request back in the queue.
pub fn recover(db: &Connection) -> Result<()> {
    db.execute(
        "UPDATE sessions SET checked=0 WHERE status!='retired' AND checked<>0
        AND mission IN (SELECT id FROM missions WHERE json_extract(doc,'$.space') IS NOT NULL)",
        [],
    )?;
    let interrupted = list(
        db,
        "SELECT q.id FROM messages q JOIN missions m ON q.mission=m.id
        WHERE q.state='delivering' AND json_extract(m.doc,'$.space') IS NOT NULL",
        [],
        |r| r.get::<_, String>(0),
    )?;
    for key in interrupted {
        complete(
            db,
            &key,
            &Err(DeliveryError::Uncertain(
                "上次未收到回执，请核对终端 / Check terminal after interrupted operation".into(),
            )),
        )?;
    }
    Ok(())
}

// Poll the live owners once per round without updating the database merely
// to advance a timer. Reset on app restart so the first round rechecks all
// saved addresses. User messages still take precedence between two probes.
#[derive(Default)]
pub struct RolePoll {
    queue: VecDeque<String>,
    next: Option<Instant>,
}

impl RolePoll {
    fn claim(&mut self, db: &Connection) -> Result<Option<Action>> {
        if self.queue.is_empty() {
            if self.next.is_some_and(|due| due > Instant::now()) {
                return Ok(None);
            }
            self.queue = list(
                db,
                "SELECT s.owner FROM sessions s JOIN missions m ON s.mission=m.id
                WHERE s.task=? AND s.status NOT IN ('initializing','failed','exited','retired')
                AND json_extract(m.doc,'$.space') IS NOT NULL ORDER BY s.rowid",
                [TEAM_NOTE],
                |r| r.get::<_, String>(0),
            )?
            .into();
        }
        let owner = self.queue.pop_front();
        if self.queue.is_empty() {
            self.next = Some(Instant::now() + Duration::from_secs(5));
        }
        if let Some(owner) = owner {
            let t = target(db, &owner)?;
            validate_route(db, &load(db, &t.mission)?, &t)?;
            ensure!(owner == t.ownership, "会话归属不符 / Route mismatch");
            return Ok(Some(Action::RoleProbe(t)));
        }
        Ok(None)
    }
}

pub fn claim(db: &Connection, root: &Path, poll: &mut RolePoll) -> Result<Option<Action>> {
    // Drain unavailable recipients in one batch so a group that includes a
    // failed role still reaches the rest without an idle timer per recipient.
    for _ in 0..64 {
        let row = db
            .query_row(
                "SELECT q.id,q.owner,q.kind,s.status FROM messages q
        JOIN missions m ON m.id=q.mission JOIN sessions s ON s.owner=q.owner
        WHERE q.state='pending' AND q.due<=? AND json_extract(m.doc,'$.space') IS NOT NULL
        AND NOT EXISTS (SELECT 1 FROM messages prev WHERE prev.owner=q.owner AND prev.seq<q.seq
            AND prev.state IN ('pending','delivering','uncertain'))
        ORDER BY q.seq LIMIT 1",
                [now()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((key, owner, kind, status)) = row else {
            break;
        };
        let msg = message(db, &key)?;
        let m = load(db, required(&msg, "mission")?)?;
        let t = target(db, &owner)?;
        validate_route(db, &m, &t)?;
        ensure!(
            owner == t.ownership
                && t.member.id == field(&msg, "recipient")
                && field(&msg, "task") == TEAM_NOTE,
            "消息路由不匹配 / Note route mismatch"
        );
        let changed = db.execute(
            "UPDATE messages SET state='delivering',attempt=attempt+1,tries=tries+1
            WHERE id=? AND state='pending'",
            [&key],
        )?;
        ensure!(changed == 1, "投递状态已更改 / Delivery claim lost");
        if kind == "initialize" {
            ensure!(
                status == "initializing" && t.terminal.is_empty() && t.session.is_empty(),
                "会话已存在 / Role already initialized"
            );
            return Ok(Some(Action::Initialize {
                target: t,
                key,
                spool: root.join("spool"),
            }));
        }
        ensure!(kind == "message", "未知消息 / Unknown team message");
        if t.terminal.is_empty()
            || matches!(
                status.as_str(),
                "failed" | "exited" | "retired" | "uncertain"
            )
        {
            complete(
                db,
                &key,
                &Err(DeliveryError::Failed(
                    "角色会话不可用 / Role session unavailable".into(),
                )),
            )?;
            continue;
        }
        let roster = m
            .crew
            .members
            .iter()
            .map(|p| format!("@{} ({})", p.id, p.role))
            .collect::<Vec<_>>()
            .join(", ");
        let prompt = crate::scheduler::team_prompt(
            root,
            &key,
            &t,
            &roster,
            required(&msg, "sender")?,
            required(&msg, "body")?,
        )?;
        return Ok(Some(Action::Send {
            target: t,
            key,
            prompt,
        }));
    }

    poll.claim(db)
}

/// A positive probe can reconcile a missing launch receipt. An unreachable
/// Core or a route mismatch must never be treated as proof of process exit.
pub fn probed(db: &Connection, t: &Target, result: &Result<Probe, String>) -> Result<()> {
    let (previous, checked): (String, bool) = db.query_row(
        "SELECT status,checked>0 FROM sessions WHERE owner=?",
        [&t.ownership],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if matches!(previous.as_str(), "failed" | "retired" | "exited") {
        return Ok(());
    }
    validate_route(db, &load(db, &t.mission)?, t)?;
    let (status, why) = match result {
        Ok(Probe::Live(receipt)) => match verify_receipt(t, receipt) {
            Ok(()) => {
                if checked
                    && previous == receipt.status
                    && t.terminal == receipt.terminal
                    && (receipt.session.is_empty() || t.session == receipt.session)
                {
                    return Ok(());
                }
                update_route(db, t.clone(), receipt)?;
                if previous == "uncertain" || previous == "disconnected" {
                    db.execute("UPDATE messages SET state='processed',error='' WHERE owner=? AND kind='initialize'",[&t.ownership])?;
                }
                return Ok(());
            }
            Err(e) => ("disconnected", e),
        },
        Ok(Probe::Resumable(r))
            if r.status == "exited" && !t.terminal.is_empty() && t.session == r.session =>
        {
            (
                "exited",
                "角色已停止，可重新初始化 / Role stopped. Initialize again".into(),
            )
        }
        Ok(Probe::Resumable(_)) => ("disconnected", "请核对会话 / Check role session".into()),
        Ok(Probe::Missing(e)) | Err(e) => ("disconnected", e.clone()),
    };
    let status = if previous == "uncertain" {
        "uncertain"
    } else {
        status
    };
    if checked && previous == status {
        return Ok(());
    }
    db.execute(
        "UPDATE sessions SET status=?,checked=? WHERE owner=?",
        params![status, now(), t.ownership],
    )?;
    if previous != status {
        db.execute(
            "UPDATE messages SET error=? WHERE owner=? AND kind='initialize'",
            [&why, &t.ownership],
        )?;
        event(
            db,
            &t.mission,
            TEAM_NOTE,
            "",
            &format!("@{} · {why}", t.member.id),
            true,
        )?;
    }
    Ok(())
}

pub fn complete(db: &Connection, key: &str, result: &Result<Receipt, DeliveryError>) -> Result<()> {
    let msg = message(db, key)?;
    let owner = required(&msg, "owner")?;
    let t = target(db, owner)?;
    validate_route(db, &load(db, required(&msg, "mission")?)?, &t)?;
    ensure!(
        owner == t.ownership
            && field(&msg, "recipient") == t.member.id
            && field(&msg, "state") == "delivering",
        "角色会话已变更 / Role session changed"
    );
    let init = field(&msg, "kind") == "initialize";
    let attempts = msg["tries"].as_i64().unwrap_or(4);
    let (state, error) = match result {
        Ok(receipt) => {
            update_route(db, t, receipt)?;
            if !init {
                db.execute("UPDATE messages SET error='' WHERE owner=? AND kind='initialize' AND error<>''",[owner])?;
            }
            // Acknowledges terminal transport only. A response is a separate
            // event, never an implicit requirement to run another model turn.
            ("processed", "")
        }
        Err(DeliveryError::Retry(e)) if attempts < 4 => ("pending", e.as_str()),
        Err(DeliveryError::Retry(e) | DeliveryError::Failed(e)) => ("failed", e.as_str()),
        Err(DeliveryError::Uncertain(e)) => ("uncertain", e.as_str()),
    };
    if init && matches!(state, "failed" | "uncertain") {
        db.execute(
            "UPDATE sessions SET status=?,checked=0 WHERE owner=?",
            [state, owner],
        )?;
        event(
            db,
            required(&msg, "mission")?,
            TEAM_NOTE,
            key,
            &format!("@{} · {error}", required(&msg, "recipient")?),
            true,
        )?;
    }
    db.execute(
        "UPDATE messages SET state=?,error=?,due=? WHERE id=?",
        params![state, error, now() + (1_i64 << attempts.min(6)), key],
    )?;
    Ok(())
}
