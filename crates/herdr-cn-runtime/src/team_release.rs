//! Optional release before deletion. Keep the durable deletion record free of
//! role details, and use the same reviewed stop intent as an individual close.
use crate::{
    Runtime, STOPPED, Store, Target, bridge, diagnostic,
    model::{Mission, field, id, required},
    sidebar, team_lifecycle, teams,
};
use anyhow::{Result, ensure};
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

const CHANGED: &str = "小队或角色状态已变更，请重新核对 / Team or role status changed";

#[path = "team_conversion.rs"]
mod conversion;

fn roster(store: &Store, req: &Value) -> Result<Vec<Value>> {
    let snapshot = sidebar::teams(store, req)?;
    let team = snapshot["teams"]
        .as_array()
        .and_then(|list| list.iter().find(|t| t["id"] == req["id"]))
        .ok_or_else(|| anyhow::anyhow!(CHANGED))?;
    ensure!(team["name"] == req["release"]["name"], CHANGED);
    reviewed_roles(team)
}

fn reviewed_roles(team: &Value) -> Result<Vec<Value>> {
    let roles = team["roles"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!(CHANGED))?;
    Ok(roles.iter().map(|r| {
        json!({"member":r["member"],"owner":r["owner"],"terminal":r["terminal"],"status":r["status"]})
    }).collect())
}

fn plan(store: &mut Store, req: &Value) -> Result<(Vec<Value>, Vec<Value>)> {
    let mut m = teams::scoped(&store.db, req)?;
    let mut after = roster(store, req)?;
    let review = &req["release"];
    let mut expected = teams::deletion_request(&m);
    expected["release"] = review.clone();
    ensure!(
        !store.updating && req == &expected && review["roles"].as_array() == Some(&after),
        CHANGED
    );
    let tools = teams::tool_owners(&store.db, &m.id)?;
    let only_tools = review["tools_only"] == true;
    ensure!(
        if tools.is_empty() {
            review.get("tool_owners").is_none() && !only_tools
        } else {
            review["tool_owners"] == json!(tools)
                && review["tools_only"].is_boolean()
                && tools
                    .iter()
                    .all(|owner| after.iter().any(|r| r["owner"] == *owner))
        },
        CHANGED
    );
    let stops = plan_roles(
        store,
        &mut m,
        &mut after,
        review["confirm_idle"] == true,
        only_tools.then_some(&tools),
    )?;
    ensure!(!stops.is_empty(), CHANGED);
    Ok((stops, after))
}

fn plan_roles(
    store: &mut Store,
    m: &mut Mission,
    after: &mut [Value],
    confirm_idle: bool,
    only: Option<&[String]>,
) -> Result<Vec<Value>> {
    let mut stops = Vec::new();
    for role in after {
        if team_lifecycle::stopped(role["status"].as_str().unwrap_or_default())
            || only.is_some_and(|owners| !owners.iter().any(|owner| role["owner"] == *owner))
        {
            continue;
        }
        ensure!(!bridge::pending(store, &role["owner"]), CHANGED);
        let t = teams::current(&store.db, m, role["member"].as_str().unwrap_or_default())?;
        ensure!(
            role["terminal"] == t.terminal && t.ownership == role["owner"] && !t.bound,
            CHANGED
        );
        let stop = json!({"op":"team_close","id":m.id,"space":m.space,"project":m.project,
            "member":role["member"],"owner":role["owner"],"operation_id":id(),"terminal":t.terminal,
            "expected_status":role["status"],
            "confirm_idle":role["status"]=="unreported" && confirm_idle});
        stops.push(stop);
        role["status"] = json!("offline");
        role["terminal"] = json!("");
    }
    // Run the ordinary close guards for the whole roster before touching any
    // terminal. Each actual stop checks again and commits its own intent.
    let tx = store.db.transaction()?;
    for stop in &stops {
        ensure!(
            team_lifecycle::mutate(&tx, m, stop)?["stopping"] == "closing",
            CHANGED
        );
    }
    tx.rollback()?;
    Ok(stops)
}

// A category can include many workspaces, each with teams from several
// project roots. Check the complete set, even for folded or filtered rows.
fn verify_workspace_teams(store: &Store, spaces: &[String], reviewed: &[Value]) -> Result<()> {
    ensure!(!store.updating && !spaces.is_empty(), CHANGED);
    let mut expected = HashMap::new();
    for team in reviewed {
        ensure!(
            expected.insert(required(team, "id")?, team).is_none(),
            CHANGED
        );
    }
    let mut seen = HashSet::new();
    let mut terminals = HashSet::new();
    for space in spaces {
        ensure!(
            !space.is_empty() && space.trim() == space && seen.insert(space),
            CHANGED
        );
        ensure!(!crate::team_mode::workspace(&store.db, space)?, crate::team_mode::PAUSED);
        let snapshot = sidebar::teams(store, &json!({"space":space}))?;
        for team in snapshot["teams"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!(CHANGED))?
        {
            let review = expected
                .remove(required(team, "id")?)
                .ok_or_else(|| anyhow::anyhow!(CHANGED))?;
            let roles = reviewed_roles(team)?;
            ensure!(
                *review
                    == json!({"id":team["id"],"name":team["name"],"space":space,
                "project":team["project"],"roles":roles}),
                CHANGED
            );
            let mission = teams::scoped(&store.db, team)?;
            for role in roles {
                ensure!(!bridge::pending(store, &role["owner"]), CHANGED);
                if team_lifecycle::stopped(field(&role, "status")) {
                    let target = teams::current(&store.db, &mission, required(&role, "member")?)?;
                    ensure!(target.ownership == role["owner"], CHANGED);
                    team_lifecycle::no_pending(&store.db, &target.ownership)?;
                } else {
                    let terminal = field(&role, "terminal");
                    ensure!(
                        crate::is_local_terminal(terminal) && terminals.insert(terminal.to_owned()),
                        "请等待角色空闲并核对终端 / Wait for an idle verified role"
                    );
                }
            }
        }
    }
    ensure!(expected.is_empty(), CHANGED);
    Ok(())
}

fn delete_reviewed(store: &mut Store, spaces: &[String], teams: &[Value]) -> Result<()> {
    verify_workspace_teams(store, spaces, teams)?;
    let tx = store.db.transaction()?;
    for team in teams {
        // Reuse single-team deletion and its minimal tombstone. The batch
        // never persists a copy of a roster or a list of terminal IDs.
        let req = teams::deletion_request(&teams::scoped(&tx, team)?);
        let result = teams::mutate(&tx, &req)?;
        tx.execute(
            "INSERT INTO operations VALUES(?,?,?)",
            params![
                field(&req, "operation_id"),
                req.to_string(),
                result.to_string()
            ],
        )?;
    }
    for space in spaces {
        tx.execute("DELETE FROM workspace_permissions WHERE space=?", [space])?;
    }
    tx.commit()?;
    for team in teams {
        store.role_poll.forget(field(team, "id"));
    }
    Ok(())
}

impl Runtime {
    fn stop_reviewed(
        &self,
        stops: Vec<Value>,
        mut stop: impl FnMut(&Target, &str) -> Result<(), String>,
    ) -> Result<(), String> {
        for close in stops {
            let terminal = close["terminal"].clone();
            self.request_stop(close, |t, status| {
                if terminal != t.terminal {
                    return Err(CHANGED.into());
                }
                stop(t, status)
            })?;
        }
        Ok(())
    }

    /// The host confirms the entire workspace selection, including all
    /// projects. It must verify and stop only the reviewed live terminals.
    /// External calls run unlocked. A failed or ambiguous stop is never retried.
    pub fn delete_workspace_teams(
        &self,
        spaces: &[String],
        reviewed: &[Value],
        confirm_idle: bool,
        stop: impl FnMut(&Target, &str) -> Result<(), String>,
        before_commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let shared = &self.0.shared;
        let mut after = reviewed.to_vec();
        let mut stops = Vec::new();
        {
            let mut guard = shared.lock()?;
            let store = guard.as_mut().ok_or(STOPPED)?;
            if shared.stop.load(Ordering::Acquire) {
                return Err(STOPPED.into());
            }
            verify_workspace_teams(store, spaces, &after).map_err(diagnostic)?;
            for team in &mut after {
                let mut m = teams::scoped(&store.db, team).map_err(diagnostic)?;
                let roles = team["roles"].as_array_mut().ok_or(CHANGED)?;
                stops.extend(
                    plan_roles(store, &mut m, roles, confirm_idle, None).map_err(diagnostic)?,
                );
            }
        }
        if !stops.is_empty() {
            self.stop_reviewed(stops, stop)?;
            // Another window can edit the teams during a Core call. Recheck
            // before asking the host to stop independent workspace terminals.
            let guard = shared.lock()?;
            verify_workspace_teams(guard.as_ref().ok_or(STOPPED)?, spaces, &after)
                .map_err(diagnostic)?;
        }
        if shared.stop.load(Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        before_commit()?;
        let mut guard = shared.lock()?;
        if shared.stop.load(Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        delete_reviewed(guard.as_mut().ok_or(STOPPED)?, spaces, &after).map_err(diagnostic)?;
        shared.changed();
        self.0.worker.unpark();
        Ok(())
    }

    pub fn delete_releasing_roles(
        &self,
        mut req: Value,
        stop: impl FnMut(&Target, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        // Conversion has a separate host-only preflight and resume protocol.
        // Never downgrade a conversion into a plain stop-and-delete.
        if req["release"].get("convert").is_some() {
            return Err(CHANGED.into());
        }
        let shared = &self.0.shared;
        let (stops, after) = {
            let mut guard = shared.lock()?;
            plan(guard.as_mut().ok_or(STOPPED)?, &req).map_err(diagnostic)?
        };
        self.stop_reviewed(stops, stop)?;
        // Another window can edit the team between Core calls. Commit only
        // if the selected owners stopped and all retained routes still match.
        let mut guard = shared.lock()?;
        let store = guard.as_mut().ok_or(STOPPED)?;
        if shared.stop.load(Ordering::Acquire) || roster(store, &req).map_err(diagnostic)? != after
        {
            return Err(CHANGED.into());
        }
        req.as_object_mut().unwrap().remove("release");
        let result = store.request(&req).map_err(diagnostic)?;
        shared.changed();
        self.0.worker.unpark();
        Ok(result)
    }
}
