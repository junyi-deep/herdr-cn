//! Launch options customize a snapshot of a crew. Editing an existing route
//! reuses the stop-intent transaction and resumes its *own* CLI conversation.
use super::*;

const INVALID: &str = "请检查角色启动参数 / Invalid role launch arguments";

// Preserve legacy options exactly. A new override can only change the small
// interactive subset below, never directory, permission, hook or session flags.
fn protected<'a>(agent: &str, args: &'a [String]) -> Result<Vec<&'a str>> {
    let mut rest = Vec::new();
    let mut seen = HashSet::new();
    let mut tokens = args.iter().map(String::as_str);
    while let Some(token) = tokens.next() {
        let (key, inline) = token
            .split_once('=')
            .map_or((token, None), |(k, v)| (k, Some(v)));
        let (canonical, takes_value) = match (agent, key) {
            ("claude" | "codex", "--model") | ("codex", "-m") => ("--model", true),
            ("codex", "--profile" | "-p") => ("--profile", true),
            ("claude", "--effort" | "--agent" | "--settings") => (key, true),
            ("claude", "--verbose") | ("codex", "--no-daemon" | "--no-alt-screen" | "--search") => {
                (key, false)
            }
            _ => {
                rest.push(token);
                if inline.is_none()
                    && matches!(
                        (agent, key),
                        (
                            "claude",
                            "--name"
                                | "-n"
                                | "--permission-mode"
                                | "--agents"
                                | "--append-system-prompt"
                                | "--system-prompt"
                        ) | (
                            "codex",
                            "--config"
                                | "-c"
                                | "--sandbox"
                                | "-s"
                                | "--ask-for-approval"
                                | "-a"
                                | "--add-dir"
                                | "--enable"
                                | "--disable"
                        )
                    )
                {
                    let value = tokens.next().context(INVALID)?;
                    ensure!(!value.starts_with('-'), "{INVALID}");
                    rest.push(value);
                }
                continue;
            }
        };
        ensure!(
            seen.insert(canonical),
            "请移除重复参数 / Duplicate option {canonical}"
        );
        if !takes_value {
            ensure!(inline.is_none(), "{INVALID}");
            continue;
        }
        let value = inline.or_else(|| tokens.next()).context(INVALID)?;
        if canonical == "--settings" && value.trim_start().starts_with('{') {
            // Inline settings are never editable here, even on old templates.
            rest.push(token);
            if inline.is_none() {
                rest.push(value);
            }
            continue;
        }
        ensure!(
            !value.is_empty()
                && !value.starts_with('-')
                && value.len() <= 4096
                && !value.chars().any(char::is_control)
                && !value.contains("://")
                && !value.starts_with("sk-"),
            "{INVALID}"
        );
        if canonical == "--settings" {
            ensure!(
                crate::settings_path(value),
                "请指定本机 JSON 配置文件 / Select a local settings JSON file"
            );
        } else {
            ensure!(
                value
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._:/+@[]-".contains(c)),
                "请检查模型、智能体或配置名称 / Invalid model, agent or profile"
            );
            if canonical == "--profile" {
                ensure!(
                    !value.contains(['/', ':']) && !matches!(value, "." | ".."),
                    "{INVALID}"
                );
            }
        }
    }
    Ok(rest)
}

impl Member {
    /// Reuse only the documented interactive options when leaving a team.
    /// A profile name may be retained, but never CLI hooks, arbitrary config
    /// injection, approval switches, session selectors or a replacement title.
    pub fn ordinary_resume_args(&self) -> Result<Vec<String>, String> {
        let mut args = Vec::new();
        let mut tokens = self.args.iter();
        while let Some(token) = tokens.next() {
            if self.agent == "claude" {
                if matches!(token.as_str(), "--name" | "-n") {
                    tokens.next().filter(|v| !v.starts_with('-')).ok_or(INVALID)?;
                    continue;
                }
                if token.starts_with("--name=") || token.starts_with("-n=") {
                    continue;
                }
            }
            args.push(token.clone());
        }
        if !protected(&self.agent, &args).is_ok_and(|rest| rest.is_empty()) {
            return Err(INVALID.into());
        }
        Ok(args)
    }
}

fn override_member(member: &mut Member, change: &Value) -> Result<()> {
    let args: Vec<String> =
        serde_json::from_value(change["args"].clone()).map_err(|_| anyhow::anyhow!(INVALID))?;
    ensure!(
        args.len() <= 128 && args.iter().map(String::len).sum::<usize>() <= 32 * 1024,
        "{INVALID}"
    );
    ensure!(
        protected(&member.agent, &args)? == protected(&member.agent, &member.args)?,
        "请保留原有高级参数，仅修改支持的选项 / Preserve existing advanced arguments and use supported options"
    );
    member.args = args;
    Ok(())
}

// Apply only to the verified template's team-local copy. Even a flag understood
// by both programs (e.g. --model) can refer to a different resource on the other
// CLI. Validate any new launch options against that CLI's empty baseline.
pub(super) fn override_agents(crew: &mut Crew, overrides: &Value) -> Result<()> {
    const INVALID_AGENT: &str = "请检查角色与智能体 / Invalid role or agent";
    let entries = overrides.as_object().context(INVALID_AGENT)?;
    ensure!(
        !crew.members.is_empty() && entries.len() <= crew.members.len(),
        INVALID_AGENT
    );
    for (id, agent) in entries {
        let member = crew
            .members
            .iter_mut()
            .find(|m| m.id == *id)
            .context(INVALID_AGENT)?;
        let agent = agent.as_str().context(INVALID_AGENT)?;
        ensure!(
            matches!(agent, "claude" | "codex")
                && matches!(member.agent.as_str(), "claude" | "codex"),
            INVALID_AGENT
        );
        if member.agent != agent {
            member.agent = agent.to_owned();
            member.cli.clear();
            member.args.clear();
        }
    }
    Ok(())
}

pub(super) fn override_template(crew: &mut Crew, overrides: &Value) -> Result<()> {
    let entries = overrides.as_array().context(INVALID)?;
    ensure!(entries.len() <= crew.members.len(), "{INVALID}");
    let mut seen = HashSet::new();
    for entry in entries {
        let id = field(entry, "member");
        ensure!(!id.is_empty() && seen.insert(id), "{INVALID}");
        let member = crew
            .members
            .iter_mut()
            .find(|m| m.id == id)
            .context(INVALID)?;
        override_member(member, entry).with_context(|| format!("@{id}"))?;
    }
    if !entries.is_empty() {
        crew.validate()?;
    }
    Ok(())
}

pub(super) fn update(db: &Connection, m: &mut Mission, req: &Value) -> Result<Value> {
    check_members(m, req)?;
    required(req, "operation_id")?;
    ensure!(
        req["confirm_replace"] == true
            && req.get("sources").is_none()
            && req.get("permission").is_none()
            && req.get("confirm_new").is_none(),
        "请仅确认修改启动参数 / Review the launch options separately"
    );
    let changes = req["changes"].as_array().context(INVALID)?;
    ensure!(
        !changes.is_empty() && changes.len() <= m.crew.members.len(),
        "{INVALID}"
    );
    let mut seen = HashSet::new();
    let mut restarts = Vec::new();
    for role in changes {
        let id = field(role, "member");
        ensure!(!id.is_empty() && seen.insert(id), "{INVALID}");
        let mut t = current(db, m, id)?;
        ensure!(
            role["owner"] == t.ownership && role["permission"] == json!(t.permission),
            "@{id} 的会话或权限已变更 / Role session or permission changed"
        );
        confirm_launch(req, t.permission)?;
        let member = m
            .crew
            .members
            .iter_mut()
            .find(|m| m.id == id)
            .context(INVALID)?;
        override_member(member, role).with_context(|| format!("@{id}"))?;
        ensure!(
            t.member.args != member.args,
            "@{id} 的参数未变更 / Launch options unchanged"
        );
        crate::check_permission_args(member, t.permission).map_err(anyhow::Error::msg)?;
        let status = required(role, "expected_status")?;
        if crate::team_lifecycle::stopped(status) {
            crate::team_lifecycle::check_online(db, &t, role)?;
            crate::team_lifecycle::no_pending(db, &t.ownership)?;
            t.member.args.clone_from(&member.args);
            db.execute(
                "UPDATE sessions SET target=? WHERE owner=?",
                params![serde_json::to_string(&t)?, t.ownership],
            )?;
        } else {
            ensure!(
                req["confirm_resume"] == true
                    && !t.session.is_empty()
                    && status == expected_status(role),
                "@{id} 请核对空闲状态并确认恢复原会话，缺少会话 ID 时不能重启 / Confirm an idle session with a known ID"
            );
            let source =
                crate::team_lifecycle::relaunch_source(&t, req)?.context("Missing role session")?;
            retire(db, &t, Some(role)).with_context(|| format!("@{id}"))?;
            restarts.push((id, source));
        }
    }
    m.crew.validate()?;
    save(db, m)?;
    let mut replaced = Vec::new();
    for (id, source) in restarts {
        initialize_with_source(db, m, m.crew.member(id)?, Some(source))
            .with_context(|| format!("@{id}"))?;
        replaced.push(id);
    }
    event(
        db,
        &m.id,
        TEAM_NOTE,
        "",
        "已更新所选角色的启动参数 / Updated launch options for selected roles",
        false,
    )?;
    Ok(json!({"id":m.id,"replaced":replaced}))
}

fn has_settings(args: &Value) -> bool {
    args.as_array().is_some_and(|args| {
        args.iter().any(|a| {
            a.as_str()
                .is_some_and(|s| s == "--settings" || s.starts_with("--settings="))
        })
    })
}

impl crate::Runtime {
    /// Dry-run the same template, permission, source and folder binding as
    /// commit. Roll it back before the host reads any files. A missing profile
    /// on the last role must not create or wake the first one.
    pub fn preview_role_settings(&self, req: &Value) -> Result<Vec<Target>, String> {
        let op = field(req, "op");
        let rows = |key: &str| req[key].as_array().into_iter().flatten();
        let needed = match op {
            "team_create" => rows("launch_args")
                .chain(req["template"]["members"].as_array().into_iter().flatten())
                .any(|v| has_settings(&v["args"])),
            "team_add" => has_settings(&req["member"]["args"]),
            "team_launch_args" => rows("changes").any(|v| has_settings(&v["args"])),
            _ => false,
        };
        if !needed {
            return Ok(vec![]);
        }
        let guard = self.0.shared.lock()?;
        let store = guard.as_ref().ok_or(crate::STOPPED)?;
        (|| -> Result<Vec<Target>> {
            ensure!(
                !store.updating && !store.switching && crate::team_mode::enabled(&store.db)?,
                crate::team_mode::PAUSED
            );
            let key = field(req, "operation_id");
            if !key.is_empty()
                && store.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM operations WHERE id=?)",
                    [key],
                    |r| r.get::<_, bool>(0),
                )?
            {
                // Idempotent retries are settled by the normal request path.
                return Ok(vec![]);
            }
            let tx = store.db.unchecked_transaction()?;
            let result = crate::commands::apply(&tx, req)?;
            let m = load(&tx, required(&result, "id")?)?;
            let mut targets = vec![];
            for member in &m.crew.members {
                if member.agent != "claude"
                    || !member
                        .args
                        .iter()
                        .any(|a| a == "--settings" || a.starts_with("--settings="))
                {
                    continue;
                }
                if op == "team_add" && req["member"]["id"] != member.id
                    || op == "team_launch_args"
                        && !rows("changes").any(|r| r["member"] == member.id)
                {
                    continue;
                }
                targets.push(current(&tx, &m, &member.id)?);
            }
            tx.rollback()?;
            Ok(targets)
        })()
        .map_err(crate::diagnostic)
    }
}
