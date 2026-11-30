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

/// Repo paths stored in git's form on Windows (`C:/Users/me/shop/frontend`: Settings → Add repo and a home Otaq
/// made stored `git rev-parse --show-toplevel` as it answered, before [`super::stored_path`]) take the form Add
/// project stores (`C:\Users\me\shop\frontend`), so every tool's trust and the UI's `~` match them. At every start,
/// and cheap: only rows with a `/` right after a drive letter are read. Nothing on macOS and Linux.
pub async fn store_repo_paths_in_windows_form(store: &Store) -> Result<(), StoreError> {
    if !cfg!(windows) {
        return Ok(());
    }
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT id, path FROM project_repos WHERE path LIKE '_:/%'")
            .fetch_all(store.pool())
            .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let mut tx = store.begin_write().await?;
    for (id, path) in rows {
        let Some(windows) = windows_form(&path) else {
            continue;
        };
        // The real path when the folder is there (links resolved, as Add project stores it), else the same path with
        // Windows' separators.
        let at = std::path::Path::new(&windows);
        let fixed = match at.is_dir() {
            true => super::stored_path(at),
            false => windows.clone(),
        };
        tracing::info!(from = %path, to = %fixed, "a repo's path is stored in Windows' form");
        sqlx::query("UPDATE project_repos SET path = ? WHERE id = ?")
            .bind(&fixed)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// `C:/Users/me/shop` → `C:\Users\me\shop`; `None` for a path that isn't a drive path in git's form.
pub(crate) fn windows_form(path: &str) -> Option<String> {
    let b = path.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/';
    drive.then(|| path.replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_path_in_gits_form_takes_windows_separators() {
        assert_eq!(
            windows_form("C:/Users/me/sr-shop/frontend").as_deref(),
            Some(r"C:\Users\me\sr-shop\frontend")
        );
        assert_eq!(windows_form(r"C:\Users\me\sr-shop"), None);
        assert_eq!(windows_form("/home/me/shop"), None);
        assert_eq!(windows_form("C:"), None);
    }

    /// On Windows a path in git's form resolves to Add project's form: what [`super::super::add`] stores.
    #[cfg(windows)]
    #[test]
    fn a_forward_slash_path_is_stored_in_windows_form() {
        let tmp = tempfile::tempdir().unwrap();
        let git_form = tmp.path().display().to_string().replace('\\', "/");
        let stored = super::super::stored_path(std::path::Path::new(&git_form));
        assert!(!stored.contains('/'), "{stored}");
        assert!(!stored.starts_with(r"\\?\"), "{stored}");
        assert_eq!(
            stored,
            crate::paths::canonical(tmp.path())
                .unwrap()
                .display()
                .to_string()
        );
    }

    /// A repo reached through a link is stored at its real path, as Add project stores its repo.
    #[cfg(unix)]
    #[test]
    fn a_linked_repo_is_stored_at_its_real_path() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let stored = super::super::stored_path(&link);
        assert_eq!(
            stored,
            crate::paths::canonical(&real)
                .unwrap()
                .display()
                .to_string()
        );
        assert!(super::super::same_path(
            &link.display().to_string(),
            &stored
        ));
    }
}
