//! Release requests use the platform's native TLS defaults. Redirects stay
//! explicit so a signed URL is never passed to another origin as a Referer.
use super::{Mode, Settings};
use crate::{
    REPO,
    api::{LATEST, Resource},
};
use reqwest::{
    Proxy, StatusCode, Url,
    blocking::Client,
    header::{ACCEPT, LOCATION},
};
use std::{
    error::Error,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(180);
const TIMED_OUT: &str = "网络或 TLS 请求超时 / Connection or TLS timeout";
const OVERSIZE: &str = "更新文件过大 / Size limit exceeded";
const INVALID_REDIRECT: &str = "拒绝不受信任的更新跳转 / Invalid HTTPS update redirect";
const WRITE_FAILED: &str = "无法写入更新文件 / Cannot write update file";

fn client(settings: &Settings, password: Option<&str>) -> Result<Client, String> {
    let builder = Client::builder()
        .user_agent("Herdr-CN-Updater")
        .tls_backend_native()
        .connect_timeout(Duration::from_secs(12))
        .timeout(TIMEOUT)
        .https_only(true)
        .referer(false)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .pool_max_idle_per_host(0);
    let builder = match settings.mode {
        Mode::System => builder,
        Mode::Direct => builder.no_proxy(),
        Mode::Http => {
            settings.validate()?;
            let mut proxy = Proxy::all(&settings.address).map_err(|_| super::INVALID)?;
            if !settings.username.is_empty() || password.is_some() {
                proxy = proxy.basic_auth(&settings.username, password.unwrap_or_default());
            }
            builder.no_proxy().proxy(proxy)
        }
    };
    builder
        .build()
        .map_err(|_| "无法初始化更新连接 / Cannot initialize TLS client".into())
}

fn configured_client(dir: &Path) -> Result<Client, String> {
    let settings = super::read(dir)?;
    let password = if settings.mode == Mode::Http {
        settings.password()?
    } else {
        None
    };
    client(&settings, password.as_deref())
}

// The API layer checks the precise release tag and filenames. Also confine
// transport to the canonical repository before URL parsing normalizes paths.
fn origin(resource: Resource, url: &str) -> Result<Url, &'static str> {
    const INVALID: &str = "更新地址无效 / Invalid release URL";
    if resource == Resource::Discovery {
        if url != LATEST {
            return Err(INVALID);
        }
    } else {
        let (version, name) = url
            .strip_prefix(REPO)
            .and_then(|p| p.strip_prefix("/v"))
            .and_then(|p| p.split_once('/'))
            .ok_or(INVALID)?;
        if !crate::valid_version(version)
            || !name
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return Err(INVALID);
        }
    }
    Url::parse(url).map_err(|_| INVALID)
}

fn redirect(
    resource: Resource,
    current: &Url,
    hop: usize,
    location: &str,
) -> Result<Url, &'static str> {
    if hop >= 6 {
        return Err("更新重定向次数过多 / Too many update redirects");
    }
    if resource == Resource::Discovery
        || location.trim().is_empty()
        || location.contains('\\')
        || location.chars().any(char::is_control)
    {
        return Err(INVALID_REDIRECT);
    }
    let next = current.join(location).map_err(|_| INVALID_REDIRECT)?;
    if next.scheme() != "https"
        || next.port_or_known_default() != Some(443)
        || !matches!(
            next.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
        || !next.username().is_empty()
        || next.password().is_some()
        || next.fragment().is_some()
    {
        return Err(INVALID_REDIRECT);
    }
    Ok(next)
}

// reqwest errors can contain the full URL, including a signed query. Never
// return raw error text, headers, proxy settings or a rejected Location.
fn connection_error(error: reqwest::Error) -> &'static str {
    if error.is_timeout() {
        return TIMED_OUT;
    }
    let mut cause = error.source();
    while let Some(e) = cause {
        // hyper-util reports CONNECT 407 as a tunnel error, not a response.
        if e.to_string() == "tunnel error: proxy authorization required" {
            return "代理认证失败 / Proxy authentication failed (407)";
        }
        cause = e.source();
    }
    "请检查网络、代理或 TLS 证书 / Connection or TLS error"
}

fn http_error(resource: Resource, status: StatusCode) -> String {
    let reason = match (resource, status) {
        (Resource::Discovery, StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS) => {
            "GitHub API 访问受限或请求过多，请稍后重试 / GitHub API access denied or rate limited"
        }
        _ => "更新请求失败 / Update request failed",
    };
    format!("{reason} (HTTP {})", status.as_u16())
}

fn stage(resource: Resource, hop: usize, target: &Url) -> String {
    let label = match resource {
        Resource::Discovery => "版本发现 / Release discovery",
        Resource::Manifest => "更新清单 / Manifest",
        Resource::Checksums => "校验表 / Checksums",
        Resource::Signature => "校验表签名 / Checksum signature",
        Resource::Archive => "更新归档 / Update archive",
    };
    let phase = if hop == 0 {
        "初始连接 / Initial request".to_owned()
    } else {
        format!("重定向后 / Redirect {hop}")
    };
    // Only called for the previously checked origin or a checked CDN hop.
    format!(
        "{label} · {phase} · {}",
        target.host_str().unwrap_or_default()
    )
}

fn save_body(
    mut body: impl Read,
    out: &Path,
    limit: u64,
    deadline: Instant,
) -> Result<(), &'static str> {
    let mut writer = File::create(out).map_err(|_| WRITE_FAILED)?;
    let mut remaining = limit;
    let mut buffer = [0; 32 * 1024];
    loop {
        let count = body
            .read(&mut buffer)
            .map_err(|_| "更新下载中断 / Interrupted TLS download")?;
        if Instant::now() >= deadline {
            return Err(TIMED_OUT);
        }
        if count == 0 {
            return Ok(());
        }
        remaining = remaining.checked_sub(count as u64).ok_or(OVERSIZE)?;
        writer
            .write_all(&buffer[..count])
            .map_err(|_| WRITE_FAILED)?;
    }
}

fn transfer(dir: &Path, url: &str, out: &Path, max: u64, resource: Resource) -> Result<(), String> {
    let mut target = origin(resource, url)?;
    let client =
        configured_client(dir).map_err(|why| format!("{} · {why}", stage(resource, 0, &target)))?;
    let deadline = Instant::now() + TIMEOUT;
    let mut hop = 0;
    loop {
        let stage = stage(resource, hop, &target);
        let problem = |why: &str| format!("{stage} · {why}");
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| problem(TIMED_OUT))?;
        let mut request = client.get(target.clone()).timeout(remaining);
        if hop == 0 {
            request = request.header(ACCEPT, "application/vnd.github+json");
        }
        let response = request.send().map_err(|e| problem(connection_error(e)))?;
        let status = response.status();
        match status.as_u16() {
            301 | 302 | 303 | 307 | 308 => {
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| problem(INVALID_REDIRECT))?;
                target = redirect(resource, &target, hop, location).map_err(problem)?;
                hop += 1;
            }
            200 => {
                if response.content_length().is_some_and(|len| len > max) {
                    return Err(problem(OVERSIZE));
                }
                return save_body(response, out, max, deadline).map_err(problem);
            }
            _ => return Err(problem(&http_error(resource, status))),
        }
    }
}

pub(crate) fn release_download(
    dir: &Path,
    url: &str,
    out: &Path,
    max: u64,
    resource: Resource,
) -> Result<(), String> {
    let result = transfer(dir, url, out, max, resource);
    if result.is_err() {
        let _ = fs::remove_file(out);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::tests::serve;
    use super::*;

    #[test]
    fn basic_credentials_are_sent_only_to_the_configured_proxy() {
        let (address, server) = serve(
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            0,
        );
        let settings = Settings {
            mode: Mode::Http,
            address,
            username: "test".into(),
            ..Default::default()
        };
        // Supply a fake password directly to avoid touching the real keychain.
        let client = client(&settings, Some("pass")).unwrap();
        let error = client.get(LATEST).send().unwrap_err();
        let request = server.join().unwrap();
        assert!(
            request
                .lines()
                .any(|line| line.split_once(": ").is_some_and(|(key, value)| key
                    .eq_ignore_ascii_case("proxy-authorization")
                    && value == "Basic dGVzdDpwYXNz"))
        );
        let request = request.to_ascii_lowercase();
        assert!(request.starts_with("connect api.github.com:443 "));
        assert!(!request.contains("\r\nauthorization:"));
        assert!(!request.contains("referer:") && !request.contains("/repositories/"));
        let reason = connection_error(error);
        assert!(reason.contains("407"), "{reason}");
        assert!(!reason.contains("pass") && !reason.contains("127.0.0.1"));
    }

    #[test]
    fn rate_limit_guidance_is_specific_to_the_discovery_endpoint() {
        for status in [StatusCode::FORBIDDEN, StatusCode::TOO_MANY_REQUESTS] {
            let error = http_error(Resource::Discovery, status);
            assert!(error.contains("rate limited") && error.contains(&status.as_u16().to_string()));
            assert!(!http_error(Resource::Archive, status).contains("rate limited"));
        }
        assert!(!http_error(Resource::Discovery, StatusCode::NOT_FOUND).contains("rate limited"));
    }

    #[test]
    fn failed_tunnel_does_not_leave_files_or_leak_the_endpoint() {
        let dir = crate::scratch(&std::env::temp_dir()).unwrap();
        let out = dir.0.join("archive");
        fs::write(&out, b"partial").unwrap();
        let (proxy, server) = serve("HTTP/1.1 200 Connection Established\r\n\r\ninvalid TLS", 0);
        super::super::save(&dir.0, serde_json::json!({"mode":"http","address":proxy})).unwrap();
        let path = format!("{REPO}/v1.2.3/herdr-cn-1.2.3-macos-arm64.tar.gz");
        let err = release_download(&dir.0, &path, &out, 4096, Resource::Archive).unwrap_err();
        assert!(
            server
                .join()
                .unwrap()
                .starts_with("CONNECT github.com:443 ")
        );
        for expected in ["Initial request", "Update archive", "github.com", "TLS"] {
            assert!(err.contains(expected), "{err}");
        }
        for private in [
            "127.0.0.1",
            "https://",
            "releases/download",
            "herdr-cn-1.2.3",
        ] {
            assert!(!err.contains(private), "{err}");
        }
        assert!(!out.exists());
    }

    #[test]
    fn only_the_pinned_origin_can_initiate_a_release_download() {
        assert!(origin(Resource::Discovery, LATEST).is_ok());
        assert!(origin(Resource::Manifest, LATEST).is_err());
        let manifest = format!("{REPO}/v1.2.3/latest.json");
        assert!(origin(Resource::Discovery, &manifest).is_err());
        assert!(origin(Resource::Manifest, &manifest).is_ok());
        for suffix in [
            "/v1.2.3/../file",
            "/v1.2.3/file?token",
            "/v1.2.3/%2f",
            "/v1.2.3/file#fragment",
            "/v1.2.3/",
            "/v1.2.3//file",
            "/latest/download/file",
        ] {
            assert!(origin(Resource::Checksums, &format!("{REPO}{suffix}")).is_err());
        }
        assert!(
            origin(
                Resource::Manifest,
                &manifest.replace("github.com", "github.com.other")
            )
            .is_err()
        );
        assert!(
            origin(
                Resource::Archive,
                &manifest.replace("github.com", "private@github.com")
            )
            .is_err()
        );
    }

    #[test]
    fn redirect_boundaries_and_stage_diagnostics_protect_signed_queries() {
        let url = Url::parse(&format!("{REPO}/v1.2.3/SHA256SUMS.sig")).unwrap();
        let signed = "https://release-assets.githubusercontent.com/a?token=secret%2F2";
        let next = redirect(Resource::Signature, &url, 0, signed).unwrap();
        assert_eq!(next.as_str(), signed);
        let label = stage(Resource::Signature, 1, &next);
        assert!(label.contains("Redirect 1") && label.contains("Checksum signature"));
        assert!(
            label.contains("release-assets.githubusercontent.com") && !label.contains("secret")
        );
        assert!(redirect(Resource::Discovery, &Url::parse(LATEST).unwrap(), 0, signed).is_err());
        assert!(
            redirect(
                Resource::Signature,
                &next,
                5,
                "https://objects.githubusercontent.com/a"
            )
            .is_ok()
        );
        assert!(redirect(Resource::Signature, &next, 6, signed).is_err());
        for bad in [
            "",
            "/next",
            "https://github.com/other",
            LATEST,
            "https://objects.githubusercontent.com.evil.invalid/",
            "http://objects.githubusercontent.com/",
            "https://objects.githubusercontent.com:444/",
            "https://user:secret@objects.githubusercontent.com/",
            "https://objects.githubusercontent.com/a#secret",
            "https://objects.githubusercontent.com/\nfoo",
        ] {
            assert_eq!(
                redirect(Resource::Archive, &url, 0, bad),
                Err(INVALID_REDIRECT)
            );
        }
    }

    #[test]
    fn streamed_content_respects_size_and_deadline_even_without_length_headers() {
        let dir = crate::scratch(&std::env::temp_dir()).unwrap();
        let out = dir.0.join("body");
        let deadline = Instant::now() + TIMEOUT;
        save_body(&b"abc"[..], &out, 3, deadline).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"abc");
        assert_eq!(save_body(&b"abcd"[..], &out, 3, deadline), Err(OVERSIZE));
        assert_eq!(
            save_body(&b"abc"[..], &out, 3, Instant::now()),
            Err(TIMED_OUT)
        );
    }
}
