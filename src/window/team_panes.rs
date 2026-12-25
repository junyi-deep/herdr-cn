//! Project the current team's saved tab onto native terminal views. Ordinary
//! shells have position labels only, never an agent route or the team's tools.
use super::super::{AppWindow, Axis, LaunchTarget, TerminalLaunch, mods};
use super::{TeamRoute, Value, json, scope};
use gpui::{Context, Window};
use herdr_cn_runtime::is_local_terminal;
use uuid::Uuid;

const CHANGED: &str = "小队或分屏已变更 / Team pane changed";
pub(in crate::window) struct ShellLaunch {
    pane: String,
    key: String,
    origin: String,
    update: Value,
}
impl ShellLaunch {
    fn project(&self) -> Option<String> {
        self.update["project"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
    }
    fn identity(&self) -> (String, String) {
        (
            self.update["id"].as_str().unwrap_or_default().to_owned(),
            self.key.clone(),
        )
    }
    pub(in crate::window) fn labels(&self, core: &Value) -> Value {
        json!({"herdr-cn.slot":self.key,"herdr-cn.slot-owner":self.key,
            "herdr-cn.slot-team":self.update["id"],"herdr-cn.slot-core":core})
    }
}
impl LaunchTarget {
    pub(in crate::window) fn team_shell_identity(&self) -> Option<(String, String)> {
        match self {
            Self::TeamSplit(split) => Some(split.identity()),
            _ => None,
        }
    }
}

pub(in crate::window) struct SeatWatch {
    member: String,
    owner: String,
    selected: bool,
    awaiting: bool,
    polls: u8,
    focus_from: Option<String>,
}

pub(super) fn local_shell(record: &Value, props: &Value, core: &Value) -> bool {
    let labels = &record["labels"];
    record["state"] == "live"
        && core.as_str().is_some_and(|c| !c.is_empty())
        && labels["herdr-cn.slot-core"] == *core
        && labels["herdr-cn.slot-team"] == props["team"]
        && labels["herdr-cn.slot"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        && labels["herdr-cn.slot-owner"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        && labels["herdr-cn.task"].is_null()
        && labels["herdr.space"].as_str().is_none_or(str::is_empty)
}

// Build at most once per publication. Retain only references to local slot
// candidates. Identity, Core and duplicate checks apply on every projection.
pub(super) struct ShellIndex<'a>(std::collections::HashMap<&'a str, Vec<(&'a str, &'a Value)>>);

impl<'a> ShellIndex<'a> {
    pub(super) fn new(live: &'a std::collections::HashMap<String, Value>) -> Self {
        let mut index = Self(Default::default());
        for (address, record) in live {
            if let Some(id) = record["labels"]["herdr-cn.slot-team"].as_str() {
                index.0.entry(id).or_default().push((address, record));
            }
        }
        index
    }

    pub(super) fn for_team(&self, props: &Value, core: &Value) -> Value {
        let Some(rows) = props["team"].as_str().and_then(|id| self.0.get(id)) else {
            return json!({});
        };
        shell_map(rows.iter().copied(), props, core)
    }
}

fn shell_map<'a>(rows: impl Iterator<Item=(&'a str, &'a Value)>, props: &Value, core: &Value) -> Value {
    let mut shells = json!({});
    if props["page"] != "team" {
        return shells;
    }
    for (addr, rec) in rows {
        if !is_local_terminal(addr) || !local_shell(rec, props, core) {
            continue;
        }
        let labels = &rec["labels"];
        let id = labels["herdr-cn.slot"].as_str().unwrap();
        // Two records claiming a slot are ambiguous. Never pick by order.
        if shells.get(id).is_some() {
            shells[id] = Value::Null;
            continue;
        }
        shells[id] = json!({"owner":labels["herdr-cn.slot-owner"],"terminal":addr});
    }
    shells
}

// Remove a hidden seat and collapse its split. Do not alter the saved tree:
// an offline role can come back to that exact position.
pub(super) fn filtered(node: &Value, exclude: &impl Fn(&str) -> bool) -> Option<Value> {
    if let Some(id) = node.as_str() {
        return (!exclude(id)).then(|| node.clone());
    }
    node.as_object()?;
    match (filtered(&node["a"], exclude), filtered(&node["b"], exclude)) {
        (Some(a), Some(b)) => {
            let mut branch = json!({"axis":node["axis"],"a":a,"b":b});
            if let Some(ratio) = node.get("ratio") {
                branch["ratio"] = ratio.clone();
            }
            Some(branch)
        }
        (a, b) => a.or(b),
    }
}
fn contains(node: &Value, id: &str) -> bool {
    node == id || node.is_object() && (contains(&node["a"], id) || contains(&node["b"], id))
}

pub(super) fn project_shells(snapshot: &mut Value, shells: Value) {
    let mut roles = match snapshot["conversations"].take() {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    };
    let layout: Vec<_> = snapshot["team"]["layout"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| {
            filtered(n, &|id| {
                roles
                    .iter()
                    .any(|r| r["member"] == id && r["closed"] == true)
            })
        })
        .collect();
    for (id, shell) in shells.as_object().into_iter().flatten() {
        if !layout.iter().any(|tab| contains(tab, id)) {
            continue;
        }
        let extra = id.starts_with("@shell-") && shell["owner"] == *id;
        if !extra
            && !roles.iter().any(|r| {
                r["member"] == *id
                    && r["owner"] == shell["owner"]
                    && matches!(r["status"].as_str(), Some("exited" | "offline"))
                    && r["closed"] != true
            })
        {
            continue;
        }
        roles.push(json!({"member":id,"owner":shell["owner"],"terminal":shell["terminal"],"local_shell":true}));
    }
    snapshot["team"]["layout"] = Value::Array(layout);
    snapshot["conversations"] = Value::Array(roles);
}

pub(super) fn insert(n: &mut Value, id: &str, key: &str, axis: Axis) -> bool {
    if *n == id {
        *n = json!({"axis":if matches!(axis,Axis::Row){"row"}else{"column"},"a":id,"b":key});
        return true;
    }
    n.is_object() && (insert(&mut n["a"], id, key, axis) || insert(&mut n["b"], id, key, axis))
}

pub(super) fn update(team: &Value) -> Value {
    json!({"op":"team_layout","operation_id":Uuid::new_v4().simple().to_string(),
        "space":team["space"],"project":team["project"],"id":team["id"],
        "expected_crew":team["crew"],"expected_layout":team["layout"],"expected_tab_names":team["tab_names"],
        "layout":team["layout"],"tab_names":team["tab_names"]})
}

fn without_extra(team: &Value, key: &str) -> Result<Value, String> {
    if !key.starts_with("@shell-") {
        return Err(CHANGED.into());
    }
    let mut req = update(team);
    let mut tabs = vec![];
    let mut names = vec![];
    for (i, tab) in team["layout"].as_array().ok_or(CHANGED)?.iter().enumerate() {
        if let Some(tree) = filtered(tab, &|id| id == key) {
            tabs.push(tree);
            names.push(team["tab_names"][i].clone());
        }
    }
    req["layout"] = Value::Array(tabs);
    req["tab_names"] = Value::Array(names);
    if req["layout"] == team["layout"] {
        return Err(CHANGED.into());
    }
    Ok(req)
}

impl AppWindow {
    pub(in crate::window) fn forget_exited_extra(&self, pane: &str, addr: &str) -> bool {
        let Some(route) = self.teams.routes.get(pane) else {
            return false;
        };
        let Some(leaf) = route
            .split
            .as_ref()
            .and_then(|split| split.route_for(addr))
            .or_else(|| (self.swapped.get(pane).map(String::as_str) == Some(addr)).then_some(route))
            .filter(|r| {
                r.agent == "@shell" && r.member.starts_with("@shell-") && r.owner == r.member
            })
        else {
            return false;
        };
        self.seat_snapshot(pane)
            .and_then(|snapshot| without_extra(&snapshot["team"], &leaf.member))
            .and_then(|req| crate::cn::call(req, false))
            .is_ok()
    }
    pub(in crate::window) fn mark_selected_seat(&mut self, pane: &str) {
        if let Some(route) = self.teams.routes.get(pane)
            && let Some(watches) = self.teams.watches.get_mut(pane)
        {
            for w in watches {
                w.selected = w.owner == route.owner;
                w.focus_from = None;
            }
        }
    }
    fn seat_props(&self, pane: &str) -> Option<&Value> {
        scope(
            self.model.space_of(pane)?,
            self.model.tab_of(pane)?.root.find(pane)?,
        )
    }
    pub(super) fn seat_snapshot(&self, pane: &str) -> Result<Value, String> {
        let p = self.seat_props(pane).ok_or(CHANGED)?;
        crate::cn::team_overview(p)
    }
    // An explicit shell open can return before the subscription delivers the
    // new terminal. Read back only this team's local slots, never relaunch.
    pub(in crate::window) fn prime_team_shell(&mut self, pane: &str, addr: &str) {
        if self.live.contains_key(addr) || !is_local_terminal(addr) {
            return;
        }
        let Some(props) = self.seat_props(pane) else {
            return;
        };
        let core = &self.core.hello["core"]["id"];
        let Ok(reply) = self.core.call_timeout(
            "terminal.list",
            json!({"labels":{"herdr-cn.slot-team":props["team"],"herdr-cn.slot-core":core}}),
            std::time::Duration::from_secs(1),
        ) else {
            return;
        };
        let rows = reply["terminals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| local_shell(row, props, core));
        let Some(record) = rows.clone().find(|row| row["address"] == addr) else {
            return;
        };
        if rows
            .filter(|row| row["labels"]["herdr-cn.slot"] == record["labels"]["herdr-cn.slot"])
            .count()
            == 1
        {
            self.live.insert(addr.to_owned(), record.clone());
        }
    }
    pub(super) fn team_shells(&self, props: &Value) -> Value {
        shell_map(self.live.iter().map(|(a,r)| (a.as_str(), r)), props, &self.core.hello["core"]["id"])
    }
    pub(in crate::window) fn prepare_team_split(
        &self,
        pane: &str,
        axis: Axis,
    ) -> Result<Option<ShellLaunch>, String> {
        let Some(route) = self.teams.routes.get(pane) else {
            return Ok(None);
        };
        let snapshot = self.seat_snapshot(pane)?;
        let mut req = update(&snapshot["team"]);
        let key = format!("@shell-{}", Uuid::new_v4().simple());
        if !req["layout"].as_array_mut().is_some_and(|tabs| {
            tabs.iter_mut()
                .any(|n| insert(n, &route.member, &key, axis))
        }) {
            return Err(CHANGED.into());
        }
        Ok(Some(ShellLaunch {
            pane: pane.to_owned(),
            key,
            origin: route.owner.clone(),
            update: req,
        }))
    }
    pub(in crate::window) fn team_shell_launch(
        &mut self,
        split: ShellLaunch,
        space: String,
        tab: String,
        fallback: String,
        argv: Option<Vec<String>>,
        folder: Option<String>,
    ) -> TerminalLaunch {
        let cwd = folder
            .or_else(|| {
                self.swapped
                    .get(&split.pane)
                    .and_then(|a| self.cwds.get(a))
                    .cloned()
            })
            .unwrap_or_else(|| split.project().unwrap_or(fallback));
        TerminalLaunch {
            target: LaunchTarget::TeamSplit(split),
            machine: None,
            space,
            tab,
            pane: self.model.fresh_id_on("p", None),
            focus: true,
            argv,
            cwd,
            follow: false,
            size: None,
        }
    }

    pub(in crate::window) fn commit_team_split(
        &mut self,
        split: ShellLaunch,
        address: &str,
        focus: bool,
    ) -> Result<Value, String> {
        if !is_local_terminal(address)
            || self.seat_props(&split.pane).is_none_or(|p| {
                p["team"] != split.update["id"]
                    || p["space"] != split.update["space"]
                    || p["project"] != split.update["project"]
            })
        {
            return Err(CHANGED.into());
        }
        crate::cn::call(split.update, false)?;
        self.teams
            .watches
            .entry(split.pane.clone())
            .or_default()
            .push(SeatWatch {
                selected: false,
                awaiting: true,
                polls: 0,
                focus_from: focus.then_some(split.origin),
                member: split.key.clone(),
                owner: split.key,
            });
        Ok(json!({"pane":split.pane,"terminal":address}))
    }
    pub(in crate::window) fn close_team_seat(
        &mut self,
        pane: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let snapshot = self.seat_snapshot(pane)?;
        let team = &snapshot["team"];
        let route = self.teams.routes.get(pane).ok_or(CHANGED)?;
        let addr = self.swapped.get(pane).ok_or(CHANGED)?;
        let current = self.team_terminal(pane, addr)?;
        if current.member != route.member || current.owner != route.owner {
            return Err(CHANGED.into());
        }
        if !route.member.starts_with("@shell-") {
            self.open_overlay(mods::new_overlay_id(),json!({"mod":crate::cn::team_mod::NAME,"kind":"dialog","frame":"none","modal":true,"width":420,
                "props":{"page":"role-action","action":"close","space":team["space"],"project":team["project"],
                  "team":team["id"],"member":route.member,"owner":route.owner}}),window,cx);
            return Ok(());
        }
        let req = without_extra(team, &route.member)?;
        crate::cn::team_control::close_extra(
            self.core.hello["core"]["id"].as_str().ok_or(CHANGED)?,
            team["id"].as_str().ok_or(CHANGED)?,
            &route.member,
            addr,
        )?;
        crate::cn::call(req, false)?;
        self.follow_sibling(pane);
        self.sync(window, cx);
        Ok(())
    }

    pub(in crate::window) fn follow_sibling(&mut self, pane: &str) {
        let candidates = self
            .teams
            .routes
            .get(pane)
            .and_then(|r| r.split.as_ref())
            .map(|s| s.addresses())
            .unwrap_or_default();
        let old = self.swapped.remove(pane);
        self.teams.routes.remove(pane);
        self.focused_pane = None;
        for address in candidates {
            if Some(&address) != old.as_ref()
                && let Ok(next) = self.team_terminal(pane, &address)
            {
                self.swapped.insert(pane.into(), address);
                self.teams.routes.insert(pane.into(), next);
                break;
            }
        }
    }

    // Remember only previously displayed routes. Opening a stale saved layout
    // must never launch a process. The old owner must be positively exited
    // before its slot is allowed to fall back to an independent shell.
    pub(in crate::window) fn watch_team_seats(&mut self) {
        self.teams
            .watches
            .retain(|p, _| self.model.tab_of(p).is_some());
        for (pane, route) in &self.teams.routes {
            let watches = self.teams.watches.entry(pane.clone()).or_default();
            // The terminal listing can arrive before the runtime reports the
            // exit. Retain missing siblings until that owner's status settles.
            watches.retain_mut(|w| {
                w.selected = w.owner == route.owner;
                w.awaiting
                    || route.member == w.member
                    || route
                        .split
                        .as_ref()
                        .is_some_and(|split| split.contains(&w.member))
            });
            let mut watch = |leaf: &TeamRoute| {
                if leaf.agent != "@shell" && !watches.iter().any(|w| w.owner == leaf.owner) {
                    watches.push(SeatWatch {
                        member: leaf.member.clone(),
                        owner: leaf.owner.clone(),
                        selected: route.owner == leaf.owner,
                        awaiting: false,
                        polls: 0,
                        focus_from: None,
                    });
                }
            };
            watch(route);
            if let Some(split) = &route.split {
                for leaf in split.routes() {
                    watch(leaf)
                }
            }
        }
    }
    pub(in crate::window) fn check_team_handoffs(&mut self, listing: bool) -> bool {
        let mut changed = false;
        let mut pending = std::mem::take(&mut self.teams.watches);
        for (pane, watches) in &mut pending {
            if listing && !watches.iter().any(|w| w.awaiting) {
                continue;
            }
            let Some(props) = self.seat_props(pane).cloned() else {
                watches.clear();
                continue;
            };
            let Ok(snapshot) = self.seat_snapshot(pane) else {
                continue;
            };
            let shells = self.team_shells(&props);
            watches.retain_mut(|w| {
                if !snapshot["team"]["layout"]
                    .as_array()
                    .is_some_and(|tabs| tabs.iter().any(|n| contains(n, &w.member)))
                {
                    return false;
                }
                if !w.member.starts_with("@shell-") {
                    let Some(r) = snapshot["conversations"].as_array().and_then(|rs| {
                        rs.iter()
                            .find(|r| r["member"] == w.member && r["owner"] == w.owner)
                    }) else {
                        return false;
                    };
                    if r["closed"] == true {
                        if w.selected
                            && self
                                .teams
                                .routes
                                .get(pane)
                                .is_some_and(|old| old.owner == w.owner)
                        {
                            self.follow_sibling(pane);
                            changed = true;
                        }
                        return false;
                    }
                    if !matches!(r["status"].as_str(), Some("offline" | "exited")) {
                        return true;
                    }
                    if r["status"] == "exited" && !w.awaiting && shells[&w.member].is_null() {
                        // Attempt once. A failed or uncertain external call
                        // needs an explicit user action before any new attempt.
                        let _ = crate::cn::call(
                            json!({"op":"team_shell","id":props["team"],"space":props["space"],
                            "project":props["project"],"member":w.member,"owner":w.owner}),
                            false,
                        );
                    }
                }
                w.awaiting = true;
                let shell = &shells[&w.member];
                let Some(addr) = shell["terminal"]
                    .as_str()
                    .filter(|_| shell["owner"] == w.owner)
                else {
                    w.polls += 1;
                    return w.polls < 12;
                };
                let current = self.teams.routes.get(pane);
                let follow_split = w
                    .focus_from
                    .as_ref()
                    .is_some_and(|owner| current.is_some_and(|old| old.owner == *owner))
                    && self.model.focused_pane().as_deref() == Some(pane.as_str());
                if (follow_split || (w.selected && current.is_none_or(|old| old.owner == w.owner)))
                    && let Ok(next) = self.team_terminal(pane, addr)
                {
                    self.swapped.insert(pane.clone(), addr.into());
                    self.teams.routes.insert(pane.clone(), next);
                    self.focused_pane = None;
                    changed = true;
                } else if let Some(selected) = self.swapped.get(pane)
                    && let Ok(next) = self.team_terminal(pane, selected)
                {
                    self.teams.routes.insert(pane.clone(), next);
                    changed = true;
                }
                false
            });
        }
        pending.retain(|_, watches| !watches.is_empty());
        self.teams.watches = pending;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_index_matches_individual_reads_and_rejects_cross_core_or_duplicate_slots() {
        let shell = |team:&str,core:&str| json!({"state":"live","labels":{
            "herdr-cn.slot-team":team,"herdr-cn.slot-core":core,
            "herdr-cn.slot":"dev","herdr-cn.slot-owner":"owner"}});
        let live = std::collections::HashMap::from([
            ("t1".to_string(),shell("a","c")),("t2".into(),shell("b","c")),
            ("t3".into(),shell("a","c")),("t4".into(),shell("b","old")),
            ("host/t5".into(),shell("b","c")),("t6".into(),json!({"state":"live"}))]);
        let index = ShellIndex::new(&live);
        let core = json!("c");
        for id in ["a","b","empty"] {
            let props = json!({"page":"team","team":id});
            let projected = index.for_team(&props,&core);
            assert_eq!(projected,shell_map(live.iter().map(|(a,v)|(a.as_str(),v)),&props,&core));
            match id {
                "a" => assert_eq!(projected,json!({"dev":null})),
                "b" => assert_eq!(projected["dev"]["terminal"],"t2"),
                _ => assert_eq!(projected,json!({})),
            }
        }
    }

    #[test]
    fn hidden_roles_and_shell_changes_preserve_surviving_ratios() {
        let mut tree = json!({"axis":"row","ratio":65,"a":"dev",
            "b":{"axis":"column","ratio":30,"a":"qa","b":"review"}});
        let saved = tree.clone();
        assert!(insert(&mut tree, "qa", "@shell-x", Axis::Row));
        assert_eq!(tree["ratio"], 65);
        assert_eq!(tree["b"]["ratio"], 30);
        let mut snapshot = json!({"team":{"layout":[tree],"tab_names":["main"]},
            "conversations":[{"member":"review","closed":true}]});
        let removal = without_extra(&snapshot["team"], "@shell-x").unwrap();
        assert_eq!(removal["layout"], json!([saved]));
        assert_eq!(removal["tab_names"], json!(["main"]));
        project_shells(&mut snapshot, json!({}));
        assert_eq!(
            snapshot["team"]["layout"],
            json!([{"axis":"row","ratio":65,"a":"dev",
            "b":{"axis":"row","a":"qa","b":"@shell-x"}}])
        );
    }

    #[test]
    fn shell_is_a_separate_window_slot_never_a_team_delivery_route() {
        let core = json!("core");
        let props = json!({"team":"id"});
        let mut rec = json!({"state":"live","labels":{"herdr-cn.slot-team":"id","herdr-cn.slot-core":"core","herdr-cn.slot":"dev","herdr-cn.slot-owner":"x"}});
        assert!(local_shell(&rec, &props, &core));
        assert!(!local_shell(&rec, &props, &json!("other")));
        rec["labels"]["herdr-cn.task"] = json!("@team");
        assert!(!local_shell(&rec, &props, &core));
        let mut snap = json!({"team":{"space":"s","project":"/one","layout":[{"axis":"row","a":"dev","b":"qa"}],"crew":{"members":[{"id":"dev","agent":"codex"}]}},
          "conversations":[{"member":"dev","owner":"x","status":"offline"},{"member":"qa","owner":"y","closed":true}]});
        project_shells(
            &mut snap,
            json!({"dev":{"owner":"x","terminal":"t1"},"qa":{"owner":"y","terminal":"t2"}}),
        );
        assert_eq!(snap["team"]["layout"], json!(["dev"]));
        assert_eq!(
            TeamRoute::from_snapshot(&snap, "t1").unwrap().agent,
            "@shell"
        );
        assert!(TeamRoute::from_snapshot(&snap, "t2").is_none());
    }
}
