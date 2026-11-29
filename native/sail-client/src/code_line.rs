use gpui::{App, Bounds, Pixels, Point, ShapedLine, TextAlign, TextRun, Window, point, px};

pub(crate) const CODE_FONT_SIZE: f32 = 13.;
pub(crate) const CODE_LINE_HEIGHT: f32 = 20.;
pub(crate) const CODE_ADVANCE: f32 = 7.82666;

pub(crate) fn code_gutter_width(digits: usize) -> Pixels {
    px(((digits as f32 + 3.) * CODE_ADVANCE * 64.).floor() / 64. + 2.)
}

pub(crate) fn code_padding(scale: f32) -> Pixels {
    let units = 64. * scale;
    px((CODE_ADVANCE * units).floor() / units)
}

struct CodeLineRun {
    start: usize,
    x: Pixels,
    line: ShapedLine,
    color: Option<gpui::Hsla>,
}

pub(crate) struct CodeLine {
    runs: Vec<CodeLineRun>,
    len: usize,
    pub(crate) width: Pixels,
}

pub(crate) fn css_inline_width(width: Pixels, scale: f32) -> Pixels {
    let units = 64. * scale;
    px((width.as_f32() * units).ceil() / units)
}

impl CodeLine {
    pub(crate) fn shape(text: &str, runs: &[TextRun], window: &Window) -> Self {
        let mut result = Self {
            runs: Vec::new(),
            len: text.len(),
            width: px(0.),
        };
        // Keep contextual shaping for non-ASCII source. Plain code spans use Blink's
        // inline layout-unit rounding independently of their glyph advances.
        if !text.is_ascii() || runs.len() <= 1 {
            let line = window.text_system().shape_line(
                text.to_owned().into(),
                px(CODE_FONT_SIZE),
                runs,
                None,
            );
            result.width = line.width;
            result.runs.push(CodeLineRun {
                start: 0,
                x: px(0.),
                line,
                color: None,
            });
            return result;
        }
        let mut start = 0;
        for run in runs {
            let end = start + run.len;
            let line = window.text_system().shape_line(
                text[start..end].to_owned().into(),
                px(CODE_FONT_SIZE),
                std::slice::from_ref(run),
                None,
            );
            let width = css_inline_width(line.width, window.scale_factor());
            result.runs.push(CodeLineRun {
                start,
                x: result.width,
                line,
                color: Some(run.color),
            });
            result.width += width;
            start = end;
        }
        result
    }

    pub(crate) fn x_for_index(&self, index: usize) -> Pixels {
        if index >= self.len {
            return self.width;
        }
        let end = self.runs.partition_point(|run| run.start <= index);
        self.runs
            .get(end.saturating_sub(1))
            .filter(|_| end > 0)
            .map_or(px(0.), |run| {
                run.x + run.line.x_for_index(index - run.start)
            })
    }

    pub(crate) fn closest_index_for_x(&self, x: Pixels) -> usize {
        if x >= self.width {
            return self.len;
        }
        let end = self.runs.partition_point(|run| run.x <= x);
        self.runs
            .get(end.saturating_sub(1))
            .filter(|_| end > 0)
            .map_or(0, |run| run.start + run.line.closest_index_for_x(x - run.x))
    }

    pub(crate) fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for run in &self.runs {
            if let Some(color) = run.color {
                let baseline = origin.y
                    + (px(CODE_LINE_HEIGHT) - run.line.ascent - run.line.descent) / 2.
                    + run.line.ascent;
                let units = window.scale_factor() * gpui::SUBPIXEL_VARIANTS_X as f32;
                for shaped in &run.line.runs {
                    for glyph in &shaped.glyphs {
                        let x = origin.x + run.x + glyph.position.x;
                        // Skia selects the higher subpixel phase on a half-step tie.
                        let x = px((x.as_f32() * units + 0.5).floor() / units);
                        let _ = window.paint_glyph(
                            point(x, baseline + glyph.position.y),
                            shaped.font_id,
                            glyph.id,
                            run.line.font_size,
                            color,
                        );
                    }
                }
                continue;
            }
            let _ = run.line.paint(
                point(origin.x + run.x, origin.y),
                px(CODE_LINE_HEIGHT),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

use gpui::{
    AvailableSpace, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    SharedString, Size, Style, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    sync::Arc,
};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy)]
pub(crate) struct CodeRowStyle {
    pub(crate) gutter_width: Pixels,
    pub(crate) padding: Pixels,
    pub(crate) gutter_bg: gpui::Hsla,
    pub(crate) code_bg: gpui::Hsla,
    pub(crate) number_fg: gpui::Hsla,
    pub(crate) separator: gpui::Hsla,
    pub(crate) accent: Option<gpui::Hsla>,
    pub(crate) number: Option<u64>,
}

impl CodeRowStyle {
    fn insets(self) -> Pixels {
        self.gutter_width + self.padding * 2.
    }
}

#[derive(Clone)]
pub(crate) struct CodeText {
    text: SharedString,
    runs: Vec<TextRun>,
    wrap: bool,
    style: CodeRowStyle,
}

impl CodeText {
    pub(crate) fn new(
        text: SharedString,
        runs: Vec<TextRun>,
        wrap: bool,
        style: CodeRowStyle,
    ) -> Self {
        Self {
            text,
            runs,
            wrap,
            style,
        }
    }
}

pub(crate) struct CodeLayout {
    available: Option<Pixels>,
    lines: Vec<CodeLine>,
    width: Pixels,
}

fn subruns(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut start = 0;
    let mut result = Vec::new();
    for run in runs {
        let end = start + run.len;
        let left = start.max(range.start);
        let right = end.min(range.end);
        if right > left {
            let mut run = run.clone();
            run.len = right - left;
            result.push(run);
        }
        start = end;
    }
    result
}

fn code_layout(
    text: &str,
    runs: &[TextRun],
    available: Option<Pixels>,
    window: &Window,
) -> CodeLayout {
    let full = CodeLine::shape(text, runs, window);
    let Some(limit) = available.filter(|limit| *limit < full.width && !text.is_empty()) else {
        return CodeLayout {
            available,
            width: full.width,
            lines: vec![full],
        };
    };
    let breaks: Vec<_> = unicode_linebreak::linebreaks(text)
        .map(|(index, _)| index)
        .collect();
    let boundaries: Vec<_> = text
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .chain(std::iter::once(text.len()))
        .collect();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut width = px(0.);
    while start < text.len() {
        let origin = full.x_for_index(start);
        let fits = |end| full.x_for_index(end) - origin <= limit;
        let first = boundaries.partition_point(|index| *index <= start);
        let last = boundaries[first..].partition_point(|index| fits(*index));
        let max_fit = boundaries[first + last.saturating_sub(1)];
        // CSS pre-wrap hangs trailing spaces at the edge instead of moving them
        // to the next visual line. Evaluate legal breaks by their visible width.
        let visible_end = |end: usize| start + text[start..end].trim_end_matches(' ').len();
        let first_break = breaks.partition_point(|end| *end <= start);
        let last_break = breaks[first_break..].partition_point(|end| fits(visible_end(*end)));
        let mut end = if last_break > 0 {
            breaks[first_break + last_break - 1]
        } else {
            max_fit
        };
        if end <= start {
            end = boundaries[first];
        }
        let line = CodeLine::shape(&text[start..end], &subruns(runs, start..end), window);
        width = width.max(line.width);
        lines.push(line);
        start = end;
    }
    CodeLayout {
        available,
        width,
        lines,
    }
}

impl CodeText {
    fn layout_for_width(&self, width: Option<Pixels>, window: &Window) -> CodeLayout {
        let limit = self
            .wrap
            .then_some(width)
            .flatten()
            .map(|width| (width - self.style.insets()).max(px(0.)));
        code_layout(&self.text, &self.runs, limit, window)
    }

    fn paint_layout(
        &self,
        bounds: Bounds<Pixels>,
        layout: &CodeLayout,
        window: &mut Window,
        cx: &mut App,
    ) {
        let visible = bounds.intersect(&window.content_mask().bounds);
        if visible.size.width <= px(0.) || visible.size.height <= px(0.) {
            return;
        }
        let style = self.style;
        window.paint_quad(gpui::fill(bounds, style.code_bg));
        let gutter = Bounds::new(bounds.origin, size(style.gutter_width, bounds.size.height));
        window.paint_quad(gpui::fill(gutter, style.gutter_bg));
        let separator = Bounds::new(
            point(gutter.right() - px(2.), gutter.top()),
            size(px(2.), gutter.size.height),
        );
        window.paint_quad(gpui::fill(separator, style.separator));
        if let Some(accent) = style.accent {
            window.paint_quad(gpui::fill(
                Bounds::new(gutter.origin, size(px(4.), gutter.size.height)),
                accent,
            ));
        }
        if let Some(number) = style.number {
            let text = number.to_string();
            let line = window.text_system().shape_line(
                text.clone().into(),
                px(CODE_FONT_SIZE),
                &[TextRun {
                    len: text.len(),
                    font: gpui::font(crate::ui_cards::MONO_FONT),
                    color: style.number_fg,
                    ..Default::default()
                }],
                None,
            );
            let _ = line.paint(
                gutter.origin,
                px(CODE_LINE_HEIGHT),
                TextAlign::Right,
                Some((style.gutter_width - px(CODE_ADVANCE + 2.)).max(px(0.))),
                window,
                cx,
            );
        }
        {
            let code_bounds = Bounds::new(
                point(bounds.left() + style.gutter_width, bounds.top()),
                size(
                    (bounds.size.width - style.gutter_width).max(px(0.)),
                    bounds.size.height,
                ),
            );
            window.with_content_mask(
                Some(gpui::ContentMask {
                    bounds: code_bounds,
                }),
                |window| {
                    let first = ((visible.top() - bounds.top()).as_f32() / CODE_LINE_HEIGHT)
                        .floor()
                        .max(0.) as usize;
                    let end = ((visible.bottom() - bounds.top()).as_f32() / CODE_LINE_HEIGHT)
                        .ceil()
                        .max(0.) as usize;
                    for (index, line) in layout
                        .lines
                        .iter()
                        .enumerate()
                        .skip(first)
                        .take(end.saturating_sub(first))
                    {
                        line.paint(
                            point(
                                code_bounds.left() + style.padding,
                                bounds.top() + px(index as f32 * CODE_LINE_HEIGHT),
                            ),
                            window,
                            cx,
                        );
                    }
                },
            );
        }
    }
}

impl Element for CodeText {
    type RequestLayoutState = Rc<RefCell<Option<CodeLayout>>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text = self.text.clone();
        let runs = self.runs.clone();
        let wrap = self.wrap;
        let insets = self.style.insets();
        let state: Self::RequestLayoutState = Rc::new(RefCell::new(None));
        let measured = state.clone();
        let layout = window.request_measured_layout(
            Style::default(),
            move |known: Size<Option<Pixels>>, available, window, _| {
                let limit = if wrap {
                    known
                        .width
                        .or(match available.width {
                            AvailableSpace::Definite(width) => Some(width),
                            _ => None,
                        })
                        .map(|width| (width - insets).max(px(0.)))
                } else {
                    None
                };
                let layout = code_layout(&text, &runs, limit, window);
                let size = size(
                    known.width.unwrap_or(
                        limit.map_or(layout.width, |limit| layout.width.min(limit)) + insets,
                    ),
                    known
                        .height
                        .unwrap_or(px(layout.lines.len() as f32 * CODE_LINE_HEIGHT)),
                );
                *measured.borrow_mut() = Some(layout);
                size
            },
        );
        (layout, state)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) {
        let limit = self
            .wrap
            .then_some((bounds.size.width - self.style.insets()).max(px(0.)));
        if state
            .borrow()
            .as_ref()
            .is_none_or(|layout| layout.available != limit)
        {
            *state.borrow_mut() = Some(code_layout(&self.text, &self.runs, limit, window));
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(layout) = state.borrow().as_ref() {
            self.paint_layout(bounds, layout, window, cx);
        }
    }
}

#[derive(Clone)]
pub(crate) struct BlankCodeRow {
    pub(crate) gutter_width: Pixels,
    pub(crate) palette: crate::theme::ThemePalette,
    pub(crate) phase: Rc<Cell<Option<f32>>>,
}

#[derive(Clone)]
pub(crate) enum SplitCodeSide {
    Line(CodeText),
    Blank(BlankCodeRow),
}

pub(crate) struct SplitCodeRow {
    pub(crate) left: SplitCodeSide,
    pub(crate) right: SplitCodeSide,
}

pub(crate) struct SplitLayout {
    width: Pixels,
    left: Option<CodeLayout>,
    right: Option<CodeLayout>,
    height: Pixels,
}

fn split_widths(width: Pixels) -> (Pixels, Pixels) {
    let content = (width - px(2.)).max(px(0.));
    let left = px((content.as_f32() / 2.).floor());
    (left, content - left)
}

impl SplitCodeSide {
    fn layout(&self, width: Option<Pixels>, window: &Window) -> Option<CodeLayout> {
        match self {
            Self::Line(line) => Some(line.layout_for_width(width, window)),
            Self::Blank(_) => None,
        }
    }
    fn intrinsic_width(&self, window: &Window) -> Pixels {
        match self {
            Self::Line(line) => line.layout_for_width(None, window).width + line.style.insets(),
            Self::Blank(blank) => blank.gutter_width,
        }
    }
    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        layout: Option<&CodeLayout>,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Line(line) => {
                if let Some(layout) = layout {
                    line.paint_layout(bounds, layout, window, cx);
                }
            }
            Self::Blank(blank) => blank.paint(bounds, window, cx),
        }
    }
}

impl SplitCodeRow {
    fn layout(&self, width: Option<Pixels>, window: &Window) -> SplitLayout {
        let width = width.unwrap_or_else(|| {
            self.left
                .intrinsic_width(window)
                .max(self.right.intrinsic_width(window))
                * 2.
                + px(2.)
        });
        let (left_width, right_width) = split_widths(width);
        let left = self.left.layout(Some(left_width), window);
        let right = self.right.layout(Some(right_width), window);
        let height = px(left
            .as_ref()
            .map_or(1, |l| l.lines.len())
            .max(right.as_ref().map_or(1, |l| l.lines.len())) as f32
            * CODE_LINE_HEIGHT);
        SplitLayout {
            width,
            left,
            right,
            height,
        }
    }
}

impl Element for SplitCodeRow {
    type RequestLayoutState = Rc<RefCell<Option<SplitLayout>>>;
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let row = Self {
            left: self.left.clone(),
            right: self.right.clone(),
        };
        let state: Self::RequestLayoutState = Rc::new(RefCell::new(None));
        let measured = state.clone();
        let id =
            window.request_measured_layout(Style::default(), move |known, available, window, _| {
                let width = known.width.or(match available.width {
                    AvailableSpace::Definite(width) => Some(width),
                    _ => None,
                });
                let layout = row.layout(width, window);
                let measured_size = size(
                    known.width.unwrap_or(layout.width),
                    known.height.unwrap_or(layout.height),
                );
                *measured.borrow_mut() = Some(layout);
                measured_size
            });
        (id, state)
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) {
        if state
            .borrow()
            .as_ref()
            .is_none_or(|layout| layout.width != bounds.size.width)
        {
            *state.borrow_mut() = Some(self.layout(Some(bounds.size.width), window));
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(layout) = state.borrow().as_ref() {
            let (left_width, right_width) = split_widths(bounds.size.width);
            let left = Bounds::new(bounds.origin, size(left_width, bounds.size.height));
            let right = Bounds::new(
                point(left.right() + px(2.), bounds.top()),
                size(right_width, bounds.size.height),
            );
            self.left.paint(left, layout.left.as_ref(), window, cx);
            self.right.paint(right, layout.right.as_ref(), window, cx);
        }
    }
}

impl BlankCodeRow {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let background = gpui::rgb(self.palette.bg_canvas);
        window.paint_quad(gpui::fill(bounds, background));
        let gutter = Bounds::new(bounds.origin, size(self.gutter_width, bounds.size.height));
        let (gutter_color, _) = crate::theme::diff_buffer_colors(self.palette);
        window.paint_quad(gpui::fill(gutter, gutter_color));
        window.paint_quad(gpui::fill(
            Bounds::new(
                point(gutter.right() - px(2.), gutter.top()),
                size(px(2.), gutter.size.height),
            ),
            background,
        ));
        let scale = window.scale_factor();
        let left = px((gutter.right().as_f32() * scale).round() / scale);
        let code = Bounds::new(
            point(left, bounds.top()),
            size((bounds.right() - left).max(px(0.)), bounds.size.height),
        );
        let start = self.phase.get().unwrap_or(bounds.top().as_f32());
        self.phase.set(Some(start));
        let tile = blank_tile(self.palette, scale, window, cx);
        let tile_size = px(tile.size(0).width.0 as f32 / scale);
        if tile_size <= px(0.) {
            return;
        }
        let visible = code.intersect(&window.content_mask().bounds);
        if visible.size.width <= px(0.) || visible.size.height <= px(0.) {
            return;
        }
        let mut y = px(start)
            + px(
                ((visible.top().as_f32() - start) / tile_size.as_f32()).floor()
                    * tile_size.as_f32(),
            );
        let start_x = code.left()
            + px(
                ((visible.left() - code.left()).as_f32() / tile_size.as_f32()).floor()
                    * tile_size.as_f32(),
            );
        window.with_content_mask(Some(gpui::ContentMask { bounds: code }), |window| {
            while y < visible.bottom() {
                let mut x = start_x;
                while x < visible.right() {
                    let image_bounds = Bounds::new(point(x, y), size(tile_size, tile_size));
                    let _ = window.paint_image(
                        visible,
                        image_bounds,
                        gpui::Corners::default(),
                        tile.clone(),
                        0,
                        false,
                    );
                    x += tile_size;
                }
                y += tile_size;
            }
        });
    }
}

fn blank_tile(
    palette: crate::theme::ThemePalette,
    scale: f32,
    window: &mut Window,
    cx: &mut App,
) -> Arc<gpui::RenderImage> {
    use image::{Frame, RgbaImage};
    use std::collections::HashMap;
    type StripeKey = (u32, [u8; 3], [u8; 3], u32);
    thread_local! {static TILES:RefCell<HashMap<StripeKey,Arc<gpui::RenderImage>>>=RefCell::new(HashMap::new());}
    let side = (8. * scale).round().max(1.) as u32;
    let (_, stripe) = crate::theme::diff_buffer_colors(palette);
    let rgba: gpui::Rgba = stripe.into();
    let channels = [rgba.b, rgba.g, rgba.r].map(|channel| channel * 255.);
    // Chromium's repeated gradient dithers the fractional Lab swatch in
    // alternating device-pixel rows. Cache one procedural 8pt tile.
    let low = channels.map(|channel| channel.floor().clamp(0., 255.) as u8);
    let high = channels.map(|channel| channel.ceil().clamp(0., 255.) as u8);
    let bg = palette.bg_canvas;
    TILES.with(|tiles| {
        let mut tiles = tiles.borrow_mut();
        let key = (side, low, high, bg);
        if let Some(tile) = tiles.get(&key) {
            return tile.clone();
        }
        let mut pixels = Vec::with_capacity((side * side * 4) as usize);
        let start = (5. * scale).round() as u32;
        let width = (2. * scale).round() as u32;
        for y in 0..side {
            for x in 0..side {
                let phase = (x + y + side - start % side) % side;
                let color = if phase < width {
                    if y % 2 == 1 { high } else { low }
                } else {
                    [bg as u8, (bg >> 8) as u8, (bg >> 16) as u8]
                };
                pixels.extend([color[0], color[1], color[2], 255]);
            }
        }
        let tile = Arc::new(gpui::RenderImage::new(vec![Frame::new(
            RgbaImage::from_raw(side, side, pixels).expect("valid stripe tile"),
        )]));
        if tiles.len() >= 16 {
            let evicted = tiles.drain().map(|(_, image)| image).collect::<Vec<_>>();
            window.defer(cx, move |window, cx| {
                for image in evicted {
                    cx.drop_image(image, Some(window));
                }
            });
        }
        tiles.insert(key, tile.clone());
        tile
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_split_width_preserves_the_separator_and_total() {
        assert_eq!(split_widths(px(483.)), (px(240.), px(241.)));
        assert_eq!(split_widths(px(484.)), (px(241.), px(241.)));
    }

    #[test]
    fn wrapping_through_a_syntax_span_retains_its_color_and_font() {
        let first = TextRun {
            len: 3,
            font: gpui::font("monospace"),
            color: gpui::rgb(0xff0000).into(),
            ..Default::default()
        };
        let second = TextRun {
            len: 4,
            font: gpui::font("monospace"),
            color: gpui::rgb(0x00ff00).into(),
            ..Default::default()
        };
        let result = subruns(&[first.clone(), second.clone()], 2..5);
        assert_eq!(result.len(), 2);
        assert_eq!((result[0].len, result[1].len), (1, 2));
        assert_eq!(result[0].color, first.color);
        assert_eq!(result[1].color, second.color);
        assert_eq!(result[0].font, first.font);
        assert_eq!(result[1].font, second.font);
    }
}
