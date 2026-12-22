//! A conversion has a larger failure boundary than a simple delete. Keep the
//! original UUIDs reserved until every new terminal has acknowledged resume.
//! A crash leaves closing intents for ordinary probe recovery, never a queued
//! launch, a queued prompt or a replayable command.
use super::*;
use crate::{Permission, SourceMode};

struct Review {
    stops: Vec<Value>,
    after: Vec<Value>,
    tools: Vec<(Target, String)>,
    inherited: Vec<Target>,
}

fn review(store: &mut Store, req: &Value) -> Result<Review> {
    ensure!(
        req["release"]["convert"] == true
            && req["release"]["tools_only"] == true
            && !store.switching,
        CHANGED
    );
    let (stops, after) = plan(store, req)?;
    let m = teams::scoped(&store.db, req)?;
    let mut tools = vec![];
    let mut inherited = vec![];
    let mut terminals = HashSet::new();
    let mut sessions = HashSet::new();
    for role in req["release"]["roles"].as_array().unwrap() {
        let status = required(role, "status")?;
        if team_lifecycle::stopped(status) {
            continue;
        }
        let t = teams::current(&store.db, &m, required(role, "member")?)?;
        ensure!(
            !t.bound
                && t.ownership == role["owner"]
                && t.terminal == role["terminal"]
                && crate::is_local_terminal(&t.terminal)
                && terminals.insert(t.terminal.clone())
                && !bridge::pending(store, &role["owner"]),
            CHANGED
        );
        team_lifecycle::no_pending(&store.db, &t.ownership)?;
        if !t.session.is_empty() {
            ensure!(
                sessions.insert((t.member.agent.clone(), t.session.to_ascii_lowercase())),
                CHANGED
            );
        }
        if t.permission == Permission::Inherit {
            inherited.push(t);
            continue;
        }
        // Never silently create a session or continue a fork's parent.
        ensure!(
            !t.session.is_empty()
                && team_lifecycle::relaunch_source(&t, &Value::Null).is_ok_and(
                    |s| s.is_some_and(|s| s.mode == SourceMode::Resume && s.id == t.session)
                ),
            "[CN_HISTORY] 请先核实原生会话历史 / Verify the original CLI conversation"
        );
        ensure!(
            stops
                .get(tools.len())
                .is_some_and(|s| s["owner"] == t.ownership),
            CHANGED
        );
        tools.push((t, status.to_owned()));
    }
    ensure!(tools.len() == stops.len(), CHANGED);
    Ok(Review {
        stops,
        after,
        tools,
        inherited,
    })
}

// Persist every stop intent together after the unlocked host preflight. The
// existing "closing" state rejects concurrent deletes, online and delivery.
fn begin(store: &mut Store, req: &Value, expected: &Review) -> Result<()> {
    let now = review(store, req)?;
    ensure!(
        json!([now.tools, now.inherited]) == json!([expected.tools, expected.inherited]),
        CHANGED
    );
    let mut m = teams::scoped(&store.db, req)?;
    let tx = store.db.transaction()?;
    for close in &expected.stops {
        let result = team_lifecycle::mutate(&tx, &mut m, close)?;
        ensure!(result["stopping"] == "closing", CHANGED);
        tx.execute(
            "INSERT INTO operations VALUES(?,?,?)",
            params![
                required(close, "operation_id")?,
                close.to_string(),
                result.to_string()
            ],
        )?;
    }
    tx.commit()?;
    for (t, _) in &expected.tools {
        store.role_poll.retire(&t.ownership);
    }
    Ok(())
}

impl Runtime {
    /// Preflight the whole roster before stopping any role. Callbacks run
    /// without holding the database mutex. The host must always resume by
    /// native ID and verify every returned address against the original CLI.
    pub fn delete_converting_roles<P>(
        &self,
        mut req: Value,
        prepare: impl FnOnce(&[(Target, String)], &[Target]) -> Result<P, String>,
        mut stop: impl FnMut(&Target, &str) -> Result<(), String>,
        restore: impl FnOnce(P, &[Target]) -> Result<Vec<String>, String>,
    ) -> Result<Value, String> {
        let shared = &self.0.shared;
        let running = || {
            if shared.stop.load(Ordering::Acquire) {
                Err(STOPPED.to_owned())
            } else {
                Ok(())
            }
        };
        let preflight = || {
            running()?;
            let mut guard = shared.lock()?;
            let expected = review(guard.as_mut().ok_or(STOPPED)?, &req).map_err(diagnostic)?;
            drop(guard);
            let prepared = prepare(&expected.tools, &expected.inherited)?;
            let mut guard = shared.lock()?;
            running()?;
            begin(guard.as_mut().ok_or(STOPPED)?, &req, &expected).map_err(diagnostic)?;
            shared.changed();
            Ok::<_, String>((expected, prepared))
        };
        let (expected, prepared) = preflight().map_err(|e| {
            if e.starts_with("[CN_HISTORY]") {
                e
            } else {
                format!("[CN_PREFLIGHT] {e}")
            }
        })?;
        let mut stopped = 0;
        let outcome = (|| {
            for (t, status) in &expected.tools {
                running()?;
                stop(t, status)?;
                stopped += 1;
            }
            running()?;
            let addresses = restore(prepared, &expected.inherited)?;
            let mut seen: HashSet<_> = expected
                .tools
                .iter()
                .map(|(t, _)| t.terminal.as_str())
                .chain(expected.inherited.iter().map(|t| t.terminal.as_str()))
                .collect();
            if addresses.len() != stopped
                || addresses
                    .iter()
                    .any(|a| !crate::is_local_terminal(a) || !seen.insert(a))
            {
                return Err(CHANGED.to_owned());
            }
            Ok(addresses)
        })();
        let finish = || {
            let mut guard = shared.lock()?;
            let store = guard.as_mut().ok_or(STOPPED)?;
            // Keep positively stopped roles closed, even if a later launch
            // failed. Unknown or untouched routes get probed, never killed.
            for (i, close) in expected.stops.iter().enumerate() {
                team_lifecycle::complete(&mut store.db, close, "closing", i < stopped)
                    .map_err(diagnostic)?;
            }
            let addresses = outcome?;
            running()?;
            if roster(store, &req).map_err(diagnostic)? != expected.after {
                return Err(CHANGED.to_owned());
            }
            req.as_object_mut().unwrap().remove("release");
            let mut result = store.request(&req).map_err(diagnostic)?;
            result["converted"] = Value::Array(
                expected
                    .tools
                    .iter()
                    .zip(addresses)
                    .map(|((t, _), terminal)| json!({"member":t.member.id,"terminal":terminal}))
                    .collect(),
            );
            Ok(result)
        };
        let result = finish();
        shared.changed();
        self.0.worker.unpark();
        result.map_err(|e| format!("[CN_PARTIAL] {e}"))
    }
}
