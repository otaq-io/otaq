//! A project's git repos and a ticket's git state in each (tuq 121, 123, 133, 137; tech spec several-repos, "Repos
//! become rows"). This module owns `project_repos` and `ticket_repos`: nothing else reads or writes them.
//!
//! A project is a list of repos, a one-repo project a list of one; a ticket has one row per repo of its project, made
//! when the ticket is created. What a ticket "changed" is never stored: [`changed`] asks git (commits beyond the base,
//! or uncommitted files).

pub mod config;
pub mod heads;
pub mod home;
pub mod hooks;
pub mod inside;
pub mod room;
pub mod settings;
pub mod tickets;
pub mod upgrade;

use std::path::Path;

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Sqlite, SqliteExecutor, Transaction};

use crate::git::Git;
use crate::store::{Store, StoreError, new_id, now_ms};

pub use heads::{Heads, RepoHead};
pub use settings::RepoSettings;
pub use tickets::{TicketRepo, changed};

/// One repo of a project: a row of `project_repos`.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct Repo {
    pub id: String,
    pub project_id: String,
    /// Its folder's name unless renamed (`backend`); unique in its project.
    pub name: String,
    /// The user's checkout.
    pub path: String,
    /// The branch tickets start from and merge into, unless a ticket picks another (d0051).
    pub base_branch: String,
    /// Holds the project's shared files (121).
    pub home: bool,
    /// The repo's own settings (137), read with [`settings`].
    pub settings_json: String,
    /// The names of its MCP servers switched off (140), JSON.
    pub mcp_off_json: String,
    pub position: i64,
    /// When it was removed from its project (133): its row stays for the tickets that started with it.
    pub removed_at: Option<i64>,
    pub created_at: i64,
}

impl Repo {
    /// A repo not stored yet, at `path` on `base_branch`, named after its folder, with default settings: what a
    /// value built in memory (a test's project) holds.
    pub fn unsaved(
        project_id: &str,
        path: impl Into<String>,
        base_branch: impl Into<String>,
    ) -> Self {
        let path = path.into();
        Self {
            id: format!("{project_id}-repo"),
            project_id: project_id.to_owned(),
            name: folder_name(&path),
            path,
            base_branch: base_branch.into(),
            home: false,
            settings_json: "{}".to_owned(),
            mcp_off_json: "[]".to_owned(),
            position: 0,
            removed_at: None,
            created_at: 0,
        }
    }
}

/// A repo as the protocol carries it: `ProjectInfo.repos` (tech spec decision 9).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub base_branch: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
    /// The keys of the other projects that have this repo too, oldest first (138): Project settings' "frontend is also
    /// in SHOP". Nothing is shared between them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_in: Vec<String>,
}

impl RepoInfo {
    /// A repo at `path` on `base_branch`, named after its folder, with no id: what a view or a test that shows one
    /// repo builds.
    pub fn at(path: impl Into<String>, base_branch: impl Into<String>) -> Self {
        let path = path.into();
        Self {
            id: String::new(),
            name: folder_name(&path),
            path,
            base_branch: base_branch.into(),
            home: false,
            also_in: Vec::new(),
        }
    }
}

impl From<&Repo> for RepoInfo {
    /// Without [`RepoInfo::also_in`], which [`also_in`] reads.
    fn from(repo: &Repo) -> Self {
        Self {
            id: repo.id.clone(),
            name: repo.name.clone(),
            path: repo.path.clone(),
            base_branch: repo.base_branch.clone(),
            home: repo.home,
            also_in: Vec::new(),
        }
    }
}

/// What [`add`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddRepo {
    Added(Box<Repo>),
    /// The folder isn't inside a git repository (121).
    NotAGitRepo,
    /// The project has this repo already. Another project having it is fine (138).
    AlreadyInThisProject,
}

/// What [`remove`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveRepo {
    Removed,
    /// Open tickets changed it: their keys (133).
    ChangedBy(Vec<String>),
    /// It is the project's only repo: a project keeps at least one.
    LastRepo,
}

/// Every repo of a project, in its order.
pub async fn list(e: impl SqliteExecutor<'_>, project_id: &str) -> Result<Vec<Repo>, StoreError> {
    Ok(sqlx::query_as(
        "SELECT * FROM project_repos WHERE project_id = ? AND removed_at IS NULL ORDER BY position, created_at",
    )
    .bind(project_id)
    .fetch_all(e)
    .await?)
}

/// Every row of a project, removed repos too: for names and positions, which a removed repo keeps.
async fn with_removed(
    e: impl SqliteExecutor<'_>,
    project_id: &str,
) -> Result<Vec<Repo>, StoreError> {
    Ok(sqlx::query_as(
        "SELECT * FROM project_repos WHERE project_id = ? ORDER BY position, created_at",
    )
    .bind(project_id)
    .fetch_all(e)
    .await?)
}

/// Every repo of every project, in each project's order: for listing many projects at once.
pub async fn all(e: impl SqliteExecutor<'_>) -> Result<Vec<Repo>, StoreError> {
    Ok(
        sqlx::query_as(
            "SELECT * FROM project_repos WHERE removed_at IS NULL ORDER BY project_id, position, created_at",
        )
            .fetch_all(e)
            .await?,
    )
}

/// Each project's Project agent folder ([`room::project_agent_folder`]), by project id: its home repo's checkout, else
/// its first repo's. Where a session of the project's own (no ticket) starts.
pub async fn project_agent_paths(
    e: impl SqliteExecutor<'_>,
) -> Result<std::collections::HashMap<String, String>, StoreError> {
    let mut out = std::collections::HashMap::new();
    for repo in all(e).await? {
        if repo.home {
            out.insert(repo.project_id, repo.path);
        } else {
            out.entry(repo.project_id).or_insert(repo.path);
        }
    }
    Ok(out)
}

/// One repo by id.
pub async fn repo(e: impl SqliteExecutor<'_>, id: &str) -> Result<Option<Repo>, StoreError> {
    Ok(sqlx::query_as("SELECT * FROM project_repos WHERE id = ?")
        .bind(id)
        .fetch_optional(e)
        .await?)
}

/// The keys of the projects other than `project_id` that have the repo at `path`, oldest first (138).
pub async fn also_in(
    e: impl SqliteExecutor<'_>,
    project_id: &str,
    path: &str,
) -> Result<Vec<String>, StoreError> {
    Ok(sqlx::query_scalar(
        "SELECT p.key FROM project_repos r JOIN projects p ON p.id = r.project_id
         WHERE r.path = ? AND r.project_id <> ? AND r.removed_at IS NULL
         ORDER BY p.created_at, p.key",
    )
    .bind(path)
    .bind(project_id)
    .fetch_all(e)
    .await?)
}

/// A repo's name from its folder: `~/code/backend` is `backend`. Either OS's separators.
pub fn folder_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let name = trimmed.rsplit(['/', '\\']).next().unwrap_or_default();
    if name.is_empty() || name.ends_with(':') {
        "repo".to_owned()
    } else {
        name.to_owned()
    }
}

/// `name`, or `name-2`, `name-3`… when the project has a repo called that.
fn free_name(name: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == name) {
        return name.to_owned();
    }
    (2..)
        .map(|n| format!("{name}-{n}"))
        .find(|candidate| !taken.iter().any(|t| t == candidate))
        .expect("a free name")
}

/// Adds the repo at `path` to a project inside the caller's transaction, named after its folder, last in its list:
/// a new project's first repo, or one more. No checks: [`add`] makes them.
pub async fn insert_in(
    tx: &mut Transaction<'_, Sqlite>,
    project_id: &str,
    path: &str,
    base_branch: &str,
) -> Result<Repo, StoreError> {
    // A removed repo's name stays taken: tickets that kept their row in it still show it by name.
    let existing = with_removed(&mut **tx, project_id).await?;
    let taken: Vec<String> = existing.iter().map(|r| r.name.clone()).collect();
    let position = existing.iter().map(|r| r.position + 1).max().unwrap_or(0);
    let id = new_id();
    sqlx::query(
        "INSERT INTO project_repos (id, project_id, name, path, base_branch, position, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(project_id)
    .bind(free_name(&folder_name(path), &taken))
    .bind(path)
    .bind(base_branch)
    .bind(position)
    .bind(now_ms())
    .execute(&mut **tx)
    .await?;
    repo(&mut **tx, &id)
        .await?
        .ok_or(StoreError::Database(sqlx::Error::RowNotFound))
}

/// A repo's path as it is stored: its real path ([`crate::paths::canonical`]: links resolved, `C:\Users\…` on
/// Windows), as Add project stores its repo; the path as given when it can't be resolved.
pub(crate) fn stored_path(path: &Path) -> String {
    crate::paths::canonical(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

/// Whether a stored repo path and `root` (from [`stored_path`]) are the same folder: equal, or the same once the
/// stored one is resolved too (a row stored before paths were, `C:/Users/…`).
fn same_path(stored: &str, root: &str) -> bool {
    stored == root || stored_path(Path::new(stored)) == root
}

/// Adds the git repository at `path` to a project (133): refused for a folder that isn't in a git repository and for a
/// repo the project has; another project having it is fine (138). Its base branch is the remote's default, else the
/// one checked out there (`main` on a detached HEAD). An open ticket that hasn't started yet gets a row in it, so it
/// sees the repo when it starts; a started ticket keeps the repos it started with.
pub async fn add(
    store: &Store,
    git: &Git,
    project_id: &str,
    path: &Path,
) -> Result<AddRepo, StoreError> {
    if !git.is_repo(path).await {
        return Ok(AddRepo::NotAGitRepo);
    }
    let Ok(root) = git.repo_root(path).await else {
        return Ok(AddRepo::NotAGitRepo);
    };
    // Stored as Add project stores its repo: links resolved, in the platform's own form (git answers
    // `C:/Users/…` on Windows, which no tool's trust or the UI's `~` matches).
    let root = stored_path(&root);
    if list(store.pool(), project_id)
        .await?
        .iter()
        .any(|r| same_path(&r.path, &root))
    {
        return Ok(AddRepo::AlreadyInThisProject);
    }
    let base = base_branch_of(git, Path::new(&root)).await;
    let removed = with_removed(store.pool(), project_id)
        .await?
        .into_iter()
        .find(|r| same_path(&r.path, &root));
    let mut tx = store.begin_write().await?;
    let repo = match removed {
        // Removed before: the same row comes back, last in the list and as a repo just added (its settings went with
        // it, 137), so the tickets that kept their row in it still name it.
        Some(old) => {
            let position: i64 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(position) + 1, 0) FROM project_repos WHERE project_id = ? AND removed_at IS NULL",
            )
            .bind(project_id)
            .fetch_one(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE project_repos SET removed_at = NULL, home = FALSE, base_branch = ?, position = ?,
                        settings_json = '{}', mcp_off_json = '[]'
                 WHERE id = ?",
            )
            .bind(&base)
            .bind(position)
            .bind(&old.id)
            .execute(&mut *tx)
            .await?;
            repo(&mut *tx, &old.id)
                .await?
                .ok_or(StoreError::Database(sqlx::Error::RowNotFound))?
        }
        None => insert_in(&mut tx, project_id, &root, &base).await?,
    };
    sqlx::query(
        "INSERT OR IGNORE INTO ticket_repos (ticket_id, repo_id, base_branch)
         SELECT t.id, ?, ? FROM tickets t
         WHERE t.project_id = ? AND t.state NOT IN ('merged', 'closed_not_merged', 'merged_into')
           AND NOT EXISTS (SELECT 1 FROM ticket_repos tr WHERE tr.ticket_id = t.id
                           AND (tr.branch_name IS NOT NULL OR tr.worktree_path IS NOT NULL))",
    )
    .bind(&repo.id)
    .bind(&repo.base_branch)
    .bind(project_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(AddRepo::Added(Box::new(repo)))
}

/// A repo's base branch as adding detects it: the remote's default, else the branch checked out, else `main`.
pub async fn base_branch_of(git: &Git, root: &Path) -> String {
    if let Ok(Some(branch)) = git.origin_head(root).await {
        return branch;
    }
    git.current_branch(root)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| "main".to_owned())
}

/// Removes a repo from its project (133): refused while an open ticket changed it ([`changed`]) and for the project's
/// only repo ([`removal`]). The row stays, marked removed: it leaves the project's repos ([`list`]) and new tickets,
/// but a ticket that started with it keeps its row there (a running one keeps working in it; a Done one keeps its
/// merge, PR and landed state), and the room's cleanup finds its worktree through [`tickets::of_ticket`]. An open
/// ticket that hasn't started loses its row, since it never started with it. Nothing in the repo's folder is touched;
/// its settings go with it (137).
pub async fn remove(store: &Store, git: &Git, repo_id: &str) -> Result<RemoveRepo, StoreError> {
    let outcome = removal(store, git, repo_id).await?;
    if outcome == RemoveRepo::Removed {
        let mut tx = store.begin_write().await?;
        sqlx::query(
            "UPDATE project_repos SET removed_at = ?, home = FALSE WHERE id = ? AND removed_at IS NULL",
        )
        .bind(now_ms())
        .bind(repo_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM ticket_repos WHERE repo_id = ? AND ticket_id IN (
                 SELECT t.id FROM tickets t
                 WHERE t.state NOT IN ('merged', 'closed_not_merged', 'merged_into')
                   AND NOT EXISTS (SELECT 1 FROM ticket_repos tr WHERE tr.ticket_id = t.id
                                   AND (tr.branch_name IS NOT NULL OR tr.worktree_path IS NOT NULL)))",
        )
        .bind(repo_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    Ok(outcome)
}

/// Marks a repo as its project's home, or unmarks it (121, 133). A project has one home at most: marking one unmarks
/// any other.
pub async fn set_home(store: &Store, repo_id: &str, home: bool) -> Result<(), StoreError> {
    let Some(repo) = repo(store.pool(), repo_id)
        .await?
        .filter(|r| r.removed_at.is_none())
    else {
        return Ok(());
    };
    let mut tx = store.begin_write().await?;
    if home {
        sqlx::query("UPDATE project_repos SET home = FALSE WHERE project_id = ? AND id <> ?")
            .bind(&repo.project_id)
            .bind(&repo.id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE project_repos SET home = ? WHERE id = ?")
        .bind(home)
        .bind(&repo.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Whether a repo can be removed from its project now (133), without removing it: [`RemoveRepo::Removed`] when it can
/// (or is gone already), else why not.
pub async fn removal(store: &Store, git: &Git, repo_id: &str) -> Result<RemoveRepo, StoreError> {
    let Some(repo) = repo(store.pool(), repo_id)
        .await?
        .filter(|r| r.removed_at.is_none())
    else {
        return Ok(RemoveRepo::Removed);
    };
    if list(store.pool(), &repo.project_id).await?.len() <= 1 {
        return Ok(RemoveRepo::LastRepo);
    }
    let open: Vec<(String, String)> = sqlx::query_as(
        "SELECT t.id, p.key || '-' || t.number FROM tickets t JOIN projects p ON p.id = t.project_id
         WHERE t.project_id = ? AND t.state NOT IN ('merged', 'closed_not_merged', 'merged_into')
         ORDER BY t.number",
    )
    .bind(&repo.project_id)
    .fetch_all(store.pool())
    .await?;
    let mut by = Vec::new();
    for (ticket_id, key) in open {
        if changed(store.pool(), git, &ticket_id)
            .await?
            .iter()
            .any(|r| r.repo_id == repo.id)
        {
            by.push(key);
        }
    }
    if by.is_empty() {
        Ok(RemoveRepo::Removed)
    } else {
        Ok(RemoveRepo::ChangedBy(by))
    }
}

/// Changes a repo's base branch (Project settings → Base branch).
pub async fn set_base_branch(
    e: impl SqliteExecutor<'_>,
    repo_id: &str,
    base_branch: &str,
) -> Result<(), StoreError> {
    sqlx::query("UPDATE project_repos SET base_branch = ? WHERE id = ?")
        .bind(base_branch)
        .bind(repo_id)
        .execute(e)
        .await?;
    Ok(())
}

/// A repo's own settings (137). Unknown or bad values read as their defaults.
pub async fn settings(
    e: impl SqliteExecutor<'_>,
    repo_id: &str,
) -> Result<RepoSettings, StoreError> {
    let json = settings::stored_json(e, repo_id).await?;
    Ok(RepoSettings::read(&json))
}

/// Stores a repo's own settings (137).
pub async fn set_settings(
    e: impl SqliteExecutor<'_>,
    repo_id: &str,
    repo_settings: &RepoSettings,
) -> Result<(), StoreError> {
    settings::write_json(e, repo_id, &repo_settings.to_value()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repo_is_named_after_its_folder_on_either_os() {
        assert_eq!(folder_name("/Users/me/code/backend"), "backend");
        assert_eq!(folder_name("/Users/me/code/backend/"), "backend");
        assert_eq!(folder_name(r"C:\Users\me\code\shop-web"), "shop-web");
        assert_eq!(folder_name(r"C:\"), "repo");
        assert_eq!(folder_name("/"), "repo");
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let taken = vec!["web".to_owned(), "web-2".to_owned()];
        assert_eq!(free_name("api", &taken), "api");
        assert_eq!(free_name("web", &taken), "web-3");
    }
}
