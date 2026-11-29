#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    use sail_client::terminal::{Grid, OutputUpdate};
    use sail_client::terminal_native::{CellWidth, CursorStyle, NativeTerminal, TerminalTheme};
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        cols: u16,
        rows: u16,
        cell_width: u32,
        cell_height: u32,
        foreground: u32,
        background: u32,
        cursor: u32,
        palette: [u32; 16],
        steps: Vec<Step>,
    }

    #[derive(Deserialize)]
    #[serde(tag = "kind", rename_all = "camelCase")]
    enum Step {
        Snapshot,
        Append { data: String },
        Reset { data: String },
        Resize { cols: u16, rows: u16 },
    }

    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../tests/migration/gpui/p07-terminal-frames.json"
    ))?;
    let grid = Grid::new(fixture.cols, fixture.rows).expect("fixture grid");
    let mut engine = NativeTerminal::new(
        grid,
        TerminalTheme {
            foreground: fixture.foreground,
            background: fixture.background,
            cursor: fixture.cursor,
            palette: fixture.palette,
        },
    )?;
    engine.resize(grid, fixture.cell_width, fixture.cell_height)?;
    let mut snapshots = Vec::new();
    for step in fixture.steps {
        match step {
            Step::Snapshot => {}
            Step::Append { data } => engine.apply_output(OutputUpdate::Append(data))?,
            Step::Reset { data } => engine.apply_output(OutputUpdate::Reset(data))?,
            Step::Resize { cols, rows } => engine.resize(
                Grid::new(cols, rows).expect("fixture resize"),
                fixture.cell_width,
                fixture.cell_height,
            )?,
        }
        let frame = engine.refresh()?;
        let cursor = frame.cursor.map(|cursor| {
            json!({
                "col": cursor.col,
                "row": cursor.row,
                "color": cursor.color,
                "visible": cursor.visible,
                "blinking": cursor.blinking,
                "style": match cursor.style {
                    CursorStyle::Bar => 0, CursorStyle::Block => 1,
                    CursorStyle::Underline => 2, CursorStyle::HollowBlock => 3,
                },
            })
        });
        let rows: Vec<_> = frame.rows.iter().map(|row| json!({
            "wrapsToNext": row.wraps_to_next,
            "isWrapContinuation": row.is_wrap_continuation,
            "cells": row.cells.iter().enumerate().map(|(index, cell)| {
                let wide = match cell.width {
                    CellWidth::SpacerTail | CellWidth::SpacerHead if cell.text.is_empty()
                        && (index == row.cells.len() - 1 || index > 0 && !row.cells[index-1].text.is_empty()) => {
                            if cell.width == CellWidth::SpacerTail { 2 } else { 3 }
                        },
                    _ => 0,
                };
                json!({
                    "text": cell.text, "wide": wide, "foreground": cell.foreground,
                    "background": cell.background, "bold": cell.bold, "italic": cell.italic,
                    "invisible": cell.invisible, "strikethrough": cell.strikethrough,
                    "overline": cell.overline, "underline": cell.underline, "selected": cell.selected,
                })
            }).collect::<Vec<_>>(),
        })).collect();
        snapshots.push(json!({
            "cols": frame.grid.cols(), "rows": frame.grid.rows(),
            "foreground": frame.foreground, "background": frame.background,
            "cursor": cursor, "dirtyRows": frame.dirty_rows, "rowData": rows,
        }));
    }
    println!("{}", serde_json::to_string(&snapshots)?);
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
