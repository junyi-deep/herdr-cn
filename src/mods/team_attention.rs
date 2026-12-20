//! Team terminals need not have a pane of their own, so agents() cannot
//! supply their native done/idle indicator. Keep this projection read-only.
use super::{LiveReads, REVISIONS, SNAPSHOT, publish_changed, record};
use crate::model::Model;
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap};

const KEY: &str = "team_attention";
pub(super) type Roles = HashMap<String, Role>;

#[derive(PartialEq)]
pub(super) struct Role {
    team: String,
    member: String,
    owner: String,
    agent: String,
    status: &'static str,
}

fn role(model: &Model, address: &str, rec: &Value, core: &Value) -> Option<Role> {
    let labels = &rec["labels"];
    if labels["herdr-cn.task"] != "@team"
        || !herdr_cn_runtime::is_local_terminal(address)
        || rec["state"] != "live"
        || !core.as_str().is_some_and(|s| !s.is_empty())
        || labels["herdr-cn.core"] != *core
    {
        return None;
    }
    let status = model.status(address)?;
    if !matches!(status, "done" | "idle") {
        return None;
    }
    let label = |key: &str| {
        labels[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Some(Role {
        team: label("herdr-cn.mission")?,
        member: label("herdr-cn.member")?,
        owner: label("herdr-cn.route")?,
        agent: label("herdr-cn.agent")?,
        status,
    })
}

pub(crate) fn publish(model: &Model, live: &HashMap<String, Value>, core: &Value) -> bool {
    let roles: Roles = live
        .iter()
        .filter_map(|(addr, rec)| role(model, addr, rec, core).map(|entry| (addr.clone(), entry)))
        .collect();
    publish_changed(KEY, |snapshot| {
        if roles == snapshot.cn.attention {
            return false;
        }
        snapshot.cn.attention = roles;
        true
    })
}

// Both cached mod views must invalidate on a seen change even when the
// scheduler's raw status and the underlying database are unchanged.
pub(super) fn revision(reads: &RefCell<LiveReads>) -> u64 {
    record(reads, KEY);
    let seen = REVISIONS.with_borrow(|r| r.get(KEY).copied().unwrap_or_default());
    crate::cn::revision().wrapping_add(seen)
}

fn apply(roles: &Roles, team: &Value, rows: &mut Value) {
    for row in rows.as_array_mut().into_iter().flatten() {
        if !matches!(row["status"].as_str(), Some("done" | "idle")) {
            continue;
        }
        let Some(entry) = row["terminal"].as_str().and_then(|addr| roles.get(addr)) else {
            continue;
        };
        if team["id"] != entry.team || row["member"] != entry.member || row["owner"] != entry.owner
        {
            continue;
        }
        let agent = row["agent"].as_str().or_else(|| {
            team["crew"]["members"]
                .as_array()?
                .iter()
                .find(|m| m["id"] == entry.member)?["agent"]
                .as_str()
        });
        if agent == Some(entry.agent.as_str()) {
            // Never feed a read indicator back into expected_status.
            row["display_status"] = Value::from(entry.status);
        }
    }
}

pub(super) fn annotate(reads: &RefCell<LiveReads>, value: &mut Value) {
    record(reads, KEY);
    SNAPSHOT.with_borrow(|s| {
        if let Some(teams) = value.get_mut("teams").and_then(Value::as_array_mut) {
            for team in teams {
                let mut roles = team["roles"].take();
                apply(&s.cn.attention, team, &mut roles);
                team["roles"] = roles;
            }
        } else if value["conversations"].is_array() {
            let mut rows = value["conversations"].take();
            apply(&s.cn.attention, &value["team"], &mut rows);
            value["conversations"] = rows;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn terminal() -> Value {
        json!({"state":"live","labels":{"herdr-cn.core":"c","herdr-cn.task":"@team",
            "herdr-cn.route":"r","herdr-cn.member":"dev","herdr-cn.agent":"codex","herdr-cn.mission":"m"}})
    }

    #[test]
    fn seen_and_new_turns_refresh_both_views_without_changing_the_control_state() {
        let mut model = Model::default();
        let live = HashMap::from([("t3".to_owned(), terminal())]);
        let reads = RefCell::new(LiveReads::default());
        model.set_word("t3", Some("done".into()), None, false);
        let mut previous = revision(&reads);
        for (turn, seen, expected) in [
            (2, 1, "done"),
            (2, 2, "idle"),
            (3, 2, "done"),
            (3, 3, "idle"),
        ] {
            model.set_turn("t3", turn, Some(seen));
            assert!(publish(&model, &live, &json!("c")));
            assert!(!publish(&model, &live, &json!("c")));
            let next = revision(&reads);
            assert_ne!(next, previous);
            previous = next;
            for raw in ["done", "idle"] {
                let mut page = json!({"team":{"id":"m","crew":{"members":[{"id":"dev","agent":"codex"}]}},
                    "conversations":[{"member":"dev","owner":"r","terminal":"t3","status":raw}]});
                let mut side = json!({"teams":[{"id":"m","roles":[{"member":"dev","owner":"r","agent":"codex","terminal":"t3","status":raw}]}]});
                annotate(&reads, &mut page);
                annotate(&reads, &mut side);
                for row in [&page["conversations"][0], &side["teams"][0]["roles"][0]] {
                    assert_eq!(row["display_status"], expected);
                    assert_eq!(row["status"], raw);
                }
            }
        }
        assert!(publish(&model, &HashMap::new(), &json!("c")));
    }

    #[test]
    fn protects_route_identity_and_non_idle_states() {
        let mut model = Model::default();
        model.set_word("t3", Some("done".into()), None, false);
        let core = json!("c");
        let rec = terminal();
        assert!(role(&model, "remote/t3", &rec, &core).is_none());
        assert!(role(&model, "t3", &rec, &json!("other")).is_none());
        let roles = HashMap::from([("t3".into(), role(&model, "t3", &rec, &core).unwrap())]);
        let row =
            json!({"member":"dev","agent":"codex","owner":"r","terminal":"t3","status":"done"});
        let check_unchanged = |id: &str, r: Value| {
            let mut rows = json!([r]);
            apply(&roles, &json!({"id":id}), &mut rows);
            assert_eq!(rows[0], r);
        };
        check_unchanged("other", row.clone());
        for key in ["agent", "member", "owner", "terminal"] {
            let mut other = row.clone();
            other[key] = json!("other");
            check_unchanged("m", other);
        }
        for status in [
            "working",
            "waiting_input",
            "waiting_auth",
            "waiting_permission",
            "blocked",
            "failed",
            "exited",
            "offline",
            "unreported",
            "initializing",
        ] {
            let mut busy = row.clone();
            busy["status"] = json!(status);
            check_unchanged("m", busy);
        }
    }
}
