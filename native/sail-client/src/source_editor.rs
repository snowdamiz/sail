use std::{collections::VecDeque, ops::Range, sync::Arc};

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementInputHandler,
    EntityInputHandler, EventEmitter, FocusHandle, KeyBinding, MouseButton, Pixels, Point, Role,
    ScrollDelta, ShapedLine, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, actions,
    canvas, div, fill, font, point, prelude::*, px, rgb, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::composer::byte_offset;
use crate::highlights::{HighlightSpan, SyntaxTheme, highlight_document};
use crate::theme::{ThemePalette, source_gutter_color};
use crate::ui_cards::MONO_FONT;

const MAX_EDIT_BYTES: usize = 1024 * 1024;
const MAX_HISTORY_BYTES: usize = 8 * 1024 * 1024;
const MAX_HISTORY_ENTRIES: usize = 64;
const LINE_HEIGHT: f32 = 20.;
const FONT_SIZE: f32 = 13.;
const CONTENT_PADDING: f32 = 8.;
const INLINE_HIGHLIGHT_BYTES: usize = 16 * 1024;

fn syntax_theme(palette: ThemePalette) -> SyntaxTheme {
    if palette.is_dark {
        SyntaxTheme::Dark
    } else {
        SyntaxTheme::Light
    }
}

actions!(
    source_editor,
    [
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectAll,
        Backspace,
        Delete,
        Copy,
        Cut,
        Paste,
        Newline,
        Indent,
        Undo,
        Redo
    ]
);

pub fn bind_source_editor_keys(cx: &mut App) {
    let context = Some("SourceEditor");
    let mac = cx.platform_info().is_mac();
    cx.bind_keys([
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new(if mac { "cmd-a" } else { "ctrl-a" }, SelectAll, context),
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new(if mac { "cmd-c" } else { "ctrl-c" }, Copy, context),
        KeyBinding::new(if mac { "cmd-x" } else { "ctrl-x" }, Cut, context),
        KeyBinding::new(if mac { "cmd-v" } else { "ctrl-v" }, Paste, context),
        KeyBinding::new("enter", Newline, context),
        KeyBinding::new("tab", Indent, context),
        KeyBinding::new(if mac { "cmd-z" } else { "ctrl-z" }, Undo, context),
        KeyBinding::new(
            if mac { "cmd-shift-z" } else { "ctrl-shift-z" },
            Redo,
            context,
        ),
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EditSnapshot {
    text: String,
    anchor: usize,
    caret: usize,
}

#[derive(Debug, Default)]
struct History {
    entries: VecDeque<EditSnapshot>,
    bytes: usize,
}

impl History {
    fn push(&mut self, entry: EditSnapshot) {
        let length = entry.text.len();
        while self.entries.len() >= MAX_HISTORY_ENTRIES || self.bytes + length > MAX_HISTORY_BYTES {
            let Some(old) = self.entries.pop_front() else {
                return;
            };
            self.bytes -= old.text.len();
        }
        self.bytes += length;
        self.entries.push_back(entry);
    }
    fn pop(&mut self) -> Option<EditSnapshot> {
        let entry = self.entries.pop_back()?;
        self.bytes -= entry.text.len();
        Some(entry)
    }
}

#[derive(Debug)]
pub struct SourceBuffer {
    current: EditSnapshot,
    lines: Vec<Range<usize>>,
    marked: Option<Range<usize>>,
    composition_start: Option<EditSnapshot>,
    undo: History,
    redo: History,
    crlf: bool,
    editable: bool,
}

impl SourceBuffer {
    pub fn new(text: String, editable: bool) -> Self {
        let crlf = text.contains("\r\n") && !text.replace("\r\n", "").contains('\n');
        let editable = editable && text.len() <= MAX_EDIT_BYTES;
        let lines = line_ranges(&text);
        Self {
            current: EditSnapshot {
                text,
                anchor: 0,
                caret: 0,
            },
            lines,
            marked: None,
            composition_start: None,
            undo: History::default(),
            redo: History::default(),
            crlf,
            editable,
        }
    }
    pub fn text(&self) -> &str {
        &self.current.text
    }
    pub fn editable(&self) -> bool {
        self.editable
    }
    fn selection(&self) -> Range<usize> {
        self.current.anchor.min(self.current.caret)..self.current.anchor.max(self.current.caret)
    }
    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        self.text()[..range.start].encode_utf16().count()
            ..self.text()[..range.end].encode_utf16().count()
    }
    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        let start = byte_offset(self.text(), range.start);
        start..byte_offset(self.text(), range.end).max(start)
    }
    fn select(&mut self, anchor: usize, caret: usize) {
        self.current.anchor = anchor;
        self.current.caret = caret;
    }
    fn adjacent(&self, forward: bool) -> usize {
        let mut boundaries = self.text().grapheme_indices(true).map(|(index, _)| index);
        if forward {
            boundaries
                .find(|index| *index > self.current.caret)
                .unwrap_or(self.text().len())
        } else {
            boundaries
                .rev()
                .find(|index| *index < self.current.caret)
                .unwrap_or(0)
        }
    }
    fn horizontal(&mut self, forward: bool, extend: bool) {
        let selection = self.selection();
        let caret = if !extend && !selection.is_empty() {
            if forward {
                selection.end
            } else {
                selection.start
            }
        } else {
            self.adjacent(forward)
        };
        self.select(if extend { self.current.anchor } else { caret }, caret);
    }
    fn row_for(&self, offset: usize) -> usize {
        self.lines
            .partition_point(|line| line.start <= offset)
            .saturating_sub(1)
    }
    fn vertical(&mut self, down: bool, extend: bool) {
        let row = self.row_for(self.current.caret);
        let line = &self.lines[row];
        let column = self.text()[line.start..self.current.caret.min(line.end)]
            .graphemes(true)
            .count();
        let target = if down {
            (row + 1).min(self.lines.len() - 1)
        } else {
            row.saturating_sub(1)
        };
        let line = &self.lines[target];
        let caret = self.text()[line.clone()]
            .grapheme_indices(true)
            .nth(column)
            .map_or(line.end, |(index, _)| line.start + index);
        self.select(if extend { self.current.anchor } else { caret }, caret);
    }
    fn line_edge(&mut self, end: bool) {
        let line = &self.lines[self.row_for(self.current.caret)];
        let caret = if end { line.end } else { line.start };
        self.select(caret, caret);
    }
    fn normalized(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.crlf {
            text.replace('\n', "\r\n")
        } else {
            text
        }
    }
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        composition: Option<Range<usize>>,
    ) -> bool {
        if !self.editable {
            return false;
        }
        let range = range
            .map(|range| self.bytes(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let text = self.normalized(text);
        if self.text().len() - range.len() + text.len() > MAX_EDIT_BYTES {
            return false;
        }
        if composition.is_some() {
            if self.composition_start.is_none() {
                self.composition_start = Some(self.current.clone());
            }
        } else {
            let before = self
                .composition_start
                .take()
                .unwrap_or_else(|| self.current.clone());
            self.undo.push(before);
            self.redo = History::default();
        }
        self.current.text.replace_range(range.clone(), &text);
        let end = range.start + text.len();
        self.marked = composition
            .as_ref()
            .filter(|_| range.start < end)
            .map(|_| range.start..end);
        let (anchor, caret) = composition
            .map(|selection| {
                (
                    range.start + byte_offset(&text, selection.start),
                    range.start + byte_offset(&text, selection.end),
                )
            })
            .unwrap_or((end, end));
        self.select(anchor, caret);
        self.lines = line_ranges(self.text());
        true
    }
    fn unmark(&mut self) -> bool {
        self.marked = None;
        if let Some(before) = self.composition_start.take() {
            self.undo.push(before);
            self.redo = History::default();
            true
        } else {
            false
        }
    }
    fn remove(&mut self, forward: bool) -> bool {
        if !self.editable || self.marked.is_some() {
            return false;
        }
        if self.selection().is_empty() {
            self.current.anchor = self.adjacent(forward);
        }
        if self.selection().is_empty() {
            return false;
        }
        self.replace(None, "", None)
    }
    fn restore(&mut self, redo: bool) -> bool {
        if !self.editable || self.marked.is_some() {
            return false;
        }
        let (source, destination) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(entry) = source.pop() else {
            return false;
        };
        destination.push(std::mem::replace(&mut self.current, entry));
        self.lines = line_ranges(self.text());
        true
    }
}

fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let visible = line
            .strip_suffix('\n')
            .map_or(line, |line| line.strip_suffix('\r').unwrap_or(line));
        lines.push(start..start + visible.len());
        start += line.len();
    }
    if lines.is_empty() || text.ends_with('\n') {
        lines.push(text.len()..text.len());
    }
    lines
}

#[derive(Clone)]
pub struct SourceEditorChanged(pub Arc<str>);

impl std::fmt::Debug for SourceEditorChanged {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("SourceEditorChanged")
            .field(&"<document>")
            .finish()
    }
}

struct LayoutRow {
    range: Range<usize>,
    origin: Point<Pixels>,
    line: SourceLine,
}

struct SourceLineRun {
    start: usize,
    x: Pixels,
    line: ShapedLine,
    color: Option<gpui::Hsla>,
}

struct SourceLine {
    runs: Vec<SourceLineRun>,
    len: usize,
    width: Pixels,
}

fn css_inline_width(width: Pixels, scale: f32) -> Pixels {
    let units = 64. * scale;
    px((width.as_f32() * units).ceil() / units)
}

impl SourceLine {
    fn shape(text: &str, runs: &[TextRun], window: &Window) -> Self {
        let mut result = Self {
            runs: Vec::new(),
            len: text.len(),
            width: px(0.),
        };
        // Keep contextual shaping for non-ASCII source. Plain code spans use Blink's
        // inline layout-unit rounding independently of their glyph advances.
        if !text.is_ascii() || runs.len() <= 1 {
            let line =
                window
                    .text_system()
                    .shape_line(text.to_owned().into(), px(FONT_SIZE), runs, None);
            result.width = line.width;
            result.runs.push(SourceLineRun {
                start: 0,
                x: px(0.),
                line,
                color: None,
            });
            return result;
        }
        let mut start = 0;
        for run in runs {
            let end = start + run.len;
            let line = window.text_system().shape_line(
                text[start..end].to_owned().into(),
                px(FONT_SIZE),
                std::slice::from_ref(run),
                None,
            );
            let width = css_inline_width(line.width, window.scale_factor());
            result.runs.push(SourceLineRun {
                start,
                x: result.width,
                line,
                color: Some(run.color),
            });
            result.width += width;
            start = end;
        }
        result
    }

    fn x_for_index(&self, index: usize) -> Pixels {
        if index >= self.len {
            return self.width;
        }
        self.runs
            .iter()
            .rev()
            .find(|run| run.start <= index)
            .map_or(px(0.), |run| {
                run.x + run.line.x_for_index(index - run.start)
            })
    }

    fn closest_index_for_x(&self, x: Pixels) -> usize {
        if x >= self.width {
            return self.len;
        }
        self.runs
            .iter()
            .rev()
            .find(|run| run.x <= x)
            .map_or(0, |run| run.start + run.line.closest_index_for_x(x - run.x))
    }

    fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for run in &self.runs {
            if let Some(color) = run.color {
                let baseline = origin.y
                    + (px(LINE_HEIGHT) - run.line.ascent - run.line.descent) / 2.
                    + run.line.ascent;
                let units = window.scale_factor() * gpui::SUBPIXEL_VARIANTS_X as f32;
                for shaped in &run.line.runs {
                    for glyph in &shaped.glyphs {
                        let x = origin.x + run.x + glyph.position.x;
                        // Skia selects the higher subpixel phase on a half-step tie.
                        let x = px((x.as_f32() * units + 0.5).floor() / units);
                        let _ = window.paint_glyph(
                            point(x, baseline + glyph.position.y),
                            shaped.font_id,
                            glyph.id,
                            run.line.font_size,
                            color,
                        );
                    }
                }
                continue;
            }
            let _ = run.line.paint(
                point(origin.x + run.x, origin.y),
                px(LINE_HEIGHT),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

pub struct SourceEditor {
    pub focus: FocusHandle,
    buffer: SourceBuffer,
    language: String,
    palette: ThemePalette,
    rows: Vec<LayoutRow>,
    scroll_y: Pixels,
    scroll_x: Pixels,
    ensure_caret: bool,
    highlights: Option<Vec<Vec<HighlightSpan>>>,
    highlight_revision: u64,
    highlight_pending: bool,
    highlight_in_flight: bool,
}

impl EventEmitter<SourceEditorChanged> for SourceEditor {}

impl SourceEditor {
    pub fn new(
        focus: FocusHandle,
        text: String,
        language: String,
        editable: bool,
        palette: ThemePalette,
    ) -> Self {
        let highlight_pending = text.len() > INLINE_HIGHLIGHT_BYTES;
        let highlights = if highlight_pending {
            None
        } else {
            highlight_document(&language, &text, syntax_theme(palette)).ok()
        };
        Self {
            focus,
            buffer: SourceBuffer::new(text, editable),
            language,
            palette,
            rows: Vec::new(),
            scroll_y: px(0.),
            scroll_x: px(0.),
            ensure_caret: false,
            highlights,
            highlight_revision: 0,
            highlight_pending,
            highlight_in_flight: false,
        }
    }
    pub fn text(&self) -> &str {
        self.buffer.text()
    }
    pub fn replace_document(
        &mut self,
        contents: String,
        editable: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer = SourceBuffer::new(contents, editable);
        self.scroll_x = px(0.);
        self.scroll_y = px(0.);
        self.rows.clear();
        self.invalidate_highlights(cx);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.ensure_caret = true;
        self.rows.clear();
        self.invalidate_highlights(cx);
        window.notify_text_input_changed(&self.focus);
        cx.emit(SourceEditorChanged(self.buffer.text().into()));
        cx.notify();
    }
    fn selected(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.ensure_caret = true;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        composition: Option<Range<usize>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let commit = composition.is_none();
        if self.buffer.replace(range, text, composition) {
            if commit {
                self.changed(window, cx);
            } else {
                self.ensure_caret = true;
                self.rows.clear();
                self.invalidate_highlights(cx);
                window.notify_text_input_changed(&self.focus);
                cx.notify();
            }
        }
    }

    fn invalidate_highlights(&mut self, cx: &mut Context<Self>) {
        self.highlight_revision = self.highlight_revision.wrapping_add(1);
        self.highlight_pending = self.text().len() > INLINE_HIGHLIGHT_BYTES;
        self.highlights = if self.highlight_pending {
            None
        } else {
            highlight_document(&self.language, self.text(), syntax_theme(self.palette)).ok()
        };
        self.begin_highlights(cx);
    }

    fn begin_highlights(&mut self, cx: &mut Context<Self>) {
        if !self.highlight_pending || self.highlight_in_flight {
            return;
        }
        self.highlight_pending = false;
        self.highlight_in_flight = true;
        let revision = self.highlight_revision;
        let text: Arc<str> = self.text().into();
        let language = self.language.clone();
        let theme = syntax_theme(self.palette);
        let task = cx
            .background_executor()
            .spawn(async move { highlight_document(&language, &text, theme).ok() });
        cx.spawn(async move |this: gpui::WeakEntity<Self>, cx| {
            let highlights = task.await;
            let _ = this.update(cx, |this, cx| {
                this.highlight_in_flight = false;
                if this.highlight_revision == revision {
                    this.highlights = highlights;
                    cx.notify();
                }
                this.begin_highlights(cx);
            });
        })
        .detach();
    }

    fn text_runs(
        &self,
        row: usize,
        range: &Range<usize>,
        face: &gpui::Font,
        foreground: u32,
    ) -> Vec<TextRun> {
        if range.is_empty() {
            return Vec::new();
        }
        if let Some(spans) = self.highlights.as_ref().and_then(|lines| lines.get(row))
            && spans
                .first()
                .is_some_and(|span| span.bytes.start == range.start)
            && spans.last().is_some_and(|span| span.bytes.end == range.end)
        {
            return spans
                .iter()
                .map(|span| {
                    let mut face = face.clone();
                    if span.style.bold {
                        face.weight = gpui::FontWeight::BOLD;
                    }
                    if span.style.italic {
                        face.style = gpui::FontStyle::Italic;
                    }
                    TextRun {
                        len: span.bytes.len(),
                        font: face,
                        color: rgb(span.style.color).into(),
                        ..Default::default()
                    }
                })
                .collect();
        }
        vec![TextRun {
            len: range.len(),
            font: face.clone(),
            color: rgb(foreground).into(),
            ..Default::default()
        }]
    }
    fn hit(&self, position: Point<Pixels>) -> Option<usize> {
        let row = self
            .rows
            .iter()
            .find(|row| position.y >= row.origin.y && position.y < row.origin.y + px(LINE_HEIGHT))
            .or_else(|| {
                if position.y < self.rows.first()?.origin.y {
                    self.rows.first()
                } else {
                    self.rows.last()
                }
            })?;
        Some(
            row.range.start
                + row
                    .line
                    .closest_index_for_x(position.x - row.origin.x)
                    .min(row.range.len()),
        )
    }
    fn navigate(
        &mut self,
        vertical: bool,
        forward: bool,
        extend: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.marked.is_some() {
            cx.propagate();
            return;
        }
        if vertical {
            self.buffer.vertical(forward, extend);
        } else {
            self.buffer.horizontal(forward, extend);
        }
        self.selected(window, cx);
    }
    fn clipboard(&mut self, cut: bool, window: &Window, cx: &mut Context<Self>) {
        let selection = self.buffer.selection();
        if selection.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.text()[selection].to_owned()));
        if cut {
            self.replace(None, "", None, window, cx);
        }
    }
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let total_height = px(CONTENT_PADDING * 2. + LINE_HEIGHT * self.buffer.lines.len() as f32);
        if self.ensure_caret {
            let top = px(CONTENT_PADDING
                + LINE_HEIGHT * self.buffer.row_for(self.buffer.current.caret) as f32);
            if top < self.scroll_y {
                self.scroll_y = top;
            } else if top + px(LINE_HEIGHT) > self.scroll_y + bounds.size.height {
                self.scroll_y = top + px(LINE_HEIGHT) - bounds.size.height;
            }
        }
        self.scroll_y = self
            .scroll_y
            .clamp(px(0.), (total_height - bounds.size.height).max(px(0.)));
        let first = (((self.scroll_y.as_f32() - CONTENT_PADDING).max(0.) / LINE_HEIGHT).floor()
            as usize)
            .min(self.buffer.lines.len() - 1);
        let visible = ((bounds.size.height.as_f32() / LINE_HEIGHT).ceil() as usize + 2)
            .min(self.buffer.lines.len() - first);
        let digits = self.buffer.lines.len().to_string().len();
        let advance = 7.82666;
        let gutter = px(((digits as f32 + 3.) * advance * 64.).floor() / 64. + 2.);
        let units = 64. * window.scale_factor();
        let padding = px((advance * units).floor() / units);
        let code_left = bounds.left() + gutter + padding;
        let code_bounds = Bounds::new(
            point(bounds.left() + gutter, bounds.top()),
            size((bounds.size.width - gutter).max(px(0.)), bounds.size.height),
        );
        let face = font(MONO_FONT);
        let foreground = if self.palette.is_dark {
            0xa3a3a3
        } else {
            self.palette.fg_primary
        };
        let focused = self.focus.is_focused(window);
        if self.ensure_caret {
            let row = self.buffer.row_for(self.buffer.current.caret);
            let range = &self.buffer.lines[row];
            let text = &self.buffer.text()[range.clone()];
            let runs = self.text_runs(row, range, &face, foreground);
            let line = SourceLine::shape(text, &runs, window);
            let caret = line.x_for_index(self.buffer.current.caret.min(range.end) - range.start);
            let available = (bounds.right() - code_left - px(4.)).max(px(0.));
            if caret < self.scroll_x {
                self.scroll_x = caret;
            } else if caret > self.scroll_x + available {
                self.scroll_x = caret - available;
            }
        }
        let selection = self.buffer.selection();
        let gutter_color = source_gutter_color(self.palette);
        self.rows.clear();
        window.paint_quad(fill(bounds, rgb(self.palette.bg_canvas)));
        for index in first..first + visible {
            let range = self.buffer.lines[index].clone();
            let top =
                bounds.top() + px(CONTENT_PADDING + LINE_HEIGHT * index as f32) - self.scroll_y;
            let text = &self.buffer.text()[range.clone()];
            let runs = self.text_runs(index, &range, &face, foreground);
            let line = SourceLine::shape(text, &runs, window);
            let caret_on_row = self.buffer.row_for(self.buffer.current.caret) == index;
            let origin = point(code_left - self.scroll_x, top);
            let number = (index + 1).to_string();
            let number_line = window.text_system().shape_line(
                number.clone().into(),
                px(FONT_SIZE),
                &[TextRun {
                    len: number.len(),
                    font: face.clone(),
                    color: gutter_color,
                    ..Default::default()
                }],
                None,
            );
            let _ = number_line.paint(
                point(bounds.left(), top),
                px(LINE_HEIGHT),
                TextAlign::Right,
                Some((gutter - px(9.82666)).max(px(0.))),
                window,
                cx,
            );
            window.with_content_mask(
                Some(ContentMask {
                    bounds: code_bounds,
                }),
                |window| {
                    let a = selection.start.max(range.start);
                    let b = selection.end.min(range.end);
                    if a < b {
                        let left = line.x_for_index(a - range.start);
                        let right = line.x_for_index(b - range.start);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(origin.x + left, top),
                                size(right - left, px(LINE_HEIGHT)),
                            ),
                            rgb(self.palette.bg_selection),
                        ));
                    }
                    line.paint(origin, window, cx);
                    if let Some(marked) = self.buffer.marked.as_ref() {
                        let a = marked.start.max(range.start);
                        let b = marked.end.min(range.end);
                        if a < b {
                            let x = line.x_for_index(a - range.start);
                            let right = line.x_for_index(b - range.start);
                            window.paint_underline(
                                point(origin.x + x, top + px(LINE_HEIGHT - 2.)),
                                right - x,
                                &UnderlineStyle {
                                    color: Some(rgb(foreground).into()),
                                    thickness: px(1.),
                                    wavy: false,
                                },
                            );
                        }
                    }
                    if focused && caret_on_row && selection.is_empty() {
                        let caret = line
                            .x_for_index(self.buffer.current.caret.min(range.end) - range.start);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(origin.x + caret, top),
                                size(px(1.), px(LINE_HEIGHT)),
                            ),
                            rgb(self.palette.fg_primary),
                        ));
                    }
                },
            );
            self.rows.push(LayoutRow {
                range,
                origin,
                line,
            });
        }
        self.ensure_caret = false;
    }
}

impl Render for SourceEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.begin_highlights(cx);
        let editor = cx.entity();
        div()
            .id("source-editor")
            .role(Role::TextInput)
            .aria_label("File contents")
            .aria_value(self.text().to_owned())
            .track_focus(&self.focus)
            .key_context("SourceEditor")
            .size_full()
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    if let Some(caret) = this.hit(event.position) {
                        this.buffer.select(
                            if event.modifiers.shift {
                                this.buffer.current.anchor
                            } else {
                                caret
                            },
                            caret,
                        );
                        this.selected(window, cx);
                    }
                }),
            )
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if event.pressed_button == Some(MouseButton::Left)
                        && let Some(caret) = this.hit(event.position)
                    {
                        this.buffer.select(this.buffer.current.anchor, caret);
                        this.selected(window, cx);
                    }
                }),
            )
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
                let (x, y) = match event.delta {
                    ScrollDelta::Pixels(delta) => (delta.x, delta.y),
                    ScrollDelta::Lines(delta) => {
                        (px(delta.x * LINE_HEIGHT), px(delta.y * LINE_HEIGHT))
                    }
                };
                this.scroll_y = (this.scroll_y - y).max(px(0.));
                this.scroll_x = (this.scroll_x - x).max(px(0.));
                this.ensure_caret = false;
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &Left, w, cx| this.navigate(false, false, false, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &Right, w, cx| this.navigate(false, true, false, w, cx)),
            )
            .on_action(cx.listener(|this, _: &Up, w, cx| this.navigate(true, false, false, w, cx)))
            .on_action(cx.listener(|this, _: &Down, w, cx| this.navigate(true, true, false, w, cx)))
            .on_action(
                cx.listener(|this, _: &SelectLeft, w, cx| this.navigate(false, false, true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectRight, w, cx| this.navigate(false, true, true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectUp, w, cx| this.navigate(true, false, true, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectDown, w, cx| this.navigate(true, true, true, w, cx)),
            )
            .on_action(cx.listener(|this, _: &Home, w, cx| {
                this.buffer.line_edge(false);
                this.selected(w, cx);
            }))
            .on_action(cx.listener(|this, _: &End, w, cx| {
                this.buffer.line_edge(true);
                this.selected(w, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, w, cx| {
                this.buffer.select(0, this.text().len());
                this.selected(w, cx);
            }))
            .on_action(cx.listener(|this, _: &Backspace, w, cx| {
                if this.buffer.remove(false) {
                    this.changed(w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Delete, w, cx| {
                if this.buffer.remove(true) {
                    this.changed(w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Copy, w, cx| this.clipboard(false, w, cx)))
            .on_action(cx.listener(|this, _: &Cut, w, cx| this.clipboard(true, w, cx)))
            .on_action(cx.listener(|this, _: &Paste, w, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    this.replace(None, &text, None, w, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &Newline, w, cx| this.replace(None, "\n", None, w, cx)),
            )
            .on_action(cx.listener(|this, _: &Indent, w, cx| this.replace(None, "  ", None, w, cx)))
            .on_action(cx.listener(|this, _: &Undo, w, cx| {
                if this.buffer.restore(false) {
                    this.changed(w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Redo, w, cx| {
                if this.buffer.restore(true) {
                    this.changed(w, cx);
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        let focus = editor.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, editor.clone()),
                            cx,
                        );
                        editor.update(cx, |this, cx| this.paint(bounds, window, cx));
                    },
                )
                .size_full(),
            )
    }
}

impl EntityInputHandler for SourceEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.buffer.bytes(range);
        *actual = Some(self.buffer.utf16(bytes.clone()));
        Some(self.text()[bytes].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.utf16(self.buffer.selection()),
            reversed: self.buffer.current.caret < self.buffer.current.anchor,
        })
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bytes = self.buffer.bytes(range);
        self.buffer.select(bytes.start, bytes.end);
        self.selected(w, cx);
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text().encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer
            .marked
            .clone()
            .map(|range| self.buffer.utf16(range))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.unmark() {
            self.changed(w, cx);
        } else {
            w.notify_text_input_changed(&self.focus);
            cx.notify();
        }
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range, text, None, w, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = text.encode_utf16().count();
        self.replace(range, text, Some(selection.unwrap_or(end..end)), w, cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let bytes = self.buffer.bytes(range);
        let row = self
            .rows
            .iter()
            .find(|row| row.range.start <= bytes.start && row.range.end >= bytes.start)?;
        let a = row.line.x_for_index(bytes.start - row.range.start);
        let b = row
            .line
            .x_for_index(bytes.end.min(row.range.end) - row.range.start);
        Some(Bounds::new(
            point(row.origin.x + a, row.origin.y),
            size((b - a).abs().max(px(1.)), px(LINE_HEIGHT)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.text()[..self.hit(point)?].encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_spans_round_to_blink_layout_units() {
        assert_eq!(css_inline_width(px(7.82666), 2.), px(7.828125));
        assert_eq!(css_inline_width(px(6. * 7.82666), 2.), px(6011. / 128.));
        assert_eq!(css_inline_width(px(16.), 1.), px(16.));
    }

    #[test]
    fn graphemes_selection_and_undo_preserve_utf8() {
        let mut buffer = SourceBuffer::new("a🙂\ne\u{301}".into(), true);
        buffer.horizontal(true, false);
        buffer.horizontal(true, false);
        assert_eq!(buffer.current.caret, 5);
        buffer.horizontal(false, true);
        assert_eq!(&buffer.text()[buffer.selection()], "🙂");
        buffer.replace(None, "漢", None);
        assert_eq!(buffer.text(), "a漢\ne\u{301}");
        assert!(buffer.restore(false));
        assert_eq!(buffer.text(), "a🙂\ne\u{301}");
        assert!(buffer.restore(true));
        assert_eq!(buffer.text(), "a漢\ne\u{301}");
    }

    #[test]
    fn composition_is_one_undo_and_preserves_crlf() {
        let mut buffer = SourceBuffer::new("one\r\ntwo".into(), true);
        buffer.select(3, 3);
        buffer.replace(None, "e", Some(1..1));
        buffer.replace(None, "é", Some(1..1));
        buffer.replace(None, "é", None);
        assert_eq!(buffer.text(), "oneé\r\ntwo");
        assert!(buffer.restore(false));
        assert_eq!(buffer.text(), "one\r\ntwo");
        buffer.replace(None, "\n", None);
        assert_eq!(buffer.text(), "one\r\n\r\ntwo");
    }

    #[test]
    fn readonly_and_size_limit_do_not_change_buffer() {
        let mut readonly = SourceBuffer::new("abc".into(), false);
        assert!(!readonly.replace(None, "new", None));
        let mut large = SourceBuffer::new("x".repeat(MAX_EDIT_BYTES), true);
        assert!(!large.replace(None, "new", None));
        assert_eq!(large.text().len(), MAX_EDIT_BYTES);
    }
}
