use serde::Deserialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeRequestTerm {
    PullRequest,
    MergeRequest,
    ChangeRequest,
}

impl ChangeRequestTerm {
    pub fn for_provider(kind: Option<&str>) -> Self {
        match kind {
            Some("gitlab") => Self::MergeRequest,
            None
            | Some(
                "github" | "cursor-origin" | "gitcafe" | "tanstack-source" | "forgejo"
                | "bitbucket" | "azure-devops",
            ) => Self::PullRequest,
            Some(_) => Self::ChangeRequest,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub kind: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ChangeRequestState {
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Deserialize)]
pub struct ChangeRequest {
    pub state: ChangeRequestState,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryStatus {
    pub source_control_provider: Option<Provider>,
    pub ref_name: Option<String>,
    pub has_working_tree_changes: bool,
    pub has_upstream: bool,
    pub ahead_count: u32,
    pub behind_count: u32,
    pub ahead_of_default_count: Option<u32>,
    pub pr: Option<ChangeRequest>,
}

impl RepositoryStatus {
    fn open_request(&self) -> bool {
        self.pr
            .as_ref()
            .is_some_and(|request| request.state == ChangeRequestState::Open)
    }

    fn default_delta(&self) -> bool {
        self.ahead_of_default_count.unwrap_or(self.ahead_count) > 0
    }

    pub fn terminology(&self) -> ChangeRequestTerm {
        ChangeRequestTerm::for_provider(
            self.source_control_provider
                .as_ref()
                .map(|p| p.kind.as_str()),
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuItem {
    Commit,
    Push,
    CreateRequest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisabledReason {
    Busy,
    Clean,
    DetachedPush,
    BehindPush,
    NoCommitsToPush,
    DetachedRequest,
    NoCommitsForRequest,
    BehindRequest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuPresentation {
    pub item: MenuItem,
    pub disabled_reason: Option<DisabledReason>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuickLabel {
    Commit,
    Push,
    Pull,
    Publish,
    CommitPush,
    CommitPushRequest,
    PushCreateRequest,
    CreateRequest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuickHint {
    Busy,
    Unavailable,
    Detached,
    NoLocalCommits,
    Diverged,
    UpToDate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuickPresentation {
    Hint(QuickHint),
    Available(QuickLabel),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresentationInput {
    pub status: Option<RepositoryStatus>,
    pub is_busy: bool,
    pub is_default_ref: bool,
    pub has_primary_remote: bool,
    pub can_write_source_control: bool,
    pub can_publish_repository: bool,
    pub has_notice: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct SourceControlPresentation {
    pub terminology: ChangeRequestTerm,
    pub menu: Vec<MenuPresentation>,
    pub quick: QuickPresentation,
    pub has_usable_menu_content: bool,
}

impl PresentationInput {
    pub fn presentation(&self) -> SourceControlPresentation {
        let menu = self.menu();
        let quick = self.quick();
        let has_usable_menu_content = self.can_publish_repository
            || self.has_notice
            || (self.can_write_source_control
                && menu.iter().any(|item| item.disabled_reason.is_none()));
        SourceControlPresentation {
            terminology: self.status.as_ref().map_or(
                ChangeRequestTerm::PullRequest,
                RepositoryStatus::terminology,
            ),
            menu,
            quick,
            has_usable_menu_content,
        }
    }

    fn menu(&self) -> Vec<MenuPresentation> {
        use DisabledReason::*;
        use MenuItem::*;
        let Some(status) = &self.status else {
            return Vec::new();
        };
        let item = |item, reason| MenuPresentation {
            item,
            disabled_reason: if self.is_busy { Some(Busy) } else { reason },
        };
        let mut items = vec![item(
            Commit,
            (!status.has_working_tree_changes).then_some(Clean),
        )];
        if !self.has_primary_remote {
            return items;
        }
        items.push(item(
            Push,
            if status.ref_name.is_none() {
                Some(DetachedPush)
            } else if status.behind_count > 0 {
                Some(BehindPush)
            } else if status.ahead_count == 0 {
                Some(NoCommitsToPush)
            } else {
                None
            },
        ));
        if !status.open_request() {
            items.push(item(
                CreateRequest,
                if status.ref_name.is_none() {
                    Some(DetachedRequest)
                } else if !status.default_delta() {
                    Some(NoCommitsForRequest)
                } else if status.behind_count > 0 {
                    Some(BehindRequest)
                } else {
                    None
                },
            ));
        }
        items
    }

    fn quick(&self) -> QuickPresentation {
        use QuickHint::*;
        use QuickLabel::*;
        use QuickPresentation::*;
        if self.is_busy {
            return Hint(Busy);
        }
        let Some(status) = &self.status else {
            return Hint(Unavailable);
        };
        if status.ref_name.is_none() {
            return Hint(Detached);
        }
        let ahead = status.ahead_count > 0;
        let behind = status.behind_count > 0;
        let push_only = status.open_request() || self.is_default_ref;
        let push = || Available(if push_only { Push } else { PushCreateRequest });
        if status.has_working_tree_changes {
            return Available(
                if behind || (!status.has_upstream && !self.has_primary_remote) {
                    Commit
                } else if push_only {
                    CommitPush
                } else {
                    CommitPushRequest
                },
            );
        }
        if !status.has_upstream {
            if !self.has_primary_remote {
                return Available(Publish);
            }
            if ahead {
                return push();
            }
            return if status.open_request() {
                Hint(UpToDate)
            } else {
                Hint(NoLocalCommits)
            };
        }
        if ahead && behind {
            return Hint(Diverged);
        }
        if behind {
            return Available(Pull);
        }
        if ahead {
            return push();
        }
        if !status.open_request() && status.default_delta() && !self.is_default_ref {
            return Available(CreateRequest);
        }
        Hint(UpToDate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> RepositoryStatus {
        RepositoryStatus {
            source_control_provider: None,
            ref_name: Some("fixture".into()),
            has_working_tree_changes: false,
            has_upstream: true,
            ahead_count: 0,
            behind_count: 0,
            ahead_of_default_count: None,
            pr: None,
        }
    }

    fn input(status: RepositoryStatus) -> PresentationInput {
        PresentationInput {
            status: Some(status),
            is_busy: false,
            is_default_ref: false,
            has_primary_remote: true,
            can_write_source_control: false,
            can_publish_repository: false,
            has_notice: false,
        }
    }

    #[test]
    fn read_only_menu_preserves_disabled_action_explanations() {
        let mut status = status();
        status.has_working_tree_changes = true;
        status.behind_count = 2;
        let input = input(status);
        let presentation = input.presentation();
        assert_eq!(
            presentation.quick,
            QuickPresentation::Available(QuickLabel::Commit)
        );
        assert_eq!(
            presentation.menu[1].disabled_reason,
            Some(DisabledReason::BehindPush)
        );
        assert!(!presentation.has_usable_menu_content);
    }

    #[test]
    fn synced_feature_with_default_delta_offers_review_presentation() {
        let mut status = status();
        status.ahead_of_default_count = Some(3);
        let presentation = input(status).presentation();
        assert_eq!(
            presentation.quick,
            QuickPresentation::Available(QuickLabel::CreateRequest)
        );
        assert_eq!(presentation.menu[2].disabled_reason, None);
    }

    #[test]
    fn busy_and_missing_status_are_distinct() {
        let mut input = input(status());
        input.status = None;
        assert_eq!(
            input.presentation().quick,
            QuickPresentation::Hint(QuickHint::Unavailable)
        );
        input.is_busy = true;
        assert_eq!(
            input.presentation().quick,
            QuickPresentation::Hint(QuickHint::Busy)
        );
        assert!(input.presentation().menu.is_empty());
    }
}
