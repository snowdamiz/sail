//! Opaque sRGB canvas compositing. Unlike DOM text, glyph coverage is applied
//! to the encoded canvas pixels before the display color transform.
use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{
    Bounds, DevicePixels, Font, FontRun, Hsla, Pixels, PlatformTextSystem, Point,
    RenderGlyphParams, RenderImage, Size, point,
};
use image::{Frame, RgbaImage};
use tiny_skia::{FillRule, Paint, Pixmap, Rect, Stroke, Transform};

use crate::{AppleTextSystem, text_system::CANVAS_SYNTHETIC_ITALIC, with_canvas_text};

pub use tiny_skia::PathBuilder;

const MAX_GLYPHS: usize = 4096;
pub(crate) const MAX_GLYPH_BYTES: usize = 16 * 1024 * 1024;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

struct GlyphMask {
    origin: Point<DevicePixels>,
    size: Size<DevicePixels>,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct CanvasText {
    system: AppleTextSystem,
    glyphs: HashMap<(RenderGlyphParams, u32), GlyphMask>,
    glyph_bytes: usize,
}

thread_local! {
    static TEXT: RefCell<CanvasText> = RefCell::new(CanvasText::default());
}

pub struct CanvasBitmap {
    pixmap: Pixmap,
    scale: f32,
}

impl CanvasBitmap {
    pub fn new(size: Size<Pixels>, scale: f32) -> Option<Self> {
        let width = (size.width.as_f32() * scale).round() as u32;
        let height = (size.height.as_f32() * scale).round() as u32;
        if !scale.is_finite() || scale <= 0. || u64::from(width) * u64::from(height) > MAX_PIXELS {
            return None;
        }
        let mut pixmap = Pixmap::new(width, height)?;
        pixmap.fill(tiny_skia::Color::BLACK);
        Some(Self { pixmap, scale })
    }

    fn color(color: Hsla) -> [u8; 4] {
        let c: gpui::Rgba = color.into();
        [c.r, c.g, c.b, c.a].map(|v| (v.clamp(0., 1.) * 255.).round() as u8)
    }

    fn paint(color: Hsla) -> Paint<'static> {
        let [r, g, b, a] = Self::color(color);
        let mut paint = Paint::default();
        paint.set_color_rgba8(r, g, b, a);
        paint
    }

    pub fn rectangle(&mut self, bounds: Bounds<Pixels>, color: Hsla) {
        let [r, g, b, alpha] = Self::color(color);
        let edges = [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()]
            .map(|edge| edge.as_f32() * self.scale);
        // Canvas composites a device-aligned solid fill onto the opaque backing
        // store before rounding; premultiplying it to eight bits first drifts.
        if alpha < 255
            && edges
                .iter()
                .all(|edge| edge.is_finite() && edge.fract() == 0.)
        {
            let [left, top, right, bottom] = edges.map(|edge| edge as i64);
            let width = self.pixmap.width() as i64;
            let height = self.pixmap.height() as i64;
            let left = left.clamp(0, width);
            let right = right.clamp(0, width);
            let top = top.clamp(0, height);
            let bottom = bottom.clamp(0, height);
            if alpha == 0 || right <= left || bottom <= top {
                return;
            }
            let data = self.pixmap.data_mut();
            for y in top..bottom {
                let begin = ((y * width + left) * 4) as usize;
                let end = ((y * width + right) * 4) as usize;
                for pixel in data[begin..end].chunks_exact_mut(4) {
                    for (channel, source) in pixel[..3].iter_mut().zip([r, g, b]) {
                        *channel = blend(source, *channel, alpha);
                    }
                }
            }
            return;
        }
        if let Some(rect) = Rect::from_xywh(
            bounds.left().as_f32(),
            bounds.top().as_f32(),
            bounds.size.width.as_f32(),
            bounds.size.height.as_f32(),
        ) {
            self.pixmap.fill_rect(
                rect,
                &Self::paint(color),
                Transform::from_scale(self.scale, self.scale),
                None,
            );
        }
    }

    pub fn path(
        &mut self,
        path: tiny_skia::Path,
        color: Hsla,
        stroke: Option<f32>,
        clip: Option<Bounds<Pixels>>,
    ) {
        // The Canvas GPU path pass resolves four coverage samples. Rasterize the
        // shape at the sample grid, retaining only the bounded path rectangle.
        let path_bounds = path.bounds();
        let pad = stroke.unwrap_or(0.) * 2.;
        let width = self.pixmap.width() as i32;
        let height = self.pixmap.height() as i32;
        let left = ((path_bounds.left() - pad) * self.scale).floor().max(0.) as i32;
        let top = ((path_bounds.top() - pad) * self.scale).floor().max(0.) as i32;
        let right = ((path_bounds.right() + pad) * self.scale)
            .ceil()
            .min(width as f32) as i32;
        let bottom = ((path_bounds.bottom() + pad) * self.scale)
            .ceil()
            .min(height as f32) as i32;
        if right <= left || bottom <= top {
            return;
        }
        let w = (right - left) as u32;
        let h = (bottom - top) as u32;
        const GRID: u32 = 8;
        if u64::from(w) * u64::from(h) * u64::from(GRID * GRID) > MAX_PIXELS {
            return;
        }
        let Some(mut samples) = Pixmap::new(w * GRID, h * GRID) else {
            return;
        };
        let transform = Transform::from_row(
            self.scale * GRID as f32,
            0.,
            0.,
            self.scale * GRID as f32,
            0.5 - left as f32 * GRID as f32,
            0.5 - top as f32 * GRID as f32,
        );
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        paint.anti_alias = false;
        if let Some(stroke) = stroke {
            samples.stroke_path(
                &path,
                &paint,
                &Stroke {
                    width: stroke,
                    ..Stroke::default()
                },
                transform,
                None,
            );
        } else {
            samples.fill_path(&path, &paint, FillRule::Winding, transform, None);
        }
        let [r, g, b, opacity] = Self::color(color);
        let output = self.pixmap.data_mut();
        for y in 0..h {
            for x in 0..w {
                let mut coverage = 0u16;
                for (sx, sy) in [(3, 1), (7, 3), (1, 5), (5, 7)] {
                    let point_x = (left as f32 + x as f32 + sx as f32 / GRID as f32) / self.scale;
                    let point_y = (top as f32 + y as f32 + sy as f32 / GRID as f32) / self.scale;
                    if clip.is_some_and(|clip| {
                        point_x < clip.left().as_f32()
                            || point_x >= clip.right().as_f32()
                            || point_y < clip.top().as_f32()
                            || point_y >= clip.bottom().as_f32()
                    }) {
                        continue;
                    }
                    let index = ((y * GRID + sy) * w * GRID + x * GRID + sx) as usize * 4;
                    coverage += u16::from(samples.data()[index + 3] != 0);
                }
                if coverage == 0 {
                    continue;
                }
                let index = (((top as u32 + y) * width as u32 + left as u32 + x) * 4) as usize;
                let weight = u32::from(coverage) * u32::from(opacity);
                for (channel, source) in [r, g, b].into_iter().enumerate() {
                    output[index + channel] = ((u32::from(source) * weight
                        + u32::from(output[index + channel]) * (1020 - weight)
                        + 510)
                        / 1020) as u8;
                }
            }
        }
    }

    /// Paint a half ellipse with the device-space conic tessellation used by the Canvas path pass.
    pub fn half_ellipse(
        &mut self,
        center: Point<Pixels>,
        radii: Size<Pixels>,
        right: bool,
        color: Hsla,
        stroke: Option<f32>,
        clip: Option<Bounds<Pixels>>,
    ) {
        let rx = radii.width.as_f32();
        let ry = radii.height.as_f32();
        if rx <= 0. || ry <= 0. {
            return;
        }
        let w = std::f32::consts::FRAC_1_SQRT_2;
        let diagonal = rx.hypot(ry) * self.scale;
        // Rational-quadratic tessellation bound (Zheng–Sederberg), with a
        // quarter-device-pixel geometric tolerance. Filled paths use power-of-two subdivision.
        let steps = ((w * diagonal * 4. + (2. * diagonal - 1.).max(0.) * (2. - 2. * w)) / (4. * w))
            .sqrt()
            .ceil()
            .max(1.) as u32;
        let steps = if stroke.is_some() {
            steps
        } else {
            steps.next_power_of_two()
        }
        .min(1024);
        let stroke_radius = stroke.unwrap_or(0.) * 0.5;
        let offset = |p: [f32; 2], radius: f32| {
            let n = [p[0] / (rx * rx), p[1] / (ry * ry)];
            let length = n[0].hypot(n[1]);
            let direction = if right { 1. } else { -1. };
            (
                center.x.as_f32() + direction * (p[0] + radius * n[0] / length),
                center.y.as_f32() + p[1] + radius * n[1] / length,
            )
        };
        let mut points = Vec::with_capacity((steps * 2 + 1) as usize);
        for quarter in 0..2 {
            let [p0, p1, p2] = if quarter == 0 {
                [[0., -ry], [rx, -ry], [rx, 0.]]
            } else {
                [[rx, 0.], [rx, ry], [0., ry]]
            };
            for index in 0..=steps {
                if quarter > 0 && index == 0 {
                    continue;
                }
                let t = index as f32 / steps as f32;
                let a = (1. - t) * (1. - t);
                let b = 2. * w * t * (1. - t);
                let c = t * t;
                points.push([
                    (a * p0[0] + b * p1[0] + c * p2[0]) / (a + b + c),
                    (a * p0[1] + b * p1[1] + c * p2[1]) / (a + b + c),
                ]);
            }
        }
        let mut polygon: Vec<_> = points.iter().map(|&p| offset(p, stroke_radius)).collect();
        if stroke.is_some() {
            polygon.extend(points.iter().rev().map(|&p| offset(p, -stroke_radius)));
        }
        self.polygon(&polygon, color, clip);
    }

    fn polygon(&mut self, polygon: &[(f32, f32)], color: Hsla, clip: Option<Bounds<Pixels>>) {
        let bounds = polygon.iter().fold(
            (
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ),
            |(l, t, r, b), &(x, y)| (l.min(x), t.min(y), r.max(x), b.max(y)),
        );
        let left = (bounds.0 * self.scale).floor().max(0.) as u32;
        let top = (bounds.1 * self.scale).floor().max(0.) as u32;
        let right = (bounds.2 * self.scale)
            .ceil()
            .min(self.pixmap.width() as f32) as u32;
        let bottom = (bounds.3 * self.scale)
            .ceil()
            .min(self.pixmap.height() as f32) as u32;
        let [r, g, b, alpha] = Self::color(color);
        let width = self.pixmap.width();
        let pixels = self.pixmap.data_mut();
        for y in top..bottom {
            for x in left..right {
                let mut coverage = 0u32;
                for (sx, sy) in [(3., 1.), (7., 3.), (1., 5.), (5., 7.)] {
                    let sx = (x as f32 + sx / 8.) / self.scale;
                    let sy = (y as f32 + sy / 8.) / self.scale;
                    if clip.is_some_and(|clip| {
                        sx < clip.left().as_f32()
                            || sx >= clip.right().as_f32()
                            || sy < clip.top().as_f32()
                            || sy >= clip.bottom().as_f32()
                    }) {
                        continue;
                    }
                    let inside = polygon.iter().zip(polygon.iter().cycle().skip(1)).fold(
                        false,
                        |inside, (&(ax, ay), &(bx, by))| {
                            if (ay > sy) != (by > sy) && sx < ax + (sy - ay) * (bx - ax) / (by - ay)
                            {
                                !inside
                            } else {
                                inside
                            }
                        },
                    );
                    coverage += u32::from(inside);
                }
                if coverage == 0 {
                    continue;
                }
                let index = ((y * width + x) * 4) as usize;
                let weight = coverage * u32::from(alpha);
                for (channel, source) in [r, g, b].into_iter().enumerate() {
                    pixels[index + channel] = ((u32::from(source) * weight
                        + u32::from(pixels[index + channel]) * (1020 - weight)
                        + 510)
                        / 1020) as u8;
                }
            }
        }
    }

    pub fn text(
        &mut self,
        text: &str,
        font: &Font,
        font_size: Pixels,
        bounds: Bounds<Pixels>,
        baseline: Pixels,
        centered: bool,
        color: Hsla,
    ) -> anyhow::Result<()> {
        if bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO {
            return Ok(());
        }
        anyhow::ensure!(
            font_size.as_f32().is_finite() && font_size > Pixels::ZERO,
            "Invalid canvas font size"
        );
        TEXT.with(|state| {
            let mut state = state.borrow_mut();
            let font_id = state.system.font_id(font)?;
            let line = state.system.layout_line(
                text,
                font_size,
                &[FontRun {
                    len: text.len(),
                    font_id,
                }],
            );
            let left = bounds.left().as_f32();
            let width = bounds.size.width.as_f32();
            let advance = if centered && line.runs.len() == 1 && line.runs[0].glyphs.len() == 1 {
                state.system.canvas_advance(
                    line.runs[0].font_id,
                    line.runs[0].glyphs[0].id,
                    font_size,
                )
            } else {
                line.width.as_f32()
            };
            let stretch = if advance > width && advance > 0. {
                width / advance
            } else {
                1.
            };
            let origin_x = if centered {
                left + (width - advance * stretch) / 2.
            } else {
                left
            };
            let dilation = with_canvas_text(|| state.system.glyph_dilation_for_color(color));
            let CanvasText {
                system,
                glyphs,
                glyph_bytes,
            } = &mut *state;
            for run in &line.runs {
                let dilation = if font.style == gpui::FontStyle::Italic
                    && system.canvas_synthetic_italic(run.font_id)
                {
                    dilation | CANVAS_SYNTHETIC_ITALIC
                } else {
                    dilation
                };
                for glyph in &run.glyphs {
                    let x = (origin_x + glyph.position.x.as_f32() * stretch) * self.scale;
                    let x = (x * 4. + 0.5).floor() as i32;
                    let y = ((bounds.top() + baseline + glyph.position.y).as_f32() * self.scale)
                        .round() as i32;
                    let params = RenderGlyphParams {
                        font_id: run.font_id,
                        glyph_id: glyph.id,
                        font_size,
                        subpixel_variant: point(x.rem_euclid(4) as u8, 0),
                        scale_factor: self.scale,
                        is_emoji: glyph.is_emoji,
                        subpixel_rendering: false,
                        dilation,
                    };
                    let key = (params, stretch.to_bits());
                    if !glyphs.contains_key(&key) {
                        let (origin, size, bytes) = system.canvas_raster(&key.0, stretch)?;
                        if bytes.is_empty() {
                            continue;
                        }
                        if glyphs.len() >= MAX_GLYPHS
                            || *glyph_bytes + bytes.len() > MAX_GLYPH_BYTES
                        {
                            glyphs.clear();
                            *glyph_bytes = 0;
                        }
                        *glyph_bytes += bytes.len();
                        glyphs.insert(
                            key.clone(),
                            GlyphMask {
                                origin,
                                size,
                                bytes,
                            },
                        );
                    }
                    let glyph_mask = &glyphs[&key];
                    self.blit(
                        glyph_mask,
                        (x.div_euclid(4), y),
                        bounds,
                        color,
                        glyph.is_emoji,
                    );
                }
            }
            Ok(())
        })
    }

    fn blit(
        &mut self,
        glyph: &GlyphMask,
        origin: (i32, i32),
        clip: Bounds<Pixels>,
        color: Hsla,
        emoji: bool,
    ) {
        let [r, g, b, opacity] = Self::color(color);
        let clip_l = (clip.left().as_f32() * self.scale).round() as i32;
        let clip_t = (clip.top().as_f32() * self.scale).round() as i32;
        let clip_r = (clip.right().as_f32() * self.scale).round() as i32;
        let clip_b = (clip.bottom().as_f32() * self.scale).round() as i32;
        let stride = self.pixmap.width() as i32;
        let height = self.pixmap.height() as i32;
        let data = self.pixmap.data_mut();
        let width = glyph.size.width.0;
        for gy in 0..glyph.size.height.0 {
            let y = origin.1 + glyph.origin.y.0 + gy;
            if y < clip_t.max(0) || y >= clip_b.min(height) {
                continue;
            }
            for gx in 0..width {
                let x = origin.0 + glyph.origin.x.0 + gx;
                if x < clip_l.max(0) || x >= clip_r.min(stride) {
                    continue;
                }
                let index = (gy * width + gx) as usize;
                let (source, alpha) = if emoji {
                    let p = &glyph.bytes[index * 4..index * 4 + 4];
                    ([p[2], p[1], p[0]], p[3])
                } else {
                    ([r, g, b], glyph.bytes[index])
                };
                let pixel = &mut data[((y * stride + x) * 4) as usize..][..4];
                let alpha = ((u16::from(alpha) * u16::from(opacity) + 127) / 255) as u8;
                for i in 0..3 {
                    pixel[i] = blend(source[i], pixel[i], alpha);
                }
            }
        }
    }

    pub fn into_image(self) -> Arc<RenderImage> {
        let (width, height) = (self.pixmap.width(), self.pixmap.height());
        let mut bytes = self.pixmap.take();
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Arc::new(RenderImage::new(vec![Frame::new(
            RgbaImage::from_raw(width, height, bytes).expect("valid pixmap dimensions"),
        )]))
    }
}

fn blend(source: u8, destination: u8, alpha: u8) -> u8 {
    ((u32::from(source) * u32::from(alpha)
        + u32::from(destination) * (255 - u32::from(alpha))
        + 127)
        / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{px, rgb, size};

    #[test]
    fn opaque_canvas_blends_before_exporting_bgra() {
        let mut canvas = CanvasBitmap::new(size(px(2.), px(2.)), 1.).unwrap();
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(2.), px(2.)));
        canvas.rectangle(bounds, rgb(0x121212).into());
        canvas.polygon(&[(0., 0.), (2., 2.), (0., 2.)], rgb(0x11a8cd).into(), None);
        let image = canvas.into_image();
        assert_eq!(
            image.as_bytes(0).unwrap(),
            &[
                112, 93, 18, 255, 18, 18, 18, 255, 205, 168, 17, 255, 112, 93, 18, 255
            ],
        );
    }

    #[test]
    fn aligned_translucent_fill_matches_canvas_source_over() {
        let mut canvas = CanvasBitmap::new(size(px(2.), px(2.)), 2.).unwrap();
        canvas.rectangle(
            Bounds::new(point(px(0.), px(0.)), size(px(2.), px(2.))),
            rgb(0x080808).into(),
        );
        canvas.rectangle(
            Bounds::new(point(px(0.5), px(0.5)), size(px(1.), px(1.))),
            gpui::rgba(0x487abf59).into(),
        );
        let image = canvas.into_image();
        let pixels = image.as_bytes(0).unwrap();
        for y in 0..4 {
            for x in 0..4 {
                let expected = if (1..3).contains(&x) && (1..3).contains(&y) {
                    [72, 48, 30, 255]
                } else {
                    [8, 8, 8, 255]
                };
                assert_eq!(&pixels[(y * 4 + x) * 4..(y * 4 + x + 1) * 4], &expected);
            }
        }
    }

    #[test]
    fn dimensions_are_bounded() {
        assert!(CanvasBitmap::new(size(px(100_000.), px(100_000.)), 1.).is_none());
        assert!(CanvasBitmap::new(size(px(1.), px(1.)), f32::NAN).is_none());
        assert!(CanvasBitmap::new(size(px(0.), px(1.)), 1.).is_none());
    }
}
