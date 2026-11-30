use sail_client::workspace_tree::{WorkspaceEntry, WorkspaceTree};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    entries: Vec<WorkspaceEntry>,
    steps: Vec<Step>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Step {
    Snapshot,
    Expand { path: String },
    Collapse { path: String },
    Select { path: String },
    Reveal { path: String },
    Search { query: String },
    ExpandAll,
    CollapseAll,
}
fn main() -> anyhow::Result<()> {
    let fixture: Fixture = serde_json::from_str(include_str!(
        "../../../tests/migration/gpui/p07-workspace-tree.json"
    ))?;
    let mut tree = WorkspaceTree::new(fixture.entries)?;
    let mut frames = Vec::new();
    for step in fixture.steps {
        match step {
            Step::Snapshot => {}
            Step::Expand { path } => {
                tree.set_expanded(&path, true);
            }
            Step::Collapse { path } => {
                tree.set_expanded(&path, false);
            }
            Step::Select { path } => {
                tree.select(&path);
            }
            Step::Reveal { path } => {
                tree.reveal_file(&path);
            }
            Step::Search { query } => tree.set_query(&query),
            Step::ExpandAll => tree.expand_all(),
            Step::CollapseAll => tree.collapse_all(),
        }
        frames.push(tree.visible_rows());
    }
    println!("{}", serde_json::to_string(&frames)?);
    Ok(())
}
