//! A workspace root is the default for future launches, never a command
//! sent to an existing terminal. The same mirrored document carries the
//! root and the projects still needed to open its pre-existing teams.
use super::{AppWindow, Content, Kind, Model, Node, model, mods};
use gpui::{Context, PathPromptOptions, Window};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::PathBuf};

const HISTORY: &str = "herdr-cn.previousFolders";

pub(super) fn explicit_root(space: &mut model::Space) {
    space.rest.entry(HISTORY).or_insert_with(|| json!([]));
}
const CHANGED: &str = "工作区已变更，请重新选择 / Workspace changed. Select it again.";
const INVALID: &str = "所选目录不可用，请重新选择 / The selected directory is unavailable.";

pub(super) fn previous(space: &model::Space, project: &str) -> bool {
    space.machine.is_none()
        && !project.is_empty()
        && space
            .rest
            .get(HISTORY)
            .and_then(Value::as_array)
            .is_some_and(|dirs| dirs.iter().any(|dir| dir == project))
}

pub(super) fn publish(model: &Model) -> bool {
    let mut map = serde_json::Map::new();
    for space in &model.spaces {
        if space.machine.is_none()
            && let Some(dirs) = space.rest.get(HISTORY)
            && dirs.as_array().is_some_and(|items| !items.is_empty())
        {
            map.insert(space.id.clone(), dirs.clone());
        }
    }
    mods::publish_workspace_folders(Value::Object(map))
}

// Explicitly changed roots take precedence over an old tab's live cwd.
// Unedited spaces retain upstream "follow" behavior, as do pane splits.
pub(super) fn tab_root(space: &model::Space) -> Option<String> {
    (space.machine.is_none()
        && !space.folder.is_empty()
        && space.rest.get(HISTORY).is_some_and(Value::is_array))
    .then(|| space.folder.clone())
}

fn update_creation(node: &mut Node, space: &str, folder: &str) {
    if let Kind::Block {
        content: Content::Mod { name, props },
    } = &mut node.kind
        && name == crate::cn::team_mod::NAME
        && props["page"] == "create"
        && props["space"] == space
    {
        props["project"] = json!(folder);
    }
    if let Some(children) = node.children_mut() {
        for child in children {
            update_creation(child, space, folder);
        }
    }
}

fn change_root(space: &mut model::Space, folder: String, teams: &Value) {
    // Keep only roots which still have teams in this workspace. Folderless
    // workspaces can have several manually chosen projects. Never grant
    // access to an unrelated project by moving the root.
    let projects: BTreeSet<_> = teams
        .as_array()
        .into_iter()
        .flatten()
        .filter(|team| team["space"] == space.id)
        .filter_map(|team| team["project"].as_str())
        .filter(|&p| {
            !p.is_empty()
                && p != folder
                && (space.folder.is_empty() || p == space.folder || previous(space, p))
        })
        .collect();
    space.rest.insert(HISTORY.into(), json!(projects));
    for tab in &mut space.tabs {
        update_creation(&mut tab.root, &space.id, &folder);
    }
    space.folder = folder;
}

fn selected_directory(path: PathBuf) -> Result<String, String> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(INVALID.into());
    }
    path.into_os_string()
        .into_string()
        .map_err(|_| INVALID.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_folder_history_keeps_only_teams_with_matching_identity() {
        let mut model = Model::default();
        model.add_space("s", "Demo", "", model::Tab::new("tab", "", "p", "t"));
        let s = model.space_mut("s").unwrap();
        let list = json!([{"space":"s","project":"/one"},{"space":"s","project":"/two"},
            {"space":"other","project":"/private"}]);
        change_root(s, "/three".into(), &list);
        assert!(previous(s, "/one") && previous(s, "/two"));
        assert!(!previous(s, "/private"));
        change_root(
            s,
            "/one".into(),
            &json!([{"space":"s","project":"/three"},
            {"space":"s","project":"/one"},{"space":"s","project":"/unknown"}]),
        );
        assert_eq!(s.rest[HISTORY], json!(["/three"]));
        s.machine = Some("remote".into());
        assert!(tab_root(s).is_none() && !previous(s, "/three"));
    }

    #[test]
    fn workspace_folder_rejects_missing_paths_and_files() {
        assert!(selected_directory(PathBuf::from(".")).is_err());
        assert!(selected_directory(std::env::current_exe().unwrap()).is_err());
        assert!(selected_directory(std::env::current_exe().unwrap().join("missing")).is_err());
        assert!(selected_directory(std::env::temp_dir()).is_ok());
    }
}

impl AppWindow {
    fn folder_target(&self, id: &str, project: &str) -> Result<(), String> {
        self.require_document(None)?;
        if self.draining
            || !self
                .model
                .space(id)
                .is_some_and(|s| s.machine.is_none() && s.folder == project)
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    pub(super) fn apply_workspace_folder(
        &mut self,
        id: &str,
        project: &str,
        folder: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.folder_target(id, project)?;
        if project == folder {
            return Ok(());
        }
        // Hidden teams still need their original project when restored.
        let teams = crate::cn::workspace_teams(id)?;
        let space = self.model.space_mut(id).ok_or(CHANGED)?;
        change_root(space, folder, &teams);
        self.sync(window, cx);
        self.flush_documents(false, window, cx);
        Ok(())
    }

    pub(super) fn pick_workspace_folder(
        &mut self,
        space: String,
        project: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = crate::cn::tr("Change workspace folder…");
        if let Err(error) = self.folder_target(&space, &project) {
            self.error_notice(&title, &error, window, cx);
            return;
        }
        let generation = self.core_generation;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::cn::tr("Use this folder").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = match picked.await {
                Ok(Ok(None)) => return,
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                    let path = paths.pop().unwrap();
                    cx.background_executor()
                        .spawn(async move { selected_directory(path) })
                        .await
                }
                _ => Err(INVALID.to_owned()),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.draining || generation != this.core_generation {
                    return;
                }
                if let Err(error) = result.and_then(|folder| {
                    this.apply_workspace_folder(&space, &project, folder, window, cx)
                }) {
                    this.error_notice(&title, &error, window, cx);
                }
            });
        })
        .detach();
    }
}
