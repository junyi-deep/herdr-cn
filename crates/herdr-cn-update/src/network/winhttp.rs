//! One HTTPS GET on the exact same Windows route. Never carry cookies,
//! credentials, or automatic redirects across the transport boundary.
use super::{chain, revocation::Verified};
use std::{ffi::c_void, ptr};
use std::{
    io::{self, Read},
    time::Instant,
};
use url::{Position, Url};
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

pub(super) struct Body {
    // Fields drop in declaration order. Keep the parent handles alive
    // through the last read, including error and cancellation paths.
    request: Handle,
    _host: Handle,
    _client: Handle,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        // SAFETY: WinHTTP is synchronous and writes at most buf.len() bytes.
        unsafe {
            check(WinHttpReadData(
                self.request.0,
                buf.as_mut_ptr().cast(),
                buf.len().min(u32::MAX as usize) as u32,
                &mut n,
            ))?;
        }
        Ok(n as usize)
    }
}

fn remaining(deadline: Instant) -> Result<u32, String> {
    let ms = deadline
        .saturating_duration_since(Instant::now())
        .as_millis();
    if ms == 0 {
        return Err("请求超时 / Request timed out".into());
    }
    Ok(ms.min(12_000) as u32)
}

fn failure(err: io::Error) -> String {
    format!(
        "请求失败 / Request failed (Win32 {})",
        err.raw_os_error().unwrap_or_default()
    )
}

fn open(host: &str, path: &str, proxy: &str, timeout: i32) -> io::Result<Body> {
    let hostname = wide(host);
    let path = wide(path);
    let address = wide(proxy);
    let (access, server) = if proxy.is_empty() {
        (WINHTTP_ACCESS_TYPE_NO_PROXY, ptr::null())
    } else {
        (WINHTTP_ACCESS_TYPE_NAMED_PROXY, address.as_ptr())
    };
    // SAFETY: synchronous session. Strings are NUL terminated and live
    // across each call. Only HTTPS on port 443 is eligible.
    unsafe {
        let client = Handle::new(WinHttpOpen(w!("Herdr-CN"), access, server, ptr::null(), 0))?;
        check(WinHttpSetTimeouts(
            client.0, timeout, timeout, timeout, timeout,
        ))?;
        let host = Handle::new(WinHttpConnect(client.0, hostname.as_ptr(), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            host.0,
            w!("GET"),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
        ))?;
        request.option(WINHTTP_OPTION_ENABLE_FEATURE, WINHTTP_ENABLE_SSL_REVOCATION)?;
        // A fresh WinHttpOpen alone does not prevent cross-session pooling.
        // Each verified redirect is routed anew. Do not leave a tunnel for
        // the next hop or a subsequent test after a proxy settings change.
        request.option(
            WINHTTP_OPTION_DISABLE_FEATURE,
            WINHTTP_DISABLE_AUTHENTICATION
                | WINHTTP_DISABLE_COOKIES
                | WINHTTP_DISABLE_REDIRECTS
                | WINHTTP_DISABLE_KEEP_ALIVE,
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
        Ok(Body {
            request,
            _host: host,
            _client: client,
        })
    }
}

fn location(request: &Handle) -> Result<String, String> {
    const INVALID: &str = "重定向地址无效 / Invalid redirect";
    let mut buffer = vec![0u16; 16 * 1024];
    let mut bytes = size_of_val(buffer.as_slice()) as u32;
    // SAFETY: the length is in bytes. WinHTTP reports the number of
    // bytes written excluding the terminating NUL after a successful call.
    unsafe {
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_LOCATION,
            ptr::null(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
            ptr::null_mut(),
        ))
        .map_err(failure)?;
    }
    if !bytes.is_multiple_of(2) {
        return Err(INVALID.into());
    }
    String::from_utf16(buffer.get(..bytes as usize / 2).ok_or(INVALID)?).map_err(|_| INVALID.into())
}

pub(super) fn get(target: &Url, proxy: &str, deadline: Instant) -> Result<Verified<Body>, String> {
    let host = target
        .host_str()
        .ok_or("缺少更新主机 / Missing update host")?;
    // Url already percent-encodes the path and signed query. Fragments
    // must never become part of the request.
    let path = &target[Position::BeforePath..Position::AfterQuery];
    let body = open(host, path, proxy, remaining(deadline)? as i32).map_err(failure)?;
    chain::verify(body.request.0, host, remaining(deadline)?)?;
    let mut status = 0u32;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: the number flag returns one DWORD to the writable buffer.
    unsafe {
        check(WinHttpQueryHeaders(
            body.request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            ptr::from_mut(&mut status).cast(),
            &mut len,
            ptr::null_mut(),
        ))
        .map_err(failure)?;
    }
    match status {
        200 => Ok(Verified::Body(body)),
        301 | 302 | 303 | 307 | 308 => location(&body.request).map(Verified::Redirect),
        _ => Err(format!("HTTP {status}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn no_proxy_authentication_or_route_fallback() {
        let (address, proxy) = super::super::tests::serve(
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            0,
        );
        let target = Url::parse(crate::MANIFEST).unwrap();
        assert!(
            get(
                &target,
                address.strip_prefix("http://").unwrap(),
                Instant::now() + Duration::from_secs(5)
            )
            .is_err()
        );
        let received = proxy.join().unwrap().to_lowercase();
        assert!(received.starts_with("connect github.com:443 "));
        assert!(!received.contains("authorization:"));
    }
}
