//! Windows updates can leave live terminal holders and ConPTY mapped for
//! many releases. Files that already match the signed package stay in place.
//! This module has no permission to stop a Core or to terminate a holder.
use super::{Inventory, Release, digest_inventory, inventory};
#[cfg(test)]
#[path = "windows_install_tests.rs"]
mod tests;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

const BACKUPS: [&str; 3] = [".old", ".old.1", ".old.2"];

/// Different profiles can share an installation. Serialize both publication
/// of .new and the rename sequence. An OS lock expires on process exit.
pub fn reserve(root: &Path) -> io::Result<fs::File> {
    let path = sibling(root, ".update.lock");
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| blocked("打开升级锁 / Open update lock", &path, e))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "其他窗口正在升级，请稍后重试 / Another update is in progress",
        )),
        Err(fs::TryLockError::Error(e)) => {
            Err(blocked("获取升级锁 / Acquire update lock", &path, e))
        }
    }
}

/// Only these fixed siblings may be named by the health marker. Older
/// releases didn't record a slot and always installed via .old.
pub fn backup(root: &Path, marker: &serde_json::Value) -> Option<PathBuf> {
    let slot = match marker.get("backup") {
        Some(slot) => slot.as_str()?,
        None => BACKUPS[0],
    };
    if !BACKUPS.contains(&slot) {
        return None;
    }
    let old = sibling(root, slot);
    if old.try_exists().ok()? {
        // Removed release components and user-owned files are indistinguishable.
        // A successful upgrade may retire either, but may not erase them.
        let current = inventory(root).ok()?;
        let previous = inventory(&old).ok()?;
        for name in previous.keys() {
            if current.contains_key(name) {
                continue;
            }
            if marker["keep_core"] == true
                && let Some(file) = name.strip_prefix(".moving/")
                && !file.contains('/')
                && current.contains_key(file)
                && previous.get(file) == previous.get(name)
            {
                continue;
            }
            return None;
        }
    }
    Some(old)
}

fn sibling(root: &Path, suffix: &str) -> PathBuf {
    let mut name = root.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    root.with_file_name(name)
}

fn vacant(root: &Path) -> io::Result<(&'static str, PathBuf)> {
    // Never let a previous live holder block the next upgrade, or recursively
    // delete a pre-existing directory to make room for a new backup.
    for slot in BACKUPS {
        let path = sibling(root, slot);
        match path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((slot, path)),
            Err(error) => return Err(error),
            Ok(_) => {}
        }
    }
    Err(io::Error::other(
        "旧版本备份目录仍在使用，请保存工作后检查旧安装 / All backup slots in use",
    ))
}

fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    for delay in [50, 100, 200, 400, 800] {
        match fs::rename(from, to) {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33 | 170)) => {
                std::thread::sleep(Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    fs::rename(from, to)
}

fn blocked(phase: &str, source: &Path, error: io::Error) -> io::Error {
    let what = match error.raw_os_error() {
        Some(32 | 33 | 170) => {
            "文件正在使用，稍后重试。请勿强制结束 Core / File busy. Retry without killing Core"
        }
        Some(5) => {
            "访问被拒绝，请检查安装目录权限或文件占用 / Access denied. Check permissions or open handles"
        }
        _ => "文件操作失败 / File operation failed",
    };
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    io::Error::new(error.kind(), format!("{phase} · {name} · {what} ({error})"))
}

fn restore_error(old: &Path, error: io::Error, rollback: io::Error) -> io::Error {
    let name = old.file_name().unwrap_or_default().to_string_lossy();
    io::Error::other(format!(
        "还原失败，请保留备份并检查安装目录 / Restore failed. Keep backup {name} ({error}, {rollback})"
    ))
}

fn changes<'a>(before: &Inventory, after: &'a Inventory) -> Option<Vec<&'a str>> {
    if !before.keys().eq(after.keys())
        || ![
            "herdr-app.exe",
            "herdr-core.exe",
            "conpty/conpty.dll",
            "conpty/x64/OpenConsole.exe",
        ]
        .iter()
        .all(|file| after.contains_key(*file))
    {
        return None;
    }
    let mut files = vec![];
    for (name, hash) in after {
        if before.get(name) == Some(hash) {
            continue;
        }
        // A different Core, ConPTY or directory structure needs a complete
        // generation swap. Only flat app-owned files can be rotated in place.
        if name == "herdr-core.exe" || name.contains('/') {
            return None;
        }
        files.push(name.as_str());
    }
    files.sort_by_key(|name| *name == "herdr-app.exe"); // main image last
    Some(files)
}

/// Verify the exact release before selecting a strategy; publish the health
/// marker before changing the install. The caller removes it on failure.
pub fn install(
    root: &Path,
    staged: &Path,
    release: &Release,
    pin: &str,
    mark: impl FnOnce(&str, bool) -> io::Result<()>,
) -> io::Result<()> {
    install_with(root, staged, release, pin, mark, relocate)
}

fn install_with(
    root: &Path,
    staged: &Path,
    release: &Release,
    pin: &str,
    mark: impl FnOnce(&str, bool) -> io::Result<()>,
    move_path: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let after = inventory(staged).map_err(io::Error::other)?;
    if digest_inventory(&after) != release.tree {
        return Err(io::Error::other(super::INTEGRITY));
    }
    let (slot, old) = vacant(root)?;
    let before = inventory(root).map_err(io::Error::other)?;
    let files = changes(&before, &after).filter(|_| release.core == pin);
    mark(slot, files.is_some())?;
    let verify = || release.verify_tree(root).map_err(io::Error::other);
    let Some(files) = files else {
        move_path(root, &old).map_err(|e| blocked("备份原安装 / Back up installation", root, e))?;
        let activated =
            move_path(staged, root).map_err(|e| blocked("启用新目录 / Activate update", staged, e));
        let moved = activated.is_ok();
        if let Err(error) = activated.and_then(|_| verify()) {
            let rollback = if moved {
                move_path(root, staged)
            } else {
                Ok(())
            }
            .and_then(|_| move_path(&old, root));
            return match rollback {
                Ok(()) => Err(error),
                Err(failure) => Err(restore_error(&old, error, failure)),
            };
        }
        return Ok(());
    };

    // A full copy is recoverable even if power is lost in the middle of
    // rotating a file. Keep renamed image handles separate from that copy.
    fs::create_dir(&old).map_err(|e| blocked("创建备份 / Create backup", &old, e))?;
    let held = old.join(".moving");
    let mut moved = Vec::new();
    let result = (|| {
        for name in before.keys() {
            let from = root.join(name);
            let to = old.join(name);
            fs::create_dir_all(to.parent().unwrap())?;
            fs::copy(&from, &to)
                .map_err(|e| blocked("复制原安装 / Copy previous version", &from, e))?;
        }
        if inventory(&old).map_err(io::Error::other)? != before {
            return Err(io::Error::other(
                "备份校验失败 / Backup verification failed",
            ));
        }
        fs::create_dir(&held)?;
        for name in files {
            let current = root.join(name);
            move_path(&current, &held.join(name))
                .map_err(|e| blocked("备份原文件 / Retire component", &current, e))?;
            moved.push((name, false));
            move_path(&staged.join(name), &current)
                .map_err(|e| blocked("启用新文件 / Activate component", &current, e))?;
            moved.last_mut().unwrap().1 = true;
        }
        verify()
    })();
    if let Err(error) = result {
        for (name, active) in moved.into_iter().rev() {
            let current = root.join(name);
            let rollback = if active {
                move_path(&current, &staged.join(name))
            } else {
                Ok(())
            }
            .and_then(|_| move_path(&held.join(name), &current));
            if let Err(failure) = rollback {
                return Err(restore_error(&old, error, failure));
            }
        }
        let _ = fs::remove_dir_all(old);
        return Err(error);
    }
    let _ = fs::remove_dir_all(staged);
    Ok(())
}
