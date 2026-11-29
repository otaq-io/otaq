//! `otaq prime`'s "## Repos" section (tuq 121, 129, 135, 141; tech spec several-repos, "Skills and instructions"):
//! every repo of a project with several, its folder, the instruction files to read before changing it and its skills
//! ([`crate::skills::in_repos`]), in every renderer: a ticket's agent, its checker, a helper and the project's own
//! agent. A one-repo project gets none, and its prime is unchanged.
//!
//! A flow stage's `<repo>:<skill>` (`backend:run-tests`) is resolved here too: its file goes in "Your stage", and
//! [`Board::task_skill_prompt`] is what the stage's session is typed to run it, the same in every tool.

use std::path::PathBuf;

use crate::board::tickets::Ticket;
use crate::board::{Board, BoardError};
use crate::skills::in_repos::{self, RepoFolder, RepoSkill, ReposSection};
use crate::store::projects::Project;

/// Who reads a "## Repos" section ([`render_repos`]): the words differ, the repos don't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReposReader {
    /// A ticket's agent, in the ticket's room.
    Agent,
    /// A helper, in a room laid out as the ticket's.
    Helper,
    /// A ticket's checker, in the ticket's room: it judges, never changes (129).
    Checker,
    /// The project's own agent (Noyan), in the user's checkouts.
    ProjectAgent,
}

/// "## Repos": how the room is laid out (started in the home, or in a folder that belongs to no repo and isn't kept:
/// "anything that should be delivered goes inside a repo", 141), that git runs inside a repo, then every repo with its
/// folder, its instruction files (121) and its skills, each named by its repo and pointing at its own file (135).
pub fn render_repos(section: &ReposSection, reader: ReposReader) -> String {
    let n = section.repos.len();
    let home = section.repos.iter().find(|r| r.home);
    let in_room = reader != ReposReader::ProjectAgent;
    let example = section
        .repos
        .iter()
        .find(|r| !r.home && !r.folder.is_empty())
        .map_or("backend", |r| r.folder.as_str());
    let mut lead = match reader {
        ReposReader::Agent | ReposReader::Checker => format!(
            "This ticket's room holds the project's {n} repos, each its own git repository with the ticket's \
             branch."
        ),
        ReposReader::Helper => format!(
            "Your room holds the project's {n} repos, each its own git repository with your branch."
        ),
        ReposReader::ProjectAgent => format!(
            "The project has {n} repos, each its own git repository: the folders below are the user's own \
             checkouts."
        ),
    };
    match (home, in_room) {
        (Some(home), true) => lead.push_str(&format!(
            " You start in the home, `{}`: the other repos sit inside it at the folders below, and the home's git \
             doesn't see them.",
            home.name
        )),
        (None, true) => lead.push_str(
            " You start in a folder that belongs to no repo and isn't kept: anything that should be delivered goes \
             inside a repo.",
        ),
        (Some(home), false) => lead.push_str(&format!(" You run in the home, `{}`.", home.name)),
        (None, false) => {
            if let Some(first) = section.repos.first() {
                lead.push_str(&format!(" You run in `{}`'s checkout.", first.name));
            }
        }
    }
    let git = match (home.is_some(), in_room) {
        (false, true) => {
            format!("run git inside a repo (`git -C {example} status`), never in this folder")
        }
        (false, false) => format!("run git inside a repo (`git -C {example} status`)"),
        (true, _) => format!(
            "run git inside the repo you work in (`git -C {example} status`): the home's git covers only its own \
             files"
        ),
    };
    let (before, rule) = match reader {
        ReposReader::Agent | ReposReader::Helper => (
            "before changing it",
            format!(
                "Read a repo's instructions before changing it, {git}. Commit in each repo you change."
            ),
        ),
        ReposReader::Checker => (
            "before judging its changes",
            format!(
                "Read a repo's instructions before judging its changes, and {git}. Judge every repo the ticket \
                 changed, and where one calls another, check that they still work together."
            ),
        ),
        ReposReader::ProjectAgent => (
            "before working in it",
            format!("Read a repo's instructions before working in it, and {git}."),
        ),
    };
    let mut out = format!("\n## Repos\n\n{lead} {rule}\n\n");
    if section.sandboxed_git && in_room && reader != ReposReader::Checker {
        out.push_str(SANDBOXED_GIT_NOTE);
        out.push_str("\n\n");
    }
    for repo in &section.repos {
        let at = match (repo.home, repo.folder.as_str()) {
            (true, "") if in_room => "the home, this folder".to_owned(),
            (true, "") => "the home, where you run".to_owned(),
            (false, "") => "where you run".to_owned(),
            (true, folder) => format!("the home, `{folder}`"),
            (false, folder) if std::path::Path::new(folder).is_absolute() => format!("`{folder}`"),
            (false, folder) => format!("`{folder}/`"),
        };
        out.push_str(&format!("- {} ({at})", repo.name));
        if !repo.instructions.is_empty() {
            out.push_str(&format!(
                ": read {} {before}",
                repo.instructions.join(" and ")
            ));
        }
        out.push_str(".\n");
        for skill in &repo.skills {
            out.push_str(&format!("  - {}\n", skill_line(&repo.name, skill)));
        }
    }
    out
}

/// What a sandboxed session in a several-repo room (Codex) is told about the one git error its commits print
/// ([`ReposSection::sandboxed_git`]). After a commit (and a merge, a rebase, a cherry-pick) git 2.56 always deletes
/// the leftover `AUTO_MERGE` ref (`sequencer_post_commit_cleanup`, even when there is none), and any ref deletion
/// takes the checkout's `packed-refs.lock` in its `.git` folder (`files_transaction_prepare`), which the sandbox
/// doesn't let the session write: its config and hooks are there. No git setting skips either step.
pub const SANDBOXED_GIT_NOTE: &str = "In this room your git commands can't write a checkout's own `.git` folder, \
     only your worktrees' git folders. So after a commit (or a merge or a rebase) git prints `error: Unable to create \
     '<the repo's checkout>/.git/packed-refs.lock': Permission denied`: that is git clearing a leftover marker, and \
     the command still did its work when it exits 0. Ignore that line, and don't work around it (no other git \
     options, no retries, no asking for more access). Only a command that deletes or renames a branch or a tag \
     really fails with it.";

/// "backend · run-tests: Runs the API's tests. Read backend/.claude/skills/run-tests/SKILL.md and follow it when
/// relevant." (135).
pub fn skill_line(repo: &str, skill: &RepoSkill) -> String {
    let about = match skill.description.as_deref().map(str::trim) {
        Some(d) if !d.is_empty() => {
            let stop = if d.ends_with(['.', '!', '?']) {
                ""
            } else {
                "."
            };
            format!(": {d}{stop}")
        }
        _ => ".".to_owned(),
    };
    format!(
        "{repo} \u{b7} {}{about} Read {} and follow it when relevant.",
        skill.name, skill.file
    )
}

impl Board {
    /// The Repos section of `ticket`'s sessions (`None` for a one-repo ticket, whose prime is unchanged), and the
    /// file of the repo's skill `named` when its stage names one as `<repo>:<skill>` (135).
    pub(crate) async fn ticket_repos(
        &self,
        ticket: &Ticket,
        named: Option<&str>,
    ) -> Result<(Option<ReposSection>, Option<String>), BoardError> {
        let project = self.project(ticket.key.project.as_str()).await?;
        let wanted = named.filter(|n| is_repo_skill(&project, n));
        if project.repos.len() < 2 && ticket.repos.len() < 2 && wanted.is_none() {
            return Ok((None, None));
        }
        let (_, section) = self.room_listing(&project, ticket, false).await?;
        let follow = wanted
            .and_then(|n| section.skill(n))
            .map(|(_, skill)| skill.file.clone());
        let repos = (section.repos.len() > 1).then_some(section);
        Ok((repos, follow))
    }

    /// Every repo of `ticket`'s room as seen from its root, with their instructions and skills. With `checkouts`, a
    /// repo whose worktree isn't there yet is read in the user's checkout (a stage's skill checked before the start).
    async fn room_listing(
        &self,
        project: &Project,
        ticket: &Ticket,
        checkouts: bool,
    ) -> Result<(PathBuf, ReposSection), BoardError> {
        let room = crate::repos::room::ticket_room(
            self.store().pool(),
            self.data(),
            project,
            &ticket.id,
            &ticket.key.to_string(),
        )
        .await?;
        let folders: Vec<RepoFolder> = room
            .repos
            .iter()
            .map(|r| RepoFolder {
                name: r.repo.name.clone(),
                home: r.repo.home,
                folder: if checkouts && !r.worktree.is_dir() {
                    PathBuf::from(&r.repo.path)
                } else {
                    r.worktree.clone()
                },
            })
            .collect();
        let root = room.root;
        Ok((root.clone(), list_repos(root, folders).await))
    }

    /// The project's repos in the user's checkouts, from where its own agent (Noyan) runs
    /// ([`crate::repos::room::project_agent_folder`]).
    async fn checkout_listing(&self, project: &Project) -> (PathBuf, ReposSection) {
        let start = crate::repos::room::project_agent_folder(project);
        let folders = project
            .repos
            .iter()
            .filter(|r| r.removed_at.is_none())
            .map(|r| RepoFolder {
                name: r.name.clone(),
                home: r.home,
                folder: PathBuf::from(&r.path),
            })
            .collect();
        (start.clone(), list_repos(start, folders).await)
    }

    /// The Repos section of the project's own agent (Noyan): `None` for a one-repo project.
    pub(crate) async fn checkout_repos(&self, project: &Project) -> Option<ReposSection> {
        if project
            .repos
            .iter()
            .filter(|r| r.removed_at.is_none())
            .count()
            < 2
        {
            return None;
        }
        Some(self.checkout_listing(project).await.1)
    }

    /// The repo's skill a flow names as `<repo>:<skill>` (135) for `ticket` (a key: its room, or the user's
    /// checkout where a worktree isn't there yet) or for the project as a whole (the user's checkouts): its repo, the
    /// skill, and the folder its file is named from. `None` when `named` isn't a skill of one of the project's repos.
    pub async fn repo_skill(
        &self,
        project: &str,
        ticket: Option<&str>,
        named: &str,
    ) -> Option<(String, RepoSkill, PathBuf)> {
        let project = self.project(project).await.ok()?;
        if !is_repo_skill(&project, named) {
            return None;
        }
        let (start, section) = match ticket {
            Some(key) => {
                let ticket = self.ticket(key).await.ok()?;
                self.room_listing(&project, &ticket, true).await.ok()?
            }
            None => self.checkout_listing(&project).await,
        };
        let (repo, skill) = section.skill(named)?;
        Some((repo.name.clone(), skill.clone(), start))
    }

    /// What is typed into `ticket`'s session to run its stage's task skill `task` on `tool`: a repo's skill
    /// (`backend:run-tests`, 135) as "Read backend/.claude/skills/run-tests/SKILL.md and follow it…", the same in
    /// every tool, which can't load a skill from a repo below where it starts; any other as the tool types a skill
    /// ([`crate::agent_tools::AgentTool::skill_prompt`]).
    pub async fn task_skill_prompt(
        &self,
        ticket: &Ticket,
        tool: &dyn crate::agent_tools::AgentTool,
        task: &str,
    ) -> String {
        let key = ticket.key.to_string();
        match self
            .repo_skill(ticket.key.project.as_str(), Some(&key), task)
            .await
        {
            Some((repo, skill, _)) => in_repos::follow_prompt(&repo, &skill),
            None => tool.skill_prompt(task),
        }
    }

    /// What a session is told to run `skill` when it is a repo's (`<repo>:<skill>`, 135), the delivery's `skill:`
    /// included (`shop:open-pr`): "Read shop/.claude/skills/open-pr/SKILL.md and follow it: …", then `told`, the same
    /// in every tool. `None` for any other skill, which is typed as the session's tool types a skill.
    pub async fn repo_skill_prompt(
        &self,
        ticket: &Ticket,
        skill: &str,
        told: Option<&str>,
    ) -> Option<String> {
        let key = ticket.key.to_string();
        let (repo, found, _) = self
            .repo_skill(ticket.key.project.as_str(), Some(&key), skill)
            .await?;
        let follow = in_repos::follow_prompt(&repo, &found);
        Some(match told.map(str::trim).filter(|t| !t.is_empty()) {
            Some(told) => format!("{follow} {told}"),
            None => follow,
        })
    }

    /// Whether `named` is a skill of one of `project`'s repos (`<repo>:<skill>`, 135): then it is named as the flow
    /// gives it, never in a tool's skill syntax.
    pub async fn is_repo_skill(&self, project: &str, named: &str) -> bool {
        self.project(project)
            .await
            .is_ok_and(|p| is_repo_skill(&p, named))
    }
}

/// Whether `named` is `<repo>:<skill>` for one of `project`'s repos (never Otaq's or tuq's namespace).
fn is_repo_skill(project: &Project, named: &str) -> bool {
    in_repos::split(named).is_some_and(|(repo, _)| {
        repo != crate::skills::OTAQ_NAMESPACE
            && repo != crate::skills::TUQ_NAMESPACE
            && project.repos.iter().any(|r| r.name == repo)
    })
}

/// [`in_repos::list`] off the async threads.
pub(crate) async fn list_repos(start: PathBuf, folders: Vec<RepoFolder>) -> ReposSection {
    tokio::task::spawn_blocking(move || in_repos::list(&start, &folders))
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "listing the repos' skills stopped");
            ReposSection::default()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::in_repos::SectionRepo;

    fn two(home: bool) -> ReposSection {
        let skill = |repo: &str| RepoSkill {
            name: "run-tests".into(),
            description: Some("Runs the tests".into()),
            file: format!("{repo}/.claude/skills/run-tests/SKILL.md"),
        };
        let repo = |name: &str| SectionRepo {
            name: name.into(),
            home: false,
            folder: name.into(),
            instructions: vec![format!("{name}/AGENTS.md")],
            skills: vec![skill(name)],
        };
        let mut repos = vec![repo("backend"), repo("frontend")];
        if home {
            repos.insert(
                0,
                SectionRepo {
                    name: "shop".into(),
                    home: true,
                    folder: String::new(),
                    instructions: Vec::new(),
                    skills: Vec::new(),
                },
            );
        }
        ReposSection {
            has_home: home,
            repos,
            sandboxed_git: false,
        }
    }

    /// A sandboxed tool's session (Codex) in the room is told that git's `packed-refs.lock` line after a commit is
    /// harmless, with the line itself; any other tool's, a checker (which never commits) and the project's own agent
    /// (in the user's checkouts) are not.
    #[test]
    fn a_sandboxed_session_is_told_the_packed_refs_line_is_harmless() {
        let sandboxed = ReposSection {
            sandboxed_git: true,
            ..two(false)
        };
        for reader in [ReposReader::Agent, ReposReader::Helper] {
            let text = render_repos(&sandboxed, reader);
            assert!(text.contains(SANDBOXED_GIT_NOTE), "{text}");
            assert!(text.contains(
                "`error: Unable to create '<the repo's checkout>/.git/packed-refs.lock': Permission denied`"
            ));
        }
        for reader in [ReposReader::Checker, ReposReader::ProjectAgent] {
            assert!(!render_repos(&sandboxed, reader).contains("packed-refs.lock"));
        }
        assert!(!render_repos(&two(false), ReposReader::Agent).contains("packed-refs.lock"));
    }

    /// A helper works in a room laid out as the ticket's: its own words, the same repos and skills.
    #[test]
    fn a_helper_is_told_its_room() {
        let text = render_repos(&two(false), ReposReader::Helper);
        assert!(
            text.starts_with(
                "\n## Repos\n\nYour room holds the project's 2 repos, each its own git repository with your branch. \
                 You start in a folder that belongs to no repo and isn't kept: anything that should be delivered \
                 goes inside a repo. Read a repo's instructions before changing it, run git inside a repo (`git -C \
                 backend status`), never in this folder. Commit in each repo you change.\n\n"
            ),
            "{text}"
        );
        assert!(text.contains(
            "  - frontend \u{b7} run-tests: Runs the tests. Read frontend/.claude/skills/run-tests/SKILL.md and follow \
             it when relevant.\n"
        ));
        let text = render_repos(&two(true), ReposReader::Helper);
        assert!(text.contains("You start in the home, `shop`"), "{text}");
        assert!(text.contains("- shop (the home, this folder).\n"), "{text}");
    }

    /// Noyan runs in the user's checkouts: nothing about a room that isn't kept, nor about committing.
    #[test]
    fn the_project_agent_is_told_the_checkouts() {
        let text = render_repos(&two(false), ReposReader::ProjectAgent);
        assert!(
            text.contains(
                "The project has 2 repos, each its own git repository: the folders below are the user's own \
                 checkouts. You run in `backend`'s checkout. Read a repo's instructions before working in it, and \
                 run git inside a repo (`git -C backend status`).\n"
            ),
            "{text}"
        );
        assert!(!text.contains("isn't kept") && !text.contains("Commit"));
        assert!(
            text.contains("- backend (`backend/`): read backend/AGENTS.md before working in it.\n")
        );
    }

    #[test]
    fn a_skill_without_a_description_is_named_with_its_file() {
        let skill = RepoSkill {
            name: "deploy".into(),
            description: None,
            file: "api/.agents/skills/deploy/SKILL.md".into(),
        };
        assert_eq!(
            skill_line("api", &skill),
            "api \u{b7} deploy. Read api/.agents/skills/deploy/SKILL.md and follow it when relevant."
        );
    }
}
