//! What the app's board and project switcher read: a project's columns with sorted cards, and per-project
//! counts.

use serde::{Deserialize, Serialize};

use super::needs_you::{ProjectTickets, needs_you_items_with};
use super::order::sort_column;
use super::tickets::Ticket;
use super::{Board, BoardError};
use crate::domain::{StatusSet, TicketKey};
use crate::store::now_ms;
use crate::store::projects::Project;

/// A project as the switcher shows it (UI-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub key: String,
    pub name: String,
    /// Its git repos, in order (tuq 121; tech spec several-repos, decision 9): never empty.
    pub repos: Vec<crate::repos::RepoInfo>,
    /// Agents working right now: tickets with an agent working, once each
    /// ([`crate::session::SessionKind::works_now`]).
    pub agents_working: u32,
    /// The project's needs-you items, the needs-you count of the project switcher (ATT-10): needs-you family,
    /// Interrupted, Start interrupted, Resume failed, Parent closed, Ready for Review.
    pub needs_you: u32,
    /// Since when it is paused (PAU-01, d0112): nothing starts an agent there on its own until the user's Resume.
    /// `None` while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_since: Option<i64>,
    /// How it was paused (d0112 2026-10-27): Resume all projects leaves a project paused on its own paused. `None`
    /// while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_by: Option<crate::agents::pause::PauseKind>,
}

impl ProjectInfo {
    /// The project's repo while it has one (every project until a second repo can be added): what views of one repo
    /// read. An empty repo for a value built without any.
    pub fn one_repo(&self) -> &crate::repos::RepoInfo {
        static NONE: std::sync::OnceLock<crate::repos::RepoInfo> = std::sync::OnceLock::new();
        self.repos
            .first()
            .unwrap_or_else(|| NONE.get_or_init(crate::repos::RepoInfo::default))
    }

    /// The project's own folder, where what opens "in the project" opens: a one-repo project's repo, as always; with
    /// several, the home's checkout (121), else the folder its repos share, else its first repo.
    pub fn folder(&self) -> String {
        project_folder(self.repos.iter().map(|r| (r.path.as_str(), r.home))).unwrap_or_default()
    }
}

/// [`ProjectInfo::folder`] of repos given as (checkout, is the home), in the project's order.
pub fn project_folder<'a>(repos: impl IntoIterator<Item = (&'a str, bool)>) -> Option<String> {
    let repos: Vec<(&str, bool)> = repos.into_iter().collect();
    let (first, _) = repos.first()?;
    if repos.len() == 1 {
        return Some((*first).to_owned());
    }
    if let Some((home, _)) = repos.iter().find(|(_, home)| *home) {
        return Some((*home).to_owned());
    }
    let paths: Vec<std::path::PathBuf> = repos.iter().map(|(p, _)| p.into()).collect();
    Some(
        crate::repos::home::shared_folder(&paths)
            .map_or_else(|| (*first).to_owned(), |f| f.display().to_string()),
    )
}

/// One group of cards, in board order (SDD §7.5): the statuses of one of [`StatusSet::BOARD`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnSnapshot {
    pub column: StatusSet,
    pub cards: Vec<Ticket>,
}

/// A project's board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSnapshot {
    pub project: ProjectInfo,
    /// The six groups, left to right (the board draws the human check and the Delivery as one Review column,
    /// d0087, d0108).
    pub columns: Vec<ColumnSnapshot>,
}

impl BoardSnapshot {
    /// Every ticket on the board, in no particular order.
    pub fn tickets(&self) -> impl Iterator<Item = &Ticket> {
        self.columns.iter().flat_map(|c| c.cards.iter())
    }

    pub fn ticket(&self, key: &TicketKey) -> Option<&Ticket> {
        self.tickets().find(|t| &t.key == key)
    }
}

/// Builds the columns from a project's tickets.
pub fn columns(tickets: &[Ticket]) -> Vec<ColumnSnapshot> {
    StatusSet::BOARD
        .iter()
        .map(|column| {
            let order = sort_column(*column, tickets);
            let pick = |keys: &[TicketKey]| {
                keys.iter()
                    .filter_map(|k| tickets.iter().find(|t| &t.key == k).cloned())
                    .collect()
            };
            ColumnSnapshot {
                column: *column,
                cards: pick(&order.cards),
            }
        })
        .collect()
}

impl Board {
    pub async fn board_snapshot(&self, project: &str) -> Result<BoardSnapshot, BoardError> {
        let mut tickets = self.tickets(project).await?;
        let project = self.project(project).await?;
        if project.repos.len() > 1 {
            self.mark_changed_repos(&mut tickets).await;
        }
        Ok(BoardSnapshot {
            project: self.project_info(&project, &tickets).await?,
            columns: columns(&tickets),
        })
    }

    /// Marks the repos each card that counts them changed ([`super::tickets::TicketRepoInfo::changed`]): a several-repo
    /// project's tickets in its human check, whose card reads "Ready for you · 3 repos" (frame D2-C). Asked of git
    /// ([`crate::repos::tickets::changed`]); a ticket git can't read keeps no marks.
    async fn mark_changed_repos(&self, tickets: &mut [Ticket]) {
        let Ok(git) = self.git() else {
            return;
        };
        for ticket in tickets
            .iter_mut()
            .filter(|t| t.status.set().board_group() == StatusSet::HumanCheck)
        {
            let Ok(changed) =
                crate::repos::tickets::changed(self.store.pool(), git, &ticket.id).await
            else {
                continue;
            };
            for repo in &mut ticket.repos {
                repo.changed = changed.iter().any(|c| c.repo_id == repo.repo);
            }
        }
    }

    /// Every project with its counts, oldest first.
    pub async fn project_infos(&self) -> Result<Vec<ProjectInfo>, BoardError> {
        let mut infos = Vec::new();
        for project in self.projects().await? {
            let tickets = self.tickets(&project.key).await?;
            infos.push(self.project_info(&project, &tickets).await?);
        }
        Ok(infos)
    }

    pub async fn project_info_of(&self, key: &str) -> Result<ProjectInfo, BoardError> {
        let project = self.project(key).await?;
        let tickets = self.tickets(key).await?;
        self.project_info(&project, &tickets).await
    }

    async fn project_info(
        &self,
        project: &Project,
        tickets: &[Ticket],
    ) -> Result<ProjectInfo, BoardError> {
        // Tickets with an agent working, once each: a session kept while its ticket waits for review isn't running, nor an
        // agent waiting for you (a delivery skill turn's prompt included, tuq 044).
        let live: Vec<crate::store::agents::LiveRow> = sqlx::query_as(
            "SELECT s.id, t.id, t.state, s.kind, f.kind, f.state, f.automatic
             FROM sessions s JOIN tickets t ON t.id = s.ticket_id
             LEFT JOIN pr_flows f ON f.ticket_id = t.id
             WHERE t.project_id = ? AND s.ended_at IS NULL",
        )
        .bind(&project.id)
        .fetch_all(self.store.pool())
        .await?;
        let working = live
            .into_iter()
            .filter_map(crate::store::agents::LiveSession::of_row)
            .filter(|live| live.works_now(self.session_prompts()))
            .map(|live| live.ticket_id)
            .collect::<std::collections::HashSet<_>>()
            .len();
        // The project's needs-you count (ATT-10): the same items Needs you lists for it.
        let flow = self.effective_flow(&project.key).await?;
        let needs_you = needs_you_items_with(
            &[ProjectTickets {
                key: &project.key,
                name: &project.name,
                tickets,
                flow: &flow,
            }],
            now_ms(),
            &self.limit_stops().snapshot(),
        )
        .len();
        let mut repos = Vec::with_capacity(project.repos.len());
        for repo in &project.repos {
            let mut info = crate::repos::RepoInfo::from(repo);
            info.also_in =
                crate::repos::also_in(self.store.pool(), &project.id, &repo.path).await?;
            repos.push(info);
        }
        Ok(ProjectInfo {
            key: project.key.clone(),
            name: project.name.clone(),
            repos,
            agents_working: u32::try_from(working).unwrap_or(0),
            needs_you: u32::try_from(needs_you).unwrap_or(u32::MAX),
            paused_since: project.paused_since,
            paused_by: project.paused_by,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project's folder: its one repo; with several, the home's checkout, else the folder they share, else its
    /// first repo.
    #[test]
    fn a_project_folder_is_its_home_else_the_folder_its_repos_share() {
        let one = [("/code/shop-web", false)];
        assert_eq!(project_folder(one).as_deref(), Some("/code/shop-web"));
        let shared = [
            ("/code/shop/backend", false),
            ("/code/shop/frontend", false),
        ];
        // The shared folder is built from the repos' path parts, so it reads with the platform's separator.
        let shop = "/code/shop".replace('/', std::path::MAIN_SEPARATOR_STR);
        assert_eq!(project_folder(shared), Some(shop));
        let home = [("/code/shop/backend", false), ("/code/shop", true)];
        assert_eq!(project_folder(home).as_deref(), Some("/code/shop"));
        let apart = [("/srv/backend", false), ("/opt/frontend", false)];
        assert_eq!(project_folder(apart).as_deref(), Some("/srv/backend"));
    }
}
