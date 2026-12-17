//! App-owned bridge. A mod subscribes through the same invalidation path as
//! spaces and panes. Neither the database nor the dispatcher lives in a view.
mod adapter;
pub mod import;
#[cfg(test)]
mod real_tests;

mod language;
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

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Preferences {
    locale: String,
    claude: String,
    codex: String,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            locale: "zh-CN".into(),
            claude: String::new(),
            codex: String::new(),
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
                *path = discover(name).unwrap_or_default();
            }
        }
        RwLock::new(p)
    })
}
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
    for (name, path, previous) in [
        ("claude", &mut next.claude, &guard.claude),
        ("codex", &mut next.codex, &guard.codex),
    ] {
        if path == previous {
            continue;
        }
        if path.is_empty() {
            *path = discover(name).unwrap_or_default();
            p[name] = json!(path);
        }
        if !path.is_empty() && !executable(Path::new(path)) {
            return Err(format!(
                "请选择可执行文件的绝对路径 / Select an executable by absolute path · {path}"
            ));
        }
    }
    crate::persist::write_atomic(&settings_path(), serde_json::to_vec_pretty(&p).unwrap())
        .map_err(|e| e.to_string())?;
    *guard = next;
    drop(guard);
    language::activate();
    changed();
    mods::request(mods::Request::Refresh);
    Ok(p)
}

pub fn replace_core(core: Arc<Core>) {
    *CORE.write().unwrap() = Some(core);
    changed();
}
pub fn start(core: Arc<Core>) -> bool {
    replace_core(core);
    language::activate();
    match RUNTIME.get_or_init(|| Runtime::start(mods::app_dir(), adapter::Local)) {
        Ok(_) => true,
        Err(e) => {
            tracing::error!("Mission database: {e}");
            false
        }
    }
}
fn runtime() -> Result<&'static Runtime, String> {
    RUNTIME
        .get()
        .ok_or_else(|| "编排服务未运行 / Mission runtime offline".to_owned())?
        .as_ref()
        .map_err(|e| format!("无法打开任务数据库 / Cannot open mission database · {e}"))
}
pub fn changed() {
    CHANGES.fetch_add(1, Ordering::Relaxed);
}
pub fn revision() -> u64 {
    CHANGES
        .load(Ordering::Relaxed)
        .wrapping_add(RUNTIME.get().and_then(|r| r.as_ref().ok()).map_or(0, |r| r.revision()))
}

pub fn call(req: Value, checking: bool) -> Result<Value, String> {
    match req["op"].as_str().unwrap_or_default() {
        "revision" => Ok(json!(revision())),
        "translate" => Ok(json!(tr(req["text"].as_str().unwrap_or_default()))),
        "preferences" => Ok(json!(&*preferences().read().unwrap())),
        "proxy.get" => crate::update::proxy(req),
        "attention" if checking || RUNTIME.get().is_none() => Ok(json!({"count":0})),
        "snapshot" if checking || RUNTIME.get().is_none() => {
            Ok(json!({"missions":[],"crews":[],"feed":[],"questions":[],"sessions":[],"mission":null}))
        }
        _ if checking || STOPPING.load(Ordering::Acquire) => {
            Err("检查或退出时无法修改 / Read-only during check or shutdown".into())
        }
        "preferences.save" => save_preferences(req),
        "proxy.test" | "proxy.set" => {
            let result = crate::update::proxy(req)?;
            changed();
            Ok(result)
        }
        _ => runtime()?.request(req),
    }
}
pub fn prepare_update() -> Result<(), String> {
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
    }
}
pub fn shutdown() {
    if let Ok(r) = runtime() {
        r.shutdown();
    }
}
