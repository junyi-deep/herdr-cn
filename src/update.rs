//! herdr-cn: one signed release updates the entire install. Never run hc
//! update or download an unpinned component. Keep stages across crashes,
//! but swap only after the scheduler has durably quiesced.

use herdr_cn_update::{self as network, Release as AppRelease};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::settings::UpdateMode;

const EVERY: Duration = Duration::from_secs(60 * 60);
/// After a failed check or download (offline, a damaged file).
const RETRY: Duration = Duration::from_secs(30 * 60);

/// Where this app is installed: the folder (Linux) or bundle (macOS) an
/// update replaces. Read once: after a swap this process's own file is gone.
fn root() -> Option<PathBuf> {
    static ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    ROOT.get_or_init(find_root).clone()
}

fn find_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let dir = exe.parent()?;
    if cfg!(target_os = "macos") {
        // Herdr CN.app/Contents/MacOS/Herdr
        let bundle = dir.parent()?.parent()?;
        (bundle.extension()? == "app").then(|| bundle.to_path_buf())
    } else {
        // The release folder holds the binary and its icon; cargo's target/ doesn't.
        dir.join("herdr-app.svg").is_file().then(|| dir.to_path_buf())
    }
}

/// The folder or bundle name inside a release tarball.
const PACKED: &str = if cfg!(target_os = "macos") { "Herdr CN.app" } else { "herdr-cn" };

fn beside(root: &Path, suffix: &str) -> PathBuf {
    let mut name = root.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    // macOS: Spotlight skips a folder ending in `.noindex`, so a staged
    // `Herdr CN.app.new` never shows up in search under that name.
    if cfg!(target_os = "macos") {
        name.push(".noindex");
    }
    root.with_file_name(name)
}

/// The UI must not block on proxy authentication or a large package probe.
#[derive(Default)]
struct Probe {
    testing: bool,
    result: Option<String>,
}
static PROBE: Mutex<Probe> = Mutex::new(Probe {
    testing: false,
    result: None,
});

pub fn proxy(request: serde_json::Value) -> Result<serde_json::Value, String> {
    let dir = crate::mods::app_dir();
    let mut probe = PROBE.lock().unwrap();
    let settings = match request["op"].as_str() {
        Some("proxy.get") => network::read(&dir)?,
        Some("proxy.set") if !probe.testing => {
            probe.result = None;
            network::save(&dir, request)?
        }
        Some("proxy.test") if !probe.testing => {
            let config = network::read(&dir)?;
            probe.testing = true;
            probe.result = None;
            std::thread::spawn(move || {
                let result = network::test_connection(&dir);
                let mut probe = PROBE.lock().unwrap();
                probe.testing = false;
                probe.result = Some(result.err().unwrap_or_else(|| "ok".into()));
                drop(probe);
                crate::cn::changed();
            });
            config
        }
        _ => return Err("未知操作或连接测试正在进行 / Unknown operation or test in progress".into()),
    };
    let mut value = settings.public();
    value["testing"] = serde_json::json!(probe.testing);
    value["test"] = serde_json::json!(probe.result);
    Ok(value)
}

/// The core the app runs, from its `server.status`, and a newer release waiting.
#[derive(Clone, Default, serde::Serialize)]
pub struct CoreInfo {
    pub version: Option<String>,
    /// A package manager that owns it (homebrew, nix, mise): never updated by the app.
    pub managed: Option<String>,
    pub ready: Option<String>,
    pub updating: bool,
    pub error: Option<String>,
}

static CORE: Mutex<CoreInfo> = Mutex::new(CoreInfo {
    version: None,
    managed: None,
    ready: None,
    updating: false,
    error: None,
});

pub fn core() -> CoreInfo {
    CORE.lock().unwrap().clone()
}

/// What the connected core says about itself (on connect and every reconnect).
pub fn set_core(version: Option<String>, managed: Option<String>) {
    let mut c = CORE.lock().unwrap();
    if let (Some(have), Some(ready)) = (&version, &c.ready)
        && !newer(ready, have)
    {
        c.ready = None;
    }
    c.version = version;
    c.managed = managed;
    if c.managed.is_some() {
        c.error = None;
    }
}

fn checks_app() -> Option<PathBuf> {
    root().filter(|_| option_env!("HERDR_APP_RELEASE").is_some())
}

#[derive(Default)]
struct State {
    mode: UpdateMode,
    checks: bool,
    checking: bool,
    checked: Option<u64>,
    check_failed: bool,
    refresh: bool,
    manual_check: bool,
    download: Option<AppRelease>,
    offer: Option<AppRelease>,
    ready: Option<String>,
    applied: bool,
    downloading: bool,
    error: Option<String>,
}

#[derive(Default)]
struct Updater {
    state: Mutex<State>,
    wake: Condvar,
}

static UPDATER: LazyLock<Updater> = LazyLock::new(Updater::default);

static OFF_BY_ENV: LazyLock<bool> = LazyLock::new(|| env_disables_updates(std::env::var_os("HERDR_APP_NO_UPDATE").as_deref()));

fn env_disables_updates(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|value| {
        let value = value.to_string_lossy();
        !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
    })
}

pub fn disabled_by_env() -> bool {
    *OFF_BY_ENV
}

pub fn background_updates_allowed() -> bool {
    !disabled_by_env() && UPDATER.state.lock().unwrap().mode != UpdateMode::Off
}

pub fn set_mode(mode: UpdateMode) {
    UPDATER.set_mode(mode);
}

pub fn ready() -> Option<String> {
    UPDATER.state.lock().unwrap().ready.clone()
}

pub fn available_for_notification() -> Option<String> {
    UPDATER.state.lock().unwrap().available_for_notification().map(str::to_owned)
}

impl State {
    fn available(&self) -> Option<&str> {
        self.offer
            .as_ref()
            .map(|offer| offer.version.as_str())
            .filter(|version| self.ready.as_deref().is_none_or(|ready| newer(version, ready)))
    }

    fn available_for_notification(&self) -> Option<&str> {
        self.available().filter(|_| !(self.mode == UpdateMode::Auto && self.downloading))
    }
}

enum Action {
    Check { manual: bool },
    Download(AppRelease),
}

impl Updater {
    fn set_mode(&self, mode: UpdateMode) {
        let mut state = self.state.lock().unwrap();
        if state.mode != mode {
            state.mode = mode;
            state.refresh = mode != UpdateMode::Off;
            self.wake.notify_one();
        }
    }

    fn check_now(&self) -> Result<(), &'static str> {
        let mut state = self.state.lock().unwrap();
        if !state.checks {
            return Err("this build does not check for updates");
        }
        if !state.checking {
            state.manual_check = true;
            self.wake.notify_one();
        }
        Ok(())
    }

    fn download(&self) -> Result<(), &'static str> {
        let mut state = self.state.lock().unwrap();
        if !state.checks {
            return Err("this build does not check for updates");
        }
        if state.available().is_none() {
            return Err("no update is available to download");
        }
        if !state.downloading {
            state.download = state.offer.clone();
            state.downloading = true;
            state.error = None;
            self.wake.notify_one();
        }
        Ok(())
    }

    fn next_action(&self, deadline: Instant) -> Action {
        let mut state = self.state.lock().unwrap();
        loop {
            if let Some(release) = state.download.take() {
                return Action::Download(release);
            }
            if state.manual_check || (state.mode != UpdateMode::Off && (state.refresh || Instant::now() >= deadline)) {
                let manual = std::mem::take(&mut state.manual_check);
                state.refresh = false;
                state.checking = true;
                return Action::Check { manual };
            }
            state = if state.mode == UpdateMode::Off {
                self.wake.wait(state).unwrap()
            } else {
                self.wake
                    .wait_timeout(state, deadline.saturating_duration_since(Instant::now()))
                    .unwrap()
                    .0
            };
        }
    }

    fn check(&self, root: &Path, manual: bool) -> Duration {
        let result = if manual || self.state.lock().unwrap().mode != UpdateMode::Off {
            self.check_app(root)
        } else {
            Ok(())
        };
        let succeeded = result.is_ok();
        if let Err(error) = &result {
            tracing::warn!("update check: {error}");
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut state = self.state.lock().unwrap();
        if manual || state.mode != UpdateMode::Off {
            state.checked = checked_at(succeeded, now);
            if !succeeded || state.check_failed {
                state.error = result.err();
            }
            state.check_failed = !succeeded;
        }
        state.checking = false;
        if succeeded { EVERY } else { RETRY }
    }

    fn check_app(&self, root: &Path) -> Result<(), String> {
        let fetched = network::latest(&crate::mods::app_dir())?;
        let release = newer(&fetched.version, env!("CARGO_PKG_VERSION")).then_some(fetched);
        let verify = {
            let state = self.state.lock().unwrap();
            if state.applied {
                return Ok(());
            }
            state.ready.is_some() || release.is_some()
        };
        let ready = if verify { verified_stage(root) } else { None };
        {
            let mut state = self.state.lock().unwrap();
            if state.applied {
                return Ok(());
            }
            if verify {
                state.ready = ready;
            }
            if state.offer.as_ref().map(|r| &r.version) != release.as_ref().map(|r| &r.version) {
                state.error = None;
            }
            state.offer = release.clone();
            if state.mode != UpdateMode::Auto || state.downloading || state.available().is_none() {
                return Ok(());
            }
            state.downloading = true;
        }
        self.stage(root, release.unwrap(), false)
    }

    fn stage(&self, root: &Path, release: AppRelease, manual: bool) -> Result<(), String> {
        let result = self.stage_release(root, &release, manual);
        let mut state = self.state.lock().unwrap();
        state.downloading = false;
        state.error = result.as_ref().err().cloned();
        result
    }

    fn stage_release(&self, root: &Path, release: &AppRelease, manual: bool) -> Result<(), String> {
        let allowed = |state: &State| !state.applied && (manual || state.mode == UpdateMode::Auto);
        if !allowed(&self.state.lock().unwrap()) {
            return Ok(());
        }
        let version = &release.version;
        if !crate::update_notes::has(version) {
            crate::update_notes::cache(&release.notes, manual);
        }
        tracing::info!("downloading Herdr {version}");
        let work = beside(root, ".download");
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
        let result = unpack(release, &work).and_then(|unpacked| {
            if version_of(&unpacked).as_ref() != Some(version) {
                return Err(format!("the download doesn't run as {version}"));
            }
            let mut state = self.state.lock().unwrap();
            if !allowed(&state) {
                return Ok(());
            }
            let staged = beside(root, ".new");
            let receipt = beside(root, ".new.json");
            let _ = std::fs::remove_file(&receipt);
            let _ = std::fs::remove_dir_all(&staged);
            state.ready = None;
            std::fs::rename(&unpacked, &staged).map_err(|e| format!("{}: {e}", staged.display()))?;
            // Outside the bundle: writing a receipt must not change its signature.
            std::fs::write(receipt, &release.receipt).map_err(|e| e.to_string())?;
            state.ready = Some(version.clone());
            Ok(())
        });
        let _ = std::fs::remove_dir_all(&work);
        result
    }
}

/// For the settings screen: both programs, what's waiting, when we last looked.
pub fn status() -> serde_json::Value {
    let (app, mode, ready, checked, failed, checks, checking) = {
        let state = UPDATER.state.lock().unwrap();
        let app = serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "ready": state.ready,
            "available": state.available(),
            "downloading": state.downloading,
            "error": state.error,
            "updates": checks_app().is_some() && !disabled_by_env(),
        });
        (
            app,
            state.mode,
            state.ready.clone(),
            state.checked,
            state.check_failed,
            state.checks,
            state.checking || state.manual_check,
        )
    };
    serde_json::json!({
        "app": app,
        "notes": crate::update_notes::notes(ready.as_deref()),
        "core": core(),
        "mode": mode,
        "off_because": disabled_by_env().then_some("HERDR_APP_NO_UPDATE"),
        "checked": checked,
        "check_failed": failed,
        "checks": checks,
        "checking": checking,
    })
}

pub fn check_now() -> Result<(), &'static str> {
    UPDATER.check_now()
}

pub fn download() -> Result<(), &'static str> {
    UPDATER.download()
}

/// Release builds start the worker even in Off, where it waits for a manual check or a mode change.
pub fn start() {
    if disabled_by_env() {
        return;
    }
    let Some(app) = checks_app() else {
        tracing::info!("a build from source: no updates");
        return;
    };
    {
        let mut state = UPDATER.state.lock().unwrap();
        state.checks = true;
        state.refresh = false;
        state.ready = verified_stage(&app);
    }
    std::thread::spawn(move || {
        let mut deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match UPDATER.next_action(deadline) {
                Action::Check { manual } => {
                    let wait = UPDATER.check(&app, manual);
                    deadline = Instant::now() + wait;
                }
                Action::Download(release) => {
                    if let Err(error) = UPDATER.stage(&app, release, true) {
                        tracing::warn!("update download: {error}");
                        crate::telemetry::count("app_update_failed");
                    }
                }
            }
        }
    });
}

fn checked_at(succeeded: bool, now: u64) -> Option<u64> {
    succeeded.then_some(now)
}

/// Kept for API compatibility. Core is a component of the verified app.
pub fn update_core() {
    CORE.lock().unwrap().error = Some("请通过完整应用升级 Core / Core is updated with the app".into());
}

fn unpack(release: &AppRelease, work: &Path) -> Result<PathBuf, String> {
    let tarball = work.join("app.tar.gz");
    release.fetch(&crate::mods::app_dir(), &tarball)?;
    run(crate::spawn::command(system("tar")).arg("-xzf").arg(&tarball).arg("-C").arg(work))?;
    let app = work.join(PACKED);
    release.verify_tree(&app)?;
    let bin = exe_in(&app);
    let directory = bin.parent().ok_or("Missing application directory")?;
    let core = directory.join(format!("herdr-core{}", std::env::consts::EXE_SUFFIX));
    let output = crate::spawn::command(core).arg("--version").output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    if !output.status.success()
        || text.split_whitespace().last() != Some(release.core.as_str())
        || !directory.join(format!("herdr-cn-report{}", std::env::consts::EXE_SUFFIX)).is_file()
        || (cfg!(windows) && (!directory.join("hc.exe").is_file() || !directory.join("conpty/conpty.dll").is_file() || !directory.join("conpty/x64/OpenConsole.exe").is_file()))
    {
        return Err("升级包组件缺失或 Core 版本不匹配 / Incomplete package or wrong Core".into());
    }
    if cfg!(target_os = "macos") {
        // Authority is absent at -dv, even for a Developer ID release.
        let signature = Command::new("/usr/bin/codesign")
            .arg("-dvv")
            .arg(&app)
            .output()
            .map_err(|e| format!("codesign: {e}"))?;
        prepare_macos_bundle(&app, &signature)?;
    }
    Ok(app)
}

fn prepare_macos_bundle(app: &Path, signature: &std::process::Output) -> Result<(), String> {
    if !signature.status.success() {
        return Err(format!(
            "cannot determine app signature: {}",
            String::from_utf8_lossy(&signature.stderr).trim()
        ));
    }
    release_signature(true, &String::from_utf8_lossy(&signature.stderr))?;
    run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(app))
}

fn release_signature(success: bool, signature: &str) -> Result<bool, String> {
    if success
        && signature
            .lines()
            .any(|line| line.starts_with("Authority=Developer ID Application:"))
    {
        Ok(true)
    } else if (success && signature.lines().any(|line| line == "Signature=adhoc"))
        || (!success && signature.lines().any(|line| line.ends_with(": code object is not signed at all")))
    {
        Ok(false)
    } else {
        Err(format!("cannot determine app signature: {}", signature.trim()))
    }
}

/// curl and tar: on Windows its own (System32), since Git's tar, often first
/// on PATH, takes `C:\...` for a remote host.
pub fn system(name: &str) -> PathBuf {
    match std::env::var_os("SystemRoot").filter(|_| cfg!(windows)) {
        Some(root) => PathBuf::from(root).join("System32").join(format!("{name}.exe")),
        None => PathBuf::from("/usr/bin").join(name),
    }
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{:?}: {e}", cmd.get_program()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("{:?}: {}", cmd.get_program(), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn exe_in(app: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        app.join("Contents/MacOS/Herdr")
    } else {
        app.join(format!("herdr-app{}", std::env::consts::EXE_SUFFIX))
    }
}

/// What `herdr-app --version` says in this folder or bundle (`0.2.0`).
fn version_of(app: &Path) -> Option<String> {
    let out = crate::spawn::command(exe_in(app))
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return None;
    }
    text.trim().strip_prefix("herdr-app ").map(str::to_owned)
}

/// `a` is a later version than `b` (semver; `0.2.0-rc.1` comes before `0.2.0`).
pub(crate) fn newer(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> (Vec<u64>, Option<&str>) {
        let (core, pre) = v
            .trim_start_matches('v')
            .split_once('-')
            .map_or((v.trim_start_matches('v'), None), |(c, p)| (c, Some(p)));
        (core.split('.').map(|n| n.parse().unwrap_or(0)).collect(), pre)
    }
    let ((ca, pa), (cb, pb)) = (parts(a), parts(b));
    match ca.cmp(&cb) {
        std::cmp::Ordering::Equal => match (pa, pb) {
            (None, Some(_)) => true,
            (Some(x), Some(y)) => x > y,
            _ => false,
        },
        o => o == std::cmp::Ordering::Greater,
    }
}

/// A receipt is published only after the archive and its executable were verified.
/// Legacy stages without one are left for the normal checker to download again.
fn staged_version(root: &Path) -> Option<String> {
    let staged = beside(root, ".new");
    let receipt = beside(root, ".new.json");
    let release = network::manifest(&std::fs::read(&receipt).ok()?).ok()?;
    if let Err(e) = release.verify_tree(&staged) {
        tracing::warn!("update: {e}");
        return None;
    }
    (version_of(&staged).as_deref() == Some(release.version.as_str())).then_some(release.version)
}

fn verified_stage(root: &Path) -> Option<String> {
    staged_version(root).filter(|version| newer(version, env!("CARGO_PKG_VERSION")))
}

/// Windows can't rename a folder that is a process's working directory, and a
/// launcher or shortcut may start the app in its own folder. Leave it before
/// the core and terminals inherit it, or no update could ever be put in place.
pub fn leave_install_folder() {
    if !cfg!(windows) {
        return;
    }
    let (Some(root), Ok(cwd)) = (root(), std::env::current_dir()) else {
        return;
    };
    if cwd.canonicalize().is_ok_and(|cwd| cwd.starts_with(&root))
        && let Some(home) = std::env::home_dir()
        && let Err(e) = std::env::set_current_dir(&home)
    {
        tracing::warn!("update: cannot leave the install folder for {}: {e}", home.display());
    }
}

/// Puts the downloaded version in place of this one. The running app keeps
/// its files open, so it can go on until it quits. Ok(false) means nothing is ready.
/// Windows lets a running program's folder be renamed, not deleted: the old
/// one goes on the next start (`after_update`).
#[derive(Clone, Copy)]
pub enum Apply {
    Automatic,
    Explicit,
}

fn allows_apply(mode: UpdateMode, env_disabled: bool, apply: Apply) -> bool {
    !env_disabled && (mode == UpdateMode::Auto || matches!(apply, Apply::Explicit))
}

pub fn apply(apply: Apply) -> std::io::Result<bool> {
    let Some(root) = checks_app() else { return Ok(false) };
    let mut state = UPDATER.state.lock().unwrap();
    if !allows_apply(state.mode, disabled_by_env(), apply) || state.ready.is_none() {
        return Ok(false);
    }
    if state.ready != verified_stage(&root) {
        state.ready = None;
        let error = "暂存包已损坏，请重新下载 / Staged update failed integrity check";
        state.error = Some(error.into());
        return Err(std::io::Error::other(error));
    }
    let owner = OWNER
        .get()
        .ok_or_else(|| std::io::Error::other("Core 或数据库尚未就绪 / Runtime not healthy"))?;
    if let Err(e) = crate::cn::prepare_update() {
        state.error = Some(e.clone());
        return Err(std::io::Error::other(e));
    }
    let marker_body = serde_json::json!({"from":env!("CARGO_PKG_VERSION"),"to":state.ready,"core_id":owner});
    if let Err(error) = crate::persist::write_atomic(&marker(), marker_body.to_string()).and_then(|_| swap(&root)) {
        let _ = std::fs::remove_file(marker());
        crate::cn::update_aborted();
        state.error = Some(format!("替换失败，请关闭占用文件的程序后重试 / Swap blocked ({error})"));
        return Err(error);
    }
    state.ready = None;
    state.applied = true;
    Ok(true)
}

// APFS supports an atomic exchange, including for bundles in use. At all
// times the user's launcher points at either the old or the new program.
#[cfg(target_os = "macos")]
fn replace_install(root: &Path, staged: &Path, old: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(root.as_os_str().as_bytes())?;
    let to = CString::new(staged.as_os_str().as_bytes())?;
    // SAFETY: both paths are NUL-terminated and live for the duration of the call.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // The install already succeeded. A failure to move the backup is recoverable.
    if let Err(e) = std::fs::rename(staged, old) {
        tracing::warn!("update: previous bundle retained at {}: {e}", staged.display());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn replace_install(root: &Path, staged: &Path, old: &Path) -> std::io::Result<()> {
    fn move_dir(from: &Path, to: &Path) -> std::io::Result<()> {
        for wait in [50, 100, 200] {
            match std::fs::rename(from, to) {
                Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => std::thread::sleep(Duration::from_millis(wait)),
                result => return result,
            }
        }
        std::fs::rename(from, to)
    }
    move_dir(root, old)?;
    if let Err(error) = move_dir(staged, root) {
        if let Err(rollback) = move_dir(old, root) {
            return Err(std::io::Error::other(format!(
                "替换失败，请从 {} 恢复程序 / Restore the previous folder ({error}, {rollback})",
                old.display()
            )));
        }
        return Err(error);
    }
    Ok(())
}

fn swap(root: &Path) -> std::io::Result<()> {
    let staged = beside(root, ".new");
    let old = beside(root, ".old");
    if old.exists() {
        std::fs::remove_dir_all(&old)?
    }
    replace_install(root, &staged, &old)?;
    let _ = std::fs::remove_file(beside(root, ".new.json"));
    Ok(())
}

/// Opens the app again once this process has exited (after `apply`).
pub fn relaunch() -> bool {
    relaunch_expected(None)
}

fn relaunch_exe(root: Option<PathBuf>, expected: Option<&str>) -> Option<PathBuf> {
    match (root, expected) {
        (Some(root), _) => Some(exe_in(&root)),
        (None, None) => std::env::current_exe().ok(),
        (None, Some(_)) => None,
    }
}

#[cfg(windows)]
fn relaunch_expected(expected: Option<&str>) -> bool {
    let Some(exe) = relaunch_exe(root(), expected) else { return false };
    // Windows PowerShell Start-Process expects an ordinary drive path.
    // Pass it as data, never as interpolated PowerShell source.
    let exe = exe.to_string_lossy();
    let exe = exe.strip_prefix(r"\\?\")
        .filter(|s| s.as_bytes().get(1..3) == Some(b":\\"))
        .unwrap_or(&exe);
    let script = format!(
        "Wait-Process -Id {} -ErrorAction SilentlyContinue; Start-Process -FilePath $env:HERDR_CN_RELAUNCH_PATH",
        std::process::id()
    );
    let mut command = crate::spawn::command(system(r"WindowsPowerShell\v1.0\powershell"));
    command.env("HERDR_CN_RELAUNCH_PATH", exe);
    if let Some(expected) = expected {
        command.env("HERDR_APP_UPDATE_EXPECTED", expected);
    }
    let spawned = command
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("update: cannot reopen the app: {e}");
            false
        }
    }
}

/// Opens the app again once this process has exited (after `apply`).
#[cfg(unix)]
fn relaunch_expected(expected: Option<&str>) -> bool {
    let root = root();
    let bundle = cfg!(target_os = "macos") && expected.is_none() && root.is_some();
    let target = if bundle { root } else { relaunch_exe(root, expected) };
    let Some(target) = target else { return false };
    let open = if bundle { r#"open "$@""# } else { r#"exec "$1""# };
    let script = format!("while kill -0 \"$0\" 2>/dev/null; do sleep 0.1; done; {open}");
    let spawned = {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(if bundle { "/bin/sh" } else { "sh" });
        if let Some(expected) = expected {
            command.env("HERDR_APP_UPDATE_EXPECTED", expected);
        }
        command.arg("-c").arg(script).arg(std::process::id().to_string());
        if bundle && let Some(value) = std::env::var_os("HERDR_APP_NO_UPDATE") {
            let mut assignment = std::ffi::OsString::from("HERDR_APP_NO_UPDATE=");
            assignment.push(value);
            command.arg("--env").arg(assignment);
        }
        command
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
    };
    match spawned {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("update: cannot reopen the app: {e}");
            false
        }
    }
}

fn marker() -> PathBuf {
    crate::mods::app_dir().join(".updated")
}

static OWNER: OnceLock<String> = OnceLock::new();

/// A helper locked by a previous Core must not be killed. The local restart
/// RPC leaves programs running under their existing terminal holders.
pub fn restart_bundled() -> Result<(), String> {
    if checks_app().is_none() || !marker().exists() {
        return Ok(());
    }
    let failure = "无法验证升级的 Core 会话，请检查运行目录 / Cannot verify upgraded Core ownership";
    let marker: serde_json::Value = serde_json::from_slice(&std::fs::read(marker()).map_err(|e| e.to_string())?).map_err(|_| failure)?;
    if marker["to"] != env!("CARGO_PKG_VERSION") {
        return Ok(());
    }
    let (session, socket) = crate::core_bin::endpoint(&crate::mods::app_dir());
    let owner = marker["core_id"].as_str().filter(|v| !v.is_empty()).ok_or(failure)?;
    let call = |action: &str| -> Result<serde_json::Value, String> {
        let out = crate::core_bin::command()
            .env("HC_SESSION", &session)
            .env("HC_SOCKET", &socket)
            .args(["--json", "server", action])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(failure.into());
        }
        serde_json::from_slice(&out.stdout).map_err(|_| failure.into())
    };
    // status may not start a stopped Core. The normal connect path handles that.
    let Ok(status) = call("status") else { return Ok(()) };
    if status["core"]["id"] != owner {
        return Err(failure.into());
    }
    if status["version"] != crate::core_bin::PIN || cfg!(windows) {
        let next = call("restart")?;
        if next["core"]["id"] != owner || next["version"] != crate::core_bin::PIN {
            return Err(failure.into());
        }
    }
    Ok(())
}

fn matches_update(marker: &serde_json::Value, owner: &str) -> bool {
    marker["to"] == env!("CARGO_PKG_VERSION") && !owner.is_empty() && marker["core_id"] == owner
}

/// Only called after the host has validated Core and opened/migrated the
/// scheduler database. Never roll old code onto a newer database automatically.
pub fn after_update(connected: std::sync::Arc<crate::hc::Core>) {
    let Some(root) = checks_app() else { return };
    let Some(owner) = connected.hello["core"]["id"].as_str() else {
        return;
    };
    let owner = owner.to_owned();
    if matches!(marker().try_exists(), Ok(false)) {
        let _ = OWNER.set(owner);
        return;
    }
    std::thread::spawn(move || {
        let expected = std::fs::read(marker()).ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .is_some_and(|record| matches_update(&record, &owner));
        if !expected || !connected
            .call("server.status", serde_json::json!({}))
            .is_ok_and(|s| s["version"] == crate::core_bin::PIN && s["core"]["id"] == connected.hello["core"]["id"])
        {
            UPDATER.state.lock().unwrap().error =
                Some("升级版本或 Core 健康检查失败，已保留旧版本 / Update health check failed. Previous version retained".into());
            return;
        }
        let old = beside(&root, ".old");
        if old.exists()
            && let Err(err) = std::fs::remove_dir_all(&old)
        {
            tracing::warn!("Waiting for old program handles to close: {err}");
        }
        if std::fs::remove_file(marker()).is_ok() {
            let _ = OWNER.set(owner);
        } else {
            UPDATER.state.lock().unwrap().error = Some("升级记录无法清理，请检查目录权限 / Cannot clear upgrade marker. Check permissions".into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_or_foreign_core_never_authorizes_cleanup() {
        let record = serde_json::json!({"to":env!("CARGO_PKG_VERSION"),"core_id":"mine"});
        assert!(matches_update(&record, "mine"));
        assert!(!matches_update(&record, "another"));
        assert!(!matches_update(&serde_json::json!({"to":"1.2.3-other","core_id":"mine"}), "mine"));
        assert!(!matches_update(&serde_json::json!({}), "mine"));
    }

    #[test]
    fn no_update_env_matches_package_manager_values() {
        use std::ffi::OsStr;

        assert!(!env_disables_updates(None));
        for value in ["", "0", "false", "False", "FALSE"] {
            assert!(!env_disables_updates(Some(OsStr::new(value))), "{value:?}");
        }
        for value in ["1", "true", "yes", "homebrew", "no"] {
            assert!(env_disables_updates(Some(OsStr::new(value))), "{value:?}");
        }
    }

    #[test]
    fn commands_report_unavailable_checks_and_downloads() {
        let updater = Updater::default();
        assert_eq!(updater.check_now(), Err("this build does not check for updates"));
        assert_eq!(updater.download(), Err("this build does not check for updates"));
        updater.state.lock().unwrap().checks = true;
        assert_eq!(updater.download(), Err("no update is available to download"));
    }

    #[test]
    fn automatic_download_keeps_the_version_without_notifying() {
        let mut state = State {
            offer: Some({
                let mut app = AppRelease::default();
                app.version = "99.0.0".into();
                app
            }),
            downloading: true,
            ..State::default()
        };
        assert_eq!(state.available(), Some("99.0.0"));
        assert_eq!(state.available_for_notification(), None);
        state.downloading = false;
        state.error = Some("offline".into());
        assert_eq!(state.available_for_notification(), Some("99.0.0"));
    }

    #[test]
    fn swap_policy_respects_mode_and_opt_out() {
        for mode in [UpdateMode::Auto, UpdateMode::Notify, UpdateMode::Off] {
            assert_eq!(allows_apply(mode, false, Apply::Automatic), mode == UpdateMode::Auto);
            assert!(allows_apply(mode, false, Apply::Explicit));
            assert!(!allows_apply(mode, true, Apply::Explicit));
            assert!(!allows_apply(mode, true, Apply::Automatic));
        }
    }

    #[test]
    fn plain_restart_reopens_source_build_but_update_requires_installation() {
        assert_eq!(relaunch_exe(None, None), std::env::current_exe().ok());
        assert_eq!(relaunch_exe(None, Some("1.0")), None);
        let root = PathBuf::from("install");
        assert_eq!(relaunch_exe(Some(root.clone()), None), Some(exe_in(&root)));
    }

    #[test]
    fn a_forged_receipt_cannot_invoke_a_staged_program() {
        let work = std::env::temp_dir().join(format!("herdr-cn-forged-{}", std::process::id()));
        let root = work.join(PACKED);
        let exe = exe_in(&beside(&root, ".new"));
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"invalid").unwrap();
        std::fs::write(beside(&root, ".new.json"), r#"{"version":"99.0.0"}"#).unwrap();
        assert!(verified_stage(&root).is_none());
        assert_eq!(checked_at(false, 100), None);
        assert_eq!(checked_at(true, 200), Some(200));
        std::fs::remove_dir_all(work).unwrap();
    }

    // Windows' remove_dir_all deletes the file blocker, so the swap goes through there.
    #[cfg(unix)]
    #[test]
    fn failed_swap_keeps_the_download_and_reports_the_os_error() {
        let work = std::env::temp_dir().join(format!("herdr-update-blocked-{}", std::process::id()));
        let root = work.join(PACKED);
        let staged = beside(&root, ".new");
        let receipt = beside(&root, ".new.json");
        let old = beside(&root, ".old");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&staged).unwrap();
        std::fs::write(&receipt, r#"{"version":"9.9.9"}"#).unwrap();
        // A file at the backup path blocks renaming the installed folder.
        std::fs::write(&old, "blocker").unwrap();
        let error = swap(&root).unwrap_err();
        assert!(error.raw_os_error().is_some(), "{error}");
        assert!(root.is_dir());
        assert!(staged.is_dir());
        assert!(receipt.is_file());
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "blocker");
        std::fs::remove_dir_all(work).unwrap();
    }

    #[test]
    fn replacing_a_bundle_preserves_the_previous_copy_and_user_files() {
        let work = std::env::temp_dir().join(format!("herdr-cn-swap-{}", std::process::id()));
        let root = work.join(PACKED);
        let staged = beside(&root, ".new");
        for (dir, version) in [(&root, "old"), (&staged, "new")] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("component"), version).unwrap();
        }
        std::fs::write(work.join("missions.sqlite"), "untouched").unwrap();
        swap(&root).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("component")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(beside(&root, ".old").join("component")).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(work.join("missions.sqlite")).unwrap(), "untouched");
        std::fs::remove_dir_all(work).unwrap();
    }

    #[test]
    fn failed_install_restores_the_previous_version() {
        let work = std::env::temp_dir().join(format!("herdr-update-rollback-{}", std::process::id()));
        let root = work.join(PACKED);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("previous"), "keep me").unwrap();
        // The missing stage fails only after the installed folder was moved.
        let error = swap(&root).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(std::fs::read_to_string(root.join("previous")).unwrap(), "keep me");
        assert!(!beside(&root, ".old").exists());
        std::fs::remove_dir_all(work).unwrap();
    }

    #[test]
    fn signature_inspection_fails_closed() {
        let release = include_str!("../scripts/fixtures/codesign/developer-id.txt");
        let adhoc = include_str!("../scripts/fixtures/codesign/adhoc.txt");
        let unsigned = include_str!("../scripts/fixtures/codesign/unsigned.txt");
        assert_eq!(release_signature(true, release), Ok(true));
        assert_eq!(release_signature(true, adhoc), Ok(false));
        assert_eq!(release_signature(false, unsigned), Ok(false));
        for (success, output) in [
            (false, release),
            (false, adhoc),
            (true, unsigned),
            (true, ""),
            (false, "codesign: internal error"),
            (true, "Authority=Apple Development: Someone"),
        ] {
            assert!(
                release_signature(success, output)
                    .unwrap_err()
                    .starts_with("cannot determine app signature:")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn unknown_signature_does_not_modify_the_bundle() {
        use std::os::unix::process::ExitStatusExt;
        let work = std::env::temp_dir().join(format!("herdr-unknown-signature-{}", std::process::id()));
        let plist = work.join("Contents/Info.plist");
        std::fs::create_dir_all(plist.parent().unwrap()).unwrap();
        std::fs::write(&plist, "unchanged plist").unwrap();
        let signature = std::process::Output {
            status: std::process::ExitStatus::from_raw(1 << 8),
            stdout: Vec::new(),
            stderr: b"codesign: internal error".to_vec(),
        };
        assert_eq!(
            prepare_macos_bundle(&work, &signature),
            Err("cannot determine app signature: codesign: internal error".into())
        );
        assert_eq!(std::fs::read_to_string(plist).unwrap(), "unchanged plist");
        assert_eq!(std::fs::read_dir(work.join("Contents")).unwrap().count(), 1);
        std::fs::remove_dir_all(work).unwrap();
    }

    #[test]
    fn versions_compare_like_semver() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("0.10.0", "0.9.0"));
        assert!(newer("1.0.0", "1.0.0-rc.1"));
        assert!(!newer("1.0.0-rc.1", "1.0.0"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn sha256_is_hex() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
