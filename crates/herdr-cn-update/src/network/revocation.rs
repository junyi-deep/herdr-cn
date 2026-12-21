//! Only retry a failed TLS handshake on a known, credential-free route.
//! A separate HEAD cannot authenticate a GET. Only a new independently
//! verified response can provide a redirect or body.
use super::{Mode, Settings};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::Output,
    time::Instant,
};
use url::Url;

pub(super) enum Verified<R> {
    Redirect(String),
    Body(R),
}

pub(super) struct Hop<'a> {
    pub origin: &'a str,
    pub target: &'a Url,
    pub proxy: &'a str,
    pub index: u32,
    pub out: &'a Path,
    pub limit: u64,
    pub deadline: Instant,
}

impl Hop<'_> {
    pub(super) fn finish<R: Read>(
        &self,
        settings: &Settings,
        response: &Output,
        get: impl FnOnce(&Url, &str, Instant) -> Result<Verified<R>, String>,
    ) -> Result<Option<Url>, String> {
        let error = match super::check_output(
            self.origin,
            self.target.as_str(),
            !self.proxy.is_empty(),
            response,
        ) {
            Ok(next) => return Ok(next),
            Err(e) => e,
        };
        let Some(server) = self.route(settings, response) else {
            return Err(error);
        };
        let result = self.receive(|| get(self.target, &server, self.deadline));
        if result.is_err() {
            let _ = fs::remove_file(self.out);
        }
        result.map_err(|e| format!("{error} · WinHTTP GET · {e}"))
    }

    fn route(&self, s: &Settings, response: &Output) -> Option<String> {
        let archive = self
            .origin
            .strip_prefix(crate::REPO)
            .is_some_and(|rest| rest.starts_with("/v") && rest.ends_with(".tar.gz"));
        if !(self.origin == crate::MANIFEST || archive)
            || !matches!(
                self.target.host_str(),
                Some(
                    "github.com"
                        | "release-assets.githubusercontent.com"
                        | "objects.githubusercontent.com"
                )
            )
            || self.target.scheme() != "https"
            || self.target.port_or_known_default() != Some(443)
            || !self.target.username().is_empty()
            || self.target.password().is_some()
            || !matches!(response.status.code(), Some(35 | 60))
        {
            return None;
        }
        let error = String::from_utf8_lossy(&response.stderr).to_ascii_lowercase();
        if !error.contains("schannel")
            || !super::unknown_revocation(&error)
            || super::chain_error(&error).is_some()
        {
            return None;
        }
        let stats = &response.stdout;
        let stats = stats
            .strip_suffix(b"\r\n")
            .or_else(|| stats.strip_suffix(b"\n"))
            .unwrap_or(stats);
        if self.proxy.is_empty() {
            return (stats == format!("{} 000 000", self.index).as_bytes()).then(String::new);
        }
        if stats != format!("{} 000 200", self.index).as_bytes()
            || (s.mode == Mode::Http && (s.account.is_some() || !s.username.is_empty()))
        {
            return None;
        }
        endpoint(self.proxy)
    }

    fn receive<R: Read>(
        &self,
        get: impl FnOnce() -> Result<Verified<R>, String>,
    ) -> Result<Option<Url>, String> {
        let check_time = || {
            if Instant::now() >= self.deadline {
                Err("请求超时 / Request timed out")
            } else {
                Ok(())
            }
        };
        check_time()?;
        let verified = get()?;
        check_time()?;
        match verified {
            Verified::Redirect(location) => {
                let next = self.target.join(&location).ok();
                super::redirect(next, &location).map(Some)
            }
            Verified::Body(mut body) => {
                let mut file = File::create(self.out).map_err(super::io)?;
                let mut remaining = self.limit;
                let mut buf = [0; 32 * 1024];
                loop {
                    let n = body.read(&mut buf).map_err(|e| {
                        format!(
                            "读取中断 / Read failed (Win32 {})",
                            e.raw_os_error().unwrap_or_default()
                        )
                    })?;
                    check_time()?;
                    if n == 0 {
                        return Ok(None);
                    }
                    remaining = remaining
                        .checked_sub(n as u64)
                        .ok_or_else(|| super::diagnose(63, "", false))?;
                    file.write_all(&buf[..n]).map_err(super::io)?;
                }
            }
        }
    }
}

// Preserve curl's default port, including when the URL parser elides :80.
fn endpoint(proxy: &str) -> Option<String> {
    let url = Url::parse(proxy).ok()?;
    let host = url.host()?;
    if url.scheme() != "http"
        || matches!(host, url::Host::Domain(d) if
        !d.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)))
    {
        return None;
    }
    let authority = proxy.split_once("://")?.1.trim_end_matches('/');
    if authority.eq_ignore_ascii_case(&host.to_string()) {
        return Some(format!("{host}:1080"));
    }
    let endpoint = format!("{host}:{}", url.port_or_known_default()?);
    authority
        .eq_ignore_ascii_case(&endpoint)
        .then_some(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process::ExitStatus, time::Duration};

    fn reply(code: i32, stats: &str, reason: &str) -> Output {
        #[cfg(unix)]
        let status = <ExitStatus as std::os::unix::process::ExitStatusExt>::from_raw(code << 8);
        #[cfg(windows)]
        let status =
            <ExitStatus as std::os::windows::process::ExitStatusExt>::from_raw(code as u32);
        Output {
            status,
            stdout: stats.as_bytes().to_vec(),
            stderr: format!("schannel: {reason}").into_bytes(),
        }
    }

    fn hop<'a>(url: &'a Url, out: &'a Path) -> Hop<'a> {
        Hop {
            origin: crate::MANIFEST,
            target: url,
            out,
            proxy: "http://127.0.0.1:7890",
            index: 0,
            limit: 1024,
            deadline: Instant::now() + Duration::from_secs(2),
        }
    }

    fn settings() -> Settings {
        Settings {
            mode: Mode::Http,
            ..Default::default()
        }
    }

    // Exercise the real Windows HTTPS stack even on a machine where curl
    // works. Only the initial curl error is simulated, never the trust result.
    #[cfg(windows)]
    #[test]
    #[ignore = "downloads the signed public manifest and full Windows archive"]
    fn strict_public_update_get() {
        fn fetch(origin: &str, out: &Path, limit: u64) {
            let deadline = Instant::now() + Duration::from_secs(180);
            // Only the ignored test can select the isolated loopback fixture.
            let port = std::env::var("HERDR_CN_TEST_CONNECT_PORT")
                .ok()
                .map(|value| value.parse::<u16>().unwrap());
            let proxy = port
                .map(|p| format!("http://127.0.0.1:{p}"))
                .unwrap_or_default();
            let policy = if port.is_some() {
                settings()
            } else {
                Settings::default()
            };
            let tunnel = if port.is_some() { "200" } else { "000" };
            let mut target = Url::parse(origin).unwrap();
            for index in 0..=8 {
                let request = Hop {
                    origin,
                    target: &target,
                    index,
                    proxy: &proxy,
                    out,
                    limit,
                    deadline,
                };
                let failure = reply(35, &format!("{index} 000 {tunnel}\r\n"), "0x80092012");
                match request
                    .finish(&policy, &failure, super::super::winhttp::get)
                    .unwrap()
                {
                    Some(next) => target = next,
                    None => return,
                }
            }
            panic!("too many redirects");
        }
        let dir = crate::scratch(&std::env::temp_dir()).unwrap();
        let path = dir.0.join("latest.json");
        fetch(crate::MANIFEST, &path, 2 * 1024 * 1024);
        let release = crate::manifest(&fs::read(&path).unwrap()).unwrap();
        let archive = dir.0.join("archive.tar.gz");
        fetch(&release.url, &archive, 512 * 1024 * 1024);
        assert_eq!(
            crate::hex(&crate::file_hash(&archive).unwrap()),
            release.sha
        );
    }

    #[test]
    fn reported_first_hop_uses_the_verified_get_and_preserves_signed_redirects() {
        let scratch = crate::scratch(&std::env::temp_dir()).unwrap();
        let out = scratch.0.join("manifest");
        let start = Url::parse(crate::MANIFEST).unwrap();
        let h = hop(&start, &out);
        let failure = reply(
            35,
            "0 000 200\r\n",
            "CRYPT_E_NO_REVOCATION_CHECK (0x80092012)",
        );
        let next = h
            .finish(&settings(), &failure, |url, proxy, _| {
                assert_eq!(url, &start);
                assert_eq!(proxy, "127.0.0.1:7890");
                Ok(Verified::<&[u8]>::Redirect("/next?part=1%2F2".into()))
            })
            .unwrap()
            .unwrap();
        assert_eq!(next.as_str(), "https://github.com/next?part=1%2F2");
        assert!(!out.exists());
        let cdn =
            Url::parse("https://release-assets.githubusercontent.com/file?token=redacted").unwrap();
        for origin in [
            crate::MANIFEST,
            "https://github.com/junyi-deep/herdr-cn/releases/download/v1.2.3/herdr-cn-1.2.3-windows-amd64.tar.gz",
        ] {
            let h = Hop {
                target: &cdn,
                index: 1,
                origin,
                ..h
            };
            let result = h.finish(
                &settings(),
                &reply(35, "1 000 200\n", "0x80092012"),
                |url, _, _| {
                    assert_eq!(url, &cdn);
                    Ok(Verified::Body(&b"not a signed release"[..]))
                },
            );
            assert_eq!(result, Ok(None));
            assert_eq!(fs::read(&out).unwrap(), b"not a signed release");
            assert!(crate::manifest(&fs::read(&out).unwrap()).is_err());
        }
    }

    #[test]
    fn strict_failure_or_invalid_redirect_is_terminal_and_redacted() {
        let scratch = crate::scratch(&std::env::temp_dir()).unwrap();
        let out = scratch.0.join("partial");
        let url = Url::parse(crate::MANIFEST).unwrap();
        let h = hop(&url, &out);
        let failed = reply(
            35,
            "0 000 200\n",
            "0x80092012 https://private.invalid/?secret",
        );
        let e = h
            .finish(
                &settings(),
                &failed,
                |_, _, _| -> Result<Verified<&[u8]>, _> { Err("chain[0][1] 0x80092012".into()) },
            )
            .unwrap_err();
        for want in [
            "Manifest",
            "Initial request",
            "github.com",
            "CONNECT 200",
            "curl 35",
            "HTTP 000",
            "WinHTTP GET",
            "chain[0][1]",
        ] {
            assert!(e.contains(want), "{e}");
        }
        for forbidden in ["secret", "private.invalid", "127.0.0.1", "Recheck failed"] {
            assert!(!e.contains(forbidden), "{e}");
        }
        for bad in [
            "http://github.com",
            "https://login@github.com/",
            "",
            "/next\r\nX: foo",
        ] {
            assert!(
                h.finish(&settings(), &failed, |_, _, _| Ok(
                    Verified::<&[u8]>::Redirect(bad.into())
                ))
                .is_err()
            );
        }
        assert!(!out.exists());
    }

    #[test]
    fn recovery_respects_size_deadline_and_cleans_partial_data() {
        let scratch = crate::scratch(&std::env::temp_dir()).unwrap();
        let out = scratch.0.join("partial");
        let url = Url::parse(crate::MANIFEST).unwrap();
        let h = Hop {
            limit: 32768,
            proxy: "",
            ..hop(&url, &out)
        };
        let failed = reply(60, "0 000 000\n", "0x80092013");
        let data = vec![1; 32769];
        assert!(
            h.finish(&Settings::default(), &failed, |_, proxy, _| {
                assert!(proxy.is_empty());
                Ok(Verified::Body(&data[..]))
            })
            .is_err()
        );
        assert!(!out.exists());
        struct Reset;
        impl Read for Reset {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::ConnectionReset.into())
            }
        }
        let err = h
            .finish(&Settings::default(), &failed, |_, _, _| {
                Ok(Verified::Body((&b"partial"[..]).chain(Reset)))
            })
            .unwrap_err();
        assert!(err.contains("Read failed"));
        assert!(!out.exists());
        let expired = Hop {
            deadline: Instant::now(),
            ..h
        };
        assert!(
            expired
                .finish::<&[u8]>(&Settings::default(), &failed, |_, _, _| panic!("expired"))
                .is_err()
        );
        assert!(!out.exists());
    }

    #[test]
    fn same_route_port_and_ambiguity() {
        for (proxy, expected) in [
            ("http://proxy.invalid", Some("proxy.invalid:1080")),
            ("http://proxy.invalid:80/", Some("proxy.invalid:80")),
            ("http://[::1]:3128", Some("[::1]:3128")),
            ("http://user@proxy.invalid", None),
            ("http://proxy.invalid;other", None),
            ("https://proxy.invalid:80", None),
        ] {
            assert_eq!(endpoint(proxy).as_deref(), expected);
        }
    }

    #[test]
    fn no_get_for_other_errors_routes_or_unauthorized_resources() {
        let url = Url::parse(crate::MANIFEST).unwrap();
        let h = hop(&url, Path::new("unused"));
        for (stats, reason) in [
            ("0 000 200", "0x80092010 0x80092012"),
            ("0 000 200", "0x800b0109"),
            ("0 000 200", "0x80092012 0x800b0109"),
            ("0 000 200", "0x80092012 0x800b010f"),
            ("0 000 200", "0x800b010f"),
            ("0 000 000", "0x80092012"),
            ("0 000 407", "0x80092012"),
            ("1 000 200", "0x80092012"),
            ("0 200 200", "0x80092012"),
            ("0 000 200\nhttps://github.com", "0x80092012"),
        ] {
            assert!(
                h.finish::<&[u8]>(&settings(), &reply(35, stats, reason), |_, _, _| panic!(
                    "wrong route"
                ))
                .is_err()
            );
        }
        let err = reply(35, "0 000 200", "0x80092012");
        let private = Settings {
            account: Some("ref".into()),
            ..settings()
        };
        assert!(h.route(&private, &err).is_none());
        let unknown = Url::parse("https://private.invalid/").unwrap();
        for other in [
            Hop {
                origin: "https://github.com/image.png",
                ..h
            },
            Hop { proxy: "", ..h },
            Hop {
                target: &unknown,
                ..h
            },
        ] {
            assert!(other.route(&settings(), &err).is_none());
        }
        assert_eq!(
            h.finish::<&[u8]>(&settings(), &reply(0, "0 200 200", ""), |_, _, _| panic!(
                "already successful"
            )),
            Ok(None)
        );
    }
}
