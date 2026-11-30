#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    use gpui::{
        App, Bounds, Context, Entity, Role, Subscription, TitlebarOptions, Window, WindowBounds,
        WindowDecorations, WindowOptions, div, point, prelude::*, px, rgb, size,
    };
    use sail_client::terminal::{Grid, OutputUpdate};
    use sail_client::terminal_native::{NativeTerminal, TerminalTheme};
    use sail_client::terminal_render::{CellMetrics, TerminalPaintStyle};
    use sail_client::terminal_view::{TerminalView, bind_terminal_view_keys};

    struct Fixture {
        terminal: Entity<TerminalView>,
        _observe: Subscription,
    }
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let text = self
                .terminal
                .read(cx)
                .selected_text()
                .expect("fixture selection");
            let label = if text.is_empty() {
                "Selected: (none)".to_owned()
            } else {
                format!("Selected: {text}")
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(rgb(0x080808))
                .p(px(16.))
                .pt(px(48.))
                .child(self.terminal.clone())
                .child(
                    div()
                        .id("selection-receipt")
                        .role(Role::Label)
                        .aria_label(label.clone())
                        .mt(px(12.))
                        .text_color(rgb(0xeeeeee))
                        .child(label),
                )
        }
    }
    let mut terminal = NativeTerminal::new(
        Grid::new(12, 4).unwrap(),
        TerminalTheme {
            foreground: 0xeeeeee,
            background: 0x080808,
            cursor: 0xb4cbff,
            palette: TerminalTheme::DARK_PALETTE,
        },
    )?;
    terminal.apply_output(OutputUpdate::Append(
        "alpha beta\r\n界e\u{301} delta\r\n".into(),
    ))?;
    if std::env::args().any(|arg| arg == "--scrollback") {
        terminal.apply_output(OutputUpdate::Append(
            "soft-wrapped line with more text\r\nfinal line\r\n".into(),
        ))?;
    }
    gpui_platform::application()
        .with_quit_mode(gpui::QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            bind_terminal_view_keys(cx);
            let bounds = Bounds::centered(None, size(px(320.), px(240.)), cx);
            cx.open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some("Sail terminal selection fixture".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(16.), px(19.))),
                    }),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    app_owns_titlebar_drag: true,
                    window_decorations: Some(WindowDecorations::Client),
                    app_id: Some("sail-terminal-selection-fixture".into()),
                    ..Default::default()
                },
                |window, cx| {
                    let viewport = cx.new(|cx| {
                        let focus = cx.focus_handle().tab_stop(true);
                        focus.focus(window, cx);
                        TerminalView::new(
                            terminal,
                            size(px(128.), px(96.)),
                            CellMetrics {
                                width: px(8.),
                                height: px(16.),
                                baseline: px(12.),
                                padding: px(4.),
                            },
                            TerminalPaintStyle::default(),
                            focus,
                        )
                        .expect("terminal view")
                    });
                    cx.new(|cx| Fixture {
                        _observe: cx.observe(&viewport, |_, _, cx| cx.notify()),
                        terminal: viewport,
                    })
                },
            )
            .expect("open selection fixture");
            cx.activate(true);
        });
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
