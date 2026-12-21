//! Windows current-user static settings. Never run a PAC script or borrow
//! credentials saved for the independent manual profile.
use super::Policy;

#[cfg(any(windows, test))]
fn endpoint(value: Option<&str>) -> Result<String, String> {
    let Some(host) = value else {
        return Ok(String::new());
    };
    let settings = super::Settings {
        mode: super::Mode::Http,
        address: if host.contains("://") {
            host.to_owned()
        } else {
            format!("http://{host}")
        },
        ..Default::default()
    };
    settings
        .validate()
        .map_err(|_| "不支持此系统代理，请使用手动 HTTP 代理 / Unsupported system proxy")?;
    Ok(settings.address)
}

#[cfg(any(windows, test))]
pub(super) fn parse(server: &str, exceptions: &str) -> Result<Policy, String> {
    let (mut common, mut http, mut https) = (None, None, None);
    for part in server.split([';', ' ', '\t']).filter(|s| !s.is_empty()) {
        match part.split_once('=') {
            Some((key, value)) if key.eq_ignore_ascii_case("http") => http = Some(value),
            Some((key, value)) if key.eq_ignore_ascii_case("https") => https = Some(value),
            Some(_) => (),
            None => common = Some(part),
        }
    }
    let mut rules = Vec::new();
    for rule in exceptions.split([';', ',', ' ', '\t']) {
        if rule == "*" {
            rules = vec!["*"];
            break;
        }
        let host = rule.strip_prefix("*.").unwrap_or(rule);
        if !host.trim_matches('.').is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            // Keep the leading wildcard. curl's NO_PROXY suffix matching
            // would otherwise also bypass the apex (and vice versa).
            rules.push(rule);
        }
    }
    Ok(Policy {
        http: endpoint(http.or(common))?,
        https: endpoint(https.or(common))?,
        bypass: rules.join(",").to_ascii_lowercase(),
    })
}

#[cfg(windows)]
pub(super) fn current() -> Result<Policy, String> {
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, GetLastError, GlobalFree},
        Networking::WinHttp::{
            WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WinHttpGetIEProxyConfigForCurrentUser,
        },
    };
    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    // SAFETY: WinHTTP returns owned, NUL-terminated GlobalAlloc strings. Copy
    // both values before freeing all three buffers, including the unused PAC URL.
    unsafe {
        if WinHttpGetIEProxyConfigForCurrentUser(&mut config) == 0 {
            if GetLastError() == ERROR_FILE_NOT_FOUND {
                return Ok(Policy::default());
            }
            return Err("无法读取当前用户的系统代理 / Cannot read Windows proxy settings".into());
        }
        let copy = |p: *mut u16| {
            if p.is_null() {
                return String::new();
            }
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        };
        let server = copy(config.lpszProxy);
        let exceptions = copy(config.lpszProxyBypass);
        for ptr in [
            config.lpszAutoConfigUrl,
            config.lpszProxy,
            config.lpszProxyBypass,
        ] {
            if !ptr.is_null() {
                GlobalFree(ptr.cast());
            }
        }
        parse(&server, &exceptions)
    }
}

#[cfg(not(windows))]
pub(super) fn current() -> Result<Policy, String> {
    Err("系统代理选项仅适用于 Windows / System proxy requires Windows".into())
}
