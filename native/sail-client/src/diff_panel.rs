use std::collections::HashMap;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ThreadScope {
    pub environment_id: String,
    pub thread_id: String,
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
