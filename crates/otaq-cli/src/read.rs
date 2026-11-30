//! The read commands (SDD §11.2, d0032, d0039): `show` (alias `view`), `list`, `ready`, `blocked`,
//! `project list | show`. Agents may read anything (CLI-02).
//!
//! # `--json` shapes (stable; fields may be added, never renamed or removed)
//!
//! - `show`: `{"ticket": Ticket, "agents": [StageAgent], "choices": [Choice], "decisions": [Decision],
//!   "history": [HistoryEvent]?, "messages": [Message]?}`: `agents` the model (and effort) each of the ticket's
//!   stages runs on ([`StageAgentJson`], AGM-05); `choices` its stages with options and its choice for each ([`ChoiceJson`],
//!   AGM-11); `decisions` the ticket's recorded decisions (DEC-02, `otaq_core::decisions`), `history` and
//!   `messages` (questions between linked tickets) with `--long`.
//!   `Ticket` carries the Plan (`plan`, `plan_by`, `plan_at`; d0133).
//! - `show --piece N` (d0133): `{"key", "name", "number", "title", "waits_for", "text"}`: piece N of the ticket's
//!   Plan (`name` "40.3").
//! - `show --terminal` (SHL-10, d0087): `{"key", "session", "text"}`: the ticket's terminal as the user sees it,
//!   as plain text, and the session it came from.
//! - `list`: `[Ticket]` in key order.
//! - `ready` / `blocked`: `[{"key", "title", "status", "ready", "waiting_for": [{"key", "status",
//!   "pr_number"?}]?, "parent_closed"?, "reason"?}]`; `reason` is the card's waiting text (T-0077).
//! - `project list`: `[ProjectInfo]`; `project show`: `ProjectInfo`.
//!
//! `Ticket`, `HistoryEvent` and `ProjectInfo` are the protocol's types (`otaq_core::board`).

use otaq_core::agents::facts::TicketAgents;
use otaq_core::board::readiness::Readiness;
use otaq_core::board::snapshot::ProjectInfo;
use otaq_core::board::stage_choices::{SetBy, TicketChoices};
use otaq_core::board::tickets::{HistoryEvent, Ticket};
use otaq_core::client::Client;
use otaq_core::data_dir::DataDir;
use otaq_core::domain::{Priority, Status, StatusSet, TicketKey};
use otaq_core::flow::Flow;
use otaq_core::protocol::{
    ErrorBody, ErrorKind, KeyParams, ProjectParams, Reply, Request, TerminalParams,
    TicketAgentsParams, TicketChoicesParams,
};
use otaq_core::store::now_ms;
use serde::Serialize;
use serde_json::json;

use crate::cli::{GlobalArgs, ProjectCommand};
use crate::output::Output;
use crate::service::{self, client_error, internal};
use crate::target;

pub struct ShowArgs {
    pub key: Option<String>,
    pub long: bool,
}

pub struct ListArgs {
    pub status: Option<String>,
    pub priority: Option<Priority>,
}

/// Runs one read command on a fresh connection.
async fn with_client<F, T>(global: &GlobalArgs, run: F) -> Result<T, ErrorBody>
where
    F: AsyncFnOnce(&Client, &DataDir) -> Result<T, ErrorBody>,
{
    let data = DataDir::from_env().map_err(|e| internal(e.to_string()))?;
    let client = service::connect(&data, global).await?;
    run(&client, &data).await
}

pub fn show(args: ShowArgs, global: &GlobalArgs, out: &Output) -> Result<(), ErrorBody> {
    service::runtime()?.block_on(with_client(global, async |client, data| {
        let key = target::resolve_key(client, data, args.key, global).await?;
        let ticket = get_ticket(client, &key.to_string()).await?;
        let tickets = list_tickets(client, ticket.key.project.as_str()).await?;
        let history = if args.long {
            match request(
                client,
                Request::TicketHistory(KeyParams {
                    key: ticket.key.to_string(),
                }),
            )
            .await?
            {
                Reply::History(h) => Some(h),
                other => return Err(unexpected(&other)),
            }
        } else {
            None
        };
        let messages = if args.long {
            match request(
                client,
                Request::TicketMessages(KeyParams {
                    key: ticket.key.to_string(),
                }),
            )
            .await?
            {
                Reply::Messages(m) => Some(m),
                other => return Err(unexpected(&other)),
            }
        } else {
            None
        };
        let decisions = match request(
            client,
            Request::DecisionList(KeyParams {
                key: ticket.key.to_string(),
            }),
        )
        .await?
        {
            Reply::Decisions(d) => d,
            other => return Err(unexpected(&other)),
        };
        let agents = ticket_agents(client, &ticket.key.to_string()).await?;
        let choices = ticket_choices(client, &ticket.key.to_string()).await?;
        let flow = project_flow(client, ticket.key.project.as_str()).await;
        let mut human = show_text(&ticket, &tickets, Some(&agents), Some(&choices), &flow);
        if !decisions.is_empty() {
            human.push_str(&decisions_text(&decisions));
        }
        if let Some(messages) = messages.as_ref().filter(|m| !m.is_empty()) {
            human.push_str(&messages_text(messages));
        }
        if let Some(history) = &history {
            human.push_str(&history_text(history, now_ms()));
        }
        let mut value = json!({
            "ticket": ticket,
            "agents": agents_json(&agents),
            "choices": choices_json(&choices),
            "decisions": decisions,
        });
        if let Some(history) = history {
            value["history"] = json!(history);
        }
        if let Some(messages) = messages {
            value["messages"] = json!(messages);
        }
        out.print(human.trim_end(), &value, Some(&ticket.key.to_string()));
        Ok(())
    }))
}

/// `otaq show <KEY> --piece <N>` (d0133 audit answer 2): one piece of the ticket's Plan, found as a piece of its
/// ticket ("40.3 · Wishlist page"), with what it waits for and its text.
pub fn show_piece(
    key: Option<String>,
    number: u32,
    global: &GlobalArgs,
    out: &Output,
) -> Result<(), ErrorBody> {
    use otaq_core::domain::plan::{piece, piece_name};
    service::runtime()?.block_on(with_client(global, async |client, data| {
        let key = target::resolve_key(client, data, key, global).await?;
        let ticket = get_ticket(client, &key.to_string()).await?;
        let Some(p) = piece(&ticket.plan, number) else {
            return Err(ErrorBody::new(
                ErrorKind::NotFound,
                format!("{}'s plan has no piece {number}", ticket.key),
            ));
        };
        let name = piece_name(&ticket.key, p.number);
        let mut human = format!("{name} · {}\n", p.title);
        if !p.waits_for.is_empty() {
            let waits: Vec<String> = p
                .waits_for
                .iter()
                .map(|n| piece_name(&ticket.key, *n))
                .collect();
            human.push_str(&format!("Waits for: {}\n", waits.join(", ")));
        }
        if !p.text.is_empty() {
            human.push_str(&format!("\n{}\n", p.text));
        }
        let value = json!({
            "key": ticket.key,
            "name": name,
            "number": p.number,
            "title": p.title,
            "waits_for": p.waits_for,
            "text": p.text,
        });
        out.print(human.trim_end(), &value, Some(&name));
        Ok(())
    }))
}

/// `otaq show <KEY> --terminal` (SHL-10, CLI-09): the ticket's agent terminal (or with `--stage` the terminal of the
/// agent running that stage, FLW-20; with `--agent` one check agent's of several, d0130) as the user sees it, as plain
/// text. Read-only: the service decides who may
/// (CLI-03).
pub fn terminal(
    key: Option<String>,
    stage: Option<String>,
    global: &GlobalArgs,
    out: &Output,
) -> Result<(), ErrorBody> {
    service::runtime()?.block_on(with_client(global, async |client, data| {
        let key = target::resolve_key(client, data, key, global).await?;
        let reply = request(
            client,
            Request::TicketTerminal(TerminalParams {
                key: key.to_string(),
                stage,
            }),
        )
        .await?;
        let Reply::TicketTerminal(terminal) = reply else {
            return Err(unexpected(&reply));
        };
        let value =
            json!({ "key": terminal.key, "session": terminal.session, "text": terminal.text });
        out.print(&terminal.text, &value, Some(&terminal.key.to_string()));
        Ok(())
    }))
}

/// The ticket's recorded decisions (DEC-02): ID and question, then Built, the other options, Why and the outcome.
fn decisions_text(decisions: &[otaq_core::decisions::Decision]) -> String {
    let mut out = String::from("\n\nDecisions\n");
    for d in decisions {
        out.push_str(&format!("  {}", otaq_core::decisions::render(d, "    ")));
    }
    out
}

/// The questions between this ticket and its linked tickets (MSG-01), oldest first, each with its answer.
fn messages_text(messages: &[otaq_core::messages::Message]) -> String {
    let mut out = String::from("\n\nMessages\n");
    for m in messages {
        out.push_str(&format!(
            "  {} {} \u{2192} {}: {}\n",
            m.id,
            m.asker(),
            m.to,
            m.question
        ));
        match &m.answer {
            Some(answer) => out.push_str(&format!("    answered: {answer}\n")),
            None => out.push_str("    waiting for the answer\n"),
        }
    }
    out
}

pub fn list(args: ListArgs, global: &GlobalArgs, out: &Output) -> Result<(), ErrorBody> {
    service::runtime()?.block_on(with_client(global, async |client, data| {
        let project = target::require_project(client, data, global).await?;
        let tickets = list_tickets(client, project.as_str()).await?;
        let flow = project_flow(client, project.as_str()).await;
        let status = args
            .status
            .as_deref()
            .map(|s| StatusFilter::parse(s, &flow))
            .transpose()?;
        let shown: Vec<Ticket> = tickets
            .into_iter()
            .filter(|t| status.as_ref().is_none_or(|s| s.matches(t, &flow)))
            .filter(|t| args.priority.is_none_or(|p| t.priority == p))
            .collect();
        let human = shown
            .iter()
            .map(|t| line(t, &flow))
            .collect::<Vec<_>>()
            .join("\n");
        let keys: Vec<String> = shown.iter().map(|t| t.key.to_string()).collect();
        out.print(
            &human,
            &shown,
            Some(keys.join("\n").as_str()).filter(|k| !k.is_empty()),
        );
        Ok(())
    }))
}

/// `ready` (`blocked == false`) or `blocked`.
pub fn readiness(blocked: bool, global: &GlobalArgs, out: &Output) -> Result<(), ErrorBody> {
    service::runtime()?.block_on(with_client(global, async |client, data| {
        let project = target::require_project(client, data, global).await?;
        let states = match request(
            client,
            Request::DepReadiness(ProjectParams {
                project: project.to_string(),
            }),
        )
        .await?
        {
            Reply::Readiness(states) => states,
            other => return Err(unexpected(&other)),
        };
        let shown: Vec<Readiness> = states.into_iter().filter(|s| s.ready != blocked).collect();
        let human = shown
            .iter()
            .map(readiness_line)
            .collect::<Vec<_>>()
            .join("\n");
        let keys: Vec<String> = shown.iter().map(|s| s.key.to_string()).collect();
        out.print(
            &human,
            &shown,
            Some(keys.join("\n").as_str()).filter(|k| !k.is_empty()),
        );
        Ok(())
    }))
}

pub fn project(
    command: ProjectCommand,
    global: &GlobalArgs,
    out: &Output,
) -> Result<(), ErrorBody> {
    service::runtime()?.block_on(with_client(global, async |client, data| {
        let projects = match request(client, Request::ProjectList).await? {
            Reply::Projects(p) => p,
            other => return Err(unexpected(&other)),
        };
        match command {
            ProjectCommand::List => {
                let human = projects
                    .iter()
                    .map(project_line)
                    .collect::<Vec<_>>()
                    .join("\n");
                let keys: Vec<&str> = projects.iter().map(|p| p.key.as_str()).collect();
                out.print(
                    &human,
                    &projects,
                    Some(keys.join("\n").as_str()).filter(|k| !k.is_empty()),
                );
            }
            ProjectCommand::Show { key } => {
                let key = match key {
                    Some(key) => key.trim().to_ascii_uppercase(),
                    None => target::require_project(client, data, global)
                        .await?
                        .to_string(),
                };
                let project = projects.into_iter().find(|p| p.key == key).ok_or_else(|| {
                    ErrorBody::new(ErrorKind::NotFound, format!("unknown project {key}"))
                })?;
                out.print(&project_text(&project), &project, Some(&project.key));
            }
        }
        Ok(())
    }))
}

async fn request(client: &Client, request: Request) -> Result<Reply, ErrorBody> {
    client.request(request).await.map_err(client_error)
}

/// The agents a ticket's stages run (`ticket.agents`).
pub async fn ticket_agents(client: &Client, key: &str) -> Result<TicketAgents, ErrorBody> {
    match request(
        client,
        Request::TicketAgents(TicketAgentsParams {
            key: Some(key.to_owned()),
            project: None,
        }),
    )
    .await?
    {
        Reply::TicketAgents(a) => Ok(*a),
        other => Err(unexpected(&other)),
    }
}

/// Who does one stage in `--json` (AGM-05, UX-65): `{"stage": "Dev", "model": "claude:opus", "effort": "high"}`.
/// `model` is missing when the stage names none yet.
#[derive(Debug, Serialize)]
pub struct StageAgentJson {
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// The stages' agents as `--json` carries them.
pub fn agents_json(agents: &TicketAgents) -> Vec<StageAgentJson> {
    agents
        .stages
        .iter()
        .map(|s| StageAgentJson {
            stage: s.stage.clone(),
            model: s.who.as_ref().map(|w| w.model.text()),
            effort: s.who.as_ref().and_then(|w| w.effort.clone()),
        })
        .collect()
}

/// The ticket's stages with options and its choices (`ticket.choices`, AGM-08).
pub async fn ticket_choices(client: &Client, key: &str) -> Result<TicketChoices, ErrorBody> {
    match request(
        client,
        Request::TicketChoices(TicketChoicesParams {
            key: Some(key.to_owned()),
            project: None,
        }),
    )
    .await?
    {
        Reply::TicketChoices(c) => Ok(*c),
        other => Err(unexpected(&other)),
    }
}

/// One stage's choice in `--json` (AGM-11): `{"stage": "QA", "choice": "skip", "set_by": "project_agent", "by":
/// "Noyan", "reason": "typo fix", "locked": false, "options": ["required", "skip"]}`. Every stage with options is listed; `set_by`, `by` and `reason` are missing when nobody
/// chose (the usual one runs).
#[derive(Debug, Serialize)]
pub struct ChoiceJson {
    pub stage: String,
    pub choice: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_by: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub locked: bool,
    pub options: Vec<String>,
}

/// The stages' choices as `--json` carries them.
pub fn choices_json(choices: &TicketChoices) -> Vec<ChoiceJson> {
    choices
        .stages
        .iter()
        .map(|stage| {
            let set_by = stage.choice.as_ref().map(|c| &c.set_by);
            ChoiceJson {
                stage: stage.stage.clone(),
                choice: stage.label(),
                set_by: set_by.map(|s| match s {
                    SetBy::User => "user",
                    SetBy::ProjectAgent { .. } => "project_agent",
                    SetBy::Agent { .. } => "agent",
                }),
                by: set_by.map(SetBy::who),
                reason: set_by.and_then(SetBy::reason).map(str::to_owned),
                locked: stage.locked,
                options: stage.words(),
            }
        })
        .collect()
}

/// The choices someone made, one line each (AGM-11): "Choices:     QA: skip · set by Noyan · typo fix". Nothing when nobody chose.
pub fn choices_text(choices: &TicketChoices) -> String {
    let mut text = String::new();
    for stage in choices.stages.iter().filter(|s| s.choice.is_some()) {
        let label = if text.is_empty() { "Choices:" } else { "" };
        let set_by = stage.choice.as_ref().map(|c| &c.set_by);
        let mut line = format!("{}: {}", stage.stage, stage.label());
        if let Some(set_by) = set_by {
            line.push_str(&format!(" · set by {}", set_by.who()));
            if let Some(reason) = set_by.reason().filter(|r| !r.is_empty()) {
                line.push_str(&format!(" · {reason}"));
            }
        }
        text.push_str(&format!("{label:<12} {line}\n"));
    }
    text
}

pub async fn get_ticket(client: &Client, key: &str) -> Result<Ticket, ErrorBody> {
    match request(
        client,
        Request::TicketGet(KeyParams {
            key: key.to_owned(),
        }),
    )
    .await?
    {
        Reply::Ticket(t) => Ok(*t),
        other => Err(unexpected(&other)),
    }
}

pub async fn list_tickets(client: &Client, project: &str) -> Result<Vec<Ticket>, ErrorBody> {
    match request(
        client,
        Request::TicketList(ProjectParams {
            project: project.to_owned(),
        }),
    )
    .await?
    {
        Reply::Tickets(t) => Ok(t),
        other => Err(unexpected(&other)),
    }
}

pub fn unexpected(reply: &Reply) -> ErrorBody {
    internal(format!(
        "unexpected answer from the background service: {reply:?}"
    ))
}

/// A ticket's state in the app's plain words, from its status alone: "Working", "Checking", "Ready for you",
/// "To deliver", "PR open". Statuses the app words as their pill does keep that label.
pub fn status_words(status: Status) -> &'static str {
    match status {
        Status::Backlog => "Not started",
        Status::Checking => "Checking",
        Status::CheckFailed => "Check failed",
        Status::CheckNoResult => "Check gave no result",
        Status::WaitingForYou => "Ready for you",
        other => other.label(),
    }
}

/// [`status_words`] with what the ticket adds: "PR #481 open", "Merged into SHOP-18", "Done · nothing to merge" (as
/// its card; `--status merged` still matches it by its status). An agent's question while the ticket waits in a check
/// of the user's reads "Asks you", as its card does.
pub fn state_words(ticket: &Ticket) -> String {
    if ticket.question_in_place().is_some() {
        return status_words(Status::AsksYou).to_owned();
    }
    match ticket.status {
        Status::PrOpen if let Some(number) = ticket.flags.pr_number => format!("PR #{number} open"),
        Status::MergedInto if let Some(into) = &ticket.flags.merged_into => {
            format!("Merged into {into}")
        }
        Status::Merged => ticket.status_words().to_owned(),
        status => status_words(status).to_owned(),
    }
}

/// `--status`: a stored status (`working`, `asks_you`), a column of the project's flow by its stage's name or id
/// (`dev`, `Review`, `backlog`, `done`), or a state as the app words it ("Ready for you", "Checking", "PR open").
/// `approved` still means a ticket being delivered.
enum StatusFilter {
    Status(Status),
    /// A column of the flow: the stage's name ("Backlog", "Review", "Done").
    Place(String),
    /// A state in the app's words.
    Words(&'static str),
    Delivery,
}

/// "Ready for you", "ready-for-you" → "ready_for_you".
fn normal(text: &str) -> String {
    text.trim().to_lowercase().replace([' ', '-'], "_")
}

impl StatusFilter {
    fn parse(text: &str, flow: &Flow) -> Result<Self, ErrorBody> {
        let wanted = normal(text);
        if let Ok(status) = wanted.parse::<Status>() {
            return Ok(Self::Status(status));
        }
        let columns = std::iter::once(("backlog", "Backlog"))
            .chain(flow.stages.iter().map(|s| (s.id.as_str(), s.name.as_str())))
            .chain(std::iter::once(("done", "Done")));
        for (id, name) in columns {
            if normal(id) == wanted || normal(name) == wanted {
                return Ok(Self::Place(name.to_owned()));
            }
        }
        if let Some(status) = Status::ALL
            .iter()
            .find(|s| normal(status_words(**s)) == wanted || normal(s.label()) == wanted)
        {
            return Ok(Self::Words(status_words(*status)));
        }
        if wanted == "approved" {
            return Ok(Self::Delivery);
        }
        let names: Vec<String> = flow.stages.iter().map(|s| normal(&s.name)).collect();
        Err(ErrorBody::new(
            ErrorKind::Usage,
            format!(
                "unknown status {text:?}; use a stage of the flow (backlog, {}, done) or a state such as working",
                names.join(", ")
            ),
        ))
    }

    fn matches(&self, ticket: &Ticket, flow: &Flow) -> bool {
        match self {
            Self::Status(s) => ticket.status == *s,
            Self::Place(name) => ticket.place_name(flow) == *name,
            Self::Words(words) => status_words(ticket.status) == *words,
            Self::Delivery => ticket.status.set() == StatusSet::Delivery,
        }
    }
}

/// `SHOP-18    P3 Review       Ready for you          Split user full name`: key, priority, where the board shows it
/// and its state.
pub fn line(ticket: &Ticket, flow: &Flow) -> String {
    format!(
        "{:<10} P{} {:<12} {:<22} {}",
        ticket.key.to_string(),
        ticket.priority.number(),
        ticket.place_name(flow),
        state_words(ticket),
        ticket.title
    )
}

fn status_of(key: &TicketKey, tickets: &[Ticket]) -> String {
    tickets
        .iter()
        .find(|t| &t.key == key)
        .map_or_else(|| "?".to_owned(), state_words)
}

/// `project`'s flow as the service runs it; the default flow when it can't be read.
pub async fn project_flow(client: &Client, project: &str) -> Flow {
    match client
        .request(Request::FlowCurrent(ProjectParams {
            project: project.to_owned(),
        }))
        .await
    {
        Ok(Reply::FlowVersion(version)) => version
            .file()
            .map_or_else(|_| otaq_core::flow::default_flow(), |f| f.flow),
        _ => otaq_core::flow::default_flow(),
    }
}

/// The full human view of one ticket: its state and, in brackets, where the board shows it on `flow` ("Ready for you
/// (Review)", "Waiting to start (Product spec)").
pub fn show_text(
    ticket: &Ticket,
    tickets: &[Ticket],
    agents: Option<&TicketAgents>,
    choices: Option<&TicketChoices>,
    flow: &Flow,
) -> String {
    let mut text = format!("{} · {}\n", ticket.key, ticket.title);
    // An agent's question while the ticket waits in a check of the user's reads Asks you, with the question, as it
    // does on its card; the ticket keeps its column.
    let asking = ticket.as_asks_you();
    let shown = asking.as_ref().unwrap_or(ticket);
    let status = state_words(ticket);
    let column = ticket.place_name(flow);
    // A state named like its column ("Done") says it once.
    let column = if status == column {
        String::new()
    } else {
        format!(" ({column})")
    };
    text.push_str(&format!("Status:      {status}{column}\n"));
    if let Some(signal) = shown.signal.as_ref().and_then(|s| s.text.as_deref()) {
        text.push_str(&format!("Waiting on:  {signal}\n"));
    }
    text.push_str(&format!("Priority:    {}\n", ticket.priority));
    // Several repos: each repo's own ("main in backend, develop in frontend"), or the one they share.
    let per_repo = |value: &dyn Fn(&otaq_core::board::tickets::TicketRepoInfo) -> Option<&str>| {
        let pairs: Vec<(&str, &str)> = ticket
            .repos
            .iter()
            .filter_map(|r| Some((r.name.as_str(), value(r)?)))
            .collect();
        (!pairs.is_empty()).then(|| otaq_core::board::merge::targets_line(&pairs))
    };
    let base = match ticket.repos.len() {
        0 | 1 => ticket.base().branch().to_owned(),
        _ => per_repo(&|r| Some(r.base.branch())).unwrap_or_default(),
    };
    text.push_str(&format!("Base:        {base}\n"));
    if !ticket.depends_on.is_empty() {
        let parents: Vec<String> = ticket
            .depends_on
            .iter()
            .map(|p| format!("{p} ({})", status_of(p, tickets)))
            .collect();
        text.push_str(&format!("Depends on:  {}\n", parents.join(", ")));
    }
    let branch = match ticket.repos.len() {
        0 | 1 => ticket.branch().map(str::to_owned),
        _ => per_repo(&|r| r.branch.as_deref()),
    };
    if let Some(branch) = branch {
        text.push_str(&format!("Branch:      {branch}\n"));
    }
    let origin = if ticket.created_by.is_agent() {
        " (created by agent)"
    } else {
        ""
    };
    text.push_str(&format!("Created by:  {}{origin}\n", ticket.created_by));
    for stage in agents.map(agents_json).unwrap_or_default() {
        let label = format!("{}:", stage.stage);
        let model = match (stage.model.as_deref(), stage.effort.as_deref()) {
            (Some(model), Some(effort)) => format!("{model} \u{b7} {effort}"),
            (Some(model), None) => model.to_owned(),
            (None, _) => "no model yet".to_owned(),
        };
        text.push_str(&format!("{label:<12} {model}\n"));
    }
    if let Some(choices) = choices {
        text.push_str(&choices_text(choices));
    }
    if !ticket.body.trim().is_empty() {
        text.push_str(&format!("\nWhat and why\n{}\n", ticket.body.trim_end()));
    }
    if !ticket.plan.trim().is_empty() {
        let by = ticket
            .plan_by
            .as_ref()
            .map(|by| format!(" (written by {})", by.label()))
            .unwrap_or_default();
        text.push_str(&format!("\nPlan{by}\n{}\n", ticket.plan.trim_end()));
    }
    text
}

fn history_text(history: &[HistoryEvent], now: i64) -> String {
    let mut text = String::from("\nHistory (newest first)\n");
    for event in history {
        text.push_str(&format!(
            "{:<20} {:<16} {}\n",
            event.kind.as_str(),
            event.actor.to_string(),
            ago(now - event.at)
        ));
    }
    text
}

/// "just now", "4 min ago", "3 h ago", "2 d ago".
pub fn ago(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    match s {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86_400 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86_400),
    }
}

fn readiness_line(state: &Readiness) -> String {
    let base = format!(
        "{:<10} {:<22} {}",
        state.key.to_string(),
        status_words(state.status),
        state.title
    );
    match &state.reason {
        Some(reason) => format!("{base} · {reason}"),
        None => base,
    }
}

fn project_line(project: &ProjectInfo) -> String {
    match project.repos.as_slice() {
        [] | [_] => format!(
            "{:<6} {:<20} {:<12} {}",
            project.key,
            project.name,
            project.repos.first().map_or("", |r| r.base_branch.as_str()),
            project.folder()
        ),
        // Several repos: the project's folder, then each repo's base and checkout on its own line.
        several => {
            let mut out = format!(
                "{:<6} {:<20} {:<12} {}",
                project.key,
                project.name,
                "",
                project.folder()
            );
            for repo in several {
                out.push_str(&format!(
                    "\n{:<6} {:<20} {:<12} {}",
                    "", repo.name, repo.base_branch, repo.path
                ));
            }
            out
        }
    }
}

fn project_text(project: &ProjectInfo) -> String {
    let repos = match project.repos.as_slice() {
        [] | [_] => format!(
            "Repository:  {}\nBase branch: {}",
            project.folder(),
            project.repos.first().map_or("", |r| r.base_branch.as_str())
        ),
        several => {
            let mut out = format!("Folder:      {}\nRepos:", project.folder());
            for repo in several {
                let home = if repo.home { " (home)" } else { "" };
                out.push_str(&format!(
                    "\n  {}{home}: {} on {}",
                    repo.name, repo.path, repo.base_branch
                ));
            }
            out
        }
    };
    format!(
        "{} · {}\n{repos}\nAgents:      {} working, {} need you",
        project.key, project.name, project.agents_working, project.needs_you
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use otaq_core::domain::Place;

    #[test]
    fn ages() {
        assert_eq!(ago(10_000), "just now");
        assert_eq!(ago(4 * 60_000), "4 min ago");
        assert_eq!(ago(3 * 3_600_000), "3 h ago");
        assert_eq!(ago(50 * 3_600_000), "2 d ago");
    }

    fn ticket(key: &str, status: Status, place: Place) -> Ticket {
        use otaq_core::board::tickets::Base;
        use otaq_core::domain::{Actor, Flags};
        Ticket {
            id: key.into(),
            key: key.parse().unwrap(),
            title: "Checkout API".into(),
            body: String::new(),
            plan: String::new(),
            plan_by: None,
            plan_at: None,
            priority: Priority::default(),
            place,
            status,
            repos: vec![otaq_core::board::tickets::TicketRepoInfo {
                base: Base::Branch("main".into()),
                ..Default::default()
            }],
            base_locked: false,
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

    /// Several repos (tuq 122, 137): `otaq ticket show` names each repo's base and branch where they differ, the one
    /// they share otherwise; a one-repo ticket reads as always.
    #[test]
    fn show_names_each_repos_base_and_branch() {
        use otaq_core::board::tickets::{Base, TicketRepoInfo};
        let flow = otaq_core::flow::default_flow();
        let b40 = otaq_core::naming::branch("SHOP-40");
        let b40_2 = format!("{b40}-2");
        let b41 = otaq_core::naming::branch("SHOP-41");
        let line = |t: &Ticket, start: &str| {
            show_text(t, &[], None, None, &flow)
                .lines()
                .find(|l| l.starts_with(start))
                .map(str::to_owned)
        };
        let mut t = ticket(
            "SHOP-40",
            Status::Working,
            Place::of(Status::Working, None, None),
        );
        let repo = |name: &str, base: &str, branch: &str| TicketRepoInfo {
            repo: format!("id-{name}"),
            name: name.into(),
            base: Base::Branch(base.into()),
            branch: Some(branch.into()),
            ..Default::default()
        };
        t.repos = vec![
            repo("backend", "main", &b40),
            repo("frontend", "develop", &b40_2),
        ];
        assert_eq!(
            line(&t, "Base:").as_deref(),
            Some("Base:        main in backend, develop in frontend")
        );
        assert_eq!(
            line(&t, "Branch:"),
            Some(format!(
                "Branch:      {b40} in backend, {b40_2} in frontend"
            ))
        );
        t.repos[1] = repo("frontend", "main", &b40);
        assert_eq!(line(&t, "Base:").as_deref(), Some("Base:        main"));
        assert_eq!(line(&t, "Branch:"), Some(format!("Branch:      {b40}")));
        let mut one = ticket(
            "SHOP-41",
            Status::Working,
            Place::of(Status::Working, None, None),
        );
        one.repos[0].branch = Some(b41.clone());
        assert_eq!(line(&one, "Base:").as_deref(), Some("Base:        main"));
        assert_eq!(line(&one, "Branch:"), Some(format!("Branch:      {b41}")));
    }

    fn filter(text: &str) -> StatusFilter {
        StatusFilter::parse(text, &otaq_core::flow::default_flow()).unwrap()
    }

    fn shown_by(text: &str, t: &Ticket) -> bool {
        filter(text).matches(t, &otaq_core::flow::default_flow())
    }

    #[test]
    fn status_filters() {
        let flow = otaq_core::flow::default_flow();
        assert!(matches!(
            filter("working"),
            StatusFilter::Status(Status::Working)
        ));
        assert!(matches!(
            filter("queued"),
            StatusFilter::Status(Status::Queued)
        ));
        // The stored form of the user's check still works.
        assert!(matches!(
            filter("ready_for_review"),
            StatusFilter::Status(Status::WaitingForYou)
        ));
        // The flow's stages, by id or name, and the fixed ends.
        for (text, name) in [
            ("dev", "Dev"),
            ("Validate", "Validate"),
            ("review", "Review"),
            ("done", "Done"),
        ] {
            assert!(
                matches!(filter(text), StatusFilter::Place(ref n) if n == name),
                "{text}"
            );
        }
        // The app's state words.
        assert!(matches!(
            filter("Ready for you"),
            StatusFilter::Words("Ready for you")
        ));
        assert!(matches!(
            filter("checking"),
            StatusFilter::Words("Checking")
        ));
        // No Ready for Dev column: a started ticket waits in its first stage's.
        assert!(StatusFilter::parse("ready_for_dev", &flow).is_err());
        assert!(StatusFilter::parse("paused", &flow).is_err());
    }

    /// A ticket is found by the stage the board shows it in: one in Validate is not in Dev, one being delivered is
    /// in the last stage, Review.
    #[test]
    fn a_stage_filter_finds_the_tickets_in_that_stage() {
        let checking = ticket("SHOP-19", Status::Checking, Place::stage_of("validate"));
        let waiting = ticket("SHOP-20", Status::Queued, Place::Waiting(None));
        let pr = ticket("SHOP-26", Status::PrOpen, Place::stage_of("review"));
        let yours = ticket("SHOP-18", Status::WaitingForYou, Place::stage_of("review"));
        assert!(shown_by("validate", &checking) && !shown_by("dev", &checking));
        assert!(shown_by("dev", &waiting));
        assert!(shown_by("review", &pr) && shown_by("review", &yours));
        assert!(shown_by("approved", &pr) && !shown_by("approved", &yours));
        assert!(shown_by("pr open", &pr) && shown_by("ready for you", &yours));
    }

    #[test]
    fn list_and_show_name_the_stage_and_the_apps_words() {
        let flow = otaq_core::flow::default_flow();
        let mut pr = ticket("SHOP-26", Status::PrOpen, Place::stage_of("review"));
        pr.flags.pr_number = Some(481);
        let checking = ticket("SHOP-19", Status::Checking, Place::stage_of("validate"));
        let yours = ticket("SHOP-18", Status::WaitingForYou, Place::stage_of("review"));
        let deliver = ticket("SHOP-27", Status::ToDeliver, Place::stage_of("review"));
        assert_eq!(
            line(&checking, &flow),
            format!(
                "{:<10} P3 {:<12} {:<22} Checkout API",
                "SHOP-19", "Validate", "Checking"
            )
        );
        assert!(line(&yours, &flow).contains("Review       Ready for you "));
        let status = |t: &Ticket| {
            show_text(t, &[], None, None, &flow)
                .lines()
                .find(|l| l.starts_with("Status:"))
                .unwrap()
                .to_owned()
        };
        assert_eq!(status(&pr), "Status:      PR #481 open (Review)");
        assert_eq!(status(&deliver), "Status:      To deliver (Review)");
        assert_eq!(status(&checking), "Status:      Checking (Validate)");
        assert_eq!(status(&yours), "Status:      Ready for you (Review)");
        let done = ticket("SHOP-12", Status::Merged, Place::Done);
        assert_eq!(status(&done), "Status:      Merged (Done)");
    }

    /// Re-test 8 (NEW-b2): an agent's question on a ticket in Review reads Asks you in `otaq list` and `otaq show`,
    /// with the question, as on its card; the ticket stays in Review.
    #[test]
    fn a_question_in_review_reads_asks_you() {
        let flow = otaq_core::flow::default_flow();
        let mut yours = ticket("SHOP-13", Status::WaitingForYou, Place::stage_of("review"));
        yours.question = Some(otaq_core::board::questions::HumanQuestion {
            id: "q".into(),
            text: "Should this show?".into(),
            options: vec!["Yes".into(), "No".into()],
            recommended: Vec::new(),
            multiple: false,
            notes: Vec::new(),
            asked_at: 0,
            send_back: None,
        });
        assert!(line(&yours, &flow).contains("Review       Asks you "));
        let text = show_text(&yours, &[], None, None, &flow);
        assert!(text.contains("Status:      Asks you (Review)\n"), "{text}");
        assert!(text.contains("Waiting on:  Should this show?\n"), "{text}");
    }

    /// Done without a merge reads as its card in `otaq list` and `otaq show` ("Done, nothing to merge" or `stage done`
    /// with nothing on the branch, and "Done, don't merge"), and still counts as merged for `--status merged`.
    #[test]
    fn done_without_a_merge_reads_as_its_card() {
        let flow = otaq_core::flow::default_flow();
        let mut nothing = ticket("SHOP-39", Status::Merged, Place::Done);
        nothing.flags.done_without_merge = true;
        nothing.flags.nothing_to_merge = Some("Question-box test only.".into());
        let mut not_merged = ticket("HOOK-12", Status::Merged, Place::Done);
        not_merged.flags.done_without_merge = true;
        let merged = ticket("SHOP-12", Status::Merged, Place::Done);
        assert!(line(&nothing, &flow).contains(" Done \u{b7} nothing to merge "));
        assert!(line(&not_merged, &flow).contains(" Done \u{b7} not merged "));
        assert!(line(&merged, &flow).contains(" Merged "));
        let status = |t: &Ticket| {
            show_text(t, &[], None, None, &flow)
                .lines()
                .find(|l| l.starts_with("Status:"))
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            status(&nothing),
            "Status:      Done \u{b7} nothing to merge (Done)"
        );
        assert_eq!(
            status(&not_merged),
            "Status:      Done \u{b7} not merged (Done)"
        );
        for t in [&nothing, &not_merged, &merged] {
            assert!(shown_by("merged", t), "{}", t.key);
            assert!(shown_by("done", t), "{}", t.key);
        }
    }

    /// `otaq project show` of a project with two repos on different bases lists each repo with its base; one repo
    /// reads as today.
    #[test]
    fn a_project_shows_each_repos_base() {
        use otaq_core::repos::RepoInfo;
        let mut p = ProjectInfo {
            key: "SHOP".into(),
            name: "shop".into(),
            repos: vec![RepoInfo::at("/code/shop-web", "main")],
            agents_working: 1,
            needs_you: 0,
            paused_since: None,
            paused_by: None,
        };
        assert_eq!(
            project_text(&p),
            "SHOP \u{b7} shop\nRepository:  /code/shop-web\nBase branch: main\nAgents:      1 working, 0 need you"
        );
        p.repos = vec![
            RepoInfo::at("/code/shop/backend", "main"),
            RepoInfo::at("/code/shop/frontend", "develop"),
        ];
        // The folder the repos share is built from their path parts: the platform's separator.
        let shop = "/code/shop".replace('/', std::path::MAIN_SEPARATOR_STR);
        assert_eq!(
            project_text(&p),
            format!(
                "SHOP \u{b7} shop\nFolder:      {shop}\nRepos:\n  backend: /code/shop/backend on main\n  frontend: \
                 /code/shop/frontend on develop\nAgents:      1 working, 0 need you"
            )
        );
        let line = project_line(&p);
        let rows: Vec<Vec<&str>> = line
            .lines()
            .map(|l| l.split_whitespace().collect())
            .collect();
        assert_eq!(
            rows,
            [
                vec!["SHOP", "shop", shop.as_str()],
                vec!["backend", "main", "/code/shop/backend"],
                vec!["frontend", "develop", "/code/shop/frontend"],
            ]
        );
    }
}
