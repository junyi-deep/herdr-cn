//! Cross-check the signed manifest against the independently signed inventory
//! produced by packaging/release.py. Never normalize either signed byte string.
use ring::signature::{ED25519, UnparsedPublicKey};
use std::collections::HashMap;

const BAD_SIGNATURE: &str = "SHA256SUMS 签名无效 / Invalid SHA256SUMS signature";
const BAD_SUMS: &str = "SHA256SUMS 格式无效或文件重复 / Invalid or duplicate SHA256SUMS entry";
const MISMATCH: &str = "校验表与更新清单不符 / SHA256SUMS does not match the update manifest";

pub(super) fn verify(
    sums: &[u8],
    signature: &[u8],
    public: &[u8],
    manifest: &[u8],
    archive: &str,
    sha: &str,
) -> Result<(), String> {
    UnparsedPublicKey::new(&ED25519, public)
        .verify(sums, signature)
        .map_err(|_| BAD_SIGNATURE)?;

    // The publisher writes lowercase hex, two spaces, a bare filename and LF.
    // Parse the entire inventory, including rows after the two required files.
    let text = std::str::from_utf8(sums).map_err(|_| BAD_SUMS)?;
    let mut entries = HashMap::new();
    for line in text.strip_suffix('\n').ok_or(BAD_SUMS)?.split('\n') {
        let (digest, name) = line.split_once("  ").ok_or(BAD_SUMS)?;
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            || name.is_empty()
            || name.starts_with('.')
            || name.ends_with('.')
            || !name
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'_'))
            || entries.insert(name, digest).is_some()
        {
            return Err(BAD_SUMS.into());
        }
    }
    if entries.get("latest.json").copied() != Some(crate::hash(manifest).as_str())
        || !archive.ends_with(".tar.gz")
        || entries.get(archive).copied() != Some(sha)
    {
        return Err(MISMATCH.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const ARCHIVE: &str = "herdr-cn-1.2.3-windows-amd64.tar.gz";
    const MANIFEST: &[u8] = b"{\n  \"version\": \"1.2.3\"\n}";

    fn inventory() -> String {
        format!(
            "{}  herdr-cn-1.2.3-macos-arm64.dmg\n{}  {ARCHIVE}\n{}  latest.json\n",
            hash(b"installer"),
            hash(b"archive"),
            hash(MANIFEST)
        )
    }

    #[test]
    fn authenticates_the_original_inventory_and_both_required_hashes() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[0x78; 32]).unwrap();
        let key = pair.public_key().as_ref();
        let sums = inventory();
        let signed = pair.sign(sums.as_bytes());
        let sig = signed.as_ref();
        let sha = hash(b"archive");
        let check = |bytes: &[u8], signature: &[u8], public: &[u8]| {
            verify(bytes, signature, public, MANIFEST, ARCHIVE, &sha)
        };
        check(sums.as_bytes(), sig, key).unwrap();
        let changed = sums.replace(&hash(b"installer"), &hash(b"other"));
        assert!(check(changed.as_bytes(), sig, key).is_err());
        assert!(check(sums.as_bytes(), &sig[..63], key).is_err());
        assert!(check(sums.as_bytes(), &[0; 64], key).is_err());
        assert!(check(sums.as_bytes(), sig, &[0; 32]).is_err());
        let bytes = sums.as_bytes();
        assert!(verify(bytes, sig, key, br#"{"version":"1.2.3"}"#, ARCHIVE, &sha).is_err());
        assert!(verify(bytes, sig, key, MANIFEST, ARCHIVE, &hash(b"other")).is_err());
        assert!(verify(bytes, sig, key, MANIFEST, "other.tar.gz", &sha).is_err());
    }

    #[test]
    fn rejects_signed_ambiguous_or_incomplete_inventories() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[0x79; 32]).unwrap();
        let sums = inventory();
        let sha = hash(b"archive");
        let reject = |text: &str| {
            let bytes = text.as_bytes();
            assert!(
                verify(
                    bytes,
                    pair.sign(bytes).as_ref(),
                    pair.public_key().as_ref(),
                    MANIFEST,
                    ARCHIVE,
                    &sha
                )
                .is_err()
            );
        };
        reject(&format!("{sha}  {ARCHIVE}\n"));
        reject(&format!("{}  latest.json\n", hash(MANIFEST)));
        reject(&sums.replace("  latest.json", " latest.json"));
        reject(&sums.replace('\n', "\r\n"));
        reject(sums.trim_end());
        reject(&format!("{sums}\n"));
        reject(&format!("{sums}{}  bad.bin\n", "z".repeat(64)));
        for name in [
            ARCHIVE,
            "latest.json",
            "LATEST.JSON",
            "./latest.json",
            "../latest.json",
            "dir\\latest.json",
            "latest.json.",
            "latest.json:stream",
            "latest.json ",
        ] {
            reject(&format!("{sums}{sha}  {name}\n"));
        }
    }
}
