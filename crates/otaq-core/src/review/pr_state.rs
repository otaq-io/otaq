//! **Mark merged** and **Mark closed** (REV-13, CLS-02, SCH-05; d0017, d0033, d0049). Otaq never watches
//! PRs (no polling, no webhooks): the user says what happened to an Approved · PR open ticket.
//!
//! Mark merged: Done · Merged, the Done cleanup (agent and Run/Shell stop, ports freed, worktree removed unless
//! dirty), then the base is fetched before the tickets that just became ready start
//! (`Scheduler::on_parent_merged`), and the tickets in Review that merge into the same base are test-merged
//! against it (the early conflict flag). Mark closed: Close ticket after the user's confirmation.
//!
//! **Several repos** (tuq 136): each repo's PR row has its own Mark merged and Mark closed ([`Review::mark_pr`]), and
//! the PR section's Mark all merged is [`Review::mark_merged`] on the whole ticket. The ticket stays PR open until
//! every PR is marked, then ends: all merged → Done · Merged; all closed with nothing landed → Closed · not merged;
//! a mix (a home merged locally counts as landed) → Done · partly merged ([`Outcome::PartlyMerged`]), counting as
//! merged so waiting tickets start.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::Review;
use crate::board::tickets::{EventKind, Ticket, record_event};
use crate::board::{BoardError, Refusal};
use crate::domain::{Actor, Outcome, Status, TicketKey};
use crate::pr::repos::{DeliveredRepo, PrEnd};
use crate::store::now_ms;
use crate::store::tickets::set_state_since;

/// The answer to Mark merged: the ticket, and the waiting tickets that started ("2 waiting tickets started").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkedMerged {
    pub ticket: Box<Ticket>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub started: Vec<TicketKey>,
}

impl Review {
    /// **Mark merged** on Approved · PR open.
    pub async fn mark_merged(&self, key: &str, actor: &Actor) -> Result<MarkedMerged, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let ticket = board.ticket(key).await?;
        if ticket.status != Status::PrOpen {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; Mark merged works on a ticket with an open PR",
                    ticket.key,
                    ticket.status.label()
                ),
            ));
        }
        // Several repos: Mark all merged marks every PR not marked yet, then the ticket ends by what they are.
        if let Some(repos) = board.delivered_repos(&ticket).await? {
            let mut tx = board.store().begin_write().await?;
            for r in repos.iter().filter(|r| r.by_pr()) {
                crate::repos::tickets::set_landed(&mut *tx, &ticket.id, &r.row.repo_id, true, None)
                    .await?;
                record_marked(&mut tx, &ticket, r, true, actor).await?;
            }
            tx.commit().await?;
            return self.end_when_marked(&ticket, actor).await;
        }
        self.end_merged(&ticket, Outcome::Merged, actor).await
    }

    /// **Mark merged** or **Mark closed** on one PR row of a several-repo ticket (tuq 136): that repo's PR only, no
    /// question asked (the user just did it on the PR host). The ticket ends once every PR is marked.
    pub async fn mark_pr(
        &self,
        key: &str,
        repo: &str,
        merged: bool,
        actor: &Actor,
    ) -> Result<MarkedMerged, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket(key).await?;
        let what = match merged {
            true => "Mark merged",
            false => "Mark closed",
        };
        if ticket.status != Status::PrOpen {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; {what} works on a ticket with an open PR",
                    ticket.key,
                    ticket.status.label()
                ),
            ));
        }
        let Some(repos) = board.delivered_repos(&ticket).await? else {
            return Err(BoardError::refused(
                Refusal::NotAllowed,
                format!("{} has one repo: mark its PR on the ticket", ticket.key),
            ));
        };
        let Some(r) = repos
            .iter()
            .find(|r| r.row.repo_id == repo || r.name() == repo)
        else {
            return Err(BoardError::refused(
                Refusal::NotAllowed,
                format!("{} has no PR in {repo}", ticket.key),
            ));
        };
        if !r.open() {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!("{}'s PR in {} isn't open", ticket.key, r.name()),
            ));
        }
        let mut tx = board.store().begin_write().await?;
        match merged {
            true => {
                crate::repos::tickets::set_landed(&mut *tx, &ticket.id, &r.row.repo_id, true, None)
                    .await?
            }
            false => {
                crate::repos::tickets::set_pr_closed(&mut *tx, &ticket.id, &r.row.repo_id).await?
            }
        }
        record_marked(&mut tx, &ticket, r, merged, actor).await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, repo = %r.name(), merged, "PR marked");
        self.end_when_marked(&ticket, actor).await
    }

    /// A several-repo ticket once a PR was marked: still PR open while any PR is, else it ends by how they ended.
    async fn end_when_marked(
        &self,
        ticket: &Ticket,
        actor: &Actor,
    ) -> Result<MarkedMerged, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket_by_id(&ticket.id).await?;
        let repos = board.delivered_repos(&ticket).await?.unwrap_or_default();
        match crate::pr::repos::end_of(&repos) {
            PrEnd::NotYet => Ok(MarkedMerged {
                ticket: Box::new(ticket),
                started: Vec::new(),
            }),
            PrEnd::Merged => self.end_merged(&ticket, Outcome::Merged, actor).await,
            PrEnd::PartlyMerged => self.end_merged(&ticket, Outcome::PartlyMerged, actor).await,
            PrEnd::Closed => {
                let closed = self.close(&ticket.key.to_string(), true, actor).await?;
                Ok(MarkedMerged {
                    ticket: Box::new(closed),
                    started: Vec::new(),
                })
            }
        }
    }

    /// Done with `outcome` (Merged, or several repos' PartlyMerged): the Delivery finished, the Done cleanup, the
    /// base fetched before the waiting tickets start, the early conflict flag in each repo that landed.
    async fn end_merged(
        &self,
        ticket: &Ticket,
        outcome: Outcome,
        actor: &Actor,
    ) -> Result<MarkedMerged, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let key = &ticket.key.to_string();
        let several = ticket.repos.len() > 1;
        let to = Status::Merged;
        let now = now_ms();
        // Its waiting children start below, from the fetched base, not in a pass the record sets off.
        let _landing = inner.scheduler.landing(&ticket.key);
        // The Delivery finished (STG-06).
        let moved = board
            .moved(ticket, ticket.status, crate::flow::engine::Move::Delivered)
            .await
            .ok();
        let mut tx = board.store().begin_write().await?;
        if let Some(moved) = &moved {
            moved.record(&mut tx, &ticket.id, None).await?;
        }
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = NULL, state = ?, outcome = ?, conflicts_with = NULL,
                                conflict_files = NULL, conflict_reason = NULL, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(to.as_str())
        .bind(outcome.as_str())
        .bind(actor.to_string())
        .bind(now)
        .bind(to.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        // Its PR merged: the repo's work landed. Several repos' rows were marked one by one.
        if !several {
            for repo in &ticket.repos {
                crate::repos::tickets::set_landed(&mut *tx, &ticket.id, &repo.repo, true, None)
                    .await?;
            }
        }
        let mut payload =
            json!({ "from": ticket.status, "pr": ticket.flags.pr_number, "marked": true });
        if outcome != Outcome::Merged {
            payload["outcome"] = json!(outcome.as_str());
        }
        record_event(&mut tx, &ticket.id, EventKind::Merged, actor, payload).await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, "marked merged");
        let merged = board.ticket_by_id(&ticket.id).await?;
        // Done: the session ends, Run and Shell stop, ports return, the worktree goes unless it has changes.
        if let Err(e) = self.finish(&merged).await {
            tracing::warn!(ticket = %merged.key, error = %e, "Done cleanup failed");
        }
        // The base is fetched first, then waiting tickets start from it (SCH-05, T-0081).
        let started = match inner.scheduler.on_parent_merged(key).await {
            Ok(plan) => plan.start.into_iter().map(|t| t.key).collect(),
            Err(e) => {
                tracing::warn!(ticket = %ticket.key, error = %e, "can't start the waiting tickets");
                Vec::new()
            }
        };
        // The early conflict flag against the fetched base (GIT-04), in each repo that landed.
        if several {
            let project = ticket.key.project.to_string();
            for r in board.delivered_repos(&merged).await?.unwrap_or_default() {
                if !r.landed() {
                    continue;
                }
                let target = r.row.base_branch.clone().unwrap_or_default();
                if let Err(e) = self
                    .flag_conflicts(&project, &PathBuf::from(&r.row.path), &target)
                    .await
                {
                    tracing::warn!(%target, error = %e, "can't test-merge the tickets in Review");
                }
            }
        } else if let Ok(target) = board.merge_target(&merged).await
            && let Some(row) =
                crate::repos::tickets::one_of_ticket(board.store().pool(), &merged.id).await?
        {
            // Its one repo's checkout.
            if let Err(e) = self
                .flag_conflicts(
                    &ticket.key.project.to_string(),
                    &PathBuf::from(&row.path),
                    &target.target,
                )
                .await
            {
                tracing::warn!(target = %target.target, error = %e, "can't test-merge the tickets in Review");
            }
        }
        Ok(MarkedMerged {
            ticket: Box::new(board.ticket_by_id(&ticket.id).await?),
            started,
        })
    }

    /// **Mark closed** on Approved · PR open, after the user confirmed: closed like Close ticket (branch kept,
    /// worktree removed unless dirty, Run and Shell stop).
    pub async fn mark_closed(
        &self,
        key: &str,
        confirm: bool,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket(key).await?;
        if ticket.status != Status::PrOpen {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; Mark closed works on a ticket with an open PR",
                    ticket.key,
                    ticket.status.label()
                ),
            ));
        }
        if !confirm {
            return Err(BoardError::refused(
                Refusal::NeedsConfirmation,
                format!(
                    "Mark {}'s PR as closed? The ticket ends Closed · not merged; its branch is kept.",
                    ticket.key
                ),
            ));
        }
        // Several repos: every PR not marked yet is closed; the ticket ends by what they all are.
        if let Some(repos) = board.delivered_repos(&ticket).await? {
            let mut tx = board.store().begin_write().await?;
            for r in repos.iter().filter(|r| r.by_pr()) {
                crate::repos::tickets::set_pr_closed(&mut *tx, &ticket.id, &r.row.repo_id).await?;
                record_marked(&mut tx, &ticket, r, false, actor).await?;
            }
            tx.commit().await?;
            return Ok(*self.end_when_marked(&ticket, actor).await?.ticket);
        }
        let closed = self.close(key, true, actor).await?;
        for repo in &ticket.repos {
            crate::repos::tickets::set_pr_closed(board.store().pool(), &ticket.id, &repo.repo)
                .await?;
        }
        Ok(closed)
    }
}

/// History's line for one repo's PR marked (several repos, tuq 136): "PR #12 marked merged · backend".
async fn record_marked(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ticket: &Ticket,
    repo: &DeliveredRepo,
    merged: bool,
    actor: &Actor,
) -> Result<(), BoardError> {
    record_event(
        tx,
        &ticket.id,
        EventKind::PrMarked,
        actor,
        json!({
            "repo": repo.name(),
            "number": repo.row.pr_number,
            "state": if merged { crate::pr::repos::MERGED } else { crate::pr::repos::CLOSED },
        }),
    )
    .await?;
    Ok(())
}
