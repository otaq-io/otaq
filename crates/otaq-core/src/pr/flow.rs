//! The Open PR / Push to PR flow of a delivery unit (REV-10, REV-14; d0050, d0041, d0059), from the user's click
//! until the skill reports the PR or the user cancels: `pr_flows` (migration 0018).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::proposal::{self, Proposal};
use crate::board::tickets::{EventKind, Ticket, record_event};
use crate::board::{Board, BoardError, Refusal};
use crate::domain::{Actor, Status, TicketKey, stored_enum};
use crate::git::reword::{CommitInfo, MessageCheck};
use crate::git::{GitStep, RefusedHook};
use crate::store::now_ms;

stored_enum! {
    pub enum FlowKind ("PR flow kind") {
        /// Open PR: the first push, the branch gets its real name.
        Open = "open",
        /// Push to PR #N: new commits to the PR's locked branch.
        Push = "push",
    }
}

stored_enum! {
    pub enum FlowState ("PR flow state") {
        /// The skill runs; no proposal yet ("Open PR skill is preparing…").
        Preparing = "preparing",
        /// The dialog shows the proposal.
        Proposed = "proposed",
        /// The user confirmed: the edits are applied and the skill was told to push.
        Pushing = "pushing",
    }
}

/// A ticket's PR flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrFlow {
    pub kind: FlowKind,
    pub state: FlowState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Proposal>,
    /// What the user confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<Proposal>,
    /// What the skill reported instead of a PR (a failed push, a missing login).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported: Option<String>,
    pub started_at: i64,
    /// An automatic Delivery's (FLW-15): no dialog, Otaq confirms the proposal as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic: bool,
}

type FlowRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
    bool,
);

impl Board {
    /// The ticket's PR flow, if one is under way.
    pub async fn pr_flow(&self, ticket_id: &str) -> Result<Option<PrFlow>, BoardError> {
        let row: Option<FlowRow> = sqlx::query_as(
            "SELECT kind, state, proposal_json, confirmed_json, reported, started_at, automatic FROM pr_flows
             WHERE ticket_id = ?",
        )
        .bind(ticket_id)
        .fetch_optional(self.store().pool())
        .await?;
        let Some((kind, state, proposal, confirmed, reported, started_at, automatic)) = row else {
            return Ok(None);
        };
        let parse = |json: Option<String>| json.and_then(|j| serde_json::from_str(&j).ok());
        Ok(Some(PrFlow {
            kind: kind.parse().map_err(unknown)?,
            state: state.parse().map_err(unknown)?,
            proposal: parse(proposal),
            confirmed: parse(confirmed),
            reported,
            started_at,
            automatic,
        }))
    }
}

fn unknown(e: crate::domain::UnknownValue) -> BoardError {
    BoardError::NotFound(e.to_string())
}

/// One commit of the PR as the dialog shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowCommit {
    pub sha: String,
    /// The current message (the proposal's, while one is shown, comes separately).
    pub message: String,
    /// Already on the PR's remote branch: read-only (Push to PR, REV-14).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pushed: bool,
    /// The repo it was made in, by name, when the ticket's PRs are in several repos (tuq 136); `None` for one repo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
}

/// What the Open PR / Push to PR dialog shows (`ticket.pr_flow`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrFlowView {
    pub key: TicketKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<PrFlow>,
    /// The branch the PR targets: the ticket's base branch.
    pub target: String,
    /// The ticket's branch now: `otaq/SHOP-18`, or the pushed name.
    pub branch: String,
    /// The branch was pushed: its name can't change (GIT-07).
    pub branch_locked: bool,
    /// With PRs in several repos (tuq 136): the repos the branch's one name goes to, in the room's order. Push & open PR
    /// renames the ticket's branch to it in each, and the name must be free in all of them. Empty for one repo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branch_repos: Vec<String>,
    /// Every commit of the PR, oldest first.
    pub commits: Vec<FlowCommit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// The skill that proposes: the project's Open PR skill, or its Push skill for a ticket with a PR.
    #[serde(default)]
    pub skill: String,
    /// The delivery's message its agent wrote, or is writing, while the ticket waited in Review: the Open PR dialog
    /// fills in with it when it arrives, unless the user typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<super::message::DeliveryMessage>,
    /// The agent still writing `message` waits for permission: its session, whose terminal answers the prompt (the
    /// service fills it in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks_in: Option<String>,
    /// The agent running the PR's skill waits at a permission prompt (the ticket reads Needs you meanwhile): the
    /// prompt and the session whose terminal answers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<crate::domain::SessionPrompt>,
    /// The user's own edit of the title, description and commit messages, kept on the ticket until the PR is opened
    /// or pushed with it, or the user chooses Use the proposed message: the dialog shows it over the proposal.
    #[serde(
        default,
        skip_serializing_if = "super::message::EditedMessage::is_empty"
    )]
    pub edited: super::message::EditedMessage,
}

/// The answer to a live branch-name check (REV-10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum BranchCheck {
    Ok,
    /// Not a valid ref name, or taken: the reason, for the dialog.
    Problem {
        message: String,
    },
    /// The remote couldn't be asked (a sign-in needed, offline): the short line for the dialog, which still lets the
    /// user confirm; the push will tell (F-C-2).
    Unchecked {
        message: String,
    },
}

/// The dialog's line when the remote couldn't be asked; git's own error goes to the log only.
pub const UNCHECKED: &str =
    "Couldn\u{2019}t check origin (sign-in needed or offline) \u{b7} the push will tell";

/// The ticket's PR commits in one repo, and how many of the first ones are already on the remote branch.
pub(crate) struct PrCommits {
    pub repo: PathBuf,
    pub branch: String,
    pub head: String,
    pub commits: Vec<CommitInfo>,
    pub pushed: usize,
    /// The repo's id and name when the ticket's PRs are in several repos (tuq 136); `None` for one repo.
    pub several: Option<(String, String)>,
    /// Its worktree, where a commit of the branch runs its hooks; `None`: [`Ticket::worktree`].
    pub worktree: Option<PathBuf>,
}

impl PrCommits {
    /// The commits the proposal names and the user may reword: all of them for Open PR, the unpushed ones for
    /// Push to PR.
    pub fn editable(&self) -> &[CommitInfo] {
        &self.commits[self.pushed..]
    }
}

/// The message of a delivery unit with no commits to propose.
fn no_commits(key: &TicketKey) -> BoardError {
    BoardError::refused(
        Refusal::BadProposal,
        format!("{key} has no commits to push"),
    )
}

impl Board {
    /// The PR's commits: `base_sha..branch`; for a ticket with a PR, the ones already on `origin/<branch>` are
    /// marked pushed (after a fetch of that branch).
    pub(crate) async fn pr_commits(&self, ticket: &Ticket) -> Result<PrCommits, BoardError> {
        let row = crate::repos::tickets::one_of_ticket(self.store().pool(), &ticket.id)
            .await?
            .ok_or_else(|| BoardError::NotFound(ticket.key.to_string()))?;
        let base_sha = self.current_base_sha(ticket).await?.or(row.base_sha);
        let (Some(branch), Some(base_sha)) = (row.branch_name, base_sha) else {
            return Err(BoardError::refused(
                Refusal::NoBranch,
                format!("{} has no branch to push", ticket.key),
            ));
        };
        // A one-repo ticket's ([`Self::pr_commits_all`] reads each repo of several): its one row's checkout.
        let repo = PathBuf::from(&row.path);
        self.pr_commits_at(ticket, repo, branch, base_sha, row.pr_number.is_some())
            .await
    }

    /// The PR's commits of every repo it goes to, in the room's order: the one repo's ([`Self::pr_commits`]), or,
    /// with several repos (tuq 136), each repo delivered by a PR that isn't marked yet, the home without a remote left
    /// out (it merges locally, 134).
    pub(crate) async fn pr_commits_all(
        &self,
        ticket: &Ticket,
    ) -> Result<Vec<PrCommits>, BoardError> {
        let Some(repos) = self.delivered_repos(ticket).await? else {
            return Ok(vec![self.pr_commits(ticket).await?]);
        };
        let mut out = Vec::new();
        for r in repos.iter().filter(|r| r.by_pr()) {
            let info = crate::board::tickets::TicketRepoInfo::of(&r.row);
            let base_sha = self
                .current_base_sha_in(ticket, &info, &r.row.path)
                .await?
                .or_else(|| r.row.base_sha.clone());
            let (Some(branch), Some(base_sha)) = (r.row.branch_name.clone(), base_sha) else {
                return Err(BoardError::refused(
                    Refusal::NoBranch,
                    format!("{} has no branch to push in {}", ticket.key, r.name()),
                ));
            };
            let mut commits = self
                .pr_commits_at(
                    ticket,
                    PathBuf::from(&r.row.path),
                    branch,
                    base_sha,
                    r.row.pr_number.is_some(),
                )
                .await?;
            commits.several = Some((r.row.repo_id.clone(), r.name().to_owned()));
            commits.worktree = Some(r.worktree.clone());
            out.push(commits);
        }
        if out.is_empty() {
            return Err(no_commits(&ticket.key));
        }
        Ok(out)
    }

    /// The commits `base_sha..branch` in `repo`; with a PR (`has_pr`), the ones already on `origin/<branch>` are
    /// marked pushed (after a fetch of that branch).
    async fn pr_commits_at(
        &self,
        ticket: &Ticket,
        repo: PathBuf,
        branch: String,
        base_sha: String,
        has_pr: bool,
    ) -> Result<PrCommits, BoardError> {
        let git = self.git()?;
        let head = git
            .resolve(&repo, &format!("refs/heads/{branch}"))
            .await?
            .ok_or_else(|| {
                BoardError::refused(
                    Refusal::NoBranch,
                    format!("{}'s branch {branch} doesn't exist any more", ticket.key),
                )
            })?;
        let commits = git.commits_between(&repo, &base_sha, &head).await?;
        let mut pushed = 0;
        if has_pr {
            let tracking = format!("refs/remotes/origin/{branch}");
            let refspec = format!("+refs/heads/{branch}:{tracking}");
            if let Err(e) = git
                .run_without_prompts(&repo, &["fetch", "--quiet", "origin", &refspec])
                .await
            {
                tracing::warn!(key = %ticket.key, error = %e, "can't fetch the PR's branch");
            }
            if let Some(remote) = git.resolve(&repo, &tracking).await? {
                let new = git.commits_between(&repo, &remote, &head).await?;
                pushed = commits.len().saturating_sub(new.len());
            }
        }
        Ok(PrCommits {
            repo,
            branch,
            head,
            commits,
            pushed,
            several: None,
            worktree: None,
        })
    }

    /// What the Open PR / Push to PR dialog shows.
    pub async fn pr_flow_view(&self, key: &str) -> Result<PrFlowView, BoardError> {
        let ticket = self.ticket(key).await?;
        let all = self.pr_commits_all(&ticket).await?;
        let commits = &all[0];
        let row = self
            .store()
            .ticket(&ticket.id)
            .await?
            .ok_or_else(|| BoardError::NotFound(key.to_owned()))?;
        let mut repo_row = crate::repos::tickets::one_of_ticket(self.store().pool(), &ticket.id)
            .await?
            .ok_or_else(|| BoardError::NotFound(key.to_owned()))?;
        // Several repos (tuq 136): the first repo the PRs go to, never a home merged locally.
        if let Some((id, _)) = &commits.several
            && let Some(first) =
                crate::repos::tickets::row(self.store().pool(), &ticket.id, id).await?
        {
            repo_row = first;
        }
        let target = match &commits.several {
            None => self.merge_target(&ticket).await?.target,
            // Every repo the PRs go to, each into its own base ("main", or "main in backend, develop in frontend").
            Some(_) => {
                let rows =
                    crate::repos::tickets::of_ticket(self.store().pool(), &ticket.id).await?;
                let pairs: Vec<(&str, &str)> = all
                    .iter()
                    .filter_map(|c| c.several.as_ref())
                    .filter_map(|(id, name)| {
                        let row = rows.iter().find(|r| &r.repo_id == id)?;
                        Some((
                            name.as_str(),
                            row.base_branch.as_deref().unwrap_or_default(),
                        ))
                    })
                    .collect();
                crate::board::merge::targets_line(&pairs)
            }
        };
        let step = match repo_row.pr_number {
            Some(_) => crate::board::settings::WorkflowStep::Push,
            None => crate::board::settings::WorkflowStep::OpenPr,
        };
        let skill = self
            .delivery_skill(ticket.key.project.as_str(), step)
            .await?;
        Ok(PrFlowView {
            skill,
            flow: self.pr_flow(&ticket.id).await?,
            target,
            branch: commits.branch.clone(),
            branch_locked: row.branch_pushed,
            branch_repos: all
                .iter()
                .filter_map(|c| c.several.as_ref().map(|(_, name)| name.clone()))
                .collect(),
            commits: all
                .iter()
                .flat_map(|commits| {
                    commits.commits.iter().enumerate().map(|(n, c)| FlowCommit {
                        sha: c.sha.clone(),
                        message: c.message.clone(),
                        pushed: n < commits.pushed,
                        repo: commits.several.as_ref().map(|(_, name)| name.clone()),
                    })
                })
                .collect(),
            pr_number: repo_row.pr_number.and_then(|n| u32::try_from(n).ok()),
            pr_url: repo_row.pr_url,
            message: self.delivery_message(&ticket.id).await?,
            asks_in: None,
            waits: ticket.flags.session_prompt.clone(),
            edited: self.edited_message(&ticket.id).await?,
            key: ticket.key,
        })
    }

    /// Whether `name` can be the PR's branch: a valid ref name, not taken locally (by another branch) and not on
    /// the remote (`git ls-remote`). Used live by the dialog and again on confirm.
    pub async fn check_branch_name(
        &self,
        key: &str,
        name: &str,
    ) -> Result<BranchCheck, BoardError> {
        let ticket = self.ticket(key).await?;
        let name = name.trim();
        // The dialog's hint ends with the fix (d0093).
        if name.contains(' ') {
            return Ok(BranchCheck::Problem {
                message: "Use hyphens instead of spaces".to_owned(),
            });
        }
        if let Some(message) = proposal::branch_name_problem(name) {
            return Ok(BranchCheck::Problem { message });
        }
        // One name for the branch in every repo the PRs go to (tuq 136; Push & open PR renames each repo's branch to
        // it): it must be free in each repo whose branch isn't called that already. A one-repo ticket's one repo.
        let named: Vec<(PathBuf, Option<String>)> = match self.delivered_repos(&ticket).await? {
            None => crate::repos::tickets::one_of_ticket(self.store().pool(), &ticket.id)
                .await?
                .map(|row| (PathBuf::from(row.path), row.branch_name))
                .into_iter()
                .collect(),
            Some(repos) => repos
                .iter()
                .filter(|r| r.by_pr())
                .map(|r| (r.checkout().to_path_buf(), r.row.branch_name.clone()))
                .collect(),
        };
        let repos: Vec<PathBuf> = named
            .into_iter()
            .filter(|(_, branch)| branch.as_deref() != Some(name))
            .map(|(repo, _)| repo)
            .collect();
        if repos.is_empty() {
            return Ok(BranchCheck::Ok);
        }
        let git = self.git()?;
        let heads = format!("refs/heads/{name}");
        for repo in &repos {
            if git.resolve(repo, &heads).await?.is_some() {
                return Ok(BranchCheck::Problem {
                    message: "A local branch with this name already exists. Choose another name."
                        .to_owned(),
                });
            }
        }
        let mut answer = BranchCheck::Ok;
        for repo in &repos {
            match git
                .run_without_prompts(repo, &["ls-remote", "--heads", "origin", &heads])
                .await
            {
                Ok(out) if !out.trim().is_empty() => {
                    return Ok(BranchCheck::Problem {
                        message:
                            "A branch with this name already exists on origin. Choose another name."
                                .to_owned(),
                    });
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(key = %ticket.key, branch = name, error = %e, "can't check origin for the PR's branch");
                    answer = BranchCheck::Unchecked {
                        message: UNCHECKED.to_owned(),
                    };
                }
            }
        }
        Ok(answer)
    }

    /// Starts the flow on the user's click, or `automatic` for an automatic Delivery (FLW-15): "preparing" until the
    /// skill proposes. A flow already under way starts over.
    pub(crate) async fn start_pr_flow(
        &self,
        ticket: &Ticket,
        kind: FlowKind,
        automatic: bool,
    ) -> Result<(), BoardError> {
        let now = now_ms();
        sqlx::query(
            "INSERT INTO pr_flows (ticket_id, kind, state, started_at, updated_at, automatic)
             VALUES (?, ?, 'preparing', ?, ?, ?)
             ON CONFLICT (ticket_id) DO UPDATE SET kind = excluded.kind, state = 'preparing', proposal_json = NULL,
                 confirmed_json = NULL, reported = NULL, started_at = excluded.started_at,
                 updated_at = excluded.updated_at, automatic = excluded.automatic",
        )
        .bind(&ticket.id)
        .bind(kind.as_str())
        .bind(now)
        .bind(now)
        .bind(automatic)
        .execute(self.store().pool())
        .await?;
        Ok(())
    }

    /// The proposal the Open PR dialog opens on, stored by Otaq on the user's click: the flow is "proposed" at once.
    pub(crate) async fn set_pr_proposal(
        &self,
        ticket_id: &str,
        proposal: &Proposal,
    ) -> Result<(), BoardError> {
        sqlx::query(
            "UPDATE pr_flows SET state = 'proposed', proposal_json = ?, updated_at = ? WHERE ticket_id = ?",
        )
        .bind(serde_json::to_string(proposal).expect("proposal serializes"))
        .bind(now_ms())
        .bind(ticket_id)
        .execute(self.store().pool())
        .await?;
        Ok(())
    }

    /// What the skill reported instead of a PR (`otaq ask human` during the flow): shown in the dialog with
    /// Retry and Cancel.
    pub async fn report_pr_problem(&self, ticket_id: &str, text: &str) -> Result<(), BoardError> {
        sqlx::query("UPDATE pr_flows SET reported = ?, updated_at = ? WHERE ticket_id = ?")
            .bind(text)
            .bind(now_ms())
            .bind(ticket_id)
            .execute(self.store().pool())
            .await?;
        Ok(())
    }

    /// Ends the flow (Cancel, or the PR was reported): the proposal is discarded. A prompt on screen that came in the
    /// flow's skill turn keeps reading Needs you until it is answered (tuq 044): Cancel while pushing leaves the agent's
    /// session waiting at it.
    pub(crate) async fn end_pr_flow(&self, ticket_id: &str) -> Result<(), BoardError> {
        if !self.session_prompts().of_ticket(ticket_id).is_empty() {
            let row: Option<(String, String, bool, String)> = sqlx::query_as(
                "SELECT f.kind, f.state, f.automatic, t.state FROM pr_flows f JOIN tickets t ON t.id = f.ticket_id
                 WHERE f.ticket_id = ?",
            )
            .bind(ticket_id)
            .fetch_optional(self.store().pool())
            .await?;
            if let Some((kind, state, automatic, status)) = row {
                let flow = crate::board::session_prompts::FlowUnderWay::of_row(
                    Some(&kind),
                    Some(&state),
                    Some(automatic),
                );
                if let (Some(flow), Ok(status)) = (flow, status.parse()) {
                    self.session_prompts().flow_ended(ticket_id, status, flow);
                }
            }
        }
        sqlx::query("DELETE FROM pr_flows WHERE ticket_id = ?")
            .bind(ticket_id)
            .execute(self.store().pool())
            .await?;
        Ok(())
    }

    /// Checks a proposal against the ticket's commits and its flow: the same commits, in order (short IDs
    /// resolved to full ones); Push to PR keeps the locked branch; Open PR needs a title. Returns it with full IDs.
    pub(crate) async fn check_proposal(
        &self,
        ticket: &Ticket,
        kind: FlowKind,
        proposal: &Proposal,
    ) -> Result<Proposal, BoardError> {
        let bad = |message: String| BoardError::refused(Refusal::BadProposal, message);
        let all = self.pr_commits_all(ticket).await?;
        let commits = &all[0];
        // Several repos (tuq 136): one list, each repo's commits in the room's order.
        let editable: Vec<CommitInfo> = all
            .iter()
            .flat_map(|c| c.editable().iter().cloned())
            .collect();
        if editable.is_empty() {
            return Err(no_commits(&ticket.key));
        }
        if kind == FlowKind::Push && proposal.branch != commits.branch {
            return Err(BoardError::refused(
                Refusal::BranchLocked,
                super::commands::branch_locked_message(&ticket.key.to_string(), &commits.branch),
            ));
        }
        if kind == FlowKind::Open && proposal.title.trim().is_empty() {
            return Err(bad("the proposal has no PR title".to_owned()));
        }
        let listed: Vec<String> = editable.iter().map(|c| short(&c.sha).to_owned()).collect();
        if proposal.commits.len() != editable.len() {
            return Err(bad(format!(
                "the proposal has {} commit messages, but {} has {} commits to push: {}",
                proposal.commits.len(),
                ticket.key,
                editable.len(),
                listed.join(", ")
            )));
        }
        let mut checked = proposal.clone();
        for (n, (proposed, actual)) in checked.commits.iter_mut().zip(&editable).enumerate() {
            if !actual.sha.starts_with(&proposed.sha) {
                return Err(bad(format!(
                    "commit {} of the proposal is {}, but the commits to push are, in order: {}",
                    n + 1,
                    proposed.sha,
                    listed.join(", ")
                )));
            }
            proposed.sha = actual.sha.clone();
        }
        Ok(checked)
    }

    /// The user's confirmed edits, applied by Otaq itself (REV-10): every message first goes through the project's
    /// commit-msg hook, as a commit's would; then the commits are reworded (trees unchanged, checked) and the branch
    /// renamed; then the name is locked and the flow is "pushing". Any failure leaves the branch as it was. A message
    /// the hook refuses changes nothing at all: the refusal, with that message, is kept on the ticket, which stops
    /// as a refused merge does, the flow ends, and it is returned; the user's kept edits stay to fix it.
    pub(crate) async fn apply_confirmed(
        &self,
        ticket: &Ticket,
        kind: FlowKind,
        confirmed: &Proposal,
        actor: &Actor,
    ) -> Result<Option<RefusedHook>, BoardError> {
        let all = self.pr_commits_all(ticket).await?;
        let hook_git = self.project_git(ticket.key.project.as_str()).await?;
        // Every message goes through the commit-msg hook of the repo its commit is in before anything is reworded.
        let mut messages = Vec::with_capacity(confirmed.commits.len());
        let mut proposed = confirmed.commits.iter();
        for commits in &all {
            // In the ticket's worktree, where a commit of the branch runs its hooks, with the project's variables.
            let worktree = commits
                .worktree
                .clone()
                .or_else(|| ticket.worktree().map(PathBuf::from))
                .filter(|w| w.is_dir())
                .unwrap_or_else(|| commits.repo.clone());
            let mut kept = Vec::with_capacity(commits.editable().len());
            for proposed in proposed.by_ref().take(commits.editable().len()) {
                match hook_git
                    .commit_msg_hook(&worktree, &proposed.message)
                    .await?
                {
                    MessageCheck::Passed(message) => kept.push(message),
                    MessageCheck::Refused(refusal) => {
                        let refused = RefusedHook::of(&refusal, GitStep::Reword, "the PR")
                            .with_message(proposed.message.trim());
                        self.pr_refused_by_hook(&ticket.id, &refused).await?;
                        self.end_pr_flow(&ticket.id).await?;
                        return Ok(Some(refused));
                    }
                }
            }
            messages.push(kept);
        }
        let mut renamed_from = None;
        for (commits, messages) in all.iter().zip(messages) {
            if self
                .reword_and_rename(ticket, kind, confirmed, commits, messages)
                .await?
            {
                renamed_from = Some(commits.branch.clone());
            }
        }
        let renamed = renamed_from.is_some();
        let from = renamed_from.unwrap_or_else(|| all[0].branch.clone());
        let mut tx = self.store().begin_write().await?;
        sqlx::query("UPDATE tickets SET branch_pushed = TRUE, updated_at = ? WHERE id = ?")
            .bind(now_ms())
            .bind(&ticket.id)
            .execute(&mut *tx)
            .await?;
        let named: Vec<String> = match all.iter().any(|c| c.several.is_some()) {
            false => ticket
                .one_repo()
                .map(|r| r.repo.clone())
                .into_iter()
                .collect(),
            true => all
                .iter()
                .filter_map(|c| c.several.as_ref().map(|(id, _)| id.clone()))
                .collect(),
        };
        for repo in &named {
            crate::repos::tickets::set(
                &mut *tx,
                &ticket.id,
                repo,
                crate::repos::tickets::Field::Branch,
                Some(&confirmed.branch),
            )
            .await?;
        }
        sqlx::query(
            "UPDATE pr_flows SET state = 'pushing', confirmed_json = ?, updated_at = ? WHERE ticket_id = ?",
        )
        .bind(serde_json::to_string(confirmed).expect("proposal serializes"))
        .bind(now_ms())
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        if renamed {
            record_event(
                &mut tx,
                &ticket.id,
                EventKind::BranchRenamed,
                actor,
                json!({ "from": from, "to": confirmed.branch }),
            )
            .await?;
        }
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::PrConfirmed,
            actor,
            json!({ "kind": kind, "branch": confirmed.branch, "title": confirmed.title }),
        )
        .await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, branch = %confirmed.branch, "PR edits applied");
        Ok(None)
    }

    /// One repo's part of [`Self::apply_confirmed`], once every message passed: its commits reworded with
    /// `messages` (trees unchanged, checked) and its branch renamed to the confirmed name; any failure puts its
    /// branch back. Whether it renamed the branch.
    async fn reword_and_rename(
        &self,
        ticket: &Ticket,
        kind: FlowKind,
        confirmed: &Proposal,
        commits: &PrCommits,
        messages: Vec<String>,
    ) -> Result<bool, BoardError> {
        let git = self.git()?;
        let repo = commits.repo.as_path();
        // A repo with nothing new to push (Push to PR in another repo of the ticket's) keeps its commits as they are.
        if commits.several.is_some() && commits.editable().is_empty() {
            return Ok(false);
        }
        let parent = match commits.pushed {
            // The first commit's own parent: after the base was merged into the branch, its first commits still stand
            // on the base they left, not on `base_sha`.
            0 => match commits.commits.first() {
                Some(first) => git
                    .run(repo, &["rev-parse", &format!("{}^1", first.sha)])
                    .await?
                    .trim()
                    .to_owned(),
                None => ticket
                    .base_sha()
                    .map(str::to_owned)
                    .ok_or_else(|| no_commits(&ticket.key))?,
            },
            n => commits.commits[n - 1].sha.clone(),
        };
        let pairs: Vec<(CommitInfo, String)> =
            commits.editable().iter().cloned().zip(messages).collect();
        let tip = git.reword(repo, &parent, &pairs).await?;
        // No file changes: every new commit has its old commit's tree.
        let new = git.commits_between(repo, &parent, &tip).await?;
        for (old, new) in pairs.iter().map(|(c, _)| c).zip(&new) {
            if git.tree_of(repo, &old.sha).await? != git.tree_of(repo, &new.sha).await? {
                return Err(BoardError::refused(
                    Refusal::BadProposal,
                    "rewording changed a commit's files; nothing was changed",
                ));
            }
        }
        let branch_ref = format!("refs/heads/{}", commits.branch);
        if tip != commits.head {
            git.run(repo, &["update-ref", &branch_ref, &tip, &commits.head])
                .await?;
        }
        let renamed = kind == FlowKind::Open && confirmed.branch != commits.branch;
        if renamed
            && let Err(e) = git
                .run(repo, &["branch", "-m", &commits.branch, &confirmed.branch])
                .await
        {
            // Put the old commits back.
            if tip != commits.head {
                let _ = git
                    .run(repo, &["update-ref", &branch_ref, &commits.head, &tip])
                    .await;
            }
            return Err(e.into());
        }
        // The reviewed head follows the reworded commits (no new content, GIT-05).
        match &commits.several {
            None => {
                self.record_otaq_update(&ticket.id, &commits.head, &tip)
                    .await?
            }
            Some((repo_id, _)) => {
                self.record_otaq_update_in(&ticket.id, repo_id, &commits.head, &tip)
                    .await?
            }
        }
        Ok(renamed)
    }
}

impl Board {
    /// **Send back with PR comments** (FLW-16, d0108): PR open → the last Agent stage before the delivery, Working
    /// (its live session gets the skill) or Queued before it with the skill still to run. The PR stays (number,
    /// URL, locked branch); the optional note is the user's comment (`hand_over`, CMT-05), posted first, and the agent
    /// reads the PR's unresolved comments with `otaq review feedback`. Every agent check's counter restarts at 0, as
    /// after a human Fail. Returns what the agent is told ("SHOP-18 was sent back to Dev with PR comments and a
    /// comment. Run `otaq prime`, then `otaq review feedback`."), already stored for a queued ticket.
    pub(crate) async fn record_send_back_pr(
        &self,
        ticket: &Ticket,
        hand_over: Option<&crate::board::hand_over::HandOver>,
        to: Status,
        resume_skill: Option<&str>,
        actor: &Actor,
    ) -> Result<String, BoardError> {
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        let moved = self
            .moved(ticket, ticket.status, crate::flow::engine::Move::PrComments)
            .await?;
        let stage = moved.place.stage().map(str::to_owned);
        let name = stage
            .as_deref()
            .and_then(|id| flow.stage(id))
            .or_else(|| flow.first_agent_stage())
            .map_or_else(|| "Dev".to_owned(), |s| s.name.clone());
        let stage = match to.is_queued() {
            true => stage.and_then(|id| crate::board::send_back::waits_before(&flow, &id)),
            false => stage,
        };
        let round = self.current_round(&ticket.id).await?;
        let note = hand_over.map_or("", |h| h.body.as_str());
        let now = now_ms();
        let mut tx = self.store().begin_write().await?;
        let posted = match hand_over {
            Some(h) => Some(h.post(&mut tx, &ticket.id, actor).await?),
            None => None,
        };
        moved
            .record(&mut tx, &ticket.id, posted.as_ref().map(|p| p.id.as_str()))
            .await?;
        sqlx::query(
            "INSERT INTO reviews (id, ticket_id, round, action, at) VALUES (?, ?, ?, 'send_back', ?)",
        )
        .bind(crate::store::new_id())
        .bind(&ticket.id)
        .bind(i64::from(round))
        .bind(now)
        .execute(&mut *tx)
        .await?;
        crate::board::send_back::return_to_dev(
            &mut tx,
            ticket,
            to,
            stage.as_deref(),
            resume_skill,
            crate::board::wait::Cause::Flow,
            actor,
        )
        .await?;
        let told = crate::board::hand_over::sent_back_text(&crate::board::hand_over::SentBack {
            key: &ticket.key.to_string(),
            stage: &name,
            line_comments: 0,
            pr_comments: true,
            comment: posted.is_some(),
            by_you: false,
            from: None,
        });
        if resume_skill.is_some() {
            sqlx::query("UPDATE tickets SET resume_prompt = ? WHERE id = ?")
                .bind(&told)
                .bind(&ticket.id)
                .execute(&mut *tx)
                .await?;
        }
        if posted.is_some() {
            crate::board::stage_runs::mark_handed_over(&mut tx, &ticket.id).await?;
        }
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::SentBackWithPrComments,
            actor,
            json!({ "pr": ticket.flags.pr_number, "note": note, "to": to }),
        )
        .await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, %to, "sent back with PR comments");
        Ok(told)
    }
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}
