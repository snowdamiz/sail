//! Rich Markdown, syntax-highlighted code blocks, unified diffs, and Sail-faithful timeline rows.

use gpui::{
    AnyElement, ClipboardItem, Context, FontStyle, FontWeight, HighlightStyle, Role, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, div, prelude::*, px, rgb,
};

use crate::icons::{
    ICON_ALERT_CIRCLE, ICON_CHECK, ICON_CHECK_CIRCLE, ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT,
    ICON_CIRCLE, ICON_COPY, ICON_FILE_DIFF, ICON_GIT_FORK, ICON_GLOBE, ICON_LIST_CHECKS,
    ICON_PAPERCLIP, ICON_REPLY, ICON_SEARCH, ICON_SPARKLES, ICON_TERMINAL, ICON_WRAP_TEXT,
    ICON_WRENCH, icon,
};
use crate::markdown::{
    DiffLineKind, InlineSpan, MarkdownBlock, SyntaxKind, highlight_code_line, parse_diff_lines,
    parse_markdown,
};
use crate::theme::{ThemePalette, project_monogram_identity};
use crate::ui::ChatApp;
use crate::wire::TurnItem;

#[cfg(target_os = "macos")]
pub const MONO_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub const MONO_FONT: &str = "monospace";

/// Renders a deterministic project monogram tile matching `ProjectMonogram.tsx`
/// (`packages/shared/src/projectMonogram.ts` + `projectIconColors.ts`).
pub fn render_project_monogram(
    project_name: &str,
    size_px: f32,
    surface_bg: u32,
    palette: ThemePalette,
) -> AnyElement {
    let (initials, fg, bg) = project_monogram_identity(project_name, surface_bg, palette.is_dark);
    let radius = (size_px * 0.25).max(3.5);
    let font_size = (size_px * 0.50).max(7.0);
    div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .rounded(px(radius))
        .bg(rgb(bg))
        .flex()
        .items_center()
        .justify_center()
        .font_family(MONO_FONT)
        .text_size(px(font_size))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(fg))
        .child(initials)
        .into_any_element()
}

/// Returns `true` when `item` belongs inside a collapsible Sail work-log fold group.
pub fn is_work_log_item(item: &TurnItem) -> bool {
    matches!(
        item.item_type.as_str(),
        "reasoning"
            | "command_execution"
            | "file_change"
            | "file_search"
            | "web_search"
            | "dynamic_tool"
    )
}

/// Formats a millisecond duration identically to `packages/shared/src/orchestrationTimingCopy.ts`.
pub fn format_duration_ms(duration_ms: u64) -> String {
    if duration_ms < 1_000 {
        return format!("{}ms", duration_ms.max(1));
    }
    if duration_ms < 10_000 {
        let tenths = (duration_ms + 50) / 100;
        let whole = tenths / 10;
        let frac = tenths % 10;
        if frac == 0 {
            return format!("{whole}s");
        }
        return format!("{whole}.{frac}s");
    }
    let total_seconds = (duration_ms + 500) / 1_000;
    if total_seconds < 60 {
        return format!("{total_seconds}s");
    }
    let hours = total_seconds / 3_600;
    let minutes = (total_seconds % 3_600) / 60;
    let seconds = total_seconds % 60;
    if hours == 0 {
        format!("{minutes}m {seconds}s")
    } else if minutes > 0 {
        format!("{hours}h {minutes}m {seconds}s")
    } else if seconds > 0 {
        format!("{hours}h {seconds}s")
    } else {
        format!("{hours}h")
    }
}

/// Parses an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SS(.fff)Z`) into epoch milliseconds.
fn parse_iso_timestamp_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || (bytes[10] != b'T' && bytes[10] != b' ') {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: i64 = s[5..7].parse().ok()?;
    let day: i64 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let min: i64 = s[14..16].parse().ok()?;
    let sec: i64 = s[17..19].parse().ok()?;
    let mut ms: i64 = 0;
    if let Some(dot_rest) = s[19..].strip_prefix('.') {
        let digits: String = dot_rest
            .chars()
            .take_while(char::is_ascii_digit)
            .take(3)
            .collect();
        if !digits.is_empty() {
            let mut val: i64 = digits.parse().ok()?;
            for _ in digits.len()..3 {
                val *= 10;
            }
            ms = val;
        }
    }
    // Howard Hinnant civil-from-days algorithm (UTC).
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((((days * 24 + hour) * 60 + min) * 60 + sec) * 1_000 + ms)
}

fn work_group_elapsed_ms(app: &ChatApp, entries: &[(usize, &TurnItem)]) -> Option<u64> {
    let run_id = entries.iter().find_map(|(_, it)| it.run_id.as_deref());
    if let Some(rid) = run_id
        && let Some(run) = app
            .state
            .thread
            .as_ref()
            .and_then(|t| t.projection.as_ref())
            .and_then(|p| p.runs.iter().find(|r| r.id == rid))
        && let (Some(start), Some(end)) = (
            run.started_at
                .as_deref()
                .or(run.created_at.as_deref())
                .and_then(parse_iso_timestamp_ms),
            run.completed_at
                .as_deref()
                .or(run.updated_at.as_deref())
                .and_then(parse_iso_timestamp_ms),
        )
        && end > start
    {
        return Some((end - start) as u64);
    }

    let first_start = entries
        .iter()
        .filter_map(|(_, it)| it.created_at.as_deref().and_then(parse_iso_timestamp_ms))
        .min();
    let last_end = entries
        .iter()
        .filter_map(|(_, it)| {
            it.updated_at
                .as_deref()
                .or(it.created_at.as_deref())
                .and_then(parse_iso_timestamp_ms)
        })
        .max();
    match (first_start, last_end) {
        (Some(s), Some(e)) if e > s => Some((e - s) as u64),
        _ => None,
    }
}

/// Renders a contiguous run of work-log items as Sail's collapsible `TurnFoldTimelineRow`
/// (`Worked for … ›` with bottom hairline, expanding inline to show all individual work rows).
pub fn render_work_group_row(
    app: &ChatApp,
    group_key: &str,
    entries: &[(usize, &TurnItem)],
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let is_running = entries
        .iter()
        .any(|(_, it)| matches!(it.status.as_str(), "in_progress" | "running" | "pending"));
    let any_child_explicitly_expanded = entries
        .iter()
        .any(|(_, it)| app.state.expanded_items.contains(&it.id));
    let any_child_selected = app.state.transcript_selection.is_some_and(|sel| {
        let range = sel.range();
        entries.iter().any(|(idx, _)| range.contains(idx))
    });
    let expanded = is_running
        || any_child_explicitly_expanded
        || any_child_selected
        || app.state.expanded_work_groups.contains(group_key);

    let label = if is_running {
        app.state.locale.strings().working.to_owned()
    } else if let Some(ms) = work_group_elapsed_ms(app, entries) {
        format!("Worked for {}", format_duration_ms(ms))
    } else {
        "Worked".to_owned()
    };

    let key_owned = group_key.to_owned();
    let btn_id = SharedString::from(format!("work-group-{group_key}"));

    // Matches `TurnFoldTimelineRow` in `apps/web/src/components/chat/MessagesTimeline.tsx`:
    // `border-b border-border/60 pb-2 pe-0.5 pt-1` + outer `pb-1.5` (6px).
    let mut container = div().w_full().pb(px(6.)).flex().flex_col().child(
        div()
            .w_full()
            .pt_1()
            .pb_2()
            .pr(px(2.))
            .border_b_1()
            .border_color(rgb(palette.border_subtle))
            .flex()
            .items_center()
            .child(
                div()
                    .id(btn_id)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .px_1()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(14.))
                    .line_height(px(22.75))
                    .text_color(rgb(palette.fg_muted))
                    .hover(move |st| st.text_color(rgb(palette.fg_primary)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_work_group(key_owned.clone(), cx);
                    }))
                    .child(label)
                    .child(icon(
                        if expanded {
                            ICON_CHEVRON_DOWN
                        } else {
                            ICON_CHEVRON_RIGHT
                        },
                        14.,
                        palette.fg_muted,
                    )),
            ),
    );

    if expanded {
        let mut inner_rows = div().w_full().pt_1p5().flex().flex_col().gap_1();
        for &(idx, item) in entries {
            inner_rows = inner_rows.child(render_timeline_item(app, idx, item, false, palette, cx));
        }
        container = container.child(inner_rows);
    }

    container.into_any_element()
}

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
            (lines as f32 * 22.75 + 48.0).min(1200.0)
        }
        "command_execution" | "file_change" | "reasoning" | "dynamic_tool" | "file_search"
        | "web_search" => {
            if expanded {
                200.0
            } else {
                30.0
            }
        }
        "todo_list" => (item.steps.len() as f32 * 24.0 + 48.0).min(360.0),
        "checkpoint" | "fork" => 32.0,
        _ => 48.0,
    }
}

pub fn render_timeline_item(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    is_final_assistant: bool,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let selected = app
        .state
        .transcript_selection
        .is_some_and(|sel| sel.range().contains(&index));

    let inner: AnyElement = match item.item_type.as_str() {
        "user_message" => render_user_message(app, index, item, palette, cx),
        "assistant_message" => {
            render_assistant_message(app, index, item, is_final_assistant, palette, cx)
        }
        "reasoning" => render_reasoning_row(app, index, item, palette, cx),
        "command_execution" => render_command_row(app, index, item, palette, cx),
        "file_change" => render_file_change_row(app, index, item, palette, cx),
        "file_search" => render_file_search_row(app, index, item, palette, cx),
        "web_search" => render_web_search_row(app, index, item, palette, cx),
        "dynamic_tool" => render_dynamic_tool_row(app, index, item, palette, cx),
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

fn ghost_icon_btn_style(
    el: gpui::Stateful<gpui::Div>,
    palette: ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    el.w(px(24.))
        .h(px(24.))
        .rounded_md()
        .flex()
        .items_center()
        .justify_center()
        .hover(move |st| st.bg(rgb(palette.bg_row_hover)))
        .cursor_pointer()
}

fn render_user_message(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let text = item.text.clone().unwrap_or_default();
    // Exact match to Sail `TimelineUserMessageRow.tsx`:
    // right-aligned, max-w-[80%] (~588px), rounded-2xl (16px), px-3 py-2 (single-line h=36px),
    // bg_message_user, NO resting action buttons below the bubble (Electron hides them at opacity-0).
    let mut bubble = div()
        .max_w(px(588.))
        .rounded_2xl()
        .bg(rgb(palette.bg_message_user))
        .px_3()
        .py(px(7.))
        .flex()
        .flex_col()
        .gap_2()
        .text_size(px(14.))
        .line_height(px(22.))
        .text_color(rgb(palette.fg_primary));

    if !item.attachments.is_empty() {
        let mut chips = div().flex().flex_wrap().gap_1p5();
        for att in &item.attachments {
            chips = chips.child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .bg(rgb(palette.bg_chip))
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(11.5))
                    .text_color(rgb(palette.fg_secondary))
                    .child(icon(ICON_PAPERCLIP, 11.5, palette.fg_muted))
                    .child(att.name.clone()),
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
            palette.fg_primary,
            palette,
            cx,
        ));
    }

    div()
        .w_full()
        .pb_4()
        .flex()
        .flex_col()
        .items_end()
        .child(bubble)
        .into_any_element()
}

fn render_assistant_message(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    is_final_assistant: bool,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let text = item.text.clone().unwrap_or_default();
    let streaming = item.streaming.unwrap_or(false);
    let copy_text = text.clone();
    let s = app.state.locale.strings();
    let run_id = item.run_id.clone();

    // Matches Sail `TimelineAssistantMessageRow.tsx` (`AssistantMessageMeta`):
    // `px-1 py-0.5 pb-4`, prose color `fg_prose` (foreground/80), hover-revealed action bar
    // (`opacity-0 group-hover/assistant:opacity-100`).
    div()
        .group("assistant-msg")
        .w_full()
        .px_1()
        .pt(px(2.))
        .pb_4()
        .flex()
        .flex_col()
        .child(render_markdown_blocks(
            app,
            &format!("a-{index}"),
            &text,
            streaming,
            palette.fg_prose,
            palette,
            cx,
        ))
        .when(is_final_assistant && !streaming && !text.is_empty(), |el| {
            el.child(
                div()
                    .mt_1p5()
                    .h(px(24.))
                    .opacity(0.)
                    .group_hover("assistant-msg", |st| st.opacity(1.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ghost_icon_btn_style(
                            div()
                                .id(("copy-assistant-msg", index))
                                .role(Role::Button)
                                .aria_label(s.copy),
                            palette,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_text_to_clipboard(copy_text.clone(), None, cx);
                        }))
                        .child(icon(ICON_COPY, 12., palette.fg_muted)),
                    )
                    .when(app.state.can_operate(), |bar| {
                        let fork_run_id = run_id.clone();
                        bar.child(
                            ghost_icon_btn_style(
                                div()
                                    .id(("fork-from-msg", index))
                                    .role(Role::Button)
                                    .aria_label(s.fork),
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.fork_thread(fork_run_id.clone(), cx);
                            }))
                            .child(icon(
                                ICON_GIT_FORK,
                                12.,
                                palette.fg_muted,
                            )),
                        )
                    })
                    .child(
                        ghost_icon_btn_style(
                            div()
                                .id(("select-assistant-msg", index))
                                .role(Role::Button)
                                .aria_label("Reply"),
                            palette,
                        )
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            if event.modifiers().shift {
                                this.extend_transcript_selection(index, cx);
                            } else {
                                this.toggle_transcript_selection(index, cx);
                            }
                        }))
                        .child(icon(ICON_REPLY, 12., palette.fg_muted)),
                    ),
            )
        })
        .into_any_element()
}

pub fn render_markdown_blocks(
    app: &ChatApp,
    prefix: &str,
    markdown: &str,
    streaming: bool,
    body_color: u32,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let blocks = parse_markdown(markdown);
    if blocks.is_empty() {
        let label = if streaming { "▍" } else { "" };
        return div()
            .text_color(rgb(body_color))
            .child(SharedString::from(label))
            .into_any_element();
    }

    let mut container = div().w_full().flex().flex_col().gap_3();
    let total = blocks.len();
    for (b_idx, block) in blocks.into_iter().enumerate() {
        let is_last = b_idx + 1 == total;
        match block {
            MarkdownBlock::Heading { level, spans } => {
                // Exact match to `ChatMarkdown.tsx` / `chat-markdown`:
                // H2 = 600 18px/23.4px (`text-lg font-semibold leading-[1.3]`).
                let (size, lh) = match level {
                    1 => (px(20.), px(26.)),
                    2 => (px(18.), px(23.4)),
                    3 => (px(15.5), px(21.)),
                    _ => (px(14.), px(20.)),
                };
                container = container.child(
                    div()
                        .when(b_idx > 0, |el| el.pt_1())
                        .text_size(size)
                        .line_height(lh)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_primary))
                        .child(render_inline_spans(&spans, palette)),
                );
            }
            MarkdownBlock::Paragraph(spans) => {
                let mut row = div()
                    .w_full()
                    .text_size(px(14.))
                    .line_height(px(22.75))
                    .text_color(rgb(body_color))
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
                    .py_0p5()
                    .border_l_2()
                    .border_color(rgb(palette.border_strong))
                    .flex()
                    .flex_col()
                    .gap_1();
                for spans in lines {
                    quote = quote.child(
                        div()
                            .text_size(px(13.5))
                            .line_height(px(21.))
                            .text_color(rgb(palette.fg_secondary))
                            .child(render_inline_spans(&spans, palette)),
                    );
                }
                container = container.child(quote);
            }
            MarkdownBlock::BulletList(items) => {
                let mut list = div().w_full().flex().flex_col().gap_1p5().pl_1();
                for spans in items {
                    list = list.child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2p5()
                            .text_size(px(14.))
                            .line_height(px(22.75))
                            .child(div().text_color(rgb(palette.fg_muted)).child("•"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(body_color))
                                    .child(render_inline_spans(&spans, palette)),
                            ),
                    );
                }
                container = container.child(list);
            }
            MarkdownBlock::OrderedList { start, items } => {
                let mut list = div().w_full().flex().flex_col().gap_1p5().pl_1();
                for (offset, spans) in items.into_iter().enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2p5()
                            .text_size(px(14.))
                            .line_height(px(22.75))
                            .child(
                                div()
                                    .text_color(rgb(palette.fg_muted))
                                    .child(format!("{}.", start + offset)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(body_color))
                                    .child(render_inline_spans(&spans, palette)),
                            ),
                    );
                }
                container = container.child(list);
            }
            MarkdownBlock::Table { headers, rows } => {
                let table_key = format!("{prefix}-tbl-{b_idx}");
                container = container.child(render_markdown_table(
                    app, &table_key, &headers, &rows, palette, cx,
                ));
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
                            color: Some(rgb(palette.fg_primary).into()),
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
                            background_color: Some(rgb(palette.bg_chip).into()),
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

fn plain_text_of_spans(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        match s {
            InlineSpan::Text(t)
            | InlineSpan::Bold(t)
            | InlineSpan::Italic(t)
            | InlineSpan::Strike(t)
            | InlineSpan::Code(t) => out.push_str(t),
            InlineSpan::Link { label, .. } => out.push_str(label),
        }
    }
    out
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

    // Matches `MarkdownCodeBlockFrame` (`MarkdownCodeBlock.tsx`): single seamless `bg_code`
    // surface (`rounded-lg`), light-only `border_subtle`, header `pt-1.5 pr-1.5 pb-0 pl-3`
    // (`lang` 11px mono + 24x24 `TextWrap` & `Copy`), `<pre>` `px-3 pt-2 pb-3` `13px/20px`.
    div()
        .w_full()
        .rounded_lg()
        .bg(rgb(palette.bg_markdown_code))
        .when(!palette.is_dark, |el| {
            el.border_1().border_color(rgb(palette.border_subtle))
        })
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .pt_1p5()
                .pr_1p5()
                .pb_0()
                .pl_3()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(11.))
                        .text_color(rgb(palette.fg_muted))
                        .child(lang_label.to_owned()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_0p5()
                        .child(
                            ghost_icon_btn_style(
                                div()
                                    .id(SharedString::from(format!("wrap-{block_key}")))
                                    .role(Role::Button)
                                    .aria_label(if wrapped { s.unwrapped } else { s.wrap }),
                                palette,
                            )
                            .when(wrapped, |el| el.bg(rgb(palette.bg_row_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_code_wrap(key_wrap.clone(), cx);
                            }))
                            .child(icon(
                                ICON_WRAP_TEXT,
                                12.,
                                if wrapped {
                                    palette.fg_primary
                                } else {
                                    palette.fg_muted
                                },
                            )),
                        )
                        .child(
                            ghost_icon_btn_style(
                                div()
                                    .id(SharedString::from(format!("copy-{block_key}")))
                                    .role(Role::Button)
                                    .aria_label(if copied { s.copied } else { s.copy }),
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_text_to_clipboard(
                                    code_for_copy.clone(),
                                    Some(key_copy.clone()),
                                    cx,
                                );
                            }))
                            .child(icon(
                                if copied { ICON_CHECK } else { ICON_COPY },
                                12.,
                                if copied {
                                    palette.success_fg
                                } else {
                                    palette.fg_muted
                                },
                            )),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .px_3()
                .pt_2()
                .pb_3()
                .font_family(MONO_FONT)
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(rgb(palette.fg_primary))
                .when(!wrapped, |el| el.whitespace_nowrap())
                .overflow_hidden()
                .child(StyledText::new(SharedString::from(combined)).with_highlights(highlights)),
        )
        .into_any_element()
}

fn render_markdown_table(
    app: &ChatApp,
    table_key: &str,
    headers: &[Vec<InlineSpan>],
    rows: &[Vec<Vec<InlineSpan>>],
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let s = app.state.locale.strings();
    let mut tsv_lines = Vec::with_capacity(rows.len() + 1);
    tsv_lines.push(
        headers
            .iter()
            .map(|c| plain_text_of_spans(c))
            .collect::<Vec<_>>()
            .join("\t"),
    );
    for row in rows {
        tsv_lines.push(
            row.iter()
                .map(|c| plain_text_of_spans(c))
                .collect::<Vec<_>>()
                .join("\t"),
        );
    }
    let table_copy = tsv_lines.join("\n");
    let copy_id = SharedString::from(format!("copy-{table_key}"));

    // Matches Sail's clean bare markdown table (`th`: 600 14px py-[8.5px], `td`: 400 14px py-[8px])
    // with content-proportional column weights matching HTML auto-table layout, plus
    // right-aligned 24x24 `Copy` button below the table.
    let col_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    let mut col_weights: Vec<f32> = vec![8.0; col_count];
    for (idx, cell) in headers.iter().enumerate() {
        let len = plain_text_of_spans(cell).chars().count() as f32;
        col_weights[idx] = col_weights[idx].max(len.clamp(8.0, 36.0));
    }
    for row in rows {
        for (idx, cell) in row.iter().enumerate() {
            if idx < col_weights.len() {
                let len = plain_text_of_spans(cell).chars().count() as f32;
                col_weights[idx] = col_weights[idx].max(len.clamp(8.0, 36.0));
            }
        }
    }

    let mut table = div().w_full().my_1().flex().flex_col();

    let mut header_row = div()
        .w_full()
        .flex()
        .border_b_1()
        .border_color(rgb(palette.border_input));
    for (idx, cell) in headers.iter().enumerate() {
        let weight = col_weights.get(idx).copied().unwrap_or(10.0);
        header_row = header_row.child(
            div()
                .flex_basis(px(0.))
                .flex_grow(weight)
                .min_w_0()
                .pr_3()
                .py(px(8.5))
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg_primary))
                .child(render_inline_spans(cell, palette)),
        );
    }
    table = table.child(header_row);

    for row in rows {
        let mut r = div()
            .w_full()
            .flex()
            .border_b_1()
            .border_color(rgb(palette.border_subtle));
        for (idx, cell) in row.iter().enumerate() {
            let weight = col_weights.get(idx).copied().unwrap_or(10.0);
            r = r.child(
                div()
                    .flex_basis(px(0.))
                    .flex_grow(weight)
                    .min_w_0()
                    .pr_3()
                    .py(px(8.5))
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(rgb(palette.fg_prose))
                    .child(render_inline_spans(cell, palette)),
            );
        }
        table = table.child(r);
    }

    table = table.child(
        div().w_full().pt_1().flex().justify_end().child(
            ghost_icon_btn_style(
                div().id(copy_id).role(Role::Button).aria_label(s.copy),
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_text_to_clipboard(table_copy.clone(), None, cx);
            }))
            .child(icon(ICON_COPY, 12., palette.fg_muted)),
        ),
    );

    table.into_any_element()
}

// ---------------------------------------------------------------------------
// Work-Log Rows (matching Sail's `WorkLog.tsx` compact borderless rows)
// ---------------------------------------------------------------------------

fn work_log_detail_box(palette: ThemePalette) -> gpui::Div {
    div()
        .ml(px(28.))
        .mt_1p5()
        .rounded_lg()
        .bg(rgb(palette.bg_code))
        .when(!palette.is_dark, |el| {
            el.border_1().border_color(rgb(palette.border_subtle))
        })
        .overflow_hidden()
        .flex()
        .flex_col()
}

fn render_reasoning_row(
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
    let preview: String = text.lines().next().unwrap_or("").chars().take(80).collect();

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-reasoning", index))
                .role(Role::Button)
                .aria_label(s.thinking)
                .w_full()
                .min_h(px(26.))
                .px_0p5()
                .py_0p5()
                .rounded_md()
                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_item_expanded(item_id.clone(), false, cx);
                }))
                .child(
                    div()
                        .w(px(22.))
                        .h(px(22.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(ICON_SPARKLES, 13.5, palette.fg_secondary_label)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(rgb(palette.fg_secondary_label))
                                .child(s.thinking),
                        )
                        .when(!expanded && !preview.is_empty(), |el| {
                            el.child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(12.5))
                                    .text_color(rgb(palette.fg_muted))
                                    .child(preview),
                            )
                        }),
                )
                .child(icon(
                    if expanded {
                        ICON_CHEVRON_DOWN
                    } else {
                        ICON_CHEVRON_RIGHT
                    },
                    13.,
                    palette.fg_muted,
                )),
        )
        .when(expanded && !text.is_empty(), |el| {
            el.child(
                div()
                    .ml(px(28.))
                    .mt_1()
                    .pl_3()
                    .border_l_2()
                    .border_color(rgb(palette.border_subtle))
                    .text_size(px(13.))
                    .text_color(rgb(palette.fg_secondary))
                    .child(render_markdown_blocks(
                        app,
                        &format!("r-{index}"),
                        &text,
                        false,
                        palette.fg_secondary,
                        palette,
                        cx,
                    )),
            )
        })
        .into_any_element()
}

fn render_command_row(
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
    let (icon_color, status_note): (u32, Option<(String, u32)>) =
        match (item.status.as_str(), item.exit_code) {
            ("in_progress" | "running" | "pending", _) => (
                palette.primary,
                Some(("running".to_owned(), palette.primary)),
            ),
            (_, Some(code)) if code != 0 => (
                palette.error_fg,
                Some((format!("exit {code}"), palette.error_fg)),
            ),
            ("failed" | "error", _) => (
                palette.error_fg,
                Some(("failed".to_owned(), palette.error_fg)),
            ),
            _ => (palette.fg_secondary_label, None),
        };

    let load_item_id = item.id.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-cmd", index))
                .role(Role::Button)
                .aria_label(format!("Command {cmd_text}"))
                .w_full()
                .min_h(px(26.))
                .px_0p5()
                .py_0p5()
                .rounded_md()
                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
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
                        .gap_1p5()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .w(px(22.))
                                .h(px(22.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(ICON_TERMINAL, 13.5, icon_color)),
                        )
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(rgb(palette.fg_secondary_label))
                                .child("Ran"),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .font_family(MONO_FONT)
                                .text_size(px(12.5))
                                .text_color(rgb(palette.fg_secondary))
                                .child(cmd_text),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when_some(status_note, |el, (label, color)| {
                            el.child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.))
                                    .text_color(rgb(color))
                                    .child(label),
                            )
                        })
                        .child(icon(
                            if expanded {
                                ICON_CHEVRON_DOWN
                            } else {
                                ICON_CHEVRON_RIGHT
                            },
                            13.,
                            palette.fg_muted,
                        )),
                ),
        )
        .when(expanded, |card| {
            card.child(
                work_log_detail_box(palette)
                    .px_3()
                    .py_2()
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
                                .self_start()
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(palette.border_input))
                                .bg(rgb(palette.bg_card))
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
                                .line_height(px(18.))
                                .text_color(rgb(palette.fg_secondary))
                                .child(SharedString::from(out)),
                        )
                        .child(
                            div().flex().justify_end().child(
                                ghost_icon_btn_style(
                                    div()
                                        .id(("copy-cmd-out", index))
                                        .role(Role::Button)
                                        .aria_label(s.copy),
                                    palette,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_text_to_clipboard(copy_out.clone(), None, cx);
                                }))
                                .child(icon(
                                    ICON_COPY,
                                    12.5,
                                    palette.fg_muted,
                                )),
                            ),
                        )
                    }),
            )
        })
        .into_any_element()
}

fn render_file_change_row(
    app: &ChatApp,
    index: usize,
    item: &TurnItem,
    palette: ThemePalette,
    cx: &mut Context<ChatApp>,
) -> AnyElement {
    let s = app.state.locale.strings();
    let recorded_target = app.recorded_diff_target_for(&item.id);
    let native_inspector = recorded_target.is_some();
    let recorded_labels = app.state.locale.recorded_diff();
    let diff_lines = parse_diff_lines(
        item.diff_str.as_deref(),
        item.old_str.as_deref(),
        item.new_str.as_deref(),
    );
    let default_open = !native_inspector && !diff_lines.is_empty() && diff_lines.len() <= 24;
    let toggled = app.state.expanded_items.contains(&item.id);
    let expanded = if default_open { !toggled } else { toggled };
    let item_id = item.id.clone();
    let file_name = item
        .file_name
        .clone()
        .or_else(|| item.title.clone())
        .unwrap_or_else(|| "File change".to_owned());
    let file_name = if native_inspector {
        crate::diff_panel::workspace_relative_label(&file_name, app.state.active_thread_cwd())
    } else {
        file_name
    };
    let inspector_file_name = file_name.clone();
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

    let mut row = div().w_full().flex().flex_col().child(
        div()
            .id(("toggle-diff", index))
            .role(Role::Button)
            .aria_label(format!("{} {file_name}", recorded_labels.diff))
            .w_full()
            .min_h(px(26.))
            .px_0p5()
            .py_0p5()
            .rounded_md()
            .hover(|st| st.bg(rgb(palette.bg_row_hover)))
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
                    .gap_1p5()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .w(px(22.))
                            .h(px(22.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(ICON_FILE_DIFF, 13.5, palette.fg_secondary_label)),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(rgb(palette.fg_secondary_label))
                            .child("Edited"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(MONO_FONT)
                            .text_size(px(12.5))
                            .text_color(rgb(palette.fg_primary))
                            .child(file_name),
                    )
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
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(!native_inspector && !diff_copy.is_empty(), |el| {
                        el.child(
                            ghost_icon_btn_style(
                                div()
                                    .id(("copy-diff", index))
                                    .role(Role::Button)
                                    .aria_label(s.copy),
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.copy_text_to_clipboard(diff_copy.clone(), None, cx);
                            }))
                            .child(icon(
                                ICON_COPY,
                                12.5,
                                palette.fg_muted,
                            )),
                        )
                    })
                    .child(icon(
                        if expanded {
                            ICON_CHEVRON_DOWN
                        } else {
                            ICON_CHEVRON_RIGHT
                        },
                        13.,
                        palette.fg_muted,
                    )),
            ),
    );

    if expanded && let Some(target) = recorded_target {
        row = row.child(
            work_log_detail_box(palette)
                .px_2()
                .py_2()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(12.))
                        .text_color(rgb(palette.fg_muted))
                        .child(inspector_file_name),
                )
                .child(
                    div()
                        .id(("open-recorded-diff", index))
                        .role(Role::Button)
                        .aria_label(recorded_labels.open_diff)
                        .h(px(24.))
                        .px_2()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(palette.border_subtle))
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(palette.bg_row_hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_recorded_diff(target.clone(), cx);
                        }))
                        .child(recorded_labels.open_diff),
                ),
        );
    } else if expanded && !diff_lines.is_empty() {
        let mut diff_body = work_log_detail_box(palette)
            .py_1()
            .font_family(MONO_FONT)
            .text_size(px(12.))
            .line_height(px(18.));
        for line in diff_lines {
            let (bg, fg) = match line.kind {
                DiffLineKind::Add => (palette.diff_add_bg, palette.diff_add_fg),
                DiffLineKind::Delete => (palette.diff_del_bg, palette.diff_del_fg),
                DiffLineKind::Hunk => (palette.diff_hunk_bg, palette.diff_hunk_fg),
                DiffLineKind::Context | DiffLineKind::Metadata => {
                    (palette.bg_code, palette.fg_secondary)
                }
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
        row = row.child(diff_body);
    }

    row.into_any_element()
}

fn render_file_search_row(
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
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-fsearch", index))
                .role(Role::Button)
                .aria_label(format!("Search {pattern}"))
                .w_full()
                .min_h(px(26.))
                .px_0p5()
                .py_0p5()
                .rounded_md()
                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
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
                        .gap_1p5()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .w(px(22.))
                                .h(px(22.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(ICON_SEARCH, 13.5, palette.fg_secondary_label)),
                        )
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(rgb(palette.fg_secondary_label))
                                .child(format!("Searched {pattern}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.fg_muted))
                                .child(format!("{} matches", results.len())),
                        )
                        .child(icon(
                            if expanded {
                                ICON_CHEVRON_DOWN
                            } else {
                                ICON_CHEVRON_RIGHT
                            },
                            13.,
                            palette.fg_muted,
                        )),
                ),
        )
        .when(expanded && !results.is_empty(), |card| {
            let mut list = work_log_detail_box(palette).px_3().py_2().gap_1();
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

fn render_web_search_row(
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
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-wsearch", index))
                .role(Role::Button)
                .aria_label(format!("Web search {title}"))
                .w_full()
                .min_h(px(26.))
                .px_0p5()
                .py_0p5()
                .rounded_md()
                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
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
                        .gap_1p5()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .w(px(22.))
                                .h(px(22.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(ICON_GLOBE, 13.5, palette.fg_secondary_label)),
                        )
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(rgb(palette.fg_secondary_label))
                                .child(format!("Web search · {title}")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(rgb(palette.fg_muted))
                                .child(format!("{} results", results.len())),
                        )
                        .child(icon(
                            if expanded {
                                ICON_CHEVRON_DOWN
                            } else {
                                ICON_CHEVRON_RIGHT
                            },
                            13.,
                            palette.fg_muted,
                        )),
                ),
        )
        .when(expanded && !results.is_empty(), |card| {
            let mut list = work_log_detail_box(palette).px_3().py_2().gap_1();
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

fn render_dynamic_tool_row(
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
        .flex()
        .flex_col()
        .child(
            div()
                .id(("toggle-tool", index))
                .role(Role::Button)
                .aria_label(format!("Tool {name}"))
                .w_full()
                .min_h(px(26.))
                .px_0p5()
                .py_0p5()
                .rounded_md()
                .hover(|st| st.bg(rgb(palette.bg_row_hover)))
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
                        .gap_1p5()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .w(px(22.))
                                .h(px(22.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(ICON_WRENCH, 13.5, palette.fg_secondary_label)),
                        )
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(rgb(palette.fg_secondary_label))
                                .child("Called"),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(12.5))
                                .text_color(rgb(palette.fg_secondary))
                                .child(name),
                        ),
                )
                .child(icon(
                    if expanded {
                        ICON_CHEVRON_DOWN
                    } else {
                        ICON_CHEVRON_RIGHT
                    },
                    13.,
                    palette.fg_muted,
                )),
        )
        .when(expanded, |card| {
            card.child(
                work_log_detail_box(palette)
                    .px_3()
                    .py_2()
                    .gap_1p5()
                    .when(loading, |el| {
                        el.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(palette.fg_muted))
                                .child(s.loading),
                        )
                    })
                    .when(!loading && needs_load, |el| {
                        el.child(
                            div()
                                .id(("load-tool-output", index))
                                .role(Role::Button)
                                .aria_label(s.load_output)
                                .self_start()
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(palette.border_input))
                                .bg(rgb(palette.bg_card))
                                .text_size(px(12.))
                                .text_color(rgb(palette.fg_primary))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.request_turn_item_load(load_item_id.clone(), cx);
                                }))
                                .child(s.load_output),
                        )
                    })
                    .when_some(output, |el, out| {
                        el.child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(rgb(palette.fg_secondary))
                                .child(SharedString::from(out)),
                        )
                    }),
            )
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
        .pb_4()
        .child(
            div()
                .w_full()
                .rounded_xl()
                .border_1()
                .border_color(rgb(palette.border_card))
                .bg(rgb(palette.bg_card))
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px_3p5()
                        .py_2()
                        .border_b_1()
                        .border_color(rgb(palette.border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(icon(ICON_LIST_CHECKS, 14., palette.primary))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg_primary))
                                        .child(
                                            item.title
                                                .clone()
                                                .unwrap_or_else(|| "Proposed Plan".to_owned()),
                                        ),
                                ),
                        )
                        .child(
                            ghost_icon_btn_style(
                                div()
                                    .id(("copy-plan", index))
                                    .role(Role::Button)
                                    .aria_label(s.copy),
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_text_to_clipboard(copy_md.clone(), None, cx);
                            }))
                            .child(icon(
                                ICON_COPY,
                                12.5,
                                palette.fg_muted,
                            )),
                        ),
                )
                .child(div().px_4().py_3().child(render_markdown_blocks(
                    app,
                    &format!("plan-{index}"),
                    &md,
                    false,
                    palette.fg_prose,
                    palette,
                    cx,
                ))),
        )
        .into_any_element()
}

fn render_todo_list_card(item: &TurnItem, palette: ThemePalette) -> AnyElement {
    let mut list = div()
        .w_full()
        .rounded_xl()
        .border_1()
        .border_color(rgb(palette.border_card))
        .bg(rgb(palette.bg_card))
        .px_3p5()
        .py_2p5()
        .flex()
        .flex_col()
        .gap_1p5();

    if let Some(exp) = &item.explanation
        && !exp.is_empty()
    {
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(icon(ICON_LIST_CHECKS, 13.5, palette.fg_muted))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg_primary))
                        .child(exp.clone()),
                ),
        );
    }

    for step in &item.steps {
        let (icon_path, color) = match step.status.as_str() {
            "completed" => (ICON_CHECK_CIRCLE, palette.success_fg),
            "in_progress" => (ICON_CIRCLE, palette.primary),
            _ => (ICON_CIRCLE, palette.fg_muted),
        };
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icon(icon_path, 13.5, color))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(palette.fg_secondary))
                        .child(step.step.clone()),
                ),
        );
    }
    div().w_full().pb_3().child(list).into_any_element()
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
        .min_h(px(26.))
        .px_0p5()
        .py_0p5()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .child(
                    div()
                        .w(px(22.))
                        .h(px(22.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(ICON_CHECK_CIRCLE, 13.5, badge_color)),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(palette.fg_secondary_label))
                        .child(format!("{kind} · {summary}")),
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
        .title
        .clone()
        .or_else(|| item.summary.clone())
        .unwrap_or_else(|| {
            if item.item_type == "fork" {
                "Thread forked".to_owned()
            } else {
                "Checkpoint".to_owned()
            }
        });
    div()
        .w_full()
        .py_1()
        .pb_3()
        .flex()
        .items_center()
        .gap_3()
        .child(div().flex_1().h(px(1.)).bg(rgb(palette.border_subtle)))
        .child(
            div()
                .px_2p5()
                .py_0p5()
                .rounded_full()
                .flex()
                .items_center()
                .gap_1()
                .text_size(px(11.5))
                .text_color(rgb(palette.fg_muted))
                .when(item.item_type == "fork", |el| {
                    el.child(icon(ICON_GIT_FORK, 11.5, palette.fg_muted))
                })
                .child(label),
        )
        .child(div().flex_1().h(px(1.)).bg(rgb(palette.border_subtle)))
        .into_any_element()
}

fn render_notice_card(text: String, is_error: bool, palette: ThemePalette) -> AnyElement {
    let (bg, border, fg) = if is_error {
        (palette.error_bg, palette.error_border, palette.error_fg)
    } else {
        (palette.bg_card, palette.border_subtle, palette.fg_secondary)
    };
    div()
        .w_full()
        .pb_3()
        .child(
            div()
                .w_full()
                .rounded_lg()
                .border_1()
                .border_color(rgb(border))
                .bg(rgb(bg))
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.5))
                .text_color(rgb(fg))
                .when(is_error, |el| el.child(icon(ICON_ALERT_CIRCLE, 14., fg)))
                .child(text),
        )
        .into_any_element()
}

pub fn write_clipboard_text(text: String, cx: &mut Context<ChatApp>) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}
