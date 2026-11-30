use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, ContentMask, Context, Entity, FontWeight, Hsla, Pixels, Role, TextRun,
    Window, canvas, div, font, point, prelude::*, px, rgb, size, uniform_list,
};

use crate::code_line::css_inline_width;
use crate::icons::{
    ICON_TREE_CHEVRON_DOWN, ICON_TREE_CHEVRON_RIGHT, ICON_TREE_FILE, ICON_TREE_MARKDOWN,
    ICON_TREE_NPM, ICON_TREE_TEXT, ICON_TREE_TYPESCRIPT,
};
use crate::recorded_tree::{DiffFileDecoration, DiffTreeStatus, remap_file_path};
use crate::theme::{ThemePalette, contrast_text_color};
use crate::workspace_tree::{EntryKind, TreeRow, WorkspaceTree};

const ROW_HEIGHT: f32 = 24.;
const FONT_SIZE: f32 = 12.;
const ROW_MARGIN: f32 = 16.;
const INDENT: f32 = 2393. / 128.;
const ICON_LEFT: f32 = 6.390625;
const LABEL_LEFT: f32 = 27.1875;
const ITEM_MARGIN: f32 = 1.6;

fn sticky_layer_paint_offset(row_left: Pixels, scale: f32) -> Pixels {
    let units = 64. * scale;
    let padding = ((ROW_MARGIN - ITEM_MARGIN) * units).floor() / units;
    let layer_left = row_left.as_f32() - ROW_MARGIN + padding;
    // Blink snaps the composited sticky virtual-list layer, not its child text.
    px((layer_left * scale).round() / scale - layer_left)
}

pub struct WorkspaceTreeView {
    tree: WorkspaceTree,
    rows: Rc<Vec<TreeRow>>,
    palette: ThemePalette,
    selected_file: Option<String>,
    hovered: Option<String>,
    tree_hovered: bool,
    diff_status: Rc<HashMap<String, DiffFileDecoration>>,
    changed_folders: Rc<HashSet<String>>,
    on_select: Option<FileSelection>,
    header: Option<&'static crate::i18n::RecordedDiffStrings>,
    diff_pane_width: Option<f32>,
}

type FileSelection = Rc<dyn Fn(&str, &mut gpui::App)>;

pub(crate) struct DiffTreeViewConfig {
    pub palette: ThemePalette,
    pub pane_width: f32,
    pub status: HashMap<String, DiffFileDecoration>,
    pub on_select: FileSelection,
    pub messages: &'static crate::i18n::RecordedDiffStrings,
}

impl DiffTreeStatus {
    fn color(self, palette: ThemePalette) -> Hsla {
        rgb(match (self, palette.is_dark) {
            (Self::Added, true) => 0x00cab1,
            (Self::Added, false) => 0x16a994,
            (Self::Modified, true) => 0x08c0ef,
            (Self::Modified, false) => 0x1ca1c7,
            (Self::Deleted, true) => 0xff6762,
            (Self::Deleted, false) => 0xff2e3f,
            (Self::Renamed, true) => 0xffd452,
            (Self::Renamed, false) => 0xd5a910,
        })
        .into()
    }

    fn badge(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed => "R",
        }
    }
}

impl WorkspaceTreeView {
    pub fn new(tree: WorkspaceTree, palette: ThemePalette) -> Self {
        let rows = Rc::new(tree.visible_rows());
        let selected_file = rows
            .iter()
            .find(|row| row.is_selected && row.kind == EntryKind::File)
            .map(|row| row.path.clone());
        Self {
            tree,
            rows,
            palette,
            selected_file,
            hovered: None,
            tree_hovered: false,
            diff_status: Rc::new(HashMap::new()),
            changed_folders: Rc::new(HashSet::new()),
            on_select: None,
            header: None,
            diff_pane_width: None,
        }
    }

    pub(crate) fn for_diff(tree: WorkspaceTree, config: DiffTreeViewConfig) -> Self {
        let mut view = Self::new(tree, config.palette);
        view.set_diff_metadata(config);
        view
    }

    fn set_diff_metadata(&mut self, config: DiffTreeViewConfig) {
        self.changed_folders = Rc::new(
            config
                .status
                .keys()
                .flat_map(|path| {
                    path.match_indices('/')
                        .map(|(index, _)| path[..=index].to_owned())
                })
                .collect(),
        );
        self.diff_status = Rc::new(config.status);
        self.on_select = Some(config.on_select);
        self.header = Some(config.messages);
        self.diff_pane_width = Some(config.pane_width);
        self.palette = config.palette;
    }

    pub(crate) fn update_diff(
        &mut self,
        mut tree: WorkspaceTree,
        config: DiffTreeViewConfig,
        cx: &mut Context<Self>,
    ) {
        let retained_path =
            |old_path: &str| remap_file_path(&self.diff_status, &config.status, old_path);
        tree.restore_diff_presentation(&self.tree);
        if let Some(old_path) = self.tree.selected_path()
            && self.diff_status.contains_key(old_path)
        {
            tree.restore_selection(retained_path(old_path).as_deref());
        }
        self.selected_file = self.selected_file.as_deref().and_then(retained_path);
        self.tree = tree;
        self.set_diff_metadata(config);
        self.refresh(cx);
    }

    pub(crate) fn all_directories_expanded(&self) -> bool {
        self.tree.all_directories_expanded()
    }

    pub(crate) fn toggle_all_directories(&mut self, cx: &mut Context<Self>) {
        if self.tree.all_directories_expanded() {
            self.tree.collapse_all();
        } else {
            self.tree.expand_all();
        }
        self.refresh(cx);
    }

    pub fn visible_row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn guides_visible(&self) -> bool {
        self.tree_hovered
    }

    pub fn hovered_path(&self) -> Option<&str> {
        self.hovered.as_deref()
    }

    pub fn selected_file(&self) -> Option<&str> {
        self.selected_file.as_deref()
    }

    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.tree.set_query(query);
        self.refresh(cx);
    }

    pub fn reveal_file(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        if !self.tree.reveal_file(path) {
            return false;
        }
        self.selected_file = Some(path.to_owned());
        self.refresh(cx);
        true
    }

    fn activate(&mut self, row: &TreeRow, cx: &mut Context<Self>) {
        self.tree.select(&row.path);
        if row.kind == EntryKind::Directory {
            self.tree.toggle(&row.path);
        } else {
            self.selected_file = Some(row.path.clone());
            if let Some(on_select) = self.on_select.clone() {
                on_select(&row.path, cx);
            }
        }
        self.refresh(cx);
    }

    fn set_tree_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.tree_hovered != hovered {
            self.tree_hovered = hovered;
            cx.notify();
        }
    }

    fn set_hover(&mut self, path: &str, hovered: bool, cx: &mut Context<Self>) {
        if hovered && self.hovered.as_deref() != Some(path) {
            self.hovered = Some(path.to_owned());
            cx.notify();
        } else if !hovered && self.hovered.as_deref() == Some(path) {
            self.hovered = None;
            cx.notify();
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.rows = Rc::new(self.tree.visible_rows());
        if self
            .hovered
            .as_ref()
            .is_some_and(|path| !self.rows.iter().any(|row| &row.path == path))
        {
            self.hovered = None;
        }
        cx.notify();
    }
}

fn file_icon(row: &TreeRow, name: &str, palette: ThemePalette) -> (&'static str, u32) {
    if row.kind == EntryKind::Directory {
        return (
            if row.is_expanded {
                ICON_TREE_CHEVRON_DOWN
            } else {
                ICON_TREE_CHEVRON_RIGHT
            },
            if row.is_selected {
                palette.fg_primary
            } else {
                palette.fg_muted
            },
        );
    }
    let lower = name.to_ascii_lowercase();
    let (path, color) = if lower == "package.json" {
        (ICON_TREE_NPM, palette.fg_muted)
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") {
        (
            ICON_TREE_TYPESCRIPT,
            if palette.is_dark { 0x69b1ff } else { 0x2368cb },
        )
    } else if lower.ends_with(".md") || lower.ends_with(".mdx") {
        (
            ICON_TREE_MARKDOWN,
            if palette.is_dark { 0x5ecc71 } else { 0x20813a },
        )
    } else if lower.ends_with(".txt") {
        (
            ICON_TREE_TEXT,
            if palette.is_dark { 0xadadb1 } else { 0x67676c },
        )
    } else {
        (ICON_TREE_FILE, palette.fg_muted)
    };
    (path, if row.ignored { palette.fg_muted } else { color })
}

fn split_name(name: &str) -> (&str, &str) {
    let count = name.chars().count();
    if count < 4 {
        return (name, "");
    }
    let extension = name
        .rfind('.')
        .map(|i| i + 1)
        .filter(|&i| name[i..].chars().count() <= 10);
    let chars = name.char_indices().collect::<Vec<_>>();
    let center_index = count.div_ceil(2);
    let boundary =
        |index: usize| chars[index - 1].1.is_whitespace() || chars[index].1.is_whitespace();
    let center = (0..count)
        .flat_map(|offset| {
            [
                center_index.checked_sub(offset),
                center_index.checked_add(offset),
            ]
        })
        .flatten()
        .find(|&index| index > 0 && index < count && !boundary(index))
        .unwrap_or(center_index);
    let center = chars[center].0;
    let split = extension.unwrap_or(center);
    name.split_at(split)
}

fn shape_tree_text(
    text: &str,
    face: gpui::Font,
    color: Hsla,
    window: &mut Window,
) -> gpui::ShapedLine {
    window.text_system().shape_line(
        text.to_owned().into(),
        px(FONT_SIZE),
        &[TextRun {
            len: text.len(),
            font: face,
            color,
            ..Default::default()
        }],
        None,
    )
}

fn paint_tree_line(
    line: &gpui::ShapedLine,
    x: Pixels,
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) -> Pixels {
    let baseline =
        bounds.top() + (bounds.size.height - line.ascent - line.descent) / 2. + line.ascent;
    let units = window.scale_factor() * gpui::SUBPIXEL_VARIANTS_X as f32;
    let width = css_inline_width(line.width, window.scale_factor());
    let mask = Bounds::new(point(x, bounds.top()), size(width, bounds.size.height));
    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
        for run in &line.runs {
            for glyph in &run.glyphs {
                let gx = x + glyph.position.x;
                let gx = px((gx.as_f32() * units + 0.5).floor() / units);
                let _ = window.paint_glyph(
                    point(gx, baseline + glyph.position.y),
                    run.font_id,
                    glyph.id,
                    px(FONT_SIZE),
                    color,
                );
            }
        }
    });
    width
}

fn shape_paint(
    text: &str,
    x: Pixels,
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) -> Pixels {
    if text.is_empty() {
        return px(0.);
    }
    let line = shape_tree_text(text, font(crate::CHAT_FONT), color, window);
    paint_tree_line(&line, x, bounds, color, window)
}

fn paint_guides(
    depth: usize,
    bounds: Bounds<Pixels>,
    palette: ThemePalette,
    window: &mut Window,
    cx: &gpui::App,
) {
    let scale = window.scale_factor();
    let offset = sticky_layer_paint_offset(bounds.left(), scale);
    let layer_left =
        px(((bounds.left().as_f32() - ITEM_MARGIN + offset.as_f32()) * scale).round() / scale);
    let base = contrast_text_color(palette, true).opacity(0.75);
    #[cfg(target_os = "macos")]
    let compositor = window
        .display(cx)
        .and_then(|d| gpui_apple::DisplaySampleCompositor::for_display(d.id()));
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
    for level in 0..depth {
        let local = ITEM_MARGIN + ICON_LEFT + 7.5 + INDENT * level as f32;
        let left = (layer_left.as_f32() + (local * scale).round() / scale - 0.25) * scale;
        let right = left + scale;
        for col in left.floor() as i32..right.ceil() as i32 {
            let coverage = (right.min(col as f32 + 1.) - left.max(col as f32)).clamp(0., 1.);
            let color = base.opacity(0.25 * coverage);
            #[cfg(target_os = "macos")]
            let color = compositor
                .and_then(|compositor| compositor.resolve(base, [0.25 * coverage; 4], None))
                .unwrap_or(color);
            window.paint_quad(gpui::fill(
                Bounds::new(
                    point(px(col as f32 / scale), bounds.top()),
                    size(px(1. / scale), bounds.size.height),
                ),
                color,
            ));
        }
    }
}

struct RowPaint<'a> {
    hovered: bool,
    show_guides: bool,
    decoration: Option<&'a DiffFileDecoration>,
    changed_folder: bool,
    expected_left: Option<Pixels>,
}

fn row_surface(
    row: &TreeRow,
    palette: ThemePalette,
    view: Entity<WorkspaceTreeView>,
    paint: RowPaint<'_>,
) -> AnyElement {
    let RowPaint {
        hovered,
        show_guides,
        decoration,
        changed_folder,
        expected_left,
    } = paint;
    let ident: gpui::SharedString = format!("tree:{}", row.path).into();
    let label = decoration
        .map(|value| value.real_path.clone())
        .unwrap_or_else(|| row.segments.join(" / "));
    let status = decoration.map(|value| value.status);
    let selected = row.is_selected;
    let depth = row.depth;
    let mut segments = row.segments.clone();
    if let Some(real) = decoration.and_then(|value| value.real_path.rsplit('/').next())
        && let Some(last) = segments.last_mut()
    {
        *last = real.to_owned();
    }
    let name = segments.last().map(String::as_str).unwrap_or("");
    let (icon_path, icon_color) = file_icon(row, name, palette);
    let icon_x = ICON_LEFT
        + INDENT * row.depth as f32
        + if row.kind == EntryKind::Directory && !row.is_expanded {
            0.4
        } else {
            0.
        };
    let icon_y = if row.kind == EntryKind::Directory {
        if row.is_expanded { 4.8 } else { 4.4 }
    } else {
        4.
    };
    let label_x = LABEL_LEFT + INDENT * row.depth as f32;
    let text_color = status.map_or(contrast_text_color(palette, row.ignored), |status| {
        status.color(palette)
    });
    let icon_hsla: Hsla = rgb(icon_color).into();
    let action_row = row.clone();
    let hover_view = view.clone();
    let hover_path = row.path.clone();
    let highlight = if selected {
        Some(contrast_text_color(palette, false).opacity(0.12))
    } else if hovered {
        Some(gpui::Hsla::from(rgb(0x009fff)).opacity(if palette.is_dark { 0.1 } else { 0.08 }))
    } else {
        None
    };
    let mut item = div()
        .id(ident)
        .role(Role::TreeItem)
        .aria_label(label)
        .relative()
        .w_full()
        .h(px(ROW_HEIGHT))
        .overflow_hidden()
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            view.update(cx, |this, cx| this.activate(&action_row, cx));
        })
        .on_hover(move |hovered, _, cx| {
            hover_view.update(cx, |this, cx| this.set_hover(&hover_path, *hovered, cx));
        });
    let paint_icon = row.kind == EntryKind::File || row.has_children;
    let icon_color = if row.ignored {
        icon_hsla.opacity(0.5)
    } else {
        icon_hsla
    };
    item = item.child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                let bounds = if let Some(left) = expected_left {
                    Bounds::new(
                        point(left, bounds.top()),
                        size(bounds.right() - left, bounds.size.height),
                    )
                } else {
                    bounds
                };
                if let Some(highlight) = highlight {
                    crate::css_paint::rounded_fill(bounds, px(6.), highlight, window);
                }
                if show_guides {
                    paint_guides(depth, bounds, palette, window, cx);
                }
                if paint_icon {
                    let scale = window.scale_factor();
                    let offset = sticky_layer_paint_offset(bounds.left(), scale);
                    let layer_left = px(((bounds.left().as_f32() - ITEM_MARGIN + offset.as_f32())
                        * scale)
                        .round()
                        / scale);
                    let nudge = if icon_path == ICON_TREE_CHEVRON_RIGHT {
                        0.4
                    } else {
                        0.
                    };
                    let local = icon_x + ITEM_MARGIN - nudge;
                    let icon_origin = point(
                        layer_left + px((local * scale).round() / scale + nudge),
                        bounds.top() + px(icon_y),
                    );
                    let backdrop =
                        highlight.map(|highlight| (rgb(palette.bg_canvas).into(), highlight));
                    crate::sampled_svg::paint(
                        icon_path,
                        icon_origin,
                        icon_color,
                        backdrop,
                        window,
                        cx,
                    );
                }
                #[cfg(target_os = "macos")]
                let text_color = window
                    .display(cx)
                    .and_then(|display| {
                        gpui_apple::DisplaySampleCompositor::for_display(display.id())
                    })
                    .map_or(text_color, |compositor| compositor.neutral_axis(text_color));
                let left = bounds.left()
                    + px(label_x)
                    + sticky_layer_paint_offset(bounds.left(), window.scale_factor());
                let right = bounds.right()
                    - px(if status.is_some() || changed_folder {
                        23.2
                    } else {
                        6.4
                    });
                if let Some(status) = status {
                    let color = status.color(palette);
                    let mut face = font(crate::CHAT_FONT);
                    face.weight = FontWeight::SEMIBOLD;
                    let line = shape_tree_text(status.badge(), face, color, window);
                    let x = bounds.right()
                        - px(12.4)
                        - css_inline_width(line.width, window.scale_factor()) / 2.
                        + sticky_layer_paint_offset(bounds.left(), window.scale_factor());
                    paint_tree_line(&line, x, bounds, color, window);
                } else if changed_folder {
                    let face = window.text_system().resolve_font(&font(crate::CHAT_FONT));
                    let x_height = window.text_system().x_height(face, px(FONT_SIZE));
                    let scale = window.scale_factor();
                    let layer_offset = sticky_layer_paint_offset(bounds.left(), scale);
                    let origin_x = bounds.right() - px(15.4) + layer_offset;
                    let origin = point(
                        px((origin_x.as_f32() * scale).round() / scale),
                        bounds.top() + px(6.) + x_height * 0.65,
                    );
                    let backdrop =
                        highlight.map(|highlight| (rgb(palette.bg_canvas).into(), highlight));
                    crate::css_paint::circle_fill(
                        origin,
                        px(6.),
                        DiffTreeStatus::Modified.color(palette).opacity(0.5),
                        backdrop,
                        window,
                        cx,
                    );
                }
                if right <= left {
                    return;
                }
                let text_bounds = Bounds::new(
                    point(left, bounds.top()),
                    size(right - left, bounds.size.height),
                );
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: text_bounds,
                    }),
                    |window| {
                        let mut x = left;
                        for (index, segment) in segments.iter().enumerate() {
                            if index > 0 {
                                x += px(2.);
                                x += shape_paint("/", x, bounds, text_color, window);
                                x += px(2.);
                            }
                            if segments.len() > 1 {
                                x += shape_paint(segment, x, bounds, text_color, window);
                            } else {
                                let (a, b) = split_name(segment);
                                x += shape_paint(a, x, bounds, text_color, window);
                                x += shape_paint(b, x, bounds, text_color, window);
                            }
                        }
                    },
                );
            },
        )
        .absolute()
        .inset_0(),
    );
    div()
        .w_full()
        .h(px(ROW_HEIGHT))
        .px(px(ROW_MARGIN))
        .child(item)
        .into_any_element()
}

impl Render for WorkspaceTreeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let view = cx.entity();
        let palette = self.palette;
        let hovered = self.hovered.clone();
        let show_guides = self.tree_hovered;
        let expected_root = self
            .diff_pane_width
            .map(|width| window.viewport_size().width - px(width) + px(1.));
        let expected_left = expected_root.map(|left| left + px(ROW_MARGIN));
        let status = self.diff_status.clone();
        let changed_folders = self.changed_folders.clone();
        let tree_hover_view = view.clone();
        let header_view = view.clone();
        let mut surface = div()
            .id("workspace-tree")
            .size_full()
            .bg(rgb(palette.bg_canvas))
            .role(Role::Tree)
            .aria_label("Workspace files")
            .on_hover(move |hovered, _, cx| {
                tree_hover_view.update(cx, |this, cx| this.set_tree_hover(*hovered, cx))
            });
        if rows.is_empty() && !self.tree.query().is_empty() {
            surface = surface.child(
                div()
                    .px_3()
                    .py_4()
                    .text_size(px(12.))
                    .text_color(rgb(palette.fg_muted))
                    .child("No matching files."),
            );
        } else {
            surface = surface.child(
                uniform_list("workspace-tree-rows", rows.len(), move |range, _, _| {
                    range
                        .map(|index| {
                            row_surface(
                                &rows[index],
                                palette,
                                view.clone(),
                                RowPaint {
                                    hovered: hovered.as_deref() == Some(rows[index].path.as_str()),
                                    show_guides,
                                    decoration: status.get(&rows[index].path),
                                    changed_folder: changed_folders.contains(&rows[index].path),
                                    expected_left,
                                },
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .size_full(),
            );
        }
        if let Some(messages) = self.header {
            use crate::icons::{ICON_CHEVRONS_DOWN_UP, ICON_CHEVRONS_UP_DOWN};
            let expanded = self.all_directories_expanded();
            let count = self.diff_status.len().to_string();
            let has_folders = !self.changed_folders.is_empty();
            let header_label = format!("{} {count}", messages.files);
            let mut header = div()
                .id("diff-tree-header")
                .role(Role::Group)
                .aria_label(header_label)
                .relative()
                .h(px(28.))
                .mb(px(12.))
                .flex_shrink_0()
                .border_b_1()
                .border_color(gpui::rgba(0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, cx| {
                            let left = expected_root.unwrap_or(bounds.left());
                            let bounds = Bounds::new(
                                point(left, bounds.top()),
                                size(bounds.right() - left, px(27.)),
                            );
                            let primary = contrast_text_color(palette, false);
                            let muted = contrast_text_color(palette, true);
                            #[cfg(target_os = "macos")]
                            let (primary, muted) = window
                                .display(cx)
                                .and_then(|d| {
                                    gpui_apple::DisplaySampleCompositor::for_display(d.id())
                                })
                                .map_or((primary, muted), |compositor| {
                                    (
                                        compositor.neutral_axis(primary),
                                        compositor.neutral_axis(muted),
                                    )
                                });
                            #[cfg(not(target_os = "macos"))]
                            let _ = cx;
                            let mut medium = font(crate::CHAT_FONT);
                            medium.weight = FontWeight::MEDIUM;
                            let line = shape_tree_text(messages.files, medium, primary, window);
                            paint_tree_line(&line, left + px(12.), bounds, primary, window);
                            let mut digits = font(crate::CHAT_FONT);
                            digits.features =
                                gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
                            let line = shape_tree_text(&count, digits, muted, window);
                            let right = bounds.right() - px(if has_folders { 36. } else { 8. });
                            let x = right - css_inline_width(line.width, window.scale_factor());
                            paint_tree_line(&line, x, bounds, muted, window);
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(div().flex_1());
            if !self.changed_folders.is_empty() {
                header = header.child(
                    div()
                        .id("diff-tree-toggle-folders")
                        .role(Role::Button)
                        .aria_label(if expanded {
                            messages.collapse_folders
                        } else {
                            messages.expand_folders
                        })
                        .w(px(24.))
                        .h(px(24.))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(palette.bg_row_hover)))
                        .on_click(move |_, _, cx| {
                            header_view.update(cx, |this, cx| this.toggle_all_directories(cx))
                        })
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, (), window, cx| {
                                    crate::sampled_svg::paint_sized(
                                        if expanded {
                                            ICON_CHEVRONS_DOWN_UP
                                        } else {
                                            ICON_CHEVRONS_UP_DOWN
                                        },
                                        bounds.origin,
                                        crate::sampled_svg::SvgStyle {
                                            width: px(14.),
                                            stroke_width: Some(1.75),
                                        },
                                        rgb(palette.fg_muted).into(),
                                        None,
                                        window,
                                        cx,
                                    );
                                },
                            )
                            .w(px(14.))
                            .h(px(14.)),
                        ),
                );
            }
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(header)
                .child(surface.flex_1().min_h_0())
                .into_any_element()
        } else {
            surface.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filename_parts_keep_extensions_and_avoid_whitespace_boundaries() {
        assert_eq!(split_name("src"), ("src", ""));
        assert_eq!(split_name("math.ts"), ("math.", "ts"));
        assert_eq!(split_name("node_modules"), ("node_m", "odules"));
        assert_eq!(split_name("my abc"), ("my a", "bc"));
        assert_eq!(split_name("四五六七八.rs"), ("四五六七八.", "rs"));
    }

    #[test]
    fn sticky_layer_uses_device_pixel_translation_without_snapping_child_text() {
        assert_eq!(sticky_layer_paint_offset(px(32.), 2.), px(0.1015625));
        assert_eq!(sticky_layer_paint_offset(px(32.25), 2.), px(-0.1484375));
    }
}
