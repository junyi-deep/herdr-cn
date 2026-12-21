//! Use the native grip, preview and cancellation gesture. Only the saved
//! layout of the active team page changes. Slots and their streams stay put.
use super::super::team_panes;
use super::{AppWindow, Axis, CHANGED, Node, Span, TeamSplit, contains, owner_pane, seat_slot};
use crate::layout::Edge;
use crate::window::pane_drag::{drop_zone, top_strip};
use gpui::{Context, Pixels, Point, Window};
use serde_json::{Value, json};

pub(in crate::window) struct TeamDrag {
    pane: String,
    source: String,
    team: Value,
    split: TeamSplit,
}

fn swap(node: &mut Value, source: &str, target: &str) {
    if *node == source {
        *node = json!(target);
    } else if *node == target {
        *node = json!(source);
    } else if node.is_object() {
        swap(&mut node["a"], source, target);
        swap(&mut node["b"], source, target);
    }
}

fn rearrange(
    tree: &mut Value,
    source: &str,
    target: &str,
    edge: Option<Edge>,
) -> Result<(), &'static str> {
    if source == target || !contains(tree, source) || !contains(tree, target) {
        return Err(CHANGED);
    }
    if let Some(edge) = edge {
        let axis = if matches!(edge, Edge::Left | Edge::Right) {
            Axis::Row
        } else {
            Axis::Column
        };
        let mut next = team_panes::filtered(tree, &|id| id == source).ok_or(CHANGED)?;
        if !team_panes::insert(&mut next, target, source, axis) {
            return Err(CHANGED);
        }
        *tree = next;
        if matches!(edge, Edge::Right | Edge::Bottom) {
            return Ok(());
        }
    }
    swap(tree, source, target);
    Ok(())
}

// Fold any in-window divider adjustments into the committed page. Don't
// synthesize ratios on unchanged branches or overwrite hidden subtrees.
fn copy_ratios(tree: &mut Value, node: &Node) {
    let [a, b] = node.children() else { return };
    if let (Some(Span::Weight { weight: x }), Some(Span::Weight { weight: y })) = (a.size, b.size) {
        let ratio = (100. * x / (x + y)).round().clamp(10., 90.) as u64;
        if ratio != tree["ratio"].as_u64().unwrap_or(50) {
            tree["ratio"] = json!(ratio);
        }
    }
    copy_ratios(&mut tree["a"], a);
    copy_ratios(&mut tree["b"], b);
}

impl AppWindow {
    pub(in crate::window) fn team_pane_movable(&self, pane: &str, slot: &str) -> bool {
        self.zoomed_seat(pane).is_none()
            && self
                .team_split(pane)
                .is_some_and(|split| split.seats.len() >= 2)
            && self.terms.get(slot).is_some_and(|term| {
                self.swap_view_slot(pane, &term.address) == slot
                    && self.seat(pane, &term.address).is_some()
            })
    }

    pub(in crate::window) fn team_grip_at(&self, pane: &str, at: Point<Pixels>) -> Option<String> {
        let split = self.team_split(pane)?;
        let bounds = self.bounds.borrow();
        let rows = self.pane_grip_rows.borrow();
        split.seats.values().find_map(|(addr, _)| {
            let slot = seat_slot(pane, addr);
            (top_strip(*bounds.get(&slot)?, *rows.get(&slot)?, at) && self.pane_movable(&slot))
                .then_some(slot)
        })
    }

    pub(in crate::window) fn team_drag_start(&self, source: &str) -> Option<TeamDrag> {
        let pane = owner_pane(source);
        if pane == source {
            return None;
        }
        let split = self.team_split(pane)?;
        let addr = &self.terms.get(source)?.address;
        let (_, _, props) = self.checked_seat(&self.team_target(pane, addr)?).ok()?;
        Some(TeamDrag {
            pane: pane.into(),
            source: source.into(),
            team: props["team"].clone(),
            split: split.clone(),
        })
    }

    pub(in crate::window) fn team_drag_target(
        &self,
        drag: &TeamDrag,
        at: Point<Pixels>,
    ) -> Option<(String, Option<Edge>)> {
        if self.team_split(&drag.pane)? != &drag.split || !self.pane_movable(&drag.source) {
            return None;
        }
        let bounds = self.bounds.borrow();
        drag.split.seats.values().find_map(|(addr, _)| {
            let slot = seat_slot(&drag.pane, addr);
            if slot == drag.source {
                return None;
            }
            let edge = drop_zone(*bounds.get(&slot)?, at)?;
            self.pane_movable(&slot).then_some((slot, edge))
        })
    }

    fn move_team_seat(
        &self,
        drag: &TeamDrag,
        target: &str,
        edge: Option<Edge>,
    ) -> Result<(), String> {
        let pane = &drag.pane;
        if owner_pane(target) != pane || self.team_split(pane) != Some(&drag.split) {
            return Err(CHANGED.into());
        }
        let seat = |slot: &str| {
            let addr = &self.terms.get(slot).ok_or(CHANGED)?.address;
            self.checked_seat(&self.team_target(pane, addr).ok_or(CHANGED)?)
        };
        let (_, source, props) = seat(&drag.source)?;
        let (_, dest, _) = seat(target)?;
        if props["team"] != drag.team {
            return Err(CHANGED.into());
        }

        // Read the authoritative (unfiltered) tree to retain closed members and
        // other tabs. Compare the live projection against the mouse-down one,
        // then use the runtime's crew, layout and tab-name compare-and-set.
        let mut snapshot = self.seat_snapshot(pane)?;
        let mut req = team_panes::update(&snapshot["team"]);
        team_panes::project_shells(&mut snapshot, self.team_shells(props));
        let current = TeamSplit::resolve(
            &snapshot,
            &source.member,
            props,
            &self.core.hello["core"]["id"],
            &self.live,
        );
        if current.as_ref() != Some(&drag.split) {
            return Err(CHANGED.into());
        }
        let tree = req["layout"]
            .as_array_mut()
            .ok_or(CHANGED)?
            .iter_mut()
            .find(|tab| contains(tab, &source.member))
            .ok_or(CHANGED)?;
        if *tree == drag.split.tree {
            copy_ratios(tree, &self.team_pane_tree(pane).ok_or(CHANGED)?);
        }
        rearrange(tree, &source.member, &dest.member, edge)?;
        if req["layout"] != req["expected_layout"] {
            crate::cn::call(req, false)?;
        }
        Ok(())
    }

    pub(in crate::window) fn team_drag_release(
        &mut self,
        drag: TeamDrag,
        target: Option<(String, Option<Edge>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((target, edge)) = target else { return };
        if let Err(e) = self.move_team_seat(&drag, &target, edge) {
            self.error_notice(&crate::cn::tr("Move pane"), &e, window, cx);
            return;
        }
        self.model.focus_pane(&drag.pane);
        self.focus_team_seat(&drag.source, cx);
        self.focused_block = None;
        self.focused_pane = None;
        self.refresh_team_views(false);
        self.sync(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_drop_preserves_hidden_seats_and_unrelated_ratios_on_every_edge() {
        let before = json!({"axis":"row","ratio":43,
            "a":{"axis":"column","a":"dev","b":"closed"},
            "b":{"axis":"row","ratio":60,"a":"qa","b":"waiting"}});
        for (edge, axis, a, b) in [
            (Edge::Top, "column", "dev", "qa"),
            (Edge::Bottom, "column", "qa", "dev"),
            (Edge::Left, "row", "dev", "qa"),
            (Edge::Right, "row", "qa", "dev"),
        ] {
            let mut after = before.clone();
            rearrange(&mut after, "dev", "qa", Some(edge)).unwrap();
            assert_eq!(
                after,
                json!({"axis":"row","ratio":43,"a":"closed",
                "b":{"axis":"row","ratio":60,"a":{"axis":axis,"a":a,"b":b},"b":"waiting"}})
            );
        }
        let mut after = before.clone();
        for bad in ["dev", "missing"] {
            assert!(rearrange(&mut after, "dev", bad, Some(Edge::Left)).is_err());
            assert_eq!(before, after);
        }
    }
}
