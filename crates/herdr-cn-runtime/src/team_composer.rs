//! Input which requires explicit recipients and a second user action.
//! Only the dedicated native kind may bypass team_prompt. A string in chat,
//! report, filename or model output cannot promote itself to a CLI command.
use crate::{
    commands::route,
    model::{Mission, field, required},
    store::{Post, TEAM_NOTE, post},
    team_lifecycle, teams,
};
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use serde_json::Value;
use std::{collections::HashSet, path::Path};

pub(crate) fn native(text: &str) -> bool {
    matches!(text, "/compact" | "/status")
}

fn file_message(req: &Value) -> Result<String> {
    let paths: Vec<String> = serde_json::from_value(req["attachments"].clone())?;
    ensure!(
        (1..=8).contains(&paths.len()),
        "请选择 1–8 个文件 / Choose 1–8 files"
    );
    let mut seen = HashSet::new();
    let mut body = field(req, "body").trim().to_owned();
    if !body.is_empty() {
        body.push_str("\n\n");
    }
    body.push_str("本地附件 / Local attachments (paths only):");
    for path in &paths {
        let p = Path::new(path);
        ensure!(
            p.is_absolute()
                && !path.chars().any(char::is_control)
                && seen.insert(path)
                && (!cfg!(windows) || (!path.starts_with(['/', '\\']) && !path[2..].contains(':')))
                && p.symlink_metadata().is_ok_and(|m| m.is_file()),
            "附件必须是可用的本机文件 / Choose existing local files"
        );
        body.push_str("\n- ");
        body.push_str(path);
    }
    Ok(body)
}

pub(super) fn submit(
    db: &Connection,
    m: &Mission,
    req: &Value,
    group: &str,
    recipients: &[String],
) -> Result<()> {
    let routes = req["reviewed_routes"]
        .as_array()
        .context("请核对角色 / Review recipients")?;
    ensure!(
        req["confirmed"] == true
            && !required(req, "operation_id")?.is_empty()
            && routes.len() == recipients.len(),
        "请核对目标角色并确认 / Review and confirm recipients"
    );
    let command = req.get("native_command").is_some();
    let body = if command {
        let text = field(req, "native_command");
        ensure!(
            native(text) && req.get("attachments").is_none() && req.get("body").is_none(),
            "不支持该命令或附加内容 / Unsupported command or extra content"
        );
        text.to_owned()
    } else {
        file_message(req)?
    };
    let mut seen = HashSet::new();
    for (member, reviewed) in recipients.iter().zip(routes) {
        ensure!(
            member != "*" && seen.insert(member),
            "请明确选择角色 / Choose specific roles"
        );
        let t = teams::current(db, m, member)?;
        ensure!(
            reviewed["member"] == *member
                && reviewed["owner"] == t.ownership
                && reviewed["terminal"] == t.terminal
                && !t.terminal.is_empty()
                && matches!(t.member.agent.as_str(), "claude" | "codex"),
            "角色会话已变更，请重新选择 / Role session changed"
        );
        let status: String = db.query_row(
            "SELECT status FROM sessions WHERE owner=? AND checked>0",
            [&t.ownership],
            |r| r.get(0),
        )?;
        ensure!(
            team_lifecycle::ready(&status),
            "请等待角色上线 / Wait for the role to connect"
        );
        if command {
            ensure!(
                matches!(status.as_str(), "idle" | "done"),
                "请先等待角色空闲 / Wait for an idle role"
            );
            team_lifecycle::no_pending(db, &t.ownership)?;
            post(
                db,
                Post {
                    mission: &m.id,
                    task: TEAM_NOTE,
                    owner: &t.ownership,
                    kind: "native",
                    sender: "user",
                    recipient: member,
                    body: &body,
                    reply: group,
                    state: "pending",
                },
            )?;
        } else {
            route(db, m, TEAM_NOTE, "user", member, &body, group)?;
        }
    }
    Ok(())
}
