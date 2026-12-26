//! One live checkpoint per application profile. Claim by rename before
//! decoding, so a crash or a second window never retries an uncertain launch.
//! The caller filters CLI options before saving and checks them again on use.
use herdr_cn_runtime::is_local_terminal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const NAME: &str = "ordinary-sessions-v1.json";
const LIMIT: u64 = 1024 * 1024;
const INVALID: &str = "普通会话恢复记录无效 / Invalid session recovery data";
const IO: &str = "无法安全存取普通会话恢复记录 / Cannot access session recovery data safely";

// The runtime already holds mission/owner.lock across processes. In this
// process, serialize the small file transactions too. On Windows concurrent
// renames can open the same source before it moves, conflicting with the
// winner's exclusive read or delete. Never retry a claimed conversation.
static CHECKPOINT_IO: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    pub core: String,
    pub space: String,
    pub tab: String,
    pub tab_label: String,
    pub pane: String,
    pub address: String,
    pub created_ms: u64,
    pub turn: u64,
    // Core ends a working turn when it loses a holder. Old checkpoints
    // have no such evidence and must still match the original turn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub working: bool,
    pub launch: String,
    pub pid: u32,
    pub folder: PathBuf,
    pub cwd: PathBuf,
    pub initial_cwd: PathBuf,
    pub home: PathBuf,
    pub executable: PathBuf,
    pub agent: String,
    pub flags: Vec<String>,
    pub session: String,
}

fn valid(s: &Saved) -> bool {
    let id = |v: &str| !v.trim().is_empty() && v.len() <= 256 && !v.chars().any(char::is_control);
    let absolute =
        |p: &Path| p.is_absolute() && p.to_str().is_some_and(|v| !v.chars().any(char::is_control));
    id(&s.core)
        && id(&s.space)
        && id(&s.tab)
        && id(&s.pane)
        && (s.launch.is_empty() || id(&s.launch))
        && (s.tab_label.is_empty() || s.tab_label == s.tab)
        && is_local_terminal(&s.address)
        && s.created_ms > 0
        && s.pid > 1
        && (s.folder.as_os_str().is_empty() || absolute(&s.folder))
        && absolute(&s.cwd)
        && absolute(&s.initial_cwd)
        && absolute(&s.home)
        && absolute(&s.executable)
        && matches!(s.agent.as_str(), "claude" | "codex")
        && s.flags.len() <= 128
        && s.flags
            .iter()
            .all(|v| v.len() <= 8192 && !v.chars().any(char::is_control))
        && Uuid::parse_str(&s.session)
            .is_ok_and(|u| !u.is_nil() && u.to_string().eq_ignore_ascii_case(&s.session))
        && super::ordinary_args::resume(&s.agent, &s.flags, &s.session).is_some()
}

// Filter the live snapshot before writing. Two panes claiming one thread
// must both be skipped, without preventing recovery of unrelated panes.
// The on-disk decoder still rejects a malformed checkpoint as a whole.
pub(super) fn independent(mut rows: Vec<Saved>) -> Vec<Saved> {
    use std::collections::HashMap;
    let mut counts = HashMap::new();
    let keys = |s: &Saved| {
        [
            (0, s.address.clone()),
            (1, s.session.to_ascii_lowercase()),
            (2, s.pane.clone()),
        ]
    };
    for s in &rows {
        for key in keys(s) {
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    rows.retain(|s| valid(s) && keys(s).iter().all(|k| counts[k] == 1));
    rows
}

fn validate(rows: &[Saved]) -> Result<(), String> {
    let (mut addresses, mut sessions, mut panes) = (HashSet::new(), HashSet::new(), HashSet::new());
    if rows.len() > 512
        || rows.iter().any(|s| {
            !valid(s)
                || s.core != rows[0].core
                || !addresses.insert(&s.address)
                || !sessions.insert(s.session.to_ascii_lowercase())
                || !panes.insert(&s.pane)
        })
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn private(meta: &fs::Metadata) -> bool {
    if !meta.is_file() || meta.len() > LIMIT {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no arguments or preconditions.
        meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0 && meta.nlink() == 1
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 == 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
}

#[cfg(windows)]
pub(super) fn restrict(file: &fs::File) -> io::Result<()> {
    use std::{os::windows::io::AsRawHandle, ptr};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
            SetKernelObjectSecurity,
        },
    };
    // Owner-only DACL, protected from parent ACL inheritance. Apply to the
    // empty handle before writing any session metadata.
    let sddl: Vec<_> = "D:P(A;;FA;;;OW)\0".encode_utf16().collect();
    let mut desc = ptr::null_mut();
    // SAFETY: the UTF-16 string is terminated, the file is open, and the
    // converted descriptor is freed once after the kernel makes its copy.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut desc,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let ok = SetKernelObjectSecurity(
            file.as_raw_handle(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            desc,
        );
        let result = if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        LocalFree(desc);
        result
    }
}

fn write(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    write_private(dir, NAME, bytes)
}

pub(super) fn write_private(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, INVALID));
    }
    let tmp = dir.join(format!(".ordinary-{}.tmp", Uuid::new_v4()));
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.access_mode(0x4004_0000).share_mode(0); // GENERIC_WRITE | WRITE_DAC
    }
    let mut file = opts.open(&tmp)?;
    let result = (|| {
        #[cfg(windows)]
        restrict(&file)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dir.join(name))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(super) fn save(dir: &Path, rows: &[Saved]) -> Result<(), String> {
    let _guard = CHECKPOINT_IO.lock().map_err(|_| IO)?;
    if rows.is_empty() {
        return match fs::remove_file(dir.join(NAME)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(IO.into()),
        };
    }
    validate(rows)?;
    let bytes = serde_json::to_vec(rows).map_err(|_| INVALID)?;
    if bytes.len() as u64 > LIMIT {
        return Err(INVALID.into());
    }
    write(dir, &bytes).map_err(|_| IO.into())
}

pub(super) fn read_private(path: &Path) -> Result<Vec<u8>, String> {
    if !path.symlink_metadata().is_ok_and(|m| private(&m)) {
        return Err(INVALID.into());
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000).share_mode(0); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = opts.open(path).map_err(|_| IO)?;
    if !private(&file.metadata().map_err(|_| IO)?) {
        return Err(INVALID.into());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| IO)?;
    if bytes.len() as u64 > LIMIT {
        return Err(INVALID.into());
    }
    Ok(bytes)
}

fn read(path: &Path) -> Result<Vec<Saved>, String> {
    let rows: Vec<Saved> = serde_json::from_slice(&read_private(path)?).map_err(|_| INVALID)?;
    validate(&rows)?;
    Ok(rows)
}

pub(super) fn take(dir: &Path) -> Result<Vec<Saved>, String> {
    let _guard = CHECKPOINT_IO.lock().map_err(|_| IO)?;
    let claim = dir.join(format!(".ordinary-{}.claimed", Uuid::new_v4()));
    match fs::rename(dir.join(NAME), &claim) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(IO.into()),
        Ok(()) => {}
    }
    let rows = read(&claim);
    fs::remove_file(&claim).map_err(|_| IO)?;
    rows
}

#[cfg(unix)]
pub(super) fn gone(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: a positive PID and signal zero check existence without
    // delivering a signal. Denied access or a reused PID must fail closed.
    pid > 1
        && unsafe { libc::kill(pid, 0) } == -1
        && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(windows)]
pub(super) fn gone(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, STILL_ACTIVE},
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    // SAFETY: query-only access to a single process, no signals or writes.
    // A reused PID is treated as active; denied access cannot prove exit.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_INVALID_PARAMETER;
        }
        let mut code = 0;
        let exited = GetExitCodeProcess(h, &mut code) != 0 && code != STILL_ACTIVE as u32;
        CloseHandle(h);
        exited
    }
}

// Core 0.1.23 on Windows starts its default shell with a prompt hook to
// track the working directory. Recognize only that exact argument, never
// execute it or accept generic -Command (including Core's __resume helper).
// Recheck this against the pinned Windows binary on a Core upgrade.
fn core_prompt(options: &[Value]) -> bool {
    let [stay, flag, body] = options else {
        return false;
    };
    stay == "-NoExit"
        && flag == "-Command"
        && body.as_str().is_some_and(|s| {
            s.len() == 266
                && crate::update::sha256(s.as_bytes())
                    == "8e1a9c3b70051f30554792d4f2e14345bf3fe9042181ce6c6f1ae804504a053d"
        })
}

fn shell(argv: &Value) -> Option<String> {
    let (command, options) = argv.as_array()?.split_first()?;
    let name = Path::new(command.as_str()?)
        .file_name()?
        .to_str()?
        .trim_start_matches('-')
        .to_ascii_lowercase();
    let opts: &[&str] = match name.as_str() {
        "sh" | "zsh" | "bash" | "fish" | "dash" | "ksh" | "nu" => {
            &["-l", "-i", "-li", "-il", "--login", "--interactive"]
        }
        "cmd" | "cmd.exe" if cfg!(windows) => &["/d", "/q"],
        "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe" if cfg!(windows) => {
            if core_prompt(options) {
                return Some(name);
            }
            &["-nologo", "-noexit", "-noprofile", "-login"]
        }
        _ => return None,
    };
    options
        .iter()
        .all(|v| {
            v.as_str().is_some_and(|a| {
                opts.iter()
                    .any(|k| *k == a || (cfg!(windows) && k.eq_ignore_ascii_case(a)))
            })
        })
        .then_some(name)
}

/// The caller checks the connected Core ID, model pane ownership and native
/// session history separately. A retained address alone is not a restart:
/// after a normal agent exit the login wrapper can still be running.
pub(super) fn parked(s: &Saved, record: &Value) -> bool {
    let (Some(labels), Some(pid), Some(name)) = (
        record["labels"].as_object(),
        record["pid"].as_u64().and_then(|p| u32::try_from(p).ok()),
        shell(&record["argv"]),
    ) else {
        return false;
    };
    let same_cwd = |v: &Value| {
        let Some(path) = v.as_str().map(Path::new) else {
            return false;
        };
        if path == s.initial_cwd || path == s.cwd {
            return true;
        }
        // Windows PowerShell may expand a short (8.3) directory name.
        // Require a positive filesystem match, never a case-folded prefix.
        #[cfg(windows)]
        if path.is_absolute()
            && let Ok(actual) = path.canonicalize()
        {
            return [&s.initial_cwd, &s.cwd]
                .into_iter()
                .any(|dir| dir.canonicalize().is_ok_and(|p| p == actual));
        }
        false
    };
    let label = |key: &str, value: &str| labels.get(key).map_or(value.is_empty(), |v| v == value);
    let fg = &record["foreground"];
    // On Windows the initial list can predate the first job observation.
    // The root argv alone may also describe Core's own resume operation.
    let foreground_shell = fg["pid"] == pid
        && fg["name"].as_str().is_some_and(|n| {
            let process = n.trim_start_matches('-');
            process.eq_ignore_ascii_case(&name)
                || (cfg!(target_os = "macos")
                    && process == "bash"
                    && name == "sh"
                    && record["argv"][0] == "/bin/sh"
                    && fg["argv"][0] == "/bin/sh")
        })
        && shell(&fg["argv"]).as_ref() == Some(&name)
        && same_cwd(&fg["cwd"]);
    valid(s)
        && record["address"] == s.address
        && record["created_ms"] == s.created_ms
        && record["state"] == "live"
        && record["keep"] == true
        && record["parent"].is_null()
        && record["finished_ms"].is_null()
        && record["reason"].is_null()
        && record["status"].is_null()
        && record["reported"] == false
        && (record["turn"] == 0
            || record["turn"] == s.turn
            || (s.working && s.turn.checked_add(1).is_some_and(|n| record["turn"] == n)))
        && same_cwd(&record["cwd"])
        && foreground_shell
        && label("herdr.space", &s.space)
        && label("herdr.tab", &s.tab_label)
        && label("herdr.launch", &s.launch)
        && labels
            .iter()
            .all(|(k, v)| !k.starts_with("herdr-cn.") || v == "")
        && pid > 1
        && pid != s.pid
        && gone(s.pid)
}

#[cfg(test)]
#[path = "ordinary_store_tests.rs"]
mod tests;
