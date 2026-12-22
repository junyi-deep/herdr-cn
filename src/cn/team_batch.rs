//! A batch is a reviewed set of independent role transitions, never a Core
//! wildcard kill. The regular runtime owns each stop intent and replacement.
use super::*;
use herdr_cn_runtime::Runtime;

const RETRY: &str = "角色状态已变更，请重新核对 / Role changed. Review again.";
const NO_HISTORY: &str =
    "无法核对原会话 ID，已保留原状 / Cannot verify the session ID. Left unchanged.";

fn review(req: &Value, snapshot: &Value) -> Result<Value, String> {
    let team = &snapshot["team"];
    if !["id", "space", "project"]
        .iter()
        .all(|&k| team[k].is_string() && team[k] == req[k])
        || !matches!(req["action"].as_str(), Some("online" | "offline"))
    {
        return Err(CHANGED.into());
    }
    let online = req["action"] == "online";
    let mut roles = vec![];
    let rows = snapshot["conversations"].as_array().ok_or(CHANGED)?;
    let members = team["crew"]["members"].as_array().ok_or(CHANGED)?;
    if rows.len() != members.len() {
        return Err(CHANGED.into());
    }
    for p in members {
        let r = rows
            .iter()
            .find(|r| r["member"] == p["id"] && r["owner"].is_string())
            .ok_or(CHANGED)?;
        let live = r["terminal"].as_str().is_some_and(is_local_terminal);
        let stopped = r["retryable"] == true;
        let skip = if online { live } else { stopped };
        let reason = if skip {
            ""
        } else if online && r["needs_new"] == true {
            NO_HISTORY
        } else if online && !stopped || !online && !live {
            RETRY
        } else if !online
            && !r["session"]
                .as_str()
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok_and(|u| !u.is_nil()))
        {
            NO_HISTORY
        } else {
            ""
        };
        roles.push(json!({"member":p["id"],"agent":p["agent"],"owner":r["owner"],"permission":r["permission"],
            "status":r["status"],"terminal":r["terminal"],"session":r["session"],"skip":skip,"reason":reason}));
    }
    Ok(
        json!({"id":team["id"],"name":team["name"],"space":team["space"],"project":team["project"],
        "action":req["action"],"roles":roles}),
    )
}

fn execute(
    req: &Value,
    current: &Value,
    mut transition: impl FnMut(Value) -> Result<(), String>,
) -> Result<Value, String> {
    let prior = &req["expected"];
    let key = req["operation_id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or(CHANGED)?;
    let online = current["action"] == "online";
    let roles = current["roles"].as_array().ok_or(CHANGED)?;
    if req["confirmed"] != true
        || !["id", "space", "project", "action", "name"]
            .iter()
            .all(|&k| current[k] == prior[k])
        || !prior["roles"].as_array().is_some_and(|old| {
            old.len() == roles.len()
                && old
                    .iter()
                    .zip(roles)
                    .all(|(a, b)| a["member"] == b["member"])
        })
    {
        return Err(CHANGED.into());
    }
    let mut results = vec![];
    for (i, r) in roles.iter().enumerate() {
        let state = if r["skip"] == true {
            Ok("skipped")
        } else if *r != prior["roles"][i] {
            Err(RETRY.into())
        } else if let Some(error) = r["reason"].as_str().filter(|s| !s.is_empty()) {
            Err(error.to_owned())
        } else if online && r["permission"] == "full" && req["confirm_full"] != true {
            Err("请确认完全授权 / Confirm full access".into())
        } else {
            let item = json!({"op":if online{"team_online"}else{"team_close"},"id":current["id"],
                "space":current["space"],"project":current["project"],"member":r["member"],
                "expected_status":r["status"],"expected_terminal":r["terminal"],"expected_session":r["session"],
                "owner":r["owner"],"permission":r["permission"],"confirmed":true,
                "confirm_full":online && r["permission"]=="full","operation_id":format!("batch-{key}-{i}")});
            transition(item).map(|()| if online { "starting" } else { "offline" })
        };
        results.push(match state {
            Ok(s) => json!({"member":r["member"],"state":s,"error":""}),
            Err(e) => json!({"member":r["member"],"state":"failed","error":e}),
        });
    }
    Ok(json!({"id":current["id"],"action":current["action"],"roles":results}))
}

fn transition(rt: &Runtime, core: &std::sync::Arc<Core>, item: Value) -> Result<(), String> {
    let connected = || adapter::connection().is_ok_and(|c| std::sync::Arc::ptr_eq(&c, core));
    if !connected() {
        return Err(CHANGED.into());
    }
    if item["op"] == "team_online" {
        // Even after a lost host reply a still-running role must not acquire a
        // second terminal. An offline shell has its own independent lifecycle.
        if list(core, json!({"herdr-cn.route":item["owner"]}))?
            .iter()
            .any(|r| r["state"] == "live")
        {
            return Err(RETRY.into());
        }
        action_locked(item, core)?;
    } else {
        rt.request_force_close(item, |t, status| {
            if t.bound || t.task != "@team" || !is_local_terminal(&t.terminal) || !connected() {
                return Err(CHANGED.into());
            }
            adapter::check_restart(t, t.permission)?;
            adapter::codex_session::before_stop(core, t)?;
            let rows = list(core, json!({"herdr-cn.route":t.ownership}))?;
            if rows.len() != 1
                || rows[0]["labels"]["herdr.space"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
                || !matches!(adapter::inspect_records(core,t,&rows)?, Probe::Live(r)
                    if r.terminal==t.terminal && r.session==t.session && r.status==status)
                || !connected()
            {
                return Err(CHANGED.into());
            }
            kill_and_wait(core, &t.terminal)
        })?;
    }
    Ok(())
}

pub(in crate::cn) fn run(req: &Value) -> Result<Value, String> {
    let _guard = TRANSITION
        .try_lock()
        .map_err(|_| "请等待当前角色操作完成 / Another operation is in progress".to_string())?;
    let rt = runtime()?;
    let snapshot=rt.request(json!({"op":"team_snapshot","space":req["space"],"project":req["project"],"id":req["id"],"size":1}))?;
    let current = review(req, &snapshot)?;
    if req["op"] == "team_batch_review" {
        return Ok(current);
    }
    let core = adapter::connection()?;
    execute(req, &current, |item| transition(rt, &core, item))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(action: &str) -> (Value, Value) {
        let mut req = json!({"action":action,"id":"m","space":"s","project":"/p","confirmed":true,"operation_id":"user1"});
        let snapshot = json!({"team":{"id":"m","space":"s","project":"/p","name":"team","crew":{"members":[
            {"id":"one","agent":"claude"},{"id":"two","agent":"codex"},{"id":"three","agent":"claude"}]}},
            "conversations":[
                {"member":"one","owner":"owner1","permission":"inherit","terminal":"t3","status":"working","session":uuid::Uuid::new_v4().to_string()},
                {"member":"two","owner":"owner2","permission":"full","terminal":"","retryable":true,"status":"offline","session":uuid::Uuid::new_v4().to_string()},
                {"member":"three","owner":"owner3","terminal":"t4","status":"idle","session":uuid::Uuid::new_v4().to_string()}]});
        let current = review(&req, &snapshot).unwrap();
        req["expected"] = current.clone();
        (req, current)
    }
    #[test]
    fn batch_force_stop_is_scoped_confirmed_and_partial() {
        let (mut req, current) = sample("offline");
        req["confirmed"] = json!(false);
        assert!(execute(&req, &current, |_| panic!()).is_err());
        req["confirmed"] = json!(true);
        let mut ops = vec![];
        let out = execute(&req, &current, |item| {
            assert_eq!(item["op"], "team_close");
            assert_eq!(item["id"], "m");
            ops.push(item["operation_id"].clone());
            if item["member"] == "one" {
                return Err("stop failed".into());
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(ops.len(), 2);
        assert_ne!(ops[0], ops[1]);
        assert_eq!(out["roles"][0]["state"], "failed");
        assert_eq!(out["roles"][1]["state"], "skipped");
        assert_eq!(out["roles"][2]["state"], "offline");
        req["expected"]["space"] = json!("other");
        assert!(execute(&req, &current, |_| panic!()).is_err());
    }
    #[test]
    fn batch_online_skips_live_and_never_substitutes_a_role() {
        let (mut req, mut current) = sample("online");
        assert_eq!(
            execute(&req, &current, |_| panic!()).unwrap()["roles"][1]["state"],
            "failed"
        );
        req["confirm_full"] = json!(true);
        let out = execute(&req, &current, |item| {
            assert_eq!(item["op"], "team_online");
            assert_eq!(item["owner"], "owner2");
            assert!(item.get("confirm_new").is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(out["roles"][1]["state"], "starting");
        current["roles"][1]["owner"] = json!("replacement");
        assert_eq!(
            execute(&req, &current, |_| panic!()).unwrap()["roles"][1]["state"],
            "failed"
        );
    }
}
