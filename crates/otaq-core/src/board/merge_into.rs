//! **Merge into another ticket** (the board side): which tickets can take another ticket's branch, the bookkeeping once
//! one did, and which tickets went into which. The git work and the cleanup are [`crate::review::Review::merge_into`].
//!
//! - **Who can be merged in**: a ticket whose Approve menu shows, waiting in the human check whose Pass offers the
//!   Delivery or at the Delivery, with a branch and no PR open (a ticket with an open PR only pushes to it).
//! - **Who can take it** (the host): a ticket of the same project and base (in every repo both have) that isn't Done,
//!   has a branch, and has no
//!   agent at work: it waits in the human check before its Delivery, at its Delivery, or with a PR open, and no
//!   automatic Delivery is under way. A ticket in an earlier check of yours (a Spec review before any code) can't. A
//!   host at its Delivery needs a human check before the Delivery to go back to; in a flow without one, a host waits
//!   in any check of yours.
//! - **Afterwards**: the ticket merged in waits as Merged into in its Delivery stage. It isn't Done, so tickets waiting
//!   on it keep waiting. The host goes back to the human check before its Delivery (one waiting in a human check
//!   stays there), its review starting again on the combined branch. The link is in the `merged_into` table
//!   ([`crate::store::merged_into`]).
//! - **The host closed without landing** ([`Board::record_host_closed`]): each ticket merged into it goes back to the
//!   human check before its Delivery on its own branch, its link forgotten so it can land alone or be merged again.
//! - **When the host lands** (Local merge, the automatic Delivery, Mark merged, or a Done that counts as merged), each
//!   ticket still waiting as Merged into it lands with it ([`Board::record_landed_with`]): Done with the host's outcome
//!   and merge commit, so tickets waiting on it start.

use serde_json::json;

use super::tickets::{EventKind, Ticket, record_event};
use super::{Board, BoardError, Refusal};
use crate::domain::{Actor, Outcome, Status};
use crate::flow::Flow;
use crate::flow::engine::{self, Move};
use crate::repos::Heads;
use crate::store::merged_into::{self, MergedIn};
use crate::store::now_ms;
use crate::store::tickets::set_state_since;

/// Whether `ticket` can be merged into another ticket now: its Approve menu shows (in the human check before the
/// Delivery, or at the Delivery), it has a branch, and no PR is open for it.
pub fn can_be_merged_in(ticket: &Ticket, flow: &Flow) -> bool {
    in_final_review(ticket, flow) && ticket.flags.pr_number.is_none() && branch_of(ticket).is_some()
}

/// Whether `host` can take `ticket`'s branch, from what the tickets and the flow say: same project and base, not
/// Done, a branch, and no agent at work: waiting in the human check before the Delivery, at its Delivery or with a
/// PR open, with no automatic Delivery under way. A host at its Delivery needs a human check before the Delivery to
/// go back to. In a flow without such a check, a host waiting in any check of yours can take it.
pub fn can_take(ticket: &Ticket, host: &Ticket, flow: &Flow) -> bool {
    let back_to_review = engine::human_check_before_delivery(flow).is_some();
    host.id != ticket.id
        && host.key.project == ticket.key.project
        && same_bases(ticket, host)
        && (in_final_review(host, flow) || host.status == Status::PrOpen)
        && (back_to_review || host.status == Status::WaitingForYou)
        && !host.flags.delivering_automatically
        && branch_of(host).is_some()
}

/// Whether `ticket` waits where its work is finished: in the human check right before the Delivery, or at the
/// Delivery. A check of yours earlier in the flow (a Spec review before Dev) comes before any code, so a ticket
/// there is neither merged in nor takes another's branch. A flow without a human check before the Delivery keeps
/// any check of yours.
fn in_final_review(ticket: &Ticket, flow: &Flow) -> bool {
    match ticket.status {
        Status::ToDeliver => true,
        Status::WaitingForYou => match engine::human_check_before_delivery(flow) {
            Some(check) => ticket.place.stage() == Some(check.id.as_str()),
            None => true,
        },
        _ => false,
    }
}

fn branch_of(ticket: &Ticket) -> Option<&str> {
    ticket.branch()
}

/// Whether `host` merges into the same base as `ticket` in every repo both have (one repo: the same base branch).
fn same_bases(ticket: &Ticket, host: &Ticket) -> bool {
    if ticket.repos.len() <= 1 && host.repos.len() <= 1 {
        return host.base().branch() == ticket.base().branch();
    }
    ticket.repos.iter().all(|mine| {
        host.repos
            .iter()
            .find(|theirs| theirs.repo == mine.repo)
            .is_none_or(|theirs| theirs.base.branch() == mine.base.branch())
    })
}

/// A merge's commits in a History payload: `commit` for one repo, as always, `commits` (repo id → commit) for several.
fn put_commits(payload: &mut serde_json::Value, commits: &Heads) {
    match commits.single() {
        Some(commit) => payload["commit"] = json!(commit),
        None => payload["commits"] = serde_json::from_str(&commits.to_json()).unwrap_or_default(),
    }
}

impl Board {
    /// The tickets `key` can be merged into (the picker), in key order.
    pub async fn merge_into_hosts(&self, key: &str) -> Result<Vec<Ticket>, BoardError> {
        let ticket = self.ticket(key).await?;
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        let mut hosts: Vec<Ticket> = self
            .tickets(ticket.key.project.as_str())
            .await?
            .into_iter()
            .filter(|host| can_take(&ticket, host, &flow))
            .collect();
        hosts.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(hosts)
    }

    /// The host `key` was merged into, if it was.
    pub async fn merged_into(&self, key: &str) -> Result<Option<MergedIn>, BoardError> {
        let id = self.ticket_id(key).await?;
        Ok(merged_into::of_ticket(self.store().pool(), &id).await?)
    }

    /// Every ticket merged into the host `key`'s branch, oldest first.
    pub async fn merged_in(&self, key: &str) -> Result<Vec<MergedIn>, BoardError> {
        let id = self.ticket_id(key).await?;
        Ok(merged_into::of_host(self.store().pool(), &id).await?)
    }

    /// The tickets still waiting as Merged into `host`, oldest first. Rows of tickets that already landed with it are
    /// the record only.
    pub(crate) async fn waiting_in(&self, host: &Ticket) -> Result<Vec<Ticket>, BoardError> {
        let mut waiting = Vec::new();
        for row in merged_into::of_host(self.store().pool(), &host.id).await? {
            let ticket = self.ticket_by_id(&row.ticket_id).await?;
            if ticket.status == Status::MergedInto {
                waiting.push(ticket);
            }
        }
        Ok(waiting)
    }

    /// `host` landed (it is Done and counts as merged): `ticket`, merged into it, lands with it. Done with the host's
    /// outcome and merge commit (Done · Merged after a merge, Done · not merged when the host finished without one),
    /// and a History line "Landed with SHOP-18". The cleanup is the caller's.
    pub(crate) async fn record_landed_with(
        &self,
        ticket: &Ticket,
        host: &Ticket,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let now = now_ms();
        let to = Status::Merged;
        let outcome: Option<String> =
            sqlx::query_scalar("SELECT outcome FROM tickets WHERE id = ?")
                .bind(&host.id)
                .fetch_one(self.store().pool())
                .await?;
        let host_rows = crate::repos::tickets::of_ticket(self.store().pool(), &host.id).await?;
        let commit = host_rows.first().and_then(|r| r.merge_commit_sha.clone());
        // With several repos it lands in each repo it was merged into, as the host landed there (tuq 122, 136).
        let several = ticket.repos.len() > 1 || host_rows.len() > 1;
        let merged_in = match several {
            true => merged_into::of_ticket(self.store().pool(), &ticket.id).await?,
            false => None,
        };
        // The Delivery it waited in finished.
        let moved = self
            .moved(ticket, ticket.status, Move::Delivered)
            .await
            .ok();
        let mut tx = self.store().begin_write().await?;
        if let Some(moved) = &moved {
            moved.record(&mut tx, &ticket.id, None).await?;
        }
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = NULL, state = ?, outcome = ?, nothing_to_merge = NULL,
                                sent_back_at = NULL, resume_skill = NULL, conflicts_with = NULL, conflict_files = NULL,
                                conflict_reason = NULL, signal_text = NULL, signal_since = NULL, wakeup_at = NULL,
                                merge_check_due = FALSE, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(to.as_str())
        .bind(&outcome)
        .bind(actor.to_string())
        .bind(now)
        .bind(to.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        let mut payload = json!({ "from": ticket.status, "with": host.key });
        if several {
            let mut landed_at = Vec::new();
            for repo in merged_in.iter().flat_map(|m| m.commits.iter()) {
                let Some(host_row) = host_rows.iter().find(|r| r.repo_id == repo.repo) else {
                    continue;
                };
                crate::repos::tickets::set_landed(
                    &mut *tx,
                    &ticket.id,
                    &repo.repo,
                    host_row.landed,
                    host_row.merge_commit_sha.as_deref(),
                )
                .await?;
                if let Some(commit) = &host_row.merge_commit_sha {
                    landed_at.push(crate::repos::RepoHead {
                        repo: repo.repo.clone(),
                        sha: commit.clone(),
                    });
                }
            }
            if !landed_at.is_empty() {
                put_commits(&mut payload, &Heads::new(landed_at));
            }
        } else {
            if let Some(repo) = ticket.one_repo() {
                let landed = outcome.as_deref() == Some(Outcome::Merged.as_str());
                crate::repos::tickets::set_landed(
                    &mut *tx,
                    &ticket.id,
                    &repo.repo,
                    landed,
                    commit.as_deref(),
                )
                .await?;
            }
            if let Some(commit) = &commit {
                payload["commit"] = json!(commit);
            }
        }
        if outcome.as_deref() == Some(Outcome::DoneWithoutMerge.as_str()) {
            payload["not_merged"] = json!(true);
        }
        record_event(&mut tx, &ticket.id, EventKind::Landed, actor, payload).await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, with = %host.key, "landed with the ticket it was merged into");
        self.ticket_by_id(&ticket.id).await
    }

    /// After the squash landed on `host`'s branch as `commits`, one per repo the ticket changed (its head there now):
    /// `ticket` waits as Merged into `host`, and `host` goes back to its review with its review starting again at
    /// those commits. One transaction; the ticket's cleanup (its worktrees go, its branches stay) is the caller's.
    pub(crate) async fn record_merged_into(
        &self,
        ticket: &Ticket,
        host: &Ticket,
        commits: &Heads,
        actor: &Actor,
    ) -> Result<(Ticket, Ticket), BoardError> {
        let into = self.moved(ticket, ticket.status, Move::MergedInto).await?;
        let back = self.moved(host, host.status, Move::MergedIn).await?;
        if into.status != Status::MergedInto {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!("{} can't wait for {}", ticket.key, host.key),
            ));
        }
        let now = now_ms();
        let mut tx = self.store().begin_write().await?;
        into.record(&mut tx, &ticket.id, None).await?;
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = ?, state = ?, conflicts_with = NULL, conflict_files = NULL,
                                conflict_reason = NULL, sent_back_at = NULL, resume_skill = NULL, signal_text = NULL,
                                signal_since = NULL, wakeup_at = NULL, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(into.place.stage_id())
        .bind(Status::MergedInto.as_str())
        .bind(actor.to_string())
        .bind(now)
        .bind(Status::MergedInto.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        merged_into::record(&mut tx, &ticket.id, &host.id, commits, now).await?;
        let mut payload = json!({ "from": ticket.status, "into": host.key });
        put_commits(&mut payload, commits);
        record_event(&mut tx, &ticket.id, EventKind::MergedInto, actor, payload).await?;
        back.record(&mut tx, &host.id, None).await?;
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = ?, state = ?, review_entered_at = ?,
                                conflicts_with = NULL, conflict_files = NULL, conflict_reason = NULL,
                                auto_merge_stop = NULL, hook_refusal = NULL, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(back.place.stage_id())
        .bind(back.status.as_str())
        .bind(now)
        .bind(actor.to_string())
        .bind(now)
        .bind(back.status.as_str())
        .bind(now)
        .bind(&host.id)
        .execute(&mut *tx)
        .await?;
        // Its review starts again at the squash in each repo that took one; its other repos are as reviewed.
        crate::repos::tickets::set_heads(
            &mut tx,
            &host.id,
            crate::repos::tickets::Field::ReviewHead,
            commits,
        )
        .await?;
        let mut payload = json!({
            "from": host.status,
            "ticket": ticket.key,
            "title": ticket.title,
        });
        put_commits(&mut payload, commits);
        record_event(&mut tx, &host.id, EventKind::MergedIn, actor, payload).await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, into = %host.key, commits = %commits.to_json(), "merged into another ticket");
        Ok((
            self.ticket_by_id(&ticket.id).await?,
            self.ticket_by_id(&host.id).await?,
        ))
    }

    /// `host` was closed without landing: `ticket`, merged into it, goes back to the human check before its Delivery
    /// (or waits at the Delivery when the flow has no such check), its review starting again, and its link to `host`
    /// is forgotten. One transaction; recreating its worktree is the caller's.
    pub(crate) async fn record_host_closed(
        &self,
        ticket: &Ticket,
        host: &Ticket,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let back = self.moved(ticket, ticket.status, Move::HostClosed).await?;
        let now = now_ms();
        let mut tx = self.store().begin_write().await?;
        back.record(&mut tx, &ticket.id, None).await?;
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = ?, state = ?, review_entered_at = ?, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(back.place.stage_id())
        .bind(back.status.as_str())
        .bind(now)
        .bind(actor.to_string())
        .bind(now)
        .bind(back.status.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        merged_into::remove(&mut tx, &ticket.id).await?;
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::HostClosed,
            actor,
            json!({ "from": ticket.status, "host": host.key }),
        )
        .await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, host = %host.key, "back to review: the ticket it was merged into was closed");
        self.ticket_by_id(&ticket.id).await
    }
}
