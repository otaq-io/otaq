//! **The early conflict** (GIT-04; d0038, d0127): after every merge into a branch, a read-only test merge of each
//! ticket waiting in Review that merges into it (no files touched, no tokens). A conflict is recorded on the ticket
//! ("conflicts with `main`") and, for a ticket waiting in a human check or for its delivery click, handed to its
//! nearest earlier Agent stage at once, as a Delivery's conflict is ([`Review::delivery_conflict`]): its session
//! resumes with `restack`, no click, the card says "Conflicts with main · fixing", and it counts toward the same
//! three in a row. The user's unsent line comments stay drafts.
//!
//! - **A PR open:** only the flag; its conflicts are the PR's.
//! - **The project paused** (d0112): only the flag. The project's Resume tests the flagged tickets again and hands
//!   back those that still conflict ([`Review::hand_back_held`]); the flag is stored, so a restart keeps it.
//! - **A clean test merge** clears the flag.

use std::path::{Path, PathBuf};

use super::Review;
use crate::agents::pause::is_paused;
use crate::board::BoardError;
use crate::board::conflicts::{Conflict, ConflictReason};
use crate::board::tickets::Ticket;
use crate::domain::{Actor, Status};

impl Review {
    /// After a merge into `target` (GIT-04, d0038, d0127): the test merge of every ticket waiting in Review that
    /// merges into it; "conflicts with `target`" is set or cleared, and a conflict goes back to its agent.
    pub async fn flag_conflicts(
        &self,
        project: &str,
        repo: &Path,
        target: &str,
    ) -> Result<(), BoardError> {
        let board = &self.inner.board;
        for ticket in board.tickets(project).await? {
            if !waits_in_review(&ticket) {
                continue;
            }
            // The ticket's branch in that repo (with several repos, each merges into its own repo's target).
            let Some(merge) = in_repo(board, &ticket, repo).await else {
                continue;
            };
            if merge.target != target {
                continue;
            }
            self.test_merge(&ticket, repo, target, &merge.branch, &merge.folder)
                .await?;
        }
        Ok(())
    }

    /// The hand-backs a pause held (d0127), on the project's Resume: each ticket still waiting in Review with the
    /// test merge's flag is tested again, in each of its repos; one that still conflicts goes back to its agent, a
    /// clean one loses the flag.
    pub async fn hand_back_held(&self, project: &str) -> Result<(), BoardError> {
        let board = &self.inner.board;
        for ticket in board.tickets(project).await? {
            if !waits_in_review(&ticket)
                || board
                    .conflict(&ticket.id)
                    .await?
                    .is_none_or(|c| c.reason != ConflictReason::TestMerge)
            {
                continue;
            }
            let Ok(targets) = board.merge_targets(&ticket).await else {
                continue;
            };
            for t in targets {
                let repo = PathBuf::from(&t.path);
                let Some(merge) = in_repo(board, &ticket, &repo).await else {
                    continue;
                };
                self.test_merge(&ticket, &repo, &merge.target, &merge.branch, &merge.folder)
                    .await?;
                // A conflict found in one repo stays: the others aren't tested over it.
                if board
                    .conflict(&ticket.id)
                    .await?
                    .is_some_and(|c| c.reason == ConflictReason::TestMerge)
                {
                    break;
                }
            }
        }
        Ok(())
    }

    /// One ticket's test merge of `branch` into `target`: the flag set or cleared, and a conflict handed back when
    /// [`Self::hands_back`] says so. A hand-back that fails is logged; the other tickets go on.
    /// `folder` is where the repo sits in a several-repo ticket's room (`frontend`): its files are named from the
    /// room's root, and a clean test merge clears only a conflict in that repo. Empty for one repo.
    async fn test_merge(
        &self,
        ticket: &Ticket,
        repo: &Path,
        target: &str,
        branch: &str,
        folder: &str,
    ) -> Result<(), BoardError> {
        let board = &self.inner.board;
        let Some(files) = board.git()?.test_merge(repo, target, branch).await? else {
            if board.conflict(&ticket.id).await?.is_some_and(|c| {
                matches!(c.reason, ConflictReason::Merge | ConflictReason::TestMerge)
                    && (folder.is_empty()
                        || (c.target == target
                            && c.files.iter().all(|f| f.starts_with(&format!("{folder}/")))))
            }) {
                board.clear_conflict(&ticket.id).await?;
            }
            return Ok(());
        };
        let files: Vec<String> = match folder {
            "" => files,
            folder => files.into_iter().map(|f| format!("{folder}/{f}")).collect(),
        };
        board
            .set_conflict(
                &ticket.id,
                &Conflict {
                    target: target.to_owned(),
                    files,
                    reason: ConflictReason::TestMerge,
                    moved: Vec::new(),
                },
            )
            .await?;
        let hands_back = self.hands_back(ticket).await?;
        tracing::info!(ticket = %ticket.key, target, hands_back, "conflicts with the merged branch");
        if hands_back
            && let Err(e) = self
                .hand_back(ticket, target, None, None, &Actor::current_user())
                .await
        {
            tracing::warn!(ticket = %ticket.key, error = %e, "can't hand the conflict to the agent");
        }
        Ok(())
    }

    /// Whether a ticket the test merge flagged goes back to its agent now (d0127): it waits in a human check or for
    /// its delivery click (To deliver), its PR isn't open, and its project isn't paused.
    async fn hands_back(&self, ticket: &Ticket) -> Result<bool, BoardError> {
        let board = &self.inner.board;
        if ticket.flags.pr_number.is_some()
            || is_paused(board.store(), ticket.key.project.as_str()).await?
        {
            return Ok(false);
        }
        Ok(match ticket.status {
            Status::WaitingForYou => true,
            Status::ToDeliver => board
                .delivery_now(ticket)
                .await?
                .is_some_and(|now| !now.automatic),
            _ => false,
        })
    }
}

/// Where `ticket` merges in the repo at `repo` (the user's checkout): its branch and target there, and where the repo
/// sits in its room (empty for one repo, or the home at the root). `None` when it has no branch there.
async fn in_repo(board: &crate::board::Board, ticket: &Ticket, repo: &Path) -> Option<InRepo> {
    let targets = board.merge_targets(ticket).await.ok()?;
    let found = targets
        .into_iter()
        .find(|t| same_folder(Path::new(&t.path), repo))?;
    let folder = match (ticket.repos.len() > 1, ticket.room_root()) {
        (true, Some(root)) => ticket
            .repos
            .iter()
            .find(|r| r.repo == found.repo_id)
            .and_then(|r| r.worktree.as_deref())
            .and_then(|wt| {
                Path::new(wt)
                    .strip_prefix(&root)
                    .ok()
                    .map(Path::to_path_buf)
            })
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default(),
        _ => String::new(),
    };
    Some(InRepo {
        branch: found.branch,
        target: found.target,
        folder,
    })
}

struct InRepo {
    branch: String,
    target: String,
    folder: String,
}

/// The same folder, however it is written (a trailing separator, a symlinked temp folder).
fn same_folder(a: &Path, b: &Path) -> bool {
    a == b
        || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

/// Waiting in a human check or in its Delivery stage: what the test merge checks.
fn waits_in_review(ticket: &Ticket) -> bool {
    matches!(ticket.status, Status::WaitingForYou | Status::ToDeliver)
}
