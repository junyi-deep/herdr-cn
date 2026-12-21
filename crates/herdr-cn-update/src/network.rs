use crate::{credential, hash};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use url::Url;

#[cfg(windows)]
mod chain;
#[cfg(any(windows, test))]
mod revocation;
mod system;
#[cfg(windows)]
mod winhttp;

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
    format!("读写网络设置失败 / Network settings I/O error ({err})")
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
        Ok(data) => serde_json::from_slice(&data)
            .map_err(|_| "网络配置无效 / Invalid network settings".to_owned()),
    }
}

// A resolved per-operation snapshot. Only addresses and representable bypass
// rules can leave the host. Credentials are fetched separately for system curl.
#[derive(Default)]
struct Policy {
    http: String,
    https: String,
    bypass: String,
}

const LOCAL: &str = "localhost,127.0.0.1,127.0.0.0/8,::1,[::1]";

impl Policy {
    // curl treats NO_PROXY entries as suffixes. A Windows exception for
    // "example.org" must not change the route of "cdn.example.org", or an
    // exception for "*.example.org" the route of "example.org".
    fn proxy_for(&self, url: &Url) -> &str {
        let bypass = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain(name)) => name.trim_end_matches('.') == "localhost",
            None => false,
        };
        let host = url.host_str().unwrap_or_default().trim_end_matches('.');
        if bypass
            || self.bypass.split(',').any(|rule| {
                let rule = rule.trim_end_matches('.');
                if let Some(suffix) = rule.strip_prefix("*.") {
                    host.strip_suffix(suffix)
                        .is_some_and(|prefix| prefix.len() > 1 && prefix.ends_with('.'))
                } else {
                    rule == "*" || host.eq_ignore_ascii_case(rule)
                }
            })
        {
            ""
        } else if url.scheme() == "https" {
            &self.https
        } else {
            &self.http
        }
    }

    fn exclusions(&self) -> String {
        if self.bypass == "*" || (self.http.is_empty() && self.https.is_empty()) {
            "*".into()
        } else if self.bypass.is_empty() {
            LOCAL.into()
        } else {
            // Child processes still receive the portable suffix form.
            format!("{LOCAL},{}", self.bypass.replace("*.", ""))
        }
    }

    fn child_env(&self) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        let exclusions = self.exclusions();
        // Explicit empties replace ambient proxy values even in an older Core.
        // Do not apply an HTTP proxy to unrelated protocols.
        for (name, value) in [
            ("HTTP_PROXY", self.http.as_str()),
            ("HTTPS_PROXY", self.https.as_str()),
            ("ALL_PROXY", ""),
            ("NO_PROXY", exclusions.as_str()),
        ] {
            env.insert(name.to_string(), value.to_owned());
            env.insert(name.to_ascii_lowercase(), value.to_owned());
        }
        env
    }
}

impl Settings {
    fn resolve(&self) -> Result<Policy, String> {
        match self.mode {
            Mode::Direct => Ok(Policy::default()),
            Mode::System => system::current(),
            Mode::Http => {
                self.validate()?;
                Ok(Policy {
                    http: self.address.clone(),
                    https: self.address.clone(),
                    bypass: String::new(),
                })
            }
        }
    }
}

/// Re-read on every local launch, without opening the credential store or
/// mutating the environment of Herdr or any long-lived Core.
pub fn child_proxy_env(home: &Path) -> Result<BTreeMap<String, String>, String> {
    Ok(read(home)?.resolve()?.child_env())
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
                || !self
                    .address
                    .get(..7)
                    .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
                || self.address[7..].trim_end_matches('/').contains('/')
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

fn unknown_revocation(e: &str) -> bool {
    [
        "0x80092012",
        "crypt_e_no_revocation_check",
        "0x80092013",
        "crypt_e_revocation_offline",
        "cert_trust_is_offline_revocation",
    ]
    .iter()
    .any(|m| e.contains(m))
}

fn revoked(e: &str) -> bool {
    [
        "0x80092010",
        "0x800b010c",
        "crypt_e_revoked",
        "cert_e_revoked",
        "cert_trust_is_revoked",
        "certificate revoked",
        "certificate was revoked",
    ]
    .iter()
    .any(|m| e.contains(m))
}

// Mixed diagnostics must never turn a terminal trust error into a retry.
fn chain_error(e: &str) -> Option<&'static str> {
    let any = |markers: &[&str]| markers.iter().any(|m| e.contains(m));
    if revoked(e) {
        return Some(
            "证书已被吊销，请停止连接并联系管理员更换证书 / Certificate revoked. Stop and contact your administrator",
        );
    }
    if any(&[
        "0x800b0109",
        "0x80090325",
        "cert_e_untrustedroot",
        "sec_e_untrusted_root",
        "cert_trust_is_untrusted_root",
        "self signed",
        "self-signed",
    ]) {
        return Some(
            "证书根不受信任，请管理员核验并部署已批准的根 CA / Untrusted root. Ask your administrator to verify and deploy the approved root CA",
        );
    }
    if any(&[
        "0x800b010a",
        "cert_e_chaining",
        "cert_trust_is_partial_chain",
        "partial chain",
    ]) {
        return Some(
            "证书链不完整，请管理员核对中间 CA 和服务端证书链 / Incomplete certificate chain. Check intermediate CAs",
        );
    }
    if any(&["issuer", "unable to verify the first certificate"]) {
        return Some(
            "无法建立可信证书链，请管理员核对服务端中间证书和系统可信根 / Cannot build a trusted chain. Check intermediates and managed roots",
        );
    }
    if any(&[
        "0x800b010f",
        "0x80090322",
        "cert_e_cn_no_match",
        "sec_e_wrong_principal",
        "hostname mismatch",
        "does not match",
        "no alternative certificate",
    ]) {
        return Some("证书与目标主机名不匹配 / TLS hostname mismatch");
    }
    if any(&[
        "0x800b0101",
        "0x80090328",
        "cert_e_expired",
        "cert_trust_is_not_time_valid",
        "certificate has expired",
        "certificate is not yet valid",
        "sec_e_cert_expired",
    ]) {
        return Some(
            "证书已过期或尚未生效，请核对系统时间和证书有效期 / Check system time and certificate validity",
        );
    }
    None
}

fn diagnose(code: i32, err: &str, proxy: bool) -> &'static str {
    let e = err.to_ascii_lowercase();
    let any = |markers: &[&str]| markers.iter().any(|m| e.contains(m));
    if let Some(reason) = chain_error(&e) {
        return reason;
    }
    if any(&[
        "0x80092013",
        "crypt_e_revocation_offline",
        "cert_trust_is_offline_revocation",
    ]) {
        return "吊销服务不可用 (0x80092013)，请管理员检查 Windows 访问 CRL/OCSP 的网络、代理和防火墙 / Revocation service offline. Check Windows CRL/OCSP access";
    }
    if unknown_revocation(&e) {
        return "Windows 无法确认吊销状态 (0x80092012)。请管理员核对证书链各级的吊销信息及 CRL/OCSP 可达性 / Revocation status unknown. Check chain revocation information and CRL/OCSP access";
    }
    if any(&[
        "0x800b010e",
        "cert_e_revocation_failure",
        "revocation",
        "certificate status unknown",
    ]) {
        return "无法确认吊销状态，请管理员检查证书吊销信息和 CRL/OCSP / Cannot verify certificate revocation";
    }
    if any(&[
        "proxy authentication required",
        "connect tunnel failed, response 407",
    ]) {
        return "代理认证失败 (407) / Proxy authentication failed";
    }
    match code {
        5 => "无法解析代理主机 / Proxy DNS failed",
        6 => "DNS 解析失败 / DNS lookup failed",
        7 | 56 if proxy => "代理连接失败，请检查地址和端口 / Cannot reach proxy",
        28 => "连接或下载超时 / Connection or download timed out",
        35 => "TLS 握手失败，尚不能确定证书原因 / TLS handshake failed. Certificate cause unknown",
        51 | 58 | 60 | 77 | 83 | 90 | 91 => {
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

// -q must be the first argument. The system Schannel build already uses
// Windows' managed trust stores. Never substitute a bundle or relax revocation.
fn request(s: &Settings, proxy: &str, target: &Url) -> Result<(Command, String), String> {
    if !matches!(target.scheme(), "http" | "https")
        || !target.username().is_empty()
        || target.password().is_some()
    {
        return Err("不支持的网络地址 / Unsupported network URL".into());
    }
    let mut c = curl();
    c.args([
        "-q",
        "--silent",
        "--show-error",
        "--globoff",
        "--proto-redir",
        "=https",
    ]);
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
    c.args([
        "--proxy",
        proxy,
        "--noproxy",
        if proxy.is_empty() { "*" } else { "" },
    ]);
    let mut config = String::new();
    if s.mode == Mode::Http
        && !proxy.is_empty()
        && let Some(password) = s.password()?
    {
        config = auth(&s.username, &password)?;
    }
    // Redirect destinations and POST endpoints can include sensitive query values.
    config.push_str(&format!("url = {}\n", quoted(target.as_str())?));
    c.args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok((c, config))
}

fn quoted(value: &str) -> Result<String, String> {
    if value.chars().any(char::is_control) {
        return Err("请求参数无效 / Invalid request parameter".into());
    }
    Ok(format!(
        "\"{}\"",
        value.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

fn start(cmd: &mut Command, config: &str) -> Result<Child, String> {
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("系统 curl 无法运行 / Cannot start system curl ({e})"))?;
    if child
        .stdin
        .take()
        .unwrap()
        .write_all(config.as_bytes())
        .is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err("无法写入网络请求 / Cannot send request to curl".into());
    }
    Ok(child)
}

/// Feedback (including reviewed screenshots) and optional host reports.
/// JSON and proxy authentication share curl's private config pipe. Only the
/// response status reaches the caller. POSTs do not follow redirects.
pub fn start_json_post(
    home: &Path,
    url: &str,
    body: &str,
    images: &[PathBuf],
    seconds: u32,
) -> Result<Child, String> {
    let s = read(home)?;
    let target = Url::parse(url).map_err(|_| "无效的网络地址 / Invalid network URL")?;
    let (mut cmd, mut config) = request(&s, s.resolve()?.proxy_for(&target), &target)?;
    if !body.starts_with('{') {
        return Err("无效的 JSON 请求 / Invalid JSON object".into());
    }
    cmd.args([
        "--proto",
        "=http,https",
        "--max-time",
        &seconds.to_string(),
        "--output",
        if cfg!(windows) { "NUL" } else { "/dev/null" },
        "--write-out",
        "%{http_code}",
    ])
    .stderr(Stdio::null());
    if images.is_empty() {
        cmd.args(["--header", "content-type: application/json"]);
        config.push_str(&format!("data-binary = {}\n", quoted(body)?));
    } else {
        let field = format!("feedback={};type=application/json", quoted(body)?);
        config.push_str(&format!("form = {}\n", quoted(&field)?));
        for path in images {
            let kind = if path.extension().is_some_and(|e| e == "png") {
                "image/png"
            } else {
                "image/jpeg"
            };
            let path = path.to_str().ok_or("无效的图片路径 / Invalid image path")?;
            let field = format!("image=@{};type={kind}", quoted(path)?);
            config.push_str(&format!("form = {}\n", quoted(&field)?));
        }
    }
    start(&mut cmd, &config)
}

fn transfer(
    s: &Settings,
    url: &str,
    out: &Path,
    max_size: u64,
    seconds: u32,
) -> Result<(), String> {
    transfer_with_policy(s, url, out, max_size, seconds, s.resolve()?)
}

fn transfer_with_policy(
    s: &Settings,
    url: &str,
    out: &Path,
    max_size: u64,
    seconds: u32,
    policy: Policy,
) -> Result<(), String> {
    // Resolve routes for the actual host of each redirect, using one frozen
    // policy and time budget. Keep signed URLs on private pipes in both
    // directions. curl resolves relative Location headers for redirect_url.
    let started = Instant::now();
    let mut target = Url::parse(url).map_err(|_| "无效的网络地址 / Invalid network URL")?;
    for hop in 0..=8 {
        let remaining = Duration::from_secs(seconds.into()).saturating_sub(started.elapsed());
        let proxy = policy.proxy_for(&target);
        // curl rounds to milliseconds and interprets zero as unbounded.
        if remaining.as_millis() == 0 {
            return Err(diagnose(28, "", !proxy.is_empty()).into());
        }
        let (mut c, config) = request(s, proxy, &target)?;
        c.args([
            "--fail",
            "--proto",
            if cfg!(test) { "=https,http" } else { "=https" },
            "--connect-timeout",
            "12",
            "--max-time",
            &format!("{:.3}", remaining.as_secs_f64()),
            "--max-filesize",
            &max_size.to_string(),
            "--write-out",
            &format!("{hop} %{{http_code}} %{{http_connect}}\n%{{redirect_url}}"),
            "--output",
        ])
        .arg(out);
        let response = start(&mut c, &config)?.wait_with_output().map_err(io)?;
        #[cfg(windows)]
        let next = revocation::Hop {
            origin: url,
            target: &target,
            proxy,
            index: hop,
            out,
            limit: max_size,
            deadline: started + Duration::from_secs(seconds.into()),
        }
        .finish(s, &response, winhttp::get)?;
        #[cfg(not(windows))]
        let next = check_output(url, target.as_str(), !proxy.is_empty(), &response)?;
        match next {
            Some(next) => {
                // A 3xx body never becomes a downloaded update.
                let _ = fs::remove_file(out);
                target = next;
            }
            None => {
                if out.metadata().map_err(io)?.len() > max_size {
                    return Err(diagnose(63, "", !proxy.is_empty()).into());
                }
                return Ok(());
            }
        }
    }
    Err("更新重定向次数过多 / Too many update redirects".into())
}

fn redirect(next: Option<Url>, location: &str) -> Result<Url, String> {
    next.filter(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && !location.trim().is_empty()
            && !location.chars().any(char::is_control)
    })
    .ok_or_else(|| "更新重定向地址无效 / Invalid HTTPS update redirect".into())
}

fn check_output(
    url: &str,
    target: &str,
    proxy: bool,
    response: &std::process::Output,
) -> Result<Option<Url>, String> {
    verify_response(
        url,
        target,
        proxy,
        response.status.code().unwrap_or(-1),
        &String::from_utf8_lossy(&response.stdout),
        &String::from_utf8_lossy(&response.stderr),
    )
}

// A successful proxy CONNECT or an earlier HTTP 200 cannot override an
// unsuccessful TLS handshake. Never copy raw curl diagnostics into the UI.
fn verify_response(
    url: &str,
    target: &str,
    proxy: bool,
    code: i32,
    stats: &str,
    err: &str,
) -> Result<Option<Url>, String> {
    let (summary, location) = stats.split_once('\n').unwrap_or((stats, ""));
    let mut fields = summary.split_whitespace();
    let hops = fields
        .next()
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(0);
    let valid_code = |s: &&str| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit());
    let status = fields.next().filter(valid_code).unwrap_or("000");
    let tunnel = fields.next().filter(valid_code).unwrap_or("000");
    if code == 0 && matches!(status, "301" | "302" | "303" | "307" | "308") {
        return redirect(Url::parse(location).ok(), location).map(Some);
    }
    if code != 0 || status != "200" {
        let reason = if status == "407" || tunnel == "407" {
            "代理认证失败 (407) / Proxy authentication failed"
        } else if proxy && !matches!(tunnel, "000" | "200") {
            "代理未建立隧道，请核对目标访问策略 / Proxy CONNECT refused"
        } else {
            diagnose(code, err, proxy)
        };
        let resource = if url == crate::MANIFEST {
            "更新清单 / Manifest"
        } else if url.starts_with(crate::REPO) && url.ends_with(".tar.gz") {
            "更新归档 / Update archive"
        } else {
            "下载 / Download"
        };
        let phase = if hops > 0 || code == 47 {
            format!("重定向后 / Redirect {hops}")
        } else {
            "初始连接 / Initial request".to_owned()
        };
        // Only identify public delivery hosts. Neither arbitrary redirect
        // hosts, paths, query strings nor proxy details belong in the log.
        let host = match Url::parse(target).ok().as_ref().and_then(Url::host_str) {
            Some("github.com") => " · github.com",
            Some("release-assets.githubusercontent.com") => {
                " · release-assets.githubusercontent.com"
            }
            Some("objects.githubusercontent.com") => " · objects.githubusercontent.com",
            _ => "",
        };
        let route = match (proxy, tunnel) {
            (true, "000") => "未观察到代理隧道 / No CONNECT".to_owned(),
            (true, _) => format!("CONNECT {tunnel}"),
            (false, _) => "直连 / Direct".to_owned(),
        };
        return Err(format!(
            "{resource} · {phase}{host} · {route} · {reason} (curl {code}, HTTP {status})"
        ));
    }
    Ok(None)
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

    pub(super) fn serve(reply: &'static str, delay: u64) -> (String, thread::JoinHandle<String>) {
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
            let size = String::from_utf8_lossy(&data)
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")?
                        .trim()
                        .parse::<usize>()
                        .ok()
                })
                .unwrap_or_default();
            assert!(size < 64 * 1024);
            let offset = data.len();
            data.resize(offset + size, 0);
            stream.read_exact(&mut data[offset..]).unwrap();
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
            "http:localhost",
            "http://proxy/secret/..",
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
        assert!(system::parse("", "").unwrap().https.is_empty());
        assert!(
            system::parse("http=example.invalid:80", "")
                .unwrap()
                .https
                .is_empty()
        );
        assert!(system::parse("https=user:secret@host:80", "").is_err());
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        let (address, server) = serve(ok, 0);
        let proxy = system::parse(
            &format!("http={address};https=unused"),
            "*.internal.test;<local>;127.0.0.1",
        )
        .unwrap();
        assert_eq!(proxy.bypass, "*.internal.test,127.0.0.1");
        transfer_with_policy(&s, "http://example.invalid/probe", &out, 128, 3, proxy).unwrap();
        assert!(
            server
                .join()
                .unwrap()
                .starts_with("GET http://example.invalid/probe ")
        );
        for policy in [
            Policy::default(),
            system::parse("127.0.0.1:1", "127.0.0.1").unwrap(),
        ] {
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
    fn system_route_does_not_bypass_unlisted_hosts() {
        let temp = crate::scratch(&std::env::temp_dir()).unwrap();
        let setting = Settings {
            mode: Mode::System,
            ..Default::default()
        };
        for (exceptions, host) in [
            ("*.example.invalid", "example.invalid"),
            ("example.invalid", "release-assets.example.invalid"),
        ] {
            let (address, proxy) = serve(
                "HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                0,
            );
            let policy = system::parse(&address, exceptions).unwrap();
            let error = transfer_with_policy(
                &setting,
                &format!("https://{host}/archive"),
                &temp.0.join("out"),
                1024,
                3,
                policy,
            )
            .unwrap_err();
            assert!(error.contains("407"), "{error}");
            assert!(
                proxy
                    .join()
                    .unwrap()
                    .starts_with(&format!("CONNECT {host}:443 "))
            );
        }
    }

    #[test]
    fn redirects_reresolve_exclusions_and_hide_signed_urls() {
        let home = crate::scratch(&std::env::temp_dir()).unwrap();
        let (proxy, requests) = serve(
            "HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            0,
        );
        let (url, origin) = serve(
            "HTTP/1.1 302 Found\r\nLocation: https://release-assets.githubusercontent.com/archive?redacted-token\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbody",
            0,
        );
        // The exact Windows exception must not also match the asset subdomain.
        let policy = system::parse(
            &format!("http=127.0.0.1:1;https={proxy}"),
            "githubusercontent.com",
        )
        .unwrap();
        let settings = Settings {
            mode: Mode::System,
            ..Default::default()
        };
        let output = home.0.join("out");
        let error = transfer_with_policy(&settings, &url, &output, 1024, 5, policy).unwrap_err();
        assert!(
            error.contains("Redirect 1") && error.contains("407"),
            "{error}"
        );
        assert!(error.contains("release-assets.githubusercontent.com"));
        assert!(
            !error.contains("redacted-token")
                && !error.contains("/archive")
                && !error.contains(&proxy)
        );
        assert!(origin.join().unwrap().starts_with("GET / "));
        assert!(
            requests
                .join()
                .unwrap()
                .starts_with("CONNECT release-assets.githubusercontent.com:443 ")
        );
        assert!(!output.exists());
    }

    #[test]
    fn redirect_requires_success_and_an_https_location_without_credentials() {
        for next in [
            "http://example.invalid/",
            "https://user:secret@example.invalid/",
            "file:///private",
            "",
        ] {
            let error = verify_response(
                crate::MANIFEST,
                crate::MANIFEST,
                false,
                0,
                &format!("0 302 000\n{next}"),
                "",
            )
            .unwrap_err();
            assert!(error.contains("重定向") && !error.contains("secret"));
        }
        let status = "0 302 200\nhttps://example.invalid/?secret";
        let error = verify_response(
            crate::MANIFEST,
            crate::MANIFEST,
            true,
            60,
            status,
            "untrusted",
        )
        .unwrap_err();
        assert!(error.contains("curl 60") && !error.contains("secret"));
    }

    #[test]
    fn system_route_honours_only_matching_bypass_exceptions() {
        let policy = system::parse(
            "https=proxy.invalid:1234",
            "GITHUB.COM;*.GitHubUserContent.com",
        )
        .unwrap();
        for (host, direct) in [
            ("github.com", true),
            ("github.com.", true),
            ("www.github.com", false),
            ("release-assets.githubusercontent.com", true),
            ("githubusercontent.com", false),
            ("notgithubusercontent.com", false),
            ("[::1]", true),
            ("127.1.2.3", true),
        ] {
            let url = Url::parse(&format!("https://{host}/")).unwrap();
            assert_eq!(policy.proxy_for(&url).is_empty(), direct, "{host}");
        }
    }

    #[test]
    fn system_rules_and_child_environment_are_per_destination() {
        let policy = system::parse(
            "http=one:80;https=two:8080;socks=unused",
            "*.internal.example;intranet;<local>;service:81;*.bad*",
        )
        .unwrap();
        let env = policy.child_env();
        assert_eq!(env["HTTP_PROXY"], "http://one:80");
        assert_eq!(env["https_proxy"], "http://two:8080");
        assert_eq!(env["all_proxy"], "");
        assert_eq!(
            env["NO_PROXY"],
            format!("{LOCAL},internal.example,intranet")
        );
        assert_eq!(system::parse("https=secure:80", "").unwrap().http, "");
        assert_eq!(
            system::parse("proxy:80", "test;*").unwrap().exclusions(),
            "*"
        );
        assert_eq!(
            system::parse("", "").unwrap().child_env(),
            Policy::default().child_env()
        );
        assert!(system::parse("http=wrong:pass@elsewhere", "").is_err());
    }

    #[test]
    fn private_settings_do_not_leak_to_subprocesses_or_errors() {
        let temp = crate::scratch(&std::env::temp_dir()).unwrap();
        let private = "private-fixture";
        let settings = json!({"mode":"http","address":"http://proxy.invalid:80","username":private,"account":private});
        fs::write(settings_file(&temp.0), settings.to_string()).unwrap();
        let environment = child_proxy_env(&temp.0).unwrap();
        assert!(!environment.values().any(|v| v.contains(private)));
        let s = Settings::default();
        let url = Url::parse("https://example.invalid/?private-fixture").unwrap();
        let (c, config) = request(&s, s.resolve().unwrap().proxy_for(&url), &url).unwrap();
        assert!(config.contains(private));
        assert!(!format!("{c:?}").contains(private));
        assert_eq!(c.get_args().next().unwrap(), "-q");
        assert!(c.get_args().all(|arg| !matches!(
            arg.to_str(),
            Some(
                "--insecure"
                    | "-k"
                    | "--ssl-no-revoke"
                    | "--ssl-revoke-best-effort"
                    | "--cacert"
                    | "--capath"
            )
        )));
        fs::write(settings_file(&temp.0), r#"{"mode":"private-fixture"}"#).unwrap();
        assert!(!child_proxy_env(&temp.0).unwrap_err().contains(private));
    }

    #[test]
    fn feedback_posts_use_the_policy_and_keep_json_and_form_data_intact() {
        let tmp = crate::scratch(&std::env::temp_dir()).unwrap();
        let body = json!({"message":"测试 \"quotes\" ; =, @- \\ path\nnew line"}).to_string();
        let file = tmp.0.join("image, test.png");
        fs::write(&file, "binary-image").unwrap();
        for multipart in [false, true] {
            let (address, proxy) = serve("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n", 0);
            save(&tmp.0, json!({"mode":"http", "address":address})).unwrap();
            let images = if multipart {
                std::slice::from_ref(&file)
            } else {
                &[]
            };
            let result = start_json_post(&tmp.0, "http://example.invalid/send", &body, images, 5)
                .unwrap()
                .wait_with_output()
                .unwrap();
            assert!(result.status.success());
            assert_eq!(result.stdout, b"204");
            let post = proxy.join().unwrap();
            assert!(post.starts_with("POST http://example.invalid/send "));
            let (_, data) = post.split_once("\r\n\r\n").unwrap();
            if multipart {
                assert!(data.contains(&body), "{data}");
                assert!(data.contains("name=\"feedback\"") && data.contains("binary-image"));
            } else {
                assert_eq!(data, body);
            }
        }
        // The previous proxy listener is gone. A loopback target still works.
        let (url, local) = serve("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n", 0);
        assert!(
            start_json_post(&tmp.0, &url, &body, &[], 5)
                .unwrap()
                .wait()
                .unwrap()
                .success()
        );
        assert!(local.join().unwrap().starts_with("POST / "));
    }

    #[test]
    fn redirected_manifest_error_has_stage_but_no_location_or_token() {
        let home = crate::scratch(&std::env::temp_dir()).unwrap();
        let (proxy, requests) = serve(
            "HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            0,
        );
        let (url, origin) = serve(
            "HTTP/1.1 302 Found\r\nLocation: https://archive.invalid/?redacted-token\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            0,
        );
        save(&home.0, json!({"mode":"http","address":proxy})).unwrap();
        let output = home.0.join("asset");
        let error = download(&home.0, &url, &output, 1024).unwrap_err();
        assert!(error.contains("重定向") && error.contains("407"), "{error}");
        assert!(!error.contains("redacted-token") && !error.contains("archive.invalid"));
        assert!(origin.join().unwrap().starts_with("GET / "));
        assert!(
            requests
                .join()
                .unwrap()
                .starts_with("CONNECT archive.invalid:443 ")
        );
        assert!(!output.exists());
    }

    #[test]
    fn failed_schannel_check_never_accepts_http_or_tunnel_success() {
        let archive = format!("{}/v0.2.0/example.tar.gz", crate::REPO);
        for (url, label, stats) in [
            (crate::MANIFEST, "更新清单", "0 000 200"),
            (archive.as_str(), "更新归档", "2 200 200"),
        ] {
            for code in ["0x80092012", "0x80092013", "0x80092010", "0x800b0109"] {
                let diagnostic =
                    format!("schannel: {code} https://private.invalid/path?signed=secret");
                let error = verify_response(url, url, true, 35, stats, &diagnostic).unwrap_err();
                assert!(error.contains(label) && error.contains("curl 35"));
                assert_eq!(error.contains("重定向"), stats.starts_with('2'));
                assert!(!error.contains("private.invalid") && !error.contains("secret"));
            }
        }
        assert!(
            verify_response(crate::MANIFEST, crate::MANIFEST, true, 0, "1 000 200", "").is_err()
        );
        assert!(
            verify_response(crate::MANIFEST, crate::MANIFEST, true, 0, "1 200 200", "").is_ok()
        );
    }

    #[test]
    fn distinguishes_certificate_failures() {
        for (err, indicator) in [
            ("CRYPT_E_NO_REVOCATION_CHECK (0x80092012)", "无法确认"),
            ("CRYPT_E_REVOCATION_OFFLINE (0x80092013)", "吊销服务不可用"),
            ("CERT_TRUST_IS_REVOKED", "已被吊销"),
            ("0x80092010", "已被吊销"),
            ("0x800B010C", "已被吊销"),
            ("0x800B010E", "无法确认"),
            ("SEC_E_UNTRUSTED_ROOT (0x80090325)", "根不受信任"),
            ("CERT_E_CHAINING (0x800b010a)", "中间 CA"),
            ("SEC_E_WRONG_PRINCIPAL", "主机名"),
            ("0x800B0101", "有效期"),
        ] {
            let reason = diagnose(35, err, true);
            assert!(reason.contains(indicator), "{err}: {reason}");
            assert_eq!(reason.contains("0x80092012"), err.contains("0x80092012"));
        }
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
