//! Local CLI session discovery is only requested when opening a picker. The
//! source is checked again by the scheduler immediately before terminal.run.
use super::{CORE, runtime};
use crate::hc::Core;
use herdr_cn_runtime::{SessionSource, SourceMode, is_local_terminal, native};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, mpsc},
    time::{Duration, Instant},
};
use uuid::Uuid;

mod retained;

pub(super) fn profile(agent: &str) -> Result<(&'static str, PathBuf), String> {
    let (key, dir) = match agent {
        "claude" => ("CLAUDE_CONFIG_DIR", ".claude"),
        "codex" => ("CODEX_HOME", ".codex"),
        _ => return Err("不支持的智能体 / Unsupported agent".into()),
    };
    let home = std::env::var_os(key)
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::mods::home().join(dir));
    if !home.is_absolute() {
        return Err("会话目录无效 / Invalid CLI home".into());
    }
    Ok((key, home))
}

#[derive(Default)]
struct Busy {
    ids: HashSet<String>,
    unknown: bool,
    retained: HashMap<String, retained::Retained>,
}

impl Busy {
    // Prefer exact matches to the project-wide unknown-CLI fallback. Do
    // not expose process IDs, terminal addresses or other teams to the UI.
    fn reason(&self, item: &native::Session, reserved: bool) -> Option<&'static str> {
        if self.ids.contains(&item.id) {
            Some("terminal")
        } else if reserved {
            Some("reserved")
        } else if item.busy {
            Some("native")
        } else {
            self.unknown.then_some("unknown")
        }
    }
}

// The last OSC status can outlive a CLI launched from an interactive shell.
// A child shell, command wrapper or missing foreground is not proof of exit.
fn back_at_shell(record: &Value, args: &[String]) -> bool {
    let Some(root) = args
        .first()
        .and_then(|s| Path::new(s).file_stem())
        .and_then(|s| s.to_str())
    else {
        return false;
    };
    let shell = root.trim_start_matches('-').to_ascii_lowercase();
    matches!(
        shell.as_str(),
        "sh" | "zsh" | "bash" | "fish" | "pwsh" | "powershell" | "cmd"
    ) && args.iter().skip(1).all(|s| {
        matches!(
            s.as_str(),
            "-i" | "-l" | "-il" | "-li" | "--login" | "--interactive"
        )
    }) && record["pid"]
        .as_u64()
        .is_some_and(|pid| pid != 0 && record["foreground"]["pid"] == pid)
        && record["foreground"]["name"].as_str().is_some_and(|name| {
            name.trim_start_matches('-')
                .trim_end_matches(".exe")
                .eq_ignore_ascii_case(&shell)
        })
}

fn busy(records: &[Value], agent: &str, cwd: &Path, home: &Path) -> Busy {
    let mut result = Busy::default();
    for r in records {
        if r["state"] == "finished" || !r["address"].as_str().is_some_and(is_local_terminal) {
            continue;
        }
        let argv = |v: &Value| {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let args = argv(&r["argv"]);
        let fg = argv(&r["foreground"]["argv"]);
        let matches = |s: &str| {
            Path::new(s)
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|key| {
                    key.eq_ignore_ascii_case(agent) || (agent == "claude" && key == "claude-code")
                })
        };
        let foreground = r["foreground"]["name"].as_str().is_some_and(matches)
            || fg.iter().take(2).any(|s| matches(s));
        let launched = args.iter().take(2).any(|s| matches(s));
        if r["labels"]["herdr-cn.agent"] != agent
            && !foreground
            && !launched
            && (![&r["status"]["app"], &r["report"]["app"]]
                .iter()
                .any(|v| v.as_str().is_some_and(matches))
                || (agent == "claude" && back_at_shell(r, &args)))
        {
            continue;
        }
        let owned = [
            &r["labels"]["herdr-cn.session"],
            &r["status"]["session_id"],
            &r["report"]["session_id"],
        ]
        .iter()
        .filter_map(|s| s.as_str())
        .find_map(|s| Uuid::parse_str(s).ok());
        if let Some(id) = owned {
            result.ids.insert(id.to_string());
            continue;
        }
        // Never treat the parent of a fork as the identity of its child.
        let mut identified = false;
        for cmd in [&fg, &args] {
            if cmd.iter().any(|s| s == "fork" || s == "--fork-session") {
                continue;
            }
            for i in 0..cmd.len() {
                let (arg, value) = cmd[i]
                    .split_once('=')
                    .unwrap_or((&cmd[i], cmd.get(i + 1).map_or("", String::as_str)));
                if matches!(arg, "--session-id" | "--resume" | "-r" | "resume")
                    && let Ok(id) = Uuid::parse_str(value)
                {
                    result.ids.insert(id.to_string());
                    identified = true;
                }
            }
        }
        // A plain interactive Claude has no UUID on argv. Only narrow the
        // project-wide fallback using this exact process's registration.
        if !identified
            && agent == "claude"
            && (foreground || launched)
            && let Some(pid) = (if foreground { &r["foreground"] } else { r })["pid"]
                .as_u64()
                .and_then(|pid| u32::try_from(pid).ok())
            && let Some(id) = native::claude_process_session(home, pid, r["created_ms"].as_u64())
        {
            result.ids.insert(id);
            identified = true;
        }
        if !identified && agent == "codex" && foreground
            && r["labels"]["herdr-cn.task"] == "@team"
            && r["labels"]["herdr-cn.agent"] == "codex"
            && let Some(id) = super::adapter::codex_session::discover(r, home, cwd)
        {
            result.ids.insert(id);
            identified = true;
        }
        if !identified
            && r["cwd"]
                .as_str()
                .is_none_or(|s| Path::new(s).canonicalize().ok() == cwd.canonicalize().ok())
        {
            // Unknown same-project CLIs cannot safely be excluded. Fork stays available.
            result.unknown = true;
        }
    }
    result
}

// During conversion the old role still owns this UUID. Do not stop that
// process if another terminal already claims the session or is ambiguous.
pub(super) fn exclusive_before_stop(
    core: &Core,
    t: &herdr_cn_runtime::Target,
    cwd: &Path,
    home: &Path,
) -> Result<(), String> {
    let changed = "会话占用已变化 / Session ownership changed";
    let mut data = core.call_timeout("terminal.list", json!({}), Duration::from_secs(3))
        .map_err(|_| changed)?;
    let records = data["terminals"].as_array_mut().ok_or(changed)?;
    let Some(i) = records.iter().position(|r| r["address"] == t.terminal
        && r["state"] == "live" && r["labels"]["herdr-cn.route"] == t.ownership)
        else { return Err(changed.into()) };
    records.swap_remove(i);
    let other = busy(records, &t.member.agent, cwd, home);
    if other.unknown || other.ids.contains(&t.session) {
        return Err(changed.into());
    }
    Ok(())
}

fn query_busy(
    core: &Core,
    agent: &str,
    cwd: &Path,
    home: &Path,
    picker: Option<&Value>,
) -> Result<Busy, String> {
    let response = core
        .call_timeout("terminal.list", json!({}), Duration::from_secs(3))
        .map_err(|_| "无法确认会话占用 / Cannot verify active sessions")?;
    let records = response["terminals"]
        .as_array()
        .ok_or("终端列表不可用 / Missing terminal list")?;
    let mut result = busy(records, agent, cwd, home);
    if let Some(req) = picker {
        result.retained = retained::find(records, core, req, cwd, super::deleted_team);
    }
    Ok(result)
}

fn index_error(_: impl std::fmt::Display) -> String {
    "无法读取当前目录的会话索引 / Cannot read the session index for this directory".into()
}

fn lookup_scope(req: &Value) -> Value {
    json!({"space":req["space"],"project":req["project"],"member":req["member"],
        "origin": req["origin"], "query":req["query"], "peek":req["peek"]})
}

struct Lookup {
    scope: Value,
    started: Instant,
    result: mpsc::Receiver<Result<Value, String>>,
}

// The host bridge is synchronous. Keep potentially slow disk and Core reads
// out of the UI thread, with one-use tickets scoped to the originating picker.
pub(super) fn discover(req: &Value) -> Result<Value, String> {
    static LOOKUPS: LazyLock<Mutex<HashMap<String, Lookup>>> = LazyLock::new(Default::default);
    let mut lookups = LOOKUPS
        .lock()
        .map_err(|_| "会话索引不可用 / Session index unavailable")?;
    lookups.retain(|_, item| item.started.elapsed() < Duration::from_secs(20));
    let scope = lookup_scope(req);
    if let Some(ticket) = req["ticket"].as_str() {
        let lookup = lookups
            .get(ticket)
            .filter(|item| item.scope == scope)
            .ok_or("请重新打开会话列表 / Reopen the session list")?;
        let result = match lookup.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(json!({"ticket":ticket})),
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("会话查询中断 / Session lookup interrupted".into())
            }
        };
        lookups.remove(ticket);
        return result;
    }
    if lookups.len() >= 16 {
        return Err("请稍后再试 / Too many session lookups".into());
    }
    let ticket = Uuid::new_v4().to_string();
    let (tx, result) = mpsc::sync_channel(1);
    let input = scope.clone();
    std::thread::Builder::new()
        .name("cn-session-index".into())
        .spawn(move || {
            let _ = tx.send(discover_now(&input));
        })
        .map_err(|_| "会话查询不可用 / Cannot start session lookup")?;
    lookups.insert(
        ticket.clone(),
        Lookup {
            scope,
            started: Instant::now(),
            result,
        },
    );
    Ok(json!({"ticket":ticket}))
}

fn source_dir(req: &Value) -> Result<&Path, String> {
    let m = &req["member"];
    let project = Path::new(req["project"].as_str().unwrap_or_default());
    // Creation uses the selected project's working directory. An existing
    // team's Add Role form can still explicitly select a subdirectory.
    let cwd = if req["origin"].is_string() {
        project
    } else {
        [&m["worktree"], &m["cwd"]]
            .into_iter()
            .filter_map(Value::as_str)
            .find(|s| !s.is_empty())
            .map_or(project, Path::new)
    };
    if !cwd.is_absolute()
        || !project.is_absolute()
        || !cwd.canonicalize().is_ok_and(|dir| {
            project
                .canonicalize()
                .is_ok_and(|root| dir.starts_with(root))
        })
    {
        return Err(
            "仅可使用当前项目下的会话 / Choose a session directory inside this project".into(),
        );
    }
    Ok(cwd)
}

fn discover_now(req: &Value) -> Result<Value, String> {
    let agent = req["member"]["agent"].as_str().unwrap_or_default();
    let (_, home) = profile(agent)?;
    let cwd = source_dir(req)?;
    let peek = &req["peek"];
    if !peek.is_null() {
        // Do not hand a caller a cached terminal address. Recheck project
        // membership, the CLI's saved UUID, deletion and Core on this click.
        let changed = "终端已变更，请重新打开列表 / Terminal changed. Reopen the list.";
        let id = peek["id"].as_str().ok_or(changed)?;
        native::check_session(agent, &home, cwd, id)
            .map_err(index_error)?
            .ok_or(changed)?;
        let core = super::adapter::connection()?;
        let active = query_busy(&core, agent, cwd, &home, Some(req))?;
        let entry = active
            .retained
            .get(id)
            .filter(|item| peek["key"] == item.key)
            .ok_or(changed)?;
        if runtime()?.reserved_sessions(agent)?.contains(id) || !active.ids.contains(id) {
            return Err(changed.into());
        }
        return Ok(json!({"terminal":entry.terminal}));
    }
    let found = native::sessions(agent, &home, cwd).map_err(index_error)?;
    let reserved = runtime()?.reserved_sessions(agent)?;
    let preferred =
        runtime()?.workspace_sessions(agent, req["space"].as_str().unwrap_or_default())?;
    let core = CORE
        .read()
        .unwrap()
        .clone()
        .ok_or("本机 Core 断开 / Local Core disconnected")?;
    let active = query_busy(&core, agent, cwd, &home, Some(req))?;
    Ok(source_page(
        found,
        req["query"].as_str().unwrap_or_default(),
        &active,
        &reserved,
        &preferred,
    ))
}

fn source_page(
    found: Vec<native::Session>,
    query: &str,
    active: &Busy,
    reserved: &HashSet<String>,
    preferred: &HashSet<String>,
) -> Value {
    let query = query.trim().to_lowercase();
    let mut matches: Vec<_> = found
        .into_iter()
        .filter(|s| {
            query.is_empty() || s.id.contains(&query) || s.name.to_lowercase().contains(&query)
        })
        .map(|item| {
            let reason = active.reason(&item, reserved.contains(&item.id));
            let local = preferred.contains(&item.id);
            (item, reason, local)
        })
        .collect();
    // The native index is already scoped to the role's canonical directory
    // and ordered by recency. Keep that order within each group, even for
    // two workspaces sharing the same directory.
    matches.sort_by_key(|(_, reason, local)| (reason.is_some(), !local));
    let truncated = matches.len() > 256;
    let entries = matches
        .into_iter()
        .take(256)
        .map(|(item, reason, local)| {
            let mut row = json!({"id":item.id,"name":item.name,"updated":item.updated,
                   "currentWorkspace":local,"busy":reason.is_some(),"busyReason":reason});
            if reason == Some("terminal")
                && !reserved.contains(&item.id)
                && let Some(entry) = active.retained.get(&item.id)
            {
                row["retained"] = json!(entry.key);
            }
            row
        })
        .collect::<Vec<_>>();
    json!({"sources":entries,"unknown":active.unknown,"truncated":truncated})
}

pub(super) fn verify(
    core: &Core,
    agent: &str,
    cwd: &Path,
    source: &SessionSource,
    env: &mut Value,
) -> Result<bool, String> {
    let (var, home) = profile(agent)?;
    verify_in(core, agent, cwd, source, &home)?;
    let untitled = agent == "claude" && native::claude_untitled(&home, cwd, &source.id);
    // The desktop and a long-running Core can have different inherited homes.
    env[var] = json!(home);
    Ok(untitled)
}

fn verify_in(
    core: &Core,
    agent: &str,
    cwd: &Path,
    source: &SessionSource,
    home: &Path,
) -> Result<(), String> {
    let item = native::check_session(agent, home, cwd, &source.id)
        .map_err(index_error)?
        .ok_or(
            "当前目录没有对应的会话历史。未发送过消息的会话可能尚未保存，请检查会话是否已移动或归档 / No matching history in this folder. Empty sessions may not be saved. Check for moved or archived sessions.",
        )?;
    if source.mode == SourceMode::Resume {
        let active = query_busy(core, agent, cwd, home, None)?;
        // The route has already reserved this ID in the creation transaction.
        if active.reason(&item, false).is_some() {
            return Err("会话已占用或无法确认空闲，请退出原会话或使用分支 / Session may be active. Exit it or choose a fork".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hc::with_test_rpc;

    #[test]
    fn creation_source_lookup_uses_its_selected_project_and_scopes_the_ticket() {
        let tmp = std::env::temp_dir().join(format!("hcn-picker-{}", Uuid::new_v4()));
        let old = tmp.join("old").join("app");
        let selected = tmp.join("selected").join("app");
        for dir in [&old, &selected] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let mut req = json!({"space":"s2","project":selected,"origin":"p1","member":{
            "agent":"codex","cwd":old,"worktree":old.join("tree")}});
        assert_eq!(source_dir(&req).unwrap(), selected);
        let key = lookup_scope(&req);
        for field in ["space", "project", "origin", "query", "peek"] {
            let mut changed = req.clone();
            changed[field] = json!("other");
            assert_ne!(key, lookup_scope(&changed));
        }
        req.as_object_mut().unwrap().remove("origin");
        assert!(source_dir(&req).is_err());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn picker_filters_before_limiting_and_preserves_each_busy_id_for_duplicate_names() {
        let all = || {
            (0..300)
                .map(|i| native::Session {
                    id: Uuid::from_u128(i + 1).to_string(),
                    name: if i >= 298 { "同名 Chat" } else { "Other" }.into(),
                    updated: 0,
                    busy: i == 298,
                })
                .collect()
        };
        let preferred = HashSet::from([
            Uuid::from_u128(299).to_string(),
            Uuid::from_u128(300).to_string(),
        ]);
        let query = |s| source_page(all(), s, &Busy::default(), &HashSet::new(), &preferred);
        let initial = query("");
        assert_eq!(
            initial["sources"][0]["id"],
            Uuid::from_u128(300).to_string()
        );
        assert_eq!(initial["sources"][0]["currentWorkspace"], true);
        assert_eq!(initial["sources"][1]["id"], Uuid::from_u128(1).to_string());
        assert_eq!(initial["sources"][1]["currentWorkspace"], false);
        assert_eq!(initial["sources"].as_array().unwrap().len(), 256);
        assert_eq!(initial["truncated"], true);
        let result = query(" 同名 CHAT ");
        assert_eq!(result["truncated"], false);
        let items = result["sources"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_ne!(items[0]["id"], items[1]["id"]);
        assert_eq!(items[1]["busy"], true);
        assert_eq!(items[1]["busyReason"], "native");
        assert_eq!(items[0]["busy"], false);
        assert!(items[0]["busyReason"].is_null());
        assert_eq!(
            query(&Uuid::from_u128(300).to_string().to_uppercase())["sources"],
            json!([items[0]])
        );
    }

    #[test]
    fn picker_releases_deleted_reservations_but_respects_retained_terminals_and_other_owners() {
        let cwd = std::env::temp_dir();
        let former = Uuid::new_v4().to_string();
        let other = Uuid::new_v4().to_string();
        let reserved = HashSet::from([other.clone()]);
        let page = |records: &[Value]| {
            let items = [&former, &other].map(|id| native::Session {
                id: id.clone(),
                name: "同名".into(),
                updated: 0,
                busy: false,
            });
            source_page(
                items.into(),
                "",
                &busy(records, "claude", &cwd, &cwd),
                &reserved,
                &HashSet::new(),
            )["sources"]
                .clone()
        };
        let mut retained = json!({"address":"t3","state":"live","cwd":cwd,
            "labels":{"herdr-cn.mission":"deleted","herdr-cn.agent":"claude","herdr-cn.session":former}});
        let live = page(std::slice::from_ref(&retained));
        assert_eq!(live[0]["busy"], true);
        assert_eq!(live[0]["busyReason"], "terminal");
        assert_eq!(live[1]["busyReason"], "reserved");
        retained["state"] = json!("finished");
        let finished = page(&[retained]);
        assert_eq!(finished[0]["busy"], false);
        assert!(finished[0]["busyReason"].is_null());
        assert_eq!(finished[1]["busy"], true);
        assert_eq!(finished[1]["busyReason"], "reserved");
        let unknown = page(&[json!({"address":"t4","state":"live","cwd":cwd,"argv":["claude"]})]);
        assert_eq!(unknown[0]["busyReason"], "unknown");
        assert_eq!(unknown[0]["busy"], true);
        assert_eq!(unknown[1]["busyReason"], "reserved");
    }

    #[test]
    fn native_busy_uses_local_live_argv_or_labels_and_treats_unknown_identity_conservatively() {
        let cwd = std::env::temp_dir();
        let id = Uuid::new_v4().to_string();
        let record = json!({"address":"t3","state":"live","cwd":cwd,
            "argv":["codex.exe","resume",id]});
        let check = |r: Value| busy(&[r], "codex", &cwd, &cwd);
        assert!(check(record.clone()).ids.contains(&id));
        let mut changed = record.clone();
        changed["state"] = json!("finished");
        assert!(check(changed).ids.is_empty());
        let mut changed = record.clone();
        changed["address"] = json!("other/t3");
        assert!(check(changed).ids.is_empty());
        let mut changed = record;
        changed["argv"] = json!(["codex"]);
        assert!(check(changed.clone()).unknown);
        changed["labels"] = json!({"herdr-cn.session":id,"herdr-cn.agent":"codex"});
        assert!(check(changed.clone()).ids.contains(&id));
        assert!(!check(changed).unknown);
    }

    #[test]
    fn exited_claude_is_reusable_while_another_interactive_session_runs_in_the_same_folder() {
        let tmp = std::env::temp_dir().join(format!("hcn-claude-{}", Uuid::new_v4()));
        let slug: String = tmp
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let project = tmp.join("projects").join(slug);
        let registry = tmp.join("sessions");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&registry).unwrap();
        let pid = std::process::id();
        let exited = Uuid::new_v4().to_string();
        let running = Uuid::new_v4().to_string();
        for id in [&exited, &running] {
            std::fs::write(
                project.join(format!("{id}.jsonl")),
                json!({"cwd":tmp,"sessionId":id}).to_string(),
            )
            .unwrap();
        }
        let registration = registry.join(format!("{pid}.json"));
        std::fs::write(
            &registration,
            json!({"pid":pid,"sessionId":running}).to_string(),
        )
        .unwrap();
        let records = json!([
            {"address":"t1","state":"finished","cwd":tmp,"argv":["claude","--resume",exited]},
            {"address":"t2","state":"live","cwd":tmp,"argv":["zsh"],
             "foreground":{"pid":pid,"name":"claude","argv":["claude"]},
             "status":{"app":"claude","state":"working"}}
        ]);
        for snapshot in [
            records.clone(),
            json!([{"address":"t3","state":"live","cwd":tmp,"argv":["claude"],
                    "pid":pid,"foreground":null}]),
            json!([{"address":"t3","state":"live","cwd":tmp,"pid":pid,
                    "argv":["claude","--resume",exited,"--fork-session"]}]),
        ] {
            let active = busy(snapshot.as_array().unwrap(), "claude", &tmp, &tmp);
            let page = source_page(
                native::sessions("claude", &tmp, &tmp).unwrap(),
                "",
                &active,
                &HashSet::new(),
                &HashSet::new(),
            );
            assert_eq!(page["unknown"], false);
            assert_eq!(page["sources"][0]["id"], exited);
            assert_eq!(page["sources"][0]["busy"], false);
            assert_eq!(page["sources"][1]["id"], running);
            assert_eq!(page["sources"][1]["busy"], true);
        }
        let core = with_test_rpc(move |req| {
            assert_eq!(req["method"], "terminal.list");
            Some(Ok(json!({"terminals":records})))
        });
        let resume = |id: &str| {
            verify_in(
                &core,
                "claude",
                &tmp,
                &SessionSource {
                    mode: SourceMode::Resume,
                    id: id.into(),
                },
                &tmp,
            )
        };
        let free = resume(&exited);
        assert!(resume(&running).is_err());
        std::fs::write(
            &registration,
            json!({"pid":pid+1,"sessionId":running}).to_string(),
        )
        .unwrap();
        assert!(
            resume(&exited).is_err(),
            "PID conflict must remain conservative"
        );
        std::fs::remove_dir_all(tmp).unwrap();
        free.unwrap();
    }

    #[test]
    fn interactive_shell_with_old_claude_status_has_returned_to_its_prompt() {
        let cwd = std::env::temp_dir();
        let mut shell = json!({"address":"t2","state":"live","cwd":cwd,"pid":20,"argv":["/bin/zsh"],
            "foreground":{"pid":20,"name":"zsh","argv":["-zsh"]},
            "status":{"app":"claude","state":"working"}});
        let check = |shell: &Value| busy(std::slice::from_ref(shell), "claude", &cwd, &cwd);
        assert!(!check(&shell).unknown);
        shell["foreground"]["pid"] = json!(21);
        assert!(check(&shell).unknown);
    }

    #[test]
    fn native_start_rechecks_the_cli_folder_and_busy_state_on_an_offline_core() {
        let tmp = std::env::temp_dir().join(format!("hcn-source-{}", Uuid::new_v4()));
        let dir = tmp.join("sessions/2026/10/01");
        std::fs::create_dir_all(&dir).unwrap();
        let id = Uuid::new_v4().to_string();
        let path = dir.join(format!("rollout-date-{id}.jsonl"));
        std::fs::write(
            &path,
            json!({"type":"session_meta","payload":{"id":id,"cwd":tmp,"source":"cli"}}).to_string(),
        )
        .unwrap();
        let mut source = SessionSource {
            mode: SourceMode::Resume,
            id: id.clone(),
        };
        let free = with_test_rpc(|req| {
            assert_eq!(req["method"], "terminal.list");
            Some(Ok(json!({"terminals":[]})))
        });
        let active = with_test_rpc(move |req| {
            assert_eq!(req["method"], "terminal.list");
            Some(Ok(
                json!({"terminals":[{"address":"t4","state":"live","argv":["codex","resume",id]}]}),
            ))
        });
        assert!(verify_in(&free, "codex", &tmp, &source, &tmp).is_ok());
        assert!(verify_in(&free, "codex", &dir, &source, &tmp).is_err());
        assert!(verify_in(&active, "codex", &tmp, &source, &tmp).is_err());
        source.mode = SourceMode::Fork;
        assert!(verify_in(&active, "codex", &tmp, &source, &tmp).is_ok());
        std::fs::remove_file(&path).unwrap();
        assert!(verify_in(&free, "codex", &tmp, &source, &tmp).is_err());
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
