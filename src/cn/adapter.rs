//! A process address is never an identity. Even when the app crashes between
//! terminal.run and recording its result we can look up our durable route label.
use super::{CORE, agent_path, launcher};
use crate::hc::{self, Core};
use herdr_cn_runtime::{
    DeliveryError::{self, *},
    Member, Probe, Receipt, Target, Transport,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

pub struct Local;

fn connection() -> Result<Arc<Core>, String> {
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

/// The prompt stays a single argument, including newlines and shell metacharacters.
fn command(t: &Target, launch: Launch<'_>) -> Result<(Vec<String>, String), String> {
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
    args.extend(m.args.clone());
    let mut session = t.session.clone();
    let resume = matches!(launch, Launch::Resume);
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

fn local(address: &str) -> bool {
    address
        .strip_prefix('t')
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
}
fn labels(core: &Core, t: &Target, session: &str) -> Value {
    json!({"herdr-cn.route":t.ownership,"herdr-cn.mission":t.mission,"herdr-cn.task":t.task,
        "herdr-cn.member":t.member.id,"herdr-cn.agent":t.member.agent,"herdr-cn.core":core.hello["core"]["id"],
        "herdr-cn.session":session})
}
fn belongs(record: &Value, t: &Target, core: &Core) -> bool {
    let expected = labels(core, t, "");
    expected
        .as_object()
        .unwrap()
        .iter()
        .all(|(k, v)| k == "herdr-cn.session" || record["labels"][k] == *v)
        && local(record["address"].as_str().unwrap_or_default())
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
        (Some("blocked"), Some("permission" | "auth")) => "waiting_permission",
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
fn inspect(core: &Core, t: &Target) -> Result<Probe, String> {
    let response = core
        .call_timeout(
            "terminal.list",
            json!({"labels":{"herdr-cn.route":t.ownership}}),
            Duration::from_secs(3),
        )
        .map_err(|e| format!("Core 查询中断 / Cannot query Core · {e:#}"))?;
    let list = response["terminals"]
        .as_array()
        .ok_or("Core 缺少终端列表 / Invalid terminal.list")?;
    if list.len() > 1 {
        return Ok(Probe::Missing(
            "重复的会话归属，请人工核对 / Duplicate route labels".into(),
        ));
    }
    let binding;
    let record = if let Some(item) = list.first() {
        item
    } else if t.bound && local(&t.terminal) {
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
        // A team role may exit before it can report a Codex session ID.
        // Even then, require the old local address to have disappeared before
        // allowing the user to request a fresh initialization.
        if matches!(t.member.agent.as_str(), "claude" | "codex")
            && (Uuid::parse_str(&t.session).is_ok() || (t.task == "@team" && local(&t.terminal)))
        {
            if local(&t.terminal) {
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
    if !belongs(record, t, core) || !agent_matches(record, t) || record["state"] != "live" {
        return Ok(Probe::Missing(
            "会话归属或 Agent 不符，已停止投递 / Session identity mismatch".into(),
        ));
    }
    let session = record["labels"]["herdr-cn.session"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&t.session);
    if !t.session.is_empty() && session != t.session {
        return Ok(Probe::Missing("会话标识冲突 / Session ID mismatch".into()));
    }
    if let Err(e) = directory(&t.member, false) {
        return Ok(Probe::Missing(e));
    }
    Ok(Probe::Live(Receipt {
        terminal: record["address"].as_str().unwrap().to_owned(),
        session: session.into(),
        status: state(record),
    }))
}

fn launch(core: &Core, t: &Target, mode: Launch<'_>) -> Result<Receipt, DeliveryError> {
    let (argv, session) = command(t, mode).map_err(Failed)?;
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
    let mut env = hc::terminal_env(None).map_err(Failed)?;
    directory(&t.member, new).map_err(Failed)?;
    if let Launch::Standby { key, spool } = mode {
        let report = std::env::current_exe()
            .map_err(|e| Failed(e.to_string()))?
            .with_file_name(if cfg!(windows) {
                "herdr-cn-report.exe"
            } else {
                "herdr-cn-report"
            });
        // Direct terminal conversations can reply without an earlier message.
        // Never put a prompt on argv or write to the PTY at initialization.
        env["HERDR_CN_REPORT"] = json!(report);
        env["HERDR_CN_SPOOL"] = json!(spool);
        env["HERDR_CN_MESSAGE"] = json!(key);
        env["HERDR_CN_ROUTE"] = json!(t.ownership);
        env["HERDR_CN_MEMBER"] = json!(t.member.id);
        env["HERDR_CN_ROLE"] = json!(t.member.role);
    }
    let request = json!({"argv":argv,"cwd":folder(&t.member),"labels":labels(core,t,&session),
        "keep":false,"no_parent":true,"env":env});
    let result = core
        .call("terminal.run", request)
        .map_err(|e| match hc::error_kind(&e) {
            Some("spawn_failed" | "invalid_params" | "denied") => Failed(format!(
                "无法启动 {} / Agent launch failed · {e:#}",
                t.member.agent
            )),
            _ => Uncertain(format!("启动结果不确定 / Launch unconfirmed · {e:#}")),
        })?;
    let terminal = result["address"]
        .as_str()
        .filter(|s| local(s))
        .ok_or_else(|| Uncertain("Core 未返回本机终端 / No terminal address".into()))?;
    Ok(Receipt {
        terminal: terminal.into(),
        session,
        status: state(&result),
    })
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
        inspect(connection()?.as_ref(), t)
    }
    fn deliver(&mut self, t: &Target, prompt: &str) -> Result<Receipt, DeliveryError> {
        let core = connection().map_err(Retry)?;
        if t.terminal.is_empty() {
            return launch(&core, t, Launch::Message(prompt));
        }
        let mut receipt = match inspect(&core, t).map_err(Retry)? {
            Probe::Live(r) => r,
            Probe::Missing(e) => return Err(Failed(e)),
            Probe::Resumable(_) => {
                return Err(Failed(
                    "请先恢复原会话 / Reconnect the session first".into(),
                ));
            }
        };
        if matches!(
            receipt.status.as_str(),
            "blocked" | "waiting_permission" | "waiting_input" | "error"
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
        if result["started"] == true {
            receipt.status = "working".into();
        }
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
    fn target() -> Target {
        let bin = std::env::current_exe().unwrap();
        Target {
            mission: "m".into(),
            task: "a".into(),
            ownership: "route".into(),
            session: Uuid::new_v4().to_string(),
            terminal: "t1".into(),
            bound: false,
            member: serde_json::from_value(json!({"id":"dev","agent":"codex",
            "cwd":bin.parent().unwrap(),"cli":bin}))
            .unwrap(),
        }
    }
    #[test]
    fn team_initialization_starts_an_interactive_terminal_with_no_message() {
        for agent in ["codex", "claude"] {
            let mut t = target();
            t.task = "@team".into();
            t.terminal.clear();
            t.session.clear();
            t.member.agent = agent.into();
            t.member.args = vec!["--model".into(), "fixture".into()];
            t.member.prompt = "Never submit this on startup".into();
            let (tx, rx) = std::sync::mpsc::channel();
            let core = hc::with_test_rpc(move |req| {
                tx.send(req.clone()).unwrap();
                Some(Ok(match req["method"].as_str() {
                    Some("terminal.list") => json!({"terminals":[]}),
                    _ => json!({"address":"t7","status":"idle"}),
                }))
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
            assert_eq!(r.terminal, "t7");
            let requests: Vec<_> = rx.try_iter().collect();
            assert_eq!(requests.len(), 2);
            assert_eq!(requests[0]["method"], "terminal.list");
            assert_eq!(requests[1]["method"], "terminal.run");
            let params = &requests[1]["params"];
            let expected = if agent == "codex" {
                json!([t.member.cli, "--model", "fixture", "--no-daemon"])
            } else {
                assert!(Uuid::parse_str(&r.session).is_ok());
                json!([
                    t.member.cli,
                    "--model",
                    "fixture",
                    "--session-id",
                    r.session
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
    fn team_role_without_session_id_can_restart_only_after_the_terminal_disappears() {
        let mut t = target();
        t.task = "@team".into();
        t.session.clear();
        for present in [true, false] {
            let core = hc::with_test_rpc(move |req| {
                if !req["params"]["labels"].is_object() && present {
                    Some(Ok(json!({"terminals":[{"address":"t1","state":"live"}]})))
                } else {
                    Some(Ok(json!({"terminals":[]})))
                }
            });
            let probe = inspect(&core, &t).unwrap();
            if present {
                assert!(matches!(probe, Probe::Missing(_)));
            } else {
                assert!(
                    matches!(probe, Probe::Resumable(r) if r.status == "exited" && r.session.is_empty())
                );
            }
        }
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
