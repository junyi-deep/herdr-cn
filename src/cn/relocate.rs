//! Layout-only moves. The host owns terminal labels and persistence. Never run
//! a close command here, even if a space loses its last tab.
use crate::{
    layout::Axis,
    model::{Model, Space, Tab},
};

#[derive(Clone, Copy)]
pub(crate) enum Destination<'a> {
    Space(&'a str),
    NewSpace {
        id: &'a str,
        name: &'a str,
        folder: &'a str,
    },
    Tab {
        space: &'a str,
        tab: &'a str,
    },
    NewTab {
        id: &'a str,
    },
}

fn vacant(model: &Model, id: &str, machine: Option<&str>) -> bool {
    let (prefix, local) = id
        .split_once('/')
        .map_or((None, id), |(m, local)| (Some(m), local));
    prefix == machine
        && !local.is_empty()
        && !local.contains('/')
        && model.space(id).is_none()
        && model.space_of(id).is_none()
}

// Model::remove_tab closes the whole workspace when the tab was its last.
// Moving the tab must leave that workspace and its associations intact.
fn detach(space: &mut Space, index: usize) -> Tab {
    let selected = space
        .active_tab()
        .is_some_and(|tab| tab.id == space.tabs[index].id);
    let tab = space.tabs.remove(index);
    if selected {
        space.active = space.tabs[index..]
            .iter()
            .chain(space.tabs[..index].iter().rev())
            .find(|t| t.settled.is_none())
            .or_else(|| space.tabs.get(index).or(space.tabs.last()))
            .map(|t| t.id.clone());
    }
    tab
}

/// Check the complete source and destination before detaching anything. A
/// stale menu target never falls back to the tab or pane that now has focus.
pub(crate) fn apply(
    model: &mut Model,
    space: &str,
    tab: &str,
    pane: Option<&str>,
    dest: Destination<'_>,
) -> bool {
    let Some(from) = model.space(space) else {
        return false;
    };
    let Some(index) = from.tabs.iter().position(|t| t.id == tab) else {
        return false;
    };
    let source = &from.tabs[index];
    let machine = from.machine.as_deref();
    let same_machine = |id| model.space(id).is_some_and(|s| s.machine == from.machine);
    let Some(pane) = pane else {
        match dest {
            Destination::Space(id) if id != space && same_machine(id) => {
                let moved = detach(model.space_mut(space).unwrap(), index);
                model.add_tab(id, moved);
            }
            Destination::NewSpace { id, name, folder }
                if machine.is_none() && vacant(model, id, None) =>
            {
                let moved = detach(model.space_mut(space).unwrap(), index);
                model.add_space(id, name, folder, moved);
                model.order_spaces();
            }
            _ => return false,
        }
        return model.select_tab(tab);
    };
    let Some(node) = source.root.find(pane).filter(|p| p.is_pane()) else {
        return false;
    };
    let single = source.root.panes().len() == 1;
    let mut moved = node.clone();
    // Size belongs to the old split, not to its content.
    moved.size = None;
    let next = match dest {
        Destination::Tab {
            space: target,
            tab: id,
        } if id != tab && same_machine(target) => {
            let Some(mut next) = model.space(target).and_then(|s| s.tab(id)).cloned() else {
                return false;
            };
            let Some(anchor) = next.focused_pane() else {
                return false;
            };
            if !next.root.find(&anchor).is_some_and(|n| n.is_pane())
                || next.root.find(pane).is_some()
            {
                return false;
            }
            let machine = from.machine.clone();
            let wrapper = model.fresh_id_on("s", machine.as_deref());
            if !next.root.split(&anchor, Axis::Row, moved, wrapper) {
                return false;
            }
            next.zoomed = None;
            next.focus(pane);
            next
        }
        Destination::NewTab { id } if !single && vacant(model, id, machine) => {
            Tab::with_pane(id, "", moved)
        }
        _ => return false,
    };
    // Remove from the source before publishing the new tree. Pane lookup is
    // global and would otherwise find an earlier destination first.
    if single {
        detach(model.space_mut(space).unwrap(), index);
    } else {
        model.remove_pane(pane);
    }
    let id = next.id.clone();
    if matches!(dest, Destination::NewTab { .. }) {
        model.add_tab(space, next);
    } else {
        *model.tab_mut(&id).unwrap() = next;
    }
    model.select_tab(&id)
}

#[cfg(test)]
#[path = "relocate_tests.rs"]
mod tests;
