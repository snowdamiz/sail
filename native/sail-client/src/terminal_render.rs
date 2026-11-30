use std::rc::Rc;

use gpui::{
    Bounds, FontStyle, FontWeight, Hsla, Pixels, Point, SharedString, Size, Window, font, point,
    prelude::*, px, rgb, rgba, size,
};

#[cfg(not(target_os = "macos"))]
use gpui::{App, ContentMask, PathBuilder, TextAlign, TextRun, canvas, fill};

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

pub struct TerminalViewport {
    snapshot: Rc<TerminalSnapshot>,
    metrics: CellMetrics,
    style: TerminalPaintStyle,
    #[cfg(target_os = "macos")]
    image: Option<(Size<Pixels>, f32, std::sync::Arc<gpui::RenderImage>)>,
}

impl TerminalViewport {
    pub fn new(
        snapshot: Rc<TerminalSnapshot>,
        metrics: CellMetrics,
        style: TerminalPaintStyle,
    ) -> Self {
        Self {
            snapshot,
            metrics,
            style,
            #[cfg(target_os = "macos")]
            image: None,
        }
    }

    pub fn update(
        &mut self,
        snapshot: Rc<TerminalSnapshot>,
        metrics: CellMetrics,
        style: TerminalPaintStyle,
        window: &mut Window,
    ) {
        self.release(window);
        self.snapshot = snapshot;
        self.metrics = metrics;
        self.style = style;
    }

    pub fn release(&mut self, window: &mut Window) {
        #[cfg(target_os = "macos")]
        if let Some((_, _, image)) = self.image.take() {
            let _ = window.drop_image(image);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }

    pub fn element(
        &mut self,
        size: Size<Pixels>,
        window: &mut Window,
    ) -> anyhow::Result<gpui::AnyElement> {
        #[cfg(target_os = "macos")]
        {
            let scale = window.scale_factor();
            if self
                .image
                .as_ref()
                .is_none_or(|(prior_size, prior_scale, _)| {
                    *prior_size != size || *prior_scale != scale
                })
            {
                let image =
                    raster_terminal(&self.snapshot, size, self.metrics, &self.style, scale)?;
                self.release(window);
                self.image = Some((size, scale, image));
            }
            let image = &self.image.as_ref().expect("viewport image initialized").2;
            Ok(gpui::img(image.clone()).size_full().into_any_element())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (size, window);
            Ok(
                direct_viewport(self.snapshot.clone(), self.metrics, self.style.clone())
                    .into_any_element(),
            )
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn direct_viewport(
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

#[cfg(not(target_os = "macos"))]
fn gpui_quad(window: &mut Window, bounds: Bounds<Pixels>, color: impl Into<Hsla>) {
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

#[cfg(not(target_os = "macos"))]
fn gpui_text(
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

fn draw_decorations(
    cell: &TerminalCell,
    color: u32,
    bounds: Bounds<Pixels>,
    painter: &mut impl TerminalPainter,
) {
    if cell.invisible {
        return;
    }
    let line = |painter: &mut _, y| {
        TerminalPainter::quad(
            painter,
            rect(point(bounds.origin.x, y), bounds.size.width, px(1.)),
            rgb(color),
        )
    };
    if cell.underline {
        line(painter, bounds.bottom() - px(2.));
    }
    if cell.strikethrough {
        line(
            painter,
            bounds.top() + px((bounds.size.height.as_f32() * 0.55).floor()),
        );
    }
    if cell.overline {
        line(painter, bounds.top() + px(1.));
    }
}

fn powerline(text: &str) -> Option<u32> {
    let mut chars = text.chars();
    let code = chars.next()? as u32;
    (chars.next().is_none() && (0xe0b0..=0xe0bf).contains(&code)).then(|| code - 0xe0b0)
}

fn powerline_vertices(code: u32) -> &'static [(f32, f32)] {
    match code {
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
    }
}

#[cfg(not(target_os = "macos"))]
fn gpui_powerline(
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
            gpui_quad(
                window,
                rect(point(left, bounds.top()), seam_overlap, bounds.size.height),
                rgb(color),
            );
        }
    } else {
        let vertices = powerline_vertices(code);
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

fn render_terminal(
    snapshot: &TerminalSnapshot,
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    style: &TerminalPaintStyle,
    scale: f32,
    painter: &mut impl TerminalPainter,
) {
    painter.quad(bounds, rgb(snapshot.background));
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
                painter.quad(area, rgb(first.background));
            }
            if first.selected {
                painter.quad(area, style.selection_background);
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
                painter.powerline(code, cell.foreground, cell_bounds(column, width), px(1.));
                column += 1;
            } else if cell.width == CellWidth::Wide {
                painter.text(
                    (&cell.text, cell, cell.foreground),
                    (cell_bounds(column, width), true),
                    metrics,
                    style,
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
                painter.text(
                    (&text, cell, cell.foreground),
                    (
                        cell_bounds(column, metrics.width * (end - column) as f32),
                        false,
                    ),
                    metrics,
                    style,
                );
                column = end;
            }
        }
        for (column, cell) in cells.iter().enumerate() {
            draw_decorations(
                cell,
                cell.foreground,
                cell_bounds(column, metrics.width),
                painter,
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
            painter.quad(rect(area.origin, width, px(1.)), color);
            painter.quad(
                rect(point(area.left(), area.bottom() - px(1.)), width, px(1.)),
                color,
            );
            painter.quad(rect(area.origin, px(1.), height), color);
            painter.quad(
                rect(point(area.right() - px(1.), area.top()), px(1.), height),
                color,
            );
        } else if cursor.style == CursorStyle::Bar {
            painter.quad(rect(area.origin, px(2.), height), rgb(cursor.color));
        } else if cursor.style == CursorStyle::Underline {
            painter.quad(
                rect(point(area.left(), area.bottom() - px(2.)), width, px(2.)),
                rgb(cursor.color),
            );
        } else {
            painter.quad(area, rgb(cursor.color));
            if let Some(cell) = cell.filter(|cell| !cell.invisible) {
                if let Some(code) = powerline(&cell.text) {
                    painter.powerline(code, snapshot.background, area, px(0.));
                } else {
                    painter.text(
                        (&cell.text, cell, snapshot.background),
                        (area, cell.width == CellWidth::Wide),
                        metrics,
                        style,
                    );
                }
                draw_decorations(cell, snapshot.background, area, painter);
            }
        }
    }
}

trait TerminalPainter {
    fn quad(&mut self, bounds: Bounds<Pixels>, color: impl Into<Hsla>);
    fn text(
        &mut self,
        text: (&str, &TerminalCell, u32),
        bounds: (Bounds<Pixels>, bool),
        metrics: CellMetrics,
        style: &TerminalPaintStyle,
    );
    fn powerline(&mut self, code: u32, color: u32, bounds: Bounds<Pixels>, seam_overlap: Pixels);
}

#[cfg(not(target_os = "macos"))]
struct GpuiPainter<'a> {
    window: &'a mut Window,
    cx: &'a mut App,
}

#[cfg(not(target_os = "macos"))]
impl TerminalPainter for GpuiPainter<'_> {
    fn quad(&mut self, bounds: Bounds<Pixels>, color: impl Into<Hsla>) {
        gpui_quad(self.window, bounds, color);
    }
    fn text(
        &mut self,
        text: (&str, &TerminalCell, u32),
        bounds: (Bounds<Pixels>, bool),
        metrics: CellMetrics,
        style: &TerminalPaintStyle,
    ) {
        gpui_text(text, bounds, metrics, style, self.window, self.cx);
    }
    fn powerline(&mut self, code: u32, color: u32, bounds: Bounds<Pixels>, seam_overlap: Pixels) {
        gpui_powerline(code, color, bounds, seam_overlap, self.window);
    }
}

#[cfg(not(target_os = "macos"))]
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
        render_terminal(
            snapshot,
            bounds,
            metrics,
            style,
            scale,
            &mut GpuiPainter { window, cx },
        );
    });
}

#[cfg(target_os = "macos")]
struct BitmapPainter {
    bitmap: gpui_apple::canvas_bitmap::CanvasBitmap,
    error: Option<anyhow::Error>,
}

#[cfg(target_os = "macos")]
impl TerminalPainter for BitmapPainter {
    fn quad(&mut self, bounds: Bounds<Pixels>, color: impl Into<Hsla>) {
        self.bitmap.rectangle(bounds, color.into());
    }
    fn text(
        &mut self,
        (text, cell, color): (&str, &TerminalCell, u32),
        (bounds, centered): (Bounds<Pixels>, bool),
        metrics: CellMetrics,
        style: &TerminalPaintStyle,
    ) {
        if text.is_empty() || cell.invisible || text.trim().is_empty() || self.error.is_some() {
            return;
        }
        let mut face = font(style.font_family.clone());
        if cell.bold {
            face.weight = FontWeight::BOLD;
        }
        if cell.italic {
            face.style = FontStyle::Italic;
        }
        if let Err(error) = self.bitmap.text(
            text,
            &face,
            style.font_size,
            bounds,
            metrics.baseline,
            centered,
            rgb(color).into(),
        ) {
            self.error = Some(error);
        }
    }
    fn powerline(&mut self, code: u32, color: u32, bounds: Bounds<Pixels>, seam_overlap: Pixels) {
        use gpui_apple::canvas_bitmap::PathBuilder;
        let filled = code.is_multiple_of(2);
        let mut path = PathBuilder::new();
        let p = |x: f32, y: f32| {
            (
                bounds.left().as_f32() + bounds.size.width.as_f32() * x,
                bounds.top().as_f32() + bounds.size.height.as_f32() * y,
            )
        };
        if (4..=7).contains(&code) {
            let right = code < 6;
            let base = if right { bounds.left() } else { bounds.right() };
            let inset = if filled { px(0.) } else { px(0.5) };
            self.bitmap.half_ellipse(
                point(base, bounds.top() + bounds.size.height / 2.),
                size(bounds.size.width - inset, bounds.size.height / 2. - inset),
                right,
                rgb(color).into(),
                (!filled).then_some(1.),
                (!filled).then_some(bounds),
            );
            if filled && seam_overlap > px(0.) {
                let left = if right { base - seam_overlap } else { base };
                self.quad(
                    rect(point(left, bounds.top()), seam_overlap, bounds.size.height),
                    rgb(color),
                );
            }
            return;
        } else {
            let vertices: &[(f32, f32)] = powerline_vertices(code);
            let (x, y) = p(vertices[0].0, vertices[0].1);
            path.move_to(x, y);
            for &(x, y) in &vertices[1..] {
                let (x, y) = p(x, y);
                path.line_to(x, y);
            }
        }
        if filled {
            path.close();
        }
        if let Some(path) = path.finish() {
            self.bitmap.path(
                path,
                rgb(color).into(),
                (!filled).then_some(1.),
                (!filled).then_some(bounds),
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub fn raster_terminal(
    snapshot: &TerminalSnapshot,
    size: gpui::Size<Pixels>,
    metrics: CellMetrics,
    style: &TerminalPaintStyle,
    scale: f32,
) -> anyhow::Result<std::sync::Arc<gpui::RenderImage>> {
    let bitmap = gpui_apple::canvas_bitmap::CanvasBitmap::new(size, scale)
        .ok_or_else(|| anyhow::anyhow!("Invalid terminal bitmap dimensions"))?;
    let mut painter = BitmapPainter {
        bitmap,
        error: None,
    };
    render_terminal(
        snapshot,
        Bounds::new(point(px(0.), px(0.)), size),
        metrics,
        style,
        scale,
        &mut painter,
    );
    if let Some(error) = painter.error {
        return Err(error);
    }
    Ok(painter.bitmap.into_image())
}
