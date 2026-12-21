//! Release discovery only supplies coordinates. The bundled public key and
//! signed manifest still identify the version, target and expected contents.
mod checksums;
use crate::{BAD, INTEGRITY, Release, file_hash, hex, io, network, scratch};
use serde::Deserialize;
use std::{collections::HashSet, fs, num::NonZeroU64, path::Path};

pub(crate) const LATEST: &str = "https://api.github.com/repositories/1500909362/releases/latest";
const INVALID: &str = "GitHub 正式版本或资产信息不匹配 / Invalid GitHub release or assets";
const JSON_LIMIT: u64 = 2 * 1024 * 1024;
const ARCHIVE_LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resource {
    Discovery,
    Manifest,
    Checksums,
    Signature,
    Archive,
}

#[derive(Deserialize)]
struct Published {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Asset {
    id: NonZeroU64,
    name: String,
    size: u64,
    state: String,
    browser_download_url: String,
}

impl Published {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let release: Self = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        if release.draft
            || release.prerelease
            || !release
                .tag_name
                .strip_prefix('v')
                .is_some_and(crate::valid_version)
            || release.assets.iter().any(|asset| {
                !ids.insert(asset.id) || !names.insert(asset.name.to_ascii_lowercase())
            })
        {
            return Err(INVALID.into());
        }
        Ok(release)
    }

    fn asset(&self, name: &str, limit: u64) -> Result<&Asset, String> {
        self.assets
            .iter()
            .find(|a| {
                a.name == name
                    && a.state == "uploaded"
                    && (1..=limit).contains(&a.size)
                    && a.browser_download_url == format!("{}/{}/{name}", crate::REPO, self.tag_name)
            })
            .ok_or_else(|| format!("{INVALID} · {name}"))
    }
}

// Keep the versioned browser URL until the user chooses Download. A new release
// published between those actions must not change what gets downloaded.
pub(super) fn latest(dir: &Path, public: &[u8], target: &str) -> Result<Release, String> {
    resolve(dir, public, target, |url, out, limit, resource| {
        network::release_download(dir, url, out, limit, resource)
    })
}

fn resolve(
    dir: &Path,
    public: &[u8],
    target: &str,
    mut get: impl FnMut(&str, &Path, u64, Resource) -> Result<(), String>,
) -> Result<Release, String> {
    let work = scratch(dir)?;
    let meta = work.0.join("release.json");
    get(LATEST, &meta, JSON_LIMIT, Resource::Discovery)?;
    let release = Published::parse(&fs::read(meta).map_err(io)?)?;
    let mut read = |name: &str, limit: u64, kind| {
        let asset = release.asset(name, limit)?;
        // Only caller-defined basenames reach the filesystem. The release
        // browser URL was checked against the exact tag, repository and name.
        let path = work.0.join(name);
        get(&asset.browser_download_url, &path, asset.size, kind)?;
        let bytes = fs::read(path).map_err(io)?;
        if bytes.len() as u64 != asset.size {
            return Err(format!("{INVALID} · {name}"));
        }
        Ok(bytes)
    };
    let bytes = read("latest.json", JSON_LIMIT, Resource::Manifest)?;
    let mut verified = crate::verify(&bytes, public, target)?;
    if release.tag_name != format!("v{}", verified.version) {
        return Err(BAD.into());
    }
    let name = format!("herdr-cn-{}-{target}.tar.gz", verified.version);
    let archive = release.asset(&name, ARCHIVE_LIMIT)?;
    if Some(archive.size) != verified.size || archive.browser_download_url != verified.url {
        return Err(INTEGRITY.into());
    }
    let sums = read("SHA256SUMS", 64 * 1024, Resource::Checksums)?;
    let signature = read("SHA256SUMS.sig", 64, Resource::Signature)?;
    checksums::verify(&sums, &signature, public, &bytes, &name, &verified.sha)?;
    verified.archive = Some(archive.clone());
    Ok(verified)
}

pub(super) fn fetch(
    release: &Release,
    out: &Path,
    get: impl FnOnce(&str, &Path, u64, Resource) -> Result<(), String>,
) -> Result<(), String> {
    // An offline staging receipt has no transport coordinates. It may verify
    // an existing tree but must never initiate a browser URL download.
    let archive = release.archive.as_ref().ok_or(BAD)?;
    let result = get(
        &archive.browser_download_url,
        out,
        archive.size,
        Resource::Archive,
    )
    .and_then(|()| {
        if fs::metadata(out).map_err(io)?.len() != archive.size
            || hex(&file_hash(out)?) != release.sha
        {
            return Err(INTEGRITY.into());
        }
        Ok(())
    });
    if result.is_err() {
        let _ = fs::remove_file(out);
    }
    result
}

#[cfg(test)]
mod tests;
