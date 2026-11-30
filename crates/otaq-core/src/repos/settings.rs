//! A repo's own settings (137): what runs in its folder or names its files. Stored in `project_repos.settings_json`;
//! the rest of a project's settings (Notes, env vars, Let finished tickets answer, the board view, ticket resources)
//! stay the project's.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::SqliteExecutor;

use crate::board::settings::RunApp;
use crate::store::StoreError;

/// The keys of a project's settings document that belong to a repo (137): setup command, merge check, apps (and the
/// one `run_command`/`open_url` older settings stored), env files, warm builds.
pub const REPO_KEYS: &[&str] = &[
    "setup_command",
    "merge_check",
    "apps",
    "run_command",
    "open_url",
    "run_command_set_by",
    "env_files",
    "warm_builds",
];

/// A repo's own settings (137).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoSettings {
    /// Runs in the repo's worktree when a ticket starts.
    pub setup_command: String,
    /// The command Local merge runs on the merged result before the target moves (d0120).
    pub merge_check: Option<String>,
    /// The repo's apps, each run in its worktree with its own port.
    pub apps: Vec<RunApp>,
    /// Files copied from the repo's checkout into each worktree, relative to its root.
    pub env_files: Vec<String>,
    /// "Start new worktrees from a warm build" (WRM-05). On by default.
    pub warm_builds: bool,
}

impl Default for RepoSettings {
    fn default() -> Self {
        Self {
            setup_command: String::new(),
            merge_check: None,
            apps: Vec::new(),
            env_files: Vec::new(),
            warm_builds: true,
        }
    }
}

impl RepoSettings {
    /// Reads a stored document, field by field: a bad value reads as its default, older settings' one run command as
    /// the one app.
    pub fn read(json: &str) -> Self {
        let value: Value = serde_json::from_str(json).unwrap_or_default();
        crate::board::settings::read_settings(crate::board::settings::with_apps(value))
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("repo settings serialize")
    }
}

/// Splits a project's whole settings document into what stays the project's and what is the repo's ([`REPO_KEYS`]).
pub fn split(value: Value) -> (Value, Value) {
    let Value::Object(mut project) = value else {
        return (value, Value::Object(Map::new()));
    };
    let mut repo = Map::new();
    for key in REPO_KEYS {
        if let Some(v) = project.remove(*key) {
            repo.insert((*key).to_owned(), v);
        }
    }
    (Value::Object(project), Value::Object(repo))
}

/// A project's settings document with a repo's settings in it: its keys over the project's. A project document that
/// still holds repo keys is read as it is.
pub fn joined(project: Value, repo: Value) -> Value {
    let mut project = match project {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    // After 0130 the project's document holds none of the repo's keys. One that does anyway was written in the
    // older shape, whole: it reads as it did, and the next save splits it.
    if REPO_KEYS.iter().any(|key| project.contains_key(*key)) {
        return Value::Object(project);
    }
    if let Value::Object(repo) = repo {
        for (key, v) in repo {
            if REPO_KEYS.contains(&key.as_str()) {
                project.insert(key, v);
            }
        }
    }
    Value::Object(project)
}

/// A repo's stored settings document; `{}` for an unknown repo.
pub(crate) async fn stored_json(
    e: impl SqliteExecutor<'_>,
    repo_id: &str,
) -> Result<String, StoreError> {
    let json: Option<String> =
        sqlx::query_scalar("SELECT settings_json FROM project_repos WHERE id = ?")
            .bind(repo_id)
            .fetch_optional(e)
            .await?;
    Ok(json.unwrap_or_else(|| "{}".to_owned()))
}

/// Stores a repo's settings document.
pub(crate) async fn write_json(
    e: impl SqliteExecutor<'_>,
    repo_id: &str,
    value: &Value,
) -> Result<(), StoreError> {
    sqlx::query("UPDATE project_repos SET settings_json = ? WHERE id = ?")
        .bind(value.to_string())
        .bind(repo_id)
        .execute(e)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_project_document_splits_into_the_project_and_the_repo_and_joins_back() {
        let whole = json!({
            "setup_command": "npm ci", "env_files": [".env"], "warm_builds": false, "merge_check": "npm test",
            "apps": [{"name": "app", "command": "npm start", "open_url": ""}],
            "project_notes": "Be kind", "env_vars": [], "let_finished_tickets_answer": true, "resource_create": "x",
        });
        let (project, repo) = split(whole.clone());
        assert_eq!(
            project,
            json!({"project_notes": "Be kind", "env_vars": [], "let_finished_tickets_answer": true, "resource_create": "x"})
        );
        assert_eq!(repo["setup_command"], "npm ci");
        assert_eq!(repo["warm_builds"], false);
        assert_eq!(joined(project, repo.clone()), whole);
        // A project document in the older shape reads whole, the repo's aside.
        let older = json!({"setup_command": "make", "project_notes": "Be kind"});
        assert_eq!(joined(older.clone(), repo), older);
    }

    #[test]
    fn older_settings_read_their_one_run_command_as_the_one_app() {
        let settings = RepoSettings::read(
            r#"{"run_command": "npm start", "open_url": "http://localhost:$PORT", "warm_builds": "bad"}"#,
        );
        assert_eq!(settings.apps.len(), 1);
        assert_eq!(settings.apps[0].command, "npm start");
        assert!(settings.warm_builds);
    }
}
