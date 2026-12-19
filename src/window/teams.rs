//! A team occupies one normal mod pane. Only the visible member uses a native
//! terminal view. Neither closing that view nor restoring a layout runs a CLI.
use super::{AppWindow, Content, Kind, Node, Value, json, model};

fn scope<'a>(space: &model::Space, node: &'a Node) -> Option<&'a Value> {
    let Content::Mod { name, props } = node.content()? else {
        return None;
    };
    (name == "herdr-cn"
        && props["page"] == "team"
        && space.machine.is_none()
        && props["space"] == space.id
        && props["team"].as_str().is_some_and(|id| !id.is_empty())
        && (space.folder.is_empty() || props["project"] == space.folder))
        .then_some(props)
}

pub(super) fn role_terminal(record: &Value) -> bool {
    record["labels"]["herdr-cn.task"] == "@team"
}

/// Pin the membership verified at selection time. The Core can reuse a short
/// address, and changing a label need not produce a terminal status change.
pub(super) struct TeamRoute {
    owner: String,
    member: String,
    agent: String,
}

impl TeamRoute {
    pub(super) fn from_snapshot(snapshot: &Value, addr: &str) -> Option<Self> {
        let digits = addr.strip_prefix('t')?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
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
            .find(|v| v["id"] == member)?;
        Some(Self {
            owner: session["owner"]
                .as_str()
                .filter(|s| !s.is_empty())?
                .to_owned(),
            member: member.to_owned(),
            agent: role["agent"].as_str().filter(|s| !s.is_empty())?.to_owned(),
        })
    }

    fn matches(&self, record: &Value, team: &Value, core: &Value) -> bool {
        let labels = &record["labels"];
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
                    (name == "herdr-cn"
                        && old["space"] == s.id
                        && old["page"] == page
                        && old["team"] == *team)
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
                    name: "herdr-cn".into(),
                    props: saved,
                },
            };
            t.name = name.trim().to_owned();
            (tab, pane)
        } else {
            return None;
        };
        self.model.focus_pane(&pane);
        Some(json!({"space":space,"tab":tab,"pane":pane}))
    }

    pub(super) fn team_views(&self) -> Value {
        let mut views = vec![];
        for s in &self.model.spaces {
            for tab in &s.tabs {
                for n in tab.root.panes() {
                    let Some(Content::Mod { name, props }) = n.content() else {
                        continue;
                    };
                    if name != "herdr-cn" || props["space"] != s.id || s.machine.is_some() {
                        continue;
                    }
                    if props["page"] == "team" && scope(s, n).is_none() {
                        continue;
                    }
                    views.push(json!({"space":s.id,"tab":tab.id,"pane":n.id,"page":props["page"],
                        "id":props["team"],"project":props["project"],"terminal":self.swapped.get(&n.id),
                        "active":self.model.active.as_ref()==Some(&s.id) && s.active.as_ref()==Some(&tab.id)
                            && tab.focused_pane().as_ref()==Some(&n.id)}));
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
        let record = self.live.get(addr).ok_or_else(invalid)?;
        let snapshot = crate::cn::call(
            json!({"op":"team_snapshot","space":space.id,
            "project":p["project"],"id":p["team"],"size":1}),
            false,
        )?;
        let route = TeamRoute::from_snapshot(&snapshot, addr).ok_or_else(invalid)?;
        if !route.matches(record, p, &self.core.hello["core"]["id"]) {
            return Err(invalid());
        }
        Ok(route)
    }

    pub(super) fn retain_terminal_views(&mut self) -> bool {
        let model = &self.model;
        let before = self.swapped.len();
        self.swapped.retain(|pane, addr| {
            let Some(record) = self.live.get(addr) else {
                return false;
            };
            let Some(route) = self.team_routes.get(pane) else {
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
            route.matches(record, props, &self.core.hello["core"]["id"])
        });
        if self
            .focused_pane
            .as_ref()
            .is_some_and(|p| self.team_routes.contains_key(p) && !self.swapped.contains_key(p))
        {
            self.focused_pane = None;
        }
        self.team_routes
            .retain(|pane, _| self.swapped.contains_key(pane));
        self.swapped.len() != before
    }
}

#[test]
fn member_view_rejects_recycled_terminals() {
    let team = json!({"team":"a"});
    let record = json!({"state":"live","labels":{"herdr-cn.core":"c","herdr-cn.route":"r",
        "herdr-cn.mission":"a","herdr-cn.task":"@team","herdr-cn.member":"dev","herdr-cn.agent":"codex"}});
    let mut snapshot = json!({"team":{"crew":{"members":[{"id":"dev","agent":"codex"}]}},
        "conversations":[{"terminal":"t2","owner":"r","member":"dev"}]});
    let route = TeamRoute::from_snapshot(&snapshot, "t2").unwrap();
    assert!(route.matches(&record, &team, &json!("c")));
    assert!(!route.matches(&record, &json!({"team":"b"}), &json!("c")));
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
    for invalid in ["", "remote/t2", "t", "tab"] {
        snapshot["conversations"][0]["terminal"] = json!(invalid);
        assert!(TeamRoute::from_snapshot(&snapshot, invalid).is_none());
    }
}
