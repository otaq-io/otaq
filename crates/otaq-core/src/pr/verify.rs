//! Pushed-content verification (REV-10 step 4, REV-06; d0043, d0050): after a push, the PR branch's **content** on
//! the remote must equal what the user reviewed. Trees are compared, not commit IDs, because the dialog rewords
//! commits. A difference shows the "changed since you reviewed it" warning with only the extra content.
//!
//! Before that, Otaq checks that the delivery's push landed at all: when the delivery agent reports the push or the
//! PR done, the remote must have the ticket's branch at the commit the local branch is at. The agent still pushes;
//! Otaq doesn't take its report alone (a slow pre-push hook once made an agent report a push wrongly).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::board::tickets::Ticket;
use crate::board::{Board, BoardError};
use crate::git::diff::DiffSpec;
use crate::store::now_ms;

/// What was pushed beyond the reviewed content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushedDiff {
    /// The reviewed head.
    pub reviewed: String,
    /// The remote branch's tip.
    pub pushed: String,
    /// The files whose content differs.
    pub files: Vec<String>,
}

impl PushedDiff {
    /// "SHOP-18 changed since you reviewed it · the pushed content differs in 2 files".
    pub fn message(&self, key: &str) -> String {
        let n = self.files.len();
        let files = if n == 1 { "1 file" } else { "files" };
        if n == 1 {
            format!(
                "{key} changed since you reviewed it \u{b7} the pushed content differs in {files}"
            )
        } else {
            format!(
                "{key} changed since you reviewed it \u{b7} the pushed content differs in {n} {files}"
            )
        }
    }
}

/// The ticket's branch isn't on the remote at the commit it should be, after the delivery agent reported its push.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushNotLanded {
    pub branch: String,
    /// The local branch's tip: what the push should have put on the remote.
    pub expected: String,
    /// The remote branch's tip; `None` when the remote has no such branch.
    pub remote: Option<String>,
}

impl PushNotLanded {
    /// "The branch isn't on the remote as expected · the remote has no branch `feature/SHOP-1-login`", or "· the
    /// remote has `feature/SHOP-1-login` at 1a2b3c4, not 5d6e7f8".
    pub fn message(&self) -> String {
        self.message_of("the remote")
    }

    /// [`Self::message`] for one repo of several (tuq 136): "… · frontend’s remote has no branch `otaq/SHOP-40`".
    pub fn message_in(&self, repo: &str) -> String {
        self.message_of(&format!("{repo}\u{2019}s remote"))
    }

    fn message_of(&self, remote: &str) -> String {
        let branch = &self.branch;
        let has = match &self.remote {
            None => format!("{remote} has no branch `{branch}`"),
            Some(at) => format!(
                "{remote} has `{branch}` at {}, not {}",
                short(at),
                short(&self.expected)
            ),
        };
        format!("The branch isn\u{2019}t on the remote as expected \u{b7} {has}")
    }
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

impl Board {
    /// After the delivery agent reported its push or PR done: whether `origin` has the ticket's branch at the local
    /// branch's commit. `None` when it does, or when nothing can be checked (no branch, or the remote can't be read:
    /// logged, since a wrong report can't be told from a network that's down).
    pub async fn check_delivery_push(
        &self,
        ticket: &Ticket,
    ) -> Result<Option<PushNotLanded>, BoardError> {
        let row = crate::repos::tickets::one_of_ticket(self.store().pool(), &ticket.id)
            .await?
            .ok_or_else(|| BoardError::NotFound(ticket.key.to_string()))?;
        // A one-repo ticket (its PRs in several go through [`Self::check_delivery_push_in`]): its one row's checkout.
        let Some(branch) = row.branch_name else {
            return Ok(None);
        };
        self.check_push_at(ticket, Path::new(&row.path), branch)
            .await
    }

    /// [`Self::check_delivery_push`] in one repo of a ticket whose PRs are in several (tuq 136, tuq 034 per repo):
    /// whether that repo's `origin` has its branch at the local branch's commit.
    pub async fn check_delivery_push_in(
        &self,
        ticket: &Ticket,
        repo: &super::repos::DeliveredRepo,
    ) -> Result<Option<PushNotLanded>, BoardError> {
        let Some(branch) = repo.row.branch_name.clone() else {
            return Ok(None);
        };
        self.check_push_at(ticket, repo.checkout(), branch).await
    }

    async fn check_push_at(
        &self,
        ticket: &Ticket,
        repo: &Path,
        branch: String,
    ) -> Result<Option<PushNotLanded>, BoardError> {
        let git = self.git()?;
        let reference = format!("refs/heads/{branch}");
        let Some(expected) = git.resolve(repo, &reference).await? else {
            return Ok(None);
        };
        let listed = match git
            .run_without_prompts(repo, &["ls-remote", "origin", &reference])
            .await
        {
            Ok(listed) => listed,
            Err(e) => {
                tracing::warn!(key = %ticket.key, error = %e, "can't read the remote to check the delivery's push");
                return Ok(None);
            }
        };
        let remote = listed.lines().find_map(|line| {
            let (sha, name) = line.split_once('\t')?;
            (name.trim() == reference).then(|| sha.trim().to_owned())
        });
        if remote.as_deref() == Some(expected.as_str()) {
            return Ok(None);
        }
        Ok(Some(PushNotLanded {
            branch,
            expected,
            remote,
        }))
    }

    /// Fetches the PR branch and compares its tree with the reviewed head's; stores the difference (or clears
    /// it). `None` when they match or nothing can be compared (no reviewed head, or the branch isn't on origin, which
    /// is [`Self::check_delivery_push`]'s to say).
    pub async fn verify_pushed(&self, ticket: &Ticket) -> Result<Option<PushedDiff>, BoardError> {
        // Several repos (tuq 136): each repo's PR branch against what was reviewed there; the files of the first that
        // differs are named from the room's root (`frontend/src/Header.tsx`).
        if let Some(repos) = self.delivered_repos(ticket).await? {
            let mut differs = None;
            for r in repos.iter().filter(|r| r.by_pr()) {
                let (Some(branch), Some(reviewed)) =
                    (r.row.branch_name.clone(), r.row.review_head_sha.clone())
                else {
                    continue;
                };
                if let Some(mut diff) = self
                    .pushed_diff(ticket, r.checkout(), &branch, reviewed)
                    .await?
                {
                    if !r.folder.is_empty() {
                        diff.files = diff
                            .files
                            .iter()
                            .map(|f| format!("{}/{f}", r.folder))
                            .collect();
                    }
                    differs = Some(diff);
                    break;
                }
            }
            self.store_pushed_differs(ticket, differs.as_ref()).await?;
            return Ok(differs);
        }
        let row = crate::repos::tickets::one_of_ticket(self.store().pool(), &ticket.id)
            .await?
            .ok_or_else(|| BoardError::NotFound(ticket.key.to_string()))?;
        let (Some(branch), Some(reviewed)) = (row.branch_name, row.review_head_sha) else {
            return Ok(None);
        };
        let repo = PathBuf::from(&row.path);
        let Some(fetched) = self.fetch_pushed(ticket, &repo, &branch).await? else {
            return Ok(None);
        };
        let differs = self.tree_diff(&repo, fetched, reviewed).await?;
        self.store_pushed_differs(ticket, differs.as_ref()).await?;
        Ok(differs)
    }

    /// One repo's pushed branch against its reviewed head; `None` when they match or nothing can be compared.
    async fn pushed_diff(
        &self,
        ticket: &Ticket,
        repo: &Path,
        branch: &str,
        reviewed: String,
    ) -> Result<Option<PushedDiff>, BoardError> {
        let Some(pushed) = self.fetch_pushed(ticket, repo, branch).await? else {
            return Ok(None);
        };
        self.tree_diff(repo, pushed, reviewed).await
    }

    /// After `otaq pr opened`: the reported repo's branch tracks `origin/<branch>` in the user's checkout, as `git push
    /// -u` would have set it. Otaq sets it, not the delivery's agent: a session in a sandbox (Codex in a several-repo
    /// room) can write the branch's refs but not the checkout's `.git/config`, so its `push -u` pushed and then failed
    /// to record the upstream. Once `refs/remotes/origin/<branch>` exists (fetched when the push didn't write it),
    /// `git branch --set-upstream-to`; when no fetch refspec of `origin` maps it there, the two config entries `push
    /// -u` writes. Nothing to track, or anything failing, is logged and changes nothing else.
    pub(crate) async fn track_pushed(&self, ticket: &Ticket, repo_id: &str) {
        if let Err(e) = self.try_track_pushed(ticket, repo_id).await {
            tracing::warn!(key = %ticket.key, error = %e, "can't set the pushed branch's upstream");
        }
    }

    async fn try_track_pushed(&self, ticket: &Ticket, repo_id: &str) -> Result<(), BoardError> {
        let rows = crate::repos::tickets::of_ticket(self.store().pool(), &ticket.id).await?;
        let Some(row) = rows.into_iter().find(|r| r.repo_id == repo_id) else {
            return Ok(());
        };
        let Some(branch) = row.branch_name else {
            return Ok(());
        };
        let repo = PathBuf::from(&row.path);
        let git = self.git()?;
        let tracking = format!("refs/remotes/origin/{branch}");
        if git.resolve(&repo, &tracking).await?.is_none()
            && self.fetch_pushed(ticket, &repo, &branch).await?.is_none()
        {
            return Ok(());
        }
        let upstream = format!("--set-upstream-to=origin/{branch}");
        if git
            .run(&repo, &["branch", "--quiet", &upstream, &branch])
            .await
            .is_err()
        {
            git.run(
                &repo,
                &["config", &format!("branch.{branch}.remote"), "origin"],
            )
            .await?;
            git.run(
                &repo,
                &[
                    "config",
                    &format!("branch.{branch}.merge"),
                    &format!("refs/heads/{branch}"),
                ],
            )
            .await?;
        }
        Ok(())
    }

    /// Fetches `origin/<branch>` and gives its tip; `None` when it can't be fetched or isn't there.
    async fn fetch_pushed(
        &self,
        ticket: &Ticket,
        repo: &Path,
        branch: &str,
    ) -> Result<Option<String>, BoardError> {
        let git = self.git()?;
        let tracking = format!("refs/remotes/origin/{branch}");
        let refspec = format!("+refs/heads/{branch}:{tracking}");
        if let Err(e) = git
            .run_without_prompts(repo, &["fetch", "--quiet", "origin", &refspec])
            .await
        {
            tracing::warn!(key = %ticket.key, error = %e, "can't fetch the pushed branch to compare it");
            return Ok(None);
        }
        Ok(git.resolve(repo, &tracking).await?)
    }

    /// The files whose content differs between `reviewed` and `pushed`; `None` when the trees match.
    async fn tree_diff(
        &self,
        repo: &Path,
        pushed: String,
        reviewed: String,
    ) -> Result<Option<PushedDiff>, BoardError> {
        let git = self.git()?;
        if git.tree_of(repo, &pushed).await? == git.tree_of(repo, &reviewed).await? {
            return Ok(None);
        }
        let files = git
            .changed_files(repo, &DiffSpec::between(&reviewed, &pushed))
            .await?
            .into_iter()
            .map(|f| f.path)
            .collect();
        Ok(Some(PushedDiff {
            reviewed,
            pushed,
            files,
        }))
    }

    /// Keeps the difference on the ticket, or clears it.
    async fn store_pushed_differs(
        &self,
        ticket: &Ticket,
        differs: Option<&PushedDiff>,
    ) -> Result<(), BoardError> {
        sqlx::query("UPDATE tickets SET pushed_differs = ?, updated_at = ? WHERE id = ?")
            .bind(differs.map(|d| serde_json::to_string(d).expect("diff serializes")))
            .bind(now_ms())
            .bind(&ticket.id)
            .execute(self.store().pool())
            .await?;
        Ok(())
    }
}
