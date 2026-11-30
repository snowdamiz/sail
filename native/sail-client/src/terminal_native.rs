use std::ffi::c_void;
use std::ptr::NonNull;

use crate::terminal::{Grid, MAX_HISTORY_BYTES, OutputUpdate};

const REVISION: &str = include_str!("../../libghostty-vt/VERSION");
const OUT_OF_SPACE: i32 = -3;
const NO_VALUE: i32 = -4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalTheme {
    pub foreground: u32,
    pub background: u32,
    pub cursor: u32,
    pub palette: [u32; 16],
}

impl TerminalTheme {
    pub const DARK_PALETTE: [u32; 16] = [
        0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, 0x666666,
        0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xe5e5e5,
    ];

    pub const LIGHT_PALETTE: [u32; 16] = [
        0x000000, 0xcd3131, 0x107c10, 0x949800, 0x0451a5, 0xbc05bc, 0x0598bc, 0x555555, 0x666666,
        0xcd3131, 0x14ce14, 0xb5ba00, 0x0451a5, 0xbc05bc, 0x0598bc, 0xa5a5a5,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellWidth {
    Narrow,
    Wide,
    SpacerTail,
    SpacerHead,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCell {
    pub text: String,
    pub foreground: u32,
    pub background: u32,
    pub width: CellWidth,
    pub bold: bool,
    pub italic: bool,
    pub invisible: bool,
    pub strikethrough: bool,
    pub overline: bool,
    pub underline: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRow {
    pub cells: Vec<TerminalCell>,
    pub wraps_to_next: bool,
    pub is_wrap_continuation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorStyle {
    Bar,
    Block,
    Underline,
    HollowBlock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalCursor {
    pub col: u16,
    pub row: u16,
    pub color: u32,
    pub visible: bool,
    pub blinking: bool,
    pub style: CursorStyle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSnapshot {
    pub grid: Grid,
    pub foreground: u32,
    pub background: u32,
    pub cursor: Option<TerminalCursor>,
    pub rows: Vec<TerminalRow>,
    pub dirty_rows: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalError {
    operation: &'static str,
    code: i32,
}

impl std::fmt::Display for TerminalError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Ghostty {} failed ({})",
            self.operation, self.code
        )
    }
}

impl std::error::Error for TerminalError {}

fn checked(operation: &'static str, code: i32) -> Result<(), TerminalError> {
    if code == 0 {
        Ok(())
    } else {
        Err(TerminalError { operation, code })
    }
}

fn invalid(operation: &'static str) -> TerminalError {
    TerminalError {
        operation,
        code: -2,
    }
}

include!(concat!(env!("OUT_DIR"), "/terminal_keys.rs"));

impl TerminalKey {
    pub fn from_w3c_event(code: &str, key: &str) -> Self {
        if code.starts_with("Numpad") {
            let navigation = match key {
                "ArrowDown" => Some(Self::NumpadDown),
                "ArrowLeft" => Some(Self::NumpadLeft),
                "ArrowRight" => Some(Self::NumpadRight),
                "ArrowUp" => Some(Self::NumpadUp),
                "Clear" => Some(Self::NumpadBegin),
                "Delete" => Some(Self::NumpadDelete),
                "End" => Some(Self::NumpadEnd),
                "Home" => Some(Self::NumpadHome),
                "Insert" => Some(Self::NumpadInsert),
                "PageDown" => Some(Self::NumpadPageDown),
                "PageUp" => Some(Self::NumpadPageUp),
                _ => None,
            };
            if let Some(navigation) = navigation {
                return navigation;
            }
        }
        Self::from_w3c_code(code)
            .filter(|key| *key != Self::Unidentified)
            .or_else(|| Self::from_w3c_code(key))
            .unwrap_or(Self::Unidentified)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum TerminalKeyAction {
    Release = 0,
    Press = 1,
    Repeat = 2,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TerminalKeyModifiers(u16);

impl TerminalKeyModifiers {
    pub const SHIFT: Self = Self(1);
    pub const CONTROL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);
    pub const CAPS_LOCK: Self = Self(1 << 4);
    pub const NUM_LOCK: Self = Self(1 << 5);

    pub const fn from_bits(bits: u16) -> Option<Self> {
        if bits & !0x3ff == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TerminalKeyInput<'a> {
    pub key: TerminalKey,
    pub action: TerminalKeyAction,
    pub modifiers: TerminalKeyModifiers,
    pub consumed_modifiers: TerminalKeyModifiers,
    pub composing: bool,
    pub unshifted: Option<char>,
    pub text: &'a str,
}

/// Platform-neutral keyboard event before Ghostty normalization. The platform
/// can supply an unshifted layout character without guessing international keys.
#[derive(Clone, Copy, Debug)]
pub struct TerminalKeyboardEvent<'a> {
    pub code: &'a str,
    pub key: &'a str,
    pub action: TerminalKeyAction,
    pub modifiers: TerminalKeyModifiers,
    pub composing: bool,
    pub layout_character: Option<char>,
    pub macos: bool,
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

fn unshifted_key(character: char) -> Option<char> {
    if character.is_ascii_uppercase() {
        return Some(character.to_ascii_lowercase());
    }
    let shifted = "~!@#$%^&*()_+{}|:\"<>?";
    let unshifted = "`1234567890-=[]\\;',./";
    if let Some(index) = shifted.chars().position(|ch| ch == character) {
        return unshifted.chars().nth(index);
    }
    let mut lowercase = character.to_lowercase();
    let first = lowercase.next()?;
    (first != character && lowercase.next().is_none()).then_some(first)
}

impl<'a> TerminalKeyboardEvent<'a> {
    pub fn normalized(self) -> TerminalKeyInput<'a> {
        let character = single_char(self.key);
        let ctrl = self.modifiers.contains(TerminalKeyModifiers::CONTROL);
        let meta = self.modifiers.contains(TerminalKeyModifiers::SUPER);
        let alt = self.modifiers.contains(TerminalKeyModifiers::ALT);
        let shift = self.modifiers.contains(TerminalKeyModifiers::SHIFT);
        let consumed = if ctrl || meta || character.is_none() || (alt && !self.macos) {
            TerminalKeyModifiers::default()
        } else {
            TerminalKeyModifiers::from_bits(u16::from(shift) | (u16::from(alt) << 2)).unwrap()
        };
        let unshifted = character.and_then(|ch| {
            self.layout_character.or_else(|| {
                if ch.is_ascii_uppercase() {
                    Some(ch.to_ascii_lowercase())
                } else if shift {
                    unshifted_key(ch)
                } else {
                    Some(ch)
                }
            })
        });
        TerminalKeyInput {
            key: TerminalKey::from_w3c_event(self.code, self.key),
            action: self.action,
            modifiers: self.modifiers,
            consumed_modifiers: consumed,
            composing: self.composing,
            unshifted,
            text: if self.key.encode_utf16().count() == 1 {
                self.key
            } else {
                ""
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TerminalPoint {
    pub x: u16,
    pub y: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub struct TerminalSelection {
    pub start: TerminalPoint,
    pub end: TerminalPoint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalPointSpace {
    Viewport,
    Screen,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub struct TerminalScrollbar {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalInputModes {
    pub bracketed_paste: bool,
    pub focus_reporting: bool,
    pub application_keypad: bool,
    pub kitty_keyboard_flags: u8,
}

#[repr(C)]
struct RawKeyInput {
    key: u32,
    action: u32,
    unshifted: u32,
    mods: u16,
    consumed_mods: u16,
    composing: u8,
}

#[repr(C)]
#[derive(Default)]
struct RawFrame {
    cols: u16,
    rows: u16,
    cursor_x: u16,
    cursor_y: u16,
    foreground: u32,
    background: u32,
    cursor: u32,
    cursor_style: u32,
    flags: u32,
    dirty: u32,
}

#[repr(C)]
#[derive(Default)]
struct RawCell {
    foreground: u32,
    background: u32,
    wide: u32,
    flags: u32,
}

unsafe extern "C" {
    fn sail_ghostty_new(
        cols: u16,
        rows: u16,
        revision: *const u8,
        revision_len: usize,
        out: *mut *mut c_void,
    ) -> i32;
    fn sail_ghostty_free(engine: *mut c_void);
    fn sail_ghostty_theme(
        engine: *mut c_void,
        fg: u32,
        bg: u32,
        cursor: u32,
        palette: *const u32,
    ) -> i32;
    fn sail_ghostty_write(engine: *mut c_void, data: *const u8, len: usize);
    fn sail_ghostty_reset(engine: *mut c_void) -> i32;
    fn sail_ghostty_resize(
        engine: *mut c_void,
        cols: u16,
        rows: u16,
        width: u32,
        height: u32,
    ) -> i32;
    fn sail_ghostty_input_modes(engine: *mut c_void) -> u32;
    fn sail_ghostty_encode_key(
        engine: *mut c_void,
        input: *const RawKeyInput,
        text: *const u8,
        text_len: usize,
        output: *mut u8,
        capacity: usize,
        written: *mut usize,
    ) -> i32;
    fn sail_ghostty_encode_paste(
        engine: *mut c_void,
        text: *mut u8,
        text_len: usize,
        output: *mut u8,
        capacity: usize,
        written: *mut usize,
    ) -> i32;
    fn sail_ghostty_encode_focus(
        engine: *mut c_void,
        focused: bool,
        output: *mut u8,
        capacity: usize,
        written: *mut usize,
    ) -> i32;
    fn sail_ghostty_scroll(engine: *mut c_void, delta: i32);
    fn sail_ghostty_scroll_to_bottom(engine: *mut c_void);
    fn sail_ghostty_scrollbar(engine: *mut c_void, values: *mut u64) -> i32;
    fn sail_ghostty_viewport_active(engine: *mut c_void, active: *mut bool) -> i32;
    fn sail_ghostty_viewport_to_screen(
        engine: *mut c_void,
        col: u16,
        row: u32,
        values: *mut u32,
    ) -> i32;
    fn sail_ghostty_set_selection(
        engine: *mut c_void,
        tag: u32,
        start_col: u16,
        start_row: u32,
        end_col: u16,
        end_row: u32,
    ) -> i32;
    fn sail_ghostty_select_at(engine: *mut c_void, col: u16, row: u32, line: bool) -> i32;
    fn sail_ghostty_select_all(engine: *mut c_void) -> i32;
    fn sail_ghostty_clear_selection(engine: *mut c_void) -> i32;
    fn sail_ghostty_selection_range(engine: *mut c_void, values: *mut u32) -> i32;
    fn sail_ghostty_selection_text(
        engine: *mut c_void,
        output: *mut u8,
        capacity: usize,
        written: *mut usize,
    ) -> i32;
    fn sail_ghostty_snapshot_begin(engine: *mut c_void, frame: *mut RawFrame) -> i32;
    fn sail_ghostty_row_next(engine: *mut c_void, flags: *mut u32) -> i32;
    fn sail_ghostty_cell_next(engine: *mut c_void) -> bool;
    fn sail_ghostty_cell_read(
        engine: *mut c_void,
        out: *mut RawCell,
        text: *mut u8,
        capacity: usize,
        length: *mut usize,
    ) -> i32;
    fn sail_ghostty_snapshot_end(engine: *mut c_void) -> i32;
}

pub struct NativeTerminal {
    engine: NonNull<c_void>,
    snapshot: Option<TerminalSnapshot>,
    scratch: Vec<u8>,
}

impl NativeTerminal {
    pub fn new(grid: Grid, theme: TerminalTheme) -> Result<Self, TerminalError> {
        let revision = REVISION.trim().as_bytes();
        let mut engine = std::ptr::null_mut();
        // The bridge owns the pinned Ghostty ABI and returns an opaque allocation.
        checked("new", unsafe {
            sail_ghostty_new(
                grid.cols(),
                grid.rows(),
                revision.as_ptr(),
                revision.len(),
                &mut engine,
            )
        })?;
        let mut terminal = Self {
            engine: NonNull::new(engine).ok_or_else(|| invalid("new handle"))?,
            snapshot: None,
            scratch: vec![0; 32],
        };
        terminal.set_theme(theme)?;
        Ok(terminal)
    }

    pub fn set_theme(&mut self, theme: TerminalTheme) -> Result<(), TerminalError> {
        checked("theme", unsafe {
            sail_ghostty_theme(
                self.engine.as_ptr(),
                theme.foreground,
                theme.background,
                theme.cursor,
                theme.palette.as_ptr(),
            )
        })
    }

    pub fn resize(
        &mut self,
        grid: Grid,
        cell_width_px: u32,
        cell_height_px: u32,
    ) -> Result<(), TerminalError> {
        checked("resize", unsafe {
            sail_ghostty_resize(
                self.engine.as_ptr(),
                grid.cols(),
                grid.rows(),
                cell_width_px,
                cell_height_px,
            )
        })
    }

    pub fn scroll(&mut self, delta: i32) {
        unsafe { sail_ghostty_scroll(self.engine.as_ptr(), delta) };
    }

    pub fn scroll_to_bottom(&mut self) {
        unsafe { sail_ghostty_scroll_to_bottom(self.engine.as_ptr()) };
    }

    pub fn viewport_active(&self) -> Result<bool, TerminalError> {
        let mut active = false;
        checked("viewport active", unsafe {
            sail_ghostty_viewport_active(self.engine.as_ptr(), &mut active)
        })?;
        Ok(active)
    }

    pub fn scrollbar(&self) -> Result<TerminalScrollbar, TerminalError> {
        let mut values = [0_u64; 3];
        checked("scrollbar", unsafe {
            sail_ghostty_scrollbar(self.engine.as_ptr(), values.as_mut_ptr())
        })?;
        Ok(TerminalScrollbar {
            total: values[0],
            offset: values[1],
            len: values[2],
        })
    }

    pub fn viewport_to_screen(&self, at: TerminalPoint) -> Result<TerminalPoint, TerminalError> {
        let mut values = [0_u32; 2];
        checked("viewport point", unsafe {
            sail_ghostty_viewport_to_screen(self.engine.as_ptr(), at.x, at.y, values.as_mut_ptr())
        })?;
        Ok(TerminalPoint {
            x: u16::try_from(values[0]).map_err(|_| invalid("screen column"))?,
            y: values[1],
        })
    }

    pub fn set_selection(
        &mut self,
        space: TerminalPointSpace,
        start: TerminalPoint,
        end: TerminalPoint,
    ) -> Result<(), TerminalError> {
        let tag = match space {
            TerminalPointSpace::Viewport => 1,
            TerminalPointSpace::Screen => 2,
        };
        checked("set selection", unsafe {
            sail_ghostty_set_selection(self.engine.as_ptr(), tag, start.x, start.y, end.x, end.y)
        })
    }

    pub fn select_word(&mut self, at: TerminalPoint) -> Result<bool, TerminalError> {
        self.select_at(at, false)
    }

    pub fn select_line(&mut self, at: TerminalPoint) -> Result<bool, TerminalError> {
        self.select_at(at, true)
    }

    fn select_at(&mut self, at: TerminalPoint, line: bool) -> Result<bool, TerminalError> {
        let result = unsafe { sail_ghostty_select_at(self.engine.as_ptr(), at.x, at.y, line) };
        if result == NO_VALUE {
            return Ok(false);
        }
        checked("select at", result)?;
        Ok(true)
    }

    pub fn select_all(&mut self) -> Result<bool, TerminalError> {
        let result = unsafe { sail_ghostty_select_all(self.engine.as_ptr()) };
        if result == NO_VALUE {
            return Ok(false);
        }
        checked("select all", result)?;
        Ok(true)
    }

    pub fn clear_selection(&mut self) -> Result<(), TerminalError> {
        checked("clear selection", unsafe {
            sail_ghostty_clear_selection(self.engine.as_ptr())
        })
    }

    pub fn selection_range(&self) -> Result<Option<TerminalSelection>, TerminalError> {
        let mut values = [0_u32; 4];
        let result =
            unsafe { sail_ghostty_selection_range(self.engine.as_ptr(), values.as_mut_ptr()) };
        if result == NO_VALUE {
            return Ok(None);
        }
        checked("selection range", result)?;
        let point = |col, row| -> Result<TerminalPoint, TerminalError> {
            Ok(TerminalPoint {
                x: u16::try_from(col).map_err(|_| invalid("selection column"))?,
                y: row,
            })
        };
        Ok(Some(TerminalSelection {
            start: point(values[0], values[1])?,
            end: point(values[2], values[3])?,
        }))
    }

    pub fn selection_text(&self) -> Result<String, TerminalError> {
        let mut capacity = 0;
        let engine = self.engine.as_ptr();
        let result =
            unsafe { sail_ghostty_selection_text(engine, std::ptr::null_mut(), 0, &mut capacity) };
        if result == NO_VALUE || (result == 0 && capacity == 0) {
            return Ok(String::new());
        }
        if result != OUT_OF_SPACE {
            checked("selection size", result)?;
            return Err(invalid("selection size"));
        }
        let mut output = Vec::new();
        output
            .try_reserve_exact(capacity)
            .map_err(|_| invalid("selection allocation"))?;
        output.resize(capacity, 0);
        let mut written = 0;
        checked("selection text", unsafe {
            sail_ghostty_selection_text(engine, output.as_mut_ptr(), output.len(), &mut written)
        })?;
        Ok(String::from_utf8_lossy(
            output
                .get(..written)
                .ok_or_else(|| invalid("selection length"))?,
        )
        .into_owned())
    }

    pub fn input_modes(&self) -> TerminalInputModes {
        let modes = unsafe { sail_ghostty_input_modes(self.engine.as_ptr()) };
        TerminalInputModes {
            bracketed_paste: modes & 1 != 0,
            focus_reporting: modes & 2 != 0,
            application_keypad: modes & 4 != 0,
            kitty_keyboard_flags: (modes >> 8) as u8,
        }
    }

    /// Encode one local key event using the current terminal modes. The result is
    /// data only; the caller owns any eventual terminal input transport.
    pub fn encode_key(&mut self, input: TerminalKeyInput<'_>) -> Result<String, TerminalError> {
        if input
            .text
            .chars()
            .any(|ch| matches!(ch, '\u{0}'..='\u{1f}' | '\u{7f}' | '\u{f700}'..='\u{f8ff}'))
        {
            return Err(invalid("key text"));
        }
        let raw = RawKeyInput {
            key: input.key as u32,
            action: input.action as u32,
            unshifted: input.unshifted.map_or(0, u32::from),
            mods: input.modifiers.0,
            consumed_mods: input.consumed_modifiers.0,
            composing: u8::from(input.composing),
        };
        let text = input.text.as_bytes();
        let pointer = if text.is_empty() {
            std::ptr::null()
        } else {
            text.as_ptr()
        };
        let engine = self.engine.as_ptr();
        let mut capacity = 0;
        let result = unsafe {
            sail_ghostty_encode_key(
                engine,
                &raw,
                pointer,
                text.len(),
                std::ptr::null_mut(),
                0,
                &mut capacity,
            )
        };
        if result == 0 && capacity == 0 {
            return Ok(String::new());
        }
        if result != OUT_OF_SPACE {
            checked("key size", result)?;
            return Err(invalid("key size"));
        }
        let mut output = Vec::new();
        output
            .try_reserve_exact(capacity)
            .map_err(|_| invalid("key allocation"))?;
        output.resize(capacity, 0);
        let mut written = 0;
        checked("key encode", unsafe {
            sail_ghostty_encode_key(
                engine,
                &raw,
                pointer,
                text.len(),
                output.as_mut_ptr(),
                output.len(),
                &mut written,
            )
        })?;
        let output =
            String::from_utf8_lossy(output.get(..written).ok_or_else(|| invalid("key length"))?)
                .into_owned();
        let modes = self.input_modes();
        if modes.application_keypad
            && modes.kitty_keyboard_flags == 0
            && let Some(modifier) = output
                .strip_prefix("\x1b[13;")
                .and_then(|s| s.strip_suffix('~'))
            && !modifier.is_empty()
            && modifier.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Ok(format!("\x1b[1;{modifier}R"));
        }
        Ok(output)
    }

    /// Prepare a local paste with Ghostty's own sanitization and bracketed-paste handling.
    pub fn encode_paste(&mut self, text: &str) -> Result<String, TerminalError> {
        if text.is_empty() {
            return Ok(String::new());
        }
        let mut input = text.as_bytes().to_vec();
        let capacity = input
            .len()
            .checked_add(12)
            .ok_or_else(|| invalid("paste length"))?;
        let mut output = Vec::new();
        output
            .try_reserve_exact(capacity)
            .map_err(|_| invalid("paste allocation"))?;
        output.resize(capacity, 0);
        let mut written = 0;
        checked("paste encode", unsafe {
            sail_ghostty_encode_paste(
                self.engine.as_ptr(),
                input.as_mut_ptr(),
                input.len(),
                output.as_mut_ptr(),
                output.len(),
                &mut written,
            )
        })?;
        Ok(String::from_utf8_lossy(
            output
                .get(..written)
                .ok_or_else(|| invalid("paste length"))?,
        )
        .into_owned())
    }

    pub fn encode_focus(&mut self, focused: bool) -> Result<String, TerminalError> {
        let mut output = [0_u8; 16];
        let mut written = 0;
        checked("focus encode", unsafe {
            sail_ghostty_encode_focus(
                self.engine.as_ptr(),
                focused,
                output.as_mut_ptr(),
                output.len(),
                &mut written,
            )
        })?;
        Ok(String::from_utf8_lossy(
            output
                .get(..written)
                .ok_or_else(|| invalid("focus length"))?,
        )
        .into_owned())
    }

    pub fn apply_output(&mut self, update: OutputUpdate) -> Result<(), TerminalError> {
        let data = match update {
            OutputUpdate::Reset(data) => {
                checked("reset", unsafe { sail_ghostty_reset(self.engine.as_ptr()) })?;
                self.snapshot = None;
                data
            }
            OutputUpdate::Append(data) => data,
            OutputUpdate::None => return Ok(()),
        };
        unsafe { sail_ghostty_write(self.engine.as_ptr(), data.as_ptr(), data.len()) };
        Ok(())
    }

    fn read_cell(&mut self) -> Result<TerminalCell, TerminalError> {
        let mut cell = RawCell::default();
        let mut length = 0;
        let mut result = unsafe {
            sail_ghostty_cell_read(
                self.engine.as_ptr(),
                &mut cell,
                self.scratch.as_mut_ptr(),
                self.scratch.len(),
                &mut length,
            )
        };
        if result == OUT_OF_SPACE {
            if length > MAX_HISTORY_BYTES || length <= self.scratch.len() {
                return Err(invalid("grapheme length"));
            }
            self.scratch.resize(length, 0);
            result = unsafe {
                sail_ghostty_cell_read(
                    self.engine.as_ptr(),
                    &mut cell,
                    self.scratch.as_mut_ptr(),
                    self.scratch.len(),
                    &mut length,
                )
            };
        }
        checked("cell", result)?;
        let text = self
            .scratch
            .get(..length)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or_else(|| invalid("grapheme UTF-8"))?
            .to_owned();
        let width = match cell.wide {
            0 => CellWidth::Narrow,
            1 => CellWidth::Wide,
            2 => CellWidth::SpacerTail,
            3 => CellWidth::SpacerHead,
            _ => return Err(invalid("cell width")),
        };
        let has = |bit: u32| cell.flags & (1 << bit) != 0;
        Ok(TerminalCell {
            text,
            foreground: cell.foreground,
            background: cell.background,
            width,
            bold: has(0),
            italic: has(1),
            invisible: has(2),
            strikethrough: has(3),
            overline: has(4),
            underline: has(5),
            selected: has(6),
        })
    }

    pub fn refresh(&mut self) -> Result<&TerminalSnapshot, TerminalError> {
        let mut frame = RawFrame::default();
        checked("snapshot", unsafe {
            sail_ghostty_snapshot_begin(self.engine.as_ptr(), &mut frame)
        })?;
        let grid = Grid::new(frame.cols, frame.rows).ok_or_else(|| invalid("snapshot grid"))?;
        let cursor = if frame.flags & 4 != 0 {
            Some(TerminalCursor {
                col: frame.cursor_x,
                row: frame.cursor_y,
                color: frame.cursor,
                visible: frame.flags & 1 != 0,
                blinking: frame.flags & 2 != 0,
                style: match frame.cursor_style {
                    0 => CursorStyle::Bar,
                    1 => CursorStyle::Block,
                    2 => CursorStyle::Underline,
                    3 => CursorStyle::HollowBlock,
                    _ => return Err(invalid("cursor style")),
                },
            })
        } else {
            None
        };
        let new_grid = self
            .snapshot
            .as_ref()
            .is_none_or(|snapshot| snapshot.grid != grid);
        let all_dirty = new_grid
            || frame.dirty == 2
            || self.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.foreground != frame.foreground || snapshot.background != frame.background
            });
        let mut changed = Vec::new();
        if all_dirty || frame.dirty != 0 {
            for row_index in 0..usize::from(frame.rows) {
                let mut flags = 0;
                checked("row", unsafe {
                    sail_ghostty_row_next(self.engine.as_ptr(), &mut flags)
                })?;
                if !all_dirty && flags & 1 == 0 {
                    continue;
                }
                let mut cells = Vec::with_capacity(usize::from(frame.cols));
                for _ in 0..frame.cols {
                    if !unsafe { sail_ghostty_cell_next(self.engine.as_ptr()) } {
                        return Err(invalid("cell count"));
                    }
                    cells.push(self.read_cell()?);
                }
                changed.push((
                    row_index,
                    TerminalRow {
                        cells,
                        wraps_to_next: flags & 2 != 0,
                        is_wrap_continuation: flags & 4 != 0,
                    },
                ));
            }
            checked("clear dirty state", unsafe {
                sail_ghostty_snapshot_end(self.engine.as_ptr())
            })?;
        }
        let dirty_rows = changed.iter().map(|(index, _)| *index).collect();
        if new_grid {
            self.snapshot = Some(TerminalSnapshot {
                grid,
                foreground: frame.foreground,
                background: frame.background,
                cursor,
                rows: changed.into_iter().map(|(_, row)| row).collect(),
                dirty_rows,
            });
        } else if let Some(snapshot) = self.snapshot.as_mut() {
            snapshot.foreground = frame.foreground;
            snapshot.background = frame.background;
            snapshot.cursor = cursor;
            snapshot.dirty_rows = dirty_rows;
            for (index, row) in changed {
                snapshot.rows[index] = row;
            }
        }
        self.snapshot
            .as_ref()
            .ok_or_else(|| invalid("snapshot missing"))
    }
}

impl Drop for NativeTerminal {
    fn drop(&mut self) {
        unsafe { sail_ghostty_free(self.engine.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(cols: u16, rows: u16) -> NativeTerminal {
        NativeTerminal::new(
            Grid::new(cols, rows).unwrap(),
            TerminalTheme {
                foreground: 0xeeeeee,
                background: 0x080808,
                cursor: 0xb4cbff,
                palette: TerminalTheme::DARK_PALETTE,
            },
        )
        .unwrap()
    }

    #[test]
    fn keyboard_normalization_preserves_layout_and_keypad_navigation() {
        let mut event = TerminalKeyboardEvent {
            code: "Digit1",
            key: "!",
            action: TerminalKeyAction::Press,
            modifiers: TerminalKeyModifiers::SHIFT,
            composing: false,
            layout_character: None,
            macos: true,
        };
        let shifted = event.normalized();
        assert_eq!(shifted.key, TerminalKey::Digit1);
        assert_eq!(shifted.unshifted, Some('1'));
        assert_eq!(shifted.consumed_modifiers, TerminalKeyModifiers::SHIFT);
        event.code = "KeyE";
        event.key = "É";
        event.layout_character = Some('é');
        assert_eq!(event.normalized().unshifted, Some('é'));
        event.modifiers = TerminalKeyModifiers::ALT;
        assert_eq!(
            event.normalized().consumed_modifiers,
            TerminalKeyModifiers::ALT
        );
        event.macos = false;
        assert_eq!(
            event.normalized().consumed_modifiers,
            TerminalKeyModifiers::default()
        );
        assert_eq!(
            TerminalKey::from_w3c_event("Numpad8", "ArrowUp"),
            TerminalKey::NumpadUp
        );
        assert_eq!(
            TerminalKey::from_w3c_event("", "Backspace"),
            TerminalKey::Backspace
        );
        assert_eq!(
            TerminalKey::from_raw(TerminalKey::F3 as u32),
            Some(TerminalKey::F3)
        );
        assert_eq!(TerminalKey::from_raw(u32::MAX), None);
    }

    #[test]
    fn keyboard_output_tracks_mode_changes_without_reusing_old_text() {
        let mut engine = engine(16, 4);
        let mut event = TerminalKeyboardEvent {
            code: "KeyA",
            key: "a",
            action: TerminalKeyAction::Press,
            modifiers: TerminalKeyModifiers::default(),
            composing: false,
            layout_character: None,
            macos: true,
        };
        assert_eq!(engine.encode_key(event.normalized()).unwrap(), "a");
        event.code = "ArrowUp";
        event.key = "ArrowUp";
        assert_eq!(engine.encode_key(event.normalized()).unwrap(), "\x1b[A");
        engine
            .apply_output(OutputUpdate::Append("\x1b[?1h".into()))
            .unwrap();
        assert_eq!(engine.encode_key(event.normalized()).unwrap(), "\x1bOA");
        event.code = "F3";
        event.key = "F3";
        event.modifiers = TerminalKeyModifiers::SHIFT;
        engine
            .apply_output(OutputUpdate::Append("\x1b[?66h".into()))
            .unwrap();
        assert_eq!(engine.encode_key(event.normalized()).unwrap(), "\x1b[1;2R");
        engine
            .apply_output(OutputUpdate::Reset(String::new()))
            .unwrap();
        assert!(!engine.input_modes().application_keypad);
        assert_eq!(engine.encode_key(event.normalized()).unwrap(), "\x1b[13;2~");
    }

    #[test]
    fn paste_and_focus_follow_terminal_modes_and_reset() {
        let mut engine = engine(16, 4);
        assert_eq!(
            engine.encode_paste("fixture data\nsecond line").unwrap(),
            "fixture data\rsecond line"
        );
        assert_eq!(engine.encode_paste("").unwrap(), "");
        assert_eq!(engine.encode_focus(true).unwrap(), "");
        engine
            .apply_output(OutputUpdate::Append("\x1b[?2004h\x1b[?1004h".into()))
            .unwrap();
        assert!(engine.input_modes().bracketed_paste);
        assert!(engine.input_modes().focus_reporting);
        assert_eq!(
            engine.encode_paste("fixture data\nsecond line").unwrap(),
            "\x1b[200~fixture data\nsecond line\x1b[201~"
        );
        assert_eq!(engine.encode_focus(true).unwrap(), "\x1b[I");
        assert_eq!(engine.encode_focus(false).unwrap(), "\x1b[O");
        engine
            .apply_output(OutputUpdate::Reset(String::new()))
            .unwrap();
        assert!(!engine.input_modes().bracketed_paste);
        assert!(!engine.input_modes().focus_reporting);
        assert_eq!(engine.encode_focus(false).unwrap(), "");
    }

    #[test]
    fn selection_copy_preserves_unicode_and_unwraps_soft_lines() {
        let mut engine = engine(12, 4);
        assert_eq!(engine.selection_range().unwrap(), None);
        assert_eq!(engine.selection_text().unwrap(), "");
        engine
            .apply_output(OutputUpdate::Append(
                "alpha beta\r\n界e\u{301} delta\r\n".into(),
            ))
            .unwrap();
        assert!(engine.select_word(TerminalPoint { x: 7, y: 0 }).unwrap());
        assert_eq!(engine.selection_text().unwrap(), "beta");
        assert!(engine.select_line(TerminalPoint { x: 2, y: 1 }).unwrap());
        assert_eq!(engine.selection_text().unwrap(), "界e\u{301} delta");
        engine.clear_selection().unwrap();
        engine
            .apply_output(OutputUpdate::Append(
                "soft-wrapped line with more text\r\nfinal line\r\n".into(),
            ))
            .unwrap();
        assert_eq!(
            engine.scrollbar().unwrap(),
            TerminalScrollbar {
                total: 7,
                offset: 3,
                len: 4
            }
        );
        engine.scroll(-2);
        assert!(!engine.viewport_active().unwrap());
        assert!(engine.select_line(TerminalPoint { x: 3, y: 1 }).unwrap());
        assert_eq!(
            engine.selection_text().unwrap(),
            "soft-wrapped line with more text"
        );
        let selection = engine.selection_range().unwrap();
        engine.scroll_to_bottom();
        assert!(engine.viewport_active().unwrap());
        assert_eq!(engine.selection_range().unwrap(), selection);
        assert_eq!(
            engine.selection_text().unwrap(),
            "soft-wrapped line with more text"
        );
        assert!(engine.select_all().unwrap());
        assert_eq!(
            engine.selection_text().unwrap(),
            "alpha beta\n界e\u{301} delta\nsoft-wrapped line with more text\nfinal line"
        );
        engine.clear_selection().unwrap();
        assert!(
            engine
                .refresh()
                .unwrap()
                .rows
                .iter()
                .all(|row| row.cells.iter().all(|cell| !cell.selected))
        );
    }

    #[test]
    fn reversed_screen_selection_and_invalid_points_leave_valid_selection_intact() {
        let mut engine = engine(12, 4);
        engine
            .apply_output(OutputUpdate::Append("alpha beta\r\nsecond row".into()))
            .unwrap();
        let start = TerminalPoint { x: 7, y: 1 };
        let end = TerminalPoint { x: 6, y: 0 };
        engine
            .set_selection(TerminalPointSpace::Screen, start, end)
            .unwrap();
        assert_eq!(
            engine.selection_range().unwrap(),
            Some(TerminalSelection { start, end })
        );
        assert_eq!(engine.selection_text().unwrap(), "beta\nsecond r");
        assert!(
            engine
                .set_selection(
                    TerminalPointSpace::Viewport,
                    TerminalPoint { x: 0, y: 50 },
                    end
                )
                .is_err()
        );
        assert_eq!(
            engine.selection_range().unwrap(),
            Some(TerminalSelection { start, end })
        );
        engine.clear_selection().unwrap();
        assert_eq!(engine.selection_range().unwrap(), None);
    }

    #[test]
    fn native_engine_preserves_rows_styles_unicode_and_incremental_updates() {
        let mut engine = engine(16, 4);
        engine
            .apply_output(OutputUpdate::Append(
                "abc\r\n\x1b[31;1mred\x1b[0m 界e\u{301}\r\n".into(),
            ))
            .unwrap();
        let first = engine.refresh().unwrap();
        assert_eq!(first.rows[0].cells[0].text, "a");
        let row = &first.rows[1];
        assert_eq!(row.cells[0].text, "r");
        assert_eq!(row.cells[0].foreground, 0xcd3131);
        assert!(row.cells[0].bold);
        assert_eq!(row.cells[4].text, "界");
        assert_eq!(row.cells[4].width, CellWidth::Wide);
        assert_eq!(row.cells[5].width, CellWidth::SpacerTail);
        assert_eq!(row.cells[6].text, "e\u{301}");
        assert_eq!(first.dirty_rows, vec![0, 1, 2, 3]);
        assert!(engine.refresh().unwrap().dirty_rows.is_empty());
        engine
            .apply_output(OutputUpdate::Append("next".into()))
            .unwrap();
        let second = engine.refresh().unwrap();
        assert_eq!(second.rows[2].cells[0].text, "n");
        assert_eq!(second.rows[1].cells[0].foreground, 0xcd3131);
        assert_eq!(second.dirty_rows, vec![2]);
    }

    #[test]
    fn reset_resize_and_cursor_use_the_engine_state() {
        let mut engine = engine(8, 3);
        engine
            .apply_output(OutputUpdate::Append("abcdefghijk".into()))
            .unwrap();
        let initial = engine.refresh().unwrap();
        assert!(initial.rows[0].wraps_to_next);
        assert!(initial.rows[1].is_wrap_continuation);
        engine.resize(Grid::new(12, 4).unwrap(), 8, 16).unwrap();
        let resized = engine.refresh().unwrap();
        assert_eq!(resized.rows.len(), 4);
        assert_eq!(resized.rows[0].cells.len(), 12);
        engine
            .apply_output(OutputUpdate::Reset("\x1b[2 q\x1b[?25lnew".into()))
            .unwrap();
        let reset = engine.refresh().unwrap();
        assert_eq!(reset.rows[0].cells[0].text, "n");
        assert_eq!(reset.background, 0x080808);
        assert!(!reset.cursor.unwrap().visible);
        assert_eq!(reset.cursor.unwrap().style, CursorStyle::Block);
    }
}
