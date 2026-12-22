//! Resume an already verified role as a plain local CLI. No team environment,
//! interaction hooks, launch labels, privilege switches or message are copied.
use super::*;
use crate::cn::sources;
use herdr_cn_runtime::{SessionSource, native};

const HISTORY: &str = "[CN_HISTORY] 无法核实原会话历史 / Original conversation not verified";
const CHANGED: &str = "角色或终端已变更 / Role or terminal changed";
const UNKNOWN: &str =
    "未确认原会话恢复，请检查普通标签 / Resume not confirmed. Check ordinary tabs.";

pub(in crate::cn) struct Prepared {
    target: Target,
    home: PathBuf,
    cwd: PathBuf,
    request: Value,
}

fn command(t: &Target, mut env: Value, space: &str) -> Result<Value, String> {
    if t.bound
        || t.task != "@team"
        || t.permission == Permission::Inherit
        || space.is_empty()
        || !Uuid::parse_str(&t.session).is_ok_and(|id| !id.is_nil() && id.to_string() == t.session)
        || t.source
            .as_ref()
            .is_some_and(|s| (s.mode == SourceMode::Resume) != (s.id == t.session))
    {
        return Err(HISTORY.into());
    }
    let mut t = t.clone();
    t.member.args = t.member.ordinary_resume_args()?;
    check_permission_args(&t.member, t.permission)?;
    check_standby_args(&t.member)?;
    let mut argv = program(&t.member)?;
    match t.member.agent.as_str() {
        "claude" => {
            // Parse the same provider profile under the original strict
            // policy. Keep provider secrets in env only. Never add --name.
            let settings = role_settings::apply(&t, &mut argv, &mut env)?;
            if settings.as_object().is_some_and(|o| !o.is_empty()) {
                argv.extend(["--settings".into(), settings.to_string()]);
            }
            argv.extend(["--resume".into(), t.session.clone()]);
        }
        "codex" => {
            argv.extend(t.member.args.iter().cloned());
            if !argv.iter().any(|s| s == "--no-daemon") {
                argv.push("--no-daemon".into());
            }
            argv.extend(["resume".into(), t.session.clone()]);
        }
        _ => return Err(CHANGED.into()),
    }
    env.as_object_mut()
        .ok_or(CHANGED)?
        .retain(|key, _| !key.to_ascii_uppercase().starts_with("HERDR_CN_"));
    Ok(json!({"argv":argv,"cwd":folder(&t.member),"env":env,
              "keep":true,"no_parent":true,"labels":{"herdr.space":space,"herdr.seen":"0"}}))
}

// A saved --resume argument alone does not establish which conversation
// actually opened. A mismatch is final. Missing evidence may be startup lag.
pub(in crate::cn) fn resumed_identity(
    record: &Value,
    agent: &str,
    home: &Path,
    cwd: &Path,
    session: &str,
) -> Result<bool, String> {
    if record["state"] != "live" {
        return Err(UNKNOWN.into());
    }
    let mut matched = false;
    for key in ["status", "report", "reported"] {
        let entry = &record[key];
        let Some(id) = entry["session_id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if id != session
            || entry["app"].as_str().is_some_and(|app| {
                !app.eq_ignore_ascii_case(agent)
                    && !(agent == "claude" && app.eq_ignore_ascii_case("claude-code"))
            })
        {
            return Err(UNKNOWN.into());
        }
        matched = true;
    }
    let actual = match agent {
        "codex" => codex_session::discover(record, home, cwd),
        "claude" => ["foreground", ""].into_iter().find_map(|key| {
            let process = if key.is_empty() { record } else { &record[key] };
            let pid = u32::try_from(process["pid"].as_u64()?).ok()?;
            native::claude_process_session(home, pid, record["created_ms"].as_u64())
        }),
        _ => return Err(UNKNOWN.into()),
    };
    match actual {
        Some(id) if id != session => Err(UNKNOWN.into()),
        Some(_) => Ok(true),
        None => Ok(matched),
    }
}

pub(in crate::cn) fn verify_history(core: &Core, t: &Target) -> Result<(), String> {
    let (_, home) = sources::profile(&t.member.agent)?;
    let cwd = Path::new(folder(&t.member));
    directory(&t.member, false)?;
    if !native::check_session(&t.member.agent, &home, cwd, &t.session)
        .is_ok_and(|item| item.is_some())
    {
        return Err(HISTORY.into());
    }
    // Claude's --session-id pins the starting conversation. A later /resume
    // may change it. Reject a contradictory live registration or report.
    if t.member.agent == "claude" {
        let records = route_records(core, t)?;
        if records.len() != 1
            || resumed_identity(&records[0], "claude", &home, cwd, &t.session).is_err()
        {
            return Err(HISTORY.into());
        }
    }
    sources::exclusive_before_stop(core, t, cwd, &home)
}

pub(in crate::cn) fn prepare(core: &Core, t: &Target, space: &str) -> Result<Prepared, String> {
    verify_history(core, t)?;
    let (_, home) = sources::profile(&t.member.agent)?;
    let cwd = Path::new(folder(&t.member));
    let request = command(t, hc::terminal_env(None)?, space)?;
    let cwd = cwd.canonicalize().map_err(|_| CHANGED)?;
    Ok(Prepared {
        target: t.clone(),
        home,
        cwd,
        request,
    })
}

impl Prepared {
    fn matches(&self, record: &Value, addr: &str) -> bool {
        let labels = &record["labels"];
        record["address"] == addr
            && record["state"] == "live"
            && record["argv"] == self.request["argv"]
            && record["cwd"]
                .as_str()
                .is_some_and(|cwd| Path::new(cwd).canonicalize().ok().as_ref() == Some(&self.cwd))
            && labels["herdr.space"] == self.request["labels"]["herdr.space"]
            && labels.as_object().is_some_and(|labels| {
                !labels
                    .iter()
                    .any(|(k, v)| k.starts_with("herdr-cn.") && v != "")
            })
            && agent_matches(record, &self.target)
    }

    pub(in crate::cn) fn launch(&mut self, core: &Core) -> Result<String, String> {
        let t = &self.target;
        let cwd = Path::new(folder(&t.member));
        if sources::profile(&t.member.agent)?.1 != self.home
            || cwd.canonicalize().ok().as_ref() != Some(&self.cwd)
        {
            return Err(CHANGED.into());
        }
        let source = SessionSource {
            mode: SourceMode::Resume,
            id: t.session.clone(),
        };
        sources::verify(
            core,
            &t.member.agent,
            cwd,
            &source,
            &mut self.request["env"],
        )?;
        // A lost response cannot be retried. No launch token is kept and no
        // role command enters the dispatch queue.
        let result = core
            .call_timeout("terminal.run", self.request.clone(), Duration::from_secs(8))
            .map_err(|_| UNKNOWN)?;
        let addr = result["address"]
            .as_str()
            .filter(|s| is_local_terminal(s))
            .ok_or(UNKNOWN)?;
        if !self.matches(&result, addr) || addr == t.terminal {
            return Err(UNKNOWN.into());
        }
        Ok(addr.to_owned())
    }

    pub(in crate::cn) fn verified(&self, core: &Core, addr: &str) -> Result<bool, String> {
        let record = core
            .call_timeout(
                "terminal.get",
                json!({"terminal":addr}),
                Duration::from_secs(3),
            )
            .map_err(|_| UNKNOWN)?;
        if !self.matches(&record, addr) {
            return Err(UNKNOWN.into());
        }
        resumed_identity(
            &record,
            &self.target.member.agent,
            &self.home,
            &self.cwd,
            &self.target.session,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn target(agent: &str, folder: &Path) -> Target {
        let cli = std::env::current_exe().unwrap();
        Target {
            mission: "test".into(),
            team_name: "test".into(),
            task: "@team".into(),
            terminal: "t1".into(),
            session: Uuid::new_v4().to_string(),
            ownership: Uuid::new_v4().to_string(),
            permission: Permission::Full,
            source: None,
            bound: false,
            member: serde_json::from_value(json!({"id":"dev","agent":agent,
                "cwd":folder,"cli":cli}))
            .unwrap(),
        }
    }
    #[test]
    fn resumes_child_by_id_without_prompt_approval_overrides_or_team_credentials() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.json");
        let settings =
            json!({"env":{"ANTHROPIC_API_KEY":"fixture-only"},"model":"sonnet"}).to_string();
        fs::write(&path, &settings).unwrap();
        for agent in ["codex", "claude"] {
            let mut t = target(agent, &dir);
            let parent = Uuid::new_v4().to_string();
            t.source = Some(SessionSource {
                mode: SourceMode::Fork,
                id: parent.clone(),
            });
            t.member.args = if agent == "codex" {
                vec!["--profile".into(), "work".into(), "--model=custom".into()]
            } else {
                vec![
                    "--name".into(),
                    "old-title".into(),
                    "--settings".into(),
                    "test.json".into(),
                ]
            };
            let req = command(
                &t,
                json!({"HERDR_CN_ROUTE":"old","HERDR_CN_AGENT":"test","TERM":"xterm"}),
                "w",
            )
            .unwrap();
            assert_eq!(req["labels"], json!({"herdr.space":"w","herdr.seen":"0"}));
            assert_eq!(req["cwd"], json!(dir));
            assert_eq!(req["env"]["TERM"], "xterm");
            let args = req["argv"].as_array().unwrap();
            assert_eq!(args.last().unwrap(), &t.session);
            assert_eq!(
                args[args.len() - 2],
                if agent == "codex" {
                    "resume"
                } else {
                    "--resume"
                }
            );
            for forbidden in [
                "HERDR_CN_",
                "herdr-cn",
                "mcp_servers",
                "herdr_team",
                "--hook",
                "dangerously",
                "old-title",
                "--fork-session",
                &parent,
            ] {
                let relevant = json!([&args[1..], req["env"], req["labels"]]).to_string();
                assert!(!relevant.contains(forbidden));
            }
            if agent == "claude" {
                assert_eq!(req["env"]["ANTHROPIC_API_KEY"], "fixture-only");
                assert!(!req["argv"].to_string().contains("fixture-only"));
                assert!(req["argv"].to_string().contains("sonnet"));
            } else {
                assert_eq!(args[1], "--profile");
                assert_eq!(args[2], "work");
                assert_eq!(args[3], "--model=custom");
                assert_eq!(args[4], "--no-daemon");
            }
            t.session = parent;
            assert!(command(&t, json!({}), "w").is_err());
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), settings);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_unreviewed_legacy_arguments_before_any_terminal_run() {
        let dir = std::env::temp_dir();
        for (agent, args) in [
            ("codex", vec!["-c", "hooks.PermissionRequest=[]"]),
            ("codex", vec!["--dangerously-bypass-approvals-and-sandbox"]),
            ("codex", vec!["--last"]),
            (
                "codex",
                vec!["--config", "sandbox_mode=\"danger-full-access\""],
            ),
            ("claude", vec!["--dangerously-skip-permissions"]),
            ("claude", vec!["--settings", "{\"hooks\":{}}"]),
            ("claude", vec!["--append-system-prompt", "keep working"]),
            ("claude", vec!["--mcp-config", "{}"]),
            ("claude", vec!["--resume", "wrong"]),
        ] {
            let mut t = target(agent, &dir);
            t.member.args = args.into_iter().map(str::to_owned).collect();
            assert!(command(&t, json!({}), "s").is_err());
        }
    }

    #[test]
    fn new_terminal_requires_ordinary_labels_and_actual_session_evidence() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir_all(&dir).unwrap();
        for agent in ["codex", "claude"] {
            let t = target(agent, &dir);
            let request = command(&t, json!({}), "s").unwrap();
            let mut rec = json!({"argv":request["argv"],"cwd":request["cwd"],"state":"live",
                "address":"t2","labels":request["labels"]});
            let prepared = Prepared {
                target: t.clone(),
                home: dir.clone(),
                cwd: dir.canonicalize().unwrap(),
                request,
            };
            assert!(prepared.matches(&rec, "t2"));
            assert!(!resumed_identity(&rec, agent, &dir, &dir, &t.session).unwrap());
            rec["status"] = json!({"app":agent,"session_id":t.session});
            assert!(resumed_identity(&rec, agent, &dir, &dir, &t.session).unwrap());
            rec["report"] = json!({"app":agent,"session_id":Uuid::new_v4().to_string()});
            assert!(resumed_identity(&rec, agent, &dir, &dir, &t.session).is_err());
            let mut forged = rec.clone();
            forged["argv"][1] = json!("fork");
            assert!(!prepared.matches(&forged, "t2"));
            assert!(!prepared.matches(&rec, "t1"));
            rec["labels"]["herdr-cn.route"] = json!("other");
            assert!(!prepared.matches(&rec, "t2"));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
