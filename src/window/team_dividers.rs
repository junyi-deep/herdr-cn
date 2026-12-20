//! A team page is projected into native panes afresh on every draw. Keep
//! only the proportions set by the window's ordinary divider drag, never
//! terminal addresses or a second persisted copy of the layout.
use super::{AppWindow, Axis, Node, Span};
use std::collections::HashMap;

const MARK: &str = "#cn-split-";

pub(super) fn branch_id(pane: &str, page: impl std::fmt::Display, path: &str) -> String {
    format!("{pane}{MARK}{page}-{path}")
}

fn owner(container: &str) -> Option<&str> {
    container.rsplit_once(MARK).map(|(pane, _)| pane)
}

impl AppWindow {
    // Look up the actual page on every drag event. A page change, zoom
    // or removal between mouse-down and mouse-move invalidates the handle.
    pub(super) fn team_divider_node(&self, container: &str) -> Option<Node> {
        let pane = owner(container)?;
        self.model.active_tab()?.shown().find(pane)?;
        self.team_pane_tree(pane)?.find(container).cloned()
    }
}

#[derive(Default)]
pub(super) struct TeamDividers {
    weights: HashMap<String, (Axis, [Span; 2])>,
}

impl TeamDividers {
    pub(super) fn prepare(&self, node: &mut Node) {
        let Some(axis) = node.axis() else { return };
        let saved = self.weights.get(&node.id);
        let Some(children) = node.children_mut() else {
            return;
        };
        if let Some((saved_axis, sizes)) = saved
            && *saved_axis == axis
            && children.len() == sizes.len()
        {
            for (child, size) in children.iter_mut().zip(sizes) {
                child.size = Some(*size);
            }
        }
        for child in children {
            self.prepare(child);
        }
    }

    pub(super) fn remember(&mut self, node: &Node) {
        let Some(axis) = node.axis() else { return };
        let [a, b] = node.children() else { return };
        if let (Some(a), Some(b)) = (a.size, b.size) {
            self.weights.insert(node.id.clone(), (axis, [a, b]));
        }
    }

    pub(super) fn forget_page(&mut self, pane: &str, page: u64) {
        let prefix = branch_id(pane, page, "");
        self.weights.retain(|id, _| !id.starts_with(&prefix));
    }

    pub(super) fn retain(&mut self, mut pane_exists: impl FnMut(&str) -> bool) {
        self.weights
            .retain(|id, _| owner(id).is_some_and(&mut pane_exists));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Content;

    fn projection(pane: &str, page: usize) -> Node {
        let leaf = |id: &str| {
            Node::block(
                id,
                Content::Terminal {
                    terminal: id.into(),
                },
            )
        };
        let column = Node::container(
            branch_id(pane, page, "b"),
            Axis::Column,
            vec![leaf("t2"), leaf("t3")],
        );
        Node::container(
            branch_id(pane, page, ""),
            Axis::Row,
            vec![leaf("t1"), column],
        )
    }

    #[test]
    fn restoring_a_saved_page_does_not_resurrect_obsolete_drags() {
        let mut dividers = TeamDividers::default();
        let mut original = projection("p", 1);
        let mut sibling = projection("p", 10);
        for page in [&mut original, &mut sibling] {
            for (child, weight) in page.children_mut().unwrap().iter_mut().zip([40., 60.]) {
                child.size = Some(Span::Weight { weight });
            }
            dividers.remember(page);
        }
        dividers.forget_page("p", 1);
        let mut changed = projection("p", 2);
        for (child, weight) in changed.children_mut().unwrap().iter_mut().zip([65., 35.]) {
            child.size = Some(Span::Weight { weight });
        }
        let expected = changed.clone();
        dividers.prepare(&mut changed);
        assert_eq!(changed, expected);
        let mut restored = projection("p", 1);
        dividers.prepare(&mut restored);
        assert_eq!(restored, projection("p", 1));
        let mut other = projection("p", 10);
        dividers.prepare(&mut other);
        assert_eq!(other, sibling);
    }

    #[test]
    fn native_weights_follow_only_their_page_and_branch() {
        let mut dividers = TeamDividers::default();
        let mut root = projection("p", 1);
        let mut resize = |node: &mut Node, weights: [f32; 2]| {
            for (child, weight) in node.children_mut().unwrap().iter_mut().zip(weights) {
                child.size = Some(Span::Weight { weight });
            }
            dividers.remember(node);
        };
        resize(&mut root, [1.5, 0.5]);
        resize(&mut root.children_mut().unwrap()[1], [0.75, 1.25]);
        let mut redraw = projection("p", 1);
        dividers.prepare(&mut redraw);
        assert_eq!(redraw, root);

        for mut other in [projection("p", 2), projection("q", 1)] {
            let initial = other.clone();
            dividers.prepare(&mut other);
            assert_eq!(other, initial);
        }
        dividers.retain(|pane| pane == "p");
        assert_eq!(dividers.weights.len(), 2);
        dividers.retain(|pane| pane != "p");
        let mut reopened = projection("p", 1);
        dividers.prepare(&mut reopened);
        assert_eq!(reopened, projection("p", 1));
    }
}
