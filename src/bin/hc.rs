//! Console launcher shipped on Windows. Keep argv, stdin/out and the Core exit status.
#[path = "../cn_paths.rs"]
mod cn_paths;
use std::{
    env, fs, io,
    process::{self, Command, Stdio},
};

fn run() -> io::Result<i32> {
    let core = cn_paths::bundled();
    if !core.is_file() || core.is_symlink() {
        return Err(io::Error::other(
            "缺少随包 Core / Missing bundled herdr-core",
        ));
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args
        .iter()
        .find(|a| *a != "--json")
        .is_some_and(|a| a == "update")
    {
        return Err(io::Error::other(
            "请通过 Herdr CN 更新 / Update Core with the app",
        ));
    }
    let version = Command::new(&core)
        .arg("--version")
        .stdin(Stdio::null())
        .output()?;
    if !version.status.success()
        || String::from_utf8_lossy(&version.stdout).trim() != format!("hc {}", cn_paths::PIN)
    {
        return Err(io::Error::other(
            "随包 Core 版本不匹配 / Incompatible bundled Core",
        ));
    }
    if args.len() == 1 && (args[0] == "--version" || args[0] == "-V") {
        println!("hc {}", cn_paths::PIN);
        return Ok(0);
    }
    let home = cn_paths::app_dir();
    fs::create_dir_all(&home)?;
    let (session, socket) = cn_paths::endpoint(&home);
    let mut cmd = Command::new(core);
    if env::var_os("HC_TERMINAL_SOCKET").as_deref() != Some(socket.as_os_str()) {
        cmd.env_remove("HC_TERMINAL_ID")
            .env_remove("HC_TERMINAL_SOCKET");
    }
    let status = cmd
        .env("HC_SESSION", session)
        .env("HC_SOCKET", socket)
        .env_remove("HC_RUNTIME")
        .env_remove("HC_SCOPE")
        .args(args)
        .status()?;
    Ok(status.code().unwrap_or(1))
}

fn main() {
    process::exit(run().unwrap_or_else(|error| {
        eprintln!("hc: {error}");
        1
    }));
}
