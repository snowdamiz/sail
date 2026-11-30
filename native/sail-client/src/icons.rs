//! Embedded Lucide SVG icons and Sail brand mark registered as a GPUI `AssetSource`
//! for pixel-faithful native + WASM rendering.

use std::borrow::Cow;

use gpui::{AnyElement, AssetSource, Result, SharedString, Svg, div, prelude::*, px, rgb, svg};

/// GPUI asset source serving Sail's embedded vector icons.
pub struct SailAssets;

impl AssetSource for SailAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(icon_svg_bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.is_empty() || path == "icons" || path == "icons/" {
            Ok(ALL_ICON_PATHS
                .iter()
                .map(|p| SharedString::from(*p))
                .collect())
        } else {
            Ok(Vec::new())
        }
    }
}

/// Renders a monochrome Lucide icon tinted with `color` at `size_px`.
pub fn icon(path: &'static str, size_px: f32, color: u32) -> Svg {
    svg()
        .path(path)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(rgb(color))
}

/// Renders the exact multi-color Sail brand mark (`packages/shared/src/sailBrand.ts`):
/// `#1C1C1C` rounded tile (`rx = 26/128`), `#00E5FC` cyan sail & hull, `#F8FAFC` main sail.
pub fn sail_brand_mark(size_px: f32) -> AnyElement {
    let radius = size_px * (26.0 / 128.0);
    div()
        .relative()
        .size(px(size_px))
        .flex_shrink_0()
        .rounded(px(radius))
        .bg(rgb(0x1c1c1c))
        .overflow_hidden()
        .child(
            svg()
                .path(ICON_SAIL_CYAN)
                .absolute()
                .inset_0()
                .size(px(size_px))
                .text_color(rgb(0x00e5fc)),
        )
        .child(
            svg()
                .path(ICON_SAIL_WHITE)
                .absolute()
                .inset_0()
                .size(px(size_px))
                .text_color(rgb(0xf8fafc)),
        )
        .into_any_element()
}

pub const ICON_SAIL_CYAN: &str = "icons/sail-cyan.svg";
pub const ICON_SAIL_WHITE: &str = "icons/sail-white.svg";
pub const ICON_SUBMIT_ARROW: &str = "icons/submit-arrow.svg";

pub const ICON_ALERT_CIRCLE: &str = "icons/alert-circle.svg";
pub const ICON_ARCHIVE: &str = "icons/archive.svg";
pub const ICON_ARROW_DOWN: &str = "icons/arrow-down.svg";
pub const ICON_ARROW_LEFT: &str = "icons/arrow-left.svg";
pub const ICON_ARROW_RIGHT: &str = "icons/arrow-right.svg";
pub const ICON_ARROW_UP: &str = "icons/arrow-up.svg";
pub const ICON_BOT: &str = "icons/bot.svg";
pub const ICON_CALENDAR_CLOCK: &str = "icons/calendar-clock.svg";
pub const ICON_CHART_NO_AXES_COLUMN: &str = "icons/chart-no-axes-column.svg";
pub const ICON_CHECK: &str = "icons/check.svg";
pub const ICON_CHECK_CIRCLE: &str = "icons/check-circle.svg";
pub const ICON_CHEVRON_DOWN: &str = "icons/chevron-down.svg";
pub const ICON_CHEVRON_RIGHT: &str = "icons/chevron-right.svg";
pub const ICON_CHEVRONS_UP_DOWN: &str = "icons/chevrons-up-down.svg";
pub const ICON_CHEVRONS_DOWN_UP: &str = "icons/chevrons-down-up.svg";
pub const ICON_ROWS_3: &str = "icons/rows-3.svg";
pub const ICON_COLUMNS_2: &str = "icons/columns-2.svg";
pub const ICON_PILCROW: &str = "icons/pilcrow.svg";
pub const ICON_MINIMIZE_2: &str = "icons/minimize-2.svg";
pub const ICON_CIRCLE: &str = "icons/circle.svg";
pub const ICON_CIRCLE_ARROW_UP: &str = "icons/circle-arrow-up.svg";
pub const ICON_CIRCLE_DOT: &str = "icons/circle-dot.svg";
pub const ICON_CIRCLE_HELP: &str = "icons/circle-help.svg";
pub const ICON_ACP_REGISTRY: &str = "icons/acp-registry.svg";
pub const ICON_COMPASS: &str = "icons/compass.svg";
pub const ICON_COPY: &str = "icons/copy.svg";
pub const ICON_CORNER_UP_RIGHT: &str = "icons/corner-up-right.svg";
pub const ICON_CROWN: &str = "icons/crown.svg";
pub const ICON_ELLIPSIS: &str = "icons/ellipsis.svg";
pub const ICON_EXTERNAL_LINK: &str = "icons/external-link.svg";
pub const ICON_FILE_DIFF: &str = "icons/file-diff.svg";
pub const ICON_DIFF_MODIFIED: &str = "icons/diff-modified.svg";
pub const ICON_FLASK: &str = "icons/flask.svg";
pub const ICON_FOLDER: &str = "icons/folder.svg";
pub const ICON_FOLDER_TREE: &str = "icons/folder-tree.svg";
pub const ICON_GIT_BRANCH: &str = "icons/git-branch.svg";
pub const ICON_GIT_FORK: &str = "icons/git-fork.svg";
pub const ICON_GIT_PULL_REQUEST_ARROW: &str = "icons/git-pull-request-arrow.svg";
pub const ICON_GLOBE: &str = "icons/globe.svg";
pub const ICON_INFO: &str = "icons/info.svg";
pub const ICON_KEYBOARD: &str = "icons/keyboard.svg";
pub const ICON_LAPTOP: &str = "icons/laptop.svg";
pub const ICON_LIST_CHECKS: &str = "icons/list-checks.svg";
pub const ICON_LOCK: &str = "icons/lock.svg";
pub const ICON_MAXIMIZE: &str = "icons/maximize.svg";
pub const ICON_MAXIMIZE_2: &str = "icons/maximize-2.svg";
pub const ICON_MINUS: &str = "icons/minus.svg";
pub const ICON_MESSAGE_SQUARE: &str = "icons/message-square.svg";
pub const ICON_MESSAGES_SQUARE: &str = "icons/messages-square.svg";
pub const ICON_MIC: &str = "icons/mic.svg";
pub const ICON_MOON: &str = "icons/moon.svg";
pub const ICON_PALETTE: &str = "icons/palette.svg";
pub const ICON_PANEL_BOTTOM: &str = "icons/panel-bottom.svg";
pub const ICON_PANEL_LEFT: &str = "icons/panel-left.svg";
pub const ICON_PANEL_LEFT_CLOSE: &str = "icons/panel-left-close.svg";
pub const ICON_PANEL_RIGHT: &str = "icons/panel-right.svg";
pub const ICON_PANELS_TOP_LEFT: &str = "icons/panels-top-left.svg";
pub const ICON_PAPERCLIP: &str = "icons/paperclip.svg";
pub const ICON_PENCIL: &str = "icons/pencil.svg";
pub const ICON_PLUS: &str = "icons/plus.svg";
pub const ICON_REPLY: &str = "icons/reply.svg";
pub const ICON_ROTATE_CCW: &str = "icons/rotate-ccw.svg";
pub const ICON_SAILBOAT: &str = "icons/sailboat.svg";
pub const ICON_SEARCH: &str = "icons/search.svg";
pub const ICON_SERVER: &str = "icons/server.svg";
pub const ICON_SETTINGS: &str = "icons/settings.svg";
pub const ICON_SETTINGS_2: &str = "icons/settings-2.svg";
pub const ICON_SHIELD: &str = "icons/shield.svg";
pub const ICON_SMARTPHONE: &str = "icons/smartphone.svg";
pub const ICON_SNAPSHOT: &str = "icons/snap-shot.svg";
pub const ICON_SPARKLES: &str = "icons/sparkles.svg";
pub const ICON_SQUARE_FILL: &str = "icons/square-fill.svg";
pub const ICON_SQUARE_MENU: &str = "icons/square-menu.svg";
pub const ICON_SQUARE_PEN: &str = "icons/square-pen.svg";
pub const ICON_SUN: &str = "icons/sun.svg";
pub const ICON_TERMINAL: &str = "icons/terminal.svg";
pub const ICON_WRAP_TEXT: &str = "icons/wrap-text.svg";
pub const ICON_WRENCH: &str = "icons/wrench.svg";
pub const ICON_X: &str = "icons/x.svg";

pub const ICON_TREE_CHEVRON_DOWN: &str = "icons/tree-chevron-down.svg";
pub const ICON_TREE_CHEVRON_RIGHT: &str = "icons/tree-chevron-right.svg";
pub const ICON_TREE_TYPESCRIPT: &str = "icons/tree-typescript.svg";
pub const ICON_TREE_TEXT: &str = "icons/tree-text.svg";
pub const ICON_TREE_NPM: &str = "icons/tree-npm.svg";
pub const ICON_TREE_MARKDOWN: &str = "icons/tree-markdown.svg";
pub const ICON_TREE_FILE: &str = "icons/tree-file.svg";

const ALL_ICON_PATHS: &[&str] = &[
    ICON_TREE_CHEVRON_DOWN,
    ICON_TREE_CHEVRON_RIGHT,
    ICON_TREE_TYPESCRIPT,
    ICON_TREE_TEXT,
    ICON_TREE_NPM,
    ICON_TREE_MARKDOWN,
    ICON_TREE_FILE,
    ICON_SAIL_CYAN,
    ICON_SAIL_WHITE,
    ICON_SUBMIT_ARROW,
    ICON_ALERT_CIRCLE,
    ICON_ARCHIVE,
    ICON_ARROW_DOWN,
    ICON_ARROW_LEFT,
    ICON_ARROW_RIGHT,
    ICON_ARROW_UP,
    ICON_BOT,
    ICON_CALENDAR_CLOCK,
    ICON_CHART_NO_AXES_COLUMN,
    ICON_CHECK,
    ICON_CHECK_CIRCLE,
    ICON_CHEVRON_DOWN,
    ICON_CHEVRON_RIGHT,
    ICON_CHEVRONS_UP_DOWN,
    ICON_CHEVRONS_DOWN_UP,
    ICON_ROWS_3,
    ICON_COLUMNS_2,
    ICON_PILCROW,
    ICON_MINIMIZE_2,
    ICON_CIRCLE,
    ICON_ACP_REGISTRY,
    ICON_CIRCLE_ARROW_UP,
    ICON_CIRCLE_DOT,
    ICON_CIRCLE_HELP,
    ICON_COMPASS,
    ICON_COPY,
    ICON_CORNER_UP_RIGHT,
    ICON_CROWN,
    ICON_ELLIPSIS,
    ICON_EXTERNAL_LINK,
    ICON_FILE_DIFF,
    ICON_DIFF_MODIFIED,
    ICON_FLASK,
    ICON_FOLDER,
    ICON_FOLDER_TREE,
    ICON_GIT_BRANCH,
    ICON_GIT_FORK,
    ICON_GIT_PULL_REQUEST_ARROW,
    ICON_GLOBE,
    ICON_INFO,
    ICON_KEYBOARD,
    ICON_LAPTOP,
    ICON_LIST_CHECKS,
    ICON_LOCK,
    ICON_MAXIMIZE,
    ICON_MAXIMIZE_2,
    ICON_MINUS,
    ICON_MESSAGE_SQUARE,
    ICON_MESSAGES_SQUARE,
    ICON_MIC,
    ICON_MOON,
    ICON_PALETTE,
    ICON_PANEL_BOTTOM,
    ICON_PANEL_LEFT,
    ICON_PANEL_LEFT_CLOSE,
    ICON_PANEL_RIGHT,
    ICON_PANELS_TOP_LEFT,
    ICON_PAPERCLIP,
    ICON_PENCIL,
    ICON_PLUS,
    ICON_REPLY,
    ICON_ROTATE_CCW,
    ICON_SAILBOAT,
    ICON_SEARCH,
    ICON_SERVER,
    ICON_SETTINGS,
    ICON_SETTINGS_2,
    ICON_SHIELD,
    ICON_SMARTPHONE,
    ICON_SNAPSHOT,
    ICON_SPARKLES,
    ICON_SQUARE_FILL,
    ICON_SQUARE_MENU,
    ICON_SQUARE_PEN,
    ICON_SUN,
    ICON_TERMINAL,
    ICON_WRAP_TEXT,
    ICON_WRENCH,
    ICON_X,
];

pub(crate) fn icon_svg_bytes(path: &str) -> Option<&'static [u8]> {
    match path {
        ICON_TREE_CHEVRON_DOWN => Some(include_bytes!("../../pierre-tree-icons/chevron-down.svg")),
        ICON_TREE_CHEVRON_RIGHT => Some(include_bytes!("../../pierre-tree-icons/chevron-right.svg")),
        ICON_TREE_TYPESCRIPT => Some(include_bytes!("../../pierre-tree-icons/typescript.svg")),
        ICON_TREE_TEXT => Some(include_bytes!("../../pierre-tree-icons/text.svg")),
        ICON_TREE_NPM => Some(include_bytes!("../../pierre-tree-icons/npm.svg")),
        ICON_TREE_MARKDOWN => Some(include_bytes!("../../pierre-tree-icons/markdown.svg")),
        ICON_TREE_FILE => Some(include_bytes!("../../pierre-tree-icons/file.svg")),

        ICON_CHEVRONS_UP_DOWN => Some(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m7 15 5 5 5-5"/><path d="m7 9 5-5 5 5"/></svg>"##),
        ICON_CHEVRONS_DOWN_UP => Some(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m7 20 5-5 5 5"/><path d="m7 4 5 5 5-5"/></svg>"##),
        ICON_ROWS_3 => Some(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M21 9H3"/><path d="M21 15H3"/></svg>"##),
        ICON_COLUMNS_2 => Some(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/></svg>"##),
        ICON_PILCROW => Some(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 4v16"/><path d="M17 4v16"/><path d="M19 4H9.5a4.5 4.5 0 0 0 0 9H13"/></svg>"##),
        ICON_MINIMIZE_2 => Some(br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m14 10 7-7"/><path d="M20 10h-6V4"/><path d="m3 21 7-7"/><path d="M4 14h6v6"/></svg>"##),
        ICON_SAIL_CYAN => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" fill="#000"><path d="M69.4 35.4C49.2 42.4 24.7 60.1 19 91.8C28.2 89.2 38.1 87.8 47.8 87.6C50.7 67.6 58.6 49.6 69.4 35.4Z"/><path d="M29.4 97.2C59.2 96.6 86.6 92.7 109.6 87.6L101.8 96.6C99.9 98.7 97.5 99.7 92.7 100.6C73.4 104.1 54.9 104.9 36.2 102.9C33.4 102.7 31.8 100.1 29.4 97.2Z"/></svg>"##,
        ),
        ICON_SAIL_WHITE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" fill="#000"><path d="M102 18.2C77.5 30.6 58.8 56.3 52.2 92C68 91.4 86.2 88.6 100.8 83.6C91.9 60.8 93.4 42.3 102 18.2Z"/></svg>"##,
        ),
        ICON_SUBMIT_ARROW => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M7 11.5V2.5M7 2.5L3 6.5M7 2.5L11 6.5"/></svg>"##,
        ),
        ICON_PANEL_LEFT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/></svg>"##,
        ),
        ICON_PANEL_LEFT_CLOSE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/><path d="m16 15-3-3 3-3"/></svg>"##,
        ),
        ICON_ARROW_LEFT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m12 19-7-7 7-7"/><path d="M19 12H5"/></svg>"##,
        ),
        ICON_ARROW_RIGHT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="m12 5 7 7-7 7"/></svg>"##,
        ),
        ICON_ARROW_UP => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m5 12 7-7 7 7"/><path d="M12 19V5"/></svg>"##,
        ),
        ICON_ARROW_DOWN => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"/><path d="m19 12-7 7-7-7"/></svg>"##,
        ),
        ICON_SQUARE_FILL => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12" fill="#000"><rect x="2" y="2" width="8" height="8" rx="1.5"/></svg>"##,
        ),
        ICON_PLUS => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/><path d="M12 5v14"/></svg>"##,
        ),
        ICON_PAPERCLIP => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.379 8.551a6 6 0 1 0 8.485 8.485l8.379-8.551"/></svg>"##,
        ),
        ICON_CHEVRON_DOWN => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>"##,
        ),
        ICON_CHEVRON_RIGHT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>"##,
        ),
        ICON_COPY => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/></svg>"##,
        ),
        ICON_CHECK => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 6 9 17l-5-5"/></svg>"##,
        ),
        ICON_CHECK_CIRCLE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/></svg>"##,
        ),
        ICON_CIRCLE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/></svg>"##,
        ),
        ICON_CIRCLE_ARROW_UP => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="m16 12-4-4-4 4"/><path d="M12 16V8"/></svg>"##,
        ),
        ICON_ACP_REGISTRY => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 576 576" fill="#000"><g transform="translate(0, 178)"><path d="M568.003 115.821L517.278 27.9661C507.183 10.4816 489.084 0.0227367 468.894 0.0227367C448.727 0.0227367 430.674 10.4361 420.556 27.8752L343.251 161.749H242.755C236.23 161.749 230.386 158.384 227.135 152.745C223.861 147.106 223.861 140.376 227.135 134.715L277.861 46.8603C281.112 41.2216 286.955 37.8338 293.481 37.8338C300.006 37.8338 305.827 41.1988 309.101 46.8603L312.125 52.0897C313.353 54.2042 315.604 55.5002 318.036 55.5002C320.469 55.5002 322.743 54.1815 323.948 52.067L337.385 28.5118C338.795 26.0335 338.522 22.9413 336.703 20.7586C325.699 7.57131 309.874 0 293.322 0C292.662 0 292.003 0 291.321 0.0454733C272.04 0.75031 254.76 11.1864 245.074 27.9434L200.215 105.657L155.81 29.1484C145.465 11.2092 126.594 0.0227367 106.608 0.0227367C105.949 0.0227367 105.289 0.0227367 104.607 0.06821C85.3265 0.773047 68.0467 11.2092 58.3608 27.9661L7.65806 115.821C-6.25678 139.899 -0.868187 168.82 21.05 187.759C29.8945 195.422 41.6039 199.628 54.0181 199.628H148.648C151.081 199.628 153.332 198.332 154.56 196.217L168.52 172.026C169.748 169.911 169.748 167.319 168.52 165.205C167.292 163.09 165.041 161.794 162.608 161.794H56.0417C49.5163 161.794 43.6729 158.429 40.4216 152.79C37.1475 147.152 37.1475 140.422 40.4216 134.76L91.1471 46.9057C94.3985 41.2671 100.242 37.8793 106.767 37.8793C113.293 37.8793 119.113 41.2443 122.387 46.9057L194.826 172.526C195.031 172.89 195.258 173.208 195.531 173.526C198.76 178.665 202.83 183.485 207.786 187.782C216.631 195.444 228.34 199.651 240.754 199.651H321.424L315.581 209.769C314.353 211.883 314.353 214.475 315.581 216.59C316.809 218.704 319.059 220 321.492 220H349.436C351.868 220 354.119 218.704 355.347 216.59L364.396 200.901L367.17 196.468C367.17 196.468 367.261 196.331 367.284 196.263L453.274 46.9285C456.525 41.2898 462.369 37.902 468.894 37.902C475.42 37.902 481.263 41.2671 484.514 46.9285L535.24 134.783C538.491 140.422 538.514 147.174 535.24 152.813C531.988 158.452 526.145 161.84 519.62 161.84H418.669C416.236 161.84 413.985 163.136 412.757 165.25L398.774 189.442C397.546 191.556 397.546 194.148 398.774 196.263C400.002 198.377 402.253 199.673 404.686 199.673H518.21C539.81 199.673 559.295 188.237 569.026 169.843C578.053 152.79 577.666 132.623 567.981 115.843L568.003 115.821Z"/></g></svg>"##,
        ),
        ICON_CIRCLE_DOT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><circle cx="12" cy="12" r="1"/></svg>"##,
        ),
        ICON_WRAP_TEXT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m16 16-3 3 3 3"/><path d="M3 12h14.5a1 1 0 0 1 0 7H13"/><path d="M3 19h6"/><path d="M3 5h18"/></svg>"##,
        ),
        ICON_GIT_FORK => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><circle cx="18" cy="6" r="3"/><path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9"/><path d="M12 12v3"/></svg>"##,
        ),
        ICON_GIT_BRANCH => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><line x1="6" x2="6" y1="3" y2="15"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/></svg>"##,
        ),
        ICON_GIT_PULL_REQUEST_ARROW => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="5" cy="6" r="3"/><path d="M5 9v12"/><circle cx="19" cy="18" r="3"/><path d="m15 9-3-3 3-3"/><path d="M12 6h5a2 2 0 0 1 2 2v7"/></svg>"##,
        ),
        ICON_FOLDER => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>"##,
        ),
        ICON_FOLDER_TREE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 10a1 1 0 0 0 1-1V6a1 1 0 0 0-1-1h-2.5a1 1 0 0 1-.8-.4l-.9-1.2A1 1 0 0 0 15 3h-2a1 1 0 0 0-1 1v5a1 1 0 0 0 1 1Z"/><path d="M20 21a1 1 0 0 0 1-1v-3a1 1 0 0 0-1-1h-2.9a1 1 0 0 1-.88-.55l-.42-.85a1 1 0 0 0-.92-.6H13a1 1 0 0 0-1 1v5a1 1 0 0 0 1 1Z"/><path d="M3 5a2 2 0 0 0 2 2h3"/><path d="M3 3v13a2 2 0 0 0 2 2h3"/></svg>"##,
        ),
        ICON_PANELS_TOP_LEFT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 9h18"/><path d="M9 21V9"/></svg>"##,
        ),
        ICON_SQUARE_PEN => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"/></svg>"##,
        ),
        ICON_LAPTOP => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 5a2 2 0 0 1 2 2v8.526a2 2 0 0 0 .212.897l1.068 2.127a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45l1.068-2.127A2 2 0 0 0 4 15.526V7a2 2 0 0 1 2-2z"/><path d="M20.054 15.987H3.946"/></svg>"##,
        ),
        ICON_SAILBOAT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10 2v15"/><path d="M7 22a4 4 0 0 1-4-4 1 1 0 0 1 1-1h16a1 1 0 0 1 1 1 4 4 0 0 1-4 4z"/><path d="M9.159 2.46a1 1 0 0 1 1.521-.193l9.977 8.98A1 1 0 0 1 20 13H4a1 1 0 0 1-.824-1.567z"/></svg>"##,
        ),
        ICON_CHART_NO_AXES_COLUMN => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 21v-6"/><path d="M12 21V3"/><path d="M19 21V9"/></svg>"##,
        ),
        ICON_MAXIMIZE_2 => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 3h6v6"/><path d="m21 3-7 7"/><path d="m3 21 7-7"/><path d="M9 21H3v-6"/></svg>"##,
        ),
        ICON_SQUARE_MENU => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 8h10"/><path d="M7 12h10"/><path d="M7 16h10"/></svg>"##,
        ),
        ICON_PANEL_BOTTOM => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 15h18"/></svg>"##,
        ),
        ICON_PANEL_RIGHT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M15 3v18"/></svg>"##,
        ),
        ICON_MIC => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19v3"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><rect x="9" y="2" width="6" height="13" rx="3"/></svg>"##,
        ),
        ICON_CROWN => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11.562 3.266a.5.5 0 0 1 .876 0L15.39 8.87a1 1 0 0 0 1.516.294L21.183 5.5a.5.5 0 0 1 .798.519l-2.834 10.246a1 1 0 0 1-.956.734H5.81a1 1 0 0 1-.957-.734L2.02 6.02a.5.5 0 0 1 .798-.519l4.276 3.664a1 1 0 0 0 1.516-.294z"/><path d="M5 21h14"/></svg>"##,
        ),
        ICON_ELLIPSIS => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/></svg>"##,
        ),
        ICON_REPLY => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 18v-2a4 4 0 0 0-4-4H4"/><path d="m9 17-5-5 5-5"/></svg>"##,
        ),
        ICON_MESSAGES_SQUARE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 10a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 14.286V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2z"/><path d="M20 9a2 2 0 0 1 2 2v10.286a.71.71 0 0 1-1.212.502l-2.202-2.202A2 2 0 0 0 17.172 19H10a2 2 0 0 1-2-2v-1"/></svg>"##,
        ),
        ICON_TERMINAL => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/></svg>"##,
        ),
        ICON_DIFF_MODIFIED => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="#000"><path d="M1.5 8c0 1.613.088 2.806.288 3.704.196.88.478 1.381.802 1.706s.826.607 1.706.802c.898.2 2.091.288 3.704.288s2.806-.088 3.704-.288c.88-.195 1.381-.478 1.706-.802s.607-.826.802-1.706c.2-.898.288-2.091.288-3.704s-.088-2.806-.288-3.704c-.195-.88-.478-1.381-.802-1.706s-.826-.606-1.706-.802C10.806 1.588 9.613 1.5 8 1.5s-2.806.088-3.704.288c-.88.196-1.381.478-1.706.802s-.606.826-.802 1.706C1.588 5.194 1.5 6.387 1.5 8M0 8c0-6.588 1.412-8 8-8s8 1.412 8 8-1.412 8-8 8-8-1.412-8-8m8 3a3 3 0 1 0 0-6 3 3 0 0 0 0 6"/></svg>"##,
        ),
        ICON_FILE_DIFF => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M9 10h6"/><path d="M12 13V7"/><path d="M9 17h6"/></svg>"##,
        ),
        ICON_SPARKLES => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/></svg>"##,
        ),
        ICON_SEARCH => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m21 21-4.34-4.34"/><circle cx="11" cy="11" r="8"/></svg>"##,
        ),
        ICON_GLOBE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/></svg>"##,
        ),
        ICON_WRENCH => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z"/></svg>"##,
        ),
        ICON_SHIELD => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/></svg>"##,
        ),
        ICON_COMPASS => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><polygon points="16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76"/></svg>"##,
        ),
        ICON_SUN => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/></svg>"##,
        ),
        ICON_MOON => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/></svg>"##,
        ),
        ICON_PALETTE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="13.5" cy="6.5" r=".5" fill="#000"/><circle cx="17.5" cy="10.5" r=".5" fill="#000"/><circle cx="8.5" cy="7.5" r=".5" fill="#000"/><circle cx="6.5" cy="12.5" r=".5" fill="#000"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.926 0 1.648-.746 1.648-1.688 0-.437-.18-.835-.437-1.125-.29-.289-.438-.652-.438-1.125a1.64 1.64 0 0 1 1.668-1.668h1.996c3.051 0 5.555-2.503 5.555-5.554C21.965 6.012 17.461 2 12 2z"/></svg>"##,
        ),
        ICON_KEYBOARD => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="16" x="2" y="4" rx="2"/><path d="M6 8h.001"/><path d="M10 8h.001"/><path d="M14 8h.001"/><path d="M18 8h.001"/><path d="M8 12h.001"/><path d="M12 12h.001"/><path d="M16 12h.001"/><path d="M7 16h10"/></svg>"##,
        ),
        ICON_EXTERNAL_LINK => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/></svg>"##,
        ),
        ICON_SETTINGS => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/><circle cx="12" cy="12" r="3"/></svg>"##,
        ),
        ICON_SETTINGS_2 => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 7h-9"/><path d="M14 17H5"/><circle cx="17" cy="17" r="3"/><circle cx="7" cy="7" r="3"/></svg>"##,
        ),
        ICON_LOCK => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg>"##,
        ),
        ICON_X => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>"##,
        ),
        ICON_ALERT_CIRCLE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><line x1="12" x2="12" y1="8" y2="12"/><line x1="12" x2="12.01" y1="16" y2="16"/></svg>"##,
        ),
        ICON_LIST_CHECKS => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m3 17 2 2 4-4"/><path d="m3 7 2 2 4-4"/><path d="M13 6h8"/><path d="M13 12h8"/><path d="M13 18h8"/></svg>"##,
        ),
        ICON_PENCIL => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/></svg>"##,
        ),
        ICON_CORNER_UP_RIGHT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="15 14 20 9 15 4"/><path d="M4 20v-7a4 4 0 0 1 4-4h12"/></svg>"##,
        ),
        ICON_MESSAGE_SQUARE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/></svg>"##,
        ),
        ICON_BOT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 8V4H8"/><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2"/><path d="M20 14h2"/><path d="M15 13v2"/><path d="M9 13v2"/></svg>"##,
        ),
        ICON_SMARTPHONE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="14" height="20" x="5" y="2" rx="2" ry="2"/><path d="M12 18h.01"/></svg>"##,
        ),
        ICON_CALENDAR_CLOCK => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 7.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h3.5"/><path d="M16 2v4"/><path d="M8 2v4"/><path d="M3 10h5"/><path d="M17.5 17.5 16 16.3V14"/><circle cx="16" cy="16" r="6"/></svg>"##,
        ),
        ICON_SERVER => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="8" x="2" y="2" rx="2" ry="2"/><rect width="20" height="8" x="2" y="14" rx="2" ry="2"/><line x1="6" x2="6.01" y1="6" y2="6"/><line x1="6" x2="6.01" y1="18" y2="18"/></svg>"##,
        ),
        ICON_FLASK => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10 2v7.527a2 2 0 0 1-.211.896L4.72 20.55a1 1 0 0 0 .9 1.45h12.76a1 1 0 0 0 .9-1.45l-5.069-10.127A2 2 0 0 1 14 9.527V2"/><path d="M8.5 2h7"/><path d="M7 16h10"/></svg>"##,
        ),
        ICON_INFO => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/></svg>"##,
        ),
        ICON_ARCHIVE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/></svg>"##,
        ),
        ICON_ROTATE_CCW => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/></svg>"##,
        ),
        ICON_CIRCLE_HELP => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/></svg>"##,
        ),
        ICON_MINUS => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14"/></svg>"##,
        ),
        ICON_MAXIMIZE => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/></svg>"##,
        ),
        ICON_SNAPSHOT => Some(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3H6a3 3 0 0 0-3 3v2M16 3h2a3 3 0 0 1 3 3v2M21 16v2a3 3 0 0 1-3 3h-2M8 21H6a3 3 0 0 1-3-3v-2"/><rect width="10" height="8" x="7" y="8" rx="2"/><circle cx="12" cy="12" r="1.5"/></svg>"##,
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_embedded_icons_load_valid_svg() {
        let assets = SailAssets;
        let listed = assets.list("icons").expect("list icons");
        assert_eq!(listed.len(), ALL_ICON_PATHS.len());
        for path in ALL_ICON_PATHS {
            let bytes = assets
                .load(path)
                .expect("load ok")
                .unwrap_or_else(|| panic!("missing icon {path}"));
            let text = std::str::from_utf8(&bytes).expect("utf-8 svg");
            assert!(text.starts_with("<svg ") && text.ends_with("</svg>"));
        }
    }
}
