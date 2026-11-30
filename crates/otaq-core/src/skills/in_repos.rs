//! Each repo's instructions and skills, for a session started above a project's repos (tuq 121, 135, 141; tech spec
//! several-repos, "Skills and instructions", decision 5).
//!
//! Started above the repos, no tool loads a repo's own skills, and Codex never reads a subfolder's `AGENTS.md`. So
//! `otaq prime` lists every repo with its folder, its instruction files and its skills, and the agent reads a skill's
//! file where it is: "backend · run-tests: Runs the API's tests. Read backend/.claude/skills/run-tests/SKILL.md and
//! follow it when relevant". Nothing is copied or renamed (the 2026-11-05 agreement), and two repos' skills of one
//! name stay apart: each line names its repo and points at its own file.
//!
//! A flow stage names a repo's skill as `<repo>:<skill>` (`backend:run-tests`): [`ReposSection::skill`] finds its file,
//! and the stage is given that file to follow ([`follow_prompt`]), the same words in every tool.
//!
//! Reading only, blocking file work: callers run [`list`] off the service's async threads.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::found::{self, PROJECT, SKILL_FILE};

/// The instruction files a repo may have, in the order they are named: Codex, Copilot and OpenCode read
/// `AGENTS.md`, Claude Code `CLAUDE.md`.
pub const INSTRUCTION_FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];

/// A repo as [`list`] reads it: its name, whether it is the project's home, and its folder on disk (the ticket's
/// worktree of it, or the user's checkout).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFolder {
    pub name: String,
    pub home: bool,
    pub folder: PathBuf,
}

/// Every repo of a session's project, as `prime` names them: the "## Repos" section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReposSection {
    /// One of the repos is the project's home: the folder the session starts in is its own (121). Without one, a
    /// ticket's starting folder belongs to no repo and isn't kept (141).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_home: bool,
    /// The home first, then the project's order.
    pub repos: Vec<SectionRepo>,
    /// The session's tool runs its commands in a sandbox that writes only the room and each worktree's own git folders
    /// (Codex, `--add-dir`), never a checkout's `.git` folder itself: the section says which harmless git error that
    /// prints ([`crate::prime::SANDBOXED_GIT_NOTE`]). Set by the service for the caller's tool; `false` otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sandboxed_git: bool,
}

/// One repo of [`ReposSection`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionRepo {
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
    /// Its folder from where the session starts, `/`-separated (`backend`, `services/api`); empty for the starting
    /// folder itself (the home's); a full path for a folder outside it (a project agent's checkout kept elsewhere).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// Its instruction files found, as paths from where the session starts (`backend/AGENTS.md`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instructions: Vec<String>,
    /// Its skills, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<RepoSkill>,
}

/// A skill of one repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSkill {
    /// Its front matter's `name:`, else its folder's name (`run-tests`).
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its `SKILL.md`, as a path from where the session starts (`backend/.claude/skills/run-tests/SKILL.md`).
    pub file: String,
}

impl ReposSection {
    /// The repo named `name`.
    pub fn repo(&self, name: &str) -> Option<&SectionRepo> {
        self.repos.iter().find(|r| r.name == name)
    }

    /// The skill a flow names as `<repo>:<skill>` (`backend:run-tests`), with its repo; `None` when no repo of
    /// that name has a skill of that name.
    pub fn skill(&self, named: &str) -> Option<(&SectionRepo, &RepoSkill)> {
        let (repo, skill) = split(named)?;
        let repo = self.repo(repo)?;
        let skill = repo.skills.iter().find(|s| s.name == skill)?;
        Some((repo, skill))
    }
}

/// `<repo>:<skill>` split at its first `:` (`backend:run-tests` → `backend`, `run-tests`); `None` for a name without
/// one or with an empty side. Whether the left side is a repo (not a plugin, `otaq:` or `tuq:`) is the project's to
/// say ([`ReposSection::skill`]).
pub fn split(named: &str) -> Option<(&str, &str)> {
    let (repo, skill) = named.trim().trim_start_matches('/').split_once(':')?;
    (!repo.is_empty() && !skill.is_empty()).then_some((repo, skill))
}

/// What a session is told to run a repo's skill a flow stage names (135), the same in every tool, which can't load a
/// skill from a repo below the folder it starts in: "Read backend/.claude/skills/run-tests/SKILL.md and follow it:
/// it is your stage's skill, backend · run-tests."
pub fn follow_prompt(repo: &str, skill: &RepoSkill) -> String {
    format!(
        "Read {} and follow it: it is your stage's skill, {repo} \u{b7} {}.",
        skill.file, skill.name
    )
}

/// Every repo's folder, instruction files and skills, as seen from `start` (the folder the session starts in), the
/// home first. A missing folder has none.
pub fn list(start: &Path, repos: &[RepoFolder]) -> ReposSection {
    let mut ordered: Vec<&RepoFolder> = repos.iter().filter(|r| r.home).collect();
    ordered.extend(repos.iter().filter(|r| !r.home));
    ReposSection {
        has_home: repos.iter().any(|r| r.home),
        repos: ordered.into_iter().map(|r| read_repo(start, r)).collect(),
        sandboxed_git: false,
    }
}

fn read_repo(start: &Path, repo: &RepoFolder) -> SectionRepo {
    let folder = shown(start, &repo.folder);
    let instructions = INSTRUCTION_FILES
        .iter()
        .filter(|file| repo.folder.join(file).is_file())
        .map(|file| joined(&folder, file))
        .collect();
    // Every project skills folder a tool reads, in the finder's order: a name found twice in one repo is listed once,
    // at its first folder.
    let mut skills: Vec<RepoSkill> = Vec::new();
    for parts in PROJECT {
        let skills_folder = parts
            .iter()
            .fold(repo.folder.clone(), |path, part| path.join(part));
        for read in found::read_folder(&skills_folder) {
            if skills.iter().any(|s| s.name == read.name) {
                continue;
            }
            let file = read.path.join(SKILL_FILE);
            skills.push(RepoSkill {
                name: read.name,
                description: read.description,
                file: shown_file(start, &repo.folder, &folder, &file),
            });
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    SectionRepo {
        name: repo.name.clone(),
        home: repo.home,
        folder,
        instructions,
        skills,
    }
}

/// `path` as seen from `start`: relative and `/`-separated inside it (empty for `start` itself), else in full.
fn shown(start: &Path, path: &Path) -> String {
    match path.strip_prefix(start) {
        Ok(rel) => slashed(rel),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// A file of the repo at `repo_folder` (shown as `shown_folder`), as seen from `start`.
fn shown_file(start: &Path, repo_folder: &Path, shown_folder: &str, file: &Path) -> String {
    match file.strip_prefix(repo_folder) {
        Ok(rel) => joined(shown_folder, &slashed(rel)),
        Err(_) => shown(start, file),
    }
}

fn slashed(rel: &Path) -> String {
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// `file` inside the shown `folder`: `backend/AGENTS.md`, or `AGENTS.md` for the starting folder.
fn joined(folder: &str, file: &str) -> String {
    if folder.is_empty() {
        file.to_owned()
    } else {
        format!("{}/{file}", folder.trim_end_matches(['/', '\\']))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(at: &Path, parts: &[&str], name: &str, description: &str) {
        let folder = parts
            .iter()
            .fold(at.to_path_buf(), |p, part| p.join(part))
            .join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join(SKILL_FILE),
            format!("---\nname: {name}\ndescription: {description}\n---\nDo it.\n"),
        )
        .unwrap();
    }

    #[test]
    fn two_repos_skills_of_one_name_stay_apart() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path();
        let backend = root.join("backend");
        let frontend = root.join("frontend");
        skill(
            &backend,
            &[".claude", "skills"],
            "run-tests",
            "Runs the API's tests.",
        );
        skill(
            &frontend,
            &[".agents", "skills"],
            "run-tests",
            "Runs the UI's tests.",
        );
        // The same name in a second folder of one repo is listed once, at the first.
        skill(&frontend, &[".github", "skills"], "run-tests", "Another.");
        std::fs::write(backend.join("AGENTS.md"), "API\n").unwrap();
        std::fs::write(frontend.join("CLAUDE.md"), "UI\n").unwrap();
        let repos = [
            RepoFolder {
                name: "backend".into(),
                home: false,
                folder: backend,
            },
            RepoFolder {
                name: "frontend".into(),
                home: false,
                folder: frontend,
            },
        ];
        let section = list(root, &repos);
        assert!(!section.has_home);
        type Line<'a> = (&'a str, &'a str, Vec<&'a str>, Vec<(&'a str, &'a str)>);
        let lines: Vec<Line> = section
            .repos
            .iter()
            .map(|r| {
                (
                    r.name.as_str(),
                    r.folder.as_str(),
                    r.instructions.iter().map(String::as_str).collect(),
                    r.skills
                        .iter()
                        .map(|s| (s.name.as_str(), s.file.as_str()))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            lines,
            [
                (
                    "backend",
                    "backend",
                    vec!["backend/AGENTS.md"],
                    vec![("run-tests", "backend/.claude/skills/run-tests/SKILL.md")]
                ),
                (
                    "frontend",
                    "frontend",
                    vec!["frontend/CLAUDE.md"],
                    vec![("run-tests", "frontend/.agents/skills/run-tests/SKILL.md")]
                ),
            ]
        );
        let (repo, found) = section.skill("frontend:run-tests").unwrap();
        assert_eq!(repo.name, "frontend");
        assert_eq!(found.description.as_deref(), Some("Runs the UI's tests."));
        assert!(section.skill("backend:deploy").is_none());
        assert!(section.skill("mobile:run-tests").is_none());
        assert_eq!(
            follow_prompt(repo.name.as_str(), found),
            "Read frontend/.agents/skills/run-tests/SKILL.md and follow it: it is your stage's skill, frontend \u{b7} \
             run-tests."
        );
    }

    #[test]
    fn the_home_is_the_starting_folder_and_comes_first() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("room");
        let api = root.join("services").join("api");
        std::fs::create_dir_all(&api).unwrap();
        std::fs::write(root.join("AGENTS.md"), "Home\n").unwrap();
        std::fs::write(root.join("CLAUDE.md"), "Home\n").unwrap();
        skill(
            &root,
            &[".claude", "skills"],
            "write-spec",
            "Writes a spec.",
        );
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let repos = [
            RepoFolder {
                name: "api".into(),
                home: false,
                folder: api,
            },
            RepoFolder {
                name: "shop".into(),
                home: true,
                folder: root.clone(),
            },
            RepoFolder {
                name: "elsewhere".into(),
                home: false,
                folder: elsewhere.clone(),
            },
        ];
        let section = list(&root, &repos);
        assert!(section.has_home);
        let names: Vec<&str> = section.repos.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["shop", "api", "elsewhere"]);
        let home = &section.repos[0];
        assert_eq!(home.folder, "");
        assert_eq!(home.instructions, ["AGENTS.md", "CLAUDE.md"]);
        assert_eq!(home.skills[0].file, ".claude/skills/write-spec/SKILL.md");
        assert_eq!(section.repos[1].folder, "services/api");
        assert!(section.repos[1].instructions.is_empty());
        assert_eq!(
            section.repos[2].folder,
            elsewhere.to_string_lossy(),
            "a folder outside the start is named in full"
        );
    }

    #[test]
    fn a_name_is_split_at_its_first_colon() {
        assert_eq!(split("backend:run-tests"), Some(("backend", "run-tests")));
        assert_eq!(
            split(" /backend:run-tests "),
            Some(("backend", "run-tests"))
        );
        assert_eq!(split("run-tests"), None);
        assert_eq!(split(":run-tests"), None);
        assert_eq!(split("backend:"), None);
    }
}
