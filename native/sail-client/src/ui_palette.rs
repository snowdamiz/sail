//! Command Palette modal (`Cmd/Ctrl+K`) matching Electron Sail's `CommandDialogPopup`,
//! `CommandInput`, `CommandList`, `CommandItem`, `CommandShortcut`, and `CommandFooter`.

use gpui::{
    AnyElement, BoxShadow, Context, FontWeight, Role, div, point, prelude::*, px, rgb, rgba,
};

use crate::icons::{
    ICON_ARROW_DOWN, ICON_ARROW_UP, ICON_FOLDER, ICON_GIT_FORK, ICON_GLOBE, ICON_KEYBOARD,
    ICON_MESSAGE_SQUARE, ICON_SEARCH, ICON_SETTINGS_2, ICON_X, icon,
};
use crate::palette::{PaletteCategory, PaletteItemAction};
use crate::state::{ActiveModal, SettingsSection};
use crate::theme::ThemePalette;
use crate::ui::ChatApp;

fn category_icon(category: PaletteCategory) -> &'static str {
    match category {
        PaletteCategory::Project => ICON_FOLDER,
        PaletteCategory::Thread => ICON_MESSAGE_SQUARE,
        PaletteCategory::Worktree => ICON_GIT_FORK,
        PaletteCategory::Environment => ICON_GLOBE,
        PaletteCategory::Command => ICON_KEYBOARD,
        PaletteCategory::Setting => ICON_SETTINGS_2,
    }
}

fn category_label(category: PaletteCategory, locale: crate::i18n::Locale) -> &'static str {
    let p = locale.p06();
    match category {
        PaletteCategory::Project => p.projects,
        PaletteCategory::Thread => "Threads",
        PaletteCategory::Worktree => p.worktrees,
        PaletteCategory::Environment => p.environments,
        PaletteCategory::Command => "Actions",
        PaletteCategory::Setting => p.settings,
    }
}

/// Exact Electron `<Kbd>` chip (`h-5 min-w-5 rounded px-1 bg-foreground/[0.07] text-xs font-medium text-muted-foreground`).
fn kbd_chip(content: AnyElement, palette: ThemePalette) -> AnyElement {
    let kbd_bg = if palette.is_dark {
        rgba(0xffffff12)
    } else {
        rgba(0x18181b12)
    };
    div()
        .h(px(20.0))
        .min_w(px(20.0))
        .px(px(5.0))
        .rounded(px(4.0))
        .bg(kbd_bg)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg_muted))
        .child(content)
        .into_any_element()
}

fn kbd_text(text: &'static str, palette: ThemePalette) -> AnyElement {
    kbd_chip(div().child(text).into_any_element(), palette)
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

        // Exact Electron `DIALOG_BACKDROP_CLASS` (`bg-background/64` dark, `bg-background/60` light)
        let backdrop_bg = if palette.is_dark {
            rgba(0x000000a3)
        } else {
            rgba(0xfcfcfc99)
        };
        let highlight_bg = if palette.is_dark {
            rgba(0xffffff17)
        } else {
            rgba(0x18181b14)
        };
        let hover_bg = if palette.is_dark {
            rgba(0xffffff0f)
        } else {
            rgba(0x18181b0c)
        };

        let mut list = div()
            .id("command-palette-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap(px(1.0));

        if results.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_8()
                    .text_center()
                    .text_size(px(13.5))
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
                            .pt(px(if idx == 0 { 4.0 } else { 10.0 }))
                            .pb(px(4.0))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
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
                    .min_h(px(34.0))
                    .px_2p5()
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .cursor_pointer()
                    .when(is_selected, |d| d.bg(highlight_bg))
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        this.execute_palette_action(action.clone(), window, cx);
                    }))
                    .child(icon(
                        cat_icon,
                        15.0,
                        if is_selected {
                            palette.fg_primary
                        } else {
                            palette.fg_sidebar_icon
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(palette.fg_primary))
                                    .child(title),
                            )
                            .when_some(subtitle, |d, sub| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.0))
                                        .text_color(rgb(palette.fg_muted))
                                        .child(sub),
                                )
                            }),
                    );

                // Exact Electron `CommandShortcut`: plain right-aligned muted label (no pill border)
                if let Some(sc) = shortcut {
                    row = row.child(
                        div()
                            .ml_auto()
                            .pl_2()
                            .flex_shrink_0()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg_secondary_label))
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
            .bg(backdrop_bg)
            .flex()
            .justify_center()
            .items_start()
            .pt(px(78.0))
            .px_4()
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.close_modal_and_restore_focus(window, cx);
            }))
            .child(
                // Exact Electron `CommandDialogPopup`: max-w-xl (576px), max-h-105 (420px), rounded-2xl, border, dialog-glass
                div()
                    .id("command-palette-modal")
                    .w(px(576.0))
                    .max_w_full()
                    .max_h(px(420.0))
                    .rounded(px(16.0))
                    .border_1()
                    .border_color(rgb(palette.border_card))
                    .bg(rgb(if palette.is_dark {
                        0x0b0b0c
                    } else {
                        palette.bg_popover
                    }))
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
                        // Exact Electron `CommandInput`: borderless search row, SearchIcon, optional Clear only when non-empty, NO close X button
                        div()
                            .h(px(48.0))
                            .px_3p5()
                            .border_b_1()
                            .border_color(rgb(palette.border_subtle))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(icon(ICON_SEARCH, 16.0, palette.fg_sidebar_icon))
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
                                        .size(px(22.0))
                                        .rounded(px(5.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(hover_bg))
                                        .on_click(cx.listener(|this, _ev, _w, cx| {
                                            this.state.set_palette_query(String::new());
                                            this.publish_dom_state();
                                            cx.notify();
                                        }))
                                        .child(icon(ICON_X, 13.0, palette.fg_muted)),
                                )
                            }),
                    )
                    .child(list)
                    .child(
                        // Exact Electron `CommandFooter`: border-t, bg-card, px-4 py-2.5, KbdGroup icon chips
                        div()
                            .px_4()
                            .py_2p5()
                            .border_t_1()
                            .border_color(rgb(palette.border_subtle))
                            .bg(rgb(if palette.is_dark {
                                0x090909
                            } else {
                                palette.bg_card
                            }))
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_size(px(12.0))
                            .text_color(rgb(palette.fg_muted))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(kbd_chip(
                                        icon(ICON_ARROW_UP, 12.0, palette.fg_muted)
                                            .into_any_element(),
                                        palette,
                                    ))
                                    .child(kbd_chip(
                                        icon(ICON_ARROW_DOWN, 12.0, palette.fg_muted)
                                            .into_any_element(),
                                        palette,
                                    ))
                                    .child(div().ml(px(2.0)).child("Navigate")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(kbd_text("Enter", palette))
                                    .child(div().ml(px(2.0)).child("Open")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(kbd_text("Esc", palette))
                                    .child(div().ml(px(2.0)).child(p06.close)),
                            ),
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
                self.open_settings_section(SettingsSection::Worktrees, cx);
            }
            PaletteItemAction::SwitchEnvironment { environment_id } => {
                self.switch_to_environment(&environment_id, cx);
            }
            PaletteItemAction::RunCommand { command_id } => {
                self.run_named_command(&command_id, window, cx);
            }
            PaletteItemAction::OpenSettingsSection { section } => {
                self.state
                    .open_modal(ActiveModal::Settings(SettingsSection::parse(&section)));
            }
        }
        self.publish_dom_state();
        cx.notify();
    }
}
