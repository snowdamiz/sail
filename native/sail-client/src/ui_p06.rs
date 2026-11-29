//! P06 `ChatApp` controller methods: Command Palette, Settings, Projects & Worktrees,
//! Multi-Environment Switching & Revocation, Boats, Automations, Keybindings, Deep Links,
//! and Notification Toasts.

use gpui::{AnyElement, Context, FontWeight, Role, Window, div, prelude::*, px, rgb};
use serde_json::{Value, json};

use crate::connection::{CloudAccountState, RelayHostRegistration, SshTargetConfig};
use crate::deeplink::{DeepLinkAction, build_thread_deep_link, parse_deep_link};
use crate::i18n::Locale;
use crate::icons::{ICON_X, icon};
use std::collections::HashMap;

use crate::keybindings::KeybindingShortcut;
use crate::notifications::ToastSeverity;
use crate::state::{ActiveModal, SettingsSection, WorkspaceView};
use crate::theme::ThemePalette;
use crate::transport::{TransportCommand, generate_id};
use crate::ui::ChatApp;
use crate::wire_p06::{build_project_create_payload, build_thread_create_command};

impl ChatApp {
    pub(crate) fn close_modal_and_restore_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.close_modal();
        let composer_focus = self.composer.read(cx).focus.clone();
        composer_focus.focus(window, cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn open_command_palette(&mut self, cx: &mut Context<Self>) {
        self.state.open_modal(ActiveModal::CommandPalette);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn open_settings_section(
        &mut self,
        section: SettingsSection,
        cx: &mut Context<Self>,
    ) {
        self.state.open_modal(ActiveModal::Settings(section));
        if section == SettingsSection::Automations {
            self.ensure_scheduled_tasks_subscribed();
        } else if matches!(
            section,
            SettingsSection::Projects | SettingsSection::Worktrees
        ) {
            self.ensure_selected_project_vcs_refs(cx);
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn open_projects_modal(&mut self, cx: &mut Context<Self>) {
        // Matches Electron Sail: Projects live inside Settings -> Projects (`AppRouteModal`).
        self.open_settings_section(SettingsSection::Projects, cx);
    }

    pub(crate) fn open_boats_modal(&mut self, cx: &mut Context<Self>) {
        // Matches Electron Sail: Boats is an in-pane workspace route (`/_chat/boats`),
        // keeping the left sidebar visible while replacing the right workspace pane.
        self.state.close_modal();
        self.state.workspace_view = WorkspaceView::Boats;
        self.ensure_boats_subscribed();
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn toggle_boats_workspace(&mut self, cx: &mut Context<Self>) {
        if self.state.workspace_view == WorkspaceView::Boats
            && self.state.active_modal == ActiveModal::None
        {
            self.state.workspace_view = WorkspaceView::Chat;
            self.publish_dom_state();
            cx.notify();
        } else {
            self.open_boats_modal(cx);
        }
    }

    pub(crate) fn ensure_boats_subscribed(&mut self) {
        if !self.boats_subscribed {
            self.boats_subscribed = true;
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::SubscribeBoats);
        }
    }

    pub(crate) fn ensure_scheduled_tasks_subscribed(&mut self) {
        if !self.scheduled_tasks_subscribed {
            self.scheduled_tasks_subscribed = true;
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::SubscribeScheduledTasks);
        }
    }

    fn ensure_selected_project_vcs_refs(&mut self, cx: &mut Context<Self>) {
        let project = self
            .state
            .selected_project_id
            .as_deref()
            .and_then(|id| self.state.shell.project_by_id(id))
            .or_else(|| self.state.shell.projects.first())
            .cloned();
        if let Some(proj) = project {
            self.state.selected_project_id = Some(proj.id.clone());
            if !self
                .state
                .vcs_refs_by_cwd
                .contains_key(&proj.workspace_root)
            {
                self.request_vcs_refs(proj.workspace_root, cx);
            }
        }
    }

    pub(crate) fn open_project_by_id(
        &mut self,
        project_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.selected_project_id = Some(project_id.clone());
        self.state.workspace_view = WorkspaceView::Chat;
        if let Some(thread) = self
            .state
            .shell
            .threads
            .iter()
            .find(|t| t.project_id == project_id && t.deleted_at.is_none())
            .cloned()
        {
            self.state.close_modal();
            self.select_thread(thread.id, window, cx);
        } else {
            self.create_new_thread(Some(project_id), None, window, cx);
        }
    }

    pub(crate) fn select_project_for_worktrees(
        &mut self,
        project_id: String,
        cwd: String,
        cx: &mut Context<Self>,
    ) {
        self.state.selected_project_id = Some(project_id);
        self.state.worktree_status = None;
        self.request_vcs_refs(cwd, cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn create_project_workspace(
        &mut self,
        workspace_root: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let trimmed = workspace_root.trim();
        if trimmed.is_empty() {
            return;
        }
        let command_id = generate_id("proj");
        let project_id = generate_id("project");
        let clean_title = if title.trim().is_empty() {
            trimmed
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("Project")
                .to_owned()
        } else {
            title.trim().to_owned()
        };
        let payload = build_project_create_payload(&command_id, &project_id, trimmed, &clean_title);
        self.state.selected_project_id = Some(project_id);
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::ProjectsMutate {
                command_id,
                payload,
            });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn create_new_thread(
        &mut self,
        project_id: Option<String>,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.can_operate() || !self.state.connection.is_live() {
            return;
        }
        let target_project = project_id
            .or_else(|| self.state.selected_project_id.clone())
            .or_else(|| {
                self.state
                    .active_thread_shell()
                    .map(|t| t.project_id.clone())
            })
            .or_else(|| self.state.shell.projects.first().map(|p| p.id.clone()));
        let Some(project_id) = target_project else {
            self.open_projects_modal(cx);
            return;
        };
        let command_id = generate_id("thread-cmd");
        let thread_id = generate_id("thread");
        let thread_title = title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "New thread".to_owned());
        let creation_source = if cfg!(target_arch = "wasm32") {
            "web"
        } else {
            "desktop"
        };
        let payload = build_thread_create_command(
            &command_id,
            &thread_id,
            &project_id,
            &thread_title,
            None,
            None,
            creation_source,
        );
        self.state.pending_fork_target_id = Some(thread_id);
        self.state.workspace_view = WorkspaceView::Chat;
        self.state.close_modal();
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::DispatchCommand {
                command_id,
                payload,
            });
        let composer_focus = self.composer.read(cx).focus.clone();
        composer_focus.focus(window, cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn request_vcs_refs(&mut self, cwd: String, cx: &mut Context<Self>) {
        if cwd.trim().is_empty() {
            return;
        }
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::VcsListRefs { cwd });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn create_worktree(
        &mut self,
        cwd: String,
        ref_name: String,
        new_ref_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if cwd.trim().is_empty() {
            return;
        }
        self.state.worktree_busy_cwd = Some(cwd.clone());
        self.state.worktree_status = None;
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::VcsCreateWorktree {
                cwd,
                ref_name,
                new_ref_name,
                base_ref_name: None,
            });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn remove_worktree(
        &mut self,
        cwd: String,
        path: String,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if cwd.trim().is_empty() || path.trim().is_empty() {
            return;
        }
        self.state.worktree_busy_cwd = Some(cwd.clone());
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::VcsRemoveWorktree { cwd, path, force });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn wake_boat_machine(&mut self, machine_id: String, cx: &mut Context<Self>) {
        self.ensure_boats_subscribed();
        self.state.boats_waking_machine_id = Some(machine_id.clone());
        self.state.boats_error = None;
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::BoatsInvoke {
                command: "start".to_owned(),
                args: Some(json!({ "machineId": machine_id })),
            });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn sleep_boat_machine(&mut self, machine_id: String, cx: &mut Context<Self>) {
        self.ensure_boats_subscribed();
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::BoatsInvoke {
                command: "stop".to_owned(),
                args: Some(json!({ "machineId": machine_id })),
            });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn open_boat_thread(
        &mut self,
        machine_id: String,
        thread_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.forwarded_boat_machine_id = Some(machine_id);
        self.state.workspace_view = WorkspaceView::Chat;
        self.state.close_modal();
        self.select_thread(thread_id, window, cx);
    }

    pub(crate) fn select_thread_by_id(
        &mut self,
        thread_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.workspace_view = WorkspaceView::Chat;
        self.select_thread(thread_id, window, cx);
    }

    pub(crate) fn navigate_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.state.navigate_back() {
            self.apply_navigated_thread(target, window, cx);
        }
    }

    pub(crate) fn navigate_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.state.navigate_forward() {
            self.apply_navigated_thread(target, window, cx);
        }
    }

    fn apply_navigated_thread(
        &mut self,
        thread_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.workspace_view = WorkspaceView::Chat;
        self.last_item_count = 0;
        self.last_text_len = 0;
        self.active_secret_field_index = 0;
        self.secret_input.update(cx, |s, cx| s.clear(window, cx));
        if let Some(stored) = self.state.persisted.draft_for(&thread_id).cloned() {
            self.composer.update(cx, |c, cx| {
                c.set_text_and_caret(stored.text, stored.caret_utf16, window, cx);
            });
        } else {
            self.composer.update(cx, |c, cx| c.clear(window, cx));
        }
        let after_sequence = self.state.selected_thread_cursor();
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::SelectThread {
                thread_id,
                after_sequence,
            });
        self.sync_composer_theme_and_labels(cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn switch_to_environment(&mut self, environment_id: &str, cx: &mut Context<Self>) {
        let Some(entry) = self.state.catalog.get(environment_id).cloned() else {
            return;
        };
        self.state.catalog.active_environment_id = Some(entry.environment_id.clone());
        self.state.route_verification_error = None;
        self.state.persist_preferences();

        if entry.revoked {
            let reason = entry
                .revoked_reason
                .unwrap_or_else(|| "Session revoked — sign in again.".to_owned());
            self.state.mark_revoked(reason);
            self.publish_dom_state();
            cx.notify();
            return;
        }

        if let Some(route) = entry.primary_route()
            && let Some(http_base) = route.http_base_url()
        {
            let token = self
                .state
                .credentials
                .get_token(&entry.environment_id, &route.id)
                .map(ToOwned::to_owned);
            if self.state.environment.environment_id.as_deref()
                != Some(entry.environment_id.as_str())
            {
                self.state.selected_thread_id = None;
                self.state.thread = None;
            }
            self.state.active_server_url = http_base.to_owned();
            self.state.server_label = entry.label.clone();
            self.boats_subscribed = false;
            self.scheduled_tasks_subscribed = false;
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::SwitchRoute {
                    server_url: http_base.to_owned(),
                    expected_environment_id: Some(entry.environment_id.clone()),
                    token,
                    credential: None,
                });
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn begin_repair_environment(
        &mut self,
        environment_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.state.catalog.active_environment_id = Some(environment_id.to_owned());
        self.state.close_modal();
        let reason = self
            .state
            .catalog
            .get(environment_id)
            .and_then(|e| e.revoked_reason.clone())
            .unwrap_or_else(|| {
                "Enter a fresh pairing code or token to re-link this host.".to_owned()
            });
        self.state.mark_revoked(reason);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn revoke_environment_session(
        &mut self,
        environment_id: &str,
        cx: &mut Context<Self>,
    ) {
        let is_active = self.state.catalog.active_environment_id.as_deref() == Some(environment_id)
            || self.state.environment.environment_id.as_deref() == Some(environment_id);
        let reason = "Session revoked on this device".to_owned();
        self.state
            .catalog
            .revoke_environment(environment_id, reason.clone());
        self.state.credentials.clear_environment(environment_id);
        self.state.persist_credentials();
        self.state.persist_preferences();
        if is_active {
            self.state.close_modal();
            self.state.mark_revoked(reason.clone());
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::RevokeSession { reason });
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn sign_out_cloud_account(&mut self, cx: &mut Context<Self>) {
        // Clear cloud account and relay-only routes while preserving direct environments intact.
        self.state.catalog.cloud_account = CloudAccountState::default();
        for entry in &mut self.state.catalog.entries {
            entry.routes.retain(|r| {
                !matches!(r.transport, crate::connection::RouteTransport::Relay { .. })
            });
        }
        self.state
            .catalog
            .entries
            .retain(|entry| !entry.routes.is_empty());
        self.state.status_toast = Some("Signed out of Sail Cloud".to_owned());
        self.state.persist_preferences();
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn pair_direct_environment_action(
        &mut self,
        environment_id: String,
        label: String,
        http_base_url: String,
        token: Option<String>,
        ssh_host: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let ssh_target = ssh_host
            .filter(|h| !h.trim().is_empty())
            .map(|host| SshTargetConfig {
                alias: host.clone(),
                hostname: host,
                username: None,
                port: None,
                remote_port: Some(3773),
            });
        self.state.pair_direct_environment(
            environment_id.clone(),
            label,
            http_base_url.clone(),
            ssh_target,
            token.clone(),
        );
        self.state.route_verification_error = None;
        let should_switch = !http_base_url.trim().is_empty()
            && (token.is_some() || !self.state.connection.is_live());
        if should_switch {
            if self.state.environment.environment_id.as_deref() != Some(environment_id.as_str()) {
                self.state.selected_thread_id = None;
                self.state.thread = None;
            }
            self.state.active_server_url = http_base_url.clone();
            self.boats_subscribed = false;
            self.scheduled_tasks_subscribed = false;
            let _ = self
                .transport_tx
                .unbounded_send(TransportCommand::SwitchRoute {
                    server_url: http_base_url,
                    expected_environment_id: Some(environment_id),
                    token,
                    credential: None,
                });
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn switch_cloud_account_action(
        &mut self,
        account_id: String,
        email: Option<String>,
        display_name: Option<String>,
        relay_hosts: Vec<RelayHostRegistration>,
        cx: &mut Context<Self>,
    ) {
        let account = CloudAccountState {
            account_id: Some(account_id),
            email,
            display_name,
            relay_base_url: relay_hosts.first().map(|h| h.relay_base_url.clone()),
        };
        self.state.switch_cloud_account(account, relay_hosts);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn run_named_command(
        &mut self,
        command_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command_id {
            "commandPalette.toggle" | "commandPalette.open" => self.open_command_palette(cx),
            "settings.open" => self.open_settings_section(SettingsSection::General, cx),
            "projects.open" => self.open_projects_modal(cx),
            "boats.open" => self.open_boats_modal(cx),
            "chat.new" => self.create_new_thread(None, None, window, cx),
            "sidebar.toggle" => {
                self.state.sidebar_collapsed = !self.state.sidebar_collapsed;
                self.state.persisted.sidebar_collapsed = self.state.sidebar_collapsed;
                self.state.persist_preferences();
                self.publish_dom_state();
                cx.notify();
            }
            "theme.select" | "appearance.cycle" | "theme.toggle" => {
                let next = self.state.theme.toggle();
                self.set_theme(next, cx);
            }
            "navigation.back" | "nav.back" => self.navigate_back(window, cx),
            "navigation.forward" | "nav.forward" => self.navigate_forward(window, cx),
            "thread.fork" => self.fork_thread(None, cx),
            "thread.copyReference" | "thread.copyLink" => self.copy_thread_deep_link(cx),
            _ => {}
        }
    }

    pub(crate) fn set_synced_locale(&mut self, locale: Locale, cx: &mut Context<Self>) {
        self.state.set_locale(locale);
        if let Some(cmd) = self
            .state
            .update_synced_preference("language", json!(locale.code()))
        {
            let _ = self.transport_tx.unbounded_send(cmd);
        }
        self.sync_composer_theme_and_labels(cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn set_synced_preference(
        &mut self,
        key: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        if let Some(cmd) = self.state.update_synced_preference(key, value) {
            let _ = self.transport_tx.unbounded_send(cmd);
        }
        self.sync_composer_theme_and_labels(cx);
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn rebind_keybinding_command(
        &mut self,
        command: &str,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        match self.state.rebind_command(command, key) {
            Ok(cmd) => {
                let _ = self.transport_tx.unbounded_send(cmd);
            }
            Err(err) => {
                self.state.error_banner = Some(err);
            }
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn reset_keybinding_command(&mut self, command: &str, cx: &mut Context<Self>) {
        if let Some(cmd) = self.state.reset_keybinding(command) {
            let _ = self.transport_tx.unbounded_send(cmd);
        }
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn refresh_providers(&mut self, cx: &mut Context<Self>) {
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::RefreshProviders);
        self.state.status_toast = Some("Refreshing providers…".to_owned());
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn provider_auth_start(&mut self, instance_id: String, cx: &mut Context<Self>) {
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::ProviderAuthStart { instance_id });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn provider_auth_logout(&mut self, instance_id: String, cx: &mut Context<Self>) {
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::ProviderAuthLogout { instance_id });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn set_scheduled_task_enabled(
        &mut self,
        task_id: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(task) = self
            .state
            .scheduled_tasks
            .iter_mut()
            .find(|t| t.id == task_id)
        {
            task.enabled = enabled;
        }
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::ScheduledTaskSetEnabled { task_id, enabled });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn run_scheduled_task_now(&mut self, task_id: String, cx: &mut Context<Self>) {
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::ScheduledTaskRunNow { task_id });
        self.state.status_toast = Some("Triggered scheduled task".to_owned());
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn delete_scheduled_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.state.scheduled_tasks.retain(|t| t.id != task_id);
        let _ = self
            .transport_tx
            .unbounded_send(TransportCommand::ScheduledTaskDelete { task_id });
        self.publish_dom_state();
        cx.notify();
    }

    pub(crate) fn copy_thread_deep_link(&mut self, cx: &mut Context<Self>) {
        let Some(thread_id) = self.state.selected_thread_id.clone() else {
            return;
        };
        let env_id = self
            .state
            .environment
            .environment_id
            .as_deref()
            .or(self.state.catalog.active_environment_id.as_deref())
            .unwrap_or("local");
        let link = build_thread_deep_link(None, env_id, &thread_id);
        self.copy_text_to_clipboard(link, None, cx);
    }

    pub(crate) fn apply_deep_link_url(
        &mut self,
        raw_url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(action) = parse_deep_link(raw_url) else {
            self.state.error_banner = Some("Unrecognized Sail link".to_owned());
            self.publish_dom_state();
            cx.notify();
            return;
        };
        if !self.apply_deep_link_action(action.clone(), Some(window), cx) {
            self.state.pending_deep_link = Some(action);
        }
        self.publish_dom_state();
        cx.notify();
    }

    /// Applies a parsed `DeepLinkAction`. Returns `true` if consumed immediately or `false`
    /// if it needs to wait for the shell snapshot (e.g. matching a project or thread).
    pub(crate) fn apply_deep_link_action(
        &mut self,
        action: DeepLinkAction,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        match action {
            DeepLinkAction::OpenSettings { section } => {
                self.open_settings_section(SettingsSection::parse(&section), cx);
                true
            }
            DeepLinkAction::OpenBoats { machine_id } => {
                if let Some(mid) = machine_id {
                    self.state.forwarded_boat_machine_id = Some(mid);
                }
                self.open_boats_modal(cx);
                true
            }
            DeepLinkAction::PairHost {
                host_url,
                label,
                credential,
                environment_id,
            } => {
                let env_id = environment_id.unwrap_or_else(|| {
                    url::Url::parse(&host_url)
                        .ok()
                        .and_then(|u| u.host_str().map(|h| format!("env-{h}")))
                        .unwrap_or_else(|| generate_id("env"))
                });
                let host_label = label.unwrap_or_else(|| host_url.clone());
                self.state.pair_direct_environment(
                    env_id.clone(),
                    host_label,
                    host_url.clone(),
                    None,
                    None,
                );
                self.state.active_server_url = host_url.clone();
                self.boats_subscribed = false;
                self.scheduled_tasks_subscribed = false;
                let _ = self
                    .transport_tx
                    .unbounded_send(TransportCommand::SwitchRoute {
                        server_url: host_url,
                        expected_environment_id: Some(env_id),
                        token: None,
                        credential,
                    });
                true
            }
            DeepLinkAction::OpenThread {
                environment_id,
                thread_id,
                prompt,
                draft,
                caret,
            } => {
                if let Some(env_id) = environment_id
                    && self.state.catalog.get(&env_id).is_some()
                    && self.state.catalog.active_environment_id.as_deref() != Some(env_id.as_str())
                {
                    self.switch_to_environment(&env_id, cx);
                }
                self.state.workspace_view = WorkspaceView::Chat;
                self.state.close_modal();
                if let Some(window) = window {
                    self.select_thread(thread_id.clone(), window, cx);
                    if let Some(text) = draft.or(prompt) {
                        let c = caret.unwrap_or_else(|| text.encode_utf16().count());
                        self.composer.update(cx, |comp, cx| {
                            comp.set_text_and_caret(text.clone(), c, window, cx);
                        });
                        self.state.save_draft(&thread_id, text, c);
                    }
                } else {
                    self.state.select_thread(thread_id.clone());
                    let after = self.state.selected_thread_cursor();
                    let _ = self
                        .transport_tx
                        .unbounded_send(TransportCommand::SelectThread {
                            thread_id: thread_id.clone(),
                            after_sequence: after,
                        });
                    if let Some(text) = draft.or(prompt) {
                        let c = caret.unwrap_or_else(|| text.encode_utf16().count());
                        self.state.save_draft(&thread_id, text, c);
                    }
                }
                true
            }
            DeepLinkAction::OpenProject { project_id } => {
                if !self.state.shell.has_snapshot {
                    return false;
                }
                if let Some(window) = window {
                    self.open_project_by_id(project_id, window, cx);
                } else {
                    self.state.selected_project_id = Some(project_id.clone());
                    if let Some(thread) = self
                        .state
                        .shell
                        .threads
                        .iter()
                        .find(|t| t.project_id == project_id && t.deleted_at.is_none())
                        .cloned()
                    {
                        self.state.select_thread(thread.id.clone());
                        let _ = self
                            .transport_tx
                            .unbounded_send(TransportCommand::SelectThread {
                                thread_id: thread.id,
                                after_sequence: None,
                            });
                    }
                }
                true
            }
            DeepLinkAction::OpenWorkspace { path } => {
                if !self.state.shell.has_snapshot {
                    return false;
                }
                if let Some(existing) = self
                    .state
                    .shell
                    .projects
                    .iter()
                    .find(|p| p.workspace_root == path)
                    .cloned()
                {
                    if let Some(window) = window {
                        self.open_project_by_id(existing.id, window, cx);
                    } else {
                        self.state.selected_project_id = Some(existing.id);
                        self.open_projects_modal(cx);
                    }
                } else {
                    self.create_project_workspace(path, String::new(), cx);
                }
                true
            }
            DeepLinkAction::NewThread {
                project_id,
                repo,
                prompt,
            } => {
                if !self.state.shell.has_snapshot {
                    return false;
                }
                let resolved_project = project_id.or_else(|| {
                    repo.as_deref().and_then(|r| {
                        self.state
                            .shell
                            .projects
                            .iter()
                            .find(|p| p.workspace_root == r || p.title == r)
                            .map(|p| p.id.clone())
                    })
                });
                if let Some(window) = window {
                    self.create_new_thread(resolved_project, prompt, window, cx);
                } else {
                    self.state.selected_project_id = resolved_project;
                    self.open_projects_modal(cx);
                }
                true
            }
        }
    }

    pub(crate) fn try_consume_pending_deep_link(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.state.pending_deep_link.clone()
            && self.apply_deep_link_action(pending, None, cx)
        {
            self.state.pending_deep_link = None;
        }
    }

    pub(crate) fn handle_p06_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_mac = cx.platform_info().is_mac();

        // 1. Live keybinding capture mode inside Settings -> Keybindings.
        if let Some(cmd) = self.state.rebinding_command.clone() {
            cx.stop_propagation();
            if event.keystroke.key.eq_ignore_ascii_case("escape") {
                self.state.rebinding_command = None;
                self.state.rebind_conflict = None;
                self.publish_dom_state();
                cx.notify();
                return;
            }
            if let Some(shortcut) = KeybindingShortcut::from_keystroke(&event.keystroke, is_mac) {
                let expr = shortcut.to_canonical_string();
                self.rebind_keybinding_command(&cmd, &expr, cx);
            }
            return;
        }

        // 2. Command Palette keyboard interaction (type query, arrows, Enter, Esc).
        if self.state.active_modal == ActiveModal::CommandPalette {
            let key = event.keystroke.key.to_ascii_lowercase();
            match key.as_str() {
                "escape" => {
                    cx.stop_propagation();
                    self.close_modal_and_restore_focus(window, cx);
                }
                "up" => {
                    cx.stop_propagation();
                    self.state.move_palette_selection(-1);
                    self.publish_dom_state();
                    cx.notify();
                }
                "down" => {
                    cx.stop_propagation();
                    self.state.move_palette_selection(1);
                    self.publish_dom_state();
                    cx.notify();
                }
                "enter" => {
                    cx.stop_propagation();
                    if let Some(item) = self
                        .state
                        .palette_results
                        .get(self.state.palette_selected_index)
                        .cloned()
                    {
                        self.execute_palette_action(item.candidate.action, window, cx);
                    }
                }
                "backspace" => {
                    cx.stop_propagation();
                    let mut next = self.state.palette_query.clone();
                    next.pop();
                    self.state.set_palette_query(next);
                    self.publish_dom_state();
                    cx.notify();
                }
                _ => {
                    if !event.keystroke.modifiers.platform
                        && !event.keystroke.modifiers.control
                        && !event.keystroke.modifiers.alt
                        && let Some(ch) = event.keystroke.key_char.as_deref()
                        && !ch.is_empty()
                        && ch.chars().all(|c| !c.is_control())
                    {
                        cx.stop_propagation();
                        let mut next = self.state.palette_query.clone();
                        next.push_str(ch);
                        self.state.set_palette_query(next);
                        self.publish_dom_state();
                        cx.notify();
                    }
                }
            }
            return;
        }

        // 3. Escape closes any open P06 modal.
        if self.state.active_modal != ActiveModal::None
            && event.keystroke.key.eq_ignore_ascii_case("escape")
        {
            cx.stop_propagation();
            self.close_modal_and_restore_focus(window, cx);
            return;
        }

        // 4. Custom remapped keybindings from `KeymapState` (only when a modifier is held
        // or no text input is focused so normal typing is never intercepted).
        let has_modifier = event.keystroke.modifiers.platform
            || event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt;
        if has_modifier {
            let mut eval_ctx = HashMap::new();
            eval_ctx.insert(
                "composerFocus".to_owned(),
                self.composer.read(cx).focus.is_focused(window),
            );
            eval_ctx.insert(
                "modalOpen".to_owned(),
                self.state.active_modal != ActiveModal::None,
            );
            eval_ctx.insert(
                "threadOpen".to_owned(),
                self.state.selected_thread_id.is_some(),
            );
            eval_ctx.insert("sidebarOpen".to_owned(), !self.state.sidebar_collapsed);
            if let Some(owned) =
                self.state
                    .keymap
                    .resolve_keystroke(&event.keystroke, &eval_ctx, is_mac)
            {
                cx.stop_propagation();
                self.run_named_command(&owned, window, cx);
            }
        }
    }

    pub(crate) fn render_active_modal(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match self.state.active_modal {
            ActiveModal::None => None,
            ActiveModal::CommandPalette => Some(self.render_command_palette_modal(palette, cx)),
            ActiveModal::Settings(section) => {
                Some(self.render_settings_modal(section, palette, cx))
            }
        }
    }

    pub(crate) fn render_notification_toasts(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.state.notifications.toasts.is_empty() {
            return None;
        }
        let mut stack = div()
            .id("notification-toast-stack")
            .absolute()
            .right(px(16.0))
            .bottom(px(16.0))
            .w(px(320.0))
            .flex()
            .flex_col()
            .gap_2();

        for toast in &self.state.notifications.toasts {
            let toast_id = toast.id;
            let border = match toast.severity {
                ToastSeverity::Success => palette.success_border,
                ToastSeverity::Warning => palette.warning_border,
                ToastSeverity::Error => palette.error_border,
                ToastSeverity::Info => palette.info_border,
            };
            let title_fg = match toast.severity {
                ToastSeverity::Success => palette.success_fg,
                ToastSeverity::Warning => palette.warning_fg,
                ToastSeverity::Error => palette.error_fg,
                ToastSeverity::Info => palette.fg_primary,
            };
            stack = stack.child(
                div()
                    .id(format!("toast-item-{toast_id}"))
                    .px_3()
                    .py_2p5()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(border))
                    .bg(rgb(palette.bg_elevated))
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(title_fg))
                                    .child(toast.title.clone()),
                            )
                            .when_some(toast.body.clone(), |d, body| {
                                d.child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb(palette.fg_muted))
                                        .child(body),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(format!("toast-dismiss-{toast_id}"))
                            .role(Role::Button)
                            .aria_label("Dismiss")
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _ev, _w, cx| {
                                this.state.notifications.dismiss_toast(toast_id);
                                this.publish_dom_state();
                                cx.notify();
                            }))
                            .child(icon(ICON_X, 11.0, palette.fg_muted)),
                    ),
            );
        }

        Some(stack.into_any_element())
    }
}
