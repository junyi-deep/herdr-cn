//! Read-only review and the window's confirmed team-mode transition. The
//! ordinary CN request dispatcher has no write endpoint for this setting.
use super::*;
use herdr_cn_runtime::Runtime;

struct Review {
    raw: Value,
    shown: Value,
    targets: Vec<Target>,
    checked: HashMap<String, Probe>,
}

fn review(rt: &Runtime, core: &Core) -> Result<Review, String> {
    let (raw, targets) = rt.review_team_mode()?;
    let mut shown = raw.clone();
    let teams = shown["teams"].as_array_mut().ok_or(CHANGED)?;
    let records = if teams.is_empty() {
        vec![]
    } else {
        core.call_timeout("terminal.list", json!({"all":true}), Duration::from_secs(3))
            .map_err(|_| CHANGED)?["terminals"]
            .as_array_mut()
            .map(std::mem::take)
            .ok_or(CHANGED)?
    };
    let mut live = HashMap::new();
    let mut by_owner = HashMap::<String, Vec<Value>>::new();
    for r in records {
        if r["state"] == "live" && r["labels"]["herdr-cn.slot-team"].is_string() {
            let addr = r["address"].as_str().ok_or(CHANGED)?;
            if live.insert(addr.to_owned(), r.clone()).is_some() {
                return Err(CHANGED.into());
            }
        }
        if let Some(owner) = r["labels"]["herdr-cn.route"].as_str() {
            by_owner.entry(owner.into()).or_default().push(r);
        }
    }
    let mut checked = HashMap::new();
    for t in &targets {
        if t.bound || t.task != "@team" || !is_local_terminal(&t.terminal) {
            continue;
        }
        let rows = by_owner.get(&t.ownership).map_or(&[][..], Vec::as_slice);
        if rows.iter().any(|r| {
            r["labels"]["herdr.space"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        }) {
            continue;
        }
        let result = adapter::inspect_records(core, t, rows)?;
        if matches!(&result,Probe::Live(r)|Probe::Resumable(r) if
            r.session==t.session && r.terminal==t.terminal)
        {
            checked.insert(t.ownership.clone(), result);
        }
    }
    let mut shells = vec![];
    for team in teams {
        let id = team["id"].as_str().ok_or(CHANGED)?.to_owned();
        for role in team["roles"].as_array_mut().ok_or(CHANGED)? {
            if matches!(
                role["status"].as_str(),
                Some("failed" | "offline" | "exited")
            ) {
                continue;
            }
            match checked.get(role["owner"].as_str().ok_or(CHANGED)?) {
                Some(Probe::Live(r)) => role["status"] = json!(r.status),
                Some(Probe::Resumable(_)) => {
                    role["status"] = json!("exited");
                    role["terminal"] = json!("");
                }
                _ => {
                    role["status"] = json!("unverified");
                    role["terminal"] = json!("");
                }
            }
        }
        let active = std::slice::from_ref(&*team);
        match workspace_shells(core, &live, active) {
            Ok(items)
                if items.iter().all(|s| {
                    shell_seat(&json!({"team":team,"conversations":team["roles"]}), s)
                }) =>
            {
                shells.extend(items)
            }
            _ => shells.push(json!({"id":id,"status":"unverified","terminal":""})),
        }
    }
    shown["shells"] = Value::Array(shells);
    shown["core"] = core.hello["core"]["id"].clone();
    Ok(Review {
        raw,
        shown,
        targets,
        checked,
    })
}

pub(crate) fn team_mode() -> Result<Value, String> {
    let core = adapter::connection()?;
    Ok(review(runtime()?, &core)?.shown)
}

fn selected(shown: &Value, id: &Value) -> bool {
    shown["teams"].as_array().is_some_and(|teams| {
        teams
            .iter()
            .any(|team| team["id"] == *id && team["suspended"] == false)
    })
}

fn still_reviewed(
    core: &Core,
    t: &Target,
    expected: &herdr_cn_runtime::Receipt,
) -> Result<bool, String> {
    let rows = list(core, json!({"herdr-cn.route":t.ownership}))?;
    if rows.len() != 1
        || rows[0]["labels"]["herdr.space"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    {
        return Ok(false);
    }
    Ok(
        matches!(adapter::inspect_records(core,t,&rows)?,Probe::Live(r)
        if r.status==expected.status && r.terminal==expected.terminal && r.session==expected.session),
    )
}

fn exit_reviewed(core: &Core, review: &Review, current: impl Fn() -> bool) -> Result<(), String> {
    let shells = review.shown["shells"]
        .as_array()
        .ok_or(CHANGED)?
        .iter()
        .filter(|s| selected(&review.shown, &s["id"]))
        .collect::<Vec<_>>();
    if shells.iter().any(|s| s["status"] == "unverified") {
        return Err(CHANGED.into());
    }
    for t in &review.targets {
        if !selected(&review.shown, &json!(t.mission)) {
            continue;
        }
        let Some(Probe::Live(expected)) = review.checked.get(&t.ownership) else {
            continue;
        };
        adapter::codex_session::before_stop(core, t)?;
        // A confirmed global exit may interrupt active work. Still require
        // the exact reviewed activity state, address, UUID, owner and Core.
        if !current() || !still_reviewed(core, t, expected)? || !current() {
            return Err(CHANGED.into());
        }
        kill_and_wait(core, &t.terminal)?;
    }
    for shell in shells {
        if !current() {
            return Err(CHANGED.into());
        }
        close_shell(
            core,
            shell["terminal"].as_str().ok_or(CHANGED)?,
            shell_labels(core, shell),
        )?;
    }
    Ok(())
}

pub(crate) fn apply_team_mode(req: &Value) -> Result<Value, String> {
    if req["confirmed"] != true || req["op"] != "team_mode_apply" {
        return Err(CHANGED.into());
    }
    let _guard = TRANSITION.try_lock().map_err(|_| CHANGED)?;
    let rt = runtime()?;
    let core = adapter::connection()?;
    let current = || adapter::connection().is_ok_and(|c| std::sync::Arc::ptr_eq(&c, &core));
    let review = review(rt, &core)?;
    if req["expected"] != review.shown || !current() {
        return Err(CHANGED.into());
    }
    let action = req["action"].as_str().ok_or(CHANGED)?;
    let restore: Vec<String> = if action == "restore" {
        serde_json::from_value(req["restore_ids"].clone()).map_err(|_| CHANGED)?
    } else {
        vec![]
    };
    rt.switch_team_mode(action, &review.raw, &restore, &review.checked, || {
        exit_reviewed(&core, &review, current)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use herdr_cn_runtime::{Permission, Receipt};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn confirmed_exit_uses_one_verified_role_and_never_a_moved_or_suspended_terminal() {
        let binary = std::env::current_exe().unwrap();
        let t = Target {
            mission: "m".into(),
            team_name: "Demo".into(),
            task: "@team".into(),
            ownership: "owner".into(),
            terminal: "t1".into(),
            session: String::new(),
            source: None,
            bound: false,
            permission: Permission::Inherit,
            member: serde_json::from_value(
                json!({"id":"dev","agent":"codex","cwd":binary.parent().unwrap(),"cli":binary}),
            )
            .unwrap(),
        };
        let mut suspended = t.clone();
        suspended.mission = "old".into();
        suspended.ownership = "old-owner".into();
        suspended.terminal = "t2".into();
        let targets = vec![suspended, t];
        let checked = targets
            .iter()
            .map(|t| {
                (
                    t.ownership.clone(),
                    Probe::Live(Receipt {
                        terminal: t.terminal.clone(),
                        session: String::new(),
                        status: "idle".into(),
                    }),
                )
            })
            .collect();
        let review = Review {
            raw: Value::Null,
            shown: json!({"teams":[{"id":"m","suspended":false},{"id":"old","suspended":true}],"shells":[]}),
            targets,
            checked,
        };
        for (space, status, kills) in [("moved", "idle", 0), ("", "working", 0), ("", "idle", 1)] {
            let count = Arc::new(AtomicUsize::new(0));
            let n = count.clone();
            let bin = binary.clone();
            let mut core = crate::hc::with_test_rpc(move |req| {
                let result = match req["method"].as_str().unwrap() {
                    "terminal.list" if req["params"]["labels"]["herdr-cn.route"] == "owner" => {
                        json!({"terminals":[{"state":"live","address":"t1","argv":[bin],"status":status,
                          "cwd":bin.parent().unwrap(),"labels":{"herdr-cn.core":"local","herdr-cn.route":"owner",
                            "herdr-cn.mission":"m","herdr-cn.task":"@team","herdr-cn.member":"dev",
                            "herdr-cn.agent":"codex","herdr.space":space}}]})
                    }
                    "terminal.list" => json!({"terminals":[{"address":"t2"},{"address":"t3"}]}),
                    "terminal.kill" => {
                        assert_eq!(req["params"]["terminal"], "t1");
                        n.fetch_add(1, Ordering::SeqCst);
                        json!({})
                    }
                    _ => panic!("unexpected Core operation"),
                };
                Some(Ok(result))
            });
            Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"local"}});
            assert!(exit_reviewed(&core, &review, || false).is_err());
            assert_eq!(exit_reviewed(&core, &review, || true).is_ok(), kills == 1);
            assert_eq!(count.load(Ordering::SeqCst), kills);
        }
    }
}
