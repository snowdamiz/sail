//! Sail visual theme tokens matching `apps/web/src/index.css` for dark and light modes.

use serde::{Deserialize, Serialize};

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
    pub fg_secondary: u32,
    pub fg_muted: u32,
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
    bg_popover: 0x141416,
    bg_elevated: 0x171719,
    bg_message_user: 0x1d1d1d,
    bg_code: 0x121214,
    bg_code_header: 0x121214,
    bg_row_selected: 0x141416,
    bg_row_hover: 0x17171a,
    bg_chip: 0x1a1a1d,
    bg_button_muted: 0x222226,
    bg_selection: 0x1e3a5f,

    border_sidebar: 0x18181b,
    border_card: 0x1f1f22,
    border_row_selected: 0x141416,
    border_subtle: 0x1c1c1f,
    border_input: 0x27272a,
    border_strong: 0x3f3f46,

    fg_primary: 0xf5f5f5,
    fg_secondary: 0xd4d4d4,
    fg_muted: 0xa3a3a3,
    fg_secondary_label: 0x8f8f8f,

    primary: 0x4668f6,
    primary_fg: 0xffffff,
    accent_ring: 0x6085ff,

    info_bg: 0x101c31,
    info_border: 0x1e3a5f,
    info_fg: 0x60a5fa,

    success_bg: 0x0d2219,
    success_border: 0x1a4d38,
    success_fg: 0x34d399,

    warning_bg: 0x241a0c,
    warning_border: 0x573f18,
    warning_fg: 0xfbbf24,

    error_bg: 0x261115,
    error_border: 0x5f202b,
    error_fg: 0xf87171,

    diff_add_bg: 0x0d2116,
    diff_add_fg: 0x4ade80,
    diff_del_bg: 0x271115,
    diff_del_fg: 0xf87171,
    diff_hunk_bg: 0x121b2b,
    diff_hunk_fg: 0x7dd3fc,

    syntax_keyword: 0xc084fc,
    syntax_string: 0x86efac,
    syntax_comment: 0x71717a,
    syntax_number: 0xfdba74,
    syntax_type: 0x67e8f9,
    syntax_function: 0x93c5fd,
};

/// Exact Sail Light theme tokens derived from `apps/web/src/index.css` `:root`.
pub const LIGHT_PALETTE: ThemePalette = ThemePalette {
    is_dark: false,

    bg_canvas: 0xfcfcfc,
    bg_sidebar: 0xfafafa,
    bg_card: 0xffffff,
    bg_popover: 0xffffff,
    bg_elevated: 0xf4f4f5,
    bg_message_user: 0xebebee,
    bg_code: 0xfafafa,
    bg_code_header: 0xfafafa,
    bg_row_selected: 0xffffff,
    bg_row_hover: 0xf4f4f5,
    bg_chip: 0xf4f4f5,
    bg_button_muted: 0xe4e4e7,
    bg_selection: 0xdbeafe,

    border_sidebar: 0xe4e4e7,
    border_card: 0xeaeaea,
    border_row_selected: 0xececee,
    border_subtle: 0xeeeef0,
    border_input: 0xe4e4e7,
    border_strong: 0xd4d4d8,

    fg_primary: 0x18181b,
    fg_secondary: 0x3f3f46,
    fg_muted: 0x71717a,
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

    syntax_keyword: 0x7e22ce,
    syntax_string: 0x15803d,
    syntax_comment: 0x71717a,
    syntax_number: 0xc2410c,
    syntax_type: 0x0e7490,
    syntax_function: 0x1d4ed8,
};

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
}
