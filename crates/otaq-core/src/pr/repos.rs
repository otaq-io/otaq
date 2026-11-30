//! **PR delivery of a ticket that changed several repos** (tuq 136, 128's linking, 127, 134; tech spec several-repos,
//! decision 8). As with one repo, Otaq doesn't open PRs: the delivery's agent opens one PR per changed repo, each
//! linking the others, and reports each with `otaq pr opened <url> --repo <name>`. This module says which repos that
//! covers and how each is delivered:
//!
//! - **By a PR:** every changed repo that has an `origin`, its provider detected from its own `origin`
//!   ([`crate::pr::provider`]). The home too, once it has a remote (127).
//! - **Merged locally:** a changed home without a remote (134: "shop has no remote: merged locally"), in the same
//!   Approve, through the local merge's own path (piece 10's prepare and land), before anything is pushed.
//!
//! A repo the ticket only read is in neither. A one-repo ticket never comes here: [`Board::delivered_repos`] is
//! `None` for it, and its delivery reads and runs exactly as before.
//!
//! **The ticket ends when every PR is marked** ([`PrEnd`]): all merged → Done · Merged; all closed with nothing
//! landed → Closed · not merged, as one closed PR ends a ticket today; otherwise (some merged, or the home merged
//! locally, and some closed) → Done · partly merged ([`crate::domain::Outcome::PartlyMerged`]).

use std::path::{Path, PathBuf};

use crate::board::tickets::Ticket;
use crate::board::{Board, BoardError};
use crate::repos::TicketRepo;

/// A PR's state in one repo, as `ticket_repos.pr_state` keeps it.
pub const OPEN: &str = "open";
pub const MERGED: &str = "merged";
pub const CLOSED: &str = "closed";

/// One changed repo of a several-repo ticket's PR delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredRepo {
    pub row: TicketRepo,
    /// The repo holds the project's shared files (121).
    pub home: bool,
    /// Its `origin` URL; `None` when it has no remote.
    pub origin: Option<String>,
    /// Its worktree in the ticket's room.
    pub worktree: PathBuf,
    /// Its folder from the room's root (`backend`); empty for the home, which is the root.
    pub folder: String,
    /// The other repos' worktrees inside its own (a home's), relative to it: never its own changes.
    pub nested: Vec<String>,
    /// It landed locally and its branch has moved past what landed since (`ticket_repos.landed_head`): a home without a
    /// remote reworked after Push to PR, whose new commits are merged locally again on the next Push to PR (134).
    pub changed_since_landed: bool,
}

impl DeliveredRepo {
    pub fn name(&self) -> &str {
        &self.row.name
    }

    /// A home without a remote: merged locally on Approve, even in a PR flow (134).
    pub fn merged_locally(&self) -> bool {
        self.home && self.origin.is_none()
    }

    /// Its work reached its target: its PR marked merged, or merged locally.
    pub fn landed(&self) -> bool {
        self.row.landed
    }

    /// A home without a remote with work to merge locally now: never landed yet, or new commits since it landed.
    pub fn to_merge_locally(&self) -> bool {
        self.merged_locally() && (!self.landed() || self.changed_since_landed)
    }

    /// Its PR was marked closed without a merge.
    pub fn closed(&self) -> bool {
        self.row.pr_state.as_deref() == Some(CLOSED)
    }

    /// Delivered by a PR that isn't marked yet: the PR to open or push to now, or open and waiting for its mark.
    pub fn by_pr(&self) -> bool {
        !self.merged_locally() && !self.landed() && !self.closed()
    }

    /// Its PR is open: reported, and not marked yet.
    pub fn open(&self) -> bool {
        self.by_pr() && self.row.pr_url.is_some()
    }

    /// The repo's checkout, where its branches are.
    pub fn checkout(&self) -> &Path {
        Path::new(&self.row.path)
    }
}

/// How a several-repo ticket ends once every PR is marked (136).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrEnd {
    /// A PR is still open: the ticket stays PR open.
    NotYet,
    /// Every repo landed: Done · Merged.
    Merged,
    /// Nothing landed: every PR was closed. Closed · not merged.
    Closed,
    /// Some landed and some PRs closed: Done · partly merged.
    PartlyMerged,
}

/// How the ticket ends with its repos as they are now.
pub fn end_of(repos: &[DeliveredRepo]) -> PrEnd {
    if repos.iter().any(DeliveredRepo::by_pr) {
        return PrEnd::NotYet;
    }
    let landed = repos.iter().filter(|r| r.landed()).count();
    let closed = repos.iter().filter(|r| r.closed()).count();
    match (landed, closed) {
        (_, 0) => PrEnd::Merged,
        (0, _) => PrEnd::Closed,
        _ => PrEnd::PartlyMerged,
    }
}

/// "backend, frontend".
pub fn names(repos: &[&DeliveredRepo]) -> String {
    repos
        .iter()
        .map(|r| r.name())
        .collect::<Vec<_>>()
        .join(", ")
}

/// "shop has no remote: merged locally" (134): Review's words for a home merged locally in a PR flow.
pub fn merged_locally_line(name: &str) -> String {
    format!("{name} has no remote: merged locally")
}

impl Board {
    /// The repos a several-repo ticket's PR delivery covers, in the room's order (the home first): every repo it
    /// changed, and every repo whose work landed or has a PR (a landed repo's branch may hold nothing new any more).
    /// `None` for a one-repo ticket, whose delivery reads its one repo as before.
    pub async fn delivered_repos(
        &self,
        ticket: &Ticket,
    ) -> Result<Option<Vec<DeliveredRepo>>, BoardError> {
        if ticket.repos.len() < 2 {
            return Ok(None);
        }
        let project = self.project(ticket.key.project.as_str()).await?;
        let room = crate::repos::room::ticket_room(
            self.store().pool(),
            self.data(),
            &project,
            &ticket.id,
            &ticket.key.to_string(),
        )
        .await?;
        let git = self.git()?;
        let changed: Vec<String> = room
            .changed(git)
            .await
            .into_iter()
            .map(|r| r.repo.id.clone())
            .collect();
        let mut out = Vec::new();
        for at in &room.repos {
            let Some(row) = at.row.clone() else {
                continue;
            };
            if !changed.contains(&row.repo_id) && !row.landed && row.pr_url.is_none() {
                continue;
            }
            let origin = super::provider::origin_url(git, Path::new(&row.path)).await;
            let changed_since_landed = match (&row.landed_head, &row.branch_name) {
                (Some(landed), Some(branch)) if row.landed => git
                    .resolve(Path::new(&row.path), &format!("refs/heads/{branch}"))
                    .await?
                    .is_some_and(|head| &head != landed),
                _ => false,
            };
            let folder = at
                .worktree
                .strip_prefix(&room.root)
                .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            out.push(DeliveredRepo {
                home: at.repo.home,
                origin,
                worktree: at.worktree.clone(),
                folder,
                nested: room.nested_in(at),
                changed_since_landed,
                row,
            });
        }
        Ok(Some(out))
    }

    /// The uncommitted files a PR delivery refuses (REV-08): the one repo's worktree's, or, with several repos, every
    /// delivered repo's not landed yet, named from the room's root (`frontend/src/Header.tsx`).
    pub(crate) async fn delivery_uncommitted(
        &self,
        ticket: &Ticket,
    ) -> Result<Vec<String>, BoardError> {
        let git = self.git()?;
        let Some(repos) = self.delivered_repos(ticket).await? else {
            let worktree = ticket.worktree().map(PathBuf::from).ok_or_else(|| {
                BoardError::refused(
                    crate::board::Refusal::NoWorktree,
                    format!("{} has no worktree", ticket.key),
                )
            })?;
            return Ok(git.uncommitted_files(&worktree).await?);
        };
        let mut out = Vec::new();
        for r in repos
            .iter()
            .filter(|r| (!r.landed() || r.changed_since_landed) && r.worktree.is_dir())
        {
            let files = crate::helpers::room::uncommitted(git, &r.worktree, &r.nested).await?;
            out.extend(files.into_iter().map(|f| match r.folder.is_empty() {
                true => f,
                false => format!("{}/{f}", r.folder),
            }));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(name: &str, landed: bool, pr: Option<&str>) -> DeliveredRepo {
        DeliveredRepo {
            row: TicketRepo {
                name: name.into(),
                landed,
                pr_url: pr.map(|_| format!("https://github.com/shop/{name}/pull/1")),
                pr_state: pr.map(str::to_owned),
                ..Default::default()
            },
            home: false,
            origin: Some(format!("git@github.com:shop/{name}.git")),
            worktree: PathBuf::new(),
            folder: name.into(),
            nested: Vec::new(),
            changed_since_landed: false,
        }
    }

    /// 136: the ticket ends once every PR is marked; all merged is Done, all closed is not merged, a mix is partly
    /// merged. A home merged locally counts as landed.
    #[test]
    fn the_ticket_ends_when_every_pr_is_marked() {
        let open = repo("frontend", false, Some(OPEN));
        let merged = repo("backend", true, Some(MERGED));
        let closed = repo("frontend", false, Some(CLOSED));
        let mut home = repo("shop", true, None);
        home.home = true;
        home.origin = None;
        assert!(home.merged_locally());
        assert_eq!(end_of(&[merged.clone(), open.clone()]), PrEnd::NotYet);
        assert_eq!(end_of(&[merged.clone(), merged.clone()]), PrEnd::Merged);
        assert_eq!(end_of(&[closed.clone(), closed.clone()]), PrEnd::Closed);
        assert_eq!(
            end_of(&[merged.clone(), closed.clone()]),
            PrEnd::PartlyMerged
        );
        assert_eq!(end_of(&[home.clone(), closed.clone()]), PrEnd::PartlyMerged);
        assert_eq!(end_of(&[home, merged]), PrEnd::Merged);
        assert!(!closed.by_pr() && !closed.open());
    }
}
