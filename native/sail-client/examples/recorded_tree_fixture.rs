use sail_client::recorded_tree::{RecordedTreeFile, RecordedTreeModel};
use serde_json::{Value, json};

fn main() -> anyhow::Result<()> {
    let cases: Vec<Vec<RecordedTreeFile>> = serde_json::from_reader(std::io::stdin().lock())?;
    let snapshots = cases.into_iter().map(|entries| {
        let RecordedTreeModel { tree, files } = RecordedTreeModel::new(entries)?;
        let files: Vec<_> = files.into_iter().map(|(model_path, decoration)| {
            json!({"modelPath": model_path, "realPath": decoration.real_path, "status": decoration.status, "index": decoration.index})
        }).collect();
        Ok(json!({"files": files, "rows": tree.visible_rows()}))
    }).collect::<anyhow::Result<Vec<Value>>>()?;
    serde_json::to_writer(std::io::stdout().lock(), &snapshots)?;
    Ok(())
}
