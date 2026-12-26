//! CN-specific host bindings. JS controls presentation. Only this boundary
//! grants access to settings, workspace dialogs and the active team project.
use super::{
    Instance, LiveReads, SNAPSHOT, bump_revision, checking, from_host, publish_changed, reader,
    record, shipped, team_attention, to_host,
};
use herdr_shell::{HostArguments, HostError, HostResult, HostValue};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

mod composer;
mod workspace_move;

use crate::cn::team_mod::NAME as TEAM_MOD;
const RUNTIME_REVISION: &str = "cn.runtime";
const VIEWS: &str = "team_views";
const PANES: &str = "team_panes";
const FOLDERS: &str = "workspace_folders";
const PICK_FOLDER: &str = "workspace_folder_pick";
const DRAFT: &str = "layout_draft";

/// The legacy name is now a command alias. Keep user edits in an ordinary,
/// unprivileged clone, following the host's default mod upgrade convention.
pub(super) fn keep_team_edit(mods: &std::path::Path, name: &str) -> std::io::Result<()> {
    let dir = mods.join(name);
    if name == crate::cn::team_mod::LEGACY && dir.is_dir() {
        let clone = super::available_name(mods, &format!("{name}-edited"), "", |_| false);
        std::fs::rename(dir, mods.join(&clone))?;
        super::edited_note(&clone);
    }
    Ok(())
}

/// Only typed, authorized requests leave this bridge for the window.
/// Keep CN-specific command variants out of the upstream mod protocol.
pub enum WindowAction {
    TeamLayoutApplied {
        space: String,
        project: String,
        team: String,
    },
    TeamMode(Value),
    WorkspaceFolderPick {
        space: String,
        project: String,
    },
    WorkspaceMove {
        overlay: String,
        action: String,
        destination: Value,
    },
    ReviewCategory {
        category: Value,
    },
    CommitCategory {
        overlay: String,
        confirm_idle: bool,
    },
}

fn request(action: WindowAction) {
    super::request(super::Request::Cn(action));
}

// An overlay has its own props (and localStorage). Keep one private, single-use
// reply per originating VM. shared.json would expose tab names to every mod.
thread_local! {
    static DRAFTS: RefCell<HashMap<String, Option<Value>>> = RefCell::default();
}

struct Draft(String);

impl Drop for Draft {
    fn drop(&mut self) {
        let _ = DRAFTS.try_with(|slots| slots.borrow_mut().remove(&self.0));
    }
}

pub(super) struct Projection {
    folders: Value,
    views: Value,
    panes: Value,
    pub(super) attention: team_attention::Roles,
}

impl Default for Projection {
    fn default() -> Self {
        Self {
            folders: json!({}),
            views: json!([]),
            panes: json!([]),
            attention: Default::default(),
        }
    }
}

pub fn cn_changed() {
    bump_revision(RUNTIME_REVISION);
}

/// Move a changed projection into the live snapshot. Keep the original
/// allocation on equal publications instead of cloning a whole JSON tree.
fn update_projection(
    key: &'static str,
    value: Value,
    field: fn(&mut Projection) -> &mut Value,
) -> bool {
    publish_changed(key, |s| {
        let old = field(&mut s.cn);
        if *old == value {
            return false;
        }
        *old = value;
        true
    })
}

pub fn publish_team_views(v: Value) -> bool {
    update_projection(VIEWS, v, |s| &mut s.views)
}

pub fn publish_team_panes(v: Value) -> bool {
    update_projection(PANES, v, |s| &mut s.panes)
}

pub fn publish_workspace_folders(v: Value) -> bool {
    update_projection(FOLDERS, v, |s| &mut s.folders)
}

// Readers that reuse a search index must keep subscribing even on cache
// hits. An opaque tuple avoids precision loss in JavaScript and does not
// disclose any pane contents or historic directory names.
fn navigation_revision(reads: &RefCell<LiveReads>) -> String {
    super::REVISIONS.with_borrow(|versions| {
        let mut reads = reads.borrow_mut();
        let tuple = ["spaces", "panes", "terminals", VIEWS, FOLDERS].map(|key| {
            reads.record(key, versions);
            versions.get(key).copied().unwrap_or(0)
        });
        format!("{tuple:?}")
    })
}

pub(super) fn translator(inst: &Instance) -> Option<fn(&str) -> String> {
    (inst.name != TEAM_MOD && (inst.name.starts_with("frame-") || shipped(&inst.name)))
        .then_some(crate::cn::tr)
}

// Only the per-seat header reads projected leaves. Keep the normal scroll
// metrics and invalidation path completely untouched for all other readers.
pub(super) fn panes(
    inst: &Instance,
    reads: Rc<RefCell<LiveReads>>,
) -> impl Fn(&HostArguments) -> HostResult + use<> {
    let header = inst.props["teamSeat"] == true
        && inst.props["pane"]
            .as_str()
            .is_some_and(|p| p.contains("#cn-target-"));
    let standard = reader(reads.clone(), "panes", |s| &s.panes);
    move |args| {
        if !header {
            return standard(args);
        }
        record(&reads, PANES);
        record(&reads, "panes"); // Program background changes.
        SNAPSHOT.with_borrow(|s| Ok(header_panes(&s.cn.panes, &s.program_backgrounds)))
    }
}

// Preserve the full panes() contract for custom headers. Redact the private
// slot in the outgoing value instead of cloning the JSON tree for every seat.
fn header_panes(panes: &Value, colors: &HashMap<String, crate::vt::Rgb>) -> HostValue {
    let mut result = to_host(panes);
    if let HostValue::Array(rows) = &mut result {
        for row in rows {
            let HostValue::Object(fields) = row else {
                continue;
            };
            let mut color = HostValue::Null;
            if let Some((_, slot)) = fields.iter_mut().find(|(key, _)| key == "slot") {
                if let Some(crate::vt::Rgb(r, g, b)) = slot.as_str().and_then(|id| colors.get(id)) {
                    color = HostValue::Str(format!("#{r:02x}{g:02x}{b:02x}"));
                }
                *slot = HostValue::Null;
            }
            fields.push(("program_background".into(), color));
        }
    }
    result
}

// Scope comes from the loaded instance, never from the JS request body.
struct Scope {
    movement: Option<workspace_move::Scope>,
    composer: composer::Draft,
    settings: bool,
    reads_workspace_folders: bool,
    category_menu: Option<Value>,
    category_dialog: Option<String>,
    folder_menu: Option<(String, String)>,
    team: bool,
    launch_dialog: Option<Value>,
    layout_editor: bool,
    reply_to: Option<String>,
    pending: RefCell<Option<Draft>>,
    create_origin: Option<(String, String)>,
    rename: Option<Value>,
    delete: Option<Value>,
}

impl Scope {
    fn new(inst: &Instance) -> Self {
        let dialog = |key: &str| {
            (inst.name == "sheet-side" && inst.props["overlay"].is_string())
                .then(|| inst.props[key].clone())
                .filter(Value::is_object)
        };
        let layout_editor = inst.name == TEAM_MOD && inst.props["page"] == "layout-edit";
        Self {
            movement: workspace_move::Scope::for_instance(inst),
            composer: composer::Draft::new(inst),
            settings: inst.name == "frame-settings",
            reads_workspace_folders: inst.name == "sheet-side"
                || (inst.name == "cn-search" && inst.props["overlay"].is_string()),
            category_menu: (inst.name == "sheet-side"
                && inst.props["overlay"].is_string()
                && inst.props["menu"] == "category"
                && inst.props["category"]["id"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty()))
            .then(|| inst.props["category"].clone()),
            category_dialog: inst.props["overlay"]
                .as_str()
                .filter(|_| inst.name == "sheet-side" && inst.props["categoryDelete"].is_object())
                .map(str::to_owned),
            folder_menu: (inst.name == "sheet-side"
                && inst.props["overlay"].is_string()
                && inst.props["menu"] == "space"
                && inst.props["machine"].is_null())
            .then(|| {
                Some((
                    inst.props["space"].as_str()?.to_owned(),
                    inst.props["project"].as_str()?.to_owned(),
                ))
            })
            .flatten(),
            team: inst.name == TEAM_MOD,
            launch_dialog: (inst.name == TEAM_MOD
                && matches!(
                    inst.props["page"].as_str(),
                    Some("launch-args" | "team-batch")
                )
                && inst.props["overlay"].is_string())
            .then(|| inst.props.clone()),
            layout_editor,
            reply_to: inst.props["draft"]["token"]
                .as_str()
                .filter(|_| layout_editor && inst.props["overlay"].is_string())
                .map(str::to_owned),
            pending: RefCell::default(),
            create_origin: inst.props["space"]
                .as_str()
                .filter(|_| {
                    inst.name == TEAM_MOD
                        && inst.props["page"] == "create"
                        && inst.props["overlay"].is_null()
                })
                .map(|space| {
                    (
                        space.to_owned(),
                        inst.props["project"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                    )
                }),
            rename: dialog("renameTeam"),
            delete: dialog("deleteTeam"),
        }
    }

    fn authorize(&self, req: &Value) -> Result<(), &'static str> {
        let op = req["op"].as_str().unwrap_or_default();
        if op.starts_with("team_mode")
            && (!self.settings || checking() || !matches!(op, "team_mode" | "team_mode_apply"))
        {
            return Err("team configuration requires the settings window");
        }
        if (matches!(op, "team_paste_image" | "team_discard_image")
            || req.get("attachments").is_some()
            || req.get("native_command").is_some())
            && (checking() || !self.composer.active(req))
        {
            return Err("请返回当前小队动态 / Return to the active team feed");
        }
        if (op == "category_review" && (checking() || self.category_menu.is_none()))
            || (op == "category_commit"
                && (checking()
                    || self.category_dialog.is_none()
                    || !req["confirm_idle"].is_boolean()))
        {
            return Err("category removal requires its menu and confirmation dialog");
        }
        if op == FOLDERS && !self.reads_workspace_folders {
            return Err("workspace history requires the workspace sidebar or search popup");
        }
        // Only the menu bound to the original local workspace can ask the
        // window to show a picker. JS cannot supply the new directory.
        if op == PICK_FOLDER
            && (checking()
                || req.get("folder").is_some()
                || !self.folder_menu.as_ref().is_some_and(|(space, project)| {
                    !space.is_empty()
                        && req["space"] == *space
                        && req["project"] == *project
                        && SNAPSHOT.with_borrow(|s| {
                            s.spaces.as_array().is_some_and(|list| {
                                list.iter().any(|w| {
                                    w["id"] == *space
                                        && w["machine"].is_null()
                                        && w["folder"] == *project
                                })
                            })
                        })
                }))
        {
            return Err("工作区已变更，请重新选择 / Workspace changed. Select it again.");
        }
        if op.starts_with("layout_draft.") && !self.team {
            return Err("layout drafts require the team panel");
        }
        if (req.get("launch_args").is_some() || req.get("agent_overrides").is_some())
            && (op != "team_create" || self.create_origin.is_none())
        {
            return Err("launch overrides require the team creation form");
        }
        if matches!(op, "team_launch_args" | "team_batch_review" | "team_batch")
            && !self.launch_dialog.as_ref().is_some_and(|dialog| {
                (if op == "team_launch_args" {
                    dialog["page"] == "launch-args"
                } else {
                    dialog["page"] == "team-batch"
                        && dialog["action"] == req["action"]
                        && matches!(req["action"].as_str(), Some("offline" | "online"))
                }) && req["id"].is_string()
                    && req["id"] == dialog["team"]
                    && req["space"] == dialog["space"]
                    && req["project"] == dialog["project"]
                    && dialog["pane"].is_string()
                    && SNAPSHOT.with_borrow(|s| {
                        s.cn.views.as_array().is_some_and(|views| {
                            views.iter().any(|v| {
                                v["active"] == true
                                    && v["page"] == "team"
                                    && v["pane"] == dialog["pane"]
                                    && v["id"] == req["id"]
                                    && v["space"] == req["space"]
                                    && v["project"] == req["project"]
                            })
                        })
                    })
            })
        {
            return Err("请重新打开当前小队的操作窗口 / Reopen the dialog for the active team");
        }
        if !self.settings && op.starts_with("proxy.") {
            return Err("network settings are settings-frame only");
        }
        let sources = req.get("sources").is_some();
        let workspace_default =
            req.get("workspace_choice").is_some() || op == "workspace_permission_reset";
        if workspace_default {
            let creating = self.create_origin.is_some()
                && matches!(op, "team_create" | "workspace_permission_reset");
            let adding = matches!(op, "team_add" | "workspace_permission_reset")
                && self.create_origin.is_none()
                && req["id"].is_string()
                && SNAPSHOT.with_borrow(|s| {
                    s.cn.views.as_array().is_some_and(|views| {
                        views.iter().any(|v| {
                            v["page"] == "team"
                                && v["active"] == true
                                && v["id"] == req["id"]
                                && v["space"] == req["space"]
                                && v["project"] == req["project"]
                        })
                    })
                });
            if !self.team || !(creating || adding) {
                return Err("workspace permissions require the active team or creation form");
            }
        }
        if !self.team
            && (sources
                || matches!(
                    op,
                    "save_crew"
                        | "delete_crew"
                        | "copy_crew"
                        | "team_chat"
                        | "team_ack"
                        | "team_add"
                        | "team_create"
                        | "team_respond"
                        | "team_answer"
                        | "team_edit"
                        | "team_permission"
                        | "team_layout"
                        | "team_sources"
                        | "team_offline"
                        | "team_close"
                        | "team_online"
                        | "team_remove"
                        | "team_shell"
                        | "team_retry"
                ))
        {
            return Err("role updates and decisions require the team panel");
        }
        // A create form stays in its original pane while its destination
        // can change. Recheck both sides on each lookup, poll and submit.
        if matches!(
            op,
            "team_create" | "team_sources" | "workspace_permission_reset"
        ) && (self.create_origin.is_some() || req.get("origin").is_some())
        {
            let valid = self.create_origin.as_ref().is_some_and(|(space, project)| {
                SNAPSHOT.with_borrow(|s| create_target(&s.cn.views, &s.spaces, space, project, req))
            });
            if !valid {
                return Err("工作区已变更，请重新选择 / Workspace changed. Select it again.");
            }
        } else if (op == "team_sources" || sources)
            && !SNAPSHOT.with_borrow(|s| active_project(&s.cn.views, req))
        {
            return Err("session sources require the active local project");
        }
        if !self.team && (req["permission"] == "full" || req["confirm_full"] == true) {
            return Err("full access requires the team confirmation");
        }
        let matches_team = |team: &Value| {
            ["id", "space", "project"]
                .iter()
                .all(|&k| team[k].is_string() && team[k] == req[k])
        };
        if op == "team_rename"
            && !self
                .rename
                .as_ref()
                .is_some_and(|team| matches_team(team) && team["name"] == req["expected_name"])
        {
            return Err("team rename requires its workspace dialog");
        }
        if op == "team_delete"
            && !self.delete.as_ref().is_some_and(|team| {
                matches_team(team) && req.get("release").is_none_or(|r| r["name"] == team["name"])
            })
        {
            return Err("team deletion requires its workspace confirmation");
        }
        Ok(())
    }

    fn layout_draft(&self, req: &Value, reads: &RefCell<LiveReads>) -> HostResult {
        match req["op"].as_str() {
            Some("layout_draft.begin") if !self.layout_editor => {
                let token = uuid::Uuid::new_v4().to_string();
                DRAFTS.with_borrow_mut(|slots| slots.insert(token.clone(), None));
                self.pending.replace(Some(Draft(token.clone())));
                record(reads, DRAFT);
                Ok(token.into())
            }
            Some("layout_draft.apply") => {
                // Only the editor's host-supplied props select the destination.
                let applied = DRAFTS.with_borrow_mut(|slots| {
                    let slot = slots.get_mut(self.reply_to.as_ref()?)?;
                    if slot.is_some() || !req["tree"].is_array() || !req["names"].is_array() {
                        return None;
                    }
                    *slot = Some(json!({"tree":req["tree"],"names":req["names"]}));
                    Some(())
                });
                if applied.is_none() {
                    return Err(HostError::new(
                        "请重新打开布局编辑器 / Reopen the layout editor",
                    ));
                }
                bump_revision(DRAFT);
                super::request(super::Request::Changed);
                Ok(to_host(&Value::Null))
            }
            Some("layout_draft.take") if !self.layout_editor => {
                record(reads, DRAFT);
                let mut pending = self.pending.borrow_mut();
                let result = pending
                    .as_ref()
                    .filter(|d| req["token"] == d.0)
                    .and_then(|d| DRAFTS.with_borrow_mut(|slots| slots.get_mut(&d.0)?.take()));
                if result.is_some() {
                    *pending = None;
                }
                Ok(to_host(result.as_ref().unwrap_or(&Value::Null)))
            }
            _ => Err(HostError::new("invalid layout draft request")),
        }
    }

    fn invoke(&self, req: Value, reads: &RefCell<LiveReads>) -> HostResult {
        self.authorize(&req).map_err(HostError::new)?;
        if matches!(
            req["op"].as_str(),
            Some("workspace_move_open" | "workspace_move")
        ) {
            return workspace_move::dispatch(self.movement.as_ref(), &req);
        }
        match req["op"].as_str() {
            Some("team_paste_image") => return self.composer.paste(),
            Some("team_discard_image") => {
                self.composer
                    .discard(req["path"].as_str().unwrap_or_default());
                return Ok(to_host(&Value::Null));
            }
            Some("team_mode_apply") => {
                if !req["expected"].is_object()
                    || req["confirmed"] != true
                    || !matches!(
                        req["action"].as_str(),
                        Some("exit" | "keep" | "restore" | "enable")
                    )
                {
                    return Err(HostError::new("请确认操作 / Review this change"));
                }
                request(WindowAction::TeamMode(
                    json!({"op":"team_mode_apply","action":req["action"],
                    "expected":req["expected"],"confirmed":true}),
                ));
                return Ok(to_host(&Value::Null));
            }
            _ => (),
        }
        if req["op"] == "category_review" {
            let category = self
                .category_menu
                .clone()
                .ok_or_else(|| HostError::new("invalid category"))?;
            request(WindowAction::ReviewCategory { category });
            return Ok(to_host(&Value::Null));
        }
        if req["op"] == "category_commit" {
            let overlay = self
                .category_dialog
                .clone()
                .ok_or_else(|| HostError::new("invalid category dialog"))?;
            request(WindowAction::CommitCategory {
                overlay,
                confirm_idle: req["confirm_idle"] == true,
            });
            return Ok(to_host(&Value::Null));
        }
        if req["op"] == FOLDERS {
            record(reads, FOLDERS);
            return Ok(SNAPSHOT.with_borrow(|s| to_host(&s.cn.folders)));
        }
        if req["op"] == PICK_FOLDER {
            let (space, project) = self
                .folder_menu
                .clone()
                .ok_or_else(|| HostError::new("invalid workspace menu"))?;
            request(WindowAction::WorkspaceFolderPick { space, project });
            return Ok(to_host(&Value::Null));
        }
        if req["op"]
            .as_str()
            .is_some_and(|op| op.starts_with("layout_draft."))
        {
            return self.layout_draft(&req, reads);
        }
        if req["op"] == VIEWS {
            record(reads, VIEWS);
            return Ok(SNAPSHOT.with_borrow(|s| to_host(&s.cn.views)));
        }
        record(reads, RUNTIME_REVISION);
        if req["op"] == "revision" && req["roles"] == true {
            let roles = team_attention::revision(reads);
            if self.reads_workspace_folders && req["navigation"] == true {
                return Ok(to_host(
                    &json!({"roles":roles,"navigation":navigation_revision(reads)}),
                ));
            }
            return Ok(to_host(&json!(roles)));
        }
        let snapshot = req["op"] == "team_snapshot";
        let roles = snapshot || (req["op"] == "teams" && req["roles"] == true);
        // Applying an unchanged layout still needs to reset native dividers.
        // A rejected edit must leave those window-local sizes alone.
        let applied = (req["op"] == "team_layout").then(|| WindowAction::TeamLayoutApplied {
            space: req["space"].as_str().unwrap_or_default().to_owned(),
            project: req["project"].as_str().unwrap_or_default().to_owned(),
            team: req["id"].as_str().unwrap_or_default().to_owned(),
        });
        let files = req.get("attachments").cloned();
        let mut value = crate::cn::call(req, checking()).map_err(HostError::new)?;
        if let Some(files) = files {
            self.composer.commit(&files);
        }
        if let Some(applied) = applied {
            request(applied);
        }
        if roles {
            team_attention::annotate(reads, &mut value);
        }
        if !self.team
            && let Some(fields) = value.as_object_mut()
        {
            if snapshot {
                fields.remove("interactions");
            }
            fields.remove("workspace_permission");
        }
        Ok(to_host(&value))
    }
}

fn create_target(views: &Value, spaces: &Value, space: &str, folder: &str, req: &Value) -> bool {
    let (Some(origin), Some(project), Some(spaces)) = (
        req["origin"].as_str(),
        req["project"].as_str(),
        spaces.as_array(),
    ) else {
        return false;
    };
    !origin.is_empty()
        && !project.trim().is_empty()
        && views.as_array().is_some_and(|views| {
            views.iter().any(|v| {
                v["active"] == true
                    && v["page"] == "create"
                    && v["pane"] == origin
                    && v["space"] == space
                    && v["project"].as_str().unwrap_or_default() == folder
            })
        })
        && spaces.iter().any(|s| {
            s["machine"].is_null()
                && s["id"] == space
                && s["active"] == true
                && s["folder"] == folder
        })
        && spaces.iter().any(|s| {
            s["machine"].is_null()
                && s["id"].is_string()
                && s["id"] == req["space"]
                && (s["folder"] == project || s["folder"] == "")
        })
}

fn active_project(views: &Value, req: &Value) -> bool {
    views.as_array().is_some_and(|views| {
        views.iter().any(|v| {
            v["active"] == true
                && v["space"] == req["space"]
                && matches!(v["page"].as_str(), Some("create" | "team"))
                && (v["project"] == req["project"] || (v["project"] == "" && v["page"] == "create"))
        })
    })
}

pub(super) fn handler(
    inst: &Instance,
    reads: Rc<RefCell<LiveReads>>,
) -> impl Fn(&HostArguments) -> HostResult + use<> {
    let scope = Scope::new(inst);
    move |args| scope.invoke(from_host(args.value(0)?), &reads)
}

#[cfg(test)]
mod tests;
