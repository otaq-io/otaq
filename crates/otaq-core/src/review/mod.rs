//! The user's review actions that reach a ticket's agent session (REV-04, GIT-03, FLW-14; d0034, d0038, d0048,
//! d0108).
//!
//! **Pass** on any human check ([`Review::pass`]) moves the card on, or, directly before a click Delivery, offers the
//! delivery choices (today's Approve → Local merge / Open PR).
//!
//! **Fail** ([`Review::fail`], Send back on the default flow) returns a ticket waiting in a human check to the check's
//! fails-go-to stage (d0131) with the round's line comments and the note, the note posted first as the user's comment
//! (d0034, d0108 rule 6, d0109); it then walks every later stage again. The click is the go-ahead (d0018), so it is
//! never held, except by the optional agent limit (with no line comments, the plain sentence goes in place of the
//! skill and what came back, d0131 Q514: "Spec review sent SHOP-40 back to you with a comment. Run `otaq prime`."):
//! - the stage's own session is **live**: Otaq's `address-review` is typed into it by its name (`/otaq:address-review`
//!   for Claude Code), with what came back and never its text ("SHOP-18 was sent back to Dev with 2 line comments and a
//!   comment. Run `otaq prime`, then `otaq review feedback`.", CMT-05), at once through the user-click path (unsent text in its input
//!   line answers "needs confirmation" first, d0048) and the ticket is Agent Working;
//! - the session is **gone**: the same click resumes the stored conversation on its tool, in the
//!   ticket's worktree with the skill and that text as its first prompt; a live session of a later stage (the
//!   check's stage is an earlier one) stops first;
//! - the agent limit is **on and full**: the ticket waits in Queued; the scheduler starts it when a slot frees,
//!   and the skill is typed (or the conversation resumed) then.
//!
//! The agent then fetches the feedback itself with `otaq review feedback` (REV-05).
//!
//! A build freed at Review comes back first (M19-c): at the click for a live session, before the skill is typed;
//! by the start for a resumed or queued one. A failure there never refuses the click.

mod apply_now;
mod close;
pub mod delivery;
pub mod done;
pub mod drag;
mod early_conflict;
pub mod finish;
mod merge_check;
pub mod merge_into;
pub mod park;
pub mod pr_state;
pub mod resume;
mod several;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::board::conflicts::{Conflict, ConflictReason};
use crate::board::hand_over::{HandOver, settled};
use crate::board::reports::ReportSource;
use crate::board::review::ApproveCheck;
use crate::board::tickets::Ticket;
use crate::board::validation::Transition;
use crate::board::{Board, BoardError, Refusal};
use crate::data_dir::DataDir;
use crate::domain::{Actor, GitOperation, HandOffKind, Status, TicketKey, ValidationTrigger};
use crate::flow::Delivers;
use crate::flow::engine::Counters;
use crate::git::merge::{HookChanges, MergeOutcome, MergeRequest};
use crate::ports::PortPool;
use crate::scheduler::Scheduler;
use crate::session::deliveries::{Deliveries, Delivery};
use crate::session::hand_offs::HandOff;
use crate::session::{SessionKind, Sessions, Start};
use crate::start::{StartOutcome, Starter};
use crate::ticket_env::TicketEnv;
use crate::ticket_env::fetch::FetchWhy;

/// The skill Send back runs (REV-04).
pub const ADDRESS_REVIEW_SKILL: &str = crate::own_skill!("address-review");
/// The skill a Delivery's conflict runs, with no click: merge the target in and resolve the conflicts (GIT-03,
/// FLW-17).
pub const RESTACK_SKILL: &str = crate::own_skill!("restack");

/// The answer to a click that returns a ticket to its agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ReturnOutcome {
    /// The ticket is back in Dev: Agent Working with the skill typed or resumed, or Queued while the agent
    /// limit is full (or Start interrupted if the resume couldn't start).
    Done { ticket: Box<Ticket> },
    /// The session's input line has unsent text: ask "Keep it and cancel / Clear it and send" (d0048). Nothing
    /// was changed. `unclearable_by` names the tool when the text is a multi-line draft it can't clear: only Keep
    /// it and cancel (SES-07, Q-N).
    NeedsConfirmation {
        ticket: TicketKey,
        #[serde(default)]
        unclearable_by: Option<String>,
        /// It isn't text: the session waits at this permission prompt, answered in its terminal first. Nothing is
        /// typed over a prompt.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
}

/// The ticket's live `session` waits at a permission prompt (one its tool told of, or a dialog of the tool's own its
/// screen shows, [`crate::session::Sessions::dialog_prompt`]): the question a click that would type into it asks
/// instead of the unsent-text one, since typing there would answer the prompt.
pub(crate) fn prompt_first(
    board: &Board,
    sessions: &crate::session::Sessions,
    ticket: &Ticket,
    session: &str,
) -> Option<ReturnOutcome> {
    board
        .session_prompts()
        .on_screen(session)
        .or_else(|| sessions.dialog_prompt(session))
        .map(|prompt| ReturnOutcome::NeedsConfirmation {
            ticket: ticket.key.clone(),
            unclearable_by: None,
            prompt: Some(prompt),
        })
}

/// The answer to a Pass on a human check (FLW-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PassOutcome {
    /// Directly before a click Delivery: nothing changed; the user picks Local merge or Open PR (`either`: both),
    /// as today's Approve offers them.
    Choose { delivers: Delivers },
    /// The card moved on (the ticket afterwards).
    Moved { ticket: Box<Ticket> },
}

/// The summary a Pass into an agent check records for the human check it leaves.
pub const PASSED_BY_YOU: &str = "Passed by you";

/// The answer to a Local merge click (GIT-03, REV-08).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum LocalMergeOutcome {
    /// Done · Merged into `target`; `started` are the waiting tickets the scheduler started after it.
    Merged {
        ticket: Box<Ticket>,
        /// One repo's target. With several repos it is empty, and `repos` names every repo that landed.
        target: String,
        /// The squash commit on the target; empty with several repos (each is in `repos`).
        commit: String,
        /// A ticket with several repos (tuq 136): every repo that landed, each with its target and squash commit, in
        /// the room's order; empty for one repo.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        repos: Vec<MergedRepo>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        started: Vec<TicketKey>,
        /// A hook changed the squash commit's files and it landed as the hook left it: "Your pre-commit hook changed
        /// 2 files", with Show changes. `None` when what landed is what was reviewed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hook_changed: Option<HookChanges>,
    },
    /// "SHOP-19 has 2 uncommitted files" · View · Send back.
    RefusedUncommitted { files: Vec<String>, message: String },
    /// "`develop` and `origin/develop` have diverged. Push or pull, then retry".
    RefusedDiverged { message: String },
    /// "shop-web has uncommitted changes on main. Clean up and retry."
    RefusedDirtyCheckout { message: String },
    /// Merging the target into the branch conflicted: nothing was merged; the ticket went back to its nearest earlier Agent stage,
    /// whose session fixes it with `restack` (no click), or stopped there after the third conflict in a row
    /// (FLW-17).
    Conflict { target: String, files: Vec<String> },
    /// The Merge check `command` failed on the merged result (d0120; `exit` `None`: a signal ended it): nothing was
    /// merged; the ticket went back to its nearest earlier Agent stage with a comment holding the output as its
    /// report, whose session fixes it with `restack` (no click), or stopped there after the third conflict or
    /// failed check in a row.
    CheckFailed {
        target: String,
        command: String,
        exit: Option<i32>,
        /// The end of what the check printed, for the dialog; the whole output stays attached to the comment.
        #[serde(default)]
        output: String,
        /// The repo whose check failed, when the ticket has several (tuq 137): the dialog, the comment and History
        /// name it, and the dialog points at its worktree. `None` for one repo.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
    },
    /// The user stopped the Merge check (Q475): nothing was merged and the ticket stays where it was.
    CheckStopped { target: String },
    /// The user stopped one of its git steps (a hook that hung, or ran too long for them): nothing was merged, the
    /// target, the branch and its worktree are as they were and the ticket stays where it was.
    Stopped { target: String },
    /// New commits since the review (REV-06): nothing was done; approve again with `approve_anyway`, or Send
    /// back.
    Changed { check: ApproveCheck },
    /// git doesn't know the user's name and email, so it can't make the merge's commits: nothing was done. `has` is
    /// what git has so far, to fill in; the user sets them and merges again. With several repos, `repo` names the
    /// repo where git has none (each repo's own config may set them); `None` for one repo.
    NeedsIdentity {
        has: crate::git::Identity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<String>,
    },
    /// A ticket with several repos changed none of them (tuq 136): nothing landed anywhere, and the ticket ended as
    /// Done · nothing to merge, as the Approve menu's Done ends it; `started` are the waiting tickets that started.
    NothingToMerge {
        ticket: Box<Ticket>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        started: Vec<TicketKey>,
    },
    /// A project's git hook refused a step: nothing was merged and main, the branch and the worktree are as they were.
    /// The refusal is on the ticket, which stays where it was (the card's Needs you, the sheet's output, History),
    /// whether the user's click or the automatic delivery merged; `message` is "pre-commit hook refused the merge".
    HookRefused {
        hook: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<crate::git::GitStep>,
        message: String,
    },
    /// Everything was prepared, but a target moved (or its checkout changed) before it could land, and nothing had
    /// landed yet: nothing was merged, the ticket stays where it was, and merging again prepares the new target in.
    /// "main moved in shop-web while it was merging. Retry."
    TargetMoved { message: String },
    /// Rare, with several repos (tuq 136): every changed repo was prepared and `landed` landed, but `left` didn't (a
    /// target moved between preparing and landing). The landed repos stay landed; the ticket stays where it was with
    /// Needs you and `message`, and Retry prepares and lands only `left`.
    PartlyLanded {
        landed: Vec<String>,
        left: Vec<String>,
        message: String,
    },
}

/// One repo a several-repo ticket's Local merge landed ([`LocalMergeOutcome::Merged::repos`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedRepo {
    /// The repo's name: `frontend`.
    pub repo: String,
    /// The branch it landed on: `develop`.
    pub target: String,
    /// Its squash commit there.
    pub commit: String,
}

/// Runs review actions. Cheap to clone.
#[derive(Clone)]
pub struct Review {
    inner: Arc<Inner>,
}

struct Inner {
    board: Board,
    data: DataDir,
    sessions: Sessions,
    deliveries: Deliveries,
    starter: Starter,
    scheduler: Scheduler,
    /// One Local merge at a time: they share the scratch worktree and move base branches, and each Merge check
    /// sees the merges before it (d0120).
    merging: tokio::sync::Mutex<()>,
    ports: PortPool,
    /// Done releases a clean worktree's build into the stock (WRM-03), unless it was freed at Review (M19-c).
    ticket_env: TicketEnv,
    finished_hooks: Mutex<Vec<finish::FinishedHook>>,
    /// Run for every parked ticket before its ports are freed (Q30: Park stops Run).
    parked_hooks: Mutex<Vec<finish::FinishedHook>>,
    /// Run when a drag stopped the ticket's agent where the card was (d0133: its helpers stop with it).
    drag_stopped_hooks: Mutex<Vec<finish::FinishedHook>>,
    /// Run when a conflict or a failed Merge check sent the ticket back to its agent's running session to be fixed (a
    /// prompt left open there from Review reads Needs you).
    back_at_work_hooks: Mutex<Vec<finish::FinishedHook>>,
    /// Resumes a ticket interrupted while it validated: a fresh validation, not the agent (d0063).
    validation_resume: Mutex<Option<resume::ValidationResume>>,
}

impl Review {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        board: Board,
        data: DataDir,
        sessions: Sessions,
        deliveries: Deliveries,
        starter: Starter,
        scheduler: Scheduler,
        ports: PortPool,
        ticket_env: TicketEnv,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                board,
                data,
                merging: tokio::sync::Mutex::new(()),
                ports,
                ticket_env,
                finished_hooks: Mutex::new(Vec::new()),
                parked_hooks: Mutex::new(Vec::new()),
                drag_stopped_hooks: Mutex::new(Vec::new()),
                back_at_work_hooks: Mutex::new(Vec::new()),
                validation_resume: Mutex::new(None),
                sessions,
                deliveries,
                starter,
                scheduler,
            }),
        }
    }

    pub fn board(&self) -> &Board {
        &self.inner.board
    }

    /// **Fail** on a human check (FLW-14; Send back on the default flow, REV-04): `note` (with `attachments`, the
    /// dialog's files) is the user's comment and the pending line comments go with it to the nearest earlier Agent
    /// stage's session, which continues there; every agent check's counter restarts. `clear_first` is the user's
    /// "Clear it and send" after a "needs confirmation" answer. The note has no length limit (tuq 112); a missing
    /// attachment refuses the whole Fail.
    pub async fn fail(
        &self,
        key: &str,
        note: &str,
        attachments: Vec<ReportSource>,
        clear_first: bool,
        actor: &Actor,
    ) -> Result<ReturnOutcome, BoardError> {
        let ticket = self.inner.board.ticket(key).await?;
        if ticket.status != Status::WaitingForYou {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; Send back works on a ticket in your review",
                    ticket.key,
                    ticket.status.label()
                ),
            ));
        }
        let hand_over = self
            .inner
            .board
            .user_hand_over(&ticket, note, attachments, actor)
            .await?;
        let action = Return::SendBack {
            hand_over: hand_over.as_ref(),
        };
        self.return_to_agent(&ticket, action, clear_first, actor)
            .await
    }

    /// **Pass** on a human check (FLW-14, STG-06): directly before a click Delivery it changes nothing and offers the
    /// delivery choices; otherwise the card moves to the next stage
    /// the ticket runs: another human check, an agent check (its checker starts, through `validation`), the wait
    /// before an Agent stage (the scheduler starts it), or its Delivery.
    pub async fn pass(
        &self,
        key: &str,
        validation: &crate::validation::Validation,
        actor: &Actor,
    ) -> Result<PassOutcome, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket(key).await?;
        let moved = board.pass_step(&ticket).await?;
        if let Some(delivers) = moved.choose {
            return Ok(PassOutcome::Choose { delivers });
        }
        if moved.start_check {
            // As a submit into an agent check: the round opens on the reviewed head, then its checker starts.
            let head = board.submit_heads(&ticket).await?;
            board.record_pass_runs(&ticket, &moved).await?;
            let into = Transition {
                to: moved.status,
                place: moved.place.clone(),
                entry: None,
                counters: Counters::Keep,
                outcome: None,
                start_validator: true,
                deliver_findings: false,
                tell_cancelled: false,
                extra_round: false,
                skipped: Vec::new(),
            };
            board
                .enter_validation(
                    &ticket,
                    &into,
                    &head,
                    PASSED_BY_YOU,
                    None,
                    ValidationTrigger::User,
                    false,
                    actor,
                )
                .await?;
            validation.start_held(&ticket.id).await?;
        } else {
            board.record_pass(&ticket, &moved, actor).await?;
            if moved.place.is_waiting() {
                self.inner.scheduler.wake();
            }
            // Into an automatic Delivery: it delivers now, whatever checks it skipped or was moved past (FLW-15).
            board.delivery().arrived(&ticket.id).await;
        }
        Ok(PassOutcome::Moved {
            ticket: Box::new(board.ticket(key).await?),
        })
    }

    /// **Local merge** (GIT-03): the user's approve action that spends no tokens. `message` is the confirmed
    /// squash message ([`Board::merge_proposal`] proposes one). A conflict goes to the agent with `restack` at once,
    /// no click (FLW-17, [`Self::delivery_conflict`]).
    pub async fn local_merge(
        &self,
        key: &str,
        message: &str,
        approve_anyway: bool,
        actor: &Actor,
    ) -> Result<LocalMergeOutcome, BoardError> {
        // Every Local merge that doesn't go through says why in the service's log, a refusal too.
        let Merge { outcome, failed } = match self.merge(key, message, approve_anyway, actor).await
        {
            Ok(merge) => merge,
            Err(e) => {
                tracing::warn!(ticket = %key, error = %e, "local merge failed");
                return Err(e);
            }
        };
        if !matches!(outcome, LocalMergeOutcome::Merged { .. }) {
            tracing::info!(ticket = %key, outcome = ?outcome, "not merged");
        }
        match (&outcome, failed) {
            (LocalMergeOutcome::Conflict { target, .. }, _) => {
                let ticket = self.inner.board.ticket(key).await?;
                self.delivery_conflict(&ticket, target, actor).await?;
            }
            (_, Some(failed)) => {
                let ticket = self.inner.board.ticket(key).await?;
                self.delivery_check_failed(&ticket, &failed, actor).await?;
            }
            _ => {}
        }
        Ok(outcome)
    }

    /// **A home without a remote in a PR delivery** (tuq 134, 136): on the user's confirm of Approve & open PR (or an
    /// automatic Delivery's), before anything is pushed, the changed home that has no remote is merged locally through
    /// the local merge's own path (prepare, merge check, land; [`several`]), with `message` (the PR's title and
    /// description) as its squash message. `None` when there is none to merge (a one-repo ticket, a home with a
    /// remote, or one merged already with nothing new since). A home that landed and got new commits afterwards (a
    /// rework after Push to PR) is merged again: its new commits land, never dropped (134). A conflict or a failed
    /// merge check goes to the agent, as a local merge's does;
    /// any refusal lands nothing.
    pub async fn merge_without_remote(
        &self,
        key: &str,
        message: &str,
        actor: &Actor,
    ) -> Result<Option<LocalMergeOutcome>, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let ticket = board.ticket(key).await?;
        let Some(repos) = board.delivered_repos(&ticket).await? else {
            return Ok(None);
        };
        let only: Vec<String> = repos
            .iter()
            .filter(|r| r.to_merge_locally())
            .map(|r| r.row.repo_id.clone())
            .collect();
        if only.is_empty() {
            return Ok(None);
        }
        let merged = {
            let _one_at_a_time = inner.merging.lock().await;
            let project = board.project(ticket.key.project.as_str()).await?;
            let room = crate::repos::room::ticket_room(
                board.store().pool(),
                &inner.data,
                &project,
                &ticket.id,
                &ticket.key.to_string(),
            )
            .await?;
            match self
                .merge_repos(&ticket, &project, &room, message, Some(&only), actor)
                .await
            {
                Err(BoardError::Git(e)) if e.is_stopped() => {
                    let target = board.merge_target(&ticket).await?.target;
                    Ok(LocalMergeOutcome::Stopped { target }.into())
                }
                merged => merged,
            }
        };
        let Merge { outcome, failed } = merged?;
        match (&outcome, failed) {
            (LocalMergeOutcome::Conflict { target, .. }, _) => {
                let ticket = board.ticket(key).await?;
                self.delivery_conflict(&ticket, target, actor).await?;
            }
            (_, Some(failed)) => {
                let ticket = board.ticket(key).await?;
                self.delivery_check_failed(&ticket, &failed, actor).await?;
            }
            _ => {}
        }
        Ok(Some(outcome))
    }

    /// Stops the Merge check `key`'s Local merge runs now (Q475): nothing is merged and the ticket stays where it
    /// was. Refused when it runs none.
    pub async fn stop_merge_check(&self, key: &str) -> Result<(), BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket(key).await?;
        if board.merge_checks().stop(&ticket.id) {
            return Ok(());
        }
        Err(BoardError::refused(
            Refusal::MoveRefused,
            format!("{} isn't running its merge check", ticket.key),
        ))
    }

    /// The Local merge itself, from a human check that offers it or from the Delivery stage (the click, or an
    /// automatic Delivery): a conflict or a failed Merge check is only recorded on the ticket. The user's Stop on one
    /// of its git steps is [`LocalMergeOutcome::Stopped`]: nothing merged, the ticket where it was.
    async fn merge(
        &self,
        key: &str,
        message: &str,
        approve_anyway: bool,
        actor: &Actor,
    ) -> Result<Merge, BoardError> {
        match self.merge_steps(key, message, approve_anyway, actor).await {
            Err(BoardError::Git(e)) if e.is_stopped() => {
                let board = &self.inner.board;
                let ticket = board.ticket(key).await?;
                let target = board.merge_target(&ticket).await?.target;
                tracing::info!(ticket = %key, error = %e, "merge stopped by the user: nothing merged");
                Ok(LocalMergeOutcome::Stopped { target }.into())
            }
            merged => merged,
        }
    }

    async fn merge_steps(
        &self,
        key: &str,
        message: &str,
        approve_anyway: bool,
        actor: &Actor,
    ) -> Result<Merge, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let _one_at_a_time = inner.merging.lock().await;
        let ticket = board.ticket(key).await?;
        // A merge a hook refused waits where it was, in Review or To deliver, and is merged again from there with the
        // message the user edited. A refused PR message or a push that didn't land waits there too: the ticket is in
        // Review all the same, so either way of delivering may be tried, and the one that goes through clears it.
        if !matches!(ticket.status, Status::WaitingForYou | Status::ToDeliver) {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; Approve & merge works on a ticket in your review",
                    ticket.key,
                    ticket.status.label()
                ),
            ));
        }
        if message.trim().is_empty() {
            return Err(BoardError::refused(
                Refusal::EmptyField,
                "Write the squash message first",
            ));
        }
        if !approve_anyway {
            let check = board.approve_check(key).await?;
            if check != ApproveCheck::Unchanged {
                return Ok(LocalMergeOutcome::Changed { check }.into());
            }
        }
        let target = board.merge_target(&ticket).await?;
        let project = board.project(ticket.key.project.as_str()).await?;
        // Several repos: every changed one is prepared before any target moves (tuq 136).
        let room = crate::repos::room::ticket_room(
            board.store().pool(),
            &inner.data,
            &project,
            &ticket.id,
            &ticket.key.to_string(),
        )
        .await?;
        if room.repos.len() > 1 {
            return self
                .merge_repos(&ticket, &project, &room, message, None, actor)
                .await;
        }
        // One repo: its room's, with that repo's own settings (137) and warm stock, whichever of the project's repos it is.
        let in_repo = room
            .repos
            .first()
            .and_then(|r| project.for_repo(&r.repo.id))
            .unwrap_or_else(|| project.clone());
        let repo = PathBuf::from(&in_repo.one_repo().path);
        let repo_name = repo
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| project.name.clone());
        // The card and, while it is open, the Merging dialog follow the step git is really on and the hook that runs,
        // until the merge has ended.
        let running = board
            .git_steps()
            .begin(&ticket, GitOperation::Merge, &target.target);
        // With the project's variables: the merge of the target into the branch, the commit and the checkouts run the user's hooks (ENV-02).
        let git = &board
            .project_git(&project.key)
            .await?
            .watched(running.watch());
        // The merge into the branch and the squash commit both sign with the user's name and email: without them git fails half
        // way with "Author identity unknown", so they are asked for first, in plain words.
        if let Some(has) = git.missing_identity(&repo).await? {
            tracing::warn!(ticket = %ticket.key, "not merged: git has no name and email for commits");
            return Ok(LocalMergeOutcome::NeedsIdentity { has, repo: None }.into());
        }
        let settings = board
            .settings_in_repo(&project.key, &in_repo.one_repo().id)
            .await?;
        let command = settings.merge_check().map(str::to_owned);
        let check = command.as_deref().map(|command| {
            merge_check::merge_check(
                board,
                &inner.data,
                inner.ticket_env.seeder(),
                git,
                &in_repo,
                &settings,
                &ticket,
                command,
                true,
            )
        });
        let recheck = board.merge_check_due(&ticket.id).await?;
        let request = MergeRequest {
            check,
            recheck,
            scratch: inner.data.scratch_path(&repo_name).map_err(other)?,
            repo,
            project_name: project.name.clone(),
            key: ticket.key.to_string(),
            branch: target.branch.clone(),
            worktree: ticket.worktree().map(PathBuf::from),
            target: target.target.clone(),
            sync_target: true,
            goes_on_without_remote: board.goes_on_without_remote(&ticket).await?,
            message: message.trim().to_owned(),
        };
        let branch_ref = format!("refs/heads/{}", target.branch);
        let head_before = git.resolve(&request.repo, &branch_ref).await?;
        let outcome = git.local_merge(&request).await;
        // Merging the target into the branch isn't a change to review (GIT-05), even when a later step failed.
        if !matches!(outcome, Ok(MergeOutcome::Merged { .. }))
            && let (Some(before), Ok(Some(after))) = (
                head_before.as_deref(),
                git.resolve(&request.repo, &branch_ref).await,
            )
        {
            board.record_otaq_update(&ticket.id, before, &after).await?;
            // New commits merged in and no check passed on them: the next merge checks even so (d0120).
            if before != after {
                board.set_merge_check_due(&ticket.id, true).await?;
            }
        }
        if matches!(outcome, Ok(MergeOutcome::CheckFailed { .. })) {
            board.set_merge_check_due(&ticket.id, true).await?;
        }
        // A hook refused a step: the refusal goes on the ticket, the same for the click and the automatic delivery.
        let outcome = match outcome {
            Err(crate::git::GitError::HookRefused(refusal)) => {
                let refused = board.merge_refused_by_hook(&ticket.id, &refusal).await?;
                return Ok(LocalMergeOutcome::HookRefused {
                    message: refused.line(),
                    hook: refused.name,
                    step: refused.step,
                }
                .into());
            }
            outcome => outcome?,
        };
        let mut failed = None;
        let outcome = match outcome {
            MergeOutcome::Merged {
                commit,
                onto,
                fetch_failed,
                hook_changed,
                post_merge,
                ..
            } => {
                // Its waiting children start below, from the fetched base, not in a pass the record sets off.
                let _landing = inner.scheduler.landing(&ticket.key);
                let merged = board
                    .record_local_merge(
                        &ticket,
                        &target.target,
                        &commit,
                        &onto,
                        hook_changed.as_ref(),
                        post_merge.as_deref(),
                        actor,
                    )
                    .await?;
                self.remote_after_merge(&merged, &request, fetch_failed, actor)
                    .await?;
                // Done: the session ends, ports return, the worktree goes unless it has changes (REC-05).
                if let Err(e) = self.finish(&merged).await {
                    tracing::warn!(ticket = %merged.key, error = %e, "Done cleanup failed");
                }
                let merged = board.ticket_by_id(&merged.id).await?;
                // The early conflict flag on every other ticket in Review that merges into the same branch, and its
                // hand-back to the agent (d0127).
                if let Err(e) = self
                    .flag_conflicts(
                        &ticket.key.project.to_string(),
                        &request.repo,
                        &target.target,
                    )
                    .await
                {
                    tracing::warn!(target = %target.target, error = %e, "can't test-merge the tickets in Review");
                }
                // Waiting tickets whose last parent this was start now (T-0081).
                let started = match inner.scheduler.on_parent_merged(key).await {
                    Ok(plan) => plan.start.into_iter().map(|t| t.key).collect(),
                    Err(e) => {
                        tracing::warn!(ticket = %ticket.key, error = %e, "can't start the waiting tickets");
                        Vec::new()
                    }
                };
                LocalMergeOutcome::Merged {
                    ticket: Box::new(merged),
                    target: target.target,
                    commit,
                    repos: Vec::new(),
                    started,
                    hook_changed,
                }
            }
            MergeOutcome::RefusedUncommitted { files, message } => {
                LocalMergeOutcome::RefusedUncommitted { files, message }
            }
            MergeOutcome::RefusedDiverged { message } => {
                LocalMergeOutcome::RefusedDiverged { message }
            }
            MergeOutcome::RefusedDirtyCheckout { message } => {
                LocalMergeOutcome::RefusedDirtyCheckout { message }
            }
            MergeOutcome::Conflict { files } => {
                board
                    .set_conflict(
                        &ticket.id,
                        &Conflict {
                            target: target.target.clone(),
                            files: files.clone(),
                            reason: ConflictReason::Merge,
                            moved: Vec::new(),
                        },
                    )
                    .await?;
                LocalMergeOutcome::Conflict {
                    target: target.target,
                    files,
                }
            }
            MergeOutcome::CheckFailed { exit, output } => {
                // Recorded like a conflict, with no files: it clears when the agent moves on again.
                board
                    .set_conflict(
                        &ticket.id,
                        &Conflict {
                            target: target.target.clone(),
                            files: Vec::new(),
                            reason: ConflictReason::MergeCheck,
                            moved: Vec::new(),
                        },
                    )
                    .await?;
                let command = command.unwrap_or_default();
                let tail = merge_check::output_tail(&output);
                failed = Some(CheckFailure {
                    repo: None,
                    target: target.target.clone(),
                    command: command.clone(),
                    exit,
                    output,
                });
                LocalMergeOutcome::CheckFailed {
                    target: target.target,
                    command,
                    exit,
                    output: tail,
                    repo: None,
                }
            }
            MergeOutcome::CheckStopped => LocalMergeOutcome::CheckStopped {
                target: target.target,
            },
            MergeOutcome::TargetMoved { message } => LocalMergeOutcome::TargetMoved { message },
        };
        Ok(Merge { outcome, failed })
    }

    /// After a Local merge into a base branch (d0121): a fetch that failed leaves its warning ("merged into your local
    /// main") on the ticket and in History; one that worked clears an earlier warning. A local-only target isn't fetched.
    async fn remote_after_merge(
        &self,
        merged: &Ticket,
        request: &MergeRequest,
        fetch_failed: Option<crate::git::FetchFailure>,
        actor: &Actor,
    ) -> Result<(), BoardError> {
        let board = &self.inner.board;
        match fetch_failed {
            Some(failure) => {
                let warning = crate::domain::RemoteWarning {
                    went_on: crate::domain::WentOn::Merged,
                    reason: failure.reason(),
                    remote: failure.remote,
                    branch: request.target.clone(),
                };
                board
                    .record_remote_warning(&merged.id, &warning, actor)
                    .await
            }
            None if request.sync_target => board.clear_remote_warning(&merged.id).await,
            None => Ok(()),
        }
    }

    /// Whether the optional agent limit is on and every slot is taken (d0016). Back-pressure doesn't hold a
    /// user's click.
    pub async fn limit_full(&self) -> Result<bool, BoardError> {
        let status = self.inner.scheduler.status().await?;
        Ok(status.limits.enabled && status.holding >= status.limits.max_concurrency.max(1))
    }

    /// The action's bookkeeping: posts the user's comment, moves the ticket to `to` (Agent Working or Queued) with the
    /// skill still to run, if any. Returns what the agent is told after the skill (stored already for a queued
    /// ticket).
    async fn record(
        &self,
        ticket: &Ticket,
        action: &Return<'_>,
        to: Status,
        skill: Option<&str>,
        actor: &Actor,
    ) -> Result<Option<String>, BoardError> {
        let board = &self.inner.board;
        match action {
            Return::SendBack { hand_over } => board
                .record_send_back(ticket, *hand_over, to, skill, actor)
                .await
                .map(|sent| sent.told),
            Return::Fix {
                target,
                repo,
                hand_over,
            } => board
                .record_conflict_fix(ticket, target, *repo, *hand_over, to, skill, actor)
                .await
                .map(|()| None),
            Return::PrComments { hand_over } => board
                .record_send_back_pr(ticket, *hand_over, to, skill, actor)
                .await
                .map(Some),
            Return::DragBack(back) => back.record(board, ticket, to, skill, actor).await,
        }
    }

    /// Returns a ticket to its agent with the action's skill: types it into the live session, resumes the
    /// conversation with it, or queues the ticket while the limit is full. The user's comment's report, if any, is
    /// discarded when nothing was posted (unsent text asked first, or a refusal).
    async fn return_to_agent(
        &self,
        ticket: &Ticket,
        action: Return<'_>,
        clear_first: bool,
        actor: &Actor,
    ) -> Result<ReturnOutcome, BoardError> {
        let hand_over = action.hand_over();
        let outcome = self.return_with(ticket, &action, clear_first, actor).await;
        if matches!(outcome, Ok(ReturnOutcome::NeedsConfirmation { .. }))
            && let Some(hand_over) = hand_over
        {
            hand_over.discard_unposted(&self.inner.board).await;
        }
        settled(&self.inner.board, hand_over, outcome).await
    }

    async fn return_with(
        &self,
        ticket: &Ticket,
        action: &Return<'_>,
        clear_first: bool,
        actor: &Actor,
    ) -> Result<ReturnOutcome, BoardError> {
        let inner = &self.inner;
        let skill = action.skill(inner.board.pending_line_comments(&ticket.id).await?);
        let full = self.limit_full().await?;
        let live = match action.stage(&inner.board, ticket).await? {
            Some(stage) => {
                crate::start::own_agent_session(&inner.board, &inner.sessions, ticket, Some(&stage))
                    .await?
            }
            None => inner.sessions.running_of(&ticket.id, SessionKind::Agent),
        };
        // A permission prompt on its screen is said as such: its line isn't the user's text.
        if !full
            && !clear_first
            && let Some(session) = &live
            && let Some(asks) = prompt_first(&inner.board, &inner.sessions, ticket, &session.id)
        {
            return Ok(asks);
        }
        if !full
            && !clear_first
            && let Some(session) = &live
            && inner
                .sessions
                .has_unsent_input(&session.id)
                .map_err(other)?
        {
            return Ok(ReturnOutcome::NeedsConfirmation {
                ticket: ticket.key.clone(),
                unclearable_by: inner
                    .deliveries
                    .unclearable_by(&session.id)
                    .map_err(other)?,
                prompt: None,
            });
        }
        let key = ticket.key.to_string();
        match (&live, full) {
            (_, true) => {
                self.record(ticket, action, Status::Queued, skill, actor)
                    .await?;
                inner.scheduler.wake();
            }
            (Some(session), false) => {
                // The build first, then the skill; the ticket's lock is held until it is in Dev, so no Free
                // takes the build away meanwhile.
                let _held = inner
                    .ticket_env
                    .fetch_for_agent(ticket, action.fetch_why(), actor)
                    .await;
                let told = self
                    .record(ticket, action, Status::Working, None, actor)
                    .await?;
                // The skill, then what came back (never the note's text: the agent reads it in `prime`, CMT-05); no
                // skill, the sentence alone.
                let text = match skill {
                    Some(skill) => inner
                        .deliveries
                        .skill_text(&session.id, skill, told.as_deref()),
                    None => told.unwrap_or_default(),
                };
                // Pending for the agent once typed (d0118).
                let typed = inner
                    .deliveries
                    .hand_off(
                        &session.id,
                        HandOff::new(action.hand_off(), text),
                        clear_first,
                    )
                    .await;
                match typed.map_err(other)? {
                    Delivery::Sent { .. } => {}
                    // Text was typed in the moment between the check and the send: it stays as the user typed it.
                    Delivery::NeedsConfirmation { .. } => tracing::warn!(
                        ticket = %ticket.key,
                        "unsent text appeared before the skill was typed"
                    ),
                }
            }
            (None, false) => {
                self.record(ticket, action, Status::Queued, skill, actor)
                    .await?;
                match inner.starter.start(&key, actor, Start::Auto).await? {
                    StartOutcome::Started(_)
                    | StartOutcome::Skipped
                    | StartOutcome::Kept
                    | StartOutcome::InCheck => {}
                    StartOutcome::Held { message } | StartOutcome::Interrupted { message, .. } => {
                        tracing::warn!(ticket = %ticket.key, %message, "resuming the agent stopped");
                    }
                }
            }
        }
        Ok(ReturnOutcome::Done {
            ticket: Box::new(inner.board.ticket(&key).await?),
        })
    }
}

/// A Local merge's answer, with what the hand-back of a failed Merge check needs.
struct Merge {
    outcome: LocalMergeOutcome,
    failed: Option<CheckFailure>,
}

impl From<LocalMergeOutcome> for Merge {
    fn from(outcome: LocalMergeOutcome) -> Self {
        Self {
            outcome,
            failed: None,
        }
    }
}

/// A failed Merge check (d0120): the file holding its output.
pub(crate) struct CheckFailure {
    /// The repo whose check failed, when the ticket has several (tuq 137): named in the comment.
    pub(crate) repo: Option<String>,
    pub(crate) target: String,
    pub(crate) command: String,
    pub(crate) exit: Option<i32>,
    pub(crate) output: PathBuf,
}

/// What returns a ticket to its agent.
enum Return<'a> {
    /// The user's note as their comment, if they wrote one.
    SendBack { hand_over: Option<&'a HandOver> },
    /// A Delivery's conflict (FLW-17), or its failed Merge check with the comment to post (d0120).
    Fix {
        target: &'a str,
        /// The repo it happened in, for a ticket with several (tuq 137).
        repo: Option<&'a str>,
        hand_over: Option<&'a HandOver>,
    },
    /// Send back with PR comments (FLW-16): the agent reads them with `otaq review feedback`.
    PrComments { hand_over: Option<&'a HandOver> },
    /// A drag back to an earlier Agent stage with the user's instructions (FLW-18).
    DragBack(drag::Back<'a>),
}

impl<'a> Return<'a> {
    fn hand_over(&self) -> Option<&'a HandOver> {
        match self {
            Self::SendBack { hand_over } | Self::PrComments { hand_over } => *hand_over,
            Self::DragBack(back) => back.hand_over,
            Self::Fix { hand_over, .. } => *hand_over,
        }
    }

    /// The skill it runs: `address-review` for a code review only (`line_comments` going with a Send back or a drag
    /// back, or PR comments, d0131 Q514), `restack` for a conflict; `None` when the plain sentence goes alone.
    fn skill(&self, line_comments: u32) -> Option<&'static str> {
        match self {
            Self::SendBack { .. } | Self::DragBack(_) if line_comments == 0 => None,
            Self::SendBack { .. } | Self::PrComments { .. } | Self::DragBack(_) => {
                Some(ADDRESS_REVIEW_SKILL)
            }
            Self::Fix { .. } => Some(RESTACK_SKILL),
        }
    }

    /// The Agent stage it returns to when that may not be the live session's (a Send back to the check's stage,
    /// d0131; a drag back); `None` for the returns to the nearest one, whose session is the live one.
    async fn stage(&self, board: &Board, ticket: &Ticket) -> Result<Option<String>, BoardError> {
        Ok(match self {
            Self::SendBack { .. } => board.back_stage(ticket, Status::Working).await?,
            Self::DragBack(back) => Some(back.stage.id.clone()),
            Self::Fix { .. } | Self::PrComments { .. } => None,
        })
    }

    /// What the card says while the agent hasn't picked it up (d0118).
    fn hand_off(&self) -> HandOffKind {
        match self {
            Self::SendBack { .. } | Self::PrComments { .. } | Self::DragBack(_) => {
                HandOffKind::SendBack
            }
            // A failed Merge check comes back with its comment (d0120).
            Self::Fix {
                hand_over: Some(_), ..
            } => HandOffKind::MergeCheck,
            Self::Fix { .. } => HandOffKind::MergeConflict,
        }
    }

    fn fetch_why(&self) -> FetchWhy {
        match self {
            Self::SendBack { .. } | Self::PrComments { .. } | Self::DragBack(_) => {
                FetchWhy::SendBack
            }
            Self::Fix { .. } => FetchWhy::Fix,
        }
    }
}

fn other(e: impl std::fmt::Display) -> BoardError {
    BoardError::refused(Refusal::SessionEnded, e.to_string())
}
