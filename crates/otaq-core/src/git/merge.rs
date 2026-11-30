//! Local merge's git work (GIT-01, GIT-03, REV-08; d0015, d0038, d0059), in a **scratch worktree owned by
//! Otaq**, never the user's folder. In order:
//!
//! 1. refuse if the ticket's worktree has uncommitted files ("SHOP-19 has 2 uncommitted files");
//! 2. refuse if the target branch is checked out in a folder with uncommitted changes ("shop-web has uncommitted
//!    changes on main. Clean up and retry."), before anything moves, so that branch stays untouched; then bring
//!    a base branch up to date: fetch, fast-forward if only behind, refuse if diverged (a local-only target, such as
//!    a ticket's own branch, skips this). A fetch that fails goes on into the local target when the request allows it (d0121);
//!    otherwise it is the error;
//! 3. **bring the branch up to date**: the target is merged into the ticket's branch, never rebased onto it (a team's
//!    pre-rebase hook or rule never stops it), in its worktree or in the scratch worktree when the branch has no
//!    worktree. The merge commit runs the project's hooks: a refusal merges nothing; a conflict merges nothing;
//! 4. **squash-merge** with the confirmed message in the scratch worktree (the user's hooks run). A hook that changes
//!    the commit's files (a formatter's pre-commit) isn't stopped: the commit lands as the hook left it, and the
//!    outcome says which hook changed which files ([`HookChanges`]), comparing the commit's tree with the branch that
//!    was squashed (the reviewed work with the target merged in), never with the target. The Merge check doesn't run
//!    again because of it;
//! 5. the project's **Merge check** (d0120), when it has one and the update brought in commits the branch didn't
//!    have (or the caller asks again, [`MergeRequest::recheck`]): run on the squash commit in the scratch worktree,
//!    then the scratch worktree is cleaned. A failure or the user's Stop merges nothing;
//! 6. move the target: fast-forward its clean checkout, or update the ref when it isn't checked out anywhere. The
//!    fast-forward runs the user's post-merge hook in their own folder: the merge has landed by then, so whatever
//!    the hook does (an install that fails) doesn't change the outcome; the outcome keeps its output
//!    ([`PostMergeHook`]) for the ticket's History.
//!
//! Steps 1–5 are [`Git::prepare`] and step 6 is [`Git::land`] (tuq 136; tech spec several-repos, decision 6): a
//! ticket that changed several repos prepares every one of them before any target moves. Everything that can refuse
//! is in `prepare`; `land` only moves a ref. [`Git::local_merge`] is the two in a row, for one repo.
//!
//! **Never pushes, never stashes, never commits in the user's folder.**

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::diff::DiffSpec;
use super::{BaseSync, FetchFailure, Git, GitError, GitStep, HookRun};

/// One Local merge.
#[derive(Debug, Clone)]
pub struct MergeRequest {
    pub repo: PathBuf,
    /// The project's name for messages: "shop-web has uncommitted changes on main".
    pub project_name: String,
    /// The ticket's key for messages: "SHOP-19 has 2 uncommitted files".
    pub key: String,
    /// The branch to merge: `otaq/SHOP-18`.
    pub branch: String,
    /// Where the branch is checked out, if anywhere (the ticket's worktree).
    pub worktree: Option<PathBuf>,
    /// The branch to merge into: `main`.
    pub target: String,
    /// A base branch is fetched and fast-forwarded first; a local-only target (a ticket's own branch) isn't.
    pub sync_target: bool,
    /// A fetch that fails goes on into the local target as it is (a flow that doesn't deliver by PR, d0121).
    pub goes_on_without_remote: bool,
    /// Otaq's scratch worktree for this repository.
    pub scratch: PathBuf,
    /// The confirmed squash message.
    pub message: String,
    /// The project's Merge check, if it has one (d0120).
    pub check: Option<MergeCheck>,
    /// Run the check even when the update brings in nothing new: an earlier merge of this branch merged new commits
    /// into it and ended before a check passed on them (failed, stopped, refused, or the target didn't move).
    pub recheck: bool,
}

/// What a Merge check's command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckRun {
    Passed,
    /// A non-zero exit (`None`: a signal ended it); `output` is the file holding what it printed.
    Failed {
        exit: Option<i32>,
        output: PathBuf,
    },
    /// The user stopped it (Q475).
    Stopped,
}

/// Runs the project's Merge check in the scratch worktree it is given, at the squash commit: the caller seeds the
/// build, sets the environment and saves the output ([`crate::review`]).
#[derive(Clone)]
pub struct MergeCheck(
    Arc<
        dyn Fn(PathBuf) -> crate::agent_tools::BoxFuture<'static, Result<CheckRun, GitError>>
            + Send
            + Sync,
    >,
);

impl MergeCheck {
    pub fn new(
        run: impl Fn(PathBuf) -> crate::agent_tools::BoxFuture<'static, Result<CheckRun, GitError>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Arc::new(run))
    }
}

impl fmt::Debug for MergeCheck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MergeCheck")
    }
}

/// A hook changed the files of the commit Approve & merge made: it landed as the hook left it, so the target differs
/// from the branch the user reviewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookChanges {
    /// `pre-commit`; `None` when git didn't say which hook ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<String>,
    /// The files it changed, as git names them.
    pub files: Vec<String>,
    /// The commit that was squashed: what the user reviewed, with the target merged in.
    pub reviewed: String,
    /// The commit that landed. Show changes is the difference from `reviewed` to it.
    pub landed: String,
    /// A ticket with several repos (tuq 136): each repo whose hook changed what landed, with its own commits. `files`
    /// then names every repo's files across repos (`frontend/src/Header.tsx`), and `reviewed` and `landed` are empty:
    /// each file's lines are its repo's. Empty for one repo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<RepoHookChanges>,
}

/// One repo's [`HookChanges`] in a several-repo merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoHookChanges {
    /// The repo's name: `frontend`.
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<String>,
    /// Its files, named across repos: `frontend/src/Header.tsx`.
    pub files: Vec<String>,
    pub reviewed: String,
    pub landed: String,
}

impl HookChanges {
    /// Every repo's hook changes of a several-repo merge as one (tuq 136): `each` is the repo's name and what its hook
    /// changed there. The hook is named when every repo's was the same. `None` when no hook changed anything.
    pub fn across(each: Vec<(String, HookChanges)>) -> Option<HookChanges> {
        if each.is_empty() {
            return None;
        }
        let repos: Vec<RepoHookChanges> = each
            .into_iter()
            .map(|(repo, changes)| RepoHookChanges {
                files: changes
                    .files
                    .iter()
                    .map(|f| format!("{repo}/{f}"))
                    .collect(),
                repo,
                hook: changes.hook,
                reviewed: changes.reviewed,
                landed: changes.landed,
            })
            .collect();
        let hook = repos[0]
            .hook
            .clone()
            .filter(|h| repos.iter().all(|r| r.hook.as_deref() == Some(h.as_str())));
        Some(HookChanges {
            hook,
            files: repos.iter().flat_map(|r| r.files.clone()).collect(),
            reviewed: String::new(),
            landed: String::new(),
            repos,
        })
    }

    /// The commits a file's lines are read between: its repo's with several repos, else `reviewed` and `landed`.
    pub fn range_of(&self, file: &str) -> (&str, &str) {
        match self
            .repos
            .iter()
            .find(|r| r.files.iter().any(|f| f == file))
        {
            Some(r) => (&r.reviewed, &r.landed),
            None => (&self.reviewed, &self.landed),
        }
    }

    /// "Your pre-commit hook changed 2 files"; "A hook changed 1 file" when git didn't say which.
    pub fn sentence(&self) -> String {
        let files = match self.files.len() {
            1 => "1 file".to_owned(),
            n => format!("{n} files"),
        };
        match &self.hook {
            Some(hook) => format!("Your {hook} hook changed {files}"),
            None => format!("A hook changed {files}"),
        }
    }
}

/// The user's post-merge hook that ran in their own folder when the target moved there. Passed or failed, it is
/// only told: the merge had landed before it ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostMergeHook {
    /// The folder it ran in, the home shortened: `~/code/shop-web`.
    pub folder: String,
    /// Its exit code; `None` when git didn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// Everything it printed, paths under the home shortened.
    pub output: String,
    pub started_ms: i64,
    pub ended_ms: i64,
}

impl PostMergeHook {
    fn of(run: &HookRun) -> Self {
        Self {
            folder: super::hooks::shorten_home(&run.folder.display().to_string()),
            exit: run.exit,
            output: run.output.clone(),
            started_ms: run.started_ms,
            ended_ms: run.ended_ms,
        }
    }

    pub fn passed(&self) -> bool {
        self.exit == Some(0)
    }

    /// "Your post-merge hook ran in ~/shop-web"; "Your post-merge hook failed in ~/shop-web (exit 1)".
    pub fn sentence(&self) -> String {
        match (self.passed(), self.exit) {
            (true, _) => format!("Your post-merge hook ran in {}", self.folder),
            (false, Some(code)) => format!(
                "Your post-merge hook failed in {} (exit {code})",
                self.folder
            ),
            (false, None) => format!("Your post-merge hook failed in {}", self.folder),
        }
    }
}

/// The hook named for a change to a commit's files, of those its `git commit` ran: pre-commit, the one that changes
/// what is committed; else post-commit, which can only change it by amending the commit.
fn changing_hook(runs: &[HookRun]) -> Option<String> {
    ["pre-commit", "post-commit"]
        .into_iter()
        .find(|name| runs.iter().any(|r| r.name == *name))
        .map(str::to_owned)
}

/// What a Local merge did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// Merged as `commit` on top of `onto` (the target's commit merged into the branch). `brought_in`: the
    /// update brought in commits the branch didn't have; `checked`: the Merge check ran and passed.
    Merged {
        commit: String,
        onto: String,
        brought_in: bool,
        checked: bool,
        /// The fetch before it failed and it merged into the local target as it was (d0121).
        fetch_failed: Option<FetchFailure>,
        /// A hook changed the commit's files; `None` when what landed is what was squashed.
        hook_changed: Option<HookChanges>,
        /// The user's post-merge hook ran in their folder as the target moved there; `None` without one (or when the
        /// target wasn't checked out anywhere, so only its ref moved and no hook ran).
        post_merge: Option<Box<PostMergeHook>>,
    },
    RefusedUncommitted {
        files: Vec<String>,
        message: String,
    },
    RefusedDiverged {
        message: String,
    },
    RefusedDirtyCheckout {
        message: String,
    },
    /// Merging the target into the branch conflicted on these files: nothing was merged.
    Conflict {
        files: Vec<String>,
    },
    /// The Merge check failed on the merged result: nothing was merged (d0120). `output` holds what it printed.
    CheckFailed {
        exit: Option<i32>,
        output: PathBuf,
    },
    /// The user stopped the Merge check: nothing was merged (Q475).
    CheckStopped,
    /// [`Git::land`] found the target no longer where [`Git::prepare`] left it (someone moved it, or checked it out,
    /// in between): nothing moved. Preparing again takes the new target in.
    TargetMoved {
        message: String,
    },
}

/// A merge [`Git::prepare`] made ready: the squash commit, waiting for [`Git::land`] to move the target to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedMerge {
    /// The squash commit, on top of `onto`.
    pub commit: String,
    /// The target's commit when it was prepared: `land` moves the target only from there.
    pub onto: String,
    pub brought_in: bool,
    pub checked: bool,
    pub fetch_failed: Option<FetchFailure>,
    pub hook_changed: Option<HookChanges>,
    /// The user's checkout of the target, found clean while preparing; `None` when the target isn't checked out
    /// anywhere (only its ref moves).
    pub checkout: Option<PathBuf>,
}

/// What [`Git::prepare`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    Ready(PreparedMerge),
    /// Refused, conflicted, or the Merge check failed or was stopped: nothing moved (never [`MergeOutcome::Merged`]).
    Refused(MergeOutcome),
}

impl Git {
    /// Runs a Local merge of one repo: [`Self::prepare`], then [`Self::land`].
    pub async fn local_merge(&self, m: &MergeRequest) -> Result<MergeOutcome, GitError> {
        match self.prepare(m).await? {
            Prepared::Ready(prepared) => self.land(m, &prepared).await,
            Prepared::Refused(outcome) => Ok(outcome),
        }
    }

    /// Steps 1–5 above: every refusal, the update of the ticket's branch, the squash commit in the scratch worktree
    /// (with the user's hooks) and the Merge check when `m.check` is set and due. Nothing outside the ticket's own
    /// branch and Otaq's scratch worktree moves.
    pub async fn prepare(&self, m: &MergeRequest) -> Result<Prepared, GitError> {
        let refused = |outcome| Ok(Prepared::Refused(outcome));
        // 1. Uncommitted files in the ticket's worktree.
        if let Some(worktree) = m.worktree.as_deref().filter(|w| w.is_dir()) {
            let files = self.uncommitted_files(worktree).await?;
            if !files.is_empty() {
                return refused(MergeOutcome::RefusedUncommitted {
                    message: uncommitted_files_message(&m.key, files.len()),
                    files,
                });
            }
        }

        // 2. The target: its checkout must be clean, and a base branch is brought up to date.
        let target_ref = format!("refs/heads/{}", m.target);
        let checkout = self.target_checkout(m).await?;
        if let Some(folder) = &checkout
            && self.has_uncommitted_changes(folder).await?
        {
            return refused(MergeOutcome::RefusedDirtyCheckout {
                message: dirty_checkout_message(&m.project_name, &m.target),
            });
        }
        let mut fetch_failed = None;
        if m.sync_target {
            self.step(GitStep::UpdateTarget);
            match self.sync_base(&m.repo, &m.target).await? {
                BaseSync::FetchFailed(failure) if m.goes_on_without_remote => {
                    fetch_failed = Some(failure);
                }
                BaseSync::FetchFailed(failure) => return Err(failure.error()),
                BaseSync::Diverged { message } => {
                    return refused(MergeOutcome::RefusedDiverged { message });
                }
                BaseSync::CheckoutDirty { .. } => {
                    return refused(MergeOutcome::RefusedDirtyCheckout {
                        message: dirty_checkout_message(&m.project_name, &m.target),
                    });
                }
                BaseSync::OnlyOnRemote => {
                    // The base exists only as the remote's: make the local branch from it first.
                    self.run(
                        &m.repo,
                        &[
                            "branch",
                            "--quiet",
                            &m.target,
                            &format!("origin/{}", m.target),
                        ],
                    )
                    .await?;
                }
                BaseSync::UpToDate | BaseSync::FastForwarded | BaseSync::NoRemote => {}
            }
        }
        let onto = self
            .resolve(&m.repo, &target_ref)
            .await?
            .ok_or_else(|| GitError::Failed {
                args: format!("rev-parse {target_ref}"),
                code: None,
                stderr: format!("the branch `{}` doesn't exist", m.target),
            })?;

        // 3. Merge the target into the branch. It brings in new commits unless the branch already has `onto`.
        let branch_ref = format!("refs/heads/{}", m.branch);
        let brought_in = match self.resolve(&m.repo, &branch_ref).await? {
            Some(head) => !self.is_ancestor(&m.repo, &onto, &head).await?,
            None => true,
        };
        self.ensure_scratch(&m.repo, &m.scratch, &onto).await?;
        if let Some(files) = self.update_branch(m, &onto).await? {
            return refused(MergeOutcome::Conflict { files });
        }

        // 4. Squash-merge in the scratch worktree.
        let scratch = m.scratch.as_path();
        self.step(GitStep::PrepareScratch);
        self.run(
            scratch,
            &["checkout", "--quiet", "--force", "--detach", &onto],
        )
        .await?;
        self.run(scratch, &["clean", "--quiet", "-fdx"]).await?;
        self.step(GitStep::Squash);
        // What is squashed: the reviewed work with the target merged in. A hook's changes are compared with it.
        let squashed =
            self.resolve(&m.repo, &branch_ref)
                .await?
                .ok_or_else(|| GitError::Failed {
                    args: format!("rev-parse {branch_ref}"),
                    code: None,
                    stderr: format!("the branch `{}` doesn't exist", m.branch),
                })?;
        if let Err(e) = self
            .run(scratch, &["merge", "--quiet", "--squash", &squashed])
            .await
        {
            // Stopped: the scratch worktree is left clean, as after a refused commit.
            if e.is_stopped() {
                let _ = self
                    .run(scratch, &["reset", "--quiet", "--hard", &onto])
                    .await;
            }
            return Err(e);
        }
        let message_file = tempfile::NamedTempFile::new().map_err(|e| GitError::Spawn {
            args: "commit -F".into(),
            error: e,
        })?;
        std::fs::write(message_file.path(), &m.message).map_err(|e| GitError::Spawn {
            args: "commit -F".into(),
            error: e,
        })?;
        let message_path = message_file.path().display().to_string();
        self.step(GitStep::Commit);
        let (committed, commit_hooks) = self
            .run_with_hooks(
                scratch,
                &["commit", "--quiet", "--allow-empty", "-F", &message_path],
                &[],
            )
            .await;
        if let Err(e) = committed {
            // A hook refused the squash commit: leave the scratch worktree clean; the target never moved.
            let _ = self
                .run(scratch, &["reset", "--quiet", "--hard", &onto])
                .await;
            return Err(e);
        }
        let commit = self
            .run(scratch, &["rev-parse", "HEAD"])
            .await?
            .trim()
            .to_owned();
        let changed = self
            .changed_files(scratch, &DiffSpec::between(&squashed, &commit))
            .await?;
        let hook_changed = (!changed.is_empty()).then(|| HookChanges {
            hook: changing_hook(&commit_hooks),
            files: changed.into_iter().map(|f| f.path).collect(),
            reviewed: squashed.clone(),
            landed: commit.clone(),
            repos: Vec::new(),
        });

        let mut prepared = PreparedMerge {
            commit,
            onto,
            brought_in,
            checked: false,
            fetch_failed,
            hook_changed,
            checkout,
        };

        // 5. The Merge check on the merged result, before anything moves (d0120).
        if let Some(outcome) = self
            .check_prepared(m, &mut prepared, brought_in || m.recheck)
            .await?
        {
            return refused(outcome);
        }
        Ok(Prepared::Ready(prepared))
    }

    /// Step 5 on its own: `m.check`, when set and `due`, on the prepared commit in the scratch worktree, which is
    /// cleaned afterwards whatever happened (left at the prepared commit when it passed, else at `onto`). `Some` when
    /// it failed or was stopped: nothing may land then. A ticket with several repos runs it once every repo is
    /// prepared, so each check sees the others' prepared commits (tuq 137).
    pub async fn check_prepared(
        &self,
        m: &MergeRequest,
        prepared: &mut PreparedMerge,
        due: bool,
    ) -> Result<Option<MergeOutcome>, GitError> {
        let Some(check) = m.check.as_ref().filter(|_| due) else {
            return Ok(None);
        };
        let scratch = m.scratch.as_path();
        self.step(GitStep::MergeCheck);
        let ran = (check.0)(m.scratch.clone()).await;
        // Cleaned whatever happened: the seeded build and anything the command wrote go.
        let at = match &ran {
            Ok(CheckRun::Passed) => prepared.commit.as_str(),
            _ => prepared.onto.as_str(),
        };
        let _ = self.run(scratch, &["reset", "--quiet", "--hard", at]).await;
        let _ = self.run(scratch, &["clean", "--quiet", "-fdx"]).await;
        match ran? {
            CheckRun::Passed => {
                prepared.checked = true;
                Ok(None)
            }
            CheckRun::Failed { exit, output } => {
                Ok(Some(MergeOutcome::CheckFailed { exit, output }))
            }
            CheckRun::Stopped => Ok(Some(MergeOutcome::CheckStopped)),
        }
    }

    /// Step 6: moves the target to the prepared commit, and only that: no hook that can refuse it, no check, no
    /// squash, no network.
    /// - Checked out in the user's folder when prepared: `merge --ff-only` there, once [`Self::would_land`] finds it
    ///   still clean and at `onto`. git then runs their post-merge hook, which only reports: the target has moved.
    /// - Checked out nowhere: `update-ref <target> <commit> <onto>`, which git refuses if the target moved.
    ///
    /// Anything else is [`MergeOutcome::TargetMoved`] or [`MergeOutcome::RefusedDirtyCheckout`], nothing moved.
    pub async fn land(
        &self,
        m: &MergeRequest,
        prepared: &PreparedMerge,
    ) -> Result<MergeOutcome, GitError> {
        // A Stop that came after the last command (during the Merge check's end) still counts; once the target
        // moves, nothing can be stopped.
        if let Err(stopped) = self.step_unstoppable(GitStep::MoveTarget) {
            let _ = self
                .run(&m.scratch, &["reset", "--quiet", "--hard", &prepared.onto])
                .await;
            return Err(stopped);
        }
        if let Some(refused) = self.would_land(m, prepared).await? {
            return Ok(refused);
        }
        let commit = prepared.commit.clone();
        let mut post_merge = None;
        match &prepared.checkout {
            Some(folder) => {
                let (moved, hooks) = self
                    .run_with_hooks(folder, &["merge", "--quiet", "--ff-only", &commit], &[])
                    .await;
                if moved.is_err() {
                    // Something in the folder (an untracked file in the way) stops the fast-forward.
                    return Ok(MergeOutcome::RefusedDirtyCheckout {
                        message: dirty_checkout_message(&m.project_name, &m.target),
                    });
                }
                // A failing post-merge doesn't fail git's merge: its own exit code says how it went.
                post_merge = hooks
                    .iter()
                    .find(|run| run.name == "post-merge")
                    .map(|run| Box::new(PostMergeHook::of(run)));
            }
            None => {
                let target_ref = format!("refs/heads/{}", m.target);
                let moved = self
                    .run(
                        &m.repo,
                        &["update-ref", &target_ref, &commit, &prepared.onto],
                    )
                    .await;
                if let Err(e) = moved {
                    // It moved between the look and the update: git left it where it was.
                    let now = self.resolve(&m.repo, &target_ref).await?;
                    if now.as_deref() != Some(prepared.onto.as_str()) {
                        return Ok(MergeOutcome::TargetMoved {
                            message: target_moved_message(&m.project_name, &m.target),
                        });
                    }
                    return Err(e);
                }
            }
        }
        Ok(MergeOutcome::Merged {
            commit,
            onto: prepared.onto.clone(),
            brought_in: prepared.brought_in,
            checked: prepared.checked,
            fetch_failed: prepared.fetch_failed.clone(),
            hook_changed: prepared.hook_changed.clone(),
            post_merge,
        })
    }

    /// Whether [`Self::land`] would move the target now, read only: `None` when the target is still at `onto` and
    /// checked out where `prepare` found it (nowhere, or in a folder still clean with nothing untracked in the
    /// fast-forward's way), else the refusal `land` gives. A ticket with several repos asks it of every repo before
    /// landing any.
    pub async fn would_land(
        &self,
        m: &MergeRequest,
        prepared: &PreparedMerge,
    ) -> Result<Option<MergeOutcome>, GitError> {
        let target_ref = format!("refs/heads/{}", m.target);
        let moved = || {
            Some(MergeOutcome::TargetMoved {
                message: target_moved_message(&m.project_name, &m.target),
            })
        };
        if self.resolve(&m.repo, &target_ref).await?.as_deref() != Some(prepared.onto.as_str()) {
            return Ok(moved());
        }
        let now = self.target_checkout(m).await?;
        let Some(folder) = now else {
            return Ok(prepared.checkout.is_some().then(moved).flatten());
        };
        if !prepared
            .checkout
            .as_deref()
            .is_some_and(|then| same_folder(then, &folder))
        {
            return Ok(moved());
        }
        let dirty = || {
            Some(MergeOutcome::RefusedDirtyCheckout {
                message: dirty_checkout_message(&m.project_name, &m.target),
            })
        };
        if self.has_uncommitted_changes(&folder).await? {
            return Ok(dirty());
        }
        // A dry run of the fast-forward's checkout: an untracked file it would overwrite refuses it.
        let probe = ["read-tree", "-n", "-m", "-u", "HEAD", &prepared.commit];
        match self.run_with_code(&folder, &probe).await? {
            (0, _) => Ok(None),
            _ => Ok(dirty()),
        }
    }

    /// The user's folder that has the target checked out, if any (Otaq's scratch worktree never counts).
    async fn target_checkout(&self, m: &MergeRequest) -> Result<Option<PathBuf>, GitError> {
        let target_ref = format!("refs/heads/{}", m.target);
        Ok(self
            .checkout_of(&m.repo, &target_ref)
            .await?
            .filter(|folder| !same_folder(folder, &m.scratch)))
    }

    /// Places a scratch worktree of `repo` at `scratch`, detached at `at` and clean: an unchanged repo's place in
    /// the scratch room of a ticket with several repos (tuq 137). Every repo is placed before any is prepared, so a
    /// home's worktree exists before the repos inside it.
    pub async fn place_scratch(
        &self,
        repo: &Path,
        scratch: &Path,
        at: &str,
    ) -> Result<(), GitError> {
        self.ensure_scratch(repo, scratch, at).await?;
        self.run(scratch, &["checkout", "--quiet", "--force", "--detach", at])
            .await?;
        self.run(scratch, &["clean", "--quiet", "-fdx"]).await?;
        Ok(())
    }

    /// Whether `ancestor` is an ancestor of (or is) `of`.
    pub(crate) async fn is_ancestor(
        &self,
        repo: &Path,
        ancestor: &str,
        of: &str,
    ) -> Result<bool, GitError> {
        let args = ["merge-base", "--is-ancestor", ancestor, of];
        match self.run_with_code(repo, &args).await? {
            (0, _) => Ok(true),
            (1, _) => Ok(false),
            (code, _) => Err(GitError::Failed {
                args: args.join(" "),
                code: Some(code),
                stderr: format!("git merge-base --is-ancestor {ancestor} {of} failed"),
            }),
        }
    }

    /// Brings the branch up to date by merging the target into it, never by rebasing; `Some(files)` on a conflict
    /// (everything is as before then). The merge commit runs the project's hooks; a refusal is the error, with
    /// nothing merged.
    async fn update_branch(
        &self,
        m: &MergeRequest,
        onto: &str,
    ) -> Result<Option<Vec<String>>, GitError> {
        // By the target's name while it still points at `onto`, so the message is git's plain "Merge branch 'main'
        // into otaq/SHOP-18"; otherwise by the commit.
        let target_ref = format!("refs/heads/{}", m.target);
        let rev = match self.resolve(&m.repo, &target_ref).await? {
            Some(at) if at == onto => m.target.as_str(),
            _ => onto,
        };
        if let Some(worktree) = m.worktree.as_deref().filter(|w| w.is_dir()) {
            // The worktree was checked clean in step 1: nothing to keep aside.
            return self.merge_in(worktree, rev).await;
        }
        // No worktree holds the branch: merge in the scratch worktree, then let go of it.
        let scratch = m.scratch.as_path();
        self.step(GitStep::UpdateBranch);
        let merged = async {
            self.run(scratch, &["checkout", "--quiet", "--force", &m.branch])
                .await?;
            self.run(scratch, &["clean", "--quiet", "-fdx"]).await?;
            self.merge_in(scratch, rev).await
        }
        .await;
        // Let go of the branch whatever happened (a Stop during the checkout's post-checkout hook included), so a
        // later start can check it out in a worktree again.
        let detached = self
            .run(scratch, &["checkout", "--quiet", "--detach"])
            .await;
        let merged = merged?;
        detached?;
        Ok(merged)
    }

    /// Creates the scratch worktree (detached at `at`) or reuses it.
    async fn ensure_scratch(&self, repo: &Path, scratch: &Path, at: &str) -> Result<(), GitError> {
        if crate::uninstall::creation_refused(scratch) {
            return Err(GitError::Spawn {
                args: "worktree add".into(),
                error: std::io::Error::other(crate::uninstall::uninstalling_refusal()),
            });
        }
        let list = self.run(repo, &["worktree", "list", "--porcelain"]).await?;
        let registered = list
            .lines()
            .filter_map(|l| l.strip_prefix("worktree "))
            .any(|p| same_folder(Path::new(p), scratch));
        if registered && scratch.is_dir() {
            return Ok(());
        }
        self.step(GitStep::PrepareScratch);
        if let Some(parent) = scratch.parent() {
            crate::data_dir::DataDir::ensure_dir(parent).map_err(|e| GitError::Spawn {
                args: "worktree add".into(),
                error: e,
            })?;
        }
        let path = scratch.display().to_string();
        let mut args = vec!["worktree", "add", "--quiet", "--detach"];
        if registered {
            args.push("--force");
        }
        args.extend([path.as_str(), at]);
        self.run(repo, &args).await.map(|_| ())
    }
}

impl Git {
    /// The early conflict check (GIT-04, d0038): would `branch` merge cleanly into `target`? A **read-only** test
    /// merge with `git merge-tree --write-tree` (git 2.38 or newer): it writes only unreferenced objects, and
    /// changes no worktree, index, branch or ref. `None` when clean, else the conflicting files.
    pub async fn test_merge(
        &self,
        repo: &Path,
        target: &str,
        branch: &str,
    ) -> Result<Option<Vec<String>>, GitError> {
        let args = [
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            target,
            branch,
        ];
        match self.run_with_code(repo, &args).await? {
            (0, _) => Ok(None),
            // 1: conflicts. The output is the merged tree's id, then one conflicted path per line.
            (1, out) => {
                let mut files: Vec<String> = out
                    .lines()
                    .skip(1)
                    .take_while(|l| !l.is_empty())
                    .map(str::to_owned)
                    .collect();
                files.dedup();
                Ok(Some(files))
            }
            (code, _) => Err(GitError::Failed {
                args: args.join(" "),
                code: Some(code),
                stderr: "git merge-tree failed (it needs git 2.38 or newer)".into(),
            }),
        }
    }
}

/// "SHOP-19 has 2 uncommitted files" (REV-08).
pub fn uncommitted_files_message(key: &str, count: usize) -> String {
    if count == 1 {
        format!("{key} has 1 uncommitted file")
    } else {
        format!("{key} has {count} uncommitted files")
    }
}

/// "shop-web has uncommitted changes on main. Clean up and retry." (GIT-03).
pub fn dirty_checkout_message(project: &str, branch: &str) -> String {
    format!("{project} has uncommitted changes on {branch}. Clean up and retry.")
}

/// "main moved in shop-web while it was merging. Retry." ([`MergeOutcome::TargetMoved`]).
pub fn target_moved_message(project: &str, branch: &str) -> String {
    format!("{branch} moved in {project} while it was merging. Retry.")
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| crate::paths::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    canonical(a) == canonical(b)
}
