use std::ffi::c_void;
use std::ptr::NonNull;

use crate::terminal::{Grid, MAX_HISTORY_BYTES, OutputUpdate};

const REVISION: &str = include_str!("../../libghostty-vt/VERSION");
const OUT_OF_SPACE: i32 = -3;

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
