#[cfg(not(target_arch = "wasm32"))]
mod terminal_fixture;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use gpui::{
        App, Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowDecorations,
        WindowOptions, div, point, prelude::*, px, rgb, size,
    };
    #[cfg(target_os = "macos")]
    use sail_client::terminal_render::raster_terminal;
    use sail_client::terminal_render::{CellMetrics, TerminalPaintStyle, TerminalViewport};
    use std::rc::Rc;

    const TILE_WIDTH: f32 = 128.;
    const TILE_HEIGHT: f32 = 96.;
    const MARGIN: f32 = 16.;
    const TOP_MARGIN: f32 = 48.;
    const COLUMNS: usize = 4;

    struct FixtureView {
        viewports: Vec<TerminalViewport>,
    }

    fn metrics() -> CellMetrics {
        CellMetrics {
            width: px(8.),
            height: px(16.),
            baseline: px(12.),
            padding: px(4.),
        }
    }

    impl Render for FixtureView {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut grid = div().flex().flex_col().bg(rgb(0x080808));
            for chunk in self.viewports.chunks_mut(COLUMNS) {
                let mut row = div().flex().h(px(TILE_HEIGHT));
                for viewport in chunk {
                    let viewport = viewport
                        .element(size(px(TILE_WIDTH), px(TILE_HEIGHT)), window)
                        .expect("render terminal viewport");
                    row = row.child(
                        div()
                            .w(px(TILE_WIDTH))
                            .h(px(TILE_HEIGHT))
                            .flex_shrink_0()
                            .child(viewport),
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
        let snapshots = super::terminal_fixture::frames()?
            .into_iter()
            .map(|(snapshot, _)| Rc::new(snapshot))
            .collect::<Vec<_>>();
        #[cfg(target_os = "macos")]
        if let Some(rounds) = std::env::args()
            .skip_while(|arg| arg != "--benchmark")
            .nth(1)
        {
            use std::time::Instant;
            let rounds: usize = rounds.parse()?;
            anyhow::ensure!((1..=100).contains(&rounds), "invalid benchmark rounds");
            let mut samples = Vec::with_capacity(rounds);
            let mut checksum = 0_u32;
            for round in 0..rounds + 3 {
                let start = Instant::now();
                let images = snapshots
                    .iter()
                    .map(|snapshot| {
                        raster_terminal(
                            snapshot,
                            size(px(TILE_WIDTH), px(TILE_HEIGHT)),
                            metrics(),
                            &TerminalPaintStyle::default(),
                            2.,
                        )
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                let elapsed = start.elapsed().as_secs_f64() * 1000.;
                let mut hash = 2166136261_u32;
                for image in &images {
                    let bytes = image.as_bytes(0).expect("single BGRA frame");
                    anyhow::ensure!(
                        bytes.len() == 256 * 192 * 4,
                        "incorrect benchmark frame size"
                    );
                    for pixel in bytes.as_chunks::<4>().0 {
                        for byte in [pixel[2], pixel[1], pixel[0], pixel[3]] {
                            hash = (hash ^ u32::from(byte)).wrapping_mul(16777619);
                        }
                    }
                }
                anyhow::ensure!(round == 0 || checksum == hash, "nonrepeatable bitmap");
                checksum = hash;
                if round >= 3 {
                    samples.push(elapsed);
                }
            }
            println!(
                "{}",
                serde_json::json!({
                    "samplesMs": samples,
                    "checksum": checksum,
                    "frames": snapshots.len(),
                    "bytes": snapshots.len() * 256 * 192 * 4
                })
            );
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        if std::env::args().any(|arg| arg == "--raw-bgra") {
            use std::io::Write as _;
            let mut output = std::io::stdout().lock();
            for snapshot in &snapshots {
                let image = raster_terminal(
                    snapshot,
                    size(px(TILE_WIDTH), px(TILE_HEIGHT)),
                    metrics(),
                    &TerminalPaintStyle::default(),
                    2.,
                )?;
                output.write_all(image.as_bytes(0).expect("single BGRA frame"))?;
            }
            return Ok(());
        }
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
                    |_, cx| {
                        cx.new(|_| FixtureView {
                            viewports: snapshots
                                .into_iter()
                                .map(|snapshot| {
                                    TerminalViewport::new(
                                        snapshot,
                                        metrics(),
                                        TerminalPaintStyle::default(),
                                    )
                                })
                                .collect(),
                        })
                    },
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
