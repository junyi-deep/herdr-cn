//! Only the gap between a local rename and its layout acknowledgement.
//! Never save OSC titles, process names, terminal contents or a second layout.
use super::{mods, ordinary, ordinary_store, team_mod};
use crate::{
    hc::Core,
    layout::Content,
    mirror::Document,
    mirror_sync::{self, Outcome, Slot, Work},
    model::Model,
};
use herdr_cn_runtime::is_local_terminal;
use serde::{Deserialize, Serialize};
use std::{fs, time::Duration};

const FILE: &str = "ordinary-renames-v1.json";
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize)]
struct Pending {
    core: String,
    version: u64,
    edits: Vec<Edit>,
}

#[derive(Serialize, Deserialize)]
struct Edit {
    space: String,
    tab: String,
    pane: String,
    address: String,
    name: Name,
}

#[derive(Serialize, Deserialize)]
enum Name {
    Tab(String),
    Pane(Option<String>),
}

fn edits(base: &Document, current: &Model) -> Vec<Edit> {
    let mut old = Model::default();
    base.replace(&mut old, None);
    let mut changes = Vec::new();
    for space in &old.spaces {
        let Some(live) = current.space(&space.id).filter(|s| s.machine.is_none()) else {
            continue;
        };
        for tab in &space.tabs {
            let Some(now) = live.tab(&tab.id) else {
                continue;
            };
            if tab.root.walk().iter().any(|n| matches!(n.content(), Some(Content::Mod { name, .. }) if name == team_mod::NAME)) {
                continue;
            }
            let mut tab_changed = tab.name != now.name;
            for pane in tab.root.terminals() {
                let Some(address) = pane.terminal().filter(|a| is_local_terminal(a)) else {
                    continue;
                };
                let Some(node) = now
                    .root
                    .find(&pane.id)
                    .filter(|n| n.terminal() == Some(address))
                else {
                    continue;
                };
                let change = |name| Edit {
                    space: space.id.clone(),
                    tab: tab.id.clone(),
                    pane: pane.id.clone(),
                    address: address.into(),
                    name,
                };
                if tab_changed {
                    changes.push(change(Name::Tab(now.name.clone())));
                    tab_changed = false;
                }
                if pane.title != node.title {
                    changes.push(change(Name::Pane(node.title.clone())));
                }
            }
        }
    }
    changes
}

pub(crate) fn remember(core: &Core, slot: Option<&Slot>, current: &Model) {
    let Some(slot) = slot else { return };
    let Some(base) = slot.document.as_ref() else {
        return;
    };
    let Some(id) = core.hello["core"]["id"]
        .as_str()
        .filter(|id| !id.is_empty())
    else {
        return;
    };
    if slot.blocked || *base == Document::capture(current, None) {
        return;
    }
    let edits = edits(base, current);
    if !edits.is_empty() {
        let pending = Pending {
            core: id.into(),
            version: slot.version,
            edits,
        };
        if let Ok(bytes) = serde_json::to_vec(&pending)
            && ordinary_store::write_private(&mods::app_dir(), FILE, &bytes).is_err()
        {
            tracing::warn!("could not save unacknowledged terminal names");
        }
    }
}

impl Pending {
    fn merge(self, core: &str, version: u64, mut model: Model) -> Option<Document> {
        if self.core != core || self.version != version || self.edits.is_empty() {
            return None;
        }
        for edit in self.edits {
            let space = model
                .spaces
                .iter_mut()
                .find(|s| s.id == edit.space && s.machine.is_none())?;
            let tab = space.tabs.iter_mut().find(|t| t.id == edit.tab)?;
            let pane = tab.root.find_mut(&edit.pane)?;
            if pane.terminal() != Some(edit.address.as_str()) {
                return None;
            }
            match edit.name {
                Name::Tab(name) => tab.name = name,
                Name::Pane(title) => pane.title = title,
            }
        }
        Some(Document::capture(&model, None))
    }
}

// Run before any shell replacement changes terminal addresses. A newer
// document (including another screen's edit) always wins, even during CAS.
pub(super) fn recover(core: &Core) {
    let path = mods::app_dir().join(FILE);
    let Ok(bytes) = ordinary_store::read_private(&path) else {
        return;
    };
    let Ok(pending) = serde_json::from_slice::<Pending>(&bytes) else {
        return;
    };
    let Some(id) = core.hello["core"]["id"].as_str() else {
        return;
    };
    let Some((model, version)) = ordinary::layout(core, TIMEOUT) else {
        return;
    };
    if let Some(doc) = pending.merge(id, version, model) {
        let work = Work {
            machine: String::new(),
            version,
            write: Some(doc),
        };
        if !matches!(
            mirror_sync::round_timeout(core, work, TIMEOUT).1,
            Outcome::Written(..) | Outcome::Conflict(..)
        ) {
            tracing::warn!("could not sync pending ordinary terminal names");
            return;
        }
    }
    let _ = fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layout::Axis, model::Tab};

    fn initial() -> Model {
        let mut m = Model::default();
        m.add_space("s", "local", "", Tab::new("a", "same", "p1", "t1"));
        assert!(m.split("p1", Axis::Column, "p2", "t2"));
        m.add_tab_unselected("s", Tab::new("b", "same", "p3", "t3"));
        m.tab_mut("a").unwrap().root.find_mut("p2").unwrap().title = Some("clear me".into());
        m
    }

    fn pending() -> Pending {
        let mut m = initial();
        let base = Document::capture(&m, None);
        assert!(edits(&base, &m).is_empty());
        m.tab_mut("a").unwrap().name = "分屏".into();
        let root = &mut m.tab_mut("a").unwrap().root;
        root.find_mut("p1").unwrap().title = Some("甲".into());
        root.find_mut("p2").unwrap().title = None;
        // A different kind of pending edit must not overwrite the shared layout.
        m.spaces[0].name = "unsaved".into();
        let edits = edits(&base, &m);
        assert_eq!(edits.len(), 3);
        let bytes = serde_json::to_vec(&Pending {
            core: "owner".into(),
            version: 7,
            edits,
        })
        .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn unacknowledged_renames_include_clear_and_do_not_clone_the_local_layout() {
        let doc = pending().merge("owner", 7, initial()).unwrap();
        let mut m = Model::default();
        doc.replace(&mut m, None);
        assert_eq!(m.space("s").unwrap().name, "local");
        assert_eq!(m.tab("b").unwrap().name, "same");
        let tab = m.tab("a").unwrap();
        assert_eq!(tab.name, "分屏");
        assert_eq!(tab.root.find("p1").unwrap().title.as_deref(), Some("甲"));
        assert!(tab.root.find("p2").unwrap().title.is_none());
        assert_eq!(m.all_addresses(), ["t1", "t2", "t3"]);
    }

    #[test]
    fn another_core_newer_layout_or_repurposed_pane_wins() {
        assert!(pending().merge("other", 7, initial()).is_none());
        assert!(pending().merge("owner", 8, initial()).is_none());
        let mut m = initial();
        m.tab_mut("a").unwrap().root.find_mut("p1").unwrap().id = "another".into();
        assert!(pending().merge("owner", 7, m).is_none());
        let mut edits = pending();
        edits.edits[0].address = "t9".into();
        assert!(edits.merge("owner", 7, initial()).is_none());
    }
}
