//! `otaq helper merge <n>` (d0133, d0038, d0018): the agent in charge merges a helper's piece into the ticket's
//! branch, one at a time (what 0124's merge turns became). In a several-repo ticket (122) the piece is merged repo by
//! repo: each repo the helper changed into the ticket's branch of that repo, and the reply says what each got.
//!
//! 1. Refused while the ticket's worktree or the helper's has uncommitted files ("SHOP-40 has 2 uncommitted files",
//!    "40.3 has 1 uncommitted file"; "… in backend" with several repos): nothing is checkpointed or stashed.
//! 2. **The ticket's branch is merged into the helper's**, in the helper's worktree, no tokens (d0038); never a rebase.
//!    The merge commit runs the project's hooks. A conflict puts everything back and merges nothing: the reply tells
//!    the agent in charge to send the helper back to merge it in (`otaq helper back <n>`, with the sentence the
//!    restack skill would say), naming the repo with several. Only repos the helper committed in are merged; the
//!    others' branches are left untouched.
//! 3. **Squash-merge** into the ticket's branch in the ticket's worktree (clean, by step 1): one commit named after the
//!    piece, the user's hooks running as for any commit; a hook that refuses it leaves the worktree as it was, and
//!    the repos squashed before it in this merge are put back too, so a piece lands in every repo or in none.
//! 4. The helper is `merged`: its session ends, its room is removed and its port freed; its branch stays until the
//!    ticket is Done (d0018); the files the squash touched are recorded for the Files tab's piece tags (from the room's
//!    root with several repos: `backend/api.rs`).

use std::path::Path;

use super::room::{HelperRoom, InRepo, uncommitted};
use super::store;
use super::{HelperReply, HelperStatus, Helpers};
use crate::board::{BoardError, Refusal};
use crate::caller::Caller;
use crate::git::merge::uncommitted_files_message;
use crate::naming;

/// What the agent in charge is told when a helper's branch conflicts with the ticket's: nothing merged, and the note
/// to send the helper back with.
pub fn conflict_text(label: &str, piece: u32, against: &str, files: &[String]) -> String {
    let files = files.join(", ");
    let cmd = naming::COMMAND_NAME;
    format!(
        "{label} conflicts with {against} in {files}: nothing was merged. Send its helper back to merge it in: `{cmd} helper \
         back {piece} --stdin` with \"Your branch conflicts with {against}. Merge it in (`git merge {against}`, never a \
         rebase), resolve the conflicts in {files}, commit the merge, then hand back with `{cmd} helper done --stdin`.\""
    )
}

/// One repo's conflict in a several-repo merge: the repo, its folder in the helper's room (empty for the root's own),
/// the ticket's branch there and the conflicting files.
pub struct RepoConflict<'a> {
    pub repo: &'a str,
    pub folder: &'a str,
    pub against: &'a str,
    pub files: &'a [String],
}

/// [`conflict_text`] for a several-repo helper (122): each conflict names its repo, and the note says where to merge:
/// "40.3 conflicts with otaq/SHOP-40 in backend (api.rs): nothing was merged. …".
pub fn conflict_text_in(label: &str, piece: u32, conflicts: &[RepoConflict<'_>]) -> String {
    let cmd = naming::COMMAND_NAME;
    let what = conflicts
        .iter()
        .map(|c| format!("with {} in {} ({})", c.against, c.repo, c.files.join(", ")))
        .collect::<Vec<_>>()
        .join(" and ");
    let steps = conflicts
        .iter()
        .map(|c| {
            let git = if c.folder.is_empty() {
                "git".to_owned()
            } else {
                format!("git -C {}", c.folder)
            };
            format!(
                "in {}, merge {} in (`{git} merge {}`, never a rebase) and resolve the conflicts in {}",
                c.repo,
                c.against,
                c.against,
                c.files.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "{label} conflicts {what}: nothing was merged. Send its helper back to merge it in: `{cmd} helper back {piece} \
         --stdin` with \"Your branch conflicts with the ticket's: {steps}; commit each merge, then hand back with \
         `{cmd} helper done --stdin`.\""
    )
}

/// One repo the helper changed, ready to squash.
struct Changed<'a> {
    in_repo: &'a InRepo,
    /// The ticket's branch's head before the merge.
    onto: String,
}

impl Helpers {
    /// `otaq helper merge <n>` from the agent in charge (see the module).
    pub async fn merge(
        &self,
        caller: &Caller,
        key: &str,
        piece: u32,
    ) -> Result<HelperReply, BoardError> {
        let (ticket, _) = self.in_charge(caller, key).await?;
        let lock = self.lock_of(&ticket.id);
        let _one = lock.lock().await;
        let inner = &self.inner;
        let board = &inner.board;
        let pool = board.store().pool();
        let helper = self.piece(&ticket, piece).await?;
        let label = helper.label();
        if helper.status == HelperStatus::Merged {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!("{label} is merged already"),
            ));
        }
        if helper.status == HelperStatus::Dropped {
            return Err(super::dropped_already(&helper));
        }
        let room = self.room_of(&ticket, &helper).await?;
        room.need_branches(&ticket)?;
        let several = room.several();
        if room.repos.iter().any(|r| !r.ticket_worktree.is_dir()) {
            return Err(BoardError::refused(
                Refusal::NoWorktree,
                format!("{} has no worktree", ticket.key),
            ));
        }
        if !Path::new(&helper.worktree).is_dir() || room.repos.iter().any(|r| !r.worktree.is_dir())
        {
            return Err(BoardError::refused(
                Refusal::NoWorktree,
                format!(
                    "{label} has no worktree: start its helper again with `{} helper start {piece}`",
                    naming::COMMAND_NAME
                ),
            ));
        }
        let project = board.project(ticket.key.project.as_str()).await?;
        let git = board.project_git(&project.key).await?;
        let in_repo_name = |text: String, in_repo: &InRepo| {
            if several {
                format!("{text} in {}", in_repo.repo.name)
            } else {
                text
            }
        };

        // 1. Every worktree clean, the ticket's and the helper's, in every repo.
        for in_repo in &room.repos {
            for (name, folder, nested) in [
                (
                    ticket.key.to_string(),
                    in_repo.ticket_worktree.as_path(),
                    &in_repo.ticket_nested,
                ),
                (label.clone(), in_repo.worktree.as_path(), &in_repo.nested),
            ] {
                let files = uncommitted(&git, folder, nested).await?;
                if !files.is_empty() {
                    return Err(BoardError::refused(
                        Refusal::Uncommitted,
                        in_repo_name(uncommitted_files_message(&name, files.len()), in_repo),
                    ));
                }
            }
        }

        // The repos the helper committed in: commits of its own beyond the ticket's branch. The others are left alone.
        let mut changed: Vec<Changed<'_>> = Vec::new();
        for in_repo in &room.repos {
            let repo = Path::new(&in_repo.repo.path);
            let against = &in_repo.ticket_branch;
            let onto = git
                .resolve(repo, &format!("refs/heads/{against}"))
                .await?
                .ok_or_else(|| {
                    BoardError::refused(
                        Refusal::NoBranch,
                        in_repo_name(
                            format!("{}'s branch {against} is gone", ticket.key),
                            in_repo,
                        ),
                    )
                })?;
            let own = git
                .run(
                    repo,
                    &[
                        "rev-list",
                        "--count",
                        "--no-merges",
                        &format!("{onto}..{}", helper.branch),
                    ],
                )
                .await?;
            if own.trim() != "0" {
                changed.push(Changed { in_repo, onto });
            }
        }
        if changed.is_empty() {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!("{label} has nothing to merge: its branch has no commits of its own"),
            ));
        }

        // 2. The ticket's branch merged into the helper's, in the helper's worktree (clean, by step 1): by its name, so
        // the message is git's plain "Merge branch …"; the merge commit runs the hooks and a refusal is the error.
        let mut conflicts: Vec<(&InRepo, Vec<String>)> = Vec::new();
        for c in &changed {
            if let Some(files) = git
                .merge_in(&c.in_repo.worktree, &c.in_repo.ticket_branch)
                .await?
            {
                conflicts.push((c.in_repo, files));
            }
        }
        if !conflicts.is_empty() {
            let text = if several {
                let named: Vec<RepoConflict<'_>> = conflicts
                    .iter()
                    .map(|(in_repo, files)| RepoConflict {
                        repo: &in_repo.repo.name,
                        folder: &in_repo.folder,
                        against: &in_repo.ticket_branch,
                        files,
                    })
                    .collect();
                conflict_text_in(&label, piece, &named)
            } else {
                let (in_repo, files) = &conflicts[0];
                conflict_text(&label, piece, &in_repo.ticket_branch, files)
            };
            return Err(BoardError::refused(Refusal::MoveRefused, text));
        }

        // 3. The squash, in the ticket's worktree of each changed repo; a refusal puts back the repos squashed before.
        let mut files: Vec<String> = Vec::new();
        let mut per_repo: Vec<(&InRepo, usize)> = Vec::new();
        let mut squashed: Vec<&Changed<'_>> = Vec::new();
        for c in &changed {
            let repo = Path::new(&c.in_repo.repo.path);
            let range = format!("{}..{}", c.onto, helper.branch);
            let subjects = git
                .run(
                    repo,
                    &["log", "--reverse", "--no-merges", "--format=%s", &range],
                )
                .await?;
            let touched: Vec<String> = git
                .run(repo, &["diff", "--name-only", "--no-renames", &range])
                .await?
                .lines()
                .filter(|l| !l.is_empty())
                .map(|path| HelperRoom::in_room(c.in_repo, path))
                .collect();
            let mut message = format!("{} ({label})\n\n", helper.title);
            for subject in subjects.lines().filter(|s| !s.trim().is_empty()) {
                message.push_str(&format!("- {subject}\n"));
            }
            if let Err(e) = squash(&git, &c.in_repo.ticket_worktree, &helper.branch, &message).await
            {
                for done in &squashed {
                    if let Err(e) = git
                        .run(
                            &done.in_repo.ticket_worktree,
                            &["reset", "--quiet", "--hard", &done.onto],
                        )
                        .await
                    {
                        tracing::warn!(repo = done.in_repo.repo.name, error = %e, "can't put a squashed repo back");
                    }
                }
                return Err(e);
            }
            squashed.push(c);
            per_repo.push((c.in_repo, touched.len()));
            files.extend(touched);
        }

        // 4. Merged: the session ends, the room goes, the branch stays.
        store::merged(pool, &helper.id, &files).await?;
        if let Some(live) = self.live_session(&helper)
            && let Err(e) = inner.sessions.stop(&live.id).await
        {
            tracing::warn!(helper = helper.id, error = %e, "can't end a merged helper's session");
        }
        for in_room in room.room.removal_order() {
            if in_room.worktree.is_dir()
                && let Err(e) = crate::review::finish::remove_worktree(
                    &git,
                    Path::new(&in_room.repo.path),
                    &in_room.worktree,
                )
                .await
            {
                tracing::warn!(helper = helper.id, error = %e, "can't remove a merged helper's worktree");
            }
        }
        crate::repos::room::remove_room_folder(&inner.data, &room.room);
        let helper = self.piece(&ticket, piece).await?;
        self.record(&ticket, &helper, "merged", None).await?;
        let files_text = |count: usize| {
            let plural = if count == 1 { "" } else { "s" };
            format!("{count} file{plural}")
        };
        let text = if several {
            let merged = per_repo
                .iter()
                .map(|(in_repo, count)| {
                    format!(
                        "{} into {} ({})",
                        in_repo.repo.name,
                        in_repo.ticket_branch,
                        files_text(*count)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            let unchanged: Vec<&str> = room
                .repos
                .iter()
                .filter(|r| !per_repo.iter().any(|(m, _)| m.repo.id == r.repo.id))
                .map(|r| r.repo.name.as_str())
                .collect();
            let unchanged = if unchanged.is_empty() {
                String::new()
            } else {
                format!("; {} unchanged", unchanged.join(", "))
            };
            format!(
                "Merged {label} ({}): {merged}{unchanged}. Its room is removed; its branches stay until {} is Done.",
                helper.title, ticket.key
            )
        } else {
            format!(
                "Merged {label} ({}) into {}: {}. Its worktree is removed; its branch stays until {} is Done.",
                helper.title,
                changed[0].in_repo.ticket_branch,
                files_text(files.len()),
                ticket.key
            )
        };
        Ok(HelperReply { text, helper })
    }
}

/// `git merge --squash` of `branch` in `worktree` (clean), committed with `message`; a refused commit (a hook) puts
/// the worktree back as it was. Merging a ticket into another ticket's branch takes the same step.
pub(crate) async fn squash(
    git: &crate::git::Git,
    worktree: &Path,
    branch: &str,
    message: &str,
) -> Result<(), BoardError> {
    let undo = async || {
        let _ = git
            .run(worktree, &["reset", "--quiet", "--hard", "HEAD"])
            .await;
    };
    git.step(crate::git::GitStep::Squash);
    if let Err(e) = git
        .run(worktree, &["merge", "--quiet", "--squash", branch])
        .await
    {
        undo().await;
        return Err(e.into());
    }
    let file = tempfile::NamedTempFile::new().map_err(|e| {
        BoardError::Git(crate::git::GitError::Spawn {
            args: "commit -F".into(),
            error: e,
        })
    })?;
    std::fs::write(file.path(), message).map_err(|e| {
        BoardError::Git(crate::git::GitError::Spawn {
            args: "commit -F".into(),
            error: e,
        })
    })?;
    let path = file.path().display().to_string();
    git.step(crate::git::GitStep::Commit);
    if let Err(e) = git.run(worktree, &["commit", "--quiet", "-F", &path]).await {
        undo().await;
        return Err(e.into());
    }
    Ok(())
}
