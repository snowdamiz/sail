use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, FontStyle, FontWeight, Hsla, PathBuilder, Pixels, Point,
    SharedString, TextAlign, TextRun, Window, canvas, fill, font, point, prelude::*, px, rgb, rgba,
    size,
};

use crate::terminal_native::{CellWidth, CursorStyle, TerminalCell, TerminalSnapshot};

#[derive(Clone, Copy, Debug)]
pub struct CellMetrics {
    pub width: Pixels,
    pub height: Pixels,
    pub baseline: Pixels,
    pub padding: Pixels,
}

impl CellMetrics {
    fn x(self, origin: Point<Pixels>, column: usize) -> Pixels {
        origin.x + self.padding + self.width * column as f32
    }

    fn y(self, origin: Point<Pixels>, row: usize, scale: f32) -> Pixels {
        px(((origin.y + self.padding + self.height * row as f32).as_f32() * scale).round() / scale)
    }
}

#[derive(Clone, Debug)]
pub struct TerminalPaintStyle {
    pub font_family: SharedString,
    pub font_size: Pixels,
    pub selection_background: Hsla,
    pub cursor_on: bool,
    pub focused: bool,
}

impl Default for TerminalPaintStyle {
    fn default() -> Self {
        Self {
            font_family: if cfg!(target_os = "macos") {
                "Menlo"
            } else {
                "monospace"
            }
            .into(),
            font_size: px(12.),
            selection_background: rgba(0x487abf59).into(),
            cursor_on: true,
            focused: true,
        }
    }
}

pub fn terminal_viewport(
    snapshot: Rc<TerminalSnapshot>,
    metrics: CellMetrics,
    style: TerminalPaintStyle,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| paint_terminal(&snapshot, bounds, metrics, &style, window, cx),
    )
    .size_full()
}

fn rect(origin: Point<Pixels>, width: Pixels, height: Pixels) -> Bounds<Pixels> {
    Bounds::new(origin, size(width, height))
}

fn quad(window: &mut Window, bounds: Bounds<Pixels>, color: impl Into<Hsla>) {
    window.paint_quad(fill(bounds, color.into()));
}

fn same_text_style(a: &TerminalCell, b: &TerminalCell) -> bool {
    a.foreground == b.foreground
        && a.bold == b.bold
        && a.italic == b.italic
        && a.invisible == b.invisible
}

fn glyph_width(cell: &TerminalCell, metrics: CellMetrics) -> Pixels {
    if cell.width == CellWidth::Wide {
        metrics.width * 2.
    } else {
        metrics.width
    }
}

fn draw_text(
    (text, cell, color): (&str, &TerminalCell, u32),
    (bounds, centered): (Bounds<Pixels>, bool),
    metrics: CellMetrics,
    style: &TerminalPaintStyle,
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() || cell.invisible || text.trim().is_empty() {
        return;
    }
    let mut face = font(style.font_family.clone());
    if cell.bold {
        face.weight = FontWeight::BOLD;
    }
    if cell.italic {
        face.style = FontStyle::Italic;
    }
    let line = window.text_system().shape_line(
        text.to_owned().into(),
        style.font_size,
        &[TextRun {
            len: text.len(),
            font: face,
            color: rgb(color).into(),
            ..Default::default()
        }],
        None,
    );
    let line_height = bounds.size.height;
    let baseline = (line_height - line.ascent - line.descent) / 2. + line.ascent;
    let origin = point(
        bounds.origin.x,
        bounds.origin.y + metrics.baseline - baseline,
    );
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let _ = line.paint(
            origin,
            line_height,
            if centered {
                TextAlign::Center
            } else {
                TextAlign::Left
            },
            Some(bounds.size.width),
            window,
            cx,
        );
    });
}

fn draw_decorations(cell: &TerminalCell, color: u32, bounds: Bounds<Pixels>, window: &mut Window) {
    if cell.invisible {
        return;
    }
    let line = |window: &mut Window, y| {
        quad(
            window,
            rect(point(bounds.origin.x, y), bounds.size.width, px(1.)),
            rgb(color),
        )
    };
    if cell.underline {
        line(window, bounds.bottom() - px(2.));
    }
    if cell.strikethrough {
        line(
            window,
            bounds.top() + px((bounds.size.height.as_f32() * 0.55).floor()),
        );
    }
    if cell.overline {
        line(window, bounds.top() + px(1.));
    }
}

fn powerline(text: &str) -> Option<u32> {
    let mut chars = text.chars();
    let code = chars.next()? as u32;
    (chars.next().is_none() && (0xe0b0..=0xe0bf).contains(&code)).then(|| code - 0xe0b0)
}

fn draw_powerline(
    code: u32,
    color: u32,
    bounds: Bounds<Pixels>,
    seam_overlap: Pixels,
    window: &mut Window,
) {
    let filled = code.is_multiple_of(2);
    let mut path = if filled {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke(px(1.))
    };
    let p = |x: f32, y: f32| {
        point(
            bounds.origin.x + bounds.size.width * x,
            bounds.origin.y + bounds.size.height * y,
        )
    };
    if (4..=7).contains(&code) {
        let right = code < 6;
        let base = if right { bounds.left() } else { bounds.right() };
        let inset = if filled { px(0.) } else { px(0.5) };
        path.move_to(point(base, bounds.top() + inset));
        path.arc_to(
            point(bounds.size.width - inset, bounds.size.height / 2. - inset),
            px(0.),
            false,
            right,
            point(base, bounds.bottom() - inset),
        );
        if filled && seam_overlap > px(0.) {
            let left = if right { base - seam_overlap } else { base };
            quad(
                window,
                rect(point(left, bounds.top()), seam_overlap, bounds.size.height),
                rgb(color),
            );
        }
    } else {
        let vertices: &[(f32, f32)] = match code {
            0 | 1 => &[(0., 0.), (1., 0.5), (0., 1.)],
            2 | 3 => &[(1., 0.), (0., 0.5), (1., 1.)],
            8 => &[(0., 0.), (1., 1.), (0., 1.)],
            9 => &[(0., 0.), (1., 1.)],
            10 => &[(1., 0.), (1., 1.), (0., 1.)],
            11 => &[(1., 0.), (0., 1.)],
            12 => &[(0., 0.), (1., 0.), (0., 1.)],
            13 => &[(1., 0.), (0., 1.)],
            14 => &[(0., 0.), (1., 0.), (1., 1.)],
            _ => &[(0., 0.), (1., 1.)],
        };
        path.move_to(p(vertices[0].0, vertices[0].1));
        for &(x, y) in &vertices[1..] {
            path.line_to(p(x, y));
        }
    }
    if filled {
        path.close();
    }
    if let Ok(path) = path.build() {
        if filled {
            window.paint_path(path, rgb(color));
        } else {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_path(path, rgb(color))
            });
        }
    }
}

pub fn paint_terminal(
    snapshot: &TerminalSnapshot,
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    style: &TerminalPaintStyle,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = window.scale_factor();
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        quad(window, bounds, rgb(snapshot.background));
        for (row_index, row) in snapshot.rows.iter().enumerate() {
            let top = metrics.y(bounds.origin, row_index, scale);
            let height = metrics.y(bounds.origin, row_index + 1, scale) - top;
            let cell_bounds =
                |column, width| rect(point(metrics.x(bounds.origin, column), top), width, height);
            let cells = &row.cells;
            let mut start = 0;
            while start < cells.len() {
                let first = &cells[start];
                let mut end = start + 1;
                while end < cells.len()
                    && cells[end].background == first.background
                    && cells[end].selected == first.selected
                {
                    end += 1;
                }
                let area = cell_bounds(start, metrics.width * (end - start) as f32);
                if first.background != snapshot.background {
                    quad(window, area, rgb(first.background));
                }
                if first.selected {
                    quad(window, area, style.selection_background);
                }
                start = end;
            }
            let mut column = 0;
            while column < cells.len() {
                let cell = &cells[column];
                if cell.text.is_empty() || cell.invisible {
                    column += 1;
                    continue;
                }
                let width = glyph_width(cell, metrics);
                if let Some(code) = powerline(&cell.text) {
                    draw_powerline(
                        code,
                        cell.foreground,
                        cell_bounds(column, width),
                        px(1.),
                        window,
                    );
                    column += 1;
                } else if cell.width == CellWidth::Wide {
                    draw_text(
                        (&cell.text, cell, cell.foreground),
                        (cell_bounds(column, width), true),
                        metrics,
                        style,
                        window,
                        cx,
                    );
                    column += 2;
                } else {
                    let mut end = column + 1;
                    while end < cells.len()
                        && cells[end].width == CellWidth::Narrow
                        && !cells[end].text.is_empty()
                        && powerline(&cells[end].text).is_none()
                        && same_text_style(cell, &cells[end])
                    {
                        end += 1;
                    }
                    let text = cells[column..end]
                        .iter()
                        .map(|cell| cell.text.as_str())
                        .collect::<String>();
                    draw_text(
                        (&text, cell, cell.foreground),
                        (
                            cell_bounds(column, metrics.width * (end - column) as f32),
                            false,
                        ),
                        metrics,
                        style,
                        window,
                        cx,
                    );
                    column = end;
                }
            }
            for (column, cell) in cells.iter().enumerate() {
                draw_decorations(
                    cell,
                    cell.foreground,
                    cell_bounds(column, metrics.width),
                    window,
                );
            }
        }

        if let Some(cursor) = snapshot
            .cursor
            .filter(|cursor| cursor.visible && style.cursor_on)
        {
            let column = usize::from(cursor.col);
            let row_index = usize::from(cursor.row);
            let top = metrics.y(bounds.origin, row_index, scale);
            let height = metrics.y(bounds.origin, row_index + 1, scale) - top;
            let cell = snapshot
                .rows
                .get(row_index)
                .and_then(|row| row.cells.get(column));
            let width = cell.map_or(metrics.width, |cell| glyph_width(cell, metrics));
            let area = rect(point(metrics.x(bounds.origin, column), top), width, height);
            if !style.focused || cursor.style == CursorStyle::HollowBlock {
                let color = rgb(cursor.color);
                quad(window, rect(area.origin, width, px(1.)), color);
                quad(
                    window,
                    rect(point(area.left(), area.bottom() - px(1.)), width, px(1.)),
                    color,
                );
                quad(window, rect(area.origin, px(1.), height), color);
                quad(
                    window,
                    rect(point(area.right() - px(1.), area.top()), px(1.), height),
                    color,
                );
            } else if cursor.style == CursorStyle::Bar {
                quad(window, rect(area.origin, px(2.), height), rgb(cursor.color));
            } else if cursor.style == CursorStyle::Underline {
                quad(
                    window,
                    rect(point(area.left(), area.bottom() - px(2.)), width, px(2.)),
                    rgb(cursor.color),
                );
            } else {
                quad(window, area, rgb(cursor.color));
                if let Some(cell) = cell.filter(|cell| !cell.invisible) {
                    if let Some(code) = powerline(&cell.text) {
                        draw_powerline(code, snapshot.background, area, px(0.), window);
                    } else {
                        draw_text(
                            (&cell.text, cell, snapshot.background),
                            (area, cell.width == CellWidth::Wide),
                            metrics,
                            style,
                            window,
                            cx,
                        );
                    }
                    draw_decorations(cell, snapshot.background, area, window);
                }
            }
        }
    });
}
