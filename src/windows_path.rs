//! Desktop PATH can predate an npm installation. Core rebuilds PATH for each
//! Windows terminal, so pass an explicit local PATH with the bundled hc first.
use std::{env, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};

fn registry_path(key: HKEY, subkey: &str) -> OsString {
    let subkey: Vec<_> = subkey.encode_utf16().chain([0]).collect();
    let mut buf = vec![0u16; 32768];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: NUL-terminated keys and a writable buffer sized in bytes.
    // RegGetValue expands REG_EXPAND_SZ unless RRF_NOEXPAND is set.
    let code = unsafe {
        RegGetValueW(
            key,
            subkey.as_ptr(),
            windows_sys::core::w!("Path"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if code != 0 {
        return OsString::new();
    }
    decode_path(&buf[..bytes as usize / 2])
}

fn decode_path(buf: &[u16]) -> OsString {
    // Expanded registry strings can contain padding after the first terminator.
    // An embedded NUL would make CreateProcessW reject the entire environment.
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end])
}

pub fn dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for path in [
        env::var_os("PATH").unwrap_or_default(),
        registry_path(
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        ),
        registry_path(HKEY_CURRENT_USER, "Environment"),
    ] {
        for dir in env::split_paths(&path) {
            if dir.is_absolute() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

pub fn terminal_env(env: &mut serde_json::Value, home: &std::path::Path) {
    let bin = crate::core_bin::bundled();
    let dir = bin.parent().expect("bundled core has a parent");
    let mut path = dirs();
    path.retain(|p| p != dir);
    path.insert(0, dir.to_owned());
    if let Ok(path) = env::join_paths(path) {
        env["PATH"] = serde_json::json!(path.to_string_lossy());
    }
    // Also propagate custom homes when Core was started outside the app.
    if let Ok(home) = std::path::absolute(home) {
        env["HERDR_CN_HOME"] = serde_json::json!(home.to_string_lossy());
    }
}

#[test]
fn registry_paths_end_at_the_first_nul() {
    let value: Vec<_> = "C:\\工具;D:\\bin\0\0".encode_utf16().collect();
    assert_eq!(decode_path(&value), r"C:\工具;D:\bin");
    assert_eq!(decode_path(&value[..value.len() - 2]), r"C:\工具;D:\bin");
}

#[test]
fn terminals_find_our_hc_first() {
    let mut env = serde_json::json!({});
    terminal_env(&mut env, &crate::mods::app_dir());
    assert!(!env["PATH"].as_str().unwrap().contains('\0'));
    assert_eq!(
        std::env::split_paths(env["PATH"].as_str().unwrap())
            .next()
            .unwrap(),
        crate::core_bin::bundled().parent().unwrap()
    );
    assert!(PathBuf::from(env["HERDR_CN_HOME"].as_str().unwrap()).is_absolute());
}
