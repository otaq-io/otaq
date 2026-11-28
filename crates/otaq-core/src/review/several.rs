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

use super::{CheckFailure, LocalMergeOutcome, Merge, Review, merge_check, other};
use crate::board::BoardError;
use crate::board::conflicts::{Conflict, ConflictReason};
use crate::board::merge::LandedRepo;
use crate::board::tickets::Ticket;
use crate::domain::validation::partly_landed;
use crate::domain::{Actor, GitOperation};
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
        let landed_before: Vec<&RoomRepo> = room.repos.iter().filter(|r| is_landed(r)).collect();
        let mut pending: Vec<RoomRepo> = room
            .changed(&plain)
            .await
            .into_iter()
            .filter(|r| !is_landed(r))
            .filter(|r| only.is_none_or(|only| only.contains(&r.repo.id)))
            .cloned()
            .collect();
        if pending.is_empty() && landed_before.is_empty() && only.is_none() {
            // Nothing changed anywhere: merged as one repo merges an empty branch, in the first repo.
            pending.extend(room.repos.first().cloned());
        }
        let first_target = pending
            .first()
            .or(room.repos.first())
            .map(target_of)
            .unwrap_or_default();
        // The card and the Merging dialog say "preparing backend, frontend" until the targets move.
        let ids = pending.iter().map(|r| r.repo.id.clone()).collect();
        let running =
            board
                .git_steps()
                .begin_repos(ticket, GitOperation::Merge, &first_target, ids);
        let git = &plain.watched(running.watch());
        if let Some(first) = pending.first()
            && let Some(has) = git.missing_identity(Path::new(&first.repo.path)).await?
        {
            tracing::warn!(ticket = %ticket.key, "not merged: git has no name and email for commits");
            return Ok(LocalMergeOutcome::NeedsIdentity { has }.into());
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
            // Only the repos asked for (a home without a remote in a PR delivery, 134): they landed, and the ticket
            // goes on to its PRs.
            Ok(Ended::Landed(all)) if only.is_some() => {
                let first = all.iter().find_map(|(i, o)| match o {
                    MergeOutcome::Merged { commit, .. } => Some((*i, commit.clone())),
                    _ => None,
                });
                for (i, _) in &all {
                    tracing::info!(ticket = %ticket.key, repo = %merges[*i].repo.repo.name, "merged locally");
                }
                Ok(LocalMergeOutcome::Merged {
                    ticket: Box::new(board.ticket_by_id(&ticket.id).await?),
                    target: first
                        .as_ref()
                        .map(|(i, _)| merges[*i].request.target.clone())
                        .unwrap_or_default(),
                    commit: first.map(|(_, c)| c).unwrap_or_default(),
                    started: Vec::new(),
                    hook_changed: None,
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
            let why = match git.land(&m.request, prepared).await {
                Ok(outcome @ MergeOutcome::Merged { .. }) => {
                    if let MergeOutcome::Merged { commit, onto, .. } = &outcome {
                        board
                            .record_repo_landed(&ticket.id, &m.repo.repo.id, commit, onto)
                            .await
                            .map_err(|e| (Some(i), e))?;
                    }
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
        let mut landed: Vec<LandedRepo> = landed_before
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
        let mut fetch_failed = None;
        let mut first_request = None;
        for (i, outcome) in all {
            let MergeOutcome::Merged {
                commit,
                fetch_failed: failed,
                hook_changed,
                post_merge,
                ..
            } = outcome
            else {
                continue;
            };
            let m = &merges[i];
            first_request.get_or_insert(&m.request);
            if fetch_failed.is_none() {
                fetch_failed = failed;
            }
            landed.push(LandedRepo {
                repo: m.repo.repo.name.clone(),
                target: m.request.target.clone(),
                commit,
                hook_changed,
                post_merge: post_merge.map(|p| *p),
            });
        }
        // Its waiting children start below, from the fetched base, not in a pass the record sets off.
        let _landing = inner.scheduler.landing(&ticket.key);
        let merged = board
            .record_local_merge_repos(ticket, &landed, actor)
            .await?;
        if let Some(request) = first_request {
            self.remote_after_merge(&merged, request, fetch_failed, actor)
                .await?;
        }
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
        let first = landed.iter().find(|l| !l.commit.is_empty());
        Ok(LocalMergeOutcome::Merged {
            ticket: Box::new(merged),
            target: first.map(|l| l.target.clone()).unwrap_or_default(),
            commit: first.map(|l| l.commit.clone()).unwrap_or_default(),
            started,
            hook_changed: landed.iter().find_map(|l| l.hook_changed.clone()),
        }
        .into())
    }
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
