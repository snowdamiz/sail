use gpui::{Bounds, Hsla, Pixels, Window, fill, point, px, size};

fn corner_coverage(x: f32, y: f32, radius: f32) -> f32 {
    let distance_squared = x * x + y * y;
    if distance_squared == 0. {
        1.
    } else {
        (0.5 + (radius * radius - distance_squared) / (2. * distance_squared.sqrt())).clamp(0., 1.)
    }
}

/// Paint a device-aligned CSS rounded fill using the analytic circle coverage
/// at the physical pixel centers. Emit only the edge strips and opaque interior.
pub(crate) fn rounded_fill(
    bounds: Bounds<Pixels>,
    radius: Pixels,
    color: Hsla,
    window: &mut Window,
) {
    let scale = window.scale_factor();
    let left = (bounds.left().as_f32() * scale).round() as i32;
    let right = (bounds.right().as_f32() * scale).round() as i32;
    let top = (bounds.top().as_f32() * scale).round() as i32;
    let bottom = (bounds.bottom().as_f32() * scale).round() as i32;
    let radius =
        (radius.as_f32() * scale).clamp(0., ((right - left).min(bottom - top).max(0)) as f32 / 2.);
    if bottom <= top || right <= left || color.a == 0. {
        return;
    }
    let mut paint = |left: i32, top: i32, right: i32, bottom: i32, coverage: f32| {
        if right > left && bottom > top && coverage > 0. {
            window.paint_quad(fill(
                Bounds::new(
                    point(px(left as f32 / scale), px(top as f32 / scale)),
                    size(
                        px((right - left) as f32 / scale),
                        px((bottom - top) as f32 / scale),
                    ),
                ),
                color.opacity(coverage),
            ));
        }
    };
    let edge = radius.ceil() as i32;
    paint(left, top + edge, right, bottom - edge, 1.);
    for row in 0..edge {
        let y = (radius - row as f32 - 0.5).max(0.);
        let lower = bottom - row - 1;
        let mut center = edge;
        for col in 0..edge {
            let x = (radius - col as f32 - 0.5).max(0.);
            let a = corner_coverage(x, y, radius);
            if a == 1. {
                center = col;
                break;
            }
            let r = right - col - 1;
            paint(left + col, top + row, left + col + 1, top + row + 1, a);
            if r != left + col {
                paint(r, top + row, r + 1, top + row + 1, a);
            }
            if lower != top + row {
                paint(left + col, lower, left + col + 1, lower + 1, a);
                if r != left + col {
                    paint(r, lower, r + 1, lower + 1, a);
                }
            }
        }
        paint(left + center, top + row, right - center, top + row + 1, 1.);
        if lower != top + row {
            paint(left + center, lower, right - center, lower + 1, 1.);
        }
    }
}

// The analytic curved-edge ramp uses a circumscribed octagon. The outer
// triangles interpolate the original local point and a one-device-pixel outset.
fn circle_mesh_coverage(x: f32, y: f32, radius: f32) -> f32 {
    let (x, y) = (x.abs(), y.abs());
    let diagonal = std::f32::consts::FRAC_1_SQRT_2;
    let tangent = radius * (std::f32::consts::SQRT_2 - 1.);
    let (local_x, local_y, outset) = if x <= radius && y <= radius && x + y <= radius + tangent {
        (x, y, 0.)
    } else if x >= radius && y <= tangent && x <= radius + 1. {
        (radius, y, x - radius)
    } else if y >= radius && x <= tangent && y <= radius + 1. {
        (x, radius, y - radius)
    } else {
        let a = [radius, tangent];
        let b = [tangent, radius];
        let vertices = [
            ([radius + 1., tangent], a, 1.),
            (a, a, 0.),
            ([radius + diagonal, tangent + diagonal], a, 1.),
            (b, b, 0.),
            ([tangent + diagonal, radius + diagonal], b, 1.),
            ([tangent, radius + 1.], b, 1.),
        ];
        let mut local = None;
        for indices in [[0, 1, 2], [1, 2, 3], [2, 3, 4], [3, 4, 5]] {
            let [a, b, c] = indices.map(|i| vertices[i]);
            let d = (b.0[1] - c.0[1]) * (a.0[0] - c.0[0]) + (c.0[0] - b.0[0]) * (a.0[1] - c.0[1]);
            let u = ((b.0[1] - c.0[1]) * (x - c.0[0]) + (c.0[0] - b.0[0]) * (y - c.0[1])) / d;
            let v = ((c.0[1] - a.0[1]) * (x - c.0[0]) + (a.0[0] - c.0[0]) * (y - c.0[1])) / d;
            let w = 1. - u - v;
            if u >= -1e-6 && v >= -1e-6 && w >= -1e-6 {
                local = Some((
                    a.1[0] * u + b.1[0] * v + c.1[0] * w,
                    a.1[1] * u + b.1[1] * v + c.1[1] * w,
                    a.2 * u + b.2 * v + c.2 * w,
                ));
                break;
            }
        }
        let Some(local) = local else { return 0. };
        local
    };
    let distance_sq = local_x * local_x + local_y * local_y;
    let curved = if distance_sq == 0. {
        radius
    } else {
        (radius * radius - distance_sq) / (2. * distance_sq.sqrt())
    };
    (0.5 + curved.min(radius - local_x).min(radius - local_y) - outset).clamp(0., 1.)
}

pub(crate) fn circle_fill(
    origin: gpui::Point<Pixels>,
    diameter: Pixels,
    color: Hsla,
    backdrop: Option<(Hsla, Hsla)>,
    window: &mut Window,
    cx: &gpui::App,
) {
    let scale = window.scale_factor();
    let radius = diameter.as_f32() * scale / 2.;
    if !radius.is_finite() || radius <= 0. {
        return;
    }
    let x = origin.x.as_f32() * scale + radius;
    let y = origin.y.as_f32() * scale + radius;
    #[cfg(target_os = "macos")]
    let compositor = window
        .display(cx)
        .and_then(|d| gpui_apple::DisplaySampleCompositor::for_display(d.id()));
    #[cfg(not(target_os = "macos"))]
    let _ = (backdrop, cx);
    for row in (y - radius - 0.5).floor() as i32..(y + radius + 0.5).ceil() as i32 {
        for col in (x - radius - 0.5).floor() as i32..(x + radius + 0.5).ceil() as i32 {
            let coverage = circle_mesh_coverage(col as f32 + 0.5 - x, row as f32 + 0.5 - y, radius);
            if coverage == 0. {
                continue;
            }
            let paint = color.opacity(coverage);
            #[cfg(target_os = "macos")]
            let paint = compositor
                .and_then(|compositor| compositor.resolve(color, [coverage; 4], backdrop))
                .unwrap_or(paint);
            window.paint_quad(fill(
                Bounds::new(
                    point(px(col as f32 / scale), px(row as f32 / scale)),
                    size(px(1. / scale), px(1. / scale)),
                ),
                paint,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_circle_coverage_preserves_symmetry_and_edge_ramp() {
        assert_eq!(circle_mesh_coverage(0., 0., 6.), 1.);
        assert_eq!(circle_mesh_coverage(6.25, 0., 6.), 0.25);
        assert_eq!(circle_mesh_coverage(0., 6.6, 6.), 0.);
        let coverage = circle_mesh_coverage(3.5, 4.288_666, 6.);
        assert!((coverage - 0.983901).abs() < 1e-5);
        assert_eq!(coverage, circle_mesh_coverage(-3.5, -4.288_666, 6.));
    }

    #[test]
    fn circle_coverage_matches_analytic_pixel_center_distance() {
        assert_eq!(corner_coverage(0., 0., 12.), 1.);
        assert_eq!(corner_coverage(11.5, 11.5, 12.), 0.);
        assert_eq!((corner_coverage(4.5, 11.5, 12.) * 245. * 0.12).round(), 5.);
        assert_eq!((corner_coverage(6.5, 10.5, 12.) * 245. * 0.12).round(), 5.);
    }
}
