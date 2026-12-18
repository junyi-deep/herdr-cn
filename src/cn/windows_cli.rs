//! Resolve npm launchers without evaluating shell text. Core cannot pass a
//! multi-line Mission prompt to cmd. Keep the selected shim as the preference
//! so the next launch follows upgrades of the corresponding package.
use serde_json::Value;
use std::{
    env, fs,
    path::{Component, Path, PathBuf},
};

fn package(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" => Some("@anthropic-ai/claude-code"),
        "codex" => Some("@openai/codex"),
        _ => None,
    }
}

fn prefix_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![crate::mods::home().join(".local/bin")];
    dirs.extend(crate::windows_path::dirs());
    dirs.extend(env::var_os("NPM_CONFIG_PREFIX").map(PathBuf::from));
    dirs.extend(env::var_os("APPDATA").map(|p| PathBuf::from(p).join("npm")));
    dirs.retain(|p| p.is_absolute());
    dirs
}

pub(super) fn discover(name: &str) -> Option<String> {
    find(name, &prefix_dirs()).and_then(|p| p.into_os_string().into_string().ok())
}

fn find(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut incomplete = None;
    for dir in dirs {
        let exe = dir.join(format!("{name}.exe"));
        if super::executable(&exe) {
            return Some(exe);
        }
        if package(name).is_none() {
            continue;
        }
        if let Some(shim) = [".cmd", ".ps1", ""]
            .into_iter()
            .map(|ext| dir.join(format!("{name}{ext}")))
            .find(|p| p.is_file())
        {
            if npm_argv(name, &shim, dirs).is_ok() {
                return Some(shim);
            }
            incomplete.get_or_insert(shim);
        }
    }
    // Keep a broken npm installation visible so Settings can explain how to fix it.
    incomplete
}

pub(super) fn launcher(agent: &str, selected: &Path) -> Result<Vec<String>, String> {
    if super::executable(selected) {
        return Ok(vec![selected.to_string_lossy().into_owned()]);
    }
    if !selected.is_absolute() || !selected.is_file() || package(agent).is_none() {
        return Err(format!(
            "找不到 {agent} CLI，请在设置中选择绝对路径 / Missing CLI · {}",
            selected.display()
        ));
    }
    npm_argv(agent, selected, &prefix_dirs())
}

fn npm_argv(agent: &str, selected: &Path, dirs: &[PathBuf]) -> Result<Vec<String>, String> {
    let invalid = || {
        format!(
            "无法识别 {agent} npm 入口，请选择官方 npm 启动文件或原生 .exe / Invalid npm CLI · {}",
            selected.display()
        )
    };
    let file = selected
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(invalid)?;
    if !["", ".cmd", ".ps1"]
        .iter()
        .any(|ext| file.eq_ignore_ascii_case(&format!("{agent}{ext}")))
    {
        return Err(invalid());
    }
    let prefix = selected.parent().ok_or_else(invalid)?;
    let name = package(agent).ok_or_else(invalid)?;
    let root = prefix.join("node_modules").join(name);
    let manifest = root.join("package.json");
    if fs::metadata(&manifest).map_err(|_| invalid())?.len() > 1024 * 1024 {
        return Err(invalid());
    }
    let doc: Value = serde_json::from_slice(&fs::read(manifest).map_err(|_| invalid())?)
        .map_err(|_| invalid())?;
    if doc["name"] != name {
        return Err(invalid());
    }
    let bin = &doc["bin"];
    let relative = Path::new(
        bin[agent]
            .as_str()
            .or_else(|| bin.as_str())
            .ok_or_else(invalid)?,
    );
    if relative
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        || relative.to_string_lossy().contains(':')
    {
        return Err(invalid());
    }
    let entry = root.join(relative);
    if !entry.is_file() {
        return Err(invalid());
    }
    if super::executable(&entry) {
        return Ok(vec![entry.to_string_lossy().into_owned()]);
    }
    if !matches!(
        entry.extension().and_then(|v| v.to_str()),
        Some("js" | "mjs" | "cjs")
    ) {
        return Err(invalid());
    }
    // Codex npm packages have used both a bundled and a platform-specific vendor tree.
    if agent == "codex" {
        for base in [
            root.join("node_modules/@openai/codex-win32-x64"),
            prefix.join("node_modules/@openai/codex-win32-x64"),
            root,
        ] {
            for layout in ["bin", "codex"] {
                let native = base
                    .join("vendor/x86_64-pc-windows-msvc")
                    .join(layout)
                    .join("codex.exe");
                if super::executable(&native) {
                    return Ok(vec![native.to_string_lossy().into_owned()]);
                }
            }
        }
    }
    let node = std::iter::once(prefix.to_owned())
        .chain(dirs.iter().cloned())
        .map(|p| p.join("node.exe"))
        .find(|p| super::executable(p))
        .ok_or_else(|| format!("已找到 {agent} npm 入口，但找不到 Node.js / Missing node.exe"))?;
    Ok(vec![
        node.to_string_lossy().into_owned(),
        entry.to_string_lossy().into_owned(),
    ])
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmd_only_prefix_explicit_shims_and_bad_package_entries() {
        let dir = env::temp_dir().join(format!("test npm {}", uuid::Uuid::new_v4()));
        let dirs = std::slice::from_ref(&dir);
        let pkg = dir.join("node_modules/@anthropic-ai/claude-code");
        fs::create_dir_all(pkg.join("bin")).unwrap();
        let shim = dir.join("claude.cmd");
        fs::write(&shim, "never invoked").unwrap();
        let manifest = pkg.join("package.json");
        fs::write(
            &manifest,
            r#"{"name":"@anthropic-ai/claude-code","bin":{"claude":"bin/claude.exe"}}"#,
        )
        .unwrap();
        let exe = pkg.join("bin/claude.exe");
        fs::write(&exe, "").unwrap();
        assert_eq!(find("claude", dirs).as_ref(), Some(&shim));
        let argv = npm_argv("claude", &shim, dirs).unwrap();
        assert_eq!(argv.len(), 1);
        assert_eq!(Path::new(&argv[0]), exe);
        assert!(launcher("codex", &shim).is_err());
        assert!(launcher("custom", &shim).is_err());
        assert!(launcher("claude", Path::new("claude.cmd")).is_err());
        fs::write(pkg.join("cli.js"), "").unwrap();
        fs::write(
            &manifest,
            r#"{"name":"@anthropic-ai/claude-code","bin":"cli.js"}"#,
        )
        .unwrap();
        assert!(
            npm_argv("claude", &shim, dirs)
                .unwrap_err()
                .contains("node.exe")
        );
        for invalid in [
            r#"{"name":"other","bin":"bin/claude.exe"}"#,
            r#"{"name":"@anthropic-ai/claude-code","bin":"../claude.exe"}"#,
            r#"{"name":"@anthropic-ai/claude-code","bin":"C:/Windows/System32/cmd.exe"}"#,
        ] {
            fs::write(&manifest, invalid).unwrap();
            assert!(npm_argv("claude", &shim, dirs).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
