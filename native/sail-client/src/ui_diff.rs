use gpui::{
    AnyElement, ContentMask, Context, Entity, FontWeight, HighlightStyle, Hsla, MouseButton,
    PathBuilder, Role, SharedString, StyledText, TextAlign, TextRun, Window, WindowControlArea,
    canvas, div, font, point, prelude::*, px, rgb,
};
use std::{cell::Cell, collections::HashMap, rc::Rc};

use crate::code_line::{
    BlankCodeRow, CodeRowStyle, CodeText, CommentAction, RowSelection, SelectionPaint,
    SplitCodeRow, SplitCodeSide, code_gutter_width, code_padding,
};
use crate::diff_panel::{
    RecordedDiff, RecordedDiffBlock, RecordedDiffBody, RecordedDiffLayout, RecordedDiffSyntax,
    RecordedDiffTarget, RecordedPatchFile, ThreadScope, diff_line_text, recorded_diff_blocks,
    recorded_diff_stats, recorded_path_for_clipboard, workspace_relative_label,
};
use crate::diff_selection::{Column, RecordedDiffSelection, SelectionPoint};
use crate::highlights::{HighlightSpan, SyntaxTheme};
use crate::icons::{
    ICON_CHECK, ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT, ICON_CHEVRONS_DOWN_UP,
    ICON_CHEVRONS_UP_DOWN, ICON_COLUMNS_2, ICON_COPY, ICON_DIFF_MODIFIED, ICON_FILE_DIFF,
    ICON_FOLDER_TREE, ICON_MAXIMIZE_2, ICON_MINIMIZE_2, ICON_PANEL_BOTTOM, ICON_PANEL_RIGHT,
    ICON_PILCROW, ICON_PLUS, ICON_ROWS_3, ICON_WRAP_TEXT, ICON_X, icon,
};
use crate::markdown::{DiffLine, DiffLineKind};
use crate::recorded_tree::{DiffTreeStatus, RecordedTreeFile, RecordedTreeModel};
use crate::theme::{ThemePalette, added_diff_colors, source_gutter_color};
use crate::ui::{ChatApp, handle_titlebar_mouse_down, workspace_header_left};
use crate::ui_cards::MONO_FONT;
use crate::wire::TurnItem;
use crate::workspace_tree_view::{DiffTreeViewConfig, WorkspaceTreeView};

#[derive(PartialEq)]
struct RecordedTreeKey {
    target: RecordedDiffTarget,
    palette: ThemePalette,
    locale: crate::i18n::Locale,
    entries: Vec<RecordedTreeFile>,
    banner_offset: usize,
    pane_width: f32,
}

pub(crate) struct RecordedFileTreeCache {
    key: RecordedTreeKey,
    view: Entity<WorkspaceTreeView>,
}

fn file_tree_status(file: &RecordedPatchFile) -> DiffTreeStatus {
    for line in &file.lines {
        if line.kind == DiffLineKind::Metadata {
            if line.text == "--- /dev/null" || line.text.starts_with("new file mode ") {
                return DiffTreeStatus::Added;
            }
            if line.text == "+++ /dev/null" || line.text.starts_with("deleted file mode ") {
                return DiffTreeStatus::Deleted;
            }
        }
    }
    if file.old_path.as_ref().is_some_and(|old| old != &file.path) {
        DiffTreeStatus::Renamed
    } else {
        DiffTreeStatus::Modified
    }
}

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
        self.recorded_diff_tree_cache.get_mut().take();
        self.recorded_diff_selection.clear();
        self.recorded_diff_copied_path = None;
        self.recorded_diff_expanded.clear();
        self.recorded_diff_syntax.get_mut().clear();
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
                        body = body.child(self.render_recorded_patch_file(
                            index,
                            file,
                            blocks,
                            palette,
                            window.scale_factor(),
                            cx,
                        ));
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
        let toggle_icon: Hsla = rgb(palette.fg_primary).opacity(0.8).into();
        let muted_icon: Hsla = rgb(palette.fg_muted).into();
        let segmented_icon = |active| {
            if active {
                toggle_icon
            } else {
                rgb(palette.fg_muted).opacity(0.8).into()
            }
        };
        let mut body_row = div().flex().min_h_0().min_w_0().flex_1().child(body);
        if self.recorded_diff_file_tree && file_count > 0 {
            let paths = patches
                .iter()
                .enumerate()
                .map(|(index, (file, _))| RecordedTreeFile {
                    index,
                    path: workspace_relative_label(&file.path, self.state.active_thread_cwd()),
                    status: file_tree_status(file),
                })
                .collect::<Vec<_>>();
            body_row = body_row.child(self.render_recorded_file_tree(
                paths,
                usize::from(diff.truncated),
                ((width - 1.) * 0.4).clamp(160., 256.),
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
                    panel.border_l_1().border_color(rgb(if palette.is_dark {
                        0x141414
                    } else {
                        palette.border_subtle
                    }))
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
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id("recorded-diff-tab")
                                        .group("recorded-diff-tab")
                                        .h(px(24.))
                                        .rounded_md()
                                        .pl(px(6.))
                                        .pr_2()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .bg(rgb(control_bg))
                                        .text_size(px(12.))
                                        .child(
                                            div()
                                                .id("recorded-diff-close-tab")
                                                .role(Role::Button)
                                                .aria_label(
                                                    messages
                                                        .close_tab
                                                        .replace("{title}", messages.diff),
                                                )
                                                .size(px(16.))
                                                .relative()
                                                .rounded_sm()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|style| style.bg(rgb(palette.bg_row_hover)))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.close_recorded_diff(cx)
                                                }))
                                                .child(
                                                    div()
                                                        .opacity(1.)
                                                        .group_hover("recorded-diff-tab", |style| {
                                                            style.opacity(0.)
                                                        })
                                                        .child(css_lucide_icon(
                                                            ICON_FILE_DIFF,
                                                            12.,
                                                            rgb(palette.fg_primary).into(),
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .left(px(2.))
                                                        .top(px(2.))
                                                        .opacity(0.)
                                                        .group_hover("recorded-diff-tab", |style| {
                                                            style.opacity(1.)
                                                        })
                                                        .child(css_lucide_icon(
                                                            ICON_X,
                                                            12.,
                                                            rgb(palette.fg_primary).into(),
                                                        )),
                                                ),
                                        )
                                        .child(messages.diff),
                                )
                                .child(recorded_toolbar_button(
                                    (
                                        "recorded-diff-add-surface",
                                        messages.add_panel_surface,
                                        ICON_PLUS,
                                    ),
                                    (24., 24., 14.),
                                    None,
                                    muted_icon,
                                    palette,
                                    cx,
                                    |this, cx| this.open_incumbent(Some("diff"), cx),
                                )),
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
                                    toggle_icon,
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
                                        .child(css_lucide_icon(
                                            ICON_PANEL_BOTTOM,
                                            16.,
                                            toggle_icon,
                                        )),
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
                                            this.close_recorded_diff(cx)
                                        }))
                                        .bg(rgb(control_bg))
                                        .child(css_lucide_icon(ICON_PANEL_RIGHT, 16., toggle_icon)),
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
                                .pl_2()
                                .pr(px(6.))
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .cursor_pointer()
                                .bg(rgb(scope_bg))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.recorded_diff_scope_menu = !this.recorded_diff_scope_menu;
                                    cx.notify();
                                }))
                                .child(messages.tool_call)
                                .child(css_lucide_icon(
                                    ICON_CHEVRON_DOWN,
                                    14.,
                                    rgb(palette.fg_primary).opacity(0.7).into(),
                                )),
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
                                            muted_icon,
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
                                            segmented_icon(
                                                self.recorded_diff_layout
                                                    == RecordedDiffLayout::Stacked,
                                            ),
                                            palette,
                                            cx,
                                            |this, cx| {
                                                this.recorded_diff_selection.clear();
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
                                            segmented_icon(
                                                self.recorded_diff_layout
                                                    == RecordedDiffLayout::Split,
                                            ),
                                            palette,
                                            cx,
                                            |this, cx| {
                                                this.recorded_diff_selection.clear();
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
                                    toggle_icon,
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
                                    toggle_icon,
                                    palette,
                                    cx,
                                    |this, cx| {
                                        this.recorded_diff_selection.clear();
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
                                        toggle_icon,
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

    fn close_recorded_diff(&mut self, cx: &mut Context<Self>) {
        self.recorded_diff_target = None;
        self.recorded_diff_tree_cache.get_mut().take();
        self.recorded_diff_selection.clear();
        self.recorded_diff_copied_path = None;
        self.recorded_diff_syntax.get_mut().clear();
        self.recorded_diff_maximized = false;
        self.recorded_diff_scope_menu = false;
        cx.notify();
    }

    fn copy_recorded_file_path(&mut self, path: String, cx: &mut Context<Self>) {
        crate::ui_cards::write_clipboard_text(path.clone(), cx);
        #[cfg(target_arch = "wasm32")]
        crate::web::copy_text_to_browser_clipboard(&path);
        let copy = (path, web_time::Instant::now());
        self.recorded_diff_copied_path = Some(copy.clone());
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(1));
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                if this.recorded_diff_copied_path.as_ref() == Some(&copy) {
                    this.recorded_diff_copied_path = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn render_recorded_patch_file(
        &self,
        index: usize,
        file: &RecordedPatchFile,
        blocks: &[RecordedDiffBlock<'_>],
        palette: ThemePalette,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = !self.recorded_diff_expanded.contains(&index);
        let label = workspace_relative_label(&file.path, self.state.active_thread_cwd());
        let copy_path = recorded_path_for_clipboard(&label, self.state.active_thread_cwd());
        let path_copied = self
            .recorded_diff_copied_path
            .as_ref()
            .is_some_and(|(path, _)| path == &copy_path);
        let messages = self.state.locale.recorded_diff();
        let (additions, deletions) = recorded_diff_stats(blocks);
        let mut element = div()
            .group("recorded-diff-file-header")
            .flex()
            .flex_col()
            .min_w_0()
            .child(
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
                    .relative()
                    .group("recorded-diff-file-row")
                    .pl_2()
                    .pr_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.recorded_diff_expanded.insert(index) {
                            this.recorded_diff_expanded.remove(&index);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(rgb(palette.fg_primary).opacity(0.24))
                            .opacity(0.)
                            .group_hover("recorded-diff-file-row", |style| style.opacity(1.)),
                    )
                    .child(
                        div()
                            .w(px(18.))
                            .h(px(20.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .rounded_sm()
                            .hover(|style| style.bg(rgb(palette.bg_row_hover)))
                            .child(
                                icon(
                                    if collapsed {
                                        ICON_CHEVRON_RIGHT
                                    } else {
                                        ICON_CHEVRON_DOWN
                                    },
                                    16.,
                                    palette.fg_muted,
                                )
                                .text_color(rgb(palette.fg_muted).opacity(0.8)),
                            ),
                    )
                    .child(
                        icon(ICON_DIFF_MODIFIED, 16., 0x51a2ff)
                            .text_color(rgb(0x51a2ff).opacity(0.65)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(px(12.))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .id(("recorded-diff-copy-path", index))
                                    .role(Role::Button)
                                    .aria_label(messages.copy_file_path)
                                    .size(px(20.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_sm()
                                    .opacity(0.)
                                    .group_hover("recorded-diff-file-header", |style| {
                                        style.opacity(1.)
                                    })
                                    .hover(|style| style.bg(rgb(palette.bg_row_hover)))
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.copy_recorded_file_path(copy_path.clone(), cx);
                                    }))
                                    .child(icon(
                                        if path_copied { ICON_CHECK } else { ICON_COPY },
                                        12.,
                                        if path_copied {
                                            palette.diff_add_fg
                                        } else {
                                            palette.fg_muted
                                        },
                                    )),
                            ),
                    )
                    .when(additions > 0, |row| {
                        row.child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(11.))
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
                                .text_size(px(11.))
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
            let syntax = self.recorded_diff_syntax.borrow_mut().get(
                file,
                if palette.is_dark {
                    SyntaxTheme::Dark
                } else {
                    SyntaxTheme::Light
                },
            );
            let split = self.recorded_diff_layout == RecordedDiffLayout::Split;
            let wrap = self.recorded_diff_wrap;
            element = element.child(render_recorded_rows(
                index,
                file,
                blocks,
                &syntax,
                RecordedRowsLayout { split, wrap, scale },
                palette,
                RecordedRowsSelection {
                    state: &self.recorded_diff_selection,
                    comment: Some({
                        let entity = cx.entity().downgrade();
                        Rc::new(move |cx| {
                            let _ =
                                entity.update(cx, |this, cx| this.open_incumbent(Some("diff"), cx));
                        })
                    }),
                },
            ));
        }
        element.into_any_element()
    }

    fn render_recorded_file_tree(
        &self,
        paths: Vec<RecordedTreeFile>,
        banner_offset: usize,
        width: f32,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = self
            .recorded_diff_target
            .clone()
            .expect("open recorded diff");
        let key = RecordedTreeKey {
            target: target.clone(),
            palette,
            locale: self.state.locale,
            entries: paths,
            banner_offset,
            pane_width: width,
        };
        let mut cache = self.recorded_diff_tree_cache.borrow_mut();
        if !cache.as_ref().is_some_and(|cache| cache.key == key) {
            let Ok(RecordedTreeModel { tree, files }) = RecordedTreeModel::new(key.entries.clone())
            else {
                cache.take();
                return div()
                    .w(px(width))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("unsupported-recorded-tree")
                            .role(Role::Button)
                            .aria_label(self.state.locale.recorded_diff().open_diff)
                            .text_size(px(12.))
                            .p_2()
                            .cursor_pointer()
                            .on_click(
                                cx.listener(|this, _, _, cx| this.open_incumbent(Some("diff"), cx)),
                            )
                            .child(self.state.locale.recorded_diff().open_diff),
                    )
                    .into_any_element();
            };
            let indices: HashMap<_, _> = files
                .iter()
                .map(|(path, decoration)| (path.clone(), decoration.index))
                .collect();
            let status = files.into_iter().collect();
            let parent = cx.entity().downgrade();
            let on_select = Rc::new(move |path: &str, cx: &mut gpui::App| {
                let Some(&index) = indices.get(path) else {
                    return;
                };
                let _ = parent.update(cx, |this, cx| {
                    if this.recorded_diff_target.as_ref() == Some(&target) {
                        this.recorded_diff_expanded.insert(index);
                        this.recorded_diff_scroll
                            .scroll_to_top_of_item(index + banner_offset);
                        cx.notify();
                    }
                });
            });
            let config = DiffTreeViewConfig {
                palette,
                pane_width: width,
                status,
                on_select,
                messages: self.state.locale.recorded_diff(),
            };
            let view = if let Some(prior) = cache
                .as_ref()
                .filter(|prior| prior.key.target == key.target)
            {
                let view = prior.view.clone();
                view.update(cx, |this, cx| this.update_diff(tree, config, cx));
                view
            } else {
                cx.new(|_| WorkspaceTreeView::for_diff(tree, config))
            };
            *cache = Some(RecordedFileTreeCache { key, view });
        }
        div()
            .id("recorded-diff-file-tree")
            .w(px(width))
            .flex_shrink_0()
            .min_h_0()
            .border_l_1()
            .border_color(
                rgb(if palette.is_dark {
                    0x141414
                } else {
                    palette.border_subtle
                })
                .opacity(0.6),
            )
            .child(cache.as_ref().expect("tree cached").view.clone())
            .into_any_element()
    }
}

fn css_lucide_icon(path: &'static str, icon_size: f32, color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            if !crate::sampled_svg::paint_sized(
                path,
                bounds.origin,
                crate::sampled_svg::SvgStyle {
                    width: px(icon_size),
                    stroke_width: Some(1.75),
                },
                color,
                None,
                window,
                cx,
            ) {
                let _ = window.paint_svg(
                    bounds,
                    path.into(),
                    None,
                    gpui::TransformationMatrix::default(),
                    color,
                    cx,
                );
            }
        },
    )
    .w(px(icon_size))
    .h(px(icon_size))
    .flex_shrink_0()
    .into_any_element()
}

fn recorded_toolbar_button(
    (id, label, path): (&'static str, &'static str, &'static str),
    (width, height, icon_size): (f32, f32, f32),
    active: Option<u32>,
    foreground: Hsla,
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
        .child(css_lucide_icon(path, icon_size, foreground))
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

pub fn recorded_diff_row_surface(
    file: &RecordedPatchFile,
    split: bool,
    wrap: bool,
    palette: ThemePalette,
    scale: f32,
    selection: &RecordedDiffSelection,
) -> AnyElement {
    let blocks = recorded_diff_blocks(&file.lines, true);
    let syntax = RecordedDiffSyntax::from_patch(
        file,
        if palette.is_dark {
            SyntaxTheme::Dark
        } else {
            SyntaxTheme::Light
        },
    );
    render_recorded_rows(
        0,
        file,
        &blocks,
        &syntax,
        RecordedRowsLayout { split, wrap, scale },
        palette,
        RecordedRowsSelection {
            state: selection,
            comment: None,
        },
    )
}

struct RecordedRowsSelection<'a> {
    state: &'a RecordedDiffSelection,
    comment: Option<CommentAction>,
}

struct RecordedRowsLayout {
    split: bool,
    wrap: bool,
    scale: f32,
}

fn render_recorded_rows(
    index: usize,
    file: &RecordedPatchFile,
    blocks: &[RecordedDiffBlock<'_>],
    syntax: &RecordedDiffSyntax,
    RecordedRowsLayout { split, wrap, scale }: RecordedRowsLayout,
    palette: ThemePalette,
    selection: RecordedRowsSelection<'_>,
) -> AnyElement {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    file.path.hash(&mut hasher);
    split.hash(&mut hasher);
    for line in &file.lines {
        (line.kind as u8).hash(&mut hasher);
        line.text.hash(&mut hasher);
        line.old_line.hash(&mut hasher);
        line.new_line.hash(&mut hasher);
    }
    let revision = hasher.finish();
    let selection_paint = Rc::new(SelectionPaint::new(palette));
    let row_selection = |row, column| RowSelection {
        state: selection.state.clone(),
        point: SelectionPoint {
            file: index,
            revision,
            row,
            column,
        },
        paint: selection_paint.clone(),
        comment: selection.comment.clone(),
    };
    let mut row_index = 0;
    let digits = file
        .lines
        .iter()
        .flat_map(|line| [line.old_line, line.new_line])
        .flatten()
        .max()
        .unwrap_or(1)
        .to_string()
        .len();
    let gutter_width = code_gutter_width(digits).as_f32();
    let layout = DiffRowLayout {
        gutter_width,
        padding: code_padding(scale).as_f32(),
        wrap,
    };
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
    let content = div()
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
                    &[],
                    layout,
                    palette,
                    None,
                ));
            }
            RecordedDiffBlock::Context { old, new } => {
                if split {
                    rows = rows.child(split_diff_row(
                        Some((old, DiffLineKind::Context, old.old_line)),
                        Some((new, DiffLineKind::Context, new.new_line)),
                        syntax,
                        layout,
                        palette,
                        None,
                        (
                            row_selection(row_index, Column::Old),
                            row_selection(row_index, Column::New),
                        ),
                    ));
                } else {
                    rows = rows.child(render_line(
                        new,
                        DiffLineKind::Context,
                        new.new_line.or(old.old_line),
                        syntax.line(new, false),
                        layout,
                        palette,
                        Some(row_selection(row_index, Column::Unified)),
                    ));
                }
                row_index += 1;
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
                            syntax,
                            layout,
                            palette,
                            Some(&phases),
                            (
                                row_selection(row_index, Column::Old),
                                row_selection(row_index, Column::New),
                            ),
                        ));
                        row_index += 1;
                    }
                } else {
                    for line in old {
                        rows = rows.child(render_line(
                            line,
                            DiffLineKind::Delete,
                            line.old_line,
                            syntax.line(line, true),
                            layout,
                            palette,
                            Some(row_selection(row_index, Column::Unified)),
                        ));
                        row_index += 1;
                    }
                    for line in new {
                        rows = rows.child(render_line(
                            line,
                            DiffLineKind::Add,
                            line.new_line,
                            syntax.line(line, false),
                            layout,
                            palette,
                            Some(row_selection(row_index, Column::Unified)),
                        ));
                        row_index += 1;
                    }
                }
            }
        }
    }
    content.child(rows).into_any_element()
}

type BlankPhases = (Rc<Cell<Option<f32>>>, Rc<Cell<Option<f32>>>);

fn split_diff_row(
    old: Option<(&DiffLine, DiffLineKind, Option<u64>)>,
    new: Option<(&DiffLine, DiffLineKind, Option<u64>)>,
    syntax: &RecordedDiffSyntax,
    layout: DiffRowLayout,
    palette: ThemePalette,
    phases: Option<&BlankPhases>,
    selections: (RowSelection, RowSelection),
) -> AnyElement {
    let side = |value: Option<(&DiffLine, DiffLineKind, Option<u64>)>,
                old: bool,
                phase: Option<&Rc<Cell<Option<f32>>>>| {
        match value {
            Some((line, kind, number)) => make_code_text(
                line,
                syntax.line(line, old),
                layout.wrap,
                diff_row_style(kind, number, layout, palette),
                palette,
            )
            .map(|text| {
                SplitCodeSide::Line(Box::new(text.with_selection(Some(if old {
                    selections.0.clone()
                } else {
                    selections.1.clone()
                }))))
            }),
            None => Some(SplitCodeSide::Blank(Box::new(BlankCodeRow {
                gutter_width: px(layout.gutter_width),
                palette,
                phase: phase.cloned().unwrap_or_else(|| Rc::new(Cell::new(None))),
            }))),
        }
    };
    if let (Some(left), Some(right)) = (
        side(old, true, phases.map(|p| &p.0)),
        side(new, false, phases.map(|p| &p.1)),
    ) {
        return SplitCodeRow { left, right }.into_any_element();
    }
    let cell = |value: Option<(&DiffLine, DiffLineKind, Option<u64>)>,
                old: bool,
                phase: Option<&Rc<Cell<Option<f32>>>>| {
        value
            .map(|(line, kind, number)| {
                render_line(
                    line,
                    kind,
                    number,
                    syntax.line(line, old),
                    layout,
                    palette,
                    Some(if old {
                        selections.0.clone()
                    } else {
                        selections.1.clone()
                    }),
                )
            })
            .unwrap_or_else(|| {
                hatched_blank(
                    layout.gutter_width,
                    palette,
                    phase.cloned().unwrap_or_else(|| Rc::new(Cell::new(None))),
                )
            })
    };
    div()
        .w_full()
        .flex()
        .items_stretch()
        .child(div().flex_1().min_w_0().flex().flex_col().child(cell(
            old,
            true,
            phases.map(|p| &p.0),
        )))
        .child(div().flex_1().min_w_0().flex().flex_col().child(cell(
            new,
            false,
            phases.map(|p| &p.1),
        )))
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

#[derive(Clone, Copy)]
struct DiffRowLayout {
    gutter_width: f32,
    padding: f32,
    wrap: bool,
}

fn diff_row_style(
    display_kind: DiffLineKind,
    number: Option<u64>,
    layout: DiffRowLayout,
    palette: ThemePalette,
) -> CodeRowStyle {
    let DiffRowLayout {
        gutter_width,
        padding,
        ..
    } = layout;
    let (gutter_bg, code_bg, gutter_fg, accent): (Hsla, Hsla, Hsla, Option<Hsla>) =
        match display_kind {
            DiffLineKind::Add => {
                let (gutter, code, accent) = added_diff_colors(palette);
                (gutter, code, rgb(0x07c480).into(), Some(accent))
            }
            DiffLineKind::Delete => (
                rgb(palette.diff_del_bg).into(),
                rgb(palette.diff_del_bg).into(),
                rgb(palette.diff_del_fg).into(),
                Some(rgb(palette.diff_del_fg).into()),
            ),
            DiffLineKind::Hunk => (
                rgb(palette.diff_hunk_bg).into(),
                rgb(palette.diff_hunk_bg).into(),
                rgb(palette.diff_hunk_fg).into(),
                None,
            ),
            _ => (
                rgb(palette.bg_canvas).into(),
                rgb(palette.bg_canvas).into(),
                source_gutter_color(palette),
                None,
            ),
        };
    CodeRowStyle {
        gutter_width: px(gutter_width),
        padding: px(padding),
        gutter_bg,
        code_bg,
        number_fg: gutter_fg,
        separator: rgb(palette.bg_canvas).into(),
        accent,
        number,
    }
}

fn make_code_text(
    line: &DiffLine,
    spans: &[HighlightSpan],
    wrap: bool,
    style: CodeRowStyle,
    palette: ThemePalette,
) -> Option<CodeText> {
    let code = diff_line_text(line);
    let default_color = rgb(if palette.is_dark {
        0xa3a3a3
    } else {
        palette.fg_primary
    })
    .into();
    if code.is_ascii() && !code.contains('\t') {
        let face = font(MONO_FONT);
        let mut runs = Vec::new();
        let mut position = 0;
        for span in spans {
            if span.bytes.start > position {
                runs.push(TextRun {
                    len: span.bytes.start - position,
                    font: face.clone(),
                    color: default_color,
                    ..Default::default()
                });
            }
            let mut span_face = face.clone();
            if span.style.bold {
                span_face.weight = FontWeight::BOLD;
            }
            if span.style.italic {
                span_face.style = gpui::FontStyle::Italic;
            }
            runs.push(TextRun {
                len: span.bytes.len(),
                font: span_face,
                color: rgb(span.style.color).into(),
                ..Default::default()
            });
            position = span.bytes.end;
        }
        if position < code.len() {
            runs.push(TextRun {
                len: code.len() - position,
                font: face,
                color: default_color,
                ..Default::default()
            });
        }
        return Some(CodeText::new(code.to_owned().into(), runs, wrap, style));
    }
    None
}

fn render_line(
    line: &DiffLine,
    display_kind: DiffLineKind,
    number: Option<u64>,
    spans: &[HighlightSpan],
    layout: DiffRowLayout,
    palette: ThemePalette,
    selection: Option<RowSelection>,
) -> AnyElement {
    let DiffRowLayout {
        gutter_width,
        padding,
        wrap,
    } = layout;
    let style = diff_row_style(display_kind, number, layout, palette);
    let selected_style = selection
        .as_ref()
        .map_or(style, |selection| selection.style(style));
    let CodeRowStyle {
        gutter_bg,
        code_bg,
        number_fg: gutter_fg,
        accent,
        ..
    } = selected_style;
    let code = diff_line_text(line);
    let highlights = spans
        .iter()
        .map(|span| {
            (
                span.bytes.clone(),
                HighlightStyle {
                    color: Some(rgb(span.style.color).into()),
                    font_weight: span.style.bold.then_some(FontWeight::BOLD),
                    font_style: span.style.italic.then_some(gpui::FontStyle::Italic),
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();
    if let Some(code_text) = make_code_text(line, spans, wrap, style, palette) {
        return code_text.with_selection(selection).into_any_element();
    }
    let code_element = StyledText::new(SharedString::from(code.to_owned()))
        .with_highlights(highlights)
        .into_any_element();
    div()
        .relative()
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
                .text_color(gutter_fg)
                .flex()
                .items_start()
                .justify_end()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            let Some(number) = number else {
                                return;
                            };
                            let text = number.to_string();
                            let line = window.text_system().shape_line(
                                text.clone().into(),
                                px(13.),
                                &[TextRun {
                                    len: text.len(),
                                    font: font(MONO_FONT),
                                    color: gutter_fg,
                                    ..Default::default()
                                }],
                                None,
                            );
                            let _ = line.paint(
                                bounds.origin,
                                px(20.),
                                TextAlign::Right,
                                Some(px((gutter_width - 9.82666).max(0.))),
                                window,
                                cx,
                            );
                        },
                    )
                    .w_full()
                    .h(px(20.)),
                )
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
                            .bg(color),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(!wrap, |el| el.whitespace_nowrap())
                .px(px(padding))
                .text_color(rgb(if palette.is_dark {
                    0xa3a3a3
                } else {
                    palette.fg_primary
                }))
                .child(code_element),
        )
        .when_some(selection, |row, selection| {
            let hit = selection.clone();
            row.child(
                canvas(
                    move |bounds, window, _| hit.hitbox(bounds, window),
                    move |bounds, hitbox, window, _| {
                        if let Some(hitbox) = hitbox {
                            selection.register(&hitbox, px(gutter_width), window);
                        }
                        selection.paint_utility(bounds, px(gutter_width), window);
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod file_tree_tests {
    use super::*;
    use crate::markdown::parse_unified_diff;

    #[test]
    fn recorded_patch_metadata_determines_tree_status_not_line_counts() {
        let status = |old_path: Option<&str>, patch: &str| {
            file_tree_status(&RecordedPatchFile {
                path: "src/math.ts".into(),
                old_path: old_path.map(str::to_owned),
                lines: parse_unified_diff(patch),
            })
        };
        assert_eq!(
            status(
                Some("src/math.ts"),
                "--- a/src/math.ts\n+++ b/src/math.ts\n@@ -1 +1,2 @@\n line\n+new"
            ),
            DiffTreeStatus::Modified
        );
        assert_eq!(
            status(
                None,
                "--- /dev/null\n+++ b/src/math.ts\n@@ -0,0 +1 @@\n+new"
            ),
            DiffTreeStatus::Added
        );
        assert_eq!(
            status(
                Some("src/math.ts"),
                "--- a/src/math.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-old"
            ),
            DiffTreeStatus::Deleted
        );
        assert_eq!(
            status(
                Some("old.ts"),
                "--- a/old.ts\n+++ b/src/math.ts\n@@ -1 +1 @@\n-old\n+new"
            ),
            DiffTreeStatus::Renamed
        );
    }
}
