use gpui::{
    AnyElement, ContentMask, Context, FontWeight, HighlightStyle, MouseButton, PathBuilder, Role,
    SharedString, StyledText, Window, WindowControlArea, canvas, div, point, prelude::*, px, rgb,
};
use std::{cell::Cell, rc::Rc};

use crate::diff_panel::{
    RecordedDiff, RecordedDiffBlock, RecordedDiffBody, RecordedDiffLayout, RecordedDiffTarget,
    RecordedPatchFile, ThreadScope, diff_line_text, recorded_diff_blocks, recorded_diff_stats,
    workspace_relative_label,
};
use crate::icons::{
    ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT, ICON_CHEVRONS_DOWN_UP, ICON_CHEVRONS_UP_DOWN,
    ICON_COLUMNS_2, ICON_FILE_DIFF, ICON_FOLDER, ICON_FOLDER_TREE, ICON_MAXIMIZE_2,
    ICON_MINIMIZE_2, ICON_PANEL_BOTTOM, ICON_PANEL_RIGHT, ICON_PILCROW, ICON_ROWS_3,
    ICON_WRAP_TEXT, icon,
};
use crate::markdown::{DiffLine, DiffLineKind, SyntaxKind, highlight_code_line};
use crate::theme::ThemePalette;
use crate::ui::{ChatApp, handle_titlebar_mouse_down, workspace_header_left};
use crate::ui_cards::MONO_FONT;
use crate::wire::TurnItem;

impl ChatApp {
    fn recorded_diff_scope(&self) -> Option<ThreadScope> {
        if !self.experimental_recorded_diff_enabled()
            || !self.state.session.can_read()
            || self.state.workspace_view != crate::state::WorkspaceView::Chat
        {
            return None;
        }
        Some(ThreadScope {
            environment_id: self.state.environment.environment_id.clone()?,
            thread_id: self.state.selected_thread_id.clone()?,
        })
    }

    pub(crate) fn recorded_diff_target_for(&self, item_id: &str) -> Option<RecordedDiffTarget> {
        let scope = self.recorded_diff_scope()?;
        let projection = self.state.thread.as_ref()?.projection.as_ref()?;
        let row = projection.visible_turn_items.iter().find(|row| {
            row.item.id == item_id
                && row.source_thread_id == scope.thread_id
                && row.item.item_type == "file_change"
        })?;
        Some(RecordedDiffTarget {
            scope,
            item_id: row.source_item_id.clone(),
        })
    }

    pub(crate) fn recorded_diff(&self) -> Option<&TurnItem> {
        let scope = self.recorded_diff_scope()?;
        self.recorded_diff_target
            .as_ref()?
            .item(&scope, self.state.thread.as_ref()?.projection.as_ref()?)
    }

    pub(crate) fn open_recorded_diff(
        &mut self,
        target: RecordedDiffTarget,
        cx: &mut Context<Self>,
    ) {
        let Some(scope) = self.recorded_diff_scope() else {
            return;
        };
        if self
            .state
            .thread
            .as_ref()
            .and_then(|thread| thread.projection.as_ref())
            .and_then(|projection| target.item(&scope, projection))
            .is_none()
        {
            return;
        }
        let item_id = target.item_id.clone();
        self.recorded_diff_target = Some(target);
        self.recorded_diff_expanded.clear();
        self.recorded_diff_error = None;
        self.recorded_diff_scope_menu = false;
        self.recorded_diff_maximized = false;
        if self.state.connection.is_live() {
            self.request_turn_item_load(item_id, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_recorded_diff(
        &self,
        window: &Window,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = self.recorded_diff()?;
        let sidebar_control_in_header =
            self.recorded_diff_maximized && self.state.sidebar_collapsed;
        let diff = RecordedDiff::from_item(item)?;
        let messages = self.state.locale.recorded_diff();
        let loading = self
            .recorded_diff_target
            .as_ref()
            .is_some_and(|target| self.state.loading_turn_items.contains(&target.item_id));
        let mut body = div()
            .id("recorded-diff-content")
            .min_h_0()
            .min_w_0()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.recorded_diff_scroll)
            .flex()
            .flex_col();
        let patches = match &diff.body {
            RecordedDiffBody::Patch(files) => files
                .iter()
                .map(|file| {
                    (
                        file,
                        recorded_diff_blocks(&file.lines, self.recorded_diff_ignore_whitespace),
                    )
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let (calculated_additions, calculated_deletions) = patches
            .iter()
            .map(|(_, blocks)| recorded_diff_stats(blocks))
            .fold((0, 0), |(add, del), (a, d)| (add + a, del + d));
        let additions = if diff.truncated && !self.recorded_diff_ignore_whitespace {
            item.additions.unwrap_or(calculated_additions as u64)
        } else {
            calculated_additions as u64
        };
        let deletions = if diff.truncated && !self.recorded_diff_ignore_whitespace {
            item.deletions.unwrap_or(calculated_deletions as u64)
        } else {
            calculated_deletions as u64
        };
        let file_count = patches.len();
        let all_collapsed =
            !(0..file_count).any(|index| self.recorded_diff_expanded.contains(&index));
        if diff.truncated {
            body = body.child(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .text_color(rgb(palette.fg_muted))
                    .child(messages.truncated),
            );
        }
        if loading && matches!(diff.body, RecordedDiffBody::Unavailable) {
            body = body.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(rgb(palette.fg_muted))
                    .child(messages.loading),
            );
        } else if let Some(error) = &self.recorded_diff_error
            && matches!(diff.body, RecordedDiffBody::Unavailable)
        {
            body = body.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(rgb(palette.fg_muted))
                    .child(error.clone()),
            );
        } else {
            match &diff.body {
                RecordedDiffBody::Patch(_) => {
                    for (index, (file, blocks)) in patches.iter().enumerate() {
                        body = body.child(
                            self.render_recorded_patch_file(index, file, blocks, palette, cx),
                        );
                    }
                }
                RecordedDiffBody::Content { before, after } => {
                    body = body.child(
                        div()
                            .px_3()
                            .py_2()
                            .text_size(px(12.))
                            .text_color(rgb(palette.fg_muted))
                            .child(messages.content_without_diff),
                    );
                    for (label, text) in [
                        (messages.before, before.as_ref()),
                        (messages.after, after.as_ref()),
                    ] {
                        if let Some(text) = text {
                            body = body.child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(palette.fg_muted))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_size(px(12.))
                                            .p_3()
                                            .rounded_md()
                                            .bg(rgb(palette.bg_code))
                                            .child(text.clone()),
                                    ),
                            );
                        }
                    }
                }
                RecordedDiffBody::Unavailable => {
                    body = body.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.))
                            .text_color(rgb(palette.fg_muted))
                            .child(messages.no_patch),
                    );
                }
            }
        }
        let viewport_width = window.viewport_size().width.as_f32();
        let workspace_width = viewport_width
            - if self.state.sidebar_collapsed {
                0.
            } else {
                256.
            };
        let max_width = (viewport_width * 0.7)
            .floor()
            .min(workspace_width.floor() - 360.)
            .max(360.);
        let width = if self.recorded_diff_maximized {
            workspace_width.max(0.)
        } else {
            540_f32.min(max_width).min(workspace_width.max(0.))
        };
        let scope_bg = if palette.is_dark {
            0x080808
        } else {
            palette.bg_row_hover
        };
        let control_bg = if palette.is_dark {
            0x0a0a0a
        } else {
            palette.bg_row_hover
        };
        let selected_bg = if palette.is_dark {
            0x1e1e1e
        } else {
            palette.bg_code
        };
        let add_fg = if palette.is_dark {
            0x07c480
        } else {
            palette.diff_add_fg
        };
        let del_fg = if palette.is_dark {
            0xff6467
        } else {
            palette.diff_del_fg
        };
        let mut body_row = div().flex().min_h_0().min_w_0().flex_1().child(body);
        if self.recorded_diff_file_tree && file_count > 0 {
            let paths = patches
                .iter()
                .enumerate()
                .map(|(index, (file, _))| {
                    (
                        index,
                        workspace_relative_label(&file.path, self.state.active_thread_cwd()),
                    )
                })
                .collect::<Vec<_>>();
            body_row = body_row.child(self.render_recorded_file_tree(
                &paths,
                usize::from(diff.truncated),
                (width * 0.4).clamp(120., 320.),
                palette,
                cx,
            ));
        }
        Some(
            div()
                .id("recorded-diff-panel")
                .relative()
                .w(px(width))
                .h_full()
                .flex_shrink_0()
                .min_w_0()
                .flex()
                .flex_col()
                .when(!self.recorded_diff_maximized, |panel| {
                    panel.border_l_1().border_color(rgb(palette.border_subtle))
                })
                .bg(rgb(palette.bg_canvas))
                .child(
                    div()
                        .h(px(52.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pl(if sidebar_control_in_header {
                            workspace_header_left(window, true)
                        } else {
                            px(8.)
                        })
                        .pr_3()
                        .window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, move |event, window, _| {
                            handle_titlebar_mouse_down(event, window, sidebar_control_in_header);
                        })
                        .child(
                            div()
                                .h(px(24.))
                                .rounded_md()
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_1()
                                .bg(rgb(control_bg))
                                .text_size(px(12.))
                                .child(icon(ICON_FILE_DIFF, 12., palette.fg_primary))
                                .child(messages.diff),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(recorded_toolbar_button(
                                    (
                                        "recorded-diff-maximize",
                                        if self.recorded_diff_maximized {
                                            messages.restore
                                        } else {
                                            messages.maximize
                                        },
                                        if self.recorded_diff_maximized {
                                            ICON_MINIMIZE_2
                                        } else {
                                            ICON_MAXIMIZE_2
                                        },
                                    ),
                                    (28., 28., 16.),
                                    self.recorded_diff_maximized.then_some(control_bg),
                                    palette,
                                    cx,
                                    |this, cx| {
                                        this.recorded_diff_maximized =
                                            !this.recorded_diff_maximized;
                                        cx.notify();
                                    },
                                ))
                                .child(
                                    div()
                                        .id("recorded-diff-terminal")
                                        .role(Role::Button)
                                        .aria_label(messages.toggle_terminal)
                                        .w(px(28.))
                                        .h(px(28.))
                                        .rounded_md()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|style| style.bg(rgb(palette.bg_row_hover)))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_incumbent(Some("terminal"), cx);
                                        }))
                                        .child(icon(ICON_PANEL_BOTTOM, 16., palette.fg_muted)),
                                )
                                .child(
                                    div()
                                        .id("close-recorded-diff")
                                        .role(Role::Button)
                                        .aria_label(messages.toggle_right_panel)
                                        .w(px(28.))
                                        .h(px(28.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .hover(|style| style.bg(rgb(palette.bg_row_hover)))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.recorded_diff_target = None;
                                            this.recorded_diff_maximized = false;
                                            this.recorded_diff_scope_menu = false;
                                            cx.notify();
                                        }))
                                        .bg(rgb(control_bg))
                                        .child(icon(ICON_PANEL_RIGHT, 16., palette.fg_muted)),
                                ),
                        ),
                )
                .child(
                    div()
                        .h(px(28.))
                        .mb_3()
                        .flex_shrink_0()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .border_b_1()
                        .border_color(rgb(palette.bg_canvas))
                        .child(
                            div()
                                .id("recorded-diff-scope")
                                .role(Role::Button)
                                .aria_label(
                                    messages.scope_label.replace("{scope}", messages.tool_call),
                                )
                                .h(px(24.))
                                .rounded(px(8.))
                                .px_2()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .flex_shrink_0()
                                .cursor_pointer()
                                .bg(rgb(scope_bg))
                                .text_size(px(12.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.recorded_diff_scope_menu = !this.recorded_diff_scope_menu;
                                    cx.notify();
                                }))
                                .child(messages.tool_call)
                                .child(icon(ICON_CHEVRON_DOWN, 14., palette.fg_muted)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .when(file_count > 0, |row| {
                                    row.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .mr_1()
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.))
                                            .child(
                                                div()
                                                    .text_color(rgb(add_fg))
                                                    .child(format!("+{additions}")),
                                            )
                                            .child(
                                                div()
                                                    .text_color(rgb(del_fg))
                                                    .child(format!("-{deletions}")),
                                            ),
                                    )
                                    .child(
                                        recorded_toolbar_button(
                                            (
                                                "recorded-diff-collapse-all",
                                                if all_collapsed {
                                                    messages.expand_all
                                                } else {
                                                    messages.collapse_all
                                                },
                                                if all_collapsed {
                                                    ICON_CHEVRONS_UP_DOWN
                                                } else {
                                                    ICON_CHEVRONS_DOWN_UP
                                                },
                                            ),
                                            (28., 28., 14.),
                                            None,
                                            palette,
                                            cx,
                                            move |this, cx| {
                                                if all_collapsed {
                                                    this.recorded_diff_expanded
                                                        .extend(0..file_count);
                                                } else {
                                                    this.recorded_diff_expanded.clear();
                                                }
                                                cx.notify();
                                            },
                                        ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .p(px(2.))
                                        .rounded(px(8.))
                                        .bg(rgb(if palette.is_dark {
                                            0x0b0b0b
                                        } else {
                                            control_bg
                                        }))
                                        .child(recorded_toolbar_button(
                                            (
                                                "recorded-diff-stacked",
                                                messages.stacked,
                                                ICON_ROWS_3,
                                            ),
                                            (32., 24., 14.),
                                            (self.recorded_diff_layout
                                                == RecordedDiffLayout::Stacked)
                                                .then_some(selected_bg),
                                            palette,
                                            cx,
                                            |this, cx| {
                                                this.recorded_diff_layout =
                                                    RecordedDiffLayout::Stacked;
                                                cx.notify();
                                            },
                                        ))
                                        .child(recorded_toolbar_button(
                                            ("recorded-diff-split", messages.split, ICON_COLUMNS_2),
                                            (32., 24., 14.),
                                            (self.recorded_diff_layout
                                                == RecordedDiffLayout::Split)
                                                .then_some(selected_bg),
                                            palette,
                                            cx,
                                            |this, cx| {
                                                this.recorded_diff_layout =
                                                    RecordedDiffLayout::Split;
                                                cx.notify();
                                            },
                                        )),
                                )
                                .child(recorded_toolbar_button(
                                    (
                                        "recorded-diff-wrap",
                                        if self.recorded_diff_wrap {
                                            messages.disable_wrap
                                        } else {
                                            messages.enable_wrap
                                        },
                                        ICON_WRAP_TEXT,
                                    ),
                                    (28., 28., 14.),
                                    self.recorded_diff_wrap.then_some(control_bg),
                                    palette,
                                    cx,
                                    |this, cx| {
                                        this.recorded_diff_wrap = !this.recorded_diff_wrap;
                                        cx.notify();
                                    },
                                ))
                                .child(recorded_toolbar_button(
                                    (
                                        "recorded-diff-whitespace",
                                        if self.recorded_diff_ignore_whitespace {
                                            messages.show_whitespace
                                        } else {
                                            messages.hide_whitespace
                                        },
                                        ICON_PILCROW,
                                    ),
                                    (28., 28., 14.),
                                    self.recorded_diff_ignore_whitespace.then_some(control_bg),
                                    palette,
                                    cx,
                                    |this, cx| {
                                        this.recorded_diff_ignore_whitespace =
                                            !this.recorded_diff_ignore_whitespace;
                                        cx.notify();
                                    },
                                ))
                                .when(file_count > 0, |row| {
                                    row.child(recorded_toolbar_button(
                                        (
                                            "recorded-diff-tree",
                                            if self.recorded_diff_file_tree {
                                                messages.hide_tree
                                            } else {
                                                messages.show_tree
                                            },
                                            ICON_FOLDER_TREE,
                                        ),
                                        (28., 28., 14.),
                                        self.recorded_diff_file_tree.then_some(control_bg),
                                        palette,
                                        cx,
                                        |this, cx| {
                                            this.recorded_diff_file_tree =
                                                !this.recorded_diff_file_tree;
                                            cx.notify();
                                        },
                                    ))
                                }),
                        ),
                )
                .child(body_row)
                .when(self.recorded_diff_scope_menu, |panel| {
                    panel.child(
                        div()
                            .id("recorded-diff-scope-menu")
                            .occlude()
                            .absolute()
                            .top(px(80.))
                            .left_2()
                            .w(px(180.))
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(palette.border_subtle))
                            .bg(rgb(palette.bg_code))
                            .p_1()
                            .flex()
                            .flex_col()
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.recorded_diff_scope_menu = false;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .id("recorded-diff-scope-tool-call")
                                    .role(Role::Button)
                                    .aria_label(messages.tool_call)
                                    .h(px(28.))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .hover(|s| s.bg(rgb(palette.bg_row_hover)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.recorded_diff_scope_menu = false;
                                        cx.notify();
                                    }))
                                    .child(messages.tool_call),
                            )
                            .child(
                                div()
                                    .id("recorded-diff-scope-changes")
                                    .role(Role::Button)
                                    .aria_label(messages.changes)
                                    .h(px(28.))
                                    .px_2()
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .hover(|s| s.bg(rgb(palette.bg_row_hover)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.recorded_diff_scope_menu = false;
                                        this.open_incumbent(Some("diff"), cx);
                                    }))
                                    .child(messages.changes),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_recorded_patch_file(
        &self,
        index: usize,
        file: &RecordedPatchFile,
        blocks: &[RecordedDiffBlock<'_>],
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = !self.recorded_diff_expanded.contains(&index);
        let label = workspace_relative_label(&file.path, self.state.active_thread_cwd());
        let messages = self.state.locale.recorded_diff();
        let (additions, deletions) = recorded_diff_stats(blocks);
        let mut element = div().flex().flex_col().min_w_0().child(
            div()
                .id(("recorded-diff-file", index))
                .role(Role::Button)
                .aria_label(
                    if collapsed {
                        messages.expand_file
                    } else {
                        messages.collapse_file
                    }
                    .replace("{path}", &label),
                )
                .h(px(32.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(palette.bg_row_hover)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.recorded_diff_expanded.insert(index) {
                        this.recorded_diff_expanded.remove(&index);
                    }
                    cx.notify();
                }))
                .child(icon(
                    if collapsed {
                        ICON_CHEVRON_RIGHT
                    } else {
                        ICON_CHEVRON_DOWN
                    },
                    14.,
                    palette.fg_muted,
                ))
                .child(
                    div()
                        .size(px(16.))
                        .flex_shrink_0()
                        .rounded(px(5.))
                        .border_2()
                        .border_color(rgb(0x397ab5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().size(px(6.)).rounded_full().bg(rgb(0x397ab5))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.))
                        .child(label),
                )
                .when(additions > 0, |row| {
                    row.child(
                        div()
                            .font_family(MONO_FONT)
                            .text_size(px(12.))
                            .text_color(rgb(if palette.is_dark {
                                0x07c480
                            } else {
                                palette.diff_add_fg
                            }))
                            .child(format!("+{additions}")),
                    )
                })
                .when(deletions > 0, |row| {
                    row.child(
                        div()
                            .font_family(MONO_FONT)
                            .text_size(px(12.))
                            .text_color(rgb(if palette.is_dark {
                                0xff6467
                            } else {
                                palette.diff_del_fg
                            }))
                            .child(format!("-{deletions}")),
                    )
                }),
        );
        if !collapsed {
            let digits = file
                .lines
                .iter()
                .flat_map(|line| [line.old_line, line.new_line])
                .flatten()
                .max()
                .unwrap_or(1)
                .to_string()
                .len();
            let gutter_width = (digits as f32 + 3.) * 7.82666 + 2.;
            let lang = file
                .path
                .rsplit_once('.')
                .map_or("", |(_, extension)| extension);
            let split = self.recorded_diff_layout == RecordedDiffLayout::Split;
            let wrap = self.recorded_diff_wrap;
            let long_width = (file
                .lines
                .iter()
                .map(|line| {
                    diff_line_text(line)
                        .chars()
                        .map(|ch| if ch == '\t' { 4 } else { 1 })
                        .sum::<usize>()
                })
                .max()
                .unwrap_or(1) as f32
                * 7.82666
                + gutter_width
                + 16.)
                * if split { 2. } else { 1. };
            let mut content = div()
                .id(("recorded-diff-lines", index))
                .min_w_0()
                .flex()
                .flex_col()
                .when(!wrap, |el| el.overflow_x_scroll());
            let mut rows = div()
                .flex()
                .flex_col()
                .w_full()
                .when(!wrap, |el| el.min_w(px(long_width)));
            let mut first_hunk = true;
            for block in blocks {
                match block {
                    RecordedDiffBlock::Header(line) => {
                        if line.kind == DiffLineKind::Metadata
                            && (line.text.starts_with("diff --git ")
                                || line.text.starts_with("index ")
                                || line.text.starts_with("--- ")
                                || line.text.starts_with("+++ "))
                        {
                            continue;
                        }
                        if line.kind == DiffLineKind::Hunk {
                            let omit_header = first_hunk && hunk_starts_file(&line.text);
                            first_hunk = false;
                            if omit_header {
                                continue;
                            }
                        }
                        rows = rows.child(render_line(
                            line,
                            line.kind,
                            None,
                            lang,
                            gutter_width,
                            wrap,
                            palette,
                        ));
                    }
                    RecordedDiffBlock::Context { old, new } => {
                        if split {
                            rows = rows.child(split_diff_row(
                                Some((old, DiffLineKind::Context, old.old_line)),
                                Some((new, DiffLineKind::Context, new.new_line)),
                                lang,
                                gutter_width,
                                wrap,
                                palette,
                                None,
                            ));
                        } else {
                            rows = rows.child(render_line(
                                new,
                                DiffLineKind::Context,
                                new.new_line.or(old.old_line),
                                lang,
                                gutter_width,
                                wrap,
                                palette,
                            ));
                        }
                    }
                    RecordedDiffBlock::Change { old, new } => {
                        if split {
                            let phases = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
                            for row in 0..old.len().max(new.len()) {
                                rows = rows.child(split_diff_row(
                                    old.get(row)
                                        .map(|line| (*line, DiffLineKind::Delete, line.old_line)),
                                    new.get(row)
                                        .map(|line| (*line, DiffLineKind::Add, line.new_line)),
                                    lang,
                                    gutter_width,
                                    wrap,
                                    palette,
                                    Some(&phases),
                                ));
                            }
                        } else {
                            for line in old {
                                rows = rows.child(render_line(
                                    line,
                                    DiffLineKind::Delete,
                                    line.old_line,
                                    lang,
                                    gutter_width,
                                    wrap,
                                    palette,
                                ));
                            }
                            for line in new {
                                rows = rows.child(render_line(
                                    line,
                                    DiffLineKind::Add,
                                    line.new_line,
                                    lang,
                                    gutter_width,
                                    wrap,
                                    palette,
                                ));
                            }
                        }
                    }
                }
            }
            content = content.child(rows);
            element = element.child(content);
        }
        element.into_any_element()
    }

    fn render_recorded_file_tree(
        &self,
        paths: &[(usize, String)],
        banner_offset: usize,
        width: f32,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut sorted = paths.iter().collect::<Vec<_>>();
        sorted.sort_by(|a, b| a.1.cmp(&b.1));
        let mut tree = div()
            .id("recorded-diff-file-tree")
            .w(px(width))
            .flex_shrink_0()
            .border_l_1()
            .border_color(rgb(palette.border_subtle))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py_2();
        let mut previous: Vec<&str> = Vec::new();
        for (index, path) in sorted {
            let parts = path
                .split('/')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>();
            let Some((file, folders)) = parts.split_last() else {
                continue;
            };
            let common = folders
                .iter()
                .zip(&previous)
                .take_while(|(a, b)| a == b)
                .count();
            for (depth, folder) in folders.iter().enumerate().skip(common) {
                tree = tree.child(
                    div()
                        .h(px(26.))
                        .pl(px(8. + depth as f32 * 12.))
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(12.))
                        .child(icon(ICON_FOLDER, 14., palette.fg_muted))
                        .child((*folder).to_owned()),
                );
            }
            previous = folders.to_vec();
            let index = *index;
            tree = tree.child(
                div()
                    .id(("recorded-diff-tree-file", index))
                    .role(Role::Button)
                    .aria_label(path.clone())
                    .h(px(26.))
                    .pl(px(8. + folders.len() as f32 * 12.))
                    .pr_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.bg_row_hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.recorded_diff_expanded.insert(index);
                        this.recorded_diff_scroll
                            .scroll_to_top_of_item(index + banner_offset);
                        cx.notify();
                    }))
                    .child(icon(ICON_FILE_DIFF, 14., palette.fg_muted))
                    .child(div().min_w_0().truncate().child((*file).to_owned())),
            );
        }
        tree.into_any_element()
    }
}

fn recorded_toolbar_button(
    (id, label, path): (&'static str, &'static str, &'static str),
    (width, height, icon_size): (f32, f32, f32),
    active: Option<u32>,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
    action: impl Fn(&mut ChatApp, &mut Context<ChatApp>) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(if height == 24. { 6. } else { 8. }))
        .cursor_pointer()
        .when_some(active, |el, bg| el.bg(rgb(bg)))
        .hover(|style| style.bg(rgb(palette.bg_row_hover)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
        .child(icon(
            path,
            icon_size,
            if active.is_some() {
                palette.fg_primary
            } else {
                palette.fg_muted
            },
        ))
        .into_any_element()
}

fn hunk_starts_file(text: &str) -> bool {
    let mut parts = text.split_whitespace();
    let header = parts.next();
    let start = |range: Option<&str>, prefix| {
        range
            .and_then(|r| r.strip_prefix(prefix))
            .and_then(|r| r.split(',').next())
            .and_then(|r| r.parse::<u64>().ok())
    };
    let old = start(parts.next(), '-');
    let new = start(parts.next(), '+');
    header == Some("@@")
        && old.is_some_and(|n| n <= 1)
        && new.is_some_and(|n| n <= 1)
        && parts.next() == Some("@@")
}

type BlankPhases = (Rc<Cell<Option<f32>>>, Rc<Cell<Option<f32>>>);

fn split_diff_row(
    old: Option<(&DiffLine, DiffLineKind, Option<u64>)>,
    new: Option<(&DiffLine, DiffLineKind, Option<u64>)>,
    language: &str,
    gutter_width: f32,
    wrap: bool,
    palette: ThemePalette,
    phases: Option<&BlankPhases>,
) -> AnyElement {
    let cell = |value: Option<(&DiffLine, DiffLineKind, Option<u64>)>,
                phase: Option<&Rc<Cell<Option<f32>>>>| {
        value
            .map(|(line, kind, number)| {
                render_line(line, kind, number, language, gutter_width, wrap, palette)
            })
            .unwrap_or_else(|| {
                hatched_blank(
                    gutter_width,
                    palette,
                    phase.cloned().unwrap_or_else(|| Rc::new(Cell::new(None))),
                )
            })
    };
    div()
        .w_full()
        .flex()
        .items_stretch()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(cell(old, phases.map(|p| &p.0))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(cell(new, phases.map(|p| &p.1))),
        )
        .into_any_element()
}

fn hatched_blank(
    gutter_width: f32,
    palette: ThemePalette,
    phase: Rc<Cell<Option<f32>>>,
) -> AnyElement {
    let stripe = if palette.is_dark {
        0x181818
    } else {
        palette.border_subtle
    };
    div()
        .min_h(px(20.))
        .flex_1()
        .w_full()
        .flex()
        .items_stretch()
        .bg(rgb(palette.bg_canvas))
        .child(
            div()
                .w(px(gutter_width))
                .flex_shrink_0()
                .relative()
                .bg(rgb(if palette.is_dark {
                    0x0c0c0c
                } else {
                    palette.bg_code
                }))
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(rgb(palette.bg_canvas)),
                ),
        )
        .child(
            canvas(
                move |bounds, _, _| {
                    let y = bounds.origin.y.as_f32();
                    let start = phase.get().unwrap_or(y);
                    phase.set(Some(start));
                    y - start
                },
                move |bounds, offset, window, _| {
                    let w = bounds.size.width.as_f32();
                    let h = bounds.size.height.as_f32();
                    let mut x = (5.5 - offset).rem_euclid(8.) - 8.;
                    let mut path = PathBuilder::fill();
                    while x < w + h {
                        let x0 = bounds.origin.x + px(x);
                        let y0 = bounds.origin.y;
                        path.move_to(point(x0, y0));
                        path.line_to(point(x0 + px(2.), y0));
                        path.line_to(point(x0 + px(2. - h), y0 + px(h)));
                        path.line_to(point(x0 - px(h), y0 + px(h)));
                        path.close();
                        x += 8.;
                    }
                    if let Ok(shape) = path.build() {
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            window.paint_path(shape, rgb(stripe))
                        });
                    }
                },
            )
            .flex_1()
            .min_w_0(),
        )
        .into_any_element()
}

fn render_line(
    line: &DiffLine,
    display_kind: DiffLineKind,
    number: Option<u64>,
    language: &str,
    gutter_width: f32,
    wrap: bool,
    palette: ThemePalette,
) -> AnyElement {
    let (gutter_bg, code_bg, gutter_fg, accent) = match display_kind {
        DiffLineKind::Add if palette.is_dark && cfg!(target_os = "macos") => {
            (rgb(0x03100b), rgb(0x02100b), 0x07c481, Some(0x07c481))
        }
        DiffLineKind::Add if palette.is_dark => {
            (rgb(0x04110b), rgb(0x02110b), 0x07c480, Some(0x07c480))
        }
        DiffLineKind::Add => (
            rgb(palette.diff_add_bg),
            rgb(palette.diff_add_bg),
            palette.diff_add_fg,
            Some(palette.diff_add_fg),
        ),
        DiffLineKind::Delete => (
            rgb(palette.diff_del_bg),
            rgb(palette.diff_del_bg),
            palette.diff_del_fg,
            Some(palette.diff_del_fg),
        ),
        DiffLineKind::Hunk => (
            rgb(palette.diff_hunk_bg),
            rgb(palette.diff_hunk_bg),
            palette.diff_hunk_fg,
            None,
        ),
        _ => (
            rgb(palette.bg_canvas),
            rgb(palette.bg_canvas),
            if palette.is_dark {
                0x9b9b9b
            } else {
                palette.fg_muted
            },
            None,
        ),
    };
    let code = diff_line_text(line);
    let mut highlights = Vec::new();
    let mut offset = 0;
    if !matches!(display_kind, DiffLineKind::Hunk | DiffLineKind::Metadata) {
        for token in highlight_code_line(language, code) {
            let end = offset + token.text.len();
            let color = match token.kind {
                SyntaxKind::Plain
                    if matches!(language, "ts" | "tsx")
                        && matches!(
                            token.text.as_str(),
                            "number" | "boolean" | "string" | "unknown" | "never"
                        ) =>
                {
                    Some(palette.syntax_type)
                }
                SyntaxKind::Plain
                    if palette.is_dark
                        && token
                            .text
                            .chars()
                            .all(|c| c.is_ascii_punctuation() || c.is_whitespace()) =>
                {
                    Some(0x636363)
                }
                SyntaxKind::Plain => None,
                SyntaxKind::Keyword => Some(palette.syntax_keyword),
                SyntaxKind::String => Some(palette.syntax_string),
                SyntaxKind::Comment => Some(palette.syntax_comment),
                SyntaxKind::Number => Some(palette.syntax_number),
                SyntaxKind::Type => Some(palette.syntax_type),
                SyntaxKind::Function => Some(palette.syntax_function),
            };
            if let Some(color) = color
                && offset < end
            {
                highlights.push((
                    offset..end,
                    HighlightStyle {
                        color: Some(rgb(color).into()),
                        ..Default::default()
                    },
                ));
            }
            offset = end;
        }
    }
    div()
        .min_w_0()
        .min_h(px(20.))
        .flex()
        .items_stretch()
        .bg(code_bg)
        .font_family(MONO_FONT)
        .font_weight(FontWeight::NORMAL)
        .text_size(px(13.))
        .line_height(px(20.))
        .child(
            div()
                .relative()
                .w(px(gutter_width))
                .flex_shrink_0()
                .bg(gutter_bg)
                .text_color(rgb(gutter_fg))
                .flex()
                .items_start()
                .justify_end()
                .pr(px(9.82666))
                .child(number.map(|n| n.to_string()).unwrap_or_default())
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(rgb(palette.bg_canvas)),
                )
                .when_some(accent, |gutter, color| {
                    gutter.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(4.))
                            .bg(rgb(color)),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(!wrap, |el| el.whitespace_nowrap())
                .px(px(7.82666))
                .text_color(rgb(if palette.is_dark {
                    0xa3a3a3
                } else {
                    palette.fg_primary
                }))
                .child(
                    StyledText::new(SharedString::from(code.to_owned()))
                        .with_highlights(highlights),
                ),
        )
        .into_any_element()
}
