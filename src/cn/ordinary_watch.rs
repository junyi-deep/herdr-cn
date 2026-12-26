//! Keep the last verified checkpoint before an ordinary exit, upgrade or
//! unexpected Core disconnect. The observer only reads Core and records
//! identities. Only startup and a new Core connection can consume them.
use super::{Core, Saved, collect, mods, ordinary_store, restore, runtime};
use crate::cn::{CORE, STOPPING};
use std::{
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::Ordering,
        mpsc::{self, SyncSender},
    },
    thread,
    time::Duration,
};

#[derive(Default)]
struct Journal {
    generation: u64,
    last: Option<Arc<[Saved]>>,
    recovering: bool,
}

static JOURNAL: Mutex<Journal> = Mutex::new(Journal {
    generation: 0,
    last: None,
    recovering: false,
});
static WAKE: OnceLock<SyncSender<()>> = OnceLock::new();

impl Journal {
    fn begin(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    fn publish(&mut self, generation: u64, dir: &Path, rows: Option<Vec<Saved>>) {
        // A failed read is not an authoritative empty list. In particular,
        // an update retried after a forced Core exit must keep the old file.
        let Some(rows) = rows else { return };
        if generation != self.generation || self.last.as_deref() == Some(rows.as_slice()) {
            return;
        }
        if ordinary_store::save(dir, &rows).is_ok() {
            self.last = Some(rows.into());
        } else {
            tracing::warn!("ordinary sessions: cannot persist recovery data");
        }
    }
}

pub(in crate::cn) fn checkpoint(exiting: bool) {
    // A native writer-lock query or a slow home directory may outlast an
    // RPC timeout. Cap the whole foreground wait, not just each RPC. The
    // detached read cannot publish a late result.
    let budget = Duration::from_millis(if exiting { 700 } else { 1500 });
    sample(Some(budget), exiting);
}

fn sample(budget: Option<Duration>, exiting: bool) {
    // Never hold the journal or the global Core lock across RPCs. A newer
    // sample, shutdown or reconnect supersedes an in-flight observation.
    let (core, ticket, last) = {
        let mut journal = JOURNAL.lock().unwrap();
        if journal.recovering || STOPPING.load(Ordering::Acquire) != exiting {
            return;
        }
        let Some(core) = CORE.read().unwrap().clone() else {
            return;
        };
        (core, journal.begin(), journal.last.clone())
    };
    let timeout = Duration::from_millis(if exiting { 350 } else { 1_000 });
    let read = move || collect(&core, last.as_deref().unwrap_or_default(), timeout);
    let rows = if let Some(limit) = budget {
        let (tx, rx) = mpsc::sync_channel(1);
        let _ = thread::Builder::new().spawn(move || {
            let _ = tx.send(read());
        });
        rx.recv_timeout(limit).ok().flatten()
    } else {
        read()
    };
    let mut journal = JOURNAL.lock().unwrap();
    if STOPPING.load(Ordering::Acquire) == exiting {
        journal.publish(ticket, &mods::app_dir(), rows);
    }
}

pub(crate) fn reconnect(fresh: &Core) {
    {
        let mut journal = JOURNAL.lock().unwrap();
        if journal.recovering || STOPPING.load(Ordering::Acquire) || runtime().is_err() {
            return;
        }
        journal.begin();
        journal.recovering = true;
        journal.last = None;
    }
    restore(fresh);
    JOURNAL.lock().unwrap().recovering = false;
}

pub(crate) fn observe() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.try_send(());
    }
}

pub(in crate::cn) fn watch() {
    let (tx, rx) = mpsc::sync_channel(1);
    if WAKE.set(tx).is_err() {
        return;
    }
    let result = thread::Builder::new()
        .name("ordinary-checkpoint".into())
        .spawn(move || {
            while !STOPPING.load(Ordering::Acquire) {
                // Coalesce bursts and let foreground, registration and layout
                // catch up. A slow fallback also picks up late CLI history.
                thread::sleep(Duration::from_millis(350));
                let _ = rx.try_recv();
                sample(None, false);
                thread::sleep(Duration::from_millis(1_000));
                let _ = rx.recv_timeout(Duration::from_secs(15));
            }
        });
    if result.is_err() {
        tracing::warn!("ordinary sessions: checkpoint observer unavailable");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnect_failed_exit_and_superseded_samples_preserve_only_the_verified_checkpoint() {
        let dir = std::env::temp_dir().join(format!("ordinary-watch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let mut journal = Journal::default();
        let row = super::super::tests::saved();
        let initial = journal.begin();
        journal.publish(initial, &dir, Some(vec![row.clone()]));
        let late = journal.begin();
        let exit = journal.begin();
        journal.publish(exit, &dir, None); // RPC lost during shutdown.
        journal.publish(late, &dir, Some(vec![]));
        let claim = journal.begin();
        journal.last = None;
        assert!(ordinary_store::take(&dir).unwrap() == [row.clone()]);
        journal.publish(exit, &dir, Some(vec![row.clone()]));
        assert!(ordinary_store::take(&dir).unwrap().is_empty());
        // The surviving PTY can be saved again. A real, successful empty
        // listing (the user left the CLI) must invalidate it.
        journal.publish(claim, &dir, Some(vec![row.clone()]));
        assert!(ordinary_store::take(&dir).unwrap() == [row.clone()]);
        ordinary_store::save(&dir, &[row]).unwrap();
        let next = journal.begin();
        journal.publish(next, &dir, Some(vec![]));
        assert!(ordinary_store::take(&dir).unwrap().is_empty());
        std::fs::remove_dir(dir).unwrap();
    }
}
