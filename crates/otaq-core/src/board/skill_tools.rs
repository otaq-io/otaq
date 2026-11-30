//! Which tools have a skill, for a project or one of its tickets (S6, "Which tool has a skill").
//!
//! A tool has a skill when it finds it in the ticket's worktree ([`crate::skills::found`] says which folders each tool
//! reads): its own personal folders, the project's folders in the worktree, or, for Claude Code only, the checkout's
//! `.claude/skills`. Before a ticket has a worktree (and for the project as a whole, as the flow editor asks), the
//! project's skills count when they are committed at the base the worktree will be made from: the ticket's base, or
//! the project's. Otaq's own skills are had by every tool.
//!
//! Each tool's folder variables are read from the environment Otaq launches it with: the service's own, with the
//! project's variables on top ([`crate::session::env`]'s order rule; Otaq's own variables never name a tool's
//! folder).
//!
//! Every answer reads the folders again (nothing is cached): a skill added or committed shows at the next question.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{Board, BoardError};
use crate::agent_tools::{self, Tool};
use crate::board::settings::same_env_name;
use crate::skills::found::{self, FoundSkill, Homes, PROJECT, ProjectFolders};
use crate::tools::Os;

/// A repo's skill (`backend:run-tests`, tuq 135) as the finder lists one: every tool has it, since each is told to
/// read its file ([`crate::skills::in_repos::follow_prompt`]); its place is its folder in the repo.
fn repo_skill_found(
    name: &str,
    repo: &str,
    skill: crate::skills::in_repos::RepoSkill,
    start: &Path,
) -> FoundSkill {
    let file = start.join(&skill.file);
    let path = file
        .parent()
        .map_or_else(|| file.clone(), Path::to_path_buf);
    let folder = path
        .parent()
        .map_or_else(|| path.clone(), Path::to_path_buf);
    FoundSkill {
        name: name.to_owned(),
        description: skill.description,
        otaq: false,
        places: vec![found::SkillPlace {
            scope: found::SkillScope::Project,
            folder,
            path,
            real: None,
            tools: Tool::ALL.to_vec(),
        }],
        tools: Tool::ALL.to_vec(),
        skipped: Vec::new(),
        repo: Some(repo.to_owned()),
    }
}

/// The History note of tuq installed or updated for a ticket ([`crate::tuq::Updated`]).
const TUQ_UPDATED: &str = "tuq_updated";
/// The History note of tuq's installer leaving a ticket's stage without its skill ([`crate::tuq::Missing`]).
const TUQ_MISSING: &str = "tuq_missing";

impl Board {
    /// Every skill the user already has for `project` plus Otaq's own, read only, each with the tools that have it
    /// for the project's tickets ([`found::list_in`]): its project skills count when committed at the project's base.
    /// In a several-repo project, each repo's skills follow, by `<repo>:<skill>` and read in the user's checkout of
    /// that repo (tuq 135: Pick a skill… lists them by repo), but the project's own skills' repo's and a repo named
    /// `otaq` or `tuq`; a one-repo project has none.
    pub async fn found_skills(&self, project: &str) -> Result<Vec<FoundSkill>, BoardError> {
        let mut skills = self.found_skills_for(project, None).await?;
        let Ok(found) = self.project(project).await else {
            return Ok(skills);
        };
        if let Some(section) = self.checkout_repos(&found).await {
            let start = crate::repos::room::project_agent_folder(&found);
            // The repo whose skills already show as the project's own (the home, or with no home the repo
            // `skill_folders` reads) gets no group, nor does a repo named as Otaq's or tuq's namespace, which a
            // `<repo>:` skill never names (135, refined 2026-11-30).
            let plain = found
                .repos
                .iter()
                .find(|r| Path::new(&r.path) == start)
                .map(|r| r.name.as_str());
            for repo in section.repos {
                if Some(repo.name.as_str()) == plain
                    || repo.name == crate::skills::OTAQ_NAMESPACE
                    || repo.name == crate::skills::TUQ_NAMESPACE
                {
                    continue;
                }
                skills.extend(repo.skills.into_iter().map(|skill| {
                    let name = format!("{}:{}", repo.name, skill.name);
                    repo_skill_found(&name, &repo.name, skill, &start)
                }));
            }
        }
        Ok(skills)
    }

    /// Every skill the user already has plus Otaq's own, each with the tools that have it for `ticket` (a key) of
    /// `project`, or for the project as a whole without one.
    pub async fn found_skills_for(
        &self,
        project: &str,
        ticket: Option<&str>,
    ) -> Result<Vec<FoundSkill>, BoardError> {
        let (homes, folders) = self.skill_folders(project, ticket).await?;
        let listed = tokio::task::spawn_blocking(move || found::list_in(&homes, &folders)).await;
        Ok(listed.unwrap_or_else(|e| {
            tracing::warn!(project, error = %e, "listing the skills stopped");
            Vec::new()
        }))
    }

    /// The tools that have the skill `name` for `ticket` (a key) of `project`, or for the project as a whole without
    /// one, in [`Tool::ALL`]'s order: every tool for one of Otaq's own. A project that isn't found has only the
    /// personal folders and plugins.
    pub async fn skill_tools(&self, project: &str, ticket: Option<&str>, name: &str) -> Vec<Tool> {
        if found::is_shipped(name) {
            return Tool::ALL.to_vec();
        }
        self.found_skill(project, ticket, name)
            .await
            .map(|skill| skill.tools)
            .unwrap_or_default()
    }

    /// The skill `name` as the tools find it for `ticket` (a key) of `project`, or for the project as a whole without
    /// one ([`found::find`]): who has it, and who finds it but skips it. A project that isn't found has only the
    /// personal folders and plugins.
    pub async fn found_skill(
        &self,
        project: &str,
        ticket: Option<&str>,
        name: &str,
    ) -> Option<FoundSkill> {
        // A repo's skill named `<repo>:<skill>` (tuq 135): every tool has it, by reading its file where it is.
        if let Some((repo, skill, start)) = self.repo_skill(project, ticket, name).await {
            return Some(repo_skill_found(name, &repo, skill, &start));
        }
        let (homes, folders) = match self.skill_folders(project, ticket).await {
            Ok(found) => found,
            Err(e) => {
                tracing::debug!(project, ticket, error = %e, "the project's skills folders aren't known");
                (self.skill_homes(None).await, ProjectFolders::default())
            }
        };
        let name = name.to_owned();
        tokio::task::spawn_blocking(move || found::find(&homes, &folders, &name))
            .await
            .ok()
            .flatten()
    }

    /// Whether `tool` has the skill `name` for `ticket` (a key) of `project` ([`Self::skill_tools`]).
    pub async fn tool_has_skill(
        &self,
        project: &str,
        ticket: Option<&str>,
        tool: Tool,
        name: &str,
    ) -> bool {
        self.skill_tools(project, ticket, name)
            .await
            .contains(&tool)
    }

    /// Whether some tool has the skill `name` for the tickets of `project` ([`Self::skill_tools`]).
    pub async fn has_skill(&self, project: &str, name: &str) -> bool {
        !self.skill_tools(project, None, name).await.is_empty()
    }

    /// Makes sure `tool`'s tuq has the `tuq:` skill `skill` for `ticket` ([`crate::tuq::TuqInstalls::ensure`]: tuq's
    /// installer runs for the tool when it doesn't), as the ticket's sessions find it; an install or update is
    /// written in the ticket's History, "tuq updated from 2026.11.10 to 2026.11.14" (decision 103). `false` when it
    /// still doesn't have it.
    pub(crate) async fn ensure_tuq(
        &self,
        ticket: &super::tickets::Ticket,
        tool: Tool,
        skill: &str,
    ) -> bool {
        let project = match self.project(ticket.key.project.as_str()).await {
            Ok(project) => project,
            Err(e) => {
                tracing::warn!(key = %ticket.key, error = %e, "the ticket's project isn't found: tuq isn't checked");
                return false;
            }
        };
        let homes = self.skill_homes(Some(&project.id)).await;
        let env = self.project_env(&project.id).await.unwrap_or_default();
        match self.tuq().ensure(tool, skill, &homes, &env).await {
            crate::tuq::Tuq::Ready {
                updated: Some(updated),
                ..
            } => {
                self.note_tuq_updated(ticket, &updated).await;
                true
            }
            crate::tuq::Tuq::Ready { .. } => true,
            crate::tuq::Tuq::Missing { reason, note } => {
                tracing::info!(key = %ticket.key, %tool, skill, reason, "the tool's tuq doesn't have the skill");
                if let Some(missing) = note {
                    self.note_tuq_missing(ticket, &missing).await;
                }
                false
            }
        }
    }

    /// The ticket's History line for tuq installed or updated for it (a note, Otaq's row).
    async fn note_tuq_updated(
        &self,
        ticket: &super::tickets::Ticket,
        updated: &crate::tuq::Updated,
    ) {
        let payload = serde_json::json!({
            "note": TUQ_UPDATED,
            "message": updated.text(),
            "tool": updated.tool.as_str(),
            "from": updated.from,
            "to": updated.to,
        });
        self.note_tuq(ticket, payload).await;
    }

    /// The ticket's History line for tuq's installer that just ran and left the stage's tool without its skill, and
    /// why (F-E1-1): it failed, or no tuq release has the skill. Not written again while the ticket's last tuq note
    /// already says the same, so a held stage checked again doesn't fill its History.
    async fn note_tuq_missing(
        &self,
        ticket: &super::tickets::Ticket,
        missing: &crate::tuq::Missing,
    ) {
        let message = missing.text();
        let last: Option<(Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT json_extract(payload_json, '$.note'), json_extract(payload_json, '$.message') FROM events
             WHERE ticket_id = ? AND kind = ? AND json_extract(payload_json, '$.note') IN (?, ?)
             ORDER BY at DESC, rowid DESC LIMIT 1",
        )
        .bind(&ticket.id)
        .bind(super::tickets::EventKind::StartNote.as_str())
        .bind(TUQ_UPDATED)
        .bind(TUQ_MISSING)
        .fetch_optional(self.store().pool())
        .await
        .unwrap_or_else(|e| {
            tracing::debug!(key = %ticket.key, error = %e, "the ticket's last tuq note isn't known");
            None
        });
        if last.is_some_and(|(note, said)| {
            note.as_deref() == Some(TUQ_MISSING) && said.as_deref() == Some(&message)
        }) {
            return;
        }
        let tool = match missing {
            crate::tuq::Missing::Failed { tool, .. }
            | crate::tuq::Missing::NoRelease { tool, .. } => tool,
        };
        let payload = serde_json::json!({
            "note": TUQ_MISSING,
            "message": message,
            "tool": tool.as_str(),
        });
        self.note_tuq(ticket, payload).await;
    }

    /// Writes a tuq note (`payload`) in the ticket's History, as Otaq's row.
    async fn note_tuq(&self, ticket: &super::tickets::Ticket, payload: serde_json::Value) {
        let result = async {
            let mut tx = self.store().begin_write().await?;
            super::tickets::record_event(
                &mut tx,
                &ticket.id,
                super::tickets::EventKind::StartNote,
                &crate::domain::Actor::current_user(),
                payload,
            )
            .await?;
            tx.commit().await?;
            Ok::<_, BoardError>(())
        }
        .await;
        if let Err(e) = result {
            tracing::warn!(key = %ticket.key, error = %e, "can't record tuq's note in the ticket's History");
        }
    }

    /// The tuq release `tool` has for the project with id `project_id`, for a session's record (piece 7 shows it).
    pub async fn tuq_version(&self, project_id: &str, tool: Tool) -> Option<String> {
        let homes = self.skill_homes(Some(project_id)).await;
        let tuq = self.tuq().clone();
        tokio::task::spawn_blocking(move || tuq.version(&homes, tool))
            .await
            .ok()
            .flatten()
    }

    /// Each of `tools`' tuq release as the service's own environment finds it, in `tools`' order (`None`: no tuq, or
    /// one without a release stamp), for Settings → About (decisions 100, 102).
    pub async fn tuq_versions(&self, tools: Vec<Tool>) -> Vec<(Tool, Option<String>)> {
        let homes = self.skill_homes(None).await;
        let tuq = self.tuq().clone();
        tokio::task::spawn_blocking(move || {
            tools
                .into_iter()
                .map(|tool| (tool, tuq.version(&homes, tool)))
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    /// The personal folders as the tools launched for the project with id `project_id` find them (`None`: the
    /// service's own environment only).
    async fn skill_homes(&self, project_id: Option<&str>) -> Homes {
        let Some(home) = self.skill_home.get().cloned().flatten() else {
            return Homes::default();
        };
        let rows = match project_id {
            Some(id) => self.project_env(id).await.unwrap_or_default(),
            None => Vec::new(),
        };
        Homes::with_env(Some(&home), &launch_var(&rows))
    }

    /// The personal folders and the project's folders for `ticket` of `project` (or the project as a whole).
    async fn skill_folders(
        &self,
        project: &str,
        ticket: Option<&str>,
    ) -> Result<(Homes, ProjectFolders), BoardError> {
        let project = self.project(project).await?;
        let homes = self.skill_homes(Some(&project.id)).await;
        // The project's skills are where its agent works (a one-repo project's checkout; with several repos the home's,
        // else the first repo's), read at that repo's base.
        let checkout = crate::repos::room::project_agent_folder(&project);
        let skills_repo = project
            .repos
            .iter()
            .find(|r| Path::new(&r.path) == checkout);
        let mut base = skills_repo
            .map(|r| r.base_branch.clone())
            .unwrap_or_default();
        if let Some(key) = ticket {
            let ticket = self.ticket(key).await?;
            // Where its sessions start: the room's root (a one-repo ticket's worktree).
            let worktree = ticket.room_root().filter(|path| path.is_dir());
            if let Some(worktree) = worktree {
                return Ok((
                    homes,
                    ProjectFolders {
                        checkout: Some(checkout),
                        worktree: Some(worktree),
                        committed: None,
                    },
                ));
            }
            // The ticket's base in that repo.
            if let Some(row) =
                skills_repo.and_then(|r| ticket.repos.iter().find(|t| t.repo == r.id))
            {
                row.base.branch().clone_into(&mut base);
            }
        }
        let committed = self.committed_skills(&checkout, &base).await;
        Ok((
            homes,
            ProjectFolders {
                checkout: Some(checkout),
                worktree: None,
                committed,
            },
        ))
    }

    /// The skill folders committed at `base` in the repository at `checkout`, relative to it
    /// (`.agents/skills/team-validate`): a skill's folder, or a link committed in its place. `None` when git can't
    /// say (no git, no such branch): then every skill in the checkout counts.
    async fn committed_skills(&self, checkout: &Path, base: &str) -> Option<HashSet<PathBuf>> {
        let git = self.git().ok()?;
        let folders: Vec<String> = PROJECT.iter().map(|parts| parts.join("/")).collect();
        for rev in [format!("refs/heads/{base}"), base.to_owned()] {
            let mut args = vec!["ls-tree", "-r", "--name-only", rev.as_str(), "--"];
            args.extend(folders.iter().map(String::as_str));
            match git.run(checkout, &args).await {
                Ok(out) => return Some(committed_folders(&out)),
                Err(e) => {
                    tracing::debug!(checkout = %checkout.display(), rev, error = %e, "can't list the committed skills");
                }
            }
        }
        None
    }
}

/// The skill folders in `git ls-tree -r --name-only` output: each path's first three parts (`.claude`, `skills`,
/// the skill's folder), joined as the platform joins them.
fn committed_folders(out: &str) -> HashSet<PathBuf> {
    out.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.trim().split('/').collect();
            (parts.len() >= 3).then(|| parts[..3].iter().collect::<PathBuf>())
        })
        .collect()
}

/// How a launched tool reads `name`: the project's variable (`rows`) of that name, else the service's.
fn launch_var(rows: &[(String, String)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + '_ {
    move |name| {
        rows.iter()
            .find(|(row, _)| same_env_name(row, name, Os::current()))
            .map(|(_, value)| value.into())
            .or_else(|| agent_tools::process_var(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committed_folders_are_the_skill_folders() {
        let out =
            ".agents/skills/team/SKILL.md\n.agents/skills/team/ref/a.md\n.claude/skills/linked\n";
        let found = committed_folders(out);
        assert_eq!(found.len(), 2);
        assert!(found.contains(&Path::new(".agents").join("skills").join("team")));
        assert!(found.contains(&Path::new(".claude").join("skills").join("linked")));
    }

    #[test]
    fn a_project_variable_wins_over_the_services() {
        let rows = vec![("CODEX_HOME".to_owned(), "/team/codex".to_owned())];
        let var = launch_var(&rows);
        assert_eq!(var("CODEX_HOME"), Some("/team/codex".into()));
        assert_eq!(
            var("SURELY_UNSET_FOR_THIS_SKILL_TEST"),
            agent_tools::process_var("SURELY_UNSET_FOR_THIS_SKILL_TEST")
        );
    }
}
