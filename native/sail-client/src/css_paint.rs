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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_coverage_matches_analytic_pixel_center_distance() {
        assert_eq!(corner_coverage(0., 0., 12.), 1.);
        assert_eq!(corner_coverage(11.5, 11.5, 12.), 0.);
        assert_eq!((corner_coverage(4.5, 11.5, 12.) * 245. * 0.12).round(), 5.);
        assert_eq!((corner_coverage(6.5, 10.5, 12.) * 245. * 0.12).round(), 5.);
    }
}
