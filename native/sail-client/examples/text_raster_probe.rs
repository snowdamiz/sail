#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    use gpui::{FontWeight, RenderGlyphParams, font, point, px};
    use serde_json::json;

    let platform = gpui_platform::current_platform(true);
    let system = platform.text_system();
    let system_font = std::env::args().any(|arg| arg == "--system");
    let weight = std::env::args()
        .find_map(|arg| {
            arg.strip_prefix("--weight=")
                .and_then(|v| v.parse::<u32>().ok())
        })
        .unwrap_or(400);
    anyhow::ensure!(
        matches!(weight, 400 | 500 | 600) && (system_font || weight == 400),
        "Unsupported font weight"
    );
    let mut face = font(if system_font {
        ".SystemUIFont"
    } else {
        "Menlo"
    });
    face.weight = FontWeight(weight as f32);
    let font_id = system.font_id(&face)?;
    let font_size = px(if system_font { 12. } else { 13. });
    let selected = if std::env::args().any(|argument| argument == "--canvas") {
        gpui_apple::with_canvas_text(|| system.glyph_dilation_for_color(gpui::rgb(0xffffff).into()))
    } else if std::env::args().any(|argument| argument == "--stock") {
        4
    } else {
        system.glyph_dilation_for_color(gpui::rgb(0xffffff).into())
    };
    let mut rasters = Vec::new();
    for character in if system_font {
        if weight == 400 {
            ['s', 'r', 'c', 'm', 'W', '2', '.', 'a']
        } else {
            ['F', 'i', 'l', 'e', 's', 'M', '1', 'W']
        }
    } else {
        ['e', 'x', '1', 'f', 'M', 'g', '(', 'λ']
    } {
        let glyph_id = system
            .glyph_for_char(font_id, character)
            .ok_or_else(|| anyhow::anyhow!("missing glyph {character}"))?;
        for subpixel_x in 0..4 {
            let dilation = selected;
            let params = RenderGlyphParams {
                font_id,
                glyph_id,
                font_size,
                subpixel_variant: point(subpixel_x, 0),
                scale_factor: 2.,
                is_emoji: false,
                subpixel_rendering: false,
                dilation,
            };
            let bounds = system.glyph_raster_bounds(&params)?;
            let (size, mask) = system.rasterize_glyph(&params, bounds)?;
            rasters.push(json!({
                "character": character.to_string(),
                "subpixel": subpixel_x,
                "dilation": dilation,
                "origin": [bounds.origin.x.0, bounds.origin.y.0],
                "size": [size.width.0, size.height.0],
                "mask": mask,
            }));
        }
    }
    println!("{}", serde_json::to_string(&rasters)?);
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {}
