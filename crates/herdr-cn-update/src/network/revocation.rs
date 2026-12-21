//! Windows can obtain a fresh revocation result while building a chain.
//! A successful HEAD only permits one more *identical*, fully verified curl
//! GET. Never consume data from WinHTTP or change the configured proxy.
use std::{ffi::c_void, ptr};
use windows_sys::{Win32::Networking::WinHttp::*, core::w};

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> std::io::Result<Self> {
        if raw.is_null() {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }

    fn option(&self, key: u32, value: u32) -> std::io::Result<()> {
        // SAFETY: synchronous request, live handle and DWORD for this call.
        check(unsafe {
            WinHttpSetOption(
                self.0,
                key,
                ptr::from_ref(&value).cast(),
                size_of::<u32>() as u32,
            )
        })
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each successful API call transfers one new owned handle.
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn check(ok: i32) -> std::io::Result<()> {
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub(super) fn head(proxy: &str) -> std::io::Result<u32> {
    let location = crate::MANIFEST
        .strip_prefix("https://github.com/")
        .ok_or(std::io::ErrorKind::InvalidInput)?;
    let path = wide(&format!("/{location}"));
    let address = wide(proxy);
    let (access, server) = if proxy.is_empty() {
        (WINHTTP_ACCESS_TYPE_NO_PROXY, ptr::null())
    } else {
        (WINHTTP_ACCESS_TYPE_NAMED_PROXY, address.as_ptr())
    };
    // SAFETY: all strings are nul-terminated and outlive the synchronous
    // calls. Child handles close before their parents, including on errors.
    unsafe {
        let client = Handle::new(WinHttpOpen(w!("Herdr-CN"), access, server, ptr::null(), 0))?;
        check(WinHttpSetTimeouts(client.0, 5000, 5000, 5000, 5000))?;
        let host = Handle::new(WinHttpConnect(client.0, w!("github.com"), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            host.0,
            w!("HEAD"),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
        ))?;
        request.option(WINHTTP_OPTION_ENABLE_FEATURE, WINHTTP_ENABLE_SSL_REVOCATION)?;
        request.option(
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS,
        )?;
        check(WinHttpSendRequest(
            request.0,
            ptr::null(),
            0,
            ptr::null(),
            0,
            0,
            0,
        ))?;
        check(WinHttpReceiveResponse(request.0, ptr::null_mut()))?;
        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            ptr::from_mut(&mut status).cast(),
            &mut len,
            ptr::null_mut(),
        ))?;
        Ok(status)
    }
}

// A connection failure is not enough to authorize a second request. Limit
// this to the initial manifest handshake, before any HTTP response. Do not
// guess whether a proxy was bypassed, use credentials, or replay redirects.
fn route(s: &super::Settings, proxy: &str, response: &std::process::Output) -> Option<String> {
    if !matches!(response.status.code(), Some(35 | 60)) {
        return None;
    }
    let error = String::from_utf8_lossy(&response.stderr).to_ascii_lowercase();
    if !error.contains("schannel") || !super::unknown_revocation(&error) || super::revoked(&error) {
        return None;
    }
    // The second write-out line must be empty on a first-hop TLS failure.
    let stats = &response.stdout;
    match stats
        .strip_suffix(b"\r\n")
        .or_else(|| stats.strip_suffix(b"\n"))
        .unwrap_or(stats)
    {
        b"0 000 000" if proxy.is_empty() => Some(String::new()),
        b"0 000 200"
            if !proxy.is_empty()
                && !(s.mode == super::Mode::Http
                    && (s.account.is_some() || !s.username.is_empty())) =>
        {
            let url = url::Url::parse(proxy).ok()?;
            let host = url.host()?;
            if let url::Host::Domain(d) = host
                && !d
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            {
                return None;
            }
            // CURLOPT_PROXY defaults to 1080 for HTTP proxies. Url strips
            // an explicit :80, so check the configured spelling as well.
            let authority = proxy.split_once("://")?.1.trim_end_matches('/');
            if authority.eq_ignore_ascii_case(&host.to_string()) {
                return Some(format!("{host}:1080"));
            }
            let endpoint = format!("{host}:{}", url.port_or_known_default()?);
            authority
                .eq_ignore_ascii_case(&endpoint)
                .then_some(endpoint)
        }
        _ => None,
    }
}

pub(super) fn first_hop(
    s: &super::Settings,
    proxy: &str,
    mut send: impl FnMut() -> Result<std::process::Output, String>,
    check_chain: impl FnOnce(&str) -> std::io::Result<u32>,
) -> Result<std::process::Output, String> {
    let first = send()?;
    let Some(server) = route(s, proxy, &first) else {
        return Ok(first);
    };
    let outcome = match check_chain(&server) {
        Ok(200 | 301 | 302 | 303 | 307 | 308) => {
            let second = send()?;
            super::check_output(crate::MANIFEST, crate::MANIFEST, !proxy.is_empty(), &second)
                .map_err(|e| format!("{e} · WinHTTP 首跳通过，curl 复核失败 / Recheck failed"))?;
            return Ok(second);
        }
        Ok(status) => format!("HTTP {status}"),
        Err(e) => format!("Win32 {}", e.raw_os_error().unwrap_or_default()),
    };
    // Never turn the independent check into an authoritative result.
    super::check_output(crate::MANIFEST, crate::MANIFEST, !proxy.is_empty(), &first)
        .map_err(|e| format!("{e} · WinHTTP {outcome}"))?;
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::windows::process::ExitStatusExt,
        process::{ExitStatus, Output},
    };

    fn reply(code: u32, stats: &str, reason: &str) -> Output {
        Output {
            status: ExitStatus::from_raw(code),
            stdout: stats.as_bytes().to_vec(),
            stderr: format!("schannel: {reason}").into_bytes(),
        }
    }

    #[test]
    fn recheck_uses_curl_proxy_port_and_rejects_ambiguous_authorities() {
        let first = reply(35, "0 000 200", "0x80092012");
        for (proxy, expected) in [
            ("http://proxy.invalid", Some("proxy.invalid:1080")),
            ("http://proxy.invalid:80/", Some("proxy.invalid:80")),
            ("http://[::1]:3128", Some("[::1]:3128")),
            ("http://user@proxy.invalid", None),
            ("http://proxy.invalid;other", None),
        ] {
            assert_eq!(
                route(&Default::default(), proxy, &first).as_deref(),
                expected
            );
        }
    }

    #[test]
    fn only_a_matching_strict_check_can_permit_one_fresh_get() {
        for (proxy, stats) in [("", "0 000 000"), ("http://127.0.0.1:7890", "0 000 200")] {
            for (head, curl) in [(302, 0), (302, 35), (407, 0), (0, 0)] {
                let mut calls = 0;
                let result = first_hop(
                    &Default::default(),
                    proxy,
                    || {
                        calls += 1;
                        Ok(if calls == 1 {
                            reply(35, stats, "0x80092012")
                        } else if curl == 0 {
                            reply(0, "2 200 000", "")
                        } else {
                            reply(35, stats, "0x80092013")
                        })
                    },
                    |address| {
                        assert_eq!(address, proxy.trim_start_matches("http://"));
                        if head == 0 {
                            Err(std::io::Error::from_raw_os_error(12175))
                        } else {
                            Ok(head)
                        }
                    },
                );
                assert_eq!(calls, if head == 302 { 2 } else { 1 });
                assert_eq!(result.is_ok(), head == 302 && curl == 0);
            }
        }
    }

    #[test]
    fn same_route_recheck_can_return_a_verified_https_redirect() {
        let proxy = "http://127.0.0.1:7890";
        let mut calls = 0;
        let result = first_hop(
            &Default::default(),
            proxy,
            || {
                calls += 1;
                Ok(if calls == 1 {
                    reply(35, "0 000 200\r\n", "0x80092012")
                } else {
                    reply(0, "0 302 200\r\nhttps://github.com/example", "")
                })
            },
            |server| {
                assert_eq!(server, "127.0.0.1:7890");
                Ok(302)
            },
        );
        assert!(result.is_ok());
        assert_eq!(calls, 2);
        assert!(
            route(
                &Default::default(),
                proxy,
                &reply(35, "0 000 200\nhttps://github.com/example", "0x80092012")
            )
            .is_none()
        );
    }

    #[test]
    fn no_check_for_revoked_untrusted_redirected_ambiguous_or_authenticated_requests() {
        let proxy = "http://proxy.invalid:3128";
        for (address, stats, error) in [
            (proxy, "0 000 200", "0x80092010 0x80092012"),
            (proxy, "0 000 200", "0x800b0109"),
            (proxy, "1 000 200", "0x80092012"),
            (proxy, "0 000 000", "0x80092012"),
            ("", "0 000 200", "0x80092012"),
            ("", "0 200 000", "0x80092012"),
        ] {
            assert!(route(&Default::default(), address, &reply(35, stats, error)).is_none());
        }
        let private = super::super::Settings {
            mode: super::super::Mode::Http,
            account: Some("ref".into()),
            ..Default::default()
        };
        assert!(route(&private, proxy, &reply(35, "0 000 200", "0x80092012")).is_none());
    }
    #[test]
    fn no_proxy_authentication_or_route_fallback() {
        let (address, proxy) = super::super::tests::serve(
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            0,
        );
        let result = head(address.strip_prefix("http://").unwrap());
        assert!(result.is_err() || result.unwrap() == 407);
        let received = proxy.join().unwrap().to_lowercase();
        assert!(received.starts_with("connect github.com:443 "));
        assert!(!received.contains("authorization:"));
    }

    #[test]
    #[ignore = "requires access to the public GitHub manifest over verified HTTPS"]
    fn strict_public_manifest_first_hop() {
        assert_eq!(head("").unwrap(), 302);
    }
}
