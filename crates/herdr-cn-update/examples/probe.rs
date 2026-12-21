//! Read-only end-to-end release probe. Does not touch a live installation.
//! Use --profile to check a preconfigured proxy with platform authentication.
use std::{env, path::PathBuf};

fn main() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let (root, temporary) = match args.next().as_deref() {
        Some("--profile") => (
            PathBuf::from(args.next().ok_or("missing profile directory")?),
            false,
        ),
        None => {
            let dir =
                env::temp_dir().join(format!("herdr-cn-release-probe-{}", std::process::id()));
            std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
            (dir, true)
        }
        _ => return Err("usage: probe [--profile DIRECTORY]".into()),
    };
    if !temporary && !root.join("update-network.json").is_file() {
        return Err("Save the network profile in the application first".into());
    }
    let result = herdr_cn_update::test_connection(&root);
    if temporary {
        let _ = std::fs::remove_dir(&root);
    }
    result?;
    println!(
        "{} · Release API, Ed25519 manifest, signed checksums and complete archive SHA-256 verified",
        herdr_cn_update::TARGET
    );
    Ok(())
}
