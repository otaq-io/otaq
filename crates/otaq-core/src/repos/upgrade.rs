//! The rest of migration 0130, which SQL can't do: each repo the migration made from a project is named after its
//! folder and takes its project's repo settings (137). Ticket resources run in the first repo until the project
//! names another (`ProjectSettings::resources_run_in`, absent here). Once: a repo it named has a name, and a start cut
//! short before its transaction leaves it to the next.

use serde_json::Value;

use super::settings::split;
use super::{folder_name, free_name};
use crate::store::{Store, StoreError};

/// Names the unnamed repos and moves their project's repo settings into them, in one transaction.
pub async fn name_repos_and_split_settings(store: &Store) -> Result<(), StoreError> {
    let unnamed: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, project_id, path FROM project_repos WHERE name = '' ORDER BY position",
    )
    .fetch_all(store.pool())
    .await?;
    if unnamed.is_empty() {
        return Ok(());
    }
    let mut tx = store.begin_write().await?;
    for (repo_id, project_id, path) in unnamed {
        let taken: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM project_repos WHERE project_id = ? AND name <> ''",
        )
        .bind(&project_id)
        .fetch_all(&mut *tx)
        .await?;
        let json: Option<String> =
            sqlx::query_scalar("SELECT settings_json FROM projects WHERE id = ?")
                .bind(&project_id)
                .fetch_optional(&mut *tx)
                .await?;
        let whole: Value = json
            .as_deref()
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
        let (project, repo) = split(whole);
        sqlx::query("UPDATE project_repos SET name = ?, settings_json = ? WHERE id = ?")
            .bind(free_name(&folder_name(&path), &taken))
            .bind(repo.to_string())
            .bind(&repo_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE projects SET settings_json = ? WHERE id = ?")
            .bind(project.to_string())
            .bind(&project_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
