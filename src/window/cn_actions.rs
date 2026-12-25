//! The window owns dialog lifetimes, focus and changes to the live layout.
//! Authorize bridge requests before they reach this dispatch point.
use super::{AppWindow, mods::WindowAction};
use gpui::{Context, Window};

impl AppWindow {
    pub(super) fn handle_cn(
        &mut self,
        action: WindowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            WindowAction::WorkspaceFolderPick { space, project } => {
                self.pick_workspace_folder(space, project, window, cx)
            }
            WindowAction::WorkspaceMove {
                overlay,
                action,
                destination,
            } => self.move_workspace_item(&overlay, &action, destination, window, cx),
            WindowAction::ReviewCategory { category } => self.review_category(category, window, cx),
            WindowAction::CommitCategory {
                overlay,
                confirm_idle,
            } => self.commit_category(&overlay, confirm_idle, window, cx),
            WindowAction::TeamMode(req) => self.apply_team_mode(req, window, cx),
            WindowAction::TeamLayoutApplied {
                space,
                project,
                team,
            } => {
                self.restore_team_proportions(&space, &project, &team);
                cx.notify();
            }
        }
    }
}
