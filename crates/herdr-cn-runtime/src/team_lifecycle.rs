//! Role lifecycle. Commit the stop intent before leaving the SQL lock. A lost
//! outcome is reconciled by probing the original route, never by killing again.
use crate::{
    Runtime, STOPPED, Target, commands::check_members, diagnostic, model::*,
    permission_restart::Phase, store::*, team_layout, teams,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

pub fn ready(status: &str) -> bool {
    !matches!(
        status,
        "" | "initializing" | "disconnected" | "uncertain" | "stopping" | "closing"
    ) && !stopped(status)
}
pub fn stopped(status: &str) -> bool {
    matches!(status, "failed" | "exited" | "offline" | "closed")
}
pub fn display(status: &str) -> &str {
    if status == "closed" {
        "offline"
    } else {
        status
    }
}

pub fn unavailable(db: &Connection, m: &Mission, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS (SELECT 1 FROM sessions WHERE mission=? AND task=? AND member=?
          AND status IN ('offline','closed','exited','stopping','closing'))",
        params![m.id, TEAM_NOTE, id],
        |r| r.get(0),
    )?)
}

pub fn no_stops(db: &Connection, mission: Option<&str>) -> Result<()> {
    ensure!(
        !db.query_row(
            "SELECT EXISTS (SELECT 1 FROM sessions WHERE task=?1 AND (?2 IS NULL OR mission=?2)
         AND status IN ('stopping','closing'))",
            params![TEAM_NOTE, mission],
            |r| r.get::<_, bool>(0)
        )?,
        "请等待角色退出 / Wait for role shutdown"
    );
    Ok(())
}

fn reviewed(db: &Connection, t: &Target, req: &Value) -> Result<(String, bool)> {
    let (status, checked): (String, bool) = db.query_row(
        "SELECT status, checked>0 FROM sessions WHERE owner=?",
        [&t.ownership],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    ensure!(
        req["owner"] == t.ownership
            && req["member"] == t.member.id
            && req["expected_status"] == display(&status),
        "角色或状态已变更，请刷新 / Role or status changed"
    );
    Ok((status, checked))
}

/// A fork's parent identifies the initial source, never the role itself.
/// A failed launch keeps its requested source even without a terminal.
pub fn relaunch_source(t: &Target, req: &Value) -> Result<Option<crate::SessionSource>> {
    use crate::{SessionSource, SourceMode};
    ensure!(
        req.get("sources").is_none(),
        "请使用原角色会话 / Unexpected source override"
    );
    if !t.session.is_empty() {
        let id = uuid::Uuid::parse_str(&t.session)?;
        ensure!(
            !id.is_nil()
                && t.source
                    .as_ref()
                    .is_none_or(|source| uuid::Uuid::parse_str(&source.id)
                        .is_ok_and(|parent| (source.mode == SourceMode::Resume) == (parent == id))),
            "角色会话来源不匹配 / Role session source mismatch"
        );
        return Ok(Some(SessionSource {
            mode: SourceMode::Resume,
            id: id.to_string(),
        }));
    }
    if t.terminal.is_empty()
        || t.source
            .as_ref()
            .is_some_and(|s| s.mode == SourceMode::Resume)
    {
        return Ok(t.source.clone());
    }
    ensure!(
        req["confirm_new"] == true,
        "无法确认原会话 ID，请确认新建空会话 / Confirm a new conversation without prior history"
    );
    Ok(None)
}

pub fn check_online(db: &Connection, t: &Target, req: &Value) -> Result<()> {
    let (status, _) = reviewed(db, t, req)?;
    ensure!(
        stopped(&status),
        "尚未确认退出 / Role is not confirmed stopped"
    );
    // A reviewed batch never opts in to losing a conversation. The separate
    // single-role dialog may explicitly confirm a fresh start when necessary.
    if let Some(session) = req.get("expected_session") {
        ensure!(
            session == &t.session && req["confirm_new"] != true,
            "原会话已变更，请重新核对 / Original session changed. Review again."
        );
    }
    Ok(())
}

// A permission change must not wake an offline role or create a conversation
// for a failed Claude launch. Its original (possibly absent) source stays put.
pub fn set_offline_permission(
    db: &Connection,
    t: &mut Target,
    req: &Value,
    mode: crate::Permission,
) -> Result<bool> {
    let offline: bool = db.query_row(
        "SELECT status IN ('offline','closed') OR (status='failed' AND ?)
           FROM sessions WHERE owner=?",
        params![
            t.member.agent == "claude" && t.terminal.is_empty() && t.session.is_empty(),
            t.ownership
        ],
        |row| row.get(0),
    )?;
    if offline {
        reviewed(db, t, req)?;
        crate::check_permission_args(&t.member, mode).map_err(anyhow::Error::msg)?;
        t.permission = mode;
        db.execute(
            "UPDATE sessions SET target=? WHERE owner=?",
            params![serde_json::to_string(t)?, t.ownership],
        )?;
    }
    Ok(offline)
}

pub(crate) fn no_pending(db: &Connection, owner: &str) -> Result<()> {
    ensure!(
        !db.query_row(
            "SELECT EXISTS (SELECT 1 FROM messages WHERE owner=? AND
          (state IN ('pending','delivering','written','received','uncertain')
           OR (kind='team_question' AND state='open')))",
            [owner],
            |r| r.get::<_, bool>(0)
        )?,
        "请先处理该角色的未完成消息或问题 / Resolve pending deliveries and questions first"
    );
    Ok(())
}

pub fn mutate(db: &Connection, m: &mut Mission, req: &Value) -> Result<Value> {
    let op = required(req, "op")?;
    if op == "team_rename" {
        let name = required(req, "name")?;
        ensure!(
            req["expected_name"] == m.goal && team_layout::valid_name(field(req, "name")),
            "队名已变更或名称无效 / Check current and new team names"
        );
        m.goal = name.into();
        save(db, m)?;
        return Ok(json!({"id":m.id,"name":m.goal}));
    }
    let member = required(req, "member")?;
    let t = teams::current(db, m, member)?;
    ensure!(req["id"] == t.mission, "小队已变更 / Team changed");
    let (status, checked) = reviewed(db, &t, req)?;
    no_pending(db, &t.ownership)?;
    if op == "team_remove" {
        ensure!(
            stopped(&status),
            "请先下线角色 / Take the role offline first"
        );
        check_members(m, req)?;
        team_layout::check(m, req)?;
        m.crew.members.retain(|role| role.id != member);
        m.role_permissions.remove(member);
        team_layout::remove(m, member)?;
        save(db, m)?;
        db.execute(
            "UPDATE sessions SET status='retired', checked=0 WHERE owner=?",
            [&t.ownership],
        )?;
        event(
            db,
            &m.id,
            TEAM_NOTE,
            "",
            &format!("@{member} 已移除 / Role removed"),
            false,
        )?;
    } else if op == "team_close" && stopped(&status) {
        db.execute(
            "UPDATE sessions SET status='closed', checked=0 WHERE owner=?",
            [&t.ownership],
        )?;
    } else {
        required(req, "operation_id")?;
        ensure!(
            checked
                && status == teams::expected_status(req)
                && crate::is_local_terminal(&t.terminal),
            "请等待角色空闲并核对终端 / Wait for an idle verified role"
        );
        let stopping = if op == "team_close" {
            "closing"
        } else {
            "stopping"
        };
        db.execute(
            "UPDATE sessions SET status=?, checked=0 WHERE owner=?",
            params![stopping, t.ownership],
        )?;
        return Ok(json!({"id":m.id,"stopping":stopping}));
    }
    Ok(json!({"id":m.id}))
}

// This path is never selected by request JSON. The caller has reviewed one
// team and must check this precise route again outside the transaction.
pub(crate) fn prepare_force_close(db: &Connection, req: &Value) -> Result<Value> {
    required(req, "operation_id")?;
    ensure!(
        req["op"] == "team_close" && req["confirmed"] == true,
        "请确认中断角色任务 / Confirm interruption of role tasks"
    );
    let m = teams::scoped(db, req)?;
    let t = teams::current(db, &m, required(req, "member")?)?;
    let (status, checked) = reviewed(db, &t, req)?;
    ensure!(
        checked
            && ready(&status)
            && req["id"] == m.id
            && req["space"] == m.space
            && crate::is_local_terminal(&t.terminal)
            && req["expected_terminal"] == t.terminal
            && !t.session.is_empty()
            && req["expected_session"] == t.session,
        "角色终端或会话已变更 / Role terminal or session changed"
    );
    // Check the UUID and fork/parent relationship before changing any state.
    relaunch_source(&t, req)?;
    // A transport write already in flight might still reach the terminal.
    // Do not race it or manufacture a receipt after the process is gone.
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE owner=? AND state='delivering')",
            [&t.ownership],
            |row| row.get::<_, bool>(0)
        )?,
        "正在投递，请稍后重试 / Delivery in progress. Retry shortly."
    );
    db.execute(
        "UPDATE messages SET state='cancelled' WHERE owner=?
         AND (state='pending' OR (kind='team_question' AND state='open'))",
        [&t.ownership],
    )?;
    db.execute(
        "UPDATE messages SET state='uncertain' WHERE owner=? AND state IN ('written','received')",
        [&t.ownership],
    )?;
    db.execute(
        "UPDATE sessions SET status='closing',checked=0 WHERE owner=?",
        [&t.ownership],
    )?;
    Ok(json!({"id":m.id,"stopping":"closing"}))
}

pub(crate) fn complete(db: &mut Connection, req: &Value, stopping: &str, ok: bool) -> Result<Value> {
    let tx = db.transaction()?;
    let status = match (ok, stopping) {
        (false, _) => "disconnected",
        (true, "closing") => "closed",
        _ => "offline",
    };
    ensure!(
        tx.execute(
            "UPDATE sessions SET status=?,checked=0
        WHERE owner=? AND status=? AND mission=? AND member=? AND task=?",
            params![
                status,
                field(req, "owner"),
                stopping,
                field(req, "id"),
                field(req, "member"),
                TEAM_NOTE
            ]
        )? == 1,
        "角色会话已变更 / Session changed"
    );
    let result = json!({"id":req["id"]});
    if ok {
        ensure!(
            tx.execute(
                "UPDATE operations SET result=? WHERE id=?",
                params![result.to_string(), field(req, "operation_id")]
            )? == 1,
            "Missing stop intent"
        );
    }
    tx.commit()?;
    Ok(result)
}

impl Runtime {
    /// The host must recheck the original route and exact idle status, stop
    /// that local terminal only, and return success only after confirmed exit.
    pub fn request_stop(
        &self,
        req: Value,
        stop: impl FnOnce(&Target, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        if !matches!(req["op"].as_str(), Some("team_offline" | "team_close")) {
            return Err("操作无效 / Invalid stop operation".into());
        }
        self.stop_role(req, Phase::Normal, stop)
    }

    /// One role in a confirmed batch. The host must match the live Core,
    /// terminal, labels, session and observed state before interrupting work.
    /// Completion requires a confirmed exit. Never retry a lost kill receipt.
    pub fn request_force_close(
        &self,
        req: Value,
        stop: impl FnOnce(&Target, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        if req["op"] != "team_close" || req["confirmed"] != true {
            return Err("请确认中断角色任务 / Confirm interruption of role tasks".into());
        }
        self.stop_role(req, Phase::ForceClose, stop)
    }

    fn stop_role(
        &self,
        req: Value,
        phase: Phase<'_>,
        stop: impl FnOnce(&Target, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        let shared = &self.0.shared;
        let mut guard = shared.lock()?;
        if shared.stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        let store = guard.as_mut().ok_or(STOPPED)?;
        let result = store.request_phase(&req, phase).map_err(diagnostic)?;
        shared.changed();
        let Some(stopping) = result["stopping"].as_str() else {
            return Ok(result);
        };
        let t = target(&store.db, field(&req, "owner")).map_err(diagnostic)?;
        drop(guard);
        let outcome = stop(&t, field(&req, "expected_status"));
        let mut guard = shared.lock()?;
        let db = &mut guard.as_mut().ok_or(STOPPED)?.db;
        let result = complete(db, &req, stopping, outcome.is_ok()).map_err(diagnostic)?;
        shared.changed();
        self.0.worker.unpark();
        outcome.map(|()| result)
    }
}
