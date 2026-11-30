use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, FocusHandle, KeyBinding, MouseButton, Pixels, Point, Role,
    ScrollDelta, Size, Window, actions, canvas, div, prelude::*, px, rgb,
};

use crate::terminal::Grid;
use crate::terminal_native::{NativeTerminal, TerminalError, TerminalPoint};
use crate::terminal_render::{CellMetrics, TerminalPaintStyle, TerminalViewport};
use crate::terminal_selection::TerminalSelectionGesture;

actions!(terminal_view, [CopySelection, SelectAll]);

pub fn bind_terminal_view_keys(cx: &mut App) {
    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-shift-c"
    };
    let all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-shift-a"
    };
    cx.bind_keys([
        KeyBinding::new(copy, CopySelection, Some("SailTerminalView")),
        KeyBinding::new(all, SelectAll, Some("SailTerminalView")),
    ]);
}

pub struct TerminalView {
    terminal: NativeTerminal,
    viewport: TerminalViewport,
    selection: TerminalSelectionGesture,
    grid: Grid,
    size: Size<Pixels>,
    metrics: CellMetrics,
    style: TerminalPaintStyle,
    bounds: Option<Bounds<Pixels>>,
    focus: FocusHandle,
    scroll_remainder: f32,
    error: Option<String>,
}

impl TerminalView {
    pub fn new(
        mut terminal: NativeTerminal,
        size: Size<Pixels>,
        metrics: CellMetrics,
        style: TerminalPaintStyle,
        focus: FocusHandle,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            [size.width, size.height, metrics.width, metrics.height]
                .into_iter()
                .all(|value| value.as_f32().is_finite() && value > px(0.)),
            "Invalid terminal viewport geometry"
        );
        anyhow::ensure!(
            metrics.padding.as_f32().is_finite()
                && metrics.padding >= px(0.)
                && metrics.baseline.as_f32().is_finite(),
            "Invalid terminal cell padding or baseline"
        );
        let snapshot = Rc::new(terminal.refresh()?.clone());
        let grid = snapshot.grid;
        Ok(Self {
            terminal,
            viewport: TerminalViewport::new(snapshot, metrics, style.clone()),
            selection: TerminalSelectionGesture::default(),
            grid,
            size,
            metrics,
            style,
            bounds: None,
            focus,
            scroll_remainder: 0.,
            error: None,
        })
    }

    pub fn selected_text(&self) -> Result<String, TerminalError> {
        self.terminal.selection_text()
    }

    fn cell_at(&self, position: Point<Pixels>) -> Option<TerminalPoint> {
        let bounds = self.bounds?;
        let col = ((position.x - bounds.left() - self.metrics.padding).as_f32()
            / self.metrics.width.as_f32())
        .floor();
        let row = ((position.y - bounds.top() - self.metrics.padding).as_f32()
            / self.metrics.height.as_f32())
        .floor();
        Some(TerminalPoint {
            x: col.clamp(0., f32::from(self.grid.cols() - 1)) as u16,
            y: row.clamp(0., f32::from(self.grid.rows() - 1)) as u32,
        })
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.terminal.refresh() {
            Ok(snapshot) => {
                self.grid = snapshot.grid;
                self.viewport.update(
                    Rc::new(snapshot.clone()),
                    self.metrics,
                    self.style.clone(),
                    window,
                );
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }

    fn complete(
        &mut self,
        result: Result<bool, TerminalError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(true) => self.refresh(window, cx),
            Ok(false) => {}
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn scroll(&mut self, delta: ScrollDelta, window: &mut Window, cx: &mut Context<Self>) {
        let rows = match delta {
            ScrollDelta::Pixels(point) => -point.y.as_f32() / self.metrics.height.as_f32(),
            ScrollDelta::Lines(point) => -point.y,
        };
        if !rows.is_finite() {
            return;
        }
        let total = self.scroll_remainder + rows;
        let integral = total.trunc();
        let steps = integral as i32;
        self.scroll_remainder = total - integral;
        if steps != 0 {
            self.terminal.scroll(steps);
            self.refresh(window, cx);
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let image = self.viewport.element(self.size, window);
        let mut view = div()
            .id("native-terminal-viewport")
            .relative()
            .w(self.size.width)
            .h(self.size.height)
            .flex_shrink_0()
            .overflow_hidden()
            .bg(rgb(0x080808))
            .role(Role::Document)
            .aria_label("Terminal output")
            .track_focus(&self.focus)
            .key_context("SailTerminalView")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    if let Some(at) = this.cell_at(event.position) {
                        let result = this
                            .selection
                            .begin(&mut this.terminal, at, event.click_count)
                            .map(|()| true);
                        this.complete(result, window, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if event.pressed_button == Some(MouseButton::Left)
                        && let Some(at) = this.cell_at(event.position)
                    {
                        let result = this.selection.extend(&mut this.terminal, at);
                        this.complete(result, window, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    let result = this.selection.finish(&mut this.terminal);
                    this.complete(result, window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    let result = this.selection.finish(&mut this.terminal);
                    this.complete(result, window, cx);
                }),
            )
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, window, cx| {
                this.scroll(event.delta, window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(
                |this, _: &CopySelection, _, cx| match this.selected_text() {
                    Ok(text) if !text.is_empty() => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text))
                    }
                    Ok(_) => {}
                    Err(error) => {
                        this.error = Some(error.to_string());
                        cx.notify();
                    }
                },
            ))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                let result = this.terminal.select_all();
                this.complete(result, window, cx);
            }));
        match image {
            Ok(image) => {
                view = view.child(image);
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        if let Some(error) = &self.error {
            view = view.child(
                div()
                    .absolute()
                    .left(px(4.))
                    .top(px(4.))
                    .text_color(rgb(0xff7070))
                    .child(error.clone()),
            );
        }
        view.child(
            canvas(
                |_, _, _| (),
                move |bounds, (), _, cx| {
                    entity.update(cx, |this, _| this.bounds = Some(bounds));
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}
