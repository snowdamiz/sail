//! Sail visual theme tokens matching `apps/web/src/index.css` for dark and light modes,
//! plus deterministic project monogram identity matching `projectMonogram.ts` + `projectIdentity.ts`.

use serde::{Deserialize, Serialize};

fn lab_mix(foreground: [f64; 3], background: [f64; 3], foreground_weight: f64) -> gpui::Hsla {
    const SRGB_TO_XYZ: [[f64; 3]; 3] = [
        [0.436065674, 0.385147095, 0.143066406],
        [0.222488403, 0.716873169, 0.060607910],
        [0.013916016, 0.097076416, 0.714096069],
    ];
    const XYZ_TO_SRGB: [[f64; 3]; 3] = [
        [3.134112151374599, -1.6173924597114968, -0.4906334036481286],
        [-0.9787872938826594, 1.916279585479996, 0.033454713952008795],
        [0.07198304248352326, -0.2289858493321844, 1.4053851325241447],
    ];
    const D50: [f64; 3] = [0.9642, 1., 0.8251];
    let matrix = |m: [[f64; 3]; 3], v: [f64; 3]| {
        m.map(|row| row.iter().zip(v).map(|(a, b)| a * b).sum::<f64>())
    };
    let decode = |v: f64| {
        let magnitude = v.abs();
        (if magnitude <= 0.04045 {
            magnitude / 12.92
        } else {
            ((magnitude + 0.055) / 1.055).powf(2.4)
        })
        .copysign(v)
    };
    let encode = |v: f64| {
        let magnitude = v.abs();
        (if magnitude <= 0.0031308 {
            magnitude * 12.92
        } else {
            1.055 * magnitude.powf(1. / 2.4) - 0.055
        })
        .copysign(v)
    };
    let to_lab = |color: [f64; 3]| {
        let rgb = color.map(decode);
        let xyz = matrix(SRGB_TO_XYZ, rgb);
        let f = |value: f64| {
            if value <= (6_f64 / 29.).powi(3) {
                (841. / 108.) * value + 16. / 116.
            } else {
                value.cbrt()
            }
        };
        let [x, y, z] = std::array::from_fn(|i| f(xyz[i] / D50[i]));
        [116. * y - 16., 500. * (x - y), 200. * (y - z)]
    };
    let foreground = to_lab(foreground);
    let background = to_lab(background);
    let [l, a, b] = std::array::from_fn(|index| {
        foreground[index] * foreground_weight + background[index] * (1. - foreground_weight)
    });
    let y = (l + 16.) / 116.;
    let xyz = [y + a / 500., y, y - b / 200.];
    let xyz = std::array::from_fn(|i| {
        let v = xyz[i];
        D50[i]
            * (if v <= 6. / 29. {
                (108. / 841.) * (v - 16. / 116.)
            } else {
                v * v * v
            })
    });
    let [r, g, b] = matrix(XYZ_TO_SRGB, xyz).map(|v| encode(v) as f32);
    gpui::Rgba { r, g, b, a: 1. }.into()
}

fn srgb_components(color: u32) -> [f64; 3] {
    [16, 8, 0].map(|shift| ((color >> shift) & 255) as f64 / 255.)
}

// Pierre's line-number color is a 65% CSS Lab mix, not an integer sRGB swatch.
pub fn source_gutter_color(palette: ThemePalette) -> gpui::Hsla {
    lab_mix(
        srgb_components(if palette.is_dark { 0xfafafa } else { 0x0a0a0a }),
        srgb_components(palette.bg_canvas),
        0.65,
    )
}

fn oklch_srgb(l: f64, c: f64, h: f64) -> [f64; 3] {
    let a = c * h.to_radians().cos();
    let b = c * h.to_radians().sin();
    let ll = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let mm = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let ss = (l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    [
        4.0767416621 * ll - 3.3077115913 * mm + 0.2309699292 * ss,
        -1.2684380046 * ll + 2.6097574011 * mm - 0.3413193965 * ss,
        -0.0041960863 * ll - 0.7034186147 * mm + 1.7076147010 * ss,
    ]
    .map(|v| {
        let magnitude = v.abs();
        (if magnitude <= 0.0031308 {
            12.92 * magnitude
        } else {
            1.055 * magnitude.powf(1. / 2.4) - 0.055
        })
        .copysign(v)
    })
}

// Preserve the default Tailwind OKLCH token precision through display blending.
pub(crate) fn contrast_text_color(palette: ThemePalette, muted: bool) -> gpui::Hsla {
    let [l, c, h] = match (palette.is_dark, muted) {
        (true, false) => [0.97, 0., 0.],
        (true, true) => [0.708, 0., 0.],
        (false, false) => [0.21, 0.006, 285.885],
        (false, true) => [0.552, 0.016, 285.938],
    };
    let [r, g, b] = oklch_srgb(l, c, h).map(|v| v as f32);
    gpui::Rgba { r, g, b, a: 1. }.into()
}

pub(crate) fn added_diff_colors(palette: ThemePalette) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    // Emerald-500, passed through the two nested CSS mixes in StyledDiffCodeView.
    let green = oklch_srgb(0.696, 0.17, 162.48);
    let bg = srgb_components(palette.bg_canvas);
    let mix = |weight| std::array::from_fn(|i| bg[i] * (1. - weight) + green[i] * weight);
    let (gutter_weight, code_weight, gutter_lab, code_lab) = if palette.is_dark {
        (0.4, 0.3, 0.15, 0.2)
    } else {
        (0.65, 0.5, 0.09, 0.12)
    };
    let accent = gpui::rgb(0x07c480).into();
    (
        lab_mix(mix(gutter_weight), bg, gutter_lab),
        lab_mix(mix(code_weight), bg, code_lab),
        accent,
    )
}

pub(crate) fn selected_diff_colors(
    palette: ThemePalette,
) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    let blue = srgb_components(0x009fff);
    let bg = srgb_components(palette.bg_canvas);
    let (gutter_weight, code_weight, gutter_lab, code_lab, text_weight) = if palette.is_dark {
        (0.4, 0.3, 0.15, 0.2, 0.75)
    } else {
        (0.65, 0.5, 0.09, 0.12, 0.65)
    };
    let mix = |weight| std::array::from_fn(|i| bg[i] * (1. - weight) + blue[i] * weight);
    (
        lab_mix(mix(gutter_weight), bg, gutter_lab),
        lab_mix(mix(code_weight), bg, code_lab),
        lab_mix(
            blue,
            if palette.is_dark { [1.; 3] } else { [0.; 3] },
            text_weight,
        ),
        gpui::rgb(0x009fff).into(),
    )
}

pub(crate) fn diff_buffer_colors(palette: ThemePalette) -> (gpui::Hsla, gpui::Hsla) {
    let mixer = if palette.is_dark { [1.; 3] } else { [0.; 3] };
    let bg = srgb_components(palette.bg_canvas);
    // Pierre's context-gutter mix is 45% of a 7.5% dark context tint
    // (90% of 1.5% in light mode); the buffer stripe is an 8% Lab mix.
    let gutter = lab_mix(mixer, bg, if palette.is_dark { 0.03375 } else { 0.0135 });
    (gutter, lab_mix(mixer, bg, 0.08))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }

    pub fn from_window_appearance(appearance: gpui::WindowAppearance) -> Self {
        match appearance {
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => Self::Dark,
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => Self::Light,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    pub fn palette(self) -> ThemePalette {
        match self {
            Self::Dark => DARK_PALETTE,
            Self::Light => LIGHT_PALETTE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub is_dark: bool,

    pub bg_canvas: u32,
    pub bg_sidebar: u32,
    pub bg_card: u32,
    pub bg_popover: u32,
    pub bg_elevated: u32,
    pub bg_message_user: u32,
    pub bg_code: u32,
    pub bg_markdown_code: u32,
    pub bg_code_header: u32,
    pub bg_row_selected: u32,
    pub bg_row_hover: u32,
    pub bg_chip: u32,
    pub bg_button_muted: u32,
    pub bg_selection: u32,

    pub border_sidebar: u32,
    pub border_card: u32,
    pub border_row_selected: u32,
    pub border_subtle: u32,
    pub border_input: u32,
    pub border_strong: u32,

    pub fg_primary: u32,
    pub fg_prose: u32,
    pub fg_secondary: u32,
    pub fg_muted: u32,
    pub fg_sidebar_icon: u32,
    pub fg_secondary_label: u32,

    pub primary: u32,
    pub primary_fg: u32,
    pub accent_ring: u32,

    pub info_bg: u32,
    pub info_border: u32,
    pub info_fg: u32,

    pub success_bg: u32,
    pub success_border: u32,
    pub success_fg: u32,

    pub warning_bg: u32,
    pub warning_border: u32,
    pub warning_fg: u32,

    pub error_bg: u32,
    pub error_border: u32,
    pub error_fg: u32,

    pub diff_add_bg: u32,
    pub diff_add_fg: u32,
    pub diff_del_bg: u32,
    pub diff_del_fg: u32,
    pub diff_hunk_bg: u32,
    pub diff_hunk_fg: u32,

    pub syntax_keyword: u32,
    pub syntax_string: u32,
    pub syntax_comment: u32,
    pub syntax_number: u32,
    pub syntax_type: u32,
    pub syntax_function: u32,
}

/// Exact Sail Dark theme tokens derived from `apps/web/src/index.css` `@variant dark`
/// and `[data-app-sidebar]` dark surfaces.
pub const DARK_PALETTE: ThemePalette = ThemePalette {
    is_dark: true,

    bg_canvas: 0x000000,
    bg_sidebar: 0x000000,
    bg_card: 0x111111,
    bg_popover: 0x111111,
    bg_elevated: 0x111111,
    bg_message_user: 0x1e1e1e,
    bg_code: 0x0e0e0e,
    bg_markdown_code: 0x090909,
    bg_code_header: 0x0e0e0e,
    bg_row_selected: 0x121212,
    bg_row_hover: 0x141414,
    bg_chip: 0x111111,
    bg_button_muted: 0x1c1c1c,
    bg_selection: 0x1e3a5f,

    border_sidebar: 0x141414,
    border_card: 0x141414,
    border_row_selected: 0x121212,
    border_subtle: 0x131313,
    border_input: 0x313131,
    border_strong: 0x4a4a4a,

    fg_primary: 0xf5f5f5,
    fg_prose: 0xe5e5e5,
    fg_secondary: 0xd4d4d4,
    fg_muted: 0xa1a1a1,
    fg_sidebar_icon: 0x8a8a8a,
    fg_secondary_label: 0x8f8f8f,

    primary: 0x346bf1,
    primary_fg: 0xffffff,
    accent_ring: 0x50a2ff,

    info_bg: 0x101c31,
    info_border: 0x1e3a5f,
    info_fg: 0x50a2ff,

    success_bg: 0x03281d,
    success_border: 0x008050,
    success_fg: 0x00d492,

    warning_bg: 0x241a0c,
    warning_border: 0x573f18,
    warning_fg: 0xffb900,

    error_bg: 0x261115,
    error_border: 0x5f202b,
    error_fg: 0xff6467,

    diff_add_bg: 0x0d2116,
    diff_add_fg: 0x4ade80,
    diff_del_bg: 0x271115,
    diff_del_fg: 0xf87171,
    diff_hunk_bg: 0x121b2b,
    diff_hunk_fg: 0x7dd3fc,

    // Exact Electron `pierre-dark` (`@pierre/diffs`) syntax tokens.
    syntax_keyword: 0xff678d,
    syntax_string: 0x5ecc71,
    syntax_comment: 0x737373,
    syntax_number: 0x68cdf2,
    syntax_type: 0xd568ea,
    syntax_function: 0x9d6afb,
};

/// Exact Sail Light theme tokens derived from `apps/web/src/index.css` `:root`.
pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    is_dark: false,

    bg_canvas: 0xfcfcfc,
    bg_sidebar: 0xf9f9f9,
    bg_card: 0xfefefe,
    bg_popover: 0xffffff,
    bg_elevated: 0xf4f4f5,
    bg_message_user: 0xebebed,
    bg_code: 0xfafafa,
    bg_markdown_code: 0xfafafa,
    bg_code_header: 0xfafafa,
    bg_row_selected: 0xffffff,
    bg_row_hover: 0xf4f4f5,
    bg_chip: 0xe9e9ec,
    bg_button_muted: 0xe3e3e6,
    bg_selection: 0xdbeafe,

    border_sidebar: 0xe4e4e7,
    border_card: 0xeaeaea,
    border_row_selected: 0xeeeef1,
    border_subtle: 0xebebed,
    border_input: 0xe4e4e7,
    border_strong: 0xd4d4d8,

    fg_primary: 0x18181b,
    fg_prose: 0x2c2c30,
    fg_secondary: 0x3f3f46,
    fg_muted: 0x71717a,
    fg_sidebar_icon: 0x85858d,
    fg_secondary_label: 0x71717a,

    primary: 0x2d51e0,
    primary_fg: 0xffffff,
    accent_ring: 0x2d51e0,

    info_bg: 0xeff6ff,
    info_border: 0xbfdbfe,
    info_fg: 0x1d4ed8,

    success_bg: 0xecfdf5,
    success_border: 0xa7f3d0,
    success_fg: 0x047857,

    warning_bg: 0xfffbeb,
    warning_border: 0xfde68a,
    warning_fg: 0xb45309,

    error_bg: 0xfef2f2,
    error_border: 0xfecaca,
    error_fg: 0xb91c1c,

    diff_add_bg: 0xecfdf5,
    diff_add_fg: 0x15803d,
    diff_del_bg: 0xfef2f2,
    diff_del_fg: 0xb91c1c,
    diff_hunk_bg: 0xeff6ff,
    diff_hunk_fg: 0x1d4ed8,

    syntax_keyword: 0x693acf,
    syntax_string: 0x15803d,
    syntax_comment: 0x5c5c5c,
    syntax_number: 0x0b5267,
    syntax_type: 0x006781,
    syntax_function: 0x693acf,
};

/// 18 Tailwind project icon colors (`text-*-600` light, `text-*-400` dark) in the exact order
/// of `apps/web/src/projectIconColors.ts`.
const PROJECT_COLORS_LIGHT: [u32; 18] = [
    0x4b5563, // gray-600
    0xdc2626, // red-600
    0xea580c, // orange-600
    0xd97706, // amber-600
    0xca8a04, // yellow-600
    0x65a30d, // lime-600
    0x16a34a, // green-600
    0x059669, // emerald-600
    0x0d9488, // teal-600
    0x0891b2, // cyan-600
    0x0284c7, // sky-600
    0x2563eb, // blue-600
    0x4f46e5, // indigo-600
    0x7c3aed, // violet-600
    0x9333ea, // purple-600
    0xc026d3, // fuchsia-600
    0xdb2777, // pink-600
    0xe11d48, // rose-600
];

const PROJECT_COLORS_DARK: [u32; 18] = [
    0x9ca3af, // gray-400
    0xf87171, // red-400
    0xfb923c, // orange-400
    0xfbbf24, // amber-400
    0xfacc15, // yellow-400
    0xa3e635, // lime-400
    0x4ade80, // green-400
    0x34d399, // emerald-400
    0x2dd4bf, // teal-400
    0x22d3ee, // cyan-400
    0x38bdf8, // sky-400
    0x60a5fa, // blue-400
    0x818cf8, // indigo-400
    0xa78bfa, // violet-400
    0xc084fc, // purple-400
    0xe879f9, // fuchsia-400
    0xf472b6, // pink-400
    0xfb7185, // rose-400
];

fn blend_rgb(fg: u32, bg: u32, fg_percent: u32) -> u32 {
    let bg_percent = 100 - fg_percent;
    let r = (((fg >> 16) & 0xff) * fg_percent + ((bg >> 16) & 0xff) * bg_percent) / 100;
    let g = (((fg >> 8) & 0xff) * fg_percent + ((bg >> 8) & 0xff) * bg_percent) / 100;
    let b = ((fg & 0xff) * fg_percent + (bg & 0xff) * bg_percent) / 100;
    (r << 16) | (g << 8) | b
}

/// Derives the exact project monogram text + (fg, bg) colors matching `projectMonogram.ts`
/// and `deriveProjectIdentity` in `apps/web/src/projectIdentity.ts`.
pub fn project_monogram_identity(
    project_name: &str,
    surface_bg: u32,
    is_dark: bool,
) -> (String, u32, u32) {
    let trimmed = project_name.trim();
    let seed = if trimmed.is_empty() {
        "project".to_owned()
    } else {
        trimmed.to_lowercase()
    };
    let mut index: usize = 0;
    for ch in seed.chars() {
        index = (index * 31 + ch as usize) % PROJECT_COLORS_LIGHT.len();
    }
    let fg = if is_dark {
        PROJECT_COLORS_DARK[index]
    } else {
        PROJECT_COLORS_LIGHT[index]
    };
    let bg = blend_rgb(fg, surface_bg, 14);

    // Split into alphanumeric words mirroring `projectMonogram.ts`.
    let words: Vec<String> = trimmed
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let monogram = if let Some(first_word) = words.first() {
        let chars: Vec<char> = first_word.chars().collect();
        let first = chars[0];
        let second = chars
            .iter()
            .skip(1)
            .copied()
            .find(|c| c.is_numeric())
            .or_else(|| {
                if words.len() > 1 {
                    words.last().and_then(|w| w.chars().next())
                } else {
                    chars.last().copied()
                }
            })
            .unwrap_or(first);
        format!("{first}{second}").to_uppercase()
    } else {
        "PR".to_owned()
    };

    (monogram, fg, bg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_roundtrip_and_distinct_palettes() {
        assert_eq!(ThemeMode::parse("dark"), Some(ThemeMode::Dark));
        assert_eq!(ThemeMode::parse("LIGHT"), Some(ThemeMode::Light));
        assert_eq!(ThemeMode::parse("unknown"), None);
        assert_eq!(ThemeMode::Dark.toggle(), ThemeMode::Light);
        assert_eq!(ThemeMode::Light.toggle(), ThemeMode::Dark);
        assert_eq!(
            ThemeMode::from_window_appearance(gpui::WindowAppearance::Light),
            ThemeMode::Light
        );
        assert_eq!(
            ThemeMode::from_window_appearance(gpui::WindowAppearance::Dark),
            ThemeMode::Dark
        );
        assert_ne!(
            ThemeMode::Dark.palette().bg_canvas,
            ThemeMode::Light.palette().bg_canvas
        );
        assert_ne!(
            ThemeMode::Dark.palette().fg_primary,
            ThemeMode::Light.palette().fg_primary
        );
    }

    #[test]
    fn sail_demo_monogram_matches_incumbent_identity() {
        let (mono, fg, _bg) = project_monogram_identity("Sail Demo", 0xffffff, false);
        assert_eq!(mono, "SD");
        assert_eq!(fg, 0x0d9488); // teal-600
    }
}
