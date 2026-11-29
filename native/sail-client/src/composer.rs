use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, KeyBinding, MouseButton, Pixels, Point, Role, ShapedLine, TextAlign,
    TextRun, UTF16Selection, UnderlineStyle, Window, actions, canvas, div, fill, point, prelude::*,
    px, rgb, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::ACCENT;
use crate::theme::ThemePalette;

actions!(
    composer,
    [
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectAll,
        Backspace,
        Delete,
        Copy,
        Paste,
        Submit,
        SubmitAlternate,
        InsertNewline,
        Escape,
        AcceptCompletion,
    ]
);

#[derive(Clone)]
pub enum ComposerEvent {
    Submit(String),
    SubmitAlternate(String),
    Changed { text: String, caret_utf16: usize },
    NavigateUp,
    NavigateDown,
    AcceptCompletion,
    Escape,
}

impl std::fmt::Debug for ComposerEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Submit(_) => f.debug_tuple("Submit").field(&"<redacted>").finish(),
            Self::SubmitAlternate(_) => f
                .debug_tuple("SubmitAlternate")
                .field(&"<redacted>")
                .finish(),
            Self::Changed { caret_utf16, .. } => f
                .debug_struct("Changed")
                .field("text", &"<redacted>")
                .field("caret_utf16", caret_utf16)
                .finish(),
            Self::NavigateUp => f.write_str("NavigateUp"),
            Self::NavigateDown => f.write_str("NavigateDown"),
            Self::AcceptCompletion => f.write_str("AcceptCompletion"),
            Self::Escape => f.write_str("Escape"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComposerColors {
    pub bg: u32,
    pub border: u32,
    pub focus_border: u32,
    pub text: u32,
    pub placeholder: u32,
    pub selection: u32,
    pub caret: u32,
}

impl Default for ComposerColors {
    fn default() -> Self {
        Self {
            bg: 0x25252a,
            border: 0x494950,
            focus_border: ACCENT,
            text: 0xf4f4f5,
            placeholder: 0xaaaab4,
            selection: 0x435d87,
            caret: ACCENT,
        }
    }
}

impl ComposerColors {
    pub fn from_palette(palette: ThemePalette) -> Self {
        Self {
            bg: palette.bg_card,
            border: palette.border_input,
            focus_border: palette.accent_ring,
            text: palette.fg_primary,
            placeholder: palette.fg_muted,
            selection: palette.bg_selection,
            caret: palette.primary,
        }
    }
}

pub fn bind_composer_keys(cx: &mut App) {
    let context = Some("PreviewComposer");
    let [select_all, copy, paste, alt_submit] = if cx.platform_info().is_mac() {
        ["cmd-a", "cmd-c", "cmd-v", "cmd-enter"]
    } else {
        ["ctrl-a", "ctrl-c", "ctrl-v", "ctrl-enter"]
    };
    cx.bind_keys([
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new(select_all, SelectAll, context),
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new(copy, Copy, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new(alt_submit, SubmitAlternate, context),
        KeyBinding::new("shift-enter", InsertNewline, context),
        KeyBinding::new("escape", Escape, context),
    ]);
    if !cfg!(target_arch = "wasm32") {
        cx.bind_keys([KeyBinding::new(paste, Paste, context)]);
    }
}

pub struct Composer {
    pub focus: FocusHandle,
    draft: String,
    placeholder: String,
    aria_label: String,
    accessibility_id: String,
    publish_wasm_attrs: bool,
    multiline: bool,
    is_secret: bool,
    masked: bool,
    borderless: bool,
    colors: ComposerColors,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    layout: Option<(Point<Pixels>, ShapedLine)>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Drop for Composer {
    fn drop(&mut self) {
        if self.is_secret {
            crate::wire::zeroize_string(&mut self.draft);
        }
    }
}

impl Composer {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            draft: String::new(),
            placeholder: "Write a message…".to_owned(),
            aria_label: "Message".to_owned(),
            accessibility_id: "sail.composer".to_owned(),
            publish_wasm_attrs: true,
            multiline: false,
            is_secret: false,
            masked: false,
            borderless: false,
            colors: ComposerColors::default(),
            anchor: 0,
            caret: 0,
            marked: None,
            layout: None,
        }
    }

    pub fn with_metadata(
        mut self,
        placeholder: impl Into<String>,
        aria_label: impl Into<String>,
        accessibility_id: impl Into<String>,
        publish_wasm_attrs: bool,
    ) -> Self {
        self.placeholder = placeholder.into();
        self.aria_label = aria_label.into();
        self.accessibility_id = accessibility_id.into();
        self.publish_wasm_attrs = publish_wasm_attrs;
        self
    }

    pub fn with_multiline(mut self, multiline: bool) -> Self {
        self.multiline = multiline;
        self
    }

    pub fn with_secret(mut self, masked: bool) -> Self {
        self.is_secret = true;
        self.masked = masked;
        self.publish_wasm_attrs = false;
        self
    }

    pub fn with_borderless(mut self, borderless: bool) -> Self {
        self.borderless = borderless;
        self
    }

    pub fn with_colors(mut self, colors: ComposerColors) -> Self {
        self.colors = colors;
        self
    }

    pub fn set_colors(&mut self, colors: ComposerColors, cx: &mut Context<Self>) {
        if self.colors != colors {
            self.colors = colors;
            cx.notify();
        }
    }

    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.masked != masked {
            self.masked = masked;
            self.layout = None;
            cx.notify();
        }
    }

    pub fn set_placeholder_and_label(
        &mut self,
        placeholder: impl Into<String>,
        aria_label: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        let aria_label = aria_label.into();
        if self.placeholder != placeholder || self.aria_label != aria_label {
            self.placeholder = placeholder;
            self.aria_label = aria_label;
            cx.notify();
        }
    }

    pub fn text(&self) -> &str {
        &self.draft
    }

    pub fn caret_utf16(&self) -> usize {
        self.draft[..self.caret].encode_utf16().count()
    }

    pub fn set_text_and_caret(
        &mut self,
        text: String,
        caret_utf16: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_secret {
            crate::wire::zeroize_string(&mut self.draft);
        }
        self.draft = text;
        let offset = byte_offset(&self.draft, caret_utf16);
        self.anchor = offset;
        self.caret = offset;
        self.marked = None;
        self.layout = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    pub fn clear(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.draft.is_empty() {
            return;
        }
        if self.is_secret {
            crate::wire::zeroize_string(&mut self.draft);
        } else {
            self.draft.clear();
        }
        self.anchor = 0;
        self.caret = 0;
        self.marked = None;
        self.layout = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(ComposerEvent::Changed {
            text: String::new(),
            caret_utf16: 0,
        });
        cx.notify();
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn select(&mut self, anchor: usize, caret: usize, window: &Window, cx: &mut Context<Self>) {
        self.anchor = anchor;
        self.caret = caret;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn move_caret(&mut self, right: bool, extend: bool, window: &Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            cx.propagate();
            return;
        }
        let selection = self.selection();
        let caret = if !extend && !selection.is_empty() {
            if right {
                selection.end
            } else {
                selection.start
            }
        } else {
            adjacent_grapheme(&self.draft, self.caret, right)
        };
        self.select(if extend { self.anchor } else { caret }, caret, window, cx);
    }

    fn remove(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            cx.propagate();
            return;
        }
        if self.selection().is_empty() {
            self.anchor = adjacent_grapheme(&self.draft, self.caret, forward);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        let start = byte_offset(&self.draft, range.start);
        start..byte_offset(&self.draft, range.end).max(start)
    }

    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        self.draft[..range.start].encode_utf16().count()
            ..self.draft[..range.end].encode_utf16().count()
    }

    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        marked_selection: Option<Range<usize>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.bytes(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let text = if self.multiline {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text.replace(['\r', '\n'], " ")
        };
        self.draft.replace_range(range.clone(), &text);

        let start = range.start;
        let end = start + text.len();
        self.marked = marked_selection
            .as_ref()
            .filter(|_| start < end)
            .map(|_| start..end);
        let (anchor, caret) = marked_selection
            .map(|selection| {
                (
                    start + byte_offset(&text, selection.start),
                    start + byte_offset(&text, selection.end),
                )
            })
            .unwrap_or((end, end));
        self.anchor = anchor;
        self.caret = caret;
        self.layout = None;
        window.notify_text_input_changed(&self.focus);
        let caret_utf16 = self.caret_utf16();
        cx.emit(ComposerEvent::Changed {
            text: if self.is_secret {
                String::new()
            } else {
                self.draft.clone()
            },
            caret_utf16,
        });
        cx.notify();
    }
}

pub fn byte_offset(text: &str, utf16_offset: usize) -> usize {
    let mut remaining = utf16_offset;
    for (offset, character) in text.char_indices() {
        if remaining == 0 {
            return offset;
        }
        remaining = remaining.saturating_sub(character.len_utf16());
    }
    text.len()
}

fn adjacent_grapheme(text: &str, offset: usize, forward: bool) -> usize {
    let mut boundaries = text.grapheme_indices(true).map(|(byte, _)| byte);
    if forward {
        boundaries.find(|byte| *byte > offset).unwrap_or(text.len())
    } else {
        boundaries.rev().find(|byte| *byte < offset).unwrap_or(0)
    }
}

impl EntityInputHandler for Composer {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.is_secret {
            *actual = None;
            return None;
        }
        let bytes = self.bytes(range);
        *actual = Some(self.utf16(bytes.clone()));
        Some(self.draft[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16(self.selection()),
            reversed: self.caret < self.anchor,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bytes = self.bytes(range);
        self.select(bytes.start, bytes.end, window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.draft.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range, text, None, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = text.encode_utf16().count();
        self.replace(range, text, Some(selection.unwrap_or(end..end)), window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (origin, line) = self.layout.as_ref()?;
        Some(range_bounds(
            *origin,
            line,
            self.bytes(range),
            bounds.size.height,
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (origin, line) = self.layout.as_ref()?;
        let byte = line.closest_index_for_x(position.x - origin.x);
        Some(
            self.draft[..byte.min(self.draft.len())]
                .encode_utf16()
                .count(),
        )
    }
}

fn range_bounds(
    origin: Point<Pixels>,
    line: &ShapedLine,
    range: Range<usize>,
    height: Pixels,
) -> Bounds<Pixels> {
    let a = line.x_for_index(range.start);
    let b = line.x_for_index(range.end);
    Bounds::new(
        point(origin.x + a.min(b), origin.y),
        size((b - a).abs(), height),
    )
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let composer = cx.entity();
        let a11y_id = self.accessibility_id.clone();
        let aria_label = self.aria_label.clone();
        let colors = self.colors;
        let is_secret = self.is_secret;
        let aria_val = if is_secret {
            String::new()
        } else {
            self.draft.clone()
        };
        let line_count = if self.multiline {
            self.draft.lines().count().clamp(1, 5)
        } else {
            1
        };
        let canvas_h = px(22. * line_count as f32);

        div()
            .id("composer")
            .accessibility_id(a11y_id)
            .role(Role::TextInput)
            .aria_label(aria_label)
            .aria_value(aria_val)
            .when(cfg!(not(target_arch = "wasm32")) && !is_secret, |element| {
                let value = self.draft.clone();
                let anchor = value[..self.anchor].chars().count();
                let caret = value[..self.caret].chars().count();
                element.a11y_synthetic_children(move |tree| {
                    use gpui::accesskit::{Node, TextPosition, TextSelection};

                    let id = tree.synthetic_node_id(0);
                    let mut run = Node::new(Role::TextRun);
                    run.set_character_lengths(
                        value
                            .chars()
                            .map(|character| character.len_utf8() as u8)
                            .collect::<Vec<_>>(),
                    );
                    run.set_value(value);
                    tree.push_child(id, run);
                    let position = |character_index| TextPosition {
                        node: id,
                        character_index,
                    };
                    tree.parent_node().set_text_selection(TextSelection {
                        anchor: position(anchor),
                        focus: position(caret),
                    });
                })
            })
            .key_context("PreviewComposer")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .overflow_hidden()
            .text_color(rgb(colors.text))
            .when(self.borderless, |el| {
                el.px_4().pt(px(14.)).pb_2().min_h(px(62.))
            })
            .when(!self.borderless, |el| {
                el.rounded_lg()
                    .border_1()
                    .border_color(rgb(colors.border))
                    .bg(rgb(colors.bg))
                    .focus(|style| style.border_color(rgb(colors.focus_border)))
                    .px_3()
                    .py_2()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    if !this.masked
                        && let Some((origin, line)) = &this.layout
                    {
                        let caret = line
                            .closest_index_for_x(event.position.x - origin.x)
                            .min(this.draft.len());
                        this.select(
                            if event.modifiers.shift {
                                this.anchor
                            } else {
                                caret
                            },
                            caret,
                            window,
                            cx,
                        );
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &Left, window, cx| this.move_caret(false, false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &Right, window, cx| this.move_caret(true, false, window, cx)),
            )
            .on_action(cx.listener(|_, _: &Up, _, cx| {
                cx.emit(ComposerEvent::NavigateUp);
            }))
            .on_action(cx.listener(|_, _: &Down, _, cx| {
                cx.emit(ComposerEvent::NavigateDown);
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| {
                this.move_caret(false, true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| {
                this.move_caret(true, true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                this.select(0, this.draft.len(), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &Backspace, window, cx| this.remove(false, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Delete, window, cx| this.remove(true, window, cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                if !this.is_secret && !this.selection().is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        this.draft[this.selection()].to_owned(),
                    ));
                }
            }))
            .on_action(cx.listener(|this, _: &Paste, window, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    this.replace_text_in_range(None, &text, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &InsertNewline, window, cx| {
                if this.multiline {
                    this.replace_text_in_range(None, "\n", window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Submit, _, cx| {
                if this.marked.is_some() {
                    cx.propagate();
                    return;
                }
                let payload = if this.is_secret {
                    String::new()
                } else {
                    this.draft.clone()
                };
                cx.emit(ComposerEvent::Submit(payload));
            }))
            .on_action(cx.listener(|this, _: &SubmitAlternate, _, cx| {
                if this.marked.is_some() {
                    cx.propagate();
                    return;
                }
                let payload = if this.is_secret {
                    String::new()
                } else {
                    this.draft.clone()
                };
                cx.emit(ComposerEvent::SubmitAlternate(payload));
            }))
            .on_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.emit(ComposerEvent::Escape);
            }))
            .on_action(cx.listener(|_, _: &AcceptCompletion, _, cx| {
                cx.emit(ComposerEvent::AcceptCompletion);
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        let focus = composer.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, composer.clone()),
                            cx,
                        );
                        composer.update(cx, |this, cx| this.paint(bounds, window, cx));
                    },
                )
                .w_full()
                .h(canvas_h),
            )
    }
}

impl Composer {
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focus.is_focused(window);
        #[cfg(target_arch = "wasm32")]
        if self.publish_wasm_attrs && !self.is_secret {
            let selection = self.utf16(self.selection());
            crate::web::attribute("draft", &self.draft);
            crate::web::attribute(
                "selection",
                &format!("{}:{}", selection.start, selection.end),
            );
            crate::web::attribute("focus", if focused { "composer" } else { "project" });
        }

        let style = window.text_style();
        let empty = self.draft.is_empty();
        let masked_string = if self.masked && !empty {
            "•".repeat(self.draft.chars().count())
        } else {
            String::new()
        };

        // For single-line / masked mode (or single-line content), render with full IME & selection precision.
        let single_line_display = if empty {
            self.placeholder.clone()
        } else if self.masked {
            masked_string
        } else if !self.multiline || !self.draft.contains('\n') {
            self.draft.clone()
        } else {
            // Multi-line painting below.
            self.paint_multiline(bounds, focused, window, cx);
            return;
        };

        let run = TextRun {
            len: single_line_display.len(),
            font: style.font(),
            color: if empty {
                rgb(self.colors.placeholder).into()
            } else {
                rgb(self.colors.text).into()
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match &self.marked {
            Some(marked) if !self.masked && marked.end <= single_line_display.len() => vec![
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.len(),
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: single_line_display.len() - marked.end,
                    ..run
                },
            ],
            _ => vec![run],
        };
        let runs = runs
            .into_iter()
            .filter(|run| run.len > 0)
            .collect::<Vec<_>>();
        let line = window.text_system().shape_line(
            single_line_display.clone().into(),
            px(14.),
            &runs,
            None,
        );
        let line_height = px(22.);
        let caret_display_idx = if self.masked {
            let chars_before = self.draft[..self.caret].chars().count();
            chars_before * '•'.len_utf8()
        } else {
            self.caret.min(single_line_display.len())
        };
        let scroll = (line.x_for_index(caret_display_idx) - bounds.size.width + px(2.)).max(px(0.));
        let origin = point(bounds.left() - scroll, bounds.top());
        if focused {
            let selection = self.selection();
            let display_sel = if self.masked {
                let s = self.draft[..selection.start].chars().count() * '•'.len_utf8();
                let e = self.draft[..selection.end].chars().count() * '•'.len_utf8();
                s..e
            } else {
                selection.start.min(single_line_display.len())
                    ..selection.end.min(single_line_display.len())
            };
            let highlight = if display_sel.is_empty() {
                Bounds::new(
                    point(origin.x + line.x_for_index(caret_display_idx), origin.y),
                    size(px(1.5), line_height),
                )
            } else {
                range_bounds(origin, &line, display_sel, line_height)
            };
            window.paint_quad(fill(
                highlight,
                if selection.is_empty() {
                    rgb(self.colors.caret)
                } else {
                    rgb(self.colors.selection)
                },
            ));
        }
        if let Err(error) = line.paint(origin, line_height, TextAlign::Left, None, window, cx) {
            eprintln!("Could not paint composer: {error:#}");
        }
        self.layout = (!empty && !self.masked).then_some((origin, line));
    }

    fn paint_multiline(
        &mut self,
        bounds: Bounds<Pixels>,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let style = window.text_style();
        let line_height = px(22.);
        let mut byte_cursor = 0usize;
        let mut last_layout = None;
        for (idx, raw_line) in self.draft.split('\n').enumerate() {
            let line_start = byte_cursor;
            let line_end = line_start + raw_line.len();
            byte_cursor = line_end + 1;
            if idx >= 5 {
                break;
            }
            let y = bounds.top() + line_height * idx as f32;
            let origin = point(bounds.left(), y);
            let run = TextRun {
                len: raw_line.len(),
                font: style.font(),
                color: rgb(self.colors.text).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let runs = if raw_line.is_empty() {
                Vec::new()
            } else {
                vec![run]
            };
            let shaped =
                window
                    .text_system()
                    .shape_line(raw_line.to_owned().into(), px(14.), &runs, None);
            if focused && self.caret >= line_start && self.caret <= line_end {
                let local_caret = self.caret - line_start;
                let caret_bounds = Bounds::new(
                    point(origin.x + shaped.x_for_index(local_caret), y),
                    size(px(1.5), line_height),
                );
                window.paint_quad(fill(caret_bounds, rgb(self.colors.caret)));
            }
            let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
            last_layout = Some((origin, shaped));
        }
        self.layout = last_layout;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_positions_map_to_character_boundaries() {
        let text = "A🙂漢";
        assert_eq!(
            (0..=5)
                .map(|offset| byte_offset(text, offset))
                .collect::<Vec<_>>(),
            [0, 1, 5, 5, 8, 8]
        );
    }

    #[test]
    fn cursor_moves_across_combining_marks_and_emoji_as_units() {
        let text = "e\u{301}🙂";
        assert_eq!(adjacent_grapheme(text, 0, true), 3);
        assert_eq!(adjacent_grapheme(text, 3, true), text.len());
        assert_eq!(adjacent_grapheme(text, text.len(), false), 3);
        assert_eq!(adjacent_grapheme(text, 3, false), 0);
    }
}
