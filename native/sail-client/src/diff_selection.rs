use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Column {
    Unified,
    Old,
    New,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SelectionPoint {
    pub(crate) file: usize,
    pub(crate) revision: u64,
    pub(crate) row: usize,
    pub(crate) column: Column,
}

impl SelectionPoint {
    fn same_document(self, other: Self) -> bool {
        self.file == other.file && self.revision == other.revision
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Selection {
    anchor: SelectionPoint,
    head: SelectionPoint,
}

impl Selection {
    fn contains(self, point: SelectionPoint) -> bool {
        self.anchor.same_document(point)
            && (self.anchor.row.min(self.head.row)..=self.anchor.row.max(self.head.row))
                .contains(&point.row)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Gesture {
    #[default]
    Idle,
    Selecting,
    PendingUnselect,
}

#[derive(Default)]
struct State {
    selection: Option<Selection>,
    gesture: Gesture,
    utility_pressed: Option<SelectionPoint>,
}

/// Read-only line selection for the currently presented recorded diff.
#[derive(Clone, Default)]
pub struct RecordedDiffSelection(Rc<RefCell<State>>);

impl RecordedDiffSelection {
    pub fn clear(&self) {
        *self.0.borrow_mut() = State::default();
    }

    pub(crate) fn utility_at(&self, point: SelectionPoint) -> bool {
        self.0.borrow().selection.is_some_and(|range| {
            let bottom = if range.anchor.row > range.head.row {
                range.anchor
            } else {
                range.head
            };
            bottom == point
        })
    }

    pub(crate) fn contains(&self, point: SelectionPoint) -> bool {
        self.0
            .borrow()
            .selection
            .is_some_and(|range| range.contains(point))
    }

    pub(crate) fn press_utility(&self, point: SelectionPoint) {
        self.0.borrow_mut().utility_pressed = Some(point);
    }

    pub(crate) fn release_utility(&self, point: SelectionPoint) -> bool {
        let mut state = self.0.borrow_mut();
        if state.utility_pressed != Some(point) {
            return false;
        }
        state.utility_pressed = None;
        true
    }

    pub(crate) fn press(&self, point: SelectionPoint, extend: bool) {
        let mut state = self.0.borrow_mut();
        state.utility_pressed = None;
        if let Some(range) = state
            .selection
            .filter(|range| range.anchor.same_document(point))
        {
            if extend {
                let use_anchor = if range.anchor.row <= range.head.row {
                    point.row >= range.anchor.row
                } else {
                    point.row <= range.head.row
                };
                state.selection = Some(Selection {
                    anchor: if use_anchor { range.anchor } else { range.head },
                    head: point,
                });
                state.gesture = Gesture::Selecting;
                return;
            }
            if range.anchor == point && range.head == point {
                state.gesture = Gesture::PendingUnselect;
                return;
            }
        }
        state.selection = Some(Selection {
            anchor: point,
            head: point,
        });
        state.gesture = Gesture::Selecting;
    }

    pub(crate) fn drag(&self, point: SelectionPoint) -> bool {
        let mut state = self.0.borrow_mut();
        if state.gesture == Gesture::Idle {
            return false;
        }
        let Some(range) = state
            .selection
            .filter(|r| r.anchor.same_document(point) && r.head != point)
        else {
            return false;
        };
        state.selection = Some(Selection {
            head: point,
            ..range
        });
        state.gesture = Gesture::Selecting;
        true
    }

    pub(crate) fn release(&self) -> bool {
        let mut state = self.0.borrow_mut();
        let changed = state.gesture == Gesture::PendingUnselect;
        if changed {
            state.selection = None;
        }
        state.gesture = Gesture::Idle;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn point(row: usize, column: Column) -> SelectionPoint {
        SelectionPoint {
            file: 0,
            revision: 1,
            row,
            column,
        }
    }
    #[test]
    fn drag_and_shift_extend_without_selecting_another_file() {
        let s = RecordedDiffSelection::default();
        s.press(point(2, Column::Unified), false);
        assert!(s.drag(point(4, Column::Unified)));
        s.release();
        assert!(s.contains(point(3, Column::Unified)));
        assert!(!s.contains(point(5, Column::Unified)));
        s.press(point(1, Column::Unified), true);
        s.release();
        assert!(s.contains(point(1, Column::Unified)));
        assert!(s.contains(point(4, Column::Unified)));
        assert!(!s.contains(SelectionPoint {
            file: 1,
            ..point(2, Column::Unified)
        }));
        assert!(!s.contains(SelectionPoint {
            revision: 2,
            ..point(2, Column::Unified)
        }));
    }
    #[test]
    fn split_selection_marks_both_columns_and_keeps_the_bottom_endpoint() {
        let s = RecordedDiffSelection::default();
        s.press(point(2, Column::New), false);
        assert!(s.drag(point(4, Column::New)));
        assert!(s.contains(point(3, Column::Old)));
        assert!(s.utility_at(point(4, Column::New)));
        assert!(s.drag(point(4, Column::Old)));
        assert!(s.utility_at(point(4, Column::Old)));
        assert!(s.contains(point(3, Column::Old)));
        assert!(s.contains(point(3, Column::New)));
        s.release();
        assert!(!s.drag(point(5, Column::Old)));
    }
    #[test]
    fn comment_press_is_fenced_to_the_selected_endpoint() {
        let s = RecordedDiffSelection::default();
        let p = point(2, Column::New);
        s.press(p, false);
        s.release();
        s.press_utility(p);
        assert!(!s.release_utility(point(2, Column::Old)));
        assert!(s.release_utility(p));
        assert!(!s.release_utility(p));
        s.press_utility(p);
        s.press(point(3, Column::New), false);
        assert!(!s.release_utility(p));
    }

    #[test]
    fn repeat_click_deselects_but_drag_does_not() {
        let s = RecordedDiffSelection::default();
        let p = point(2, Column::Unified);
        s.press(p, false);
        s.release();
        s.press(p, false);
        assert!(s.release());
        assert!(!s.contains(p));
        s.press(p, false);
        s.release();
        s.press(p, false);
        assert!(s.drag(point(3, Column::Unified)));
        assert!(!s.release());
        assert!(s.contains(p));
    }
}
