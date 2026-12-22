//! Only the pinned Core can stop a role. Shells opened after a role exits
//! have no team tools, credentials, route label or delivery privileges.
use super::{adapter, runtime};
use crate::hc::Core;
use herdr_cn_runtime::{Probe, Target, is_local_terminal};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
    time::Duration,
};

const CHANGED: &str = "会话或终端已变更，请重新核对 / Session or terminal changed";
static TRANSITION: Mutex<()> = Mutex::new(());

#[path = "converted.rs"]
mod converted;

#[path = "team_mode.rs"]
pub(super) mod mode;
#[path = "team_batch.rs"]
pub(super) mod batch;

fn list(core: &Core, labels: Value) -> Result<Vec<Value>, String> {
    core.call_timeout(
        "terminal.list",
        json!({"labels":labels}),
        Duration::from_secs(3),
    )
    .map_err(|_| CHANGED.to_string())?["terminals"]
        .as_array()
        .cloned()
        .ok_or(CHANGED.to_string())
}

fn verify_stop(core: &Core, t: &Target, expected: &str) -> Result<(), String> {
    if t.task != "@team"
        || t.bound
        || !is_local_terminal(&t.terminal)
        || !matches!(expected, "unreported" | "done" | "idle")
    {
        return Err(CHANGED.into());
    }
    adapter::codex_session::before_stop(core, t)?;
    // Recheck the full role at the last read before kill. Matching ownership
    // labels alone do not imply the same CLI session is still idle.
    for _ in 0..2 {
        let records = adapter::route_records(core, t)?;
        if records.len() != 1
            || records[0]["labels"].get("herdr.space").is_some_and(|s| s != "")
        {
            return Err(CHANGED.into());
        }
        let Probe::Live(receipt) = adapter::inspect_records(core, t, &records)? else {
            return Err(CHANGED.into());
        };
        if receipt.terminal != t.terminal
            || receipt.status != expected
            || receipt.session != t.session
        {
            return Err(CHANGED.into());
        }
    }
    Ok(())
}

fn stop(core: &Core, t: &Target, expected: &str) -> Result<(), String> {
    verify_stop(core, t, expected)?;
    kill_and_wait(core, &t.terminal)
}

fn kill_and_wait(core: &Core, addr: &str) -> Result<(), String> {
    core.call_timeout(
        "terminal.kill",
        json!({"terminal":addr}),
        Duration::from_secs(3),
    )
    .map_err(|_| "退出结果未知，请核对终端 / Stop not confirmed".to_string())?;
    for _ in 0..12 {
        // After an acknowledged kill, verify the address is gone from the
        // full live list. A lost or changed label alone is inconclusive.
        if !list(core, json!({}))?.iter().any(|r| r["address"] == addr) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Err("尚未确认终端退出 / Terminal exit not confirmed".into())
}

fn shell_record(record: &Value, labels: &Value) -> bool {
    record["labels"]["herdr-cn.task"].is_null()
        && record["labels"]["herdr-cn.route"].is_null()
        && record["labels"]["herdr.space"]
            .as_str()
            .is_none_or(str::is_empty)
        && labels
            .as_object()
            .is_some_and(|obj| obj.iter().all(|(k, v)| record["labels"][k] == *v))
}

fn close_shell(core: &Core, addr: &str, labels: Value) -> Result<(), String> {
    if !is_local_terminal(addr) {
        return Err(CHANGED.into());
    }
    let response = core
        .call_timeout(
            "terminal.list",
            json!({"all":true,"labels":labels}),
            Duration::from_secs(3),
        )
        .map_err(|_| CHANGED.to_string())?;
    let records = response["terminals"].as_array().ok_or(CHANGED)?;
    // A missing label or a reused address is not proof of exit. A previously
    // finished shell can share a role's slot, but never its active address.
    let mut matches = records
        .iter()
        .filter(|r| r["address"] == addr || r["state"] == "live");
    let record = matches.next().ok_or(CHANGED)?;
    if matches.next().is_some() || record["address"] != addr || !shell_record(record, &labels) {
        return Err(CHANGED.into());
    }
    match (record["state"].as_str(), record["reason"].as_str()) {
        (Some("finished"), Some("exited" | "killed")) => Ok(()),
        (Some("live"), _) => kill_and_wait(core, addr),
        _ => Err(CHANGED.into()),
    }
}

fn close_extra_on(
    core: &Core,
    expected: &str,
    team: &str,
    key: &str,
    addr: &str,
) -> Result<(), String> {
    if expected.is_empty()
        || core.hello["core"]["id"] != expected
        || team.is_empty()
        || !extra_key(key)
    {
        return Err(CHANGED.into());
    }
    close_shell(
        core,
        addr,
        shell_labels(core, &json!({"id":team,"member":key,"owner":key})),
    )
}

fn extra_key(key: &str) -> bool {
    key.strip_prefix("@shell-")
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(crate) fn close_extra(core: &str, team: &str, key: &str, addr: &str) -> Result<(), String> {
    let _guard = TRANSITION
        .try_lock()
        .map_err(|_| "请稍候 / A role change is in progress".to_string())?;
    let current = adapter::connection()?;
    close_extra_on(&current, core, team, key, addr)
}

fn shell_labels(core: &Core, r: &Value) -> Value {
    json!({"herdr-cn.slot":r["member"],"herdr-cn.slot-owner":r["owner"],
        "herdr-cn.slot-team":r["id"],"herdr-cn.slot-core":core.hello["core"]["id"]})
}

fn offline_seat(roles: &Value, shell: &Value) -> bool {
    roles.as_array().is_some_and(|rows| {
        rows.iter().any(|s| {
            s["member"] == shell["member"]
                && s["owner"] == shell["owner"]
                && s["closed"] != true
                && matches!(s["status"].as_str(), Some("exited" | "offline"))
        })
    })
}

// The window can review attached and hidden shell slots from the live
// subscription without doing any RPC. A slot is unique only within its team.
pub(crate) fn workspace_shells(
    core: &Core,
    live: &HashMap<String, Value>,
    reviewed: &[Value],
) -> Result<Vec<Value>, String> {
    let mut teams = HashMap::new();
    for team in reviewed {
        let id = team["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(CHANGED)?;
        if teams.insert(id, team).is_some() {
            return Err(CHANGED.into());
        }
    }
    let mut slots = BTreeMap::new();
    for (addr, record) in live {
        let labels = &record["labels"];
        let Some(id) = labels["herdr-cn.slot-team"].as_str() else {
            continue;
        };
        let Some(team) = teams.get(id) else { continue };
        let member = labels["herdr-cn.slot"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(CHANGED)?;
        let owner = labels["herdr-cn.slot-owner"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(CHANGED)?;
        let claim = json!({"id":id,"member":member,"owner":owner,"terminal":addr,"core":core.hello["core"]["id"]});
        let valid_seat = if extra_key(member) {
            owner == member
        } else {
            offline_seat(&team["roles"], &claim)
        };
        if !valid_seat
            || claim["core"].as_str().is_none_or(str::is_empty)
            || !is_local_terminal(addr)
            || record["address"] != *addr
            || record["state"] != "live"
            || !shell_record(record, &shell_labels(core, &claim))
            || slots.insert((id, member), claim).is_some()
        {
            return Err(CHANGED.into());
        }
    }
    Ok(slots.into_values().collect())
}

// The subscription may be one event behind. Do not let a new or relabelled
// shell escape review, or treat a reused local address as a reviewed shell.
fn check_shell_list(core: &Core, reviewed: &[Value], shells: &[Value]) -> Result<(), String> {
    let mut live = HashMap::new();
    if !reviewed.is_empty() {
        for row in list(core, json!({}))? {
            let address = row["address"].as_str().ok_or(CHANGED)?.to_owned();
            if live.insert(address, row).is_some() {
                return Err(CHANGED.into());
            }
        }
    }
    if workspace_shells(core, &live, reviewed)? != shells {
        return Err(CHANGED.into());
    }
    Ok(())
}

fn shell_seat(snapshot: &Value, shell: &Value) -> bool {
    fn contains(node: &Value, key: &Value) -> bool {
        node == key
            || (node.is_object() && (contains(&node["a"], key) || contains(&node["b"], key)))
    }
    let key = &shell["member"];
    let team = &snapshot["team"];
    team["id"] == shell["id"]
        && team["layout"]
            .as_array()
            .is_some_and(|tabs| tabs.iter().any(|tab| contains(tab, key)))
        && (key.as_str().is_some_and(extra_key) || offline_seat(&snapshot["conversations"], shell))
}

pub(crate) fn delete_workspace_teams(
    core: &Core,
    spaces: &[String],
    reviewed: &[Value],
    shells: &[Value],
    confirm_idle: bool,
) -> Result<(), String> {
    let _guard = TRANSITION
        .try_lock()
        .map_err(|_| "请稍候 / A role change is in progress".to_string())?;
    let rt = runtime()?;
    let current = || {
        if std::ptr::eq(adapter::connection()?.as_ref(), core) {
            Ok(())
        } else {
            Err(CHANGED.to_string())
        }
    };
    let preflight = || {
        current()?;
        check_shell_list(core, reviewed, shells)?;
        for team in reviewed {
            let mut owned = shells.iter().filter(|s| s["id"] == team["id"]).peekable();
            if owned.peek().is_none() {
                continue;
            }
            let snapshot = rt.request(json!({"op":"team_snapshot","space":team["space"],
                "project":team["project"],"id":team["id"],"size":1}))?;
            if !owned.all(|s| shell_seat(&snapshot, s)) {
                return Err(CHANGED.to_string());
            }
        }
        Ok(())
    };
    preflight()?;
    rt.delete_workspace_teams(
        spaces,
        reviewed,
        confirm_idle,
        |target, status| {
            current()?;
            stop(core, target, status)
        },
        || {
            // Role stops can take long enough for other terminals to change.
            // Repeat the full check before touching any independent shell.
            preflight()?;
            for shell in shells {
                current()?;
                close_shell(
                    core,
                    shell["terminal"].as_str().ok_or(CHANGED)?,
                    shell_labels(core, shell),
                )?;
            }
            if !shells.is_empty() {
                check_shell_list(core, reviewed, &[])?;
            }
            current()
        },
    )
}

fn existing(core: &Core, r: &Value) -> Result<Option<String>, String> {
    let labels = shell_labels(core, r);
    let rows = list(core, labels.clone())?;
    let mut candidates = rows.iter().filter(|row| row["state"] == "live");
    let Some(row) = candidates.next() else {
        return Ok(None);
    };
    if candidates.next().is_some() || !shell_record(row, &labels) {
        return Err(CHANGED.into());
    }
    row["address"]
        .as_str()
        .filter(|id| is_local_terminal(id))
        .map(|s| Some(s.to_owned()))
        .ok_or(CHANGED.into())
}

fn shell(core: &Core, r: &Value) -> Result<Value, String> {
    let snapshot = runtime()?
        .request(json!({"op":"team_snapshot","id":r["id"],"space":r["space"],
        "project":r["project"],"size":1}))?;
    if !offline_seat(&snapshot["conversations"], r) {
        return Err(CHANGED.into());
    }
    let address = if let Some(address) = existing(core, r)? {
        address
    } else {
        let folder = snapshot["team"]["crew"]["members"]
            .as_array()
            .and_then(|members| members.iter().find(|m| m["id"] == r["member"]))
            .and_then(|m| {
                ["worktree", "cwd"]
                    .iter()
                    .find_map(|key| m[*key].as_str().filter(|p| !p.is_empty()))
            })
            .unwrap_or(r["project"].as_str().ok_or(CHANGED)?);
        core.run(
            vec![],
            Some(folder.to_owned()),
            shell_labels(core, r),
            None,
            None,
            json!({}),
        )
        .map_err(|_| "未确认命令行是否打开，请核对本机终端 / Shell launch unconfirmed".to_owned())?
    };
    if !is_local_terminal(&address) {
        return Err(CHANGED.into());
    }
    Ok(json!({"terminal":address}))
}

pub(super) fn permission(req: Value) -> Result<Value, String> {
    let rt = runtime()?;
    if req["confirm_replace"] != true {
        return rt.request(req);
    }
    let _guard = TRANSITION
        .try_lock()
        .map_err(|_| "请稍候 / A role change is in progress".to_string())?;
    let launch_options = req["op"] == "team_launch_args";
    let mode = if launch_options {
        None
    } else {
        Some(serde_json::from_value(req["permission"].clone())
            .map_err(|_| "小队权限无效 / Invalid team permission")?)
    };
    let changes = req["changes"].clone();
    // Keep one Core generation for both probes and stops. Pure settings
    // changes (e.g. offline roles) do not require a connection.
    let connection = adapter::connection();
    let core = || connection.as_deref().map_err(Clone::clone);
    rt.request_with_restart(
        req,
        |t| {
            let state = adapter::inspect(core()?, t)?;
            if matches!(state, Probe::Live(_)) {
                if launch_options {
                    let role = changes.as_array().and_then(|roles| roles.iter().find(|row|
                        row["member"] == t.member.id && row["owner"] == t.ownership)).ok_or(CHANGED)?;
                    let mut next = t.clone();
                    next.member.args = serde_json::from_value(role["args"].clone()).map_err(|_| CHANGED)?;
                    adapter::check_restart(&next, t.permission)
                        .map_err(|e| format!("@{} · {e}", t.member.id))?;
                    adapter::codex_session::before_stop(core()?, t)
                        .map_err(|e| format!("@{} · {e}", t.member.id))?;
                } else if t.member.agent == "claude" {
                    adapter::check_restart(t, mode.ok_or(CHANGED)?)
                        .map_err(|e| format!("@{} · {e}", t.member.id))?;
                }
            }
            Ok(state)
        },
        |t, expected| stop(core()?, t, expected),
    )
}

pub(super) fn action(req: Value) -> Result<Value, String> {
    let _guard = TRANSITION
        .try_lock()
        .map_err(|_| "请稍候 / A role change is in progress".to_string())?;
    let core = adapter::connection()?;
    action_locked(req,&core)
}

fn action_locked(req: Value, core: &Core) -> Result<Value, String> {
    let rt = runtime()?;
    let op = req["op"].as_str().unwrap_or("");
    if op == "team_shell" {
        return shell(core, &req);
    }
    if op == "team_delete" {
        if req["release"]["convert"] == true {
            return convert(rt, core, &req);
        }
        return rt.delete_releasing_roles(req, |t, status| stop(core, t, status));
    }
    let mut stopped = false;
    let mut result = if matches!(op, "team_close" | "team_offline") {
        rt.request_stop(req.clone(), |t, expected| {
            stop(core, t, expected)?;
            stopped = true;
            Ok(())
        })?
    } else {
        rt.request(req.clone())?
    };
    if result["replayed"] == true {
        return Ok(result);
    }
    if op == "team_offline" && stopped {
        match shell(core, &req) {
            Ok(view) => result["terminal"] = view["terminal"].clone(),
            Err(e) => result["warning"] = json!(e),
        }
    } else if matches!(op, "team_close" | "team_online" | "team_remove") {
        // A shell can contain independent work. On reconnect/remove keep it
        // in an ordinary workspace tab. Only an explicitly reviewed close
        // may end that exact shell.
        let settle = || -> Result<(), String> {
            let Some(address) = existing(core, &req)? else {
                return Ok(());
            };
            if op == "team_close" && req["shell_terminal"] == address {
                return close_shell(core, &address, shell_labels(core, &req));
            }
            core.call("terminal.label",json!({"terminal":address,"labels":{"herdr.space":req["space"],
                "herdr-cn.slot":"","herdr-cn.slot-owner":"","herdr-cn.slot-team":"","herdr-cn.slot-core":""}}))
                .map_err(|_|"原命令行仍在运行，请核对终端 / The original shell is still running".to_string())?;
            Ok(())
        };
        if let Err(e) = settle() {
            result["warning"] = json!(e);
        }
    }
    Ok(result)
}

fn convert(rt: &herdr_cn_runtime::Runtime, core: &Core, req: &Value) -> Result<Value, String> {
    let current = || {
        if adapter::connection().is_ok_and(|c| std::ptr::eq(c.as_ref(), core)) {
            Ok(())
        } else {
            Err(CHANGED.to_string())
        }
    };
    let mut adopted = Vec::new();
    let result = rt.delete_converting_roles(
        req.clone(),
        |roles, inherited| {
            current()?;
            let plan = converted::adopt(core, req, inherited, None)?;
            let mut prepared = Vec::new();
            for (t, status) in roles {
                verify_stop(core, t, status)?;
                prepared.push(adapter::converted_launch::prepare(
                    core, t, req["space"].as_str().ok_or(CHANGED)?,
                )?);
            }
            current()?;
            Ok((prepared, plan))
        },
        |t, status| {
            current()?;
            adapter::converted_launch::verify_history(core, t)?;
            verify_stop(core, t, status)?;
            current()?;
            kill_and_wait(core, &t.terminal)
        },
        |(mut prepared, plan), inherited| {
            let mut addresses = Vec::new();
            for item in &mut prepared {
                current()?;
                addresses.push(item.launch(core)?);
            }
            // Start all verified resumes once. Poll only read-only receipts,
            // bounded for the whole roster, then adopt the retained terminals.
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                current()?;
                let mut ready = true;
                for (item, addr) in prepared.iter().zip(&addresses) {
                    ready &= item.verified(core, addr)?;
                }
                if ready { break; }
                if std::time::Instant::now() >= deadline {
                    return Err(CHANGED.into());
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            current()?;
            adopted = converted::adopt(core, req, inherited, Some(&plan))?;
            current()?;
            Ok(addresses)
        },
    ).map_err(|e| if e.starts_with("[CN_HISTORY]") {
        "[CN_HISTORY] 未确认原生会话历史 / Original conversation not verified"
    } else if e.starts_with("[CN_PREFLIGHT]") {
        "[CN_PREFLIGHT] 请核对角色状态与启动参数 / Check role state and options"
    } else {
        "[CN_PARTIAL] 请核对角色和普通标签，勿重复执行 / Check roles and ordinary tabs before retrying"
    })?;
    if current().is_ok() {
        converted::clean(core, req, &adopted);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    const KEY: &str = "@shell-0123456789abcdef0123456789abcdef";
    fn fake(mut f: impl FnMut(Value) -> Value + Send + 'static) -> Arc<Core> {
        let mut core = crate::hc::with_test_rpc(move |req| Some(Ok(f(req))));
        Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"local"}});
        core
    }

    fn slot(team: &str, member: &str, owner: &str, address: &str) -> Value {
        json!({"address":address,"state":"live","labels":{"herdr-cn.slot-team":team,
            "herdr-cn.slot-core":"local","herdr-cn.slot":member,"herdr-cn.slot-owner":owner}})
    }

    #[test]
    fn workspace_shells_only_review_bound_offline_or_extra_slots() {
        let core = fake(|_| panic!("window review must not issue Core calls"));
        let reviewed = [
            json!({"id":"m","roles":[{"member":"dev","owner":"route","status":"offline","closed":false}]}),
        ];
        let mut live = HashMap::from([
            ("t1".to_string(), slot("m", "dev", "route", "t1")),
            ("t2".to_string(), slot("m", KEY, KEY, "t2")),
            ("t3".to_string(), slot("other", KEY, KEY, "t3")),
        ]);
        let claims = workspace_shells(&core, &live, &reviewed).unwrap();
        assert_eq!(claims.len(), 2);
        assert_eq!(claims[0]["terminal"], "t2");
        assert_eq!(claims[1]["terminal"], "t1");
        let snapshot = json!({"team":{"id":"m","layout":[{"axis":"row","a":KEY,"b":"dev"}]},
            "conversations":reviewed[0]["roles"]});
        assert!(claims.iter().all(|s| shell_seat(&snapshot, s)));
        for (pointer, value, i) in [
            ("/team/id", json!("elsewhere"), 0),
            ("/team/layout/0/a", json!("other"), 0),
            ("/conversations/0/owner", json!("new"), 1),
            ("/conversations/0/closed", json!(true), 1),
            ("/conversations/0/status", json!("closed"), 1),
            ("/conversations/0/status", json!("idle"), 1),
        ] {
            let mut conflicting = snapshot.clone();
            *conflicting.pointer_mut(pointer).unwrap() = value;
            assert!(!shell_seat(&conflicting, &claims[i]));
        }
        for (field, value) in [
            ("herdr-cn.slot-core", "previous"),
            ("herdr-cn.slot-owner", "changed"),
            ("herdr-cn.slot", "other"),
            ("herdr-cn.task", "@team"),
            ("herdr-cn.route", "route"),
            ("herdr.space", "ordinary"),
        ] {
            let mut stale = live.clone();
            stale.get_mut("t1").unwrap()["labels"][field] = json!(value);
            assert!(workspace_shells(&core, &stale, &reviewed).is_err());
        }
        live.insert("t4".to_string(), slot("m", KEY, KEY, "t4"));
        assert!(workspace_shells(&core, &live, &reviewed).is_err());
        live.remove("t4");
        live.insert("m/t4".to_string(), slot("m", KEY, KEY, "m/t4"));
        live.remove("t2");
        assert!(workspace_shells(&core, &live, &reviewed).is_err());
    }

    #[test]
    fn workspace_shell_stop_verifies_the_review_and_leaves_other_teams_alone() {
        // Isolate the process-wide runtime and connection, like the window tests.
        const MARKER: &str = "HERDR_TEST_WORKSPACE_SHELLS";
        const TEST: &str = "cn::team_control::tests::workspace_shell_stop_verifies_the_review_and_leaves_other_teams_alone";
        let Ok(token) = std::env::var(MARKER) else {
            let token = uuid::Uuid::new_v4().to_string();
            let root = std::env::temp_dir().join(&token);
            std::fs::create_dir(&root).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(MARKER, &token)
                .env("HERDR_CN_HOME", &root)
                .output()
                .unwrap();
            std::fs::remove_dir_all(root).unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        };
        let root = std::env::temp_dir().join(uuid::Uuid::parse_str(&token).unwrap().to_string());
        assert_eq!(crate::mods::app_dir(), root);
        let live = Arc::new(Mutex::new(HashMap::<String, Value>::new()));
        let rows = live.clone();
        let core = fake(move |req| {
            let mut rows = rows.lock().unwrap();
            if req["method"] == "terminal.kill" {
                assert_eq!(req["params"]["terminal"], "t1");
                rows.remove("t1").unwrap();
                return json!({});
            }
            assert_eq!(req["method"], "terminal.list");
            let labels = req["params"]["labels"].as_object().unwrap();
            let matched = rows
                .values()
                .filter(|r| labels.iter().all(|(k, v)| r["labels"][k] == *v))
                .collect::<Vec<_>>();
            json!({"terminals":matched})
        });
        assert!(crate::cn::start(core.clone()));
        let rt = runtime().unwrap();
        let id = rt
            .request(
                json!({"op":"team_create","space":"s","project":root,"name":"Demo","layout":[KEY]}),
            )
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let reviewed = [json!({"id":id,"name":"Demo","space":"s","project":root,"roles":[]})];
        live.lock()
            .unwrap()
            .insert("t1".into(), slot(&id, KEY, KEY, "t1"));
        live.lock()
            .unwrap()
            .insert("t2".into(), slot("other", KEY, KEY, "t2"));
        let shells = workspace_shells(&core, &live.lock().unwrap(), &reviewed).unwrap();
        let commit = |selection: &[Value]| {
            delete_workspace_teams(&core, &["s".into()], &reviewed, selection, false)
        };
        assert!(commit(&[]).is_err());
        assert_eq!(live.lock().unwrap().len(), 2);
        assert!(rt.deleted_team(&id).unwrap().is_none());
        commit(&shells).unwrap();
        assert!(rt.deleted_team(&id).unwrap().is_some());
        assert!(live.lock().unwrap().contains_key("t2"));
        assert!(commit(&shells).is_err());
        crate::cn::shutdown();
    }

    #[test]
    fn extra_shell_checks_generation_owner_and_confirmed_exit() {
        let labels = json!({"herdr-cn.slot":KEY,"herdr-cn.slot-team":"m","herdr-cn.slot-owner":KEY,"herdr-cn.slot-core":"local"});
        let record = json!({"address":"t1b","state":"live","labels":labels});
        let kills = Arc::new(AtomicUsize::new(0));
        let count = kills.clone();
        let core = fake(move |req| {
            if req["method"] == "terminal.kill" {
                assert_eq!(req["params"]["terminal"], "t1b");
                count.fetch_add(1, Ordering::SeqCst);
                return json!({});
            }
            assert_eq!(req["method"], "terminal.list");
            if req["params"]["all"] != true {
                return json!({"terminals":[]});
            }
            let mut current = record.clone();
            let requested = &req["params"]["labels"];
            if requested["herdr-cn.slot-team"] == "missing" {
                return json!({"terminals":[]});
            }
            if requested["herdr-cn.slot-team"] == "duplicate" {
                current["labels"] = requested.clone();
                return json!({"terminals":[current,current]});
            }
            if requested["herdr-cn.slot-team"] == "changed" {
                current["labels"] = requested.clone();
                current["labels"]["herdr-cn.slot-owner"] = json!("old");
            }
            if requested["herdr-cn.slot-team"] == "role" {
                current["labels"] = requested.clone();
                current["labels"]["herdr-cn.task"] = json!("@team");
            }
            if matches!(
                requested["herdr-cn.slot-team"].as_str(),
                Some("lost" | "exited" | "killed")
            ) {
                current["labels"] = requested.clone();
                current["state"] = json!("finished");
                current["reason"] = requested["herdr-cn.slot-team"].clone();
            }
            json!({"terminals":[current]})
        });
        for team in ["missing", "duplicate", "changed", "role", "lost", "other"] {
            assert!(close_extra_on(&core, "local", team, KEY, "t1b").is_err());
        }
        assert!(close_extra_on(&core, "prior", "m", KEY, "t1b").is_err());
        assert!(close_extra_on(&core, "local", "m", "dev", "t1b").is_err());
        assert!(close_extra_on(&core, "local", "m", KEY, "peer/t1b").is_err());
        assert!(close_extra_on(&core, "local", "m", KEY, "t2").is_err());
        for team in ["exited", "killed"] {
            close_extra_on(&core, "local", team, KEY, "t1b").unwrap();
        }
        assert_eq!(kills.load(Ordering::SeqCst), 0);
        close_extra_on(&core, "local", "m", KEY, "t1b").unwrap();
        assert_eq!(kills.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn last_read_must_still_be_idle_and_outside_regular_tabs() {
        let bin = std::env::current_exe().unwrap();
        let target = Target {
            mission: "m".into(),
            team_name: "Demo".into(),
            task: "@team".into(),
            ownership: "route".into(),
            terminal: "t1".into(),
            session: String::new(),
            source: None,
            bound: false,
            permission: herdr_cn_runtime::Permission::Inherit,
            member: serde_json::from_value(
                json!({"id":"dev","agent":"codex","cwd":bin.parent().unwrap(),"cli":bin}),
            )
            .unwrap(),
        };
        for (activity, space) in [("working", ""), ("idle", "ordinary")] {
            let bin = bin.clone();
            let reads = Arc::new(AtomicUsize::new(0));
            let count = reads.clone();
            let core = fake(move |req| {
                assert_eq!(req["method"], "terminal.list");
                assert_eq!(req["params"]["all"], true);
                let last = count.fetch_add(1, Ordering::SeqCst) != 0;
                let status = if last { activity } else { "idle" };
                json!({"terminals":[{"state":"live","address":"t1","argv":[bin],"status":status,
                    "cwd":bin.parent().unwrap(),"labels":{"herdr-cn.core":"local","herdr-cn.route":"route",
                    "herdr.space":if last { space } else { "" },
                    "herdr-cn.mission":"m","herdr-cn.task":"@team","herdr-cn.member":"dev","herdr-cn.agent":"codex"}}]})
            });
            assert!(stop(&core, &target, "idle").is_err());
            assert_eq!(reads.load(Ordering::SeqCst), 2);
        }
    }
}
