#[cfg(not(target_arch = "wasm32"))]
mod terminal_fixture;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    use sail_client::terminal_native::{CellWidth, CursorStyle};
    use serde_json::json;
    let mut snapshots = Vec::new();
    for (frame, receipt) in terminal_fixture::frames()? {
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
        let mut encoded = json!({
            "cols": frame.grid.cols(), "rows": frame.grid.rows(),
            "foreground": frame.foreground, "background": frame.background,
            "cursor": cursor, "dirtyRows": frame.dirty_rows, "rowData": rows,
        });
        if let Some(receipt) = receipt {
            encoded["selection"] = receipt;
        }
        snapshots.push(encoded);
    }
    println!("{}", serde_json::to_string(&snapshots)?);
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
