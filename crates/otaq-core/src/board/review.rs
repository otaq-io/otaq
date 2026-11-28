//! `otaq stage next` (and its other name `otaq review submit`; REV-07, AGM-10; d0050, d0004, d0108): the agent ends
//! its Agent stage with a summary and the ticket moves to the next stage: **Ready for Review** on the default flow.
//!
//! It is **refused while the worktree has uncommitted files**, tracked or untracked: "2 files are not committed.
//! Commit them, or discard them if they're scratch files"; with several repos, in any of them, naming each ("… not
//! committed in frontend", tuq 122). The agent commits through the Commit skill; Otaq never commits by itself
//! (GIT-08). Otaq runs no tests or checks of its own (P5).
//!
//! On submit the service records the review head (`review_head_sha`, the worktree's `HEAD`, in each repo's row) and
//! when the ticket entered review (`review_entered_at`), for "changed since you reviewed it" later (T-0097), which
//! compares every repo and names those that changed. The summary is the agent's
//! comment on the ticket (CMT-05), posted with the move; History records `review_submitted` ("Submitted for review")
//! when the next stage is a human check, else `stage_finished` ("Finished Dev", Q263).

use std::path::Path;

use serde_json::json;

use super::hand_over::HandOver;
use super::tickets::{EventKind, Ticket, record_event};
use super::wait::{BindQueued, Cause, WaitKind};
use super::{Board, BoardError, Refusal};
use crate::domain::{Actor, ReviewEntry, Status};
use crate::flow::engine::Move;
use crate::repos::heads::nested_within;
use crate::repos::{Heads, RepoHead};
use crate::signals::LIVE;
use crate::store::now_ms;
use crate::store::tickets::{set_queued, set_state_since};

/// The statuses the user can submit from: the agent isn't mid-turn (CLS-05).
pub const USER_SUBMITS_FROM: &[Status] = &[
    Status::Idle,
    Status::AsksYou,
    Status::NeedsYou,
    Status::Interrupted,
];

/// The user's Move to next stage only when the agent isn't mid-turn (CLS-05): "SHOP-19 can't move to the next stage
/// now: its agent is in the middle of a turn".
pub fn user_may_submit(ticket: &Ticket) -> Result<(), BoardError> {
    if USER_SUBMITS_FROM.contains(&ticket.status) {
        return Ok(());
    }
    let why = match ticket.status {
        Status::Working | Status::WorkingInBackground => {
            "its agent is in the middle of a turn".to_owned()
        }
        other => format!("it is {}", other.label()),
    };
    Err(BoardError::refused(
        Refusal::MoveRefused,
        format!("{} can't move to the next stage now: {why}", ticket.key),
    ))
}

/// What History records for a user's Move to next stage; the user's note is their comment (CMT-05).
pub const SUBMITTED_BY_YOU: &str = "Submitted by you";

/// How an agent's stage ended (`otaq stage next` / `stage done`, AGM-10): the ticket afterwards and what the agent
/// is told.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StageEnded {
    pub ticket: Ticket,
    pub text: String,
}

/// What `otaq stage next` answers (AGM-10), from the ticket `before` and `after` the move: the stage it finished and
/// where it is now. "Finished Dev. Validate is running; the result will come back to you here. End your turn." /
/// "Finished Dev. SHOP-18 is Ready for Review." / "Finished Product spec. Dev starts next; end your turn." An agent
/// check held before its checker started (`held`: the agent it waits for) waits instead: "Finished Dev. Validate
/// waits for Codex checker; the result will come back to you here once it runs. End your turn."
pub fn stage_next_text(
    flow: &crate::flow::Flow,
    before: &Ticket,
    after: &Ticket,
    held: Option<&str>,
) -> String {
    let name = |place: &crate::domain::Place| {
        place
            .stage()
            .map(|id| flow.stage(id).map_or(id, |s| s.name.as_str()).to_owned())
    };
    let finished = name(&before.place).unwrap_or_else(|| "the stage".to_owned());
    let next = after.place.stage().and_then(|id| flow.stage(id));
    let next_name = name(&after.place).unwrap_or_default();
    let now = match next {
        // Waiting before the next Agent stage: its id is the place's `stage_id` (`stage()` is only a stage it is in).
        _ if after.place.is_waiting() => {
            let waiting = after
                .place
                .stage_id()
                .map(|id| flow.stage(id).map_or(id, |s| s.name.as_str()));
            format!(
                "{} starts next; end your turn.",
                waiting.unwrap_or("The next stage")
            )
        }
        Some(stage) if stage.is_agent_check() => match held {
            Some(agent) => format!(
                "{next_name} waits for {agent}; the result will come back to you here once it runs. End your turn."
            ),
            None => format!(
                "{next_name} is running; the result will come back to you here. End your turn."
            ),
        },
        Some(stage) if stage.is_human_check() => {
            format!("{} is Ready for {next_name}.", after.key)
        }
        Some(_) => format!("{next_name} is next; end your turn."),
        None => format!("{} is {}.", after.key, after.status.label()),
    };
    format!("Finished {finished}. {now}")
}

/// What `otaq stage done` answers (AGM-10): "SHOP-18 is Done: nothing to merge. End your turn."
pub fn stage_done_text(after: &Ticket) -> String {
    format!("{} is Done: nothing to merge. End your turn.", after.key)
}

/// The payload of a [`EventKind::StageFinished`]: the name and id of the stage `ticket` leaves, the summary and the
/// head.
pub(crate) fn stage_finished(
    flow: &crate::flow::Flow,
    ticket: &Ticket,
    summary: &str,
    heads: &Heads,
) -> serde_json::Value {
    let id = ticket.place.stage().unwrap_or_default();
    let name = flow.stage(id).map_or(id, |s| s.name.as_str());
    let mut payload = json!({ "stage": name, "stage_id": id, "summary": summary.trim() });
    heads.put_in(&mut payload);
    payload
}

/// [`uncommitted_message`] for a ticket with several repos (tuq 122), naming each repo with files not committed, in
/// its repos' order: "2 files are not committed in frontend. Commit them, …", "3 files are not committed: 2 in
/// backend, 1 in frontend. Commit them, or discard them if they're scratch files".
pub fn uncommitted_message_in(repos: &[(&str, usize)]) -> String {
    let total: usize = repos.iter().map(|(_, n)| n).sum();
    let files = match total {
        1 => "1 file is not committed".to_owned(),
        n => format!("{n} files are not committed"),
    };
    let in_repos = match repos {
        [(name, _)] => format!(" in {name}"),
        _ => format!(
            ": {}",
            repos
                .iter()
                .map(|(name, n)| format!("{n} in {name}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let what = match total {
        1 => "Commit it, or discard it if it's a scratch file",
        _ => "Commit them, or discard them if they're scratch files",
    };
    format!("{files}{in_repos}. {what}")
}

/// "2 files are not committed. Commit them, or discard them if they're scratch files".
pub fn uncommitted_message(count: usize) -> String {
    if count == 1 {
        "1 file is not committed. Commit it, or discard it if it's a scratch file".to_owned()
    } else {
        format!(
            "{count} files are not committed. Commit them, or discard them if they're scratch files"
        )
    }
}

impl Board {
    /// Moves a working ticket to Ready for Review with the agent's summary as its comment (`hand_over`), unless its
    /// worktree has uncommitted files. A ticket whose agent fixed a Delivery's conflict moves on the same way (FLW-17).
    pub async fn submit_for_review(
        &self,
        key: &str,
        hand_over: Option<&HandOver>,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let ticket = self.ticket(key).await?;
        if !LIVE.contains(&ticket.status) && ticket.status != Status::MergeConflictFixing {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; only a ticket whose agent is working can be submitted",
                    ticket.key,
                    ticket.status.label()
                ),
            ));
        }
        let summary = hand_over.map_or("", |h| h.body.as_str()).to_owned();
        self.submit(ticket, &summary, hand_over, None, actor).await
    }

    /// **Move to next stage** by the user (was Submit for review; CLS-05, d0052): when the agent isn't mid-turn
    /// (Idle, Asks you, Needs you, Interrupted), with the same checks as the agent's submit. The optional note is the
    /// user's comment (`hand_over`, CMT-05); the session isn't stopped, so Send back works as usual.
    pub(crate) async fn submit_by_user(
        &self,
        key: &str,
        hand_over: Option<&HandOver>,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let ticket = self.ticket(key).await?;
        user_may_submit(&ticket)?;
        // Past no agent check ([`crate::validation::Validation::submit_by_user`] runs those): "Submitted by you".
        self.submit(
            ticket,
            SUBMITTED_BY_YOU,
            hand_over,
            Some(crate::domain::ReviewEntry::SubmittedByUser),
            actor,
        )
        .await
    }

    /// A submit's checks (REV-07): the ticket has a worktree with nothing uncommitted, in every repo it has one in
    /// (tuq 122: "2 files are not committed in frontend"). Returns its head in each.
    pub(crate) async fn submit_heads(&self, ticket: &Ticket) -> Result<Heads, BoardError> {
        let worktrees = ticket.worktrees();
        if worktrees.is_empty() {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!("{} has no worktree to submit", ticket.key),
            ));
        }
        let git = self.git()?;
        let mut dirty: Vec<(&str, usize)> = Vec::new();
        for (repo, worktree) in &worktrees {
            let at = Path::new(worktree);
            let nested = nested_within(at, worktrees.iter().map(|(_, w)| Path::new(*w)));
            let uncommitted = crate::helpers::room::uncommitted(git, at, &nested).await?;
            if !uncommitted.is_empty() {
                dirty.push((repo.name.as_str(), uncommitted.len()));
            }
        }
        if !dirty.is_empty() {
            let message = match ticket.repos.len() > 1 {
                true => uncommitted_message_in(&dirty),
                false => uncommitted_message(dirty[0].1),
            };
            return Err(BoardError::refused(Refusal::Uncommitted, message));
        }
        let mut heads = Vec::new();
        for (repo, worktree) in &worktrees {
            let sha = git.run(Path::new(worktree), &["rev-parse", "HEAD"]).await?;
            heads.push(RepoHead {
                repo: repo.repo.clone(),
                sha: sha.trim().to_owned(),
            });
        }
        Ok(Heads::new(heads))
    }

    /// `summary` is History's line; the comment is `hand_over`'s, posted with the move.
    async fn submit(
        &self,
        ticket: Ticket,
        summary: &str,
        hand_over: Option<&HandOver>,
        entry: Option<ReviewEntry>,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let heads = self.submit_heads(&ticket).await?;
        let now = now_ms();
        // The agent's `stage next`, or the user's Move to next stage (STG-06), when no agent check comes next: those
        // run through `crate::validation::Validation::submit` (none on a flow with Validation off).
        let step = self
            .moved(&ticket, Status::Working, Move::SubmitByUser)
            .await?;
        let status = step.status;
        // On to another Agent stage: the ticket waits before it as a queued one does (STG-07), its wait counted from
        // now; the review's marks are a human check's.
        let waits = step.place.is_waiting();
        // "Submitted for review" only into a human check; anything else is "Finished Dev" (Q263).
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        let into_human_check = !waits
            && step
                .place
                .stage()
                .and_then(|id| flow.stage(id))
                .is_some_and(crate::flow::Stage::is_human_check);
        let (kind, payload) = if into_human_check {
            // The stage it leaves and its head: what that stage's run committed ends there (`files.stages`).
            let mut payload = json!({
                "summary": summary.trim(),
                "stage_id": ticket.place.stage().unwrap_or_default(),
            });
            heads.put_in(&mut payload);
            (EventKind::ReviewSubmitted, payload)
        } else {
            (
                EventKind::StageFinished,
                stage_finished(&flow, &ticket, summary, &heads),
            )
        };
        let mut tx = self.store.begin_write().await?;
        let posted = match hand_over {
            Some(h) => Some(h.post(&mut tx, &ticket.id, actor).await?),
            None => None,
        };
        step.record(&mut tx, &ticket.id, posted.as_ref().map(|p| p.id.as_str()))
            .await?;
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = ?, state = ?,
                                review_entered_at = CASE WHEN ? THEN review_entered_at ELSE ? END,
                                review_entry = CASE WHEN ? THEN review_entry ELSE ? END, ",
            set_queued!(),
            ", ready_since = CASE WHEN ? THEN NULL ELSE ready_since END,
                                signal_text = NULL, signal_since = NULL, wakeup_at = NULL, sent_back_at = NULL,
                                resume_skill = NULL, conflicts_with = NULL, conflict_files = NULL,
                                conflict_reason = NULL, pr_rework = FALSE, updated_by = ?,
                                interrupted_from = CASE WHEN interrupted_from = ? THEN NULL
                                                        ELSE interrupted_from END,
                                updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(step.place.stage_id())
        .bind(status.as_str())
        .bind(waits)
        .bind(now)
        .bind(waits)
        .bind(entry.map(|e| e.as_str()))
        .bind_queued(waits, now, WaitKind::after(ticket.status, Cause::Flow))
        .bind(waits)
        .bind(actor.to_string())
        // The agent's wait while it fixed a delivery problem is over with the stage.
        .bind(Status::MergeConflictFixing.as_str())
        .bind(now)
        .bind(status.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        if !waits {
            crate::repos::tickets::set_heads(
                &mut tx,
                &ticket.id,
                crate::repos::tickets::Field::ReviewHead,
                &heads,
            )
            .await?;
        }
        record_event(&mut tx, &ticket.id, kind, actor, payload).await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, %actor, ?kind, "stage ended");
        self.ticket_by_id(&ticket.id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::tickets::Base;
    use crate::domain::{Actor, Flags, Place, Status};

    fn ticket(status: Status, stage: &str) -> Ticket {
        Ticket {
            id: "t1".into(),
            key: "SHOP-1".parse().unwrap(),
            title: "t".into(),
            body: String::new(),
            plan: String::new(),
            plan_by: None,
            plan_at: None,
            priority: Default::default(),
            place: Place::of(status, Some(stage), None),
            status,
            repos: vec![crate::board::tickets::TicketRepoInfo {
                base: Base::Branch("main".into()),
                ..Default::default()
            }],
            base_locked: false,
            depends_on: Vec::new(),
            flags: Flags::default(),
            created_by: Actor::User("me".into()),
            updated_by: None,
            started_at: None,
            created_at: 0,
            updated_at: 0,
            status_since: None,
            queued_at: None,
            ready_since: None,
            wait_kind: Default::default(),
            validation_round: 0,
            auto_merge_conflicts: 0,
            auto_merge_stop: None,
            work: None,
            start_problem: None,
            interrupted_from: None,
            signal: None,
            question: None,
            pushed_differs: None,
        }
    }

    /// `stage next` into an agent check says it runs, or, when its checker is held before it started, that it waits
    /// for that agent: the Dev agent mustn't tell the user a check runs that hasn't started.
    #[test]
    fn stage_next_says_a_held_check_waits() {
        let flow = crate::flow::default_flow();
        let before = ticket(Status::Working, crate::flow::default::DEV);
        let after = ticket(Status::Checking, crate::flow::default::VALIDATE);
        assert_eq!(
            stage_next_text(&flow, &before, &after, None),
            "Finished Dev. Validate is running; the result will come back to you here. End your turn."
        );
        assert_eq!(
            stage_next_text(&flow, &before, &after, Some("Codex checker")),
            "Finished Dev. Validate waits for Codex checker; the result will come back to you here once it runs. \
             End your turn."
        );
    }

    /// `stage next` into a wait before the next Agent stage names that stage (F-E1-2: the name was left out), and
    /// with no stage to name says "The next stage".
    #[test]
    fn stage_next_names_the_agent_stage_it_waits_for() {
        let mut flow = crate::flow::default_flow();
        for (place, id) in [(0, "product-spec"), (1, "tech-spec")] {
            let stage = crate::flow::templates::template(id)
                .unwrap()
                .stage()
                .clone();
            flow.stages.insert(place, stage);
        }
        let before = ticket(Status::Working, "product-spec");
        let after = ticket(Status::Queued, "tech-spec");
        assert_eq!(after.place, Place::Waiting(Some("tech-spec".into())));
        assert_eq!(
            stage_next_text(&flow, &before, &after, None),
            "Finished Product spec. Tech spec starts next; end your turn."
        );
        let mut first = after.clone();
        first.place = Place::Waiting(None);
        assert_eq!(
            stage_next_text(&flow, &before, &first, None),
            "Finished Product spec. The next stage starts next; end your turn."
        );
    }

    #[test]
    fn the_refusal_names_the_count() {
        assert_eq!(
            uncommitted_message(2),
            "2 files are not committed. Commit them, or discard them if they're scratch files"
        );
        assert_eq!(
            uncommitted_message(1),
            "1 file is not committed. Commit it, or discard it if it's a scratch file"
        );
    }

    /// With several repos the refusal names the repos with files not committed (tuq 122).
    #[test]
    fn the_refusal_names_the_repos_with_several() {
        assert_eq!(
            uncommitted_message_in(&[("frontend", 2)]),
            "2 files are not committed in frontend. Commit them, or discard them if they're scratch files"
        );
        assert_eq!(
            uncommitted_message_in(&[("frontend", 1)]),
            "1 file is not committed in frontend. Commit it, or discard it if it's a scratch file"
        );
        assert_eq!(
            uncommitted_message_in(&[("backend", 2), ("frontend", 1)]),
            "3 files are not committed: 2 in backend, 1 in frontend. Commit them, or discard them if they're \
             scratch files"
        );
    }
}

/// One commit made after the review began.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NewCommit {
    pub sha: String,
    pub subject: String,
}

/// Has the ticket changed since it entered Ready for Review (REV-06, d0043)?
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ApproveCheck {
    Unchanged,
    /// "SHOP-18 changed since you reviewed it · 1 new commit": the new commits, oldest first, and the files
    /// they changed (the diff from the reviewed head to the current head).
    Changed {
        new_commits: Vec<NewCommit>,
        files: Vec<crate::git::diff::ChangedFile>,
        /// The reviewed head, for `diff.file` of only the new commits: a commit, or the tree of the reviewed head
        /// with what the target brought in since merged in.
        reviewed: String,
        head: String,
    },
    /// A ticket with several repos changed since review (tuq 122): each repo that did, in the ticket's repo order,
    /// with its new commits and files as [`Self::Changed`] has them for one repo. Repos with nothing new aren't listed.
    ChangedIn {
        repos: Vec<RepoChanged>,
    },
}

/// One repo of [`ApproveCheck::ChangedIn`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RepoChanged {
    /// The repo's id (`ProjectInfo.repos`).
    pub repo: String,
    pub name: String,
    pub new_commits: Vec<NewCommit>,
    pub files: Vec<crate::git::diff::ChangedFile>,
    /// The reviewed head in this repo, for `diff.file` of only its new commits (as [`ApproveCheck::Changed`]'s).
    pub reviewed: String,
    pub head: String,
}

/// What changed in one repo since its review ([`Board::approve_check`]).
struct SinceReview {
    new_commits: Vec<NewCommit>,
    files: Vec<crate::git::diff::ChangedFile>,
    reviewed: String,
    head: String,
}

/// "SHOP-18 changed since you reviewed it · 1 new commit".
pub fn changed_message(key: &str, commits: usize) -> String {
    format!(
        "{key} changed since you reviewed it \u{b7} {}",
        new_commits(commits)
    )
}

/// [`changed_message`] for a ticket with several repos, naming the repos that changed (tuq 122): "SHOP-18 changed
/// since you reviewed it · 1 new commit in frontend", "… · 3 new commits in backend and frontend".
pub fn changed_message_in(key: &str, repos: &[RepoChanged]) -> String {
    let commits: usize = repos.iter().map(|r| r.new_commits.len()).sum();
    let names: Vec<String> = repos.iter().map(|r| r.name.clone()).collect();
    let names = match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    format!(
        "{key} changed since you reviewed it \u{b7} {} in {names}",
        new_commits(commits)
    )
}

fn new_commits(commits: usize) -> String {
    if commits == 1 {
        "1 new commit".to_owned()
    } else {
        format!("{commits} new commits")
    }
}

impl Board {
    /// The check before any approve: new commits on the branch since its review head. What the target brought in
    /// when its branch was merged into the ticket's since the review (Otaq bringing the branch up to date) isn't a
    /// change: the reviewed head is compared as if it had the same target commits merged in.
    pub async fn approve_check(&self, key: &str) -> Result<ApproveCheck, BoardError> {
        let ticket = self.ticket(key).await?;
        if ticket.repos.len() > 1 {
            return self.approve_check_in_repos(&ticket).await;
        }
        let Some(row) = crate::repos::tickets::one_of_ticket(self.store.pool(), &ticket.id).await?
        else {
            return Ok(ApproveCheck::Unchanged);
        };
        let (Some(reviewed), Some(branch)) = (row.review_head_sha, row.branch_name) else {
            return Ok(ApproveCheck::Unchanged);
        };
        let project = self.project(ticket.key.project.as_str()).await?;
        let repo = Path::new(&project.one_repo().path);
        let target = self.merge_target(&ticket).await?.target;
        Ok(
            match self
                .changed_since_review(repo, &reviewed, &branch, &target)
                .await?
            {
                Some(changed) => ApproveCheck::Changed {
                    new_commits: changed.new_commits,
                    files: changed.files,
                    reviewed: changed.reviewed,
                    head: changed.head,
                },
                None => ApproveCheck::Unchanged,
            },
        )
    }

    /// [`Self::approve_check`] of a ticket with several repos (tuq 122): every repo compared with its own reviewed
    /// head, and the repos with new commits named. A repo with no reviewed head, or none of its own since, is
    /// unchanged.
    async fn approve_check_in_repos(&self, ticket: &Ticket) -> Result<ApproveCheck, BoardError> {
        let rows = crate::repos::tickets::of_ticket(self.store.pool(), &ticket.id).await?;
        let mut repos = Vec::new();
        for row in rows {
            let (Some(reviewed), Some(branch)) = (&row.review_head_sha, &row.branch_name) else {
                continue;
            };
            let target = row.base_branch.clone().unwrap_or_default();
            if let Some(changed) = self
                .changed_since_review(Path::new(&row.path), reviewed, branch, &target)
                .await?
            {
                repos.push(RepoChanged {
                    repo: row.repo_id.clone(),
                    name: row.name.clone(),
                    new_commits: changed.new_commits,
                    files: changed.files,
                    reviewed: changed.reviewed,
                    head: changed.head,
                });
            }
        }
        Ok(match repos.is_empty() {
            true => ApproveCheck::Unchanged,
            false => ApproveCheck::ChangedIn { repos },
        })
    }

    /// What changed on `branch` in `repo` since its review head `reviewed`: its new commits, oldest first, and the
    /// files they changed. `None` when nothing did. What the target brought in when its branch was merged into the
    /// ticket's since the review isn't a change ([`Self::reviewed_with_target`]).
    async fn changed_since_review(
        &self,
        repo: &Path,
        reviewed: &str,
        branch: &str,
        target: &str,
    ) -> Result<Option<SinceReview>, BoardError> {
        let git = self.git()?;
        let Some(head) = git.resolve(repo, &format!("refs/heads/{branch}")).await? else {
            return Ok(None);
        };
        if head == reviewed {
            return Ok(None);
        }
        let (from, brought_in) = self
            .reviewed_with_target(repo, reviewed, &head, target)
            .await?;
        let range = format!("{reviewed}..{head}");
        let mut args = vec!["log", "--reverse", "--format=%H%x09%s", range.as_str()];
        let not;
        if let Some(brought_in) = &brought_in {
            // Only the branch's own commits: not the target's, nor the merge that brought them in.
            not = format!("^{brought_in}");
            args.extend(["--no-merges", not.as_str()]);
        }
        let log = git.run(repo, &args).await?;
        let new_commits: Vec<NewCommit> = log
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|(sha, subject)| NewCommit {
                sha: sha.to_owned(),
                subject: subject.to_owned(),
            })
            .collect();
        let files = git
            .changed_files(repo, &crate::git::diff::DiffSpec::between(&from, &head))
            .await?;
        if new_commits.is_empty() && files.is_empty() {
            return Ok(None);
        }
        Ok(Some(SinceReview {
            new_commits,
            files,
            reviewed: from,
            head,
        }))
    }

    /// What `head` is compared with: the reviewed head, or, when target commits were merged into the branch after
    /// the review, the tree of the reviewed head with those same commits merged in (and the newest of them). A merge
    /// that wouldn't be clean compares with the reviewed head as it is. A check's scope after an approval starts here
    /// too (tuq decision 116), with the approved commit as `reviewed` and the ticket's base branch as `target`.
    pub(crate) async fn reviewed_with_target(
        &self,
        repo: &Path,
        reviewed: &str,
        head: &str,
        target: &str,
    ) -> Result<(String, Option<String>), BoardError> {
        let git = self.git()?;
        let Some(target_at) = git.resolve(repo, &format!("refs/heads/{target}")).await? else {
            return Ok((reviewed.to_owned(), None));
        };
        let Ok(merge_base) = git.run(repo, &["merge-base", head, &target_at]).await else {
            return Ok((reviewed.to_owned(), None));
        };
        let brought_in = merge_base.trim().to_owned();
        let already = git
            .run(
                repo,
                &["merge-base", "--is-ancestor", &brought_in, reviewed],
            )
            .await
            .is_ok();
        if already {
            return Ok((reviewed.to_owned(), None));
        }
        // A read-only test merge (it writes only unreferenced objects): exit 0 and the merged tree when clean.
        let merged = git
            .run_with_code(
                repo,
                &[
                    "merge-tree",
                    "--write-tree",
                    "--no-messages",
                    reviewed,
                    &brought_in,
                ],
            )
            .await?;
        match merged {
            (0, out) => match out.lines().next().map(str::trim) {
                Some(tree) if !tree.is_empty() => Ok((tree.to_owned(), Some(brought_in))),
                _ => Ok((reviewed.to_owned(), None)),
            },
            _ => Ok((reviewed.to_owned(), None)),
        }
    }

    /// After Otaq itself moved the ticket's branch from `old_head` to `new_head` with no change of its own (GIT-05):
    /// the target merged into it, the PR flow's reworded messages, the host's commits taken off again. It isn't a
    /// change to review:
    /// - the reviewed head was `old_head`: it becomes `new_head`;
    /// - `new_head` merged something into `old_head` (its first parent) after commits were added since the review:
    ///   the reviewed head stays, and [`Board::approve_check`] leaves out what the merge brought in;
    /// - otherwise (the same commits rewritten one for one): the commit as many first-parent commits below the new
    ///   head as were added after the review.
    ///
    /// The commit the user last approved at (tuq decision 116) follows the same way, so a later check still judges
    /// only what changed since the approval.
    pub async fn record_otaq_update(
        &self,
        ticket_id: &str,
        old_head: &str,
        new_head: &str,
    ) -> Result<(), BoardError> {
        if old_head == new_head {
            return Ok(());
        }
        let Some(row) = crate::repos::tickets::one_of_ticket(self.store.pool(), ticket_id).await?
        else {
            return Ok(());
        };
        let approved = row.approved_sha.clone();
        if row.review_head_sha.is_none() && approved.is_none() {
            return Ok(());
        }
        let project_key: String = sqlx::query_scalar(
            "SELECT p.key FROM projects p JOIN tickets t ON t.project_id = p.id WHERE t.id = ?",
        )
        .bind(ticket_id)
        .fetch_one(self.store.pool())
        .await?;
        let project = self.project(&project_key).await?;
        let repo = Path::new(&project.one_repo().path);
        let git = self.git()?;
        if let Some(reviewed) = row.review_head_sha
            && let Some(moved_to) = followed(git, repo, &reviewed, old_head, new_head).await?
        {
            crate::repos::tickets::set(
                self.store.pool(),
                ticket_id,
                &row.repo_id,
                crate::repos::tickets::Field::ReviewHead,
                Some(&moved_to),
            )
            .await?;
        }
        if let Some(approved) = approved
            && let Some(moved_to) = followed(git, repo, &approved, old_head, new_head).await?
        {
            crate::repos::tickets::set_if(
                self.store.pool(),
                ticket_id,
                &row.repo_id,
                crate::repos::tickets::Field::Approved,
                Some(&moved_to),
                &approved,
            )
            .await?;
        }
        Ok(())
    }

    /// [`Self::record_otaq_update`] in one repo of a ticket with several: its branch there moved from `old_head` to
    /// `new_head` (the target merged into it while preparing a merge, tuq 136).
    pub async fn record_otaq_update_in(
        &self,
        ticket_id: &str,
        repo_id: &str,
        old_head: &str,
        new_head: &str,
    ) -> Result<(), BoardError> {
        if old_head == new_head {
            return Ok(());
        }
        let Some(row) = crate::repos::tickets::row(self.store.pool(), ticket_id, repo_id).await?
        else {
            return Ok(());
        };
        let git = self.git()?;
        let repo = Path::new(&row.path);
        let fields = [
            (
                row.review_head_sha.as_deref(),
                crate::repos::tickets::Field::ReviewHead,
            ),
            (
                row.approved_sha.as_deref(),
                crate::repos::tickets::Field::Approved,
            ),
        ];
        for (seen, field) in fields {
            if let Some(seen) = seen
                && let Some(moved_to) = followed(git, repo, seen, old_head, new_head).await?
            {
                crate::repos::tickets::set_if(
                    self.store.pool(),
                    ticket_id,
                    repo_id,
                    field,
                    Some(&moved_to),
                    seen,
                )
                .await?;
            }
        }
        Ok(())
    }
}

/// Where `seen` (a commit the user looked at on the branch: the reviewed head, the approved one) went when Otaq moved
/// the branch from `old_head` to `new_head` ([`Board::record_otaq_update`]); `None` when it stays as it is.
async fn followed(
    git: &crate::git::Git,
    repo: &Path,
    seen: &str,
    old_head: &str,
    new_head: &str,
) -> Result<Option<String>, BoardError> {
    if seen == old_head {
        return Ok(Some(new_head.to_owned()));
    }
    let parents = git
        .run(repo, &["rev-list", "--parents", "-n", "1", new_head])
        .await?;
    let parents: Vec<&str> = parents.split_whitespace().skip(1).collect();
    if parents.len() > 1 && parents[0] == old_head {
        return Ok(None);
    }
    let range = format!("{seen}..{old_head}");
    let added: u32 = match git
        .run(repo, &["rev-list", "--first-parent", "--count", &range])
        .await
    {
        Ok(n) => n.trim().parse().unwrap_or(0),
        // The commit isn't on the branch any more: leave it, its readers notice.
        Err(_) => return Ok(None),
    };
    Ok(Some(
        git.run(repo, &["rev-parse", &format!("{new_head}~{added}")])
            .await?
            .trim()
            .to_owned(),
    ))
}

impl Board {
    /// "Not delivered: outside any repo" (141): the files a ticket of a project without a home left in its room's
    /// root, outside every repo ([`crate::repos::room::outside_files`]). None for a one-repo ticket or one with a
    /// home (there they are the home's changes, 121), and none before its room exists. Read each time, never stored.
    pub async fn left_outside(
        &self,
        ticket: &Ticket,
    ) -> Result<crate::repos::room::OutsideFiles, BoardError> {
        if ticket.repos.len() < 2 {
            return Ok(Default::default());
        }
        let project = self.project(ticket.key.project.as_str()).await?;
        let room = crate::repos::room::ticket_room(
            self.store.pool(),
            self.data(),
            &project,
            &ticket.id,
            &ticket.key.to_string(),
        )
        .await?;
        if room.root_is_repo() {
            return Ok(Default::default());
        }
        Ok(
            tokio::task::spawn_blocking(move || crate::repos::room::outside_files(&room))
                .await
                .unwrap_or_default(),
        )
    }
}
