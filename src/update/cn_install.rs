//! CN install transaction and the verified handoff to the next host.
//! Keep ownership checks, the runtime pause and rollback together.
use super::{AppRelease, State, UPDATER, beside, checks_app, network, newer, version_of};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
};

pub(super) fn staged_release(root: &Path) -> Option<AppRelease> {
    let staged = beside(root, ".new");
    let receipt = beside(root, ".new.json");
    let release = network::manifest(&std::fs::read(&receipt).ok()?).ok()?;
    if let Err(e) = release.verify_tree(&staged) {
        tracing::warn!("update: {e}");
        return None;
    }
    (version_of(&staged).as_deref() == Some(release.version.as_str())).then_some(release)
}

pub(super) fn commit(root: &Path, state: &mut State) -> std::io::Result<()> {
    #[cfg(windows)]
    let _install = network::windows_install::reserve(root)?;
    let Some(release) = staged_release(root).filter(|release| {
        state.ready.as_ref() == Some(&release.version)
            && newer(&release.version, env!("CARGO_PKG_VERSION"))
    }) else {
        state.ready = None;
        let error = "暂存包已损坏，请重新下载 / Staged update failed integrity check";
        return Err(std::io::Error::other(error));
    };
    let owner = OWNER
        .get()
        .ok_or_else(|| std::io::Error::other("Core 或数据库尚未就绪 / Runtime not healthy"))?;
    crate::cn::prepare_update().map_err(std::io::Error::other)?;
    let mark = |slot: &str, keep_core: bool| {
        let record = serde_json::json!({"from":env!("CARGO_PKG_VERSION"),"to":release.version,
            "core_id":owner,"backup":slot,"keep_core":keep_core});
        crate::persist::write_atomic(&marker(), record.to_string()).map_err(|e| {
            std::io::Error::new(
                e.kind(),
                format!("写入升级记录失败 / Cannot write upgrade marker ({e})"),
            )
        })
    };
    #[cfg(windows)]
    let result = network::windows_install::install(
        root,
        &beside(root, ".new"),
        &release,
        crate::core_bin::PIN,
        mark,
    );
    #[cfg(not(windows))]
    let result = mark(".old", false).and_then(|_| super::swap(root));
    if let Err(error) = result {
        let _ = std::fs::remove_file(marker());
        crate::cn::update_aborted();
        return Err(error);
    }
    #[cfg(windows)]
    let _ = std::fs::remove_file(beside(root, ".new.json"));
    Ok(())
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
    let failure =
        "无法验证升级的 Core 会话，请检查运行目录 / Cannot verify upgraded Core ownership";
    let marker: serde_json::Value =
        serde_json::from_slice(&std::fs::read(marker()).map_err(|e| e.to_string())?)
            .map_err(|_| failure)?;
    if marker["to"] != env!("CARGO_PKG_VERSION") {
        return Ok(());
    }
    let (session, socket) = crate::core_bin::endpoint(&crate::mods::app_dir());
    let owner = marker["core_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or(failure)?;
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
    let Ok(status) = call("status") else {
        return Ok(());
    };
    if status["core"]["id"] != owner {
        return Err(failure.into());
    }
    if restart_required(&marker, &status, cfg!(windows)) {
        let next = call("restart")?;
        if next["core"]["id"] != owner || next["version"] != crate::core_bin::PIN {
            return Err(failure.into());
        }
    }
    Ok(())
}

pub(super) fn restart_required(
    marker: &serde_json::Value,
    status: &serde_json::Value,
    windows: bool,
) -> bool {
    // A legacy Windows swap moved the running Core into .old, even if
    // versions match. Only an in-place update leaves its image at home.
    status["version"] != crate::core_bin::PIN || (windows && marker["keep_core"] != true)
}

pub(super) fn matches_update(marker: &serde_json::Value, owner: &str) -> bool {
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
        let record = std::fs::read(marker())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(serde_json::Value::Null);
        if !matches_update(&record, &owner)
            || !connected
                .call("server.status", serde_json::json!({}))
                .is_ok_and(|s| {
                    s["version"] == crate::core_bin::PIN
                        && s["core"]["id"] == connected.hello["core"]["id"]
                })
        {
            UPDATER.state.lock().unwrap().error =
                Some("升级版本或 Core 健康检查失败，已保留旧版本 / Update health check failed. Previous version retained".into());
            return;
        }
        #[cfg(windows)]
        let old = network::windows_install::backup(&root, &record);
        #[cfg(not(windows))]
        let old = Some(beside(&root, ".old"));
        if let Some(old) = old
            && old.exists()
            && let Err(err) = std::fs::remove_dir_all(&old)
        {
            tracing::warn!("Waiting for old program handles to close: {err}");
        }
        if std::fs::remove_file(marker()).is_ok() {
            let _ = OWNER.set(owner);
        } else {
            UPDATER.state.lock().unwrap().error = Some(
                "升级记录无法清理，请检查目录权限 / Cannot clear upgrade marker. Check permissions"
                    .into(),
            );
        }
    });
}
