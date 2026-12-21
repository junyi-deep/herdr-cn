//! A team can be deleted while the original role CLI stays alive. Allow a
//! preview only with matching deletion evidence and a unique live session.
//! The roster key detects reuse between search and click. It grants no rights.
use super::{Core, HashMap, HashSet, Path, Value, is_local_terminal, json};
use sha2::{Digest, Sha256};

pub(super) struct Retained {
    pub key: String,
    pub terminal: String,
}

pub(super) fn find(
    records: &[Value],
    core: &Core,
    req: &Value,
    cwd: &Path,
    deleted: impl Fn(&str) -> Option<(String, String)>,
) -> HashMap<String, Retained> {
    let mut matches = HashMap::new();
    let mut seen = HashSet::new();
    let Some(core_id) = core.hello["core"]["id"].as_str().filter(|s| !s.is_empty()) else {
        return matches;
    };
    let Ok(folder) = cwd.canonicalize() else {
        return matches;
    };
    for record in records {
        let labels = &record["labels"];
        let Some(addr) = record["address"]
            .as_str()
            .filter(|addr| is_local_terminal(addr))
        else {
            continue;
        };
        if record["state"] != "live" {
            continue;
        }
        let flags = [
            &labels["herdr-cn.session"],
            &record["status"]["session_id"],
            &record["report"]["session_id"],
        ];
        let mut ids = flags
            .iter()
            .filter_map(|s| s.as_str())
            .filter(|s| !s.is_empty());
        let Some(session) = ids.next() else { continue };
        if !seen.insert(session) {
            matches.remove(session);
            continue;
        }
        let Some(team) = labels["herdr-cn.mission"]
            .as_str()
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if ids.any(|s| s != session)
            || labels["herdr-cn.task"] != "@team"
            || labels["herdr-cn.core"] != core_id
            || labels["herdr-cn.agent"] != req["member"]["agent"]
            || ["herdr-cn.route", "herdr-cn.member"]
                .iter()
                .any(|&k| labels[k].as_str().is_none_or(str::is_empty))
            || !record["cwd"]
                .as_str()
                .is_some_and(|s| Path::new(s).canonicalize().is_ok_and(|dir| dir == folder))
            || !deleted(team)
                .is_some_and(|(space, project)| req["space"] == space && req["project"] == project)
        {
            continue;
        }
        let identity = json!([
            core_id,
            team,
            labels["herdr-cn.member"],
            labels["herdr-cn.route"],
            addr,
            session
        ]);
        matches.insert(
            session.to_owned(),
            Retained {
                key: format!("{:x}", Sha256::digest(identity.to_string())),
                terminal: addr.to_owned(),
            },
        );
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn retained_preview_requires_one_live_local_route_and_a_scoped_deletion() {
        let mut core = crate::hc::with_test_rpc(|_| panic!("no terminal changes"));
        Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"current"}});
        let cwd = std::env::temp_dir();
        let project = cwd.to_str().unwrap();
        let id = "99b7271d-e8e7-49f7-b9b1-7c10652d6ab6";
        let req = json!({"space":"s","project":project,"member":{"agent":"claude"}});
        let live = json!({"address":"t3","cwd":project,"state":"live","labels":{
            "herdr-cn.session":id,"herdr-cn.core":"current","herdr-cn.mission":"deleted",
            "herdr-cn.agent":"claude","herdr-cn.route":"route","herdr-cn.member":"dev","herdr-cn.task":"@team"}});
        let pick = |records: &[Value]| {
            find(records, &core, &req, &cwd, |team| match team {
                "deleted" => Some(("s".into(), project.into())),
                "other" => Some(("different".into(), project.into())),
                "moved" => Some(("s".into(), "other".into())),
                _ => None,
            })
        };
        let kept = pick(std::slice::from_ref(&live));
        assert_eq!(kept[id].terminal, "t3");
        assert!(pick(&[live.clone(), live.clone()]).is_empty());
        for (key, value) in [
            ("mission", "other"),
            ("mission", "moved"),
            ("mission", "active"),
            ("agent", "codex"),
            ("core", "different"),
            ("task", "external"),
            ("route", ""),
            ("member", ""),
        ] {
            let mut record = live.clone();
            record["labels"][format!("herdr-cn.{key}")] = json!(value);
            assert!(pick(&[record]).is_empty());
        }
        for (key, value) in [("address", "remote/t3"), ("cwd", ""), ("state", "finished")] {
            let mut record = live.clone();
            record[key] = json!(value);
            assert!(pick(&[record]).is_empty());
        }
        let mut changed = live;
        changed["labels"]["herdr-cn.route"] = json!("different");
        assert_ne!(pick(std::slice::from_ref(&changed))[id].key, kept[id].key);
        changed["status"] = json!({"session_id":"another"});
        assert!(pick(&[changed]).is_empty());
    }
}
