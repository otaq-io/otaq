//! Projects (PRJ-01…PRJ-04; d0023, d0024, d0029, d0059). A project is one git repository, added with nothing but
//! its folder. Adding reads the repository with git and writes nothing into it (d0023). The key is suggested
//! from the folder's name, can be edited while adding, and never changes afterwards (d0029). The base branch is
//! prefilled from the remote's default (`origin/HEAD`), or the current branch without a remote (d0059).
//!
//! A project is one or more git repos (tuq 121): it is added with its first, and Project settings → Repos adds more,
//! removes them (refused while an open ticket changed one, 133), and marks one as the home. A folder picked as a home
//! offers the git repos inside it ([`Board::repos_inside`]), and so does the repos' shared folder that isn't a git repo
//! (134). The rows are `repos`'s.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Board, BoardError, Refusal};
use crate::agent_tools::SetupOutcome;
use crate::domain::ProjectKey;
use crate::store::projects::{NewProject, Project};

/// What adding a folder would give: shown by the add-project form before the user confirms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderProbe {
    /// The repository's top folder; the project stores this.
    pub repo_path: String,
    /// The project's name: the repository folder's name.
    pub name: String,
    pub suggested_key: String,
    /// The detected base branch: the remote default, else the current branch.
    pub base_branch: String,
    /// The repository's branches, for the form's base-branch dropdown.
    #[serde(default)]
    pub branches: Branches,
}

/// Adds a project. `key` and `base_branch` default to the suggestions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddProject {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
}

/// A git repo inside a folder picked as a project's home (121), or inside the repos' shared folder (134): what Add
/// project offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundRepo {
    pub path: String,
    /// Its folder's name.
    pub name: String,
    /// Detected as adding detects it: the remote's default, else the branch checked out.
    pub base_branch: String,
}

/// A repository's branches, for the base-branch dropdown (d0051).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branches {
    /// Local branch names, sorted.
    pub local: Vec<String>,
    /// Remote-tracking branches as `origin/main`, sorted.
    pub remote: Vec<String>,
}

/// Changes to a project. A `key` different from the project's own is refused (d0029).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A one-repo project's base branch; with several repos each repo's is `project.repo_base`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl Board {
    /// Reads a folder for the add-project form: its repository, suggested key and base branch. Refuses a folder
    /// that isn't a git repository; one another project has is fine (138).
    pub async fn probe_folder(&self, path: &str) -> Result<FolderProbe, BoardError> {
        let root = self.repo_root(Path::new(path)).await?;
        // Another project having this repo is fine (138): each keeps its own settings, tickets and warm builds.
        let repo_path = root.display().to_string();
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| repo_path.clone());
        let taken: Vec<String> = self
            .store
            .projects()
            .await?
            .into_iter()
            .map(|p| p.key)
            .collect();
        Ok(FolderProbe {
            suggested_key: suggest_key(&name, &taken),
            base_branch: self.detect_base_branch(&root).await?,
            branches: self.repo_branches(&root).await?,
            repo_path,
            name,
        })
    }

    /// Adds a repository as a project (PRJ-01). Validates: a git repository (another project may have it, 138)
    /// and a key in the right format that no other project uses. Records the agent tools' trust for it ([`Self::add_project_trusted`]).
    pub async fn add_project(&self, add: &AddProject) -> Result<Project, BoardError> {
        Ok(self.add_project_trusted(add).await?.0)
    }

    /// [`Self::add_project`] with the outcome of recording the agent tools' trust for the repo once the project is
    /// stored (PRJ-06, d0085): `None` when no tool's config file was located. A `Failed` outcome never fails the
    /// add.
    pub async fn add_project_trusted(
        &self,
        add: &AddProject,
    ) -> Result<(Project, Option<SetupOutcome>), BoardError> {
        let probe = self.probe_folder(&add.path).await?;
        let key = add.key.clone().unwrap_or(probe.suggested_key);
        let key = ProjectKey::new(&key)
            .map_err(|e| BoardError::refused(Refusal::BadKey, e.to_string()))?;
        if let Some(other) = self.store.project_by_key(key.as_str()).await? {
            return Err(BoardError::refused(
                Refusal::KeyTaken,
                format!("{key} is already used by {}", other.name),
            ));
        }
        let base_branch = match &add.base_branch {
            Some(b) => non_empty_branch(b)?,
            None => probe.base_branch,
        };
        let project = self
            .store
            .insert_project(&NewProject {
                key: key.to_string(),
                name: probe.name,
                repo_path: probe.repo_path,
                base_branch,
            })
            .await?;
        tracing::info!(key = %project.key, repo = %project.one_repo().path, "project added");
        let trust = self
            .trust
            .record(&project.key, &project.one_repo().path)
            .await;
        Ok((project, trust))
    }

    /// The git repos inside a folder picked as a project's home (121), each with its detected base branch: Add project
    /// offers them as the project's repos. The folder needn't be a git repo itself when it holds some: it is then the
    /// repos' shared folder (134); a folder with no git repo in it or inside it is refused as not a git repository, and
    /// so is the user's home folder or a filesystem root that isn't one, without looking inside (134, refined
    /// 2026-11-30). Read only.
    pub async fn repos_inside(&self, path: &str) -> Result<Vec<FoundRepo>, BoardError> {
        let (home, in_a_repo) = match self.repo_root(Path::new(path)).await {
            Ok(root) => (root, true),
            Err(BoardError::Refused {
                code: Refusal::NotAGitRepo,
                message,
            }) => match crate::paths::canonical(Path::new(path)) {
                Ok(folder) if folder.is_dir() && !Self::too_wide(&folder) => (folder, false),
                _ => return Err(BoardError::refused(Refusal::NotAGitRepo, message)),
            },
            Err(e) => return Err(e),
        };
        let git = self.git()?;
        let folders = {
            let home = home.clone();
            tokio::task::spawn_blocking(move || crate::repos::inside::repos_inside(&home))
                .await
                .unwrap_or_default()
        };
        if !in_a_repo && folders.is_empty() {
            return Err(BoardError::refused(
                Refusal::NotAGitRepo,
                format!("{path} isn't a git repository and holds none"),
            ));
        }
        let mut found = Vec::new();
        for folder in folders {
            found.push(FoundRepo {
                name: crate::repos::folder_name(&folder.display().to_string()),
                base_branch: crate::repos::base_branch_of(git, &folder).await,
                path: folder.display().to_string(),
            });
        }
        Ok(found)
    }

    /// Adds a git repo to a project (Project settings → Repos → Add repo, 133): refused for a folder that isn't in a
    /// git repo and for a repo the project has; another project having it is fine (138). Records the agent tools'
    /// trust for its folder, as adding a project does.
    pub async fn add_repo(
        &self,
        key: &str,
        path: &str,
    ) -> Result<(crate::repos::Repo, Option<SetupOutcome>), BoardError> {
        let project = self.project(key).await?;
        let root = self.repo_root(Path::new(path)).await.map_err(|e| match e {
            BoardError::Refused {
                code: Refusal::NotAGitRepo,
                ..
            } => BoardError::refused(
                Refusal::NotAGitRepo,
                format!(
                    "{path} isn\u{2019}t a git repository. Choose a folder that has one, or run git init in it first."
                ),
            ),
            other => other,
        })?;
        let git = self.git()?;
        let repo = match crate::repos::add(&self.store, git, &project.id, &root).await? {
            crate::repos::AddRepo::Added(repo) => *repo,
            crate::repos::AddRepo::NotAGitRepo => {
                return Err(BoardError::refused(
                    Refusal::NotAGitRepo,
                    format!("{path} isn\u{2019}t a git repository"),
                ));
            }
            crate::repos::AddRepo::AlreadyInThisProject => {
                let name = crate::repos::folder_name(&root.display().to_string());
                return Err(BoardError::refused(
                    Refusal::AlreadyInProject,
                    format!("{name} is already in {}", project.name),
                ));
            }
        };
        tracing::info!(key = %project.key, repo = %repo.path, "repo added");
        crate::repos::home::refresh(&self.store, git, &project.id).await?;
        let trust = self.trust.record(&project.key, &repo.path).await;
        Ok((repo, trust))
    }

    /// Removes a repo from a project (133), or with `check_only` says whether it could be now without removing it.
    /// Refused while an open ticket changed it ("backend has changes in SHOP-40 and SHOP-42") and for the project's
    /// only repo. Nothing in the repo's folder is touched.
    pub async fn remove_repo(
        &self,
        key: &str,
        repo_id: &str,
        check_only: bool,
    ) -> Result<(), BoardError> {
        let project = self.project(key).await?;
        let repo = repo_of(&project, repo_id)?;
        let git = self.git()?;
        let outcome = if check_only {
            crate::repos::removal(&self.store, git, &repo.id).await?
        } else {
            crate::repos::remove(&self.store, git, &repo.id).await?
        };
        match outcome {
            crate::repos::RemoveRepo::Removed => {
                if !check_only {
                    tracing::info!(key = %project.key, repo = %repo.path, "repo removed");
                    crate::repos::home::refresh(&self.store, git, &project.id).await?;
                }
                Ok(())
            }
            crate::repos::RemoveRepo::ChangedBy(keys) => Err(BoardError::refused(
                Refusal::RepoChanged,
                format!(
                    "{} has changes in {}. It can be removed once they\u{2019}re finished.",
                    repo.name,
                    and_list(&keys)
                ),
            )),
            crate::repos::RemoveRepo::LastRepo => Err(BoardError::refused(
                Refusal::LastRepo,
                format!(
                    "{} is {}\u{2019}s only repo: a project keeps at least one.",
                    repo.name, project.name
                ),
            )),
        }
    }

    /// Marks a repo as the project's home, or unmarks it (121, 133): one home at most.
    pub async fn set_home(&self, key: &str, repo_id: &str, home: bool) -> Result<(), BoardError> {
        let project = self.project(key).await?;
        let repo = repo_of(&project, repo_id)?;
        crate::repos::set_home(&self.store, &repo.id, home).await?;
        if home {
            // A home is the answer to where the shared docs live (134).
            crate::repos::home::set_no_home(&self.store, &project.id, false).await?;
        }
        if let Ok(git) = self.git() {
            crate::repos::home::refresh(&self.store, git, &project.id).await?;
        }
        Ok(())
    }

    /// Where the project's shared docs live so far, whether Otaq can make its home and what it would write, and the
    /// repos whose settings are still empty (134, 137): what the guide and Project settings' Shared docs say.
    pub async fn shared_docs(
        &self,
        key: &str,
    ) -> Result<crate::repos::home::SharedDocs, BoardError> {
        let project = self.project(key).await?;
        let git = self.git()?;
        Ok(crate::repos::home::shared_docs(&self.store, git, &project.id).await?)
    }

    /// Otaq makes the project's home from the folder its repos share (134): refused, saying why, where it isn't
    /// offered; the folder joins the project as its home, and the agent tools' trust is recorded for it as for any
    /// repo added.
    pub async fn make_home(&self, key: &str) -> Result<crate::repos::Repo, BoardError> {
        use crate::repos::home::MakeHome;
        let project = self.project(key).await?;
        let git = self.git()?;
        match crate::repos::home::make(&self.store, git, &project.id).await? {
            MakeHome::Made(repo) => {
                tracing::info!(key = %project.key, home = %repo.path, "home made");
                let _ = self.trust.record(&project.key, &repo.path).await;
                Ok(*repo)
            }
            MakeHome::NotOffered(why) => Err(BoardError::refused(
                Refusal::HomeNotOffered,
                not_offered(&project, &why),
            )),
            MakeHome::Failed(reason) => Err(BoardError::refused(Refusal::HomeNotOffered, reason)),
        }
    }

    /// "No home: my docs live elsewhere" (134), or forgets it. A home marked before is unmarked: the answer changed.
    pub async fn set_no_home(&self, key: &str, on: bool) -> Result<(), BoardError> {
        let project = self.project(key).await?;
        if on && let Some(home) = project.repos.iter().find(|r| r.home) {
            crate::repos::set_home(&self.store, &home.id, false).await?;
        }
        crate::repos::home::set_no_home(&self.store, &project.id, on).await?;
        Ok(())
    }

    /// A one-repo project's repository's local and remote branches (read only).
    pub async fn branches(&self, key: &str) -> Result<Branches, BoardError> {
        self.branches_in(key, None).await
    }

    /// A repo's local and remote branches (read only): `repo`'s (an id of the project's repos), or without one a
    /// one-repo project's only one. A several-repo project's are each repo's own (137): asked without a repo, it is
    /// refused, naming the repos, rather than answered with one repo's.
    pub async fn branches_in(&self, key: &str, repo: Option<&str>) -> Result<Branches, BoardError> {
        let project = self.project(key).await?;
        let path = match repo {
            Some(id) => project
                .repos
                .iter()
                .find(|r| r.id == id)
                .ok_or_else(|| BoardError::NotFound(format!("{key} has no repo {id}")))?,
            None if project.repos.len() > 1 => {
                let names: Vec<String> = project.repos.iter().map(|r| r.name.clone()).collect();
                return Err(BoardError::refused(
                    Refusal::NotAllowed,
                    format!(
                        "{key} has several repos, {}: name the repo whose branches to list",
                        and_list(&names)
                    ),
                ));
            }
            None => project.one_repo(),
        };
        self.repo_branches(Path::new(&path.path)).await
    }

    /// A repository's local and remote-tracking branches, as they are (nothing is fetched).
    async fn repo_branches(&self, repo: &Path) -> Result<Branches, BoardError> {
        let git = self.git()?;
        Ok(Branches {
            local: git.local_branches(repo).await?,
            remote: git.remote_branches(repo).await?,
        })
    }

    /// Every project, oldest first.
    pub async fn projects(&self) -> Result<Vec<Project>, BoardError> {
        Ok(self.store.projects().await?)
    }

    pub async fn project(&self, key: &str) -> Result<Project, BoardError> {
        self.store
            .project_by_key(key)
            .await?
            .ok_or_else(|| BoardError::NotFound(format!("unknown project {key}")))
    }

    /// Changes the name or base branch. The key can't change (d0029).
    pub async fn update_project(
        &self,
        key: &str,
        update: &ProjectUpdate,
    ) -> Result<Project, BoardError> {
        let project = self.project(key).await?;
        if update.key.as_deref().is_some_and(|k| k != project.key) {
            return Err(BoardError::refused(
                Refusal::KeyLocked,
                format!(
                    "The project key {} can't be changed: it is part of every ticket key",
                    project.key
                ),
            ));
        }
        let name = match &update.name {
            Some(name) if name.trim().is_empty() => {
                return Err(BoardError::refused(
                    Refusal::EmptyField,
                    "The project name can't be empty",
                ));
            }
            Some(name) => name.trim().to_owned(),
            None => project.name.clone(),
        };
        let base_branch = update
            .base_branch
            .as_deref()
            .map(non_empty_branch)
            .transpose()?;
        // The base is a one-repo project's. Each of several repos has its own (137), set on its own page
        // ([`Self::set_repo_base`]): one branch for all would overwrite bases that differ on purpose and may not exist in
        // every repo, so it is refused, naming the repos, and nothing is changed.
        if base_branch.is_some() && project.repos.len() > 1 {
            return Err(BoardError::refused(
                Refusal::NotAllowed,
                several_bases_message(&project),
            ));
        }
        self.store
            .update_project(&project.id, &name, base_branch.as_deref())
            .await?;
        self.project(key).await
    }

    /// One repo's base branch, on a project with several (Project settings → a repo's page → Base branch): that repo's
    /// alone, the others' kept.
    pub async fn set_repo_base(
        &self,
        key: &str,
        repo_id: &str,
        base_branch: &str,
    ) -> Result<Project, BoardError> {
        let project = self.project(key).await?;
        let Some(repo) = project.repos.iter().find(|r| r.id == repo_id) else {
            return Err(BoardError::NotFound(format!("{key} has no repo {repo_id}")));
        };
        let base = non_empty_branch(base_branch)?;
        crate::repos::set_base_branch(self.store.pool(), &repo.id, &base).await?;
        self.project(key).await
    }

    /// Removes a project from Otaq: its tickets, links, comments, sessions rows and settings are deleted
    /// from the database. The repository is never touched (PRJ-04).
    pub async fn remove_project(&self, key: &str) -> Result<(), BoardError> {
        let project = self.project(key).await?;
        self.store.delete_project(&project.id).await?;
        crate::repos::home::set_no_home(&self.store, &project.id, false).await?;
        tracing::info!(key = %project.key, folder = %project.folder().display(), "project removed");
        Ok(())
    }

    /// The user's home folder or a filesystem root: never looked in for the repos' shared folder (134).
    fn too_wide(folder: &Path) -> bool {
        let home = std::env::home_dir().map(|h| crate::paths::canonical(&h).unwrap_or(h));
        crate::repos::inside::too_wide(folder, home.as_deref())
    }

    async fn repo_root(&self, path: &Path) -> Result<PathBuf, BoardError> {
        let not_a_repo = || {
            BoardError::refused(
                Refusal::NotAGitRepo,
                format!("{} isn't a git repository", path.display()),
            )
        };
        let folder = crate::paths::canonical(path).map_err(|_| {
            BoardError::refused(
                Refusal::NotAGitRepo,
                format!("{} doesn't exist", path.display()),
            )
        })?;
        let git = self.git()?;
        if !folder.is_dir() || !git.is_repo(&folder).await {
            return Err(not_a_repo());
        }
        let root = git.repo_root(&folder).await?;
        Ok(crate::paths::canonical(&root).unwrap_or(root))
    }

    /// The remote's default branch, else the current branch (PRJ-03).
    async fn detect_base_branch(&self, repo: &Path) -> Result<String, BoardError> {
        let git = self.git()?;
        if let Some(branch) = git.origin_head(repo).await? {
            return Ok(branch);
        }
        git.current_branch(repo).await?.ok_or_else(|| {
            BoardError::refused(
                Refusal::NoBaseBranch,
                "The repository has no remote default branch and no branch checked out; check out a branch first",
            )
        })
    }
}

/// The project's repo with this id.
fn repo_of<'a>(project: &'a Project, repo_id: &str) -> Result<&'a crate::repos::Repo, BoardError> {
    project
        .repos
        .iter()
        .find(|r| r.id == repo_id)
        .ok_or_else(|| BoardError::NotFound(format!("{} has no repo {repo_id}", project.key)))
}

/// Why Otaq can't make the project's home, as the refusal says it.
fn not_offered(project: &Project, why: &crate::repos::home::HomeOffer) -> String {
    use crate::repos::home::HomeOffer;
    let names: Vec<String> = project
        .repos
        .iter()
        .filter(|r| !r.home)
        .map(|r| r.name.clone())
        .collect();
    match why {
        HomeOffer::Offered { folder } => format!("{folder} can be the home"),
        HomeOffer::OneRepo => format!(
            "{} needs two repos for a home {} makes",
            project.name,
            crate::naming::PRODUCT_NAME
        ),
        HomeOffer::SeparateFolders => format!(
            "{} are in separate folders, with no folder of their own to make a home from",
            and_list(&names)
        ),
        HomeOffer::FolderIsRepo { folder } => format!("{folder} is a git repo already"),
        HomeOffer::AlreadyTheHome { folder } => format!("{folder} is the home already"),
        HomeOffer::OtherRepos { folder, others } => {
            format!("{folder} holds other repos too: {}", and_list(others))
        }
        HomeOffer::FilesInTheWay { folder, files } => format!(
            "{folder} has its own {}, which {} doesn\u{2019}t overwrite",
            and_list(files),
            crate::naming::PRODUCT_NAME
        ),
    }
}

/// "SHOP-40", "SHOP-40 and SHOP-42", "SHOP-40, SHOP-41 and SHOP-42".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "SHOP has several repos, backend and frontend, each with its own base branch: set it on that repo's page in
/// Project settings." A project-wide base can't be set on a project with several repos (137).
pub fn several_bases_message(project: &crate::store::projects::Project) -> String {
    let names: Vec<String> = project.repos.iter().map(|r| r.name.clone()).collect();
    format!(
        "{} has several repos, {}, each with its own base branch: set it on that repo\u{2019}s page in Project settings",
        project.key,
        and_list(&names)
    )
}

fn non_empty_branch(branch: &str) -> Result<String, BoardError> {
    let branch = branch.trim();
    if branch.is_empty() {
        Err(BoardError::refused(
            Refusal::NoBaseBranch,
            "The base branch can't be empty",
        ))
    } else {
        Ok(branch.to_owned())
    }
}

/// The number of letters a suggested key takes from the repository name.
const SUGGESTED_KEY_LEN: usize = 4;

/// Suggests a project key from a repository name (d0029): the first word's first four letters, uppercase
/// (`shop-web` → `SHOP`, `billing-api` → `BILL`). If that key is taken, the words' initials (`SW`), then the
/// first suggestion with a number (`SHOP2`, `SHOP3`, …).
pub fn suggest_key(name: &str, taken: &[String]) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .map(|w| w.trim_start_matches(|c: char| c.is_ascii_digit()))
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_uppercase)
        .collect();
    let first: String = words
        .first()
        .map(|w| w.chars().take(SUGGESTED_KEY_LEN).collect())
        .unwrap_or_else(|| "PROJ".to_owned());
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    let is_free = |k: &str| !taken.iter().any(|t| t == k);
    if is_free(&first) {
        return first;
    }
    if initials.len() >= 2 && is_free(&initials) {
        return initials;
    }
    (2..)
        .map(|n| format!("{first}{n}"))
        .find(|k| is_free(k))
        .expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| (*k).to_owned()).collect()
    }

    #[test]
    fn suggestions_from_repo_names() {
        assert_eq!(suggest_key("shop-web", &[]), "SHOP");
        assert_eq!(suggest_key("billing-api", &[]), "BILL");
        // A short one-word name is its own key: `otaq` → `OTAQ`.
        assert_eq!(
            suggest_key(crate::naming::COMMAND_NAME, &[]),
            crate::naming::COMMAND_NAME.to_uppercase()
        );
        assert_eq!(suggest_key("api", &[]), "API");
        assert_eq!(suggest_key("my_cool.app", &[]), "MY");
        assert_eq!(suggest_key("2048-game", &[]), "GAME");
        assert_eq!(suggest_key("---", &[]), "PROJ");
    }

    #[test]
    fn collisions_get_a_distinct_suggestion() {
        assert_eq!(suggest_key("shop-web", &taken(&["SHOP"])), "SW");
        assert_eq!(suggest_key("shop-web", &taken(&["SHOP", "SW"])), "SHOP2");
        assert_eq!(suggest_key("shopify", &taken(&["SHOP", "SHOP2"])), "SHOP3");
        let own_key = crate::naming::COMMAND_NAME.to_uppercase();
        for (name, keys) in [
            ("shop-web", &["SHOP"][..]),
            (crate::naming::COMMAND_NAME, &[own_key.as_str()][..]),
        ] {
            let key = suggest_key(name, &taken(keys));
            assert!(ProjectKey::new(&key).is_ok(), "{key}");
            assert!(!keys.contains(&key.as_str()));
        }
    }
}
