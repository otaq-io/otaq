//! The agent's PR commands (REV-10, GIT-07; d0050): `otaq pr propose --stdin`, `otaq pr opened <url>`
//! and `otaq branch rename <name>`. The service checks who calls (an agent only for its own ticket, CLI-02).

use std::path::Path;

use serde_json::json;

use super::proposal::{self, Proposal};
use crate::board::tickets::{EventKind, Ticket, record_event};
use crate::board::{Board, BoardError, Refusal};
use crate::domain::Actor;
use crate::store::now_ms;

impl Board {
    /// `otaq pr propose --stdin`: checks the proposal's shape and stores it on the ticket's PR flow.
    pub async fn pr_propose(
        &self,
        key: &str,
        text: &str,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let ticket = self.ticket(key).await?;
        let proposal = proposal::parse(text)
            .map_err(|message| BoardError::refused(Refusal::BadProposal, message))?;
        let cmd = crate::naming::COMMAND_NAME;
        let flow = match self.pr_flow(&ticket.id).await? {
            None => {
                return Err(BoardError::refused(
                    Refusal::MoveRefused,
                    format!(
                        "{} has no Open PR in progress: the user starts it with Approve & open PR",
                        ticket.key
                    ),
                ));
            }
            Some(flow) if flow.state == super::flow::FlowState::Pushing => {
                return Err(BoardError::refused(
                    Refusal::MoveRefused,
                    format!(
                        "The user already confirmed {}'s PR: run `{cmd} prime` and push it",
                        ticket.key
                    ),
                ));
            }
            Some(flow) => flow,
        };
        let proposal = self.check_proposal(&ticket, flow.kind, &proposal).await?;
        self.store_proposal(&ticket, &proposal, actor).await?;
        self.ticket_by_id(&ticket.id).await
    }

    /// Stores a checked proposal: the flow is now "proposed".
    pub(crate) async fn store_proposal(
        &self,
        ticket: &Ticket,
        proposal: &Proposal,
        actor: &Actor,
    ) -> Result<(), BoardError> {
        let mut tx = self.store().begin_write().await?;
        sqlx::query(
            "UPDATE pr_flows SET state = 'proposed', proposal_json = ?, reported = NULL, updated_at = ?
             WHERE ticket_id = ?",
        )
        .bind(serde_json::to_string(proposal).expect("proposal serializes"))
        .bind(now_ms())
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::PrProposed,
            actor,
            json!({ "branch": proposal.branch, "title": proposal.title, "commits": proposal.commits.len() }),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// `otaq pr opened <url>`: records the PR's URL and number; the branch name is locked from now on.
    pub async fn pr_opened(
        &self,
        key: &str,
        url: &str,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        self.pr_opened_in(key, url, None, actor).await
    }

    /// [`Self::pr_opened`] with `--repo`: with several repos (tuq 136) the PR is `repo`'s (`--repo backend`), or,
    /// without it, the one repo still waiting for its PR.
    pub async fn pr_opened_in(
        &self,
        key: &str,
        url: &str,
        repo: Option<&str>,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let ticket = self.ticket(key).await?;
        let url = url.trim();
        let number = proposal::pr_number(url).ok_or_else(|| {
            BoardError::refused(
                Refusal::BadPrUrl,
                format!(
                    "{url} isn't a pull request URL; report the PR's own page, like https://github.com/acme/shop-web/pull/481 or …/_git/shop-web/pullrequest/481"
                ),
            )
        })?;
        let (repo, several) = match self.delivered_repos(&ticket).await? {
            None => {
                let one = ticket
                    .one_repo()
                    .ok_or_else(|| BoardError::NotFound(key.to_owned()))?;
                if let Some(named) = repo
                    && named != one.name
                    && named != one.repo
                {
                    return Err(BoardError::refused(
                        Refusal::NotAllowed,
                        format!(
                            "{} has one repo, {}: report its PR without --repo",
                            ticket.key, one.name
                        ),
                    ));
                }
                (one.repo.clone(), None)
            }
            Some(repos) => {
                let at = pr_repo_of(&ticket, &repos, repo)?;
                (at.row.repo_id.clone(), Some(at.name().to_owned()))
            }
        };
        let mut tx = self.store().begin_write().await?;
        sqlx::query("UPDATE tickets SET branch_pushed = TRUE, updated_at = ? WHERE id = ?")
            .bind(now_ms())
            .bind(&ticket.id)
            .execute(&mut *tx)
            .await?;
        crate::repos::tickets::set_pr(&mut *tx, &ticket.id, &repo, url, Some(i64::from(number)))
            .await?;
        let mut payload = json!({ "url": url, "number": number });
        if let Some(name) = &several {
            payload["repo"] = json!(name);
        }
        record_event(&mut tx, &ticket.id, EventKind::PrOpened, actor, payload).await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, url, "PR reported");
        self.ticket_by_id(&ticket.id).await
    }

    /// `otaq branch rename <name>` (GIT-07): renames the ticket's branch until its first push.
    pub async fn rename_branch(
        &self,
        key: &str,
        name: &str,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let ticket = self.ticket(key).await?;
        let name = name.trim();
        let Some(row) = self.store().ticket(&ticket.id).await? else {
            return Err(BoardError::NotFound(key.to_owned()));
        };
        let Some(repo_row) = ticket.one_repo() else {
            return Err(BoardError::NotFound(key.to_owned()));
        };
        let Some(current) = repo_row.branch.clone() else {
            return Err(BoardError::refused(
                Refusal::NoBranch,
                format!(
                    "{} has no branch yet: it starts on one when it goes to Dev",
                    ticket.key
                ),
            ));
        };
        if row.branch_pushed {
            return Err(BoardError::refused(
                Refusal::BranchLocked,
                branch_locked_message(&ticket.key.to_string(), &current),
            ));
        }
        if let Some(problem) = proposal::branch_name_problem(name) {
            return Err(BoardError::refused(Refusal::BadBranchName, problem));
        }
        if name == current {
            return Ok(ticket);
        }
        // The ticket's branch has one name in every repo of its room (tech spec several-repos, decision 2): each repo
        // on it is renamed, once the name is free in all of them.
        let checkouts: Vec<(String, String)> = match ticket.repos.len() {
            1 => vec![(
                repo_row.repo.clone(),
                self.project(ticket.key.project.as_str())
                    .await?
                    .one_repo()
                    .path
                    .clone(),
            )],
            _ => crate::repos::tickets::of_ticket(self.store().pool(), &ticket.id)
                .await?
                .into_iter()
                .filter(|r| r.branch_name.as_deref() == Some(current.as_str()))
                .map(|r| (r.repo_id, r.path))
                .collect(),
        };
        let git = self.git()?;
        for (_, repo) in &checkouts {
            if git
                .resolve(Path::new(repo), &format!("refs/heads/{name}"))
                .await?
                .is_some()
            {
                return Err(BoardError::refused(
                    Refusal::BranchTaken,
                    format!("A branch named {name} already exists"),
                ));
            }
        }
        for (_, repo) in &checkouts {
            git.run(Path::new(repo), &["branch", "-m", &current, name])
                .await?;
        }
        let mut tx = self.store().begin_write().await?;
        sqlx::query("UPDATE tickets SET updated_at = ? WHERE id = ?")
            .bind(now_ms())
            .bind(&ticket.id)
            .execute(&mut *tx)
            .await?;
        for (repo_id, _) in &checkouts {
            crate::repos::tickets::set(
                &mut *tx,
                &ticket.id,
                repo_id,
                crate::repos::tickets::Field::Branch,
                Some(name),
            )
            .await?;
        }
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::BranchRenamed,
            actor,
            json!({ "from": current, "to": name }),
        )
        .await?;
        tx.commit().await?;
        tracing::info!(key = %ticket.key, from = %current, to = name, "branch renamed");
        self.ticket_by_id(&ticket.id).await
    }
}

/// The repo a several-repo ticket's `pr opened` reports: the one named (by name or id), or, unnamed, the only repo
/// delivered by a PR that has none yet. A repo merged locally (a home without a remote, 134) or that the ticket didn't
/// change is refused, saying which repos take a PR.
fn pr_repo_of<'r>(
    ticket: &Ticket,
    repos: &'r [super::repos::DeliveredRepo],
    named: Option<&str>,
) -> Result<&'r super::repos::DeliveredRepo, BoardError> {
    let by_pr: Vec<&super::repos::DeliveredRepo> = repos.iter().filter(|r| r.by_pr()).collect();
    let which = || match by_pr.is_empty() {
        true => format!("{} has no repo waiting for a PR", ticket.key),
        false => format!(
            "{}'s PRs are in {}: report each with --repo <name>",
            ticket.key,
            super::repos::names(&by_pr)
        ),
    };
    let Some(named) = named.map(str::trim).filter(|n| !n.is_empty()) else {
        let waiting: Vec<&super::repos::DeliveredRepo> = by_pr
            .iter()
            .copied()
            .filter(|r| r.row.pr_url.is_none())
            .collect();
        return match (waiting.as_slice(), by_pr.as_slice()) {
            ([one], _) | ([], [one]) => Ok(one),
            _ => Err(BoardError::refused(Refusal::NotAllowed, which())),
        };
    };
    match repos
        .iter()
        .find(|r| r.name() == named || r.row.repo_id == named)
    {
        Some(r) if r.merged_locally() => Err(BoardError::refused(
            Refusal::NotAllowed,
            format!(
                "{} has no remote, so {} merged it locally: open no PR for it",
                r.name(),
                crate::naming::PRODUCT_NAME
            ),
        )),
        Some(r) if r.by_pr() => Ok(r),
        Some(r) => Err(BoardError::refused(
            Refusal::NotAllowed,
            format!(
                "{}'s PR in {} was already marked. {}",
                ticket.key,
                r.name(),
                which()
            ),
        )),
        None => Err(BoardError::refused(
            Refusal::NotAllowed,
            format!("{} changed no repo named {named}. {}", ticket.key, which()),
        )),
    }
}

/// "SHOP-18's branch was pushed as `bugfix/SHOP-18-login-redirect` and can't be renamed" (GIT-07).
pub fn branch_locked_message(key: &str, branch: &str) -> String {
    format!("{key}'s branch was pushed as `{branch}` and can't be renamed")
}
