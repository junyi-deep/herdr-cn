//! Durable in-process Mission scheduler and offline reporting.
//!
//! The application creates one Runtime per data directory. Multiple windows and
//! hot-reloaded mods use clones. All external calls happen outside the SQL mutex.
mod bridge;
mod commands;
pub mod hooks;
mod inbox;
mod questions;

mod model;
pub mod native;
mod permission_restart;
mod scheduler;
mod sidebar;
mod store;
mod team_composer;
mod team_layout;
mod team_lifecycle;
mod team_mode;
mod team_release;
mod team_view;
mod teams;
mod transport;
mod workspace_permission;

pub use bridge::{interact, role_tool};
pub use inbox::validate_report;
pub use transport::*;

use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use store::Store;

pub const SCHEMA_VERSION: u32 = 3;

#[derive(Clone)]
pub struct Runtime(Arc<Control>);

struct Control {
    shared: Arc<Shared>,
    worker: thread::Thread,
    done: Mutex<mpsc::Receiver<()>>,
}

impl Drop for Control {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.worker.unpark();
    }
}
struct Shared {
    store: Mutex<Option<Store>>,
    team_flags: Mutex<Value>,
    stop: AtomicBool,
    revision: AtomicU64,
}

impl Shared {
    fn lock(&self) -> Result<MutexGuard<'_, Option<Store>>, String> {
        self.store
            .lock()
            .map_err(|_| "数据库线程异常，请重启 / Storage thread failed. Restart".into())
    }
    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }
}

fn diagnostic(e: anyhow::Error) -> String {
    if matches!(
        e.downcast_ref::<rusqlite::Error>()
            .and_then(|e| e.sqlite_error_code()),
        Some(rusqlite::ErrorCode::DiskFull)
    ) {
        format!("磁盘已满，请释放空间 / Disk full. Free space and retry: {e:#}")
    } else {
        format!("{e:#}")
    }
}

const STOPPED: &str = "调度器已停止 / Scheduler stopped";

impl Runtime {
    pub fn start(home: PathBuf, transport: impl Transport) -> Result<Self, String> {
        Self::open(home, transport, false)
    }

    /// Desktop entry point. Preserve old history without activating its scheduler.
    pub fn start_teams(home: PathBuf, transport: impl Transport) -> Result<Self, String> {
        Self::open(home, transport, true)
    }

    fn open(home: PathBuf, transport: impl Transport, teams_only: bool) -> Result<Self, String> {
        let mut store = Store::open(&home).map_err(diagnostic)?;
        store.teams_only = teams_only;
        scheduler::recover(&mut store).map_err(diagnostic)?;
        let root = store.root.clone();
        let shared = Arc::new(Shared {
            team_flags: Mutex::new(team_mode::flags(&store.db).map_err(diagnostic)?),
            store: Mutex::new(Some(store)),
            stop: AtomicBool::new(false),
            revision: AtomicU64::new(1),
        });
        let (done, rx) = mpsc::channel();
        let own = shared.clone();
        let worker = thread::Builder::new()
            .name("herdr-cn-mission".into())
            .spawn(move || {
                work(&own, transport);
                if let Ok(mut db) = own.lock()
                    && let Some(store) = db.take()
                    && store.teams_only
                {
                    // Release the endpoint while still holding the owner lock.
                    bridge::clear(&store.root);
                }
                let _ = done.send(());
            })
            .map_err(|e| e.to_string())?;
        if teams_only && bridge::start(Arc::downgrade(&shared), &root).is_err() {
            eprintln!("herdr-cn-runtime: interaction bridge unavailable. Use the native terminal.");
        }
        Ok(Self(Arc::new(Control {
            shared,
            worker: worker.thread().clone(),
            done: Mutex::new(rx),
        })))
    }

    pub fn request(&self, request: Value) -> Result<Value, String> {
        self.request_with_probe(request, |_| {
            Err("需要核对当前角色终端 / A fresh role check is required".into())
        })
    }

    /// Recheck each live terminal before replacing its route. A user may
    /// have started working in a native tab since the last background poll.
    pub fn request_with_probe(
        &self,
        request: Value,
        mut probe: impl FnMut(&Target) -> Result<Probe, String>,
    ) -> Result<Value, String> {
        let launch_args = request["op"] == "team_launch_args";
        self.request_with_restart(
            request,
            |t| {
                if launch_args {
                    return Err("请通过本地终端恢复角色 / Local role restart required".into());
                }
                if t.member.agent == "claude" {
                    return Err("请通过本地终端恢复 Claude / Local Claude restart required".into());
                }
                probe(t)
            },
            |_, _| Err("Local Claude restart unavailable".into()),
        )
    }

    /// The host checks that a live role has saved history before any
    /// stop. Its stop callback must verify ownership and idleness again and
    /// return success only after the exact terminal has exited.
    pub fn request_with_restart(
        &self,
        request: Value,
        mut probe: impl FnMut(&Target) -> Result<Probe, String>,
        stop: impl FnMut(&Target, &str) -> Result<(), String>,
    ) -> Result<Value, String> {
        if matches!(request["op"].as_str(), Some("team_offline" | "team_close")) {
            return Err("请通过本地终端核对状态 / Use request_stop".into());
        }
        let mut guard = self.0.shared.lock()?;
        if matches!(
            request["op"].as_str(),
            Some("team_edit" | "team_permission" | "team_launch_args")
        ) && request["confirm_replace"] == true
        {
            let live = |store: &Store| store.live_replacements(&request).map_err(diagnostic);
            let reviewed = live(guard.as_ref().ok_or(STOPPED)?)?;
            if !reviewed.is_empty() {
                drop(guard);
                for (t, status) in &reviewed {
                    if !matches!(probe(t)?, Probe::Live(r)
                        if r.status == *status && r.terminal == t.terminal && r.session == t.session)
                    {
                        return Err(format!(
                            "请等待 @{} 终端空闲后重试 / Role terminal is no longer idle",
                            t.member.id
                        ));
                    }
                }
                guard = self.0.shared.lock()?;
                // A concurrent idempotent request may already have retired
                // these owners. Never replace a live route we did not probe.
                let mut restarts = Vec::new();
                for (current, status) in live(guard.as_ref().ok_or(STOPPED)?)? {
                    if !reviewed.iter().any(|(t, _)| {
                        t.ownership == current.ownership
                            && t.terminal == current.terminal
                            && t.session == current.session
                    }) {
                        return Err("会话已变更 / Session changed".into());
                    }
                    if current.member.agent == "claude" || request["op"] == "team_launch_args" {
                        restarts.push((current, status));
                    }
                }
                if !restarts.is_empty() {
                    return self.restart_roles(guard, &request, &restarts, stop);
                }
            }
            // Store::request checks the current owner, profile, status and all
            // outstanding deliveries and interactions again under this lock.
        }
        if self.0.shared.stop.load(Ordering::Acquire) {
            return Err(STOPPED.into());
        }
        let result = guard
            .as_mut()
            .ok_or(STOPPED)?
            .request(&request)
            .map_err(diagnostic)?;
        if !matches!(
            request["op"].as_str(),
            Some("snapshot" | "attention" | "templates" | "teams" | "team_snapshot")
        ) {
            self.0.shared.changed();
            self.0.worker.unpark();
        }
        Ok(result)
    }

    pub fn revision(&self) -> u64 {
        self.0.shared.revision.load(Ordering::Acquire)
    }

    pub fn reserved_sessions(
        &self,
        agent: &str,
    ) -> Result<std::collections::HashSet<String>, String> {
        let guard = self.0.shared.lock()?;
        native::reserved(&guard.as_ref().ok_or(STOPPED)?.db, agent).map_err(diagnostic)
    }

    pub fn workspace_sessions(
        &self,
        agent: &str,
        space: &str,
    ) -> Result<std::collections::HashSet<String>, String> {
        let guard = self.0.shared.lock()?;
        native::session_ids(&guard.as_ref().ok_or(STOPPED)?.db, agent, Some(space))
            .map_err(diagnostic)
    }

    /// An absent team is not evidence of deletion. Only a committed delete
    /// operation authorizes the host to discard a matching restored view.
    pub fn deleted_team(&self, id: &str) -> Result<Option<(String, String)>, String> {
        let guard = self.0.shared.lock()?;
        let store = guard.as_ref().ok_or(STOPPED)?;
        teams::deleted_team(&store.db, id).map_err(diagnostic)
    }

    /// Hold all new work while the app drains windows on quit. A subsequent
    /// prepare_update still checks for in-flight work and takes a backup.
    pub fn freeze(&self) {
        if let Ok(mut guard) = self.0.shared.lock()
            && let Some(s) = guard.as_mut()
        {
            s.updating = true;
        }
    }

    pub fn prepare_update(&self) -> Result<(), String> {
        let mut guard = self.0.shared.lock()?;
        guard
            .as_mut()
            .ok_or(STOPPED)?
            .prepare_update()
            .map_err(diagnostic)
    }

    pub fn cancel_update(&self) {
        if let Ok(mut guard) = self.0.shared.lock()
            && let Some(s) = guard.as_mut()
        {
            s.updating = false;
            self.0.worker.unpark();
        }
    }

    /// Stop claiming work immediately; an unresponsive Core cannot hold up
    /// shutdown forever. In-flight intents are already durable in SQLite.
    pub fn shutdown(&self) {
        self.0.shared.stop.store(true, Ordering::Release);
        self.0.worker.unpark();
        if let Ok(done) = self.0.done.lock() {
            let _ = done.recv_timeout(Duration::from_secs(2));
        }
    }
}

fn work(shared: &Shared, mut transport: impl Transport) {
    let mut outstanding: Option<scheduler::Outcome> = None;
    let mut tick = Instant::now();
    loop {
        let stopping = shared.stop.load(Ordering::Acquire);
        if stopping && outstanding.is_none() {
            break;
        }
        let action = {
            let Ok(mut guard) = shared.lock() else { break };
            let Some(store) = guard.as_mut() else { break };
            let changes = store.db.total_changes();
            let result = (|| {
                // If SQLite cannot write, retry this exact outcome first.
                // Never repeat its transport call.
                if let Some(outcome) = &outstanding {
                    outcome.commit(&mut store.db)?;
                    outstanding = None;
                    store.busy = false;
                }
                if shared.stop.load(Ordering::Acquire) {
                    return Ok(None);
                }
                let due = Instant::now() >= tick;
                let action = scheduler::prepare(store, due)?;
                store.busy = action.is_some();
                if due {
                    tick = Instant::now() + Duration::from_millis(500);
                }
                Ok(action)
            })();
            if changes != store.db.total_changes() {
                shared.changed();
            }
            match result {
                Ok(action) => {
                    if !store.diagnostic.is_empty() {
                        store.diagnostic.clear();
                        shared.changed();
                    }
                    action
                }
                Err(error) => {
                    let text = diagnostic(error);
                    if store.diagnostic != text {
                        eprintln!("herdr-cn-runtime: {text}");
                        store.diagnostic = text;
                        shared.changed();
                    }
                    if stopping {
                        break;
                    }
                    None
                }
            }
        };
        if let Some(action) = action {
            if shared.stop.load(Ordering::Acquire) {
                break;
            }
            outstanding = Some(action.run(&mut transport));
        } else if !shared.stop.load(Ordering::Acquire) {
            thread::park_timeout(Duration::from_millis(500));
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod interaction_tests;
#[cfg(test)]
mod team_tests;
