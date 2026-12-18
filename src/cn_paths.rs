//! Shared by the desktop app and the Windows hc console entry point.
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const PIN: &str = "0.1.23";

pub fn bundled() -> PathBuf {
    std::env::current_exe()
        .expect("application path")
        .with_file_name(format!("herdr-core{}", std::env::consts::EXE_SUFFIX))
}

fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| "/".into())
}

pub fn app_dir() -> PathBuf {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    env("HERDR_CN_HOME")
        .or_else(|| {
            if cfg!(debug_assertions) {
                env("HERDR_APP_HOME")
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            env("XDG_CONFIG_HOME")
                .unwrap_or_else(|| home().join(".config"))
                .join("herdr-cn")
        })
}

pub fn endpoint(dir: &Path) -> (String, PathBuf) {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    let hash = format!("{:x}", Sha256::digest(dir.as_os_str().as_encoded_bytes()));
    let session = format!("cn-{}", &hash[..20]);
    #[cfg(windows)]
    let socket = PathBuf::from(format!(r"\\.\pipe\herdr-{session}.sock"));
    #[cfg(not(windows))]
    let socket = home().join(".herdr-cn-run").join(format!("{session}.sock"));
    (session, socket)
}
