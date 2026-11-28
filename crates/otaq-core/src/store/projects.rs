//! Thin access to the `projects` table. Validation and key rules live in `board::projects` (T-0021).

use sqlx::FromRow;

use super::{Store, StoreError, new_id, now_ms};

#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct Project {
    pub id: String,
    pub key: String,
    pub name: String,
    pub next_ticket_number: i64,
    pub settings_json: String,
    pub created_at: i64,
    /// Since when the project is paused (PAU-01, d0112), `None` while it runs. Read and written by
    /// [`crate::agents::pause`].
    pub paused_since: Option<i64>,
    /// How it was paused (d0112 2026-10-27), `None` while it runs.
    pub paused_by: Option<crate::agents::pause::PauseKind>,
    /// Its git repos, in order (tuq 121): never empty. Read and written by [`crate::repos`].
    #[sqlx(skip)]
    pub repos: Vec<crate::repos::Repo>,
}

impl Project {
    /// The project's repo while it has one (every project until a second repo can be added): what the callers that
    /// work on one repo read. Work across repos goes over [`Self::repos`].
    pub fn one_repo(&self) -> &crate::repos::Repo {
        self.repos
            .first()
            .expect("a project has at least one repo (the store refuses one without)")
    }

    /// The project's own folder ([`crate::board::snapshot::ProjectInfo::folder`]): its one repo; with several, the
    /// home's checkout, else the folder its repos share, else its first repo.
    pub fn folder(&self) -> std::path::PathBuf {
        crate::board::snapshot::project_folder(self.repos.iter().map(|r| (r.path.as_str(), r.home)))
            .unwrap_or_default()
            .into()
    }

    /// The project as seen from one of its repos: the same project with only that repo, so what works on a project's
    /// one repo (its warm build stock, a worktree's seeding) works on that repo. `None` for a repo it doesn't have.
    pub fn for_repo(&self, repo_id: &str) -> Option<Self> {
        let repo = self.repos.iter().find(|r| r.id == repo_id)?.clone();
        Some(Self {
            repos: vec![repo],
            ..self.clone()
        })
    }
}

#[derive(Debug, Clone)]
pub struct NewProject {
    pub key: String,
    pub name: String,
    pub repo_path: String,
    pub base_branch: String,
}

impl Store {
    /// Stores a new project on the shipped default flow, its version 1 (FLW-01).
    pub async fn insert_project(&self, new: &NewProject) -> Result<Project, StoreError> {
        let id = new_id();
        let mut tx = self.begin_write().await?;
        sqlx::query("INSERT INTO projects (id, key, name, created_at) VALUES (?, ?, ?, ?)")
            .bind(&id)
            .bind(&new.key)
            .bind(&new.name)
            .bind(now_ms())
            .execute(&mut *tx)
            .await?;
        crate::repos::insert_in(&mut tx, &id, &new.repo_path, &new.base_branch).await?;
        Self::insert_flow_version_in(
            &mut tx,
            &id,
            &crate::flow::NewFlowVersion::default_for_new_project(),
        )
        .await?;
        tx.commit().await?;
        self.project(&id)
            .await?
            .ok_or(StoreError::Database(sqlx::Error::RowNotFound))
    }

    pub async fn project(&self, id: &str) -> Result<Option<Project>, StoreError> {
        let row: Option<Project> = sqlx::query_as("SELECT * FROM projects WHERE id = ?")
            .bind(id)
            .fetch_optional(self.pool())
            .await?;
        self.with_repos(row).await
    }

    pub async fn project_by_key(&self, key: &str) -> Result<Option<Project>, StoreError> {
        let row: Option<Project> = sqlx::query_as("SELECT * FROM projects WHERE key = ?")
            .bind(key)
            .fetch_optional(self.pool())
            .await?;
        self.with_repos(row).await
    }

    /// Every project, oldest first.
    pub async fn projects(&self) -> Result<Vec<Project>, StoreError> {
        let mut projects: Vec<Project> =
            sqlx::query_as("SELECT * FROM projects ORDER BY created_at, key")
                .fetch_all(self.pool())
                .await?;
        let mut repos = crate::repos::all(self.pool()).await?;
        for project in &mut projects {
            let (own, rest): (Vec<_>, Vec<_>) =
                repos.into_iter().partition(|r| r.project_id == project.id);
            project.repos = own;
            repos = rest;
            if project.repos.is_empty() {
                return Err(StoreError::Database(sqlx::Error::RowNotFound));
            }
        }
        Ok(projects)
    }

    /// A project row with its repos; one without any is refused (a project keeps at least one).
    async fn with_repos(&self, row: Option<Project>) -> Result<Option<Project>, StoreError> {
        let Some(mut project) = row else {
            return Ok(None);
        };
        project.repos = crate::repos::list(self.pool(), &project.id).await?;
        if project.repos.is_empty() {
            return Err(StoreError::Database(sqlx::Error::RowNotFound));
        }
        Ok(Some(project))
    }

    /// Changes the editable fields: the name, and the base branch of its repo while it has one (Project settings;
    /// `None` keeps it). The key never changes (d0029).
    pub async fn update_project(
        &self,
        id: &str,
        name: &str,
        base_branch: Option<&str>,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_write().await?;
        sqlx::query("UPDATE projects SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if let Some(base_branch) = base_branch
            && let [only] = crate::repos::list(&mut *tx, id).await?.as_slice()
        {
            crate::repos::set_base_branch(&mut *tx, &only.id, base_branch).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deletes the project row; its tickets, sessions and everything hanging off them go with it (ON DELETE
    /// CASCADE). Never touches the repository.
    pub async fn delete_project(&self, id: &str) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM projects WHERE id = ?")
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }
}
