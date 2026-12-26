//! App-owned bridge. A mod subscribes through the same invalidation path as
//! spaces and panes. Neither the database nor the dispatcher lives in a view.
mod adapter;
pub(crate) mod claude_paste;
mod clipboard_file;
mod proxy;
pub(crate) mod team_mod;
pub(crate) mod ordinary;
mod ordinary_args;
pub(crate) mod ordinary_names;
mod ordinary_store;
pub(crate) mod relocate;
pub(crate) mod team_control;
mod sources;
pub mod import;
#[cfg(test)]
mod real_tests;

mod language;
mod tips;
#[cfg(windows)]
mod windows_cli;
pub use tips::control;
use crate::{hc::Core, mods};
use herdr_cn_runtime::Runtime;
pub use language::activate as load_language;
pub use language::{chinese, command_description, tr};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
static CORE: RwLock<Option<Arc<Core>>> = RwLock::new(None);
static STOPPING: AtomicBool = AtomicBool::new(false);
static CHANGES: AtomicU64 = AtomicU64::new(1);
static PREFERENCES: OnceLock<RwLock<Preferences>> = OnceLock::new();

pub(crate) use team_control::mode::{apply_team_mode, team_mode};

pub(crate) fn team_enabled() -> bool {
    RUNTIME.get().is_none() || runtime().and_then(Runtime::team_mode_flags)
        .is_ok_and(|v| v["enabled"] == true)
}

pub(crate) fn suspended_workspace(space: &str) -> bool {
    RUNTIME.get().is_some() && runtime().and_then(|rt| rt.suspended_workspace(space)).unwrap_or(true)
}

pub(crate) fn workspace_teams(space: &str) -> Result<Value, String> {
    if RUNTIME.get().is_none() {
        return Ok(json!([]));
    }
    runtime()?.workspace_teams(space)
}

pub(crate) fn suspended_team(id: &str) -> bool {
    RUNTIME.get().is_some() && runtime().and_then(|rt| rt.suspended_team(id)).unwrap_or(true)
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Preferences {
    locale: String,
    claude: String,
    codex: String,
    #[serde(skip)]
    errors: std::collections::BTreeMap<String, String>,
    #[serde(skip)]
    automatic: std::collections::BTreeSet<String>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            locale: "zh-CN".into(),
            claude: String::new(),
            codex: String::new(),
            errors: Default::default(),
            automatic: Default::default(),
        }
    }
}
fn settings_path() -> PathBuf {
    mods::app_dir().join("preferences.json")
}
fn preferences() -> &'static RwLock<Preferences> {
    PREFERENCES.get_or_init(|| {
        let mut p: Preferences = std::fs::read(settings_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        for (name, path) in [("claude", &mut p.claude), ("codex", &mut p.codex)] {
            if path.is_empty() {
                p.automatic.insert(name.into());
                *path = discover(name).unwrap_or_default();
            }
        }
        p.check_paths();
        RwLock::new(p)
    })
}
impl Preferences {
    fn check_paths(&mut self) {
        self.errors.clear();
        for (name, path) in [("claude", &self.claude), ("codex", &self.codex)] {
            if !path.is_empty() && let Err(e) = launcher(name, Path::new(path)) {
                self.errors.insert(name.into(), e);
            }
        }
    }

    fn snapshot(&self) -> Value {
        let mut data = json!(self);
        data["cli_errors"] = json!(self.errors);
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
            let mut enabled = 1i32;
            // SAFETY: SPI_GETCLIENTAREAANIMATION writes a single Windows BOOL.
            let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut enabled as *mut i32).cast(), 0) };
            data["reduce_motion"] = json!(ok != 0 && enabled == 0);
        }
        data
    }
}

#[cfg(windows)]
use windows_cli::{discover, launcher};

#[cfg(not(windows))]
fn launcher(agent: &str, path: &Path) -> Result<Vec<String>, String> {
    if !executable(path) {
        return Err(format!("找不到 {agent} CLI，请在设置中指定可执行文件 / Select installed {agent} executable · {}", path.display()));
    }
    Ok(vec![path.to_string_lossy().into_owned()])
}

#[cfg(not(windows))]
fn discover(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = [
        mods::home().join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    dirs.into_iter()
        .chain(std::env::split_paths(&path))
        .filter(|p| p.is_absolute())
        .map(|p| p.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        .find(|p| executable(p))
        .and_then(|p| p.to_str().map(str::to_owned))
}
fn executable(path: &Path) -> bool {
    if !path.is_absolute() || !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(windows)]
    {
        path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    }
}
pub fn agent_path(name: &str) -> Option<String> {
    let p = preferences().read().unwrap();
    let path = match name {
        "claude" => &p.claude,
        "codex" => &p.codex,
        _ => return None,
    };
    (!path.is_empty()).then(|| path.clone())
}
fn save_preferences(mut req: Value) -> Result<Value, String> {
    let mut guard = preferences().write().unwrap();
    let mut p = serde_json::to_value(&*guard).unwrap();
    for key in ["locale", "claude", "codex"] {
        if let Some(value) = req.get_mut(key) {
            p[key] = value.take();
        }
    }
    let mut next: Preferences = serde_json::from_value(p.clone()).map_err(|e| e.to_string())?;
    if !matches!(next.locale.as_str(), "zh-CN" | "en") {
        return Err("语言无效 / Invalid language".into());
    }
    next.automatic.clone_from(&guard.automatic);
    for (name, path, previous) in [
        ("claude", &mut next.claude, &guard.claude),
        ("codex", &mut next.codex, &guard.codex),
    ] {
        if req.get(name).is_none() || (path == previous && !path.is_empty()) {
            continue;
        }
        if path.is_empty() {
            next.automatic.insert(name.into());
            *path = discover(name).unwrap_or_default();
        } else {
            launcher(name, Path::new(path))?;
            next.automatic.remove(name);
        }
    }
    for name in &next.automatic {
        p[name] = json!("");
    }
    crate::persist::write_atomic(&settings_path(), serde_json::to_vec_pretty(&p).unwrap())
        .map_err(|e| e.to_string())?;
    next.check_paths();
    let snapshot = next.snapshot();
    *guard = next;
    drop(guard);
    language::activate();
    changed();
    mods::request(mods::Request::Refresh);
    Ok(snapshot)
}

pub fn replace_core(core: Arc<Core>) {
    *CORE.write().unwrap() = Some(core);
    changed();
}
pub fn start(core: Arc<Core>) -> bool {
    replace_core(core.clone());
    language::activate();
    match RUNTIME.get_or_init(|| Runtime::start_teams(mods::app_dir(), adapter::Local)) {
        Ok(_) => {
            ordinary::restore(&core);
            ordinary::watch();
            true
        }
        Err(e) => {
            tracing::error!("Mission database: {e}");
            false
        }
    }
}
fn runtime() -> Result<&'static Runtime, String> {
    RUNTIME
        .get()
        .ok_or_else(|| "协作服务未运行 / Team runtime offline".to_owned())?
        .as_ref()
        .map_err(|e| format!("无法打开协作数据库 / Cannot open team database · {e}"))
}
pub fn deleted_team(id: &str) -> Option<(String, String)> {
    // A missing/offline runtime must never be interpreted as a deletion.
    runtime().ok()?.deleted_team(id).ok().flatten()
}
pub fn changed() {
    CHANGES.fetch_add(1, Ordering::Relaxed);
}
pub fn revision() -> u64 {
    CHANGES
        .load(Ordering::Relaxed)
        .wrapping_add(RUNTIME.get().and_then(|r| r.as_ref().ok()).map_or(0, |r| r.revision()))
}

/// Native navigation skips the feed, template catalog and interaction cards.
/// Mirror the shutdown and team-mode gates of the public request path.
pub(crate) fn team_overview(props: &Value) -> Result<Value, String> {
    if STOPPING.load(Ordering::Acquire) || !team_enabled() {
        return Err("小队已暂停，请在设置中恢复 / Teams paused. Restore in settings.".into());
    }
    runtime()?.team_overview(&json!({"op":"team_snapshot","space":props["space"],
        "project":props["project"],"id":props["team"]}))
}

pub fn call(req: Value, checking: bool) -> Result<Value, String> {
    match req["op"].as_str().unwrap_or_default() {
        "revision" => Ok(json!(revision())),
        "translate" => Ok(json!(tr(req["text"].as_str().unwrap_or_default()))),
        "preferences" => Ok(preferences().read().unwrap().snapshot()),
        "proxy.get" => proxy::invoke(req),
        "team_enabled" if checking || RUNTIME.get().is_none() => Ok(json!({"enabled":true,"suspended":false})),
        "team_enabled" => Ok(runtime().and_then(Runtime::team_mode_flags)
            .unwrap_or_else(|_| json!({"enabled":false,"suspended":false}))),
        "templates" | "teams" if checking || RUNTIME.get().is_none() => Ok(json!({"teams":[],"crews":[]})),
        "attention" if checking || RUNTIME.get().is_none() => Ok(json!({"count":0})),
        "snapshot" if checking || RUNTIME.get().is_none() => {
            Ok(json!({"missions":[],"crews":[],"feed":[],"questions":[],"sessions":[],"mission":null}))
        }
        _ if checking || STOPPING.load(Ordering::Acquire) => {
            Err("检查或退出时无法修改 / Read-only during check or shutdown".into())
        }
        "preferences.save" => save_preferences(req),
        "team_mode" => team_mode(),
        op if op.starts_with("team_") && !team_enabled() => {
            Err("小队已暂停，请在设置中恢复 / Teams paused. Restore in settings.".into())
        }
        "team_sources" => sources::discover(&req),
        "team_batch_review" | "team_batch" => team_control::batch::run(&req),
        "artifact.read" => read_artifact(&req).map(Value::String),
        "proxy.test" | "proxy.set" => {
            let result = proxy::invoke(req)?;
            changed();
            Ok(result)
        }
        "team_delete" if req.get("release").is_some() => team_control::action(req),
        "team_close" | "team_offline" | "team_online" | "team_remove" | "team_shell" => team_control::action(req),
        "team_add" | "team_create" | "team_launch_args" => {
            let rt = runtime()?;
            for t in rt.preview_role_settings(&req)? {
                adapter::check_settings(&t)?;
            }
            if req["op"] == "team_launch_args" {
                team_control::permission(req)
            } else {
                rt.request(req)
            }
        }
        "team_edit" | "team_permission" => team_control::permission(req),
        _ => runtime()?.request(req),
    }
}

// A file reference reported by an agent is untrusted. Resolve both paths,
// reject traversal and special files, and bound the actual read as well.
fn read_artifact(req: &Value) -> Result<String, String> {
    use std::io::Read;
    const LIMIT: u64 = 256 * 1024;
    let error = "无法预览，请选择项目内的 UTF-8 文件（最大 256 KiB） / Expected a UTF-8 project file up to 256 KiB";
    let root = Path::new(req["root"].as_str().ok_or(error)?);
    let path = Path::new(req["path"].as_str().ok_or(error)?);
    if !root.is_absolute()
        || !root.is_dir()
        || path
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir))
        || (cfg!(windows) && path.to_string_lossy().contains(':'))
    {
        return Err(error.into());
    }
    let root = root.canonicalize().map_err(|_| error)?;
    let file = root.join(path).canonicalize().map_err(|_| error)?;
    if !file.starts_with(root) || !file.is_file() {
        return Err(error.into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .map_err(|_| error)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| error)?;
    if bytes.len() as u64 > LIMIT || bytes.contains(&0) {
        return Err(error.into());
    }
    String::from_utf8(bytes).map_err(|_| error.into())
}

#[test]
fn preview_stays_in_project_and_rejects_binary_or_oversize_files() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let project = root.join("repo");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(root.join("outside"), "private").unwrap();
    std::fs::write(project.join("note"), "结果").unwrap();
    std::fs::write(project.join("large"), vec![1; 262145]).unwrap();
    std::fs::write(project.join("binary"), [0, 2]).unwrap();
    let read = |path: &str| read_artifact(&json!({"root":project,"path":path}));
    assert_eq!(read("./note").unwrap(), "结果");
    for bad in [
        "../outside",
        "large",
        "binary",
        ".",
        root.join("outside").to_str().unwrap(),
    ] {
        assert!(read(bad).is_err());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("outside"), project.join("link")).unwrap();
        assert!(read("link").is_err());
    }
    std::fs::remove_dir_all(root).unwrap();
}
pub fn prepare_update() -> Result<(), String> {
    // The first attempt can be blocked by a Windows file lock. Preserve
    // identities before any interruption, even if the swap never starts.
    if !STOPPING.load(Ordering::Acquire) && runtime().is_ok() {
        ordinary::checkpoint(false);
    }
    runtime()?.prepare_update()
}
pub fn update_aborted() {
    if let Ok(r) = runtime() {
        r.cancel_update();
    }
}
pub fn stop_dispatch() {
    STOPPING.store(true, Ordering::Release);
    if let Ok(r) = runtime() {
        r.freeze();
        ordinary::observe();
    }
}
pub fn checkpoint_for_exit() {
    if runtime().is_ok() {
        ordinary::checkpoint(true);
    }
}
pub fn shutdown() {
    if let Ok(r) = runtime() {
        r.shutdown();
    }
}
