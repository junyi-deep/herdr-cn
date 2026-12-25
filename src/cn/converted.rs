//! Transfer already-running, tool-free terminals to the native workspace.
//! Only Herdr's space label is needed for adoption. Never start a shell,
//! replay input, or manufacture a pane from a terminal address supplied by JS.
use super::*;
use herdr_cn_runtime::Permission;

const ROLE: &[&str] = &[
    "herdr-cn.route",
    "herdr-cn.mission",
    "herdr-cn.member",
    "herdr-cn.agent",
    "herdr-cn.core",
    "herdr-cn.session",
    "herdr-cn.task",
];
const SLOT: &[&str] = &[
    "herdr-cn.slot",
    "herdr-cn.slot-owner",
    "herdr-cn.slot-team",
    "herdr-cn.slot-core",
];

fn review(core: &Core, req: &Value, inherited: &[Target]) -> Result<Vec<Value>, String> {
    if req["space"].as_str().is_none_or(str::is_empty)
        || req["id"].as_str().is_none_or(str::is_empty)
        || core.hello["core"]["id"].as_str().is_none_or(str::is_empty)
    {
        return Err(CHANGED.into());
    }
    let mut plan = Vec::new();
    for t in inherited {
        if t.bound
            || t.task != "@team"
            || req["id"] != t.mission
            || t.permission != Permission::Inherit
            || !is_local_terminal(&t.terminal)
            || t.ownership.is_empty()
            || !req["release"]["roles"].as_array().is_some_and(|roles| {
                roles.iter().any(|r| {
                    r["owner"] == t.ownership
                        && r["member"] == t.member.id
                        && r["terminal"] == t.terminal
                })
            })
        {
            return Err(CHANGED.into());
        }
        let rows = adapter::route_records(core, t)?;
        let Probe::Live(receipt) = adapter::inspect_records(core, t, &rows)? else {
            return Err(CHANGED.into());
        };
        if receipt.terminal != t.terminal || receipt.session != t.session {
            return Err(CHANGED.into());
        }
        plan.push(
            json!({"member":t.member.id,"terminal":t.terminal,"owner":t.ownership,
            "agent":t.member.agent,"shell":false}),
        );
    }
    let mut live = HashMap::new();
    for row in list(core, json!({"herdr-cn.slot-team":req["id"]}))? {
        let addr = row["address"].as_str().ok_or(CHANGED)?.to_owned();
        if row["labels"]["herdr-cn.slot-team"] != req["id"] || live.insert(addr, row).is_some() {
            return Err(CHANGED.into());
        }
    }
    if !live.is_empty() {
        let snapshot = runtime()?.team_overview(&json!({"op":"team_snapshot","id":req["id"],
            "space":req["space"],"project":req["project"]}))?;
        let team = json!({"id":req["id"],"roles":snapshot["conversations"]});
        for slot in workspace_shells(core, &live, &[team])? {
            if !shell_seat(&snapshot, &slot) {
                return Err(CHANGED.into());
            }
            plan.push(json!({"member":slot["member"],"terminal":slot["terminal"],
                "owner":slot["owner"],"shell":true}));
        }
    }
    let mut unique = std::collections::HashSet::new();
    if !plan.iter().all(|p| unique.insert(p["terminal"].as_str())) {
        return Err(CHANGED.into());
    }
    Ok(plan)
}

fn matches(core: &Core, req: &Value, p: &Value, attached: bool) -> bool {
    let Ok(rec) = core.call_timeout(
        "terminal.get",
        json!({"terminal":p["terminal"]}),
        Duration::from_secs(3),
    ) else {
        return false;
    };
    let labels = &rec["labels"];
    let empty = |key: &str| labels.get(key).is_none_or(|v| v == "");
    if rec["address"] != p["terminal"]
        || rec["state"] != "live"
        || !empty("herdr.tab")
        || (if attached {
            labels["herdr.space"] != req["space"]
        } else {
            !empty("herdr.space")
        })
    {
        return false;
    }
    let local = &core.hello["core"]["id"];
    if p["shell"] == true {
        labels["herdr-cn.slot-team"] == req["id"]
            && labels["herdr-cn.slot-core"] == *local
            && labels["herdr-cn.slot-owner"] == p["owner"]
            && labels["herdr-cn.slot"] == p["member"]
            && ROLE.iter().all(|k| empty(k))
    } else {
        labels["herdr-cn.mission"] == req["id"]
            && labels["herdr-cn.core"] == *local
            && labels["herdr-cn.route"] == p["owner"]
            && labels["herdr-cn.member"] == p["member"]
            && labels["herdr-cn.task"] == "@team"
            && labels["herdr-cn.agent"] == p["agent"]
            && SLOT.iter().all(|k| empty(k))
    }
}

pub(super) fn adopt(
    core: &Core,
    req: &Value,
    inherited: &[Target],
    expected: Option<&[Value]>,
) -> Result<Vec<Value>, String> {
    let plan = review(core, req, inherited)?;
    if expected.is_some_and(|before| before != plan)
        || !plan.iter().all(|p| matches(core, req, p, false))
    {
        return Err(CHANGED.into());
    }
    if expected.is_some() {
        for p in &plan {
            if !matches(core, req, p, false) {
                return Err(CHANGED.into());
            }
            core.call_timeout(
                "terminal.label",
                json!({"terminal":p["terminal"],
                "labels":{"herdr.space":req["space"],"herdr.seen":"0"}}),
                Duration::from_secs(3),
            )
            .map_err(|_| CHANGED)?;
            if !matches(core, req, p, true) {
                return Err(CHANGED.into());
            }
        }
    }
    Ok(plan)
}

// Only after the runtime revokes the old routes. A moved/rebound terminal
// must be left alone even when the original labels become stale.
pub(super) fn clean(core: &Core, req: &Value, plan: &[Value]) {
    for p in plan {
        if !matches(core, req, p, true) {
            continue;
        }
        let mut labels = json!({});
        let keys = if p["shell"] == true { SLOT } else { ROLE };
        for key in keys {
            labels[*key] = json!("");
        }
        let _ = core.call_timeout(
            "terminal.label",
            json!({"terminal":p["terminal"],"labels":labels}),
            Duration::from_secs(3),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn clearing_routes_requires_the_same_terminal_workspace_team_and_slot() {
        let req = json!({"id":"m","space":"s"});
        let role =
            json!({"terminal":"t2","member":"dev","owner":"owner","agent":"claude","shell":false});
        let slot = json!({"terminal":"t3","member":"qa","owner":"slot","shell":true});
        let record = json!({"state":"live","address":"t2","labels":{"herdr.space":"s","herdr-cn.core":"c",
            "herdr-cn.route":"owner","herdr-cn.mission":"m","herdr-cn.member":"dev","herdr-cn.agent":"claude","herdr-cn.task":"@team"}});
        let shell = json!({"state":"live","address":"t3","labels":{"herdr.space":"s","herdr-cn.slot-team":"m","herdr-cn.slot":"qa",
            "herdr-cn.slot-core":"c","herdr-cn.slot-owner":"slot"}});
        for changed in [
            None,
            Some("herdr.space"),
            Some("herdr.tab"),
            Some("herdr-cn.core"),
            Some("herdr-cn.route"),
            Some("herdr-cn.member"),
        ] {
            let mut current = record.clone();
            let shell = shell.clone();
            if let Some(key) = changed {
                current["labels"][key] = json!("changed");
            }
            let calls = Arc::new(Mutex::new(Vec::new()));
            let checked = calls.clone();
            let mut core = crate::hc::with_test_rpc(move |rpc| {
                let p = &rpc["params"];
                match rpc["method"].as_str().unwrap() {
                    "terminal.get" => Some(Ok(if p["terminal"] == "t2" {
                        current.clone()
                    } else {
                        shell.clone()
                    })),
                    "terminal.label" => {
                        assert!(p["labels"].get("herdr.space").is_none());
                        assert!(
                            p["labels"]
                                .as_object()
                                .unwrap()
                                .iter()
                                .all(|(k, v)| k.starts_with("herdr-cn.") && v == "")
                        );
                        checked.lock().unwrap().push(p["terminal"].clone());
                        Some(Ok(json!({})))
                    }
                    _ => panic!("unexpected terminal lifecycle change"),
                }
            });
            Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"c"}});
            clean(&core, &req, &[role.clone(), slot.clone()]);
            let expected = if changed.is_none() {
                json!(["t2", "t3"])
            } else {
                json!(["t3"])
            };
            assert_eq!(json!(*calls.lock().unwrap()), expected);
        }
    }
}
