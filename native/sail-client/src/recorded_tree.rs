use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::workspace_tree::{EntryKind, WorkspaceEntry, WorkspaceTree};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffTreeStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RecordedTreeFile {
    pub index: usize,
    pub path: String,
    pub status: DiffTreeStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFileDecoration {
    pub status: DiffTreeStatus,
    pub real_path: String,
    pub index: usize,
}

#[derive(Debug)]
pub struct RecordedTreeModel {
    pub tree: WorkspaceTree,
    pub files: Vec<(String, DiffFileDecoration)>,
}

impl RecordedTreeModel {
    pub fn new(entries: Vec<RecordedTreeFile>) -> anyhow::Result<Self> {
        let mut positions = HashMap::new();
        let mut unique: Vec<RecordedTreeFile> = Vec::new();
        for entry in entries {
            let position = *positions.entry(entry.path.clone()).or_insert(unique.len());
            if let Some(prior) = unique.get_mut(position) {
                if prior.status != entry.status {
                    prior.status = DiffTreeStatus::Modified;
                }
            } else {
                unique.push(entry);
            }
        }
        let directories: HashSet<_> = unique
            .iter()
            .flat_map(|entry| {
                entry
                    .path
                    .match_indices('/')
                    .map(|(i, _)| entry.path[..i].to_owned())
            })
            .collect();
        let mut occupied: HashSet<_> = unique
            .iter()
            .flat_map(|entry| entry.path.split('/').map(str::to_lowercase))
            .collect();
        let files: Vec<_> = unique
            .into_iter()
            .map(|entry| {
                let mut model_path = entry.path.clone();
                if directories.contains(&entry.path) {
                    // A file and a directory can share the same displayed path in a patch.
                    // Keep the invisible model alias out of file labels and reveal targets.
                    loop {
                        model_path.push('\u{200b}');
                        let name = model_path
                            .rsplit('/')
                            .next()
                            .unwrap_or(&model_path)
                            .to_lowercase();
                        if occupied.insert(name) {
                            break;
                        }
                    }
                }
                (
                    model_path,
                    DiffFileDecoration {
                        status: entry.status,
                        real_path: entry.path,
                        index: entry.index,
                    },
                )
            })
            .collect();
        let mut tree = WorkspaceTree::new(
            files
                .iter()
                .map(|(path, _)| WorkspaceEntry {
                    path: path.clone(),
                    kind: EntryKind::File,
                    ignored: false,
                })
                .collect(),
        )?;
        tree.order_by_paths(files.iter().map(|(path, _)| path.clone()));
        tree.expand_all();
        Ok(Self { tree, files })
    }
}

pub(crate) fn remap_file_path(
    prior: &HashMap<String, DiffFileDecoration>,
    next: &HashMap<String, DiffFileDecoration>,
    model_path: &str,
) -> Option<String> {
    let real = &prior.get(model_path)?.real_path;
    next.iter()
        .find(|(_, value)| value.real_path == *real)
        .map(|(path, _)| path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_tracks_real_path_when_collision_is_removed() {
        let file = |index, path: &str| RecordedTreeFile {
            index,
            path: path.into(),
            status: DiffTreeStatus::Modified,
        };
        let prior =
            RecordedTreeModel::new(vec![file(0, "src/a.ts"), file(1, "src/a.ts/child")]).unwrap();
        let next =
            RecordedTreeModel::new(vec![file(0, "src/a.ts"), file(1, "src/a.ts\u{200b}")]).unwrap();
        assert_eq!(
            remap_file_path(
                &prior.files.into_iter().collect(),
                &next.files.into_iter().collect(),
                "src/a.ts\u{200b}"
            ),
            Some("src/a.ts".into())
        );
    }

    #[test]
    fn collided_path_keeps_distinct_model_rows_and_original_selection() {
        let file = |index, path: &str, status| RecordedTreeFile {
            index,
            path: path.into(),
            status,
        };
        let model = RecordedTreeModel::new(vec![
            file(0, "src/a.ts", DiffTreeStatus::Deleted),
            file(1, "src/a.ts/child.txt", DiffTreeStatus::Added),
            file(2, "other/a.ts\u{200b}", DiffTreeStatus::Modified),
            file(3, "src/a.ts", DiffTreeStatus::Added),
        ])
        .unwrap();
        assert_eq!(model.files.len(), 3);
        assert_eq!(model.files[0].0, "src/a.ts\u{200b}\u{200b}");
        assert_eq!(model.files[0].1.real_path, "src/a.ts");
        assert_eq!(model.files[0].1.index, 0);
        assert_eq!(model.files[0].1.status, DiffTreeStatus::Modified);
        assert!(
            model
                .tree
                .visible_rows()
                .iter()
                .any(|row| row.path == "src/a.ts/" && row.kind == EntryKind::Directory)
        );
        assert!(
            model
                .tree
                .visible_rows()
                .iter()
                .any(|row| row.path == model.files[0].0 && row.kind == EntryKind::File)
        );
    }
}
