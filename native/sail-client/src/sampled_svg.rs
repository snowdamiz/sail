use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{Bounds, Hsla, Pixels, Point, Window, fill, point, px, size};
use tiny_skia::{FillRule, Path, PathSegment, Point as SvgPoint, Transform};

use crate::icons::icon_svg_bytes;

#[derive(Clone, Copy)]
struct Span {
    x: i32,
    y: i32,
    length: i32,
    opacity: f32,
}

type Key = (&'static str, u32, u32, u32);
thread_local! {
    static CACHE: RefCell<HashMap<Key, Rc<Vec<Span>>>> = RefCell::new(HashMap::new());
}

fn mix(a: SvgPoint, b: SvgPoint, t: f32) -> SvgPoint {
    SvgPoint::from_xy(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn second_difference(a: SvgPoint, b: SvgPoint, c: SvgPoint) -> f32 {
    (a.x - 2. * b.x + c.x).hypot(a.y - 2. * b.y + c.y)
}

fn steps(length: f32, degree: f32) -> usize {
    ((length * 4. * degree * (degree - 1.) / 8.)
        .sqrt()
        .ceil()
        .max(1.) as usize)
        .next_power_of_two()
        .min(64)
}

fn polygon_edges(path: &Path, transform: Transform) -> Vec<(SvgPoint, SvgPoint)> {
    let Some(path) = path.clone().transform(transform) else {
        return Vec::new();
    };
    let mut edges = Vec::new();
    let mut iter = path.segments();
    iter.set_auto_close(true);
    let mut last = SvgPoint::from_xy(0., 0.);
    let mut start = last;
    let mut open = false;
    for segment in iter {
        match segment {
            PathSegment::MoveTo(point) => {
                if open && last != start {
                    edges.push((last, start));
                }
                start = point;
                last = point;
                open = true;
            }
            PathSegment::LineTo(point) => {
                edges.push((last, point));
                last = point;
            }
            PathSegment::QuadTo(control, end) => {
                let begin = last;
                let n = steps(second_difference(begin, control, end), 2.);
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let point = mix(mix(begin, control, t), mix(control, end, t), t);
                    edges.push((last, point));
                    last = point;
                }
            }
            PathSegment::CubicTo(a, b, end) => {
                let begin = last;
                let n = steps(
                    second_difference(begin, a, b).max(second_difference(a, b, end)),
                    3.,
                );
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let p = mix(begin, a, t);
                    let q = mix(a, b, t);
                    let r = mix(b, end, t);
                    let point = mix(mix(p, q, t), mix(q, r, t), t);
                    edges.push((last, point));
                    last = point;
                }
            }
            PathSegment::Close => {
                if last != start {
                    edges.push((last, start));
                }
                last = start;
                open = false;
            }
        }
    }
    if open && last != start {
        edges.push((last, start));
    }
    edges
}

fn contains(edges: &[(SvgPoint, SvgPoint)], x: f32, y: f32, rule: FillRule) -> bool {
    let mut winding = 0i32;
    for &(a, b) in edges {
        let (low, high, direction) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
        if y >= low.y && y < high.y && x < low.x + (high.x - low.x) * (y - low.y) / (high.y - low.y)
        {
            winding += direction;
        }
    }
    match rule {
        FillRule::Winding => winding != 0,
        FillRule::EvenOdd => winding % 2 != 0,
    }
}

fn append_group(
    group: &usvg::Group,
    root: Transform,
    width: u32,
    height: u32,
    inherited_opacity: f32,
    coverage: &mut [[f32; 4]],
) -> Option<()> {
    let opacity = inherited_opacity * group.opacity().get();
    if group.clip_path().is_some() || group.mask().is_some() || !group.filters().is_empty() {
        return None;
    }
    // Our filled icon assets contain only single-path opacity groups.
    if group.opacity().get() != 1. && group.children().len() != 1 {
        return None;
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(group) => {
                append_group(group, root, width, height, opacity, coverage)?
            }
            usvg::Node::Path(path) => {
                let fill = path.fill()?;
                if path.stroke().is_some() || !matches!(fill.paint(), usvg::Paint::Color(_)) {
                    return None;
                }
                let rule = match fill.rule() {
                    usvg::FillRule::NonZero => FillRule::Winding,
                    usvg::FillRule::EvenOdd => FillRule::EvenOdd,
                };
                let edges = polygon_edges(path.data(), path.abs_transform().post_concat(root));
                let alpha = opacity * fill.opacity().get();
                for y in 0..height {
                    for x in 0..width {
                        let pixel = &mut coverage[(y * width + x) as usize];
                        for (sample, (sx, sy)) in [
                            (0.375, 0.125),
                            (0.875, 0.375),
                            (0.125, 0.625),
                            (0.625, 0.875),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if contains(&edges, x as f32 + sx, y as f32 + sy, rule) {
                                pixel[sample] = alpha + pixel[sample] * (1. - alpha);
                            }
                        }
                    }
                }
            }
            _ => return None,
        }
    }
    Some(())
}

fn sample(path: &'static str, scale: f32, x: f32, y: f32) -> Option<Vec<Span>> {
    if !scale.is_finite() || !(0.5..=4.).contains(&scale) {
        return None;
    }
    let tree = usvg::Tree::from_data(icon_svg_bytes(path)?, &usvg::Options::default()).ok()?;
    let width = (tree.size().width() * scale + x).ceil() as u32;
    let height = (tree.size().height() * scale + y).ceil() as u32;
    if width == 0 || height == 0 || width > 128 || height > 128 {
        return None;
    }
    let mut coverage = vec![[0.; 4]; (width * height) as usize];
    let root = Transform::from_row(scale, 0., 0., scale, x, y);
    append_group(tree.root(), root, width, height, 1., &mut coverage)?;
    let mut spans = Vec::new();
    for y in 0..height {
        let alpha = |x| coverage[(y * width + x) as usize].iter().sum::<f32>() / 4.;
        let mut x = 0;
        while x < width {
            let opacity = alpha(x);
            let start = x;
            x += 1;
            while x < width && alpha(x) == opacity {
                x += 1;
            }
            if opacity > 0. {
                spans.push(Span {
                    x: start as i32,
                    y: y as i32,
                    length: (x - start) as i32,
                    opacity,
                });
            }
        }
    }
    Some(spans)
}

/// Paint a filled, monochrome vector icon using the four device-space coverage samples.
/// The source paths, fill rules and per-path opacity remain in the bundled SVG.
pub(crate) fn paint(path: &'static str, origin: Point<Pixels>, color: Hsla, window: &mut Window) {
    let scale = window.scale_factor();
    let x = origin.x.as_f32() * scale;
    let y = origin.y.as_f32() * scale;
    let base_x = x.floor();
    let base_y = y.floor();
    let (fx, fy) = (x - base_x, y - base_y);
    let key = (path, scale.to_bits(), fx.to_bits(), fy.to_bits());
    let spans = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(spans) = cache.get(&key) {
            return Some(spans.clone());
        }
        let spans = Rc::new(sample(path, scale, fx, fy)?);
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, spans.clone());
        Some(spans)
    });
    let Some(spans) = spans else { return };
    for span in spans.iter() {
        window.paint_quad(fill(
            Bounds::new(
                point(
                    px((base_x + span.x as f32) / scale),
                    px((base_y + span.y as f32) / scale),
                ),
                size(px(span.length as f32 / scale), px(1. / scale)),
            ),
            color.opacity(span.opacity),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::{
        ICON_TREE_CHEVRON_DOWN, ICON_TREE_CHEVRON_RIGHT, ICON_TREE_FILE, ICON_TREE_MARKDOWN,
        ICON_TREE_NPM, ICON_TREE_TEXT, ICON_TREE_TYPESCRIPT,
    };

    #[test]
    fn bundled_vector_assets_resolve_visible_bounded_device_spans() {
        for asset in [
            ICON_TREE_CHEVRON_DOWN,
            ICON_TREE_CHEVRON_RIGHT,
            ICON_TREE_FILE,
            ICON_TREE_MARKDOWN,
            ICON_TREE_NPM,
            ICON_TREE_TEXT,
            ICON_TREE_TYPESCRIPT,
        ] {
            for scale in [1., 2.] {
                let spans = sample(asset, scale, 0.8, 0.6).expect("supported filled vector asset");
                assert!(!spans.is_empty());
                assert!(spans.iter().all(|s| s.x >= 0
                    && s.y >= 0
                    && s.x + s.length <= (16. * scale + 0.8).ceil() as i32
                    && s.y < (16. * scale + 0.6).ceil() as i32
                    && s.length > 0
                    && s.opacity > 0.
                    && s.opacity <= 1.));
                assert!(spans.iter().any(|s| s.opacity == 1.));
            }
        }
    }
}
