//! Signed, repository-pinned releases. Update I/O is independent of the
//! runtime/database and cannot select or install a separate Core version.
mod api;
mod credential;
mod network;
#[cfg(any(windows, test))]
pub mod windows_install;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
pub use network::{child_proxy_env, download, read, save, start_json_post};
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

// Canonical release prefix for signed receipts and browser download URLs.
const REPO: &str = "https://github.com/junyi-deep/herdr-cn/releases/download";
const BAD: &str = "升级清单无效、签名错误或目标不符 / Invalid update manifest, signature or target";
const INTEGRITY: &str =
    "升级包校验失败，请重新下载 / Update integrity check failed. Download again";
pub const TARGET: &str = match (
    cfg!(all(target_os = "macos", target_arch = "aarch64")),
    cfg!(all(windows, target_arch = "x86_64")),
) {
    (true, _) => "macos-arm64",
    (_, true) => "windows-amd64",
    _ => "unsupported",
};

#[derive(Clone, Debug, Default)]
pub struct Release {
    pub version: String,
    pub sha: String,
    pub url: String,
    pub notes: String,
    pub receipt: Vec<u8>,
    pub core: String,
    tree: String,
    size: Option<u64>,
    archive: Option<api::Asset>,
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn file_hash(path: &Path) -> Result<[u8; 32], String> {
    let mut h = Sha256::new();
    let mut f = fs::File::open(path).map_err(io)?;
    std::io::copy(&mut f, &mut h).map_err(io)?;
    Ok(h.finalize().into())
}
fn io(err: impl std::fmt::Display) -> String {
    format!("升级文件读写失败 / Update file I/O ({err})")
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn valid_version(version: &str) -> bool {
    version.split('.').count() == 3
        && version
            .split('.')
            .all(|s| s.parse::<u32>().is_ok() && s.bytes().all(|b| b.is_ascii_digit()))
}

/// The plain fields are for release tools. Check their equality against the
/// exact signed UTF-8 bytes, independent of JSON key order in the host.
fn verify(bytes: &[u8], public: &[u8], target: &str) -> Result<Release, String> {
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(BAD.into());
    }
    let mut m: Value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    let fields = m.as_object_mut().ok_or(BAD)?;
    let encoded = fields.remove("signature").ok_or(BAD)?;
    let signature = B64.decode(encoded.as_str().ok_or(BAD)?).map_err(|_| BAD)?;
    let payload = fields.remove("signed").ok_or(BAD)?;
    let signed = payload.as_str().ok_or(BAD)?.as_bytes();
    signature::UnparsedPublicKey::new(&signature::ED25519, public)
        .verify(signed, &signature)
        .map_err(|_| BAD)?;
    if serde_json::from_slice::<Value>(signed).map_err(|_| BAD)? != m
        || m["format"] != 1
        || m["schema"].as_u64().is_none()
    {
        return Err(BAD.into());
    }
    let version = m["version"].as_str().ok_or(BAD)?;
    if !valid_version(version) {
        return Err(BAD.into());
    }
    let asset = &m["targets"][target];
    let url = format!("{REPO}/v{version}/herdr-cn-{version}-{target}.tar.gz");
    let sha = asset["sha256"].as_str().ok_or(BAD)?;
    let tree = asset["tree_sha256"].as_str().ok_or(BAD)?;
    if asset["url"] != url
        || [sha, tree]
            .iter()
            .any(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(BAD.into());
    }
    Ok(Release {
        version: version.into(),
        url,
        sha: sha.into(),
        notes: m["notes"].as_str().ok_or(BAD)?.into(),
        receipt: bytes.to_owned(),
        tree: tree.into(),
        core: m["core"].as_str().ok_or(BAD)?.into(),
        size: asset["size"].as_u64(),
        archive: None,
    })
}

fn public_key() -> Result<[u8; 32], String> {
    let pem = include_str!("../../../packaging/update-ed25519.pub");
    let der = B64
        .decode(pem.lines().nth(1).ok_or(BAD)?)
        .map_err(|_| BAD)?;
    if der.len() != 44 {
        return Err(BAD.into());
    }
    der[12..].try_into().map_err(|_| BAD.into())
}

pub fn manifest(bytes: &[u8]) -> Result<Release, String> {
    verify(bytes, &public_key()?, TARGET)
}

/// Use the same deterministic digest as packaging/release.py. Verify all
/// files before starting any staged executable, including on crash recovery.
type Inventory = std::collections::BTreeMap<String, [u8; 32]>;

fn inventory(root: &Path) -> Result<Inventory, String> {
    fn kind(path: &Path) -> Result<fs::FileType, String> {
        let meta = path.symlink_metadata().map_err(io)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // Junctions can look like directories. Never descend through one
            // when picking the files an update will replace.
            if meta.file_attributes() & 0x400 != 0 {
                return Err(INTEGRITY.into());
            }
        }
        Ok(meta.file_type())
    }
    fn walk(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<(), String> {
        for child in fs::read_dir(dir).map_err(io)? {
            let item = child.map_err(io)?;
            let kind = kind(&item.path())?;
            if kind.is_dir() {
                walk(&item.path(), paths)?
            } else if kind.is_file() {
                paths.push(item.path())
            } else {
                return Err(INTEGRITY.into());
            }
        }
        Ok(())
    }
    if !kind(root)?.is_dir() {
        return Err(INTEGRITY.into());
    }
    let mut paths = Vec::new();
    walk(root, &mut paths)?;
    let mut items = std::collections::BTreeMap::new();
    for file in paths {
        let name = file
            .strip_prefix(root)
            .map_err(io)?
            .to_str()
            .ok_or(INTEGRITY)?
            .replace('\\', "/");
        if items.insert(name, file_hash(&file)?).is_some() {
            return Err(INTEGRITY.into());
        }
    }
    if items.is_empty() {
        return Err(INTEGRITY.into());
    }
    Ok(items)
}

fn digest_tree(root: &Path) -> Result<String, String> {
    Ok(digest_inventory(&inventory(root)?))
}

fn digest_inventory(items: &Inventory) -> String {
    let mut tree = Sha256::new();
    for (name, hash) in items {
        tree.update(name.as_bytes());
        tree.update([0]);
        tree.update(hash);
    }
    format!("{:x}", tree.finalize())
}

impl Release {
    pub fn verify_tree(&self, root: &Path) -> Result<(), String> {
        if self.tree != digest_tree(root)? {
            return Err(INTEGRITY.into());
        }
        Ok(())
    }
    pub fn fetch(&self, dir: &Path, out: &Path) -> Result<(), String> {
        api::fetch(self, out, |url, path, limit, resource| {
            network::release_download(dir, url, path, limit, resource)
        })
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn scratch(dir: &Path) -> Result<Scratch, String> {
    fs::create_dir_all(dir).map_err(io)?;
    let mut nonce = [0u8; 16];
    SystemRandom::new().fill(&mut nonce).map_err(|_| BAD)?;
    let path = dir.join(format!(".update-probe-{}", hex(&nonce)));
    fs::create_dir(&path).map_err(io)?;
    Ok(Scratch(path))
}
pub fn latest(dir: &Path) -> Result<Release, String> {
    api::latest(dir, &public_key()?, TARGET)
}
pub fn test_connection(dir: &Path) -> Result<(), String> {
    let work = scratch(dir)?;
    latest(dir)?.fetch(dir, &work.0.join("test.tar.gz"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;
    #[test]
    fn signed_manifest_rejects_substitution_and_mutable_downloads() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[0x42; 32]).unwrap();
        let key = pair.public_key().as_ref();
        let t = "macos-arm64";
        let mut data = json!({"format":1,"schema":1,"version":"1.2.3","notes":"修复","core":"0.1.23","targets":{(t):{
            "url":format!("{REPO}/v1.2.3/herdr-cn-1.2.3-{t}.tar.gz"),"sha256":hash(b"archive"),"tree_sha256":hash(b"tree")
        }}});
        let bytes = |data: &Value| {
            let mut envelope = data.clone();
            let signed = data.to_string();
            envelope["signature"] = json!(B64.encode(pair.sign(signed.as_bytes()).as_ref()));
            envelope["signed"] = json!(signed);
            serde_json::to_vec(&envelope).unwrap()
        };
        let valid = bytes(&data);
        assert_eq!(verify(&valid, key, t).unwrap().notes, "修复");
        assert!(verify(&valid, key, "windows-amd64").is_err());
        assert!(verify(&valid, &[0; 32], t).is_err());
        let mut corrupt: Value = serde_json::from_slice(&valid).unwrap();
        corrupt["targets"][t]["sha256"] = json!(hash(b"malicious"));
        assert!(verify(&serde_json::to_vec(&corrupt).unwrap(), key, t).is_err());
        data["targets"][t]["url"] = json!(api::LATEST);
        assert!(verify(&bytes(&data), key, t).is_err());
    }
    #[test]
    fn staged_helpers_and_unexpected_files_are_authenticated() {
        let tmp = scratch(&std::env::temp_dir()).unwrap();
        fs::create_dir(tmp.0.join("bin")).unwrap();
        let helper = tmp.0.join("bin/core");
        fs::write(&helper, b"original").unwrap();
        let rel = Release {
            tree: digest_tree(&tmp.0).unwrap(),
            ..Default::default()
        };
        rel.verify_tree(&tmp.0).unwrap();
        fs::write(&helper, b"modified").unwrap();
        assert!(rel.verify_tree(&tmp.0).is_err());
        fs::write(&helper, b"original").unwrap();
        fs::write(tmp.0.join("dll"), b"extra").unwrap();
        assert!(rel.verify_tree(&tmp.0).is_err());
    }
}
