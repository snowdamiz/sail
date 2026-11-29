use sail_client::terminal::{Grid, OutputUpdate};
use sail_client::terminal_native::{NativeTerminal, TerminalSnapshot, TerminalTheme};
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
    Append { data: String },
    Reset { data: String },
    Resize { cols: u16, rows: u16 },
}

pub fn snapshots() -> anyhow::Result<Vec<TerminalSnapshot>> {
    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../../tests/migration/gpui/p07-terminal-frames.json"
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
        snapshots.push(engine.refresh()?.clone());
    }
    Ok(snapshots)
}
