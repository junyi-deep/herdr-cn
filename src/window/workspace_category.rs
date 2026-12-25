//! Removing the category alone is a sidebar preference. Closing its workspaces
//! needs a window-owned review, the runtime's role checks and the real model.
use super::{AppWindow, Content, OverlayKind, home, model, mods};
use crate::cn::team_control;
use gpui::{Context, Window};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

const KEY: &str = "cn.workspace.categories";
const SELECTED: &str = "cn.workspace.selectedCategory";

// space.new is asynchronous and run() returns no ID to the sidebar. Capture
// the destination before launch, never from whichever row is active later.
pub(super) fn capture(mut launch: super::TerminalLaunch, person: bool) -> super::TerminalLaunch {
    if person && let super::LaunchTarget::Space { category, .. } = &mut launch.target {
        *category = selected(launch.machine.as_deref());
    }
    launch
}

pub(super) fn selected(machine: Option<&str>) -> Option<String> {
    if mods::shared("cn.workspace.showCategories") != Some(Value::Bool(false))
        && let Some(selected) = mods::shared(SELECTED)
        && selected.get("machine") == Some(&json!(machine))
        && let Some(id) = selected["id"].as_str()
        && let Some(groups) = mods::shared(KEY)
        && let Some(items) = groups.as_array()
        && !items.is_empty()
        && (id.is_empty() || items.iter().filter(|item| item["id"] == id).count() == 1)
    {
        return Some(id.to_owned());
    }
    None
}

pub(super) fn assign_new(space: &model::Space, category: Option<String>) {
    let Some(id) = category else { return };
    let Some(mut groups) = mods::shared(KEY) else {
        return;
    };
    let Some(items) = groups.as_array_mut() else {
        return;
    };
    let key = Value::String(json!([space.machine, space.id]).to_string());
    // Re-read membership so a concurrent rename/reorder survives, a deleted
    // category is not recreated, and no existing membership can be stolen.
    if (!id.is_empty() && items.iter().filter(|item| item["id"] == id).count() != 1)
        || items
            .iter()
            .any(|item| item["members"].as_array().is_none_or(|m| m.contains(&key)))
    {
        return;
    }
    if !id.is_empty()
        && let Some(item) = items.iter_mut().find(|item| item["id"] == id)
        && let Some(members) = item["members"].as_array_mut()
    {
        members.push(key);
        mods::set_shared(KEY.into(), groups);
    }
    if let Some(mut selected) = mods::shared(SELECTED)
        && selected["machine"] == json!(space.machine)
        && selected["id"] == id
    {
        selected["created"] = json!(space.id);
        mods::set_shared(SELECTED.into(), selected);
    }
}

const CHANGED: &str =
    "分类、工作区或会话已变化，请重新核对 / Category or workspace changed. Review again.";
const UNAVAILABLE: &str =
    "工作区不可用或有会话正在启动，请稍后重试 / Workspace unavailable or a launch is pending.";
const PARTIAL: &str = "未确认全部关闭，已保留分类。请检查工作区和终端 / Closure not confirmed. Check workspaces and terminals.";

#[derive(Default)]
pub(super) struct CategoryState {
    review: Option<(String, Plan)>,
    saving: Option<Removal>,
}

#[derive(PartialEq)]
struct Removal {
    category: Value,
    spaces: Vec<String>,
    terminals: HashSet<String>,
    machines: BTreeSet<Option<String>>,
    generation: u64,
}

#[derive(PartialEq)]
struct Plan {
    removal: Removal,
    local: Vec<String>,
    teams: Vec<Value>,
    shells: Vec<Value>,
    // Never pass routing labels or terminal addresses to the dialog.
    identities: Vec<Value>,
    display: Value,
}

fn other_categories(category: &Value) -> Result<Value, String> {
    let groups = mods::shared(KEY).ok_or(CHANGED)?;
    let all = groups.as_array().ok_or(CHANGED)?;
    let members = category["members"].as_array().ok_or(CHANGED)?;
    if category["id"].as_str().is_none_or(str::is_empty)
        || !category["name"].is_string()
        || all.iter().filter(|c| c["id"] == category["id"]).count() != 1
        || !all.contains(category)
        || all.iter().filter(|c| c["id"] != category["id"]).any(|c| {
            c["members"]
                .as_array()
                .is_some_and(|other| other.iter().any(|key| members.contains(key)))
        })
    {
        return Err(CHANGED.into());
    }
    Ok(Value::Array(
        all.iter()
            .filter(|c| c["id"] != category["id"])
            .cloned()
            .collect(),
    ))
}

fn roster(space: &str) -> Result<Vec<Value>, String> {
    if crate::cn::suspended_workspace(space) {
        return Err(super::teams::SUSPENDED.into());
    }
    let result = crate::cn::call(json!({"op":"teams","space":space,"roles":true}), false)?;
    let mut roster = Vec::new();
    for team in result["teams"].as_array().ok_or(CHANGED)? {
        if team["space"] != space {
            return Err(CHANGED.into());
        }
        let roles: Vec<_> = team["roles"]
            .as_array()
            .ok_or(CHANGED)?
            .iter()
            .map(|r| {
                json!({"member":r["member"],"owner":r["owner"],
                "status":r["status"],"terminal":r["terminal"]})
            })
            .collect();
        roster.push(json!({"id":team["id"],"space":space,"name":team["name"],
            "project":team["project"],"roles":roles}));
    }
    Ok(roster)
}

fn team_preview(team: &Value, shells: &[Value]) -> Value {
    let roles: Vec<_> = team["roles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|role| json!({"member":role["member"],"status":role["status"]}))
        .collect();
    let extra = shells.iter().filter(|s| s["id"] == team["id"]).count();
    json!({"id":team["id"],"name":team["name"],"project":team["project"],
        "roles":roles,"shells":extra})
}

impl AppWindow {
    fn category_plan(&self, category: &Value) -> Result<Plan, String> {
        other_categories(category)?;
        if self.draining
            || self.teams.categories.saving.is_some()
            || !self.pending_launches.is_empty()
        {
            return Err(UNAVAILABLE.into());
        }
        let mut removal = Removal {
            category: category.clone(),
            spaces: Vec::new(),
            terminals: HashSet::new(),
            machines: BTreeSet::new(),
            generation: self.core_generation,
        };
        let mut local = Vec::new();
        let mut teams = Vec::new();
        let mut identities = Vec::new();
        for key in category["members"].as_array().ok_or(CHANGED)? {
            let (machine, id): (Option<String>, String) =
                serde_json::from_str(key.as_str().ok_or(CHANGED)?).map_err(|_| CHANGED)?;
            if machine.as_deref() == Some("") || id.is_empty() || removal.spaces.contains(&id) {
                return Err(CHANGED.into());
            }
            self.require_document(machine.as_deref())?;
            // A formerly closed workspace can still have a preference entry.
            // Never use a name, path or position to substitute a new workspace.
            let Some(space) = self.model.space(&id) else {
                continue;
            };
            if space.machine != machine {
                return Err(CHANGED.into());
            }
            if machine.is_none() {
                teams.extend(roster(&id)?);
                local.push(id.clone());
            }
            for tab in &space.tabs {
                for pane in tab.root.panes() {
                    let terminal = pane.terminal();
                    if let Some(addr) = terminal
                        && (!removal.terminals.insert(addr.to_owned())
                            || self.closing_terminals.contains_key(addr))
                    {
                        return Err(CHANGED.into());
                    }
                    let team = match pane.content() {
                        Some(Content::Mod { name, props }) if name == crate::cn::team_mod::NAME => {
                            json!([props["page"], props["team"], props["project"]])
                        }
                        _ => Value::Null,
                    };
                    identities.push(json!([id, tab.id, pane.id, terminal, team]));
                }
            }
            removal.spaces.push(id);
            removal.machines.insert(machine);
        }
        if removal.spaces.is_empty() {
            return Err(CHANGED.into());
        }
        if self
            .model
            .spaces
            .iter()
            .filter(|s| !removal.spaces.contains(&s.id))
            .flat_map(|s| s.tabs.iter())
            .flat_map(|t| model::addresses(&t.root))
            .any(|a| removal.terminals.contains(&a))
        {
            return Err(CHANGED.into());
        }
        let shells = team_control::workspace_shells(&self.core, &self.live, &teams)?;
        let bound = teams
            .iter()
            .flat_map(|t| t["roles"].as_array().into_iter().flatten())
            .chain(&shells);
        if bound
            .filter_map(|r| r["terminal"].as_str())
            .any(|addr| !addr.is_empty() && self.model.pane_of(addr).is_some())
        {
            return Err(CHANGED.into());
        }
        let mut rows = Vec::new();
        for id in &removal.spaces {
            let space = self.model.space(id).ok_or(CHANGED)?;
            let count: usize = space
                .tabs
                .iter()
                .map(|t| model::addresses(&t.root).len())
                .sum();
            let nested: Vec<_> = teams
                .iter()
                .filter(|t| t["space"] == *id)
                .map(|t| team_preview(t, &shells))
                .collect();
            rows.push(
                json!({"id":id,"machine":space.machine,"folder":space.folder,
                "name":self.model.space_name(space,&home()),"tabs":space.tabs.len(),
                "terminals":count,"teams":nested}),
            );
        }
        Ok(Plan {
            removal,
            local,
            teams,
            shells,
            identities,
            display: json!({"name":category["name"],"spaces":rows}),
        })
    }

    pub(super) fn review_category(
        &mut self,
        category: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.category_plan(&category) {
            Err(e) => self.error_notice(&crate::cn::tr("Delete category"), &e, window, cx),
            Ok(plan) => {
                let overlay = mods::new_overlay_id();
                let spec = json!({"kind":"dialog","mod":"sheet-side","frame":"none","modal":true,
                    "width":520,"props":{"categoryDelete":plan.display}});
                self.teams.categories.review = Some((overlay.clone(), plan));
                self.open_overlay(overlay, spec, window, cx);
            }
        }
    }

    pub(super) fn commit_category(
        &mut self,
        overlay: &str,
        confirm_idle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .teams
            .categories
            .review
            .as_ref()
            .is_none_or(|(id, _)| id != overlay)
            || !self
                .overlays
                .iter()
                .rev()
                .find(|o| o.kind.modal_keys())
                .is_some_and(|o| o.id == overlay && o.kind == OverlayKind::Dialog && o.modal)
        {
            return;
        }
        let (_, plan) = self.teams.categories.review.take().unwrap();
        self.close_overlay(overlay, window, cx);
        if let Err(error) = self.close_category(plan, confirm_idle, window, cx) {
            self.error_notice(&crate::cn::tr("Delete category"), &error, window, cx);
        }
    }

    fn close_category(
        &mut self,
        plan: Plan,
        confirm_idle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.category_plan(&plan.removal.category)? != plan {
            return Err(CHANGED.into());
        }
        if !plan.local.is_empty() {
            team_control::delete_workspace_teams(
                &self.core,
                &plan.local,
                &plan.teams,
                &plan.shells,
                confirm_idle,
            )?;
        }
        // Use exactly the ordinary space.close model and terminal lifecycle.
        // No file operation is involved and every target was reviewed above.
        let mut addresses = Vec::new();
        for id in &plan.removal.spaces {
            addresses.extend(self.model.remove_space(id));
        }
        self.teams.categories.saving = Some(plan.removal);
        if !addresses.is_empty() {
            self.close_terminals(addresses, cx);
        }
        self.sync(window, cx);
        self.flush_documents(false, window, cx);
        Ok(())
    }

    // Keep the category until all affected machine documents reflect the
    // removal. A conflict or loss of connectivity never replays a close.
    pub(super) fn finish_category_removal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.teams.categories.saving.as_ref() else {
            return;
        };
        let unavailable = pending.generation != self.core_generation
            || pending
                .spaces
                .iter()
                .any(|id| self.model.space(id).is_some())
            || pending
                .machines
                .iter()
                .any(|on| self.require_document(on.as_deref()).is_err());
        // A successful document write may arrive before terminal.kill or
        // before the next live snapshot. Wait for both, without retrying.
        if !unavailable
            && pending
                .terminals
                .iter()
                .any(|addr| self.closing_terminals.contains_key(addr))
        {
            return;
        }
        let unavailable = unavailable
            || pending
                .terminals
                .iter()
                .any(|addr| self.live.contains_key(addr));
        if !unavailable
            && pending.machines.iter().any(|on| {
                let slot = &self.documents[on.as_deref().unwrap_or("")];
                slot.document.as_ref()
                    != Some(&crate::mirror::Document::capture(
                        &self.model,
                        on.as_deref(),
                    ))
            })
        {
            return;
        }
        let done = self.teams.categories.saving.take().unwrap();
        if !unavailable && let Ok(next) = other_categories(&done.category) {
            mods::set_shared(KEY.into(), next);
        } else if !self.draining {
            self.error_notice(&crate::cn::tr("Delete category"), PARTIAL, window, cx);
        }
    }
}
