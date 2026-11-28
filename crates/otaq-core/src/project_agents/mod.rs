//! Project agents (PAG-01, PAG-04, PAG-06, PAG-07; d0068): agent sessions in a project's own folder (the user's
//! checkout) that investigate and file Backlog tickets. Several per project, each opened by the user's click (the
//! go-ahead, d0018), owned by the background service (d0022).
//!
//! - **Open** takes the user's first message (d0087: sending it is the go-ahead) and starts an agent session with
//!   the Project agent role and the noyan skill with that message as its first prompt, no ticket
//!   ([`crate::agent_tools::LaunchRole::ProjectAgent`]). The message is its first request from the start: there is
//!   no empty "New conversation" session. The check before every launch runs first (SCH-04 `[M23]`,
//!   [`crate::agents::gate`]): a tool that isn't available or is at its limit, or a model no longer listed,
//!   refuses the message with the reason and holds the Project agent (Q-B); the message stays in the
//!   agent panel for the user to send again. A Resume is refused while the usage limit holds. They never count toward the
//!   agent limit, which counts tickets (SCH-03).
//! - **Naming** (PAG-04): "New conversation" until named. The agent names itself once with `otaq agent name`; a second
//!   call needs `--rename` (the user asked for it). If it hasn't by the end of its first turn after the first request
//!   (the message it opened with), the request's first words become its name. The user's rename always wins: the
//!   agent can't change it.
//! - **Close** ("End agent" in the agent panel's menu) ends it and it stays in Recently ended; one that is mid-turn asks
//!   first (`needs_confirmation`, "Stop and close"). **Close ended agents** closes every ended one of a project.
//! - **After a restart** (REC-01) running agents are "Ended by restart" and resume on the user's click. The **10
//!   most recent** ended agents of a project are listed, each resumable (its tool's resume); the tools' saved
//!   conversations are never deleted.

pub mod prime;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::agent_tools::{
    Adapters, FirstPrompt, LaunchRequest, LaunchRole, Launched, PROJECT_AGENT_SKILL, Tool,
};
use crate::agents::{RunsOn, SessionRole, Who, resolve};
use crate::board::questions::{Choice, HumanQuestion};
use crate::board::tickets::{EventKind, Field, FieldChange};
use crate::board::{Board, BoardError, Refusal};
use crate::domain::stored_enum;
use crate::domain::{Actor, Status, StatusSet, TicketKey};
use crate::naming;
use crate::protocol::Event;
use crate::service::EventBus;
use crate::session::deliveries::{Deliveries, Delivery, IdleSignal};
use crate::session::{
    END_PAUSED, END_SERVICE_STOPPED, SessionAgent, SessionInfo, SessionKind, Sessions, SpawnSpec,
    Start, TerminalSize,
};
use crate::signals::Signal;
use crate::store::projects::Project;
use crate::store::{new_id, now_ms};

/// What an unnamed Project agent is called.
pub const NEW_AGENT: &str = "New conversation";

/// How many ended Project agents a project lists (PAG-06).
pub const RECENT: i64 = 10;

/// How many words of the first request make the fallback name, and its longest length in characters.
/// The kind of the event, with no ticket, that marks the end of a Project agent's turn among its events.
const TURN_ENDED: &str = "turn_ended";

const FALLBACK_WORDS: usize = 4;
const NAME_MAX_CHARS: usize = 40;

/// What starts a Project agent on the `flow` skill instead of its own (FLW-11): `/flow` as the first message, alone
/// or before a request ("/flow add a Security check"). Settings → Flow's **Change with Noyan** sends it.
pub const FLOW_COMMAND: &str = "/flow";

/// The skill [`FLOW_COMMAND`] starts.
pub const FLOW_SKILL: &str = crate::own_skill!("flow");

/// The skill a first message runs and the request it carries: `/flow …` runs `otaq:flow`, anything else the noyan
/// skill with the whole message.
pub fn first_skill(message: &str) -> (&'static str, Option<String>) {
    let message = message.trim();
    match message.strip_prefix(FLOW_COMMAND) {
        Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => {
            let rest = rest.trim();
            (FLOW_SKILL, (!rest.is_empty()).then(|| rest.to_owned()))
        }
        _ => (PROJECT_AGENT_SKILL, Some(message.to_owned())),
    }
}

/// Why `project_agent.open` without words is refused: the first message is the go-ahead (d0087).
pub const EMPTY_MESSAGE: &str = "Type a message to start a conversation with Noyan";

/// Why no Project agent opens while the plan's usage limit holds (SCH-04).
pub const LIMIT_REFUSAL: &str = "Usage limit reached · Noyan opens once it resets";

/// `agent name`, and `ask` without a ticket, from anything but a Project agent.
pub const ONLY_A_PROJECT_AGENT: &str = "Only Noyan can do this";

/// The size a Project agent starts with until a terminal attaches.
const INITIAL_SIZE: TerminalSize = TerminalSize {
    rows: 40,
    cols: 120,
};

stored_enum! {
    /// Where a Project agent's name came from (`project_agents.name_source`).
    pub enum NameSource ("name source") {
        /// `otaq agent name`.
        Agent = "agent",
        /// The first words of its first request.
        Fallback = "fallback",
        /// The user's rename; never overwritten.
        User = "user",
    }
}

stored_enum! {
    /// A Project agent's state (`project_agents.state`).
    pub enum AgentState ("project agent state") {
        Running = "running",
        /// It ended (closed, or its agent tool exited).
        Ended = "ended",
        /// A restart ended it: "Ended by restart · Resume".
        EndedByRestart = "ended_by_restart",
        /// The user's Pause ended it (PAU-03, d0112): "Paused · Resume", which continues the same conversation, as
        /// after a restart. The project's Resume resumes it; a restart leaves it as it is.
        Paused = "paused",
    }
}

/// A Project agent as clients see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAgent {
    pub id: String,
    /// The project's key.
    pub project: String,
    /// Its name, or "New conversation".
    pub name: String,
    /// Where the name came from; none while it is "New conversation".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_source: Option<NameSource>,
    pub state: AgentState,
    /// The agent tool it runs on (ADP-04).
    pub tool: Tool,
    /// The tool's conversation Resume continues (d0045, d0088). Empty for a moment for a tool that reports its
    /// id after start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_session_id: Option<String>,
    /// The model passed to the tool at launch; `None` when none was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// It got its first request. Always, since d0087: open records the message it starts with (false only for rows
    /// from before).
    pub got_request: bool,
    /// Its session runs and its turn hasn't ended: closing it asks first.
    pub mid_turn: bool,
    /// Its tool's usage limit stopped it; that tool's Resume continues it.
    pub limit_stopped: bool,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    /// The user closed its tab.
    pub closed: bool,
    /// Its open `ask human` question (d0068, d0061).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<HumanQuestion>,
    /// It waits on a permission prompt: the prompt (PAG-07).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_you: Option<String>,
    /// A client's terminal (or `otaq attach`) has focus on its session: its waits raise nothing (ATT-03).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub focused: bool,
    /// Its tokens, every session and day (USG-01).
    #[serde(default)]
    pub tokens: crate::usage::Tokens,
    /// Its newest session (attach to it with `session.attach {session}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionInfo>,
    /// When its last turn ended, since the service started (in memory): the Ask bar's "New reply" is a turn that
    /// ended after the user last looked at the conversation (SHB-03, d0113).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_ended_at: Option<i64>,
}

/// A project's Project agents: the open ones (tabs) and the most recent ended ones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAgentList {
    /// Not closed: running, ended or ended by a restart; oldest first.
    pub open: Vec<ProjectAgent>,
    /// The [`RECENT`] most recently ended ones that got a request, newest first.
    pub recent: Vec<ProjectAgent>,
    /// A first message held before its start (SCH-04 `[M23]`, §7.2): the agent panel's notice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<crate::agents::AgentHold>,
}

/// What the startup reconcile did (REC-01, REC-06).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartupAgents {
    /// Running Project agents that are now "Ended by restart", by id.
    pub ended: Vec<String>,
    /// "New conversation"s that never got a request and were discarded. Only rows from before d0087 (every agent now
    /// opens with its first request), so in practice always 0.
    pub discarded: u32,
}

/// A Project agent waiting for the user (PAG-07): a needs-you item of group 1, labelled with the project and its
/// name instead of a ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentNeedsYou {
    /// The project's key and name ("shop-web").
    pub project: String,
    pub project_name: String,
    /// The Project agent's id and name.
    pub agent: String,
    pub name: String,
    /// Asks you (`ask human`) or Needs you (a permission prompt).
    pub status: Status,
    /// "asks: Import closed issues too?", "permission: Allow gh issue list?".
    pub reason: String,
    /// Asks you: the question with its options (answered inline with `project_agent.answer`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<HumanQuestion>,
    /// When it started waiting.
    pub since: i64,
}

/// What a Project agent created and changed (PAG-05): "Created SHOP-35, SHOP-36 · edited SHOP-31 · 2
/// dependencies".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedAndChanged {
    /// The tickets it created that still exist, in creation order.
    pub created: Vec<CreatedTicket>,
    /// The tickets it changed, in key order: the tickets of [`Self::changes`]. A ticket it created isn't one for what
    /// it gave that ticket in the turn it made it, which is part of making it ([`CreatedTicket::waits_for`]); a change
    /// to it in a later turn is.
    pub edited: Vec<TicketKey>,
    /// What it changed on tickets it didn't create in the same turn, one entry per part of a ticket (a field, one wait, one stage's
    /// choice), in key order
    /// and then in the order it first changed them, each part as it left it against how it found it. A part it put
    /// back as it found it is left out. What the CHANGED rows say ("SHOP-7 · now waits for SHOP-6").
    #[serde(default)]
    pub changes: Vec<TicketChange>,
    /// Dependencies it added.
    pub dependencies: u32,
    /// The one-line summary.
    pub summary: String,
}

/// One part of a ticket a Project agent changed: a CHANGED row. It holds how the agent found the part and how it left
/// it, so the part can be put back, and a later change by someone else told apart (the part no longer reads as the
/// agent left it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketChange {
    pub ticket: TicketKey,
    pub change: WhatChanged,
    /// When it last changed this part (ms).
    pub at: i64,
    /// The user took it back with the row's Undo since (`project_agent.undone`): the row says it was undone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
}

/// What a Project agent changed on a ticket ([`TicketChange`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WhatChanged {
    /// The ticket now waits for `parent` (`otaq dep add`); it didn't before.
    WaitsFor { parent: TicketKey },
    /// The ticket no longer waits for `parent` (`otaq dep remove`); it did before.
    NoLongerWaitsFor { parent: TicketKey },
    /// A field (title, description, priority, base branch), as `otaq update` writes it in History: a priority reads
    /// "P2 · High"; `None` is empty (a base branch: the project's own).
    Field {
        field: Field,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// A stage's choice (`otaq update --stage`): the stage's name and id and the choice's label ("Quick developer",
    /// "skip"); `before` is `None` while nobody had chosen.
    StageChoice {
        stage: String,
        stage_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        after: String,
    },
}

/// A ticket a Project agent created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedTicket {
    pub key: TicketKey,
    pub title: String,
    pub status: Status,
    /// Never started: **Delete** removes it (TKT-08, the 0060 confirmation in the app).
    pub deletable: bool,
    /// The tickets it made this one wait for in the turn it created it, in the order it added them, those it took
    /// back again left out. Its CREATED row says them ("SHOP-16 · waits for SHOP-15"); they are no CHANGED rows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits_for: Vec<TicketKey>,
}

/// Opens and tracks Project agents. Cheap to clone.
#[derive(Clone)]
pub struct ProjectAgents {
    inner: Arc<Inner>,
}

struct Inner {
    board: Board,
    sessions: Sessions,
    adapters: Adapters,
    events: EventBus,
    /// Whether a session's turn has ended (the signals' turn state).
    idle: Arc<dyn IdleSignal>,
    /// Types the user's answers.
    deliveries: Deliveries,
    /// Agents waiting on a permission prompt: the prompt and since when. In memory: a restart ends them.
    waiting: Mutex<HashMap<String, (String, i64)>>,
    /// When each agent's last turn ended ([`ProjectAgent::turn_ended_at`]). In memory, as `waiting`.
    turn_ends: Mutex<HashMap<String, i64>>,
    /// The check before every launch (set by the service; unset, nothing is checked).
    gate: std::sync::OnceLock<crate::agents::gate::LaunchGate>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: String,
    project_key: String,
    name: Option<String>,
    name_source: Option<String>,
    tool: String,
    tool_session_id: Option<String>,
    model: Option<String>,
    state: String,
    first_request: Option<String>,
    limit_stopped: bool,
    created_at: i64,
    ended_at: Option<i64>,
    closed_at: Option<i64>,
}

const SELECT: &str =
    "SELECT a.id, p.key AS project_key, a.name, a.name_source, a.tool, a.tool_session_id, a.model,
                             a.state, a.first_request, a.limit_stopped, a.created_at, a.ended_at, a.closed_at
                      FROM project_agents a JOIN projects p ON p.id = a.project_id";

impl ProjectAgent {
    /// The tool id Resume continues; refused while the tool hasn't reported it.
    fn conversation(&self) -> Result<&str, BoardError> {
        self.tool_session_id.as_deref().ok_or_else(|| {
            BoardError::refused(
                Refusal::SessionEnded,
                format!("{} has no conversation to resume", self.name),
            )
        })
    }
}

impl ProjectAgents {
    pub fn new(
        board: Board,
        sessions: Sessions,
        adapters: Adapters,
        events: EventBus,
        idle: Arc<dyn IdleSignal>,
        deliveries: Deliveries,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                board,
                sessions,
                adapters,
                events,
                idle,
                deliveries,
                waiting: Mutex::new(HashMap::new()),
                turn_ends: Mutex::new(HashMap::new()),
                gate: std::sync::OnceLock::new(),
            }),
        }
    }

    /// Gives the Project agents the service's check before every launch (SCH-04 `[M23]`).
    pub fn set_gate(&self, gate: crate::agents::gate::LaunchGate) {
        let _ = self.inner.gate.set(gate);
    }

    /// The check before a new session of `role` in `scope` as `agent`: what it runs on, or refused with why it is
    /// held (the hold is written).
    async fn checked(
        &self,
        role: SessionRole,
        scope: crate::agents::gate::Scope<'_>,
        agent: &Who,
    ) -> Result<RunsOn, BoardError> {
        use crate::agents::gate::Gated;
        let Some(gate) = self.inner.gate.get() else {
            let default = self.inner.board.store().default_model().await?;
            return Ok(RunsOn::who(agent, default.as_ref()));
        };
        match gate.before_launch(role, scope, agent).await? {
            Gated::Launch(runs_on) => Ok(runs_on),
            Gated::Held(held) => Err(BoardError::refused(Refusal::MoveRefused, held.message())),
        }
    }

    /// The startup reconcile (REC-01, d0068): running Project agents ended with the previous service and show
    /// "Ended by restart · Resume". A "New conversation" that never got a request disappears: unreachable since d0087
    /// (open records the first request), kept to tidy rows a data folder may still hold from before.
    pub async fn startup(&self) -> Result<StartupAgents, BoardError> {
        let pool = self.inner.board.store().pool();
        let discarded = sqlx::query("DELETE FROM project_agents WHERE first_request IS NULL")
            .execute(pool)
            .await?
            .rows_affected();
        let ended: Vec<(String,)> = sqlx::query_as(
            "UPDATE project_agents SET state = ?, ended_at = ? WHERE state = ? RETURNING id",
        )
        .bind(AgentState::EndedByRestart.as_str())
        .bind(now_ms())
        .bind(AgentState::Running.as_str())
        .fetch_all(pool)
        .await?;
        let report = StartupAgents {
            ended: ended.into_iter().map(|(id,)| id).collect(),
            discarded: u32::try_from(discarded).unwrap_or(u32::MAX),
        };
        if !report.ended.is_empty() || report.discarded > 0 {
            tracing::info!(
                ended = report.ended.len(),
                discarded = report.discarded,
                "project agents after the restart"
            );
        }
        Ok(report)
    }

    /// Opens a new Project agent in `project` with the user's first `message` (PAG-01, d0087): sending it is the
    /// go-ahead. The session starts with the skill and the message as one first prompt, and the message is its
    /// first request. Refused without words, and when the check before the launch holds it.
    pub async fn open(&self, project: &str, message: &str) -> Result<ProjectAgent, BoardError> {
        self.open_on(project, message, None).await
    }

    /// [`Self::open`] on `pick` instead of "Noyan starts on": the model and effort the user picked for this
    /// conversation before its first message (UX-70).
    pub async fn open_on(
        &self,
        project: &str,
        message: &str,
        pick: Option<&crate::agents::NoyanStartsOn>,
    ) -> Result<ProjectAgent, BoardError> {
        let project = self.inner.board.project(project).await?;
        let message = message.trim();
        if message.is_empty() {
            return Err(BoardError::refused(Refusal::EmptyField, EMPTY_MESSAGE));
        }
        // The model the user picked for this conversation, else "Noyan starts on" (AGM-05, UX-70).
        let store = self.inner.board.store();
        let agent = match pick {
            Some(pick) => {
                if let Some(model) = pick.model.as_deref() {
                    crate::agents::AgentModel::parse(model)
                        .map_err(|e| BoardError::refused(Refusal::ModelNotListed, e))?;
                }
                pick.who()
            }
            None => resolve::noyan_who(store).await?,
        };
        let runs_on = self
            .checked(
                SessionRole::ProjectAgent,
                crate::agents::gate::Scope::Project {
                    id: &project.id,
                    name: &project.name,
                },
                &agent,
            )
            .await?;
        self.start(&project, message, &runs_on).await
    }

    /// Starts a new Project agent in `project` on `runs_on` (already checked, its agent included) and the first
    /// `message`.
    async fn start(
        &self,
        project: &Project,
        message: &str,
        runs_on: &RunsOn,
    ) -> Result<ProjectAgent, BoardError> {
        let id = new_id();
        // Otaq writes no skill into the project's folder (T2); `/flow` runs the flow skill (FLW-11).
        let (skill, asks) = first_skill(message);
        let first_prompt = Some(FirstPrompt::Skill {
            name: skill.to_owned(),
            message: asks,
        });
        let launched = self.launch(
            runs_on.tool,
            LaunchRequest {
                model: runs_on.model.clone(),
                effort: runs_on.effort.clone(),
                ..request(
                    &self.inner.board,
                    project,
                    LaunchRole::ProjectAgent,
                    first_prompt,
                )
                .await
            },
        )?;
        sqlx::query(
            "INSERT INTO project_agents (id, project_id, tool, tool_session_id, model, agent_name, effort,
                                         state, first_request, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&project.id)
        .bind(launched.tool.as_str())
        .bind(&launched.tool_session_id)
        .bind(&launched.model)
        .bind(runs_on.agent.as_ref().map(|a| &a.name))
        .bind(&runs_on.effort)
        .bind(AgentState::Running.as_str())
        .bind(message)
        .bind(now_ms())
        .execute(self.inner.board.store().pool())
        .await?;
        if let Err(e) = self
            // The user's first message: it starts while paused too (PAU-05).
            .spawn(project, launched, &id, INITIAL_SIZE, runs_on, Start::User)
            .await
        {
            sqlx::query("DELETE FROM project_agents WHERE id = ?")
                .bind(&id)
                .execute(self.inner.board.store().pool())
                .await?;
            return Err(e);
        }
        tracing::info!(project = %project.key, agent = id, "project agent opened");
        self.changed(&project.key, &id);
        self.get(&id).await
    }

    /// Resumes an ended Project agent's conversation (Ended by restart · Resume, Recently ended, PAG-06): a new
    /// session with its tool's resume, the user's click. A running one is returned as it is. Refused while its tool
    /// is at its limit (USG-10: another tool's limit doesn't hold it).
    pub async fn resume(&self, id: &str) -> Result<ProjectAgent, BoardError> {
        let agent = self.get(id).await?;
        if agent.state == AgentState::Running {
            return Ok(agent);
        }
        let runs_on = self.runs_on(&agent).await?;
        self.refuse_during_limit(runs_on.tool).await?;
        self.inner.adapters.unavailable(runs_on.tool)?;
        let project = self.inner.board.project(&agent.project).await?;
        let conversation = agent.conversation()?.to_owned();
        let launched = self.launch(
            runs_on.tool,
            LaunchRequest {
                resume: Some(conversation),
                model: runs_on.model.clone(),
                effort: runs_on.effort.clone(),
                ..request(
                    &self.inner.board,
                    &project,
                    LaunchRole::ProjectAgent,
                    carry_on(agent.state),
                )
                .await
            },
        )?;
        self.restart(&agent, &project, launched, &runs_on, Start::User)
            .await?;
        tracing::info!(agent = id, "project agent resumed");
        self.changed(&agent.project, id);
        self.get(id).await
    }

    /// What an ended conversation's Resume runs on (ADP-04, d0088): the tool, model and effort its row stored at its
    /// start, whatever "Noyan starts on" is now.
    async fn runs_on(&self, agent: &ProjectAgent) -> Result<RunsOn, BoardError> {
        let stored: Option<(Option<String>, Option<String>)> =
            sqlx::query_as("SELECT agent_name, effort FROM project_agents WHERE id = ?")
                .bind(&agent.id)
                .fetch_optional(self.inner.board.store().pool())
                .await?;
        let (name, effort) = stored.unwrap_or_default();
        Ok(RunsOn {
            tool: Some(agent.tool),
            model: agent.model.clone(),
            effort,
            agent: Some(SessionAgent {
                runs_for: crate::agents::About::Noyan.scope(),
                name: name.unwrap_or_else(|| agent.tool.display_name().to_owned()),
            }),
        })
    }

    /// Starts a new session for the ended agent `agent` with `launched` (its conversation resumed) on `runs_on`'s
    /// agent: running again, its end and closed marks cleared; put back as it was when the session can't start.
    async fn restart(
        &self,
        agent: &ProjectAgent,
        project: &Project,
        launched: Launched,
        runs_on: &RunsOn,
        start: Start,
    ) -> Result<(), BoardError> {
        let id = agent.id.as_str();
        self.set_state(id, AgentState::Running).await?;
        sqlx::query(
            "UPDATE project_agents SET ended_at = NULL, closed_at = NULL, limit_stopped = 0 WHERE id = ?",
        )
        .bind(id)
        .execute(self.inner.board.store().pool())
        .await?;
        if let Err(e) = self
            .spawn(project, launched, id, INITIAL_SIZE, runs_on, start)
            .await
        {
            self.set_state(id, agent.state).await?;
            sqlx::query("UPDATE project_agents SET ended_at = ?, closed_at = ? WHERE id = ?")
                .bind(agent.ended_at)
                .bind(agent.closed.then(now_ms))
                .bind(id)
                .execute(self.inner.board.store().pool())
                .await?;
            return Err(e);
        }
        Ok(())
    }

    /// Closes a Project agent (PAG-06; "End agent" in the agent panel's menu, d0087): a running one mid-turn needs
    /// `confirm` ("Stop and close"); otherwise it ends and leaves the switcher (it stays in Recently ended).
    pub async fn close(&self, id: &str, confirm: bool) -> Result<(), BoardError> {
        let agent = self.get(id).await?;
        if agent.mid_turn && !confirm {
            return Err(BoardError::refused(
                Refusal::NeedsConfirmation,
                format!(
                    "{} is in the middle of a turn. Stop it and close it?",
                    agent.name
                ),
            ));
        }
        sqlx::query(
            "UPDATE project_agents SET state = CASE WHEN state = ? THEN ? ELSE state END,
                                       ended_at = COALESCE(ended_at, ?), closed_at = ?
             WHERE id = ?",
        )
        .bind(AgentState::Running.as_str())
        .bind(AgentState::Ended.as_str())
        .bind(now_ms())
        .bind(now_ms())
        .bind(id)
        .execute(self.inner.board.store().pool())
        .await?;
        if let Some(session) = agent.session.as_ref().filter(|s| s.is_running()) {
            self.inner
                .sessions
                .stop(&session.id)
                .await
                .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        }
        tracing::info!(agent = id, "project agent closed");
        self.changed(&agent.project, id);
        Ok(())
    }

    /// **Close ended agents** (SHL-04, d0087): every Project agent of `project` that has ended (Ended, Ended by
    /// restart, Paused) and isn't closed yet is closed; it leaves the switcher and stays in Recently ended. Running agents
    /// are left alone. The project's list afterwards.
    pub async fn close_ended(&self, project: &str) -> Result<ProjectAgentList, BoardError> {
        let project = self.inner.board.project(project).await?;
        let closed: Vec<(String,)> = sqlx::query_as(
            "UPDATE project_agents SET closed_at = ?
             WHERE project_id = ? AND closed_at IS NULL AND state IN (?, ?, ?)
             RETURNING id",
        )
        .bind(now_ms())
        .bind(&project.id)
        .bind(AgentState::Ended.as_str())
        .bind(AgentState::EndedByRestart.as_str())
        .bind(AgentState::Paused.as_str())
        .fetch_all(self.inner.board.store().pool())
        .await?;
        tracing::info!(project = %project.key, closed = closed.len(), "ended project agents closed");
        for (id,) in &closed {
            self.changed(&project.key, id);
        }
        self.list(&project.key).await
    }

    /// The user's rename (PAG-04): always wins, and the agent can't change it afterwards.
    pub async fn rename(&self, id: &str, name: &str) -> Result<ProjectAgent, BoardError> {
        let name = clean_name(name)?;
        let agent = self.get(id).await?;
        self.set_name(id, &name, NameSource::User).await?;
        self.changed(&agent.project, id);
        self.get(id).await
    }

    /// `otaq agent name "<name>"` from the Project agent `id` (PAG-04): once, again only with `rename` (the
    /// user asked it to), never over the user's own name. A fallback name isn't its own, so it may replace it.
    pub async fn name_by_agent(
        &self,
        id: &str,
        name: &str,
        rename: bool,
    ) -> Result<ProjectAgent, BoardError> {
        let name = clean_name(name)?;
        let agent = self.get(id).await?;
        let refuse = |message: String| Err(BoardError::refused(Refusal::NotAllowed, message));
        match agent.name_source {
            Some(NameSource::User) => {
                return refuse(format!(
                    "The user named this conversation \"{}\"; their name stays",
                    agent.name
                ));
            }
            Some(NameSource::Agent) if !rename => {
                return refuse(format!(
                    "This conversation is already named \"{}\". Rename it only when the user asks \
                     (`{} agent name --rename \"<name>\"`)",
                    agent.name,
                    naming::COMMAND_NAME
                ));
            }
            _ => {}
        }
        self.set_name(id, &name, NameSource::Agent).await?;
        self.changed(&agent.project, id);
        self.get(id).await
    }

    /// The noyan skill as the agent `id`'s tool types it at the start of its first prompt (ADP-05,
    /// [`crate::agent_tools::AgentTool::skill_prompt`]); a new session's tool when the agent is gone.
    async fn skill_invocation(&self, id: &str) -> String {
        let tool = self.get(id).await.ok().map(|agent| agent.tool);
        self.inner
            .adapters
            .of_session(tool)
            .skill_prompt(PROJECT_AGENT_SKILL)
    }

    /// A hook signal of the Project agent `id` (§11.4 M12 rows): its first request is kept (open already recorded
    /// it, d0087), the fallback name is
    /// given at the end of its first turn after it, and the plan limit's stop is recorded.
    pub async fn hook(&self, id: &str, signal: &Signal) -> Result<(), BoardError> {
        let pool = self.inner.board.store().pool();
        let mut changed = false;
        if let Signal::Working {
            prompt: Some(prompt),
        } = signal
            && let Some(request) = request_text(prompt, &self.skill_invocation(id).await)
        {
            changed |= sqlx::query(
                "UPDATE project_agents SET first_request = ? WHERE id = ? AND first_request IS NULL",
            )
            .bind(&request)
            .bind(id)
            .execute(pool)
            .await?
            .rows_affected()
                > 0;
        }
        if matches!(signal, Signal::Working { .. }) {
            changed |= sqlx::query(
                "UPDATE project_agents SET limit_stopped = 0 WHERE id = ? AND limit_stopped = 1",
            )
            .bind(id)
            .execute(pool)
            .await?
            .rows_affected()
                > 0;
        }
        // A permission prompt waits for the user until the turn moves on (PAG-07); Project agents are never Idle.
        match signal {
            Signal::NeedsYou { prompt } => {
                self.inner
                    .waiting
                    .lock()
                    .expect("waiting agents")
                    .insert(id.to_owned(), (prompt.clone(), now_ms()));
                changed = true;
            }
            s if matches!(s, Signal::Working { .. }) || s.ends_turn() => {
                changed |= self.clear_waiting(id);
            }
            _ => {}
        }
        if let Signal::LimitReached { .. } = signal {
            sqlx::query("UPDATE project_agents SET limit_stopped = 1 WHERE id = ?")
                .bind(id)
                .execute(pool)
                .await?;
            changed = true;
        }
        if signal.ends_turn() {
            self.turn_ended(id).await?;
            self.inner
                .turn_ends
                .lock()
                .expect("turn ends")
                .insert(id.to_owned(), now_ms());
            let unnamed: Option<(Option<String>,)> = sqlx::query_as(
                "SELECT first_request FROM project_agents
                 WHERE id = ? AND name_source IS NULL",
            )
            .bind(id)
            .fetch_optional(pool)
            .await?;
            if let Some((Some(request),)) = unnamed
                && let Some(name) = fallback_name(&request)
            {
                sqlx::query(
                    "UPDATE project_agents SET name = ?, name_source = ? WHERE id = ? AND name_source IS NULL",
                )
                .bind(&name)
                .bind(NameSource::Fallback.as_str())
                .bind(id)
                .execute(pool)
                .await?;
            }
            // Its turn ended: mid-turn changed, and maybe its name.
            changed = true;
        }
        if changed || matches!(signal, Signal::Working { .. }) {
            let project: Option<(String,)> = sqlx::query_as(
                "SELECT p.key FROM project_agents a JOIN projects p ON p.id = a.project_id WHERE a.id = ?",
            )
            .bind(id)
            .fetch_optional(pool)
            .await?;
            if let Some((project,)) = project {
                self.changed(&project, id);
            }
        }
        Ok(())
    }

    /// `otaq ask human --stdin` from the Project agent `id` (PAG-02, d0061): the question, with 2–4 options
    /// or free text, waits on the Project agent for the user's answer.
    pub async fn ask_human(
        &self,
        id: &str,
        question: &str,
        (options, notes): (&[String], &[Option<String>]),
        (recommended, multiple): (&[u32], bool),
    ) -> Result<ProjectAgent, BoardError> {
        let question = question.trim();
        if question.is_empty() {
            return Err(BoardError::refused(
                Refusal::BadQuestion,
                "Write the question on stdin",
            ));
        }
        let agent = self.get(id).await?;
        self.inner
            .board
            .store_agent_question(id, question, options, notes, recommended, multiple)
            .await?;
        tracing::info!(agent = id, "project agent asks the user");
        self.changed(&agent.project, id);
        self.get(id).await
    }

    /// The user's answer to the Project agent's question, typed into its session as the user's click (with
    /// unsent text in its input line and no `clear`: `needs_confirmation`, d0048).
    pub async fn answer(
        &self,
        id: &str,
        choice: &Choice,
        clear: bool,
    ) -> Result<Delivery, BoardError> {
        let agent = self.get(id).await?;
        let question = agent.question.as_ref().ok_or_else(|| {
            BoardError::refused(
                Refusal::MoveRefused,
                format!("{} isn't waiting for an answer", agent.name),
            )
        })?;
        let text = crate::attention::needs_you::answer_text(Some(question), choice)?;
        let session = agent
            .session
            .as_ref()
            .filter(|s| s.is_running())
            .ok_or_else(|| {
                BoardError::refused(
                    Refusal::SessionEnded,
                    format!("{}'s session has ended", agent.name),
                )
            })?;
        let deliveries = &self.inner.deliveries;
        let typed = if clear {
            deliveries.clear_and_send(&session.id, Some(&text)).await
        } else {
            deliveries.deliver_from_click(&session.id, &text).await
        };
        let delivery =
            typed.map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        if matches!(delivery, Delivery::Sent { .. }) {
            self.inner.board.record_answer(&question.id, &text).await?;
            self.changed(&agent.project, id);
        }
        Ok(delivery)
    }

    /// The user's message for a running Project agent, typed into its session as the user's click: the Ask bar's
    /// Continue (SHB-03, d0113). With unsent text in its input line: `needs_confirmation` (d0048), nothing typed.
    pub async fn send(&self, id: &str, message: &str) -> Result<Delivery, BoardError> {
        if message.trim().is_empty() {
            return Err(BoardError::refused(
                Refusal::EmptyField,
                "Type a message to send",
            ));
        }
        let agent = self.get(id).await?;
        let session = agent
            .session
            .as_ref()
            .filter(|s| s.is_running())
            .ok_or_else(|| {
                BoardError::refused(
                    Refusal::SessionEnded,
                    format!("{}'s session has ended", agent.name),
                )
            })?;
        let delivery = self
            .inner
            .deliveries
            .deliver_from_click(&session.id, message.trim())
            .await
            .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        if matches!(delivery, Delivery::Sent { .. }) {
            // Continue answers its open question (d0119).
            self.answered_in_terminal(id, message).await?;
            self.changed(&agent.project, id);
        }
        Ok(delivery)
    }

    /// What the Project agent created and changed (PAG-05), from its events.
    pub async fn created_and_changed(&self, id: &str) -> Result<CreatedAndChanged, BoardError> {
        let agent = self.get(id).await?;
        let actor = Actor::ProjectAgent(id.to_owned()).to_string();
        // Its ticket events, and the ends of its turns (no ticket) between them.
        let events: Vec<(Option<String>, String, String, i64)> = sqlx::query_as(
            "SELECT ticket_id, kind, payload_json, at FROM events WHERE actor = ? ORDER BY at, id",
        )
        .bind(&actor)
        .fetch_all(self.inner.board.store().pool())
        .await?;
        let tickets = self.inner.board.tickets(&agent.project).await?;
        let by_id = |ticket: &str| tickets.iter().find(|t| t.id == ticket);
        let mut out = CreatedAndChanged::default();
        // Each ticket it created, with the turn it created it in.
        let mut created_ids: Vec<(&str, usize)> = Vec::new();
        let mut turn = 0;
        for (ticket, kind, _, _) in &events {
            match kind.as_str() {
                TURN_ENDED => turn += 1,
                "created" => {
                    if let Some(t) = ticket.as_deref().and_then(by_id) {
                        created_ids.push((&t.id, turn));
                        out.created.push(CreatedTicket {
                            key: t.key.clone(),
                            title: t.title.clone(),
                            status: t.status,
                            deletable: t.board_group() == StatusSet::Backlog && !t.has_started(),
                            waits_for: Vec::new(),
                        });
                    }
                }
                "dependency_added" => out.dependencies += 1,
                _ => {}
            }
        }
        let mut changes = Changes::default();
        // The waits it gave the tickets it created, folded as the changes are.
        let mut given = Changes::default();
        let mut turn = 0;
        for (ticket, kind, payload, at) in &events {
            if kind == TURN_ENDED {
                turn += 1;
                continue;
            }
            let Some(t) = ticket.as_deref().and_then(by_id) else {
                continue;
            };
            let payload: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
            // Whatever it set on a ticket it created, in the turn it created it, is part of making it: its CREATED
            // row says it, and it gets no CHANGED row. A change in a later turn is a change like any other.
            let made_it = created_ids.contains(&(t.id.as_str(), turn));
            match kind.as_str() {
                "updated" if !made_it => {
                    let fields: Vec<FieldChange> = payload
                        .get("changes")
                        .and_then(|c| serde_json::from_value(c.clone()).ok())
                        .unwrap_or_default();
                    for f in fields {
                        changes.field(&t.key, f, *at);
                    }
                }
                "stage_choice_set" if !made_it => changes.stage_choice(&t.key, &payload, *at),
                "dependency_added" | "dependency_removed" => {
                    if let Some(parent) = payload
                        .get("parent")
                        .and_then(|p| serde_json::from_value::<TicketKey>(p.clone()).ok())
                    {
                        let to = if made_it { &mut given } else { &mut changes };
                        to.wait(&t.key, parent, kind == "dependency_added", *at);
                    }
                }
                _ => {}
            }
        }
        for g in given.0 {
            if let (WhatChanged::WaitsFor { parent }, Some(t)) =
                (g.change, out.created.iter_mut().find(|t| t.key == g.ticket))
            {
                t.waits_for.push(parent);
            }
        }
        out.changes = changes.made();
        // The changes the user took back with Undo since it last made them.
        let undone: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT ticket_id, payload_json, at FROM events
             WHERE kind = ? AND json_extract(payload_json, '$.agent') = ?",
        )
        .bind(EventKind::NoyanChangeUndone.as_str())
        .bind(id)
        .fetch_all(self.inner.board.store().pool())
        .await?;
        for c in &mut out.changes {
            c.undone = undone.iter().any(|(ticket, payload, at)| {
                *at >= c.at
                    && by_id(ticket).is_some_and(|t| t.key == c.ticket)
                    && serde_json::from_str::<serde_json::Value>(payload)
                        .ok()
                        .and_then(|p| {
                            serde_json::from_value::<WhatChanged>(p.get("change")?.clone()).ok()
                        })
                        .is_some_and(|change| change == c.change)
            });
        }
        for c in &out.changes {
            if !out.edited.contains(&c.ticket) {
                out.edited.push(c.ticket.clone());
            }
        }
        out.edited.sort();
        out.summary = summary(&out);
        Ok(out)
    }

    /// The Project agent is at it again (an `otaq` command of it that acts, or Enter in its terminal): a permission
    /// prompt it waited on was answered (ATT-02).
    pub async fn active(&self, id: &str) -> Result<(), BoardError> {
        if self.clear_waiting(id) {
            let agent = self.get(id).await?;
            self.changed(&agent.project, id);
        }
        Ok(())
    }

    /// Enter in a session's terminal, or a key alone that answers its tool's prompt (Codex's "y"): if it is a Project
    /// agent's, it is active. `line` (Enter's first line sent that isn't empty) answers its open question unless a
    /// permission prompt shows on top of it (d0119).
    pub async fn enter(&self, session: &str, line: Option<&str>) -> Result<(), BoardError> {
        let agent: Option<(Option<String>,)> =
            sqlx::query_as("SELECT project_agent_id FROM sessions WHERE id = ?")
                .bind(session)
                .fetch_optional(self.inner.board.store().pool())
                .await?;
        match agent {
            Some((Some(agent),)) => {
                let prompt = self
                    .inner
                    .waiting
                    .lock()
                    .expect("waiting agents")
                    .contains_key(&agent);
                if let Some(line) = line.filter(|_| !prompt) {
                    self.answered_in_terminal(&agent, line).await?;
                }
                self.active(&agent).await
            }
            _ => Ok(()),
        }
    }

    /// The user sent `line` to the Project agent `id` (Enter in its terminal, or the Ask bar's Continue): it answers
    /// the agent's open question, if any (d0119).
    async fn answered_in_terminal(&self, id: &str, line: &str) -> Result<(), BoardError> {
        if let Some(question) = self.inner.board.answer_agent_in_terminal(id, line).await? {
            tracing::info!(
                agent = id,
                question = question.id,
                "question answered in the terminal"
            );
            let agent = self.get(id).await?;
            self.changed(&agent.project, id);
        }
        Ok(())
    }

    fn clear_waiting(&self, id: &str) -> bool {
        self.inner
            .waiting
            .lock()
            .expect("waiting agents")
            .remove(id)
            .is_some()
    }

    /// Every running Project agent that waits for the user (PAG-07), oldest first: a question or a permission
    /// prompt, unless its terminal has focus (ATT-03).
    pub async fn needs_you(&self) -> Result<Vec<AgentNeedsYou>, BoardError> {
        let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE a.state = ? ORDER BY a.created_at, a.id"
        )))
        .bind(AgentState::Running.as_str())
        .fetch_all(self.inner.board.store().pool())
        .await?;
        let mut items = Vec::new();
        for row in rows {
            let agent = self.agent(row).await?;
            if agent.focused {
                continue;
            }
            let project = self.inner.board.project(&agent.project).await?;
            let item = |status, reason: String, question, since| AgentNeedsYou {
                project: project.key.clone(),
                project_name: project.name.clone(),
                agent: agent.id.clone(),
                name: agent.name.clone(),
                status,
                reason,
                question,
                since,
            };
            // A permission prompt shows on top of its question (d0119).
            if let Some(prompt) = &agent.needs_you {
                let since = self
                    .inner
                    .waiting
                    .lock()
                    .expect("waiting agents")
                    .get(&agent.id)
                    .map_or(0, |(_, at)| *at);
                items.push(item(
                    Status::NeedsYou,
                    format!("permission: {}", prompt.trim()),
                    None,
                    since,
                ));
            } else if let Some(q) = &agent.question {
                items.push(item(
                    Status::AsksYou,
                    format!("asks: {}", q.text.trim()),
                    Some(q.clone()),
                    q.asked_at,
                ));
            }
        }
        items.sort_by(|a, b| a.since.cmp(&b.since).then(a.agent.cmp(&b.agent)));
        Ok(items)
    }

    /// A project's open Project agents and its most recent ended ones.
    pub async fn list(&self, project: &str) -> Result<ProjectAgentList, BoardError> {
        let project = self.inner.board.project(project).await?;
        let pool = self.inner.board.store().pool();
        let open: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE a.project_id = ? AND a.closed_at IS NULL
             ORDER BY a.created_at, a.id"
        )))
        .bind(&project.id)
        .fetch_all(pool)
        .await?;
        // `first_request IS NOT NULL` leaves out "New conversation"s that never got a request: unreachable since d0087
        // (open records it), kept for rows a data folder may still hold from before.
        let recent: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE a.project_id = ? AND a.state <> ? AND a.first_request IS NOT NULL
             ORDER BY a.ended_at DESC, a.id DESC LIMIT ?"
        )))
        .bind(&project.id)
        .bind(AgentState::Running.as_str())
        .bind(RECENT)
        .fetch_all(pool)
        .await?;
        let mut list = ProjectAgentList::default();
        for row in open {
            list.open.push(self.agent(row).await?);
        }
        for row in recent {
            list.recent.push(self.agent(row).await?);
        }
        list.holds = self.inner.board.store().project_holds(&project.id).await?;
        Ok(list)
    }

    /// Whether a Noyan conversation's session is replying: it runs a turn that hasn't ended. A conversation idle
    /// between turns, waiting for the user's next message, isn't an agent at work.
    pub fn replying(&self, session: &SessionInfo) -> bool {
        session.is_running() && !self.inner.idle.is_idle(&session.id)
    }

    /// One Project agent.
    pub async fn get(&self, id: &str) -> Result<ProjectAgent, BoardError> {
        let row: Row = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE a.id = ?")))
            .bind(id)
            .fetch_optional(self.inner.board.store().pool())
            .await?
            .ok_or_else(|| BoardError::NotFound(format!("no conversation with Noyan {id}")))?;
        self.agent(row).await
    }

    /// The running Project agents stopped by the plan limit, with their sessions (their tool's Resume continues them).
    pub async fn limit_stopped(&self) -> Result<Vec<(String, String)>, BoardError> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT a.id, s.id FROM project_agents a JOIN sessions s ON s.project_agent_id = a.id
             WHERE a.limit_stopped = 1 AND a.state = ? AND s.ended_at IS NULL",
        )
        .bind(AgentState::Running.as_str())
        .fetch_all(self.inner.board.store().pool())
        .await?;
        Ok(rows)
    }

    async fn agent(&self, row: Row) -> Result<ProjectAgent, BoardError> {
        let newest: Option<(String,)> = sqlx::query_as(
            "SELECT id FROM sessions WHERE project_agent_id = ? ORDER BY started_at DESC, id DESC LIMIT 1",
        )
        .bind(&row.id)
        .fetch_optional(self.inner.board.store().pool())
        .await?;
        let session = match newest {
            Some((session,)) => match self.inner.sessions.info(&session) {
                Ok(info) => Some(info),
                Err(_) => self.inner.sessions.stored(&session).await.ok(),
            },
            None => None,
        };
        let mid_turn = session
            .as_ref()
            .is_some_and(|s| s.is_running() && !self.inner.idle.is_idle(&s.id));
        let name_source = row.name_source.and_then(|s| s.parse().ok());
        let question = self.inner.board.open_agent_question(&row.id).await?;
        let running = session.as_ref().is_some_and(SessionInfo::is_running);
        let needs_you = self
            .inner
            .waiting
            .lock()
            .expect("waiting agents")
            .get(&row.id)
            .map(|(prompt, _)| prompt.clone())
            .filter(|_| running);
        let focused = session
            .as_ref()
            .filter(|s| s.is_running())
            .is_some_and(|s| self.inner.sessions.is_focused(&s.id).unwrap_or(false));
        let usage: (Option<i64>, Option<i64>, Option<i64>, Option<i64>) = sqlx::query_as(
            "SELECT SUM(u.input), SUM(u.cached), SUM(u.output), SUM(u.reasoning)
             FROM usage u JOIN sessions s ON s.id = u.session_id WHERE s.project_agent_id = ?",
        )
        .bind(&row.id)
        .fetch_one(self.inner.board.store().pool())
        .await?;
        let turn_ended_at = self
            .inner
            .turn_ends
            .lock()
            .expect("turn ends")
            .get(&row.id)
            .copied();
        Ok(ProjectAgent {
            question,
            needs_you,
            focused,
            turn_ended_at,
            tokens: crate::usage::tokens(usage),
            name: row
                .name
                .filter(|_| name_source.is_some())
                .unwrap_or_else(|| NEW_AGENT.to_owned()),
            name_source,
            state: row.state.parse().unwrap_or(AgentState::Ended),
            id: row.id,
            project: row.project_key,
            tool: row
                .tool
                .parse()
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))?,
            tool_session_id: row.tool_session_id,
            model: row.model,
            got_request: row.first_request.is_some(),
            mid_turn,
            limit_stopped: row.limit_stopped,
            created_at: row.created_at,
            ended_at: row.ended_at,
            closed: row.closed_at.is_some(),
            session,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn spawn(
        &self,
        project: &Project,
        launched: Launched,
        id: &str,
        size: TerminalSize,
        runs_on: &RunsOn,
        start: Start,
    ) -> Result<SessionInfo, BoardError> {
        let sessions = &self.inner.sessions;
        let session = sessions
            .prepared(launched.prepare)
            .for_project_agent(id)
            .spawn(SpawnSpec {
                kind: SessionKind::ProjectAgent,
                start,
                project_id: project.id.clone(),
                project_key: project.key.clone(),
                ticket: None,
                program: launched.plan.program,
                args: launched.plan.args,
                cwd: launched.plan.cwd,
                env: launched.plan.env,
                size,
                tool: Some(launched.tool),
                tool_session_id: launched.tool_session_id,
                model: launched.model,
                agent: runs_on.agent.clone(),
                effort: runs_on.effort.clone(),
                theme: Some(launched.theme),
            })
            .await
            .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        // The agent tool exiting on its own ends the agent; the service stopping doesn't (the next start reconciles);
        // a Pause makes it Paused (PAU-03).
        let this = self.clone();
        let (session_id, id, project) = (session.id.clone(), id.to_owned(), project.key.clone());
        tokio::spawn(async move {
            let Some(ended) = this.inner.sessions.wait_ended(&session_id).await else {
                return;
            };
            if ended.end_reason.as_deref() == Some(END_SERVICE_STOPPED) {
                return;
            }
            let state = if ended.end_reason.as_deref() == Some(END_PAUSED) {
                AgentState::Paused
            } else {
                AgentState::Ended
            };
            match this.record_end(&id, &session_id, state).await {
                Ok(_) => this.changed(&project, &id),
                Err(e) => tracing::warn!(agent = id, error = %e, "can't record the agent's end"),
            }
        });
        Ok(session)
    }

    /// Records that the agent `id`'s session `session_id` ended, as `state`, if that is its latest session and the
    /// agent still runs. Whether it did.
    async fn record_end(
        &self,
        id: &str,
        session_id: &str,
        state: AgentState,
    ) -> Result<bool, BoardError> {
        let done = sqlx::query(
            "UPDATE project_agents SET state = ?, ended_at = ?
             WHERE id = ? AND state = ?
               AND ? = (SELECT id FROM sessions WHERE project_agent_id = ?
                        ORDER BY started_at DESC, id DESC LIMIT 1)",
        )
        .bind(state.as_str())
        .bind(now_ms())
        .bind(id)
        .bind(AgentState::Running.as_str())
        .bind(session_id)
        .bind(id)
        .execute(self.inner.board.store().pool())
        .await?;
        let ended = done.rows_affected() > 0;
        if ended {
            self.turn_ended(id).await?;
        }
        Ok(ended)
    }

    /// Marks the end of the agent's turn among its events, so Created and changed tells a change it made in a later
    /// turn to a ticket it created from what it gave that ticket as it made it. Once per turn: nothing when it did
    /// nothing since its last turn ended (nor before it did anything).
    async fn turn_ended(&self, id: &str) -> Result<(), BoardError> {
        let actor = Actor::ProjectAgent(id.to_owned()).to_string();
        sqlx::query(
            "INSERT INTO events (id, ticket_id, kind, actor, payload_json, at)
             SELECT ?, NULL, ?, ?, '{}', ?
             WHERE (SELECT kind FROM events WHERE actor = ? ORDER BY at DESC, id DESC LIMIT 1) <> ?",
        )
        .bind(new_id())
        .bind(TURN_ENDED)
        .bind(&actor)
        .bind(now_ms())
        .bind(&actor)
        .bind(TURN_ENDED)
        .execute(self.inner.board.store().pool())
        .await?;
        Ok(())
    }

    /// Undo on one of its CHANGED rows took `change` back on `ticket` (the edit itself is the user's own, through the
    /// board): recorded on the ticket, so the row says it was undone until the agent changes that part again.
    pub async fn undone(
        &self,
        id: &str,
        ticket: &str,
        change: &WhatChanged,
        actor: &Actor,
    ) -> Result<(), BoardError> {
        let agent = self.get(id).await?;
        let ticket = self.inner.board.ticket_id(ticket).await?;
        sqlx::query(
            "INSERT INTO events (id, ticket_id, kind, actor, payload_json, at) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(&ticket)
        .bind(EventKind::NoyanChangeUndone.as_str())
        .bind(actor.to_string())
        .bind(serde_json::json!({ "agent": id, "change": change }).to_string())
        .bind(now_ms())
        .execute(self.inner.board.store().pool())
        .await?;
        self.changed(&agent.project, id);
        Ok(())
    }

    /// The Project agents of the sessions a **Pause** ended (PAU-03, d0112) become Paused at once,
    /// whether or not their end watchers ran yet (they do the same). Their ids.
    pub async fn paused(&self, stopped: &[SessionInfo]) -> Result<Vec<String>, BoardError> {
        let mut paused = Vec::new();
        for session in stopped
            .iter()
            .filter(|s| s.kind == SessionKind::ProjectAgent)
        {
            let agent: Option<(String,)> = sqlx::query_as(
                "SELECT project_agent_id FROM sessions WHERE id = ? AND project_agent_id IS NOT NULL",
            )
            .bind(&session.id)
            .fetch_optional(self.inner.board.store().pool())
            .await?;
            let Some((id,)) = agent else {
                continue;
            };
            if self
                .record_end(&id, &session.id, AgentState::Paused)
                .await?
            {
                self.changed(&session.project, &id);
            }
            paused.push(id);
        }
        Ok(paused)
    }

    /// The Project agents of `project` a Pause ended (Paused), oldest first: what its Resume resumes
    /// (PAU-06).
    pub async fn paused_of(&self, project: &str) -> Result<Vec<String>, BoardError> {
        let project = self.inner.board.project(project).await?;
        let ids: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM project_agents WHERE project_id = ? AND state = ? ORDER BY created_at, id",
        )
        .bind(&project.id)
        .bind(AgentState::Paused.as_str())
        .fetch_all(self.inner.board.store().pool())
        .await?;
        Ok(ids.into_iter().map(|(id,)| id).collect())
    }

    async fn set_name(&self, id: &str, name: &str, source: NameSource) -> Result<(), BoardError> {
        sqlx::query("UPDATE project_agents SET name = ?, name_source = ? WHERE id = ?")
            .bind(name)
            .bind(source.as_str())
            .bind(id)
            .execute(self.inner.board.store().pool())
            .await?;
        Ok(())
    }

    async fn set_state(&self, id: &str, state: AgentState) -> Result<(), BoardError> {
        sqlx::query("UPDATE project_agents SET state = ? WHERE id = ?")
            .bind(state.as_str())
            .bind(id)
            .execute(self.inner.board.store().pool())
            .await?;
        Ok(())
    }

    /// A resume on `tool` while that tool is at its limit is refused; new sessions are the gate's.
    async fn refuse_during_limit(&self, tool: Option<Tool>) -> Result<(), BoardError> {
        if self.limit_held_on(tool).await? {
            return Err(BoardError::refused(Refusal::MoveRefused, LIMIT_REFUSAL));
        }
        Ok(())
    }

    /// Whether `tool`'s usage limit holds (USG-10; `None`: the new-session tool): only that tool's agents wait.
    pub(crate) async fn limit_held_on(&self, tool: Option<Tool>) -> Result<bool, BoardError> {
        let tool = tool.unwrap_or_else(|| self.inner.adapters.for_new_session().tool());
        Ok(crate::usage::plan::limit_of(self.inner.board.store(), tool)
            .await?
            .is_some_and(|l| l.reset_seen_at.is_none()))
    }

    /// Builds the launch of `request` on `tool` (a resume: the tool the conversation ran on).
    fn launch(&self, tool: Option<Tool>, request: LaunchRequest) -> Result<Launched, BoardError> {
        Ok(self.inner.adapters.launch(tool, &request)?)
    }

    fn changed(&self, project: &str, id: &str) {
        self.inner.events.publish(Event::ProjectAgentChanged {
            project: project.to_owned(),
            id: id.to_owned(),
        });
    }
}

/// What a resumed Project agent in `state` is told first (d0122): "Carry on where you left off" after
/// a restart; nothing when the user reopens one that ended (Recently ended).
fn carry_on(state: AgentState) -> Option<FirstPrompt> {
    matches!(state, AgentState::EndedByRestart | AgentState::Paused)
        .then(|| FirstPrompt::Text(crate::recovery::CARRY_ON_PROJECT_AGENT.to_owned()))
}

/// A new conversation in `project`'s own folder ([`crate::repos::room::project_agent_folder`]) for `role`, with no ticket and no port, told the theme in use; the
/// caller sets the conversation and model to resume.
async fn request(
    board: &Board,
    project: &Project,
    role: LaunchRole,
    first_prompt: Option<FirstPrompt>,
) -> LaunchRequest {
    LaunchRequest {
        role,
        cwd: crate::repos::room::project_agent_folder(project),
        project: project.key.clone(),
        ticket: None,
        port: 0,
        first_prompt,
        resume: None,
        model: None,
        effort: None,
        title: None,
        theme: board.theme_in_use().await,
    }
}

/// A Project agent's changes, one per part of a ticket, folded in the order of its events
/// ([`CreatedAndChanged::changes`]).
#[derive(Default)]
struct Changes(Vec<TicketChange>);

impl Changes {
    /// Where `ticket`'s part (`same`) is, if it changed it before.
    fn part(&self, ticket: &TicketKey, same: impl Fn(&WhatChanged) -> bool) -> Option<usize> {
        self.0
            .iter()
            .position(|c| c.ticket == *ticket && same(&c.change))
    }

    fn push(&mut self, ticket: &TicketKey, change: WhatChanged, at: i64) {
        self.0.push(TicketChange {
            ticket: ticket.clone(),
            change,
            at,
            undone: false,
        });
    }

    /// A wait added (`added`) or removed. Taking back its own earlier change to that wait leaves it as it found it.
    fn wait(&mut self, ticket: &TicketKey, parent: TicketKey, added: bool, at: i64) {
        let on = |c: &WhatChanged| matches!(c, WhatChanged::WaitsFor { parent: p } | WhatChanged::NoLongerWaitsFor { parent: p } if *p == parent);
        match self.part(ticket, on) {
            Some(i) if matches!(self.0[i].change, WhatChanged::WaitsFor { .. }) != added => {
                self.0.remove(i);
            }
            Some(i) => self.0[i].at = at,
            None if added => self.push(ticket, WhatChanged::WaitsFor { parent }, at),
            None => self.push(ticket, WhatChanged::NoLongerWaitsFor { parent }, at),
        }
    }

    fn field(&mut self, ticket: &TicketKey, f: FieldChange, at: i64) {
        let same =
            |c: &WhatChanged| matches!(c, WhatChanged::Field { field, .. } if *field == f.field);
        match self.part(ticket, same) {
            Some(i) => {
                if let WhatChanged::Field { after, .. } = &mut self.0[i].change {
                    *after = f.after;
                }
                self.0[i].at = at;
            }
            None => self.push(
                ticket,
                WhatChanged::Field {
                    field: f.field,
                    before: f.before,
                    after: f.after,
                },
                at,
            ),
        }
    }

    /// A `stage_choice_set` event's payload: `stage`, `stage_id`, `choice` and `from`.
    fn stage_choice(&mut self, ticket: &TicketKey, payload: &serde_json::Value, at: i64) {
        let text = |key: &str| {
            payload
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        let (Some(stage), Some(stage_id), Some(choice)) =
            (text("stage"), text("stage_id"), text("choice"))
        else {
            return;
        };
        let same = |c: &WhatChanged| matches!(c, WhatChanged::StageChoice { stage_id: id, .. } if *id == stage_id);
        match self.part(ticket, same) {
            Some(i) => {
                if let WhatChanged::StageChoice { after, .. } = &mut self.0[i].change {
                    *after = choice;
                }
                self.0[i].at = at;
            }
            None => self.push(
                ticket,
                WhatChanged::StageChoice {
                    stage,
                    stage_id,
                    before: text("from"),
                    after: choice,
                },
                at,
            ),
        }
    }

    /// The parts it changed and didn't set back as it found them, in key order (and the order it first changed
    /// them).
    fn made(self) -> Vec<TicketChange> {
        let mut made: Vec<TicketChange> = self
            .0
            .into_iter()
            .filter(|c| match &c.change {
                WhatChanged::Field { before, after, .. } => before != after,
                WhatChanged::StageChoice { before, after, .. } => before.as_ref() != Some(after),
                WhatChanged::WaitsFor { .. } | WhatChanged::NoLongerWaitsFor { .. } => true,
            })
            .collect();
        made.sort_by(|a, b| a.ticket.cmp(&b.ticket));
        made
    }
}

/// "Created SHOP-35, SHOP-36 · edited SHOP-31 · 2 dependencies"; "Nothing created or changed yet".
fn summary(c: &CreatedAndChanged) -> String {
    let keys = |keys: Vec<&TicketKey>| {
        keys.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    if !c.created.is_empty() {
        parts.push(format!(
            "Created {}",
            keys(c.created.iter().map(|t| &t.key).collect())
        ));
    }
    if !c.edited.is_empty() {
        parts.push(format!("edited {}", keys(c.edited.iter().collect())));
    }
    match c.dependencies {
        0 => {}
        1 => parts.push("1 dependency".to_owned()),
        n => parts.push(format!("{n} dependencies")),
    }
    if parts.is_empty() {
        return "Nothing created or changed yet".to_owned();
    }
    let mut text = parts.join(" · ");
    if let Some(first) = text.get(..1) {
        text = first.to_uppercase() + &text[1..];
    }
    text
}

/// The request in a UserPromptSubmit prompt: the prompt without `skill`, the invocation that starts the session
/// (`/otaq:noyan`, alone it is no request). `None` when nothing is left.
pub fn request_text(prompt: &str, skill: &str) -> Option<String> {
    let prompt = prompt.trim();
    let rest = prompt.strip_prefix(skill).unwrap_or(prompt).trim();
    (!rest.is_empty()).then(|| rest.to_owned())
}

/// The fallback name (PAG-04): the request's first words, at most 40 characters, without trailing
/// punctuation. `None` for a request without words.
pub fn fallback_name(request: &str) -> Option<String> {
    let words: Vec<&str> = request.split_whitespace().take(FALLBACK_WORDS).collect();
    let mut name: String = words.join(" ").chars().take(NAME_MAX_CHARS).collect();
    name = name
        .trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
        .to_owned();
    (!name.is_empty()).then_some(name)
}

/// A name as given: one line, spaces collapsed, at most 40 characters; refused when empty.
fn clean_name(name: &str) -> Result<String, BoardError> {
    let name: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_MAX_CHARS)
        .collect();
    if name.is_empty() {
        return Err(BoardError::refused(
            Refusal::EmptyField,
            "A conversation’s name can’t be empty",
        ));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skill_invocation_is_no_request() {
        let skill = format!("/{}:{PROJECT_AGENT_SKILL}", naming::PLUGIN_NAMESPACE);
        assert_eq!(request_text(&skill, &skill), None);
        assert_eq!(request_text(&format!("  {skill}  "), &skill), None);
        assert_eq!(
            request_text(&format!("{skill} why is checkout slow?"), &skill).as_deref(),
            Some("why is checkout slow?")
        );
        assert_eq!(
            request_text("Import the GitHub issues labelled ready", &skill).as_deref(),
            Some("Import the GitHub issues labelled ready")
        );
        assert_eq!(request_text("   ", &skill), None);
    }

    #[test]
    fn slash_flow_runs_the_flow_skill() {
        assert_eq!(first_skill("/flow"), (FLOW_SKILL, None));
        assert_eq!(
            first_skill(" /flow  add a Security check "),
            (FLOW_SKILL, Some("add a Security check".to_owned()))
        );
        assert_eq!(
            first_skill("/flowers are nice"),
            (PROJECT_AGENT_SKILL, Some("/flowers are nice".to_owned()))
        );
        assert_eq!(
            first_skill("Why is checkout slow?"),
            (
                PROJECT_AGENT_SKILL,
                Some("Why is checkout slow?".to_owned())
            )
        );
    }

    #[test]
    fn the_fallback_is_the_first_words() {
        assert_eq!(
            fallback_name("Why is checkout so slow? Make tickets for it").as_deref(),
            Some("Why is checkout so")
        );
        assert_eq!(
            fallback_name("Footer audit.").as_deref(),
            Some("Footer audit")
        );
        assert_eq!(
            fallback_name("Supercalifragilisticexpialidocious-and-then-some-more-text")
                .map(|n| n.len()),
            Some(40)
        );
        assert_eq!(fallback_name(" ?! "), None);
    }

    #[test]
    fn the_summary_names_what_it_did() {
        let key = |k: &str| k.parse::<TicketKey>().unwrap();
        let created = |k: &str| CreatedTicket {
            key: key(k),
            title: "t".into(),
            status: Status::Backlog,
            deletable: true,
            waits_for: Vec::new(),
        };
        let mut c = CreatedAndChanged::default();
        assert_eq!(summary(&c), "Nothing created or changed yet");
        c.created = vec![created("SHOP-35"), created("SHOP-36")];
        c.edited = vec![key("SHOP-31")];
        c.dependencies = 2;
        assert_eq!(
            summary(&c),
            "Created SHOP-35, SHOP-36 · edited SHOP-31 · 2 dependencies"
        );
        c.created.clear();
        c.dependencies = 1;
        assert_eq!(summary(&c), "Edited SHOP-31 · 1 dependency");
    }

    #[test]
    fn names_are_one_line_and_not_empty() {
        assert_eq!(
            clean_name("  Checkout \n slowness ").unwrap(),
            "Checkout slowness"
        );
        assert_eq!(
            clean_name("  ").unwrap_err().refusal(),
            Some(Refusal::EmptyField)
        );
    }
}
