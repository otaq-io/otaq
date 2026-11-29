//! **Local merge of a ticket that changed several repos** (tuq 136, 137, 124; tech spec several-repos, decisions 6
//! and 7): every changed repo lands, or none.
//!
//! 1. **The scratch room** (`scratch/rooms/<PROJECT>/`, [`room::scratch_room`]): a scratch worktree of every repo of
//!    the ticket's room, where it sits there (the home's at the root). Each is placed at its target's latest local
//!    commit first, the home's before the repos inside it.
//! 2. **Prepare** ([`Git::prepare`]) each changed repo not landed yet, in the room's order: its refusals, the update
//!    of its ticket branch, its squash commit with the user's hooks. Its scratch worktree is left at that commit, so
//!    the room holds the changed repos at their prepared commits and the others at their target's latest.
//! 3. **Merge checks** ([`Git::check_prepared`]), once every repo is prepared: each changed repo's own check (137),
//!    in its scratch worktree. Due when any repo's target moved since the ticket started (a changed repo brought in
//!    new commits, or an unchanged one's target is past where the ticket left it), or a check is owed
//!    ([`crate::board::Board::merge_check_due`]).
//! 4. **Every target still where it was prepared** ([`Git::would_land`]), read only, then **land** each
//!    ([`Git::land`]), recording each repo landed at once.
//!
//! **A home without a remote in a PR delivery** (134) goes this same way, alone ([`Review::merge_without_remote`]):
//! the repos to merge are given (`only`), and once they land the ticket doesn't end. Its PRs end it when they are
//! marked ([`crate::pr::repos`]).
//!
//! Any refusal in 2–4 lands nothing and maps onto one repo's paths: a conflict or a failed check goes to the agent
//! (the conflicting files named from the room's root, `frontend/src/Header.tsx`; the check's comment names the
//! repo); a diverged base, a dirty checkout or a refusing hook (tuq 026) waits with Needs you and Retry. A `land`
//! that fails after others landed (a target moved in the seconds between) stops with Needs you
//! ([`crate::domain::AutoMergeStop::PartlyLanded`]); the landed repos stay landed, and Retry (merging again) prepares
//! and lands only the rest.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{CheckFailure, LocalMergeOutcome, Merge, MergedRepo, Review, merge_check, other};
use crate::board::BoardError;
use crate::board::conflicts::{Conflict, ConflictReason};
use crate::board::merge::LandedRepo;
use crate::board::tickets::Ticket;
use crate::domain::validation::partly_landed;
use crate::domain::{Actor, GitOperation, RepoMergeStep, RepoRemoteWarning};
use crate::git::merge::{MergeOutcome, MergeRequest, Prepared, PreparedMerge};
use crate::git::{Git, GitError};
use crate::repos::room::{self, Room, RoomRepo};
use crate::store::projects::Project;

/// One changed repo's merge.
struct RepoMerge {
    /// The repo in the ticket's room.
    repo: RoomRepo,
    /// Its Local merge, in its scratch worktree of the scratch room, with its own Merge check.
    request: MergeRequest,
    /// Its Merge check's command, for the comment of a failure.
    command: Option<String>,
    /// The ticket's branch there before the merge.
    head_before: Option<String>,
    prepared: Option<PreparedMerge>,
}

/// How the repos' merges ended.
enum Ended {
    /// Every repo landed: its index and what `land` said.
    Landed(Vec<(usize, MergeOutcome)>),
    /// This repo refused before anything landed.
    Refused(usize, MergeOutcome),
    /// Some landed, the others didn't, for `why`.
    PartlyLanded {
        landed: Vec<usize>,
        left: Vec<usize>,
        why: String,
    },
}

impl Review {
    /// Approve & merge of a ticket whose room has several repos ([`Self::merge_steps`] after its checks of the
    /// ticket and the message): prepares every changed repo, then lands every one, or none.
    pub(super) async fn merge_repos(
        &self,
        ticket: &Ticket,
        project: &Project,
        room: &Room,
        message: &str,
        only: Option<&[String]>,
        actor: &Actor,
    ) -> Result<Merge, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let plain = board.project_git(&project.key).await?;
        // The repos that land, as the dialog named them ([`crate::board::Board::landing`]): changed and not landed yet.
        // A repo landed already is left out, unless it is asked for (`only`) and its branch moved past what landed: a
        // home without a remote the agent reworked after Push to PR (134), whose new commits land too.
        let landing = board.landing(ticket, only).await?;
        // Git couldn't say whether a repo changed: nothing lands rather than leave its work out.
        if let Some((repo, why)) = landing
            .iter()
            .find_map(|l| l.lands.as_ref().err().map(|why| (&l.target.repo, why)))
        {
            tracing::warn!(ticket = %ticket.key, %repo, %why, "not merged: can't read whether the repo changed");
            return Err(BoardError::refused(
                crate::board::Refusal::MoveRefused,
                cant_read_changes(repo, why),
            ));
        }
        let again: Vec<String> = landing
            .iter()
            .filter(|l| l.again)
            .map(|l| l.target.repo_id.clone())
            .collect();
        let landed_before: Vec<&RoomRepo> = room
            .repos
            .iter()
            .filter(|r| is_landed(r) && !again.contains(&r.repo.id))
            .collect();
        let pending: Vec<RoomRepo> = room
            .repos
            .iter()
            .filter(|r| {
                landing
                    .iter()
                    .any(|l| l.target.repo_id == r.repo.id && l.lands())
            })
            .cloned()
            .collect();
        if pending.is_empty() && landed_before.is_empty() && only.is_none() {
            // Nothing changed in any repo: nothing lands anywhere, and the ticket ends as Done · nothing to merge, as the
            // Approve menu's Done does (no empty squash commit in one of the repos).
            tracing::info!(ticket = %ticket.key, "no repo changed: done, nothing to merge");
            let done = self
                .finish_without_merge(ticket, Some(""), true, actor)
                .await?;
            return Ok(LocalMergeOutcome::NothingToMerge {
                ticket: done.ticket,
                started: done.started,
            }
            .into());
        }
        let pairs: Vec<(String, String)> = pending
            .iter()
            .map(|r| (r.repo.name.clone(), target_of(r)))
            .collect();
        let targets = crate::board::merge::targets_line(
            &pairs
                .iter()
                .map(|(r, t)| (r.as_str(), t.as_str()))
                .collect::<Vec<_>>(),
        );
        // The card and the Merging dialog say "preparing backend, frontend" until the targets move; each repo's row its
        // own step.
        let ids = pending.iter().map(|r| r.repo.id.clone()).collect();
        let running = board
            .git_steps()
            .begin_repos(ticket, GitOperation::Merge, &targets, ids);
        let git = &plain.watched(running.watch());
        // Every repo signs its commits with its own name and email: one repo's local config may have none.
        for repo in &pending {
            if let Some(has) = git.missing_identity(Path::new(&repo.repo.path)).await? {
                tracing::warn!(ticket = %ticket.key, repo = %repo.repo.name, "not merged: git has no name and email for commits");
                return Ok(LocalMergeOutcome::NeedsIdentity {
                    has,
                    repo: Some(repo.repo.name.clone()),
                }
                .into());
            }
        }

        // A repo landing again: its branch first records the squash commit that landed as merged in, keeping its own
        // files, so bringing it up to date merges only what the target got since and the squash is only the new work.
        for repo in pending.iter().filter(|r| again.contains(&r.repo.id)) {
            self.record_landed_in_branch(ticket, repo, git).await?;
        }

        // 1. The scratch room: every repo at its target's latest, the home's first.
        let scratch = room::scratch_room(&inner.data, project, room).map_err(other)?;
        let mut latest = HashMap::new();
        for at in &scratch.repos {
            let repo = Path::new(&at.repo.path);
            let target = format!("refs/heads/{}", target_of(at));
            let Some(commit) = git.resolve(repo, &target).await? else {
                continue;
            };
            git.place_scratch(repo, &at.worktree, &commit).await?;
            latest.insert(at.repo.id.clone(), commit);
        }

        let recheck = board.merge_check_due(&ticket.id).await?;
        let goes_on_without_remote = board.goes_on_without_remote(ticket).await?;
        let mut merges = Vec::new();
        for repo in &pending {
            let Some(in_scratch) = scratch.repo(&repo.repo.id) else {
                continue;
            };
            let settings = board.settings_in_repo(&project.key, &repo.repo.id).await?;
            let command = settings.merge_check().map(str::to_owned);
            let in_repo = project.for_repo(&repo.repo.id).unwrap_or_else(|| Project {
                repos: vec![repo.repo.clone()],
                ..project.clone()
            });
            // A home's scratch worktree holds the others': no build is copied into it.
            let seed = scratch.nested_in(in_scratch).is_empty();
            let check = command.as_deref().map(|command| {
                merge_check::merge_check(
                    board,
                    &inner.data,
                    inner.ticket_env.seeder(),
                    git,
                    &in_repo,
                    &settings,
                    ticket,
                    command,
                    seed,
                )
            });
            let row = repo.row.as_ref();
            let branch = row
                .and_then(|r| r.branch_name.clone())
                .or_else(|| ticket.branch().map(str::to_owned))
                .ok_or_else(|| {
                    BoardError::refused(
                        crate::board::Refusal::NoBranch,
                        format!(
                            "{} has no branch to merge in {}",
                            ticket.key, repo.repo.name
                        ),
                    )
                })?;
            let request = MergeRequest {
                repo: PathBuf::from(&repo.repo.path),
                project_name: repo.repo.name.clone(),
                key: ticket.key.to_string(),
                branch,
                worktree: row
                    .and_then(|r| r.worktree_path.as_deref())
                    .map(PathBuf::from),
                target: target_of(repo),
                sync_target: true,
                goes_on_without_remote,
                scratch: in_scratch.worktree.clone(),
                message: message.trim().to_owned(),
                check,
                recheck: false,
            };
            let head_before = git
                .resolve(&request.repo, &format!("refs/heads/{}", request.branch))
                .await?;
            merges.push(RepoMerge {
                repo: repo.clone(),
                request,
                command,
                head_before,
                prepared: None,
            });
        }

        let ended = self
            .prepare_and_land(ticket, room, &mut merges, &latest, recheck, git)
            .await;
        // Merging a target into a branch isn't a change to review (GIT-05), even when a later step failed; new commits
        // merged in and no check passed on them: the next merge checks even so (d0120).
        let landed: Vec<usize> = match &ended {
            Ok(Ended::Landed(all)) => all.iter().map(|(i, _)| *i).collect(),
            Ok(Ended::PartlyLanded { landed, .. }) => landed.clone(),
            _ => Vec::new(),
        };
        let mut due = matches!(
            &ended,
            Ok(Ended::Refused(_, MergeOutcome::CheckFailed { .. }))
        );
        for (_, m) in merges
            .iter()
            .enumerate()
            .filter(|(i, _)| !landed.contains(i))
        {
            let branch = format!("refs/heads/{}", m.request.branch);
            if let (Some(before), Ok(Some(after))) = (
                m.head_before.as_deref(),
                git.resolve(&m.request.repo, &branch).await,
            ) && before != after
            {
                board
                    .record_otaq_update_in(&ticket.id, &m.repo.repo.id, before, &after)
                    .await?;
                due = true;
            }
        }
        if due {
            board.set_merge_check_due(&ticket.id, true).await?;
        }

        let names = |at: &[usize]| -> Vec<String> {
            at.iter()
                .map(|i| merges[*i].repo.repo.name.clone())
                .collect()
        };
        match ended {
            // Only the repos asked for (a home without a remote in a PR delivery, 134): they landed, History says so
            // as a local merge does, and the ticket goes on to its PRs.
            Ok(Ended::Landed(all)) if only.is_some() => {
                let landed = landed_repos(&merges, all);
                for l in &landed.repos {
                    tracing::info!(ticket = %ticket.key, repo = %l.repo, "merged locally");
                }
                board
                    .record_merged_locally(ticket, &landed.repos, &again, actor)
                    .await?;
                self.remote_warnings_after_merge(ticket, &merges, &landed.fetch_failed, actor)
                    .await?;
                Ok(LocalMergeOutcome::Merged {
                    ticket: Box::new(board.ticket_by_id(&ticket.id).await?),
                    target: String::new(),
                    commit: String::new(),
                    repos: merged_repos(&landed.repos),
                    started: Vec::new(),
                    hook_changed: crate::board::merge::hooks_across(&landed.repos),
                }
                .into())
            }
            Ok(Ended::Landed(all)) => {
                self.all_landed(ticket, project, &merges, all, &landed_before, actor)
                    .await
            }
            Ok(Ended::PartlyLanded { landed, left, why }) => {
                let left = names(&left);
                let mut landed_names: Vec<String> =
                    landed_before.iter().map(|r| r.repo.name.clone()).collect();
                landed_names.extend(names(&landed));
                let message = partly_landed(&left, &why);
                board.merge_partly_landed(&ticket.id, &message).await?;
                tracing::warn!(ticket = %ticket.key, ?left, %why, "partly landed");
                Ok(LocalMergeOutcome::PartlyLanded {
                    landed: landed_names,
                    left,
                    message,
                }
                .into())
            }
            Ok(Ended::Refused(i, outcome)) => self.refused(ticket, room, &merges[i], outcome).await,
            Err((Some(i), BoardError::Git(GitError::HookRefused(refusal)))) => {
                let refused = board
                    .merge_refused_by_hook_in(&ticket.id, &merges[i].repo.repo.name, &refusal)
                    .await?;
                Ok(LocalMergeOutcome::HookRefused {
                    message: refused.line(),
                    hook: refused.name,
                    step: refused.step,
                }
                .into())
            }
            Err((_, e)) => Err(e),
        }
    }

    /// Steps 2–4 of the module's: prepare every repo, run their checks, look that every target is still where it was
    /// prepared, then land each. An error names the repo it came from.
    async fn prepare_and_land(
        &self,
        ticket: &Ticket,
        room: &Room,
        merges: &mut [RepoMerge],
        latest: &HashMap<String, String>,
        recheck: bool,
        git: &Git,
    ) -> Result<Ended, (Option<usize>, BoardError)> {
        let at = |i: usize| move |e: GitError| (Some(i), BoardError::from(e));
        let steps = self.inner.board.git_steps();
        let step =
            |m: &RepoMerge, step: RepoMergeStep| steps.repo_step(ticket, &m.repo.repo.id, step);
        // 2. Prepare every repo, its check left for when all are ready.
        for (i, m) in merges.iter_mut().enumerate() {
            let without_check = MergeRequest {
                check: None,
                ..m.request.clone()
            };
            match git.prepare(&without_check).await.map_err(at(i))? {
                Prepared::Ready(prepared) => m.prepared = Some(prepared),
                Prepared::Refused(outcome) => return Ok(Ended::Refused(i, outcome)),
            }
            step(m, RepoMergeStep::Ready);
        }
        // 3. Each repo's Merge check, with every repo in the scratch room, when any target moved since the start.
        let unchanged_moved = room
            .repos
            .iter()
            .filter(|r| !merges.iter().any(|m| m.repo.repo.id == r.repo.id))
            .any(|r| match (r.base_sha(), latest.get(&r.repo.id)) {
                (Some(base), Some(now)) => base != now,
                _ => false,
            });
        let brought_in = merges
            .iter()
            .any(|m| m.prepared.as_ref().is_some_and(|p| p.brought_in));
        let due = recheck || unchanged_moved || brought_in;
        for (i, m) in merges.iter_mut().enumerate() {
            let checks = due && m.request.check.is_some();
            if checks {
                steps.repo_step(ticket, &m.repo.repo.id, RepoMergeStep::Checking);
            }
            let Some(prepared) = m.prepared.as_mut() else {
                continue;
            };
            if let Some(outcome) = git
                .check_prepared(&m.request, prepared, due)
                .await
                .map_err(at(i))?
            {
                return Ok(Ended::Refused(i, outcome));
            }
            if checks {
                steps.repo_step(ticket, &m.repo.repo.id, RepoMergeStep::Ready);
            }
        }
        // 4. Every target still where it was prepared, then each lands.
        for (i, m) in merges.iter().enumerate() {
            let Some(prepared) = m.prepared.as_ref() else {
                continue;
            };
            if let Some(outcome) = git.would_land(&m.request, prepared).await.map_err(at(i))? {
                return Ok(Ended::Refused(i, outcome));
            }
        }
        let board = &self.inner.board;
        let mut landed = Vec::new();
        for (i, m) in merges.iter().enumerate() {
            let Some(prepared) = m.prepared.as_ref() else {
                continue;
            };
            step(m, RepoMergeStep::Landing);
            let why = match git.land(&m.request, prepared).await {
                Ok(outcome @ MergeOutcome::Merged { .. }) => {
                    if let MergeOutcome::Merged { commit, onto, .. } = &outcome {
                        // The branch as it was squashed: a head past it later is work not landed yet.
                        let head = git
                            .resolve(&m.request.repo, &format!("refs/heads/{}", m.request.branch))
                            .await
                            .ok()
                            .flatten();
                        board
                            .record_repo_landed(
                                &ticket.id,
                                &m.repo.repo.id,
                                commit,
                                onto,
                                head.as_deref(),
                            )
                            .await
                            .map_err(|e| (Some(i), e))?;
                    }
                    step(m, RepoMergeStep::Landed);
                    landed.push((i, outcome));
                    continue;
                }
                Ok(outcome) if landed.is_empty() => return Ok(Ended::Refused(i, outcome)),
                Err(e) if landed.is_empty() => return Err(at(i)(e)),
                Ok(MergeOutcome::TargetMoved { .. }) => {
                    format!("{} moved between preparing and landing", m.request.target)
                }
                Ok(MergeOutcome::RefusedDirtyCheckout { message }) => {
                    message.trim_end_matches(" Clean up and retry.").to_owned()
                }
                Ok(other) => format!("{other:?}"),
                Err(e) => e.to_string(),
            };
            let landed: Vec<usize> = landed.iter().map(|(i, _)| *i).collect();
            let left = (0..merges.len()).filter(|j| !landed.contains(j)).collect();
            return Ok(Ended::PartlyLanded { landed, left, why });
        }
        Ok(Ended::Landed(landed))
    }

    /// A repo refused before anything landed: today's one-repo paths, with the repo named.
    async fn refused(
        &self,
        ticket: &Ticket,
        room: &Room,
        m: &RepoMerge,
        outcome: MergeOutcome,
    ) -> Result<Merge, BoardError> {
        let board = &self.inner.board;
        let name = &m.repo.repo.name;
        let target = m.request.target.clone();
        // A path from the room's root, where the agent works: `frontend/src/Header.tsx`.
        let folder = m
            .repo
            .worktree
            .strip_prefix(&room.root)
            .ok()
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .filter(|rel| !rel.is_empty());
        let in_room = |files: Vec<String>| -> Vec<String> {
            match &folder {
                Some(folder) => files.into_iter().map(|f| format!("{folder}/{f}")).collect(),
                None => files,
            }
        };
        let outcome = match outcome {
            MergeOutcome::RefusedUncommitted { files, message } => {
                LocalMergeOutcome::RefusedUncommitted {
                    files: in_room(files),
                    message,
                }
            }
            MergeOutcome::RefusedDiverged { message } => LocalMergeOutcome::RefusedDiverged {
                message: format!("{name}: {message}"),
            },
            MergeOutcome::RefusedDirtyCheckout { message } => {
                LocalMergeOutcome::RefusedDirtyCheckout { message }
            }
            MergeOutcome::TargetMoved { message } => LocalMergeOutcome::TargetMoved { message },
            MergeOutcome::Conflict { files } => {
                let files = in_room(files);
                board
                    .set_conflict(
                        &ticket.id,
                        &Conflict {
                            target: target.clone(),
                            files: files.clone(),
                            reason: ConflictReason::Merge,
                            moved: Vec::new(),
                        },
                    )
                    .await?;
                LocalMergeOutcome::Conflict { target, files }
            }
            MergeOutcome::CheckFailed { exit, output } => {
                board
                    .set_conflict(
                        &ticket.id,
                        &Conflict {
                            target: target.clone(),
                            files: Vec::new(),
                            reason: ConflictReason::MergeCheck,
                            moved: Vec::new(),
                        },
                    )
                    .await?;
                let command = m.command.clone().unwrap_or_default();
                let tail = merge_check::output_tail(&output);
                return Ok(Merge {
                    outcome: LocalMergeOutcome::CheckFailed {
                        target: target.clone(),
                        command: command.clone(),
                        exit,
                        output: tail,
                        repo: Some(name.clone()),
                    },
                    failed: Some(CheckFailure {
                        repo: Some(name.clone()),
                        target,
                        command,
                        exit,
                        output,
                    }),
                });
            }
            MergeOutcome::CheckStopped => LocalMergeOutcome::CheckStopped { target },
            // Never a refusal; told as a step that went wrong if it ever were.
            MergeOutcome::Merged { .. } => {
                return Err(other(format!("{name} merged while refusing")));
            }
        };
        tracing::info!(ticket = %ticket.key, repo = %name, outcome = ?outcome, "nothing landed");
        Ok(outcome.into())
    }

    /// Every changed repo landed: Done · Merged, as after one repo's merge (the remote's warning, the Done cleanup,
    /// the early conflict flags in each repo, the waiting tickets).
    async fn all_landed(
        &self,
        ticket: &Ticket,
        project: &Project,
        merges: &[RepoMerge],
        all: Vec<(usize, MergeOutcome)>,
        landed_before: &[&RoomRepo],
        actor: &Actor,
    ) -> Result<Merge, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let mut before: Vec<LandedRepo> = landed_before
            .iter()
            .map(|r| LandedRepo {
                repo: r.repo.name.clone(),
                target: target_of(r),
                commit: r
                    .row
                    .as_ref()
                    .and_then(|row| row.merge_commit_sha.clone())
                    .unwrap_or_default(),
                hook_changed: None,
                post_merge: None,
            })
            .collect();
        let now = landed_repos(merges, all);
        let fetch_failed = now.fetch_failed;
        before.extend(now.repos);
        let landed = before;
        // Its waiting children start below, from the fetched base, not in a pass the record sets off.
        let _landing = inner.scheduler.landing(&ticket.key);
        let merged = board
            .record_local_merge_repos(ticket, &landed, actor)
            .await?;
        self.remote_warnings_after_merge(&merged, merges, &fetch_failed, actor)
            .await?;
        if let Err(e) = self.finish(&merged).await {
            tracing::warn!(ticket = %merged.key, error = %e, "Done cleanup failed");
        }
        let merged = board.ticket_by_id(&merged.id).await?;
        for m in merges {
            if let Err(e) = self
                .flag_conflicts(&project.key, &m.request.repo, &m.request.target)
                .await
            {
                tracing::warn!(target = %m.request.target, error = %e, "can't test-merge the tickets in Review");
            }
        }
        let key = ticket.key.to_string();
        let started = match inner.scheduler.on_parent_merged(&key).await {
            Ok(plan) => plan.start.into_iter().map(|t| t.key).collect(),
            Err(e) => {
                tracing::warn!(ticket = %ticket.key, error = %e, "can't start the waiting tickets");
                Vec::new()
            }
        };
        Ok(LocalMergeOutcome::Merged {
            ticket: Box::new(merged),
            target: String::new(),
            commit: String::new(),
            repos: merged_repos(&landed),
            started,
            hook_changed: crate::board::merge::hooks_across(&landed),
        }
        .into())
    }

    /// A repo that landed and has new commits since (a home without a remote reworked after Push to PR, 134): its
    /// ticket branch gets a merge of the squash commit that landed, with the branch's own tree, made with git's
    /// plumbing (no hook runs, the worktree's files don't change). Without it, the target's squash of the first work and
    /// the branch's reworked files would conflict. Recorded as Otaq's own update of the branch (GIT-05), not a change
    /// to review. Nothing happens when the squash commit is in the branch already.
    async fn record_landed_in_branch(
        &self,
        ticket: &Ticket,
        repo: &RoomRepo,
        git: &Git,
    ) -> Result<(), BoardError> {
        let Some(row) = repo.row.as_ref() else {
            return Ok(());
        };
        let (Some(squash), Some(branch)) =
            (row.merge_commit_sha.as_deref(), row.branch_name.as_deref())
        else {
            return Ok(());
        };
        let checkout = Path::new(&repo.repo.path);
        let branch_ref = format!("refs/heads/{branch}");
        let Some(head) = git.resolve(checkout, &branch_ref).await? else {
            return Ok(());
        };
        if git.is_ancestor(checkout, squash, &head).await? {
            return Ok(());
        }
        let tree = git
            .run(checkout, &["rev-parse", &format!("{head}^{{tree}}")])
            .await?
            .trim()
            .to_owned();
        let message = format!(
            "Record {} landed on {} by a local merge",
            &squash[..7.min(squash.len())],
            target_of(repo)
        );
        let merged = git
            .run(
                checkout,
                &[
                    "commit-tree",
                    &tree,
                    "-p",
                    &head,
                    "-p",
                    squash,
                    "-m",
                    &message,
                ],
            )
            .await?
            .trim()
            .to_owned();
        git.run(checkout, &["update-ref", &branch_ref, &merged, &head])
            .await?;
        self.inner
            .board
            .record_otaq_update_in(&ticket.id, &repo.repo.id, &head, &merged)
            .await?;
        tracing::info!(ticket = %ticket.key, repo = %repo.repo.name, "the landed squash recorded in the branch");
        Ok(())
    }

    /// After repos of a several-repo ticket landed (d0121): every repo whose fetch failed has its warning on the
    /// ticket and in History, each naming its repo; when every fetch worked, an earlier warning goes.
    async fn remote_warnings_after_merge(
        &self,
        ticket: &Ticket,
        merges: &[RepoMerge],
        failed: &[(usize, crate::git::FetchFailure)],
        actor: &Actor,
    ) -> Result<(), BoardError> {
        let board = &self.inner.board;
        if failed.is_empty() {
            if merges.iter().any(|m| m.request.sync_target) {
                board.clear_remote_warning(&ticket.id).await?;
            }
            return Ok(());
        }
        let warnings: Vec<RepoRemoteWarning> = failed
            .iter()
            .map(|(i, failure)| RepoRemoteWarning {
                repo: merges[*i].repo.repo.name.clone(),
                warning: crate::domain::RemoteWarning {
                    went_on: crate::domain::WentOn::Merged,
                    reason: failure.reason(),
                    remote: failure.remote.clone(),
                    branch: merges[*i].request.target.clone(),
                },
            })
            .collect();
        board
            .record_remote_warnings(&ticket.id, &warnings, actor)
            .await
    }
}

/// What the repos that landed now said: each repo's record, and each fetch that failed (by the repo's index).
struct LandedNow {
    repos: Vec<LandedRepo>,
    fetch_failed: Vec<(usize, crate::git::FetchFailure)>,
}

fn landed_repos(merges: &[RepoMerge], all: Vec<(usize, MergeOutcome)>) -> LandedNow {
    let mut out = LandedNow {
        repos: Vec::new(),
        fetch_failed: Vec::new(),
    };
    for (i, outcome) in all {
        let MergeOutcome::Merged {
            commit,
            fetch_failed,
            hook_changed,
            post_merge,
            ..
        } = outcome
        else {
            continue;
        };
        let m = &merges[i];
        if let Some(failure) = fetch_failed {
            out.fetch_failed.push((i, failure));
        }
        out.repos.push(LandedRepo {
            repo: m.repo.repo.name.clone(),
            target: m.request.target.clone(),
            commit,
            hook_changed,
            post_merge: post_merge.map(|p| *p),
        });
    }
    out
}

/// The outcome's every landed repo.
fn merged_repos(landed: &[LandedRepo]) -> Vec<MergedRepo> {
    landed
        .iter()
        .map(|l| MergedRepo {
            repo: l.repo.clone(),
            target: l.target.clone(),
            commit: l.commit.clone(),
        })
        .collect()
}

/// The merge's refusal when git couldn't say whether a repo changed: "Otaq couldn't read whether frontend changed,
/// so nothing was merged: <git's reason>".
fn cant_read_changes(repo: &str, why: &str) -> String {
    format!(
        "{} couldn\u{2019}t read whether {repo} changed, so nothing was merged: {why}",
        crate::naming::PRODUCT_NAME
    )
}

/// The branch a repo of the ticket merges into: the ticket's base there, else the repo's.
fn target_of(repo: &RoomRepo) -> String {
    repo.row
        .as_ref()
        .and_then(|r| r.base_branch.clone())
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| repo.repo.base_branch.clone())
}

/// The repo's work already landed: an earlier merge of the ticket landed it before another repo failed to.
fn is_landed(repo: &RoomRepo) -> bool {
    repo.row.as_ref().is_some_and(|r| r.landed)
}
