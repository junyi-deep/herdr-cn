//! Only a popup can propose a move. Its source never comes from JS arguments.
//! Only the dialog subsequently created by the window can choose a destination.
use super::{HostError, HostResult, Instance, Value, WindowAction, checking, request, to_host};
use std::path::Path;

pub(super) struct Scope {
    overlay: String,
    kind: String,
    dialog: bool,
}

impl Scope {
    pub(super) fn for_instance(inst: &Instance) -> Option<Self> {
        let p = &inst.props;
        let overlay = p["overlay"].as_str().filter(|s| !s.is_empty())?;
        let kind = match inst.name.as_str() {
            "sheet-side" if p["menu"] == "tab" => "tab",
            "win98" if p["role"] != "menu" => return None,
            "menu" | "win98" if p["target"]["teamSeat"].is_null() => p["tab"].as_str()?,
            "cn-move" => p["kind"].as_str()?,
            _ => return None,
        };
        Some(Self {
            overlay: overlay.into(),
            kind: kind.into(),
            dialog: inst.name == "cn-move",
        })
    }

    fn action(&self, req: &Value) -> Option<String> {
        match (self.dialog, req["op"].as_str()) {
            (false, Some("workspace_move_open")) => {
                let action = req["kind"].as_str()?;
                matches!(
                    (self.kind.as_str(), action),
                    ("tab", "tab" | "new-space") | ("pane", "pane" | "new-tab")
                )
                .then(|| action.into())
            }
            (true, Some("workspace_move")) => {
                let dest = &req["destination"];
                let id = |k: &str| dest[k].as_str().is_some_and(|v| !v.is_empty());
                match self.kind.as_str() {
                    "tab" if id("space") && dest["tab"].is_null() => (),
                    "pane" if id("space") && id("tab") => (),
                    "new-space" if dest["name"].is_string() && id("folder") => (),
                    _ => return None,
                }
                Some("commit".into())
            }
            _ => None,
        }
    }
}

pub(super) fn dispatch(scope: Option<&Scope>, req: &Value) -> HostResult {
    let invalid = || HostError::new("请重新打开移动菜单 / Reopen the move menu.");
    let scope = scope.filter(|_| !checking()).ok_or_else(invalid)?;
    let action = scope.action(req).ok_or_else(invalid)?;
    let destination = &req["destination"];
    if scope.dialog && scope.kind == "new-space" {
        let dir = Path::new(destination["folder"].as_str().unwrap_or_default());
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(HostError::new(
                "请选择有效的绝对目录 / Choose an existing absolute directory.",
            ));
        }
    }
    request(WindowAction::WorkspaceMove {
        overlay: scope.overlay.clone(),
        action,
        destination: destination.clone(),
    });
    Ok(to_host(&Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn menu_and_dialog_are_bound_to_their_actions() {
        let permits = |name: &str, props, req| {
            Scope::for_instance(&Instance {
                name: name.into(),
                props,
            })
            .and_then(|s| s.action(&req))
            .is_some()
        };
        let popup = json!({"overlay":"o","tab":"pane","target":{"pane":"p"}});
        let open = json!({"op":"workspace_move_open","kind":"new-tab"});
        let submit = json!({"op":"workspace_move","destination":{"space":"b","tab":"b1"}});
        let dialog = json!({"overlay":"d","kind":"pane"});
        assert!(permits("menu", popup.clone(), open.clone()));
        assert!(!permits("menu", popup.clone(), submit.clone()));
        assert!(!permits("clone", popup.clone(), open.clone()));
        assert!(!permits(
            "sheet-side",
            json!({"overlay":"s","menu":"tab"}),
            open.clone()
        ));
        assert!(!permits(
            "menu",
            json!({"overlay":"o","tab":"pane","target":{"teamSeat":"role"}}),
            open.clone()
        ));
        assert!(!permits("cn-move", dialog.clone(), open));
        assert!(!permits("cn-move", json!({"kind":"pane"}), submit.clone()));
        assert!(!permits(
            "cn-move",
            dialog.clone(),
            json!({"op":"workspace_move","destination":{"space":"b"}})
        ));
        assert!(permits("cn-move", dialog, submit));
    }
}
