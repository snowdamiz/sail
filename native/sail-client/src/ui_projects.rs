//! Settings sections for `/settings/projects` and `/settings/worktrees` matching Electron Sail's
//! `WorktreesSettingsPanel`, `StorageSettings`, `BranchNamingSettings`, and `SettingsGroup`.

use gpui::{AnyElement, Context, FontWeight, Role, div, prelude::*, px, rgb};
use serde_json::json;

use crate::icons::{ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT, ICON_GIT_FORK, ICON_PLUS, icon};
use crate::state::SettingsSection;
use crate::theme::ThemePalette;
use crate::ui::ChatApp;
use crate::ui_cards::render_project_monogram;
use crate::ui_settings::{
    settings_input_box, settings_row, settings_section, settings_select, settings_switch,
};

impl ChatApp {
    /// Renders `/settings/projects` inside `AppRouteModal` using Electron's `SettingsGroup` card.
    pub(crate) fn render_settings_projects(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let projects = self.state.shell.projects.clone();
        let selected_id = self
            .state
            .selected_project_id
            .clone()
            .or_else(|| projects.first().map(|p| p.id.clone()));

        let mut group = div()
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(palette.border_subtle))
            .bg(rgb(if palette.is_dark {
                0x070707
            } else {
                palette.bg_card
            }))
            .flex()
            .flex_col()
            .overflow_hidden();

        if projects.is_empty() {
            group = group.child(
                div()
                    .px_4()
                    .py_5()
                    .text_size(px(13.0))
                    .text_color(rgb(palette.fg_muted))
                    .child("No projects registered on this host yet."),
            );
        } else {
            for (idx, proj) in projects.iter().enumerate() {
                let is_selected = selected_id.as_deref() == Some(proj.id.as_str());
                let pid = proj.id.clone();
                let pid_open = proj.id.clone();
                let pid_wt = proj.id.clone();
                let cwd = proj.workspace_root.clone();
                let cwd_wt = proj.workspace_root.clone();
                let title = proj.title.clone();
                let thread_count = self
                    .state
                    .shell
                    .threads
                    .iter()
                    .filter(|t| t.project_id == proj.id && t.deleted_at.is_none())
                    .count();

                let mut row = div()
                    .id(format!("project-card-{}", proj.id))
                    .px_4()
                    .py_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .cursor_pointer()
                    .when(is_selected, |d| d.bg(rgb(palette.bg_row_selected)))
                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.select_project_for_worktrees(pid.clone(), cwd.clone(), cx);
                    }));
                if idx > 0 {
                    row = row.border_t_1().border_color(rgb(palette.border_subtle));
                }

                group = group.child(
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(render_project_monogram(
                                &title,
                                24.0,
                                palette.bg_card,
                                palette,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.fg_primary))
                                            .child(title.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.0))
                                            .text_color(rgb(palette.fg_muted))
                                            .child(format!(
                                                "{} · {thread_count} threads",
                                                proj.workspace_root
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id(format!("project-worktrees-btn-{}", proj.id))
                                    .role(Role::Button)
                                    .aria_label(p06.worktrees)
                                    .h(px(28.0))
                                    .px_2p5()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_canvas))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(12.0))
                                    .text_color(rgb(palette.fg_secondary))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        cx.stop_propagation();
                                        this.select_project_for_worktrees(
                                            pid_wt.clone(),
                                            cwd_wt.clone(),
                                            cx,
                                        );
                                        this.open_settings_section(SettingsSection::Worktrees, cx);
                                    }))
                                    .child(icon(ICON_GIT_FORK, 12.0, palette.fg_muted))
                                    .child(p06.worktrees),
                            )
                            .child(
                                div()
                                    .id(format!("project-open-btn-{}", proj.id))
                                    .role(Role::Button)
                                    .aria_label(p06.open_project)
                                    .h(px(28.0))
                                    .px_2p5()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_canvas))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg_primary))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                    .on_click(cx.listener(move |this, _ev, window, cx| {
                                        cx.stop_propagation();
                                        this.open_project_by_id(pid_open.clone(), window, cx);
                                    }))
                                    .child(p06.open_project),
                            ),
                    ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .px_1()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg_muted))
                            .child("Projects"),
                    )
                    .child(group),
            )
            .child(self.render_worktrees_group(palette, cx))
            .into_any_element()
    }

    /// Renders `/settings/worktrees` matching Electron Sail's exact `WorktreesSettingsPanel`:
    /// `Creation`, `Branches`, and `Cleanup` sections, plus active worktrees when present.
    pub(crate) fn render_settings_worktrees(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let start_from_origin = self
            .state
            .synced_pref_bool("newWorktreesStartFromOrigin", true);
        let branch_naming_mode = self.state.synced_pref_str("branchNamingMode", "static");
        let branch_naming_label = match branch_naming_mode.as_str() {
            "semantic" => "Semantic prefix",
            "custom" => "Custom instructions",
            _ => "Static prefix",
        };
        let next_branch_mode = match branch_naming_mode.as_str() {
            "static" => "semantic",
            "semantic" => "custom",
            _ => "static",
        };
        let branch_prefix = self.state.synced_pref_str("branchNamePrefix", "t3");
        let worktrees_dir = self.state.synced_pref_str("worktreesDirectory", "");
        let worktrees_dir_empty = worktrees_dir.is_empty();
        let branch_prefix_empty = branch_prefix.is_empty();
        let delete_with_threads = self
            .state
            .synced_pref_bool("worktreeCleanupDeleteWithDeletedThreads", false);
        let delete_merged = self
            .state
            .synced_pref_bool("worktreeCleanupDeleteMerged", false);
        let delete_inactive = self
            .state
            .synced_pref_bool("worktreeCleanupInactiveEnabled", false);
        let init_submodules = self.state.synced_pref_bool("worktreeInitSubmodules", false);
        let advanced_open = self.state.worktree_advanced_open;

        // Section 1: Creation (`WorktreesSettings.tsx`)
        let mut creation_rows = vec![
            settings_row(
                "Worktree location",
                Some(
                    "Folder where new worktrees are created, on any drive, such as D:\\worktrees or ~/worktrees. Existing worktrees stay where they are. Leave empty to use the T3 home folder.",
                ),
                None,
                settings_input_box(
                    "worktree-location-input",
                    "Worktree location",
                    200.0,
                    if worktrees_dir.is_empty() {
                        "Default".to_owned()
                    } else {
                        worktrees_dir
                    },
                    worktrees_dir_empty,
                    palette,
                ),
                palette,
            ),
            settings_row(
                "Start new worktrees from remote by default",
                Some(
                    "Uses the latest commit of the base branch’s tracked remote branch, even if its name differs. Otherwise uses the same-named branch on origin. Uses your local branch if that remote branch is missing.",
                ),
                None,
                settings_switch(
                    "worktree-start-from-origin",
                    "Start new worktrees from remote by default",
                    start_from_origin,
                    palette,
                    cx.listener(move |this, _ev, _w, cx| {
                        this.set_synced_preference(
                            "newWorktreesStartFromOrigin",
                            json!(!start_from_origin),
                            cx,
                        );
                    }),
                ),
                palette,
            ),
            // Exact Electron `AdvancedSettings` disclosure row
            div()
                .id("worktree-advanced-toggle")
                .role(Role::Button)
                .aria_label("Advanced")
                .px_4()
                .py_3()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                .on_click(cx.listener(|this, _ev, _w, cx| {
                    this.state.worktree_advanced_open = !this.state.worktree_advanced_open;
                    cx.notify();
                }))
                .child(icon(
                    if advanced_open {
                        ICON_CHEVRON_DOWN
                    } else {
                        ICON_CHEVRON_RIGHT
                    },
                    13.0,
                    palette.fg_muted,
                ))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg_muted))
                        .child("Advanced"),
                )
                .into_any_element(),
        ];
        if advanced_open {
            creation_rows.push(settings_row(
                "Initialize Git submodules",
                Some("Automatically initialize and update submodules inside new worktrees."),
                None,
                settings_switch(
                    "worktree-init-submodules",
                    "Initialize Git submodules",
                    init_submodules,
                    palette,
                    cx.listener(move |this, _ev, _w, cx| {
                        this.set_synced_preference(
                            "worktreeInitSubmodules",
                            json!(!init_submodules),
                            cx,
                        );
                    }),
                ),
                palette,
            ));
        }
        let creation_section = settings_section("Creation", None, None, creation_rows, palette);

        // Section 2: Branches (`BranchNamingSettings.tsx`)
        let mut branch_rows = vec![settings_row(
            "Worktree branch naming",
            Some("Choose how new worktree branches are named from your first message."),
            None,
            settings_select(
                "worktree-branch-naming-select",
                "Worktree branch naming",
                168.0,
                branch_naming_label,
                palette,
                cx.listener(move |this, _ev, _w, cx| {
                    this.set_synced_preference("branchNamingMode", json!(next_branch_mode), cx);
                }),
            ),
            palette,
        )];
        if branch_naming_mode == "static" {
            branch_rows.push(settings_row(
                "Branch prefix",
                Some("For example, t3 or t3/ produces t3/add-search. Leave empty for no prefix."),
                None,
                settings_input_box(
                    "worktree-branch-prefix-input",
                    "Branch prefix",
                    168.0,
                    if branch_prefix.is_empty() {
                        "No prefix".to_owned()
                    } else {
                        branch_prefix
                    },
                    branch_prefix_empty,
                    palette,
                ),
                palette,
            ));
        }
        let branches_section = settings_section("Branches", None, None, branch_rows, palette);

        // Section 3: Cleanup (`StorageSettings.tsx`)
        let cleanup_section = settings_section(
            "Cleanup",
            None,
            None,
            vec![
                settings_row(
                    "Delete worktrees with deleted threads",
                    Some(
                        "Remove unused worktrees when active or archived threads are deleted. Worktrees with local changes are kept.",
                    ),
                    None,
                    settings_switch(
                        "worktree-cleanup-deleted-threads",
                        "Delete worktrees with deleted threads",
                        delete_with_threads,
                        palette,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.set_synced_preference(
                                "worktreeCleanupDeleteWithDeletedThreads",
                                json!(!delete_with_threads),
                                cx,
                            );
                        }),
                    ),
                    palette,
                ),
                settings_row(
                    "Delete merged worktrees",
                    Some(
                        "Remove worktrees whose pull request is merged and whose commits are included in the default branch.",
                    ),
                    None,
                    settings_switch(
                        "worktree-cleanup-merged",
                        "Delete merged worktrees",
                        delete_merged,
                        palette,
                        cx.listener(move |this, _ev, _w, cx| {
                            this.set_synced_preference(
                                "worktreeCleanupDeleteMerged",
                                json!(!delete_merged),
                                cx,
                            );
                        }),
                    ),
                    palette,
                ),
                settings_row(
                    "Delete inactive worktrees",
                    Some(
                        "Remove worktrees after their threads have been inactive for this many days. Branches and thread history are kept.",
                    ),
                    None,
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(palette.fg_muted))
                                .child(if delete_inactive { "8 days" } else { "Off" }),
                        )
                        .child(settings_switch(
                            "worktree-cleanup-inactive",
                            "Delete inactive worktrees",
                            delete_inactive,
                            palette,
                            cx.listener(move |this, _ev, _w, cx| {
                                this.set_synced_preference(
                                    "worktreeCleanupInactiveEnabled",
                                    json!(!delete_inactive),
                                    cx,
                                );
                            }),
                        ))
                        .into_any_element(),
                    palette,
                ),
            ],
            palette,
        );

        let selected_cwd = self
            .state
            .selected_project_id
            .as_deref()
            .and_then(|id| self.state.shell.projects.iter().find(|p| p.id == id))
            .or_else(|| self.state.shell.projects.first())
            .map(|p| p.workspace_root.as_str());
        let has_extra_worktrees = selected_cwd.is_some_and(|cwd| {
            self.state
                .vcs_worktrees_by_cwd
                .get(cwd)
                .is_some_and(|wts| wts.iter().any(|w| !w.is_main && w.path != cwd))
        }) || self.state.worktree_status.is_some();

        let scope_env_label = if self.state.server_label.is_empty() {
            "This machine".to_owned()
        } else {
            self.state.server_label.clone()
        };
        let scope_chip_bg = if palette.is_dark {
            0x0a0a0a
        } else {
            palette.bg_card
        };
        let scope_sentence = div()
            .px_4()
            .min_h(px(36.0))
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(px(13.5))
            .text_color(rgb(palette.fg_muted))
            .child("Applying settings for")
            .child(
                div()
                    .h(px(28.0))
                    .px_2p5()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(palette.border_subtle))
                    .bg(rgb(scope_chip_bg))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg_primary))
                    .child("All projects")
                    .child(icon(ICON_CHEVRON_DOWN, 13.0, palette.fg_muted)),
            )
            .child("across")
            .child(
                div()
                    .h(px(28.0))
                    .px_2p5()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(palette.border_subtle))
                    .bg(rgb(scope_chip_bg))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg_primary))
                    .child(scope_env_label)
                    .child(icon(ICON_CHEVRON_DOWN, 13.0, palette.fg_muted)),
            );

        let mut root = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(scope_sentence)
            .child(creation_section)
            .child(branches_section)
            .child(cleanup_section);

        if has_extra_worktrees {
            root = root.child(self.render_worktrees_group(palette, cx));
        }

        root.into_any_element()
    }

    fn render_worktrees_group(&self, palette: ThemePalette, cx: &mut Context<Self>) -> AnyElement {
        let p06 = self.state.locale.p06();
        let projects = self.state.shell.projects.clone();
        let selected_id = self
            .state
            .selected_project_id
            .clone()
            .or_else(|| projects.first().map(|p| p.id.clone()));
        let selected_project = selected_id
            .as_deref()
            .and_then(|id| projects.iter().find(|p| p.id == id));

        let Some(proj) = selected_project else {
            return div()
                .rounded(px(12.0))
                .border_1()
                .border_color(rgb(palette.border_card))
                .bg(rgb(palette.bg_card))
                .px_4()
                .py_5()
                .text_size(px(13.0))
                .text_color(rgb(palette.fg_muted))
                .child(p06.no_worktrees)
                .into_any_element();
        };

        let cwd = proj.workspace_root.clone();
        let cwd_refresh = cwd.clone();
        let cwd_create = cwd.clone();
        let worktrees = self
            .state
            .vcs_worktrees_by_cwd
            .get(&cwd)
            .cloned()
            .unwrap_or_default();
        let refs = self
            .state
            .vcs_refs_by_cwd
            .get(&cwd)
            .cloned()
            .unwrap_or_default();
        let is_busy = self.state.worktree_busy_cwd.as_deref() == Some(cwd.as_str());

        let mut group = div()
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(palette.border_subtle))
            .bg(rgb(if palette.is_dark {
                0x070707
            } else {
                palette.bg_card
            }))
            .flex()
            .flex_col()
            .overflow_hidden();

        if worktrees.is_empty() {
            group = group.child(
                div()
                    .px_4()
                    .py_5()
                    .text_size(px(13.0))
                    .text_color(rgb(palette.fg_muted))
                    .child(p06.no_worktrees),
            );
        } else {
            for (idx, wt) in worktrees.iter().enumerate() {
                let wt_path = wt.path.clone();
                let wt_cwd = cwd.clone();
                let branch = wt
                    .branch
                    .clone()
                    .unwrap_or_else(|| "detached HEAD".to_owned());
                let is_primary = wt.is_main || wt.path == cwd;

                let mut row = div()
                    .id(format!("worktree-row-{idx}"))
                    .px_4()
                    .py_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3();
                if idx > 0 {
                    row = row.border_t_1().border_color(rgb(palette.border_subtle));
                }

                group = group.child(
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.fg_primary))
                                            .child(branch),
                                    )
                                    .when(is_primary, |d| {
                                        d.child(
                                            div()
                                                .px_1p5()
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(rgb(palette.bg_chip))
                                                .text_size(px(10.5))
                                                .text_color(rgb(palette.fg_muted))
                                                .child("main"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(wt.path.clone()),
                            ),
                    )
                    .when(!is_primary, |d| {
                        d.child(
                            div()
                                .id(format!("worktree-remove-{idx}"))
                                .role(Role::Button)
                                .aria_label(p06.remove_worktree)
                                .h(px(28.0))
                                .px_2p5()
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(rgb(palette.error_border))
                                .bg(rgb(palette.error_bg))
                                .flex()
                                .items_center()
                                .text_size(px(12.0))
                                .text_color(rgb(palette.error_fg))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _ev, _w, cx| {
                                    this.remove_worktree(wt_cwd.clone(), wt_path.clone(), true, cx);
                                }))
                                .child(p06.remove_worktree),
                        )
                    }),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .px_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ICON_GIT_FORK, 14.0, palette.fg_muted))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg_muted))
                                    .child(format!(
                                        "{} — {} ({} branches)",
                                        p06.worktrees,
                                        proj.title,
                                        refs.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("worktree-refresh-btn")
                                    .role(Role::Button)
                                    .aria_label(p06.refresh_refs)
                                    .h(px(28.0))
                                    .px_2p5()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_canvas))
                                    .flex()
                                    .items_center()
                                    .text_size(px(12.0))
                                    .text_color(rgb(palette.fg_secondary))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        this.request_vcs_refs(cwd_refresh.clone(), cx);
                                    }))
                                    .child(p06.refresh_refs),
                            )
                            .child(
                                div()
                                    .id("worktree-create-btn")
                                    .role(Role::Button)
                                    .aria_label(p06.create_worktree)
                                    .h(px(28.0))
                                    .px_2p5()
                                    .rounded(px(7.0))
                                    .bg(rgb(palette.primary))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.primary_fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                                        let branch = format!(
                                            "sail-wt-{}",
                                            crate::transport::generate_id("b")
                                                .chars()
                                                .take(10)
                                                .collect::<String>()
                                        );
                                        this.create_worktree(
                                            cwd_create.clone(),
                                            "HEAD".to_owned(),
                                            Some(branch),
                                            cx,
                                        );
                                    }))
                                    .child(icon(ICON_PLUS, 12.0, palette.primary_fg))
                                    .child(if is_busy {
                                        self.state.locale.strings().loading
                                    } else {
                                        p06.create_worktree
                                    }),
                            ),
                    ),
            )
            .when_some(self.state.worktree_status.clone(), |d, status| {
                d.child(
                    div()
                        .px_3p5()
                        .py_2()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(rgb(palette.success_border))
                        .bg(rgb(palette.success_bg))
                        .text_size(px(12.5))
                        .text_color(rgb(palette.success_fg))
                        .child(status),
                )
            })
            .child(group)
            .into_any_element()
    }
}
