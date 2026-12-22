//! Disabling teams keeps ownership rows and transcripts intact. An enabled
//! runtime can still have suspended teams. Only the host can resume a reviewed
//! set after checking native panes and Core labels. There is no JSON mutation.
use crate::{
    Probe, Runtime, STOPPED, Store, Target, diagnostic, model::*, store::*, team_lifecycle, teams,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::Ordering,
};

pub(crate) const PAUSED: &str = "小队已暂停，请在设置中恢复 / Teams paused. Restore in settings.";
const CHANGED: &str = "小队或会话已变化，请重新核对 / Teams or sessions changed. Review again.";
const BUSY: &str = "正在启动、退出或投递，请稍后重试 / Session operation in progress. Retry soon.";

pub(crate) fn enabled(db: &Connection) -> Result<bool> {
    Ok(
        db.query_row("SELECT enabled FROM team_mode WHERE singleton=1", [], |r| {
            r.get(0)
        })?,
    )
}

fn suspended(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM suspended_teams WHERE mission=?)",
        [id],
        |r| r.get(0),
    )?)
}

pub(crate) fn workspace(db: &Connection, space: &str) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM suspended_teams t JOIN missions m ON m.id=t.mission WHERE json_extract(m.doc,'$.space')=?)",[space],|r|r.get(0))?)
}

pub(crate) fn active(db: &Connection, id: &str) -> Result<()> {
    ensure!(enabled(db)? && !suspended(db, id)?, PAUSED);
    Ok(())
}

pub(crate) fn flags(db: &Connection) -> Result<Value> {
    Ok(db.query_row(
        "SELECT enabled,revision,EXISTS(SELECT 1 FROM suspended_teams)
        FROM team_mode WHERE singleton=1",
        [],
        |r| {
            Ok(json!({"enabled":r.get::<_,bool>(0)?,
        "revision":r.get::<_,i64>(1)?,"suspended":r.get::<_,bool>(2)?}))
        },
    )?)
}

// Only the host receives the Target values. The public review has no launch
// arguments, settings file names, user messages, or environment variables.
fn review(db: &Connection) -> Result<(Value, Vec<Target>)> {
    let mut state = flags(db)?;
    let mut summaries = vec![];
    let mut targets = vec![];
    for id in list(
        db,
        "SELECT id FROM missions WHERE state='paused'
       AND json_extract(doc,'$.space') IS NOT NULL ORDER BY rowid",
        [],
        |r| r.get::<_, String>(0),
    )? {
        let mut m = load(db, &id)?;
        ensure!(
            m.id == id && !m.cancelled && !m.space.is_empty() && m.tasks.is_empty(),
            CHANGED
        );
        crate::team_layout::restore(&mut m);
        let mut roles = vec![];
        for member in &m.crew.members {
            let t = teams::current(db, &m, &member.id)?;
            let status: String = db.query_row(
                "SELECT status FROM sessions WHERE owner=?",
                [&t.ownership],
                |r| r.get(0),
            )?;
            let stopped = team_lifecycle::stopped(&status);
            roles.push(
                json!({"member":member.id,"agent":member.agent,"owner":t.ownership,"permission":t.permission,
                "terminal":if stopped {""}else{&t.terminal},"session":t.session,
                "status":team_lifecycle::display(&status),"closed":status=="closed"}),
            );
            if !stopped {
                targets.push(t);
            }
        }
        summaries.push(json!({"id":id,"name":m.goal,"space":m.space,"project":m.project,
            "layout":m.team_layout,"tab_names":m.tab_names,"suspended":suspended(db,&id)?,"roles":roles}));
    }
    state["teams"] = Value::Array(summaries);
    Ok((state, targets))
}

struct Plan<'a> {
    action: &'a str,
    restore: &'a [String],
    checked: &'a HashMap<String, Probe>,
    targets: Vec<Target>,
}

impl Plan<'_> {
    fn validate(&mut self, store: &Store, expected: &Value) -> Result<()> {
        ensure!(!store.updating && !store.switching && !store.busy, BUSY);
        let db = &store.db;
        team_lifecycle::no_stops(db, None)?;
        let (current, targets) = review(db)?;
        ensure!(current == *expected, CHANGED);
        let disabling = matches!(self.action, "keep" | "exit");
        ensure!(
            match self.action {
                "keep" | "exit" => current["enabled"] == true,
                "enable" => current["enabled"] == false,
                "restore" => current["enabled"] == false || current["suspended"] == true,
                _ => false,
            },
            CHANGED
        );
        let mut selected = HashSet::new();
        for id in self.restore {
            ensure!(
                self.action == "restore" && selected.insert(id) && suspended(db, id)?,
                CHANGED
            );
        }
        if disabling {
            ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE task=? AND status IN ('initializing','closing','stopping'))",[TEAM_NOTE],|r|r.get::<_,bool>(0))?,BUSY);
        }
        for t in targets {
            if !(selected.contains(&t.mission)
                || self.action == "exit" && !suspended(db, &t.mission)?)
            {
                continue;
            }
            let probe = self.checked.get(&t.ownership).context(CHANGED)?;
            let r = match probe {
                Probe::Live(r) => r,
                Probe::Resumable(r) if r.status == "exited" => r,
                _ => anyhow::bail!(CHANGED),
            };
            ensure!(
                !t.bound
                    && crate::is_local_terminal(&t.terminal)
                    && t.terminal == r.terminal
                    && t.session == r.session,
                CHANGED
            );
            self.targets.push(t);
        }
        Ok(())
    }

    fn finish(&self, store: &mut Store, shared: &crate::Shared) -> Result<Value> {
        let tx = store.db.transaction()?;
        let disabling = matches!(self.action, "keep" | "exit");
        if disabling {
            tx.execute(
                "INSERT OR IGNORE INTO suspended_teams SELECT id FROM missions
                WHERE state='paused' AND json_extract(doc,'$.space') IS NOT NULL",
                [],
            )?;
            // Never convert a delayed chat into an automatic send on re-enable.
            tx.execute("UPDATE messages SET state='failed',error='小队已暂停，未发送 / Teams paused. Not sent'
                WHERE mission IN (SELECT mission FROM suspended_teams) AND state='pending'",[])?;
            if self.action == "exit" {
                for t in &self.targets {
                    ensure!(tx.execute("UPDATE sessions SET status='closed',checked=0 WHERE owner=? AND status='stopping'",[&t.ownership])?==1,CHANGED);
                }
            }
        } else if self.action == "restore" {
            for id in self.restore {
                ensure!(
                    tx.execute("DELETE FROM suspended_teams WHERE mission=?", [id])? == 1,
                    CHANGED
                );
            }
            for t in &self.targets {
                let probe = self.checked.get(&t.ownership).context(CHANGED)?;
                let receipt = match probe {
                    Probe::Live(r) | Probe::Resumable(r) => r,
                    _ => anyhow::bail!(CHANGED),
                };
                let status = if matches!(probe, Probe::Resumable(_)) {
                    "exited"
                } else {
                    &receipt.status
                };
                ensure!(
                    tx.execute(
                        "UPDATE sessions SET status=?,checked=? WHERE owner=?",
                        params![status, now(), t.ownership]
                    )? == 1,
                    CHANGED
                );
            }
        }
        tx.execute(
            "UPDATE team_mode SET enabled=?,revision=revision+1 WHERE singleton=1",
            [!disabling],
        )?;
        let result = flags(&tx)?;
        let mut cache = shared
            .team_flags
            .lock()
            .map_err(|_| anyhow::anyhow!(PAUSED))?;
        tx.commit()?;
        *cache = result.clone();
        if disabling {
            store.waiting.clear();
        }
        store.role_poll = Default::default();
        Ok(result)
    }
}

impl Runtime {
    pub fn team_mode_flags(&self) -> Result<Value, String> {
        self.0
            .shared
            .team_flags
            .lock()
            .map(|v| v.clone())
            .map_err(|_| STOPPED.to_owned())
    }
    pub fn suspended_workspace(&self, space: &str) -> Result<bool, String> {
        let guard = self.0.shared.lock()?;
        workspace(&guard.as_ref().ok_or(STOPPED)?.db, space).map_err(diagnostic)
    }
    /// Folder-change review must include dormant teams even while all team UI is hidden.
    pub fn workspace_teams(&self, space: &str) -> Result<Value, String> {
        let guard = self.0.shared.lock()?;
        let db = &guard.as_ref().ok_or(STOPPED)?.db;
        list(db, "SELECT id,json_extract(doc,'$.goal'),json_extract(doc,'$.project')
            FROM missions WHERE state='paused' AND json_extract(doc,'$.space')=? ORDER BY rowid DESC",
            [space],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,
                "space":space,"project":r.get::<_,String>(2)?}))).map(Value::Array).map_err(diagnostic)
    }
    pub fn suspended_team(&self, id: &str) -> Result<bool, String> {
        let guard = self.0.shared.lock()?;
        suspended(&guard.as_ref().ok_or(STOPPED)?.db, id).map_err(diagnostic)
    }
    pub fn review_team_mode(&self) -> Result<(Value, Vec<Target>), String> {
        let guard = self.0.shared.lock()?;
        review(&guard.as_ref().ok_or(STOPPED)?.db).map_err(diagnostic)
    }
    pub fn switch_team_mode(
        &self,
        action: &str,
        expected: &Value,
        restore: &[String],
        checked: &HashMap<String, Probe>,
        close: impl FnOnce() -> Result<(), String>,
    ) -> Result<Value, String> {
        let shared = &self.0.shared;
        let mut guard = shared.lock()?;
        if shared.stop.load(Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        let store = guard.as_mut().ok_or(STOPPED)?;
        let mut plan = Plan {
            action,
            restore,
            checked,
            targets: vec![],
        };
        plan.validate(store, expected).map_err(diagnostic)?;
        // Drain any queued reports from a suspended CLI under the old state.
        if action == "restore" && !restore.is_empty() {
            crate::inbox::import(&mut store.db, &store.root).map_err(diagnostic)?;
            if std::fs::read_dir(store.root.join("spool"))
                .map_err(|_| BUSY)?
                .any(|entry| {
                    entry.is_err()
                        || entry.is_ok_and(|e| e.path().extension().is_some_and(|s| s == "json"))
                })
            {
                return Err(BUSY.into());
            }
        }
        let result = if action == "exit" {
            // The durable stop intent precedes the first external call. While
            // unlocked no other local mutation or dispatch may enter the gap.
            (|| -> Result<()> {
                let tx = store.db.transaction()?;
                // Consume this confirmation even if a shell or role stop
                // subsequently fails or the process exits mid-operation.
                tx.execute(
                    "UPDATE team_mode SET revision=revision+1 WHERE singleton=1",
                    [],
                )?;
                for t in &plan.targets {
                    ensure!(
                        tx.execute(
                            "UPDATE sessions SET status='stopping',checked=0 WHERE owner=?",
                            [&t.ownership]
                        )? == 1,
                        CHANGED
                    );
                }
                let pending = flags(&tx)?;
                let mut cache = shared
                    .team_flags
                    .lock()
                    .map_err(|_| anyhow::anyhow!(PAUSED))?;
                tx.commit()?;
                *cache = pending;
                Ok(())
            })()
            .map_err(diagnostic)?;
            store.switching = true;
            drop(guard);
            let result = close();
            let mut guard = shared.lock()?;
            let store = guard.as_mut().ok_or(STOPPED)?;
            store.switching = false;
            let result = result.and_then(|()| plan.finish(store, shared).map_err(diagnostic));
            if result.is_err() {
                // No kill is replayed, even when a partial close lost its receipt.
                store.db.execute("UPDATE sessions SET status='disconnected',checked=0 WHERE task=? AND status='stopping'",[TEAM_NOTE]).map_err(|_|CHANGED)?;
                store.role_poll = Default::default();
            }
            result
        } else {
            plan.finish(store, shared).map_err(diagnostic)
        };
        shared.changed();
        self.0.worker.unpark();
        result
    }
}
