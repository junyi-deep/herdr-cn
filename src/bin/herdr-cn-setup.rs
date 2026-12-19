//! Extracted into Inno's temporary directory, never installed. No process
//! receives a shutdown request until the interactive installer confirms.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
#[path = "../cn_paths.rs"]
#[allow(dead_code)]
mod cn_paths;

#[cfg(windows)]
fn main() {
    std::process::exit(windows::run().unwrap_or(11));
}

#[cfg(windows)]
mod windows {
    use super::cn_paths;
    use std::{
        env,
        ffi::OsString,
        io,
        os::windows::{ffi::OsStringExt, process::CommandExt},
        path::{Path, PathBuf},
        process::{Command, Stdio},
        thread::sleep,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, ERROR_NO_MORE_FILES, GetLastError, HWND, INVALID_HANDLE_VALUE, LPARAM,
        },
        System::{Diagnostics::ToolHelp::*, Threading::*},
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
        },
    };

    #[derive(Default)]
    struct Running {
        apps: Vec<u32>,
        cores: Vec<u32>,
    }

    fn image(pid: u32) -> Option<PathBuf> {
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        // SAFETY: query-only handle and a writable buffer measured in UTF-16 units.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            if ok == 0 {
                return None;
            }
        }
        PathBuf::from(OsString::from_wide(&buf[..len as usize]))
            .canonicalize()
            .ok()
    }

    fn scan(dir: &Path) -> io::Result<Running> {
        let mut found = Running::default();
        // SAFETY: initialize the required structure size, walk a private snapshot
        // synchronously and release the handle before propagating any error.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let mut item = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(snap, &mut item);
            while ok != 0 {
                let n = item
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(item.szExeFile.len());
                let name = String::from_utf16_lossy(&item.szExeFile[..n]).to_ascii_lowercase();
                let pid = item.th32ProcessID;
                if matches!(name.as_str(), "herdr-app.exe" | "herdr-core.exe")
                    && image(pid).as_deref() == Some(dir.join(&name).as_path())
                {
                    if name == "herdr-app.exe" {
                        found.apps.push(pid)
                    } else {
                        found.cores.push(pid)
                    }
                }
                ok = Process32NextW(snap, &mut item);
            }
            let error = GetLastError();
            CloseHandle(snap);
            if error != ERROR_NO_MORE_FILES {
                return Err(io::Error::from_raw_os_error(error as i32));
            }
        }
        Ok(found)
    }

    unsafe extern "system" fn close(hwnd: HWND, data: LPARAM) -> i32 {
        // SAFETY: EnumWindows calls this synchronously with the borrowed install path.
        unsafe {
            let dir = &*(data as *const PathBuf);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if IsWindowVisible(hwnd) != 0
                && image(pid).as_deref() == Some(dir.join("herdr-app.exe").as_path())
            {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        1
    }

    fn core(dir: &Path, action: &str) -> Option<serde_json::Value> {
        let (session, socket) = cn_paths::endpoint(&cn_paths::app_dir());
        let mut child = Command::new(dir.join("herdr-core.exe"))
            .env("HC_SESSION", session)
            .env("HC_SOCKET", socket)
            .env_remove("HC_TERMINAL_ID")
            .env_remove("HC_TERMINAL_SOCKET")
            .env_remove("HC_RUNTIME")
            .env_remove("HC_SCOPE")
            .args(["--json", "server", action])
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let deadline = Instant::now() + Duration::from_secs(4);
        while child.try_wait().ok()?.is_none() {
            if Instant::now() >= deadline {
                // Only this short-lived status/stop client, never the server.
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            sleep(Duration::from_millis(60));
        }
        let output = child.wait_with_output().ok()?;
        if !output.status.success() {
            return None;
        }
        serde_json::from_slice(&output.stdout).ok()
    }

    pub fn run() -> io::Result<i32> {
        let mut args = env::args_os().skip(1);
        let Some(dir) = args.next().map(PathBuf::from).filter(|d| d.is_absolute()) else {
            return Ok(11);
        };
        if !dir.try_exists()? {
            return Ok(0);
        }
        let dir = dir.canonicalize()?;
        let mut running = scan(&dir)?;
        if running.apps.is_empty() && running.cores.is_empty() {
            return Ok(0);
        }
        if args.next().as_deref() != Some(std::ffi::OsStr::new("--close-confirmed")) {
            return Ok(10);
        }
        if !running.apps.is_empty() {
            // SAFETY: the path remains alive until EnumWindows returns.
            unsafe {
                EnumWindows(Some(close), &dir as *const PathBuf as LPARAM);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut requested = false;
        while Instant::now() < deadline {
            running = scan(&dir)?;
            if running.apps.is_empty() {
                if running.cores.is_empty() {
                    return Ok(0);
                }
                if !requested {
                    requested = true;
                    // A custom home or another installation may own the endpoint.
                    // Only ask this installation's verified server to stop.
                    if let Some(status) = core(&dir, "status")
                        && status["version"] == cn_paths::PIN
                        && let Some(pid) =
                            status["pid"].as_u64().and_then(|id| u32::try_from(id).ok())
                        && running.cores.contains(&pid)
                        && image(pid).as_deref() == Some(dir.join("herdr-core.exe").as_path())
                    {
                        core(&dir, "stop");
                    }
                }
            }
            sleep(Duration::from_millis(250));
        }
        Ok(10)
    }
}
