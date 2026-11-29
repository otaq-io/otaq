//! **The Delivery** (FLW-15, FLW-16, FLW-17; d0108, d0038, d0050, d0059, d0064, d0018): what happens once a ticket
//! reaches its flow's Delivery stage, in its mode, and when the work comes back from it.
//!
//! - **Automatic mode** ([`run_automatic`], called through [`crate::board::merge::DeliveryLink`] after every move that
//!   can enter the Delivery): `delivers: local` Local-merges without the confirmation, with the squash message the
//!   confirmation would propose: Done · "Merged automatically", a History line, no needs-you item and no notification;
//!   the Done cleanup and the waiting tickets follow as after any Local merge (the flow is the user's standing
//!   go-ahead). `delivers: pr` runs the Delivery's agent with its PR skill and no dialog ([`crate::pr::service`]).
//!   With a check before it not passed (skipped, moved past) or none at all, the ticket records "Delivered without
//!   checks"; a skipped or moved-past check never stops it. A base that diverged or the
//!   user's dirty checkout stops it, turquoise, with the Local merge's message; Retry merge and Move to Review are
//!   the user's ([`crate::board::merge`]). A project's hook refusing the merge or a PR's commit message, or a push
//!   that didn't land, keeps the ticket where it was (To deliver, or Review for the user's click) with Needs you and
//!   its retry: none of them is the agent's to fix.
//! - **Click mode** stays the user's Local merge or Open PR (0050's dialog).
//! - **A conflict**, in either mode ([`Review::delivery_conflict`]): nothing merged; the ticket's nearest earlier
//!   Agent stage takes it back and its session gets `restack` **without a click** (typed once its input line is
//!   empty, never over the user's text, or resumed): "Merge conflict · fixing". The fixed ticket walks the later
//!   stages again. The third conflict in a row stops it there, turquoise: "Keeps conflicting with `<target>`". A
//!   merge in between resets the count.
//! - **A failed Merge check** (d0120, [`Review::delivery_check_failed`]): the same path, with a comment "Merge check
//!   `npm test` failed on the result with main merged in (exit 1). Fix it, then submit again." holding the output as
//!   its report (d0109): "Merge check failed · fixing". It counts toward the same three in a row; when the third is a
//!   failed check the stop says "Merge check keeps failing on `<target>`".
//! - **Send back with PR comments** ([`Review::send_back_pr`]): a card whose PR is open goes back to its nearest
//!   earlier Agent stage, whose session resumes with `address-review` (it reads the unresolved PR comments with `otaq
//!   review feedback`) and the user's optional note; the later stages run again and the Delivery pushes to the same
//!   PR in its mode.

use super::merge_check::capped_output;
use super::{CheckFailure, LocalMergeOutcome, Merge, Return, ReturnOutcome, Review, other};
use crate::board::BoardError;
use crate::board::Refusal;
use crate::board::hand_over::{HandOver, settled};
use crate::board::merge::DELIVERY_CONFLICT_LIMIT;
use crate::board::reports::ReportSource;
use crate::board::ticket_comments::CommentAuthor;
use crate::board::tickets::Ticket;
use crate::domain::validation::{
    keeps_conflicting, keeps_failing_merge_check, merge_check_failed, merge_check_failed_told,
    merged_toast,
};
use crate::domain::{Actor, AutoMergeStop, Status};
use crate::flow::Delivers;
use crate::pr::service::Prs;
use crate::protocol::Event;
use crate::session::hand_offs::HandOff;

/// Why a merge waits for the user's name and email, and where they set them.
pub const NO_IDENTITY: &str = "git doesn\u{2019}t know your name and email yet. Set them in Settings \u{2192} Git & pull requests, then retry.";
use crate::session::{SessionKind, Start};
use crate::start::StartOutcome;

/// What one automatic Delivery, or a Delivery's conflict, did.
#[derive(Debug, Clone, PartialEq)]
pub enum Delivered {
    /// Done · "Merged automatically"; `toast` is the event clients show (UI-07).
    Merged { toast: Box<Event> },
    /// Back to the agent with restack.
    Conflict,
    /// The Merge check failed: back to the agent with restack and the comment (d0120).
    CheckFailed,
    /// Turquoise: kept conflicting, base diverged or checkout dirty.
    Stopped(AutoMergeStop),
    /// The PR Delivery's agent was started with its skill, no dialog.
    PrStarted,
    /// Left waiting in the Delivery for the user's click: uncommitted files in the worktree (never auto-fixed),
    /// the user stopped the Merge check or another git step, or the PR couldn't start.
    Left,
    /// Not an automatic Delivery: the ticket isn't waiting in one, or its Delivery is click mode.
    NotAutomatic,
}

/// The ticket `ticket_id` may have entered its Delivery stage: an automatic Delivery runs now (FLW-15). The merge's
/// toast is published on `events`.
pub async fn run_automatic(
    review: &Review,
    prs: &Prs,
    ticket_id: &str,
) -> Result<Delivered, BoardError> {
    let board = review.board();
    let ticket = board.ticket_by_id(ticket_id).await?;
    if ticket.status != Status::ToDeliver {
        return Ok(Delivered::NotAutomatic);
    }
    let Some(now) = board.delivery_now(&ticket).await? else {
        return Ok(Delivered::NotAutomatic);
    };
    if !now.automatic || !ticket.place.is_in(&now.stage.id) {
        return Ok(Delivered::NotAutomatic);
    }
    let key = ticket.key.to_string();
    match now.delivery.delivers {
        Delivers::Local => review.deliver_locally(&key, now.without_checks).await,
        Delivers::Pr => match prs.open_automatically(&key, now.without_checks).await {
            Ok(()) => Ok(Delivered::PrStarted),
            Err(e) => {
                // Left for the user's click. With no PR provider for the remote the card says so and offers Set up…
                // (delivery problems say what to do); any other reason is in the log and the card offers the click.
                if e.refusal() == Some(crate::board::Refusal::NotAllowed)
                    && e.to_string().contains(crate::pr::provider::NO_PROVIDER)
                {
                    board.mark_no_pr_provider(&ticket.id, true).await?;
                }
                tracing::warn!(ticket = %ticket.key, error = %e, "the automatic PR didn't start");
                Ok(Delivered::Left)
            }
        },
        Delivers::Either => Ok(Delivered::NotAutomatic),
    }
}

impl Review {
    /// The automatic local Delivery of a ticket waiting in its Delivery stage: the Local merge without the
    /// confirmation. `without_checks` records "Delivered without all checks".
    pub async fn deliver_locally(
        &self,
        key: &str,
        without_checks: bool,
    ) -> Result<Delivered, BoardError> {
        let board = &self.inner.board;
        let proposal = board.merge_proposal(key).await?;
        let actor = Actor::current_user();
        let ticket = board.ticket(key).await?;
        // The user's kept edit of the message, once they made one (after a hook refused the proposal, say), else the
        // proposal.
        let message = proposal.edited.as_deref().unwrap_or(&proposal.message);
        let Merge { outcome, failed } = self.merge(key, message, true, &actor).await?;
        if let Some(failed) = failed {
            return self.delivery_check_failed(&ticket, &failed, &actor).await;
        }
        Ok(match outcome {
            LocalMergeOutcome::Merged {
                ticket: merged,
                started,
                hook_changed,
                ..
            } => {
                board
                    .record_delivered_automatically(&merged.id, &proposal.target, without_checks)
                    .await?;
                tracing::info!(ticket = %merged.key, target = %proposal.target, "merged automatically");
                let into = proposal.target.clone();
                let round = (!without_checks).then(|| {
                    ticket
                        .flags
                        .review_entry
                        .map_or(ticket.validation_round, |e| e.round)
                });
                let started: Vec<String> = started.iter().map(ToString::to_string).collect();
                let (title, mut message) =
                    merged_toast(&ticket.key.to_string(), &into, round, &started);
                // A hook changed what landed: said as Approve & merge says it, with Show changes.
                if let Some(changes) = &hook_changed {
                    message.push_str(&format!(" \u{b7} {}", changes.sentence()));
                }
                Delivered::Merged {
                    toast: Box::new(Event::MergedAutomatically {
                        project: ticket.key.project.to_string(),
                        key: ticket.key.clone(),
                        title,
                        message,
                        hook_changed,
                    }),
                }
            }
            LocalMergeOutcome::Conflict { target, .. } => {
                self.delivery_conflict(&ticket, &target, &actor).await?
            }
            LocalMergeOutcome::RefusedDiverged { message } => {
                board
                    .delivery_stopped(&ticket.id, AutoMergeStop::BaseDiverged, &message, false)
                    .await?;
                Delivered::Stopped(AutoMergeStop::BaseDiverged)
            }
            LocalMergeOutcome::RefusedDirtyCheckout { message } => {
                board
                    .delivery_stopped(&ticket.id, AutoMergeStop::CheckoutDirty, &message, false)
                    .await?;
                Delivered::Stopped(AutoMergeStop::CheckoutDirty)
            }
            // Stopped as a failed git step is, with what to do in plain words; Retry merge once it's set.
            LocalMergeOutcome::NeedsIdentity { .. } => {
                let message = crate::domain::validation::delivery_failed(NO_IDENTITY);
                board
                    .delivery_stopped(&ticket.id, AutoMergeStop::DeliveryFailed, &message, false)
                    .await?;
                Delivered::Stopped(AutoMergeStop::DeliveryFailed)
            }
            // Stopped already, waiting To deliver with the refusal on it, as after the user's click.
            LocalMergeOutcome::HookRefused { .. } => Delivered::Stopped(AutoMergeStop::HookRefused),
            // Some repos landed and the rest didn't: stopped already, To deliver with Retry on it (tuq 136).
            LocalMergeOutcome::PartlyLanded { .. } => {
                Delivered::Stopped(AutoMergeStop::PartlyLanded)
            }
            // A target moved while it merged, nothing landed: stopped as a base that moved is, Retry merge.
            LocalMergeOutcome::TargetMoved { message } => {
                board
                    .delivery_stopped(&ticket.id, AutoMergeStop::BaseDiverged, &message, false)
                    .await?;
                Delivered::Stopped(AutoMergeStop::BaseDiverged)
            }
            LocalMergeOutcome::RefusedUncommitted { message, .. } => {
                tracing::warn!(ticket = %ticket.key, %message, "not merged automatically");
                Delivered::Left
            }
            // No repo changed: it ended Done · nothing to merge, as the Approve menu's Done ends it (tuq 136).
            LocalMergeOutcome::NothingToMerge { .. } => Delivered::Left,
            LocalMergeOutcome::Changed { .. }
            | LocalMergeOutcome::CheckStopped { .. }
            | LocalMergeOutcome::Stopped { .. }
            | LocalMergeOutcome::CheckFailed { .. } => Delivered::Left,
        })
    }

    /// Merging `target` into the branch for a Delivery conflicted (FLW-17), in either mode: the nearest earlier Agent stage's
    /// session fixes it with `restack`, no click; the third conflict in a row stops it, turquoise.
    pub(crate) async fn delivery_conflict(
        &self,
        ticket: &Ticket,
        target: &str,
        actor: &Actor,
    ) -> Result<Delivered, BoardError> {
        self.hand_back(ticket, target, None, None, actor).await
    }

    /// The Merge check failed on the merged result (d0120), in either mode: as a conflict ([`Self::delivery_conflict`])
    /// with the comment "Merge check `npm test` failed on the result with main merged in (exit 1). Fix it, then submit
    /// again." and the output as its report (d0109), posted as the user's (the click or the flow is their go-ahead).
    pub(crate) async fn delivery_check_failed(
        &self,
        ticket: &Ticket,
        failed: &CheckFailure,
        actor: &Actor,
    ) -> Result<Delivered, BoardError> {
        let board = &self.inner.board;
        let body = match &failed.repo {
            Some(repo) => crate::domain::validation::merge_check_failed_in(
                repo,
                &failed.command,
                &failed.target,
                failed.exit,
            ),
            None => merge_check_failed(&failed.command, &failed.target, failed.exit),
        };
        let report = match capped_output(&failed.output) {
            Ok(path) => vec![ReportSource::Path(path)],
            Err(e) => {
                tracing::warn!(ticket = %ticket.key, error = %e, "can't read the merge check's output");
                Vec::new()
            }
        };
        let author = CommentAuthor::User {
            name: actor.to_string(),
        };
        let hand_over = board.hand_over(ticket, author, &body, report).await?;
        // Several repos: what goes back, the stop after the third and History name the repo.
        let result = self
            .hand_back(
                ticket,
                &failed.target,
                failed.repo.as_deref(),
                hand_over.as_ref(),
                actor,
            )
            .await;
        settled(board, hand_over.as_ref(), result).await
    }

    /// A conflict (`check` `None`) or a failed Merge check (`check`, its comment) goes back to the agent, or stops
    /// after the third in a row: both count toward the same limit (d0120), and so does the test merge's (d0127).
    /// `repo` names the repo it happened in, for a ticket with several (tuq 137).
    pub(super) async fn hand_back(
        &self,
        ticket: &Ticket,
        target: &str,
        repo: Option<&str>,
        check: Option<&HandOver>,
        actor: &Actor,
    ) -> Result<Delivered, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket_by_id(&ticket.id).await?;
        if ticket.auto_merge_conflicts + 1 < DELIVERY_CONFLICT_LIMIT {
            self.hand_conflict_to_agent(&ticket, target, repo, check, actor)
                .await?;
            return Ok(match check {
                Some(_) => Delivered::CheckFailed,
                None => Delivered::Conflict,
            });
        }
        if let Some(comment) = check {
            post_now(board, &ticket, comment, actor).await?;
        }
        let (stop, text) = match check {
            Some(_) => (
                AutoMergeStop::KeepsFailingMergeCheck,
                match repo {
                    Some(repo) => format!("{} in {repo}", keeps_failing_merge_check(target)),
                    None => keeps_failing_merge_check(target),
                },
            ),
            None => (AutoMergeStop::KeepsConflicting, keeps_conflicting(target)),
        };
        board
            .delivery_stopped(&ticket.id, stop, &text, true)
            .await?;
        Ok(Delivered::Stopped(stop))
    }

    /// Back to the agent with restack, no click: queued for its input line like any automatic message, or the
    /// conversation resumed with it. A failed Merge check's comment (`check`) is posted with the move, and a live
    /// session is told where to read it.
    async fn hand_conflict_to_agent(
        &self,
        ticket: &Ticket,
        target: &str,
        repo: Option<&str>,
        check: Option<&HandOver>,
        actor: &Actor,
    ) -> Result<(), BoardError> {
        let inner = &self.inner;
        let action = Return::Fix {
            target,
            repo,
            hand_over: check,
        };
        let skill = super::RESTACK_SKILL;
        let full = self.limit_full().await?;
        let live = inner.sessions.running_of(&ticket.id, SessionKind::Agent);
        let back_at_work = live.is_some() && !full;
        match (&live, full) {
            (Some(session), false) => {
                // A build freed at Review comes back first (M19-c); a queued or resumed ticket gets it at its start.
                let _held = inner
                    .ticket_env
                    .fetch_for_agent(ticket, action.fetch_why(), actor)
                    .await;
                self.record(ticket, &action, Status::Working, None, actor)
                    .await?;
                let told = check.map(|_| match repo {
                    Some(repo) => crate::domain::validation::merge_check_failed_told_in(
                        &ticket.key,
                        target,
                        repo,
                    ),
                    None => merge_check_failed_told(&ticket.key, target),
                });
                let text = inner
                    .deliveries
                    .skill_text(&session.id, skill, told.as_deref());
                inner
                    .deliveries
                    .queue_hand_off(&session.id, HandOff::new(action.hand_off(), text))
                    .await
                    .map_err(other)?;
            }
            (_, true) => {
                self.record(ticket, &action, Status::Queued, Some(skill), actor)
                    .await?;
                inner.scheduler.wake();
            }
            (None, false) => {
                self.record(ticket, &action, Status::Queued, Some(skill), actor)
                    .await?;
                match inner
                    .starter
                    .start(&ticket.key.to_string(), actor, Start::Auto)
                    .await?
                {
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
        inner.board.count_delivery_conflict(&ticket.id).await?;
        tracing::info!(ticket = %ticket.key, %target, merge_check = check.is_some(), "conflict handed to the agent");
        // The ticket is out of Review in a session that keeps running: a prompt Review kept calm there (the message
        // writer's, still waiting) reads Needs you now, and the restack waits behind it until the user answers it.
        if back_at_work {
            let back = super::finish::FinishedTicket {
                id: ticket.id.clone(),
                key: ticket.key.clone(),
                status: Status::MergeConflictFixing,
            };
            let hooks = inner
                .back_at_work_hooks
                .lock()
                .expect("back at work hooks")
                .clone();
            for hook in hooks {
                hook(&back).await;
            }
        }
        Ok(())
    }

    /// Registers a hook run when a conflict or a failed Merge check sent the ticket back to its agent's running
    /// session to be fixed.
    pub fn on_back_at_work(&self, hook: super::finish::FinishedHook) {
        self.inner
            .back_at_work_hooks
            .lock()
            .expect("back at work hooks")
            .push(hook);
    }

    /// **Send back with PR comments** (FLW-16): a ticket whose PR is open goes back to its nearest earlier Agent
    /// stage with `address-review`; the optional `note` (with `attachments`, the dialog's files) is the user's comment
    /// (CMT-05), with no length limit (tuq 112). `clear_first` is the user's "Clear it and send" after a "needs confirmation" answer.
    pub async fn send_back_pr(
        &self,
        key: &str,
        note: &str,
        attachments: Vec<crate::board::reports::ReportSource>,
        clear_first: bool,
        actor: &Actor,
    ) -> Result<ReturnOutcome, BoardError> {
        let ticket = self.inner.board.ticket(key).await?;
        if ticket.status != Status::PrOpen {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; Send back with PR comments works on a ticket whose PR is open",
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
        let action = Return::PrComments {
            hand_over: hand_over.as_ref(),
        };
        self.return_to_agent(&ticket, action, clear_first, actor)
            .await
    }
}

/// Posts a hand-over comment on its own: a failed Merge check's on the stop that ends the retries.
async fn post_now(
    board: &crate::board::Board,
    ticket: &Ticket,
    comment: &HandOver,
    actor: &Actor,
) -> Result<(), BoardError> {
    let mut tx = board.store().begin_write().await?;
    comment.post(&mut tx, &ticket.id, actor).await?;
    tx.commit().await?;
    Ok(())
}
