//! Optional metadata for local, user-reviewed community mods. Stage outside
//! the live mods directory so no watcher can load a partial installation.
use crate::mods;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Compatibility {
    api: String,
    platforms: Vec<String>,
    requires: Vec<String>,
}
fn verify(source: &Path) -> Result<()> {
    ensure!(
        source.join("main.js").is_file() || source.join("link.js").is_file(),
        "缺少 main.js 或 link.js / Missing entry point"
    );
    let path = source.join("mod.json");
    if !path.try_exists()? {
        return Ok(());
    }
    let meta: serde_json::Value =
        serde_json::from_slice(&fs::read(&path)?).context("mod.json 格式错误 / Invalid JSON")?;
    ensure!(meta.is_object(), "mod.json 必须是对象 / Expected an object");
    let Some(cn) = meta.get("herdr_cn") else { return Ok(()) };
    let spec: Compatibility =
        serde_json::from_value(cn.clone()).context("herdr_cn 元数据无效 / Invalid compatibility metadata")?;
    let platform = if cfg!(windows) { "windows-amd64" } else { "macos-arm64" };
    ensure!(
        spec.api.is_empty() || spec.api == "0.1.21",
        "扩展 API 不匹配 / Expected Herdr API 0.1.21, got {}",
        spec.api
    );
    ensure!(
        spec.platforms.is_empty() || spec.platforms.iter().any(|p| p == platform),
        "扩展不支持当前平台 / Unsupported platform {platform}"
    );
    for dep in spec.requires {
        ensure!(
            mods::valid_name(&dep)
                && super::discover(&dep)
                    .is_some_and(|path| super::launcher(&dep, Path::new(&path)).is_ok()),
            "缺少外部依赖 / Missing dependency · {dep}"
        );
    }
    Ok(())
}

fn copy(source: &Path, stage: &Path, depth: usize) -> Result<()> {
    ensure!(depth <= 48, "目录过深 / Too many nested folders");
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let dest = stage.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            fs::create_dir(&dest)?;
            copy(&entry.path(), &dest, depth + 1)?;
        } else {
            ensure!(
                kind.is_file(),
                "拒绝链接和特殊文件 / Refusing link or special file · {}",
                entry.path().display()
            );
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

fn install(source: &Path, name: &str, home: &Path) -> Result<PathBuf> {
    ensure!(
        mods::valid_name(name) && !name.starts_with("frame-"),
        "名称仅限英文字母、数字、下划线和短横线 / Invalid mod name"
    );
    let parent = home.join("mods");
    fs::create_dir_all(&parent)?;
    let dest = parent.join(name);
    ensure!(
        !mods::shipped(name) && !name.eq_ignore_ascii_case(super::team_mod::LEGACY)
            && fs::symlink_metadata(&dest).is_err(),
        "名称已占用，请另取名称 / Choose another name · {name}"
    );
    let source = source.canonicalize()?;
    ensure!(
        !home.canonicalize()?.starts_with(&source),
        "不能导入应用数据目录 / Cannot import app home"
    );
    let stage = home.join(format!(".import-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| {
        copy(&source, &stage, 0)?;
        verify(&stage)?;
        // An existing non-empty directory can never be replaced by rename.
        ensure!(!dest.try_exists()?, "扩展已存在 / Already installed");
        fs::rename(&stage, &dest)?;
        Ok(dest)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

pub fn run(args: &[String]) -> Result<PathBuf> {
    ensure!((1..=2).contains(&args.len()), "herdr-app import-mod <folder> [name]");
    let path = Path::new(&args[0]);
    let name = args
        .get(1)
        .map(String::as_str)
        .or_else(|| path.file_name()?.to_str())
        .context("请指定扩展名称 / Specify a name")?;
    install(path, name, &mods::app_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_mod_is_never_overwritten() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let source = dir.join("source");
        let home = dir.join("home");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("main.js"), "export default class Demo {}").unwrap();
        assert!(install(&source, "herdr-cn", &home).is_err());
        assert!(install(&source, "herdr-team", &home).is_err());
        let root = install(&source, "personal", &home).unwrap();
        fs::write(root.join("main.js"), "mine").unwrap();
        assert!(install(&source, "personal", &home).is_err());
        assert_eq!(fs::read_to_string(root.join("main.js")).unwrap(), "mine");
        for bad in [
            r#"{"herdr_cn":{"api":"1"}}"#,
            r#"{"herdr_cn":{"platforms":["other"]}}"#,
            r#"{"herdr_cn":{"requires":["missing-zzz-zzz-zzz"]}}"#,
            "{",
        ] {
            fs::write(source.join("mod.json"), bad).unwrap();
            assert!(install(&source, "bad", &home).is_err());
            assert!(!home.join("mods/bad").exists());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
