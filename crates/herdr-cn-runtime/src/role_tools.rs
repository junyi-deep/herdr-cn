//! MCP sees only the active sidecar's team, with an explicit projection.
//! The route selected at launch is never taken from tool arguments.
use crate::{
    Permission, Target,
    model::{Mission, field, required},
    store::{Store, load},
    team_lifecycle, team_mode, teams,
};
use anyhow::{Result, ensure};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    hash::{BuildHasher, RandomState},
    sync::LazyLock,
};

pub(super) fn allowed(v: &Value, names: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|obj| obj.keys().all(|k| names.contains(&k.as_str())))
}

fn session(db: &Connection, t: &Target) -> Result<(String, bool)> {
    Ok(db.query_row(
        "SELECT status,checked>0 FROM sessions WHERE owner=?",
        [&t.ownership],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

fn live(status: &str) -> bool {
    matches!(
        status,
        "idle"
            | "done"
            | "working"
            | "running"
            | "unreported"
            | "blocked"
            | "waiting_permission"
            | "waiting_input"
            | "waiting_auth"
            | "waiting_startup"
    )
}

fn caller(s: &Store, req: &Value) -> Result<Mission> {
    ensure!(
        !s.updating
            && !s.switching
            && allowed(
                req,
                &["team", "owner", "member", "role_tool", "arguments", "wait"]
            )
    );
    let team = required(req, "team")?;
    team_mode::active(&s.db, team)?;
    let m = load(&s.db, team)?;
    let t = teams::current(&s.db, &m, required(req, "member")?)?;
    let (status, checked) = session(&s.db, &t)?;
    ensure!(
        req["team"] == m.id
            && req["member"] == t.member.id
            && req["owner"] == t.ownership
            && matches!(t.permission, Permission::Collaboration | Permission::Full)
            && matches!(t.member.agent.as_str(), "claude" | "codex")
            && crate::is_local_terminal(&t.terminal)
            && checked
            && live(&status)
    );
    Ok(m)
}

// Opaque, process-local optimistic concurrency token. It is not a credential.
// Exclude transient activity so a tool's own turn does not invalidate its read.
fn revision(t: &Target) -> String {
    static KEYS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let p = &t.member;
    format!(
        "{:016x}",
        KEYS.hash_one((
            &t.mission,
            &t.ownership,
            &t.terminal,
            &t.session,
            t.permission as u8,
            &p.id,
            &p.agent,
            &p.display_name,
            &p.avatar,
            &p.duty,
            &p.role,
            &p.prompt
        ))
    )
}

fn profile(db: &Connection, m: &Mission, member: &str) -> Result<Value> {
    let t = teams::current(db, m, member)?;
    let (status, checked) = session(db, &t)?;
    let status = if live(&status) && !checked {
        "initializing"
    } else {
        match team_lifecycle::display(&status) {
            s if live(s) => s,
            s @ ("offline" | "exited" | "failed" | "initializing" | "disconnected"
            | "uncertain" | "error") => s,
            _ => "unavailable",
        }
    };
    let p = &t.member;
    Ok(
        json!({"member":p.id,"display_name":p.display_name,"role":p.role,"agent":p.agent,
              "prompt":p.prompt,"status":status,"revision":revision(&t)}),
    )
}

pub(super) fn list(s: &Store, req: &Value) -> Result<Value> {
    let m = caller(s, req)?;
    let args = &req["arguments"];
    ensure!(req["role_tool"] == "list_roles" && allowed(args, &["member"]));
    let roles = if args.get("member").is_some() {
        vec![profile(&s.db, &m, field(args, "member"))?]
    } else {
        m.crew
            .members
            .iter()
            .map(|p| profile(&s.db, &m, &p.id))
            .collect::<Result<Vec<_>>>()?
    };
    Ok(json!({"roles":roles}))
}

const EDITABLE: &[&str] = &["display_name", "role", "prompt"];

pub(super) fn proposal(s: &Store, req: &Value) -> Result<Value> {
    let m = caller(s, req)?;
    let args = &req["arguments"];
    ensure!(
        req["role_tool"] == "update_role"
            && allowed(
                args,
                &["member", "revision", "display_name", "role", "prompt"]
            )
    );
    let member = field(args, "member");
    let target = teams::current(&s.db, &m, member)?;
    ensure!(args["revision"] == revision(&target));
    let mut before = json!({});
    let mut after = json!({});
    for &key in EDITABLE {
        let Some(value) = args.get(key) else { continue };
        let value = value
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Expected text"))?;
        let (old, limit) = match key {
            "display_name" => (&target.member.display_name, 64),
            "role" => (&target.member.role, 128),
            _ => (&target.member.prompt, 8192),
        };
        ensure!(
            value.chars().count() <= limit
                && (key == "prompt" || !value.chars().any(char::is_control))
        );
        let next = if key == "prompt" { value } else { value.trim() };
        ensure!((key == "prompt" && next.is_empty()) || crate::questions::text_ok(next, limit * 4));
        if old != next {
            before[key] = json!(old);
            after[key] = json!(next);
        }
    }
    ensure!(after != json!({}));
    Ok(
        json!({"kind":"role_update","member":req["member"],"owner":req["owner"],
              "target":member,"before":before,"after":after}),
    )
}

// Recompute the exact proposal under the store lock. Never take a profile
// patch, permissions or launch settings from the approval response.
pub(super) fn apply(s: &mut Store, req: &Value) -> Result<Value> {
    let proposal = proposal(s, req)?;
    let tx = s.db.transaction()?;
    let m = load(&tx, field(req, "team"))?;
    let member = field(&proposal, "target");
    let target = teams::current(&tx, &m, member)?;
    let mut change = json!({"op":"team_edit","id":m.id,"space":m.space,"project":m.project,
        "expected_crew":m.crew,"owner":target.ownership,"member":member});
    for &key in EDITABLE {
        if let Some(value) = proposal["after"].get(key) {
            change[key] = value.clone();
        }
    }
    ensure!(teams::mutate(&tx, &change)?["replaced"] == false);
    let actor = field(req, "member");
    let description = EDITABLE
        .iter()
        .filter(|&&k| proposal["after"].get(k).is_some())
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    crate::store::event(
        &tx,
        &m.id,
        crate::store::TEAM_NOTE,
        "",
        &format!(
            "@{actor} 经确认更新了 @{member} 的角色资料（{description}） / @{actor} updated @{member} with approval ({description})"
        ),
        false,
    )?;
    let updated = profile(&tx, &load(&tx, &m.id)?, member)?;
    tx.commit()?;
    Ok(json!({"updated":true,"role":updated}))
}
