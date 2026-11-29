use gpui::{
    AnyElement, Context, FontWeight, HighlightStyle, Role, SharedString, StyledText, Window, div,
    prelude::*, px, rgb,
};

use crate::diff_panel::{
    RecordedDiff, RecordedDiffBody, RecordedDiffTarget, RecordedPatchFile, ThreadScope,
    workspace_relative_label,
};
use crate::icons::{
    ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT, ICON_CIRCLE_DOT, ICON_FILE_DIFF, ICON_PANEL_BOTTOM,
    ICON_PANEL_RIGHT, icon,
};
use crate::markdown::{DiffLine, DiffLineKind, SyntaxKind, highlight_code_line};
use crate::theme::ThemePalette;
use crate::ui::ChatApp;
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
        let diff = RecordedDiff::from_item(item)?;
        let messages = self.state.locale.recorded_diff();
        let loading = self
            .recorded_diff_target
            .as_ref()
            .is_some_and(|target| self.state.loading_turn_items.contains(&target.item_id));
        let mut body = div()
            .id("recorded-diff-content")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        let (calculated_additions, calculated_deletions) = match &diff.body {
            RecordedDiffBody::Patch(files) => {
                files
                    .iter()
                    .flat_map(|f| f.lines.iter())
                    .fold((0, 0), |(add, del), line| {
                        (
                            add + usize::from(line.kind == DiffLineKind::Add),
                            del + usize::from(line.kind == DiffLineKind::Delete),
                        )
                    })
            }
            _ => (0, 0),
        };
        let additions = item.additions.unwrap_or(calculated_additions as u64);
        let deletions = item.deletions.unwrap_or(calculated_deletions as u64);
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
            match diff.body {
                RecordedDiffBody::Patch(files) => {
                    for (index, file) in files.into_iter().enumerate() {
                        body =
                            body.child(self.render_recorded_patch_file(index, file, palette, cx));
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
                    for (label, text) in [(messages.before, before), (messages.after, after)] {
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
                                            .child(text),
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
        let width = 540_f32.min(max_width).min(workspace_width.max(0.));
        Some(
            div()
                .id("recorded-diff-panel")
                .w(px(width))
                .h_full()
                .flex_shrink_0()
                .min_w_0()
                .flex()
                .flex_col()
                .border_l_1()
                .border_color(rgb(palette.border_subtle))
                .bg(rgb(palette.bg_canvas))
                .child(
                    div()
                        .h(px(52.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pl_2()
                        .pr_3()
                        .child(
                            div()
                                .h(px(24.))
                                .rounded_md()
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_1()
                                .bg(rgb(palette.bg_row_hover))
                                .text_size(px(12.))
                                .child(icon(ICON_FILE_DIFF, 12., palette.fg_primary))
                                .child(messages.diff),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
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
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.recorded_diff_target = None;
                                            cx.notify();
                                        }))
                                        .bg(rgb(palette.bg_row_hover))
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
                        .items_center()
                        .gap_2()
                        .px_2()
                        .child(
                            div()
                                .h(px(24.))
                                .rounded_md()
                                .px_2()
                                .flex()
                                .items_center()
                                .bg(rgb(palette.bg_row_hover))
                                .text_size(px(12.))
                                .child(messages.tool_call),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_family(MONO_FONT)
                                .text_color(rgb(palette.diff_add_fg))
                                .child(format!("+{additions}")),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_family(MONO_FONT)
                                .text_color(rgb(palette.diff_del_fg))
                                .child(format!("−{deletions}")),
                        ),
                )
                .child(body)
                .into_any_element(),
        )
    }

    fn render_recorded_patch_file(
        &self,
        index: usize,
        file: RecordedPatchFile,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = !self.recorded_diff_expanded.contains(&index);
        let label = workspace_relative_label(&file.path, self.state.active_thread_cwd());
        let messages = self.state.locale.recorded_diff();
        let additions = file
            .lines
            .iter()
            .filter(|line| line.kind == DiffLineKind::Add)
            .count();
        let deletions = file
            .lines
            .iter()
            .filter(|line| line.kind == DiffLineKind::Delete)
            .count();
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
                .child(icon(ICON_CIRCLE_DOT, 16., 0x397ab5))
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
                            .text_color(rgb(palette.diff_add_fg))
                            .child(format!("+{additions}")),
                    )
                })
                .when(deletions > 0, |row| {
                    row.child(
                        div()
                            .font_family(MONO_FONT)
                            .text_size(px(12.))
                            .text_color(rgb(palette.diff_del_fg))
                            .child(format!("−{deletions}")),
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
            let mut first_hunk = true;
            for line in file.lines {
                if line.kind == DiffLineKind::Metadata
                    && (line.text.starts_with("diff --git ")
                        || line.text.starts_with("index ")
                        || line.text.starts_with("--- ")
                        || line.text.starts_with("+++ "))
                {
                    continue;
                }
                if line.kind == DiffLineKind::Hunk {
                    let mut parts = line.text.split_whitespace();
                    let header = parts.next();
                    let start = |range: Option<&str>, prefix| {
                        range
                            .and_then(|r| r.strip_prefix(prefix))
                            .and_then(|r| r.split(',').next())
                            .and_then(|r| r.parse::<u64>().ok())
                    };
                    let old = start(parts.next(), '-');
                    let new = start(parts.next(), '+');
                    let starts_at_file = header == Some("@@")
                        && old.is_some_and(|n| n <= 1)
                        && new.is_some_and(|n| n <= 1)
                        && parts.next() == Some("@@");
                    let omit_header = first_hunk && starts_at_file;
                    first_hunk = false;
                    if omit_header {
                        continue;
                    }
                }
                element = element.child(render_line(line, lang, gutter_width, palette));
            }
        }
        element.into_any_element()
    }
}

fn render_line(
    line: DiffLine,
    language: &str,
    gutter_width: f32,
    palette: ThemePalette,
) -> AnyElement {
    let (gutter_bg, code_bg, gutter_fg, accent) = match line.kind {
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
    let code = match line.kind {
        DiffLineKind::Add => line.text.strip_prefix('+').unwrap_or(&line.text),
        DiffLineKind::Delete => line.text.strip_prefix('-').unwrap_or(&line.text),
        DiffLineKind::Context => line.text.strip_prefix(' ').unwrap_or(&line.text),
        _ => line.text.as_str(),
    };
    let mut highlights = Vec::new();
    let mut offset = 0;
    if !matches!(line.kind, DiffLineKind::Hunk | DiffLineKind::Metadata) {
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
    let number = match line.kind {
        DiffLineKind::Delete => line.old_line,
        _ => line.new_line.or(line.old_line),
    };
    div()
        .min_w_0()
        .min_h(px(20.))
        .flex()
        .items_stretch()
        .bg(code_bg)
        .font_family(MONO_FONT)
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
