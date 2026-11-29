//! Projects & Git Worktrees management modal and reusable settings panel body.

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, Role, div, point, prelude::*, px, rgb, rgba,
};

use crate::icons::{ICON_FOLDER, ICON_GIT_FORK, ICON_PLUS, ICON_X, icon};
use crate::theme::ThemePalette;
use crate::ui::ChatApp;
use crate::ui_cards::render_project_monogram;

impl ChatApp {
    pub(crate) fn render_projects_modal(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        div()
            .id("projects-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x0000008c))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.close_modal_and_restore_focus(window, cx);
            }))
            .child(
                div()
                    .id("projects-modal")
                    .w(px(780.0))
                    .h(px(560.0))
                    .max_w_full()
                    .max_h_full()
                    .rounded(px(16.0))
                    .border_1()
                    .border_color(rgb(palette.border_card))
                    .bg(rgb(palette.bg_popover))
                    .shadow(vec![BoxShadow {
                        color: rgba(0x00000066).into(),
                        offset: point(px(0.0), px(16.0)),
                        blur_radius: px(40.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_click(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .h(px(48.0))
                            .px_5()
                            .border_b_1()
                            .border_color(rgb(palette.border_subtle))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon(ICON_FOLDER, 16.0, palette.fg_secondary))
                                    .child(
                                        div()
                                            .text_size(px(14.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg_primary))
                                            .child(format!("{} & {}", p06.projects, p06.worktrees)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("projects-modal-close")
                                    .role(Role::Button)
                                    .aria_label(p06.close)
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                    .on_click(cx.listener(|this, _ev, window, cx| {
                                        this.close_modal_and_restore_focus(window, cx);
                                    }))
                                    .child(icon(ICON_X, 15.0, palette.fg_muted)),
                            ),
                    )
                    .child(
                        div()
                            .id("projects-modal-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_5()
                            .child(self.render_projects_worktrees_body(palette, cx)),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_projects_worktrees_body(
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

        let mut projects_list = div().flex().flex_col().gap_2();
        if projects.is_empty() {
            projects_list = projects_list.child(
                div()
                    .p_4()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(palette.border_card))
                    .bg(rgb(palette.bg_card))
                    .text_size(px(12.5))
                    .text_color(rgb(palette.fg_muted))
                    .child("No projects registered on this host yet."),
            );
        } else {
            for proj in &projects {
                let is_selected = selected_id.as_deref() == Some(proj.id.as_str());
                let pid = proj.id.clone();
                let pid_open = proj.id.clone();
                let cwd = proj.workspace_root.clone();
                let title = proj.title.clone();
                let thread_count = self
                    .state
                    .shell
                    .threads
                    .iter()
                    .filter(|t| t.project_id == proj.id && t.deleted_at.is_none())
                    .count();

                projects_list = projects_list.child(
                    div()
                        .id(format!("project-card-{}", proj.id))
                        .p_3()
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(rgb(if is_selected {
                            palette.accent_ring
                        } else {
                            palette.border_card
                        }))
                        .bg(rgb(if is_selected {
                            palette.bg_row_selected
                        } else {
                            palette.bg_card
                        }))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                            this.select_project_for_worktrees(pid.clone(), cwd.clone(), cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2p5()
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
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg_primary))
                                                .child(title.clone()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.0))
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
                                .id(format!("project-open-btn-{}", proj.id))
                                .role(Role::Button)
                                .aria_label(p06.open_project)
                                .px_2p5()
                                .py(px(5.0))
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(rgb(palette.border_input))
                                .bg(rgb(palette.bg_button_muted))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg_primary))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _ev, window, cx| {
                                    cx.stop_propagation();
                                    this.open_project_by_id(pid_open.clone(), window, cx);
                                }))
                                .child(p06.open_project),
                        ),
                );
            }
        }

        // Worktrees section for selected project
        let selected_project = selected_id
            .as_deref()
            .and_then(|id| projects.iter().find(|p| p.id == id));

        let mut wt_section = div()
            .mt_4()
            .pt_4()
            .border_t_1()
            .border_color(rgb(palette.border_subtle))
            .flex()
            .flex_col()
            .gap_2p5();

        if let Some(proj) = selected_project {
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

            wt_section = wt_section.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(ICON_GIT_FORK, 14.0, palette.fg_secondary))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg_primary))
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
                                    .px_2p5()
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(rgb(palette.border_input))
                                    .bg(rgb(palette.bg_card))
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.fg_secondary))
                                    .cursor_pointer()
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
                                    .px_2p5()
                                    .py(px(5.0))
                                    .rounded(px(7.0))
                                    .bg(rgb(palette.primary))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.primary_fg))
                                    .flex()
                                    .items_center()
                                    .gap_1()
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
            );

            if let Some(status) = &self.state.worktree_status {
                wt_section = wt_section.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(rgb(palette.success_border))
                        .bg(rgb(palette.success_bg))
                        .text_size(px(12.0))
                        .text_color(rgb(palette.success_fg))
                        .child(status.clone()),
                );
            }

            if worktrees.is_empty() {
                wt_section = wt_section.child(
                    div()
                        .p_3()
                        .rounded(px(9.0))
                        .border_1()
                        .border_color(rgb(palette.border_card))
                        .bg(rgb(palette.bg_card))
                        .text_size(px(12.0))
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

                    wt_section = wt_section.child(
                        div()
                            .id(format!("worktree-row-{idx}"))
                            .px_3()
                            .py_2p5()
                            .rounded(px(9.0))
                            .border_1()
                            .border_color(rgb(palette.border_card))
                            .bg(rgb(palette.bg_card))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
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
                                                        .text_size(px(10.0))
                                                        .text_color(rgb(palette.fg_muted))
                                                        .child("main"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.0))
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
                                        .px_2p5()
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(rgb(palette.error_border))
                                        .bg(rgb(palette.error_bg))
                                        .text_size(px(11.5))
                                        .text_color(rgb(palette.error_fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _ev, _w, cx| {
                                            this.remove_worktree(
                                                wt_cwd.clone(),
                                                wt_path.clone(),
                                                true,
                                                cx,
                                            );
                                        }))
                                        .child(p06.remove_worktree),
                                )
                            }),
                    );
                }
            }
        }

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg_secondary))
                    .child(p06.projects),
            )
            .child(projects_list)
            .child(wt_section)
            .into_any_element()
    }
}
