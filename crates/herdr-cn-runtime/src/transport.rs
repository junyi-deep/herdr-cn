use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, TryLockError},
    path::Path,
};
use uuid::Uuid;

/// A live MCP server holds an exclusive lock for this exact route after
/// publishing its tools. Concurrent checks take shared locks so they cannot
/// mistake another checker (or a leftover file after a crash) for a server.
pub fn mcp_ready(spool: &Path, owner: &str) -> bool {
    if !spool.is_absolute() || !spool.ends_with("spool") || Uuid::parse_str(owner).is_err() {
        return false;
    }
    let Ok(mut files) = fs::read_dir(spool.join(".mcp")) else {
        return false;
    };
    files.any(|entry| {
        let Ok(entry) = entry else { return false };
        let path = entry.path();
        path.file_stem().and_then(|s| s.to_str()) == Some(owner)
            && entry.file_type().is_ok_and(|ty| ty.is_file())
            && File::open(path)
                .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
    })
}

/// Core 0.1.23 encodes a positive u32 as t, a nonzero decimal digit,
/// then base-30 digits. IDs 19, 20, 39, 40 are t19, t1b, t1z, t20.
/// This checks the local spelling only. Ownership still requires Core labels.
pub fn is_local_terminal(address: &str) -> bool {
    const MAX: &str = "t6kf3jk5";
    let [b't', b'1'..=b'9', tail @ ..] = address.as_bytes() else {
        return false;
    };
    (address.len() < MAX.len() || (address.len() == MAX.len() && address <= MAX))
        && tail
            .iter()
            .all(|byte| b"0123456789bcdfghjkmnpqrstvwxyz".contains(byte))
}

#[test]
fn accepts_only_canonical_local_core_addresses() {
    for valid in [
        "t1", "t19", "t1b", "t1z", "t20", "t9z", "t100", "t1bz", "t6kf3jk5",
    ] {
        assert!(is_local_terminal(valid), "{valid}");
    }
    for invalid in [
        "",
        "t",
        "t0",
        "t01",
        "tb",
        "tab",
        "t1a",
        "t1l",
        "t1B",
        "t1b ",
        "t1/2",
        "remote/t1b",
        "t1b@peer",
        "t１",
        "t6kf3jk6",
        "t10000000",
    ] {
        assert!(!is_local_terminal(invalid), "{invalid}");
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    /// Optional label. The immutable ID remains the handle for all messages.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub display_name: String,
    /// Presentation only. An omitted value selects the automatic portrait.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub avatar: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub duty: String,
    #[serde(default)]
    pub prompt: String,
    pub agent: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub worktree: String,
    #[serde(default)]
    pub cli: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// Saved on a team and its routes, never on a reusable crew template.
/// Records predating team permissions keep their original CLI behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    #[default]
    Inherit,
    Collaboration,
    Full,
}

// Inheriting the CLI's defaults does not grant a template permission to turn
// off approval or sandboxing. Keep ordinary user profiles and MCP options.
fn bypass_config(config: &str) -> bool {
    let Some((key, value)) = config.split_once('=') else {
        return false;
    };
    let key = key
        .rsplit('.')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['"', '\'']);
    let value = value.trim().trim_matches(['"', '\'']);
    match key {
        "approval_policy" => value == "never",
        "sandbox_mode" => value == "danger-full-access",
        "bypass_hook_trust" => value == "true",
        _ => false,
    }
}

/// Shape only. The native launcher resolves the path and checks the file
/// before a stop or launch. Never read configuration files into the runtime.
pub fn settings_path(value: &str) -> bool {
    value.to_ascii_lowercase().ends_with(".json")
        && !value.starts_with(['-', '{', '['])
        && !value.starts_with("//")
        && !value.starts_with(r"\\")
        && (!value.starts_with('~') || value.starts_with("~/") || value.starts_with(r"~\"))
        && !value.contains("://")
        && !value.chars().any(char::is_control)
}

pub fn check_permission_args(m: &Member, permission: Permission) -> Result<(), String> {
    let inherit = permission == Permission::Inherit;
    let conflict = || {
        "启动参数与小队权限冲突，请移除自定义授权或 MCP 参数 / Conflicting role permission or MCP arguments".to_owned()
    };
    let mut settings = false;
    for (i, arg) in m.args.iter().enumerate() {
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
        let value = inline
            .or_else(|| m.args.get(i + 1).map(String::as_str))
            .unwrap_or("");
        if name.starts_with("--dangerously-")
            || matches!(
                name,
                "--allow-dangerously-skip-permissions"
                    | "--yolo"
                    | "--full-auto"
                    | "--auto"
                    | "--bypass-hook-trust"
            )
            || (!inherit
                && matches!(
                    name,
                    "--mcp-config"
                        | "--allowedTools"
                        | "--allowed-tools"
                        | "--remote"
                ))
        {
            return Err(conflict());
        }
        if name == "--settings" {
            if settings || (!inherit && (m.agent != "claude" || !settings_path(value))) {
                return Err(conflict());
            }
            settings = true;
        }
        let full = permission == Permission::Full;
        if m.agent == "claude" {
            if name == "--permission-mode"
                && (full
                    || value == "bypassPermissions"
                    || (!inherit && !matches!(value, "default" | "plan" | "acceptEdits")))
            {
                return Err(conflict());
            }
            // Inline settings are also accepted by Claude. Never open a
            // configuration file named by a template to inspect its contents.
            if name == "--settings"
                && let Ok(doc) = serde_json::from_str::<serde_json::Value>(value)
                && doc["permissions"]["defaultMode"] == "bypassPermissions"
            {
                return Err(conflict());
            }
        }
        if m.agent == "codex" {
            let config = if matches!(name, "-c" | "--config") {
                Some(value)
            } else {
                arg.strip_prefix("-c")
            };
            if let Some(config) = config {
                let k = config
                    .split('=')
                    .next()
                    .unwrap_or("")
                    .trim_matches([' ', '"', '\'']);
                if bypass_config(config)
                    || (!inherit
                        && matches!(
                            k.split('.').next().unwrap_or(""),
                            "mcp_servers"
                                | "approval_policy"
                                | "sandbox_mode"
                                | "permissions"
                                | "hooks"
                                | "bypass_hook_trust"
                        ))
                {
                    return Err(conflict());
                }
            }
            if matches!(arg.as_str(), "-sdanger-full-access" | "-anever")
                || (matches!(name, "--sandbox" | "-s")
                    && (full || !matches!(value, "workspace-write" | "read-only")))
                || (matches!(name, "--ask-for-approval" | "-a") && (full || value == "never"))
                || (!inherit && arg.starts_with("-s") && name != "-s")
                || (!inherit && arg.starts_with("-a") && name != "-a")
            {
                return Err(conflict());
            }
        }
    }
    Ok(())
}

/// Source history is separate from the identity of the process that will start.
/// In particular a fork must never claim its parent's native conversation ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceMode {
    Resume,
    Fork,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionSource {
    pub mode: SourceMode,
    pub id: String,
}

/// A durable route. Only the host knows how to verify the binding with Core.
/// Empty terminal/session on a fresh delivery. Never infer ownership from a PTY number.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Target {
    pub mission: String,
    /// Display label captured when the team route was created. Older routes
    /// have no label and must keep working without a synthesized title.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub team_name: String,
    pub task: String,
    #[serde(default)]
    pub permission: Permission,
    pub member: Member,
    pub ownership: String,
    pub terminal: String,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SessionSource>,
    /// One-use permission to label a manually selected terminal. The durable
    /// copy is cleared before the first probe so restarts require matching labels.
    pub bound: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub terminal: String,
    pub session: String,
    pub status: String,
}

#[derive(Debug)]
pub enum Probe {
    Live(Receipt),
    Resumable(Receipt),
    Missing(String),
}

#[derive(Debug)]
pub enum DeliveryError {
    /// A fresh check found no live team tool connection. Nothing was written.
    WaitingForTools,
    /// Transport has proof no input was submitted. Retry with backoff.
    Retry(String),
    /// Configuration or other persistent problem; operator action needed.
    Failed(String),
    /// Transport cannot rule out write or launch. No automatic replay.
    Uncertain(String),
    /// Core wrote the input but hasn't observed the turn start yet. Never replay.
    UnconfirmedStart(String),
}

pub trait Transport: Send + 'static {
    /// Open a role's interactive CLI without submitting a prompt. The durable
    /// message ID identifies reports emitted directly from this terminal.
    fn initialize(
        &mut self,
        _target: &Target,
        _key: &str,
        _spool: &std::path::Path,
    ) -> Result<Receipt, DeliveryError> {
        Err(DeliveryError::Failed(
            "Role initialization unavailable".into(),
        ))
    }
    fn probe(&mut self, target: &Target) -> Result<Probe, String>;
    fn deliver(&mut self, target: &Target, prompt: &str) -> Result<Receipt, DeliveryError>;
    fn native_command(&mut self, _target: &Target, _command: &str) -> Result<Receipt, DeliveryError> {
        Err(DeliveryError::Failed("Native commands unavailable".into()))
    }
    /// Restore the session without injecting any user input.
    fn reconnect(&mut self, target: &Target) -> Result<Receipt, String>;
}
