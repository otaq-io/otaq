//! `otaq prime`: the context a ticket's agent reads first (PLG-02, AGM-06; d0032, d0040, d0108).
//!
//! The ticket (title, What and why, base branch), then what its agent is told (AGM-06, UX-67): **its stage's
//! instructions** (the delivery's, for the session that writes the PR), then **the project's notes**, then **the stage it works in and that stage's skill**, then **the
//! flow**: every stage of the ticket's flow with what it is for (its description), then the **earlier stages** ([`Board::earlier_stages`]: each stage's latest run with its agent and result, oldest first),
//! then the ticket's **comments** in full, oldest first (CMT-07, d0109: the hand-over between stages; a report is
//! only named, never printed) and the **manual checks** listed for the user (d0125). After them the tickets it
//! depends on with their last comment from an Agent stage, pending questions, recorded decisions, and Otaq's own rules
//! (`stage next`, `stage done`, `--manual-check`). A ticket's agent sets no stage choices, so its prime lists none;
//! Noyan's lists the stages a new ticket may skip ([`skip_choices`]). The output is concise Markdown for an agent
//! ([`render`]); `--json` prints
//! the [`PrimeContext`] itself.

use serde::{Deserialize, Serialize};

use crate::agent_tools::AgentTool;
use crate::agent_tools::models::{ModelKind, ModelList};
use crate::agents::SessionRole;
use crate::board::comments::FeedbackComment;
use crate::board::conflicts::{Conflict, ConflictReason};
use crate::board::manual_checks::ManualCheck;
use crate::board::questions::HumanAnswer;
use crate::board::reports::AttachmentKind;
use crate::board::stage_choices::StageOptions;
use crate::board::ticket_comments::{CommentAuthor, OPEN_PATH, TicketComment};
use crate::board::tickets::Ticket;
use crate::board::{Board, BoardError};
use crate::domain::{Status, TicketKey};
use crate::flow::engine::RunResult;
use crate::flow::{Flow, Stage, StageKind};
use crate::naming;
use crate::skills::in_repos::ReposSection;

mod repos;
pub(crate) use repos::list_repos;
pub use repos::{ReposReader, render_repos, skill_line};

/// Everything `prime` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimeContext {
    pub ticket: Ticket,
    pub parents: Vec<Parent>,
    /// Questions from other agents waiting for this one (M10); empty until then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_questions: Vec<String>,
    /// The decisions this ticket's agent recorded (DEC-02), so a resumed or sent-back agent sees them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<crate::decisions::Decision>,
    /// The commit skill (d0050): Otaq's `commit`, which every session has from Otaq's plugin, named for the caller's
    /// tool (`/otaq:commit`; T2). Always set by [`Board::prime_context`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub commit_skill: String,
    /// The restack skill in the caller's tool's syntax: `/otaq:restack`.
    pub restack_skill: String,
    /// The branch conflicts with the one it merges into: the agent resolves that first, with the restack skill
    /// (a Delivery's conflict, or merging the base into a reopened ticket's branch; GIT-03, GIT-06, FLW-17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<Conflict>,
    /// The agent's own instructions and the project's notes (AGM-06).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<Instructions>,
    /// The project's repos, their instructions and skills, when it has several (tuq 121, 135, 141); `None` for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repos: Option<ReposSection>,
    /// The stage the session works in, its agent and its skill (AGM-06).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<CurrentStage>,
    /// Every stage of the ticket's flow, in order, with what it is for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flow: Vec<FlowStage>,
    /// The ticket's earlier stages (AGM-06), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<EarlierStage>,
    /// The ticket's comments (CMT-07), oldest first, deleted ones left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<TicketComment>,
    /// The questions this ticket's agents asked the user (`ask human`) with the user's answers, oldest first: every
    /// later stage and the checker read what the user decided.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_answers: Vec<HumanAnswer>,
    /// The manual checks listed for the user so far (d0125), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_checks: Vec<ManualCheck>,
    /// The pull request being prepared or already open (REV-10, REV-14): for the Open PR and Push skills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<PrimePr>,
    /// The tickets this ticket's agent created that never started: what it may still fix (d0129).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created_not_started: Vec<TicketKey>,
    /// Codex sessions only: the file to pass long text through with `--stdin-file` ([`crate::prime::long_text_file`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_text_file: Option<std::path::PathBuf>,
}

/// The "Pull request" section: what the skill proposes from, and what the user confirmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimePr {
    /// "GitHub", "Azure DevOps"; `None` when origin's host matches neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// origin, as Settings shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    pub view: crate::pr::flow::PrFlowView,
    /// The tickets merged into this one's branch, oldest first: the PR's description lists each of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged_in: Vec<MergedInTicket>,
    /// The repos the ticket changed, when it has several (tuq 136): one PR in each repo delivered by a PR, each with
    /// its own provider, remote and target; a home without a remote is merged locally instead (134). Empty for one
    /// repo, whose section reads as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<PrimePrRepo>,
}

/// One changed repo of a several-repo ticket's PR delivery (tuq 136).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimePrRepo {
    pub name: String,
    /// Its folder from the room's root (`backend`); empty for the home, the root itself.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
    /// "GitHub", "Azure DevOps"; `None` when its origin matches neither, or it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Its origin, as Settings shows it; `None` without a remote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// The branch its PR targets.
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// `pr` (open or push to its PR), `merged_locally` (a home without a remote: open no PR for it), `merged` or
    /// `closed` (its PR was marked: leave it).
    pub delivery: String,
    /// The full IDs of its PR's commits, oldest first: which of the section's commits are this repo's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
}

/// A ticket merged into the PR's ticket: its key, title and What and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedInTicket {
    pub key: TicketKey,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
}

/// A ticket this one depends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parent {
    pub key: TicketKey,
    pub title: String,
    pub status: Status,
    /// Its last comment from an Agent stage (CMT-07, [`Board::last_agent_comment`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_comment: Option<TicketComment>,
}

/// What an agent is told to follow (AGM-06, UX-67; d0108, d0040, d0068): its stage's own instructions (the
/// delivery's, for the session that writes the PR), then the notes every agent in the project gets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instructions {
    /// Where its own come from: the stage's name ("Dev"), or "Delivery".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The stage's own instructions; empty when it has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub own: String,
    /// The project's name ("shop-web").
    pub project: String,
    /// "Notes every agent in this project gets"; empty when it has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Instructions {
    /// "## Agent instructions (Dev)" with the stage's own (`heading` names them), then "## Notes every agent in
    /// shop-web gets"; each only when it has text.
    pub fn render(&self, heading: &str) -> String {
        let mut out = String::new();
        if !self.own.trim().is_empty() {
            let from = self
                .agent
                .as_deref()
                .map(|a| format!(" ({a})"))
                .unwrap_or_default();
            out.push_str(&format!("\n## {heading}{from}\n\n{}\n", self.own.trim()));
        }
        if !self.notes.trim().is_empty() {
            out.push_str(&format!(
                "\n## Notes every agent in {} gets\n\n{}\n",
                self.project,
                self.notes.trim()
            ));
        }
        out
    }
}

/// The stage a ticket's session works in (AGM-06): "Dev, as Developer, with the skill `/otaq:work-ticket`".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrentStage {
    /// The stage's name ("Dev").
    pub name: String,
    /// Who runs it, when named (an older context's agent); `None` now: the stage says who does it (UX-65).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The stage's skill, named as the caller's tool names it: Otaq's own by the plugin's namespace
    /// (`/otaq:work-ticket`, `$otaq:work-ticket`), the user's by its own name (`/team-dev`; T4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<String>,
    /// A repo's skill the stage names as `<repo>:<skill>` (135): its file, which the agent reads and follows
    /// (`backend/.claude/skills/run-tests/SKILL.md`); [`Self::skill`] keeps the name as the flow gives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<String>,
}

/// A stage of the flow as `prime` lists it: its name and what it is for, so every agent (and Noyan) knows what each
/// stage settles and when it matters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowStage {
    /// The stage's name ("Tech spec").
    pub name: String,
    /// What it settles and when it matters; `None` when the flow file gives it none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The stage the reader works in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub yours: bool,
    /// The user chose to skip it for this ticket.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
}

/// Every stage of `flow`, in order: `yours` is the reader's own stage's id, `skips` the ids the ticket skips.
pub fn flow_stages(flow: &Flow, yours: Option<&str>, skips: &[String]) -> Vec<FlowStage> {
    flow.stages
        .iter()
        .map(|s| FlowStage {
            name: s.name.clone(),
            description: s.description.clone(),
            yours: Some(s.id.as_str()) == yours,
            skipped: skips.contains(&s.id),
        })
        .collect()
}

/// The "## The flow" section: each stage with what it is for, the reader's own and the skipped ones marked; `lead`
/// opens it. Nothing when the flow has no stages.
pub fn render_flow(stages: &[FlowStage], lead: &str) -> String {
    if stages.is_empty() {
        return String::new();
    }
    let mut out = format!("\n## The flow\n\n{lead}\n\n");
    for stage in stages {
        out.push_str(&format!("- {}", stage.name));
        let marks: Vec<&str> = [
            (stage.yours, "your stage"),
            (stage.skipped, "skipped for this ticket"),
        ]
        .into_iter()
        .filter_map(|(on, mark)| on.then_some(mark))
        .collect();
        if !marks.is_empty() {
            out.push_str(&format!(" ({})", marks.join(", ")));
        }
        if let Some(description) = &stage.description {
            out.push_str(&format!(": {description}"));
        }
        out.push('\n');
    }
    out
}

/// What a ticket's agent (a work agent or a checker) is told above the flow's stages: a stage with nothing to add
/// finishes at once, as an ordinary finish; only the user skips a stage. A problem that belongs to an earlier stage
/// goes to the user, who sends the ticket back or answers: an agent never moves a ticket back itself.
pub fn flow_lead() -> String {
    let cmd = naming::COMMAND_NAME;
    format!(
        "The stages this ticket walks, in order, and what each is for. When your stage has nothing to add for this \
         ticket, finish it at once as usual, with a short note saying so (\"Nothing to settle: README-only change\"). \
         That is an ordinary finish, not a skip: only the user skips a stage. When you find a problem that belongs to \
         an earlier stage, skipped or already run (a product gap found in Dev, say), don't settle it in your stage \
         and never move the ticket back yourself: ask the user to send it back there, your reason on stdin: `{cmd} \
         ask human --send-back \"<stage>\" --stdin`, then end your turn. The user sends it back or answers here."
    )
}

/// A stage the ticket ran before (AGM-06), as its latest run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierStage {
    /// The stage's name ("Product spec").
    pub stage: String,
    /// The agent that ran it; "you" for a human check; `None` when it ran none (a skipped stage).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// An agent check's round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    pub result: RunResult,
}

impl EarlierStage {
    /// "Product spec · Spec writer · finished", "Validate · Validator · round 2 · passed", "QA · skipped".
    pub fn label(&self) -> String {
        let result = match self.result {
            RunResult::Passed => "passed",
            RunResult::Failed => "failed",
            RunResult::Done => "finished",
            RunResult::Skipped => "skipped",
            RunResult::Cancelled => "stopped",
            RunResult::NoResult => "ended without a verdict",
        };
        let mut parts = vec![self.stage.clone()];
        parts.extend(self.agent.clone());
        parts.extend(self.round.map(|r| format!("round {r}")));
        parts.push(result.to_owned());
        parts.join(" \u{b7} ")
    }
}

/// A stage of a new ticket whose choice Noyan may pass on for the user (AGM-06, AGM-08): only skipping it (UX-72: a
/// ticket can't pick its own model).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimeChoice {
    /// The stage's name ("Dev").
    pub stage: String,
    /// The flow marks the stage skippable.
    pub can_skip: bool,
}

/// A model as Settings shows it (AGT-02, AUDIT-y C2), for the core's own texts: "tool default" (no model, or the
/// tool's default entry), "<Display> · always the newest" for a follow choice, else the text as saved. The view
/// models' `agents::model_label` says the same for the screens.
pub fn model_text(model: Option<&str>, list: Option<&ModelList>) -> String {
    let id = model.map(str::trim).unwrap_or_default();
    match list.and_then(|l| l.entry(id)) {
        _ if id.is_empty() => TOOL_DEFAULT.to_owned(),
        Some(e) if e.kind == ModelKind::ToolDefault => TOOL_DEFAULT.to_owned(),
        Some(e) if e.kind == ModelKind::Follow => {
            format!("{} \u{b7} always the newest", e.display_name)
        }
        None if id == "default" && list.is_none() => TOOL_DEFAULT.to_owned(),
        _ => id.to_owned(),
    }
}

/// The tool default beside a tool's name: "Claude Code · tool default".
const TOOL_DEFAULT: &str = "tool default";

/// The stage choices of a new ticket in `project` that Noyan's prime lists (AGM-06, AGM-08): every stage a ticket may
/// skip.
pub async fn skip_choices(board: &Board, project: &str) -> Result<Vec<PrimeChoice>, BoardError> {
    let stages: Vec<StageOptions> = board.new_ticket_choices(project).await?.stages;
    Ok(stages
        .into_iter()
        .filter(|s| s.can_skip)
        .map(|s| PrimeChoice {
            stage: s.stage,
            can_skip: s.can_skip,
        })
        .collect())
}

/// The "## Stage choices" section of Noyan's prime (AGM-06, AGM-08): nothing when no stage may be skipped, else how to
/// pass on only the skips the user names (`--by-user`), with an example, and each stage that may be skipped.
pub fn render_choices(choices: &[PrimeChoice]) -> String {
    let Some(first) = choices.first() else {
        return String::new();
    };
    let cmd = naming::COMMAND_NAME;
    let skip = crate::board::stage_choices::SKIP;
    let lead = format!(
        "A new ticket runs every stage of the flow, each on its stage's own model. Pass on only the skips the user \
         names, with --by-user: `{cmd} create \"Title\" --stage \"{}={skip}\" --by-user --stdin`.",
        first.stage
    );
    let mut out = format!("\n## Stage choices\n\n{lead}\n\n");
    for c in choices.iter().filter(|c| c.can_skip) {
        out.push_str(&format!("- {}\n", c.stage));
        out.push_str("  - skip: the ticket passes this stage\n");
    }
    out
}

impl Board {
    /// The prime context of a ticket, its skills named for an agent of `tool` (ADP-05): the caller's session's
    /// tool, or a new session's for someone running `otaq prime` by hand. The stage's skill is its `skill:`, else
    /// Otaq's own for the stage; the commit skill is Otaq's `commit`. Each is named as the tool names it (T2).
    pub async fn prime_context(
        &self,
        key: &str,
        tool: &dyn AgentTool,
    ) -> Result<PrimeContext, BoardError> {
        let (mut context, _) = self
            .unnamed_prime_context(key, SessionRole::Developer)
            .await?;
        if let Some(stage) = context.stage.as_mut().filter(|s| s.follow.is_none()) {
            stage.skill = stage.skill.take().map(|skill| tool.skill_reference(&skill));
        }
        context.commit_skill = tool.skill_reference(&commit_skill());
        context.restack_skill = tool.skill_reference(crate::review::RESTACK_SKILL);
        Ok(context)
    }

    /// The prime context of `role`'s session (its stage: an Agent stage's, or an agent check's), with its skills by
    /// their own names, and the stage it runs in.
    async fn unnamed_prime_context(
        &self,
        key: &str,
        role: SessionRole,
    ) -> Result<(PrimeContext, Option<Stage>), BoardError> {
        let ticket = self.ticket(key).await?;
        let project = ticket.key.project.to_string();
        let tickets = self.tickets(&project).await?;
        let mut parents = Vec::new();
        for key in &ticket.depends_on {
            let Some(parent) = tickets.iter().find(|t| &t.key == key) else {
                continue;
            };
            parents.push(Parent {
                key: parent.key.clone(),
                title: parent.title.clone(),
                status: parent.status,
                last_comment: self.last_agent_comment(&parent.key.to_string()).await?,
            });
        }
        let flow = self.effective_flow(&project).await?;
        let skips = self.ticket_skips(&ticket, &flow).await?;
        let stage: Option<Stage> = match role {
            SessionRole::Validator => {
                crate::agents::resolve::check_stage_of(&flow, &ticket, &skips)
            }
            _ => crate::agents::resolve::agent_stage_of(&flow, &ticket, &skips),
        }
        .cloned();
        let own = stage
            .as_ref()
            .and_then(|s| Some((s.name.as_str(), s.who.instructions.as_deref()?)));
        let instructions = self.instructions(&project, own).await?;
        let flow_stages = flow_stages(&flow, stage.as_ref().map(|s| s.id.as_str()), &skips);
        let earlier = self
            .earlier_stages(&ticket, &flow, stage.as_ref().map(|s| s.id.as_str()))
            .await?;
        let conflict = self.conflict(&ticket.id).await?;
        let pull_request = self.prime_pr(&ticket).await?;
        // Questions from linked tickets' agents waiting for this one's answer (MSG-02).
        let cmd = naming::COMMAND_NAME;
        let pending_questions = self
            .pending_questions(&ticket.id)
            .await?
            .into_iter()
            .map(|m| {
                format!(
                    "{} from {}: {} \u{2014} answer with `{cmd} answer {} --stdin`",
                    m.id,
                    m.asker(),
                    m.question,
                    m.id
                )
            })
            .collect();
        let decisions = crate::decisions::list_by_ticket_id(self, &ticket.id).await?;
        let comments = self.ticket_comments(key).await?.comments;
        let user_answers = self.answered_human_questions(&ticket.id).await?;
        let manual_checks = self.manual_checks(key).await?.items;
        let created_not_started = crate::board::fixes::created_not_started(&ticket.key, &tickets);
        // Each repo's instructions and skills (135), and the file of a repo's skill the stage names.
        let named = stage.as_ref().and_then(|s| s.skill.as_deref());
        let (repos, follow) = self.ticket_repos(&ticket, named).await?;
        let context = PrimeContext {
            conflict,
            ticket,
            parents,
            pending_questions,
            decisions,
            commit_skill: String::new(),
            restack_skill: String::new(),
            instructions,
            repos,
            stage: stage.clone().map(|s| CurrentStage {
                name: s.name,
                agent: None,
                skill: s.skill,
                follow,
            }),
            flow: flow_stages,
            earlier,
            comments,
            user_answers,
            manual_checks,
            pull_request,
            created_not_started,
            long_text_file: None,
        };
        Ok((context, stage))
    }

    /// What an agent in `project` is told to follow (AGM-06, UX-67): `own`'s instructions (where they come from, "Dev"
    /// or "Delivery", and the text), then the project's notes; `None` when both are empty.
    pub async fn instructions(
        &self,
        project: &str,
        own: Option<(&str, &str)>,
    ) -> Result<Option<Instructions>, BoardError> {
        let from = own.map(|(from, _)| from.to_owned());
        let own = own
            .map(|(_, text)| text.trim().to_owned())
            .unwrap_or_default();
        let notes = self
            .project_settings(project)
            .await?
            .project_notes
            .trim()
            .to_owned();
        if own.is_empty() && notes.is_empty() {
            return Ok(None);
        }
        Ok(Some(Instructions {
            agent: from.filter(|_| !own.is_empty()),
            own,
            project: self.project(project).await?.name,
            notes,
        }))
    }

    /// The ticket's earlier stages (AGM-06): each stage's latest run that ended (the latest round of an agent check),
    /// oldest first, leaving out `except` (the reader's own stage, whose runs are its own work).
    pub async fn earlier_stages(
        &self,
        ticket: &Ticket,
        flow: &Flow,
        except: Option<&str>,
    ) -> Result<Vec<EarlierStage>, BoardError> {
        let mut latest: Vec<crate::board::stage_runs::StageRun> = Vec::new();
        for run in self.stage_runs(&ticket.key.to_string()).await? {
            if run.result.is_none() || Some(run.stage.as_str()) == except {
                continue;
            }
            latest.retain(|r| r.stage != run.stage);
            latest.push(run);
        }
        Ok(latest
            .into_iter()
            .filter_map(|run| {
                Some(EarlierStage {
                    stage: flow
                        .stage(&run.stage)
                        .map_or_else(|| run.stage.clone(), |s| s.name.clone()),
                    agent: match run.kind.as_str() {
                        "you" => Some("you".to_owned()),
                        _ => run.agent,
                    },
                    round: run.round,
                    result: run.result?,
                })
            })
            .collect())
    }

    /// A ticket's last comment from an Agent stage's agent (CMT-07): what its dependents read.
    /// A stage the flow no longer has counts as an Agent stage when the comment has no check round.
    pub async fn last_agent_comment(&self, key: &str) -> Result<Option<TicketComment>, BoardError> {
        let ticket = self.ticket(key).await?;
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        Ok(self
            .ticket_comments(key)
            .await?
            .comments
            .into_iter()
            .rev()
            .find(|c| match &c.author {
                CommentAuthor::Agent {
                    stage: Some(stage),
                    round,
                    ..
                } => flow
                    .stage(stage)
                    .map_or(round.is_none(), |s| s.kind == StageKind::Agent),
                _ => false,
            }))
    }

    /// The "Pull request" section, while a PR flow runs or once the ticket has a PR.
    async fn prime_pr(&self, ticket: &Ticket) -> Result<Option<PrimePr>, BoardError> {
        let flowing = self.pr_flow(&ticket.id).await?.is_some();
        if !flowing && ticket.flags.pr_number.is_none() {
            return Ok(None);
        }
        // A one-repo ticket's remote; with several repos each repo names its own (`repos` below), none for the ticket.
        let project = self.project(ticket.key.project.as_str()).await?;
        let url = match project.repos.as_slice() {
            [only] => {
                crate::pr::provider::origin_url(self.git()?, std::path::Path::new(&only.path)).await
            }
            _ => None,
        };
        let provider_of = |url: Option<&str>| {
            url.and_then(crate::pr::provider::Provider::detect)
                .map(|p| p.name().to_owned())
        };
        let repos = match self.delivered_repos(ticket).await? {
            None => Vec::new(),
            Some(repos) => {
                // Which repo each commit is in (tuq 136): the section lists them all, each with its repo.
                let mut commits: std::collections::HashMap<String, Vec<String>> =
                    Default::default();
                if let Ok(all) = self.pr_commits_all(ticket).await {
                    for c in all {
                        if let Some((id, _)) = &c.several {
                            commits.insert(
                                id.clone(),
                                c.commits.iter().map(|c| c.sha.clone()).collect(),
                            );
                        }
                    }
                }
                repos
                    .iter()
                    .map(|r| PrimePrRepo {
                        commits: commits.remove(&r.row.repo_id).unwrap_or_default(),
                        name: r.name().to_owned(),
                        folder: r.folder.clone(),
                        home: r.home,
                        provider: provider_of(r.origin.as_deref()),
                        remote: r.origin.as_deref().map(crate::pr::provider::display_remote),
                        target: r.row.base_branch.clone().unwrap_or_default(),
                        pr_number: r.row.pr_number.and_then(|n| u32::try_from(n).ok()),
                        pr_url: r.row.pr_url.clone(),
                        delivery: match () {
                            _ if r.merged_locally() => "merged_locally",
                            _ if r.landed() => "merged",
                            _ if r.closed() => "closed",
                            _ => "pr",
                        }
                        .to_owned(),
                    })
                    .collect()
            }
        };
        Ok(Some(PrimePr {
            provider: provider_of(url.as_deref()),
            remote: url.as_deref().map(crate::pr::provider::display_remote),
            view: self.pr_flow_view(&ticket.key.to_string()).await?,
            merged_in: self.merged_in_tickets(ticket).await?,
            repos,
        }))
    }

    /// The tickets merged into `ticket`'s branch, oldest first, with their title and What and why.
    async fn merged_in_tickets(&self, ticket: &Ticket) -> Result<Vec<MergedInTicket>, BoardError> {
        let mut out = Vec::new();
        for m in self.merged_in(&ticket.key.to_string()).await? {
            let merged = self.ticket(&m.key.to_string()).await?;
            out.push(MergedInTicket {
                key: merged.key,
                title: merged.title,
                body: merged.body.trim().to_owned(),
            });
        }
        Ok(out)
    }

    /// The summary of a ticket's latest `stage next` (into a human check or not, Q263).
    pub async fn review_summary(&self, ticket_id: &str) -> Result<Option<String>, BoardError> {
        let payload: Option<String> = sqlx::query_scalar(
            "SELECT payload_json FROM events WHERE ticket_id = ? AND kind IN (?, ?)
             ORDER BY at DESC, id DESC LIMIT 1",
        )
        .bind(ticket_id)
        .bind(crate::board::tickets::EventKind::ReviewSubmitted.as_str())
        .bind(crate::board::tickets::EventKind::StageFinished.as_str())
        .fetch_optional(self.store().pool())
        .await?;
        Ok(payload
            .and_then(|p| serde_json::from_str::<serde_json::Value>(&p).ok())
            .and_then(|p| p.get("summary")?.as_str().map(str::to_owned))
            .filter(|s| !s.trim().is_empty()))
    }
}

/// The commit skill every session runs (d0050), by its own name: Otaq's `commit`, which every session has from its
/// plugin (T2). "What this agent reads" marks it the same way ([`crate::agent_reads`]).
pub(crate) fn commit_skill() -> String {
    crate::board::settings::WorkflowStep::Commit
        .own_skill()
        .to_owned()
}

/// What `otaq prime --validate` prints for a validator (VAL-10, d0063, AGM-06, CMT-07): the ticket, the check's
/// agent's instructions and the project's notes, the earlier stages, the ticket's comments (earlier rounds' findings
/// among them), the user's line comments after a Send back, the linked tickets and the diff against the ticket's base.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidatePrime {
    pub ticket: Ticket,
    /// The round this validator judges, its own check stage's (two check stages count apart), and that stage's
    /// rounds.
    pub round: u32,
    pub rounds: u32,
    /// The check stage it judges for, its agent and its skill (no-skill-copies F6): "Validate, as Validator, with the
    /// skill `/team-validate`", so a validator still knows its skill after compaction or a resume. The skill is named
    /// as the caller's tool names it ([`Board::validate_prime_for`]), else by its own name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<CurrentStage>,
    /// Every stage of the ticket's flow, in order, with what it is for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flow: Vec<FlowStage>,
    /// The ticket's earlier stages (AGM-06), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<EarlierStage>,
    /// The ticket's comments (CMT-07), oldest first, deleted ones left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<TicketComment>,
    /// The questions this ticket's agents asked the user (`ask human`) with the user's answers, oldest first: every
    /// later stage and the checker read what the user decided.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub user_answers: Vec<HumanAnswer>,
    /// The manual checks listed for the user so far (d0125), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_checks: Vec<ManualCheck>,
    /// The committed change the check judges, in the worktree: `git diff <base_sha> HEAD`, or, after the user
    /// approved the ticket's work at a human check, only what changed since (tuq decision 116, [`ApprovedEarlier`]).
    /// With several repos (tuq 129), every changed repo's, each from its own approval or base, its paths from the
    /// room's root (`backend/api.rs`); a repo the ticket hasn't changed isn't in it (130).
    pub diff: String,
    /// What the user approved earlier, context and not in scope (tuq decision 116); `None` with no approval to
    /// narrow the check, when [`Self::diff`] is the whole branch, and with several repos ([`Self::approved_in`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<ApprovedEarlier>,
    /// With several repos: what the user approved earlier in each changed repo where an approval holds, in the
    /// ticket's repo order (tuq 129, 116).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved_in: Vec<ApprovedEarlier>,
    /// After a Send back: the user's line comments, each to check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<LineReview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<Instructions>,
    /// The project's repos, their instructions and skills, when it has several (tuq 121, 129, 135); `None` for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repos: Option<ReposSection>,
    /// Tickets this one depends on, with their last comments from an Agent stage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<Parent>,
    /// Tickets that depend on this one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Linked>,
    /// Codex sessions only: the file to pass long text through with `--stdin-file` ([`crate::prime::long_text_file`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_text_file: Option<std::path::PathBuf>,
}

/// The ticket's work the user approved at a human check, the latest approval (tuq decision 116): a check reads it as
/// context and judges only the changes made after it (`prime --validate`'s "Approved earlier").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedEarlier {
    /// The human check's name ("Spec review").
    pub stage: String,
    /// The commit approved.
    pub sha: String,
    /// Where the approved changes start: the branch's base below the approved commit.
    pub base: String,
    /// When the user approved it (ms).
    pub at: i64,
    /// The files the approved changes touched, as `git diff --name-status` prints them ("M\tREADME.md"); with several
    /// repos, from the room's root ("M\tbackend/README.md").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// With several repos: the repo it was approved in (`backend`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// With several repos: that repo's folder in the room (`backend`; empty for the home, the room's root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// The user's line comments of the latest Send back (`prime --validate`'s "The user's review").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineReview {
    pub round: u32,
    /// By file then line, oldest first on a line.
    pub comments: Vec<FeedbackComment>,
}

/// A linked ticket: key, title, status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Linked {
    pub key: TicketKey,
    pub title: String,
    pub status: Status,
}

impl Board {
    /// [`Board::validate_prime`] with the check stage's skill named as `tool` names it (the caller's session's tool,
    /// else a new session's), as the working prime names its stage's ([`Board::prime_context`]).
    pub async fn validate_prime_for(
        &self,
        key: &str,
        tool: &dyn AgentTool,
    ) -> Result<ValidatePrime, BoardError> {
        let mut context = self.validate_prime(key).await?;
        if let Some(stage) = context.stage.as_mut().filter(|s| s.follow.is_none()) {
            stage.skill = stage.skill.take().map(|skill| tool.skill_reference(&skill));
        }
        Ok(context)
    }

    /// The context of a ticket's validator (`otaq prime --validate`), its stage's skill by its own name.
    pub async fn validate_prime(&self, key: &str) -> Result<ValidatePrime, BoardError> {
        let (base, _) = self
            .unnamed_prime_context(key, SessionRole::Validator)
            .await?;
        let ticket = base.ticket;
        let project = ticket.key.project.to_string();
        let tickets = self.tickets(&project).await?;
        let linked = |t: &Ticket| Linked {
            key: t.key.clone(),
            title: t.title.clone(),
            status: t.status,
        };
        let children = tickets
            .iter()
            .filter(|t| t.depends_on.contains(&ticket.key))
            .map(linked)
            .collect();
        let rounds = self
            .effective_flow(&project)
            .await?
            .check_rounds(ticket.place.stage(), 0);
        let review = match &ticket.flags.sent_back {
            Some(sent) => Some(self.line_review(key, sent.round).await?),
            None => None,
        };
        // Its own stage's round: the open round's number (that stage's fails in a row plus one), else the stage's.
        let round = match self.open_round(&ticket.id).await? {
            Some(open) => open.round,
            None => {
                let counts = self.check_counts(&ticket.id).await?;
                ticket
                    .place
                    .stage()
                    .map_or(ticket.validation_round, |stage| counts.of(stage).fails)
                    + 1
            }
        };
        let (diff, approved, approved_in) = self.check_scope(&ticket).await?;
        Ok(ValidatePrime {
            round,
            rounds,
            stage: base.stage,
            flow: base.flow,
            earlier: base.earlier,
            comments: base.comments,
            user_answers: base.user_answers,
            manual_checks: base.manual_checks,
            diff,
            approved,
            approved_in,
            review,
            instructions: base.instructions,
            repos: base.repos,
            parents: base.parents,
            children,
            ticket,
            long_text_file: None,
        })
    }

    /// The line comments the user sent back in `round`, by file then line (a thread on one line keeps its order).
    async fn line_review(&self, key: &str, round: u32) -> Result<LineReview, BoardError> {
        let mut comments: Vec<FeedbackComment> = self
            .comments(key, Some(round))
            .await?
            .comments
            .into_iter()
            .filter(|c| !c.is_pending())
            .map(|c| FeedbackComment {
                file: c.file,
                line: c.line,
                side: c.side,
                body: c.body,
            })
            .collect();
        comments.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
        Ok(LineReview { round, comments })
    }

    /// What a check judges (tuq decision 116), in the ticket's worktree: the changes since the user's latest approval
    /// at a human check, with that approval as context; with none (or none that still holds, [`Self::approval`]),
    /// `git diff <base_sha> HEAD`, the whole branch. Empty when it has no worktree yet.
    async fn check_scope(
        &self,
        ticket: &Ticket,
    ) -> Result<(String, Option<ApprovedEarlier>, Vec<ApprovedEarlier>), BoardError> {
        if ticket.repos.len() > 1 {
            let (diff, approved) = self.check_scope_in_repos(ticket).await?;
            return Ok((diff, None, approved));
        }
        let Some(work) = ticket.one_repo() else {
            return Ok((String::new(), None, Vec::new()));
        };
        let base = self.current_base_sha(ticket).await?;
        let (Some(worktree), Some(base)) = (&work.worktree, &base) else {
            return Ok((String::new(), None, Vec::new()));
        };
        let worktree = std::path::Path::new(worktree);
        let git = self.git()?;
        let approved_sha = crate::repos::tickets::one_of_ticket(self.store().pool(), &ticket.id)
            .await?
            .and_then(|r| r.approved_sha);
        let Some((from, approved)) = self
            .approval(ticket, worktree, base, approved_sha, ticket.base().branch())
            .await?
        else {
            return Ok((
                git.run(worktree, &["diff", base, "HEAD"]).await?,
                None,
                Vec::new(),
            ));
        };
        // An approval right before the check (Review → a check, a Pass into an agent check) leaves this diff empty:
        // decision 116 as written, the check has nothing new to judge and prime says so ([`render_approved_earlier`]).
        // The one place to change if such a check should read the whole branch instead: return the whole-branch
        // diff with no approval here when this one is empty.
        let diff = git.run(worktree, &["diff", &from, "HEAD"]).await?;
        Ok((diff, Some(approved), Vec::new()))
    }

    /// [`Self::check_scope`] of a ticket with several repos (tuq 129, 130, 116): one diff over every repo the ticket
    /// changed, its paths from the room's root (`backend/api.rs`), each repo from its own approval (the commit the user
    /// last approved there, as with one repo) or, with none that holds, from its base. A repo the ticket hasn't changed
    /// is read at its base and isn't in the diff; one with nothing new since its approval adds nothing to it. Each
    /// repo's approval that holds is context.
    async fn check_scope_in_repos(
        &self,
        ticket: &Ticket,
    ) -> Result<(String, Vec<ApprovedEarlier>), BoardError> {
        let git = self.git()?;
        let rows = crate::repos::tickets::of_ticket(self.store().pool(), &ticket.id).await?;
        let root = ticket.room_root();
        let mut diff = String::new();
        let mut approvals = Vec::new();
        for repo in &ticket.repos {
            let (Some(worktree), Some(row)) = (
                repo.worktree.as_deref(),
                rows.iter().find(|r| r.repo_id == repo.repo),
            ) else {
                continue;
            };
            let Some(base) = self.current_base_sha_in(ticket, repo, &row.path).await? else {
                continue;
            };
            let worktree = std::path::Path::new(worktree);
            // Unchanged (130): no commit of the ticket's own beyond its base.
            let ahead = git
                .run(worktree, &["rev-list", "--count", &format!("{base}..HEAD")])
                .await
                .is_ok_and(|n| n.trim() != "0");
            if !ahead {
                continue;
            }
            let folder = root
                .as_deref()
                .and_then(|root| worktree.strip_prefix(root).ok())
                .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| repo.name.clone());
            let from = match self
                .approval(
                    ticket,
                    worktree,
                    &base,
                    row.approved_sha.clone(),
                    repo.base.branch(),
                )
                .await?
            {
                Some((from, mut approved)) => {
                    approved.repo = Some(repo.name.clone());
                    approved.files = approved
                        .files
                        .iter()
                        .map(|line| in_folder(&folder, line))
                        .collect();
                    approved.folder = Some(folder.clone());
                    approvals.push(approved);
                    from
                }
                None => base,
            };
            let (src, dst) = match folder.as_str() {
                "" => ("a/".to_owned(), "b/".to_owned()),
                f => (format!("a/{f}/"), format!("b/{f}/")),
            };
            let src = format!("--src-prefix={src}");
            let dst = format!("--dst-prefix={dst}");
            let part = git
                .run(worktree, &["diff", &src, &dst, &from, "HEAD"])
                .await?;
            if part.trim().is_empty() {
                continue;
            }
            if !diff.is_empty() && !diff.ends_with('\n') {
                diff.push('\n');
            }
            diff.push_str(&part);
        }
        Ok((diff, approvals))
    }

    /// The ticket's latest approval (tuq decision 116) in one repo, where the user approved `approved_sha`, and what
    /// the check's diff starts from there: the approved commit, or, when the base (`base_branch`) was merged into the
    /// branch after it, the approved commit's tree with those base commits merged in ([`Board::reviewed_with_target`]).
    /// `None`, so the whole branch is judged as with no approval, when there's none, its commit is no longer on the
    /// branch (reset or rebased by hand) or already on the base (it approved nothing of the ticket's own).
    async fn approval(
        &self,
        ticket: &Ticket,
        worktree: &std::path::Path,
        base: &str,
        approved_sha: Option<String>,
        base_branch: &str,
    ) -> Result<Option<(String, ApprovedEarlier)>, BoardError> {
        let row: Option<(Option<String>, Option<i64>)> =
            sqlx::query_as("SELECT approved_stage_id, approved_at FROM tickets WHERE id = ?")
                .bind(&ticket.id)
                .fetch_optional(self.store().pool())
                .await
                .map_err(crate::store::StoreError::from)?;
        let row = row.map(|(stage_id, at)| (approved_sha, stage_id, at));
        let Some((Some(sha), stage_id, at)) = row else {
            return Ok(None);
        };
        let git = self.git()?;
        let Some(head) = git.resolve(worktree, "HEAD").await? else {
            return Ok(None);
        };
        // A commit git can't find (gone with a rebase) is no ancestor.
        let on_branch = git
            .is_ancestor(worktree, &sha, &head)
            .await
            .unwrap_or(false);
        let on_base = git.is_ancestor(worktree, &sha, base).await.unwrap_or(false);
        if !on_branch || on_base {
            return Ok(None);
        }
        let Ok(own_base) = git.run(worktree, &["merge-base", base, &sha]).await else {
            return Ok(None);
        };
        let own_base = own_base.trim().to_owned();
        let files: Vec<String> = git
            .run(worktree, &["diff", "--name-status", &own_base, &sha])
            .await?
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_owned)
            .collect();
        if files.is_empty() {
            return Ok(None);
        }
        let (from, _) = self
            .reviewed_with_target(worktree, &sha, &head, base_branch)
            .await?;
        let flow = self.effective_flow(ticket.key.project.as_str()).await?;
        let stage = stage_id
            .as_deref()
            .map(|id| flow.stage(id).map_or(id, |s| s.name.as_str()).to_owned())
            .unwrap_or_default();
        Ok(Some((
            from,
            ApprovedEarlier {
                stage,
                sha,
                base: own_base,
                at: at.unwrap_or_default(),
                files,
                repo: None,
                folder: None,
            },
        )))
    }
}

/// A `git diff --name-status` line ("M\tREADME.md", "R100\told\tnew") with its paths from the room's root, inside
/// `folder` (the home's own, `""`, stay as they are).
fn in_folder(folder: &str, line: &str) -> String {
    if folder.is_empty() {
        return line.to_owned();
    }
    let mut parts = line.split('\t');
    let status = parts.next().unwrap_or_default();
    let paths: Vec<String> = parts.map(|p| format!("{folder}/{p}")).collect();
    std::iter::once(status.to_owned())
        .chain(paths)
        .collect::<Vec<_>>()
        .join("\t")
}

/// "## Approved earlier" for a ticket with several repos (tuq 129, 116): the user's approval in each repo it holds in
/// is context, not in scope, and the diff below is what changed since in every repo; with nothing changed since in
/// any, the check has nothing new to judge.
fn render_approved_earlier_in(approved: &[ApprovedEarlier], diff: &str) -> String {
    let Some(first) = approved.first() else {
        return String::new();
    };
    let short = |sha: &str| sha.chars().take(12).collect::<String>();
    let at = crate::board::ticket_comments::clock(first.at)
        .map(|t| format!(" ({t})"))
        .unwrap_or_default();
    let stage = if first.stage.is_empty() {
        "a review step".to_owned()
    } else {
        first.stage.clone()
    };
    let name = |a: &ApprovedEarlier| a.repo.clone().unwrap_or_default();
    let upto = approved
        .iter()
        .map(|a| format!("in {} up to `{}`", name(a), short(&a.sha)))
        .collect::<Vec<_>>()
        .join(", ");
    let read = approved
        .iter()
        .map(|a| {
            let git = match a.folder.as_deref() {
                None | Some("") => "git".to_owned(),
                Some(folder) => format!("git -C {folder}"),
            };
            format!("`{git} diff {} {}`", short(&a.base), short(&a.sha))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = format!(
        "\n## Approved earlier\n\nThe user approved this ticket's work at {stage}{at}: {upto}. Those changes are \
         context, not in scope: read them when you need them ({read}, files below), and never fail the ticket for \
         them or note them as out of scope. "
    );
    if diff.trim().is_empty() {
        out.push_str(&format!(
            "Nothing changed since the user approved it at {stage}: there is nothing new to judge, so pass with a \
             short note saying so.\n"
        ));
    } else {
        out.push_str("Judge only the diff below, the changes made since in every repo.\n");
    }
    let files: Vec<&String> = approved.iter().flat_map(|a| &a.files).collect();
    if !files.is_empty() {
        out.push('\n');
        for file in files {
            let (status, path) = file.split_once('\t').unwrap_or(("", file));
            out.push_str(&format!("- {status} {}\n", path.replace('\t', " → ")));
        }
    }
    out
}

/// "## Approved earlier" (tuq decision 116): what the user approved is context, not in scope, and the diff below is
/// what changed since; with nothing changed since, the check has nothing new to judge.
fn render_approved_earlier(approved: &ApprovedEarlier, diff: &str) -> String {
    let short = |sha: &str| sha.chars().take(12).collect::<String>();
    let at = crate::board::ticket_comments::clock(approved.at)
        .map(|t| format!(" ({t})"))
        .unwrap_or_default();
    let stage = if approved.stage.is_empty() {
        "a review step".to_owned()
    } else {
        approved.stage.clone()
    };
    let mut out = format!(
        "\n## Approved earlier\n\nThe user approved this ticket's work up to `{sha}` at {stage}{at}. Those changes \
         are context, not in scope: read them when you need them (`git diff {base} {sha}`, files below), and never \
         fail the ticket for them or note them as out of scope. ",
        sha = short(&approved.sha),
        base = short(&approved.base),
    );
    if diff.trim().is_empty() {
        out.push_str(&format!(
            "Nothing changed since the user approved it at {stage}: there is nothing new to judge, so pass with a \
             short note saying so.\n"
        ));
    } else {
        out.push_str("Judge only the diff below, the changes made since.\n");
    }
    if !approved.files.is_empty() {
        out.push('\n');
        for file in &approved.files {
            let (status, path) = file.split_once('\t').unwrap_or(("", file));
            out.push_str(&format!("- {status} {}\n", path.replace('\t', " → ")));
        }
    }
    out
}

/// "Your stage": the stage and its skill ("Dev, with the skill `/otaq:work-ticket`."), in a working agent's prime and a
/// validator's.
fn render_your_stage(stage: &CurrentStage) -> String {
    let mut out = format!("\n## Your stage\n\n{}", stage.name);
    if let Some(agent) = &stage.agent {
        out.push_str(&format!(", as {agent}"));
    }
    if let Some(skill) = &stage.skill {
        out.push_str(&format!(", with the skill `{skill}`"));
    }
    if let Some(file) = &stage.follow {
        out.push_str(&format!(": read {file} and follow it"));
    }
    out.push_str(".\n");
    out
}

/// The Markdown a validator reads.
pub fn render_validate(ctx: &ValidatePrime) -> String {
    let t = &ctx.ticket;
    let cmd = naming::COMMAND_NAME;
    let mut out = format!("# Validate {} · {}\n\n", t.key, t.title);
    out.push_str(&format!(
        "You are the checker for {} ticket {}: a read-only judge of its agent's work (round {} of {}). Never \
         edit files, never commit and never fix anything.\n",
        naming::PRODUCT_NAME,
        t.key,
        ctx.round,
        ctx.rounds
    ));
    out.push_str("\n## What and why\n\n");
    out.push_str(if t.body.trim().is_empty() {
        "(no description)"
    } else {
        t.body.trim()
    });
    out.push('\n');
    out.push_str(&render_plan(&t.plan));
    if let Some(i) = &ctx.instructions {
        out.push_str(&i.render("Agent instructions"));
    }
    if let Some(repos) = &ctx.repos {
        out.push_str(&render_repos(repos, ReposReader::Checker));
    }
    if let Some(stage) = &ctx.stage {
        out.push_str(&render_your_stage(stage));
    }
    out.push_str(&render_flow(&ctx.flow, &flow_lead()));
    out.push_str(&render_earlier(&ctx.earlier));
    out.push_str(&render_comments(&ctx.ticket.key, &ctx.comments));
    out.push_str(&render_user_answers(&ctx.user_answers));
    out.push_str(&render_manual_checks(&ctx.manual_checks));
    if let Some(review) = ctx.review.as_ref().filter(|r| !r.comments.is_empty()) {
        out.push_str(&format!(
            "\n## The user's review (Send back, round {})\n\nCheck that each line comment was addressed.\n\n",
            review.round
        ));
        for c in &review.comments {
            out.push_str(&format!(
                "- {}:{}: {}\n",
                c.file,
                c.line,
                nest_headings(c.body.trim())
            ));
        }
    }
    if !ctx.parents.is_empty() || !ctx.children.is_empty() {
        out.push_str(
            "\n## Linked tickets\n\nA gap another of these covers is a note, not a failure.\n",
        );
        for p in &ctx.parents {
            out.push_str(&format!(
                "\n- depends on {} · {} ({})\n",
                p.key,
                p.title,
                p.status.label()
            ));
            if let Some(comment) = &p.last_comment {
                render_last_comment(&mut out, &p.key, comment);
            }
        }
        for c in &ctx.children {
            out.push_str(&format!(
                "- needed by {} · {} ({})\n",
                c.key,
                c.title,
                c.status.label()
            ));
        }
    }
    if let Some(approved) = &ctx.approved {
        out.push_str(&render_approved_earlier(approved, &ctx.diff));
    }
    out.push_str(&render_approved_earlier_in(&ctx.approved_in, &ctx.diff));
    out.push_str(&format!(
        "\n## The diff\n\n```diff\n{}\n```\n\n## Your verdict\n\nKeep it short: one or two lines, one line per \
         finding with its file and line; notes start with \"Note:\". When the diff touches something shared, add a \
         `Checked: safe because …` line (see your skill). A suspicion you couldn't prove is a note, never a \
         failure. Finish with `{cmd} check pass --stdin` or \
         `{cmd} check fail --stdin` and the verdict on stdin. The agent's comment says what it ran; decide yourself \
         whether to run it again. Save any run to a file in `${dir}` (never in the worktree) and name it in the \
         verdict. {manual} {skills}\n",
        ctx.diff.trim_end(),
        dir = naming::resource_dir_env_var(),
        manual = MANUAL_CHECK_RULE.replace("{cmd}", cmd).replace("{command}", "check pass|fail"),
        skills = no_self_start_rule(),
    ));
    out.push_str(&render_long_text_file(ctx.long_text_file.as_deref()));
    out
}

/// The "resolve this first" section: what conflicts, and the restack skill.
fn render_conflict(c: &Conflict, restack: &str) -> String {
    let lead = match c.reason {
        ConflictReason::Reopen => format!(
            "Reopened: merging `{}` into this branch conflicted. Resolve it first with the restack skill (`{restack}`).",
            c.target
        ),
        ConflictReason::Merge | ConflictReason::TestMerge => format!(
            "This branch conflicts with the latest `{}`. Merge `{}` into it and resolve the conflicts first, \
             with the restack skill (`{restack}`).",
            c.target, c.target
        ),
        ConflictReason::MergeCheck => format!(
            "The project's merge check failed on this branch with the latest `{}` merged in; nothing was merged. \
             Merge `{}` into it with the restack skill (`{restack}`), fix what failed (the latest comment's \
             report has the output), then submit again.",
            c.target, c.target
        ),
    };
    let mut out = format!("\n## Resolve first\n\n{lead}\n");
    if !c.files.is_empty() {
        out.push_str("\nConflicting files:\n");
        for file in &c.files {
            out.push_str(&format!("- {file}\n"));
        }
    }
    out
}

/// The "Pull request" section (REV-10): provider, target, branch, the commits to propose, and what the user
/// confirmed.
fn render_pr(pr: &PrimePr) -> String {
    use crate::pr::flow::{FlowKind, FlowState};
    let v = &pr.view;
    let mut out = String::from("\n## Pull request\n\n");
    if pr.repos.is_empty() {
        let remote = pr.remote.as_deref().unwrap_or("none");
        match &pr.provider {
            Some(provider) => out.push_str(&format!("- Provider: {provider} (origin {remote})\n")),
            None => out.push_str(&format!(
                "- Provider: not detected (origin {remote}): the built-in skills only handle GitHub and Azure DevOps\n"
            )),
        }
        out.push_str(&format!("- Target branch: `{}`\n", v.target));
    } else {
        render_pr_repos(&mut out, &pr.repos);
    }
    if v.branch_locked {
        out.push_str(&format!(
            "- Branch: `{}` (pushed; it can't be renamed)\n",
            v.branch
        ));
    } else {
        out.push_str(&format!(
            "- Branch: `{}` (temporary; propose its real name)\n",
            v.branch
        ));
    }
    if let (Some(n), Some(url)) = (v.pr_number, &v.pr_url) {
        out.push_str(&format!("- PR: #{n} {url}\n"));
    }
    // An automatic Delivery's flow (FLW-15): the skill keys on the word `automatic`.
    if v.flow.as_ref().is_some_and(|f| f.automatic) {
        out.push_str(&format!(
            "- Mode: automatic (no dialog): nobody reviews your proposal; {} confirms it at once\n",
            naming::PRODUCT_NAME
        ));
    }
    if !pr.merged_in.is_empty() {
        out.push_str(
            "\nTickets merged into this one (the PR's description lists each of them, with its key and title, and \
             says what it changed):\n",
        );
        for m in &pr.merged_in {
            out.push_str(&format!("- {} \u{b7} {}\n", m.key, m.title));
            match m.body.is_empty() {
                true => out.push_str("  (no description)\n"),
                false => quote(&mut out, "  ", &m.body),
            }
        }
    }
    let kind = v.flow.as_ref().map(|f| f.kind);
    let pushed = v.commits.iter().filter(|c| c.pushed).count();
    if pushed > 0 {
        out.push_str("\nAlready on the PR (leave them as they are):\n");
        for c in v.commits.iter().filter(|c| c.pushed) {
            out.push_str(&format!("- {} {}\n", short(&c.sha), subject(&c.message)));
        }
    }
    let lead = match kind {
        Some(FlowKind::Push) => "New commits to propose messages for, oldest first:",
        _ => "Commits that go into the PR, oldest first (propose one message for each):",
    };
    out.push_str(&format!("\n{lead}\n"));
    for c in v.commits.iter().filter(|c| !c.pushed) {
        match pr.repos.iter().find(|r| r.commits.contains(&c.sha)) {
            None => out.push_str(&format!("- {} {}\n", short(&c.sha), subject(&c.message))),
            Some(repo) => out.push_str(&format!(
                "- {} {} (in {})\n",
                short(&c.sha),
                subject(&c.message),
                repo.name
            )),
        }
    }
    if let Some(flow) = &v.flow {
        match (flow.state, &flow.confirmed) {
            (FlowState::Pushing, Some(confirmed)) => {
                let who = match flow.automatic {
                    true => format!("{} confirmed it automatically.", naming::PRODUCT_NAME),
                    false => "The user confirmed.".to_owned(),
                };
                out.push_str(
                    &format!("\n**{who}** {} renamed the branch and reworded the commits. Push exactly this:\n\n", naming::PRODUCT_NAME),
                );
                out.push_str(&format!("- Branch: `{}`\n", confirmed.branch));
                if !confirmed.title.is_empty() {
                    out.push_str(&format!("- Title: {}\n", confirmed.title));
                }
                if !confirmed.description.is_empty() {
                    out.push_str("- Description:\n\n");
                    for line in confirmed.description.lines() {
                        out.push_str(&format!("  > {line}\n").replace("  > \n", "  >\n"));
                    }
                }
            }
            (FlowState::Proposed, _) => out.push_str(
                &format!("\nYour proposal is with the user. Wait: nothing is pushed until {} says they confirmed.\n", naming::PRODUCT_NAME),
            ),
            _ => out.push_str(&format!(
                "\nPropose with `{} pr propose --stdin`; don't push yet.\n",
                naming::COMMAND_NAME
            )),
        }
    }
    out
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

/// The repos of a several-repo ticket's "Pull request" section (tuq 136, 134): one line per changed repo, what it
/// takes (a PR, with its provider, remote and target, or nothing more), and how to report each PR.
fn render_pr_repos(out: &mut String, repos: &[PrimePrRepo]) {
    let cmd = naming::COMMAND_NAME;
    out.push_str(
        "- Repos: this ticket changed several. Open one PR in each repo marked **PR** (push to its PR if it has one), \
         each PR linking the ticket's other PRs; write the order to merge them in the PR text only when it matters \
         (\"merge after backend #12\"). Run git inside the repo's folder.\n",
    );
    for r in repos {
        let folder = match r.folder.is_empty() {
            true => "the room's root".to_owned(),
            false => format!("folder `{}/`", r.folder),
        };
        let home = if r.home { ", the home" } else { "" };
        let line = match r.delivery.as_str() {
            "merged_locally" => format!(
                "no remote: {} merged it locally on Approve; open no PR for it",
                naming::PRODUCT_NAME
            ),
            "merged" => "its PR was marked merged: leave it".to_owned(),
            "closed" => "its PR was marked closed: leave it".to_owned(),
            _ => {
                let remote = r.remote.as_deref().unwrap_or("none");
                let provider = match &r.provider {
                    Some(p) => format!("{p} (origin {remote})"),
                    None => format!(
                        "not detected (origin {remote}): the built-in skills only handle GitHub and Azure DevOps"
                    ),
                };
                let pr = match (r.pr_number, &r.pr_url) {
                    (Some(n), Some(url)) => format!(", PR #{n} {url}"),
                    _ => String::new(),
                };
                format!(
                    "**PR** into `{}`; provider {provider}{pr}; report it with `{cmd} pr opened <url> --repo {}`",
                    r.target, r.name
                )
            }
        };
        out.push_str(&format!("  - `{}` ({folder}{home}): {line}\n", r.name));
    }
}

fn subject(message: &str) -> &str {
    message.lines().next().unwrap_or_default()
}

/// How many levels a heading inside a comment's body is pushed down (tuq 110): a comment sits under `### <heading>`,
/// so its `#` reads as `####`.
const NESTED_BY: usize = 3;

/// A comment's body with each Markdown heading pushed down below the comment's own `###` heading (tuq 110), so no
/// heading in it reads as one of `prime`'s sections: `# Done` becomes `#### Done`, capped at `######`. Only ATX
/// headings count (up to 3 spaces, 1 to 6 `#`, then a space, a tab or the line's end: never `#123` or `#tag`); lines
/// inside a fenced code block (backticks or tildes) are left alone, and nothing else changes. A body with no heading
/// comes back as it is.
pub fn nest_headings(body: &str) -> std::borrow::Cow<'_, str> {
    let mut out = String::with_capacity(body.len() + 16);
    let mut changed = false;
    // The open fence's character and length, while inside one.
    let mut fence: Option<(char, usize)> = None;
    for line in body.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        let ending = &line[text.len()..];
        match fence {
            Some(open) => {
                if closes_fence(text, open) {
                    fence = None;
                }
                out.push_str(line);
            }
            None => {
                if let Some(open) = opens_fence(text) {
                    fence = Some(open);
                    out.push_str(line);
                } else if let Some((indent, level)) = atx_heading(text) {
                    out.push_str(&text[..indent]);
                    out.push_str(&"#".repeat((level + NESTED_BY).min(6)));
                    out.push_str(&text[indent + level..]);
                    out.push_str(ending);
                    changed = true;
                } else {
                    out.push_str(line);
                }
            }
        }
    }
    match changed {
        true => std::borrow::Cow::Owned(out),
        false => std::borrow::Cow::Borrowed(body),
    }
}

/// Up to 3 leading spaces: their count, or nothing for a line indented further (an indented code block's).
fn indent_of(line: &str) -> Option<usize> {
    let n = line.len() - line.trim_start_matches(' ').len();
    (n <= 3).then_some(n)
}

/// An ATX heading line: its indent and level (`## x` is `(0, 2)`).
fn atx_heading(line: &str) -> Option<(usize, usize)> {
    let indent = indent_of(line)?;
    let rest = &line[indent..];
    let level = rest.len() - rest.trim_start_matches('#').len();
    if !(1..=6).contains(&level) {
        return None;
    }
    match rest[level..].chars().next() {
        None | Some(' ') | Some('\t') => Some((indent, level)),
        Some(_) => None,
    }
}

/// A line opening a fenced code block: its character and length (3 or more backticks or tildes; a backtick fence's
/// info string holds no backtick).
fn opens_fence(line: &str) -> Option<(char, usize)> {
    let rest = &line[indent_of(line)?..];
    let ch = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = rest.len() - rest.trim_start_matches(ch).len();
    if len < 3 || (ch == '`' && rest[len..].contains('`')) {
        return None;
    }
    Some((ch, len))
}

/// Whether `line` closes the fence `open`: the same character, at least as many, and nothing after but spaces.
fn closes_fence(line: &str, (ch, len): (char, usize)) -> bool {
    let Some(indent) = indent_of(line) else {
        return false;
    };
    let rest = &line[indent..];
    let run = rest.len() - rest.trim_start_matches(ch).len();
    run >= len && rest[run..].trim().is_empty()
}

/// `> ` before each line of a quoted comment, indented by `indent`.
fn quote(out: &mut String, indent: &str, text: &str) {
    for line in text.trim().lines() {
        let line = line.trim_end();
        match line.is_empty() {
            true => out.push_str(&format!("{indent}>\n")),
            false => out.push_str(&format!("{indent}> {line}\n")),
        }
    }
}

/// The "## Earlier stages" section (AGM-06, CMT-07): one line per stage's latest run, oldest first (what they said
/// is in the comments); nothing when the ticket ran no other stage.
pub fn render_earlier(earlier: &[EarlierStage]) -> String {
    if earlier.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## Earlier stages\n\n");
    for run in earlier {
        out.push_str(&format!("- {}\n", run.label()));
    }
    out
}

/// The heading of the user's reports in `prime` (RPT-01): the shipped skills tell agents to open them first.
pub const REPORTS_FROM_YOU: &str = "Reports from you \u{b7} read these before you start";

/// The "## Reports from you" section (RPT-01, d0109; tuq 002): every file the user attached, oldest first, with its
/// name, size and `otaq report KEY N` (text) or "open this path to view it" (images and other files), and the first
/// line of the comment it came with; nothing when the user attached none. Never a file's bytes.
pub fn render_reports_from_you(key: &TicketKey, comments: &[TicketComment]) -> String {
    let mine: Vec<&TicketComment> = comments
        .iter()
        .filter(|c| !c.attachments.is_empty() && matches!(c.author, CommentAuthor::User { .. }))
        .collect();
    if mine.is_empty() {
        return String::new();
    }
    let mut out = format!("\n## {REPORTS_FROM_YOU}\n\n");
    for c in mine {
        let line = c
            .body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or_default();
        for a in &c.attachments {
            let open = match a.kind {
                AttachmentKind::Text => format!("`{}`", c.report_command(key, a.n)),
                AttachmentKind::Image | AttachmentKind::Other => {
                    format!("{OPEN_PATH}: `{}`", a.path)
                }
            };
            // A comment of only attachments (tuq 007) has no line to quote: "With comment 3 (You · 3:05 pm)".
            let said = match line {
                "" => String::new(),
                line => format!(": {line}"),
            };
            out.push_str(&format!(
                "- {} \u{b7} {} \u{b7} {open}\n  With comment {} ({}){said}\n",
                a.name,
                a.size_and_lines(),
                c.n,
                c.heading(),
            ));
        }
    }
    out
}

/// The file a Codex session passes long text to `otaq` through (fixes-before-0-3, piece 1): `otaq-<session>.md` in the
/// temporary folder, which Codex's sandbox may write to and which the session inherits from the service. Named for the
/// session, so agents working side by side never share one; never in the worktree, where an uncommitted file stops
/// `otaq stage next`.
pub fn long_text_file(session: &str) -> std::path::PathBuf {
    let session: String = session
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' => c,
            _ => '-',
        })
        .collect();
    std::env::temp_dir().join(format!("{}-{session}.md", naming::COMMAND_NAME))
}

/// What a Codex session's `prime` adds (fixes-before-0-3, piece 1): Codex runs a command that feeds `otaq` through a
/// heredoc, a pipe or `<` in its sandbox, where `otaq` can't reach the service, while a plain `otaq …` command
/// matches Codex's `otaq` rule and runs outside it. So the text goes to `file` first and `--stdin-file` reads it; the
/// path is written out in full, as a `$VARIABLE` in it stops the rule matching too. Empty without a file (every other
/// tool's session).
pub fn render_long_text_file(file: Option<&std::path::Path>) -> String {
    let Some(file) = file else {
        return String::new();
    };
    let cmd = naming::COMMAND_NAME;
    let file = file.display();
    format!(
        "\n## Long text in Codex\n\n\
         Codex runs a command that passes text to `{cmd}` with a heredoc (`<<`), a pipe (`|`) or `<` in its sandbox, \
         where `{cmd}` can't reach {product} (\"the background service isn't running\"). So wherever these rules or a \
         skill pass text to `{cmd}` with `--stdin`, write the text to \"{file}\" first, then run the command with \
         `--stdin-file \"{file}\"` in place of `--stdin`: two commands, each run on its own (an `{cmd}` in the same \
         command as the heredoc runs in the sandbox too), the path written out in full (so does one with a `$` \
         variable in it). Run every `{cmd}` command on its own, never joined to another with `&&`, `;` or `|`: \
         joined, it runs in the sandbox too. Never write that text in the worktree: an uncommitted file there stops \
         `{cmd} stage next`. This changes only how you pass text, never when: run each `{cmd}` command when your \
         stage's skill says to, as before.\n\n\
         ```sh\n\
         cat > \"{file}\" <<'EOF'\n\
         <the text>\n\
         EOF\n\
         ```\n\n\
         ```sh\n\
         {cmd} <command> <its options> --stdin-file \"{file}\"\n\
         ```\n\n\
         In PowerShell, write the file with `Set-Content -LiteralPath \"{file}\"`. `update --plan-stdin` has \
         `--plan-file` instead.\n",
        product = naming::PRODUCT_NAME,
    )
}

/// What every session is told about starting skills (decision 089): Otaq starts a stage's skills, or the user types
/// one; a skill that was started may call the skills it names (`product-spec` → `step-back`). Tickets', checks' and
/// Noyan's `prime` carry it, and so do Otaq's `work-ticket` and `noyan` skills.
pub fn no_self_start_rule() -> String {
    format!(
        "Never start a skill on your own initiative: a skill runs only when {} types it for your stage or the user \
         asks for it (types it, or names it in their instructions), even when what you read matches a skill's \
         description (\"I want users to…\"). A skill that was started may call the skills it names.",
        naming::PRODUCT_NAME
    )
}

/// The heading of `prime`'s list of manual checks (d0125).
pub const MANUAL_CHECKS_HEADING: &str = "Manual checks for the user";

/// What every stage-ending agent is told about manual checks (d0125); `{cmd}` and `{command}` are filled in.
const MANUAL_CHECK_RULE: &str = "What you couldn't check yourself (a real browser, a device, a service you can't \
    reach), list for the user: `--manual-check \"<what to check>\"` on `{cmd} {command}`, one line per check. The \
    user tries them at review. Never leave a check to \"the PR\": there may be no PR.";

/// The "## Manual checks for the user" section (d0125): each item, ticked or not, with who listed it in which
/// stage; nothing when there are none.
pub fn render_manual_checks(items: &[ManualCheck]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "\n## {MANUAL_CHECKS_HEADING}\n\nWhat agents couldn't check themselves; the user tries them at review. \
         Ending your stage replaces your stage's unticked ones with what you list then: list again the ones that \
         still apply.\n\n"
    );
    for item in items {
        let (mark, ticked) = match item.ticked() {
            true => ("x", " \u{b7} ticked by the user"),
            false => (" ", ""),
        };
        out.push_str(&format!(
            "- [{mark}] {} \u{b7} {}{ticked}\n",
            item.text,
            item.source()
        ));
    }
    out
}

/// The "## Comments" section (CMT-07): every comment in full, oldest first, under its heading ("Validator · Validate
/// · round 2 · 3:05 pm"), with one line per attachment (a comment of only attachments has just those lines); nothing
/// when the ticket has none. The user's reports are listed first ([`render_reports_from_you`], RPT-01). Reports are
/// never printed.
pub fn render_comments(key: &TicketKey, comments: &[TicketComment]) -> String {
    if comments.is_empty() {
        return String::new();
    }
    let mut out = render_reports_from_you(key, comments);
    out.push_str("\n## Comments\n");
    for c in comments {
        out.push_str(&format!("\n### {}\n", c.heading()));
        // A comment of only attachments (tuq 007): its heading, then its attachments' lines.
        let body = c.body.trim();
        if !body.is_empty() {
            out.push_str(&format!("\n{}\n", nest_headings(body)));
        }
        let lines = c.attachment_lines(key);
        if !lines.is_empty() {
            out.push('\n');
            for line in lines {
                out.push_str(&format!("{line}\n"));
            }
        }
    }
    out
}

/// The "## The user's answers" section: each question an agent of this ticket asked the user, oldest first, with
/// what the user answered (in the app or in the terminal); nothing when none was answered. The checker and every later
/// stage read it, so a choice the user made is judged as the user's, not as the agent's guess.
pub fn render_user_answers(answers: &[HumanAnswer]) -> String {
    if answers.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\n## The user's answers\n\nQuestions this ticket's agents asked the user, and what the user answered. Treat \
         an answer as the user's decision.\n",
    );
    for a in answers {
        out.push_str("\n- Asked:\n");
        quote(&mut out, "  ", &a.question);
        out.push_str("  Answered:\n");
        quote(&mut out, "  ", &a.answer);
    }
    out
}

/// A parent's last comment from an Agent stage under its line in "Depends on": its heading, the text quoted and its
/// report's line.
fn render_last_comment(out: &mut String, key: &TicketKey, comment: &TicketComment) {
    out.push_str(&format!("  Last comment, {}:\n", comment.heading()));
    quote(out, "  ", &nest_headings(&comment.body));
    for line in comment.attachment_lines(key) {
        out.push_str(&format!("  {line}\n"));
    }
}

/// The "## Plan" section (d0133): the ticket's Plan as written, then "Pieces: 4 (1 → 2, 3 → 4)" when its Pieces
/// list reads; nothing for a ticket with no plan.
pub fn render_plan(plan: &str) -> String {
    if plan.trim().is_empty() {
        return String::new();
    }
    let mut out = format!("\n## Plan\n\n{}\n", plan.trim());
    if let Some(line) = crate::domain::plan::order_line(&crate::domain::plan::pieces(plan)) {
        out.push_str(&format!("\n{line}\n"));
    }
    out
}

/// The ticket's branch and where it merges, for the first line: `otaq/SHOP-18` and "into `main`". With several repos
/// on different bases each repo's ("backend into `main`, frontend into `develop`"), and a repo whose branch got another
/// name says so (`otaq/SHOP-18` (frontend: `otaq/SHOP-18-2`)).
fn branch_and_base(t: &Ticket) -> (String, String) {
    let branch = t
        .branch()
        .map(str::to_owned)
        .unwrap_or_else(|| naming::branch(&t.key.to_string()));
    let others: Vec<String> = t
        .repos
        .iter()
        .filter_map(|r| {
            let own = r.branch.as_deref()?;
            (own != branch).then(|| format!("{}: `{own}`", r.name))
        })
        .collect();
    let branch = if others.is_empty() {
        format!("`{branch}`")
    } else {
        format!("`{branch}` ({})", others.join(", "))
    };
    let differ = t.repos.iter().any(|r| r.base != t.base());
    let base = if differ {
        t.repos
            .iter()
            .map(|r| format!("{} into {}", r.name, r.base.describe()))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        format!("into {}", t.base().describe())
    };
    (branch, base)
}

/// The Markdown an agent reads.
pub fn render(ctx: &PrimeContext) -> String {
    let t = &ctx.ticket;
    let cmd = naming::COMMAND_NAME;
    let mut out = format!("# {} · {}\n\n", t.key, t.title);
    let (branch, base) = branch_and_base(t);
    out.push_str(&format!(
        "You are the agent for {} ticket {}, working in its own worktree on branch {branch}. It merges {base} \
         once the user approves it.\n",
        naming::PRODUCT_NAME,
        t.key
    ));
    out.push_str(&format!("Priority: {}.\n", t.priority));
    if let Some(conflict) = &ctx.conflict {
        out.push_str(&render_conflict(conflict, &ctx.restack_skill));
    }

    out.push_str("\n## What and why\n\n");
    if t.body.trim().is_empty() {
        out.push_str("(no description)\n");
    } else {
        out.push_str(t.body.trim());
        out.push('\n');
    }
    out.push_str(&render_plan(&t.plan));

    // What the agent is told (AGM-06): its instructions, the project's notes, its stage, the flow's stages, the
    // earlier stages.
    if let Some(instructions) = &ctx.instructions {
        out.push_str(&instructions.render("Agent instructions"));
    }
    if let Some(repos) = &ctx.repos {
        out.push_str(&render_repos(repos, ReposReader::Agent));
    }
    if let Some(stage) = &ctx.stage {
        out.push_str(&render_your_stage(stage));
    }
    out.push_str(&render_flow(&ctx.flow, &flow_lead()));
    out.push_str(&render_earlier(&ctx.earlier));
    out.push_str(&render_comments(&t.key, &ctx.comments));
    out.push_str(&render_user_answers(&ctx.user_answers));
    out.push_str(&render_manual_checks(&ctx.manual_checks));

    if !ctx.parents.is_empty() {
        out.push_str("\n## Depends on\n\n");
        for p in &ctx.parents {
            out.push_str(&format!(
                "- {} · {} ({})\n",
                p.key,
                p.title,
                p.status.label()
            ));
            match &p.last_comment {
                Some(comment) => render_last_comment(&mut out, &p.key, comment),
                None => out.push_str("  (no comment yet)\n"),
            }
        }
    }

    if !ctx.pending_questions.is_empty() {
        out.push_str("\n## Pending questions\n\n");
        for question in &ctx.pending_questions {
            out.push_str(&format!("- {question}\n"));
        }
    }

    if !ctx.decisions.is_empty() {
        out.push_str(
            "\n## Decisions you recorded\n\nThe user sees these in the review; don't record them again.\n\n",
        );
        for decision in &ctx.decisions {
            out.push_str(&format!("- {}", crate::decisions::render(decision, "  ")));
        }
    }

    if let Some(pr) = &ctx.pull_request {
        out.push_str(&render_pr(pr));
    }

    out.push_str(&crate::board::fixes::render_created_not_started(
        &ctx.created_not_started,
    ));

    out.push_str(&format!("\n## {}'s rules\n\n", naming::PRODUCT_NAME));
    // Every session has Otaq's `commit` from Otaq's plugin, so there is no "commit with git" fallback (T4).
    let commit = format!("Commit everything with `{}`", ctx.commit_skill);
    let rules = [
        "Follow the Agent instructions and the project's notes above. They add to these rules; they can't skip \
         getting context or ending your stage."
            .to_owned(),
        format!(
            "{commit} before you end your stage. Don't push unless the user asks; when you do, wait for the push to \
             finish, however long a pre-push hook takes, and never use `--no-verify`. Never open a PR: the user does \
             that."
        ),
        format!(
            "When your stage's work is done, as the ticket's description describes, end it: `{cmd} stage next \
             --stdin` with a short summary of what you did on stdin; the next stage reads it. It is refused while \
             files are uncommitted. A summary in this chat reaches no one: with no question open, don't stop to report \
             or to ask whether to go on."
        ),
        MANUAL_CHECK_RULE
            .replace("{cmd}", cmd)
            .replace("{command}", "stage next"),
        format!(
            "Only when there is nothing to deliver (no commits on the ticket's branch, for example it was already \
             fixed elsewhere), end the ticket instead: `{cmd} stage done --stdin` with the reason on stdin. It goes \
             to Done as nothing to merge, counting as merged. It is refused once the branch has commits."
        ),
        format!(
            "When you are stuck or a decision is the user's, ask: `{cmd} ask human --stdin` with the question on \
             stdin, then end your turn."
        ),
        "Long text (summaries, questions, ticket bodies) always goes through stdin (`--stdin`), never quoted \
         arguments."
            .to_owned(),
        format!(
            "Long output goes to a file in `${}`; name the file in your comment. Attach only a document you wrote, \
             with `--report-file`.",
            naming::resource_dir_env_var()
        ),
        format!(
            "`{cmd} show <KEY>` reads any ticket; `{cmd} create \"Title\" --stdin` files a follow-up in Backlog."
        ),
        no_self_start_rule(),
    ];
    for (n, rule) in rules.iter().enumerate() {
        out.push_str(&format!("{}. {rule}\n", n + 1));
    }
    out.push_str(&render_long_text_file(ctx.long_text_file.as_deref()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::tickets::{Base, TicketRepoInfo};
    use crate::domain::{Actor, Flags, Place};

    /// A started ticket in `repos` (name, base, its branch there).
    fn started_in(repos: &[(&str, &str, &str)]) -> Ticket {
        Ticket {
            id: "t1".into(),
            key: "SHOP-40".parse().expect("key"),
            title: "Show the avatar".into(),
            body: String::new(),
            plan: String::new(),
            plan_by: None,
            plan_at: None,
            priority: Default::default(),
            place: Place::of(Status::Working, None, None),
            status: Status::Working,
            repos: repos
                .iter()
                .map(|(name, base, branch)| TicketRepoInfo {
                    repo: format!("id-{name}"),
                    name: (*name).into(),
                    base: Base::Branch((*base).into()),
                    branch: Some((*branch).into()),
                    ..Default::default()
                })
                .collect(),
            base_locked: true,
            depends_on: Vec::new(),
            flags: Flags::default(),
            created_by: Actor::User("me".into()),
            updated_by: None,
            started_at: None,
            created_at: 0,
            updated_at: 0,
            status_since: None,
            queued_at: None,
            ready_since: None,
            wait_kind: Default::default(),
            validation_round: 0,
            auto_merge_conflicts: 0,
            auto_merge_stop: None,
            work: None,
            start_problem: None,
            interrupted_from: None,
            signal: None,
            question: None,
            pushed_differs: None,
        }
    }

    fn context(ticket: Ticket) -> PrimeContext {
        PrimeContext {
            ticket,
            parents: Vec::new(),
            pending_questions: Vec::new(),
            decisions: Vec::new(),
            commit_skill: String::new(),
            restack_skill: "restack".into(),
            conflict: None,
            instructions: None,
            repos: None,
            stage: None,
            flow: Vec::new(),
            earlier: Vec::new(),
            comments: Vec::new(),
            user_answers: Vec::new(),
            manual_checks: Vec::new(),
            pull_request: None,
            created_not_started: Vec::new(),
            long_text_file: None,
        }
    }

    /// The prime's first line (tuq 122, 130): a ticket in two repos on different bases, whose branch got another name
    /// in one of them, names each repo's base and the other repo's branch; a one-repo ticket's line is as always.
    #[test]
    fn the_first_line_names_each_repos_base_and_branch() {
        let two = render(&context(started_in(&[
            ("backend", "main", "otaq/SHOP-40"),
            ("frontend", "develop", "otaq/SHOP-40-2"),
        ])));
        let first = two.lines().nth(2).expect("the first line");
        assert_eq!(
            first,
            format!(
                "You are the agent for {} ticket SHOP-40, working in its own worktree on branch `otaq/SHOP-40` \
                 (frontend: `otaq/SHOP-40-2`). It merges backend into `main`, frontend into `develop` once the user \
                 approves it.",
                naming::PRODUCT_NAME
            )
        );
        let same = render(&context(started_in(&[
            ("backend", "main", "otaq/SHOP-40"),
            ("frontend", "main", "otaq/SHOP-40"),
        ])));
        assert!(
            same.contains(
                "on branch `otaq/SHOP-40`. It merges into `main` once the user approves it."
            ),
            "{same}"
        );
        let one = render(&context(started_in(&[(
            "shop-web",
            "main",
            "otaq/SHOP-40",
        )])));
        assert!(
            one.contains(
                "on branch `otaq/SHOP-40`. It merges into `main` once the user approves it."
            ),
            "{one}"
        );
    }

    /// fixes-before-0-3, piece 1: a Codex session's file is its own, in the temporary folder, named safely.
    #[test]
    fn the_long_text_file_is_the_sessions_own_in_the_temporary_folder() {
        let file = long_text_file("01a1dfae-1cb4");
        let named =
            |rest: &str| std::env::temp_dir().join(format!("{}-{rest}", naming::COMMAND_NAME));
        assert_eq!(file, named("01a1dfae-1cb4.md"));
        assert_eq!(long_text_file("a/b c$d"), named("a-b-c-d.md"));
    }

    /// Only a Codex session's prime has the section (the others pass `None`), with the file written out in full.
    #[test]
    fn the_long_text_section_names_the_file_in_full() {
        assert_eq!(render_long_text_file(None), "");
        let file = std::path::Path::new("/var/folders/x/T/long-s1.md");
        let section = render_long_text_file(Some(file));
        assert!(
            section.starts_with("\n## Long text in Codex\n\n"),
            "{section}"
        );
        assert!(
            section.contains("cat > \"/var/folders/x/T/long-s1.md\" <<'EOF'\n"),
            "{section}"
        );
        assert!(
            section.contains(&format!(
                "\n{} <command> <its options> --stdin-file \"/var/folders/x/T/long-s1.md\"\n",
                naming::COMMAND_NAME
            )),
            "{section}"
        );
        assert!(
            !section.contains("stage next --stdin-file")
                && !section.contains("stage done --stdin-file"),
            "the example must never be a command that ends the stage: {section}"
        );
        assert!(section.contains("never when"), "{section}");
        assert!(
            !section.contains("$TMPDIR") && !section.contains("{file}"),
            "{section}"
        );
    }
}
