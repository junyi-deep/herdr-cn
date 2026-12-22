use crate::{commands::route, model::*, store::*};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::{fs, path::Path};
use uuid::Uuid;

const MAX_REPORT: u64 = 256 * 1024;

pub fn validate_report(d: &Value) -> Result<()> {
    ensure!(
        d.to_string().len() as u64 <= MAX_REPORT,
        "回报过长 / Report exceeds 256 KiB"
    );
    let id = required(d, "id")?;
    // MCP keys include the whole member handle, which may be 64 CJK characters.
    ensure!(
        id.len() <= 128 || (d.get("mcp_team").is_some() && id.chars().count() <= 128),
        "ID too long"
    );
    Uuid::parse_str(required(d, "message")?)?;
    if let Some(session) = d["session"].as_str() {
        Uuid::parse_str(session)?;
    }
    match required(d, "kind")? {
        "processed" | "received" => return Ok(()),
        "message" => {
            required(d, "to")?;
        }
        "approve" | "result" => {
            required(d, "verification")?;
            if field(d, "kind") == "result" {
                required(d, "artifacts")?;
            }
        }
        "question" if d.get("questions").is_some() => {
            let data = crate::questions::checked(&d["questions"])?;
            ensure!(data[0]["question"] == d["body"], "Invalid question body");
        }
        "question" | "progress" | "error" | "changes" => {}
        _ => bail!("回报类型无效 / Unsupported report kind"),
    }
    required(d, "body")?;
    Ok(())
}

/// A durable spool is the ingress, reports.id is the idempotency boundary.
/// Remove a file only *after* committing both the inbox record and all projections.
pub fn import(db: &mut Connection, root: &Path) -> Result<()> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(root.join("spool"))? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file() && path.extension().is_some_and(|e| e == "json") {
            paths.push(path);
        }
    }
    paths.sort();
    for path in paths.into_iter().take(64) {
        let parsed = if fs::metadata(&path)?.len() <= MAX_REPORT {
            serde_json::from_slice::<Value>(&fs::read(&path)?).ok()
        } else {
            None
        };
        let Some(doc) = parsed.filter(|d| d["message"].is_string() && d["id"].is_string()) else {
            fs::rename(&path, path.with_extension("invalid"))?;
            bail!(
                "已隔离无效的回报文件 / Quarantined invalid report {}",
                path.display()
            );
        };
        let msg = field(&doc, "message");
        let key = field(&doc, "id");
        let mut tx = db.transaction()?;
        // Never let a misaddressed tool call insert a report or error event
        // in a different user's team, even when it knows a valid message ID.
        if doc.get("mcp_team").is_some()
            && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE id=? AND mission=? AND owner=?
                AND recipient=? AND kind='message' AND task=?)",
                params![
                    msg,
                    field(&doc, "mcp_team"),
                    field(&doc, "route"),
                    field(&doc, "member"),
                    TEAM_NOTE
                ],
                |r| r.get::<_, bool>(0),
            )?
        {
            tx.commit()?;
            fs::remove_file(path)?;
            continue;
        }
        // A surviving terminal can still call the reporter after its team
        // was deleted. Do not put those payloads back into the database.
        if tx.execute(
            "INSERT OR IGNORE INTO reports SELECT ?1,?2,?3,?4,''
             WHERE ?5 OR EXISTS (SELECT 1 FROM messages WHERE id=?2)",
            params![key, msg, now(), doc.to_string(), doc.get("route").is_none()],
        )? == 1
        {
            let mut savepoint = tx.savepoint()?;
            if let Err(error) = apply(&savepoint, &doc) {
                // A malformed or stale report is historical evidence. An I/O
                // failure is different: preserve the file and retry the transaction.
                if let Some(sql) = error.downcast_ref::<rusqlite::Error>()
                    && !matches!(sql, rusqlite::Error::QueryReturnedNoRows)
                {
                    return Err(error);
                }
                savepoint.rollback()?;
                savepoint.finish()?;
                let why = format!("{error:#}");
                tx.execute(
                    "UPDATE reports SET error=? WHERE id=? AND message=?",
                    params![why, key, msg],
                )?;
                if let Some((mission, task)) = tx
                    .query_row("SELECT mission,task FROM messages WHERE id=?", [msg], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })
                    .optional()?
                {
                    event(
                        &tx,
                        &mission,
                        &task,
                        msg,
                        &format!("回报未采纳 / Report rejected ({key}): {why}"),
                        true,
                    )?;
                }
            } else {
                savepoint.commit()?;
            }
        }
        tx.commit()?;
        fs::remove_file(path)?;
    }
    Ok(())
}

fn apply(db: &Connection, d: &Value) -> Result<()> {
    validate_report(d)?;
    let key = required(d, "message")?;
    let msg = message(db, key)?;
    let state = field(&msg, "state");
    ensure!(
        matches!(
            state,
            "delivering" | "written" | "received" | "processed" | "uncertain"
        ) || (state == "pending" && msg["attempt"].as_i64().is_some_and(|n| n > 0)),
        "投递未发生或已撤销 / Delivery not attempted or superseded"
    );
    let mission = required(&msg, "mission")?;
    let task = required(&msg, "task")?;
    let owner = required(&msg, "owner")?;
    let mut target = target(db, owner)?;
    let kind = required(d, "kind")?;
    let body = field(d, "body");
    let sender = required(&msg, "recipient")?;
    let note = field(&msg, "kind") == "message";
    let mut m = load(db, mission)?;
    if d.get("mcp_team").is_some() {
        ensure!(
            !m.space.is_empty()
                && m.id == required(d, "mcp_team")?
                && target.permission != crate::Permission::Inherit
                && note
                && matches!(kind, "message" | "question")
                && field(d, "to") != "*",
            "协作消息不属于当前小队 / Invalid team tool route"
        );
    }
    ensure!(
        target.ownership == owner
            && target.mission == mission
            && target.member.id == sender
            && m.crew.member(sender).is_ok(),
        "消息路由不匹配 / Report route mismatch"
    );
    if !m.space.is_empty() {
        crate::team_mode::active(db, &m.id)?;
        ensure!(
            !m.cancelled
                && task == TEAM_NOTE
                && target.task == TEAM_NOTE
                && (note || (field(&msg, "kind") == "initialize" && state == "processed"))
                && required(d, "route")? == owner
                && required(d, "member")? == sender,
            "角色会话不匹配 / Role session mismatch"
        );
        crate::teams::validate_route(db, &m, &target)?;
        ensure!(
            !crate::team_lifecycle::unavailable(db, &m, sender)?,
            "角色已离线 / Role is offline"
        );
    } else if !note {
        let t = m.task(task)?;
        ensure!(
            owner == t.owner && !t.state.is_done(),
            "成员已变更或任务已结束 / Stale assignment or closed task"
        );
        ensure!(
            key == t.dispatch || field(&msg, "kind") == "answer",
            "原派发已过期 / Superseded dispatch"
        );
    }
    let session = if target.member.agent == "codex" && d["session"].is_null() {
        field(d, "codex_session")
    } else {
        field(d, "session")
    };
    if !session.is_empty() {
        Uuid::parse_str(session)?;
        ensure!(
            target.session.is_empty() || target.session == session,
            "会话标识不符 / Session mismatch"
        );
        if target.session.is_empty() {
            target.session = session.into();
            db.execute(
                "UPDATE sessions SET target=? WHERE owner=?",
                params![serde_json::to_string(&target)?, owner],
            )?;
        }
    }
    if !m.space.is_empty() {
        // An explicit reply also verifies a previous uncertain write. Role
        // messages belong in the feed once, addressed to the actual recipient.
        db.execute(
            "UPDATE messages SET state='processed',error='' WHERE id=?",
            [key],
        )?;
        match kind {
            "received" | "processed" => return Ok(()),
            "message" => {
                let addr = required(d, "to")?;
                let to = addr.strip_prefix('@').unwrap_or(addr);
                ensure!(
                    to != sender && (to != "*" || addr == "*"),
                    "收件人无效 / Invalid recipient"
                );
                if to != "user" {
                    return route(db, &m, task, sender, to, body, key);
                }
            }
            "question" => return crate::questions::record(db, &msg, d),
            "progress" | "error" => {}
            _ => bail!("不支持的角色消息 / Invalid role message"),
        }
        post(
            db,
            Post {
                mission,
                task,
                owner,
                kind,
                sender,
                recipient: "user",
                body,
                reply: key,
                state: "recorded",
            },
        )?;
        return Ok(());
    }
    if matches!(kind, "received" | "processed") && (state == "processed" || state == kind) {
        return Ok(());
    }
    let processed = matches!(
        kind,
        "processed" | "result" | "changes" | "approve" | "error"
    ) || state == "processed";
    db.execute(
        "UPDATE messages SET state=?,error='' WHERE id=?",
        [if processed { "processed" } else { "received" }, key],
    )?;
    let evidence = if matches!(kind, "result" | "approve") {
        format!(
            "{body}\n产物 / Artifacts: {}\n验证 / Verification: {}",
            field(d, "artifacts"),
            field(d, "verification")
        )
    } else {
        body.to_owned()
    };
    let report = post(
        db,
        Post {
            mission,
            task,
            owner,
            kind,
            sender,
            recipient: "user",
            body: &evidence,
            reply: key,
            state: if kind == "question" {
                "open"
            } else {
                "recorded"
            },
        },
    )?;
    if kind == "message" {
        ensure!(!m.cancelled, "任务组已取消 / Mission cancelled");
        return route(db, &m, task, sender, required(d, "to")?, body, &report);
    }
    if note {
        ensure!(
            matches!(kind, "received" | "processed" | "progress"),
            "团队消息不能完成任务 / Notes cannot advance task state"
        );
        return Ok(());
    }
    let t = m.task(task)?;
    if t.state == State::WaitingUser {
        ensure!(
            matches!(kind, "received" | "processed" | "progress"),
            "请先回答待处理问题 / Answer open question first"
        );
        return Ok(());
    }
    if t.stage == "review" {
        t.block(State::WaitingReview, "");
    } else {
        t.block(State::Running, "");
    }
    if matches!(
        kind,
        "question" | "result" | "approve" | "changes" | "error"
    ) {
        let unanswered:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE owner=? AND kind='answer' AND state NOT IN ('received','processed','cancelled'))",[owner],|r|r.get(0))?;
        ensure!(
            !unanswered,
            "回复仍未确认 / Acknowledge answer before proceeding"
        );
    }
    match kind {
        "question" => t.block(State::WaitingUser, body),
        "result" | "approve" | "changes" | "error" => {
            db.execute("UPDATE messages SET state='processed',error='' WHERE owner=? AND kind IN ('answer','dispatch','review') AND state IN ('received','written','uncertain')",[owner])?;
            match kind {
                "result" if t.stage == "work" => {
                    t.result = body.into();
                    t.artifacts = required(d, "artifacts")?.into();
                    t.verification = required(d, "verification")?.into();
                    if t.reviewer.is_empty() {
                        t.state = State::Completed;
                    } else {
                        t.next_stage("review");
                    }
                }
                "approve" if t.stage == "review" => {
                    t.state = State::Completed;
                    t.feedback = evidence;
                }
                "changes" if t.stage == "review" => {
                    t.feedback = body.into();
                    t.next_stage("work");
                }
                "error" => t.block(State::Failed, body),
                _ => bail!("回报与任务阶段不符 / Report does not match stage"),
            }
        }
        _ => {}
    }
    save(db, &m).context("记录回报失败 / Failed to save report")
}
