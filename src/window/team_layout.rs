//! Native views for a single selected team tab. The stored tree describes
//! members and proportions. Resolve addresses independently against the current Core.
use super::super::{
    AppWindow, Axis, Content, HeaderContent, Instance, Node, SWAP, Span, corners, pane_header_mod,
    pane_size, team_dividers,
};
use super::{Kind, TeamRoute};
use gpui::*;
use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

#[path = "team_drag.rs"]
mod team_drag;
pub(in crate::window) use team_drag::TeamDrag;

#[derive(Clone, PartialEq)]
pub(super) struct TeamSplit {
    tree: Value,
    // Member -> (address, pinned leaf route). Unready members keep their space.
    seats: HashMap<String, (String, TeamRoute)>,
    waiting_for_list: bool,
}

fn contains(tree: &Value, id: &str) -> bool {
    tree == id || (tree.is_object() && (contains(&tree["a"], id) || contains(&tree["b"], id)))
}

impl TeamSplit {
    pub(super) fn contains(&self, id: &str) -> bool {
        contains(&self.tree, id)
    }
    pub(super) fn route_for(&self, addr: &str) -> Option<&TeamRoute> {
        self.seats.values().find(|(a, _)| a == addr).map(|(_, r)| r)
    }
    pub(super) fn routes(&self) -> impl Iterator<Item = &TeamRoute> {
        self.seats.values().map(|(_, route)| route)
    }
    pub(super) fn addresses(&self) -> Vec<String> {
        self.seats.values().map(|(addr, _)| addr.clone()).collect()
    }
    pub(super) fn resolve(
        snapshot: &Value,
        member: &str,
        props: &Value,
        core: &Value,
        live: &HashMap<String, Value>,
    ) -> Option<Self> {
        let tree = snapshot["team"]["layout"]
            .as_array()?
            .iter()
            .find(|t| t.is_object() && contains(t, member))?
            .clone();
        let mut seats = HashMap::new();
        let mut waiting_for_list = false;
        for session in snapshot["conversations"].as_array()? {
            let Some(addr) = session["terminal"].as_str() else {
                continue;
            };
            if !session["member"]
                .as_str()
                .is_some_and(|id| contains(&tree, id))
            {
                continue;
            }
            let Some(route) = TeamRoute::from_snapshot(snapshot, addr) else {
                continue;
            };
            if live
                .get(addr)
                .is_some_and(|record| route.matches(record, props, core))
            {
                seats.insert(route.member.clone(), (addr.to_owned(), route));
            } else {
                waiting_for_list = true;
            }
        }
        Some(Self {
            tree,
            seats,
            waiting_for_list,
        })
    }

    pub(super) fn prune(
        &mut self,
        props: &Value,
        core: &Value,
        live: &HashMap<String, Value>,
    ) -> bool {
        let before = self.seats.len();
        self.seats.retain(|_, (addr, route)| {
            live.get(addr)
                .is_some_and(|record| route.matches(record, props, core))
        });
        let changed = self.seats.len() != before;
        self.waiting_for_list |= changed;
        changed
    }
}

const TARGET: &str = "#cn-target-";
const CHANGED: &str = "小队或分屏已变更 / Team pane changed";

// A pane caption belongs to the tab, separate from role and CLI session names.
// A recreated member can share its predecessor's id, but has a new owner.
fn caption<'a>(props: &'a Value, seat: &TeamRoute) -> Option<&'a str> {
    let entry = &props["pane_names"][&seat.member];
    entry["name"]
        .as_str()
        .filter(|_| entry["owner"] == seat.owner)
}

fn identity(value: &impl Hash) -> u64 {
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

fn terminal(slot: String, addr: &str) -> Node {
    Node::block(
        slot,
        Content::Terminal {
            terminal: addr.to_owned(),
        },
    )
}

impl TeamSplit {
    fn project(&self, pane: &str, tree: &Value, page: u64, path: &str) -> Node {
        if !tree.is_object() {
            let id = tree.as_str().unwrap_or_default();
            return match self.seats.get(id) {
                Some((addr, _)) => terminal(seat_slot(pane, addr), addr),
                None => Node::block(
                    format!("{pane}#cn-wait-{page}-{path}"),
                    Content::Mod {
                        name: "#cn-wait".into(),
                        props: json!(id),
                    },
                ),
            };
        }
        let axis = if tree["axis"] == "row" {
            Axis::Row
        } else {
            Axis::Column
        };
        // Native weights divide the space left after the separator. A nested
        // container gets a share of its parent independently of its own split.
        let ratio = tree["ratio"]
            .as_u64()
            .filter(|n| (10..=90).contains(n))
            .unwrap_or(50);
        let children = [("a", ratio), ("b", 100 - ratio)]
            .into_iter()
            .map(|(key, weight)| {
                let mut child = self.project(pane, &tree[key], page, &format!("{path}{key}"));
                child.size = Some(Span::Weight {
                    weight: weight as f32,
                });
                child
            })
            .collect();
        Node::container(team_dividers::branch_id(pane, page, path), axis, children)
    }
}

const MARK: &str = "#cn-seat-";
fn seat_slot(pane: &str, addr: &str) -> String {
    format!("{pane}{MARK}{addr}{SWAP}")
}

pub(in crate::window) fn owner_pane(block: &str) -> &str {
    let Some(slot) = block.strip_suffix(SWAP) else {
        return block;
    };
    slot.rsplit_once(MARK)
        .filter(|(_, addr)| herdr_cn_runtime::is_local_terminal(addr))
        .map_or(slot, |(pane, _)| pane)
}

impl AppWindow {
    fn team_split(&self, pane: &str) -> Option<&TeamSplit> {
        self.teams.routes.get(pane)?.split.as_ref()
    }

    pub(in crate::window) fn swap_view_slot(&self, pane: &str, addr: &str) -> String {
        if self.team_split(pane).is_some() {
            seat_slot(pane, addr)
        } else {
            format!("{pane}{SWAP}")
        }
    }

    pub(in crate::window) fn add_swap_views(
        &self,
        pane: &str,
        addr: &str,
        terms: &mut Vec<(String, String)>,
    ) {
        if let Some(split) = self.team_split(pane) {
            terms.extend(
                split
                    .seats
                    .values()
                    .filter(|(addr, _)| self.zoomed_seat(pane).is_none_or(|a| addr == a))
                    .map(|(addr, _)| (seat_slot(pane, addr), addr.clone())),
            );
        } else {
            terms.push((format!("{pane}{SWAP}"), addr.to_owned()));
        }
    }

    // Match native tab zoom: blur siblings but keep their display streams,
    // selections and graphics attached until the page actually changes.
    pub(in crate::window) fn keep_zoomed_siblings(&self, terms: &mut Vec<(String, String)>) {
        for pane in self.teams.zoom.keys() {
            if let Some(addr) = self.zoomed_seat(pane)
                && terms.iter().any(|(slot, _)| *slot == seat_slot(pane, addr))
                && let Some(split) = self.team_split(pane)
            {
                for (other, _) in split.seats.values() {
                    if other != addr {
                        terms.push((seat_slot(pane, other), other.clone()));
                    }
                }
            }
        }
    }

    // A team tab mounts all seats, but only the selected role has been opened.
    // Keep native visibility rules for ordinary panes and independent shells.
    pub(in crate::window) fn viewing_team_seat(&self, slot: &str, addr: &str) -> bool {
        let pane = owner_pane(slot);
        if pane == slot
            || !self.teams.routes.contains_key(pane)
            || !self.live.get(addr).is_some_and(super::role_terminal)
        {
            return true;
        }
        self.swapped
            .get(pane)
            .is_some_and(|selected| selected == addr)
            && self.model.focused_pane().as_deref() == Some(pane)
    }

    pub(in crate::window) fn end_split_view(&mut self, pane: &str, slot: &str) -> bool {
        let Some(addr) = self.swapped.get(pane) else {
            return false;
        };
        let Some(split) = self
            .teams
            .routes
            .get_mut(pane)
            .and_then(|r| r.split.as_mut())
        else {
            return false;
        };
        if seat_slot(pane, addr) == slot {
            return false;
        }
        split
            .seats
            .retain(|_, (address, _)| seat_slot(pane, address) != slot);
        true
    }

    // A new layout, role retry or Core listing can arrive while the tab is open.
    // A recycled address must never silently switch the selected role.
    pub(in crate::window) fn refresh_team_views(&mut self, listing: bool) -> bool {
        let mut changed = false;
        let panes: Vec<_> = self
            .teams
            .routes
            .iter()
            .filter(|(_, r)| !listing || r.split.as_ref().is_some_and(|g| g.waiting_for_list))
            .map(|(p, _)| p.clone())
            .collect();
        for pane in panes {
            let Some(addr) = self.swapped.get(&pane) else {
                continue;
            };
            let old = &self.teams.routes[&pane];
            let Ok(next) = self.team_terminal(&pane, addr) else {
                self.swapped.remove(&pane);
                changed = true;
                continue;
            };
            if next == *old {
                continue;
            }
            if (next.owner.as_str(), &next.member, &next.agent)
                != (old.owner.as_str(), &old.member, &old.agent)
            {
                self.swapped.remove(&pane);
            } else {
                // This is a revision of the same member's page, not a tab
                // switch. Retire its old drag overrides even if a later edit
                // restores the original tree and hence the same branch ids.
                if let Some(previous) = &old.split
                    && next.split.as_ref().map(|s| &s.tree) != Some(&previous.tree)
                {
                    self.teams
                        .dividers
                        .forget_page(&pane, identity(&previous.tree));
                }
                if next.split.is_some() != old.split.is_some()
                    && self.focused_pane.as_ref() == Some(&pane)
                {
                    self.focused_pane = None;
                }
                self.teams.routes.insert(pane, next);
            }
            changed = true;
        }
        changed
    }

    pub(in crate::window) fn focus_team_seat(&mut self, block: &str, cx: &mut Context<Self>) {
        let pane = owner_pane(block);
        let Some(route) = self.teams.routes.get_mut(pane) else {
            return;
        };
        let Some(split) = route.split.as_ref() else {
            return;
        };
        let Some((address, leaf)) = split
            .seats
            .values()
            .find(|(address, _)| seat_slot(pane, address) == block)
        else {
            return;
        };
        if self.swapped.get(pane) == Some(address) {
            return;
        }
        route.member.clone_from(&leaf.member);
        route.owner.clone_from(&leaf.owner);
        route.agent.clone_from(&leaf.agent);
        route.name.clone_from(&leaf.name);
        self.swapped.insert(pane.to_owned(), address.clone());
        self.mark_selected_seat(pane);
        self.publish(cx);
    }

    fn seat(&self, pane: &str, addr: &str) -> Option<&TeamRoute> {
        let route = self.teams.routes.get(pane)?;
        match &route.split {
            Some(split) => split.route_for(addr),
            None => (self.swapped.get(pane)? == addr).then_some(route),
        }
    }

    // The view slot is deliberately stable, but an action must not outlive
    // the route that supplied its header (including a recycled Core address).
    pub(in crate::window) fn team_target(&self, pane: &str, addr: &str) -> Option<String> {
        let route = self.seat(pane, addr)?;
        let stamp = identity(&(addr, &route.owner, &route.member, &route.agent));
        Some(format!(
            "{}{TARGET}{stamp:x}",
            self.swap_view_slot(pane, addr)
        ))
    }

    fn zoomed_seat(&self, pane: &str) -> Option<&str> {
        let addr = self.teams.zoom.get(pane)?;
        (self.swapped.get(pane) == Some(addr) && self.team_split(pane).is_some())
            .then_some(addr.as_str())
    }

    pub(in crate::window) fn team_neighbor(&self, pane: &str, dir: &str) -> Option<String> {
        let root = self.team_pane_tree(pane)?;
        let from = self.swap_view_slot(pane, self.swapped.get(pane)?);
        let bounds = self.bounds.borrow();
        let candidates = root
            .terminals()
            .into_iter()
            .filter(|leaf| leaf.id != from)
            .filter_map(|leaf| Some((leaf.id.clone(), *bounds.get(&leaf.id)?)));
        super::super::nearest(*bounds.get(&from)?, dir, candidates, &[])
    }

    pub(in crate::window) fn toggle_team_zoom(&mut self, pane: &str) -> bool {
        if !self.teams.routes.contains_key(pane) {
            return false;
        }
        if self.teams.zoom.remove(pane).is_none()
            && self.team_split(pane).is_some()
            && let Some(addr) = self.swapped.get(pane)
        {
            self.teams.zoom.insert(pane.to_owned(), addr.clone());
        }
        true
    }

    pub(in crate::window) fn team_pane_tree(&self, pane: &str) -> Option<Node> {
        let route = self.teams.routes.get(pane)?;
        let addr = self.swapped.get(pane)?;
        if let Some(split) = &route.split
            && self.zoomed_seat(pane).is_none()
        {
            let mut root = split.project(pane, &split.tree, identity(&split.tree), "");
            self.teams.dividers.prepare(&mut root);
            Some(root)
        } else {
            Some(terminal(self.swap_view_slot(pane, addr), addr))
        }
    }

    pub(in crate::window) fn team_frame(
        &self,
        pane: &str,
        root: &Node,
    ) -> Option<pane_size::TabFrame<'_>> {
        let count = if self.team_split(pane).is_some() {
            2
        } else {
            1
        };
        pane_size::TabFrame::new(self.pane_style()?, count, root)
    }

    pub(in crate::window) fn team_headers(&self, pane: &str) -> Vec<(String, Instance)> {
        let Some(root) = self.team_pane_tree(pane) else {
            return vec![];
        };
        let Some(HeaderContent::Mod { name, props }) = self
            .team_frame(pane, &root)
            .and_then(|f| f.style.header.as_ref())
            .map(|h| &h.content)
        else {
            return vec![];
        };
        root.panes()
            .into_iter()
            .filter_map(|leaf| {
                let target = self.team_target(pane, leaf.terminal()?)?;
                let (slot, mut header) = pane_header_mod(leaf, name, props);
                header.props["pane"] = json!(target);
                header.props["teamSeat"] = json!(true);
                Some((slot, header))
            })
            .collect()
    }

    // An agent may handle mouse events in its terminal. Its native header
    // always opens the same menu, pinned to this rendered seat.
    pub(in crate::window) fn team_header_menu<E: InteractiveElement>(
        &self,
        head: E,
        slot: &str,
        cx: &mut Context<Self>,
    ) -> E {
        let target = if owner_pane(slot) == slot {
            let Some(target) = self.ordinary_menu_target(slot) else {
                return head;
            };
            target
        } else {
            let Some(term) = self.terms.get(slot) else {
                return head;
            };
            let target = self.terminal_menu_target(slot, &term.address);
            if !target["teamSeat"].is_string() {
                return head;
            }
            target
        };
        head.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_menu("pane", target.clone(), Some(event.position), window, cx);
            }),
        )
    }

    // Only the per-leaf headers read this projection. The model and the
    // normal panes() API still have a single owning team page.
    pub(in crate::window) fn team_header_panes(&self, focused: Option<&str>) -> Value {
        let mut rows = Vec::new();
        for (pane, route) in &self.teams.routes {
            let Some(selected) = self.swapped.get(pane) else {
                continue;
            };
            let Some(props) = self
                .model
                .tab_of(pane)
                .and_then(|t| t.root.find(pane))
                .and_then(|node| super::scope(self.model.space_of(pane)?, node))
            else {
                continue;
            };
            let mut addresses = route
                .split
                .as_ref()
                .map_or_else(|| vec![selected.clone()], TeamSplit::addresses);
            addresses.sort();
            for addr in addresses {
                let Some(leaf) = self.seat(pane, &addr) else {
                    continue;
                };
                let name = caption(props, leaf)
                    .or_else(|| (leaf.agent != "@shell").then_some(leaf.name.as_str()));
                let record = self.live.get(&addr);
                let cwd = self
                    .cwds
                    .get(&addr)
                    .map(String::as_str)
                    .or_else(|| record.and_then(|r| r["cwd"].as_str()));
                rows.push(json!({
                    "pane":self.team_target(pane, &addr),"slot":self.swap_view_slot(pane, &addr),
                    "tab":pane, "terminal":addr, "name":name,
                    "title": name.or_else(|| record.and_then(|r|r["title"].as_str())),
                    "cwd":cwd, "branch":self.model.folder_info.get(&addr).and_then(|f|f.branch.as_ref()),
                    "status":self.model.status(&addr), "program":self.program(&addr),
                    "focused": focused == Some(pane) && selected == &addr,
                    "zoomed": self.zoomed_seat(pane) == Some(addr.as_str()), "movable":self.pane_movable(&self.swap_view_slot(pane,&addr))
                }));
            }
        }
        Value::Array(rows)
    }

    fn checked_seat(&self, target: &str) -> Result<(&str, &TeamRoute, &Value), &'static str> {
        let (slot, _) = target.rsplit_once(TARGET).ok_or(CHANGED)?;
        let pane = owner_pane(slot);
        let node = self
            .model
            .active_tab()
            .and_then(|t| t.shown().find(pane))
            .ok_or(CHANGED)?;
        let props = self
            .model
            .space_of(pane)
            .and_then(|s| super::scope(s, node))
            .ok_or(CHANGED)?;
        let addr = self
            .terms
            .get(slot)
            .map(|t| t.address.as_str())
            .ok_or(CHANGED)?;
        let route = self.seat(pane, addr).ok_or(CHANGED)?;
        if !self.shows_tab()
            || self.team_target(pane, addr).as_deref() != Some(target)
            || self.zoomed_seat(pane).is_some_and(|a| a != addr)
            || !self
                .live
                .get(addr)
                .is_some_and(|r| route.matches(r, props, &self.core.hello["core"]["id"]))
        {
            return Err(CHANGED);
        }
        Ok((addr, route, props))
    }

    pub(in crate::window) fn team_seat_arg(args: &Value) -> Option<&str> {
        Self::arg(args, "pane").filter(|id| id.contains(TARGET))
    }

    // Keep the original qualified id in the prompt. Re-check it on submit
    // without changing focus or resolving it to the enclosing mod pane.
    pub(in crate::window) fn team_caption(
        &self,
        args: &Value,
    ) -> Result<Option<String>, &'static str> {
        let (_, route, props) = self.checked_seat(Self::team_seat_arg(args).ok_or(CHANGED)?)?;
        Ok(caption(props, route).map(str::to_owned))
    }

    pub(in crate::window) fn rename_team_pane(&mut self, args: &Value) -> Result<(), &'static str> {
        let target = Self::team_seat_arg(args).ok_or(CHANGED)?;
        let name = Self::arg(args, "name").ok_or(CHANGED)?.trim();
        let (_, route, _) = self.checked_seat(target)?;
        let member = route.member.clone();
        let owner = route.owner.clone();
        let pane = owner_pane(target.rsplit_once(TARGET).ok_or(CHANGED)?.0);
        let tab = self.model.tab_of(pane).ok_or(CHANGED)?.id.clone();
        let node = self
            .model
            .tab_mut(&tab)
            .and_then(|t| t.root.find_mut(pane))
            .ok_or(CHANGED)?;
        let Kind::Block {
            content: Content::Mod { props, .. },
        } = &mut node.kind
        else {
            return Err(CHANGED);
        };
        if name.is_empty() {
            if let Some(names) = props["pane_names"].as_object_mut() {
                names.remove(&member);
            }
        } else {
            if !props["pane_names"].is_object() {
                props["pane_names"] = json!({});
            }
            props["pane_names"][&member] = json!({"name": name, "owner": owner});
        }
        Ok(())
    }

    // Resolve before the async launch path, so an action on a non-selected
    // header always uses that leaf. Never fall back to closing the whole tab.
    pub(in crate::window) fn select_header_target(
        &mut self,
        name: &str,
        args: &mut Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !matches!(
            name,
            "pane.split" | "pane.close" | "pane.zoom" | "pane.focus"
        ) {
            return Ok(());
        }
        let Some(target) = Self::team_seat_arg(args) else {
            return Ok(());
        };
        let (slot, _) = target.rsplit_once(TARGET).ok_or(CHANGED)?;
        let pane = owner_pane(slot);
        let (addr, route, _) = self.checked_seat(target)?;
        if matches!(name, "pane.split" | "pane.close") {
            let current = self.team_terminal(pane, addr).map_err(|_| CHANGED)?;
            if current.owner != route.owner
                || current.member != route.member
                || current.agent != route.agent
                || current.split != self.teams.routes[pane].split
            {
                return Err(CHANGED);
            }
        }
        self.model.focus_pane(pane);
        self.focused_block = None;
        self.focus_team_seat(slot, cx);
        self.focused_pane = None;
        if let Some(focus) = self.pane_focus(pane, cx) {
            focus.focus(window, cx);
        }
        args["pane"] = json!(pane);
        Ok(())
    }

    pub(in crate::window) fn render_team_block(
        &self,
        pane: &str,
        name: &str,
        props: &Value,
        focused: &HashSet<String>,
        scope: corners::Scope<'_>,
        rendered_dividers: &mut HashSet<(String, usize)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if name == "#cn-wait" {
            let hint = if crate::cn::chinese() {
                "未就绪"
            } else {
                "Not ready"
            };
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(super::super::c("muted"))
                .child(format!("@{} · {hint}", props.as_str().unwrap_or_default()))
                .into_any_element();
        }
        let strip = self.render_slot(pane, cx);
        if !self.teams.routes.contains_key(pane) {
            return strip;
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .h(crate::settings::z(44.))
                    .flex_none()
                    .child(strip),
            )
            .child(div().flex_1().min_h_0().child(self.render_team_body(
                pane,
                focused,
                scope,
                rendered_dividers,
                cx,
            )))
            .into_any_element()
    }

    fn render_team_body(
        &self,
        pane: &str,
        focused: &HashSet<String>,
        scope: corners::Scope<'_>,
        rendered_dividers: &mut HashSet<(String, usize)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(root) = self.team_pane_tree(pane) else {
            return div().into_any_element();
        };
        let mut selection = HashSet::new();
        if focused.contains(pane)
            && let Some(addr) = self.swapped.get(pane)
        {
            selection.insert(self.swap_view_slot(pane, addr));
        }
        self.render_node(
            &root,
            &selection,
            self.team_frame(pane, &root),
            scope,
            rendered_dividers,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Axis, Node, TeamSplit, identity, owner_pane, pane_size, seat_slot};
    use serde_json::json;
    use std::collections::HashMap;

    #[test]
    fn native_split_weights_follow_each_saved_branch_including_unready_seats() {
        let split = TeamSplit {
            tree: json!({"axis":"row","ratio":65,
                "a":{"axis":"row","a":"dev","b":"review"},
                "b":{"axis":"column","ratio":30,"a":"qa","b":"@shell-x"}}),
            seats: HashMap::new(),
            waiting_for_list: true,
        };
        let native = split.project("p", &split.tree, identity(&split.tree), "");
        let weights = |node: &Node| {
            node.children()
                .iter()
                .map(pane_size::weight)
                .collect::<Vec<_>>()
        };
        assert_eq!(native.axis(), Some(Axis::Row));
        assert_eq!(weights(&native), [65., 35.]);
        assert_eq!(weights(&native.children()[0]), [50., 50.]);
        assert_eq!(native.children()[1].axis(), Some(Axis::Column));
        assert_eq!(weights(&native.children()[1]), [30., 70.]);
    }

    #[test]
    fn only_render_current_tab_and_verified_local_members() {
        let snapshot = json!({"team":{"space":"s","project":"/one","layout":[{"axis":"row","a":"dev","b":{"axis":"column","a":"qa","b":"doc"}},"other"],
            "crew":{"members":[{"id":"dev","agent":"codex"},{"id":"qa","agent":"claude"},{"id":"doc","agent":"codex"},{"id":"other","agent":"codex"}]}},
            "conversations":[{"member":"dev","owner":"a","terminal":"t2"},{"member":"qa","owner":"b","terminal":"t3"},
                {"member":"doc","owner":"d","terminal":"remote/t4"},{"member":"other","owner":"e","terminal":"t5"}]});
        let record = |member: &str, agent: &str, owner: &str| {
            json!({"state":"live","labels":{"herdr-cn.core":"c","herdr-cn.route":owner,
            "herdr-cn.mission":"m","herdr-cn.task":"@team","herdr-cn.member":member,"herdr-cn.agent":agent}})
        };
        let mut live = HashMap::from([
            ("t2".into(), record("dev", "codex", "a")),
            ("t3".into(), record("qa", "claude", "b")),
            ("remote/t4".into(), record("doc", "codex", "d")),
            ("t5".into(), record("other", "codex", "e")),
        ]);
        let props = json!({"team":"m","space":"s","project":"/one"});
        let core = json!("c");
        let mut split = TeamSplit::resolve(&snapshot, "qa", &props, &core, &live).unwrap();
        assert_eq!(split.seats.len(), 2);
        assert!(split.seats.contains_key("dev") && split.seats.contains_key("qa"));
        assert!(TeamSplit::resolve(&snapshot, "other", &props, &core, &live).is_none());
        live.insert("t3".into(), record("qa", "claude", "wrong"));
        assert!(split.prune(&props, &core, &live));
        assert!(split.waiting_for_list);
        assert_eq!(split.seats.len(), 1);
        assert_eq!(owner_pane(&seat_slot("p2", "t2")), "p2");
        assert_eq!(owner_pane("pb#swap"), "pb");
    }
}
