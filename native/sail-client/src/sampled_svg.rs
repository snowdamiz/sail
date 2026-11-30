use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{App, Bounds, Hsla, Pixels, Point, Window, fill, point, px, size};
use tiny_skia::{FillRule, Path, PathSegment, Point as SvgPoint, Transform};

use crate::icons::icon_svg_bytes;

#[derive(Clone, Copy)]
struct Span {
    x: i32,
    y: i32,
    length: i32,
    samples: [f32; 4],
}

impl Span {
    fn opacity(&self) -> f32 {
        self.samples.iter().sum::<f32>() / 4.
    }
}

type Key = (&'static str, u32, u32, u32, u32, u32);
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

// The browser preserves SVG elliptical arcs as rational conics instead of
// converting them to cubic curves. Subdivide in device space before MSAA.
fn conic_edges(
    a: SvgPoint,
    b: SvgPoint,
    c: SvgPoint,
    weight: f32,
    edges: &mut Vec<(SvgPoint, SvgPoint)>,
) {
    let center = SvgPoint::from_xy(
        (a.x.min(b.x).min(c.x) + a.x.max(b.x).max(c.x)) / 2.,
        (a.y.min(b.y).min(c.y) + a.y.max(b.y).max(c.y)) / 2.,
    );
    let local = |p: SvgPoint| SvgPoint::from_xy(p.x - center.x, p.y - center.y);
    let [pa, pb, pc] = [a, b, c].map(local);
    let max_len = pa.x.hypot(pa.y).max(pb.x.hypot(pb.y)).max(pc.x.hypot(pc.y));
    let dp = (pa.x + pc.x - 2. * weight * pb.x).hypot(pa.y + pc.y - 2. * weight * pb.y);
    let dw = (2. - 2. * weight).abs();
    let n = (((dp * 4. + (max_len * 4. - 1.).max(0.) * dw) / (4. * weight.min(1.)))
        .sqrt()
        .ceil()
        .max(1.) as usize)
        .next_power_of_two()
        .min(64);
    let mut last = a;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let w0 = (1. - t) * (1. - t);
        let w1 = 2. * weight * t * (1. - t);
        let w2 = t * t;
        let sum = w0 + w1 + w2;
        let point = if i == n {
            c
        } else {
            SvgPoint::from_xy(
                (w0 * a.x + w1 * b.x + w2 * c.x) / sum,
                (w0 * a.y + w1 * b.y + w2 * c.y) / sum,
            )
        };
        edges.push((last, point));
        last = point;
    }
}

fn arc_path_edges(source: &str, transform: Transform) -> Option<Vec<(SvgPoint, SvgPoint)>> {
    use svgtypes::PathSegment::*;
    if !source.contains(['a', 'A']) {
        return None;
    }
    let mut last = lyon_geom::point(0f64, 0f64);
    let mut start = last;
    let mut open = false;
    let mapped = |point: lyon_geom::Point<f64>| {
        let mut point = SvgPoint::from_xy(point.x as f32, point.y as f32);
        transform.map_point(&mut point);
        point
    };
    let mut edges = Vec::new();
    for segment in svgtypes::PathParser::from(source) {
        let at = |abs, x, y| {
            if abs {
                lyon_geom::point(x, y)
            } else {
                lyon_geom::point(last.x + x, last.y + y)
            }
        };
        match segment.ok()? {
            MoveTo { abs, x, y } => {
                if open && start != last {
                    edges.push((mapped(last), mapped(start)));
                }
                last = at(abs, x, y);
                start = last;
                open = true;
            }
            LineTo { abs, x, y } => {
                let end = at(abs, x, y);
                edges.push((mapped(last), mapped(end)));
                last = end;
            }
            HorizontalLineTo { abs, x } => {
                let end = lyon_geom::point(if abs { x } else { last.x + x }, last.y);
                edges.push((mapped(last), mapped(end)));
                last = end;
            }
            VerticalLineTo { abs, y } => {
                let end = lyon_geom::point(last.x, if abs { y } else { last.y + y });
                edges.push((mapped(last), mapped(end)));
                last = end;
            }
            EllipticalArc {
                abs,
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
            } => {
                let end = at(abs, x, y);
                let arc = lyon_geom::SvgArc {
                    from: last,
                    to: end,
                    radii: lyon_geom::vector(rx, ry),
                    x_rotation: lyon_geom::Angle::degrees(x_axis_rotation),
                    flags: lyon_geom::ArcFlags { large_arc, sweep },
                };
                if arc.is_straight_line() {
                    edges.push((mapped(last), mapped(end)));
                } else {
                    let arc = arc.to_arc();
                    let sweep = arc.sweep_angle.radians;
                    let pieces = ((sweep.abs() / std::f64::consts::FRAC_PI_2 - 1e-10)
                        .ceil()
                        .max(1.)) as usize;
                    let delta = sweep / pieces as f64;
                    let weight = (delta / 2.).cos();
                    let at_angle = |angle: f64, scale: f64| {
                        let x = arc.radii.x * angle.cos() * scale;
                        let y = arc.radii.y * angle.sin() * scale;
                        let (sin, cos) = arc.x_rotation.radians.sin_cos();
                        lyon_geom::point(
                            arc.center.x + x * cos - y * sin,
                            arc.center.y + x * sin + y * cos,
                        )
                    };
                    let mut from = last;
                    for piece in 0..pieces {
                        let angle = arc.start_angle.radians + delta * piece as f64;
                        let control = at_angle(angle + delta / 2., 1. / weight);
                        let to = if piece + 1 == pieces {
                            end
                        } else {
                            at_angle(angle + delta, 1.)
                        };
                        conic_edges(
                            mapped(from),
                            mapped(control),
                            mapped(to),
                            weight as f32,
                            &mut edges,
                        );
                        from = to;
                    }
                }
                last = end;
            }
            ClosePath { .. } => {
                if last != start {
                    edges.push((mapped(last), mapped(start)));
                }
                last = start;
                open = false;
            }
            _ => return None,
        }
    }
    if open && last != start {
        edges.push((mapped(last), mapped(start)));
    }
    Some(edges)
}

fn polygon_ring(points: &[SvgPoint], edges: &mut Vec<(SvgPoint, SvgPoint)>) {
    if points.len() < 3 {
        return;
    }
    for i in 0..points.len() {
        edges.push((points[i], points[(i + 1) % points.len()]));
    }
}

// For straight, round-joined strokes the browser tessellates a point stroke
// into a regular polygon for each round cap, rather than a continuous circle.
fn rounded_polyline_edges(
    path: &Path,
    transform: Transform,
    stroke_width: f32,
) -> Option<Vec<(SvgPoint, SvgPoint)>> {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let map = |mut value: SvgPoint| {
        transform.map_point(&mut value);
        value
    };
    let zero = map(SvgPoint::from_xy(0., 0.));
    let basis_x = map(SvgPoint::from_xy(1., 0.)) - zero;
    let basis_y = map(SvgPoint::from_xy(0., 1.)) - zero;
    let scale = basis_x.x.hypot(basis_x.y);
    if scale == 0.
        || (scale - basis_y.x.hypot(basis_y.y)).abs() > 1e-4
        || (basis_x.x * basis_y.x + basis_x.y * basis_y.y).abs() > 1e-4
    {
        return None;
    }
    let radius = stroke_width * scale / 2.;
    if radius <= 0. {
        return None;
    }
    let radial = 0.5 / (1. - 0.25 / radius).max(-1.).acos();
    let cap_count = 2 * (PI * radial).ceil().clamp(2., 64.) as usize;
    let cap_angle = basis_y.y.atan2(basis_y.x);
    let mut contours = Vec::<Vec<SvgPoint>>::new();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => contours.push(vec![map(p)]),
            PathSegment::LineTo(p) => contours.last_mut()?.push(map(p)),
            _ => return None,
        }
    }
    let point_at = |center: SvgPoint, angle: f32| {
        SvgPoint::from_xy(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        )
    };
    let mut edges = Vec::new();
    for points in contours {
        let mut angles = Vec::new();
        for pair in points.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let v = b - a;
            if v.x == 0. && v.y == 0. {
                return None;
            }
            let angle = v.y.atan2(v.x);
            angles.push(angle);
            let n = SvgPoint::from_xy(-angle.sin() * radius, angle.cos() * radius);
            polygon_ring(&[a + n, a - n, b - n, b + n], &mut edges);
        }
        if angles.is_empty() {
            return None;
        }
        for center in [points[0], *points.last()?] {
            let circle: Vec<_> = (0..cap_count)
                .map(|i| point_at(center, cap_angle + TAU * i as f32 / cap_count as f32))
                .collect();
            polygon_ring(&circle, &mut edges);
        }
        for (i, pair) in angles.windows(2).enumerate() {
            let delta = pair[1] - pair[0];
            let turn = delta.sin().atan2(delta.cos());
            if turn.abs() <= f32::EPSILON {
                continue;
            }
            let (start, sweep) = if turn > 0. {
                (pair[0] - FRAC_PI_2, turn)
            } else {
                (pair[0] + FRAC_PI_2 + turn, -turn)
            };
            let count = (sweep * radial).ceil().clamp(1., 64.) as usize;
            let center = points[i + 1];
            let mut arc = vec![center];
            arc.extend(
                (0..=count).map(|i| point_at(center, start + sweep * i as f32 / count as f32)),
            );
            polygon_ring(&arc, &mut edges);
        }
    }
    Some(edges)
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

fn append_group<'a>(
    group: &usvg::Group,
    root: Transform,
    width: u32,
    height: u32,
    inherited_opacity: f32,
    coverage: &mut [[f32; 4]],
    source_paths: &mut impl Iterator<Item = Option<&'a str>>,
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
                append_group(group, root, width, height, opacity, coverage, source_paths)?
            }
            usvg::Node::Path(path) => {
                let transform = path.abs_transform().post_concat(root);
                let source = source_paths.next()?;
                let (edges, rule, alpha) = match (path.fill(), path.stroke()) {
                    (Some(fill), None) if matches!(fill.paint(), usvg::Paint::Color(_)) => (
                        source
                            .and_then(|source| arc_path_edges(source, transform))
                            .unwrap_or_else(|| polygon_edges(path.data(), transform)),
                        match fill.rule() {
                            usvg::FillRule::NonZero => FillRule::Winding,
                            usvg::FillRule::EvenOdd => FillRule::EvenOdd,
                        },
                        opacity * fill.opacity().get(),
                    ),
                    (None, Some(stroke))
                        if matches!(stroke.paint(), usvg::Paint::Color(_))
                            && stroke.dasharray().is_none() =>
                    {
                        let edges = if stroke.linecap() == usvg::LineCap::Round
                            && stroke.linejoin() == usvg::LineJoin::Round
                        {
                            rounded_polyline_edges(path.data(), transform, stroke.width().get())
                        } else {
                            None
                        };
                        let edges = if let Some(edges) = edges {
                            edges
                        } else {
                            let path = path.data().stroke(&stroke.to_tiny_skia(), 2.)?;
                            polygon_edges(&path, transform)
                        };
                        (edges, FillRule::Winding, opacity * stroke.opacity().get())
                    }
                    _ => return None,
                };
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

#[derive(Clone, Copy)]
pub(crate) struct SvgStyle {
    pub width: Pixels,
    pub stroke_width: Option<f32>,
}

fn sample(
    path: &'static str,
    scale: f32,
    x: f32,
    y: f32,
    style: Option<SvgStyle>,
) -> Option<Vec<Span>> {
    if !scale.is_finite() || !(0.5..=4.).contains(&scale) {
        return None;
    }
    let bytes = icon_svg_bytes(path)?;
    let options = usvg::Options {
        style_sheet: style
            .and_then(|style| style.stroke_width)
            .map(|width| format!("svg {{ stroke-width: {width}; }}")),
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(bytes, &options).ok()?;
    let doc = roxmltree::Document::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let mut source_paths = doc
        .descendants()
        .filter(|node| {
            [
                "path", "rect", "circle", "ellipse", "line", "polyline", "polygon",
            ]
            .iter()
            .any(|name| node.has_tag_name(*name))
        })
        .map(|node| node.attribute("d"));
    let scale = scale * style.map_or(1., |style| style.width.as_f32() / tree.size().width());
    if !scale.is_finite() || scale <= 0. {
        return None;
    }
    let width = (tree.size().width() * scale + x).ceil() as u32;
    let height = (tree.size().height() * scale + y).ceil() as u32;
    if width == 0 || height == 0 || width > 128 || height > 128 {
        return None;
    }
    let mut coverage = vec![[0.; 4]; (width * height) as usize];
    let root = Transform::from_row(scale, 0., 0., scale, x, y);
    append_group(
        tree.root(),
        root,
        width,
        height,
        1.,
        &mut coverage,
        &mut source_paths,
    )?;
    if source_paths.next().is_some() {
        return None;
    }
    for pixel in &mut coverage {
        pixel.sort_by(f32::total_cmp);
    }
    let mut spans = Vec::new();
    for y in 0..height {
        let samples = |x| coverage[(y * width + x) as usize];
        let mut x = 0;
        while x < width {
            let coverage = samples(x);
            let start = x;
            x += 1;
            while x < width && samples(x) == coverage {
                x += 1;
            }
            if coverage[3] > 0. {
                spans.push(Span {
                    x: start as i32,
                    y: y as i32,
                    length: (x - start) as i32,
                    samples: coverage,
                });
            }
        }
    }
    Some(spans)
}

/// Paint a monochrome vector icon using the four device-space coverage samples.
/// The source paths, fill rules and per-path opacity remain in the bundled SVG.
pub(crate) fn paint(
    path: &'static str,
    origin: Point<Pixels>,
    color: Hsla,
    backdrop: Option<(Hsla, Hsla)>,
    window: &mut Window,
    cx: &App,
) {
    let _ = paint_vector(path, origin, None, color, backdrop, window, cx);
}

pub(crate) fn paint_sized(
    path: &'static str,
    origin: Point<Pixels>,
    style: SvgStyle,
    color: Hsla,
    backdrop: Option<(Hsla, Hsla)>,
    window: &mut Window,
    cx: &App,
) -> bool {
    paint_vector(path, origin, Some(style), color, backdrop, window, cx)
}

fn paint_vector(
    path: &'static str,
    origin: Point<Pixels>,
    style: Option<SvgStyle>,
    color: Hsla,
    _backdrop: Option<(Hsla, Hsla)>,
    window: &mut Window,
    _cx: &App,
) -> bool {
    let scale = window.scale_factor();
    let x = origin.x.as_f32() * scale;
    let y = origin.y.as_f32() * scale;
    let base_x = x.floor();
    let base_y = y.floor();
    let (fx, fy) = (x - base_x, y - base_y);
    let key = (
        path,
        scale.to_bits(),
        fx.to_bits(),
        fy.to_bits(),
        style.map_or(0., |style| style.width.as_f32()).to_bits(),
        style
            .and_then(|style| style.stroke_width)
            .unwrap_or(0.)
            .to_bits(),
    );
    let spans = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(spans) = cache.get(&key) {
            return Some(spans.clone());
        }
        let spans = Rc::new(sample(path, scale, fx, fy, style)?);
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, spans.clone());
        Some(spans)
    });
    let Some(spans) = spans else { return false };
    if spans.is_empty() {
        return false;
    }
    #[cfg(target_os = "macos")]
    let compositor = window
        .display(_cx)
        .and_then(|display| gpui_apple::DisplaySampleCompositor::for_display(display.id()));
    #[cfg(target_os = "macos")]
    let mut resolved = HashMap::new();
    for span in spans.iter() {
        let paint = color.opacity(span.opacity());
        #[cfg(target_os = "macos")]
        let paint = if let Some(compositor) = compositor {
            *resolved
                .entry(span.samples.map(f32::to_bits))
                .or_insert_with(|| {
                    compositor
                        .resolve(color, span.samples, _backdrop)
                        .unwrap_or(paint)
                })
        } else {
            paint
        };
        window.paint_quad(fill(
            Bounds::new(
                point(
                    px((base_x + span.x as f32) / scale),
                    px((base_y + span.y as f32) / scale),
                ),
                size(px(span.length as f32 / scale), px(1. / scale)),
            ),
            paint,
        ));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::{
        ICON_TREE_CHEVRON_DOWN, ICON_TREE_CHEVRON_RIGHT, ICON_TREE_FILE, ICON_TREE_MARKDOWN,
        ICON_TREE_NPM, ICON_TREE_TEXT, ICON_TREE_TYPESCRIPT,
    };

    #[test]
    fn sized_css_strokes_resolve_round_caps_without_expanding_past_viewport() {
        use crate::icons::{ICON_CHEVRONS_DOWN_UP, ICON_CHEVRONS_UP_DOWN};
        for icon in [ICON_CHEVRONS_DOWN_UP, ICON_CHEVRONS_UP_DOWN] {
            let thin = sample(
                icon,
                2.,
                0.,
                0.,
                Some(SvgStyle {
                    width: px(14.),
                    stroke_width: Some(1.75),
                }),
            )
            .unwrap();
            let thick = sample(
                icon,
                2.,
                0.,
                0.,
                Some(SvgStyle {
                    width: px(14.),
                    stroke_width: Some(2.),
                }),
            )
            .unwrap();
            let area = |spans: &[Span]| {
                spans
                    .iter()
                    .map(|s| s.length as f32 * s.opacity())
                    .sum::<f32>()
            };
            assert!(area(&thin) > 0. && area(&thin) < area(&thick));
            assert!(
                thin.iter()
                    .all(|s| s.x >= 0 && s.y >= 0 && s.x + s.length <= 28 && s.y < 28)
            );
        }
    }

    #[test]
    fn toolbar_icons_have_visible_device_bounded_strokes() {
        use crate::icons::{
            ICON_CHEVRON_DOWN, ICON_COLUMNS_2, ICON_FILE_DIFF, ICON_FOLDER_TREE, ICON_MAXIMIZE_2,
            ICON_MINIMIZE_2, ICON_PANEL_BOTTOM, ICON_PANEL_RIGHT, ICON_PILCROW, ICON_PLUS,
            ICON_ROWS_3, ICON_WRAP_TEXT, ICON_X,
        };
        for icon in [
            ICON_CHEVRON_DOWN,
            ICON_COLUMNS_2,
            ICON_FILE_DIFF,
            ICON_FOLDER_TREE,
            ICON_MAXIMIZE_2,
            ICON_MINIMIZE_2,
            ICON_PANEL_BOTTOM,
            ICON_PANEL_RIGHT,
            ICON_PILCROW,
            ICON_PLUS,
            ICON_ROWS_3,
            ICON_WRAP_TEXT,
            ICON_X,
        ] {
            for scale in [1., 2.] {
                let width = 14.;
                let spans = sample(
                    icon,
                    scale,
                    0.5,
                    0.5,
                    Some(SvgStyle {
                        width: px(width),
                        stroke_width: Some(1.75),
                    }),
                )
                .expect(icon);
                assert!(!spans.is_empty(), "{icon}");
                let end = (width * scale + 0.5).ceil() as i32;
                assert!(
                    spans.iter().all(|s| s.x >= 0
                        && s.y >= 0
                        && s.x + s.length <= end
                        && s.y < end
                        && s.opacity() > 0.
                        && s.opacity() <= 1.),
                    "{icon}"
                );
            }
        }
    }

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
                let spans =
                    sample(asset, scale, 0.8, 0.6, None).expect("supported filled vector asset");
                assert!(!spans.is_empty());
                assert!(spans.iter().all(|s| s.x >= 0
                    && s.y >= 0
                    && s.x + s.length <= (16. * scale + 0.8).ceil() as i32
                    && s.y < (16. * scale + 0.6).ceil() as i32
                    && s.length > 0
                    && s.opacity() > 0.
                    && s.opacity() <= 1.));
                assert!(spans.iter().any(|s| s.opacity() == 1.));
            }
        }
    }
}
