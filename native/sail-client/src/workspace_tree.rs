use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Directory,
    File,
}

#[derive(Clone, Debug, Deserialize)]
pub struct WorkspaceEntry {
    pub path: String,
    pub kind: EntryKind,
    #[serde(default)]
    pub ignored: bool,
}

#[derive(Clone, Debug)]
struct Node {
    name: String,
    path: String,
    kind: EntryKind,
    ignored: bool,
    children: Vec<usize>,
    parent: Option<usize>,
    sort_key: SortKey,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeRow {
    pub path: String,
    pub segments: Vec<String>,
    pub kind: EntryKind,
    pub depth: usize,
    pub has_children: bool,
    pub is_expanded: bool,
    pub is_selected: bool,
    pub ignored: bool,
}

#[derive(Debug)]
pub struct WorkspaceTree {
    nodes: Vec<Node>,
    by_path: HashMap<String, usize>,
    expanded: HashSet<usize>,
    search_expanded: HashSet<usize>,
    search_collapsed: HashSet<usize>,
    search_visible: Option<HashSet<usize>>,
    selected: Option<usize>,
    query: String,
}

#[derive(Clone, Debug)]
struct SortKey {
    lower: String,
    tokens: Vec<(bool, std::ops::Range<usize>)>,
}

impl SortKey {
    fn new(value: &str) -> Self {
        let lower = value.to_lowercase();
        let mut tokens = Vec::new();
        let mut start = 0;
        let mut digit = lower.as_bytes().first().is_some_and(u8::is_ascii_digit);
        for (i, byte) in lower.bytes().enumerate() {
            if byte.is_ascii_digit() != digit {
                tokens.push((digit, start..i));
                start = i;
                digit = byte.is_ascii_digit();
            }
        }
        tokens.push((digit, start..lower.len()));
        Self { lower, tokens }
    }

    fn cmp(&self, other: &Self) -> Ordering {
        for ((an, a), (bn, b)) in self.tokens.iter().zip(&other.tokens) {
            let a = &self.lower[a.clone()];
            let b = &other.lower[b.clone()];
            fn number(s: &str) -> &str {
                let s = s.trim_start_matches('0');
                if s.is_empty() { "0" } else { s }
            }
            let order = if *an && *bn {
                let a = number(a);
                let b = number(b);
                a.len().cmp(&b.len()).then(a.cmp(b))
            } else {
                let a = if *an { number(a) } else { a };
                let b = if *bn { number(b) } else { b };
                a.encode_utf16().cmp(b.encode_utf16())
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        self.tokens
            .len()
            .cmp(&other.tokens.len())
            .then_with(|| self.lower.encode_utf16().cmp(other.lower.encode_utf16()))
    }
}

impl WorkspaceTree {
    /// Construct a presentation-only tree from already-resolved entry labels.
    /// No path in this model is used for filesystem access.
    pub fn new(entries: Vec<WorkspaceEntry>) -> anyhow::Result<Self> {
        let mut tree = Self {
            nodes: vec![Node {
                name: String::new(),
                path: String::new(),
                kind: EntryKind::Directory,
                ignored: false,
                children: Vec::new(),
                parent: None,
                sort_key: SortKey::new(""),
            }],
            by_path: HashMap::new(),
            expanded: HashSet::new(),
            search_expanded: HashSet::new(),
            search_collapsed: HashSet::new(),
            search_visible: None,
            selected: None,
            query: String::new(),
        };
        for entry in entries {
            anyhow::ensure!(
                !entry.path.is_empty()
                    && entry
                        .path
                        .split('/')
                        .all(|p| !p.is_empty() && p != "." && p != "..")
                    && !entry.path.contains('\0'),
                "Invalid workspace entry label"
            );
            let mut parent = 0;
            let mut path = String::new();
            let mut parts = entry.path.split('/').peekable();
            while let Some(name) = parts.next() {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(name);
                let terminal = parts.peek().is_none();
                let kind = if terminal {
                    entry.kind
                } else {
                    EntryKind::Directory
                };
                let id = if let Some(&id) = tree.by_path.get(&path) {
                    anyhow::ensure!(
                        tree.nodes[id].kind == kind,
                        "Conflicting workspace entry kinds"
                    );
                    if terminal {
                        tree.nodes[id].ignored = entry.ignored;
                    }
                    id
                } else {
                    let id = tree.nodes.len();
                    tree.nodes.push(Node {
                        name: name.to_owned(),
                        path: path.clone(),
                        kind,
                        ignored: terminal && entry.ignored,
                        children: Vec::new(),
                        parent: Some(parent),
                        sort_key: SortKey::new(name),
                    });
                    tree.nodes[parent].children.push(id);
                    tree.by_path.insert(path.clone(), id);
                    id
                };
                parent = id;
            }
        }
        for id in 0..tree.nodes.len() {
            let mut children = std::mem::take(&mut tree.nodes[id].children);
            children.sort_by(|&a, &b| {
                let a = &tree.nodes[a];
                let b = &tree.nodes[b];
                (a.kind == EntryKind::File)
                    .cmp(&(b.kind == EntryKind::File))
                    .then_with(|| a.sort_key.cmp(&b.sort_key))
                    .then_with(|| a.name.cmp(&b.name))
            });
            tree.nodes[id].children = children;
        }
        Ok(tree)
    }

    pub(crate) fn order_by_paths(&mut self, paths: impl IntoIterator<Item = String>) {
        let mut positions = vec![usize::MAX; self.nodes.len()];
        for (position, path) in paths.into_iter().enumerate() {
            let mut node = self.node(&path);
            while let Some(id) = node {
                positions[id] = positions[id].min(position);
                node = self.nodes[id].parent;
            }
        }
        for node in &mut self.nodes {
            node.children.sort_by_key(|id| positions[*id]);
        }
    }

    pub(crate) fn restore_diff_presentation(&mut self, prior: &Self) {
        let collapsed = self
            .nodes
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(id, node)| {
                if node.kind != EntryKind::Directory {
                    return None;
                }
                let prior_id = prior.node(&node.path)?;
                if prior.nodes[prior_id].kind != EntryKind::Directory {
                    return None;
                }
                (!prior.expanded.contains(&prior.flatten_terminal(prior_id)))
                    .then_some(self.flatten_terminal(id))
            })
            .collect::<Vec<_>>();
        for id in collapsed {
            self.expanded.remove(&id);
        }
        self.selected = prior
            .selected
            .and_then(|id| self.node(&prior.nodes[id].path));
    }

    pub(crate) fn all_directories_expanded(&self) -> bool {
        self.nodes.iter().enumerate().skip(1).all(|(id, node)| {
            node.kind != EntryKind::Directory
                || node.children.is_empty()
                || node.ignored
                || self.expansion().contains(&self.flatten_terminal(id))
        })
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_query(&mut self, query: &str) {
        let query = query.trim().replace('\\', "/").to_lowercase();
        if self.query == query {
            return;
        }
        self.query = query;
        self.search_expanded.clear();
        if self.query.is_empty() {
            self.search_visible = None;
            self.search_collapsed.clear();
            if let Some(id) = self.selected {
                let mut ancestor = self.nodes[id].parent;
                while let Some(p) = ancestor {
                    self.expanded.insert(p);
                    ancestor = self.nodes[p].parent;
                }
            }
            return;
        }
        let mut visible = HashSet::new();
        for (id, node) in self.nodes.iter().enumerate().skip(1) {
            let mut label = node.path.to_lowercase();
            if node.kind == EntryKind::Directory {
                label.push('/');
            }
            if !label.contains(&self.query) {
                continue;
            }
            visible.insert(id);
            if node.kind == EntryKind::Directory {
                self.search_expanded.insert(id);
            }
            let mut ancestor = node.parent;
            while let Some(p) = ancestor {
                visible.insert(p);
                self.search_expanded.insert(p);
                ancestor = self.nodes[p].parent;
            }
        }
        for id in &self.search_collapsed {
            self.search_expanded.remove(id);
        }
        self.search_visible = Some(visible);
    }

    fn node(&self, path: &str) -> Option<usize> {
        self.by_path.get(path.trim_end_matches('/')).copied()
    }

    fn expansion(&self) -> &HashSet<usize> {
        if self.search_visible.is_some() {
            &self.search_expanded
        } else {
            &self.expanded
        }
    }
    fn expansion_mut(&mut self) -> &mut HashSet<usize> {
        if self.search_visible.is_some() {
            &mut self.search_expanded
        } else {
            &mut self.expanded
        }
    }

    pub fn set_expanded(&mut self, path: &str, expanded: bool) -> bool {
        let Some(id) = self.node(path) else {
            return false;
        };
        if self.nodes[id].kind != EntryKind::Directory || self.nodes[id].children.is_empty() {
            return false;
        }
        let terminal = self.flatten_terminal(id);
        if self.search_visible.is_some() {
            if expanded {
                self.search_collapsed.remove(&terminal);
            } else {
                self.search_collapsed.insert(terminal);
            }
        }
        if expanded {
            self.expansion_mut().insert(terminal)
        } else {
            self.expansion_mut().remove(&terminal)
        }
    }

    fn flatten_terminal(&self, mut id: usize) -> usize {
        while self.nodes[id].children.len() == 1 {
            let child = self.nodes[id].children[0];
            if self.nodes[child].kind != EntryKind::Directory {
                break;
            }
            id = child;
        }
        id
    }

    pub fn toggle(&mut self, path: &str) -> bool {
        let Some(id) = self.node(path) else {
            return false;
        };
        self.set_expanded(path, !self.expansion().contains(&self.flatten_terminal(id)))
    }

    pub fn expand_all(&mut self) {
        let ids = self
            .nodes
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, n)| n.kind == EntryKind::Directory && !n.children.is_empty() && !n.ignored)
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        self.expansion_mut().extend(ids);
    }

    pub fn collapse_all(&mut self) {
        self.expansion_mut().clear();
    }

    pub(crate) fn selected_path(&self) -> Option<&str> {
        self.selected.map(|id| self.nodes[id].path.as_str())
    }

    pub(crate) fn restore_selection(&mut self, path: Option<&str>) {
        self.selected = path.and_then(|path| self.node(path));
    }

    pub fn select(&mut self, path: &str) -> bool {
        let Some(id) = self.node(path) else {
            return false;
        };
        self.selected = Some(id);
        true
    }

    pub fn reveal_file(&mut self, path: &str) -> bool {
        let Some(id) = self.node(path) else {
            return false;
        };
        if self.nodes[id].kind != EntryKind::File {
            return false;
        }
        let mut ancestor = self.nodes[id].parent;
        while let Some(p) = ancestor {
            self.expanded.insert(p);
            ancestor = self.nodes[p].parent;
        }
        self.set_query("");
        self.selected = Some(id);
        true
    }

    pub fn visible_rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        let mut stack = self.nodes[0]
            .children
            .iter()
            .rev()
            .map(|&id| (id, 0))
            .collect::<Vec<_>>();
        while let Some((child, depth)) = stack.pop() {
            if self
                .search_visible
                .as_ref()
                .is_some_and(|visible| !visible.contains(&child))
            {
                continue;
            }
            let mut id = child;
            let mut segments = vec![self.nodes[id].name.clone()];
            let mut ignored = self.nodes[id].ignored;
            while self.nodes[id].kind == EntryKind::Directory && self.nodes[id].children.len() == 1
            {
                let next = self.nodes[id].children[0];
                if self.nodes[next].kind != EntryKind::Directory {
                    break;
                }
                id = next;
                segments.push(self.nodes[id].name.clone());
                ignored |= self.nodes[id].ignored;
            }
            let node = &self.nodes[id];
            let directory = node.kind == EntryKind::Directory;
            let has_children = !node.children.is_empty();
            let is_expanded = directory && has_children && self.expansion().contains(&id);
            rows.push(TreeRow {
                path: if directory {
                    format!("{}/", node.path)
                } else {
                    node.path.clone()
                },
                segments,
                kind: node.kind,
                depth,
                has_children,
                is_expanded,
                is_selected: self.selected == Some(id),
                ignored,
            });
            if is_expanded {
                stack.extend(node.children.iter().rev().map(|&child| (child, depth + 1)));
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tree() -> WorkspaceTree {
        WorkspaceTree::new(vec![
            WorkspaceEntry {
                path: "src/math.ts".into(),
                kind: EntryKind::File,
                ignored: false,
            },
            WorkspaceEntry {
                path: "src/utils/format.ts".into(),
                kind: EntryKind::File,
                ignored: false,
            },
            WorkspaceEntry {
                path: "docs/guides/intro.md".into(),
                kind: EntryKind::File,
                ignored: false,
            },
            WorkspaceEntry {
                path: "node_modules".into(),
                kind: EntryKind::Directory,
                ignored: true,
            },
            WorkspaceEntry {
                path: "node_modules/package.json".into(),
                kind: EntryKind::File,
                ignored: true,
            },
            WorkspaceEntry {
                path: "item10.txt".into(),
                kind: EntryKind::File,
                ignored: false,
            },
            WorkspaceEntry {
                path: "item2.txt".into(),
                kind: EntryKind::File,
                ignored: false,
            },
        ])
        .unwrap()
    }
    #[test]
    fn recorded_tree_follows_file_order_and_toggles_all_folders() {
        let mut t = tree();
        t.order_by_paths(
            [
                "item10.txt",
                "src/math.ts",
                "docs/guides/intro.md",
                "item2.txt",
            ]
            .map(str::to_owned),
        );
        t.expand_all();
        assert!(t.all_directories_expanded());
        let paths = t
            .visible_rows()
            .into_iter()
            .map(|row| row.path)
            .collect::<Vec<_>>();
        assert_eq!(
            &paths[..6],
            [
                "item10.txt",
                "src/",
                "src/math.ts",
                "src/utils/",
                "src/utils/format.ts",
                "docs/guides/"
            ]
        );
        t.collapse_all();
        assert!(!t.all_directories_expanded());
        assert!(!t.visible_rows().iter().any(|row| row.path == "src/math.ts"));
    }
    #[test]
    fn updated_diff_tree_preserves_known_folder_and_selection_state() {
        let mut prior = tree();
        prior.expand_all();
        prior.set_expanded("src/utils/", false);
        prior.select("src/math.ts");
        let mut updated = tree();
        updated.expand_all();
        updated.restore_diff_presentation(&prior);
        let rows = updated.visible_rows();
        assert!(
            rows.iter()
                .any(|row| row.path == "src/math.ts" && row.is_selected)
        );
        assert!(
            rows.iter()
                .any(|row| row.path == "src/utils/" && !row.is_expanded)
        );
        assert!(!rows.iter().any(|row| row.path == "src/utils/format.ts"));
    }

    #[test]
    fn flattened_folders_natural_order_and_selection() {
        let mut t = tree();
        let rows = t.visible_rows();
        assert_eq!(
            rows.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
            [
                "docs/guides/",
                "node_modules/",
                "src/",
                "item2.txt",
                "item10.txt"
            ]
        );
        assert_eq!(rows[0].segments, ["docs", "guides"]);
        assert!(t.reveal_file("src/utils/format.ts"));
        assert!(
            t.visible_rows()
                .iter()
                .any(|r| r.path == "src/utils/format.ts" && r.is_selected && r.depth == 2)
        );
    }
    #[test]
    fn closing_search_reveals_the_selected_file_and_compact_aliases_toggle() {
        let mut t = tree();
        assert!(t.toggle("docs/"));
        assert!(
            t.visible_rows()
                .iter()
                .any(|row| row.path == "docs/guides/intro.md")
        );
        assert!(t.toggle("docs/"));
        assert!(
            !t.visible_rows()
                .iter()
                .any(|row| row.path == "docs/guides/intro.md")
        );
        assert!(t.reveal_file("src/utils/format.ts"));
        t.collapse_all();
        assert!(!t.visible_rows().iter().any(|row| row.is_selected));
        t.set_query("missing");
        t.set_query("");
        assert!(
            t.visible_rows()
                .iter()
                .any(|row| row.path == "src/utils/format.ts" && row.is_selected)
        );
    }

    #[test]
    fn reject_conflicting_file_and_directory_labels() {
        assert!(
            WorkspaceTree::new(vec![
                WorkspaceEntry {
                    path: "one".into(),
                    kind: EntryKind::File,
                    ignored: false
                },
                WorkspaceEntry {
                    path: "one/two".into(),
                    kind: EntryKind::File,
                    ignored: false
                }
            ])
            .is_err()
        );
        assert!(
            WorkspaceTree::new(vec![WorkspaceEntry {
                path: "one//two".into(),
                kind: EntryKind::File,
                ignored: false
            }])
            .is_err()
        );
    }

    #[test]
    fn search_is_temporary_and_expand_all_omits_ignored_folders() {
        let mut t = tree();
        t.set_expanded("src/", true);
        let before = t.visible_rows();
        t.set_query("format");
        assert_eq!(
            t.visible_rows()
                .iter()
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>(),
            ["src/", "src/utils/", "src/utils/format.ts"]
        );
        t.set_query("nonsense");
        assert!(t.visible_rows().is_empty());
        t.set_query("");
        assert_eq!(t.visible_rows(), before);
        t.expand_all();
        assert!(
            t.visible_rows()
                .iter()
                .any(|r| r.path == "docs/guides/intro.md")
        );
        assert!(
            !t.visible_rows()
                .iter()
                .any(|r| r.path == "node_modules/package.json")
        );
    }
}
