use sail_client::terminal::{Grid, OutputUpdate};
use sail_client::terminal_native::{
    NativeTerminal, TerminalPoint, TerminalPointSpace, TerminalSnapshot, TerminalTheme,
};
use serde::Deserialize;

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
    Append {
        data: String,
    },
    Reset {
        data: String,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    Scroll {
        delta: i32,
    },
    ScrollBottom,
    Select {
        start: TerminalPoint,
        end: TerminalPoint,
        #[serde(default)]
        space: Option<String>,
    },
    SelectWord {
        at: TerminalPoint,
    },
    SelectLine {
        at: TerminalPoint,
    },
    SelectAll,
    ClearSelection,
}

pub fn frames() -> anyhow::Result<Vec<(TerminalSnapshot, Option<serde_json::Value>)>> {
    let selection_fixture = std::env::var_os("SAIL_TERMINAL_SELECTION_FIXTURE").is_some();
    let fixture: Fixture = serde_json::from_str(if selection_fixture {
        include_str!("../../../../tests/migration/gpui/p07-terminal-selection-frames.json")
    } else {
        include_str!("../../../../tests/migration/gpui/p07-terminal-frames.json")
    })?;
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
            Step::Scroll { delta } => engine.scroll(delta),
            Step::ScrollBottom => engine.scroll_to_bottom(),
            Step::Select { start, end, space } => engine.set_selection(
                match space.as_deref() {
                    None | Some("viewport") => TerminalPointSpace::Viewport,
                    Some("screen") => TerminalPointSpace::Screen,
                    _ => anyhow::bail!("invalid point space"),
                },
                start,
                end,
            )?,
            Step::SelectWord { at } => {
                engine.select_word(at)?;
            }
            Step::SelectLine { at } => {
                engine.select_line(at)?;
            }
            Step::SelectAll => {
                engine.select_all()?;
            }
            Step::ClearSelection => engine.clear_selection()?,
        }
        let snapshot = engine.refresh()?.clone();
        let receipt = if selection_fixture {
            Some(serde_json::json!({
                "range": engine.selection_range()?, "text":engine.selection_text()?,
                "scrollbar":engine.scrollbar()?, "viewportActive":engine.viewport_active()?,
            }))
        } else {
            None
        };
        snapshots.push((snapshot, receipt));
    }
    Ok(snapshots)
}
