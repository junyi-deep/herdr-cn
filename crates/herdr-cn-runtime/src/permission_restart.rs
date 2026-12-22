//! An idle role process owns the transcript we must resume. Validate the
//! whole operation before stopping anything, then hand off the original session
//! only after all exits are confirmed. No Core calls under the storage lock.
use crate::{Runtime, STOPPED, Target, diagnostic, model::*, store::Store};
use anyhow::{Result, ensure};
use rusqlite::{Connection, Transaction, params};
use serde_json::{Value, json};
use std::sync::{MutexGuard, atomic::Ordering};

pub(crate) type Live = (Target, &'static str);

pub(crate) enum Phase<'a> {
    Normal,
    /// Only the host's dedicated reviewed stop entry point can set this.
    ForceClose,
    Prepare(&'a [Live]),
    Complete(&'a [Live]),
}

const INTENT: &str = "permission_restart";

// A savepoint runs the same checks as the final mutation, including the
// last role's permissions, outstanding questions and session reservations.
// Discard the preview routes. Only the stop intent becomes visible.
pub(crate) fn prepare(tx: &mut Transaction<'_>, req: &Value, roles: &[Live]) -> Result<Value> {
    required(req, "operation_id")?;
    let preview = tx.savepoint()?;
    crate::commands::apply(&preview, req)?;
    for (t, _) in roles {
        ensure!(
            preview.query_row(
                "SELECT status='retired' FROM sessions WHERE owner=?",
                [&t.ownership],
                |row| row.get::<_, bool>(0)
            )?,
            "角色未变更 / Role not replaced"
        );
    }
    preview.finish()?;
    for (t, status) in roles {
        ensure!(
            tx.execute(
                "UPDATE sessions SET status='stopping',checked=0
             WHERE owner=? AND status=? AND checked>0",
                params![t.ownership, status]
            )? == 1,
            "角色状态已变更 / Role status changed"
        );
    }
    Ok(json!({"id":req["id"],"stopping":INTENT}))
}

// Revalidate the reviewed status in the same transaction that retires the
// old route. No observer can see a stopped process presented as live.
pub(crate) fn complete(db: &Connection, key: &str, raw: &str, roles: &[Live]) -> Result<()> {
    ensure!(
        db.execute(
            "DELETE FROM operations WHERE id=? AND request=?
          AND json_extract(result,'$.stopping')=?",
            params![key, raw, INTENT]
        )? == 1,
        "权限请求已变更 / Permission request changed"
    );
    for (t, status) in roles {
        ensure!(
            db.execute(
                "UPDATE sessions SET status=?,checked=?
             WHERE owner=? AND status='stopping' AND mission=? AND member=?
              AND json_extract(target,'$.terminal')=? AND json_extract(target,'$.session')=?",
                params![
                    status,
                    now(),
                    t.ownership,
                    t.mission,
                    t.member.id,
                    t.terminal,
                    t.session
                ]
            )? == 1,
            "角色会话已变更 / Role session changed"
        );
    }
    Ok(())
}

// An interrupted operation keeps its original request ID reserved. As with
// request_stop, recovery probes ambiguous exits and never retries a kill.
fn abort(db: &mut Connection, roles: &[Live], stopped: usize) -> Result<()> {
    let tx = db.transaction()?;
    for (index, (t, _)) in roles.iter().enumerate() {
        let status = if index < stopped {
            "exited"
        } else {
            "disconnected"
        };
        tx.execute(
            "UPDATE sessions SET status=?,checked=0 WHERE owner=? AND status='stopping'",
            params![status, t.ownership],
        )?;
    }
    tx.commit()?;
    Ok(())
}

impl Runtime {
    pub(crate) fn restart_roles(
        &self,
        mut guard: MutexGuard<'_, Option<Store>>,
        req: &Value,
        roles: &[Live],
        mut stop: impl FnMut(&Target, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        let shared = &self.0.shared;
        let result = guard
            .as_mut()
            .ok_or(STOPPED)?
            .request_phase(req, Phase::Prepare(roles))
            .map_err(diagnostic)?;
        if result["stopping"] != INTENT {
            return Ok(result); // Already completed operation.
        }
        shared.changed();
        drop(guard);
        let mut stopped = 0;
        let outcome = roles.iter().try_for_each(|(t, status)| {
            if shared.stop.load(Ordering::Acquire) {
                return Err(STOPPED.to_owned());
            }
            stop(t, status).map_err(|e| format!("@{} · {e}", t.member.id))?;
            stopped += 1;
            Ok(())
        });
        let mut guard = shared.lock()?;
        let store = guard.as_mut().ok_or(STOPPED)?;
        let outcome = outcome.and_then(|()| {
            store
                .request_phase(req, Phase::Complete(roles))
                .map_err(diagnostic)
        });
        if outcome.is_err() {
            abort(&mut store.db, roles, stopped).map_err(diagnostic)?;
        }
        shared.changed();
        self.0.worker.unpark();
        outcome.map_err(|e| {
            let reason = if req["op"] == "team_launch_args" {
                "启动参数未更改，请核对终端并重新上线已退出角色 / Launch options unchanged. Check terminals and reconnect stopped roles"
            } else {
                "权限未更改，请核对终端并重新上线已退出角色 / Permissions unchanged. Check terminals and reconnect stopped roles"
            };
            format!("{reason} · {e}")
        })
    }
}
