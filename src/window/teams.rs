//! A team occupies one normal mod pane. Only the visible group uses native
//! terminal views. Neither closing those views nor restoring a layout runs a CLI.
#[path = "team_events.rs"]
mod team_events;
#[path = "team_layout.rs"]
mod team_layout;
#[path = "team_mode.rs"]
mod team_mode;
#[path = "team_panes.rs"]
mod team_panes;
use super::{AppWindow, Content, Kind, Node, Value, json, model};
use std::collections::HashMap;
pub(super) use team_layout::{TeamDrag, owner_pane};
pub(super) use team_panes::ShellLaunch;

pub(super) const SUSPENDED: &str = "此工作区有尚未恢复的小队，请先恢复 / Restore suspended teams in this workspace first.";

/// Ephemeral projection only. Team membership, routes and layout remain
/// authoritative in the runtime. Never serialize this with the native tabs.
#[derive(Default)]
pub(super) struct WindowState {
    pub(super) categories: super::workspace_category::CategoryState,
    pub(super) routes: HashMap<String, TeamRoute>,
    // Explicitly opening New Team can reuse a draft that targets another
    // workspace. Distinguish that action from simply switching tabs.
    create_entries: HashMap<String, u64>,
    pub(super) dividers: super::team_dividers::TeamDividers,
    zoom: HashMap<String, String>,
    watches: HashMap<String, Vec<team_panes::SeatWatch>>,
    revision: u64,
    #[cfg(target_os = "macos")]
    locale: bool,
}

// The team mod draws its own navigation. Only verified terminal leaves
// inside the projection use the native pane frame.
pub(super) fn owns_frame(content: &Content) -> bool {
    matches!(content, Content::Mod { name, .. } if name == crate::cn::team_mod::NAME || name == "#cn-wait")
}

fn local_team(space: &model::Space, props: &Value) -> bool {
    space.machine.is_none()
        && props["space"] == space.id
        && props["team"].as_str().is_some_and(|id| !id.is_empty())
        && props["project"].as_str().is_some_and(|p| !p.is_empty())
}

// A folder change only moves the default for future teams. Existing team
// panes keep the exact project saved in the runtime. This cheap model check
// is also used while drawing headers, never as permission to start a role.
fn in_workspace(space: &model::Space, props: &Value) -> bool {
    local_team(space, props)
        && (space.folder.is_empty()
            || props["project"] == space.folder
            || props["project"]
                .as_str()
                .is_some_and(|p| super::workspace_folder::previous(space, p)))
}

fn team_props(node: &Node) -> Option<&Value> {
    let Content::Mod { name, props } = node.content()? else {
        return None;
    };
    (name == crate::cn::team_mod::NAME && props["page"] == "team").then_some(props)
}

fn scope<'a>(space: &model::Space, node: &'a Node) -> Option<&'a Value> {
    team_props(node).filter(|props| in_workspace(space, props))
}

pub(super) fn check_overlay(spec: &mut Value) -> Result<(), String> {
    if crate::cn::team_mod::overlay(spec) == crate::cn::team_mod::NAME {
        check_open(crate::cn::team_mod::NAME, &spec["props"])?;
    }
    Ok(())
}

pub(super) fn check_open(name: &str, props: &Value) -> Result<(), String> {
    if name == crate::cn::team_mod::NAME
        && (!crate::cn::team_enabled()
            || props["team"].as_str().is_some_and(crate::cn::suspended_team))
    {
        return Err("小队功能已关闭或尚未恢复 / Teams disabled or suspended".into());
    }
    if name == crate::cn::team_mod::NAME
        && props["page"] == "team"
        && let Some(id) = props["team"].as_str()
        && crate::cn::deleted_team(id).is_some()
    {
        return Err("小队已删除 / Team deleted".into());
    }
    Ok(())
}

// Apply a committed deletion to all matching panes, including stale layouts
// read back from Core. Never close a tab via the terminal lifecycle commands.
pub(super) fn prune_deleted(
    model: &mut model::Model,
    deleted: impl Fn(&str) -> Option<(String, String)>,
) -> bool {
    let mut panes = vec![];
    for space in &model.spaces {
        for tab in &space.tabs {
            for node in tab.root.panes() {
                // A folder change can forget a project whose last team was
                // deleted before the window processed the deletion. Only
                // the exact committed record permits pruning that pane.
                if let Some(p) = team_props(node)
                    && local_team(space, p)
                    && let Some((owner, project)) = p["team"].as_str().and_then(&deleted)
                    && owner == space.id
                    && p["project"] == project
                {
                    panes.push((space.id.clone(), tab.id.clone(), node.id.clone()));
                }
            }
        }
    }
    for (id, tab, pane) in &panes {
        let Some(space) = model.space(id) else {
            continue;
        };
        // Removing the last pane would close the workspace. Reuse its slot
        // with fresh create props and no stale role or origin.
        if space.tabs.len() == 1 && space.tabs[0].root.panes().len() == 1 {
            let props = json!({"page":"create","space":id,"project":space.folder});
            if let Some(tab) = model.tab_mut(tab)
                && let Some(node) = tab.root.find_mut(pane)
            {
                node.kind = Kind::Block {
                    content: Content::Mod {
                        name: crate::cn::team_mod::NAME.into(),
                        props,
                    },
                };
                tab.name = crate::cn::tr("New team");
                tab.settled = None;
            }
        } else {
            model.remove_pane(pane);
        }
    }
    !panes.is_empty()
}

pub(super) fn role_terminal(record: &Value) -> bool {
    record["labels"]["herdr-cn.task"] == "@team"
}

/// Pin the membership verified at selection time. The Core can reuse a short
/// address, and changing a label need not produce a terminal status change.
#[derive(Clone, PartialEq)]
pub(super) struct TeamRoute {
    split: Option<team_layout::TeamSplit>,
    space: String,
    project: String,
    owner: String,
    member: String,
    agent: String,
    name: String,
}

impl TeamRoute {
    pub(super) fn resolve(
        snapshot: &Value, addr: &str, props: &Value, core: &Value,
        live: &std::collections::HashMap<String, Value>,
    ) -> Option<Self> {
        let mut route = Self::from_snapshot(snapshot, addr)?;
        if !route.matches(live.get(addr)?, props, core) {
            return None;
        }
        route.split = team_layout::TeamSplit::resolve(snapshot, &route.member, props, core, live);
        Some(route)
    }

    pub(super) fn from_snapshot(snapshot: &Value, addr: &str) -> Option<Self> {
        if !herdr_cn_runtime::is_local_terminal(addr) {
            return None;
        }
        let mut sessions = snapshot["conversations"]
            .as_array()?
            .iter()
            .filter(|v| v["terminal"] == addr);
        let session = sessions.next()?;
        if sessions.next().is_some() {
            return None;
        }
        let member = session["member"].as_str().filter(|s| !s.is_empty())?;
        let role = snapshot["team"]["crew"]["members"]
            .as_array()?
            .iter()
            .find(|v| v["id"] == member)
            .unwrap_or(&Value::Null);
        let shell = session["local_shell"] == true;
        let name = role["display_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(member);
        let name = if shell {
            crate::cn::tr("Terminal")
        } else {
            name.to_owned()
        };
        Some(Self {
            split: None,
            space: snapshot["team"]["space"].as_str()?.to_owned(),
            project: snapshot["team"]["project"].as_str()?.to_owned(),
            owner: session["owner"]
                .as_str()
                .filter(|s| !s.is_empty())?
                .to_owned(),
            member: member.to_owned(),
            agent: if shell {
                "@shell".into()
            } else {
                role["agent"].as_str().filter(|s| !s.is_empty())?.to_owned()
            },
            name,
        })
    }

    fn matches(&self, record: &Value, team: &Value, core: &Value) -> bool {
        // Two valid folders in one workspace must not let a changed layout
        // carry an existing terminal into a different project.
        if team["space"] != self.space || team["project"] != self.project {
            return false;
        }
        let labels = &record["labels"];
        if self.agent == "@shell" {
            return team_panes::local_shell(record, team, core)
                && labels["herdr-cn.slot-owner"] == self.owner
                && labels["herdr-cn.slot"] == self.member;
        }
        record["state"] == "live"
            && role_terminal(record)
            && core.as_str().is_some_and(|s| !s.is_empty())
            && labels["herdr-cn.core"] == *core
            && labels["herdr-cn.route"] == self.owner
            && labels["herdr-cn.member"] == self.member
            && labels["herdr-cn.agent"] == self.agent
            && labels["herdr-cn.mission"] == team["team"]
    }
}

impl AppWindow {
    // Reopen by immutable ID. A successful creation replaces the originating
    // form in its own slot, preserving the user's tab order and other panes.
    pub(super) fn reuse_team_tab(
        &mut self,
        space: &str,
        name: &str,
        props: &Value,
    ) -> Option<Value> {
        let s = self.model.space(space)?;
        if s.machine.is_some() || props["space"] != s.id {
            return None;
        }
        let page = props["page"].as_str()?;
        if !matches!(page, "create" | "team" | "templates") {
            return None;
        }
        let find = |page: &str, team: &Value| {
            s.tabs.iter().find_map(|tab| {
                tab.root.panes().into_iter().find_map(|node| {
                    let Content::Mod { name, props: old } = node.content()? else {
                        return None;
                    };
                    (name == crate::cn::team_mod::NAME
                        && old["space"] == s.id
                        && old["page"] == page
                        && old["team"] == *team
                        && (page != "team" || old["project"] == props["project"]))
                        .then(|| (tab.id.clone(), node.id.clone()))
                })
            })
        };
        let (tab, pane) = if let Some(existing) = find(page, &props["team"]) {
            existing
        } else if page == "team"
            && let Some(origin) = props["origin"].as_str()
        {
            let (tab, pane) = find("create", &Value::Null)?;
            if pane != origin {
                return None;
            }
            let t = self.model.tab_mut(&tab)?;
            let node = t.root.find_mut(&pane)?;
            let mut saved = props.clone();
            saved.as_object_mut()?.remove("origin");
            node.kind = Kind::Block {
                content: Content::Mod {
                    name: crate::cn::team_mod::NAME.into(),
                    props: saved,
                },
            };
            t.name = name.trim().to_owned();
            (tab, pane)
        } else {
            return None;
        };
        if page == "create" {
            *self.teams.create_entries.entry(pane.clone()).or_default() += 1;
        }
        self.model.focus_pane(&pane);
        Some(json!({"space":space,"tab":tab,"pane":pane}))
    }

    // tab.new returns no pane to a mod. Resolve the destination as part of
    // opening the tab, never by issuing terminal.show on an implicit focus.
    // The transient target stays outside the props saved to the layout.
    pub(super) fn select_team_view(
        &mut self,
        opened: &Value,
        props: &Value,
        target: &Value,
    ) -> Result<(), String> {
        let changed = || "角色会话已变更 / Role session changed".to_string();
        let pane = opened["pane"].as_str().ok_or_else(changed)?;
        let space = self.model.space_of(pane).ok_or_else(changed)?;
        let visible = self
            .model
            .tab_of(pane)
            .and_then(|t| t.root.find(pane))
            .and_then(|n| scope(space, n))
            .ok_or_else(changed)?;
        if ["space", "project", "team"]
            .iter()
            .any(|k| visible[*k] != props[*k])
        {
            return Err(changed());
        }
        self.teams.watches.remove(pane);
        if target == "feed" {
            self.swapped.remove(pane);
            self.teams.routes.remove(pane);
        } else {
            let address = target["terminal"].as_str().ok_or_else(changed)?;
            let route = self.team_terminal(pane, address)?;
            if target["member"] != route.member || target["owner"] != route.owner {
                return Err(changed());
            }
            self.teams.routes.insert(pane.to_owned(), route);
            self.swapped.insert(pane.to_owned(), address.to_owned());
        }
        self.focused_pane = None;
        Ok(())
    }

    pub(super) fn restore_team_proportions(&mut self, space: &str, project: &str, team: &str) {
        let Some(workspace) = self.model.space(space) else { return };
        self.teams.dividers.retain(|pane| {
            let props = workspace.tabs.iter()
                .find_map(|tab| tab.root.find(pane))
                .and_then(|node| scope(workspace, node));
            !props.is_some_and(|p| p["team"] == team && p["project"] == project)
        });
    }

    pub(super) fn team_views(&self) -> Value {
        let mut views = vec![];
        let mut slots = None;
        for s in &self.model.spaces {
            if s.machine.is_some() {
                continue;
            }
            for tab in &s.tabs {
                for n in tab.root.panes() {
                    let Some(Content::Mod { name, props }) = n.content() else {
                        continue;
                    };
                    if name != crate::cn::team_mod::NAME || props["space"] != s.id {
                        continue;
                    }
                    let shells = if props["page"] == "team" {
                        if !in_workspace(s, props) {
                            continue;
                        }
                        slots.get_or_insert_with(|| team_panes::ShellIndex::new(&self.live))
                            .for_team(props, &self.core.hello["core"]["id"])
                    } else {
                        json!({})
                    };
                    let mut view = json!({"space":s.id,"tab":tab.id,"pane":n.id,"page":props["page"],
                        "create_entry":self.teams.create_entries.get(&n.id),
                        "id":props["team"],"project":props["project"],"terminal":self.swapped.get(&n.id),
                        "active":self.model.active.as_ref()==Some(&s.id) && s.active.as_ref()==Some(&tab.id)
                            && tab.focused_pane().as_ref()==Some(&n.id)});
                    view["shells"] = shells;
                    views.push(view);
                }
            }
        }
        Value::Array(views)
    }

    pub(super) fn team_terminal(&self, pane: &str, addr: &str) -> Result<TeamRoute, String> {
        let invalid = || "角色终端未就绪或归属已变化 / Role terminal unavailable".to_owned();
        let space = self.model.space_of(pane).ok_or_else(invalid)?;
        let p = self
            .model
            .tab_of(pane)
            .and_then(|tab| tab.root.find(pane))
            .and_then(|n| scope(space, n))
            .ok_or_else(invalid)?;
        self.live.get(addr).ok_or_else(invalid)?;
        let mut snapshot = crate::cn::team_overview(p)?;
        team_panes::project_shells(&mut snapshot, self.team_shells(p));
        TeamRoute::resolve(&snapshot, addr, p, &self.core.hello["core"]["id"], &self.live)
            .ok_or_else(invalid)
    }

    pub(super) fn retain_terminal_views(&mut self) -> bool {
        let mut changed = false;
        let model = &self.model;
        let before = self.swapped.len();
        self.swapped.retain(|pane, addr| {
            let Some(record) = self.live.get(addr) else {
                return false;
            };
            let Some(route) = self.teams.routes.get_mut(pane) else {
                return !role_terminal(record) && model.address_of(pane).is_some();
            };
            let Some(space) = model.space_of(pane) else {
                return false;
            };
            let Some(props) = model
                .tab_of(pane)
                .and_then(|t| t.root.find(pane))
                .and_then(|n| scope(space, n))
            else {
                return false;
            };
            let core = &self.core.hello["core"]["id"];
            if let Some(split) = route.split.as_mut() {
                changed |= split.prune(props, core, &self.live);
            }
            route.matches(record, props, core)
        });
        if self
            .focused_pane
            .as_ref()
            .is_some_and(|p| self.teams.routes.contains_key(p) && !self.swapped.contains_key(p))
        {
            self.focused_pane = None;
        }
        self.teams
            .routes
            .retain(|pane, _| self.swapped.contains_key(pane));
        self.teams
            .dividers
            .retain(|pane| model.tab_of(pane).is_some());
        self.teams.create_entries.retain(|pane, _| model.tab_of(pane).is_some());
        self.teams.zoom.retain(|pane, addr| {
            self.swapped.get(pane) == Some(addr)
                && self.teams.routes.get(pane).is_some_and(|r| r.split.is_some())
        });
        changed || self.swapped.len() != before
    }
}

#[cfg(test)]
mod deletion_tests {
    use super::*;
    use crate::{
        layout::Axis,
        model::{Model, Tab},
    };

    fn pane(pane: &str, id: &str) -> Node {
        Node::block(
            pane,
            Content::Mod {
                name: crate::cn::team_mod::NAME.into(),
                props: json!({"page":"team","space":"s","project":"local","team":id,"origin":"old"}),
            },
        )
    }

    fn deleted(id: &str) -> Option<(String, String)> {
        (id == "gone").then(|| ("s".into(), "local".into()))
    }

    #[test]
    fn removes_only_matching_views_and_preserves_split_terminals_and_focus() {
        let mut model = Model::default();
        model.add_space("s", "", "local", Tab::new("tb1", "", "shell", "t2"));
        assert!(model.split_with("shell", Axis::Row, pane("p1", "gone")));
        model.add_tab("s", Tab::with_pane("tb2", "same", pane("p2", "keep")));
        model.add_tab("s", Tab::with_pane("tb3", "same", pane("p3", "gone")));
        assert!(prune_deleted(&mut model, deleted));
        assert_eq!(model.active_tab().unwrap().id, "tb2");
        assert_eq!(
            model.tab("tb1").unwrap().focused_pane().as_deref(),
            Some("shell")
        );
        assert_eq!(model.pane_of("t2").as_deref(), Some("shell"));
        assert_eq!(model.tabs().count(), 2);
        assert!(!prune_deleted(&mut model, deleted));
    }

    #[test]
    fn folder_change_after_last_team_deletion_uses_committed_project() {
        let mut model = Model::default();
        model.add_space(
            "s",
            "",
            "new-root",
            Tab::with_pane("tb", "last", pane("p", "gone")),
        );
        let space = model.space("s").unwrap();
        assert!(scope(space, space.tabs[0].root.find("p").unwrap()).is_none());
        assert!(!prune_deleted(&mut model, |_| Some((
            "s".into(),
            "new-root".into()
        ))));
        assert!(!prune_deleted(&mut model, |_| Some((
            "other".into(),
            "local".into()
        ))));
        assert!(prune_deleted(&mut model, deleted));
        let node = model.tab("tb").unwrap().root.find("p").unwrap();
        let Some(Content::Mod { props, .. }) = node.content() else {
            panic!("the workspace must remain open")
        };
        assert_eq!(
            props,
            &json!({"page":"create","space":"s","project":"new-root"})
        );
    }

    #[test]
    fn last_slot_is_reused_only_on_positive_local_deletion_evidence() {
        let mut model = Model::default();
        model.add_space(
            "s",
            "",
            "local",
            Tab::with_pane("tb", "last", pane("p", "gone")),
        );
        assert!(!prune_deleted(&mut model, |_| None));
        assert!(!prune_deleted(&mut model, |_| Some((
            "other".into(),
            "local".into()
        ))));
        assert!(!prune_deleted(&mut model, |_| Some((
            "s".into(),
            "elsewhere".into()
        ))));
        model.space_mut("s").unwrap().machine = Some("vm".into());
        assert!(!prune_deleted(&mut model, deleted));
        model.space_mut("s").unwrap().machine = None;
        assert!(prune_deleted(&mut model, deleted));
        let tab = model.active_tab().unwrap();
        assert_eq!(tab.id, "tb");
        let Content::Mod { props, .. } = tab.root.find("p").unwrap().content().unwrap() else {
            panic!("expected a new team page")
        };
        assert_eq!(
            props,
            &json!({"page":"create","space":"s","project":"local"})
        );
        assert!(model.recent.is_empty());
    }
}

#[test]
fn member_view_rejects_recycled_terminals() {
    let team = json!({"team":"a","space":"s","project":"/a"});
    let record = json!({"state":"live","labels":{"herdr-cn.core":"c","herdr-cn.route":"r",
        "herdr-cn.mission":"a","herdr-cn.task":"@team","herdr-cn.member":"dev","herdr-cn.agent":"codex"}});
    let mut snapshot = json!({"team":{"space":"s","project":"/a","crew":{"members":[{"id":"dev","agent":"codex"}]}},
        "conversations":[{"terminal":"t2","owner":"r","member":"dev"}]});
    let route = TeamRoute::from_snapshot(&snapshot, "t2").unwrap();
    assert!(route.matches(&record, &team, &json!("c")));
    for field in ["team", "space", "project"] {
        let mut moved = team.clone();
        moved[field] = json!("other");
        assert!(!route.matches(&record, &moved, &json!("c")));
    }
    assert!(!route.matches(&record, &team, &json!("other")));
    for field in [
        "herdr-cn.route",
        "herdr-cn.member",
        "herdr-cn.agent",
        "herdr-cn.task",
    ] {
        let mut other = record.clone();
        other["labels"][field] = json!("changed");
        assert!(!route.matches(&other, &team, &json!("c")));
    }
    assert!(TeamRoute::from_snapshot(&snapshot, "t1").is_none());
    snapshot["conversations"][0]["terminal"] = json!("t1b");
    let route = TeamRoute::from_snapshot(&snapshot, "t1b").unwrap();
    assert!(route.matches(&record, &team, &json!("c")));
    for invalid in ["", "remote/t2", "remote/t1b", "t", "tab", "t1a"] {
        snapshot["conversations"][0]["terminal"] = json!(invalid);
        assert!(TeamRoute::from_snapshot(&snapshot, invalid).is_none());
    }
}
