//! A ticket's diff for the Files tab (REV-01, REV-02; d0017, d0049, d0059).
//!
//! A ticket's diff is always **its branch against its `base_sha`** (`base_sha...branch`), where it left its
//! base, never against the base's current head: a ticket never shows someone else's changes. The reply names
//! the base branch and the short `base_sha` ("diff vs `main` at `a1b2c3d`").
//!
//! Everything is read from the project's repository by branch name, so a Done ticket whose worktree was
//! removed still shows its diff.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::tickets::{Ticket, TicketRepoInfo};
use super::{Board, BoardError, Refusal};
use crate::domain::TicketKey;
use crate::git::diff::{ChangedFile, DiffSpec, FileDiff};

/// How many characters of `base_sha` the base indicator shows.
pub const SHORT_SHA: usize = 7;

/// The file list of a ticket's diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub key: TicketKey,
    /// The base branch: `main`.
    pub base_branch: String,
    pub base_sha: String,
    /// The first [`SHORT_SHA`] characters of `base_sha`.
    pub base_short: String,
    /// The branch shown: `otaq/SHOP-18`.
    pub branch: String,
    pub files: Vec<ChangedFile>,
    /// "+412 −38": the sum over the files.
    pub added: u32,
    pub removed: u32,
    /// The review round (1 + the Send backs so far): the Files tab keeps its viewed ticks per round.
    pub round: u32,
    /// What the agent said at `review submit` (or "Submitted by you" and the note), shown above the diff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_summary: Option<String>,
}

/// One of a ticket's repos, as a diff or files request names it ([`Board::picked_repo`]).
pub(super) struct PickedRepo {
    /// The ticket's state there.
    pub(super) info: TicketRepoInfo,
    /// The user's checkout: where the branch is read once the worktree is gone.
    pub(super) checkout: PathBuf,
    /// The other repos' worktrees inside this one's, relative to it: never its own changes.
    pub(super) nested: Vec<String>,
}

/// The other repos' worktrees inside `repo`'s, as `/`-separated paths relative to it.
fn nested_worktrees(repo: &TicketRepoInfo, all: &[TicketRepoInfo]) -> Vec<String> {
    let Some(at) = repo.worktree.as_deref().map(std::path::Path::new) else {
        return Vec::new();
    };
    all.iter()
        .filter(|other| other.repo != repo.repo)
        .filter_map(|other| other.worktree.as_deref())
        .filter_map(|w| std::path::Path::new(w).strip_prefix(at).ok())
        .filter(|rel| !rel.as_os_str().is_empty())
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .collect()
}

/// Where a ticket's diff comes from.
struct DiffSource {
    repo: PathBuf,
    base_branch: String,
    base_sha: String,
    branch: String,
}

impl Board {
    /// The repo a diff or files request of a ticket names (tech spec several-repos, decision 9): refused when the
    /// ticket has no such repo. `None` is the ticket's one repo, which the diff and the Files tab read.
    pub async fn check_ticket_repo(&self, key: &str, repo: Option<&str>) -> Result<(), BoardError> {
        let Some(repo) = repo else {
            return Ok(());
        };
        let ticket = self.ticket(key).await?;
        if ticket.repos.iter().any(|r| r.repo == repo) {
            Ok(())
        } else {
            Err(BoardError::NotFound(format!("{key} has no repo {repo}")))
        }
    }

    /// The ticket's repo a diff or files request names (`None`: its one repo, as before several repos), with the
    /// repo's checkout and the other repos' worktrees inside its worktree (a home holds them, tuq 121).
    pub(super) async fn picked_repo(
        &self,
        ticket: &Ticket,
        repo: Option<&str>,
    ) -> Result<PickedRepo, BoardError> {
        let (info, checkout) = match repo {
            // No repo named: the ticket's one repo, from its own row (a several-repo ticket's views name each repo).
            None => {
                let row =
                    crate::repos::tickets::one_of_ticket(self.store().pool(), &ticket.id).await?;
                let info = row
                    .as_ref()
                    .and_then(|row| ticket.repos.iter().find(|r| r.repo == row.repo_id))
                    .or(ticket.one_repo())
                    .cloned()
                    .unwrap_or_default();
                (info, row.map(|r| r.path).unwrap_or_default())
            }
            Some(id) => {
                let info = ticket
                    .repos
                    .iter()
                    .find(|r| r.repo == id)
                    .cloned()
                    .ok_or_else(|| {
                        BoardError::NotFound(format!("{} has no repo {id}", ticket.key))
                    })?;
                let row = crate::repos::tickets::row(self.store().pool(), &ticket.id, id)
                    .await?
                    .ok_or_else(|| {
                        BoardError::NotFound(format!("{} has no repo {id}", ticket.key))
                    })?;
                (info, row.path)
            }
        };
        let nested = nested_worktrees(&info, &ticket.repos);
        Ok(PickedRepo {
            info,
            checkout: PathBuf::from(checkout),
            nested,
        })
    }

    /// [`Self::check_ticket_repo`] for the project Files view: refused when the project has no such repo.
    pub async fn check_project_repo(
        &self,
        project: &str,
        repo: Option<&str>,
    ) -> Result<(), BoardError> {
        let Some(repo) = repo else {
            return Ok(());
        };
        let found = self.project(project).await?;
        if found.repos.iter().any(|r| r.id == repo) {
            Ok(())
        } else {
            Err(BoardError::NotFound(format!(
                "{project} has no repo {repo}"
            )))
        }
    }

    /// The changed files of a ticket's branch since its `base_sha`.
    pub async fn diff_summary(&self, key: &str) -> Result<DiffSummary, BoardError> {
        self.diff_summary_in(key, None).await
    }

    /// [`Self::diff_summary`] in one of the ticket's repos (`None`: its one repo).
    pub async fn diff_summary_in(
        &self,
        key: &str,
        repo: Option<&str>,
    ) -> Result<DiffSummary, BoardError> {
        let ticket = self.ticket(key).await?;
        let source = self.diff_source(&ticket, repo).await?;
        let git = self.git()?;
        let files = git
            .changed_files(
                &source.repo,
                &DiffSpec::since(&source.base_sha, &source.branch),
            )
            .await?;
        let (added, removed) = totals(&files);
        Ok(DiffSummary {
            round: self.current_round(&ticket.id).await?,
            review_summary: self.review_summary(&ticket.id).await?,
            key: ticket.key,
            base_short: short_sha(&source.base_sha),
            base_branch: source.base_branch,
            base_sha: source.base_sha,
            branch: source.branch,
            files,
            added,
            removed,
        })
    }

    /// One file's hunks.
    pub async fn diff_file(&self, key: &str, path: &str) -> Result<FileDiff, BoardError> {
        self.diff_file_in(key, path, None).await
    }

    /// [`Self::diff_file`] in one of the ticket's repos.
    pub async fn diff_file_in(
        &self,
        key: &str,
        path: &str,
        repo: Option<&str>,
    ) -> Result<FileDiff, BoardError> {
        let ticket = self.ticket(key).await?;
        let source = self.diff_source(&ticket, repo).await?;
        let spec = DiffSpec::since(&source.base_sha, &source.branch);
        self.git()?
            .file_diff(&source.repo, &spec, path)
            .await?
            .ok_or_else(|| BoardError::NotFound(format!("{path} isn't changed in {}", ticket.key)))
    }

    /// One file's change from `since` (a reviewed head) to the branch's head: only the new commits (REV-06).
    pub async fn diff_file_since(
        &self,
        key: &str,
        path: &str,
        since: &str,
    ) -> Result<FileDiff, BoardError> {
        self.diff_file_since_in(key, path, since, None).await
    }

    /// [`Self::diff_file_since`] in one of the ticket's repos.
    pub async fn diff_file_since_in(
        &self,
        key: &str,
        path: &str,
        since: &str,
        repo: Option<&str>,
    ) -> Result<FileDiff, BoardError> {
        let ticket = self.ticket(key).await?;
        let source = self.diff_source(&ticket, repo).await?;
        self.git()?
            .file_diff(
                &source.repo,
                &DiffSpec::between(since, &source.branch),
                path,
            )
            .await?
            .ok_or_else(|| BoardError::NotFound(format!("{path} isn't changed in {}", ticket.key)))
    }

    /// One file's change between two commits of the ticket's project: a hook's changes to what landed, from the
    /// commit that was squashed to the one that landed. Both are commit ids (never a name or an option).
    pub async fn diff_file_between(
        &self,
        key: &str,
        path: &str,
        from: &str,
        to: &str,
    ) -> Result<FileDiff, BoardError> {
        self.diff_file_between_in(key, path, from, to, None).await
    }

    /// [`Self::diff_file_between`] in one of the ticket's repos.
    pub async fn diff_file_between_in(
        &self,
        key: &str,
        path: &str,
        from: &str,
        to: &str,
        repo: Option<&str>,
    ) -> Result<FileDiff, BoardError> {
        let ticket = self.ticket(key).await?;
        for id in [from, to] {
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(BoardError::refused(
                    Refusal::NotAllowed,
                    format!("not a commit id: {id}"),
                ));
            }
        }
        let picked = self.picked_repo(&ticket, repo).await?;
        self.git()?
            .file_diff(&picked.checkout, &DiffSpec::between(from, to), path)
            .await?
            .ok_or_else(|| {
                BoardError::NotFound(format!("{path} isn't changed between {from} and {to}"))
            })
    }

    async fn diff_source(
        &self,
        ticket: &Ticket,
        repo: Option<&str>,
    ) -> Result<DiffSource, BoardError> {
        let picked = self.picked_repo(ticket, repo).await?;
        let base_sha = self
            .current_base_sha_in(ticket, &picked.info, &picked.checkout.to_string_lossy())
            .await?;
        let (Some(branch), Some(base_sha)) = (picked.info.branch.clone(), base_sha) else {
            return Err(BoardError::refused(
                Refusal::NoBranch,
                format!("{} has no branch yet: it hasn't started", ticket.key),
            ));
        };
        Ok(DiffSource {
            repo: picked.checkout,
            base_branch: picked.info.base.branch().to_owned(),
            base_sha,
            branch,
        })
    }
}

fn totals(files: &[ChangedFile]) -> (u32, u32) {
    files.iter().fold((0, 0), |(a, r), f| {
        (a.saturating_add(f.added), r.saturating_add(f.removed))
    })
}

pub fn short_sha(sha: &str) -> String {
    sha.chars().take(SHORT_SHA).collect()
}
