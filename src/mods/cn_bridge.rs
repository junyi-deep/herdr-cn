//! CN-specific host bindings. JS controls presentation. Only this boundary
//! grants access to settings, workspace dialogs and the active team project.
use super::{
    Instance, LiveReads, Request, SNAPSHOT, bump_revision, checking, from_host, publish, reader,
    record, request, shipped, team_attention, to_host,
};
use herdr_shell::{HostArguments, HostError, HostResult};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

const RUNTIME: &str = "herdr-cn";
const VIEWS: &str = "team_views";
const PANES: &str = "team_panes";
const DRAFT: &str = "layout_draft";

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
    views: Value,
    panes: Value,
    pub(super) attention: team_attention::Roles,
}

impl Default for Projection {
    fn default() -> Self {
        Self {
            views: json!([]),
            panes: json!([]),
            attention: Default::default(),
        }
    }
}

pub fn cn_changed() {
    bump_revision(RUNTIME);
}

pub fn publish_team_views(v: Value) -> bool {
    publish(VIEWS, |s| {
        (std::mem::replace(&mut s.cn.views, v.clone()), v)
    })
}

pub fn publish_team_panes(v: Value) -> bool {
    publish(PANES, |s| {
        (std::mem::replace(&mut s.cn.panes, v.clone()), v)
    })
}

pub(super) fn translator(inst: &Instance) -> Option<fn(&str) -> String> {
    (inst.name != RUNTIME && (inst.name.starts_with("frame-") || shipped(&inst.name)))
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
        SNAPSHOT.with_borrow(|snapshot| {
            let mut panes = snapshot.cn.panes.clone();
            for pane in panes.as_array_mut().into_iter().flatten() {
                let id = pane["slot"].take();
                let background = id
                    .as_str()
                    .and_then(|id| snapshot.program_backgrounds.get(id))
                    .map(|&crate::vt::Rgb(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}"));
                pane["program_background"] = json!(background);
            }
            Ok(to_host(&panes))
        })
    }
}

// Scope comes from the loaded instance, never from the JS request body.
struct Scope {
    settings: bool,
    team: bool,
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
        let layout_editor = inst.name == RUNTIME && inst.props["page"] == "layout-edit";
        Self {
            settings: inst.name == "frame-settings",
            team: inst.name == RUNTIME,
            layout_editor,
            reply_to: inst.props["draft"]["token"]
                .as_str()
                .filter(|_| layout_editor && inst.props["overlay"].is_string())
                .map(str::to_owned),
            pending: RefCell::default(),
            create_origin: inst.props["space"]
                .as_str()
                .filter(|_| {
                    inst.name == RUNTIME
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
        if op.starts_with("layout_draft.") && !self.team {
            return Err("layout drafts require the team panel");
        }
        if !self.settings && op.starts_with("proxy.") {
            return Err("network settings are settings-frame only");
        }
        let rearranges = op == "team_add"
            && (req.get("layout").is_some() || req.get("expected_layout").is_some());
        let sources = req.get("sources").is_some();
        if !self.team
            && (rearranges
                || sources
                || matches!(
                    op,
                    "team_respond"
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
        if matches!(op, "team_create" | "team_sources")
            && (self.create_origin.is_some() || req.get("origin").is_some())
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
                request(Request::Changed);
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
        record(reads, RUNTIME);
        if req["op"] == "revision" && req["roles"] == true {
            return Ok(to_host(&json!(team_attention::revision(reads))));
        }
        let snapshot = req["op"] == "team_snapshot";
        let roles = snapshot || (req["op"] == "teams" && req["roles"] == true);
        // Applying an unchanged layout still needs to reset native dividers.
        // A rejected edit must leave those window-local sizes alone.
        let applied = (req["op"] == "team_layout").then(|| Request::TeamLayoutApplied {
            space: req["space"].as_str().unwrap_or_default().to_owned(),
            project: req["project"].as_str().unwrap_or_default().to_owned(),
            team: req["id"].as_str().unwrap_or_default().to_owned(),
        });
        let mut value = crate::cn::call(req, checking()).map_err(HostError::new)?;
        if let Some(applied) = applied {
            request(applied);
        }
        if roles {
            team_attention::annotate(reads, &mut value);
        }
        if !self.team
            && snapshot
            && let Some(fields) = value.as_object_mut()
        {
            fields.remove("interactions");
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
mod tests {
    use super::*;

    fn scope(name: &str, props: Value) -> Scope {
        Scope::new(&Instance {
            name: name.into(),
            props,
        })
    }

    #[test]
    fn drafts_return_once_to_the_opening_instance_and_expire_with_it() {
        let reads = RefCell::new(LiveReads::default());
        let call = |s: &Scope, req| s.invoke(req, &reads).map(|value| from_host(&value));
        let begin = |s: &Scope| call(s, json!({"op":"layout_draft.begin"})).unwrap();
        let take = |s: &Scope, token: &Value| {
            call(s, json!({"op":"layout_draft.take","token":token})).unwrap()
        };
        let editor = |token: &Value| {
            scope(
                RUNTIME,
                json!({"page":"layout-edit","draft":{"token":token},"overlay":"o1"}),
            )
        };
        let parent = scope(RUNTIME, json!({"page":"templates"}));
        let other = scope(RUNTIME, json!({"page":"templates"}));
        let old = begin(&parent);
        let token = begin(&parent);
        let second = begin(&other);
        let reply =
            json!({"op":"layout_draft.apply","tree":["a"],"names":["私有页名"],"token":second});
        let popup = editor(&token);
        let fake = scope(
            "other",
            json!({"page":"layout-edit","draft":{"token":token},"overlay":"o1"}),
        );
        assert!(call(&fake, reply.clone()).is_err());
        assert!(call(&parent, reply.clone()).is_err());
        assert!(call(&editor(&old), reply.clone()).is_err());
        assert!(take(&parent, &token).is_null());
        call(&popup, reply.clone()).unwrap();
        assert!(super::super::REVISIONS.with_borrow(|r| reads.borrow_mut().changed(r)));
        assert!(call(&popup, reply.clone()).is_err());
        assert!(take(&other, &token).is_null());
        assert!(take(&other, &second).is_null());
        assert!(take(&parent, &old).is_null());
        assert_eq!(
            take(&parent, &token),
            json!({"tree":["a"],"names":["私有页名"]})
        );
        assert!(take(&parent, &token).is_null());
        assert!(call(&popup, reply.clone()).is_err());
        drop(other);
        assert!(call(&editor(&second), reply).is_err());
    }

    #[test]
    fn authority_comes_from_the_instance_not_the_request() {
        let panel = scope("herdr-cn", Value::Null);
        let settings = scope("frame-settings", Value::Null);
        let other = scope("clone", json!({"name":"herdr-cn","overlay":"x"}));
        for op in ["proxy.get", "proxy.set", "proxy.test"] {
            let req = json!({"op":op,"name":"frame-settings"});
            assert!(settings.authorize(&req).is_ok());
            assert!(panel.authorize(&req).is_err());
            assert!(other.authorize(&req).is_err());
        }
        for req in [
            json!({"op":"team_add","layout":[]}),
            json!({"op":"team_add","expected_layout":[]}),
            json!({"op":"team_create","permission":"full"}),
            json!({"op":"team_create","confirm_full":true}),
            json!({"op":"team_layout"}),
            json!({"op":"team_respond"}),
            json!({"op":"team_answer"}),
            json!({"op":"team_permission"}),
            json!({"op":"team_shell"}),
        ] {
            assert!(panel.authorize(&req).is_ok());
            assert!(settings.authorize(&req).is_err());
            assert!(other.authorize(&req).is_err());
        }
        assert!(other.authorize(&json!({"op":"teams","roles":true})).is_ok());
    }

    #[test]
    fn workspace_confirmations_bind_action_identity_and_old_name() {
        let team = json!({"space":"s","project":"/p","id":"a","name":"old"});
        let rename = scope("sheet-side", json!({"overlay":"x","renameTeam":team}));
        let delete = scope("sheet-side", json!({"overlay":"x","deleteTeam":team}));
        let mut req = json!({"space":"s","project":"/p","id":"a","op":"team_delete"});
        assert!(delete.authorize(&req).is_ok());
        assert!(rename.authorize(&req).is_err());
        req["release"] = json!({"name":"other"});
        assert!(delete.authorize(&req).is_err());
        req["release"]["name"] = json!("old");
        assert!(delete.authorize(&req).is_ok());
        assert!(rename.authorize(&req).is_err());
        req.as_object_mut().unwrap().remove("release");
        assert!(
            scope("sheet-side", json!({"deleteTeam":team}))
                .authorize(&req)
                .is_err()
        );
        for key in ["space", "project", "id"] {
            let mut wrong = req.clone();
            wrong[key] = json!("other");
            assert!(delete.authorize(&wrong).is_err());
        }
        req["op"] = json!("team_rename");
        req["expected_name"] = json!("stale");
        assert!(rename.authorize(&req).is_err());
        req["expected_name"] = json!("old");
        assert!(rename.authorize(&req).is_ok());
        assert!(delete.authorize(&req).is_err());
    }

    #[test]
    fn creation_binds_the_active_form_and_the_selected_local_workspace_by_id() {
        let panel = scope(
            "herdr-cn",
            json!({"page":"create","space":"a","project":"/a"}),
        );
        let stale = scope(
            "herdr-cn",
            json!({"page":"create","space":"b","project":"/b"}),
        );
        let moved = scope(
            "herdr-cn",
            json!({"page":"create","space":"a","project":"/moved"}),
        );
        let team = scope(
            "herdr-cn",
            json!({"page":"team","space":"a","project":"/a"}),
        );
        let (views, spaces) = SNAPSHOT.with_borrow_mut(|s| {
            (
                std::mem::replace(
                    &mut s.cn.views,
                    json!([
                        {"active":true,"space":"a","pane":"p1","project":"/a","page":"create"},
                        {"active":false,"space":"b","pane":"p2","project":"/b","page":"create"}
                    ]),
                ),
                std::mem::replace(
                    &mut s.spaces,
                    json!([
                        {"id":"a","name":"same","active":true,"folder":"/a"},
                        {"id":"b","name":"same","active":false,"folder":"/b"},
                        {"id":"c","name":"same","active":false,"folder":""},
                        {"id":"remote","machine":"other","folder":"/b"}
                    ]),
                ),
            )
        });
        for op in ["team_sources", "team_create"] {
            let req = json!({"op":op,"space":"b","project":"/b","origin":"p1"});
            assert!(panel.authorize(&req).is_ok());
            assert!(stale.authorize(&req).is_err());
            assert!(moved.authorize(&req).is_err());
            assert!(team.authorize(&req).is_err());
            for (key, value) in [
                ("space", "remote"),
                ("space", "gone"),
                ("space", "a"),
                ("project", "/a"),
                ("project", ""),
                ("origin", "p2"),
            ] {
                let mut wrong = req.clone();
                wrong[key] = json!(value);
                assert!(panel.authorize(&wrong).is_err(), "{key} = {value}");
            }
            let mut manual = req;
            manual["space"] = json!("c");
            assert!(panel.authorize(&manual).is_ok());
            manual.as_object_mut().unwrap().remove("origin");
            assert!(panel.authorize(&manual).is_err());
        }
        SNAPSHOT.with_borrow_mut(|s| {
            s.cn.views = views;
            s.spaces = spaces;
        });
    }

    #[test]
    fn native_sources_follow_the_active_project_even_after_tab_switch() {
        let panel = scope("herdr-cn", Value::Null);
        let other = scope("sheet-side", Value::Null);
        let initial = SNAPSHOT.with_borrow(|s| s.cn.views.clone());
        publish_team_views(json!([{"active":true,"space":"s","project":"/p","page":"team"}]));
        let req = json!({"op":"team_sources","space":"s","project":"/p"});
        let add = json!({"op":"team_add","space":"s","project":"/p","sources":[]});
        assert!(panel.authorize(&req).is_ok());
        assert!(panel.authorize(&add).is_ok());
        assert!(other.authorize(&req).is_err());
        assert!(other.authorize(&add).is_err());
        for views in [
            json!([{"active":false,"space":"s","project":"/p","page":"team"}]),
            json!([{"active":true,"space":"s","project":"/other","page":"team"}]),
            json!([{"active":true,"space":"z","project":"/p","page":"team"}]),
            json!([{"active":true,"space":"s","project":"","page":"team"}]),
        ] {
            publish_team_views(views);
            assert!(panel.authorize(&req).is_err());
            assert!(panel.authorize(&add).is_err());
        }
        publish_team_views(json!([{"active":true,"space":"s","project":"","page":"create"}]));
        assert!(panel.authorize(&req).is_ok());
        publish_team_views(initial);
    }
}
