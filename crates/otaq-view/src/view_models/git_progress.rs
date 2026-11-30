//! What the card and the Merging dialog say while Approve & merge or a start runs its git steps: the step git is
//! really on, and while one of the user's hooks runs, which one and for how long ("Merging · running your pre-commit
//! hook · 40 s"). Otaq never stops a hook on its own, so the time only grows; the page asks again every second
//! while a hook runs ([`crate::view_models::board_page::BoardPage::seconds`]).

use otaq_core::domain::{GitHookRunning, GitOperation, GitProgress};
use otaq_core::git::GitStep;

/// The card's head while a merge runs its git steps (and the Merge check): "Merging…".
pub const MERGING: &str = "Merging";
/// The card's head while a start runs its git steps.
pub const STARTING: &str = "Starting";

/// A step as the card says it, after "Merging · " or "Starting · ": "squashing into main".
pub fn step_words(step: GitStep, target: &str) -> String {
    match step {
        GitStep::AddWorktree => "making its worktree".to_owned(),
        GitStep::SaveUncommitted => "keeping its uncommitted files aside".to_owned(),
        GitStep::UpdateBranch => format!("merging {target} into the branch"),
        GitStep::RestoreUncommitted => "putting its uncommitted files back".to_owned(),
        GitStep::UpdateTarget => format!("bringing {target} up to date"),
        GitStep::PrepareScratch => "preparing the scratch worktree".to_owned(),
        GitStep::Squash => format!("squashing into {target}"),
        GitStep::Commit => format!("committing to {target}"),
        GitStep::MergeCheck => "running the merge check".to_owned(),
        GitStep::MoveTarget => format!("moving {target} to the new commit"),
        GitStep::Reword => "rewording the commits".to_owned(),
    }
}

/// Whether the running hook's line names its folder: only where it runs in the user's own folder rather than in
/// Otaq's worktrees (the post-merge hook that runs where the target branch moves).
pub fn names_folder(step: Option<GitStep>) -> bool {
    step.is_some_and(GitStep::runs_in_users_folder)
}

/// "40 s", "1 min 5 s", "12 min": how long a hook has run.
pub fn seconds(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) if m < 10 => format!("{m} min {s} s"),
        (m, _) => format!("{m} min"),
    }
}

/// "running your pre-commit hook · 40 s"; with its folder named, "running your post-merge hook in ~/shop-web · 20 s".
pub fn hook_line(hook: &GitHookRunning, step: Option<GitStep>, now_ms: i64) -> String {
    let place = match names_folder(step) {
        true => format!(" in {}", hook.folder),
        false => String::new(),
    };
    format!(
        "running your {} hook{place} \u{b7} {}",
        hook.name,
        seconds(now_ms - hook.since_ms)
    )
}

/// The card's head for the operation: "Merging", "Starting".
pub fn head(progress: &GitProgress) -> &'static str {
    match progress.operation {
        GitOperation::Merge => MERGING,
        GitOperation::Start => STARTING,
    }
}

/// The card's line: "Merging · running your pre-commit hook · 40 s" while a hook runs, else the step,
/// "Merging · squashing into main", "Starting · making its worktree"; only the head before the first step.
pub fn card_line(progress: &GitProgress, now_ms: i64) -> String {
    let head = head(progress);
    let what = match (&progress.hook, progress.step) {
        (Some(hook), step) => Some(hook_line(hook, step, now_ms)),
        (None, Some(step)) => Some(step_words(step, &progress.target)),
        (None, None) => None,
    };
    match what {
        Some(what) => format!("{head} \u{b7} {what}"),
        None => format!("{head}\u{2026}"),
    }
}

/// "preparing backend, frontend" while Approve & merge of a ticket with several repos prepares them, "landing backend,
/// frontend" once the targets move (tuq 136, E4-A: no order, no count of landed repos); `None` for one repo.
pub fn repos_words(ticket: &otaq_core::board::tickets::Ticket) -> Option<String> {
    let progress = ticket
        .flags
        .git
        .as_ref()
        .filter(|g| g.operation == GitOperation::Merge)?;
    let names: Vec<&str> = ticket
        .repos
        .iter()
        .filter(|r| r.merge_step.is_some())
        .map(|r| r.name.as_str())
        .collect();
    if names.is_empty() {
        return None;
    }
    use otaq_core::domain::RepoMergeStep as Step;
    let landing = ticket
        .repos
        .iter()
        .any(|r| matches!(r.merge_step, Some(Step::Landing | Step::Landed)));
    let verb = match progress.step {
        Some(GitStep::MoveTarget) => "landing",
        _ if landing => "landing",
        _ => "preparing",
    };
    Some(format!("{verb} {}", names.join(", ")))
}

/// [`card_line`] for `ticket`: with several repos, "Merging · preparing backend, frontend" in place of the step (a
/// running hook still says which), else the one repo's line as today.
pub fn ticket_line(
    ticket: &otaq_core::board::tickets::Ticket,
    progress: &GitProgress,
    now_ms: i64,
) -> String {
    match repos_words(ticket) {
        Some(words) if progress.hook.is_none() => format!("{} \u{b7} {words}", head(progress)),
        _ => card_line(progress, now_ms),
    }
}

/// Whether a running hook's time shows: the page asks again every second meanwhile.
pub fn shows_seconds(progress: Option<&GitProgress>) -> bool {
    progress.is_some_and(|p| p.hook.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merging(step: Option<GitStep>, hook: Option<&str>) -> GitProgress {
        GitProgress {
            operation: GitOperation::Merge,
            target: "main".into(),
            step,
            earlier: Vec::new(),
            hook: hook.map(|name| GitHookRunning {
                name: name.into(),
                folder: "~/code/shop-web".into(),
                since_ms: 1_000,
            }),
        }
    }

    #[test]
    fn the_card_says_the_hook_that_runs_and_for_how_long() {
        let p = merging(Some(GitStep::Commit), Some("pre-commit"));
        assert_eq!(
            card_line(&p, 41_000),
            "Merging \u{b7} running your pre-commit hook \u{b7} 40 s"
        );
        assert_eq!(
            card_line(&p, 66_500),
            "Merging \u{b7} running your pre-commit hook \u{b7} 1 min 5 s"
        );
        assert!(shows_seconds(Some(&p)));
    }

    #[test]
    fn without_a_hook_the_card_says_the_step() {
        let p = merging(Some(GitStep::Squash), None);
        assert_eq!(card_line(&p, 0), "Merging \u{b7} squashing into main");
        assert!(!shows_seconds(Some(&p)));
        assert_eq!(card_line(&merging(None, None), 0), "Merging\u{2026}");
        let start = GitProgress {
            operation: GitOperation::Start,
            step: Some(GitStep::AddWorktree),
            ..merging(None, None)
        };
        assert_eq!(card_line(&start, 0), "Starting \u{b7} making its worktree");
    }

    /// Several repos (tuq 136, E4-A): "Merging · preparing backend, frontend", then "landing" once the targets move;
    /// a running hook still says which. One repo reads as today.
    #[test]
    fn a_merge_across_repos_names_the_repos_it_prepares() {
        use otaq_core::board::tickets::TicketRepoInfo;
        let mut t = crate::view_models::card_fixtures::ticket(
            "SHOP-40",
            "Avatar",
            otaq_core::domain::Status::WaitingForYou,
        );
        let repo = |name: &str, preparing: bool| TicketRepoInfo {
            repo: name.into(),
            name: name.into(),
            merge_step: preparing.then_some(otaq_core::domain::RepoMergeStep::Preparing),
            ..Default::default()
        };
        t.repos = vec![
            repo("backend", true),
            repo("frontend", true),
            repo("admin", false),
        ];
        let p = merging(Some(GitStep::Squash), None);
        t.flags.git = Some(p.clone());
        assert_eq!(
            ticket_line(&t, &p, 0),
            "Merging \u{b7} preparing backend, frontend"
        );
        let landing = merging(Some(GitStep::MoveTarget), None);
        t.flags.git = Some(landing.clone());
        assert_eq!(
            ticket_line(&t, &landing, 0),
            "Merging \u{b7} landing backend, frontend"
        );
        let hook = merging(Some(GitStep::Commit), Some("pre-commit"));
        t.flags.git = Some(hook.clone());
        assert!(ticket_line(&t, &hook, 41_000).contains("pre-commit hook"));

        let one = crate::view_models::card_fixtures::ticket(
            "SHOP-1",
            "Calc",
            otaq_core::domain::Status::WaitingForYou,
        );
        assert_eq!(ticket_line(&one, &p, 0), card_line(&p, 0));
    }

    #[test]
    fn the_post_merge_hook_in_the_users_folder_names_the_folder() {
        let p = merging(Some(GitStep::MoveTarget), Some("post-merge"));
        assert_eq!(
            card_line(&p, 21_000),
            "Merging \u{b7} running your post-merge hook in ~/code/shop-web \u{b7} 20 s"
        );
        // Hooks in Otaq's own worktrees don't name where they run.
        let commit = merging(Some(GitStep::Commit), Some("post-merge"));
        assert!(!card_line(&commit, 21_000).contains(" in "));
    }

    #[test]
    fn times_read_in_seconds_then_minutes() {
        assert_eq!(seconds(0), "0 s");
        assert_eq!(seconds(59_999), "59 s");
        assert_eq!(seconds(120_000), "2 min");
        assert_eq!(seconds(9 * 60_000 + 59_000), "9 min 59 s");
        assert_eq!(seconds(12 * 60_000 + 30_000), "12 min");
    }
}
