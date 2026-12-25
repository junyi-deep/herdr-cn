//! Project verified live roles into ordinary Core panes without terminal.run,
//! terminal.kill, command replay or relabelling. The bookmark travels in the
//! same workspace document as the panes it describes.
use super::super::{AppWindow, mods};
use super::{Content, Node, TeamRoute, Value, in_workspace, json, model, team_props};
use crate::layout::{Axis, Size};
use crate::mirror::Document;
use crate::mirror_sync::{self, Outcome};
use gpui::{Context, Window};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

const BOOKMARKS: &str = "herdr-cn.retained.v1";
const CHANGED: &str = "会话或布局已改变，请重新确认 / Sessions or layout changed. Review again.";
const SKIPPED: &str = "部分小队的分屏位置或会话归属已改变，已保留现状并继续暂停 / Moved or unverified teams were left untouched and paused.";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Seat {
    terminal: String,
    owner: String,
    agent: String,
    session: String,
}
type Seats = BTreeMap<String, Seat>;

fn string(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}

fn props(team: &Value) -> Value {
    json!({"page":"team","space":team["space"],"project":team["project"],"team":team["id"]})
}

fn seats(
    team: &Value,
    review: &Value,
    core: &Value,
    live: &HashMap<String, Value>,
    keeping: bool,
) -> Option<Seats> {
    let mut seats = Seats::new();
    let mut addresses = HashSet::new();
    let p = props(team);
    let roles = team["roles"].as_array()?.iter().map(|role| (role, false));
    let shells = review["shells"]
        .as_array()?
        .iter()
        .filter(|s| s["id"] == team["id"])
        .map(|s| (s, true));
    for (role, shell) in roles.chain(shells) {
        if role["status"] == "unverified" {
            if keeping {
                continue;
            }
            return None;
        }
        let Some(addr) = string(&role["terminal"]) else {
            continue;
        };
        if !herdr_cn_runtime::is_local_terminal(addr) || !addresses.insert(addr) {
            return None;
        }
        let route = TeamRoute {
            split: None,
            space: string(&team["space"])?.into(),
            project: string(&team["project"])?.into(),
            owner: string(&role["owner"])?.into(),
            member: string(&role["member"])?.into(),
            agent: if shell {
                "@shell"
            } else {
                string(&role["agent"])?
            }
            .into(),
            name: String::new(),
        };
        let record = live.get(addr)?;
        if !route.matches(record, &p, core) || string(&record["labels"]["herdr.space"]).is_some() {
            return None;
        }
        let seat = Seat {
            terminal: addr.into(),
            owner: route.owner,
            agent: route.agent,
            session: role["session"].as_str().unwrap_or_default().to_owned(),
        };
        if seats.insert(route.member, seat).is_some() {
            return None;
        }
    }
    Some(seats)
}

// Preserve each group's split direction and weights. Collapse offline leaves,
// and stack the groups so all of a team's live terminals stay in its tab.
fn native_tree(model: &mut model::Model, team: &Value, mut seats: Seats) -> Option<Node> {
    fn build(model: &mut model::Model, n: &Value, seats: &mut Seats) -> Option<Node> {
        if let Some(id) = n.as_str() {
            return Some(model::pane(
                &model.fresh_id("p"),
                &seats.remove(id)?.terminal,
            ));
        }
        n.as_object()?;
        match (build(model, &n["a"], seats), build(model, &n["b"], seats)) {
            (Some(mut a), Some(mut b)) => {
                let ratio = n["ratio"]
                    .as_u64()
                    .filter(|r| (10..=90).contains(r))
                    .unwrap_or(50) as f32;
                a.size = Some(Size::Weight { weight: ratio });
                b.size = Some(Size::Weight {
                    weight: 100. - ratio,
                });
                let axis = if n["axis"] == "row" {
                    Axis::Row
                } else {
                    Axis::Column
                };
                Some(Node::container(model.fresh_id("split"), axis, vec![a, b]))
            }
            (a, b) => a.or(b),
        }
    }
    let mut groups: Vec<_> = team["layout"]
        .as_array()?
        .iter()
        .filter_map(|n| build(model, n, &mut seats))
        .collect();
    groups.extend(
        seats
            .values()
            .map(|s| model::pane(&model.fresh_id("p"), &s.terminal)),
    );
    match groups.len() {
        0 => None,
        1 => groups.pop(),
        _ => Some(Node::container(
            model.fresh_id("split"),
            Axis::Column,
            groups,
        )),
    }
}

fn position(tab: &model::Tab, pane: &str) -> Option<Vec<(String, usize)>> {
    let mut at = &tab.root;
    let mut path = vec![];
    while at.id != pane {
        let (index, child) = at
            .children()
            .iter()
            .enumerate()
            .find(|(_, n)| n.find(pane).is_some())?;
        path.push((at.id.clone(), index));
        at = child;
    }
    Some(path)
}

fn replace(tab: &mut model::Tab, pane: &str, mut node: Node) -> Option<()> {
    let old = tab.root.find_mut(pane)?;
    let focused = tab
        .focused
        .as_deref()
        .is_some_and(|p| old.find(p).is_some());
    if tab.zoomed.as_deref().is_some_and(|p| old.find(p).is_some()) {
        tab.zoomed = None;
    }
    tab.before.retain(|p| old.find(p).is_none());
    node.id = pane.to_owned();
    node.size = old.size;
    if focused {
        tab.focused = Some(node.panes().first()?.id.clone());
    }
    *old = node;
    Some(())
}

fn keep(model: &mut model::Model, team: &Value, seats: Seats, core: &Value) -> Option<()> {
    if seats.is_empty() {
        return Some(());
    }
    let space = string(&team["space"])?;
    let id = string(&team["id"])?;
    let s = model.space(space)?;
    let p = props(team);
    if !in_workspace(s, &p) {
        return None;
    }
    let original = s.tabs.iter().find_map(|tab| {
        tab.root.panes().into_iter().find_map(|n| {
            let saved = team_props(n)?;
            (saved["team"] == id && saved["space"] == space && saved["project"] == p["project"])
                .then(|| (tab.id.clone(), n.id.clone(), saved["pane_names"].clone()))
        })
    });
    let tree = native_tree(model, team, seats.clone())?;
    let (tab, pane, names) = match original {
        Some((tab, pane, names)) => {
            replace(model.tab_mut(&tab)?, &pane, tree)?;
            (tab, pane, names)
        }
        None => {
            let tab = model.fresh_id("tb");
            let pane = tree.id.clone();
            let mut t =
                model::Tab::with_pane(&tab, team["name"].as_str().unwrap_or_default(), tree);
            t.focused = Some(t.root.panes().first()?.id.clone());
            if !model.add_tab_unselected(space, t) {
                return None;
            }
            (tab, pane, Value::Null)
        }
    };
    let s = model.space_mut(space)?;
    if s.active.is_none() {
        s.active = Some(tab.clone());
    }
    let record = json!({"core":core,"space":space,"team":id,"project":p["project"],"tab":tab,"pane":pane,"seats":seats,"pane_names":names});
    s.rest
        .entry(BOOKMARKS)
        .or_insert_with(|| json!({}))
        .as_object_mut()?
        .insert(id.into(), record);
    Some(())
}

// Remove only the mod itself, even when it shares a tab with a real shell.
// An otherwise empty workspace must keep its ID, folder and history.
pub(super) fn hide_pages(model: &mut model::Model) {
    let mut pages = Vec::new();
    for space in &model.spaces {
        if space.machine.is_some() {
            continue;
        }
        for tab in &space.tabs {
            for n in tab.root.panes() {
                if matches!(n.content(),Some(Content::Mod{name,..}) if name==crate::cn::team_mod::NAME) {
                    if team_props(n)
                        .and_then(|p| p["team"].as_str())
                        .and_then(|id| space.rest.get(BOOKMARKS)?.get(id))
                        .is_some_and(|r| r["returning"] == true && r["pane"] == n.id)
                    {
                        continue;
                    }
                    pages.push((space.id.clone(), n.id.clone()));
                }
            }
        }
    }
    for (space, pane) in pages {
        if let Some(s) = model.space_mut(&space)
            && s.tabs.len() == 1
            && s.tabs[0].root.panes().len() == 1
        {
            s.tabs.clear();
            s.active = None;
        } else {
            model.remove_pane(&pane);
        }
    }
}

fn seal(model: &mut model::Model, team: &Value) -> Option<()> {
    let s = model.space_mut(string(&team["space"])?)?;
    let r = s.rest.get_mut(BOOKMARKS)?.get_mut(string(&team["id"])?)?;
    let pane = string(&r["pane"])?;
    let tab = s.tabs.iter().find(|t| r["tab"] == t.id)?;
    let path = position(tab, pane)?;
    let tree = tab.root.find(pane)?;
    r["path"] = json!(path);
    r["tree"] = json!(tree);
    Some(())
}

fn restore(model: &mut model::Model, team: &Value, seats: Seats, core: &Value) -> Option<()> {
    let space = string(&team["space"])?;
    let id = string(&team["id"])?;
    let s = model.space(space)?;
    let mut p = props(team);
    if !in_workspace(s, &p) {
        return None;
    }
    let Some(r) = s.rest.get(BOOKMARKS).and_then(|b| b.get(id)) else {
        return seats.is_empty().then_some(());
    };
    if r["core"] != *core || r["space"] != space || r["project"] != p["project"] || r["team"] != id
    {
        return None;
    }
    // The user can close every retained terminal while Teams is off. Once
    // the review confirms all roles have stopped, recover only the offline
    // roster. Never replace what now occupies the old tab or split.
    if seats.is_empty()
        && team["roles"].as_array()?.iter().all(|role| {
            matches!(
                role["status"].as_str(),
                Some("exited" | "offline" | "failed")
            )
        })
    {
        model
            .space_mut(space)?
            .rest
            .get_mut(BOOKMARKS)?
            .as_object_mut()?
            .remove(id);
        return Some(());
    }
    let tab = string(&r["tab"])?;
    let pane = string(&r["pane"])?;
    let t = s.tab(tab)?;
    let tree = t.root.find(pane)?;
    if r["path"] != json!(position(t, pane)?)
        || r["tree"] != json!(tree)
        || tree.panes().len() != seats.len()
    {
        return None;
    }
    let saved: Seats = serde_json::from_value(r["seats"].clone()).ok()?;
    if !seats.iter().all(|(id, seat)| saved.get(id) == Some(seat)) {
        return None;
    }
    let mut addresses: HashSet<_> = tree
        .panes()
        .into_iter()
        .filter_map(|n| n.terminal())
        .collect();
    if !seats.values().all(|seat| {
        addresses.remove(seat.terminal.as_str())
            && model
                .tabs()
                .flat_map(|t| t.root.terminals())
                .filter(|n| n.terminal() == Some(seat.terminal.as_str()))
                .count()
                == 1
    }) {
        return None;
    }
    let tab = tab.to_owned();
    let pane = pane.to_owned();
    if r["pane_names"].is_object() {
        p["pane_names"] = r["pane_names"].clone();
    }
    let node = Node::block(
        &pane,
        Content::Mod {
            name: crate::cn::team_mod::NAME.into(),
            props: p,
        },
    );
    replace(model.tab_mut(&tab)?, &pane, node)?;
    // The Core write and SQLite transaction cannot be one atomic operation.
    // Leave the native tree for rollback until the runtime confirms activation.
    model
        .space_mut(space)?
        .rest
        .get_mut(BOOKMARKS)?
        .as_object_mut()?
        .get_mut(id)?["returning"] = json!(true);
    Some(())
}

fn prepare(
    model: &mut model::Model,
    req: &mut Value,
    core: &Value,
    live: &HashMap<String, Value>,
) -> Result<bool, String> {
    let review = &req["expected"];
    let teams = review["teams"].as_array().ok_or(CHANGED)?;
    let mut skipped = false;
    match req["action"].as_str() {
        Some("keep" | "exit") => {
            let mut retained = vec![];
            for team in teams.iter().filter(|t| t["suspended"] != true) {
                let verified =
                    seats(team, review, core, live, req["action"] == "keep").ok_or(CHANGED)?;
                if verified.is_empty() {
                    continue;
                }
                if verified
                    .values()
                    .any(|seat| model.pane_of(&seat.terminal).is_some())
                {
                    return Err(CHANGED.into());
                }
                if req["action"] == "keep" {
                    keep(model, team, verified, core).ok_or(CHANGED)?;
                    retained.push(team);
                }
            }
            hide_pages(model);
            for team in retained {
                seal(model, team).ok_or(CHANGED)?;
            }
        }
        Some("restore") => {
            let mut ids = vec![];
            for team in teams.iter().filter(|t| t["suspended"] == true) {
                if seats(team, review, core, live, false)
                    .and_then(|verified| restore(model, team, verified, core))
                    .is_some()
                {
                    ids.push(team["id"].clone());
                } else {
                    skipped = true;
                }
            }
            req["restore_ids"] = json!(ids);
        }
        Some("enable") => {}
        _ => return Err(CHANGED.into()),
    }
    Ok(skipped)
}

// Recovery never calls the runtime's switch operation. A return interrupted
// before SQLite commit is still paused. Use only the exact unchanged anchor,
// the reviewed local Core and the same live labels to put native panes back.
fn pending(model: &model::Model) -> Vec<(String, String)> {
    model
        .spaces
        .iter()
        .filter(|s| s.machine.is_none())
        .flat_map(|s| {
            s.rest
                .get(BOOKMARKS)
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter(|(_, entry)| entry["returning"] == true)
                .map(|(id, _)| (s.id.clone(), id.clone()))
        })
        .collect()
}

fn rollback_tree(tree: &Node) -> Option<Node> {
    let mut plain = if let Some(address) = tree.terminal() {
        model::pane(&tree.id, address)
    } else {
        let children = tree
            .children()
            .iter()
            .map(rollback_tree)
            .collect::<Option<Vec<Node>>>()?;
        Node::container(&tree.id, tree.axis()?, children)
    };
    plain.size = tree.size;
    // Never deserialize a mod, floating block or unrelated property into a tab.
    (plain == *tree).then_some(plain)
}

fn recover(
    model: &mut model::Model,
    space: &str,
    id: &str,
    core: &Value,
    live: &HashMap<String, Value>,
    suspended: bool,
) -> Option<()> {
    let s = model.space(space)?;
    let r = s.rest.get(BOOKMARKS)?.get(id)?;
    if r["space"] != space || r["team"] != id || r["core"] != *core || r["returning"] != true {
        return None;
    }
    if !suspended {
        model
            .space_mut(space)?
            .rest
            .get_mut(BOOKMARKS)?
            .as_object_mut()?
            .remove(id);
        return Some(());
    }
    let tab = string(&r["tab"])?;
    let pane = string(&r["pane"])?;
    let t = s.tab(tab)?;
    let p = team_props(t.root.find(pane)?)?;
    if p["team"] != id
        || p["project"] != r["project"]
        || !in_workspace(s, p)
        || r["path"] != json!(position(t, pane)?)
    {
        return None;
    }
    let saved: Seats = serde_json::from_value(r["seats"].clone()).ok()?;
    let tree = rollback_tree(&serde_json::from_value(r["tree"].clone()).ok()?)?;
    if tree.id != pane || tree.panes().len() != saved.len() {
        return None;
    }
    let mut addresses: HashSet<_> = tree
        .panes()
        .into_iter()
        .filter_map(Node::terminal)
        .collect();
    for (member, seat) in saved {
        let route = TeamRoute {
            split: None,
            space: space.into(),
            project: string(&p["project"])?.into(),
            owner: seat.owner,
            member,
            agent: seat.agent,
            name: String::new(),
        };
        if !herdr_cn_runtime::is_local_terminal(&seat.terminal)
            || !addresses.remove(seat.terminal.as_str())
            || model.pane_of(&seat.terminal).is_some()
            || !route.matches(live.get(&seat.terminal)?, p, core)
        {
            return None;
        }
    }
    let tab = tab.to_owned();
    let pane = pane.to_owned();
    replace(model.tab_mut(&tab)?, &pane, tree)?;
    model
        .space_mut(space)?
        .rest
        .get_mut(BOOKMARKS)?
        .get_mut(id)?
        .as_object_mut()?
        .remove("returning");
    Some(())
}

impl AppWindow {
    pub(super) fn recover_team_returns(&mut self) -> bool {
        let mut changed = false;
        for (space, id) in pending(&self.model) {
            let paused = crate::cn::suspended_team(&id);
            changed |= recover(
                &mut self.model,
                &space,
                &id,
                &self.core.hello["core"]["id"],
                &self.live,
                paused,
            )
            .is_some();
        }
        changed
    }

    // Never resume dispatch on a queued write. The local layout CAS must be
    // acknowledged at the user's observed generation first. A conflict goes
    // through Herdr's normal authoritative refresh, without an overwrite.
    fn write_team_document(
        &mut self,
        doc: Document,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let slot = self
            .documents
            .get("")
            .filter(|s| s.available && s.ready())
            .ok_or(CHANGED)?;
        let work = mirror_sync::Work {
            machine: String::new(),
            version: slot.version,
            write: Some(doc),
        };
        let outcome =
            mirror_sync::round_timeout(&self.core, work, std::time::Duration::from_secs(3));
        let written = matches!(&outcome.1, Outcome::Written(..));
        if self.documents_updated(None, vec![outcome], window, cx) {
            self.sync(window, cx);
        }
        if !written {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    pub(in crate::window) fn check_team_panel(&self, id: &str) -> Result<(), String> {
        if let Some(Content::Mod { name, props }) = self.chrome.find(id).and_then(Node::content)
            && name == crate::cn::team_mod::NAME
        {
            return super::check_open(name, props);
        }
        Ok(())
    }

    // The previous main layout also exposed a docked Team mod. A saved
    // layout can select it even after the user disabled Teams and restarted.
    pub(in crate::window) fn close_disabled_team_panel(&mut self) {
        if let Some(child) = self.chrome.find("panel-body").and_then(Node::active_child)
            && self.check_team_panel(&child.id).is_err()
        {
            self.chrome_mut().select("panel-body", "files");
            if let Some(panel) = self.chrome_mut().find_mut("panel") {
                panel.hidden = true;
            }
        }
    }

    pub(in crate::window) fn apply_team_mode(
        &mut self,
        mut req: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = (|| -> Result<bool, String> {
            if self.draining
                || !self.pending_launches.is_empty()
                || self.drag.is_some()
                || !self.changing_terminals.is_empty()
                || !self.closing_terminals.is_empty()
            {
                return Err(CHANGED.into());
            }
            if self.model.spaces.iter().any(|s| s.machine.is_none()) {
                self.require_document(None)?;
            }
            // Derive the allowed restore IDs locally. A cancelled or stale
            // settings dialog cannot modify a single live pane or grant a route.
            if req["confirmed"] != true || req["expected"]["core"] != self.core.hello["core"]["id"]
            {
                return Err(CHANGED.into());
            }
            let mut projected = model::Model::default();
            projected.spaces = self.model.spaces.clone();
            projected.active = self.model.active.clone();
            let skipped = prepare(
                &mut projected,
                &mut req,
                &self.core.hello["core"]["id"],
                &self.live,
            )?;
            let before = Document::capture(&self.model, None);
            let after = Document::capture(&projected, None);
            let changing = before != after;
            if changing && self.documents.get("").is_none_or(|slot| !slot.ready()) {
                return Err(CHANGED.into());
            }
            let returning = changing && req["action"] == "restore";
            if returning {
                self.write_team_document(after.clone(), window, cx)?;
            }
            if let Err(error) = crate::cn::apply_team_mode(&req) {
                if returning {
                    self.write_team_document(before, window, cx)?;
                }
                return Err(error);
            }
            self.model.spaces = projected.spaces;
            self.model.active = projected.active;
            if matches!(req["action"].as_str(), Some("keep" | "exit")) {
                let close: Vec<_> = self
                    .overlays
                    .iter()
                    .filter(|o| {
                        self.copies
                            .get(&o.slot)
                            .is_some_and(|copy| copy.inst.name == crate::cn::team_mod::NAME)
                    })
                    .map(|o| o.id.clone())
                    .collect();
                for id in close {
                    self.close_overlay(&id, window, cx);
                }
                self.teams.watches.clear();
                self.teams.create_entries.clear();
            }
            self.sync(window, cx);
            if changing && !returning {
                // At this point the runtime is already paused, so an outage
                // cannot leave it dispatching into ordinary terminals.
                self.write_team_document(after, window, cx)?;
            }
            self.flush_documents(false, window, cx);
            Ok(skipped)
        })();
        mods::cn_changed();
        self.refresh_snapshot_mods(cx);
        cx.notify();
        match result {
            Err(e) => {
                self.error_notice(&crate::cn::tr("Teams"), &e, window, cx);
                self.fail(e);
            }
            Ok(true) => self.layout_notice(&crate::cn::tr("Teams"), SKIPPED, window, cx),
            Ok(false) => {}
        }
    }
}

#[cfg(test)]
#[path = "team_mode_tests.rs"]
mod tests;
