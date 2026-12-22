//! Window hooks for team navigation and lifecycle. Keep the native tab,
//! terminal and focus machinery in AppWindow. Only a verified team route
//! can project multiple terminal views into one mod pane.
use super::super::{AppWindow, mods};
use super::{Content, Value, json, owner_pane, prune_deleted, role_terminal};
use gpui::{Context, Window};

impl AppWindow {
    pub(in crate::window) fn sync_reconnected_teams(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The previous Core's tN is not authority to attach on a new connection.
        // Return to activity until both the new listing and runtime agree again.
        self.live.retain(|_, record| !role_terminal(record));
        if self.teams.routes.is_empty() {
            self.publish(cx);
        } else {
            self.sync(window, cx);
        }
    }

    pub(in crate::window) fn sync_team_seats(&mut self) {
        self.recover_team_returns();
        if self.model.tabs().any(|tab| {
            tab.root
                .panes()
                .into_iter()
                .any(|n| matches!(n.content(),Some(Content::Mod{name,..}) if name=="herdr-cn"))
        }) && crate::cn::call(json!({"op":"team_enabled"}), false)
            .is_ok_and(|mode| mode["enabled"] == false)
        {
            super::team_mode::hide_pages(&mut self.model);
        }
        self.retain_terminal_views();
        self.watch_team_seats();
    }

    pub(in crate::window) fn terminal_menu_target(&self, block: &str, addr: &str) -> Value {
        let pane = owner_pane(block);
        json!({"pane":pane, "terminal":addr, "teamSeat":self.team_target(pane, addr)})
    }

    pub(in crate::window) fn poll_cn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::cn::ordinary::take_warning() {
            let (title, body) = if crate::cn::chinese() {
                ("会话恢复", "部分普通会话未能确认恢复，请检查原分屏和工作区标签。")
            } else {
                ("Session recovery", "Some sessions could not be verified. Check their panes and workspace tabs.")
            };
            self.layout_notice(title, body, window, cx);
        }
        let revision = crate::cn::revision();
        if revision != self.teams.revision {
            self.teams.revision = revision;
            #[cfg(target_os = "macos")]
            if self.teams.locale != crate::cn::chinese() {
                self.teams.locale = crate::cn::chinese();
                crate::macos::refresh_menus(cx);
            }
            mods::cn_changed();
            let pruned = prune_deleted(&mut self.model, crate::cn::deleted_team);
            let handoff = self.check_team_handoffs(false);
            if self.refresh_team_views(false) || pruned || handoff {
                self.sync(window, cx);
                self.flush_documents(false, window, cx);
            }
            self.refresh_mods_matching(mods::snapshot_changed, None, cx);
        }
    }

    pub(in crate::window) fn publish_team_state(&self, focused: Option<&str>) -> bool {
        let mut changed = mods::publish_team_views(self.team_views());
        changed |= super::super::workspace_folder::publish(&self.model);
        changed |= mods::publish_team_panes(self.team_header_panes(focused));
        changed |=
            mods::team_attention::publish(&self.model, &self.live, &self.core.hello["core"]["id"]);
        changed
    }

    // Revalidate before reattach_if_needed can reuse a short address.
    // Preserve the ordering: a handoff or dropped view already requires sync.
    pub(in crate::window) fn team_listing_changed(&mut self) -> bool {
        self.recover_team_returns()
            || self.check_team_handoffs(true)
            || (!self.swapped.is_empty()
                && (self.retain_terminal_views() || self.refresh_team_views(true)))
    }

    pub(in crate::window) fn end_swapped_terminal(
        &mut self,
        block: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = owner_pane(block);
        if let Some(term) = self.terms.get(block) {
            let ended = matches!(
                term.view.read(cx).ended.as_deref(),
                Some("exited" | "killed" | "finished")
            );
            // A broken stream alone does not prove the role exited.
            if !ended && self.teams.routes.contains_key(pane) {
                return;
            }
            if ended
                && self.forget_exited_extra(pane, &term.address)
                && self.swapped.get(pane) == Some(&term.address)
            {
                self.follow_sibling(pane);
                return self.sync(window, cx);
            }
        }
        if !self.end_split_view(pane, block) {
            self.swapped.remove(pane);
            if self.focused_pane.as_deref() == Some(pane) {
                self.focused_pane = None;
            }
        }
        self.sync(window, cx);
    }

    pub(in crate::window) fn discard_team_shell(&self, team: &str, key: &str, address: &str) {
        if let Some(core) = self.core.hello["core"]["id"].as_str() {
            let _ = crate::cn::team_control::close_extra(core, team, key, address);
        }
    }

    // tab.new cannot return a pane to JS. Strip the transient destination
    // from saved layout props, then resolve it against the actual opened pane.
    pub(in crate::window) fn open_mod_tab(
        &mut self,
        args: &Value,
        name: &str,
        module: String,
        focus: bool,
    ) -> Result<Value, String> {
        let mut props = args["props"].clone();
        let target = if module == "herdr-cn" && props["page"] == "team" {
            let space = Self::arg(args, "space")
                .map_or_else(|| self.model.active_space(), |id| self.model.space(id))
                .filter(|s| super::in_workspace(s, &props))
                .ok_or("小队不属于当前工作区 / Team does not belong to this workspace")?;
            // Verify sidebar targets and historical projects before opening
            // or changing focus. A directory alone never identifies a team.
            if props["project"] != space.folder || props.get("team_target").is_some() {
                crate::cn::call(
                    json!({"op":"team_snapshot","space":space.id,
                        "project":props["project"],"id":props["team"],"size":1}),
                    false,
                )?;
            }
            props.as_object_mut().and_then(|p| p.remove("team_target"))
        } else {
            None
        };
        let opened = self.new_mod_tab(Self::owned(args, "space"), name, module, props, focus)?;
        if focus && let Some(target) = target {
            self.select_team_view(&opened, &args["props"], &target)?;
        }
        Ok(opened)
    }

    pub(in crate::window) fn open_team_templates(
        &mut self,
        args: &Value,
    ) -> Option<Result<Value, String>> {
        if Self::arg(args, "name") != Some("herdr-cn") {
            return None;
        }
        let space = self.model.active_space().filter(|s| s.machine.is_none())?;
        let props = json!({"page":"templates","space":space.id,"project":space.folder});
        let name = if crate::cn::chinese() {
            "小队模板"
        } else {
            "Team templates"
        };
        Some(self.new_mod_tab(None, name, "herdr-cn".into(), props, true))
    }

    // Ordinary terminals with their own pane focus it. Team terminals stay
    // in the owning mod, even if Core knows another pane for that address.
    // A stale target is an error, never a request to hide the current view.
    pub(in crate::window) fn prepare_terminal_view(
        &mut self,
        pane: &str,
        target: Option<&str>,
    ) -> Result<Option<String>, String> {
        self.teams.watches.remove(pane);
        let Some(addr) = target else {
            return Ok(None);
        };
        if matches!(
            self.model.tab_of(pane).and_then(|tab| tab.root.find(pane)).and_then(|n| n.content()),
            Some(Content::Mod { name, .. }) if name == "herdr-cn"
        ) {
            self.prime_team_shell(pane, addr);
            let route = self.team_terminal(pane, addr)?;
            self.teams.routes.insert(pane.to_owned(), route);
            return Ok(None);
        }
        let record = self
            .live
            .get(addr)
            .ok_or_else(|| format!("no running terminal {addr:?}"))?;
        if role_terminal(record)
            && !(self.model.pane_of(addr).is_some()
                && record["labels"]["herdr-cn.mission"]
                    .as_str()
                    .is_some_and(crate::cn::suspended_team))
        {
            return Err("请在所属小队打开角色终端 / Open the role in its own team".into());
        }
        Ok(self.model.pane_of(addr))
    }

    pub(in crate::window) fn focus_team_neighbor(
        &mut self,
        pane: &str,
        dir: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(to) = self.team_neighbor(pane, dir) else {
            return false;
        };
        self.focus_team_seat(&to, cx);
        self.focused_pane = None;
        true
    }

    pub(in crate::window) fn clicked_pane(
        &mut self,
        slot: String,
        cx: &mut Context<Self>,
    ) -> String {
        self.focus_team_seat(&slot, cx);
        let pane = owner_pane(&slot);
        if pane == slot { slot } else { pane.to_owned() }
    }
}
