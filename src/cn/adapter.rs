//! A process address is never an identity. Even when the app crashes between
//! terminal.run and recording its result we can look up our durable route label.
use super::{CORE, agent_path, launcher};
use crate::hc::{self, Core};
use herdr_cn_runtime::{
    DeliveryError::{self, *},
    Member, Permission, Probe, Receipt, SourceMode, Target, Transport, check_permission_args,
    is_local_terminal,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

#[path = "role_settings.rs"]
mod role_settings;
#[path = "codex_session.rs"]
pub(super) mod codex_session;
#[path = "converted_launch.rs"]
pub(super) mod converted_launch;

pub struct Local;

pub(super) fn connection() -> Result<Arc<Core>, String> {
    CORE.read()
        .unwrap()
        .clone()
        .ok_or_else(|| "本机 Core 断开 / Local Core disconnected".into())
}

fn folder(m: &Member) -> &str {
    if m.worktree.is_empty() {
        &m.cwd
    } else {
        &m.worktree
    }
}
fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = crate::spawn::command("git")
        .current_dir(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("Git 无法运行 / Cannot launch Git · {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "工作树不可用 / Worktree unavailable · {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().into())
}
fn directory(m: &Member, create: bool) -> Result<(), String> {
    let root = Path::new(&m.cwd);
    if !root.is_absolute() || !root.is_dir() {
        return Err(format!("工作目录不可用 / Missing directory · {}", m.cwd));
    }
    if m.worktree.is_empty() {
        return Ok(());
    }
    let tree = Path::new(&m.worktree);
    if !tree.is_absolute() {
        return Err("工作树需使用绝对路径 / Use an absolute worktree path".into());
    }
    if create && !tree.try_exists().map_err(|e| e.to_string())? {
        git(
            root,
            &["worktree", "add", "--detach", "--", &m.worktree, "HEAD"],
        )?;
    }
    let same_repo = |path: &Path| -> Result<PathBuf, String> {
        let common = git(
            path,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?;
        Path::new(&common).canonicalize().map_err(|e| e.to_string())
    };
    let actual = tree
        .canonicalize()
        .map_err(|e| format!("工作树丢失 / Lost worktree · {e}"))?;
    if !tree.join(".git").is_file()
        || same_repo(root)? != same_repo(tree)?
        || actual == root.canonicalize().map_err(|e| e.to_string())?
        || !git(root, &["worktree", "list", "--porcelain", "-z"])?
            .split('\0')
            .filter_map(|field| field.strip_prefix("worktree "))
            .any(|p| Path::new(p).canonicalize().ok().as_ref() == Some(&actual))
    {
        return Err(format!(
            "工作树与项目不匹配 / Unrelated Git worktree · {}",
            m.worktree
        ));
    }
    Ok(())
}

fn program(m: &Member) -> Result<Vec<String>, String> {
    let bin = if m.cli.is_empty() {
        agent_path(&m.agent).unwrap_or_default()
    } else {
        m.cli.clone()
    };
    launcher(&m.agent, Path::new(&bin))
}

#[derive(Clone, Copy)]
enum Launch<'a> {
    /// Only a user-requested delivery can include an initial message.
    Message(&'a str),
    Standby {
        key: &'a str,
        spool: &'a Path,
    },
    Resume,
}

// Bare arguments to both interactive CLIs can submit a prompt. In standby mode
// only accept positional values for options known to consume exactly one value.
// Other options with values can use --option=value without ambiguity.
fn check_standby_args(member: &Member) -> Result<(), String> {
    let mut args = member.args.iter();
    while let Some(arg) = args.next() {
        if !arg.starts_with('-') || arg == "-" {
            return Err("启动参数不能包含消息，请用 --选项=值 指定参数 / Unexpected prompt in role arguments. Use --option=value".into());
        }
        let takes_value = match member.agent.as_str() {
            "codex" => matches!(
                arg.as_str(),
                "--model"
                    | "-m"
                    | "--profile"
                    | "-p"
                    | "--config"
                    | "-c"
                    | "--sandbox"
                    | "-s"
                    | "--ask-for-approval"
                    | "-a"
                    | "--add-dir"
                    | "--enable"
                    | "--disable"
            ),
            "claude" => matches!(
                arg.as_str(),
                "--model"
                    | "--name"
                    | "-n"
                    | "--permission-mode"
                    | "--settings"
                    | "--agent"
                    | "--agents"
                    | "--append-system-prompt"
                    | "--system-prompt"
                    | "--effort"
            ),
            _ => false,
        };
        if takes_value && args.next().is_none_or(|value| value.starts_with('-')) {
            return Err(format!("启动参数缺少值 / Missing value for {arg}"));
        }
    }
    Ok(())
}

fn reporter() -> Result<PathBuf, String> {
    Ok(std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(if cfg!(windows) {
            "herdr-cn-report.exe"
        } else {
            "herdr-cn-report"
        }))
}

// Codex command hooks take one shell command. Use the fixed absolute sibling
// executable only. Keep all profile, member and route data out of shell text.
fn codex_hook(helper: &Path) -> Option<String> {
    let path = helper.to_str()?;
    if !helper.is_absolute() || path.chars().any(char::is_control) {
        return None;
    }
    #[cfg(windows)]
    let program = {
        // cmd.exe expands percent and delayed variables even inside quotes.
        if path.contains(['"', '%', '!', '$', '`']) {
            return None;
        }
        if path
            .chars()
            .all(|c| c.is_alphanumeric() || ":\\/._-".contains(c))
        {
            path.to_owned()
        } else {
            format!("\"{path}\"")
        }
    };
    #[cfg(not(windows))]
    let program = format!("'{}'", path.replace('\'', "'\\''"));
    let command = json!(format!("{program} --hook codex"));
    Some(format!(
        "hooks.PermissionRequest=[{{hooks=[{{type=\"command\",command={command},timeout=105}}]}}]"
    ))
}

fn team_tools(
    t: &Target,
    spool: &Path,
    args: &mut Vec<String>,
    mut settings: Value,
) -> Result<(), String> {
    check_permission_args(&t.member, t.permission)?;
    let helper = reporter()?;
    let mut service = json!(["--mcp", spool, t.mission, t.ownership, t.member.id]);
    if t.member.agent == "codex" {
        service
            .as_array_mut()
            .unwrap()
            .push(json!("--signal-ready"));
    }
    match t.member.agent.as_str() {
        "codex" => {
            // JSON string/array quoting is valid TOML for these values. Pass
            // one config value to this process only, never edit CODEX_HOME.
            args.extend(["-c".into(), format!(
                "mcp_servers.herdr_team={{command={},args={service},enabled_tools=[\"send_message\",\"ask_user\",\"list_roles\",\"update_role\"],tools={{send_message={{approval_mode=\"approve\"}},ask_user={{approval_mode=\"approve\"}},list_roles={{approval_mode=\"approve\"}},update_role={{approval_mode=\"approve\"}}}}}}", json!(helper))]);
            if let Some(hook) = codex_hook(&helper) {
                // Trust review is the user's choice in /hooks. Don't disable
                // existing hooks or set any trust or feature overrides.
                args.extend(["-c".into(), hook]);
            }
            if t.permission == Permission::Full {
                args.push("--dangerously-bypass-approvals-and-sandbox".into());
            }
        }
        "claude" => {
            let config = json!({"mcpServers":{"herdr_team":{"type":"stdio","command":helper,"args":service}}});
            // Claude's exec form avoids shell parsing, including on Windows.
            let handler =
                json!({"type":"command","command":helper,"args":["--hook","claude"],"timeout":105});
            settings["hooks"] = json!({
                "PermissionRequest":[{"hooks":[handler]}],
                "PreToolUse":[{"matcher":"^AskUserQuestion$","hooks":[handler]}]
            });
            args.extend([
                "--mcp-config".into(),
                config.to_string(),
                "--allowedTools".into(),
                "mcp__herdr_team__send_message".into(),
                "mcp__herdr_team__ask_user".into(),
                "mcp__herdr_team__list_roles".into(),
                "mcp__herdr_team__update_role".into(),
                "--settings".into(),
                settings.to_string(),
            ]);
            if t.permission == Permission::Full {
                args.push("--dangerously-skip-permissions".into());
            }
        }
        _ => return Err("不支持的小队智能体 / Unsupported team agent".into()),
    }
    Ok(())
}

#[cfg(test)]
fn command(t: &Target, launch: Launch<'_>) -> Result<(Vec<String>, String), String> {
    command_with_env(t, launch, &mut json!({}))
}

/// The prompt stays a single argument, including newlines and shell metacharacters.
fn command_with_env(
    t: &Target,
    launch: Launch<'_>,
    env: &mut Value,
) -> Result<(Vec<String>, String), String> {
    let m = &t.member;
    let mut args = program(m)?;
    if matches!(m.agent.as_str(), "claude" | "codex")
        && m.args.iter().any(|arg| {
            matches!(
                arg.split('=').next().unwrap_or_default(),
                "--" | "resume"
                    | "exec"
                    | "fork"
                    | "--print"
                    | "--session-id"
                    | "--resume"
                    | "--continue"
                    | "--fork-session"
            ) || (m.agent == "claude" && matches!(arg.as_str(), "-c" | "-r" | "-p"))
        })
    {
        return Err("请移除影响交互或会话恢复的额外参数 / Conflicting session arguments".into());
    }
    if matches!(launch, Launch::Standby { .. }) {
        check_standby_args(m)?;
    }
    // A ConPTY paste and Core's submit key can arrive in one burst. Codex
    // otherwise turns that Enter into a newline, leaving a draft for the
    // next message. Scope this to interactive Windows roles. Explicit
    // member -c overrides come last, as with other CLI defaults.
    if cfg!(windows) && t.task == "@team" && m.agent == "codex" {
        args.extend(["-c".into(), "tui.disable_paste_burst=true".into()]);
    }
    let settings = if matches!(launch, Launch::Standby { .. })
        && t.task == "@team"
        && m.agent == "claude"
    {
        role_settings::apply(t, &mut args, env)?
    } else {
        args.extend(m.args.clone());
        json!({})
    };
    if t.permission != Permission::Inherit {
        let Launch::Standby { spool, .. } = launch else {
            return Err("需要重新初始化小队角色 / Expected a new team terminal".into());
        };
        if t.task != "@team" || t.bound {
            return Err("小队路由不匹配 / Invalid team route".into());
        }
        team_tools(t, spool, &mut args, settings)?;
    }
    let mut session = t.session.clone();
    let resume = matches!(launch, Launch::Resume);
    if let Some(source) = &t.source {
        if !matches!(launch, Launch::Standby { .. })
            || t.task != "@team"
            || t.bound
            || !session.is_empty()
            || !t.terminal.is_empty()
            || !Uuid::parse_str(&source.id)
                .is_ok_and(|id| !id.is_nil() && id.to_string() == source.id)
            || m.args.iter().any(|arg| {
                matches!(
                    arg.split('=').next().unwrap_or_default(),
                    "--cd"
                        | "-C"
                        | "--remote"
                        | "--cloud"
                        | "--worktree"
                        | "-w"
                        | "--cwd"
                        | "--from-pr"
                        | "--teleport"
                        | "--last"
                        | "--env"
                        | "--no-session-persistence"
                ) || arg.starts_with("-C")
                    || (m.agent == "claude" && arg.starts_with("-r"))
            })
        {
            return Err(
                "会话来源或启动参数不匹配 / Invalid session source or conflicting arguments".into(),
            );
        }
        let fork = source.mode == SourceMode::Fork;
        if !fork {
            session.clone_from(&source.id);
        }
        match m.agent.as_str() {
            "claude" => {
                args.extend(["--resume".into(), source.id.clone()]);
                if fork {
                    session = Uuid::new_v4().to_string();
                    args.extend([
                        "--fork-session".into(),
                        "--session-id".into(),
                        session.clone(),
                    ]);
                }
            }
            "codex" => {
                if !args.iter().any(|a| a == "--no-daemon") {
                    args.push("--no-daemon".into());
                }
                args.extend([
                    if fork { "fork" } else { "resume" }.into(),
                    source.id.clone(),
                ]);
            }
            _ => return Err("不支持的会话来源 / Unsupported session source".into()),
        }
        return Ok((args, session));
    }
    if resume && Uuid::parse_str(&session).is_err() {
        return Err("缺少可信会话 ID / Missing session ID".into());
    }
    match (m.agent.as_str(), !resume) {
        ("claude", true) => {
            session = Uuid::new_v4().to_string();
            args.extend(["--session-id".to_owned(), session.clone()]);
        }
        ("claude", false) => args.extend(["--resume".to_owned(), session.clone()]),
        ("codex", new) => {
            if !args.iter().any(|a| a == "--no-daemon") {
                args.push("--no-daemon".into());
            }
            if !new {
                args.extend(["resume".to_owned(), session.clone()]);
            }
        }
        (_, false) => return Err("该 CLI 不支持恢复 / This adapter cannot resume".into()),
        _ => {}
    }
    if let Launch::Message(text) = launch {
        args.push(text.to_owned());
    }
    Ok((args, session))
}

fn labels(core: &Core, t: &Target, session: &str) -> Value {
    json!({"herdr-cn.route":t.ownership,"herdr-cn.mission":t.mission,"herdr-cn.task":t.task,
        "herdr-cn.member":t.member.id,"herdr-cn.agent":t.member.agent,"herdr-cn.core":core.hello["core"]["id"],
        "herdr-cn.session":session})
}
fn belongs(record: &Value, t: &Target, core: &Core) -> bool {
    if t.task == "@team" && core.hello["core"]["id"].as_str().is_none_or(str::is_empty) {
        return false;
    }
    if let Some(source) = &t.source {
        let Some(args) = record["argv"].as_array() else {
            return false;
        };
        let label = record["labels"]["herdr-cn.session"]
            .as_str()
            .unwrap_or_default();
        let fork = source.mode == SourceMode::Fork;
        let flag = match t.member.agent.as_str() {
            "claude" => "--resume",
            "codex" if fork => "fork",
            "codex" => "resume",
            _ => return false,
        };
        if !args
            .windows(2)
            .any(|pair| pair[0] == flag && pair[1] == source.id)
            || (fork && label == source.id)
            || (!fork && label != source.id)
            || (t.member.agent == "claude" && args.iter().any(|s| s == "--fork-session") != fork)
        {
            return false;
        }
    }
    // Unlike Codex, a team Claude CLI always starts with a known UUID.
    // A saved UUID cannot stand in for a missing or altered Core label.
    if t.task == "@team" && t.member.agent == "claude" {
        let Some(id) = record["labels"]["herdr-cn.session"].as_str() else {
            return false;
        };
        if Uuid::parse_str(id).is_err()
            || (!t.session.is_empty() && t.session != id)
            || !record["argv"].as_array().is_some_and(|args| {
                args.windows(2).any(|pair| {
                    matches!(pair[0].as_str(), Some("--session-id" | "--resume")) && pair[1] == id
                })
            })
        {
            return false;
        }
    }
    let expected = labels(core, t, "");
    expected
        .as_object()
        .unwrap()
        .iter()
        .all(|(k, v)| k == "herdr-cn.session" || record["labels"][k] == *v)
        && is_local_terminal(record["address"].as_str().unwrap_or_default())
        && (t.task != "@team" || t.terminal.is_empty() || record["address"] == t.terminal)
        && same_dir(
            record["cwd"].as_str().unwrap_or_default(),
            folder(&t.member),
        )
}
fn same_dir(a: &str, b: &str) -> bool {
    a == b
        || Path::new(a)
            .canonicalize()
            .is_ok_and(|p| Path::new(b).canonicalize().is_ok_and(|q| p == q))
}

fn state(record: &Value) -> String {
    let status = &record["status"];
    match (hc::status_word(status).as_str(), status["kind"].as_str()) {
        (Some("blocked"), Some("permission")) => "waiting_permission",
        (Some("blocked"), Some("auth")) => "waiting_auth",
        (Some("blocked"), Some("question")) => "waiting_input",
        (Some(s), _) => s,
        _ => "running",
    }
    .into()
}
fn agent_matches(record: &Value, t: &Target) -> bool {
    // Never type into a shell that replaced a kept terminal after a loss.
    let name = &t.member.agent;
    #[cfg(windows)]
    if matches!(name.as_str(), "claude" | "codex") {
        let selected = if t.member.cli.is_empty() {
            agent_path(name)
        } else {
            Some(t.member.cli.clone())
        };
        if let Some(path) = selected
            && !super::executable(Path::new(&path))
        {
            // A Node process alone never establishes identity. Verify its entry script
            // too, and fail closed if the selected npm installation changed or vanished.
            let Ok(prefix) = launcher(name, Path::new(&path)) else {
                return false;
            };
            let matches = |argv: &Value| {
                prefix.iter().enumerate().all(|(i, expected)| {
                    argv[i]
                        .as_str()
                        .is_some_and(|s| Path::new(s).is_absolute() && same_dir(s, expected))
                })
            };
            return matches(&record["argv"]) || (t.bound && matches(&record["foreground"]["argv"]));
        }
    }
    let binary = |s: &str| {
        Path::new(s)
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| {
                s.eq_ignore_ascii_case(name) || (name == "claude" && s == "claude-code")
            })
            || (!t.member.cli.is_empty() && s == t.member.cli)
            || agent_path(name).is_some_and(|configured| configured == s)
    };
    if record["argv"][0].as_str().is_some_and(|s| {
        if !t.member.cli.is_empty() && Path::new(s).is_absolute() {
            same_dir(s, &t.member.cli)
        } else {
            binary(s)
        }
    }) {
        return true;
    }
    // Manually associated tabs may run under Herdr's login-shell wrapper.
    (t.bound || record["labels"]["herdr-cn.route"].as_str() == Some(&t.ownership))
        && (record["foreground"]["name"].as_str().is_some_and(binary)
            || record["foreground"]["argv"]
                .as_array()
                .is_some_and(|argv| argv.iter().take(2).filter_map(Value::as_str).any(binary)))
}
// A live PTY may still be at Codex's interactive hooks review. A startup
// message (including its submit key) must never answer that review. Only
// new launches advertise the handshake so restoring old CLIs still works.
fn awaiting_codex_tools(t: &Target, record: &Value, spool: &Path) -> bool {
    t.task == "@team"
        && t.member.agent == "codex"
        && t.permission != Permission::Inherit
        && (record["labels"]["herdr-cn.mcp"] == "ready-v1"
            || record["argv"].as_array().is_some_and(|args| {
                args.iter().filter_map(Value::as_str).any(|arg| {
                    arg.starts_with("mcp_servers.herdr_team=") && arg.contains("\"--signal-ready\"")
                })
            }))
        && !herdr_cn_runtime::mcp_ready(spool, &t.ownership)
}

pub(super) fn route_records(core: &Core, t: &Target) -> Result<Vec<Value>, String> {
    let team = t.task == "@team" && !t.bound;
    let mut query = json!({"labels":{"herdr-cn.route":t.ownership}});
    if team {
        // An older app may have rejected a valid address such as t1b after
        // Core started the CLI. Include its finished record as positive proof
        // of exit. An empty result alone never authorizes a replacement.
        query["all"] = json!(true);
    }
    let mut response = core
        .call_timeout("terminal.list", query, Duration::from_secs(3))
        .map_err(|e| format!("Core 查询中断 / Cannot query Core · {e:#}"))?;
    response["terminals"].as_array_mut().map(std::mem::take)
        .ok_or_else(|| "Core 缺少终端列表 / Invalid terminal.list".into())
}

pub(super) fn inspect(core: &Core, t: &Target) -> Result<Probe, String> {
    inspect_records(core, t, &route_records(core,t)?)
}

pub(super) fn inspect_records(core: &Core, t: &Target, list: &[Value]) -> Result<Probe, String> {
    let team = t.task == "@team" && !t.bound;
    if list.len() > 1 {
        return Ok(Probe::Missing(
            "重复的会话归属，请人工核对 / Duplicate route labels".into(),
        ));
    }
    let binding;
    let record = if let Some(item) = list.first() {
        item
    } else if team {
        return Ok(Probe::Missing(
            "未查到角色终端，无法确认是否已退出 / Cannot confirm role terminal exit".into(),
        ));
    } else if t.bound && is_local_terminal(&t.terminal) {
        let item = core
            .call("terminal.get", json!({"terminal":t.terminal}))
            .map_err(|e| e.to_string())?;
        if item["state"] != "live"
            || !agent_matches(&item, t)
            || item["labels"].get("herdr-cn.route").is_some()
            || !same_dir(item["cwd"].as_str().unwrap_or_default(), folder(&t.member))
        {
            return Ok(Probe::Missing(
                "终端已退出、已被占用或目录与成员不符 / Cannot bind terminal".into(),
            ));
        }
        binding = core
            .call(
                "terminal.label",
                json!({"terminal":t.terminal,"labels":labels(core,t,&t.session)}),
            )
            .map_err(|e| e.to_string())?;
        &binding
    } else {
        if matches!(t.member.agent.as_str(), "claude" | "codex")
            && Uuid::parse_str(&t.session).is_ok()
        {
            if is_local_terminal(&t.terminal) {
                // A lost label is not proof the old process died.
                let live = core
                    .call("terminal.list", json!({}))
                    .map_err(|e| e.to_string())?;
                let live = live["terminals"]
                    .as_array()
                    .ok_or("Invalid terminal.list")?;
                if live.iter().any(|r| r["address"] == t.terminal) {
                    return Ok(Probe::Missing(
                        "原终端仍存在但归属已变更，请人工核对 / Terminal still live with different ownership".into(),
                    ));
                }
            }
            return Ok(Probe::Resumable(Receipt {
                terminal: String::new(),
                session: t.session.clone(),
                status: "exited".into(),
            }));
        }
        return Ok(Probe::Missing(
            "进程已退出，未取得会话 ID，请核对历史后重试或转派 / Process exited without a resume ID".into(),
        ));
    };
    if !belongs(record, t, core) || !agent_matches(record, t) {
        return Ok(Probe::Missing(
            "会话归属或 Agent 不符，已停止投递 / Session identity mismatch".into(),
        ));
    }
    let session = record["labels"]["herdr-cn.session"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&t.session);
    if (!t.session.is_empty() && session != t.session)
        || (team && !session.is_empty() && Uuid::parse_str(session).is_err())
    {
        return Ok(Probe::Missing("会话标识冲突 / Session ID mismatch".into()));
    }
    if team && t.member.agent == "codex" && let Err(error) = codex_session::reported(record, session) {
        return Ok(Probe::Missing(error.into()));
    }
    // Core may recover a kept terminal after a signal. Only ordinary exits
    // and kills are final, even when --keep was enabled.
    if team
        && record["state"] == "finished"
        && matches!(record["reason"].as_str(), Some("exited" | "killed"))
    {
        return Ok(Probe::Resumable(Receipt {
            terminal: record["address"].as_str().unwrap().to_owned(),
            session: session.into(),
            status: "exited".into(),
        }));
    }
    if record["state"] != "live" {
        return Ok(Probe::Missing(
            "请核对终端状态 / Check terminal state".into(),
        ));
    }
    if let Err(e) = directory(&t.member, false) {
        return Ok(Probe::Missing(e));
    }
    Ok(Probe::Live(Receipt {
        terminal: record["address"].as_str().unwrap().to_owned(),
        session: session.into(),
        // With opaque CLI launchers Core can verify the process but has no
        // busy/idle signal. Do not turn a missing signal into a guessed state.
        status: if awaiting_codex_tools(t, record, &crate::mods::app_dir().join("mission/spool")) {
            "waiting_startup".into()
        } else if team && record["status"].is_null() {
            "unreported".into()
        } else {
            state(record)
        },
    }))
}

pub(super) fn check_settings(t: &Target) -> Result<(), String> {
    check_standby_args(&t.member)
        .and_then(|()| role_settings::apply(t, &mut Vec::new(), &mut json!({})))
        .map(|_| ())
        .map_err(|e| format!("@{} · {e}", t.member.id))
}

// Check history and launch arguments before consenting to a terminal stop.
// The current process is expected to own this UUID. launch() rechecks both
// the saved transcript and exclusive use after Core has confirmed its exit.
pub(super) fn check_restart(t: &Target, permission: Permission) -> Result<(), String> {
    let agent = &t.member.agent;
    let (_, home) = super::sources::profile(agent)?;
    let cwd = Path::new(folder(&t.member));
    if !herdr_cn_runtime::native::check_session(agent, &home, cwd, &t.session)
        .is_ok_and(|item| item.is_some())
    {
        return Err("未找到当前目录的原会话历史，已保留终端。首次对话保存后再试 / No saved session history in this folder. Terminal kept. Retry after the session is saved.".into());
    }
    if permission != Permission::Inherit && !reporter()?.is_file() {
        return Err("缺少随包小队通信程序 / Missing bundled team helper".into());
    }
    let mut next = t.clone();
    next.permission = permission;
    next.terminal.clear();
    next.source = Some(herdr_cn_runtime::SessionSource {
        mode: SourceMode::Resume,
        id: std::mem::take(&mut next.session),
    });
    command_with_env(
        &next,
        Launch::Standby {
            key: "",
            spool: &crate::mods::app_dir().join("mission/spool"),
        },
        &mut json!({}),
    )?;
    Ok(())
}

fn claude_team_name(t: &Target, argv: &mut Vec<String>, untitled: bool) {
    // Claude persists --name even on --resume, including permission changes.
    // A role's explicit default must not replace the existing session title.
    let name_arg =
        |arg: &str| arg == "--name" || arg.starts_with("--name=") || arg.starts_with("-n");
    if t.member.args.iter().any(|arg| name_arg(arg)) {
        if !untitled {
            let mut skip_value = false;
            argv.retain(|arg| {
                let skip = skip_value || name_arg(arg);
                skip_value = arg == "--name" || arg == "-n";
                !skip
            });
        }
        return;
    }
    let team = t.team_name.trim();
    if untitled && !team.is_empty() {
        let role = t.member.display_name.trim();
        let role = if role.is_empty() { &t.member.id } else { role };
        let title = format!("cc_{team}_{role}").replace(char::is_control, " ");
        argv.extend(["--name".into(), title]);
    }
}

fn launch(core: &Core, t: &Target, mode: Launch<'_>) -> Result<Receipt, DeliveryError> {
    let mut env = hc::terminal_env(None).map_err(Failed)?;
    let (mut argv, session) = command_with_env(t, mode, &mut env).map_err(Failed)?;
    let new = !matches!(mode, Launch::Resume);
    if new {
        // Never recreate a route if the write succeeded but its receipt was lost.
        let existing = core
            .call(
                "terminal.list",
                json!({"labels":{"herdr-cn.route":t.ownership},"all":true}),
            )
            .map_err(|e| Retry(e.to_string()))?;
        if !existing["terminals"]
            .as_array()
            .is_some_and(|r| r.is_empty())
        {
            return Err(Uncertain(
                "已发现同一路由的终端，请核对会话 / Route already exists".into(),
            ));
        }
    }
    let untitled = if let Some(source) = &t.source {
        super::sources::verify(
            core,
            &t.member.agent,
            Path::new(folder(&t.member)),
            source,
            &mut env,
        )
        .map_err(Failed)?
    } else {
        true
    };
    directory(&t.member, new).map_err(Failed)?;
    if let Launch::Standby { key, spool } = mode {
        if t.task == "@team" && !t.bound && t.member.agent == "codex" && t.source.is_none() {
            let (var, home) = super::sources::profile("codex").map_err(Failed)?;
            env[var] = json!(home);
        }
        if t.task == "@team" && !t.bound && t.member.agent == "claude" {
            // Core can outlive the desktop. Keep new roles in the same
            // explicitly selected profile as discovery and --resume.
            if t.source.is_none() && std::env::var_os("CLAUDE_CONFIG_DIR").is_some() {
                let (var, home) = super::sources::profile("claude").map_err(Failed)?;
                env[var] = json!(home);
            }
            claude_team_name(t, &mut argv, untitled);
        }
        let report = reporter().map_err(Failed)?;
        if t.permission != Permission::Inherit && !report.is_file() {
            return Err(Failed(
                "缺少随包小队通信程序 / Missing bundled team helper".into(),
            ));
        }
        // Direct terminal conversations can reply without an earlier message.
        // Never put a prompt on argv or write to the PTY at initialization.
        env["HERDR_CN_REPORT"] = json!(report);
        env["HERDR_CN_SPOOL"] = json!(spool);
        env["HERDR_CN_MESSAGE"] = json!(key);
        env["HERDR_CN_ROUTE"] = json!(t.ownership);
        env["HERDR_CN_MEMBER"] = json!(t.member.id);
        env["HERDR_CN_ROLE"] = json!(t.member.role);
        if t.permission != Permission::Inherit {
            env["HERDR_CN_TEAM"] = json!(t.mission);
            env["HERDR_CN_AGENT"] = json!(t.member.agent);
        }
    }
    let mut tags = labels(core, t, &session);
    let wait_for_tools = matches!(mode, Launch::Standby { .. })
        && t.member.agent == "codex"
        && t.permission != Permission::Inherit;
    if wait_for_tools {
        tags["herdr-cn.mcp"] = json!("ready-v1");
    }
    let request = json!({"argv":argv,"cwd":folder(&t.member),"labels":tags,
        "keep":false,"no_parent":true,"env":env});
    let result = core
        .call("terminal.run", request)
        .map_err(|e| {
            // A spawn error can include portions of the original RPC.
            let detail = if t.member.args.iter().any(|a| a.starts_with("--settings")) {
                String::new()
            } else {
                format!(" · {e:#}")
            };
            match hc::error_kind(&e) {
                Some("spawn_failed" | "invalid_params" | "denied") => Failed(format!(
                    "无法启动 {} / Agent launch failed{detail}",
                    t.member.agent
                )),
                _ => Uncertain(format!("启动结果不确定 / Launch unconfirmed{detail}")),
            }
        })?;
    let terminal = result["address"]
        .as_str()
        .filter(|s| is_local_terminal(s))
        .ok_or_else(|| Uncertain("Core 未返回本机终端 / No terminal address".into()))?;
    if t.task == "@team"
        && (result["state"] != "live"
            || !belongs(&result, t, core)
            || !agent_matches(&result, t)
            || result["labels"]["herdr-cn.session"]
                .as_str()
                .unwrap_or_default()
                != session)
    {
        return Err(Uncertain(
            "角色终端归属待核对 / Unconfirmed role terminal identity".into(),
        ));
    }
    Ok(Receipt {
        terminal: terminal.into(),
        session,
        status: if wait_for_tools {
            "waiting_startup".into()
        } else {
            state(&result)
        },
    })
}
fn send_receipt(
    t: &Target,
    mut receipt: Receipt,
    result: &Value,
) -> Result<Receipt, DeliveryError> {
    if result["started"] == true {
        receipt.status = "working".into();
    } else if cfg!(windows) && t.task == "@team" && t.member.agent == "codex" {
        // A write might have reached the editor, or a turn may start late.
        // Neither sending another Enter nor repeating the paste is safe.
        return Err(UnconfirmedStart(
            "未确认 Codex 开始处理。请打开终端，检查是否在等待 Windows 沙盒设置或目录信任，再核对输入框和回复，勿重复发送 / Codex start unconfirmed. Check Windows sandbox setup, folder trust, draft and replies in the terminal before sending again".into(),
        ));
    }
    Ok(receipt)
}

impl Transport for Local {
    fn initialize(
        &mut self,
        t: &Target,
        key: &str,
        spool: &Path,
    ) -> Result<Receipt, DeliveryError> {
        if t.task != "@team" || !t.terminal.is_empty() || !t.session.is_empty() || t.bound {
            return Err(Failed(
                "需要新的角色路由 / Expected a fresh role route".into(),
            ));
        }
        let core = connection().map_err(Retry)?;
        launch(&core, t, Launch::Standby { key, spool })
    }
    fn probe(&mut self, t: &Target) -> Result<Probe, String> {
        let core = connection()?;
        if t.task == "@team" && !t.bound && t.member.agent == "codex" && t.session.is_empty() {
            let (_, home) = super::sources::profile("codex")?;
            return codex_session::probe(&core, t, &home);
        }
        inspect(&core, t)
    }
    fn deliver(&mut self, t: &Target, prompt: &str) -> Result<Receipt, DeliveryError> {
        let core = connection().map_err(Retry)?;
        if t.terminal.is_empty() {
            return launch(&core, t, Launch::Message(prompt));
        }
        let receipt = match inspect(&core, t).map_err(Retry)? {
            Probe::Live(r) => r,
            Probe::Missing(e) => return Err(Failed(e)),
            Probe::Resumable(_) => {
                return Err(Failed(
                    "请先恢复原会话 / Reconnect the session first".into(),
                ));
            }
        };
        if receipt.status == "waiting_startup" {
            return Err(WaitingForTools);
        }
        if matches!(
            receipt.status.as_str(),
            "blocked" | "waiting_permission" | "waiting_input" | "waiting_auth" | "error"
        ) {
            return Err(Retry(
                "请在终端处理授权或输入请求 / Resolve the terminal prompt first".into(),
            ));
        }
        let result = core
            .call_timeout(
                "terminal.send",
                json!({"terminal":receipt.terminal,"text":prompt,"force":false}),
                Duration::from_secs(68),
            )
            .map_err(|e| match hc::error_kind(&e) {
                Some("blocked" | "status_mismatch") => {
                    Retry(format!("等待终端输入 / Waiting for input · {e:#}"))
                }
                Some("not_found" | "finished" | "invalid_params" | "denied") => {
                    Failed(format!("无法投递 / Delivery refused · {e:#}"))
                }
                _ => Uncertain(format!(
                    "未收到写入回执，请核对终端 / Check terminal before retry · {e:#}"
                )),
            })?;
        send_receipt(t, receipt, &result)
    }
    fn native_command(&mut self, t: &Target, command: &str) -> Result<Receipt, DeliveryError> {
        // Slash commands are input to the existing CLI, never a shell line or
        // an initialization prompt. A local command need not start a model turn.
        if !matches!(command, "/compact" | "/status")
            || !matches!(t.member.agent.as_str(), "claude" | "codex")
            || t.task != "@team" || t.bound || !is_local_terminal(&t.terminal) {
            return Err(Failed("不支持该命令 / Invalid CLI command".into()));
        }
        let core = connection().map_err(Failed)?;
        let Probe::Live(mut receipt) = inspect(&core, t).map_err(Failed)? else {
            return Err(Failed("角色已离线 / Role offline".into()));
        };
        if receipt.terminal != t.terminal || !matches!(receipt.status.as_str(), "idle" | "done") {
            return Err(Failed("请等待角色空闲 / Wait for the role to be idle".into()));
        }
        let mut args = json!({"terminal":t.terminal, "text":command, "force":false});
        // 0.1.23 exposes only idle and working as conditional send values.
        if receipt.status == "idle" {
            args["if"] = json!("idle");
        }
        let reply = core.call_timeout("terminal.send", args, Duration::from_secs(68))
            .map_err(|e| match hc::error_kind(&e) {
                Some("blocked" | "status_mismatch" | "not_found" | "finished" | "invalid_params" | "denied") =>
                    Failed("命令未发送，请核对终端 / Command not sent. Check the terminal".into()),
                _ => Uncertain("未收到回执，请检查原终端 / Unconfirmed command. Inspect the terminal".into()),
            })?;
        if reply["started"] == true { receipt.status = "working".into(); }
        Ok(receipt)
    }
    fn reconnect(&mut self, t: &Target) -> Result<Receipt, String> {
        let core = connection()?;
        match inspect(&core, t)? {
            Probe::Live(r) => Ok(r),
            Probe::Missing(e) => Err(e),
            Probe::Resumable(_) => launch(&core, t, Launch::Resume)
                .map_err(|e| format!("恢复失败 / Resume failed · {e:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn team_core(mut rpc: impl FnMut(Value) -> Value + Send + 'static) -> Arc<Core> {
        let mut core = hc::with_test_rpc(move |req| Some(Ok(rpc(req))));
        Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"local"}});
        core
    }
    fn target() -> Target {
        let bin = std::env::current_exe().unwrap();
        Target {
            mission: "m".into(),
            team_name: "示例小队".into(),
            permission: Permission::Inherit,
            task: "a".into(),
            ownership: "route".into(),
            session: Uuid::new_v4().to_string(),
            source: None,
            terminal: "t1".into(),
            bound: false,
            member: serde_json::from_value(json!({"id":"dev","agent":"codex",
            "cwd":bin.parent().unwrap(),"cli":bin}))
            .unwrap(),
        }
    }
    #[test]
    fn role_settings_merge_once_without_exposing_api_credentials() {
        let tmp = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("配置 文件.json");
        let mut t = target();
        t.task = "@team".into();
        t.member.agent = "claude".into();
        t.member.cwd = tmp.to_string_lossy().into_owned();
        t.member.args = vec!["--settings".into(), "配置 文件.json".into(), "--verbose".into()];
        let launch = Launch::Standby { key: "init", spool: &tmp };
        std::fs::write(&file, json!({"env":{"ANTHROPIC_AUTH_TOKEN":"test-secret"},
            "model":"sonnet","effortLevel":"high"}).to_string()).unwrap();
        for permission in [Permission::Inherit, Permission::Collaboration, Permission::Full] {
            t.permission = permission;
            let mut env = json!({"TERM":"original"});
            let (args, _) = command_with_env(&t, launch, &mut env).unwrap();
            assert_eq!(args.iter().filter(|a| *a == "--settings").count(), 1);
            assert!(args.iter().all(|a| !a.contains("test-secret")));
            assert_eq!(env["TERM"], "original");
            assert!(args.iter().any(|a| a == "--verbose"));
            let settings = &args[args.iter().position(|a| a == "--settings").unwrap()+1];
            if permission == Permission::Inherit {
                assert_eq!(Path::new(settings), file);
            } else {
                let doc: Value = serde_json::from_str(settings).unwrap();
                assert_eq!(doc["model"], "sonnet");
                assert_eq!(doc["effortLevel"], "high");
                assert!(doc["hooks"]["PermissionRequest"].is_array());
                assert_eq!(env["ANTHROPIC_AUTH_TOKEN"], "test-secret");
                assert!(doc.get("env").is_none());
            }
        }
        for invalid in [
            json!({"env":{"NODE_OPTIONS":"test-secret"}}),
            json!({"hooks":{"PreToolUse":"test-secret"}}),
            json!({"permissions":{"defaultMode":"bypassPermissions"}}),
        ] {
            std::fs::write(&file, invalid.to_string()).unwrap();
            assert!(!command(&t, launch).unwrap_err().contains("test-secret"));
        }
        std::fs::remove_dir_all(&tmp).unwrap();
        assert!(command(&t, launch).is_err());
    }

    #[test]
    fn team_access_is_scoped_to_stdio_tools_and_reviewable_hooks_until_full_consent() {
        for agent in ["claude", "codex"] {
            let mut t = target();
            t.task = "@team".into();
            t.member.agent = agent.into();
            let path = Path::new(&t.member.cwd).join("项目 ' 测试").join("spool");
            let launch = Launch::Standby {
                key: "init",
                spool: &path,
            };
            let (args, _) = command(&t, launch).unwrap();
            assert!(!args.iter().any(|s| s.contains("herdr_team")));
            assert!(
                !args
                    .iter()
                    .any(|s| s.contains("PermissionRequest") || s == "--settings")
            );
            for permission in [Permission::Collaboration, Permission::Full] {
                t.permission = permission;
                let (args, _) = command(&t, launch).unwrap();
                let full = permission == Permission::Full;
                let mut expected = json!(["--mcp", path, t.mission, t.ownership, t.member.id]);
                if agent == "codex" {
                    expected
                        .as_array_mut()
                        .unwrap()
                        .push(json!("--signal-ready"));
                }
                if agent == "claude" {
                    let config: Value = serde_json::from_str(
                        &args[args.iter().position(|a| a == "--mcp-config").unwrap() + 1],
                    )
                    .unwrap();
                    assert_eq!(config["mcpServers"]["herdr_team"]["args"], expected);
                    assert_eq!(
                        config["mcpServers"]["herdr_team"]["command"],
                        json!(reporter().unwrap())
                    );
                    assert!(args.windows(6).any(|p| p
                        == [
                            "--allowedTools",
                            "mcp__herdr_team__send_message",
                            "mcp__herdr_team__ask_user",
                            "mcp__herdr_team__list_roles",
                            "mcp__herdr_team__update_role",
                            "--settings"
                        ]));
                    let settings: Value = serde_json::from_str(
                        &args[args.iter().position(|s| s == "--settings").unwrap() + 1],
                    )
                    .unwrap();
                    assert_eq!(
                        settings["hooks"]["PreToolUse"][0]["matcher"],
                        "^AskUserQuestion$"
                    );
                    for event in ["PermissionRequest", "PreToolUse"] {
                        let hook = &settings["hooks"][event][0]["hooks"][0];
                        assert_eq!(hook["command"], json!(reporter().unwrap()));
                        assert_eq!(hook["args"], json!(["--hook", "claude"]));
                        assert!(hook["timeout"].as_u64().unwrap() > 90);
                    }
                    assert_eq!(
                        args.iter().any(|a| a == "--dangerously-skip-permissions"),
                        full
                    );
                } else {
                    let config = args
                        .iter()
                        .find(|s| s.starts_with("mcp_servers.herdr_team="))
                        .unwrap();
                    assert!(config.contains(&format!("args={expected},")));
                    assert!(config.contains(r#"enabled_tools=["send_message","ask_user","list_roles","update_role"]"#));
                    assert!(config.contains(r#"send_message={approval_mode="approve"}"#));
                    assert!(config.contains(r#"ask_user={approval_mode="approve"}"#));
                    // A path containing e.g. Windows delayed expansion marks
                    // intentionally leaves approvals in the native terminal.
                    let hook = args
                        .windows(2)
                        .find(|p| p[0] == "-c" && p[1].starts_with("hooks.PermissionRequest="));
                    assert_eq!(
                        hook.map(|p| p[1].as_str()),
                        codex_hook(&reporter().unwrap()).as_deref()
                    );
                    assert!(!args.iter().any(|s| s.contains("hook_trust")));
                    assert_eq!(
                        args.iter()
                            .any(|a| a == "--dangerously-bypass-approvals-and-sandbox"),
                        full
                    );
                }
                assert_eq!(
                    args.iter()
                        .filter(|a| a.starts_with("--dangerously-"))
                        .count(),
                    usize::from(full)
                );
                assert!(command(&t, Launch::Message("x")).is_err());
                assert!(command(&t, Launch::Resume).is_err());
            }
        }
    }

    #[test]
    fn codex_hook_quotes_only_the_absolute_helper_path() {
        assert!(codex_hook(Path::new("herdr-cn-report")).is_none());
        #[cfg(windows)]
        {
            let helper = Path::new(r"C:\Program Files\小队\herdr-cn-report.exe");
            let hook = codex_hook(helper).unwrap();
            assert!(
                hook.contains(&json!(format!("\"{}\" --hook codex", helper.display())).to_string())
            );
            for path in [
                r"C:\%tmp%\herdr-cn-report.exe",
                r"C:\!var!\herdr-cn-report.exe",
            ] {
                assert!(codex_hook(Path::new(path)).is_none());
            }
        }
        #[cfg(not(windows))]
        {
            let helper = Path::new("/opt/a'b $tmp/herdr-cn-report");
            let hook = codex_hook(helper).unwrap();
            assert!(
                hook.contains(
                    &json!(r"'/opt/a'\''b $tmp/herdr-cn-report' --hook codex").to_string()
                )
            );
        }
    }

    #[test]
    fn template_arguments_cannot_replace_the_team_tool_or_grant_bypass() {
        let mut t = target();
        t.task = "@team".into();
        t.permission = Permission::Collaboration;
        for (agent, args) in [
            ("codex", vec!["--dangerously-bypass-approvals-and-sandbox"]),
            ("codex", vec!["--sandbox=danger-full-access"]),
            ("codex", vec!["-a", "never"]),
            (
                "codex",
                vec!["--config=mcp_servers.herdr_team.command='other'"],
            ),
            ("codex", vec!["-c", "approval_policy='never'"]),
            ("codex", vec!["-c", "hooks.PermissionRequest=[]"]),
            ("codex", vec!["-c", "bypass_hook_trust=true"]),
            ("codex", vec!["--bypass-hook-trust"]),
            ("claude", vec!["--permission-mode", "bypassPermissions"]),
            ("claude", vec!["--allowedTools=PowerShell"]),
            ("claude", vec!["--mcp-config=other"]),
            ("claude", vec!["--dangerously-skip-permissions"]),
        ] {
            t.member.agent = agent.into();
            t.member.args = args.into_iter().map(String::from).collect();
            assert!(
                command(
                    &t,
                    Launch::Standby {
                        key: "new",
                        spool: Path::new("spool")
                    }
                )
                .is_err()
            );
        }
    }
    #[test]
    fn native_role_source_uses_exact_resume_or_fork_without_a_startup_prompt() {
        for agent in ["claude", "codex"] {
            for mode in [SourceMode::Resume, SourceMode::Fork] {
                let mut t = target();
                t.task = "@team".into();
                t.terminal.clear();
                t.session.clear();
                t.member.agent = agent.into();
                let id = Uuid::new_v4().to_string();
                t.source = Some(herdr_cn_runtime::SessionSource {
                    mode,
                    id: id.clone(),
                });
                let launch = Launch::Standby {
                    key: "native",
                    spool: Path::new("spool"),
                };
                let (args, session) = command(&t, launch).unwrap();
                let flag = if agent == "claude" {
                    "--resume"
                } else if mode == SourceMode::Resume {
                    "resume"
                } else {
                    "fork"
                };
                assert!(args.windows(2).any(|pair| pair[0] == flag && pair[1] == id));
                if mode == SourceMode::Resume {
                    assert_eq!(session, id);
                    assert_eq!(args.last(), Some(&id));
                } else if agent == "claude" {
                    assert_ne!(session, id);
                    assert!(Uuid::parse_str(&session).is_ok());
                    assert!(args.ends_with(&[
                        "--fork-session".into(),
                        "--session-id".into(),
                        session.clone()
                    ]));
                } else {
                    assert!(session.is_empty());
                    assert_eq!(args.last(), Some(&id));
                }
                let core = team_core(|_| unreachable!());
                let mut r = json!({"address":"t1","labels":labels(&core,&t,&session),"argv":args,"cwd":t.member.cwd});
                assert!(belongs(&r, &t, &core));
                r["labels"]["herdr-cn.session"] = json!(if mode == SourceMode::Fork {
                    id
                } else {
                    Uuid::new_v4().to_string()
                });
                assert!(!belongs(&r, &t, &core));
                t.member.args = vec!["--cd=elsewhere".into()];
                assert!(command(&t, launch).is_err());
                t.member.args.clear();
                t.source.as_mut().unwrap().id = "--last".into();
                assert!(command(&t, launch).is_err());
            }
        }
    }

    #[test]
    fn full_permission_restart_resumes_exactly_one_claude_session_without_a_prompt() {
        let mut t = target();
        t.task = "@team".into();
        t.member.agent = "claude".into();
        t.permission = Permission::Full;
        t.terminal.clear();
        let original = std::mem::take(&mut t.session);
        t.source = Some(herdr_cn_runtime::SessionSource {
            mode: SourceMode::Resume,
            id: original.clone(),
        });
        let (args, session) = command(
            &t,
            Launch::Standby {
                key: "test",
                spool: Path::new("spool"),
            },
        )
        .unwrap();
        assert_eq!(session, original);
        assert!(args.ends_with(&[
            "--dangerously-skip-permissions".into(),
            "--resume".into(),
            original
        ]));
        assert_eq!(args.iter().filter(|v| *v == "--resume").count(), 1);
        assert!(
            !args
                .iter()
                .any(|v| matches!(v.as_str(), "--session-id" | "--fork-session" | "--continue"))
        );
    }

    #[test]
    fn team_initialization_starts_an_interactive_terminal_with_no_message() {
        for agent in ["codex", "claude"] {
            let mut t = target();
            t.task = "@team".into();
            t.member.display_name = "研发".into();
            t.terminal.clear();
            t.session.clear();
            t.member.agent = agent.into();
            t.member.args = vec!["--model".into(), "fixture".into()];
            t.member.prompt = "Never submit this on startup".into();
            let (tx, rx) = std::sync::mpsc::channel();
            let core = team_core(move |req| {
                tx.send(req.clone()).unwrap();
                let params = &req["params"];
                match req["method"].as_str() {
                    Some("terminal.list") => json!({"terminals":[]}),
                    _ => json!({"address":"t1b","status":"idle","state":"live",
                        "argv":params["argv"],"cwd":params["cwd"],"labels":params["labels"]}),
                }
            });
            let spool = Path::new(&t.member.cwd);
            let r = launch(
                &core,
                &t,
                Launch::Standby {
                    key: "initial",
                    spool,
                },
            )
            .unwrap();
            assert_eq!(r.status, "idle");
            assert_eq!(r.terminal, "t1b");
            let requests: Vec<_> = rx.try_iter().collect();
            assert_eq!(requests.len(), 2);
            assert_eq!(requests[0]["method"], "terminal.list");
            assert_eq!(requests[1]["method"], "terminal.run");
            let params = &requests[1]["params"];
            if agent == "claude" && std::env::var_os("CLAUDE_CONFIG_DIR").is_some() {
                assert_eq!(
                    params["env"]["CLAUDE_CONFIG_DIR"],
                    json!(crate::cn::sources::profile("claude").unwrap().1)
                );
            }
            let expected = if agent == "codex" && cfg!(windows) {
                json!([
                    t.member.cli,
                    "-c",
                    "tui.disable_paste_burst=true",
                    "--model",
                    "fixture",
                    "--no-daemon"
                ])
            } else if agent == "codex" {
                json!([t.member.cli, "--model", "fixture", "--no-daemon"])
            } else {
                assert!(Uuid::parse_str(&r.session).is_ok());
                json!([
                    t.member.cli,
                    "--model",
                    "fixture",
                    "--session-id",
                    r.session,
                    "--name",
                    "cc_示例小队_研发"
                ])
            };
            assert_eq!(params["argv"], expected);
            assert_eq!(params["env"]["HERDR_CN_MEMBER"], t.member.id);
            assert_eq!(params["env"]["HERDR_CN_ROUTE"], t.ownership);
            assert_eq!(params["env"]["HERDR_CN_MESSAGE"], "initial");
            assert_eq!(params["env"]["HERDR_CN_SPOOL"], json!(spool));
            assert!(params["env"]["HTTP_PROXY"].is_string());
            assert!(params["env"]["https_proxy"].is_string());
            t.member.args.push("unintended prompt".into());
            assert!(check_standby_args(&t.member).is_err());
        }
    }
    #[test]
    fn codex_team_paste_handling_is_local_and_preserves_explicit_overrides() {
        let mut t = target();
        let (regular, _) = command(&t, Launch::Message("hello")).unwrap();
        assert_eq!(regular, [t.member.cli.as_str(), "--no-daemon", "hello"]);
        t.task = "@team".into();
        t.member.args = vec!["-c".into(), "tui.disable_paste_burst=false".into()];
        let (args, _) = command(&t, Launch::Resume).unwrap();
        let overrides: Vec<_> = args
            .iter()
            .filter(|s| s.starts_with("tui.disable_paste_burst="))
            .collect();
        assert_eq!(overrides.len(), if cfg!(windows) { 2 } else { 1 });
        assert_eq!(
            overrides.last().unwrap().as_str(),
            "tui.disable_paste_burst=false"
        );
    }
    #[test]
    fn codex_draft_is_not_a_confirmed_turn() {
        let mut t = target();
        let r = Receipt {
            terminal: t.terminal.clone(),
            session: t.session.clone(),
            status: "idle".into(),
        };
        let written = json!({"started":false});
        assert!(send_receipt(&t, r.clone(), &written).is_ok());
        t.task = "@team".into();
        let result = send_receipt(&t, r.clone(), &written);
        assert_eq!(matches!(result, Err(UnconfirmedStart(_))), cfg!(windows));
        assert_eq!(
            matches!(
                send_receipt(&t, r.clone(), &json!({})),
                Err(UnconfirmedStart(_))
            ),
            cfg!(windows)
        );
        assert_eq!(
            send_receipt(&t, r.clone(), &json!({"started":true}))
                .unwrap()
                .status,
            "working"
        );
        t.member.agent = "claude".into();
        assert!(send_receipt(&t, r, &written).is_ok());
    }
    #[test]
    fn initialization_never_replays_an_unconfirmed_launch() {
        let t = target();
        let core = hc::with_test_rpc(|req| {
            assert_eq!(req["method"], "terminal.list");
            Some(Ok(json!({"terminals":[{"address":"t7"}]})))
        });
        let mode = Launch::Standby {
            key: "initial",
            spool: Path::new(&t.member.cwd),
        };
        assert!(matches!(launch(&core, &t, mode), Err(Uncertain(_))));
    }
    #[test]
    fn codex_session_requires_matching_history_and_a_fresh_route() {
        let tmp = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let path = tmp.join("sessions/2026/01/01");
        std::fs::create_dir_all(&path).unwrap();
        let mut t = target();
        t.task = "@team".into();
        t.session.clear();
        t.member.cwd = tmp.to_string_lossy().into_owned();
        let core = team_core(|_| unreachable!());
        let id = Uuid::new_v4().to_string();
        let record = json!({"address":t.terminal,"state":"live","cwd":t.member.cwd,
            "argv":[t.member.cli],"labels":labels(&core,&t,""),"foreground":{"pid":123},
            "status":{"app":"codex","session_id":id,"state":"idle"}});
        let check = |after: Value| {
            let mut first = Some(record.clone());
            let core = team_core(move |_| json!({"terminals":[first.take().unwrap_or_else(|| after.clone())]}));
            codex_session::probe(&core, &t, &tmp).unwrap()
        };
        assert!(matches!(check(record.clone()), Probe::Live(r) if r.session.is_empty()));
        std::fs::write(path.join(format!("rollout-2026-01-01-{id}.jsonl")),
            json!({"type":"session_meta","payload":{"id":id,"cwd":tmp,"source":"cli"}}).to_string()).unwrap();
        assert!(matches!(check(record.clone()), Probe::Live(r) if r.session == id));
        let mut changed = record.clone();
        changed["foreground"]["pid"] = json!(456);
        assert!(matches!(check(changed),Probe::Live(r) if r.session.is_empty()));
        let mut conflict = record.clone();
        conflict["report"] = json!({"session_id":Uuid::new_v4().to_string()});
        assert!(matches!(check(conflict),Probe::Missing(_)));
        let mut moved = record.clone();
        moved["labels"]["herdr-cn.route"] = json!("other");
        assert!(matches!(check(moved),Probe::Missing(_)));
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn codex_startup_requires_tools_for_new_launches_only() {
        let mut t = target();
        t.task = "@team".into();
        t.permission = Permission::Collaboration;
        let spool = Path::new(&t.member.cwd).join("missing-spool");
        let legacy = json!({"argv":["codex"],"status":"idle"});
        assert!(!awaiting_codex_tools(&t, &legacy, &spool));
        let mut guarded = legacy;
        guarded["labels"] = json!({"herdr-cn.mcp":"ready-v1"});
        assert!(awaiting_codex_tools(&t, &guarded, &spool));
        guarded["labels"] = Value::Null;
        guarded["argv"] = json!([
            "codex",
            "-c",
            "mcp_servers.herdr_team={args=[\"--mcp\",\"--signal-ready\"]}"
        ]);
        assert!(awaiting_codex_tools(&t, &guarded, &spool));
        t.permission = Permission::Inherit;
        assert!(!awaiting_codex_tools(&t, &guarded, &spool));
    }

    #[test]
    fn team_probe_recovers_a_letter_address_and_requires_a_verified_exit() {
        let mut t = target();
        t.task = "@team".into();
        t.terminal.clear();
        t.session.clear();
        let mut record = json!({"address":"t1b","state":"live","cwd":t.member.cwd,
            "argv":[t.member.cli],"labels":{"herdr-cn.agent":"codex","herdr-cn.member":"dev",
            "herdr-cn.task":"@team","herdr-cn.route":"route","herdr-cn.core":"local","herdr-cn.mission":"m"}});
        let check = |t: &Target, records: Value| {
            let core = team_core(move |req| {
                assert_eq!(req["method"], "terminal.list");
                assert_eq!(req["params"]["all"], true);
                assert_eq!(req["params"]["labels"]["herdr-cn.route"], "route");
                json!({"terminals":records})
            });
            inspect(&core, t).unwrap()
        };
        assert!(matches!(check(&t, json!([record])), Probe::Live(r) if r.terminal == "t1b"));
        record["status"] = Value::Null;
        assert!(matches!(check(&t, json!([record])), Probe::Live(r) if r.status == "unreported"));
        record["status"] = json!("working");
        assert!(matches!(check(&t, json!([record])), Probe::Live(r) if r.status == "working"));
        assert!(matches!(check(&t, json!([])), Probe::Missing(_)));
        assert!(matches!(
            check(&t, json!([record, record])),
            Probe::Missing(_)
        ));
        record["state"] = json!("finished");
        for reason in [
            "lost",
            "holder_lost",
            "signaled",
            "server_stop",
            "host_shutdown",
            "spawn_pending",
        ] {
            record["reason"] = json!(reason);
            assert!(matches!(check(&t, json!([record])), Probe::Missing(_)));
        }
        for reason in ["exited", "killed"] {
            record["reason"] = json!(reason);
            assert!(matches!(check(&t, json!([record])), Probe::Resumable(r)
                if r.terminal == "t1b" && r.status == "exited" && r.session.is_empty()));
        }
        for field in ["core", "member", "mission", "agent", "route", "task"] {
            let mut changed = record.clone();
            changed["labels"][format!("herdr-cn.{field}")] = json!("wrong");
            assert!(matches!(check(&t, json!([changed])), Probe::Missing(_)));
        }
        t.terminal = "t1c".into();
        assert!(matches!(check(&t, json!([record])), Probe::Missing(_)));
        t.terminal.clear();
        record["address"] = json!("remote/t1b");
        assert!(matches!(check(&t, json!([record])), Probe::Missing(_)));
    }
    #[test]
    fn claude_team_titles_respect_supplied_names_and_preserve_existing_sessions() {
        let mut t = target();
        t.task = "@team".into();
        t.member.agent = "claude".into();
        t.team_name = "团队 A".into();
        t.member.display_name = "代码 审查".into();
        t.terminal.clear();
        t.source = Some(herdr_cn_runtime::SessionSource {
            mode: SourceMode::Resume,
            id: std::mem::take(&mut t.session),
        });
        let standby = Launch::Standby {
            key: "test",
            spool: Path::new("spool"),
        };
        let prepare = |t: &Target, untitled| {
            let (mut argv, _) = command(t, standby).unwrap();
            claude_team_name(t, &mut argv, untitled);
            argv
        };
        let base = prepare(&t, false);
        assert_eq!(base.len(), 3);
        assert_eq!(base[1], "--resume");
        assert_eq!(base[2], t.source.as_ref().unwrap().id);
        assert!(prepare(&t, true).ends_with(&["--name".into(), "cc_团队 A_代码 审查".into()]));
        t.member.display_name.clear();
        assert!(prepare(&t, true).ends_with(&["--name".into(), "cc_团队 A_dev".into()]));
        for options in [
            vec!["--name", "自定义 名称"],
            vec!["-n", "自定义 名称"],
            vec!["--name=自定义 名称"],
            vec!["-n自定义"],
        ] {
            t.member.args = options.into_iter().map(String::from).collect();
            assert_eq!(prepare(&t, false), base);
            let titled = prepare(&t, true);
            assert_eq!(&titled[1..titled.len() - 2], &t.member.args);
        }
        t.member.args = vec!["--name".into()];
        assert!(command(&t, standby).is_err());
        t.member.args.clear();
        t.source.as_mut().unwrap().mode = SourceMode::Fork;
        assert!(!prepare(&t, false).iter().any(|arg| arg == "--name"));
        assert!(prepare(&t, true).ends_with(&["--name".into(), "cc_团队 A_dev".into()]));
        t.team_name.clear();
        assert!(!prepare(&t, true).iter().any(|arg| arg == "--name"));
    }

    #[test]
    fn team_claude_cannot_recover_from_a_missing_or_conflicting_session_label() {
        let mut t = target();
        t.task = "@team".into();
        t.member.agent = "claude".into();
        let core = team_core(|_| unreachable!());
        let session = t.session.clone();
        let mut record = json!({"address":t.terminal,"cwd":t.member.cwd,
            "argv":[t.member.cli,"--session-id",session],"labels":labels(&core,&t,&session)});
        assert!(belongs(&record, &t, &core));
        record["labels"]["herdr-cn.session"] = Value::Null;
        assert!(!belongs(&record, &t, &core));
        t.session.clear();
        assert!(!belongs(&record, &t, &core));
        record["labels"]["herdr-cn.session"] = json!(Uuid::new_v4().to_string());
        assert!(!belongs(&record, &t, &core));
        record["labels"]["herdr-cn.session"] = json!(session);
        assert!(belongs(&record, &t, &core));
        t.session = Uuid::new_v4().to_string();
        assert!(!belongs(&record, &t, &core));
    }
    #[test]
    fn resumed_cli_uses_the_same_proxy_environment_as_new_terminals() {
        let t = target();
        let core = hc::with_test_rpc(|req| {
            assert_eq!(req["method"], "terminal.run");
            let env = &req["params"]["env"];
            for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
                assert!(env[key].is_string());
                assert_eq!(env[key], env[key.to_ascii_lowercase()]);
            }
            Some(Ok(json!({"address":"t8","status":"idle"})))
        });
        let resumed = launch(&core, &t, Launch::Resume).unwrap();
        assert_eq!(resumed.terminal, "t8");
        assert_eq!(resumed.session, t.session);
    }
    #[test]
    fn resume_does_not_reissue_a_prompt() {
        for agent in ["claude", "codex"] {
            let mut t = target();
            t.member.agent = agent.into();
            let original = command(&t, Launch::Message("original assignment")).unwrap();
            assert_eq!(original.0.last().unwrap(), "original assignment");
            t.session = original.1;
            let resumed = command(&t, Launch::Resume).unwrap().0;
            assert_eq!(resumed.last(), Some(&t.session));
            assert!(resumed.contains(&if agent == "codex" {
                "resume".into()
            } else {
                "--resume".into()
            }));
            assert!(!resumed.iter().any(|s| s.contains("assignment")));
        }
    }
    #[test]
    fn refuses_wrong_route_shell_fallback_and_remote_addresses() {
        for (key, value) in [
            ("address", json!("remote/t1")),
            ("cwd", json!("/wrong")),
            ("argv", json!(["sh"])),
            ("labels", json!({})),
        ] {
            let t = target();
            let labels = labels(&hc::offline(), &t, &t.session);
            let mut rec = json!({"address":"t1","cwd":t.member.cwd,"labels":labels,"argv":[t.member.cli],"state":"live"});
            rec[key] = value;
            let core = hc::with_test_rpc(move |req| {
                assert_eq!(req["method"], "terminal.list");
                Some(Ok(json!({"terminals":[rec]})))
            });
            assert!(matches!(inspect(&core, &t), Ok(Probe::Missing(_))), "{key}");
        }
    }
    #[test]
    fn structured_status_does_not_stand_for_task_completion() {
        assert_eq!(
            state(&json!({"status":{"state":"blocked","kind":"permission"}})),
            "waiting_permission"
        );
        assert_eq!(
            state(&json!({"status":{"state":"blocked","kind":"question"}})),
            "waiting_input"
        );
        assert_eq!(
            state(&json!({"status":{"state":"blocked","kind":"auth"}})),
            "waiting_auth"
        );
        assert_eq!(state(&json!({"title":"Done","screen":"已完成"})), "running");
    }
    #[test]
    fn stripped_route_never_rebinds_a_recycled_address() {
        let t = target();
        let core = hc::with_test_rpc(move |req| {
            assert_eq!(req["method"], "terminal.list");
            if req["params"]["labels"].is_object() {
                Some(Ok(json!({"terminals":[]})))
            } else {
                Some(Ok(json!({"terminals":[{"address":"t1","state":"live"}]})))
            }
        });
        assert!(matches!(inspect(&core, &t), Ok(Probe::Missing(_))));
    }
    #[test]
    fn user_args_cannot_override_session_identity() {
        let mut t = target();
        t.member.args = vec!["resume".into(), "wrong".into()];
        assert!(command(&t, Launch::Resume).is_err());
        t.member.agent = "claude".into();
        t.member.args = vec!["--session-id=another".into()];
        assert!(command(&t, Launch::Message("task")).is_err());
    }
    #[test]
    fn missing_cli_is_a_configuration_failure() {
        let mut t = target();
        t.member.cli = "/missing/herdr-cn-invalid".into();
        assert!(
            command(&t, Launch::Message("task"))
                .unwrap_err()
                .contains("CLI")
        );
    }

    #[cfg(windows)]
    #[test]
    fn npm_arguments_and_identity_survive_resume_without_replaying_the_prompt() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("编队 test {}", Uuid::new_v4()));
        let package = root.join("node_modules/@openai/codex");
        fs::create_dir_all(package.join("bin")).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"@openai/codex","bin":{"codex":"bin/codex.js"}}"#,
        )
        .unwrap();
        let entry = package.join("bin/codex.js");
        fs::write(&entry, "").unwrap();
        let node = root.join("node.exe");
        fs::write(&node, "").unwrap();
        let mut t = target();
        let prompt = "中文\n& echo %PATH% | \"hello\"";
        for file in ["codex.cmd", "codex.ps1", "codex"] {
            let shim = root.join(file);
            fs::write(&shim, "never evaluate this").unwrap();
            t.member.cli = shim.to_str().unwrap().into();
            let (argv, _) = command(&t, Launch::Message(prompt)).unwrap();
            assert_eq!(Path::new(&argv[0]), node);
            assert_eq!(Path::new(&argv[1]), entry);
            assert_eq!(&argv[2..], ["--no-daemon", prompt]);
            assert!(agent_matches(&json!({"argv":argv}), &t));
            assert!(!agent_matches(&json!({"argv":[node]}), &t));
            assert!(!agent_matches(&json!({"argv":[node, "other.js"]}), &t));
            let resumed = command(&t, Launch::Resume).unwrap().0;
            assert_eq!(&resumed[..3], &argv[..3]);
            assert_eq!(resumed[3], "resume");
            assert_eq!(resumed[4], t.session);
            assert_eq!(resumed.len(), 5);
        }
        let native = package.join(
            "node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe",
        );
        fs::create_dir_all(native.parent().unwrap()).unwrap();
        fs::write(&native, "").unwrap();
        let argv = command(&t, Launch::Message(prompt)).unwrap().0;
        assert_eq!(Path::new(&argv[0]), native);
        assert!(agent_matches(&json!({"argv":argv}), &t));
        assert!(!agent_matches(&json!({"argv":[node,entry]}), &t));
        fs::remove_dir_all(root).unwrap();
    }
}
