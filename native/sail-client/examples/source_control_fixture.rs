use sail_client::source_control::{
    ChangeRequestTerm, DisabledReason, MenuItem, PresentationInput, QuickHint, QuickLabel,
    QuickPresentation,
};
use serde_json::{Value, json};
use std::io::stdin;

fn term(term: ChangeRequestTerm) -> (&'static str, &'static str) {
    match term {
        ChangeRequestTerm::PullRequest => ("PR", "pull request"),
        ChangeRequestTerm::MergeRequest => ("MR", "merge request"),
        ChangeRequestTerm::ChangeRequest => ("change request", "change request"),
    }
}

fn label(value: QuickLabel, short: &str) -> String {
    use QuickLabel::*;
    match value {
        Commit => "Commit".into(),
        Push => "Push".into(),
        Pull => "Pull".into(),
        Publish => "Publish repository".into(),
        CommitPush => "Commit & push".into(),
        CommitPushRequest => format!("Commit, push & {short}"),
        PushCreateRequest => format!("Push & create {short}"),
        CreateRequest => format!("Create {short}"),
    }
}

fn reason(value: DisabledReason, long: &str) -> String {
    use DisabledReason::*;
    match value {
        Busy => "Git action in progress.".into(),
        Clean => "Worktree is clean. Make changes before committing.".into(),
        DetachedPush => "Detached HEAD: check out a branch before pushing.".into(),
        BehindPush => "Branch is behind upstream. Pull/rebase before pushing.".into(),
        NoCommitsToPush => "No local commits to push.".into(),
        DetachedRequest => format!("Detached HEAD: check out a branch before creating a {long}."),
        NoCommitsForRequest => format!("No local commits to include in a {long}."),
        BehindRequest => {
            format!("Branch is behind upstream. Pull/rebase before creating a {long}.")
        }
    }
}

fn snapshot(input: PresentationInput) -> Value {
    let presentation = input.presentation();
    let (short, long) = term(presentation.terminology);
    let menu: Vec<_> = presentation
        .menu
        .into_iter()
        .map(|item| {
            let (id, label, dialog) = match item.item {
                MenuItem::Commit => ("commit", "Commit".into(), "commit"),
                MenuItem::Push => ("push", "Push".into(), "push"),
                MenuItem::CreateRequest => ("pr", format!("Create {short}"), "create_pr"),
            };
            json!({
                "id": id, "label": label, "disabled": item.disabled_reason.is_some(),
                "icon": id, "kind": "open_dialog", "dialogAction": dialog,
                "reason": item.disabled_reason.map(|value| reason(value, long))
            })
        })
        .collect();
    let quick = match presentation.quick {
        QuickPresentation::Hint(hint) => {
            let (label, hint) = match hint {
                QuickHint::Busy => ("Commit", "Git action in progress.".into()),
                QuickHint::Unavailable => ("Commit", "Git status is unavailable.".into()),
                QuickHint::Detached => (
                    "Commit",
                    format!("Create and checkout a ref before pushing or opening a {long}."),
                ),
                QuickHint::NoLocalCommits => ("Push", "No local commits to push.".into()),
                QuickHint::Diverged => (
                    "Sync ref",
                    "Branch has diverged from upstream. Rebase/merge first.".into(),
                ),
                QuickHint::UpToDate => ("Commit", "Branch is up to date. No action needed.".into()),
            };
            json!({"label": label, "disabled": true, "kind": "show_hint", "hint": hint})
        }
        QuickPresentation::Available(value) => {
            use QuickLabel::*;
            let (kind, action) = match value {
                Commit => ("run_action", Some("commit")),
                Push => ("run_action", Some("push")),
                Pull => ("run_pull", None),
                Publish => ("open_publish", None),
                CommitPush => ("run_action", Some("commit_push")),
                CommitPushRequest => ("run_action", Some("commit_push_pr")),
                PushCreateRequest | CreateRequest => ("run_action", Some("create_pr")),
            };
            let mut result = json!({"label": label(value, short), "disabled": false, "kind": kind});
            if let Some(action) = action {
                result["action"] = json!(action);
            }
            result
        }
    };
    json!({"menu": menu, "quick": quick, "hasUsableMenuContent": presentation.has_usable_menu_content})
}

fn main() -> anyhow::Result<()> {
    let inputs: Vec<PresentationInput> = serde_json::from_reader(stdin().lock())?;
    let snapshots: Vec<_> = inputs.into_iter().map(snapshot).collect();
    serde_json::to_writer(std::io::stdout().lock(), &snapshots)?;
    Ok(())
}
