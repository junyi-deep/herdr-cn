//! Optional release before deletion. Keep the durable deletion record free of
//! role details, and use the same reviewed stop intent as an individual close.
use crate::{
    Runtime, STOPPED, Store, Target, bridge, diagnostic, model::id, sidebar, team_lifecycle, teams,
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

const CHANGED: &str = "小队或角色状态已变更，请重新核对 / Team or role status changed";

fn roster(store: &Store, req: &Value) -> Result<Vec<Value>> {
    let snapshot = sidebar::teams(store, req)?;
    let team = snapshot["teams"]
        .as_array()
        .and_then(|list| list.iter().find(|t| t["id"] == req["id"]))
        .ok_or_else(|| anyhow::anyhow!(CHANGED))?;
    ensure!(team["name"] == req["release"]["name"], CHANGED);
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
    let mut stops = Vec::new();
    for role in &mut after {
        if team_lifecycle::stopped(role["status"].as_str().unwrap_or_default()) {
            continue;
        }
        ensure!(!bridge::pending(store, &role["owner"]), CHANGED);
        let t = teams::current(&store.db, &m, role["member"].as_str().unwrap_or_default())?;
        ensure!(
            role["terminal"] == t.terminal && t.ownership == role["owner"] && !t.bound,
            CHANGED
        );
        let stop = json!({"op":"team_close","id":m.id,"space":m.space,"project":m.project,
            "member":role["member"],"owner":role["owner"],"operation_id":id(),"terminal":t.terminal,
            "expected_status":role["status"],
            "confirm_idle":role["status"]=="unreported" && review["confirm_idle"]==true});
        stops.push(stop);
        role["status"] = json!("offline");
        role["terminal"] = json!("");
    }
    ensure!(!stops.is_empty(), CHANGED);
    // Run the ordinary close guards for the whole roster before touching any
    // terminal. Each actual stop checks again and commits its own intent.
    let tx = store.db.transaction()?;
    for stop in &stops {
        ensure!(
            team_lifecycle::mutate(&tx, &mut m, stop)?["stopping"] == "closing",
            CHANGED
        );
    }
    tx.rollback()?;
    Ok((stops, after))
}

impl Runtime {
    pub fn delete_releasing_roles(
        &self,
        mut req: Value,
        mut stop: impl FnMut(&Target, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        let shared = &self.0.shared;
        let (stops, after) = {
            let mut guard = shared.lock()?;
            plan(guard.as_mut().ok_or(STOPPED)?, &req).map_err(diagnostic)?
        };
        for close in stops {
            let terminal = close["terminal"].clone();
            self.request_stop(close, |t, status| {
                if terminal != t.terminal {
                    return Err(CHANGED.into());
                }
                stop(t, status)
            })?;
        }
        // Another window can edit the team between Core calls. Commit only
        // if the reviewed owners are all still stopped and nobody joined.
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
