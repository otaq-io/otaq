//! Where a ticket's branch stands on its base now: the stored `base_sha` moved up after an update Otaq didn't make.
//!
//! `base_sha` is recorded when the ticket starts and after Otaq brings the branch up to date (merging the base in),
//! but the base is also merged in by the agent (the `restack` skill), by the user by hand (or the branch rebased),
//! from the base's remote branch, or after a conflict Otaq left to resolve. Then the stored commit is older than
//! where the branch last took in its base, and everything counted from it (the Files tab, Open PR's commits, the
//! agent's committed diff) shows the base's newer commits as the ticket's own.
//!
//! The current base is the newest `merge-base` of the branch with its base branch (local, or a remote's) that is
//! still a descendant of the stored `base_sha`; it is written back so every reader agrees. A Done ticket keeps
//! its own, and so does a branch whose commits are all on the base already (nothing would be left to show).

use std::path::Path;

use super::tickets::Ticket;
use super::{Board, BoardError};
use crate::git::Git;
use crate::repos::{Heads, RepoHead};

impl Board {
    /// The ticket's base now (see the module), recorded when it moved; `None` without a `base_sha`.
    pub async fn current_base_sha(&self, ticket: &Ticket) -> Result<Option<String>, BoardError> {
        let Some(repo) = ticket.one_repo() else {
            return Ok(None);
        };
        if repo.base_sha.is_none() || ticket.place.is_done() {
            return Ok(repo.base_sha.clone());
        }
        let head = self.head_ref(ticket).await?;
        self.current_base_sha_at(ticket, repo, head).await
    }

    /// [`Self::current_base_sha`] in one of the ticket's repos (tuq 122): `repo` is the ticket's row there and
    /// `checkout` the repo's folder, where its branch is read once the worktree is gone.
    pub(crate) async fn current_base_sha_in(
        &self,
        ticket: &Ticket,
        repo: &super::tickets::TicketRepoInfo,
        checkout: &str,
    ) -> Result<Option<String>, BoardError> {
        if repo.base_sha.is_none() || ticket.place.is_done() {
            return Ok(repo.base_sha.clone());
        }
        self.current_base_sha_at(ticket, repo, head_ref_in(repo, checkout))
            .await
    }

    async fn current_base_sha_at(
        &self,
        ticket: &Ticket,
        repo: &super::tickets::TicketRepoInfo,
        head: Option<(String, String)>,
    ) -> Result<Option<String>, BoardError> {
        let Some(stored) = &repo.base_sha else {
            return Ok(None);
        };
        let Some((cwd, head)) = head else {
            return Ok(Some(stored.clone()));
        };
        let fresh = match newer_base(
            self.git()?,
            Path::new(&cwd),
            &head,
            repo.base.branch(),
            stored,
        )
        .await
        {
            Ok(fresh) => fresh,
            Err(e) => {
                tracing::warn!(key = %ticket.key, error = %e, "can't work out the ticket's current base");
                None
            }
        };
        let Some(fresh) = fresh else {
            return Ok(Some(stored.clone()));
        };
        crate::repos::tickets::set_if(
            self.store().pool(),
            &ticket.id,
            &repo.repo,
            crate::repos::tickets::Field::BaseSha,
            Some(&fresh),
            stored,
        )
        .await?;
        tracing::info!(key = %ticket.key, from = %stored, to = %fresh, "the ticket's base moved");
        Ok(Some(fresh))
    }

    /// Where the readers count a ticket's commits: the worktree's `HEAD` when it's there, else its branch in the
    /// repository; `None` with neither. The folder to run git in, and the ref.
    async fn head_ref(&self, ticket: &Ticket) -> Result<Option<(String, String)>, BoardError> {
        let Some(repo) = ticket.one_repo() else {
            return Ok(None);
        };
        Ok(
            match (
                repo.worktree.as_deref().filter(|w| Path::new(w).is_dir()),
                &repo.branch,
            ) {
                (Some(worktree), _) => Some((worktree.to_owned(), "HEAD".to_owned())),
                (None, Some(branch)) => Some((
                    self.project(ticket.key.project.as_str())
                        .await?
                        .one_repo()
                        .path
                        .clone(),
                    format!("refs/heads/{branch}"),
                )),
                (None, None) => None,
            },
        )
    }

    /// The commit the ticket's work stands at now in each of its repos (tuq 122): its worktree's `HEAD` there, else
    /// its branch in the repo's checkout; committed files only, uncommitted ones never refuse it. A repo with neither,
    /// or where git can't say, has none.
    pub(crate) async fn ticket_heads(&self, ticket: &Ticket) -> Result<Heads, BoardError> {
        let rows = crate::repos::tickets::of_ticket(self.store().pool(), &ticket.id).await?;
        let git = self.git()?;
        let mut heads = Vec::new();
        for row in &rows {
            let Some(repo) = ticket.repos.iter().find(|r| r.repo == row.repo_id) else {
                continue;
            };
            let Some((cwd, head)) = head_ref_in(repo, &row.path) else {
                continue;
            };
            match git.resolve(Path::new(&cwd), &head).await {
                Ok(Some(sha)) => heads.push(RepoHead {
                    repo: row.repo_id.clone(),
                    sha,
                }),
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(key = %ticket.key, repo = row.name, error = %e, "can't read the ticket's head");
                }
            }
        }
        Ok(Heads::new(heads))
    }
}

/// Where the readers count a ticket's commits in one repo: its worktree's `HEAD`, else its branch in `checkout`.
fn head_ref_in(repo: &super::tickets::TicketRepoInfo, checkout: &str) -> Option<(String, String)> {
    match (
        repo.worktree.as_deref().filter(|w| Path::new(w).is_dir()),
        &repo.branch,
    ) {
        (Some(worktree), _) => Some((worktree.to_owned(), "HEAD".to_owned())),
        (None, Some(branch)) => Some((checkout.to_owned(), format!("refs/heads/{branch}"))),
        (None, None) => None,
    }
}

/// The newest merge-base of `head` with `base` (or a remote's `base`) that descends from `stored` and isn't it;
/// `None` when the branch still stands at `stored`, or its commits are all on the base.
async fn newer_base(
    git: &Git,
    repo: &Path,
    head: &str,
    base: &str,
    stored: &str,
) -> Result<Option<String>, crate::git::GitError> {
    let Some(head) = git.resolve(repo, head).await? else {
        return Ok(None);
    };
    let remotes = git
        .run(
            repo,
            &[
                "for-each-ref",
                "--format=%(refname)",
                &format!("refs/remotes/*/{base}"),
            ],
        )
        .await?;
    let mut candidates = vec![format!("refs/heads/{base}")];
    candidates.extend(remotes.lines().map(str::to_owned));
    let mut best: Option<String> = None;
    for candidate in candidates {
        if git.resolve(repo, &candidate).await?.is_none() {
            continue;
        }
        let Ok(found) = git.run(repo, &["merge-base", &head, &candidate]).await else {
            continue;
        };
        let found = found.trim().to_owned();
        if found.is_empty() || found == stored || found == head {
            continue;
        }
        if !git.is_ancestor(repo, stored, &found).await? {
            continue;
        }
        let newer = match &best {
            None => true,
            Some(b) => git.is_ancestor(repo, b, &found).await?,
        };
        if newer {
            best = Some(found);
        }
    }
    Ok(best)
}
