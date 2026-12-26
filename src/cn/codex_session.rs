//! A new Codex TUI chooses its own thread. Ask Core for an explicit UUID
//! first. Some CLI versions only expose their identity through a writer lock.
//! Never use file recency, directory uniqueness or conversation titles.
use super::{Core, Probe, SourceMode, Target, folder, inspect_records, route_records};
use herdr_cn_runtime::native;
use serde_json::Value;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const CONFLICT: &str = "Codex 会话标识冲突，请核对原终端 / Conflicting Codex thread IDs";

fn canonical(text: &str) -> Option<String> {
    let id = Uuid::parse_str(text).ok()?;
    (!id.is_nil() && text.eq_ignore_ascii_case(&id.to_string())).then(|| id.to_string())
}

pub(super) fn reported(record: &Value, pinned: &str) -> Result<Option<String>, &'static str> {
    let mut found = None;
    for key in ["status", "report", "reported"] {
        let entry = &record[key];
        let Some(raw) = entry["session_id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let id = canonical(raw).ok_or(CONFLICT)?;
        if entry["app"]
            .as_str()
            .is_some_and(|s| !s.eq_ignore_ascii_case("codex"))
            || (!pinned.is_empty() && !pinned.eq_ignore_ascii_case(&id))
            || found.as_ref().is_some_and(|other| other != &id)
        {
            return Err(CONFLICT);
        }
        found = Some(id);
    }
    Ok(found)
}

fn foreground(record: &Value) -> Option<u32> {
    let fg = &record["foreground"];
    if record["state"] != "live"
        || !fg["name"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("codex") || s.eq_ignore_ascii_case("codex.exe"))
        || fg["argv"][0].as_str().is_some_and(|s| {
            !Path::new(s)
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("codex"))
        })
    {
        return None;
    }
    u32::try_from(fg["pid"].as_u64()?)
        .ok()
        .filter(|pid| *pid > 0)
}

fn locked(path: &Path) -> Option<bool> {
    let file = File::open(path).ok()?;
    match file.try_lock_shared() {
        Err(TryLockError::WouldBlock) => Some(true),
        Err(TryLockError::Error(_)) => None,
        Ok(()) => Some(false),
    }
}

fn lock_id(path: &Path) -> Option<String> {
    canonical(path.file_name()?.to_str()?.strip_suffix(".lock")?)
}

fn resolve(record: &Value, home: &Path, cwd: &Path) -> Option<String> {
    if let Some(id) = reported(record, "").ok()? {
        native::check_session("codex", home, cwd, &id).ok()??;
        Some(id)
    } else {
        discover(record, home, cwd)
    }
}

// A user can run /resume inside an already open TUI. The original launch
// arguments alone cannot tell us which history the CLI would now interrupt.
pub(in crate::cn) fn before_stop(core: &Core, t: &Target) -> Result<(), String> {
    if t.member.agent != "codex" || t.session.is_empty() {
        return Ok(());
    }
    let rows = route_records(core, t)?;
    if !matches!(inspect_records(core, t, &rows)?,Probe::Live(r)
        if r.session == t.session && r.terminal == t.terminal)
    {
        return Err(CONFLICT.into());
    }
    let (_, home) = crate::cn::sources::profile("codex")?;
    let locks = home.join("thread-writer-locks");
    if locks
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        // Older CLIs may report their UUID or use an explicit, verified
        // resume argument without implementing native writer locks.
        if reported(&rows[0], &t.session)?.is_some()
            || t.source
                .as_ref()
                .is_some_and(|s| s.mode == SourceMode::Resume && s.id == t.session)
        {
            return Ok(());
        }
    } else if discover(&rows[0], &home, Path::new(folder(&t.member))).as_ref() == Some(&t.session) {
        return Ok(());
    }
    Err("无法确认当前 Codex 线程，原终端已保留 / Could not verify the current Codex thread. Terminal kept.".into())
}

pub(super) fn probe(core: &Core, t: &Target, home: &Path) -> Result<Probe, String> {
    let records = route_records(core, t)?;
    let probe = inspect_records(core, t, &records)?;
    let Probe::Live(live) = &probe else {
        return Ok(probe);
    };
    if !live.session.is_empty() {
        return Ok(probe);
    }
    let record = &records[0];
    let Some(id) = resolve(record, home, Path::new(folder(&t.member))) else {
        return Ok(probe);
    };
    // The process may have exited during the OS query. Only persist an
    // ID if the same live route, foreground process and source still agree.
    let fresh = route_records(core, t)?;
    let mut current = inspect_records(core, t, &fresh)?;
    if let Probe::Live(r) = &mut current
        && fresh[0]["foreground"]["pid"] == record["foreground"]["pid"]
        && fresh[0]["created_ms"] == record["created_ms"]
        && r.terminal == live.terminal
        && r.session.is_empty()
        && t.source
            .as_ref()
            .is_none_or(|s| s.mode != SourceMode::Fork || s.id != id)
        && reported(&fresh[0], &id).is_ok()
    {
        r.session = id;
    }
    Ok(current)
}

// Run on the role worker or the asynchronous picker, after checking the
// terminal route. Requiring saved CLI history also excludes first-run menus
// and empty threads that cannot possibly be resumed.
pub(in crate::cn) fn discover(record: &Value, home: &Path, cwd: &Path) -> Option<String> {
    let pid = foreground(record)?;
    let dir = home.join("thread-writer-locks");
    if !dir.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let path = platform::single_writer(&dir, pid)?;
    let id = lock_id(&path)?;
    let thread = native::check_session("codex", home, cwd, &id).ok()??;
    (thread.busy && platform::sole_holder(&path, pid) && locked(&path)?).then_some(id)
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::ffi::{CString, OsStr};
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

    // sys/proc_info.h. libc exports vnode_info_path, but not its enclosing
    // vnode_fdinfowithpath. Reject partial or differently sized results.
    #[repr(C)]
    struct VnodeFd {
        open_flags: u32,
        status: u32,
        offset: i64,
        kind: i32,
        guard_flags: u32,
        vnode: libc::vnode_info_path,
    }

    pub(super) fn single_writer(dir: &Path, pid: u32) -> Option<PathBuf> {
        let pid = i32::try_from(pid).ok()?;
        let dir = dir.canonicalize().ok()?;
        let mut items = vec![
            libc::proc_fdinfo {
                proc_fd: 0,
                proc_fdtype: 0
            };
            1024
        ];
        let bytes = size_of_val(items.as_slice());
        // SAFETY: proc_pidinfo writes at most bytes to this initialized array.
        let used = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDLISTFDS,
                0,
                items.as_mut_ptr().cast(),
                bytes as i32,
            )
        };
        if used <= 0 || used as usize >= bytes || used % libc::PROC_PIDLISTFD_SIZE != 0 {
            return None;
        }
        let mut candidate = None;
        for fd in &items[..(used / libc::PROC_PIDLISTFD_SIZE) as usize] {
            if fd.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
                continue;
            }
            let mut out = std::mem::MaybeUninit::<VnodeFd>::zeroed();
            let size = size_of::<VnodeFd>() as i32;
            const PROC_PIDFDVNODEPATHINFO: i32 = 2;
            // SAFETY: the output buffer matches the requested Darwin structure.
            if unsafe {
                libc::proc_pidfdinfo(
                    pid,
                    fd.proc_fd,
                    PROC_PIDFDVNODEPATHINFO,
                    out.as_mut_ptr().cast(),
                    size,
                )
            } != size
            {
                return None;
            }
            // SAFETY: successful full-size read. The structure contains only integers.
            let vnode = unsafe { out.assume_init() }.vnode;
            let name = vnode.vip_path.as_flattened();
            // SAFETY: c_char is one byte on Darwin and u8 accepts every bit pattern.
            let name =
                unsafe { std::slice::from_raw_parts(name.as_ptr().cast::<u8>(), name.len()) };
            let Some(end) = name.iter().position(|b| *b == 0) else {
                continue;
            };
            let path = Path::new(OsStr::from_bytes(&name[..end]));
            if path.parent() != Some(&dir) || lock_id(path).is_none() {
                continue;
            }
            let meta = path.symlink_metadata().ok()?;
            if !meta.is_file()
                || meta.nlink() != 1
                || meta.ino() != vnode.vip_vi.vi_stat.vst_ino
                || meta.dev() != u64::from(vnode.vip_vi.vi_stat.vst_dev)
            {
                return None;
            }
            if !locked(path)? || candidate.replace(path.to_owned()).is_some() {
                return None;
            }
        }
        candidate
    }

    pub(super) fn sole_holder(path: &Path, pid: u32) -> bool {
        unsafe extern "C" {
            fn proc_listpidspath(
                kind: u32,
                info: u32,
                path: *const libc::c_char,
                flags: u32,
                buffer: *mut libc::c_void,
                size: i32,
            ) -> i32;
        }
        let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        const PROC_ALL_PIDS: u32 = 1;
        let mut owners = [0u32; 4];
        // SAFETY: the path is NUL-terminated and the length is in bytes.
        // Only return PIDs with an open reference to this exact lock file.
        let used = unsafe {
            proc_listpidspath(
                PROC_ALL_PIDS,
                0,
                path.as_ptr(),
                0,
                owners.as_mut_ptr().cast(),
                size_of_val(&owners) as i32,
            )
        };
        used == size_of::<u32>() as i32 && owners[0] == pid
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{os::windows::ffi::OsStrExt, ptr::null};
    use windows_sys::Win32::System::RestartManager::{
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
        RmStartSession,
    };

    struct Query(u32);
    impl Drop for Query {
        fn drop(&mut self) {
            // SAFETY: this handle was opened locally and is closed exactly once.
            unsafe {
                RmEndSession(self.0);
            }
        }
    }

    // Restart Manager is only used to identify the process holding a lock.
    // Never request shutdown, restart, elevation or access to a process handle.
    fn owner(path: &Path) -> Option<u32> {
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        let mut handle = 0;
        let wide = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let (mut count, mut needed, mut reason) = (1, 0, 0);
        let mut row = RM_PROCESS_INFO::default();
        // SAFETY: all pointers reference live buffers sized per restartmanager.h.
        // RmGetList returns an error if more than one process holds this file.
        unsafe {
            if RmStartSession(&mut handle, 0, key.as_mut_ptr()) != 0 {
                return None;
            }
            let query = Query(handle);
            if RmRegisterResources(query.0, 1, &wide.as_ptr(), 0, null(), 0, null()) != 0
                || RmGetList(query.0, &mut needed, &mut count, &mut row, &mut reason) != 0
                || count != 1
                || reason != 0
            {
                return None;
            }
        }
        Some(row.Process.dwProcessId)
    }

    pub(super) fn single_writer(dir: &Path, pid: u32) -> Option<PathBuf> {
        let mut candidate = None;
        let mut held = 0;
        for (i, entry) in dir.read_dir().ok()?.enumerate() {
            if i >= 2048 {
                return None;
            }
            let path = entry.ok()?.path();
            if lock_id(&path).is_none() {
                continue;
            }
            if !path.symlink_metadata().ok()?.is_file() {
                return None;
            }
            if !locked(&path)? {
                continue;
            }
            held += 1;
            if held > 16 {
                return None;
            }
            if owner(&path)? == pid && candidate.replace(path).is_some() {
                return None;
            }
        }
        candidate
    }
    pub(super) fn sole_holder(path: &Path, pid: u32) -> bool {
        owner(path) == Some(pid)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::*;
    pub(super) fn single_writer(_: &Path, _: u32) -> Option<PathBuf> {
        None
    }
    pub(super) fn sole_holder(_: &Path, _: u32) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reject_invalid_or_conflicting_codex_ids() {
        let first = Uuid::new_v4().to_string();
        let other = Uuid::new_v4().to_string();
        for invalid in ["wrong-id", &Uuid::nil().to_string()] {
            assert!(reported(&json!({"report":{"session_id":invalid}}), "").is_err());
        }
        assert!(reported(&json!({"status":{"session_id":first}}), &other).is_err());
        assert!(
            reported(
                &json!({"status":{"session_id":first},"report":{"session_id":other}}),
                ""
            )
            .is_err()
        );
        assert!(reported(&json!({"status":{"app":"claude","session_id":first}}), "").is_err());
        assert_eq!(
            reported(&json!({"report":{"session_id":first}}), "").unwrap(),
            Some(first)
        );
        for fg in [
            json!({"pid":0,"name":"codex"}),
            json!({"pid":123,"name":"sh"}),
            json!({"pid":123,"name":"codex","argv":["/bin/sh"]}),
        ] {
            assert!(foreground(&json!({"state":"live","foreground":fg})).is_none());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn codex_writer_matches_only_one_active_thread_and_the_original_folder() {
        // single_writer inspects every vnode descriptor of the target PID.
        // Unrelated parallel tests can close a descriptor between the listing
        // and the per-fd query, which must fail closed in the real probe.
        const CHILD: &str = "HERDR_TEST_CODEX_WRITER";
        const TEST: &str = "cn::adapter::codex_session::tests::codex_writer_matches_only_one_active_thread_and_the_original_folder";
        if std::env::var_os(CHILD).is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--test-threads=1", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                result.status.success()
                    && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let cwd = home.join("demo");
        let locks = home.join("thread-writer-locks");
        let sessions = home.join("sessions/2026/01/01");
        for path in [&cwd, &locks, &sessions] {
            std::fs::create_dir_all(path).unwrap();
        }
        let id = Uuid::new_v4().to_string();
        let other = Uuid::new_v4().to_string();
        for uuid in [&id, &other] {
            std::fs::write(
                sessions.join(format!("rollout-2026-01-01-{uuid}.jsonl")),
                json!({"type":"session_meta","payload":{"id":uuid,"cwd":cwd,"source":"cli"}})
                    .to_string(),
            )
            .unwrap();
        }
        let row = json!({"state":"live","foreground":{"pid":std::process::id(),"name":"codex"}});
        let lock = File::create(locks.join(format!("{id}.lock"))).unwrap();
        let another = File::create(locks.join(format!("{other}.lock"))).unwrap();
        assert!(discover(&row, &home, &cwd).is_none());
        drop(another);
        lock.try_lock().unwrap();
        assert_eq!(discover(&row, &home, &cwd).as_deref(), Some(id.as_str()));
        assert!(discover(&row, &home, &home).is_none());
        let another = File::create(locks.join(format!("{other}.lock"))).unwrap();
        another.try_lock().unwrap();
        assert!(discover(&row, &home, &cwd).is_none());
        drop(another);
        drop(lock);
        assert!(discover(&row, &home, &cwd).is_none());
        std::fs::remove_dir_all(home).unwrap();
    }
}
