use super::*;
use crate::{REPO, hash, public_key};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};

/// No installation, credential lookup from the user's profile or execution of
/// downloaded programs. The explicit network test is outside the default suite.
#[test]
#[ignore = "downloads the two public release archives"]
fn public_release_assets_verify_for_both_platforms() {
    let key = public_key().unwrap();
    for (target, folder) in [
        ("windows-amd64", "herdr-cn"),
        ("macos-arm64", "Herdr CN.app"),
    ] {
        let temp = scratch(&std::env::temp_dir()).unwrap();
        let root = &temp.0;
        let offer = latest(root, &key, target).unwrap();
        let archive = root.join("package.tar.gz");
        offer.fetch(root, &archive).unwrap();
        let asset = offer.archive.as_ref().unwrap();
        eprintln!(
            "Verified {} {target} · {} bytes · asset {} · SHA256 {}",
            offer.version, asset.size, asset.id, offer.sha
        );
        let status = std::process::Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(root)
            .status()
            .unwrap();
        assert!(status.success());
        offer.verify_tree(&root.join(folder)).unwrap();
        let recovered = crate::verify(&offer.receipt, &key, target).unwrap();
        recovered.verify_tree(&root.join(folder)).unwrap();
        assert!(recovered.archive.is_none());
    }
}

const TARGET: &str = "windows-amd64";
const NAME: &str = "herdr-cn-1.2.3-windows-amd64.tar.gz";
const PACKAGE: &[u8] = b"tiny-test-archive";

struct Fixture {
    key: Ed25519KeyPair,
    metadata: Value,
    manifest: Vec<u8>,
    sums: Vec<u8>,
    signature: Vec<u8>,
}

impl Fixture {
    fn new() -> Self {
        let key = Ed25519KeyPair::from_seed_unchecked(&[0x48; 32]).unwrap();
        let mut envelope = json!({"format":1,"schema":1,"version":"1.2.3","notes":"test","core":"0.1.23",
            "targets":{(TARGET):{"url":format!("{REPO}/v1.2.3/{NAME}"),"sha256":hash(PACKAGE),
            "tree_sha256":hash(b"tree"),"size":PACKAGE.len()}}});
        let signed = envelope.to_string();
        envelope["signature"] = json!(B64.encode(key.sign(signed.as_bytes()).as_ref()));
        envelope["signed"] = json!(signed);
        let manifest = serde_json::to_vec(&envelope).unwrap();
        let sums = format!(
            "{}  latest.json\n{}  {NAME}\n",
            hash(&manifest),
            hash(PACKAGE)
        )
        .into_bytes();
        let signature = key.sign(&sums).as_ref().to_vec();
        let item = |id: u64, name: &str, size: usize| {
            json!({"id":id, "name":name,"state":"uploaded","size":size,
            "url":"https://api.github.com/not-a-transport","browser_download_url":format!("{REPO}/v1.2.3/{name}")})
        };
        let metadata = json!({"tag_name":"v1.2.3","draft":false,"prerelease":false,"assets":[
            item(42,NAME,PACKAGE.len()),item(11,"SHA256SUMS.sig",signature.len()),
            item(19,"latest.json",manifest.len()),item(99,"SHA256SUMS",sums.len())]});
        Self {
            key,
            metadata,
            manifest,
            sums,
            signature,
        }
    }

    fn check(&self) -> Result<Release, String> {
        let root = scratch(&std::env::temp_dir()).unwrap();
        let mut sequence = vec![];
        let offer = resolve(
            &root.0,
            self.key.public_key().as_ref(),
            TARGET,
            |url, out, max, resource| {
                sequence.push(resource);
                let (expected, bytes) = match resource {
                    Resource::Discovery => (
                        LATEST.to_owned(),
                        serde_json::to_vec(&self.metadata).unwrap(),
                    ),
                    Resource::Manifest => {
                        (format!("{REPO}/v1.2.3/latest.json"), self.manifest.clone())
                    }
                    Resource::Checksums => (format!("{REPO}/v1.2.3/SHA256SUMS"), self.sums.clone()),
                    Resource::Signature => (
                        format!("{REPO}/v1.2.3/SHA256SUMS.sig"),
                        self.signature.clone(),
                    ),
                    Resource::Archive => panic!("do not download the package at discovery time"),
                };
                assert_eq!(url, expected);
                if resource == Resource::Discovery {
                    assert_eq!(max, JSON_LIMIT);
                }
                fs::write(out, bytes).map_err(io)
            },
        );
        assert_eq!(root.0.read_dir().unwrap().count(), 0);
        if offer.is_ok() {
            assert_eq!(
                sequence,
                [
                    Resource::Discovery,
                    Resource::Manifest,
                    Resource::Checksums,
                    Resource::Signature
                ]
            );
        }
        offer
    }
}

#[test]
fn package_is_pinned_to_the_reviewed_asset_and_a_receipt_cannot_download() {
    let mut fixture = Fixture::new();
    let offer = fixture.check().unwrap();
    fixture.metadata["assets"][0]["browser_download_url"] = json!("https://example.invalid");
    let temp = scratch(&std::env::temp_dir()).unwrap();
    let out = temp.0.join("package");
    fetch(&offer, &out, |url, path, limit, resource| {
        assert_eq!(resource, Resource::Archive);
        assert_eq!(url, format!("{REPO}/v1.2.3/{NAME}"));
        assert_eq!(limit, PACKAGE.len() as u64);
        fs::write(path, PACKAGE).map_err(io)
    })
    .unwrap();
    assert_eq!(fs::read(&out).unwrap(), PACKAGE);
    let offline = crate::verify(&offer.receipt, fixture.key.public_key().as_ref(), TARGET).unwrap();
    assert!(
        fetch(&offline, &out, |_, _, _, _| panic!(
            "offline receipt cannot initiate a download"
        ))
        .is_err()
    );
}

#[test]
fn discovery_rejects_wrong_release_missing_assets_repeated_ids_and_untrusted_coordinates() {
    for (field, bad) in [
        ("draft", json!(true)),
        ("prerelease", json!(true)),
        ("tag_name", json!("v9.9.9")),
    ] {
        let mut fixture = Fixture::new();
        fixture.metadata[field] = bad;
        assert!(fixture.check().is_err());
    }
    for i in 0..4 {
        let mut missing = Fixture::new();
        missing.metadata["assets"].as_array_mut().unwrap().remove(i);
        assert!(missing.check().is_err());
        for (field, bad) in [
            ("id", json!(0)),
            ("id", json!("12")),
            ("size", json!(0)),
            ("state", json!("new")),
            (
                "browser_download_url",
                json!(
                    "https://github.com/other/project/releases/download/v1.2.3/asset?secret=hidden"
                ),
            ),
            (
                "browser_download_url",
                json!(format!("{REPO}/v1.2.4/latest.json")),
            ),
            (
                "browser_download_url",
                json!(format!("{REPO}/v1.2.3/latest.json?secret=hidden")),
            ),
            (
                "browser_download_url",
                json!("https://api.github.com/repos/junyi-deep/herdr-cn/releases/assets/12"),
            ),
        ] {
            let mut fixture = Fixture::new();
            fixture.metadata["assets"][i][field] = bad;
            assert!(!fixture.check().unwrap_err().contains("hidden"));
        }
    }
    for (field, bad) in [
        ("id", json!(19)),
        ("name", json!("LATEST.JSON")),
        ("name", json!("latest.json")),
        ("size", json!(ARCHIVE_LIMIT + 1)),
        ("size", json!(PACKAGE.len() + 1)),
    ] {
        let mut fixture = Fixture::new();
        fixture.metadata["assets"][0][field] = bad;
        assert!(fixture.check().is_err());
    }
}

#[test]
fn invalid_signatures_mixed_releases_and_damaged_packages_fail_closed() {
    let mut f = Fixture::new();
    f.signature[0] ^= 1;
    assert!(f.check().is_err());
    let mut f = Fixture::new();
    // A valid detached signature must not rescue an invalid manifest
    // signature, even when every length and inventory digest still matches.
    let mut envelope: Value = serde_json::from_slice(&f.manifest).unwrap();
    envelope["signature"] = json!(B64.encode([0; 64]));
    f.manifest = serde_json::to_vec(&envelope).unwrap();
    f.sums[..64].copy_from_slice(hash(&f.manifest).as_bytes());
    f.signature = f.key.sign(&f.sums).as_ref().to_vec();
    assert_eq!(f.check().unwrap_err(), BAD);
    let mut f = Fixture::new();
    f.sums[0] = if f.sums[0] == b'0' { b'1' } else { b'0' };
    f.signature = f.key.sign(&f.sums).as_ref().to_owned();
    assert!(f.check().is_err());
    let mut f = Fixture::new();
    f.signature.pop();
    assert!(f.check().is_err());
    let offer = Fixture::new().check().unwrap();
    let temp = scratch(&std::env::temp_dir()).unwrap();
    let out = temp.0.join("package");
    for bytes in [&PACKAGE[..5], &[0; PACKAGE.len()][..], PACKAGE] {
        assert!(
            fetch(&offer, &out, |_, path, _, _| {
                fs::write(path, bytes).unwrap();
                if bytes == PACKAGE {
                    Err("transport failed".into())
                } else {
                    Ok(())
                }
            })
            .is_err()
        );
        assert!(!out.exists());
    }
}
