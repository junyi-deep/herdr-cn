//! Ephemeral CLI requests. No command, decision or native answer is written to
//! the spool or operations table. The CLI owns the wait and can revoke it by
//! closing the stream. Local processes with access to the same private runtime
//! directory are in the same trust boundary as the CLI and its SQLite store.
use crate::{Permission, Shared, model::*, questions, store::*, teams};
use anyhow::{Context, Result, ensure};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{Arc, Weak, atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[path = "role_tools.rs"]
mod roles;

const ENDPOINT: &str = "interaction.local";
const IO: Duration = Duration::from_secs(2);
const MAX: usize = 64 * 1024;
// A role list can contain up to 64 existing profiles. Keep the smaller
// original request, hook and approval frame limit in both directions.
const MAX_PROFILES: usize = 3 * 1024 * 1024;
const EXPIRED: &str = "请求已失效，请在原终端核对 / Request expired. Check the original terminal";

#[derive(Serialize, Deserialize)]
struct Endpoint {
    port: u16,
    client: String,
    host: String,
}

fn send(socket: &mut TcpStream, data: &Value) -> Result<()> {
    send_limited(socket, data, MAX)
}
fn send_limited(socket: &mut TcpStream, data: &Value, max: usize) -> Result<()> {
    let bytes = serde_json::to_vec(data)?;
    ensure!(bytes.len() <= max, "Frame too large");
    socket.write_all(&(bytes.len() as u32).to_be_bytes())?;
    socket.write_all(&bytes)?;
    Ok(())
}
fn recv(socket: &mut TcpStream) -> Result<Value> {
    recv_limited(socket, MAX)
}
fn recv_limited(socket: &mut TcpStream, max: usize) -> Result<Value> {
    let mut size = [0; 4];
    socket.read_exact(&mut size)?;
    let n = u32::from_be_bytes(size) as usize;
    ensure!(n <= max, "Frame too large");
    let mut bytes = vec![0; n];
    socket.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// Called only by the CLI hooks. Authenticate the current process before
/// disclosing the tool input, even if a stale port has been reused.
#[allow(clippy::too_many_arguments)]
pub fn interact(
    spool: &Path,
    team: &str,
    owner: &str,
    member: &str,
    agent: &str,
    session: &str,
    card: Value,
    timeout: Duration,
) -> Result<Value> {
    exchange(
        spool,
        json!({"team":team,"owner":owner,"member":member,"agent":agent,"session":session,"card":card}),
        timeout,
        MAX,
    )
}

/// Team, owner and caller are fixed by the sidecar's original launch arguments.
/// Only the nested tool arguments are provided by the agent.
pub fn role_tool(
    spool: &Path,
    team: &str,
    owner: &str,
    member: &str,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> Result<Value> {
    let response = exchange(
        spool,
        json!({"team":team,"owner":owner,"member":member,"role_tool":tool,"arguments":arguments}),
        timeout,
        MAX_PROFILES,
    )
    .map_err(|_| {
        anyhow::anyhow!(
            "Team request unavailable or response lost. Check team activity before trying again."
        )
    })?;
    if let Some(reason) = response["role_error"].as_str() {
        anyhow::bail!("{reason}");
    }
    Ok(response)
}

fn exchange(
    spool: &Path,
    mut request: Value,
    timeout: Duration,
    max_reply: usize,
) -> Result<Value> {
    ensure!(
        spool.is_absolute() && spool.ends_with("spool") && spool.is_dir(),
        "Invalid spool"
    );
    let start = Instant::now();
    let path = spool.parent().unwrap().join(ENDPOINT);
    let endpoint: Endpoint = serde_json::from_reader(File::open(path)?.take(512))?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
    let mut socket = TcpStream::connect_timeout(&address, IO)?;
    socket.set_read_timeout(Some(IO))?;
    socket.set_write_timeout(Some(IO))?;
    send(&mut socket, &json!(endpoint.client))?;
    ensure!(recv(&mut socket)? == endpoint.host, "Wrong runtime");
    let wait = timeout.checked_sub(start.elapsed()).context(EXPIRED)?;
    request["wait"] = json!(wait.as_millis());
    send(&mut socket, &request)?;
    socket.set_read_timeout(Some(wait))?;
    let reply = recv_limited(&mut socket, max_reply)?;
    ensure!(start.elapsed() < timeout, "{EXPIRED}");
    Ok(reply)
}

pub(crate) struct Pending {
    request: Value,
    card: Value,
    // Original labels supplied by the waiting Claude hook, never the view.
    option_labels: Option<Vec<Vec<String>>>,
    until: Instant,
    output: mpsc::Sender<Value>,
}

impl Pending {
    pub fn owner(&self) -> &str {
        field(&self.card, "owner")
    }
}

fn bind(s: &Store, data: &Value) -> Result<()> {
    if data.get("role_tool").is_some() {
        return roles::proposal(s, data)
            .map(|_| ())
            .map_err(|_| anyhow::anyhow!(EXPIRED));
    }
    ensure!(!s.updating && !s.switching, "{EXPIRED}");
    crate::team_mode::active(&s.db, required(data, "team")?)?;
    let owner = required(data, "owner")?;
    let t = target(&s.db, owner)?;
    let m = load(&s.db, required(data, "team")?)?;
    teams::validate_route(&s.db, &m, &t)?;
    let session = required(data, "session")?;
    Uuid::parse_str(session)?;
    ensure!(t.permission!=Permission::Inherit && t.ownership==owner && t.member.id==data["member"]
        && t.member.agent==data["agent"] && crate::is_local_terminal(&t.terminal)
        && (t.session==session || (t.member.agent=="codex" && t.session.is_empty()))
        && s.db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE owner=? AND checked>0
            AND status NOT IN ('failed','exited','initializing','retired','disconnected','uncertain','offline','closed','closing','stopping'))",params![owner],|r|r.get::<_,bool>(0))?,
        "Unverified CLI session");
    Ok(())
}

fn card(data: &Value) -> Result<Value> {
    let input = &data["card"];
    let result = match required(input, "kind")? {
        "approval" => {
            ensure!(
                input.get("option_labels").is_none() && input.get("questions").is_none(),
                "Unexpected question fields"
            );
            for (k, n) in [("tool", 128), ("detail", 16384), ("cwd", 2048)] {
                ensure!(questions::text_ok(field(input, k), n), "Invalid request");
            }
            json!({"kind":"approval","tool":input["tool"],"detail":input["detail"],"cwd":input["cwd"]})
        }
        "question" => {
            ensure!(input.get("decision").is_none(), "Not an approval");
            json!({"kind":"question","questions":questions::checked(&input["questions"])?})
        }
        _ => anyhow::bail!("Unknown interaction"),
    };
    Ok(result)
}

pub fn snapshot(s: &Store, out: &mut Value) {
    let team = out["team"]["id"].clone();
    if let Some(roles) = out["conversations"].as_array_mut() {
        for role in roles {
            if let Some(wait) = s.waiting.iter().find(|p| {
                p.request["team"] == team
                    && role["owner"] == p.owner()
                    && p.until > Instant::now()
                    && bind(s, &p.request).is_ok()
            }) {
                role["status"] = json!(if wait.card["kind"] != "question" {
                    "waiting_permission"
                } else {
                    "waiting_input"
                });
            }
        }
    }
    if let Some(items) = out["interactions"].as_array_mut() {
        items.extend(
            s.waiting
                .iter()
                .filter(|p| {
                    p.request["team"] == team
                        && p.until > Instant::now()
                        && bind(s, &p.request).is_ok()
                })
                .map(|p| p.card.clone()),
        );
    }
}

pub fn respond(s: &mut Store, req: &Value) -> Result<Value> {
    let m = teams::scoped(&s.db, req)?;
    let index = s
        .waiting
        .iter()
        .position(|p| {
            p.card["id"] == req["request"]
                && p.request["team"] == m.id
                && p.card["member"] == req["member"]
                && p.card["owner"] == req["owner"]
        })
        .context(EXPIRED)?;
    let p = &s.waiting[index];
    bind(s, &p.request)?;
    ensure!(
        req.get("option_labels").is_none(),
        "Unexpected option metadata"
    );
    let role_update = p.card["kind"] == "role_update";
    ensure!(
        role_update == (req["kind"] == "role_update"),
        "Unexpected interaction kind"
    );
    if role_update {
        ensure!(
            roles::allowed(
                req,
                &[
                    "op",
                    "operation_id",
                    "id",
                    "space",
                    "project",
                    "owner",
                    "member",
                    "kind",
                    "request",
                    "decision"
                ]
            ),
            "Unexpected decision fields"
        );
    }
    let res = if role_update || p.card["kind"] == "approval" {
        ensure!(
            matches!(req["decision"].as_str(), Some("allow" | "deny"))
                && req.get("answers").is_none(),
            "Invalid decision"
        );
        json!({"decision":req["decision"]})
    } else {
        ensure!(req.get("decision").is_none(), "Not an approval");
        let answers = json!(questions::answers(&p.card["questions"], &req["answers"])?);
        if let Some(labels) = &p.option_labels {
            let rows = p.card["questions"]
                .as_array()
                .context("Missing questions")?;
            crate::hooks::native_answers(rows, labels, &answers)?;
            for (i, row) in rows.iter().enumerate() {
                let custom = field(&req["answers"][i], "custom").trim();
                ensure!(
                    custom.is_empty()
                        || !row["options"]
                            .as_array()
                            .context("Missing options")?
                            .iter()
                            .any(|o| o.as_str().is_some_and(|s| s.trim() == custom)),
                    "自定义回复与选项相同，请直接选择该选项 / Select the matching option instead"
                );
            }
        }
        json!({"answers":answers})
    };
    ensure!(
        serde_json::to_vec(&res)?.len() <= MAX,
        "回答过长，请缩短后重试 / Shorten the answer and try again"
    );
    ensure!(p.until > Instant::now(), "{EXPIRED}");
    s.waiting
        .remove(index)
        .output
        .send(res)
        .map_err(|_| anyhow::anyhow!(EXPIRED))?;
    Ok(json!({"id":m.id}))
}

pub fn pending(s: &Store, owner: &Value) -> bool {
    s.waiting.iter().any(|p| p.card["owner"] == *owner)
}

fn client_waiting(socket: &TcpStream) -> bool {
    // FIN, a broken socket, or an unexpected second request revokes the card.
    matches!(socket.peek(&mut [0]), Err(e) if e.kind()==std::io::ErrorKind::WouldBlock)
}

fn apply_decision(
    socket: &TcpStream,
    shared: &Shared,
    until: Instant,
    proposal: &Value,
    reply: &Value,
) -> Result<Value> {
    if reply["decision"] != "allow" {
        return Ok(json!({"role_error":"User declined the proposed role update."}));
    }
    // Approval never survives a disconnected caller or a stale binding.
    let mut guard = shared.lock().map_err(anyhow::Error::msg)?;
    ensure!(
        Instant::now() < until && !shared.stop.load(Ordering::Acquire) && client_waiting(socket),
        "{EXPIRED}"
    );
    match roles::apply(guard.as_mut().context(EXPIRED)?, proposal) {
        Ok(result) => {
            shared.changed();
            Ok(result)
        }
        Err(_) => Ok(
            json!({"role_error":"Role or session changed. Read the current role before trying again."}),
        ),
    }
}

fn serve(mut socket: TcpStream, endpoint: &Endpoint, shared: &Shared) -> Result<()> {
    // WinSock propagates the listener's nonblocking mode to accepted streams.
    // The two frames may arrive in separate packets, even on loopback.
    socket.set_nonblocking(false)?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(IO))?;
    socket.set_write_timeout(Some(IO))?;
    ensure!(recv(&mut socket)? == endpoint.client, "Unauthorized");
    send(&mut socket, &json!(endpoint.host))?;
    let mut request = recv(&mut socket)?;
    let ttl = Duration::from_millis(request["wait"].as_u64().unwrap_or_default().min(180_000))
        .checked_sub(Duration::from_millis(350))
        .context(EXPIRED)?;
    let until = Instant::now() + ttl;
    if request["role_tool"] == "list_roles" {
        let result = {
            let guard = shared.lock().map_err(anyhow::Error::msg)?;
            roles::list(guard.as_ref().context(EXPIRED)?, &request)
        };
        let reply = result.unwrap_or_else(
            |_| json!({"role_error":"Check the current team, role ID and session."}),
        );
        return send_limited(&mut socket, &reply, MAX_PROFILES);
    }
    let update = request.get("role_tool").is_some();
    let mut card = if update {
        let result = {
            let guard = shared.lock().map_err(anyhow::Error::msg)?;
            roles::proposal(guard.as_ref().context(EXPIRED)?, &request)
        };
        let Ok(proposal) = result else {
            return send(
                &mut socket,
                &json!({"role_error":"Check the current role, revision and proposed changes."}),
            );
        };
        proposal
    } else {
        card(&request)?
    };
    let id = json!(id());
    card["id"] = id.clone();
    card["owner"] = request["owner"].clone();
    card["member"] = request["member"].clone();
    card["live"] = json!(true);
    card["expires"] = json!(now() + ttl.as_secs() as i64);
    // Older helpers submit display strings alone. Only a native Claude
    // question may attach label metadata to its own transient request.
    let option_labels: Option<Vec<Vec<String>>> = if update {
        None
    } else {
        serde_json::from_value(request["card"]["option_labels"].take())?
    };
    if let Some(labels) = &option_labels {
        ensure!(request["agent"] == "claude" && card["kind"] == "question");
        let rows = card["questions"].as_array().context("Missing questions")?;
        ensure!(rows.len() == labels.len());
        for (row, labels) in rows.iter().zip(labels) {
            let options = row["options"].as_array().context("Missing options")?;
            ensure!(options.len() == labels.len());
            for (option, label) in options.iter().zip(labels) {
                ensure!(
                    !label.trim().is_empty()
                        && option
                            .as_str()
                            .and_then(|v| v.strip_prefix(label.as_str()))
                            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(" — "))
                );
            }
        }
    }
    if !update {
        request["card"] = Value::Null;
    }
    let proposal = update.then(|| request.clone());
    let (output, rx) = mpsc::channel();
    {
        let mut guard = shared.lock().map_err(anyhow::Error::msg)?;
        let s = guard.as_mut().context(EXPIRED)?;
        bind(s, &request)?;
        ensure!(
            s.waiting.len() < 64
                && !s.waiting.iter().any(|p| p.card["owner"] == card["owner"]
                    && (update || p.request["session"] != request["session"])),
            "Invalid concurrency"
        );
        socket.set_nonblocking(true)?;
        s.waiting.push(Pending {
            request,
            card,
            option_labels,
            until,
            output,
        });
        shared.changed();
    }
    let mut next_check = Instant::now() + Duration::from_millis(500);
    while !shared.stop.load(Ordering::Acquire) && Instant::now() < until {
        if !client_waiting(&socket) {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(mut reply) => {
                if Instant::now() < until {
                    if let Some(proposal) = &proposal {
                        reply = apply_decision(&socket, shared, until, proposal, &reply)?;
                    }
                    socket.set_nonblocking(false)?;
                    send_limited(&mut socket, &reply, if update { MAX_PROFILES } else { MAX })?;
                }
                return Ok(());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() >= next_check {
            let guard = shared.lock().map_err(anyhow::Error::msg)?;
            // respond() removes the card before the receiver wakes. Drain
            // the queued decision instead of mistaking that race for revocation.
            if guard.as_ref().is_none_or(|s| {
                s.waiting
                    .iter()
                    .any(|p| p.card["id"] == id && bind(s, &p.request).is_err())
            }) {
                break;
            }
            next_check = Instant::now() + Duration::from_millis(500);
        }
    }
    if let Some(s) = shared.lock().map_err(anyhow::Error::msg)?.as_mut() {
        s.waiting.retain(|p| p.card["id"] != id);
        shared.changed();
    }
    Ok(())
}

pub(super) fn clear(root: &Path) {
    let _ = fs::remove_file(root.join(ENDPOINT));
}

// Lifecycle follows the database owner. A stopped or unavailable endpoint
// gives control back to the CLI, never a positive decision.
pub(super) fn start(shared: Weak<Shared>, root: &Path) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let endpoint = Arc::new(Endpoint {
        port: listener.local_addr()?.port(),
        client: id(),
        host: id(),
    });
    let tmp = root.join(format!("{}.tmp", id()));
    let mut file = File::create_new(&tmp)?;
    file.write_all(&serde_json::to_vec(&*endpoint)?)?;
    drop(file);
    fs::rename(tmp, root.join(ENDPOINT))?;
    thread::Builder::new()
        .name("cn-requests".into())
        .spawn(move || {
            while let Some(shared) = shared.upgrade() {
                if shared.stop.load(Ordering::Acquire) {
                    break;
                }
                if let Ok((socket, addr)) = listener.accept() {
                    if !addr.ip().is_loopback() || Arc::strong_count(&endpoint) > 72 {
                        continue;
                    }
                    let ep = endpoint.clone();
                    let _ = thread::Builder::new()
                        .name("cn-cli-request".into())
                        .spawn(move || {
                            let _ = serve(socket, &ep, &shared);
                        });
                } else {
                    thread::sleep(Duration::from_millis(100));
                }
            }
        })?;
    Ok(())
}
