use crate::{credential, hash};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use url::Url;

mod system;

const KEYCHAIN: &str = "无法使用系统凭据库，请重新保存代理密码 / Cannot access system credential store; save the proxy password again";
const INVALID: &str = "代理地址应为 http://主机:端口，认证信息请另填 / Enter an HTTP proxy host and port without credentials";

#[derive(Deserialize, Serialize, PartialEq, Clone, Default)]
#[serde(rename_all = "lowercase")]
enum Mode {
    #[default]
    Direct,
    Http,
    System,
}

#[derive(Deserialize, Serialize, Default)]
pub struct Settings {
    mode: Mode,
    #[serde(default)]
    address: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    account: Option<String>,
}

fn io(err: impl std::fmt::Display) -> String {
    format!("读写升级设置失败 / Update settings I/O error ({err})")
}
fn settings_file(dir: &Path) -> std::path::PathBuf {
    dir.join("update-network.json")
}
pub fn read(dir: &Path) -> Result<Settings, String> {
    match fs::read(settings_file(dir)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings {
            address: "http://127.0.0.1:7890".into(),
            ..Default::default()
        }),
        Err(e) => Err(io(e)),
        Ok(data) => serde_json::from_slice(&data).map_err(io),
    }
}

fn ensure_secret(s: &str) -> Result<(), String> {
    if s.len() > 2048 || s.chars().any(char::is_control) {
        return Err("无效的代理凭据 / Invalid proxy credential".into());
    }
    Ok(())
}

impl Settings {
    pub fn public(&self) -> Value {
        serde_json::json!({"mode":self.mode,"address":self.address,"username":self.username,"authenticated":self.account.is_some(),"system_supported":cfg!(windows)})
    }
    fn validate(&self) -> Result<(), String> {
        if self.mode == Mode::Http || !self.address.is_empty() {
            let u = Url::parse(&self.address).map_err(|_| INVALID)?;
            if u.scheme() != "http"
                || u.host().is_none()
                || !u.username().is_empty()
                || u.password().is_some()
                || u.path() != "/"
                || u.query().is_some()
                || u.fragment().is_some()
                || self.address.contains(['@', '\\'])
                || self
                    .address
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace())
                || u.port() == Some(0)
            {
                return Err(INVALID.into());
            }
        }
        if self.username.contains(':') {
            return Err("用户名不能包含冒号 / Invalid proxy username".into());
        }
        ensure_secret(&self.username)?;
        Ok(())
    }
    fn key(&self, account: &str) -> String {
        hash(format!("{}\0{}\0{account}", self.address, self.username).as_bytes())
    }
    fn password(&self) -> Result<Option<String>, String> {
        self.account
            .as_deref()
            .map(|id| {
                credential::read(&self.key(id))
                    .and_then(|v| String::from_utf8(v).ok())
                    .ok_or_else(|| KEYCHAIN.to_string())
            })
            .transpose()
    }
}

pub fn save(dir: &Path, mut request: Value) -> Result<Settings, String> {
    let old = read(dir)?;
    let clear = request["clear_password"].as_bool() == Some(true);
    let password = request["password"].take();
    let mut next: Settings = serde_json::from_value(request).map_err(|_| INVALID)?;
    next.account = None; // never trust a credential id supplied by a mod
    if next.mode != Mode::Http {
        // Switching policy must not overwrite the last manual profile.
        next.address.clone_from(&old.address);
        next.username.clone_from(&old.username);
    }
    next.validate()?;
    fs::create_dir_all(dir).map_err(io)?;
    let mut created = None;
    if let Some(s) = password
        .as_str()
        .filter(|s| next.mode == Mode::Http && !s.is_empty() && !clear)
    {
        ensure_secret(s)?;
        if next.username.is_empty() {
            return Err("需要代理用户名 / Enter proxy username".into());
        }
        let mut nonce = [0u8; 32];
        SystemRandom::new().fill(&mut nonce).map_err(|_| KEYCHAIN)?;
        let id = hash(&nonce);
        let key = next.key(&id);
        if !credential::store(&key, s.as_bytes()) {
            return Err(KEYCHAIN.into());
        }
        next.account = Some(id);
        created = Some(key);
    } else if !clear && next.address == old.address && next.username == old.username {
        next.account = old.account.clone();
    }
    let path = settings_file(dir);
    let temp = path.with_extension("json.new");
    if let Err(err) = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&temp)?;
        f.write_all(&serde_json::to_vec_pretty(&next)?)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&temp, &path)
    })() {
        if let Some(key) = created {
            credential::forget(&key);
        }
        return Err(io(err));
    }
    if let Some(id) = &old.account
        && next.account != old.account
        && !credential::forget(&old.key(id))
    {
        return Err("配置已更新，旧凭据需在系统凭据库清除 / Saved. Remove the old entry in the system credential store".into());
    }
    Ok(next)
}

// curl --config - reads stdin, so credentials are never placed in argv, logs,
// shell variables or a temporary file. Always quote both quotes and backslashes.
fn auth(username: &str, password: &str) -> Result<String, String> {
    ensure_secret(username)?;
    ensure_secret(password)?;
    let escaped = format!("{username}:{password}")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    Ok(format!("proxy-user = \"{escaped}\"\n"))
}

fn diagnose(code: i32, err: &str, proxy: bool) -> &'static str {
    let e = err.to_ascii_lowercase();
    if e.contains("407") {
        return "代理认证失败 (407) / Proxy authentication failed";
    }
    if [
        "0x80092012",
        "crypt_e_no_revocation_check",
        "revocation",
        "0x80092013",
    ]
    .iter()
    .any(|v| e.contains(v))
    {
        return "证书吊销检查失败 (CRYPT_E_NO_REVOCATION_CHECK / 0x80092012)，请检查企业 CA、CRL 和 OCSP 连通性 / Check certificate revocation services";
    }
    if ["issuer", "chain", "0x800b010a"]
        .iter()
        .any(|v| e.contains(v))
    {
        return "证书链不完整，请检查中间证书 / Incomplete certificate chain";
    }
    match code {
        5 => "无法解析代理主机 / Proxy DNS failed",
        6 => "DNS 解析失败 / DNS lookup failed",
        7 | 56 if proxy => "代理连接失败，请检查地址和端口 / Cannot reach proxy",
        28 => "连接或下载超时 / Connection or download timed out",
        35 | 51 | 58 | 60 | 77 | 83 | 90 | 91 => {
            "HTTPS 证书不受信任、主机名不匹配或握手失败 / TLS trust, hostname or handshake failure"
        }
        7 => "无法连接 GitHub / Cannot connect to GitHub",
        18 => "下载中断 / Partial download",
        23 => "写入失败，请检查权限和磁盘空间 / Write failed, check free space and permissions",
        63 => "文件过大 / Size limit exceeded",
        _ => "下载失败，请检查网络与发布状态 / Download failed, check network and release",
    }
}

fn curl() -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new(
            Path::new(&std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
                .join("System32/curl.exe"),
        );
        c.creation_flags(0x08000000);
        c
    }
    #[cfg(not(windows))]
    Command::new("/usr/bin/curl")
}

/// Explicit proxy policy applies to the initial URL and every HTTPS redirect.
/// -q must be first to suppress ~/.curlrc. Never disable Schannel revocation.
fn transfer(
    s: &Settings,
    url: &str,
    out: &Path,
    max_size: u64,
    seconds: u32,
) -> Result<(), String> {
    s.validate()?;
    let system = if s.mode == Mode::System {
        system::current()?
    } else {
        None
    };
    transfer_with_policy(s, url, out, max_size, seconds, system)
}

fn transfer_with_policy(
    s: &Settings,
    url: &str,
    out: &Path,
    max_size: u64,
    seconds: u32,
    system: Option<system::Proxy>,
) -> Result<(), String> {
    let proxy = s.mode == Mode::Http || system.is_some();
    let mut c = curl();
    c.args([
        "-q",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "8",
        "--globoff",
        "--proto",
        if cfg!(test) { "=https,http" } else { "=https" },
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "12",
        "--max-time",
        &seconds.to_string(),
        "--max-filesize",
        &max_size.to_string(),
        "--write-out",
        "%{num_redirects} %{http_code} %{http_connect}",
        "--output",
    ])
    .arg(out);
    for key in [
        "ALL_PROXY",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "CURL_CA_BUNDLE",
        "CURL_SSL_BACKEND",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "SSLKEYLOGFILE",
    ] {
        c.env_remove(key).env_remove(key.to_ascii_lowercase());
    }
    let config = if let Some(proxy) = system {
        c.args(["--proxy", &proxy.address, "--noproxy", &proxy.bypass]);
        String::new()
    } else if s.mode == Mode::Http {
        c.args(["--proxy", &s.address, "--noproxy", ""]);
        if let Some(password) = s.password()? {
            auth(&s.username, &password)?
        } else {
            String::new()
        }
    } else {
        c.args(["--proxy", "", "--noproxy", "*"]);
        String::new()
    };
    let mut p = c
        .args(["--config", "-", "--url", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("系统 curl 无法运行 / Cannot start system curl ({e})"))?;
    let sent = p.stdin.take().unwrap().write_all(config.as_bytes());
    let response = p.wait_with_output().map_err(io)?;
    let stats = String::from_utf8_lossy(&response.stdout);
    let mut fields = stats.split_whitespace();
    let hops = fields
        .next()
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(0);
    let status = fields.next().unwrap_or("000");
    if !response.status.success() || status != "200" || sent.is_err() {
        let code = response.status.code().unwrap_or(-1);
        let err = String::from_utf8_lossy(&response.stderr);
        let reason = diagnose(code, &format!("{stats} {err}"), proxy);
        let phase = if hops > 0 || code == 47 {
            "GitHub 重定向后下载失败 / Redirected asset failed · "
        } else {
            ""
        };
        // Never propagate curl stderr: it may contain a signed redirect URL.
        return Err(format!("{phase}{reason} (curl {code}, HTTP {status})"));
    }
    if out.metadata().map_err(io)?.len() > max_size {
        return Err(diagnose(63, "", proxy).into());
    }
    Ok(())
}

pub fn download(dir: &Path, url: &str, out: &Path, max: u64) -> Result<(), String> {
    let result = transfer(
        &read(dir)?,
        url,
        out,
        max,
        if max > 16777216 { 600 } else { 30 },
    );
    if result.is_err() {
        let _ = fs::remove_file(out);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{io::Read, net::TcpListener, thread, time::Duration};

    fn serve(reply: &'static str, delay: u64) -> (String, thread::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let join = thread::spawn(move || {
            let (mut stream, _) = l.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut data = vec![];
            while !data.ends_with(b"\r\n\r\n") && data.len() < 65536 {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                data.push(byte[0]);
            }
            thread::sleep(Duration::from_millis(delay));
            let _ = stream.write_all(reply.as_bytes());
            String::from_utf8(data).unwrap()
        });
        (addr, join)
    }

    #[test]
    fn direct_then_proxy_restart_and_407() {
        let tmp = crate::scratch(&std::env::temp_dir()).unwrap();
        let out = tmp.0.join("out");
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
        let (addr, server) = serve(ok, 0);
        download(&tmp.0, &format!("{addr}/latest.json"), &out, 1024).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"hello");
        assert!(server.join().unwrap().starts_with("GET /latest.json "));
        let (addr, proxy) = serve(ok, 0);
        save(&tmp.0, json!({"mode":"http","address":addr})).unwrap();
        download(&tmp.0, "http://does-not-exist.invalid/asset", &out, 1024).unwrap();
        assert!(
            proxy
                .join()
                .unwrap()
                .starts_with("GET http://does-not-exist.invalid/asset ")
        );
        let (addr, proxy) = serve(
            "HTTP/1.1 407 Proxy Authentication Required\r\nConnection: close\r\n\r\n",
            0,
        );
        save(&tmp.0, json!({"mode":"http","address":addr})).unwrap();
        let result = download(&tmp.0, "https://example.invalid/asset", &out, 1024).unwrap_err();
        assert!(result.contains("认证"), "{result}");
        assert!(
            proxy
                .join()
                .unwrap()
                .starts_with("CONNECT example.invalid:443 ")
        );
        assert!(!out.exists());
        let result = download(&tmp.0, "https://example.invalid/asset", &out, 1024).unwrap_err();
        assert!(result.contains("代理连接失败"), "{result}");
    }
    #[test]
    fn interrupted_oversize_timeout_and_redirect() {
        let tmp = crate::scratch(&std::env::temp_dir()).unwrap();
        let out = tmp.0.join("out");
        for (reply, delay, reason) in [
            ("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhe", 0, "中断"),
            (
                "HTTP/1.1 200 OK\r\nContent-Length: 1025\r\n\r\nhe",
                0,
                "过大",
            ),
            (
                "HTTP/1.1 302 Found\r\nLocation: https://127.0.0.1:1/archive\r\nContent-Length: 0\r\n\r\n",
                0,
                "重定向",
            ),
            ("", 1500, "超时"),
        ] {
            let (addr, server) = serve(reply, delay);
            let why = transfer(&Settings::default(), &addr, &out, 1024, 1).unwrap_err();
            server.join().unwrap();
            assert!(why.contains(reason), "{why}");
        }
    }
    #[test]
    fn config_never_takes_credentials_in_url_or_curl_instructions() {
        let tmp = crate::scratch(&std::env::temp_dir()).unwrap();
        for bad in [
            "http://user:p@localhost",
            "https://proxy",
            "http://localhost/path",
            "file:///secret",
            "http://proxy:0",
            "http://unsafe\n",
        ] {
            assert!(save(&tmp.0, json!({"address":bad,"mode":"http"})).is_err());
        }
        assert!(auth("user", "passwd\ninsecure").is_err());
        assert_eq!(
            auth("u", r#"\a"b"#).unwrap(),
            "proxy-user = \"u:\\\\a\\\"b\"\n"
        );
        let config = save(
            &tmp.0,
            json!({"mode":"direct","address":"","account":"forged"}),
        )
        .unwrap();
        assert_eq!(config.public()["authenticated"], false);
        assert!(config.public().get("password").is_none());
    }
    #[test]
    fn system_manual_direct_and_legacy_tls_settings() {
        let tmp = crate::scratch(&std::env::temp_dir()).unwrap();
        let dir = &tmp.0;
        let out = dir.join("out");
        let old = json!({"mode":"http","address":"http://localhost:9999","username":"fixture",
            "ca_file":"missing.pem","verify_ca":false,"verify_tls":false});
        fs::write(settings_file(dir), old.to_string()).unwrap();
        read(dir).unwrap().validate().unwrap();
        let s = save(dir, json!({"mode":"system","address":"","username":""})).unwrap();
        assert_eq!(s.address, "http://localhost:9999");
        assert_eq!(s.username, "fixture");
        for key in ["verify_ca", "ca_file", "verify_tls"] {
            assert!(s.public().get(key).is_none());
            assert!(
                !fs::read_to_string(settings_file(dir))
                    .unwrap()
                    .contains(key)
            );
        }
        assert!(system::parse("", "").unwrap().is_none());
        assert!(
            system::parse("http=example.invalid:80", "")
                .unwrap()
                .is_none()
        );
        assert!(system::parse("https=user:secret@host:80", "").is_err());
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        let (address, server) = serve(ok, 0);
        let proxy = system::parse(
            &format!("http=unused;https={address}"),
            "*.internal.test;<local>;127.0.0.1",
        )
        .unwrap();
        assert_eq!(proxy.as_ref().unwrap().bypass, "internal.test,127.0.0.1");
        transfer_with_policy(&s, "http://example.invalid/probe", &out, 128, 3, proxy).unwrap();
        assert!(
            server
                .join()
                .unwrap()
                .starts_with("GET http://example.invalid/probe ")
        );
        for policy in [None, system::parse("127.0.0.1:1", "127.0.0.1").unwrap()] {
            let (url, server) = serve(ok, 0);
            transfer_with_policy(&s, &url, &out, 128, 3, policy).unwrap();
            assert!(server.join().unwrap().starts_with("GET / "));
        }
        save(dir, json!({"mode":"direct"})).unwrap();
        assert_eq!(read(dir).unwrap().address, "http://localhost:9999");
    }

    #[cfg(windows)]
    #[test]
    fn windows_system_policy_can_be_read_without_modifying_it() {
        assert!(system::current().is_ok());
    }

    #[test]
    fn distinguishes_certificate_failures() {
        assert!(
            diagnose(
                35,
                "schannel: CRYPT_E_NO_REVOCATION_CHECK (0x80092012)",
                true
            )
            .contains("吊销")
        );
        assert!(diagnose(60, "unable to get local issuer certificate", false).contains("证书链"));
        assert!(diagnose(60, "untrusted", false).contains("不受信任"));
        assert!(diagnose(6, "", false).contains("DNS"));
    }
}
