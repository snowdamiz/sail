//! Command Palette modal (`Cmd/Ctrl+K`) matching Sail's baseline ranking, focus, and keyboard navigation.

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, Role, div, point, prelude::*, px, rgb, rgba,
};

use crate::icons::{
    ICON_FOLDER, ICON_GIT_FORK, ICON_GLOBE, ICON_KEYBOARD, ICON_MESSAGE_SQUARE, ICON_SEARCH,
    ICON_SETTINGS, ICON_X, icon,
};
use crate::palette::{PaletteCategory, PaletteItemAction};
use crate::theme::ThemePalette;
use crate::ui::ChatApp;

fn category_icon(category: PaletteCategory) -> &'static str {
    match category {
        PaletteCategory::Project => ICON_FOLDER,
        PaletteCategory::Thread => ICON_MESSAGE_SQUARE,
        PaletteCategory::Worktree => ICON_GIT_FORK,
        PaletteCategory::Environment => ICON_GLOBE,
        PaletteCategory::Command => ICON_KEYBOARD,
        PaletteCategory::Setting => ICON_SETTINGS,
    }
}

fn category_label(category: PaletteCategory, locale: crate::i18n::Locale) -> &'static str {
    let p = locale.p06();
    match category {
        PaletteCategory::Project => p.projects,
        PaletteCategory::Thread => "Threads",
        PaletteCategory::Worktree => p.worktrees,
        PaletteCategory::Environment => p.environments,
        PaletteCategory::Command => p.command_palette,
        PaletteCategory::Setting => p.settings,
    }
}

impl ChatApp {
    pub(crate) fn render_command_palette_modal(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p06 = self.state.locale.p06();
        let query = self.state.palette_query.clone();
        let selected_idx = self.state.palette_selected_index;
        let results = self.state.palette_results.clone();

        let mut list = div()
            .id("command-palette-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap(px(2.0));

        if results.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_6()
                    .text_center()
                    .text_size(px(13.0))
                    .text_color(rgb(palette.fg_muted))
                    .child(p06.palette_empty),
            );
        } else {
            let mut last_category: Option<PaletteCategory> = None;
            for (idx, item) in results.iter().enumerate() {
                if last_category != Some(item.candidate.category) {
                    last_category = Some(item.candidate.category);
                    list = list.child(
                        div()
                            .px_2p5()
                            .pt(px(if idx == 0 { 2.0 } else { 8.0 }))
                            .pb(px(3.0))
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg_muted))
                            .child(category_label(item.candidate.category, self.state.locale)),
                    );
                }

                let is_selected = idx == selected_idx;
                let action = item.candidate.action.clone();
                let title = item.candidate.title.clone();
                let subtitle = item.candidate.subtitle.clone();
                let shortcut = item.candidate.shortcut.clone();
                let cat_icon = category_icon(item.candidate.category);
                let row_id = format!("palette-row-{idx}");

                let mut row = div()
                    .id(row_id)
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .w_full()
                    .px_2p5()
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .cursor_pointer()
                    .bg(rgb(if is_selected {
                        palette.bg_row_selected
                    } else {
                        palette.bg_popover
                    }))
                    .border_1()
                    .border_color(rgb(if is_selected {
                        palette.border_strong
                    } else {
                        palette.bg_popover
                    }))
                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        this.execute_palette_action(action.clone(), window, cx);
                    }))
                    .child(icon(
                        cat_icon,
                        14.0,
                        if is_selected {
                            palette.fg_primary
                        } else {
                            palette.fg_muted
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.0))
                                    .font_weight(if is_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(palette.fg_primary))
                                    .child(title),
                            )
                            .when_some(subtitle, |d, sub| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg_muted))
                                        .child(sub),
                                )
                            }),
                    );

                if let Some(sc) = shortcut {
                    row = row.child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .border_1()
                            .border_color(rgb(palette.border_input))
                            .bg(rgb(palette.bg_chip))
                            .text_size(px(10.5))
                            .text_color(rgb(palette.fg_secondary))
                            .child(sc),
                    );
                }

                list = list.child(row);
            }
        }

        div()
            .id("command-palette-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x0000008c))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(84.0))
            .px_4()
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.close_modal_and_restore_focus(window, cx);
            }))
            .child(
                div()
                    .id("command-palette-modal")
                    .w(px(580.0))
                    .max_w_full()
                    .max_h(px(480.0))
                    .rounded(px(14.0))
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
                        // Search header
                        div()
                            .h(px(46.0))
                            .px_3p5()
                            .border_b_1()
                            .border_color(rgb(palette.border_subtle))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(icon(ICON_SEARCH, 15.0, palette.fg_muted))
                            .child(
                                div()
                                    .id("command-palette-query")
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(14.0))
                                    .text_color(rgb(if query.is_empty() {
                                        palette.fg_muted
                                    } else {
                                        palette.fg_primary
                                    }))
                                    .child(if query.is_empty() {
                                        p06.palette_placeholder.to_owned()
                                    } else {
                                        format!("{query}│")
                                    }),
                            )
                            .when(!query.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("command-palette-clear")
                                        .role(Role::Button)
                                        .aria_label("Clear query")
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded(px(5.0))
                                        .text_size(px(11.0))
                                        .text_color(rgb(palette.fg_muted))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                        .on_click(cx.listener(|this, _ev, _w, cx| {
                                            this.state.set_palette_query(String::new());
                                            this.publish_dom_state();
                                            cx.notify();
                                        }))
                                        .child(self.state.locale.strings().clear_selection),
                                )
                            })
                            .child(
                                div()
                                    .id("command-palette-close")
                                    .role(Role::Button)
                                    .aria_label(p06.close)
                                    .size(px(26.0))
                                    .rounded(px(6.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.bg_row_hover)))
                                    .on_click(cx.listener(|this, _ev, window, cx| {
                                        this.close_modal_and_restore_focus(window, cx);
                                    }))
                                    .child(icon(ICON_X, 14.0, palette.fg_muted)),
                            ),
                    )
                    .child(list)
                    .child(
                        div()
                            .h(px(32.0))
                            .px_3p5()
                            .border_t_1()
                            .border_color(rgb(palette.border_subtle))
                            .bg(rgb(palette.bg_card))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg_muted))
                            .child(format!("{} · {}", p06.command_palette, results.len()))
                            .child("↑↓ Navigate  ·  ↵ Open  ·  Esc Close"),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn execute_palette_action(
        &mut self,
        action: PaletteItemAction,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.state.close_modal();
        match action {
            PaletteItemAction::OpenProject { project_id } => {
                self.open_project_by_id(project_id, window, cx);
            }
            PaletteItemAction::OpenThread { thread_id } => {
                self.select_thread_by_id(thread_id, window, cx);
            }
            PaletteItemAction::OpenWorktree { project_id, path } => {
                self.state.selected_project_id = Some(project_id);
                self.state.status_toast = Some(format!("Worktree: {path}"));
                self.state.open_modal(crate::state::ActiveModal::Projects);
            }
            PaletteItemAction::SwitchEnvironment { environment_id } => {
                self.switch_to_environment(&environment_id, cx);
            }
            PaletteItemAction::RunCommand { command_id } => {
                self.run_named_command(&command_id, window, cx);
            }
            PaletteItemAction::OpenSettingsSection { section } => {
                self.state.open_modal(crate::state::ActiveModal::Settings(
                    crate::state::SettingsSection::parse(&section),
                ));
            }
        }
        self.publish_dom_state();
        cx.notify();
    }
}
