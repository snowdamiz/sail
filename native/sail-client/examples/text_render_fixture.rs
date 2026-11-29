#[cfg(target_os = "macos")]
mod native {
    use gpui::{
        App, Bounds, Context, TextRun, TitlebarOptions, Window, WindowBounds, WindowDecorations,
        WindowOptions, canvas, div, fill, font, point, prelude::*, px, rgb, size,
    };

    struct GlyphGrid;

    impl Render for GlyphGrid {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(rgb(0)).pl(px(16.)).pt(px(48.)).child(
                canvas(
                    |_, _, _| (),
                    |bounds, _, window, _| {
                        let face = font("Menlo");
                        let mut index = 0;
                        for (background, colors) in [
                            (0x000000, [0xffffff, 0xff678d, 0x9b9b9b]),
                            (0xffffff, [0x000000, 0xff678d, 0x9b9b9b]),
                        ] {
                            for color in colors {
                                for character in ['e', 'x', '1', 'f', 'M', 'g', '(', 'λ'] {
                                    let text = character.to_string();
                                    let line = window.text_system().shape_line(
                                        text.clone().into(),
                                        px(13.),
                                        &[TextRun {
                                            len: text.len(),
                                            font: face.clone(),
                                            color: rgb(color).into(),
                                            ..Default::default()
                                        }],
                                        None,
                                    );
                                    let run = &line.runs[0];
                                    let glyph = &run.glyphs[0];
                                    for subpixel in 0..4 {
                                        let tile = point(
                                            bounds.left() + px((index % 16) as f32 * 32.),
                                            bounds.top() + px((index / 16) as f32 * 32.),
                                        );
                                        window.paint_quad(fill(
                                            Bounds::new(tile, size(px(32.), px(32.))),
                                            rgb(background),
                                        ));
                                        window
                                            .paint_glyph(
                                                tile + point(
                                                    px(8. + subpixel as f32 / 8.),
                                                    px(19.5),
                                                ),
                                                run.font_id,
                                                glyph.id,
                                                px(13.),
                                                rgb(color).into(),
                                            )
                                            .expect("paint fixture glyph");
                                        index += 1;
                                    }
                                }
                            }
                        }
                    },
                )
                .w(px(512.))
                .h(px(384.)),
            )
        }
    }

    pub fn run() {
        gpui_platform::application()
            .with_quit_mode(gpui::QuitMode::LastWindowClosed)
            .run(|cx: &mut App| {
                cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
                let bounds = Bounds::centered(None, size(px(544.), px(448.)), cx);
                cx.open_window(
                    WindowOptions {
                        titlebar: Some(TitlebarOptions {
                            title: Some("Sail glyph rendering fixture".into()),
                            appears_transparent: true,
                            traffic_light_position: Some(point(px(16.), px(19.))),
                        }),
                        window_decorations: Some(WindowDecorations::Client),
                        app_owns_titlebar_drag: true,
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| GlyphGrid),
                )
                .expect("open glyph rendering fixture");
                cx.activate(true);
            });
    }
}

#[cfg(target_os = "macos")]
fn main() {
    native::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
