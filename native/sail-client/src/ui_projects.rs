//! Settings sections for `/settings/projects` and `/settings/worktrees` matching Electron Sail's
//! `SettingsGroup` divided-row styling inside `AppRouteModal`.

use gpui::{AnyElement, Context, FontWeight, Role, div, prelude::*, px, rgb};

use crate::icons::{ICON_GIT_FORK, ICON_PLUS, icon};
use crate::state::SettingsSection;
use crate::theme::ThemePalette;
use crate::ui::ChatApp;
use crate::ui_cards::render_project_monogram;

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
            .border_color(rgb(palette.border_card))
            .bg(rgb(if palette.is_dark {
                0x090909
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

    /// Renders `/settings/worktrees` inside `AppRouteModal` using Electron's `SettingsGroup` card.
    pub(crate) fn render_settings_worktrees(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let projects = self.state.shell.projects.clone();
        let selected_id = self
            .state
            .selected_project_id
            .clone()
            .or_else(|| projects.first().map(|p| p.id.clone()));

        let mut root = div().flex().flex_col().gap_5();

        if projects.len() > 1 {
            let mut switcher = div().flex().flex_wrap().items_center().gap_1p5();
            for proj in &projects {
                let active = selected_id.as_deref() == Some(proj.id.as_str());
                let pid = proj.id.clone();
                let cwd = proj.workspace_root.clone();
                switcher = switcher.child(
                    div()
                        .id(format!("wt-project-pill-{}", proj.id))
                        .role(Role::Button)
                        .aria_label(proj.title.clone())
                        .h(px(28.0))
                        .px_2p5()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(rgb(if active {
                            palette.border_strong
                        } else {
                            palette.border_input
                        }))
                        .bg(rgb(if active {
                            palette.bg_row_selected
                        } else {
                            palette.bg_card
                        }))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(px(12.5))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if active {
                            palette.fg_primary
                        } else {
                            palette.fg_secondary
                        }))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            this.select_project_for_worktrees(pid.clone(), cwd.clone(), cx);
                        }))
                        .child(render_project_monogram(
                            &proj.title,
                            14.0,
                            palette.bg_card,
                            palette,
                        ))
                        .child(proj.title.clone()),
                );
            }
            root = root.child(switcher);
        }

        root.child(self.render_worktrees_group(palette, cx))
            .into_any_element()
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
            .border_color(rgb(palette.border_card))
            .bg(rgb(if palette.is_dark {
                0x090909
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
