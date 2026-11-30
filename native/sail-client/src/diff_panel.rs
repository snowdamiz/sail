use std::time::Duration;
use std::{
    collections::{HashMap, VecDeque},
    rc::Rc,
};

use crate::highlights::{HighlightSpan, SyntaxTheme, highlight_document};
use crate::markdown::{DiffLine, DiffLineKind, parse_diff_lines, parse_unified_diff};
use crate::wire::TurnItem;

const TRANSPORT_TRUNCATION: &str = "\n… output truncated for transport";

pub(crate) fn recorded_path_for_clipboard(path: &str, workspace_root: Option<&str>) -> String {
    let host_path = workspace_root.unwrap_or(path);
    let bytes = host_path.as_bytes();
    let windows = host_path.starts_with("\\\\")
        || (bytes.first().is_some_and(u8::is_ascii_alphabetic)
            && bytes.get(1) == Some(&b':')
            && (bytes.len() == 2 || matches!(bytes.get(2), Some(b'/' | b'\\'))));
    if windows {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    }
}

pub fn workspace_relative_label(path: &str, root: Option<&str>) -> String {
    let Some(root) = root.filter(|root| !root.is_empty()) else {
        return path.to_owned();
    };
    let windows = root.as_bytes().get(1) == Some(&b':') || root.starts_with("\\\\");
    if windows {
        let path_normalized = path.replace('\\', "/");
        let root_normalized = root.replace('\\', "/");
        let root_normalized = root_normalized.trim_end_matches('/');
        if let Some(prefix) = path_normalized.get(..root_normalized.len())
            && prefix.eq_ignore_ascii_case(root_normalized)
            && path_normalized.as_bytes().get(root_normalized.len()) == Some(&b'/')
        {
            return path_normalized[root_normalized.len() + 1..].to_owned();
        }
    } else if let Some(relative) = path
        .strip_prefix(root.trim_end_matches('/'))
        .and_then(|rest| rest.strip_prefix('/'))
        && !relative.is_empty()
    {
        return relative.to_owned();
    }
    path.to_owned()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecordedDiffBody {
    Patch(Vec<RecordedPatchFile>),
    Content {
        before: Option<String>,
        after: Option<String>,
    },
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedPatchFile {
    pub path: String,
    pub old_path: Option<String>,
    pub lines: Vec<DiffLine>,
}

#[derive(Default)]
pub(crate) struct RecordedDiffSyntax {
    old: HashMap<u64, Vec<HighlightSpan>>,
    new: HashMap<u64, Vec<HighlightSpan>>,
}

impl RecordedDiffSyntax {
    pub(crate) fn from_patch(file: &RecordedPatchFile, theme: SyntaxTheme) -> Self {
        let mut result = Self::default();
        let old_path = file.old_path.as_deref().unwrap_or(&file.path);
        for hunk in file.lines.split(|line| line.kind == DiffLineKind::Hunk) {
            Self::highlight_side(hunk, old_path, theme, true, &mut result.old);
            Self::highlight_side(hunk, &file.path, theme, false, &mut result.new);
        }
        result
    }

    fn highlight_side(
        lines: &[DiffLine],
        path: &str,
        theme: SyntaxTheme,
        old: bool,
        output: &mut HashMap<u64, Vec<HighlightSpan>>,
    ) {
        let language = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        let mut text = String::new();
        let mut rows = Vec::new();
        for line in lines {
            let number = if old { line.old_line } else { line.new_line };
            if let Some(number) = number {
                let start = text.len();
                let code = diff_line_text(line);
                text.push_str(code);
                rows.push((number, start, code.len()));
                text.push('\n');
            }
        }
        if rows.is_empty() {
            return;
        }
        text.pop();
        if let Ok(highlights) = highlight_document(language, &text, theme)
            && highlights.len() == rows.len()
        {
            for ((number, offset, length), mut spans) in rows.into_iter().zip(highlights) {
                if !spans
                    .iter()
                    .all(|span| span.bytes.start >= offset && span.bytes.end <= offset + length)
                {
                    continue;
                }
                for span in &mut spans {
                    span.bytes.start -= offset;
                    span.bytes.end -= offset;
                }
                output.insert(number, spans);
            }
        }
    }

    pub(crate) fn line(&self, line: &DiffLine, old: bool) -> &[HighlightSpan] {
        let (number, rows) = if old {
            (line.old_line, &self.old)
        } else {
            (line.new_line, &self.new)
        };
        number
            .and_then(|number| rows.get(&number))
            .map_or(&[], Vec::as_slice)
    }
}

#[derive(Default)]
pub(crate) struct RecordedDiffSyntaxCache {
    entries: VecDeque<(RecordedPatchFile, SyntaxTheme, Rc<RecordedDiffSyntax>)>,
}

impl RecordedDiffSyntaxCache {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(crate) fn get(
        &mut self,
        file: &RecordedPatchFile,
        theme: SyntaxTheme,
    ) -> Rc<RecordedDiffSyntax> {
        const MAX_CACHED_FILES: usize = 4;
        const MAX_HIGHLIGHT_BYTES: usize = 128 * 1024;
        if let Some(index) = self
            .entries
            .iter()
            .position(|(cached, cached_theme, _)| cached_theme == &theme && cached == file)
        {
            let entry = self.entries.remove(index).unwrap();
            let syntax = entry.2.clone();
            self.entries.push_front(entry);
            return syntax;
        }
        let bytes: usize = file.lines.iter().map(|line| line.text.len() + 1).sum();
        if bytes > MAX_HIGHLIGHT_BYTES {
            return Rc::new(RecordedDiffSyntax::default());
        }
        let syntax = Rc::new(RecordedDiffSyntax::from_patch(file, theme));
        self.entries
            .push_front((file.clone(), theme, syntax.clone()));
        self.entries.truncate(MAX_CACHED_FILES);
        syntax
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RecordedDiffLayout {
    #[default]
    Stacked,
    Split,
}

#[derive(Debug)]
pub enum RecordedDiffBlock<'a> {
    Header(&'a DiffLine),
    Context {
        old: &'a DiffLine,
        new: &'a DiffLine,
    },
    Change {
        old: Vec<&'a DiffLine>,
        new: Vec<&'a DiffLine>,
    },
}

pub fn diff_line_text(line: &DiffLine) -> &str {
    match line.kind {
        DiffLineKind::Add => line.text.strip_prefix('+').unwrap_or(&line.text),
        DiffLineKind::Delete => line.text.strip_prefix('-').unwrap_or(&line.text),
        DiffLineKind::Context => line.text.strip_prefix(' ').unwrap_or(&line.text),
        _ => &line.text,
    }
}

pub fn recorded_diff_blocks(
    lines: &[DiffLine],
    ignore_whitespace: bool,
) -> Vec<RecordedDiffBlock<'_>> {
    let mut result = Vec::new();
    let mut index = 0;
    let deadline = web_time::Instant::now() + Duration::from_millis(20);
    while index < lines.len() {
        if matches!(
            lines[index].kind,
            DiffLineKind::Hunk | DiffLineKind::Metadata
        ) {
            result.push(RecordedDiffBlock::Header(&lines[index]));
            index += 1;
            continue;
        }
        let start = index;
        while index < lines.len()
            && !matches!(
                lines[index].kind,
                DiffLineKind::Hunk | DiffLineKind::Metadata
            )
        {
            index += 1;
        }
        let hunk = &lines[start..index];
        if ignore_whitespace {
            let old = hunk
                .iter()
                .filter(|line| line.kind != DiffLineKind::Add)
                .collect::<Vec<_>>();
            let new = hunk
                .iter()
                .filter(|line| line.kind != DiffLineKind::Delete)
                .collect::<Vec<_>>();
            let normalized = |lines: &[&DiffLine]| {
                lines
                    .iter()
                    .map(|line| {
                        diff_line_text(line)
                            .chars()
                            .filter(|ch| !ch.is_whitespace())
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
            };
            let old_norm = normalized(&old);
            let new_norm = normalized(&new);
            for op in similar::capture_diff_slices_deadline(
                similar::Algorithm::Myers,
                &old_norm,
                &new_norm,
                Some(deadline),
            ) {
                let before = &old[op.old_range()];
                let after = &new[op.new_range()];
                if op.tag() == similar::DiffTag::Equal {
                    result.extend(
                        before
                            .iter()
                            .zip(after)
                            .map(|(&old, &new)| RecordedDiffBlock::Context { old, new }),
                    );
                } else {
                    result.push(RecordedDiffBlock::Change {
                        old: before.to_vec(),
                        new: after.to_vec(),
                    });
                }
            }
        } else {
            let mut rows = hunk.iter().peekable();
            while let Some(line) = rows.next() {
                if line.kind == DiffLineKind::Context {
                    result.push(RecordedDiffBlock::Context {
                        old: line,
                        new: line,
                    });
                    continue;
                }
                let mut old = Vec::new();
                let mut new = Vec::new();
                let mut next = Some(line);
                while let Some(line) = next {
                    match line.kind {
                        DiffLineKind::Delete => old.push(line),
                        DiffLineKind::Add => new.push(line),
                        _ => unreachable!(),
                    }
                    next = rows.next_if(|line| {
                        matches!(line.kind, DiffLineKind::Add | DiffLineKind::Delete)
                    });
                }
                result.push(RecordedDiffBlock::Change { old, new });
            }
        }
    }
    result
}

pub fn recorded_diff_stats(blocks: &[RecordedDiffBlock<'_>]) -> (usize, usize) {
    blocks
        .iter()
        .fold((0, 0), |(added, deleted), block| match block {
            RecordedDiffBlock::Change { old, new } => (added + new.len(), deleted + old.len()),
            _ => (added, deleted),
        })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub body: RecordedDiffBody,
    pub truncated: bool,
}

fn recorded_text(value: Option<&str>) -> (Option<&str>, bool) {
    match value.and_then(|text| text.strip_suffix(TRANSPORT_TRUNCATION)) {
        Some(text) => (Some(text), true),
        None => (value, false),
    }
}

fn patch_header_path(value: &str) -> Option<String> {
    let value = value.split('\t').next()?;
    let decoded: String = if value.starts_with('"') {
        serde_json::from_str(value).ok()?
    } else {
        value.to_owned()
    };
    if decoded == "/dev/null" {
        return None;
    }
    Some(
        decoded
            .strip_prefix("a/")
            .or_else(|| decoded.strip_prefix("b/"))
            .unwrap_or(&decoded)
            .to_owned(),
    )
}

fn complete_file_patch(files: &[RecordedPatchFile], item: &TurnItem) -> bool {
    !files.is_empty()
        && files.iter().all(|file| {
            let path = file.path.replace('\\', "/");
            let Some(change) = item.changes.iter().find(|change| {
                let recorded = change.path.replace('\\', "/");
                recorded == path || recorded.ends_with(&format!("/{path}"))
            }) else {
                return false;
            };
            let has_header = file.lines.iter().any(|line| {
                line.kind == DiffLineKind::Metadata
                    && (line.text.starts_with("--- ") || line.text.starts_with("+++ "))
            });
            let has_numbered_line = file
                .lines
                .iter()
                .any(|line| line.old_line.is_some() || line.new_line.is_some());
            has_header
                && has_numbered_line
                && file
                    .lines
                    .iter()
                    .all(|line| match change.operation.as_str() {
                        "add" => line.kind != DiffLineKind::Delete,
                        "delete" => line.kind != DiffLineKind::Add,
                        _ => true,
                    })
        })
}

fn patch_files(
    lines: Vec<DiffLine>,
    fallback: &str,
    old_path: Option<&str>,
) -> Vec<RecordedPatchFile> {
    let mut files = Vec::new();
    let mut file = RecordedPatchFile {
        path: fallback.to_owned(),
        old_path: old_path.map(str::to_owned),
        lines: Vec::new(),
    };
    for line in lines {
        if line.kind == DiffLineKind::Metadata {
            let begins_file = line.text.starts_with("diff --git ") && !file.lines.is_empty()
                || line.text.starts_with("--- ")
                    && file
                        .lines
                        .iter()
                        .any(|line| line.kind == DiffLineKind::Hunk);
            if begins_file {
                files.push(file);
                file = RecordedPatchFile {
                    path: fallback.to_owned(),
                    old_path: None,
                    lines: Vec::new(),
                };
            }
            if let Some(path) = line.text.strip_prefix("--- ") {
                file.old_path = patch_header_path(path);
                if let Some(path) = &file.old_path {
                    file.path = path.clone();
                }
            } else if let Some(path) = line.text.strip_prefix("+++ ")
                && let Some(path) = patch_header_path(path)
            {
                file.path = path;
            }
        }
        file.lines.push(line);
    }
    if !file.lines.is_empty() {
        files.push(file);
    }
    files
}

impl RecordedDiff {
    pub fn from_item(item: &TurnItem) -> Option<Self> {
        if item.item_type != "file_change" {
            return None;
        }
        let change = item.changes.first();
        let path = change
            .map(|c| c.path.clone())
            .or_else(|| item.file_name.clone())?;
        let old_path = change.and_then(|c| c.old_path.clone());
        let operation = change.map(|c| c.operation.as_str());
        let (patch, patch_truncated) = recorded_text(item.diff_str.as_deref());
        let (before, before_truncated) = recorded_text(item.old_str.as_deref());
        let (after, after_truncated) = recorded_text(item.new_str.as_deref());
        let body = if let Some(patch) = patch.filter(|patch| !patch.trim().is_empty()) {
            let files = patch_files(parse_unified_diff(patch), &path, old_path.as_deref());
            let files = match operation {
                Some("add" | "delete") if !complete_file_patch(&files, item) => {
                    let lines = if operation == Some("add") {
                        parse_diff_lines(None, None, Some(patch))
                    } else {
                        parse_diff_lines(None, Some(patch), None)
                    };
                    patch_files(lines, &path, old_path.as_deref())
                }
                _ => files,
            };
            RecordedDiffBody::Patch(files)
        } else {
            let before =
                before.or_else(|| (operation == Some("delete") && patch == Some("")).then_some(""));
            let after =
                after.or_else(|| (operation == Some("add") && patch == Some("")).then_some(""));
            if before.is_some() || after.is_some() {
                RecordedDiffBody::Content {
                    before: before.map(str::to_owned),
                    after: after.map(str::to_owned),
                }
            } else {
                RecordedDiffBody::Unavailable
            }
        };
        Some(Self {
            path,
            old_path,
            body,
            truncated: patch_truncated || before_truncated || after_truncated,
        })
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ThreadScope {
    pub environment_id: String,
    pub thread_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedDiffTarget {
    pub scope: ThreadScope,
    pub item_id: String,
}

impl RecordedDiffTarget {
    pub fn item<'a>(
        &self,
        scope: &ThreadScope,
        projection: &'a crate::wire::ThreadProjection,
    ) -> Option<&'a TurnItem> {
        if self.scope != *scope || projection.thread.id != scope.thread_id {
            return None;
        }
        projection
            .visible_turn_items
            .iter()
            .find(|row| {
                row.source_thread_id == scope.thread_id
                    && row.source_item_id == self.item_id
                    && row.item.item_type == "file_change"
            })
            .map(|row| &row.item)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiffSelection {
    Branch {
        base_ref: Option<String>,
    },
    Unstaged,
    Commit {
        sha: String,
        base_ref: Option<String>,
    },
    ToolCall {
        thread_id: String,
        item_id: String,
        revision: String,
    },
    Turn {
        turn_id: String,
        file_path: Option<String>,
        repository: Option<String>,
        reveal_request_id: u64,
    },
}

impl Default for DiffSelection {
    fn default() -> Self {
        Self::Branch { base_ref: None }
    }
}

#[derive(Default)]
struct ThreadDiffState {
    selection: DiffSelection,
    branch_base_ref: Option<String>,
}

#[derive(Default)]
pub struct DiffPanelState {
    threads: HashMap<ThreadScope, ThreadDiffState>,
}

impl DiffPanelState {
    pub fn selection(&self, scope: &ThreadScope) -> DiffSelection {
        self.threads
            .get(scope)
            .map(|thread| thread.selection.clone())
            .unwrap_or_default()
    }

    fn thread(&mut self, scope: &ThreadScope) -> &mut ThreadDiffState {
        self.threads.entry(scope.clone()).or_default()
    }

    pub fn select_branch(&mut self, scope: &ThreadScope) {
        let thread = self.thread(scope);
        thread.selection = DiffSelection::Branch {
            base_ref: thread.branch_base_ref.clone(),
        };
    }

    pub fn select_branch_base(&mut self, scope: &ThreadScope, base_ref: Option<&str>) {
        let thread = self.thread(scope);
        thread.branch_base_ref = base_ref
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        thread.selection = DiffSelection::Branch {
            base_ref: thread.branch_base_ref.clone(),
        };
    }

    pub fn select_unstaged(&mut self, scope: &ThreadScope) {
        self.thread(scope).selection = DiffSelection::Unstaged;
    }

    pub fn select_commit(&mut self, scope: &ThreadScope, sha: String) {
        let thread = self.thread(scope);
        thread.selection = DiffSelection::Commit {
            sha,
            base_ref: thread.branch_base_ref.clone(),
        };
    }

    pub fn select_tool_call(
        &mut self,
        scope: &ThreadScope,
        thread_id: String,
        item_id: String,
        revision: String,
    ) {
        self.thread(scope).selection = DiffSelection::ToolCall {
            thread_id,
            item_id,
            revision,
        };
    }

    pub fn select_turn(&mut self, scope: &ThreadScope, turn_id: String, file_path: Option<&str>) {
        let thread = self.thread(scope);
        let file_path = file_path
            .filter(|path| !path.trim().is_empty())
            .map(str::to_owned);
        let (reveal_request_id, repository) = match &thread.selection {
            DiffSelection::Turn {
                reveal_request_id,
                repository,
                ..
            } => (
                reveal_request_id + 1,
                if file_path.is_none() {
                    repository.clone()
                } else {
                    None
                },
            ),
            _ => (1, None),
        };
        thread.selection = DiffSelection::Turn {
            turn_id,
            file_path,
            repository,
            reveal_request_id,
        };
    }

    pub fn select_turn_repository(
        &mut self,
        scope: &ThreadScope,
        turn_id: String,
        repository: Option<String>,
    ) {
        let thread = self.thread(scope);
        let reveal_request_id = match &thread.selection {
            DiffSelection::Turn {
                reveal_request_id, ..
            } => *reveal_request_id,
            _ => 0,
        };
        thread.selection = DiffSelection::Turn {
            turn_id,
            repository,
            file_path: None,
            reveal_request_id,
        };
    }

    pub fn reconcile_turns(&mut self, scope: &ThreadScope, available: &[String]) {
        if let Some(thread) = self.threads.get_mut(scope)
            && let DiffSelection::Turn { turn_id, .. } = &mut thread.selection
            && !available.contains(turn_id)
            && let Some(latest) = available.first()
        {
            *turn_id = latest.clone();
        }
    }

    pub fn remove_thread(&mut self, scope: &ThreadScope) {
        self.threads.remove(scope);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_path_uses_the_owning_workspace_path_style() {
        assert_eq!(
            recorded_path_for_clipboard("src/math.ts", Some("/repo")),
            "src/math.ts"
        );
        assert_eq!(
            recorded_path_for_clipboard("src/math.ts", Some("C:\\repo")),
            "src\\math.ts"
        );
        assert_eq!(
            recorded_path_for_clipboard("src/math.ts", Some("C:relative")),
            "src/math.ts"
        );
        assert_eq!(
            recorded_path_for_clipboard("C:/repo/src/math.ts", None),
            "C:\\repo\\src\\math.ts"
        );
    }

    #[test]
    fn recorded_syntax_preserves_each_side_and_resets_at_partial_hunks() {
        let file = RecordedPatchFile {
            path: "example.ts".into(),
            old_path: None,
            lines: parse_unified_diff(
                "@@ -1,3 +1,3 @@\n-/* comment\n+const value = 0;\n sharedFunction();\n-*/\n+const other = 1;\n@@ -9 +9 @@\n const next = 2;",
            ),
        };
        let mut cache = RecordedDiffSyntaxCache::default();
        let dark = cache.get(&file, SyntaxTheme::Dark);
        let line = file
            .lines
            .iter()
            .find(|line| line.old_line == Some(2))
            .unwrap();
        let old = dark.line(line, true);
        let new = dark.line(line, false);
        assert_ne!(old, new);
        assert_eq!(old.first().unwrap().bytes.start, 0);
        assert_eq!(old.last().unwrap().bytes.end, diff_line_text(line).len());
        let second_hunk = file
            .lines
            .iter()
            .find(|line| line.old_line == Some(9))
            .unwrap();
        assert_eq!(dark.line(second_hunk, true), dark.line(second_hunk, false));
        assert!(!dark.line(second_hunk, true).is_empty());
        assert!(Rc::ptr_eq(&dark, &cache.get(&file, SyntaxTheme::Dark)));
        assert_ne!(
            dark.line(line, false),
            cache.get(&file, SyntaxTheme::Light).line(line, false)
        );
        cache.clear();
        assert!(!Rc::ptr_eq(&dark, &cache.get(&file, SyntaxTheme::Dark)));
    }

    #[test]
    fn recorded_blocks_keep_context_and_group_unequal_changes_for_split_view() {
        let lines = parse_unified_diff(
            "@@ -1,3 +1,4 @@\n unchanged\n-old one\n-old two\n+new one\n+new two\n+new three",
        );
        let blocks = recorded_diff_blocks(&lines, false);
        assert!(matches!(&blocks[0], RecordedDiffBlock::Header(_)));
        assert!(
            matches!(&blocks[1], RecordedDiffBlock::Context { old, new } if old.old_line == Some(1) && new.new_line == Some(1))
        );
        assert!(
            matches!(&blocks[2], RecordedDiffBlock::Change { old, new } if old.len() == 2 && new.len() == 3 && old[0].old_line == Some(2) && new[2].new_line == Some(4))
        );
        assert_eq!(recorded_diff_stats(&blocks), (3, 2));
    }

    #[test]
    fn whitespace_view_preserves_original_text_and_numbering() {
        let lines = parse_unified_diff(
            "@@ -1,3 +1,3 @@\n-a  b\n-unchanged value\n-old\n+a b\n+unchanged   value\n+new",
        );
        let blocks = recorded_diff_blocks(&lines, true);
        assert_eq!(recorded_diff_stats(&blocks), (1, 1));
        assert!(
            matches!(&blocks[1], RecordedDiffBlock::Context { old, new } if diff_line_text(old) == "a  b" && diff_line_text(new) == "a b" && old.old_line == Some(1) && new.new_line == Some(1))
        );
        assert!(
            matches!(&blocks[2], RecordedDiffBlock::Context { old, new } if diff_line_text(old) == "unchanged value" && diff_line_text(new) == "unchanged   value")
        );
        assert!(
            matches!(&blocks[3], RecordedDiffBlock::Change { old, new } if diff_line_text(old[0]) == "old" && diff_line_text(new[0]) == "new")
        );
        assert_eq!(
            recorded_diff_stats(&recorded_diff_blocks(&lines, false)),
            (3, 3)
        );
    }

    fn recorded(operation: &str, diff: &str) -> TurnItem {
        TurnItem {
            item_type: "file_change".into(),
            file_name: Some("file with spaces.ts".into()),
            diff_str: Some(diff.into()),
            changes: vec![crate::wire::FileChangeDetail {
                operation: operation.into(),
                path: "file with spaces.ts".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn raw_file_contents_are_not_mistaken_for_patch_syntax() {
        for operation in ["add", "delete"] {
            for source in [
                "first\nsecond",
                "@@ -0,0 +1 @@\n+content",
                "--- a/embedded\n+++ b/embedded\n@@ -1 +1 @@\n-before\n+after",
            ] {
                let diff = RecordedDiff::from_item(&recorded(operation, source)).unwrap();
                let RecordedDiffBody::Patch(files) = diff.body else {
                    panic!("expected patch")
                };
                assert_eq!(files[0].path, "file with spaces.ts");
                let lines = &files[0].lines;
                assert_eq!(lines.len(), source.lines().count());
                assert!(lines.iter().all(|line| line.kind
                    == if operation == "add" {
                        DiffLineKind::Add
                    } else {
                        DiffLineKind::Delete
                    }));
                assert_eq!(
                    lines
                        .iter()
                        .map(|line| &line.text[1..])
                        .collect::<Vec<_>>()
                        .join("\n"),
                    source
                );
            }
        }
    }

    #[test]
    fn preserves_actual_patches_renames_and_truncation() {
        let mut item = recorded(
            "add",
            "diff --git \"a/file with spaces.ts\" \"b/file with spaces.ts\"\n--- /dev/null\n+++ \"b/file with spaces.ts\"\n@@ -0,0 +1 @@\n+content",
        );
        let diff = RecordedDiff::from_item(&item).unwrap();
        let RecordedDiffBody::Patch(files) = diff.body else {
            panic!("expected patch")
        };
        assert_eq!(files[0].path, "file with spaces.ts");
        assert_eq!(files[0].lines.last().unwrap().new_line, Some(1));
        item.changes[0].operation = "update".into();
        item.changes[0].old_path = Some("old.ts".into());
        item.diff_str = Some(format!(
            "@@ -3 +5 @@\n-before\n+after{TRANSPORT_TRUNCATION}"
        ));
        let diff = RecordedDiff::from_item(&item).unwrap();
        assert!(diff.truncated);
        let RecordedDiffBody::Patch(files) = diff.body else {
            panic!("expected patch")
        };
        assert_eq!(files[0].old_path.as_deref(), Some("old.ts"));
        assert_eq!(files[0].lines.last().unwrap().text, "+after");
    }

    #[test]
    fn retains_each_file_in_a_mixed_add_delete_patch() {
        let mut item = recorded(
            "add",
            "--- /dev/null\n+++ b/file with spaces.ts\n@@ -0,0 +1 @@\n+first\n--- a/removed.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-second",
        );
        item.changes.push(crate::wire::FileChangeDetail {
            operation: "delete".into(),
            path: "removed.ts".into(),
            ..Default::default()
        });
        let RecordedDiffBody::Patch(files) = RecordedDiff::from_item(&item).unwrap().body else {
            panic!("expected patch")
        };
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "file with spaces.ts");
        assert_eq!(files[1].path, "removed.ts");
        assert!(
            files[1]
                .lines
                .iter()
                .any(|line| line.kind == DiffLineKind::Delete && line.old_line == Some(1))
        );
    }

    #[test]
    fn preserves_empty_recorded_content_and_does_not_invent_a_patch() {
        let mut item = recorded("delete", "");
        assert_eq!(
            RecordedDiff::from_item(&item).unwrap().body,
            RecordedDiffBody::Content {
                before: Some("".into()),
                after: None
            }
        );
        item.diff_str = None;
        item.new_str = Some(format!("content{TRANSPORT_TRUNCATION}"));
        let diff = RecordedDiff::from_item(&item).unwrap();
        assert!(diff.truncated);
        assert_eq!(
            diff.body,
            RecordedDiffBody::Content {
                before: None,
                after: Some("content".into())
            }
        );
    }

    #[test]
    fn display_paths_are_relative_only_to_their_own_workspace() {
        assert_eq!(
            workspace_relative_label("/repo/src/a.ts", Some("/repo/")),
            "src/a.ts"
        );
        assert_eq!(
            workspace_relative_label("/repo-other/a.ts", Some("/repo")),
            "/repo-other/a.ts"
        );
        assert_eq!(
            workspace_relative_label("C:\\Repo\\src\\a.ts", Some("c:\\repo")),
            "src/a.ts"
        );
        assert_eq!(
            workspace_relative_label("/repo/back\\slash.ts", Some("/repo")),
            "back\\slash.ts"
        );
    }

    #[test]
    fn selected_recorded_diff_is_never_resolved_from_another_environment_or_thread() {
        let current = scope("one");
        let target = RecordedDiffTarget {
            scope: current.clone(),
            item_id: "item".into(),
        };
        let mut projection = crate::wire::ThreadProjection {
            thread: crate::wire::ThreadShell {
                id: current.thread_id.clone(),
                ..Default::default()
            },
            visible_turn_items: vec![crate::wire::VisibleTurnItem {
                source_thread_id: current.thread_id.clone(),
                source_item_id: "item".into(),
                item: recorded("update", "@@ -1 +1 @@\n-a\n+b"),
                position: 0,
                visibility: "visible".into(),
            }],
            ..Default::default()
        };
        assert!(target.item(&current, &projection).is_some());
        assert!(target.item(&scope("two"), &projection).is_none());
        projection.visible_turn_items[0].source_thread_id = "different-thread".into();
        assert!(target.item(&current, &projection).is_none());
    }

    fn scope(environment: &str) -> ThreadScope {
        ThreadScope {
            environment_id: environment.into(),
            thread_id: "thread".into(),
        }
    }

    #[test]
    fn remembers_branch_selection_across_other_diff_scopes() {
        let thread = scope("one");
        let mut panel = DiffPanelState::default();
        panel.select_branch_base(&thread, Some(" main "));
        panel.select_unstaged(&thread);
        panel.select_commit(&thread, "commit".into());
        assert_eq!(
            panel.selection(&thread),
            DiffSelection::Commit {
                sha: "commit".into(),
                base_ref: Some("main".into()),
            }
        );
        panel.select_tool_call(&thread, "child".into(), "item".into(), "1".into());
        panel.reconcile_turns(&thread, &["latest".into()]);
        assert!(matches!(
            panel.selection(&thread),
            DiffSelection::ToolCall { .. }
        ));
        panel.select_branch(&thread);
        assert_eq!(
            panel.selection(&thread),
            DiffSelection::Branch {
                base_ref: Some("main".into()),
            }
        );
        assert_eq!(panel.selection(&scope("two")), DiffSelection::default());
    }

    #[test]
    fn keeps_repository_until_a_file_is_requested_and_preserves_path_whitespace() {
        let thread = scope("one");
        let mut panel = DiffPanelState::default();
        panel.select_turn_repository(&thread, "run-1".into(), Some("api".into()));
        panel.select_turn(&thread, "run-2".into(), None);
        assert_eq!(
            panel.selection(&thread),
            DiffSelection::Turn {
                turn_id: "run-2".into(),
                repository: Some("api".into()),
                file_path: None,
                reveal_request_id: 1,
            }
        );
        panel.select_turn(&thread, "run-2".into(), Some(" notes.txt "));
        assert_eq!(
            panel.selection(&thread),
            DiffSelection::Turn {
                turn_id: "run-2".into(),
                repository: None,
                file_path: Some(" notes.txt ".into()),
                reveal_request_id: 2,
            }
        );
    }

    #[test]
    fn reconciles_removed_turn_only_with_available_replacement() {
        let thread = scope("one");
        let mut panel = DiffPanelState::default();
        panel.select_turn(&thread, "old".into(), Some("fixture.txt"));
        panel.reconcile_turns(&thread, &[]);
        assert!(matches!(
            panel.selection(&thread),
            DiffSelection::Turn { turn_id, .. } if turn_id == "old"
        ));
        panel.reconcile_turns(&thread, &["latest".into()]);
        assert_eq!(
            panel.selection(&thread),
            DiffSelection::Turn {
                turn_id: "latest".into(),
                repository: None,
                file_path: Some("fixture.txt".into()),
                reveal_request_id: 1,
            }
        );
        panel.remove_thread(&thread);
        assert_eq!(panel.selection(&thread), DiffSelection::default());
    }
}
