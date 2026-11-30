#[cfg(not(target_arch = "wasm32"))]
mod native {
    use gpui::{
        App, Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowDecorations,
        WindowOptions, div, point, prelude::*, px, rgb, size,
    };
    use sail_client::{
        diff_panel::RecordedPatchFile,
        diff_selection::RecordedDiffSelection,
        markdown::{DiffLine, DiffLineKind},
        recorded_diff_row_surface,
        theme::DARK_PALETTE,
    };

    struct Fixture {
        file: RecordedPatchFile,
        split: bool,
        wrap: bool,
        selection: RecordedDiffSelection,
    }

    impl Render for Fixture {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .bg(rgb(0))
                .pl(px(16.))
                .pt(px(48.))
                .child(div().w(px(483.)).child(recorded_diff_row_surface(
                    &self.file,
                    self.split,
                    self.wrap,
                    DARK_PALETTE,
                    window.scale_factor(),
                    &self.selection,
                )))
        }
    }

    pub(super) fn run() -> anyhow::Result<()> {
        #[derive(serde::Deserialize)]
        struct SourceFixture {
            name: String,
            contents: String,
        }
        let fixture: SourceFixture = serde_json::from_str(include_str!(
            "../../../tests/migration/gpui/p07-source-editor-fixture.json"
        ))?;
        let file = RecordedPatchFile {
            path: fixture.name,
            old_path: None,
            lines: fixture
                .contents
                .lines()
                .enumerate()
                .map(|(i, text)| {
                    let kind = if i < 3 {
                        DiffLineKind::Context
                    } else {
                        DiffLineKind::Add
                    };
                    DiffLine {
                        kind,
                        text: format!("{}{}", if i < 3 { " " } else { "+" }, text),
                        old_line: (i < 3).then_some(i as u64 + 1),
                        new_line: Some(i as u64 + 1),
                    }
                })
                .collect(),
        };
        let split = std::env::args().any(|arg| arg == "--split");
        let wrap = !std::env::args().any(|arg| arg == "--nowrap");
        gpui_platform::application()
            .with_quit_mode(gpui::QuitMode::LastWindowClosed)
            .run(move |cx: &mut App| {
                cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
                let bounds = Bounds::centered(None, size(px(515.), px(420.)), cx);
                cx.open_window(
                    WindowOptions {
                        titlebar: Some(TitlebarOptions {
                            title: Some("Recorded diff row fixture".into()),
                            appears_transparent: true,
                            traffic_light_position: Some(point(px(16.), px(19.))),
                        }),
                        app_owns_titlebar_drag: true,
                        window_decorations: Some(WindowDecorations::Client),
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    },
                    |_, cx| {
                        cx.new(|_| Fixture {
                            file,
                            split,
                            wrap,
                            selection: Default::default(),
                        })
                    },
                )
                .expect("open diff fixture");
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
