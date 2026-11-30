use crate::terminal_native::{
    NativeTerminal, TerminalError, TerminalPoint, TerminalPointSpace, TerminalSelection,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Cell,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    mode: Mode,
    anchor: TerminalPoint,
    base: Option<TerminalSelection>,
    last: TerminalPoint,
    moved: bool,
}

#[derive(Default)]
pub struct TerminalSelectionGesture {
    drag: Option<Drag>,
}

fn before(a: TerminalPoint, b: TerminalPoint) -> bool {
    (a.y, a.x) < (b.y, b.x)
}

fn offset_point(point: TerminalPoint, delta: i64) -> Option<TerminalPoint> {
    Some(TerminalPoint {
        x: point.x,
        y: u32::try_from(i64::from(point.y) + delta).ok()?,
    })
}

impl TerminalSelectionGesture {
    pub fn begin(
        &mut self,
        terminal: &mut NativeTerminal,
        at: TerminalPoint,
        click_count: usize,
    ) -> Result<(), TerminalError> {
        self.drag = None;
        let mode = match click_count {
            0 | 1 => Mode::Cell,
            2 => Mode::Word,
            _ => Mode::Line,
        };
        let selected = match mode {
            Mode::Cell => false,
            Mode::Word => terminal.select_word(at)?,
            Mode::Line => terminal.select_line(at)?,
        };
        let base = if selected {
            terminal.selection_range()?
        } else {
            None
        };
        let cell = terminal.viewport_to_screen(at)?;
        let (mode, anchor) = if let Some(base) = base {
            (mode, base.start)
        } else {
            terminal.set_selection(TerminalPointSpace::Screen, cell, cell)?;
            (Mode::Cell, cell)
        };
        self.drag = Some(Drag {
            mode,
            anchor,
            base,
            last: cell,
            moved: false,
        });
        Ok(())
    }

    pub fn extend(
        &mut self,
        terminal: &mut NativeTerminal,
        at: TerminalPoint,
    ) -> Result<bool, TerminalError> {
        let Some(mut drag) = self.drag else {
            return Ok(false);
        };
        let cell = terminal.viewport_to_screen(at)?;
        if drag.last == cell {
            return Ok(false);
        }
        let Some(current) = terminal.selection_range()? else {
            self.drag = None;
            return Ok(false);
        };
        let delta = i64::from(current.start.y) - i64::from(drag.anchor.y);
        if let Some(base) = drag.base {
            let (Some(start), Some(end)) = (
                offset_point(base.start, delta),
                offset_point(base.end, delta),
            ) else {
                self.drag = None;
                return Ok(false);
            };
            drag.base = Some(TerminalSelection { start, end });
        }
        let selected = match drag.mode {
            Mode::Cell => false,
            Mode::Word => terminal.select_word(at)?,
            Mode::Line => terminal.select_line(at)?,
        };
        let range = if selected {
            terminal.selection_range()?
        } else {
            None
        };
        let backwards = drag.base.is_some_and(|base| before(cell, base.start));
        let anchor = drag.base.map_or(
            current.start,
            |base| if backwards { base.end } else { base.start },
        );
        let end = range.map_or(
            cell,
            |range| if backwards { range.start } else { range.end },
        );
        terminal.set_selection(TerminalPointSpace::Screen, anchor, end)?;
        self.drag = Some(Drag {
            anchor,
            last: cell,
            moved: true,
            ..drag
        });
        Ok(true)
    }

    pub fn finish(&mut self, terminal: &mut NativeTerminal) -> Result<bool, TerminalError> {
        if self
            .drag
            .take()
            .is_some_and(|drag| drag.mode == Mode::Cell && !drag.moved)
        {
            terminal.clear_selection()?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{Grid, OutputUpdate};
    use crate::terminal_native::TerminalTheme;

    fn engine() -> NativeTerminal {
        let mut terminal = NativeTerminal::new(
            Grid::new(12, 4).unwrap(),
            TerminalTheme {
                foreground: 0xeeeeee,
                background: 0x080808,
                cursor: 0xb4cbff,
                palette: TerminalTheme::DARK_PALETTE,
            },
        )
        .unwrap();
        terminal
            .apply_output(OutputUpdate::Append("alpha beta\r\nsecond row\r\n".into()))
            .unwrap();
        terminal
    }

    #[test]
    fn drag_reverse_and_click_clear() {
        let mut terminal = engine();
        let mut gesture = TerminalSelectionGesture::default();
        gesture
            .begin(&mut terminal, TerminalPoint { x: 7, y: 1 }, 1)
            .unwrap();
        assert!(
            gesture
                .extend(&mut terminal, TerminalPoint { x: 6, y: 0 })
                .unwrap()
        );
        assert!(!gesture.finish(&mut terminal).unwrap());
        assert_eq!(terminal.selection_text().unwrap(), "beta\nsecond r");
        gesture
            .begin(&mut terminal, TerminalPoint { x: 1, y: 0 }, 1)
            .unwrap();
        assert!(gesture.finish(&mut terminal).unwrap());
        assert_eq!(terminal.selection_range().unwrap(), None);
    }

    #[test]
    fn scrolling_under_a_stationary_pointer_extends_in_screen_coordinates() {
        let mut terminal = engine();
        terminal
            .apply_output(OutputUpdate::Append(
                "third row\r\nfourth row\r\nfifth row\r\n".into(),
            ))
            .unwrap();
        let mut gesture = TerminalSelectionGesture::default();
        let point = TerminalPoint { x: 1, y: 0 };
        gesture.begin(&mut terminal, point, 1).unwrap();
        let anchor = terminal.selection_range().unwrap().unwrap().start;
        terminal.scroll(-1);
        assert!(gesture.extend(&mut terminal, point).unwrap());
        let range = terminal.selection_range().unwrap().unwrap();
        assert_eq!(range.start, anchor);
        assert_eq!(range.end.y + 1, anchor.y);
        gesture.finish(&mut terminal).unwrap();
        assert!(!terminal.selection_text().unwrap().is_empty());
    }

    #[test]
    fn word_and_line_gestures_retain_whole_units() {
        let mut terminal = engine();
        let mut gesture = TerminalSelectionGesture::default();
        gesture
            .begin(&mut terminal, TerminalPoint { x: 7, y: 0 }, 2)
            .unwrap();
        assert!(!gesture.finish(&mut terminal).unwrap());
        assert_eq!(terminal.selection_text().unwrap(), "beta");
        gesture
            .begin(&mut terminal, TerminalPoint { x: 7, y: 0 }, 2)
            .unwrap();
        assert!(
            gesture
                .extend(&mut terminal, TerminalPoint { x: 1, y: 0 })
                .unwrap()
        );
        gesture.finish(&mut terminal).unwrap();
        assert_eq!(terminal.selection_text().unwrap(), "alpha beta");
        gesture
            .begin(&mut terminal, TerminalPoint { x: 4, y: 1 }, 3)
            .unwrap();
        gesture.finish(&mut terminal).unwrap();
        assert_eq!(terminal.selection_text().unwrap(), "second row");
    }
}
