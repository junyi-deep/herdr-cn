//! herdr-cn uses only the Core installed alongside the app.
//! There is no global Core fallback or independent Core updater.
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

pub const PIN: &str = "0.1.23";

pub fn bundled() -> PathBuf {
    std::env::current_exe()
        .expect("application path")
        .with_file_name(format!("herdr-core{}", std::env::consts::EXE_SUFFIX))
}

pub fn endpoint(dir: &Path) -> (String, PathBuf) {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    let hash = format!("{:x}", Sha256::digest(dir.as_os_str().as_encoded_bytes()));
    let session = format!("cn-{}", &hash[..20]);
    #[cfg(windows)]
    let socket = PathBuf::from(format!(r"\\.\pipe\herdr-{session}.sock"));
    #[cfg(not(windows))]
    let socket = crate::mods::home()
        .join(".herdr-cn-run")
        .join(format!("{session}.sock"));
    (session, socket)
}

/// HC_SOCKET must override a global socket in Core's config.toml.
/// Neither HOME nor any XDG variable is changed.
pub fn isolate() {
    let home = crate::mods::app_dir();
    if std::env::args_os().len() == 1 {
        let _ = std::fs::create_dir_all(&home);
    }
    let (session, socket) = endpoint(&home);
    // SAFETY: called before initializing any background threads.
    unsafe {
        std::env::set_var("HC_SESSION", session);
        std::env::set_var("HC_SOCKET", socket);
        for key in [
            "HC_TERMINAL_ID",
            "HC_TERMINAL_SOCKET",
            "HC_RUNTIME",
            "HC_SCOPE",
            "CODEX_THREAD_ID",
            "CODEX_INTERNAL_ORIGINATOR_OVERRIDE",
            "CLAUDECODE",
        ] {
            std::env::remove_var(key);
        }
    }
    use_core(bundled());
}

pub fn validate(bin: &Path) -> Result<(), String> {
    if !bin.is_file() || bin.is_symlink() {
        return Err(format!(
            "{} · {}",
            crate::cn::tr("Bundled Core is missing"),
            bin.display()
        ));
    }
    let expected = format!("hc {PIN}");
    match version(bin) {
        Some(actual) if actual == expected => Ok(()),
        actual => Err(format!(
            "{} · {} · {actual:?} / {expected}",
            crate::cn::tr("Damaged or incompatible Core"),
            bin.display()
        )),
    }
}
static BIN: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn path() -> PathBuf {
    BIN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(bundled)
}

/// A command that runs the active `herdr-core` (on the host or inside WSL).
pub fn command() -> Command {
    crate::spawn::command(path())
}

/// Uses this core from now on, and puts its folder on PATH ahead of any
/// other `hc`, so mods' `hc()` and anything the app runs find the same one.
pub fn use_core(bin: PathBuf) {
    if crate::wsl::active().is_some() {
        if let Some(dir) = bin.parent() {
            crate::wsl::prepend_path(dir);
        }
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        if let Some(joined) = path_for_core(&path, &bin, &hc_names()) {
            // SAFETY: set once at start, before other threads read the environment.
            unsafe { std::env::set_var("PATH", joined) };
        }
    }
    *BIN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(bin);
}

/// PATH where `hc` finds `bin`, or None if it already does. The folder goes
/// just before the first entry that may hold another `hc`, so NixOS keeps
/// /run/wrappers/bin ahead of it.
fn path_for_core(path: &std::ffi::OsStr, bin: &Path, hc_names: &[String]) -> Option<std::ffi::OsString> {
    let dir = bin.parent()?;
    let dirs: Vec<PathBuf> = if path.is_empty() {
        Vec::new()
    } else {
        std::env::split_paths(path).collect()
    };
    // Relative entries (``, `.`) are another folder in each pane: assume an `hc` there.
    // Shells pick different names, so another folder is ours only if every `hc` in it is the core.
    let hcs_in = |d: &Path| {
        hc_names
            .iter()
            .map(|name| d.join(name))
            .filter(|hc| hc.is_file())
            .collect::<Vec<_>>()
    };
    let stop = dirs.iter().position(|d| d.is_relative() || !hcs_in(d).is_empty());
    if let Some(d) = stop.map(|i| &dirs[i])
        && d.is_absolute()
        && (d == dir
            || bin
                .canonicalize()
                .is_ok_and(|core| hcs_in(d).iter().all(|hc| hc.canonicalize().is_ok_and(|hc| hc == core))))
    {
        return None;
    }
    let (before, after) = dirs.split_at(stop.unwrap_or(0));
    let others = |d: &&PathBuf| *d != dir;
    let dirs = before
        .iter()
        .filter(others)
        .map(PathBuf::as_path)
        .chain([dir])
        .chain(after.iter().filter(others).map(PathBuf::as_path));
    std::env::join_paths(dirs).ok()
}

/// The file names a shell runs for `hc`.
fn hc_names() -> Vec<String> {
    if cfg!(windows) {
        pathext_names(&std::env::var("PATHEXT").unwrap_or_default())
    } else {
        vec!["hc".into()]
    }
}

/// Windows shells try each PATHEXT extension, and PowerShell also runs
/// `.ps1` scripts, so an earlier `hc.cmd` or `hc.ps1` wins over our `hc.exe`.
fn pathext_names(pathext: &str) -> Vec<String> {
    let pathext = if pathext.trim().is_empty() {
        ".COM;.EXE;.BAT;.CMD"
    } else {
        pathext
    };
    let exts = pathext.split(';').map(str::trim).filter(|ext| !ext.is_empty());
    exts.chain([".ps1"])
        .map(|ext| format!("hc{}", ext.to_ascii_lowercase()))
        .collect()
}

/// Finder and Dock launches don't inherit the person's shell PATH.
#[cfg(target_os = "macos")]
pub fn fill_path() {
    if std::os::unix::process::parent_id() != 1 {
        return;
    }
    let home = crate::mods::home();
    let current = std::env::var_os("PATH").unwrap_or_default();
    if let Some(path) = merged_path(login_shell_path().as_deref(), &usual_dirs(&home)[..3], &current) {
        // SAFETY: called at startup, before other threads read the environment.
        unsafe { std::env::set_var("PATH", path) };
        // A login shell may also have placed the global hc before our helper.
        use_core(bundled());
    }
}

#[cfg(any(target_os = "macos", test))]
fn merged_path(
    login: Option<&std::ffi::OsStr>,
    usual: &[PathBuf],
    current: &std::ffi::OsStr,
) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = login.map(|path| dirs_on(path).collect()).unwrap_or_default();
    dirs.extend_from_slice(usual);
    dirs.extend(dirs_on(current));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| seen.insert(dir.clone()));
    std::env::join_paths(dirs).ok()
}

/// `hc X.Y.Z` if this binary is herdr-core and runs.
pub fn version(bin: &Path) -> Option<String> {
    if crate::wsl::active().is_some() {
        return crate::wsl::version(bin).ok().flatten();
    }
    let out = crate::spawn::command(bin)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && text.starts_with("hc ")).then_some(text)
}
fn dirs_on(path: &std::ffi::OsStr) -> impl Iterator<Item = PathBuf> + '_ {
    std::env::split_paths(path)
}
fn usual_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]
}
/// The PATH the person's login shell sets up, or None if it doesn't answer quickly.
fn login_shell_path() -> Option<std::ffi::OsString> {
    if cfg!(windows) {
        return None;
    }
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let mut child = crate::spawn::detached_command(shell)
        .args(["-lc", "printf 'herdr-path[%s]herdr-path' \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A slow or interactive shell profile must not hold up the app.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        if child.try_wait().ok()?.is_some() {
            break;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    login_path_answer(&out)
}

/// The PATH inside the probe's frame: a chatty profile prints around it, and a shell that
/// doesn't speak sh (nushell) answers an error, nothing, or `$PATH` literally.
fn login_path_answer(out: &str) -> Option<std::ffi::OsString> {
    let (_, rest) = out.split_once("herdr-path[")?;
    let (path, _) = rest.rsplit_once("]herdr-path")?;
    (!path.is_empty() && path != "$PATH").then(|| path.into())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_shell_answer_is_the_path_inside_the_frame() {
        for path in [
            "/opt/homebrew/bin:/usr/bin::/bin",
            ".:/custom/agents/bin:/usr/bin",
            "~/bin:/opt/$x/bin:bin",
            ":/usr/bin:",
            ":",
        ] {
            let framed = format!("Welcome!\nherdr-path[{path}]herdr-path\nbye\n");
            assert_eq!(
                login_path_answer(&framed).as_deref(),
                Some(std::ffi::OsStr::new(path)),
                "{path:?}"
            );
        }
        // What nushell answers, a shell that printed nothing, and an unexpanded PATH.
        for garbage in [
            "Error: nu::parser::missing_flag_param",
            "",
            "/usr/bin:/bin",
            "herdr-path[]herdr-path",
            "herdr-path[$PATH]herdr-path",
        ] {
            assert_eq!(login_path_answer(garbage), None, "{garbage:?}");
        }
    }

    #[test]
    fn endpoint_bound_to_product_home() {
        let a = endpoint(Path::new("/alpha"));
        assert_eq!(a, endpoint(Path::new("/alpha")));
        assert_ne!(a, endpoint(Path::new("/beta")));
        assert!(a.0.starts_with("cn-"));
    }
    #[test]
    fn never_fall_back_to_path() {
        assert!(validate(Path::new("missing-core")).is_err());
        assert_eq!(bundled().parent(), std::env::current_exe().unwrap().parent());
    }
    #[test]
    fn startup_path_keeps_shell_order_and_falls_back_to_usual_dirs() {
        let usual = [
            PathBuf::from("/home/test/.local/bin"),
            PathBuf::from("/opt/homebrew/bin"),
        ];
        let current = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();
        let login = std::env::join_paths(["/custom/bin", "/opt/homebrew/bin", "/usr/bin"]).unwrap();
        let merged = merged_path(Some(&login), &usual, &current).unwrap();
        assert_eq!(
            std::env::split_paths(&merged).collect::<Vec<_>>(),
            [
                "/custom/bin",
                "/opt/homebrew/bin",
                "/usr/bin",
                "/home/test/.local/bin",
                "/bin"
            ]
            .map(PathBuf::from)
        );
        let fallback = merged_path(None, &usual, &current).unwrap();
        assert_eq!(
            std::env::split_paths(&fallback).collect::<Vec<_>>(),
            ["/home/test/.local/bin", "/opt/homebrew/bin", "/usr/bin", "/bin"].map(PathBuf::from)
        );
    }

    // Fakes the binary with a shell script.
    #[cfg(unix)]
    #[test]
    fn only_a_binary_that_says_hc_counts() {
        // Runtime writes can leave a writer fd in a parallel fork, causing ETXTBSY.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/core-bin");
        assert_eq!(version(&dir.join("hc")), None);
        let real = dir.join("herdr-core");
        assert_eq!(version(&real).as_deref(), Some("hc 0.1.1"));
        assert!(validate(&real).is_err());
    }

    /// Folders under a fresh temp root, each holding the named (empty) programs.
    fn bin_dirs(test: &str, dirs: &[(&str, &[&str])]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("herdr-app-core-path-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (dir, programs) in dirs {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            for program in *programs {
                std::fs::write(
                    root.join(dir)
                        .join(format!("{program}{}", std::env::consts::EXE_SUFFIX)),
                    "",
                )
                .unwrap();
            }
        }
        root
    }

    fn path_of(root: &Path, dirs: &[&str]) -> std::ffi::OsString {
        std::env::join_paths(
            dirs.iter()
                .map(|d| if d.is_empty() { PathBuf::new() } else { root.join(d) }),
        )
        .unwrap()
    }

    fn core_in(root: &Path, dir: &str) -> PathBuf {
        root.join(dir)
            .join(format!("herdr-core{}", std::env::consts::EXE_SUFFIX))
    }

    #[test]
    fn path_stays_when_the_core_is_already_first() {
        let root = bin_dirs("first", &[("core", &["herdr-core", "hc"]), ("wrappers", &["sudo"])]);
        assert_eq!(
            path_for_core(
                &path_of(&root, &["core", "wrappers"]),
                &core_in(&root, "core"),
                &hc_names()
            ),
            None
        );
    }

    #[test]
    fn path_keeps_nixos_wrappers_ahead_of_the_core() {
        let root = bin_dirs(
            "nixos",
            &[("wrappers", &["sudo"]), ("sw", &["herdr-core", "hc", "sudo"])],
        );
        assert_eq!(
            path_for_core(&path_of(&root, &["wrappers", "sw"]), &core_in(&root, "sw"), &hc_names()),
            None
        );
    }

    #[test]
    fn path_moves_the_core_just_ahead_of_another_hc() {
        let root = bin_dirs(
            "shadow",
            &[
                ("wrappers", &["sudo"]),
                ("wm", &["hc"]),
                ("core", &["herdr-core", "hc"]),
            ],
        );
        let path = path_for_core(
            &path_of(&root, &["wrappers", "wm", "core"]),
            &core_in(&root, "core"),
            &hc_names(),
        );
        assert_eq!(path, Some(path_of(&root, &["wrappers", "core", "wm"])));
    }

    #[test]
    fn windows_counts_every_pathext_hc_and_powershell_scripts() {
        assert_eq!(
            pathext_names(".COM;.EXE;.BAT;.CMD;.PY"),
            ["hc.com", "hc.exe", "hc.bat", "hc.cmd", "hc.py", "hc.ps1"]
        );
        assert_eq!(pathext_names(""), ["hc.com", "hc.exe", "hc.bat", "hc.cmd", "hc.ps1"]);
    }

    #[test]
    fn path_moves_the_core_ahead_of_an_earlier_powershell_script() {
        let root = bin_dirs("ps1", &[("tools", &[]), ("core", &["herdr-core"])]);
        std::fs::write(root.join("tools/hc.ps1"), "").unwrap();
        std::fs::write(root.join("core/hc.exe"), "").unwrap();
        let path = path_for_core(
            &path_of(&root, &["tools", "core"]),
            &core_in(&root, "core"),
            &pathext_names(""),
        );
        assert_eq!(path, Some(path_of(&root, &["core", "tools"])));
    }

    #[cfg(unix)]
    #[test]
    fn path_stays_when_an_earlier_hc_is_the_same_core() {
        let root = bin_dirs("link", &[("core", &["herdr-core"]), ("links", &[])]);
        std::os::unix::fs::symlink(core_in(&root, "core"), root.join("links/hc")).unwrap();
        assert_eq!(
            path_for_core(
                &path_of(&root, &["links", "core"]),
                &core_in(&root, "core"),
                &hc_names()
            ),
            None
        );
    }

    /// cmd may run the linked `hc.exe` while PowerShell runs the other `hc.ps1`.
    #[cfg(unix)]
    #[test]
    fn path_moves_the_core_ahead_of_a_link_folder_with_another_hc() {
        let root = bin_dirs("mixed", &[("core", &["herdr-core"]), ("links", &[])]);
        std::os::unix::fs::symlink(core_in(&root, "core"), root.join("links/hc.exe")).unwrap();
        let path = path_of(&root, &["links", "core"]);
        assert_eq!(path_for_core(&path, &core_in(&root, "core"), &pathext_names("")), None);
        std::fs::write(root.join("links/hc.ps1"), "").unwrap();
        assert_eq!(
            path_for_core(&path, &core_in(&root, "core"), &pathext_names("")),
            Some(path_of(&root, &["core", "links"]))
        );
    }

    /// `""` and `tools` are a different folder in each pane, so either may hold another `hc`.
    #[test]
    fn path_moves_the_core_ahead_of_relative_entries_and_keeps_them() {
        let root = bin_dirs("relative", &[("wrappers", &["sudo"]), ("core", &["herdr-core", "hc"])]);
        let path_with = |dirs: [&Path; 4]| std::env::join_paths(dirs).unwrap();
        let (wrappers, core) = (root.join("wrappers"), root.join("core"));
        let path = path_for_core(
            &path_with([&wrappers, "".as_ref(), "tools".as_ref(), &core]),
            &core_in(&root, "core"),
            &hc_names(),
        );
        assert_eq!(path, Some(path_with([&wrappers, &core, "".as_ref(), "tools".as_ref()])));
    }

    #[test]
    fn path_gets_a_missing_core_first() {
        let root = bin_dirs(
            "missing",
            &[("wrappers", &["sudo"]), ("other", &[]), ("core", &["herdr-core", "hc"])],
        );
        let path = path_for_core(
            &path_of(&root, &["wrappers", "other"]),
            &core_in(&root, "core"),
            &hc_names(),
        );
        assert_eq!(path, Some(path_of(&root, &["core", "wrappers", "other"])));
    }

    #[test]
    fn path_is_just_the_core_when_empty() {
        let root = bin_dirs("empty", &[("core", &["herdr-core", "hc"])]);
        let path = path_for_core(std::ffi::OsStr::new(""), &core_in(&root, "core"), &hc_names());
        assert_eq!(path, Some(root.join("core").into_os_string()));
    }
}
