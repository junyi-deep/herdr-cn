//! Move the existing layout nodes, never park, launch or close a terminal.
//! The menu supplies identity, the host retains the reviewed snapshot, and
//! the dialog can only select a destination in that snapshot.
use super::{
    AppWindow, Content, Model, OverlayKind, Tab, mods, workspace_category, workspace_folder,
};
use crate::{
    cn::relocate::{self, Destination},
    hc::Core,
    mirror::{self, Document},
    mirror_sync::{self, Outcome, Work},
};
use gpui::{Context, Window};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

const CHANGED: &str =
    "来源或目标已变化，请重新选择。 / The source or destination changed. Select again.";
const BUSY: &str = "布局正在更新，请稍后重试。 / Layout is updating. Try again shortly.";
const LABELS: &str =
    "布局已保存，部分终端的归属未能确认。 / Layout saved. Some terminals could not be verified.";
const UNSAVED: &str = "未确认移动已保存，请在重新连接后核对布局。 / Move not confirmed. Check the layout after reconnecting.";

pub(super) struct Review {
    pub(super) overlay: String,
    kind: String,
    space: String,
    tab: String,
    pane: Option<String>,
    machine: Option<String>,
    before: Document,
    generation: u64,
    category: Option<String>,
    terminals: Vec<Terminal>,
}

struct Terminal {
    address: String,
    created: u64,
}

fn movable(tab: &Tab) -> bool {
    !tab.root
        .panes()
        .iter()
        .any(|node| matches!(node.content(), Some(Content::Mod { name, .. }) if name == crate::cn::team_mod::NAME))
}

fn first_folder(this: &AppWindow, tab: &Tab, fallback: &str) -> String {
    let Some(first) = tab.root.panes().first().copied() else {
        return fallback.into();
    };
    let addr = first.terminal().unwrap_or_default();
    let live = this.live.get(addr).unwrap_or(&Value::Null);
    [
        live["foreground"]["cwd"].as_str(),
        this.cwds.get(addr).map(String::as_str),
        this.model.pane_folders.get(&first.id).map(String::as_str),
        live["cwd"].as_str(),
    ]
    .into_iter()
    .flatten()
    .find(|dir| !dir.is_empty())
    .unwrap_or(fallback)
    .into()
}

impl AppWindow {
    // The Win98 header owns its own popup. Ignore a preview, dock or detached
    // window, even if it happens to be showing a terminal from this tab.
    pub(super) fn ordinary_menu_target(&self, slot: &str) -> Option<Value> {
        if self
            .copies
            .get(&format!("{slot}#frame"))
            .is_some_and(|c| c.inst.name == "win98")
            || self.swapped.contains_key(slot)
        {
            return None;
        }
        let node = self.model.tab_of(slot)?.root.find(slot)?;
        if let Some(Content::Mod { name, .. }) = node.content() {
            return (name != crate::cn::team_mod::NAME).then(|| json!({"pane":slot,"mod":name,"terminal":null}));
        }
        let term = self.terms.get(slot)?;
        (node.terminal() == Some(term.address.as_str()))
            .then(|| self.terminal_menu_target(slot, &term.address))
    }

    fn review_move(&self, menu: &mods::Instance, kind: &str) -> Result<Review, &'static str> {
        let p = &menu.props;
        let target = &p["target"];
        let (space, tab, pane) = match (menu.name.as_str(), kind) {
            ("sheet-side", "tab" | "new-space") if p["menu"] == "tab" => {
                (p["space"].as_str(), p["tab"].as_str(), None)
            }
            ("menu" | "win98", "tab" | "new-space") if p["tab"] == "tab" => {
                (target["space"].as_str(), target["id"].as_str(), None)
            }
            ("menu" | "win98", "pane" | "new-tab")
                if p["tab"] == "pane" && target["teamSeat"].is_null() =>
            {
                let pane = target["pane"].as_str().ok_or(CHANGED)?;
                let tab = self.model.tab_of(pane).ok_or(CHANGED)?;
                let node = tab.root.find(pane).ok_or(CHANGED)?;
                let same = match node.content() {
                    Some(Content::Mod { name, .. }) => {
                        target["mod"] == *name && target["terminal"].is_null()
                    }
                    _ => node
                        .terminal()
                        .is_some_and(|addr| target["terminal"] == addr),
                };
                if !same {
                    return Err(CHANGED);
                }
                (
                    self.model.space_of(pane).map(|s| s.id.as_str()),
                    Some(tab.id.as_str()),
                    Some(pane),
                )
            }
            _ => return Err(CHANGED),
        };
        let from = self.model.space(space.ok_or(CHANGED)?).ok_or(CHANGED)?;
        let tab = from.tab(tab.ok_or(CHANGED)?).ok_or(CHANGED)?;
        if !movable(tab)
            || (kind == "new-space" && from.machine.is_some())
            || (kind == "new-tab" && tab.root.panes().len() < 2)
        {
            return Err(CHANGED);
        }
        let mut terminals = Vec::new();
        for node in tab.root.terminals() {
            if pane.is_some_and(|id| node.id != id) {
                continue;
            }
            let address = node.terminal().ok_or(CHANGED)?;
            let created = self
                .live
                .get(address)
                .filter(|r| r["state"] == "live")
                .and_then(|r| r["created_ms"].as_u64())
                .ok_or(BUSY)?;
            terminals.push(Terminal {
                address: address.into(),
                created,
            });
        }
        Ok(Review {
            overlay: mods::new_overlay_id(),
            kind: kind.into(),
            space: from.id.clone(),
            tab: tab.id.clone(),
            pane: pane.map(str::to_owned),
            machine: from.machine.clone(),
            before: Document::capture(&self.model, from.machine.as_deref()),
            generation: self.core_generation,
            category: (kind == "new-space")
                .then(|| workspace_category::selected(None))
                .flatten(),
            terminals,
        })
    }

    pub(super) fn move_workspace_item(
        &mut self,
        overlay: &str,
        action: &str,
        dest: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(o) = self
            .overlays
            .iter()
            .rev()
            .find(|o| o.kind.modal_keys())
            .filter(|o| o.id == overlay)
        else {
            return;
        };
        let Some(menu) = self.copies.get(&o.slot).map(|c| &c.inst) else {
            return;
        };
        let review = if action == "commit" {
            if o.kind != OverlayKind::Dialog
                || !o.modal
                || menu.name != "cn-move"
                || !self
                    .workspace_move
                    .as_ref()
                    .is_some_and(|r| r.overlay == overlay)
            {
                return;
            }
            self.workspace_move.take().ok_or(CHANGED)
        } else {
            if o.kind != OverlayKind::Popup {
                return;
            }
            self.review_move(menu, action)
        };
        self.close_overlay(overlay, window, cx);
        let result = review.and_then(|r| {
            if action == "commit" || action == "new-tab" {
                return self.commit_move(r, &dest, window, cx);
            }
            let space = self.model.space(&r.space).ok_or(CHANGED)?;
            let tab = space.tab(&r.tab).ok_or(CHANGED)?;
            let mut targets = Vec::new();
            if r.kind != "new-space" {
                for s in self.model.spaces.iter().filter(|s| s.machine == r.machine) {
                    if r.pane.is_none() && s.id == r.space {
                        continue;
                    }
                    let tabs = s
                        .tabs
                        .iter()
                        .filter(|t| t.id != r.tab && movable(t))
                        .map(|t| &t.id)
                        .collect::<Vec<_>>();
                    targets.push(json!({"space":s.id, "tabs":tabs}));
                }
            }
            let spec = json!({
                "mod":"cn-move", "kind":"dialog", "frame":"none", "width":536, "modal":true,
                "props":{
                    "kind":r.kind,
                    "source":{"space":r.space, "tab":r.tab, "pane":r.pane,
                        "terminal":r.pane.as_ref().and_then(|id| self.model.address_of(id))},
                    "folder":first_folder(self,tab,&space.folder), "targets":targets
                }
            });
            let id = r.overlay.clone();
            self.workspace_move = Some(r);
            self.open_overlay(id, spec, window, cx);
            Ok(())
        });
        if let Err(msg) = result {
            self.error_notice(&crate::cn::tr("Move"), msg, window, cx);
        }
    }

    fn commit_move(
        &mut self,
        review: Review,
        dest: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let on = review.machine.as_deref();
        if self.core_generation != review.generation
            || Document::capture(&self.model, on) != review.before
        {
            return Err(CHANGED);
        }
        let key = on.unwrap_or_default();
        if self.draining
            || self.drag.is_some()
            || self.pane_drag.is_some()
            || !self
                .documents
                .get(key)
                .is_some_and(|s| s.available && s.ready())
        {
            return Err(BUSY);
        }
        if review.terminals.iter().any(|t| {
            self.changing_terminals.contains(&t.address)
                || self.closing_terminals.contains_key(&t.address)
                || !self
                    .live
                    .get(&t.address)
                    .is_some_and(|r| r["state"] == "live" && r["created_ms"] == t.created)
        }) {
            return Err(CHANGED);
        }
        let mut model = Model::default();
        model.spaces = self.model.spaces.clone();
        model.active = self.model.active.clone();
        model.recent = self.model.recent.clone();
        let id;
        let to = match review.kind.as_str() {
            "tab" => Destination::Space(dest["space"].as_str().ok_or(CHANGED)?),
            "new-tab" => {
                id = model.fresh_id_on("tb", on);
                Destination::NewTab { id: &id }
            }
            "new-space" => {
                let folder = dest["folder"].as_str().ok_or(CHANGED)?;
                if !Path::new(folder).is_absolute() || !Path::new(folder).is_dir() {
                    return Err(CHANGED);
                }
                id = model.fresh_id("sp");
                Destination::NewSpace {
                    id: &id,
                    name: dest["name"].as_str().ok_or(CHANGED)?.trim(),
                    folder,
                }
            }
            "pane" => {
                let tab = dest["tab"].as_str().ok_or(CHANGED)?;
                if !model.tab(tab).is_some_and(movable) {
                    return Err(CHANGED);
                }
                Destination::Tab {
                    space: dest["space"].as_str().ok_or(CHANGED)?,
                    tab,
                }
            }
            _ => return Err(CHANGED),
        };
        for tab in [Some(review.tab.as_str()), dest["tab"].as_str()]
            .into_iter()
            .flatten()
        {
            if model.tab(tab).is_some_and(|t| {
                t.root.panes().iter().any(|p| {
                    self.pending_launches.contains(&p.id) || self.swapped.contains_key(&p.id)
                })
            }) {
                return Err(BUSY);
            }
        }
        if !relocate::apply(
            &mut model,
            &review.space,
            &review.tab,
            review.pane.as_deref(),
            to,
        ) {
            return Err(CHANGED);
        }
        let space = model.active.clone().ok_or(CHANGED)?;
        let tab = model.active_tab().ok_or(CHANGED)?.id.clone();
        let created = matches!(to, Destination::NewSpace { .. });
        if created {
            workspace_folder::explicit_root(model.space_mut(&space).ok_or(CHANGED)?);
        }
        let slot = self.documents.get_mut(key).ok_or(BUSY)?;
        let work = Work {
            machine: key.into(),
            version: slot.version,
            write: Some(Document::capture(&model, on)),
        };
        // Use the same single in-flight slot as the upstream CAS writer so
        // refresh and quit cannot race this write or save a half-moved tree.
        let (tx, rx) = std::sync::mpsc::channel();
        slot.pending = Some(rx);
        slot.dirty = false;
        let previous = mirror::View::capture(&self.model);
        let selected = model.focused_pane();
        self.model.spaces = model.spaces;
        self.model.active = model.active;
        self.model.recent = model.recent;
        let core = self.core.clone();
        let generation = review.generation;
        let category = review.category.clone();
        let job = cx.background_executor().spawn(async move {
            let (key, outcome) = mirror_sync::round(&core, work);
            let saved = matches!(&outcome, Outcome::Written(..));
            let labels = saved && relabel(&core, &review, &space, &tab);
            let _ = tx.send(outcome);
            (key, space, saved, labels)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (key, space, saved, labels) = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if generation != this.core_generation || this.draining {
                    return;
                }
                let Some(result) = this
                    .documents
                    .get_mut(&key)
                    .and_then(|s| s.pending.take())
                    .and_then(|rx| rx.try_recv().ok())
                else {
                    return;
                };
                if created
                    && saved
                    && let Some(s) = this.model.space(&space)
                {
                    workspace_category::assign_new(s, category);
                }
                let conflict = matches!(&result, Outcome::Conflict(..));
                // Do not strand someone in an empty destination if another
                // client won the write. Respect any newer local navigation.
                let restore = conflict
                    && this.model.active.as_ref() == Some(&space)
                    && this.model.focused_pane() == selected;
                let machine = (!key.is_empty()).then(|| key.clone());
                if this.documents_updated(None, vec![(key, result)], window, cx) || created {
                    if restore {
                        previous.apply_machine(&mut this.model, machine.as_deref());
                    }
                    this.sync(window, cx);
                }
                if !conflict && !labels {
                    this.error_notice(
                        &crate::cn::tr("Move"),
                        if saved { LABELS } else { UNSAVED },
                        window,
                        cx,
                    );
                }
            });
        })
        .detach();
        self.sync(window, cx);
        Ok(())
    }
}

// Ordinary cold restore checks these labels. Never adopt a replacement
// terminal or change a retained team's routing metadata.
fn relabel(core: &Core, review: &Review, space: &str, tab: &str) -> bool {
    let machine = review.machine.as_deref();
    let local = |id: &str| mirror::local(id, machine).to_owned();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut ok = true;
    for t in &review.terminals {
        let remaining = || {
            deadline
                .saturating_duration_since(std::time::Instant::now())
                .min(Duration::from_secs(2))
        };
        let Ok(record) =
            core.call_timeout("terminal.get", json!({"terminal":t.address}), remaining())
        else {
            ok = false;
            continue;
        };
        let labels = &record["labels"];
        if record["created_ms"] != t.created
            || record["state"] != "live"
            || record["address"]
                .as_str()
                .is_some_and(|a| a != t.address && a != local(&t.address))
        {
            ok = false;
            continue;
        }
        if labels
            .as_object()
            .is_some_and(|m| m.iter().any(|(k, v)| k.starts_with("herdr-cn.") && v != ""))
        {
            continue;
        }
        if [("herdr.space", &review.space), ("herdr.tab", &review.tab)]
            .iter()
            .any(|(k, id)| {
                labels[*k]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s != local(id))
            })
        {
            ok = false;
            continue;
        }
        let params = json!({"terminal":t.address,"labels":{"herdr.space":local(space),"herdr.tab":local(tab)}});
        ok &= core
            .call_timeout("terminal.label", params, remaining())
            .is_ok();
    }
    ok
}
