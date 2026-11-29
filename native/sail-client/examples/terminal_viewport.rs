#[cfg(not(target_arch = "wasm32"))]
mod terminal_fixture;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use gpui::{
        App, Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowDecorations,
        WindowOptions, div, point, prelude::*, px, rgb, size,
    };
    use sail_client::terminal_native::TerminalSnapshot;
    use sail_client::terminal_render::{CellMetrics, TerminalPaintStyle, terminal_viewport};
    use std::rc::Rc;

    const TILE_WIDTH: f32 = 128.;
    const TILE_HEIGHT: f32 = 96.;
    const MARGIN: f32 = 16.;
    const TOP_MARGIN: f32 = 48.;
    const COLUMNS: usize = 4;

    struct FixtureView {
        snapshots: Vec<Rc<TerminalSnapshot>>,
    }

    impl Render for FixtureView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut grid = div().flex().flex_col().bg(rgb(0x080808));
            for chunk in self.snapshots.chunks(COLUMNS) {
                let mut row = div().flex().h(px(TILE_HEIGHT));
                for snapshot in chunk {
                    row = row.child(
                        div()
                            .w(px(TILE_WIDTH))
                            .h(px(TILE_HEIGHT))
                            .flex_shrink_0()
                            .child(terminal_viewport(
                                snapshot.clone(),
                                CellMetrics {
                                    width: px(8.),
                                    height: px(16.),
                                    baseline: px(12.),
                                    padding: px(4.),
                                },
                                TerminalPaintStyle::default(),
                            )),
                    );
                }
                grid = grid.child(row);
            }
            div()
                .size_full()
                .p(px(MARGIN))
                .pt(px(TOP_MARGIN))
                .bg(rgb(0x080808))
                .child(grid)
        }
    }

    pub fn run() -> anyhow::Result<()> {
        let snapshots = super::terminal_fixture::snapshots()?
            .into_iter()
            .map(Rc::new)
            .collect::<Vec<_>>();
        let height = snapshots.len().div_ceil(COLUMNS) as f32 * TILE_HEIGHT;
        gpui_platform::application()
            .with_quit_mode(gpui::QuitMode::LastWindowClosed)
            .run(move |cx: &mut App| {
                cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
                let bounds = Bounds::centered(
                    None,
                    size(
                        px(TILE_WIDTH * COLUMNS as f32 + MARGIN * 2.),
                        px(height + MARGIN + TOP_MARGIN),
                    ),
                    cx,
                );
                cx.open_window(
                    WindowOptions {
                        titlebar: Some(TitlebarOptions {
                            title: Some("Sail terminal fixture".into()),
                            appears_transparent: true,
                            traffic_light_position: Some(point(px(16.), px(19.))),
                        }),
                        app_owns_titlebar_drag: true,
                        window_decorations: Some(WindowDecorations::Client),
                        app_id: Some("sail-terminal-render-fixture".into()),
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| FixtureView { snapshots }),
                )
                .expect("open terminal fixture");
                cx.activate(true);
            });
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    native::run()
}

#[cfg(target_arch = "wasm32")]
fn main() {}
