use crate::{model::*, store::*};
use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

fn crew(db: &Connection, id: &str) -> Result<Crew> {
    let row: String = db.query_row("SELECT doc FROM crews WHERE id=?", [id], |r| r.get(0))?;
    Ok(serde_json::from_str(&row)?)
}

pub fn apply(db: &Connection, v: &Value) -> Result<Value> {
    let op = required(v, "op")?;
    match op {
        "save_crew" | "copy_crew" => {
            let mut c: Crew = if op == "copy_crew" {
                let mut c = crew(db, required(v, "crew")?)?;
                c.id = id();
                c.name.push_str(" · 副本");
                c
            } else {
                serde_json::from_value(v["crew"].clone())?
            };
            if c.id.is_empty() {
                c.id = id();
            }
            c.validate()?;
            db.execute(
                "INSERT INTO crews VALUES(?,?) ON CONFLICT(id) DO UPDATE SET doc=excluded.doc",
                params![c.id, serde_json::to_string(&c)?],
            )?;
            return Ok(json!({"id":c.id}));
        }
        "delete_crew" => {
            ensure!(
                db.execute("DELETE FROM crews WHERE id=?", [required(v, "crew")?])? == 1,
                "编队不存在 / Crew missing"
            );
            return Ok(json!({}));
        }
        "create" => {
            let m = Mission::new(v, crew(db, required(v, "crew")?)?)?;
            save(db, &m)?;
            let created = if m.paused.is_some() {
                "已创建并暂停 / Mission created paused"
            } else {
                "已创建并排队 / Mission queued"
            };
            event(db, &m.id, "", "", created, false)?;
            return Ok(json!({"id":m.id}));
        }
        "answer" | "retry_message" | "dismiss_message" => {
            return resolve(db, v, op);
        }
        _ => {}
    }
    let key = required(v, "mission")?;
    let mut m = load(db, key)?;
    ensure!(
        !matches!(m.state(), "completed" | "cancelled"),
        "任务组已结束 / Mission closed"
    );
    let task = field(v, "task");
    match op {
        "pause" if m.paused.is_none() => m.paused = Some(now()),
        "resume" if m.paused.is_some() => {
            let pause = m.paused.take().unwrap();
            for t in &mut m.tasks {
                if t.started > 0 {
                    t.started += now().saturating_sub(t.started.max(pause));
                }
            }
        }
        "cancel" => {
            m.cancelled = true;
            for t in &mut m.tasks {
                if !t.state.is_done() {
                    t.state = State::Cancelled;
                }
            }
            cancel(db, key, None)?;
        }
        "send" => {
            m.task(task)?;
            route(
                db,
                &m,
                task,
                "user",
                required(v, "recipient")?,
                required(v, "body")?,
                field(v, "reply_to"),
            )?;
            return Ok(json!({}));
        }
        "retry" | "skip" | "reassign" | "bind" | "reconnect" => {
            let t = m.task(task)?;
            ensure!(!t.state.is_done(), "任务已结束 / Task closed");
            let active = t.active.clone();
            let next = if op == "reassign" {
                required(v, "member")?
            } else {
                &active
            };
            let stage = t.stage.clone();
            ensure!(
                op != "bind" || !t.state.running(),
                "仅可关联未运行的任务 / Bind only inactive tasks"
            );
            ensure!(
                op != "retry" || matches!(t.state, State::Failed | State::Interrupted),
                "请先核对原投递 / Resolve original delivery before retry"
            );
            let delivering:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE mission=? AND task=? AND state='delivering')",[key,task],|r|r.get(0))?;
            ensure!(!delivering, "正在投递，请稍候 / Delivery in progress");
            m.crew.member(next)?;
            if op == "reconnect" {
                let t = m.task(task)?;
                ensure!(
                    !t.owner.is_empty() && t.state != State::Queued,
                    "当前没有会话，需重试 / No session. Retry instead"
                );
                db.execute(
                    "UPDATE sessions SET checked=0,reconnect=1 WHERE owner=?",
                    [&t.owner],
                )?;
            } else if op == "bind" {
                let terminal = required(v, "terminal")?;
                ensure!(
                    terminal
                        .strip_prefix('t')
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
                    "仅支持本地终端 / Local terminals only"
                );
                let session = field(v, "session");
                ensure!(
                    session.is_empty() || uuid::Uuid::parse_str(session).is_ok(),
                    "会话 ID 必须是 UUID / Session ID must be a UUID"
                );
                let route = new_route(db, &m, task, next, terminal, session)?;
                cancel(db, key, Some(task))?;
                let t = m.task(task)?;
                t.next_stage(&stage);
                t.owner = route;
            } else {
                cancel(db, key, Some(task))?;
                let t = m.task(task)?;
                if op == "skip" {
                    t.block(State::Skipped, "人工跳过 / Skipped by user");
                } else {
                    if stage == "review" {
                        t.reviewer = next.to_string();
                    } else {
                        t.member = next.to_string();
                    }
                    ensure!(t.member != t.reviewer, "不能自审 / Self-review forbidden");
                    t.next_stage(&stage);
                }
            }
        }
        _ => bail!(
            "不支持此操作或当前状态不允许 / Unsupported operation or invalid transition ({op})"
        ),
    }
    save(db, &m)?;
    event(
        db,
        key,
        task,
        "",
        &format!("{op} {}", field(v, "member")),
        false,
    )?;
    Ok(json!({}))
}

fn cancel(db: &Connection, mission: &str, task: Option<&str>) -> Result<()> {
    db.execute("UPDATE messages SET state='cancelled' WHERE mission=?1 AND (?2 IS NULL OR task=?2) AND state IN ('pending','delivering','written','received','uncertain','failed','open')",params![mission,task])?;
    Ok(())
}

pub fn route(
    db: &Connection,
    m: &Mission,
    task: &str,
    from: &str,
    to: &str,
    body: &str,
    reply: &str,
) -> Result<()> {
    ensure!(
        to == "*" || m.crew.member(to).is_ok(),
        "收件人不存在 / Unknown recipient"
    );
    let mut sent = 0;
    for member in &m.crew.members {
        if (to == "*" && member.id == from) || (to != "*" && member.id != to) {
            continue;
        }
        let owner = if let Some(t) = m
            .tasks
            .iter()
            .filter(|t| t.active == member.id && !t.owner.is_empty() && t.state.running())
            .min_by_key(|t| t.id != task)
        {
            t.owner.clone()
        } else {
            new_route(db, m, task, &member.id, "", "")?
        };
        post(
            db,
            Post {
                mission: &m.id,
                task,
                owner: &owner,
                kind: "message",
                sender: from,
                recipient: &member.id,
                body,
                reply,
                state: "pending",
            },
        )?;
        sent += 1;
    }
    ensure!(sent > 0, "没有可用收件人 / No recipients");
    Ok(())
}

fn resolve(db: &Connection, v: &Value, op: &str) -> Result<Value> {
    let key = required(v, "message")?;
    let msg = message(db, key)?;
    let mission = field(&msg, "mission");
    let task = field(&msg, "task");
    let owner = field(&msg, "owner");
    let mut m = load(db, mission)?;
    let t = m.task(task)?;
    let state = field(&msg, "state");
    let kind = field(&msg, "kind");
    let mut response = json!({});
    if op == "answer" {
        ensure!(
            state == "open" && t.owner == owner && t.state == State::WaitingUser,
            "提问已处理或成员已更换 / Question closed or assignment changed"
        );
        let body = required(v, "body")?;
        let answer = post(
            db,
            Post {
                mission,
                task,
                owner,
                kind: "answer",
                sender: "user",
                recipient: &t.active,
                body,
                reply: key,
                state: "pending",
            },
        )?;
        db.execute("UPDATE messages SET state='answered' WHERE id=?", [key])?;
        t.block(t.waiting(), "");
        t.started = now();
        response = json!({"id":answer});
    } else {
        ensure!(
            matches!(state, "failed" | "uncertain"),
            "仅可处理失败或投递不明的消息 / Resolve only failed or uncertain deliveries"
        );
        let controls = kind != "message" && owner == t.owner;
        if op == "retry_message" {
            ensure!(!controls || !t.state.is_done(), "任务已结束 / Task closed");
            db.execute(
                "UPDATE messages SET state='pending',error='',tries=0,due=0 WHERE id=?",
                [key],
            )?;
            if controls {
                t.block(t.waiting(), "");
                t.started = now();
            }
        } else {
            db.execute("UPDATE messages SET state='cancelled' WHERE id=?", [key])?;
            if controls && !t.state.is_done() {
                t.block(State::Interrupted,"已停止投递，请检查后重试或跳过 / Delivery dismissed. Inspect before retrying or skipping");
            }
        }
        event(db, mission, task, key, op, false)?;
    }
    save(db, &m)?;
    Ok(response)
}
