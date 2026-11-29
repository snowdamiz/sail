//! Rich Markdown, syntax-highlighted code blocks, unified diffs, and timeline item cards.

use gpui::{
    AnyElement, ClipboardItem, Context, FontStyle, FontWeight, HighlightStyle, Role, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, div, prelude::*, px, rgb,
};

use crate::markdown::{
    DiffLineKind, InlineSpan, MarkdownBlock, SyntaxKind, highlight_code_line, parse_diff_lines,
    parse_markdown,
};
use crate::theme::ThemePalette;
use crate::ui::ChatApp;
use crate::wire::TurnItem;

#[cfg(target_os = "macos")]
pub const MONO_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub const MONO_FONT: &str = "monospace";

/// Estimates vertical pixel height of a timeline item for viewport windowing on long threads.
pub fn estimate_item_height(item: &TurnItem, expanded: bool) -> f32 {
    match item.item_type.as_str() {
        "user_message" => {
            let lines = item
                .text
                .as_deref()
                .map(|t| (t.len() / 68).max(t.lines().count()).max(1))
                .unwrap_or(1);
            (lines as f32 * 22.0 + 36.0).min(420.0)
        }
        "assistant_message" | "proposed_plan" => {
            let text = item
                .markdown
                .as_deref()
                .or(item.text.as_deref())
                .unwrap_or("");
            let lines = text.lines().count().max(text.len() / 78).max(1);
            (lines as f32 * 22.0 + 44.0).min(1200.0)
        }
        "command_execution" | "file_change" | "reasoning" | "dynamic_tool" => {
            if expanded {
                220.0
            } else {
                48.0
            }
        }
        "todo_list" => (item.steps.len() as f32 * 24.0 + 52.0).min(360.0),
        "checkpoint" | "fork" => 36.0,
        _ => 64.0,
    }
}

pub fn render_timeline_item(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let selected = app
        .state
        .transcript_selection
        .is_some_and(|sel| sel.range().contains(&index));

    let inner: AnyElement = match item.item_type.as_str() {
        "user_message" => render_user_message(app, index, item, palette, cx),
        "assistant_message" => render_assistant_message(app, index, item, palette, cx),
        "reasoning" => render_reasoning_card(app, index, item, palette, cx),
        "command_execution" => render_command_card(app, index, item, palette, cx),
        "file_change" => render_file_change_card(app, index, item, palette, cx),
        "file_search" => render_file_search_card(app, index, item, palette, cx),
        "web_search" => render_web_search_card(app, index, item, palette, cx),
        "dynamic_tool" => render_dynamic_tool_card(app, index, item, palette, cx),
        "proposed_plan" => render_proposed_plan_card(app, index, item, palette, cx),
        "todo_list" => render_todo_list_card(item, palette),
        "approval_request" => render_resolved_or_inline_request(
            "Approval",
            item.prompt
                .as_deref()
                .or(item.title.as_deref())
                .unwrap_or("Approval request"),
            &item.status,
            palette,
        ),
        "user_input_request" => render_resolved_or_inline_request(
            "Question",
            item.questions
                .first()
                .map(|q| q.question.as_str())
                .or(item.title.as_deref())
                .unwrap_or("User input request"),
            &item.status,
            palette,
        ),
        "secret_request" => {
            let status_label = item
                .secret_status
                .as_deref()
                .unwrap_or(item.status.as_str());
            render_resolved_or_inline_request(
                "Secret",
                item.label
                    .as_deref()
                    .or(item.title.as_deref())
                    .unwrap_or("Secret requested"),
                status_label,
                palette,
            )
        }
        "checkpoint" | "fork" => render_divider_pill(item, palette),
        "error" => render_notice_card(
            item.failure_message()
                .or_else(|| item.message.clone())
                .or_else(|| item.text.clone())
                .unwrap_or_else(|| "An error occurred.".to_owned()),
            true,
            palette,
        ),
        "system_notice" | "run_interrupt_request" => render_notice_card(
            item.message
                .clone()
                .or_else(|| item.text.clone())
                .or_else(|| item.title.clone())
                .unwrap_or_else(|| item.item_type.clone()),
            false,
            palette,
        ),
        _ => {
            let fallback = item
                .summary
                .clone()
                .or_else(|| item.title.clone())
                .or_else(|| item.text.clone())
                .unwrap_or_else(|| item.item_type.clone());
            render_notice_card(fallback, false, palette)
        }
    };

    div()
        .id(("timeline-item", index))
        .w_full()
        .rounded_lg()
        .when(selected, |el| {
            el.bg(rgb(palette.bg_selection)).px_2().py_1()
        })
        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
            if event.modifiers().shift {
                this.extend_transcript_selection(index, cx);
            }
        }))
        .child(inner)
        .into_any_element()
}

fn render_user_message(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let text = item.text.clone().unwrap_or_default();
    let copy_text = text.clone();
    let s = app.state.locale.strings();
    let mut bubble = div()
        .max_w(px(580.))
        .rounded_2xl()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_message_user))
        .px_4()
        .py_2p5()
        .flex()
        .flex_col()
        .gap_2()
        .text_color(rgb(palette.fg_primary));

    if !item.attachments.is_empty() {
        let mut chips = div().flex().flex_wrap().gap_1p5();
        for att in &item.attachments {
            let badge = if att.attachment_type == "image" {
                "IMG"
            } else {
                "FILE"
            };
            chips = chips.child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette.border_input))
                    .bg(rgb(palette.bg_chip))
                    .text_size(px(11.))
                    .text_color(rgb(palette.fg_secondary))
                    .child(format!("{badge} · {}", att.name)),
            );
        }
        bubble = bubble.child(chips);
    }

    if !text.is_empty() {
        bubble = bubble.child(render_markdown_blocks(
            app,
            &format!("u-{index}"),
            &text,
            false,
            palette,
            cx,
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .gap_1()
        .child(bubble)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id(("select-user-item", index))
                        .role(Role::Button)
                        .aria_label("Select message")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .text_size(px(11.))
                        .text_color(rgb(palette.fg_muted))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            if event.modifiers().shift {
                                this.extend_transcript_selection(index, cx);
                            } else {
                                this.toggle_transcript_selection(index, cx);
                            }
                        }))
                        .child("Select"),
                )
                .child(
                    div()
                        .id(("copy-user-item", index))
                        .role(Role::Button)
                        .aria_label(s.copy)
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .text_size(px(11.))
                        .text_color(rgb(palette.fg_muted))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_text_to_clipboard(copy_text.clone(), None, cx);
                        }))
                        .child(s.copy),
                ),
        )
        .into_any_element()
}

fn render_assistant_message(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let text = item.text.clone().unwrap_or_default();
    let streaming = item.streaming.unwrap_or(false);
    let copy_text = text.clone();
    let s = app.state.locale.strings();
    let run_id = item.run_id.clone();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(render_markdown_blocks(
            app,
            &format!("a-{index}"),
            &text,
            streaming,
            palette,
            cx,
        ))
        .when(!streaming && !text.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_0p5()
                    .child(
                        div()
                            .id(("copy-assistant-msg", index))
                            .role(Role::Button)
                            .aria_label(s.copy)
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .text_size(px(11.))
                            .text_color(rgb(palette.fg_muted))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_text_to_clipboard(copy_text.clone(), None, cx);
                            }))
                            .child(s.copy),
                    )
                    .child(
                        div()
                            .id(("select-assistant-msg", index))
                            .role(Role::Button)
                            .aria_label("Select block")
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .text_size(px(11.))
                            .text_color(rgb(palette.fg_muted))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                                if event.modifiers().shift {
                                    this.extend_transcript_selection(index, cx);
                                } else {
                                    this.toggle_transcript_selection(index, cx);
                                }
                            }))
                            .child("Select"),
                    )
                    .when(app.state.can_operate(), |bar| {
                        let fork_run_id = run_id.clone();
                        bar.child(
                            div()
                                .id(("fork-from-msg", index))
                                .role(Role::Button)
                                .aria_label(s.fork)
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .text_size(px(11.))
                                .text_color(rgb(palette.fg_muted))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.fork_thread(fork_run_id.clone(), cx);
                                }))
                                .child(s.fork),
                        )
                    }),
            )
        })
        .into_any_element()
}

pub fn render_markdown_blocks(
    app: &ChatApp,
    prefix: &str,
    markdown: &str,
    streaming: bool,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let blocks = parse_markdown(markdown);
    if blocks.is_empty() {
        let label = if streaming { "▍" } else { "" };
        return div()
            .text_color(rgb(palette.fg_primary))
            .child(SharedString::from(label))
            .into_any_element();
    }

    let mut container = div().w_full().flex().flex_col().gap_2p5();
    let total = blocks.len();
    for (b_idx, block) in blocks.into_iter().enumerate() {
        let is_last = b_idx + 1 == total;
        match block {
            MarkdownBlock::Heading { level, spans } => {
                let size = match level {
                    1 => px(20.),
                    2 => px(17.),
                    3 => px(15.),
                    _ => px(14.),
                };
                container = container.child(
                    div()
                        .pt_1()
                        .text_size(size)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_primary))
                        .child(render_inline_spans(&spans, palette)),
                );
            }
            MarkdownBlock::Paragraph(spans) => {
                let mut row = div()
                    .w_full()
                    .text_size(px(14.))
                    .text_color(rgb(palette.fg_primary))
                    .child(render_inline_spans(&spans, palette));
                if streaming && is_last {
                    row = row.child(div().flex().text_color(rgb(palette.primary)).child(" ▍"));
                }
                container = container.child(row);
            }
            MarkdownBlock::CodeBlock { lang, code, index } => {
                let block_key = format!("{prefix}-code-{index}");
                container = container.child(render_code_block(
                    app, &block_key, &lang, &code, palette, cx,
                ));
            }
            MarkdownBlock::Blockquote(lines) => {
                let mut quote = div()
                    .w_full()
                    .pl_3()
                    .py_1()
                    .border_l_2()
                    .border_color(rgb(palette.border_strong))
                    .flex()
                    .flex_col()
                    .gap_1();
                for spans in lines {
                    quote = quote.child(
                        div()
                            .text_size(px(13.5))
                            .text_color(rgb(palette.fg_secondary))
                            .child(render_inline_spans(&spans, palette)),
                    );
                }
                container = container.child(quote);
            }
            MarkdownBlock::BulletList(items) => {
                let mut list = div().w_full().flex().flex_col().gap_1().pl_2();
                for spans in items {
                    list = list.child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(div().text_color(rgb(palette.fg_muted)).child("•"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(palette.fg_primary))
                                    .child(render_inline_spans(&spans, palette)),
                            ),
                    );
                }
                container = container.child(list);
            }
            MarkdownBlock::OrderedList { start, items } => {
                let mut list = div().w_full().flex().flex_col().gap_1().pl_2();
                for (offset, spans) in items.into_iter().enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .text_color(rgb(palette.fg_muted))
                                    .child(format!("{}.", start + offset)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(palette.fg_primary))
                                    .child(render_inline_spans(&spans, palette)),
                            ),
                    );
                }
                container = container.child(list);
            }
            MarkdownBlock::Table { headers, rows } => {
                container = container.child(render_markdown_table(&headers, &rows, palette));
            }
            MarkdownBlock::ThematicBreak => {
                container = container.child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my_1()
                        .bg(rgb(palette.border_subtle)),
                );
            }
        }
    }

    container.into_any_element()
}

fn render_inline_spans(spans: &[InlineSpan], palette: ThemePalette) -> AnyElement {
    if spans.len() == 1
        && let InlineSpan::Text(t) = &spans[0]
    {
        return div()
            .child(SharedString::from(t.clone()))
            .into_any_element();
    }

    let mut text = String::new();
    let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for span in spans {
        let start = text.len();
        match span {
            InlineSpan::Text(t) => text.push_str(t),
            InlineSpan::Bold(t) => {
                text.push_str(t);
                if text.len() > start {
                    highlights.push((
                        start..text.len(),
                        HighlightStyle {
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    ));
                }
            }
            InlineSpan::Italic(t) => {
                text.push_str(t);
                if text.len() > start {
                    highlights.push((
                        start..text.len(),
                        HighlightStyle {
                            font_style: Some(FontStyle::Italic),
                            color: Some(rgb(palette.fg_secondary).into()),
                            ..Default::default()
                        },
                    ));
                }
            }
            InlineSpan::Strike(t) => {
                text.push_str(t);
                if text.len() > start {
                    highlights.push((
                        start..text.len(),
                        HighlightStyle {
                            color: Some(rgb(palette.fg_muted).into()),
                            strikethrough: Some(StrikethroughStyle {
                                thickness: px(1.),
                                color: Some(rgb(palette.fg_muted).into()),
                            }),
                            ..Default::default()
                        },
                    ));
                }
            }
            InlineSpan::Code(code) => {
                text.push(' ');
                text.push_str(code);
                text.push(' ');
                if text.len() > start {
                    highlights.push((
                        start..text.len(),
                        HighlightStyle {
                            color: Some(rgb(palette.fg_primary).into()),
                            background_color: Some(rgb(palette.bg_code).into()),
                            ..Default::default()
                        },
                    ));
                }
            }
            InlineSpan::Link { label, url } => {
                let _ = url;
                text.push_str(label);
                if text.len() > start {
                    highlights.push((
                        start..text.len(),
                        HighlightStyle {
                            color: Some(rgb(palette.info_fg).into()),
                            underline: Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(rgb(palette.info_fg).into()),
                                wavy: false,
                            }),
                            ..Default::default()
                        },
                    ));
                }
            }
        }
    }

    div()
        .child(StyledText::new(SharedString::from(text)).with_highlights(highlights))
        .into_any_element()
}

fn render_code_block(
    app: &ChatApp,
    block_key: &str,
    lang: &str,
    code: &str,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let s = app.state.locale.strings();
    let wrapped = app.state.wrapped_code_blocks.contains(block_key);
    let copied = app.state.copied_code_block.as_deref() == Some(block_key);
    let key_wrap = block_key.to_owned();
    let key_copy = block_key.to_owned();
    let code_for_copy = code.to_owned();
    let lang_label = if lang.is_empty() { "text" } else { lang };

    let mut combined = String::with_capacity(code.len() + 16);
    let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for (idx, line) in code.lines().enumerate() {
        if idx > 0 {
            combined.push('\n');
        }
        let tokens = highlight_code_line(lang, line);
        if tokens.is_empty() {
            combined.push(' ');
        } else {
            for tok in tokens {
                let start = combined.len();
                combined.push_str(&tok.text);
                let end = combined.len();
                if end > start && tok.kind != SyntaxKind::Plain {
                    let color = match tok.kind {
                        SyntaxKind::Plain => palette.fg_primary,
                        SyntaxKind::Keyword => palette.syntax_keyword,
                        SyntaxKind::String => palette.syntax_string,
                        SyntaxKind::Comment => palette.syntax_comment,
                        SyntaxKind::Number => palette.syntax_number,
                        SyntaxKind::Type => palette.syntax_type,
                        SyntaxKind::Function => palette.syntax_function,
                    };
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(rgb(color).into()),
                            ..Default::default()
                        },
                    ));
                }
            }
        }
    }
    if combined.is_empty() {
        combined.push(' ');
    }

    let body = div()
        .w_full()
        .px_3()
        .py_2p5()
        .bg(rgb(palette.bg_code))
        .font_family(MONO_FONT)
        .text_size(px(12.5))
        .text_color(rgb(palette.fg_primary))
        .when(!wrapped, |el| el.whitespace_nowrap())
        .overflow_hidden()
        .child(StyledText::new(SharedString::from(combined)).with_highlights(highlights));

    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .px_3()
                .py_1p5()
                .bg(rgb(palette.bg_code_header))
                .border_b_1()
                .border_color(rgb(palette.border_subtle))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(11.5))
                        .text_color(rgb(palette.fg_muted))
                        .child(lang_label.to_owned()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id(SharedString::from(format!("wrap-{block_key}")))
                                .role(Role::Button)
                                .aria_label(if wrapped { s.unwrapped } else { s.wrap })
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(palette.border_subtle))
                                .bg(rgb(palette.bg_chip))
                                .text_size(px(11.))
                                .text_color(rgb(palette.fg_secondary))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_code_wrap(key_wrap.clone(), cx);
                                }))
                                .child(if wrapped { s.unwrapped } else { s.wrap }),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("copy-{block_key}")))
                                .role(Role::Button)
                                .aria_label(if copied { s.copied } else { s.copy })
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(palette.border_subtle))
                                .bg(rgb(palette.bg_chip))
                                .text_size(px(11.))
                                .text_color(rgb(if copied {
                                    palette.success_fg
                                } else {
                                    palette.fg_secondary
                                }))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_text_to_clipboard(
                                        code_for_copy.clone(),
                                        Some(key_copy.clone()),
                                        cx,
                                    );
                                }))
                                .child(if copied { s.copied } else { s.copy }),
                        ),
                ),
        )
        .child(body)
        .into_any_element()
}

fn render_markdown_table(
    headers: &[Vec<InlineSpan>],
    rows: &[Vec<Vec<InlineSpan>>],
    palette: ThemePalette,
) -> AnyElement {
    let mut table = div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .overflow_hidden()
        .flex()
        .flex_col();

    let mut header_row = div()
        .w_full()
        .flex()
        .bg(rgb(palette.bg_code_header))
        .border_b_1()
        .border_color(rgb(palette.border_subtle));
    for cell in headers {
        header_row = header_row.child(
            div()
                .flex_1()
                .min_w_0()
                .px_3()
                .py_1p5()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg_primary))
                .child(render_inline_spans(cell, palette)),
        );
    }
    table = table.child(header_row);

    for (r_idx, row) in rows.iter().enumerate() {
        let mut r = div()
            .w_full()
            .flex()
            .bg(rgb(if r_idx % 2 == 0 {
                palette.bg_card
            } else {
                palette.bg_code
            }))
            .when(r_idx + 1 < rows.len(), |el| {
                el.border_b_1().border_color(rgb(palette.border_subtle))
            });
        for cell in row {
            r = r.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_3()
                    .py_1p5()
                    .text_size(px(12.5))
                    .text_color(rgb(palette.fg_secondary))
                    .child(render_inline_spans(cell, palette)),
            );
        }
        table = table.child(r);
    }

    table.into_any_element()
}

fn render_reasoning_card(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let s = app.state.locale.strings();
    let expanded = app.state.expanded_items.contains(&item.id);
    let item_id = item.id.clone();
    let text = item.text.clone().unwrap_or_default();
    let preview: String = text.lines().next().unwrap_or("").chars().take(90).collect();

    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_card))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-reasoning", index))
                .role(Role::Button)
                .aria_label(s.thinking)
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_item_expanded(item_id.clone(), false, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg_muted))
                                .child(if expanded {
                                    format!("▾ {}", s.thinking)
                                } else {
                                    format!("▸ {}", s.thinking)
                                }),
                        )
                        .when(!expanded && !preview.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(preview),
                            )
                        }),
                ),
        )
        .when(expanded && !text.is_empty(), |el| {
            el.child(
                div()
                    .px_3()
                    .pb_2p5()
                    .pt_1()
                    .border_t_1()
                    .border_color(rgb(palette.border_subtle))
                    .text_size(px(13.))
                    .text_color(rgb(palette.fg_secondary))
                    .child(render_markdown_blocks(
                        app,
                        &format!("r-{index}"),
                        &text,
                        false,
                        palette,
                        cx,
                    )),
            )
        })
        .into_any_element()
}

fn render_command_card(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let s = app.state.locale.strings();
    let expanded = app.state.expanded_items.contains(&item.id);
    let loading = app.state.loading_turn_items.contains(&item.id);
    let item_id = item.id.clone();
    let needs_load = item.output_omitted && item.output.is_none();
    let cmd_text = item
        .command_input_text()
        .or_else(|| item.title.clone())
        .unwrap_or_else(|| "Command".to_owned());
    let output_text = item.command_output_text();
    let (dot_color, status_badge) = match (item.status.as_str(), item.exit_code) {
        ("in_progress" | "running" | "pending", _) => (palette.info_fg, "running".to_owned()),
        (_, Some(code)) if code != 0 => (palette.error_fg, format!("exit {code}")),
        ("failed" | "error", _) => (palette.error_fg, "failed".to_owned()),
        _ => (palette.success_fg, "ok".to_owned()),
    };

    let load_item_id = item.id.clone();
    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_card))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-cmd", index))
                .role(Role::Button)
                .aria_label(format!("Command {cmd_text}"))
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_item_expanded(item_id.clone(), needs_load, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(div().w(px(7.)).h(px(7.)).rounded_full().bg(rgb(dot_color)))
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(12.5))
                                .text_color(rgb(palette.fg_primary))
                                .child(format!("$ {cmd_text}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(palette.bg_chip))
                                .font_family(MONO_FONT)
                                .text_size(px(11.))
                                .text_color(rgb(dot_color))
                                .child(status_badge),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(palette.fg_muted))
                                .child(if expanded { "▾" } else { "▸" }),
                        ),
                ),
        )
        .when(expanded, |card| {
            card.child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(palette.border_subtle))
                    .bg(rgb(palette.bg_code))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .when(loading, |el| {
                        el.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(palette.fg_muted))
                                .child("Loading output…"),
                        )
                    })
                    .when(!loading && needs_load, |el| {
                        el.child(
                            div()
                                .id(("load-cmd-output", index))
                                .role(Role::Button)
                                .aria_label(s.load_output)
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(palette.border_input))
                                .bg(rgb(palette.bg_chip))
                                .text_size(px(12.))
                                .text_color(rgb(palette.fg_primary))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.request_turn_item_load(load_item_id.clone(), cx);
                                }))
                                .child(s.load_output),
                        )
                    })
                    .when_some(output_text, |el, out| {
                        let copy_out = out.clone();
                        el.child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(12.))
                                .text_color(rgb(palette.fg_secondary))
                                .child(SharedString::from(out)),
                        )
                        .child(
                            div().flex().justify_end().child(
                                div()
                                    .id(("copy-cmd-out", index))
                                    .role(Role::Button)
                                    .aria_label(s.copy)
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.bg_chip))
                                    .text_size(px(11.))
                                    .text_color(rgb(palette.fg_muted))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_text_to_clipboard(copy_out.clone(), None, cx);
                                    }))
                                    .child(s.copy),
                            ),
                        )
                    }),
            )
        })
        .into_any_element()
}

fn render_file_change_card(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let s = app.state.locale.strings();
    // Default file changes with small diffs to expanded so inline diffs are immediately visible.
    let diff_lines = parse_diff_lines(
        item.diff_str.as_deref(),
        item.old_str.as_deref(),
        item.new_str.as_deref(),
    );
    let default_open = !diff_lines.is_empty() && diff_lines.len() <= 24;
    let toggled = app.state.expanded_items.contains(&item.id);
    let expanded = if default_open { !toggled } else { toggled };
    let item_id = item.id.clone();
    let file_name = item
        .file_name
        .clone()
        .or_else(|| item.title.clone())
        .unwrap_or_else(|| "File change".to_owned());
    let additions = item.additions.unwrap_or_else(|| {
        diff_lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Add)
            .count() as u64
    });
    let deletions = item.deletions.unwrap_or_else(|| {
        diff_lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Delete)
            .count() as u64
    });
    let diff_copy: String = diff_lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let mut card = div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_card))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-diff", index))
                .role(Role::Button)
                .aria_label(format!("Diff {file_name}"))
                .px_3()
                .py_2()
                .bg(rgb(palette.bg_code_header))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_item_expanded(item_id.clone(), false, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(palette.fg_muted))
                                .child(if expanded { "▾" } else { "▸" }),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg_primary))
                                .child(file_name),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(additions > 0, |el| {
                            el.child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.diff_add_fg))
                                    .child(format!("+{additions}")),
                            )
                        })
                        .when(deletions > 0, |el| {
                            el.child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.5))
                                    .text_color(rgb(palette.diff_del_fg))
                                    .child(format!("-{deletions}")),
                            )
                        })
                        .when(!diff_copy.is_empty(), |el| {
                            el.child(
                                div()
                                    .id(("copy-diff", index))
                                    .role(Role::Button)
                                    .aria_label(s.copy)
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(palette.bg_chip))
                                    .text_size(px(11.))
                                    .text_color(rgb(palette.fg_secondary))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.copy_text_to_clipboard(diff_copy.clone(), None, cx);
                                    }))
                                    .child(s.copy),
                            )
                        }),
                ),
        );

    if expanded && !diff_lines.is_empty() {
        let mut diff_body = div()
            .w_full()
            .py_1()
            .bg(rgb(palette.bg_code))
            .border_t_1()
            .border_color(rgb(palette.border_subtle))
            .font_family(MONO_FONT)
            .text_size(px(12.))
            .flex()
            .flex_col();
        for line in diff_lines {
            let (bg, fg) = match line.kind {
                DiffLineKind::Add => (palette.diff_add_bg, palette.diff_add_fg),
                DiffLineKind::Delete => (palette.diff_del_bg, palette.diff_del_fg),
                DiffLineKind::Hunk => (palette.diff_hunk_bg, palette.diff_hunk_fg),
                DiffLineKind::Context => (palette.bg_code, palette.fg_secondary),
            };
            diff_body = diff_body.child(
                div()
                    .w_full()
                    .px_3()
                    .py_0p5()
                    .bg(rgb(bg))
                    .text_color(rgb(fg))
                    .child(SharedString::from(line.text)),
            );
        }
        card = card.child(diff_body);
    }

    card.into_any_element()
}

fn render_file_search_card(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let expanded = app.state.expanded_items.contains(&item.id);
    let item_id = item.id.clone();
    let results = item.file_search_results();
    let pattern = item
        .pattern
        .clone()
        .or_else(|| item.patterns.first().cloned())
        .or_else(|| item.title.clone())
        .unwrap_or_else(|| "File search".to_owned());

    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_card))
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-fsearch", index))
                .role(Role::Button)
                .aria_label(format!("Search {pattern}"))
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_item_expanded(item_id.clone(), false, cx);
                }))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(palette.fg_secondary))
                        .child(format!("Search · {pattern}")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(palette.fg_muted))
                        .child(format!(
                            "{} matches {}",
                            results.len(),
                            if expanded { "▾" } else { "▸" }
                        )),
                ),
        )
        .when(expanded && !results.is_empty(), |card| {
            let mut list = div()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(rgb(palette.border_subtle))
                .flex()
                .flex_col()
                .gap_1();
            for res in results.into_iter().take(20) {
                let loc = match res.line {
                    Some(l) => format!("{}:{l}", res.file_name),
                    None => res.file_name,
                };
                list = list.child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(11.5))
                        .text_color(rgb(palette.fg_secondary))
                        .child(loc),
                );
            }
            card.child(list)
        })
        .into_any_element()
}

fn render_web_search_card(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let expanded = app.state.expanded_items.contains(&item.id);
    let item_id = item.id.clone();
    let results = item.web_search_results();
    let title = item
        .pattern
        .clone()
        .or_else(|| item.title.clone())
        .unwrap_or_else(|| "Web search".to_owned());

    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_card))
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-wsearch", index))
                .role(Role::Button)
                .aria_label(format!("Web search {title}"))
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_item_expanded(item_id.clone(), false, cx);
                }))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(palette.fg_secondary))
                        .child(format!("Web · {title}")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(palette.fg_muted))
                        .child(format!(
                            "{} results {}",
                            results.len(),
                            if expanded { "▾" } else { "▸" }
                        )),
                ),
        )
        .when(expanded && !results.is_empty(), |card| {
            let mut list = div()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(rgb(palette.border_subtle))
                .flex()
                .flex_col()
                .gap_1();
            for res in results.into_iter().take(10) {
                let label = res.title.or(res.url).unwrap_or_else(|| "Result".to_owned());
                list = list.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.info_fg))
                        .child(label),
                );
            }
            card.child(list)
        })
        .into_any_element()
}

fn render_dynamic_tool_card(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let s = app.state.locale.strings();
    let expanded = app.state.expanded_items.contains(&item.id);
    let loading = app.state.loading_turn_items.contains(&item.id);
    let item_id = item.id.clone();
    let load_item_id = item.id.clone();
    let name = item
        .tool_name
        .clone()
        .or_else(|| item.title.clone())
        .unwrap_or_else(|| "Tool call".to_owned());
    let output = item.command_output_text();
    let needs_load = item.output_omitted && output.is_none();

    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_card))
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-tool", index))
                .role(Role::Button)
                .aria_label(format!("Tool {name}"))
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_item_expanded(item_id.clone(), needs_load, cx);
                }))
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(12.5))
                        .text_color(rgb(palette.fg_primary))
                        .child(name),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(palette.fg_muted))
                        .child(format!(
                            "{} {}",
                            item.status,
                            if expanded { "▾" } else { "▸" }
                        )),
                ),
        )
        .when(expanded, |card| {
            card.when(loading, |el| {
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(palette.border_subtle))
                        .bg(rgb(palette.bg_code))
                        .text_size(px(12.))
                        .text_color(rgb(palette.fg_muted))
                        .child(s.loading),
                )
            })
            .when(!loading && needs_load, |el| {
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(palette.border_subtle))
                        .bg(rgb(palette.bg_code))
                        .child(
                            div()
                                .id(("load-tool-output", index))
                                .role(Role::Button)
                                .aria_label(s.load_output)
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(palette.border_input))
                                .bg(rgb(palette.bg_chip))
                                .text_size(px(12.))
                                .text_color(rgb(palette.fg_primary))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.request_turn_item_load(load_item_id.clone(), cx);
                                }))
                                .child(s.load_output),
                        ),
                )
            })
            .when_some(output, |el, out| {
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(palette.border_subtle))
                        .bg(rgb(palette.bg_code))
                        .font_family(MONO_FONT)
                        .text_size(px(12.))
                        .text_color(rgb(palette.fg_secondary))
                        .child(SharedString::from(out)),
                )
            })
        })
        .into_any_element()
}

fn render_proposed_plan_card(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let md = item
        .markdown
        .clone()
        .or_else(|| item.text.clone())
        .unwrap_or_default();
    let copy_md = md.clone();
    let s = app.state.locale.strings();
    div()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(rgb(palette.info_border))
        .bg(rgb(palette.bg_card))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .px_3()
                .py_2()
                .bg(rgb(palette.info_bg))
                .border_b_1()
                .border_color(rgb(palette.info_border))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.info_fg))
                        .child(
                            item.title
                                .clone()
                                .unwrap_or_else(|| "Proposed Plan".to_owned()),
                        ),
                )
                .child(
                    div()
                        .id(("copy-plan", index))
                        .role(Role::Button)
                        .aria_label(s.copy)
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(palette.bg_chip))
                        .text_size(px(11.))
                        .text_color(rgb(palette.fg_secondary))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_text_to_clipboard(copy_md.clone(), None, cx);
                        }))
                        .child(s.copy),
                ),
        )
        .child(div().px_4().py_3().child(render_markdown_blocks(
            app,
            &format!("plan-{index}"),
            &md,
            false,
            palette,
            cx,
        )))
        .into_any_element()
}

fn render_todo_list_card(item: &TurnItem, palette: ThemePalette) -> AnyElement {
    let mut list = div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_card))
        .px_3()
        .py_2p5()
        .flex()
        .flex_col()
        .gap_1p5();

    if let Some(exp) = &item.explanation
        && !exp.is_empty()
    {
        list = list.child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg_primary))
                .child(exp.clone()),
        );
    }

    for step in &item.steps {
        let (glyph, color) = match step.status.as_str() {
            "completed" => ("✓", palette.success_fg),
            "in_progress" => ("◔", palette.info_fg),
            _ => ("○", palette.fg_muted),
        };
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(rgb(color)).child(glyph))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(palette.fg_secondary))
                        .child(step.step.clone()),
                ),
        );
    }
    list.into_any_element()
}

fn render_resolved_or_inline_request(
    kind: &str,
    summary: &str,
    status: &str,
    palette: ThemePalette,
) -> AnyElement {
    let badge_color = match status {
        "completed" | "approved" | "accepted" | "saved" => palette.success_fg,
        "declined" | "denied" | "cancelled" | "failed" => palette.error_fg,
        _ => palette.warning_fg,
    };
    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.bg_card))
        .px_3()
        .py_2()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(palette.bg_chip))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_secondary))
                        .child(kind.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(palette.fg_primary))
                        .child(summary.to_owned()),
                ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(badge_color))
                .child(status.to_owned()),
        )
        .into_any_element()
}

fn render_divider_pill(item: &TurnItem, palette: ThemePalette) -> AnyElement {
    let label = item
        .summary
        .clone()
        .or_else(|| item.title.clone())
        .unwrap_or_else(|| item.item_type.clone());
    div()
        .w_full()
        .py_1()
        .flex()
        .items_center()
        .gap_3()
        .child(div().flex_1().h(px(1.)).bg(rgb(palette.border_subtle)))
        .child(
            div()
                .px_2p5()
                .py_0p5()
                .rounded_full()
                .border_1()
                .border_color(rgb(palette.border_subtle))
                .bg(rgb(palette.bg_chip))
                .text_size(px(11.))
                .text_color(rgb(palette.fg_muted))
                .child(label),
        )
        .child(div().flex_1().h(px(1.)).bg(rgb(palette.border_subtle)))
        .into_any_element()
}

fn render_notice_card(message: String, is_error: bool, palette: ThemePalette) -> AnyElement {
    let (bg, border, fg) = if is_error {
        (palette.error_bg, palette.error_border, palette.error_fg)
    } else {
        (palette.bg_card, palette.border_subtle, palette.fg_muted)
    };
    div()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(bg))
        .px_3()
        .py_2()
        .text_size(px(13.))
        .text_color(rgb(fg))
        .child(message)
        .into_any_element()
}

pub fn write_clipboard_text(text: String, cx: &mut Context<ChatApp>) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}
