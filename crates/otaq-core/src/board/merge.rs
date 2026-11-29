//! The delivery's board side (GIT-03, EPC-03, FLW-15, FLW-17; d0015, d0038, d0059, d0108): where a ticket merges, the
//! squash message the confirmation proposes, the bookkeeping once it merged, and the delivery's mode and conflicts.
//! The delivery is a setting of the flow (`delivery:`), not a stage: a ticket being delivered stays in the flow's
//! last stage. The git work is [`crate::git::merge`]; the click is [`crate::review::Review::local_merge`], the
//! automatic delivery [`crate::review::delivery`].
//!
//! - **Click or automatic** ([`crate::flow::Delivery::is_automatic`]): the delivery does what the flow says. With
//!   `mode: automatic` the work is delivered with no click once the ticket passed its last stage, whatever happened
//!   to the checks before: a check the ticket skips by its choice (agent or human), or one the user moved it past
//!   (Move on anyway, Skip this check, Move to next stage or a drag past it), never turns it into a click. When a
//!   check didn't pass in its latest run (skipped, moved past, or none at all), the automatic delivery records
//!   "Delivered without all checks" ([`without_checks`]) for the card, Review and History.
//! - **Conflicts** (FLW-17, d0108 smaller rule 1): merging the target into the branch conflicted, in either mode. The ticket
//!   goes to the last Agent stage it runs, whose session fixes it with `restack` with no click ("Merge conflict ·
//!   fixing"); the conflicts count in a row and the third stops it there, turquoise ("Keeps conflicting with
//!   `main`"). A merge resets the count.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::stage_runs::StageRun;
use super::tickets::{EventKind, Ticket, record_event};
use super::{Board, BoardError, Refusal};
use crate::domain::{Actor, AutoMergeStop, Outcome, Place, Status, TicketKey};
use crate::flow::engine::{self, Move, RunResult};
use crate::flow::{Delivery, DeliveryMode, Flow, Stage};
use crate::git::{GitStep, RefusedHook};
use crate::store::tickets::set_state_since;
use crate::store::{new_id, now_ms};

/// Delivery conflicts in a row before the ticket stops for the user (d0108 smaller rule 1, as 0064 did).
pub const DELIVERY_CONFLICT_LIMIT: u32 = 3;

/// Whether the ticket reaches the delivery without all its checks: a check of the flow didn't pass in its latest run
/// (`runs`, oldest first): the ticket skipped it, the user moved it past it, or the flow has no check at all. An
/// automatic delivery then says "Delivered without all checks".
pub fn without_checks(flow: &Flow, runs: &[StageRun]) -> bool {
    let mut checks = checks_of(flow).peekable();
    checks.peek().is_none() || checks.any(|check| !passed_latest(runs, &check.id))
}

/// Whether the latest run of the check `stage` (`runs`, oldest first) passed: one the ticket skipped, the user moved
/// it past (Move on anyway, Skip this check, a drag past it), or that never ran didn't. A check that failed and then
/// passed did. The ticket sheet's flow path shows a check before where the ticket is as skipped when it didn't.
pub fn passed_latest(runs: &[StageRun], stage: &str) -> bool {
    latest_run(runs, stage) == Some(RunResult::Passed)
}

/// The flow's check stages, in order: all of them come before the delivery.
fn checks_of(flow: &Flow) -> impl Iterator<Item = &Stage> {
    flow.stages
        .iter()
        .filter(|s| s.is_agent_check() || s.is_human_check())
}

/// How the latest run of `stage` ended, if it ran and ended.
fn latest_run(runs: &[StageRun], stage: &str) -> Option<RunResult> {
    runs.iter()
        .rev()
        .find(|r| r.stage == stage)
        .and_then(|r| r.result)
}

/// A ticket's delivery as it stands now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryNow {
    /// The flow's last stage, which the ticket stays in while it is delivered.
    pub stage: Stage,
    /// What it delivers.
    pub delivery: Delivery,
    /// It delivers with no click ([`Delivery::is_automatic`]), as the flow says.
    pub automatic: bool,
    /// A check before it didn't pass ([`without_checks`]).
    pub without_checks: bool,
}

/// What runs a ticket's automatic Delivery once it entered its Delivery stage (the service sets it).
pub type ArrivedHook =
    Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// The automatic Delivery's side of board moves: every move that can put a ticket into its Delivery stage (a check's
/// pass, a submit, a human check's Pass) calls [`DeliveryLink::arrived`] afterwards. Cheap to clone.
#[derive(Clone, Default)]
pub struct DeliveryLink(Arc<OnceLock<ArrivedHook>>);

impl std::fmt::Debug for DeliveryLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeliveryLink")
    }
}

impl DeliveryLink {
    /// How an automatic Delivery runs (the service sets it once).
    pub fn set(&self, hook: ArrivedHook) {
        let _ = self.0.set(hook);
    }

    /// The ticket `ticket_id` may be ready to deliver: an automatic delivery runs now. Nothing happens for a ticket
    /// elsewhere, one waiting for the user's delivery click, or before the service set the hook.
    pub async fn arrived(&self, ticket_id: &str) {
        if let Some(hook) = self.0.get() {
            hook(ticket_id.to_owned()).await;
        }
    }
}

/// One repo a Local merge of a ticket with several landed ([`Board::record_local_merge_repos`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandedRepo {
    /// The repo's name: `frontend`.
    pub repo: String,
    pub target: String,
    pub commit: String,
    pub hook_changed: Option<crate::git::merge::HookChanges>,
    pub post_merge: Option<crate::git::merge::PostMergeHook>,
}

/// Every landed repo's hook changes as one (tuq 136): files named across repos (`frontend/src/Header.tsx`), each with
/// its repo's commits ([`crate::git::merge::HookChanges::across`]). `None` when no hook changed anything.
pub(crate) fn hooks_across(landed: &[LandedRepo]) -> Option<crate::git::merge::HookChanges> {
    crate::git::merge::HookChanges::across(
        landed
            .iter()
            .filter_map(|l| Some((l.repo.clone(), l.hook_changed.clone()?)))
            .collect(),
    )
}

/// Where a ticket's Local merge goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeTarget {
    /// The branch merged: `otaq/SHOP-18`.
    pub branch: String,
    /// The branch merged into: `main`. With several repos, every repo's said once ([`targets_line`]): "main", or
    /// "main in backend, develop in frontend".
    pub target: String,
}

/// Where one repo of a ticket merges ([`Board::merge_targets`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoMergeTarget {
    /// The repo's id and name (`frontend`).
    pub repo_id: String,
    pub repo: String,
    /// The user's checkout, where its branches are.
    pub path: String,
    /// The ticket's branch there: `otaq/SHOP-18`.
    pub branch: String,
    /// The branch it merges into there: `develop`.
    pub target: String,
}

/// One repo of a ticket with its branch, and whether the ticket's Local merge lands it ([`Board::landing`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoLanding {
    pub target: RepoMergeTarget,
    /// The merge lands this repo: the ticket changed it (commits beyond where it left the base, or uncommitted files)
    /// and it hasn't landed yet, or it landed and lands again (`again`). `Err` with git's reason when git couldn't say
    /// whether the ticket changed it.
    pub lands: Result<bool, String>,
    /// It landed already, was asked for again, and its branch moved past what landed: its new commits land too (a
    /// home without a remote reworked after Push to PR, tuq 134).
    pub again: bool,
}

impl RepoLanding {
    /// The merge lands it, as far as git could say.
    pub fn lands(&self) -> bool {
        self.lands == Ok(true)
    }
}

/// The commits one repo of a several-repo ticket has beyond its base ([`MergeProposal::repos`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoCommits {
    /// The repo's id and name (`frontend`).
    pub repo_id: String,
    pub repo: String,
    /// The branch it merges into: `develop`.
    pub target: String,
    pub commits: u32,
    /// Whether the ticket's Local merge lands this repo ([`Board::landing`]): it changed it and it hasn't landed yet.
    /// `None` when git couldn't say: the dialog says so rather than guess.
    #[serde(default)]
    pub lands: Option<bool>,
}

/// A landed repo's ticket branch moved past what landed ([`crate::repos::TicketRepo::landed_head`]): new commits that
/// haven't landed. A repo landed with no head recorded (before Otaq kept one) never counts as moved.
async fn moved_since_landed(
    git: &crate::git::Git,
    row: &crate::repos::TicketRepo,
) -> Result<bool, crate::git::GitError> {
    let (Some(landed), Some(branch)) = (row.landed_head.as_deref(), row.branch_name.as_deref())
    else {
        return Ok(false);
    };
    let head = git
        .resolve(Path::new(&row.path), &format!("refs/heads/{branch}"))
        .await?;
    Ok(head.is_some_and(|h| h != landed))
}

/// Where a several-repo ticket goes, said once: "main" when every repo goes into the same branch, else each repo's,
/// "main in backend, develop in frontend" (in the repos' order, repos with one target together: "main in backend and
/// shop, develop in frontend"). `repos` are (repo, target) pairs.
pub fn targets_line(repos: &[(&str, &str)]) -> String {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for (repo, target) in repos {
        match groups.iter_mut().find(|(t, _)| t == target) {
            Some((_, names)) => names.push(repo),
            None => groups.push((target, vec![repo])),
        }
    }
    match groups.as_slice() {
        [] => String::new(),
        [(target, _)] => (*target).to_owned(),
        _ => groups
            .iter()
            .map(|(target, names)| format!("{target} in {}", and_list(names)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// "backend", "backend and shop", "backend, shop and web".
pub fn and_list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the Local merge confirmation shows before the click: the target and an editable squash message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeProposal {
    pub key: TicketKey,
    pub target: String,
    /// "SHOP-18: Checkout API" and the agent's summary.
    pub message: String,
    /// The commits on the ticket's branch beyond its base ([`Board::commits_beyond_base`]): with none, the Approve
    /// menu leads with "Done, nothing to merge". A several-repo ticket's are every repo's together.
    #[serde(default)]
    pub commits: u32,
    /// A several-repo ticket's commits per repo, each with its target, in the room's order; empty for one repo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<RepoCommits>,
    /// The delivery's agent that wrote `message` while the ticket waited in Review ("Prepared by Strong…").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared_by: Option<String>,
    /// The delivery's agent still writing it: `message` is the plain one until it arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writing: Option<String>,
    /// The agent still writing it waits for permission: its session, whose terminal answers the prompt (the service
    /// fills it in; the ticket in Review stays calm meanwhile).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks_in: Option<String>,
    /// The user's own edit of `message`, kept on the ticket until it lands or the user chooses Use the proposed
    /// message: Approve & merge shows it instead of `message`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited: Option<String>,
}

impl Board {
    /// Where the ticket merges: into its base branch. A several-repo ticket's every repo the merge lands
    /// ([`Self::merge_targets`]), said once ([`targets_line`]); empty when none lands (nothing to merge) or git couldn't
    /// say which do.
    pub async fn merge_target(&self, ticket: &Ticket) -> Result<MergeTarget, BoardError> {
        if ticket.repos.len() > 1 {
            let all = self.landing(ticket, None).await?;
            let Some(first) = all.first() else {
                return Err(BoardError::refused(
                    Refusal::NoBranch,
                    format!("{} has no branch to merge", ticket.key),
                ));
            };
            let pairs: Vec<(&str, &str)> = all
                .iter()
                .filter(|l| l.lands())
                .map(|l| (l.target.repo.as_str(), l.target.target.as_str()))
                .collect();
            return Ok(MergeTarget {
                branch: first.target.branch.clone(),
                target: targets_line(&pairs),
            });
        }
        let branch = ticket.branch().map(str::to_owned).ok_or_else(|| {
            BoardError::refused(
                Refusal::NoBranch,
                format!("{} has no branch to merge", ticket.key),
            )
        })?;
        Ok(MergeTarget {
            branch,
            target: ticket.base().branch().to_owned(),
        })
    }

    /// Where the ticket merges in each repo its Local merge lands ([`Self::landing`]), in the room's order: each repo's
    /// own base (the ticket's there, else the repo's). A repo git couldn't read isn't among them.
    pub async fn merge_targets(&self, ticket: &Ticket) -> Result<Vec<RepoMergeTarget>, BoardError> {
        Ok(self
            .landing(ticket, None)
            .await?
            .into_iter()
            .filter(RepoLanding::lands)
            .map(|l| l.target)
            .collect())
    }

    /// Every repo of the ticket that has its branch, in the room's order, with where it merges there, changed or not.
    async fn branch_targets(&self, ticket: &Ticket) -> Result<Vec<RepoMergeTarget>, BoardError> {
        let rows = crate::repos::tickets::of_ticket(self.store().pool(), &ticket.id).await?;
        let project = self.project(ticket.key.project.as_str()).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let branch = row.branch_name.clone()?;
                let target = row
                    .base_branch
                    .clone()
                    .filter(|b| !b.is_empty())
                    .or_else(|| {
                        project
                            .repos
                            .iter()
                            .find(|r| r.id == row.repo_id)
                            .map(|r| r.base_branch.clone())
                    })
                    .unwrap_or_default();
                Some(RepoMergeTarget {
                    repo_id: row.repo_id,
                    repo: row.name,
                    path: row.path,
                    branch,
                    target,
                })
            })
            .collect())
    }

    /// **The repos a ticket's Local merge lands** (tuq 136), read from git each time, never stored (123): every repo
    /// with its branch, in the room's order, each marked whether it lands. A repo lands when the ticket changed it
    /// (commits beyond where it left the base, or uncommitted files in its worktree) and it hasn't landed yet. A repo
    /// landed already lands again only when `only` asks for it and its branch moved past what landed (the Retry of a
    /// home without a remote reworked after Push to PR, 134). With `only`, a repo not in it never lands.
    ///
    /// The merge itself ([`crate::review::Review::local_merge`]) and everything that names where it goes read this
    /// one function: the dialog's title and lead, the Approve menu, the Merging steps and the message writer's prompt
    /// ([`Self::merge_target`], [`Self::merge_targets`], [`MergeProposal::repos`]), so they can't disagree.
    pub async fn landing(
        &self,
        ticket: &Ticket,
        only: Option<&[String]>,
    ) -> Result<Vec<RepoLanding>, BoardError> {
        let targets = self.branch_targets(ticket).await?;
        let rows = crate::repos::tickets::of_ticket(self.store().pool(), &ticket.id).await?;
        let git = match self.project_git(ticket.key.project.as_str()).await {
            Ok(git) => Ok(git),
            Err(e) => {
                tracing::warn!(ticket = %ticket.key, error = %e, "can't read which repos the ticket changed");
                Err(e.to_string())
            }
        };
        let mut out = Vec::new();
        for target in targets {
            let Some(row) = rows.iter().find(|r| r.repo_id == target.repo_id) else {
                continue;
            };
            let asked = only.is_none_or(|only| only.contains(&row.repo_id));
            let (lands, again) = match &git {
                Err(why) => (Err(why.clone()), false),
                Ok(git) => {
                    let again = match row.landed && only.is_some() && asked {
                        true => moved_since_landed(git, row).await,
                        false => Ok(false),
                    };
                    let nested = crate::repos::tickets::nested_in(row, &rows);
                    let (changed, again) = match again {
                        Ok(again) => (
                            crate::repos::tickets::row_changed_read(git, row, &nested).await,
                            again,
                        ),
                        Err(e) => (Err(e), false),
                    };
                    match changed {
                        Ok(changed) => (Ok(changed && asked && (!row.landed || again)), again),
                        Err(e) => {
                            tracing::warn!(ticket = %ticket.key, repo = %row.name, error = %e, "can't read whether the ticket changed the repo");
                            (Err(e.to_string()), again)
                        }
                    }
                }
            };
            out.push(RepoLanding {
                target,
                lands,
                again,
            });
        }
        Ok(out)
    }

    /// The proposed squash message: "SHOP-18: Checkout API", then the agent's summary.
    pub async fn merge_proposal(&self, key: &str) -> Result<MergeProposal, BoardError> {
        let ticket = self.ticket(key).await?;
        let target = self.merge_target(&ticket).await?;
        let prepared = self.delivery_message(&ticket.id).await?;
        let mut message = format!("{}: {}", ticket.key, ticket.title);
        if let Some(body) = self.review_summary(&ticket.id).await? {
            message.push_str("\n\n");
            message.push_str(body.trim());
        }
        // The delivery's agent's message once it wrote it, else the plain one while it writes (or with no agent).
        let (prepared_by, writing) = match prepared {
            Some(m) if m.is_ready() => {
                message = m.squash();
                (Some(m.agent), None)
            }
            Some(m) => (None, Some(m.agent)),
            None => (None, None),
        };
        let repos = match ticket.repos.len() {
            0 | 1 => Vec::new(),
            _ => {
                // Each repo marked whether the merge lands it, from the merge's own reading.
                let landing = self.landing(&ticket, None).await?;
                let mut repos = self.commits_per_repo(&ticket).await?;
                for r in &mut repos {
                    r.lands = match landing.iter().find(|l| l.target.repo_id == r.repo_id) {
                        Some(l) => l.lands.clone().ok(),
                        // No branch there: nothing of the ticket's to land.
                        None => Some(false),
                    };
                }
                repos
            }
        };
        let commits = match repos.is_empty() {
            true => self.commits_beyond_base(&ticket).await?,
            false => repos.iter().map(|r| r.commits).sum(),
        };
        let edited = self.edited_message(&ticket.id).await?.merge;
        Ok(MergeProposal {
            key: ticket.key,
            target: target.target,
            message,
            commits,
            repos,
            prepared_by,
            writing,
            asks_in: None,
            edited,
        })
    }

    /// The commits on the ticket's branch beyond its base: in its worktree, else on the branch; none without either.
    /// A several-repo ticket's are every repo's together ([`Self::commits_per_repo`], which a one-repo ticket's one
    /// repo goes through too).
    pub async fn commits_beyond_base(&self, ticket: &Ticket) -> Result<u32, BoardError> {
        Ok(self
            .commits_per_repo(ticket)
            .await?
            .iter()
            .map(|r| r.commits)
            .sum())
    }

    /// A ticket's commits beyond its base in each repo (a one-repo ticket's one), in the room's order: in the repo's worktree, else
    /// on its branch in the user's checkout, from where its base is now ([`Self::current_base_sha_in`]); a repo with
    /// neither, or not started, has none.
    pub async fn commits_per_repo(&self, ticket: &Ticket) -> Result<Vec<RepoCommits>, BoardError> {
        let git = self.git()?;
        let targets = self.branch_targets(ticket).await?;
        let rows = crate::repos::tickets::of_ticket(self.store().pool(), &ticket.id).await?;
        let mut out = Vec::new();
        for work in &ticket.repos {
            let Some(row) = rows.iter().find(|r| r.repo_id == work.repo) else {
                continue;
            };
            let target = targets
                .iter()
                .find(|t| t.repo_id == work.repo)
                .map(|t| t.target.clone())
                .unwrap_or_else(|| work.base.branch().to_owned());
            let base = self.current_base_sha_in(ticket, work, &row.path).await?;
            let at = match (&work.worktree, &work.branch) {
                (Some(worktree), _) if Path::new(worktree).is_dir() => {
                    Some((worktree.clone(), "HEAD".to_owned()))
                }
                (_, Some(branch)) => Some((row.path.clone(), format!("refs/heads/{branch}"))),
                _ => None,
            };
            let commits = match (base, at) {
                (Some(base), Some((cwd, head))) => git
                    .run(
                        Path::new(&cwd),
                        &["rev-list", "--count", &format!("{base}..{head}")],
                    )
                    .await
                    .map(|n| n.trim().parse().unwrap_or(0))
                    .unwrap_or(0),
                _ => 0,
            };
            out.push(RepoCommits {
                repo_id: work.repo.clone(),
                repo: work.name.clone(),
                target,
                commits,
                lands: None,
            });
        }
        Ok(out)
    }

    /// After a Local merge: Done · Merged with the squash commit, and the review action recorded. `onto` is the
    /// target's commit merged into the branch: the ticket's diff stays its own changes. `hook_changed`: a hook changed
    /// the commit's files, which History's Merged row says, with Show changes. `post_merge`: the user's post-merge
    /// hook ran in their folder as the target moved, its own History line after the Merged one.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_local_merge(
        &self,
        ticket: &Ticket,
        target: &str,
        commit: &str,
        onto: &str,
        hook_changed: Option<&crate::git::merge::HookChanges>,
        post_merge: Option<&crate::git::merge::PostMergeHook>,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let now = now_ms();
        let mut tx = self.begin_merged(ticket, actor, now).await?;
        if let Some(repo) = ticket.one_repo() {
            crate::repos::tickets::set_landed(&mut *tx, &ticket.id, &repo.repo, true, Some(commit))
                .await?;
            crate::repos::tickets::set(
                &mut *tx,
                &ticket.id,
                &repo.repo,
                crate::repos::tickets::Field::BaseSha,
                Some(onto),
            )
            .await?;
        }
        let mut payload = json!({ "from": ticket.status, "target": target, "commit": commit });
        if let Some(changes) = hook_changed {
            payload["hook_changed"] = json!(changes);
        }
        record_event(&mut tx, &ticket.id, EventKind::Merged, actor, payload).await?;
        if let Some(hook) = post_merge {
            let payload = json!({ "target": target, "hook": hook });
            record_event(
                &mut tx,
                &ticket.id,
                EventKind::PostMergeHook,
                actor,
                payload,
            )
            .await?;
        }
        tx.commit().await?;
        tracing::info!(key = %ticket.key, target, commit, "merged locally");
        self.ticket_by_id(&ticket.id).await
    }

    /// One repo of a ticket with several landed (tuq 136): its row records the squash commit and `onto`, at once, so
    /// a later repo's failure to land keeps it landed and Retry leaves it out.
    pub(crate) async fn record_repo_landed(
        &self,
        ticket_id: &str,
        repo_id: &str,
        commit: &str,
        onto: &str,
        head: Option<&str>,
    ) -> Result<(), BoardError> {
        let mut tx = self.store.begin_write().await?;
        crate::repos::tickets::set_landed(&mut *tx, ticket_id, repo_id, true, Some(commit)).await?;
        crate::repos::tickets::set_landed_head(&mut *tx, ticket_id, repo_id, head).await?;
        crate::repos::tickets::set(
            &mut *tx,
            ticket_id,
            repo_id,
            crate::repos::tickets::Field::BaseSha,
            Some(onto),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// After every changed repo of a ticket with several landed ([`Self::record_repo_landed`] each): Done · Merged,
    /// as [`Self::record_local_merge`] records one repo. History's Merged row names every repo's target and commit in
    /// `repos` (no `target` or `commit` of its own: each repo has one); each post-merge hook that ran gets its own
    /// line, naming its repo.
    pub(crate) async fn record_local_merge_repos(
        &self,
        ticket: &Ticket,
        landed: &[LandedRepo],
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let now = now_ms();
        let mut tx = self.begin_merged(ticket, actor, now).await?;
        let mut payload = json!({
            "from": ticket.status,
            "repos": landed
                .iter()
                .map(|l| json!({ "repo": l.repo, "target": l.target, "commit": l.commit }))
                .collect::<Vec<_>>(),
        });
        if let Some(changes) = hooks_across(landed) {
            payload["hook_changed"] = json!(changes);
        }
        record_event(&mut tx, &ticket.id, EventKind::Merged, actor, payload).await?;
        for l in landed {
            if let Some(hook) = &l.post_merge {
                let payload = json!({ "target": l.target, "repo": l.repo, "hook": hook });
                record_event(
                    &mut tx,
                    &ticket.id,
                    EventKind::PostMergeHook,
                    actor,
                    payload,
                )
                .await?;
            }
        }
        tx.commit().await?;
        tracing::info!(key = %ticket.key, repos = landed.len(), "merged locally in every changed repo");
        self.ticket_by_id(&ticket.id).await
    }

    /// A home without a remote landed locally in a PR delivery (tuq 134, [`EventKind::MergedLocally`]): a History line
    /// per repo, as a local merge records its Merged row, and each post-merge hook's own line after it. The ticket
    /// stays with its PRs. `again` are the ids of repos that had landed before and landed new commits now.
    pub(crate) async fn record_merged_locally(
        &self,
        ticket: &Ticket,
        landed: &[LandedRepo],
        again: &[String],
        actor: &Actor,
    ) -> Result<(), BoardError> {
        let rows = crate::repos::tickets::of_ticket(self.store.pool(), &ticket.id).await?;
        let mut tx = self.store.begin_write().await?;
        for l in landed {
            let repeated = rows
                .iter()
                .any(|r| r.name == l.repo && again.contains(&r.repo_id));
            let mut payload = json!({ "repo": l.repo, "target": l.target, "commit": l.commit });
            if repeated {
                payload["again"] = json!(true);
            }
            if let Some(changes) = hooks_across(std::slice::from_ref(l)) {
                payload["hook_changed"] = json!(changes);
            }
            record_event(
                &mut tx,
                &ticket.id,
                EventKind::MergedLocally,
                actor,
                payload,
            )
            .await?;
            if let Some(hook) = &l.post_merge {
                let payload = json!({ "target": l.target, "repo": l.repo, "hook": hook });
                record_event(
                    &mut tx,
                    &ticket.id,
                    EventKind::PostMergeHook,
                    actor,
                    payload,
                )
                .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// The part of a Local merge's record every merge shares: the ticket Done · Merged (its move out of the Delivery,
    /// the review action, the kept message forgotten), in a transaction left open for the repos' rows and History.
    async fn begin_merged(
        &self,
        ticket: &Ticket,
        actor: &Actor,
        now: i64,
    ) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, BoardError> {
        let to = Status::Merged;
        let round = self.current_round(&ticket.id).await?;
        // The Delivery finished (STG-06): from the human check whose Pass offered it, or from the Delivery stage.
        let moved = self
            .moved(ticket, ticket.status, Move::Delivered)
            .await
            .ok();
        let mut tx = self.store.begin_write().await?;
        if let Some(moved) = &moved {
            moved.record(&mut tx, &ticket.id, None).await?;
        }
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = NULL, state = ?, outcome = 'merged', sent_back_at = NULL, resume_skill = NULL, conflicts_with = NULL,
                                conflict_files = NULL, conflict_reason = NULL, auto_merge_conflicts = 0,
                                auto_merge_stop = NULL, hook_refusal = NULL, signal_text = NULL, signal_since = NULL,
                                wakeup_at = NULL, merge_check_due = FALSE, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(to.as_str())
        .bind(actor.to_string())
        .bind(now)
        .bind(to.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO reviews (id, ticket_id, round, action, at) VALUES (?, ?, ?, 'approve_local', ?)",
        )
        .bind(new_id())
        .bind(&ticket.id)
        .bind(i64::from(round))
        .bind(now)
        .execute(&mut *tx)
        .await?;
        // It landed: the user's kept edit of its message goes with it.
        sqlx::query(crate::pr::message::FORGET_EDITED)
            .bind(&ticket.id)
            .execute(&mut *tx)
            .await?;
        Ok(tx)
    }

    /// The rare partial landing of a ticket with several repos (tuq 136): some repos landed, `message` says which
    /// didn't and why. The ticket stays where it was with Needs you; Retry (Approve & merge again) prepares and lands
    /// only the repos not landed yet.
    pub(crate) async fn merge_partly_landed(
        &self,
        ticket_id: &str,
        message: &str,
    ) -> Result<(), BoardError> {
        self.stop_in_place(ticket_id, AutoMergeStop::PartlyLanded, message, None)
            .await
    }

    /// The user finished the ticket without a merge: Done with [`Outcome::DoneWithoutMerge`], which is
    /// [`Status::Merged`] (tickets waiting on it start) with no merge commit, and the review action recorded, as
    /// [`Self::record_local_merge`] does. `nothing_to_merge` is set when the branch had nothing beyond its base
    /// (empty, or a reason): the card then reads "Done · nothing to merge".
    pub async fn record_done_without_merge(
        &self,
        ticket: &Ticket,
        nothing_to_merge: Option<&str>,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let now = now_ms();
        let to = Status::Merged;
        let outcome = Outcome::DoneWithoutMerge;
        let round = self.current_round(&ticket.id).await?;
        // The Delivery finished (STG-06), as a merge would have: from the human check that offered it, or from the
        // Delivery stage.
        let moved = self
            .moved(ticket, ticket.status, Move::Delivered)
            .await
            .ok();
        let mut tx = self.store.begin_write().await?;
        if let Some(moved) = &moved {
            moved.record(&mut tx, &ticket.id, None).await?;
        }
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = NULL, state = ?, outcome = ?, nothing_to_merge = ?,
                                sent_back_at = NULL, resume_skill = NULL, conflicts_with = NULL,
                                conflict_files = NULL, conflict_reason = NULL, auto_merge_conflicts = 0,
                                auto_merge_stop = NULL, hook_refusal = NULL, signal_text = NULL, signal_since = NULL,
                                wakeup_at = NULL, merge_check_due = FALSE, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(to.as_str())
        .bind(outcome.as_str())
        .bind(nothing_to_merge)
        .bind(actor.to_string())
        .bind(now)
        .bind(to.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        for repo in &ticket.repos {
            crate::repos::tickets::set_landed(&mut *tx, &ticket.id, &repo.repo, false, None)
                .await?;
        }
        sqlx::query(
            "INSERT INTO reviews (id, ticket_id, round, action, at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(&ticket.id)
        .bind(i64::from(round))
        .bind(outcome.as_str())
        .bind(now)
        .execute(&mut *tx)
        .await?;
        // It finished: the user's kept edit of its message goes with it.
        sqlx::query(crate::pr::message::FORGET_EDITED)
            .bind(&ticket.id)
            .execute(&mut *tx)
            .await?;
        let mut payload = json!({ "from": ticket.status });
        if let Some(reason) = nothing_to_merge {
            payload["nothing_to_merge"] = json!(true);
            if !reason.is_empty() {
                payload["reason"] = json!(reason);
            }
        }
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::DoneWithoutMerge,
            actor,
            payload,
        )
        .await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, "done without a merge");
        self.ticket_by_id(&ticket.id).await
    }
}

impl Board {
    /// The ticket's delivery now: the last stage it waits in, what it delivers, and whether it runs with no click.
    /// `None` only for a flow with no stages.
    pub async fn delivery_now(&self, ticket: &Ticket) -> Result<Option<DeliveryNow>, BoardError> {
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        let Some(stage) = flow.last_stage().cloned() else {
            return Ok(None);
        };
        let runs = self.stage_runs(&ticket.key.to_string()).await?;
        Ok(Some(DeliveryNow {
            automatic: flow.delivery.is_automatic(),
            without_checks: without_checks(&flow, &runs),
            stage,
            delivery: flow.delivery.clone(),
        }))
    }

    /// Whose session writes and opens the ticket's PR (d0108 second gap review rule 6, UX-69): the last Agent stage's
    /// (an agent session, which has the context) when the delivery runs as that stage does, else a delivery session
    /// on the delivery's own model. A flow that can't be read keeps the ticket's agent session.
    pub async fn delivery_session_kind(&self, ticket: &Ticket) -> crate::session::SessionKind {
        use crate::session::SessionKind;
        match self.delivery_agent_is_devs(ticket).await {
            Ok(false) => SessionKind::Delivery,
            Ok(true) => SessionKind::Agent,
            Err(e) => {
                tracing::warn!(key = %ticket.key, error = %e, "can't tell the Delivery's agent: the ticket's agent");
                SessionKind::Agent
            }
        }
    }

    /// Who writes the delivery's message in `project` (its key), as a delivery message names it: the tool its model
    /// runs on ("Claude Code"; the model as written while no default model is set). `None` when the delivery names
    /// no model (a Local merge with Otaq's plain message).
    pub async fn delivery_writer(&self, project: &str) -> Result<Option<String>, BoardError> {
        let flow = self.effective_flow(project).await?;
        let Some(model) = flow.delivery.who.model.clone() else {
            return Ok(None);
        };
        let default = self.store().default_model().await?;
        let on = crate::agents::AgentModel::parse(&model)
            .ok()
            .and_then(|m| m.on(default.as_ref()));
        Ok(Some(
            on.map_or(model, |on| on.tool.display_name().to_owned()),
        ))
    }

    /// Whether the delivery runs as the ticket's last Agent stage does (UX-69): it names no model of its own, or its
    /// model and effort are that stage's and it has no instructions of its own.
    async fn delivery_agent_is_devs(&self, ticket: &Ticket) -> Result<bool, BoardError> {
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        let skips = self.ticket_skips(ticket, &flow).await?;
        let Some(dev) = engine::back_from_delivery(&flow, &skips) else {
            return Ok(false);
        };
        Ok(same_as_stage(&flow.delivery.who, &dev.who))
    }

    /// An automatic Delivery merged the ticket (AMG-02, FLW-15): "Merged automatically" (and "Delivered without
    /// checks" when a check before it didn't pass), the conflict count back at 0, a History line.
    pub(crate) async fn record_delivered_automatically(
        &self,
        ticket_id: &str,
        target: &str,
        without_checks: bool,
    ) -> Result<(), BoardError> {
        let mut tx = self.store.begin_write().await?;
        sqlx::query(
            "UPDATE tickets SET merged_automatically = TRUE, delivered_without_checks = ?, auto_merge_conflicts = 0,
                                auto_merge_stop = NULL
             WHERE id = ?",
        )
        .bind(without_checks)
        .bind(ticket_id)
        .execute(&mut *tx)
        .await?;
        record_event(
            &mut tx,
            ticket_id,
            EventKind::MergedAutomatically,
            &Actor::current_user(),
            json!({ "target": target, "without_checks": without_checks }),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// A Delivery's conflict went to the agent (FLW-17): "Merge conflict · fixing", one more in a row.
    pub(crate) async fn count_delivery_conflict(&self, ticket_id: &str) -> Result<(), BoardError> {
        let now = now_ms();
        let to = Status::MergeConflictFixing;
        sqlx::query(concat!(
            "UPDATE tickets SET auto_merge_conflicts = auto_merge_conflicts + 1,
                                state = CASE WHEN state = ? THEN ? ELSE state END, updated_at = ?, ",
            "state_since = CASE WHEN state = ? THEN ? ELSE state_since END",
            " WHERE id = ?"
        ))
        .bind(Status::Working.as_str())
        .bind(to.as_str())
        .bind(now)
        .bind(Status::Working.as_str())
        .bind(now)
        .bind(ticket_id)
        .execute(self.store.pool())
        .await?;
        Ok(())
    }

    /// The Delivery stopped (FLW-17; AMG-03, AMG-04): turquoise with the reason as its text, in the Agent stage whose
    /// session would fix it (d0108 second gap review rule 12). `conflicted` counts this conflict.
    pub(crate) async fn delivery_stopped(
        &self,
        ticket_id: &str,
        stop: AutoMergeStop,
        message: &str,
        conflicted: bool,
    ) -> Result<(), BoardError> {
        self.stop_delivery(ticket_id, stop, message, conflicted)
            .await
    }

    /// A project's git hook refused a step of Approve & merge, the user's click or the automatic delivery alike: the
    /// ticket stays where it was ([`Self::stop_in_place`]), with "pre-commit hook refused the merge" as its text, the
    /// hook's whole output kept on the ticket for its sheet, and History's line holding that output. The way on is to
    /// edit the message and merge again (Approve & merge opens on the user's kept edit).
    pub(crate) async fn merge_refused_by_hook(
        &self,
        ticket_id: &str,
        refusal: &crate::git::HookRefusal,
    ) -> Result<RefusedHook, BoardError> {
        // Watched, git says the step; else the squash commit, where a refusal most often comes.
        let refused = RefusedHook::of(refusal, GitStep::Commit, "the merge");
        self.stop_in_place(
            ticket_id,
            AutoMergeStop::HookRefused,
            &refused.line(),
            Some(&refused),
        )
        .await?;
        tracing::warn!(ticket = ticket_id, hook = %refused.name, step = ?refused.step, "a hook refused the merge");
        Ok(refused)
    }

    /// [`Self::merge_refused_by_hook`] in one repo of a ticket with several (tuq 136): "pre-commit hook refused
    /// frontend's merge". Nothing landed in any repo.
    pub(crate) async fn merge_refused_by_hook_in(
        &self,
        ticket_id: &str,
        repo: &str,
        refusal: &crate::git::HookRefusal,
    ) -> Result<RefusedHook, BoardError> {
        let refused = RefusedHook::of(refusal, GitStep::Commit, format!("{repo}\u{2019}s merge"));
        self.stop_in_place(
            ticket_id,
            AutoMergeStop::HookRefused,
            &refused.line(),
            Some(&refused),
        )
        .await?;
        tracing::warn!(ticket = ticket_id, repo, hook = %refused.name, step = ?refused.step, "a hook refused the merge");
        Ok(refused)
    }

    /// The project's commit-msg hook refused a message the PR's commits were to get (the user's Approve & open PR, or
    /// the automatic delivery's): nothing was rewritten or pushed. The ticket stays where it was, as after a refused
    /// merge, with "commit-msg hook refused the PR" as its text and `refused` (the hook's output and the message) kept
    /// on the ticket and in History. The way on is to fix the message and open the PR again, on the user's kept edits.
    pub(crate) async fn pr_refused_by_hook(
        &self,
        ticket_id: &str,
        refused: &RefusedHook,
    ) -> Result<(), BoardError> {
        self.stop_in_place(
            ticket_id,
            AutoMergeStop::HookRefused,
            &refused.line(),
            Some(refused),
        )
        .await?;
        tracing::warn!(ticket = ticket_id, hook = %refused.name, "a hook refused the PR's commit messages");
        Ok(())
    }

    /// The delivery's agent reported its push or PR done but the remote doesn't have the branch where it should: the
    /// ticket waits where the Delivery started ([`Self::stop_in_place`]), with `message` (what the remote has) as its
    /// text. The way on is to push again (Push to PR).
    pub(crate) async fn push_not_landed(
        &self,
        ticket: &Ticket,
        message: &str,
        actor: &Actor,
    ) -> Result<(), BoardError> {
        // Reported again on an open PR, the ticket goes back to where its Delivery is offered first.
        if !matches!(ticket.status, Status::WaitingForYou | Status::ToDeliver) {
            self.to_delivery(ticket, actor).await?;
        }
        self.stop_in_place(&ticket.id, AutoMergeStop::PushNotLanded, message, None)
            .await
    }

    /// A Delivery stop that keeps the ticket where it is ([`AutoMergeStop::keeps_place`]): a hook's refusal or a push
    /// that didn't land. Its stage and status stay (the user's check, or To deliver); the stop, its text and the
    /// hook's refusal, if one, are kept on the ticket, which shows Needs you, and History's line is the refusal's or
    /// the stop's. The three share this one shape. A move on clears it, and so does the retry that goes through.
    async fn stop_in_place(
        &self,
        ticket_id: &str,
        stop: AutoMergeStop,
        message: &str,
        refused: Option<&RefusedHook>,
    ) -> Result<(), BoardError> {
        debug_assert!(stop.keeps_place());
        let now = now_ms();
        let mut tx = self.store.begin_write().await?;
        sqlx::query(
            "UPDATE tickets SET auto_merge_stop = ?, signal_text = ?, signal_since = ?, hook_refusal = ?,
                                updated_at = ?
             WHERE id = ?",
        )
        .bind(stop.as_str())
        .bind(message)
        .bind(now)
        .bind(refused.map(|r| serde_json::to_string(r).expect("serializable")))
        .bind(now)
        .bind(ticket_id)
        .execute(&mut *tx)
        .await?;
        record_stop(&mut tx, ticket_id, stop, message, refused).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Clears a stop that kept the ticket where it was ([`Self::stop_in_place`]): its retry goes through now (every
    /// PR message passed, the push goes again). Nothing for a ticket without one.
    pub(crate) async fn clear_stop_in_place(&self, ticket: &Ticket) -> Result<(), BoardError> {
        if ticket.stopped_in_place().is_none() {
            return Ok(());
        }
        sqlx::query(
            "UPDATE tickets SET auto_merge_stop = NULL, hook_refusal = NULL, signal_text = NULL,
                                signal_since = NULL, updated_at = ?
             WHERE id = ?",
        )
        .bind(now_ms())
        .bind(&ticket.id)
        .execute(self.store.pool())
        .await?;
        Ok(())
    }

    /// [`Self::delivery_stopped`]: turquoise in the Agent stage whose session would fix it.
    async fn stop_delivery(
        &self,
        ticket_id: &str,
        stop: AutoMergeStop,
        message: &str,
        conflicted: bool,
    ) -> Result<(), BoardError> {
        let now = now_ms();
        let to = Status::DeliveryStopped;
        let ticket = self.ticket_by_id(ticket_id).await?;
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        let stage = match ticket.place.stage() {
            Some(id) if ticket.status.at_work() => Some(id.to_owned()),
            _ => engine::back_for_conflict(&flow, &ticket.place, ticket.status, &[])
                .map(|s| s.id.clone()),
        };
        let mut tx = self.store.begin_write().await?;
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = ?, state = ?, auto_merge_stop = ?, signal_text = ?, signal_since = ?,
                                auto_merge_conflicts = auto_merge_conflicts + ?, hook_refusal = NULL, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(stage)
        .bind(to.as_str())
        .bind(stop.as_str())
        .bind(message)
        .bind(now)
        .bind(i64::from(conflicted))
        .bind(now)
        .bind(to.as_str())
        .bind(now)
        .bind(ticket_id)
        .execute(&mut *tx)
        .await?;
        record_stop(&mut tx, ticket_id, stop, message, None).await?;
        tx.commit().await?;
        Ok(())
    }

    /// A delivery's conflict, or its failed Merge check (d0120), goes back to an Agent stage (FLW-17,
    /// [`engine::back_for_conflict`]):
    /// Working there (its live session gets `restack`), or Queued before it with the skill still to run. The conflict
    /// stays on the ticket until the agent moves on again. A failed check's comment (`hand_over`, with the output as
    /// its report) is posted first, in the same change (CMT-05).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn record_conflict_fix(
        &self,
        ticket: &Ticket,
        target: &str,
        repo: Option<&str>,
        hand_over: Option<&super::hand_over::HandOver>,
        to: Status,
        resume_skill: Option<&str>,
        actor: &Actor,
    ) -> Result<(), BoardError> {
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        let skips = self.ticket_skips(ticket, &flow).await?;
        let stage = engine::back_for_conflict(&flow, &ticket.place, ticket.status, &skips)
            .map(|s| s.id.clone());
        let stage = match to.is_queued() {
            true => stage.and_then(|id| super::send_back::waits_before(&flow, &id)),
            false => stage,
        };
        let mut tx = self.store.begin_write().await?;
        if let Some(hand_over) = hand_over {
            hand_over.post(&mut tx, &ticket.id, actor).await?;
        }
        super::send_back::return_to_dev(
            &mut tx,
            ticket,
            to,
            stage.as_deref(),
            resume_skill,
            super::wait::Cause::Flow,
            actor,
        )
        .await?;
        // A failed Merge check comes with its comment; with several repos, the repo is named (tuq 137).
        let mut payload = json!({ "target": target, "to": to });
        if hand_over.is_some() {
            payload["check"] = json!(true);
        }
        if let Some(repo) = repo {
            payload["repo"] = json!(repo);
        }
        record_event(&mut tx, &ticket.id, EventKind::SentToFix, actor, payload).await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, target, %to, "conflict sent to the agent to fix");
        Ok(())
    }

    /// From a stopped delivery (Retry merge, Move to Review): back to where the delivery is offered, the flow's last
    /// stage. A check by you there with a click delivery waits for its Approve (the default flow's Review, Approve
    /// ▾); otherwise the ticket waits To deliver. The stop and its count clear. Returns where it went.
    pub(crate) async fn back_to_delivery(
        &self,
        ticket: &Ticket,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        if ticket.status != Status::DeliveryStopped {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; only a stopped Delivery goes back to it",
                    ticket.key,
                    ticket.status.label()
                ),
            ));
        }
        self.to_delivery(ticket, actor).await
    }

    /// Back to where the Delivery is offered ([`Self::back_to_delivery`]), from wherever the ticket is.
    pub(crate) async fn to_delivery(
        &self,
        ticket: &Ticket,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let now_delivery = self
            .delivery_now(ticket)
            .await?
            .ok_or_else(|| BoardError::refused(Refusal::MoveRefused, "The flow has no stages"))?;
        // The last stage either way: waiting for the Approve when it is a check by you and the delivery waits for a
        // click, else To deliver.
        let last = &now_delivery.stage;
        let to = match last.is_human_check() && now_delivery.delivery.mode == DeliveryMode::Click {
            true => Status::WaitingForYou,
            false => Status::ToDeliver,
        };
        let place = Place::stage_of(&last.id);
        // The last check's heads are the reviewed heads, as when it entered the check (REV-06), in every repo (tuq 129).
        let heads = self.last_round_heads(&ticket.id).await?;
        let now = now_ms();
        let mut tx = self.store.begin_write().await?;
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = ?, state = ?, auto_merge_stop = NULL, auto_merge_conflicts = 0,
                                hook_refusal = NULL, signal_text = NULL, signal_since = NULL, review_entered_at = ?,
                                sent_back_at = NULL,
                                pr_rework = FALSE, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(place.stage_id())
        .bind(to.as_str())
        .bind(now)
        .bind(actor.to_string())
        .bind(now)
        .bind(to.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        if let Some(heads) = &heads {
            crate::repos::tickets::set_heads(
                &mut tx,
                &ticket.id,
                crate::repos::tickets::Field::ReviewHead,
                heads,
            )
            .await?;
        }
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::Moved,
            actor,
            json!({ "from": ticket.status, "to": to }),
        )
        .await?;
        tx.commit().await?;
        self.ticket_by_id(&ticket.id).await
    }
}

/// History's line for a Delivery stop: the hook's refusal with its output, or the stop and its text.
async fn record_stop(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ticket_id: &str,
    stop: AutoMergeStop,
    message: &str,
    refused: Option<&RefusedHook>,
) -> Result<(), BoardError> {
    let (kind, payload) = match refused {
        Some(refused) => (
            EventKind::HookRefused,
            json!({ "hook": refused, "stop": stop, "message": message }),
        ),
        None => (
            EventKind::AutoMergeStopped,
            json!({ "stop": stop, "message": message }),
        ),
    };
    record_event(tx, ticket_id, kind, &Actor::current_user(), payload).await?;
    Ok(())
}

/// Whether the delivery `delivery` runs as the stage whose own is `stage` (UX-69): it names no model of its own, or the
/// same model and effort with no instructions of its own.
pub fn same_as_stage(delivery: &crate::flow::WhoDoesIt, stage: &crate::flow::WhoDoesIt) -> bool {
    let model = |m: &Option<String>| {
        m.as_deref()
            .and_then(|m| crate::agents::AgentModel::parse(m).ok())
    };
    match model(&delivery.model) {
        None => true,
        Some(own) => {
            Some(own) == model(&stage.model)
                && delivery.effort == stage.effort
                && delivery.instructions.is_none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::default::{REVIEW, VALIDATE};
    use crate::flow::{Delivers, StageOption, WhoDoesIt};

    /// UX-69: the last Agent stage's session writes the PR when the delivery names no model, or the same model and
    /// effort with no instructions of its own; any difference is a session on the delivery's own model.
    #[test]
    fn the_stages_session_writes_the_pr_only_when_the_delivery_runs_as_it_does() {
        let dev = WhoDoesIt {
            model: Some("claude:opus".into()),
            effort: Some("high".into()),
            instructions: Some("Mind the tests.".into()),
        };
        let same = WhoDoesIt {
            instructions: None,
            ..dev.clone()
        };
        assert!(same_as_stage(&same, &dev));
        assert!(same_as_stage(&WhoDoesIt::default(), &dev));
        for other in [
            WhoDoesIt {
                model: Some("codex".into()),
                ..same.clone()
            },
            WhoDoesIt {
                effort: Some("low".into()),
                ..same.clone()
            },
            WhoDoesIt {
                instructions: Some("Write it for the reviewers.".into()),
                ..same.clone()
            },
        ] {
            assert!(!same_as_stage(&other, &dev), "{other:?}");
        }
    }

    /// The default flow delivering automatically (`delivers`), Review kept.
    fn automatic(delivers: Delivers) -> Flow {
        let mut flow = crate::flow::default_flow();
        flow.delivery.mode = DeliveryMode::Automatic;
        flow.delivery.delivers = delivers;
        flow
    }

    fn run(stage: &str, result: RunResult) -> StageRun {
        StageRun {
            stage: stage.into(),
            kind: String::new(),
            session: None,
            agent: None,
            model: None,
            round: None,
            result: Some(result),
            summary: None,
            started_at: 0,
            ended_at: Some(0),
        }
    }

    fn is_automatic(flow: &Flow) -> bool {
        flow.delivery.is_automatic()
    }

    fn is_without_checks(flow: &Flow, runs: &[StageRun]) -> bool {
        without_checks(flow, runs)
    }

    /// FLW-15: the delivery does what the flow says. Automatic (`local` or `pr`) delivers with no click; click mode
    /// and `either` wait for the user.
    #[test]
    fn only_the_flow_decides_click_or_automatic() {
        assert!(is_automatic(&automatic(Delivers::Local)));
        assert!(is_automatic(&automatic(Delivers::Pr)));
        assert!(!is_automatic(&crate::flow::default_flow()), "click");
        assert!(!is_automatic(&automatic(Delivers::Either)));
    }

    /// Every check before the Delivery passed in its latest run: delivered with its checks. A check skipped by the
    /// ticket's choice (agent or human), moved past after a fail or no verdict (Move on anyway), skipped by the user
    /// (Skip this check) or never run: "Delivered without all checks", the Delivery still automatic.
    #[test]
    fn without_checks_when_a_check_didnt_pass() {
        let mut flow = automatic(Delivers::Local);
        for stage in &mut flow.stages {
            stage.options.push(StageOption::Skip);
        }
        let passed = [
            run(VALIDATE, RunResult::Passed),
            run(REVIEW, RunResult::Passed),
        ];
        assert!(!is_without_checks(&flow, &passed));
        for (latest, why) in [
            (RunResult::Failed, "Move on anyway"),
            (RunResult::NoResult, "moved on without a verdict"),
            (
                RunResult::Skipped,
                "Skip this check, or skipped by the ticket's choice",
            ),
        ] {
            let runs = [
                run(VALIDATE, RunResult::Passed),
                run(VALIDATE, latest),
                run(REVIEW, RunResult::Passed),
            ];
            assert!(is_without_checks(&flow, &runs), "{why}");
        }
        let review_skipped = [
            run(VALIDATE, RunResult::Passed),
            run(REVIEW, RunResult::Skipped),
        ];
        assert!(
            is_without_checks(&flow, &review_skipped),
            "a human check skipped"
        );
        // The latest run counts: a fail fixed and passed since is fine.
        let again = [
            run(VALIDATE, RunResult::Failed),
            run(REVIEW, RunResult::Passed),
            run(VALIDATE, RunResult::Passed),
        ];
        assert!(!is_without_checks(&flow, &again));
        assert!(
            is_without_checks(&flow, &[run(VALIDATE, RunResult::Passed)]),
            "Review never ran"
        );
        assert!(is_automatic(&flow), "whatever the checks did");

        let mut no_checks = automatic(Delivers::Local);
        no_checks
            .stages
            .retain(|s| !s.is_agent_check() && !s.is_human_check());
        assert!(is_automatic(&no_checks));
        assert!(is_without_checks(&no_checks, &[]));
    }
}
