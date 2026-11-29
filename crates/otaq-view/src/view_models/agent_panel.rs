//! The Project agent panel (T-0326, T-0342, T-0458; SHL-04, SHB-03, PAG-01, PAG-05, PAG-06, PAG-07, TKT-08; d0113,
//! d0087, d0086, d0068, d0060, d0077, d0018;
//! *18 · Project agents & terminals → Row · Pane: empty, hidden, tool problems, menu (0087)*, *Row · More pane
//! states (0086 · V)*, *Row · Switching agents, attention (0086 · V)*, *24 → Row · The Project agent* `s24-05`):
//! everything the panel between the rail and the main area draws while it is open, for one project and the
//! conversation it shows. Closed, it is the rail's Noyan button (`noyan_button.rs`); a conversation starts from the
//! box for new work (`new_work.rs`, ⇧↵) or here. The code still calls it "the agent panel", as `agent_panel.*` and
//! the page do.
//!
//! The agent panel shows one Project agent, or the **empty agent panel** "Ask Noyan". The empty agent panel is the page's own
//! state, never a session or a row: no agent exists until the first message is sent, and that message is the
//! go-ahead for its tokens (d0087). A running agent has its header (switcher, state pill, Recently ended, +, …), the
//! agent line, Created and changed, its terminal and the footer. The page only draws; which agent it shows is page
//! state, and [`AgentPanelView::opens_on`] says where a project opens the first time.
//!
//! The agent line names the tool (UX-65, UX-70): on the empty agent panel the one "Noyan starts on" (an app setting)
//! runs on, or the model picked for this conversation, which the first message starts ("Claude Code · starts when you
//! send"); on a running agent the one its session started on ("Claude Code · 52k"). The header shows the
//! conversation's **model · effort** ([`HeaderModel`], canvas A-6): before the first message it opens "For this
//! conversation" ([`model_effort::for_conversation`]: the default from Settings → Noyan, the pairs the flows use,
//! Another model or effort…), so a new conversation can start on another than the setting's; once the conversation
//! has started it is read-only, and a new conversation is how to change it (one tool's session can't carry on in
//! another tool).
//!
//! **Tool problems** (SHL-04, d0087; *Its tool isn't available*, *Its tool is at its limit*): a running or ended
//! agent whose tool can't run now shows the notice "Codex isn't available · logged out. This agent continues after
//! you sign in." with Sign in…: the conversation waits for its tool, and no other agent is offered in its place (no
//! fallback agents); a first message held before its start shows its notice in the empty agent panel (Model
//! unavailable: start a new conversation on another model, Q-O).

use otaq_core::agent_tools::Tool;
use otaq_core::agents::NoyanStartsOn;
use otaq_core::board::stage_choices::{SKIP, TicketChoices};
use otaq_core::board::tickets::{Field, Ticket, TicketUpdate};
use otaq_core::domain::{Priority, Status, StatusSet, TicketKey};
use otaq_core::project_agents::{
    AgentState, CreatedAndChanged, CreatedTicket, ProjectAgent, ProjectAgentList, TicketChange,
    WhatChanged,
};
use otaq_core::protocol::{DepParams, Request, SetChoiceParams, TicketUpdateParams};
use serde::Serialize;
use ts_rs::TS;

use crate::icons::IconName;
use crate::key_labels::KeyLabels;
use crate::keymap::{KeyAction, Platform};
use crate::view_models::board::BoardInput;
use crate::view_models::card::tokens_label;
use crate::view_models::menu::MenuItem;
use crate::view_models::model_effort;
use crate::view_models::project_agent_page::{self as agent_page, Recent, ResumeButton};
use crate::view_models::tool_avatar::{AvatarTool, ToolAvatarView};
use crate::view_models::tool_problems::{self, Callout, Tools};

/// A Project agent waits for you (a permission prompt or a question) while its terminal doesn't have your focus.
pub fn agent_waits(agent: &ProjectAgent) -> bool {
    agent.state == AgentState::Running
        && (agent.question.is_some() || agent.needs_you.is_some())
        && !agent.focused
}

/// The panel's name in its header, before the conversation switcher (`s24-05`).
pub const LABEL: &str = "Noyan";

/// The switcher's text on the empty agent panel: the conversation the first message starts.
pub const TITLE: &str = "New conversation";

/// The header's Expand and its way back (T-0502; d0113 sets no wording, listed for the designer).
pub const EXPAND: &str = "Expand";
pub const COLLAPSE: &str = "Collapse";

/// The example prompts: a fixed generic set, the same for every project (d0087, Q-E). A click fills the box and
/// never sends. Each asks for what Noyan does, writing tickets to Backlog, and nothing more.
pub const EXAMPLES: [&str; 3] = [
    "Turn this into tickets: \u{2026}",
    "Write a ticket for \u{2026}",
    "Write a bug ticket: \u{2026}",
];

/// Created and changed is folded to one line below this window width: the 1280 size class (Q-C splits the classes
/// at 1360 and 1680; T-0327's `layout.rs` holds the split, and this follows it).
pub const FOLD_BELOW_WIDTH: f32 = 1360.;

/// The … menu's items, as the page sends them back.
pub const RENAME: &str = "rename";
pub const END: &str = "end";
pub const CLOSE_ENDED: &str = "close_ended";
pub const RECENT: &str = "recent";

/// A header button: its icon, its tooltip and its keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelButton")]
pub struct Button {
    pub icon: IconName,
    pub label: &'static str,
    /// "⇧⌘L".
    pub keys: Option<String>,
}

/// The panel's header (`s24-05`): the bot icon, "Noyan", the switcher (the conversation's name ▾), the state
/// pill, …, Recently ended, +, Expand and the close icon.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "AgentPanelHeader")]
pub struct Header {
    pub icon: IconName,
    /// "Noyan".
    pub label: &'static str,
    /// The shown conversation's name, or "New conversation" on the empty agent panel.
    pub title: String,
    /// "New conversation" until it is named reads muted.
    pub unnamed: bool,
    /// The name opens the switcher (▾): the project has a conversation to switch to or continue (open or recently ended).
    pub switcher: bool,
    /// The shown agent's state; none on the empty agent panel.
    pub pill: Option<crate::view_models::status::PillView>,
    /// The conversation's model · effort (A-6).
    pub model: HeaderModel,
    pub recent: Button,
    /// + shows the empty agent panel (as ⇧⌘L does); nothing starts.
    pub new: Button,
    pub more: Button,
    /// Expand (T-0502, dogfood #7): the panel over the board at the window's full width; `collapse` (or Esc outside
    /// its terminal) brings it back beside the board.
    pub expand: Button,
    pub collapse: Button,
    /// Closes the panel, as ⌘L and Esc do; the conversation is kept (d0113).
    pub close: Button,
}

/// The header's model · effort (canvas A-6, UX-70): the tool's avatar and "opus · max". `AgentPanelModel` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelModel")]
pub struct HeaderModel {
    /// What it is on, as stored: `default`, a tool (`claude`) or `tool:model` (`claude:opus`); the page sends it
    /// back with a new effort.
    pub model: String,
    /// The effort level; `None` for the tool's own. The page sends it back with a new model.
    pub effort: Option<String>,
    pub avatar: Option<ToolAvatarView>,
    /// "opus · max", "default · high".
    pub text: String,
    /// "Claude Code · opus · max", and what switching does (before the first message) or that a new conversation is
    /// how to change it (after).
    pub tooltip: String,
    /// Before the conversation's first message, with a tool set up: its menu "For this conversation"; the page sends
    /// what is picked as `agent_panel.view`'s `start_on` and the first message's `on`. `None` once the conversation
    /// has started: the model shows read-only.
    pub pick: Option<model_effort::View>,
}

/// The header model's tooltip before the conversation's first message.
pub const MODEL_SWITCHES: &str =
    "For this conversation. The next one starts on the default from Settings \u{2192} Noyan.";
/// The header model's tooltip once the conversation has started (UX-70).
pub const MODEL_STARTED: &str = "To use another model, start a new conversation.";

/// What a conversation runs on, as a stored model: `tool:model` with the model passed at its start, else the tool
/// alone (its account's default).
fn ran_model(agent: &ProjectAgent) -> String {
    match agent.model.as_deref().filter(|m| !m.is_empty()) {
        Some(model) => format!("{}:{model}", agent.tool.as_str()),
        None => agent.tool.as_str().to_owned(),
    }
}

/// The header's model of a started conversation: read-only, as its session started.
fn started_model(agent: &ProjectAgent, tools: &Tools) -> HeaderModel {
    let effort = agent.session.as_ref().and_then(|s| s.effort.as_deref());
    let model = ran_model(agent);
    let text = model_effort::short_line(&model, effort, tools);
    HeaderModel {
        avatar: Some(ToolAvatarView::of(agent.tool, agent.model.as_deref())),
        tooltip: format!(
            "{} \u{b7} {text}. {MODEL_STARTED}",
            tool_problems::tool_word(agent.tool)
        ),
        text,
        pick: None,
        effort: effort.map(str::to_owned),
        model,
    }
}

/// The header's model of the empty agent panel: the model picked for this conversation (`on`), else "Noyan starts on"
/// (`usual`), with its menu while a tool is set up; no avatar while `default` and the default model isn't known.
fn new_model(
    on: Option<&NoyanStartsOn>,
    usual: Option<&NoyanStartsOn>,
    uses: &[model_effort::Use],
    tools: &Tools,
) -> HeaderModel {
    let usual = usual.cloned().unwrap_or_default();
    let now = on.cloned().unwrap_or_else(|| usual.clone());
    let model = now.who().model.text();
    let runs = model_effort::runs_on(&model, tools);
    let text = model_effort::short_line(&model, now.effort.as_deref(), tools);
    let default = usual.who().model.text();
    HeaderModel {
        avatar: runs
            .as_ref()
            .map(|on| ToolAvatarView::of(on.tool, on.model.as_deref())),
        tooltip: match &runs {
            Some(on) => format!(
                "{} \u{b7} {text}. {MODEL_SWITCHES}",
                tool_problems::tool_word(on.tool)
            ),
            None => format!("{text}. {MODEL_SWITCHES}"),
        },
        text,
        pick: (!tools.connected.is_empty()).then(|| {
            model_effort::for_conversation(
                &model,
                now.effort.as_deref(),
                (&default, usual.effort.as_deref()),
                uses,
                tools,
            )
        }),
        model,
        effort: now.effort,
    }
}

/// The line under the header: the tool avatar (hidden while one tool is connected), the named agent, then the tokens
/// or "· starts when you send", and Rename on a running agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelAgentLine")]
pub struct AgentLine {
    pub avatar: Option<ToolAvatarView>,
    /// The named agent: "Strong", "Claude Code" (the starter entry); "Standard · Codex" once two tools are
    /// connected and the tool isn't the name.
    pub agent: String,
    /// "· 52k", "· starts when you send".
    pub note: String,
    pub rename: Option<&'static str>,
    /// What Noyan does with the code, at the line's end: [`NEVER_EDITS`].
    pub reads: &'static str,
}

/// The agent line's promise: Noyan reads and runs the code and writes tickets, but never edits the code.
pub const NEVER_EDITS: &str = "Never edits your code";

fn avatar(tools: &Tools, tool: Tool, model: Option<&str>) -> Option<ToolAvatarView> {
    tools.avatar(tool, model)
}

/// The agent line's name: the named agent, with its tool after it only while two or more tools are connected and
/// the tool isn't the name (0086: no tool name while one tool is connected or when it equals the agent's name).
pub fn agent_name(name: &str, tool: Tool, tools: &Tools) -> String {
    let tool_name = tool_problems::tool_word(tool);
    if tools.several()
        && !name.eq_ignore_ascii_case(tool_name)
        && !name.eq_ignore_ascii_case(tool.display_name())
    {
        format!("{name} \u{b7} {tool_name}")
    } else {
        name.to_owned()
    }
}

/// What a new Noyan conversation starts on: `on` (the conversation's pick, else "Noyan starts on"; `default` while
/// none) on its tool and model, named by the tool; the new-session tool while no default model is set.
pub(crate) fn starts_on(
    on: Option<&NoyanStartsOn>,
    tools: &Tools,
) -> (String, Tool, Option<String>) {
    let who = on.cloned().unwrap_or_default().who();
    match who.model.on(tools.default_model.as_ref()) {
        Some(m) => (AvatarTool::from(m.tool).name().to_owned(), m.tool, m.model),
        None => {
            let tool = new_agent_tool();
            (AvatarTool::from(tool).name().to_owned(), tool, None)
        }
    }
}

/// The name of what a new Noyan conversation starts on ([`starts_on`]): its tool's ("Claude Code"). Ask the agent's
/// tooltip names it too.
pub fn new_agent_name(on: Option<&NoyanStartsOn>, tools: &Tools) -> String {
    starts_on(on, tools).0
}

/// A Project agent's named agent, as its session saved it at start (T-0336); the tool's name for a session from
/// before named agents.
pub(crate) fn ran_on(agent: &ProjectAgent, tools: &Tools) -> String {
    match agent.session.as_ref().and_then(|s| s.agent.as_ref()) {
        Some(named) => agent_name(&named.name, agent.tool, tools),
        None => AvatarTool::from(agent.tool).name().to_owned(),
    }
}

/// An example prompt: its label, and what a click puts in the box (an ending "…" is left for the user to write).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelExample")]
pub struct Example {
    pub label: &'static str,
    pub fill: &'static str,
}

fn example(label: &'static str) -> Example {
    Example {
        label,
        fill: label.strip_suffix('\u{2026}').unwrap_or(label),
    }
}

/// The empty agent panel, "Ask Noyan" (*No Project agent yet (0087)*, `SbFln`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelEmpty")]
pub struct Empty {
    pub line: AgentLine,
    pub title: &'static str,
    pub text: String,
    /// Each fills the box; none sends.
    pub examples: Vec<Example>,
    /// Above [`AgentPanelView::recent`]'s rows ("name · yesterday · Resume"); hidden with none.
    pub recent_title: &'static str,
    pub placeholder: String,
    /// "Enter starts Strong" (with the tool once two are connected: "Enter starts Standard · Codex").
    pub hint: String,
    pub send: &'static str,
    /// A first message held before its start (§7.2, SCH-04 `[M23]`): its notice above the box.
    pub notice: Option<Callout>,
}

/// The tool a new agent starts on while there are no named agents (before the starter entry exists): the first.
fn new_agent_tool() -> Tool {
    Tool::ALL[0]
}

/// The empty agent panel, naming what the first message starts: `on`, "Noyan starts on" or the model picked for this
/// conversation (`None`: the default model).
pub fn empty(project_name: &str, on: Option<&NoyanStartsOn>, tools: &Tools) -> Empty {
    let (name, tool, model) = starts_on(on, tools);
    let model = model.as_deref();
    // "Strong"; "Standard · Codex" once two tools are connected, in the line and the hint alike (`SbFln`).
    let name = agent_name(&name, tool, tools);
    Empty {
        line: AgentLine {
            avatar: avatar(tools, tool, model),
            agent: name.clone(),
            note: "\u{b7} starts when you send".to_owned(),
            rename: None,
            reads: NEVER_EDITS,
        },
        title: "Ask Noyan",
        text: format!(
            "It reads and runs code in {project_name} but never edits it. It writes tickets to Backlog, proposing two \
             or more first, and you start them. Nothing runs and no tokens are used until you send."
        ),
        examples: EXAMPLES.into_iter().map(example).collect(),
        recent_title: "RECENTLY ENDED",
        placeholder: format!("Ask about {project_name}, or describe work\u{2026}"),
        hint: format!("Enter starts {name}"),
        send: "Send",
        notice: None,
    }
}

/// A ticket the agent edited, with what the row shows of it (the service lists only its key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditedTicket {
    pub key: TicketKey,
    pub title: String,
    /// Its column as the board names it ("Backlog", "Validate", "Review"; `Ticket::place_name`).
    pub place: String,
    /// The changes on it that still read as Noyan left them ([`still_as_left`]): their rows have Undo.
    pub undo: Vec<WhatChanged>,
}

/// Where a started ticket is now, as the board shows it: its column ("Dev", the stage's name) and its card's status
/// line ("Working", "Waits for SHOP-27 to merge", "Waits for a free agent · next in line").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whereabouts {
    pub key: TicketKey,
    pub place: String,
    pub line: Option<String>,
}

/// Where each of `keys` is on the board `input` draws: its column and its card's status line, the same words the
/// board's card says, so a ticket started from the panel tells where it went or why it waits.
pub fn whereabouts(input: &BoardInput, keys: &[TicketKey]) -> Vec<Whereabouts> {
    let columns = crate::view_models::board::columns(input);
    keys.iter()
        .filter_map(|key| {
            let t = input.tickets.iter().find(|t| t.key == *key)?;
            let card = crate::view_models::board::ticket_card(input, t);
            Some(Whereabouts {
                key: key.clone(),
                place: columns.column_of(t).title.clone(),
                line: card.one_line.line.map(|l| l.text),
            })
        })
        .collect()
}

/// One row of Created and changed: the key (a link that opens the ticket), the title, then Start on a created ticket
/// still in Backlog (Noyan never starts one: only the user does), else where it is and why it waits; Delete on a
/// created ticket that never went to Dev (TKT-08, the 0060 confirmation). A changed row is one change: the key, then
/// what changed ("SHOP-7 · now waits for SHOP-6"); a created row keeps its title, then what Noyan gave it ("SHOP-16
/// Add the run-tests line · waits for SHOP-15").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelCreatedRow")]
pub struct CreatedRow {
    pub key: String,
    pub title: String,
    /// "Dev", "Validate"; empty for a created ticket in Backlog (its Start says it).
    pub place: String,
    /// What its card says there: "Working", "Waits for SHOP-27 to merge".
    pub line: Option<String>,
    /// Created (square-plus) or changed (pencil).
    pub icon: IconName,
    pub edited: bool,
    /// A changed row: what Noyan changed, shown in place of the title ("now waits for SHOP-6"); the title stays
    /// for the tooltip. A created row: what Noyan gave it as it made it ("waits for SHOP-15"), shown muted after
    /// the title; None when it gave it nothing.
    pub change: Option<String>,
    /// "Start" on a created ticket in Backlog: `board.start`, as a Backlog card's Start.
    pub start: Option<&'static str>,
    pub delete: Option<&'static str>,
    /// "Undo" on a changed row while that part of the ticket still reads as Noyan left it: `agent_panel.undo` takes
    /// the change back. Gone once someone changed that part again, so Undo never overwrites a later edit.
    pub undo: Option<&'static str>,
    /// "Undone" on a changed row the user took back with its Undo: the row reads "Undone · SHOP-7 no longer waits for
    /// SHOP-6", `change` saying what Undo put back ([`what_was_undone`]), and has no Undo.
    pub undone: Option<&'static str>,
}

/// Show on board (Q-G, d0087): the board shows only the tickets this agent created or changed, with the chip
/// "Created or changed by <agent> ✕"; ✕ or Esc clears it. The page passes `agent` as `board.view`'s `agent`; the
/// board makes the chip (`board_page::AgentFilter`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelShowOnBoard")]
pub struct ShowOnBoard {
    pub label: &'static str,
    /// The Project agent the filter is by.
    pub agent: String,
}

/// What the conversation made and changed, at the top of the panel (collapsible; one line at the 1280 class): the
/// created tickets first, each with Start while in Backlog, then the changed ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelCreated")]
pub struct Created {
    /// The folded line: "CREATED 2 · CHANGED 1".
    pub line: String,
    /// Whether it opens folded to that one line; the page keeps the user's own toggle.
    pub folded: bool,
    pub show_on_board: ShowOnBoard,
    /// "CREATED 2 · IN BACKLOG" while every created ticket is in Backlog, else "CREATED 2"; none with none created.
    pub title: Option<String>,
    pub rows: Vec<CreatedRow>,
    /// "CHANGED 1"; none with none changed.
    pub changed_title: Option<String>,
    pub changed: Vec<CreatedRow>,
}

/// What a CHANGED row says Noyan changed, after the ticket's key: "now waits for SHOP-6", "no longer waits for SHOP-6",
/// "renamed to “Cache previews”", "description changed", "priority now High", "now branches from develop",
/// "now skips Review", "Dev: Quick developer".
pub fn what_changed(change: &WhatChanged) -> String {
    match change {
        WhatChanged::WaitsFor { parent } => format!("now waits for {parent}"),
        WhatChanged::NoLongerWaitsFor { parent } => format!("no longer waits for {parent}"),
        WhatChanged::Field {
            field,
            before,
            after,
        } => {
            let filled = |v: &Option<String>| v.as_deref().is_some_and(|v| !v.trim().is_empty());
            let text = |what: &str| match (filled(before), filled(after)) {
                (false, _) => format!("{what} written"),
                (true, false) => format!("{what} cleared"),
                (true, true) => format!("{what} changed"),
            };
            match field {
                Field::Title => format!(
                    "renamed to \u{201c}{}\u{201d}",
                    after.as_deref().unwrap_or_default()
                ),
                Field::Body => text("description"),
                Field::Plan => text("Plan"),
                Field::Priority => {
                    // History writes a priority as "P2 · High".
                    let after = after.as_deref().unwrap_or_default();
                    let label = after
                        .split(" \u{b7} ")
                        .next()
                        .and_then(|p| p.parse::<Priority>().ok())
                        .map_or_else(|| after.to_owned(), |p| p.label().to_owned());
                    format!("priority now {label}")
                }
                Field::BaseBranch => match after.as_deref() {
                    Some(branch) if !branch.trim().is_empty() => {
                        format!("now branches from {branch}")
                    }
                    _ => "now branches from the project's base branch".to_owned(),
                },
            }
        }
        WhatChanged::StageChoice { stage, after, .. } if after == SKIP => {
            format!("now skips {stage}")
        }
        WhatChanged::StageChoice { stage, after, .. } => format!("{stage}: {after}"),
    }
}

/// What an undone CHANGED row says Undo put back, after "Undone · " and the ticket's key: "no longer waits for SHOP-6",
/// "waits for SHOP-6 again", "renamed back to “Coupons”", "description put back", "priority back to Normal",
/// "branches from main again", "no longer skips Review", "Dev: back to Quick developer".
pub fn what_was_undone(change: &WhatChanged) -> String {
    match change {
        WhatChanged::WaitsFor { parent } => format!("no longer waits for {parent}"),
        WhatChanged::NoLongerWaitsFor { parent } => format!("waits for {parent} again"),
        WhatChanged::Field { field, before, .. } => match field {
            Field::Title => format!(
                "renamed back to \u{201c}{}\u{201d}",
                before.as_deref().unwrap_or_default()
            ),
            Field::Body => "description put back".to_owned(),
            Field::Plan => "Plan put back".to_owned(),
            Field::Priority => {
                // History writes a priority as "P2 · High".
                let before = before.as_deref().unwrap_or_default();
                let label = before
                    .split(" \u{b7} ")
                    .next()
                    .and_then(|p| p.parse::<Priority>().ok())
                    .map_or_else(|| before.to_owned(), |p| p.label().to_owned());
                format!("priority back to {label}")
            }
            Field::BaseBranch => match before.as_deref() {
                Some(branch) if !branch.trim().is_empty() => {
                    format!("branches from {branch} again")
                }
                _ => "branches from the project's base branch again".to_owned(),
            },
        },
        WhatChanged::StageChoice { stage, after, .. } if after == SKIP => {
            format!("no longer skips {stage}")
        }
        WhatChanged::StageChoice { stage, before, .. } => match before {
            Some(before) => format!("{stage}: back to {before}"),
            None => format!("{stage}: back to its usual agent"),
        },
    }
}

/// What a CREATED row says Noyan gave the ticket as it made it, after its key: "waits for SHOP-15", "waits for SHOP-14
/// and SHOP-15"; `None` when it gave it nothing.
pub fn what_it_was_given(t: &CreatedTicket) -> Option<String> {
    let keys: Vec<String> = t.waits_for.iter().map(ToString::to_string).collect();
    let (last, rest) = keys.split_last()?;
    Some(if rest.is_empty() {
        format!("waits for {last}")
    } else {
        format!("waits for {} and {last}", rest.join(", "))
    })
}

/// Whether `change` still reads on `ticket` as Noyan left it, so its Undo takes back only Noyan's change and never
/// overwrites a later one (the user's or an agent's): the wait it added is still there (the one it removed still
/// gone), the field still reads as Noyan wrote it, the stage still has the choice Noyan set. A part that can't change
/// any more has no Undo either: the base branch once the ticket started, a stage's choice once the stage started.
/// Where the ticket is doesn't count: a ticket that only moved to another column keeps its Undo. `choices` (the
/// ticket's stage choices) is needed only for a stage's choice.
pub fn still_as_left(
    change: &WhatChanged,
    ticket: &Ticket,
    choices: Option<&TicketChoices>,
) -> bool {
    match change {
        WhatChanged::WaitsFor { parent } => ticket.depends_on.contains(parent),
        WhatChanged::NoLongerWaitsFor { parent } => !ticket.depends_on.contains(parent),
        WhatChanged::Field { field, after, .. } => {
            let after = after.as_deref().unwrap_or_default();
            match field {
                Field::Title => ticket.title == after,
                Field::Body => ticket.body == after,
                Field::Plan => ticket.plan == after,
                // History writes a priority as "P2 · High".
                Field::Priority => ticket.priority.to_string() == after,
                Field::BaseBranch => {
                    !ticket.base_locked
                        && match repo_bases_named(ticket, after) {
                            // Several repos: each repo History named still on the branch Noyan set there.
                            Some(named) => named.iter().all(|(repo, base)| {
                                ticket
                                    .repos
                                    .iter()
                                    .any(|r| r.repo == *repo && r.base.branch() == base)
                            }),
                            None => ticket.base().branch() == after,
                        }
                }
            }
        }
        WhatChanged::StageChoice {
            stage_id, after, ..
        } => choices
            .and_then(|c| c.stages.iter().find(|s| s.stage_id == *stage_id))
            .is_some_and(|s| !s.locked && s.label() == *after),
    }
}

/// A several-repo ticket's base change as History records it ("frontend: release/2.3, backend: main"): each repo's id,
/// found by its name on `ticket`, and its branch. `None` for a one-repo ticket, or a text that names no repo of it.
fn repo_bases_named(ticket: &Ticket, text: &str) -> Option<Vec<(String, String)>> {
    if ticket.repos.len() < 2 {
        return None;
    }
    let named: Option<Vec<(String, String)>> = text
        .split(", ")
        .map(|part| {
            let (name, branch) = part.split_once(": ")?;
            let repo = ticket.repos.iter().find(|r| r.name == name.trim())?;
            Some((repo.repo.clone(), branch.trim().to_owned()))
        })
        .collect();
    named.filter(|n| !n.is_empty())
}

/// The request Undo sends to take `change` back on `ticket`: the board's own edit, the one the ticket's editor and
/// card make, so History records it as the user's. The wait comes off (or goes back on), the field reads as Noyan
/// found it, the stage gets back the choice it had (its own agent when nobody had chosen, which needs `choices`).
/// `None` when there is nothing to put back (a title Noyan found empty).
pub fn undo_request(
    on: &Ticket,
    change: &WhatChanged,
    choices: Option<&TicketChoices>,
) -> Option<Request> {
    let ticket = &on.key;
    let dep = |parent: &TicketKey| DepParams {
        child: ticket.to_string(),
        parent: parent.to_string(),
    };
    let update = |update: TicketUpdate| {
        Request::TicketUpdate(TicketUpdateParams {
            key: ticket.to_string(),
            update,
        })
    };
    let filled = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    match change {
        WhatChanged::WaitsFor { parent } => Some(Request::DepRemove(dep(parent))),
        WhatChanged::NoLongerWaitsFor { parent } => Some(Request::DepAdd(dep(parent))),
        WhatChanged::Field { field, before, .. } => Some(update(match field {
            Field::Title => TicketUpdate {
                title: Some(filled(before)?),
                ..TicketUpdate::default()
            },
            Field::Body => TicketUpdate {
                body: Some(before.clone().unwrap_or_default()),
                ..TicketUpdate::default()
            },
            Field::Plan => TicketUpdate {
                plan: Some(before.clone().unwrap_or_default()),
                ..TicketUpdate::default()
            },
            Field::Priority => TicketUpdate {
                // "P3 · Normal" → P3.
                priority: Some(
                    filled(before)?
                        .split(" \u{b7} ")
                        .next()?
                        .parse::<Priority>()
                        .ok()?,
                ),
                ..TicketUpdate::default()
            },
            // Several repos: each repo History named back on its own branch (`frontend: develop`).
            Field::BaseBranch => match repo_bases_named(on, &filled(before)?) {
                Some(named) => TicketUpdate {
                    repo_bases: named
                        .into_iter()
                        .map(|(repo, base_branch)| otaq_core::board::tickets::RepoBase {
                            repo,
                            base_branch,
                        })
                        .collect(),
                    ..TicketUpdate::default()
                },
                None => TicketUpdate {
                    base_branch: Some(filled(before)?),
                    ..TicketUpdate::default()
                },
            },
        })),
        WhatChanged::StageChoice {
            stage_id, before, ..
        } => {
            let choice = match before {
                Some(before) => before.clone(),
                None => choices?
                    .stages
                    .iter()
                    .find(|s| s.stage_id == *stage_id)?
                    .usual_label(),
            };
            Some(Request::TicketSetChoice(SetChoiceParams {
                key: ticket.to_string(),
                stage: stage_id.clone(),
                choice,
            }))
        }
    }
}

/// `None` while the agent created and changed nothing. `places` says where each started ticket is.
pub fn created(
    agent: &ProjectAgent,
    c: &CreatedAndChanged,
    edited: &[EditedTicket],
    places: &[Whereabouts],
    window_width: Option<f32>,
) -> Option<Created> {
    if c.created.is_empty() && c.edited.is_empty() {
        return None;
    }
    let in_backlog = |s: Status| s.set() == StatusSet::Backlog;
    let rows: Vec<CreatedRow> = c
        .created
        .iter()
        .map(|t| {
            let waiting = in_backlog(t.status);
            let now = places.iter().find(|w| w.key == t.key).filter(|_| !waiting);
            CreatedRow {
                key: t.key.to_string(),
                title: t.title.clone(),
                place: match now {
                    _ if waiting => String::new(),
                    Some(w) => w.place.clone(),
                    None => String::new(),
                },
                line: now.and_then(|w| w.line.clone()),
                icon: IconName::SquarePlus,
                edited: false,
                change: what_it_was_given(t),
                start: waiting.then_some("Start"),
                delete: t.deletable.then_some("Delete"),
                undo: None,
                undone: None,
            }
        })
        .collect();
    let changed_row = |key: &TicketKey, change: Option<&TicketChange>| {
        let known = edited.iter().find(|t| t.key == *key);
        let undone = change.is_some_and(|c| c.undone);
        let undo = !undone
            && change
                .zip(known)
                .is_some_and(|(c, t)| t.undo.contains(&c.change));
        let change = change.map(|c| {
            if undone {
                what_was_undone(&c.change)
            } else {
                what_changed(&c.change)
            }
        });
        CreatedRow {
            key: key.to_string(),
            title: known.map_or_else(String::new, |t| t.title.clone()),
            // A row that says what changed reads "SHOP-7 · now waits for SHOP-6", without where the ticket is.
            place: match (&change, known) {
                (None, Some(t)) => t.place.clone(),
                _ => String::new(),
            },
            line: None,
            icon: IconName::Pencil,
            edited: true,
            change,
            start: None,
            delete: None,
            undo: undo.then_some("Undo"),
            undone: undone.then_some("Undone"),
        }
    };
    // One row per change; a service from before the changes were sent gives only the tickets.
    let changed: Vec<CreatedRow> = if c.changes.is_empty() {
        c.edited.iter().map(|key| changed_row(key, None)).collect()
    } else {
        c.changes
            .iter()
            .map(|ch| changed_row(&ch.ticket, Some(ch)))
            .collect()
    };
    let all_waiting = c.created.iter().all(|t| in_backlog(t.status));
    Some(Created {
        line: format!(
            "CREATED {} \u{b7} CHANGED {}",
            c.created.len(),
            changed.len()
        ),
        folded: window_width.is_some_and(|w| w < FOLD_BELOW_WIDTH),
        show_on_board: ShowOnBoard {
            label: "Show on board",
            agent: agent.id.clone(),
        },
        title: (!rows.is_empty()).then(|| {
            if all_waiting {
                format!("CREATED {} \u{b7} IN BACKLOG", rows.len())
            } else {
                format!("CREATED {}", rows.len())
            }
        }),
        rows,
        changed_title: (!changed.is_empty()).then(|| format!("CHANGED {}", changed.len())),
        changed,
    })
}

/// The line under the terminal: where typing goes, or how it ended with Resume (the click is the go-ahead, d0018).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelFooter")]
pub struct Footer {
    pub text: &'static str,
    /// "⌘L".
    pub keys: Option<String>,
    pub keys_label: &'static str,
    pub resume: Option<ResumeButton>,
    /// After Resume: "or ⇧⌘L for a new conversation".
    pub resume_note: Option<String>,
}

pub fn footer(agent: &ProjectAgent, keys: &KeyLabels) -> Footer {
    let (text, resume_note) = match agent.state {
        AgentState::Running => ("Typing goes to the agent", None),
        AgentState::Ended => (
            "Ended \u{b7} Resume continues this conversation",
            Some(match keys.label(KeyAction::NewProjectAgent) {
                Some(keys) => format!("or {keys} for a new conversation"),
                None => "or + for a new conversation".to_owned(),
            }),
        ),
        AgentState::EndedByRestart => (
            "Ended by restart \u{b7} Resume continues it",
            Some("continues the same conversation".to_owned()),
        ),
        // The user's Pause (PAU-03, d0112).
        AgentState::Paused => (
            "Paused \u{b7} Resume continues it",
            Some("continues the same conversation".to_owned()),
        ),
    };
    Footer {
        text,
        keys: keys.label(KeyAction::FocusAgentPanel),
        keys_label: "focus",
        resume: agent_page::resume_button(agent),
        resume_note,
    }
}

/// The shown agent: its line, Created and changed, its terminal and the footer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "AgentPanelAgent")]
pub struct Running {
    pub line: AgentLine,
    pub created: Option<Created>,
    /// The session its terminal attaches to (`terminal.attach`); none when it is gone.
    pub session: Option<String>,
    /// It ended: the terminal keeps its scrollback, read-only.
    pub ended: bool,
    pub footer: Footer,
    /// Its tool isn't available or is at its limit: the amber (or neutral) notice above the terminal.
    pub notice: Option<Callout>,
    /// Its open question (`otaq ask human`, d0119), answered above the terminal (OTQ-9).
    pub question: Option<crate::view_models::agent_question::AgentQuestion>,
}

/// One row of the switcher: a conversation of the project, with its state, and Resume on one that ended.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "AgentPanelSwitcherRow")]
pub struct SwitcherRow {
    pub id: String,
    pub name: String,
    pub unnamed: bool,
    pub pill: crate::view_models::status::PillView,
    /// Hidden while one tool is connected.
    pub avatar: Option<ToolAvatarView>,
    pub selected: bool,
    /// "Resume" on an ended conversation: `agent_panel.resume` continues it (the click is the go-ahead) and the
    /// panel shows it.
    pub resume: Option<&'static str>,
}

/// The switcher (`h038v`, `b8kIUd`): the project's open conversations, newest first, then the recently ended ones
/// (each with Resume, so any conversation continues from here), then the empty agent panel.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "AgentPanelSwitcher")]
pub struct Switcher {
    pub rows: Vec<SwitcherRow>,
    /// "RECENTLY ENDED", over `recent`; hidden with none.
    pub recent_title: &'static str,
    pub recent: Vec<SwitcherRow>,
    pub new_label: &'static str,
    pub new_keys: Option<String>,
}

fn switcher_row(a: &ProjectAgent, shown: Option<&str>, tools: &Tools) -> SwitcherRow {
    SwitcherRow {
        id: a.id.clone(),
        name: a.name.clone(),
        unnamed: a.name_source.is_none(),
        pill: agent_page::state_pill(a),
        avatar: avatar(tools, a.tool, a.model.as_deref()),
        selected: shown == Some(a.id.as_str()),
        resume: agent_page::resume_button(a).map(|r| r.label),
    }
}

/// Newest first; closed conversations are under Recently ended (`recent`, as the service lists them). Each
/// conversation is listed once: one ended but not closed (ended by a restart) is still open, so it stays in the top
/// list and is left out of Recently ended here (the empty panel's Recently ended keeps the service's whole list).
pub fn switcher(
    agents: &[ProjectAgent],
    recent: &[ProjectAgent],
    shown: Option<&str>,
    keys: &KeyLabels,
    tools: &Tools,
) -> Switcher {
    let mut newest: Vec<&ProjectAgent> = agents.iter().collect();
    newest.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    Switcher {
        rows: newest
            .into_iter()
            .map(|a| switcher_row(a, shown, tools))
            .collect(),
        recent_title: "RECENTLY ENDED",
        recent: recent
            .iter()
            .filter(|r| !agents.iter().any(|a| a.id == r.id))
            .map(|a| switcher_row(a, None, tools))
            .collect(),
        new_label: TITLE,
        new_keys: keys.label(KeyAction::NewProjectAgent),
    }
}

/// The … menu (`Ir8TU`): Rename · End agent (asks first mid-turn) · Close ended agents (disabled with none) ·
/// Recently ended….
pub fn menu(shown: Option<&ProjectAgent>, agents: &[ProjectAgent]) -> Vec<MenuItem> {
    let any_ended = agents.iter().any(|a| a.state != AgentState::Running);
    vec![
        MenuItem::new(RENAME, "Rename")
            .icon(IconName::Pencil)
            .disabled(shown.is_none()),
        MenuItem::new(END, "End agent")
            .icon(IconName::CircleStop)
            .hint("asks first if mid-turn")
            .disabled(!shown.is_some_and(|a| a.state == AgentState::Running)),
        MenuItem::new(CLOSE_ENDED, "Close ended agents")
            .icon(IconName::X)
            .hint("ended agents only")
            .disabled(!any_ended),
        MenuItem::new(RECENT, "Recently ended\u{2026}")
            .icon(IconName::History)
            .separated(),
    ]
}

/// Where a project's agent panel opens when the page has no choice for it yet: its newest running agent, else the empty
/// agent panel.
pub fn opens_on(agents: &[ProjectAgent]) -> Option<String> {
    agents
        .iter()
        .filter(|a| a.state == AgentState::Running)
        .max_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)))
        .map(|a| a.id.clone())
}

/// Everything `agent_panel.view` answers. `AgentPanelView` on the page.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "AgentPanelView")]
pub struct AgentPanelView {
    /// The agent shown; `None` for the empty agent panel (also when the asked one was closed).
    pub agent: Option<String>,
    pub opens_on: Option<String>,
    pub header: Header,
    /// The empty agent panel, when no agent is shown.
    pub empty: Option<Empty>,
    /// The shown agent.
    pub running: Option<Running>,
    pub switcher: Switcher,
    pub menu: Vec<MenuItem>,
    /// Recently ended (the history icon, the … menu, and the empty agent panel's list), each with Resume.
    pub recent: Recent,
}

/// What [`view`] reads.
pub struct Facts<'a> {
    pub agents: &'a ProjectAgentList,
    /// The agent the page shows, if any.
    pub shown: Option<&'a str>,
    /// The shown agent's Created and changed, and the tickets it edited.
    pub created: Option<&'a CreatedAndChanged>,
    pub edited: &'a [EditedTicket],
    /// Where its started created tickets are ([`whereabouts`]).
    pub whereabouts: &'a [Whereabouts],
    pub project_name: &'a str,
    /// "Noyan starts on" (the app setting, `noyan.starts_on`), which the empty agent panel's first message starts
    /// unless the conversation picks another; `None` while it isn't known (the default model).
    pub new_agent: Option<&'a NoyanStartsOn>,
    pub window_width: Option<f32>,
    pub now_ms: i64,
    /// The user's keys, for the buttons' and the footer's keys (KEY-08).
    pub keys: KeyLabels,
    /// The agent tools (several: the tool in the lines, avatars; their problems: the notices).
    pub tools: &'a Tools,
    /// The model and effort picked for this conversation in the empty agent panel, instead of "Noyan starts on".
    pub start_on: Option<&'a NoyanStartsOn>,
    /// The model-and-effort pairs the projects' flows use, for the header's menu "For this conversation".
    pub uses: &'a [model_effort::Use],
    /// The project's key.
    pub project: &'a str,
}

pub fn view(f: &Facts) -> AgentPanelView {
    let open = &f.agents.open;
    let shown = f.shown.and_then(|id| open.iter().find(|a| a.id == id));
    let header = Header {
        icon: IconName::Bot,
        label: LABEL,
        title: shown.map_or_else(|| TITLE.to_owned(), |a| a.name.clone()),
        unnamed: shown.is_some_and(|a| a.name_source.is_none()),
        // Any conversation to continue: an open one, or one recently ended.
        switcher: !open.is_empty() || !f.agents.recent.is_empty(),
        pill: shown.map(agent_page::state_pill),
        model: match shown {
            Some(a) => started_model(a, f.tools),
            None => new_model(f.start_on, f.new_agent, f.uses, f.tools),
        },
        recent: Button {
            icon: IconName::History,
            label: "Recently ended",
            keys: None,
        },
        new: Button {
            icon: IconName::Plus,
            label: TITLE,
            keys: f.keys.label(KeyAction::NewProjectAgent),
        },
        more: Button {
            icon: IconName::Ellipsis,
            label: "More",
            keys: None,
        },
        expand: Button {
            icon: IconName::Maximize2,
            label: EXPAND,
            keys: None,
        },
        collapse: Button {
            icon: IconName::Minimize2,
            label: COLLAPSE,
            keys: f.keys.label(KeyAction::CloseSheet),
        },
        close: Button {
            icon: IconName::PanelLeftClose,
            label: "Close",
            keys: f.keys.label(KeyAction::FocusAgentPanel),
        },
    };
    let running = shown.map(|a| Running {
        notice: tool_problems::agent_notice(a.tool, f.tools),
        line: AgentLine {
            avatar: avatar(f.tools, a.tool, a.model.as_deref()),
            agent: ran_on(a, f.tools),
            note: format!("\u{b7} {}", tokens_label(a.tokens.shown())),
            rename: Some("Rename"),
            reads: NEVER_EDITS,
        },
        created: f
            .created
            .and_then(|c| created(a, c, f.edited, f.whereabouts, f.window_width)),
        session: a.session.as_ref().map(|s| s.id.clone()),
        ended: a.state != AgentState::Running,
        footer: footer(a, &f.keys),
        question: crate::view_models::agent_question::of_agent(a),
    });
    AgentPanelView {
        agent: shown.map(|a| a.id.clone()),
        opens_on: opens_on(open),
        header,
        empty: shown.is_none().then(|| empty_of(f)),
        running,
        switcher: switcher(
            open,
            &f.agents.recent,
            shown.map(|a| a.id.as_str()),
            &f.keys,
            f.tools,
        ),
        menu: menu(shown, open),
        recent: agent_page::recent(&f.agents.recent, f.project_name, f.now_ms),
    }
}

/// The empty agent panel of `f`: on the model picked for this conversation, else on "Noyan starts on" with a held
/// first message's notice.
fn empty_of(f: &Facts) -> Empty {
    let usual = f.new_agent.cloned().unwrap_or_default();
    if let Some(on) = f.start_on.filter(|on| **on != usual) {
        return empty(f.project_name, Some(on), f.tools);
    }
    let notice = f
        .agents
        .holds
        .iter()
        .find(|h| h.role == otaq_core::agents::SessionRole::ProjectAgent)
        .map(|hold| tool_problems::first_message_notice(hold, f.tools));
    Empty {
        notice,
        ..empty(f.project_name, f.new_agent, f.tools)
    }
}

/// One agent panel state in the gallery: its name and what `agent_panel.view` answers there.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "AgentPanelGalleryState")]
pub struct GalleryState {
    pub name: &'static str,
    pub view: AgentPanelView,
}

/// The gallery's agent panel section (T-0330, T-0342; *18 → Row · Pane: empty, hidden, tool problems, menu (0087)*, *Row ·
/// More pane states (0086 · V)*, *Row · Switching agents, attention (0086 · V)*): the empty agent panel on the starter
/// entry and on a project's own Project agent (Strong), a running agent on Strong, one waiting, one ended, one ended
/// by restart, at the 1440 class; the switcher and the … menu are the running view's.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "AgentPanelGallery")]
pub struct Gallery {
    pub states: Vec<GalleryState>,
}

pub fn gallery() -> Gallery {
    use otaq_core::project_agents::{NameSource, TicketChange};

    const NOW: i64 = 1_791_600_000_000;
    let agent = |id: &str, name: &str, at: i64| ProjectAgent {
        id: id.into(),
        project: "NOTE".into(),
        name: name.into(),
        name_source: Some(NameSource::Agent),
        state: AgentState::Running,
        tool: Tool::ALL[0],
        tool_session_id: None,
        model: None,
        got_request: true,
        mid_turn: true,
        limit_stopped: false,
        created_at: at,
        ended_at: None,
        closed: false,
        question: None,
        needs_you: None,
        focused: false,
        tokens: otaq_core::usage::Tokens {
            input: 44_000,
            output: 8_000,
            ..Default::default()
        },
        session: None,
        turn_ended_at: None,
    };
    let mut working = agent("a1", "Search slowness", 3);
    working.session = Some(session_on("Strong"));
    let mut asks = agent("a2", "Import GitHub issues", 2);
    asks.needs_you = Some("permission: npm run bench".into());
    let mut idle = agent("a3", "Sync conflicts", 1);
    idle.mid_turn = false;
    let mut ended = agent("a4", "Footer audit", 0);
    ended.state = AgentState::Ended;
    ended.mid_turn = false;
    ended.ended_at = Some(NOW - 3_600_000);
    let mut restarted = agent("a5", "Order history", 0);
    restarted.state = AgentState::EndedByRestart;
    restarted.ended_at = Some(NOW - 86_400_000);
    let mut gone = agent("a6", "Tag cleanup", 0);
    gone.state = AgentState::Ended;
    gone.ended_at = Some(NOW - 2 * 86_400_000);
    let agents = ProjectAgentList {
        open: vec![working, asks, idle, ended, restarted],
        recent: vec![gone],
        holds: Vec::new(),
    };
    let changed = CreatedAndChanged {
        created: vec![
            CreatedTicket {
                key: "NOTE-11".parse().expect("a key"),
                title: "Slow search query".into(),
                status: Status::Queued,
                deletable: false,
                waits_for: Vec::new(),
            },
            CreatedTicket {
                key: "NOTE-12".parse().expect("a key"),
                title: "Cache note previews".into(),
                status: Status::Backlog,
                deletable: true,
                waits_for: Vec::new(),
            },
        ],
        edited: vec!["NOTE-5".parse().expect("a key")],
        changes: vec![TicketChange {
            ticket: "NOTE-5".parse().expect("a key"),
            change: WhatChanged::WaitsFor {
                parent: "NOTE-4".parse().expect("a key"),
            },
            at: NOW,
            undone: false,
        }],
        dependencies: 1,
        summary: String::new(),
    };
    let edited = [EditedTicket {
        key: "NOTE-5".parse().expect("a key"),
        title: "Sync conflicts".into(),
        place: "Backlog".into(),
        undo: vec![WhatChanged::WaitsFor {
            parent: "NOTE-4".parse().expect("a key"),
        }],
    }];
    // NOTE-11 was started from the panel and waits at the top of Dev.
    let places = [Whereabouts {
        key: "NOTE-11".parse().expect("a key"),
        place: "Dev".into(),
        line: Some("Waits for a free agent \u{b7} next in line".into()),
    }];
    let strong = sample_agent("Strong", Some("opus"));
    let one = Tools::one(None);
    let state = |name: &'static str, shown: Option<&str>, width: f32| GalleryState {
        name,
        view: view(&Facts {
            agents: &agents,
            shown,
            created: shown.is_some().then_some(&changed),
            edited: &edited,
            whereabouts: &places,
            project_name: "pocket-notes",
            new_agent: None,
            window_width: Some(width),
            now_ms: NOW,
            keys: KeyLabels::base(Platform::Mac),
            tools: &one,
            start_on: None,
            uses: &[],
            project: "NOTE",
        }),
    };
    Gallery {
        states: vec![
            state("Empty · Ask Noyan", None, 1440.),
            GalleryState {
                name: "Empty · Strong answers as Noyan",
                view: view(&Facts {
                    agents: &agents,
                    shown: None,
                    created: None,
                    edited: &edited,
                    whereabouts: &[],
                    project_name: "pocket-notes",
                    new_agent: Some(&strong),
                    window_width: Some(1440.),
                    now_ms: NOW,
                    keys: KeyLabels::base(Platform::Mac),
                    tools: &one,
                    start_on: None,
                    uses: &[],
                    project: "NOTE",
                }),
            },
            state(
                "Running · Created and changed open (1440)",
                Some("a1"),
                1440.,
            ),
            state("Running · folded to one line (1280)", Some("a1"), 1280.),
            state("Waiting for you", Some("a2"), 1440.),
            state("Ended", Some("a4"), 1440.),
            state("Ended by restart", Some("a5"), 1440.),
        ]
        .into_iter()
        .chain(several_tools_states(NOW))
        .collect(),
    }
}

/// The gallery's M23 agent panel states (18 `VDJkG`): Standard · Codex on the empty agent panel, its tool logged out and at its
/// limit, and a first message held for Model unavailable.
fn several_tools_states(now: i64) -> Vec<GalleryState> {
    use otaq_core::agents::{HoldReason, SessionRole as Role};
    use tool_problems::fixtures::{self as tf, CODEX};

    let standard = NoyanStartsOn {
        model: Some(CODEX.as_str().to_owned()),
        effort: None,
    };
    let mut checkout = otaq_core::project_agents::ProjectAgent {
        tool: CODEX,
        session: Some(session_on("Standard")),
        ..gallery_agent("c1", "Checkout slowness")
    };
    checkout.session.as_mut().expect("a session").tool = Some(CODEX);
    let agents = ProjectAgentList {
        open: vec![checkout],
        recent: Vec::new(),
        holds: Vec::new(),
    };
    let mut held = ProjectAgentList::default();
    let mut hold = tf::hold(
        Role::ProjectAgent,
        HoldReason::ModelUnavailable,
        CODEX,
        "standard",
        Some("gpt-5.4"),
    );
    hold.ticket_id = None;
    hold.project_id = Some("p".into());
    held.holds = vec![hold];
    let several = tf::several();
    let logged_out = tf::codex_logged_out();
    let limit = tf::at_limit(CODEX, None);
    let state = |name: &'static str,
                 agents: &ProjectAgentList,
                 shown: Option<&str>,
                 tools: &Tools| GalleryState {
        name,
        view: view(&Facts {
            agents,
            shown,
            created: None,
            edited: &[],
            whereabouts: &[],
            project_name: "shop-web",
            new_agent: Some(&standard),
            window_width: Some(1440.),
            now_ms: now,
            keys: KeyLabels::base(Platform::Mac),
            tools,
            start_on: None,
            uses: &[],
            project: "SHOP",
        }),
    };
    vec![
        state(
            "Several tools \u{b7} empty, Standard \u{b7} Codex",
            &held_none(),
            None,
            &several,
        ),
        state(
            "Several tools \u{b7} its tool isn't available",
            &agents,
            Some("c1"),
            &logged_out,
        ),
        state(
            "Several tools \u{b7} its tool is at its limit",
            &agents,
            Some("c1"),
            &limit,
        ),
        state(
            "Several tools \u{b7} first message held: Model unavailable",
            &held,
            None,
            &several,
        ),
    ]
}

fn held_none() -> ProjectAgentList {
    ProjectAgentList::default()
}

/// A running Project agent for the gallery.
fn gallery_agent(id: &str, name: &str) -> ProjectAgent {
    ProjectAgent {
        id: id.into(),
        project: "SHOP".into(),
        name: name.into(),
        name_source: Some(otaq_core::project_agents::NameSource::Agent),
        state: AgentState::Running,
        tool: Tool::ALL[0],
        tool_session_id: None,
        model: None,
        got_request: true,
        mid_turn: false,
        limit_stopped: false,
        created_at: 0,
        ended_at: None,
        closed: false,
        question: None,
        needs_you: None,
        focused: false,
        tokens: otaq_core::usage::Tokens {
            input: 44_000,
            output: 8_000,
            ..Default::default()
        },
        session: None,
        turn_ended_at: None,
    }
}

/// "Noyan starts on" the first tool with `model`, for the gallery and tests (`name` says which, for the reader).
fn sample_agent(_name: &str, model: Option<&str>) -> NoyanStartsOn {
    NoyanStartsOn {
        model: Some(match model {
            Some(model) => format!("{}:{model}", Tool::ALL[0].as_str()),
            None => Tool::ALL[0].as_str().to_owned(),
        }),
        effort: None,
    }
}

/// A Project agent's session started on the named agent `name`, for the gallery and tests.
pub(crate) fn session_on(name: &str) -> otaq_core::session::SessionInfo {
    otaq_core::session::SessionInfo {
        id: "s1".into(),
        kind: otaq_core::session::SessionKind::ProjectAgent,
        project: "NOTE".into(),
        ticket: None,
        state: otaq_core::session::SessionState::Running,
        started_at: 0,
        ended_at: None,
        end_reason: None,
        tool: Some(Tool::ALL[0]),
        tool_session_id: None,
        model: None,
        agent: Some(otaq_core::session::SessionAgent {
            runs_for: otaq_core::agents::About::Noyan.scope(),
            name: name.to_owned(),
        }),
        model_ran: None,
        tuq_version: None,
        effort: None,
        size: None,
    }
}

#[cfg(test)]
mod tests {
    use otaq_core::project_agents::{CreatedTicket, NameSource, TicketChange};

    use super::*;
    use crate::theme::Palette;

    fn agent(id: &str, name: &str, created_at: i64) -> ProjectAgent {
        ProjectAgent {
            id: id.into(),
            project: "NOTE".into(),
            name: name.into(),
            name_source: Some(NameSource::Agent),
            state: AgentState::Running,
            tool: Tool::ALL[0],
            tool_session_id: Some("s".into()),
            model: None,
            got_request: true,
            mid_turn: true,
            limit_stopped: false,
            created_at,
            ended_at: None,
            closed: false,
            question: None,
            needs_you: None,
            focused: false,
            tokens: otaq_core::usage::Tokens {
                input: 44_000,
                output: 8_000,
                ..Default::default()
            },
            session: None,
            turn_ended_at: None,
        }
    }

    fn list(open: Vec<ProjectAgent>) -> ProjectAgentList {
        ProjectAgentList {
            open,
            recent: Vec::new(),
            holds: Vec::new(),
        }
    }

    fn changed() -> CreatedAndChanged {
        CreatedAndChanged {
            created: vec![
                CreatedTicket {
                    key: "NOTE-11".parse().unwrap(),
                    title: "Slow search query".into(),
                    status: Status::Queued,
                    deletable: false,
                    waits_for: Vec::new(),
                },
                CreatedTicket {
                    key: "NOTE-12".parse().unwrap(),
                    title: "Cache note previews".into(),
                    status: Status::Backlog,
                    deletable: true,
                    waits_for: Vec::new(),
                },
            ],
            edited: vec!["NOTE-5".parse().unwrap()],
            changes: vec![waits("NOTE-5", "NOTE-4")],
            dependencies: 1,
            summary: String::new(),
        }
    }

    fn edited() -> Vec<EditedTicket> {
        vec![EditedTicket {
            key: "NOTE-5".parse().unwrap(),
            title: "Sync conflicts".into(),
            place: "Backlog".into(),
            undo: Vec::new(),
        }]
    }

    fn view_of(agents: &ProjectAgentList, shown: Option<&str>) -> AgentPanelView {
        view(&facts(agents, shown))
    }

    #[test]
    fn the_empty_agent_panel_says_what_it_will_start() {
        let v = view_of(&list(Vec::new()), None);
        assert_eq!(v.agent, None);
        assert_eq!(v.opens_on, None);
        assert_eq!((v.header.title.as_str(), v.header.pill), (TITLE, None));
        assert!(!v.header.switcher, "nothing to switch to");
        assert!(v.running.is_none());
        let e = v.empty.unwrap();
        assert_eq!(e.line.agent, "Claude Code");
        assert_eq!(e.line.note, "\u{b7} starts when you send");
        assert_eq!(e.line.avatar, None, "one tool: avatars hidden");
        assert_eq!(e.line.rename, None);
        assert_eq!(e.title, "Ask Noyan");
        assert_eq!(
            e.text,
            "It reads and runs code in pocket-notes but never edits it. It writes tickets to Backlog, proposing two \
             or more first, and you start them. Nothing runs and no tokens are used until you send."
        );
        let examples: Vec<(&str, &str)> = e.examples.iter().map(|x| (x.label, x.fill)).collect();
        assert_eq!(
            examples,
            [
                (
                    "Turn this into tickets: \u{2026}",
                    "Turn this into tickets: "
                ),
                ("Write a ticket for \u{2026}", "Write a ticket for "),
                ("Write a bug ticket: \u{2026}", "Write a bug ticket: ")
            ],
            "a click fills the box, leaving the \u{2026} to the user; Noyan only writes tickets, so each asks for some"
        );
        assert_eq!(
            e.placeholder,
            "Ask about pocket-notes, or describe work\u{2026}"
        );
        assert_eq!(e.hint, "Enter starts Claude Code");
        assert_eq!(e.recent_title, "RECENTLY ENDED");
        assert_eq!(
            empty("notes-api", None, &Tools::one(None)).examples,
            e.examples,
            "the same for every project"
        );
    }

    #[test]
    fn the_empty_agent_panel_names_the_project_agents_named_agent() {
        // A fresh install: the starter entry, named after its tool, and no tool part.
        let starter = sample_agent("Claude Code", None);
        let e = empty("shop-web", Some(&starter), &Tools::one(None));
        assert_eq!(
            (e.line.agent.as_str(), e.line.note.as_str()),
            ("Claude Code", "\u{b7} starts when you send")
        );
        assert_eq!(e.hint, "Enter starts Claude Code");
        // "Noyan starts on" Claude Code · opus: the line names the tool.
        let strong = sample_agent("Strong", Some("opus"));
        let agents = list(Vec::new());
        let v = view(&Facts {
            new_agent: Some(&strong),
            ..facts(&agents, None)
        });
        let e = v.empty.unwrap();
        assert_eq!(
            (e.line.agent.as_str(), e.line.note.as_str()),
            ("Claude Code", "\u{b7} starts when you send")
        );
        assert_eq!(e.line.avatar, None, "one tool: no avatar");
        assert_eq!(e.hint, "Enter starts Claude Code");
        assert_eq!(
            agent_name("Strong", Tool::ALL[0], &Tools::one(None)),
            "Strong",
            "one tool: no tool part"
        );
    }

    #[test]
    fn recently_ended_rows_offer_resume() {
        let now = 1_791_600_000_000;
        let mut a = agent("a1", "Search slowness", 1);
        a.state = AgentState::Ended;
        a.ended_at = Some(now - 86_400_000);
        let mut agents = list(Vec::new());
        agents.recent = vec![a];
        let v = view(&Facts {
            now_ms: now,
            ..facts(&agents, None)
        });
        let row = &v.recent.rows[0];
        assert_eq!(
            (row.name.as_str(), row.ended.as_str(), row.resume),
            ("Search slowness", "yesterday", "Resume")
        );
        assert_eq!(row.when, "yesterday \u{b7} ended normally");
        assert!(
            v.empty.is_some(),
            "Recently ended doesn't make an agent shown"
        );
    }

    fn facts<'a>(agents: &'a ProjectAgentList, shown: Option<&'a str>) -> Facts<'a> {
        Facts {
            agents,
            shown,
            created: None,
            edited: &[],
            whereabouts: &[],
            project_name: "pocket-notes",
            new_agent: None,
            window_width: Some(1440.),
            now_ms: 0,
            keys: KeyLabels::base(Platform::Mac),
            tools: one_tool(),
            start_on: None,
            uses: &[],
            project: "NOTE",
        }
    }

    fn one_tool() -> &'static Tools {
        static ONE: std::sync::OnceLock<Tools> = std::sync::OnceLock::new();
        ONE.get_or_init(|| Tools::one(None))
    }

    #[test]
    fn the_running_header_follows_each_state() {
        let mut a = agent("a1", "Search slowness", 1);
        let pill = |a: &ProjectAgent| {
            let agents = list(vec![a.clone()]);
            let v = view_of(&agents, Some("a1"));
            let p = v.header.pill.unwrap();
            (p.label, p.palette, p.icon)
        };
        assert_eq!(
            pill(&a),
            ("Working".to_owned(), Palette::Working, IconName::Activity)
        );
        a.needs_you = Some("Bash(npm test)".into());
        assert_eq!(
            pill(&a),
            ("Waiting for you".to_owned(), Palette::Attn, IconName::Hand),
            "a permission prompt is turquoise"
        );
        a.needs_you = None;
        a.question = Some(otaq_core::board::questions::HumanQuestion {
            id: "q1".into(),
            text: "Import closed issues too?".into(),
            options: Vec::new(),
            recommended: Vec::new(),
            multiple: false,
            notes: Vec::new(),
            asked_at: 0,
            send_back: None,
        });
        assert_eq!(
            pill(&a),
            (
                "Waiting for you".to_owned(),
                Palette::Attn,
                IconName::MessageCircleQuestionMark
            ),
            "a question is turquoise"
        );
        a.question = None;
        a.mid_turn = false;
        assert_eq!(
            pill(&a),
            ("Idle".to_owned(), Palette::Queued, IconName::CirclePause),
            "idle isn't needs-you: never turquoise"
        );
        a.state = AgentState::Ended;
        assert_eq!(
            pill(&a),
            ("Ended".to_owned(), Palette::Queued, IconName::CircleStop)
        );
        a.state = AgentState::EndedByRestart;
        assert_eq!(
            pill(&a),
            (
                "Ended by restart".to_owned(),
                Palette::Queued,
                IconName::CircleStop
            )
        );

        let agents = list(vec![agent("a1", "Search slowness", 1)]);
        let v = view_of(&agents, Some("a1"));
        assert_eq!(v.agent.as_deref(), Some("a1"));
        assert!(v.empty.is_none());
        assert_eq!(
            (v.header.title.as_str(), v.header.unnamed, v.header.switcher),
            ("Search slowness", false, true)
        );
        assert_eq!(
            (v.header.new.label, v.header.new.keys.as_deref()),
            ("New conversation", Some("\u{21e7}\u{2318}L"))
        );
        assert_eq!(
            (
                v.header.label,
                v.header.close.icon,
                v.header.close.label,
                v.header.close.keys.as_deref()
            ),
            (
                "Noyan",
                IconName::PanelLeftClose,
                "Close",
                Some("\u{2318}L")
            )
        );
        assert_eq!(
            (v.header.recent.icon, v.header.more.icon),
            (IconName::History, IconName::Ellipsis)
        );
        // T-0502: Expand, and the way back with Esc.
        assert_eq!(
            (
                v.header.expand.icon,
                v.header.expand.label,
                v.header.expand.keys
            ),
            (IconName::Maximize2, "Expand", None)
        );
        assert_eq!(
            (
                v.header.collapse.icon,
                v.header.collapse.label,
                v.header.collapse.keys.as_deref()
            ),
            (IconName::Minimize2, "Collapse", Some("Esc"))
        );
    }

    #[test]
    fn the_agent_line_has_the_sessions_named_agent_and_tokens() {
        let mut a = agent("a1", "Search slowness", 1);
        a.session = Some(session_on("Strong"));
        let agents = list(vec![a.clone()]);
        let strong = sample_agent("Light", Some("haiku"));
        let line = view(&Facts {
            // What the role resolves to now doesn't change a running agent's line.
            new_agent: Some(&strong),
            ..facts(&agents, Some("a1"))
        })
        .running
        .unwrap()
        .line;
        assert_eq!(
            (line.agent.as_str(), line.note.as_str(), line.rename),
            ("Strong", "\u{b7} 52k", Some("Rename"))
        );
        assert_eq!(line.avatar, None);
        // The starter entry.
        a.session = Some(session_on("Claude Code"));
        let agents = list(vec![a.clone()]);
        let line = view_of(&agents, Some("a1")).running.unwrap().line;
        assert_eq!(
            (line.agent.as_str(), line.note.as_str()),
            ("Claude Code", "\u{b7} 52k")
        );
        // A session that saved no named agent: the tool's name.
        a.session = None;
        let agents = list(vec![a]);
        let line = view_of(&agents, Some("a1")).running.unwrap().line;
        assert_eq!(line.agent, "Claude Code");
    }

    #[test]
    fn the_footer_says_where_typing_goes_or_how_it_ended() {
        let mut a = agent("a1", "Search slowness", 1);
        let f = footer(&a, &KeyLabels::base(Platform::Mac));
        assert_eq!(
            (f.text, f.keys.as_deref(), f.keys_label, f.resume),
            ("Typing goes to the agent", Some("\u{2318}L"), "focus", None)
        );
        a.state = AgentState::Ended;
        let f = footer(&a, &KeyLabels::base(Platform::Mac));
        assert_eq!(f.text, "Ended \u{b7} Resume continues this conversation");
        assert_eq!(
            (
                f.resume.map(|r| (r.label, r.primary)),
                f.resume_note.as_deref()
            ),
            (
                Some(("Resume", false)),
                Some("or \u{21e7}\u{2318}L for a new conversation")
            )
        );
        a.state = AgentState::EndedByRestart;
        let f = footer(&a, &KeyLabels::base(Platform::Mac));
        assert_eq!(f.text, "Ended by restart \u{b7} Resume continues it");
        assert_eq!(f.resume.map(|r| r.primary), Some(true));
        assert_eq!(
            f.resume_note.as_deref(),
            Some("continues the same conversation")
        );
        let agents = list(vec![a]);
        assert!(view_of(&agents, Some("a1")).running.unwrap().ended);
    }

    /// KEY-08: the panel's new and close buttons, switcher and footer show the user's keys (⌘L, ⇧⌘L by default), a
    /// recorded key, and none once removed.
    #[test]
    fn the_agent_panel_shows_the_users_keys() {
        use crate::key_labels::fixtures;
        let mut a = agent("a1", "Search slowness", 1);
        let custom = fixtures::replaced("focus_agent_panel", None, 0, "⌥L");
        assert_eq!(footer(&a, &custom).keys.as_deref(), Some("⌥L"));
        let removed = fixtures::removed("focus_agent_panel", None, 0);
        assert_eq!(footer(&a, &removed).keys, None);
        assert_eq!(
            footer(&a, &fixtures::letters_off()).keys.as_deref(),
            Some("\u{2318}L")
        );
        a.state = AgentState::Ended;
        let no_new = fixtures::removed("new_project_agent", None, 0);
        assert_eq!(
            footer(&a, &no_new).resume_note.as_deref(),
            Some("or + for a new conversation")
        );
        let agents = list(vec![agent("a1", "Search slowness", 1)]);
        let v = view(&Facts {
            keys: no_new,
            ..facts(&agents, Some("a1"))
        });
        assert_eq!((v.header.new.keys, v.switcher.new_keys), (None, None));
        let v = view(&Facts {
            keys: fixtures::replaced("focus_agent_panel", None, 0, "⌥L"),
            ..facts(&agents, None)
        });
        assert_eq!(v.header.close.keys.as_deref(), Some("⌥L"));
        let v = view(&Facts {
            keys: fixtures::removed("focus_agent_panel", None, 0),
            ..facts(&agents, None)
        });
        assert_eq!(v.header.close.keys, None);
    }

    type RowParts<'r> = (
        &'r str,
        &'r str,
        &'r str,
        Option<&'static str>,
        Option<&'static str>,
    );

    /// A row's key, title, place, Start and Delete.
    fn row_parts(rows: &[CreatedRow]) -> Vec<RowParts<'_>> {
        rows.iter()
            .map(|r| {
                (
                    r.key.as_str(),
                    r.title.as_str(),
                    r.place.as_str(),
                    r.start,
                    r.delete,
                )
            })
            .collect()
    }

    /// Created tickets in Backlog have Start (only the user starts a ticket); once started, a row says where the
    /// ticket is and what its card says there.
    #[test]
    fn a_created_row_has_start_until_it_starts_then_says_where_it_is() {
        let a = agent("a1", "Search slowness", 1);
        let mut c = changed();
        c.created[0].status = Status::Backlog;
        c.edited.clear();
        c.changes.clear();
        let all = created(&a, &c, &[], &[], None).unwrap();
        assert_eq!(all.title.as_deref(), Some("CREATED 2 \u{b7} IN BACKLOG"));
        assert!(all.rows.iter().all(|r| r.start == Some("Start")));
        assert_eq!((all.changed_title, all.changed), (None, Vec::new()));
        c.created[0].status = Status::Queued;
        let places = [Whereabouts {
            key: "NOTE-11".parse().unwrap(),
            place: "Build".into(),
            line: Some("Waits for NOTE-3 to merge".into()),
        }];
        let row = &created(&a, &c, &[], &places, None).unwrap().rows[0];
        assert_eq!(
            (row.place.as_str(), row.line.as_deref(), row.start),
            ("Build", Some("Waits for NOTE-3 to merge"), None)
        );
    }

    /// The row's words are the board card's: its column's title and its status line.
    #[test]
    fn whereabouts_follow_the_boards_card() {
        use otaq_core::domain::Place;
        let flow = otaq_core::flow::default_flow();
        let first = flow.first_agent_stage().unwrap().id.clone();
        let ticket = crate::view_models::card_fixtures::ticket;
        let mut parent = ticket("NOTE-3", "Parent", Status::Working);
        parent.place = Place::InStage(first.clone());
        let mut waits = ticket("NOTE-11", "Child", Status::Queued);
        waits.place = Place::InStage(first);
        waits.depends_on = vec!["NOTE-3".parse().unwrap()];
        let tickets = [parent, waits];
        let input = crate::view_models::list_view::samples::input(&flow, &tickets);
        let w = whereabouts(
            &input,
            &["NOTE-11".parse().unwrap(), "NOTE-99".parse().unwrap()],
        );
        assert_eq!(w.len(), 1, "a ticket that is gone is left out");
        assert_eq!(w[0].place, "Dev");
        assert_eq!(w[0].line.as_deref(), Some("Waits for NOTE-3 to merge"));
    }

    #[test]
    fn created_and_changed_folds_at_the_1280_class() {
        let a = agent("a1", "Search slowness", 1);
        // The board says where the started one is.
        let places = [Whereabouts {
            key: "NOTE-11".parse().unwrap(),
            place: "Dev".into(),
            line: None,
        }];
        let c = created(&a, &changed(), &edited(), &places, Some(1280.)).unwrap();
        assert_eq!(c.line, "CREATED 2 \u{b7} CHANGED 1");
        assert!(c.folded);
        assert!(
            created(&a, &changed(), &edited(), &[], Some(1359.))
                .unwrap()
                .folded
        );
        assert!(
            !created(&a, &changed(), &edited(), &[], Some(1360.))
                .unwrap()
                .folded
        );
        assert!(
            !created(&a, &changed(), &edited(), &[], Some(1920.))
                .unwrap()
                .folded
        );
        assert_eq!(
            row_parts(&c.rows),
            [
                ("NOTE-11", "Slow search query", "Dev", None, None),
                (
                    "NOTE-12",
                    "Cache note previews",
                    "",
                    Some("Start"),
                    Some("Delete")
                ),
            ],
            "only the one in Backlog has Start: Noyan never starts a ticket"
        );
        assert_eq!(c.title.as_deref(), Some("CREATED 2"), "one has started");
        assert_eq!(c.changed_title.as_deref(), Some("CHANGED 1"));
        assert_eq!(
            row_parts(&c.changed),
            [("NOTE-5", "Sync conflicts", "", None, None)]
        );
        assert_eq!(
            changed_parts(&c.changed),
            [("NOTE-5", "now waits for NOTE-4")]
        );
        // A service from before the changes were sent: the ticket and where it is, as before.
        let mut old = changed();
        old.changes.clear();
        let old = created(&a, &old, &edited(), &places, None).unwrap();
        assert_eq!(
            row_parts(&old.changed),
            [("NOTE-5", "Sync conflicts", "Backlog", None, None)]
        );
        assert_eq!(old.changed[0].change, None);
        assert_eq!(c.changed[0].icon, IconName::Pencil);
        assert_eq!(
            c.show_on_board,
            ShowOnBoard {
                label: "Show on board",
                agent: "a1".into(),
            }
        );
        assert_eq!(
            created(&a, &CreatedAndChanged::default(), &[], &[], None),
            None,
            "nothing created or changed: no section"
        );
    }

    /// A ticket Noyan created and made wait shows once, under CREATED, with what it was given; no CHANGED row.
    #[test]
    fn a_created_ticket_it_made_wait_shows_under_created_only_with_its_wait() {
        let a = agent("a1", "README And Empty Total", 1);
        let made = |key: &str, title: &str, waits_for: &[&str]| CreatedTicket {
            key: key.parse().unwrap(),
            title: title.into(),
            status: Status::Backlog,
            deletable: true,
            waits_for: waits_for.iter().map(|k| k.parse().unwrap()).collect(),
        };
        let c = CreatedAndChanged {
            created: vec![
                made("SHOP-15", "Return 0 for an empty list", &[]),
                made("SHOP-16", "Check total for an empty list", &["SHOP-15"]),
                made(
                    "SHOP-17",
                    "Document the empty total",
                    &["SHOP-14", "SHOP-15", "SHOP-16"],
                ),
            ],
            edited: Vec::new(),
            changes: Vec::new(),
            dependencies: 4,
            summary: String::new(),
        };
        let panel = created(&a, &c, &[], &[], None).unwrap();
        assert_eq!(panel.line, "CREATED 3 \u{b7} CHANGED 0");
        assert_eq!(panel.title.as_deref(), Some("CREATED 3 \u{b7} IN BACKLOG"));
        assert_eq!((panel.changed_title, panel.changed), (None, Vec::new()));
        assert_eq!(
            panel
                .rows
                .iter()
                .map(|r| (r.key.as_str(), r.change.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("SHOP-15", None),
                ("SHOP-16", Some("waits for SHOP-15")),
                ("SHOP-17", Some("waits for SHOP-14, SHOP-15 and SHOP-16")),
            ]
        );
        assert_eq!(
            panel.rows[1].title, "Check total for an empty list",
            "the tooltip"
        );
        assert_eq!(panel.rows[1].start, Some("Start"));
    }

    fn waits(ticket: &str, parent: &str) -> TicketChange {
        TicketChange {
            ticket: ticket.parse().unwrap(),
            change: WhatChanged::WaitsFor {
                parent: parent.parse().unwrap(),
            },
            at: 1,
            undone: false,
        }
    }

    /// A CHANGED row's key and what it says changed.
    fn changed_parts(rows: &[CreatedRow]) -> Vec<(&str, &str)> {
        rows.iter()
            .map(|r| (r.key.as_str(), r.change.as_deref().unwrap_or_default()))
            .collect()
    }

    /// Undo shows on a CHANGED row only while that part of the ticket still reads as Noyan left it: "now waits for
    /// SHOP-6" has Undo while SHOP-7 waits for SHOP-6, and loses it once the user removed that wait; a column move
    /// keeps it. Undo removes the wait through the board's own edit.
    #[test]
    fn undo_shows_while_the_wait_is_as_noyan_left_it() {
        use crate::view_models::card_fixtures::ticket;

        let shop6: TicketKey = "SHOP-6".parse().unwrap();
        let change = WhatChanged::WaitsFor {
            parent: shop6.clone(),
        };
        let mut t = ticket("SHOP-7", "Check total", Status::Backlog);
        t.depends_on = vec![shop6.clone()];
        assert!(still_as_left(&change, &t, None));
        assert_eq!(
            undo_request(&t, &change, None),
            Some(Request::DepRemove(DepParams {
                child: "SHOP-7".into(),
                parent: "SHOP-6".into(),
            }))
        );
        // Moved to another column: still as Noyan left it.
        let moved = Ticket {
            depends_on: vec![shop6.clone()],
            ..ticket("SHOP-7", "Check total", Status::Queued)
        };
        assert!(still_as_left(&change, &moved, None));
        // The user removed that wait themselves: no Undo, so it never puts back what they did.
        t.depends_on.clear();
        assert!(!still_as_left(&change, &t, None));
        // A wait Noyan removed: Undo while it is still gone, and it puts the wait back.
        let removed = WhatChanged::NoLongerWaitsFor { parent: shop6 };
        assert!(still_as_left(&removed, &t, None));
        assert!(matches!(
            undo_request(&t, &removed, None),
            Some(Request::DepAdd(_))
        ));

        // The panel's row: Undo while the ticket lists the change as still Noyan's, none after.
        let a = agent("a1", "Tidy the backlog", 1);
        let c = CreatedAndChanged {
            edited: vec!["SHOP-7".parse().unwrap()],
            changes: vec![waits("SHOP-7", "SHOP-6")],
            ..Default::default()
        };
        let mut edited = [EditedTicket {
            key: "SHOP-7".parse().unwrap(),
            title: "Check total".into(),
            place: "Backlog".into(),
            undo: vec![change],
        }];
        let panel = created(&a, &c, &edited, &[], None).unwrap();
        assert_eq!(panel.changed[0].undo, Some("Undo"));
        edited[0].undo.clear();
        let panel = created(&a, &c, &edited, &[], None).unwrap();
        assert_eq!(panel.changed[0].undo, None);
        assert_eq!(
            panel.changed[0].change.as_deref(),
            Some("now waits for SHOP-6"),
            "the row keeps what it says"
        );
    }

    /// After Undo the row stays and says it was undone ("Undone · SHOP-7 no longer waits for SHOP-6"), with no Undo,
    /// rather than keeping its old text as if the change still held.
    #[test]
    fn an_undone_row_says_it_was_undone() {
        let a = agent("a1", "Tidy the backlog", 1);
        let mut change = waits("SHOP-7", "SHOP-6");
        change.undone = true;
        let c = CreatedAndChanged {
            edited: vec!["SHOP-7".parse().unwrap()],
            changes: vec![change],
            ..Default::default()
        };
        let edited = [EditedTicket {
            key: "SHOP-7".parse().unwrap(),
            title: "Check total".into(),
            place: "Backlog".into(),
            undo: Vec::new(),
        }];
        let panel = created(&a, &c, &edited, &[], None).unwrap();
        let row = &panel.changed[0];
        assert_eq!(row.undone, Some("Undone"));
        assert_eq!(row.key, "SHOP-7");
        assert_eq!(row.change.as_deref(), Some("no longer waits for SHOP-6"));
        assert_eq!(row.undo, None);

        // Each kind says what Undo put back.
        let field = |field: Field, before: &str, after: &str| WhatChanged::Field {
            field,
            before: Some(before.into()),
            after: Some(after.into()),
        };
        let shop6: TicketKey = "SHOP-6".parse().unwrap();
        for (change, says) in [
            (
                WhatChanged::NoLongerWaitsFor {
                    parent: shop6.clone(),
                },
                "waits for SHOP-6 again",
            ),
            (
                field(Field::Title, "Coupons", "Coupon codes"),
                "renamed back to \u{201c}Coupons\u{201d}",
            ),
            (field(Field::Body, "Steps", "More"), "description put back"),
            (
                field(Field::Priority, "P3 \u{b7} Normal", "P1 \u{b7} Urgent"),
                "priority back to Normal",
            ),
            (
                field(Field::BaseBranch, "main", "develop"),
                "branches from main again",
            ),
            (
                WhatChanged::StageChoice {
                    stage: "Review".into(),
                    stage_id: "review".into(),
                    before: None,
                    after: SKIP.into(),
                },
                "no longer skips Review",
            ),
            (
                WhatChanged::StageChoice {
                    stage: "Dev".into(),
                    stage_id: "dev".into(),
                    before: Some("Developer".into()),
                    after: "Quick developer".into(),
                },
                "Dev: back to Developer",
            ),
        ] {
            assert_eq!(what_was_undone(&change), says);
        }
    }

    /// A field has Undo while it still reads as Noyan wrote it, and Undo writes back what Noyan found; a base branch
    /// that can't change any more (the ticket started) has none.
    #[test]
    fn undo_of_a_field_writes_back_what_noyan_found() {
        use crate::view_models::card_fixtures::ticket;

        let field = |field: Field, before: &str, after: &str| WhatChanged::Field {
            field,
            before: Some(before.into()),
            after: Some(after.into()),
        };
        let mut t = ticket("SHOP-9", "Cache previews", Status::Backlog);
        t.priority = "P2".parse().unwrap();
        t.body = "More steps".into();
        let update = |t: &Ticket, change: &WhatChanged| match undo_request(&t, change, None) {
            Some(Request::TicketUpdate(p)) => {
                assert_eq!(p.key, "SHOP-9");
                p.update
            }
            other => panic!("{other:?}"),
        };

        let title = field(Field::Title, "Old", "Cache previews");
        assert!(still_as_left(&title, &t, None));
        assert_eq!(update(&t, &title).title.as_deref(), Some("Old"));
        let priority = field(Field::Priority, "P3 \u{b7} Normal", "P2 \u{b7} High");
        assert!(still_as_left(&priority, &t, None));
        assert_eq!(update(&t, &priority).priority, Some("P3".parse().unwrap()));
        let body = WhatChanged::Field {
            field: Field::Body,
            before: None,
            after: Some("More steps".into()),
        };
        assert!(still_as_left(&body, &t, None));
        assert_eq!(update(&t, &body).body.as_deref(), Some(""));
        // Someone wrote the description again: no Undo.
        t.body = "Edited by you".into();
        assert!(!still_as_left(&body, &t, None));

        let base = field(Field::BaseBranch, "main", "develop");
        t.repos[0].base = otaq_core::board::tickets::Base::Branch("develop".into());
        assert!(still_as_left(&base, &t, None));
        assert_eq!(update(&t, &base).base_branch.as_deref(), Some("main"));
        t.base_locked = true;
        assert!(!still_as_left(&base, &t, None));
    }

    /// Several repos (137): Noyan's base change is recorded per repo ("frontend: release/2.3"); Undo is offered while
    /// each named repo still has that base, and puts back each repo's own, never one branch for all.
    #[test]
    fn undo_of_a_several_repo_base_puts_back_each_repos_own() {
        use crate::view_models::card_fixtures::{in_two_repos, ticket};
        use otaq_core::board::tickets::{Base, RepoBase};

        let mut t = in_two_repos(ticket("SHOP-9", "Cache previews", Status::Backlog));
        t.repos[1].base = Base::Branch("release/2.3".into());
        let base = WhatChanged::Field {
            field: Field::BaseBranch,
            before: Some("frontend: develop".into()),
            after: Some("frontend: release/2.3".into()),
        };
        assert!(still_as_left(&base, &t, None));
        let Some(Request::TicketUpdate(p)) = undo_request(&t, &base, None) else {
            panic!("an update");
        };
        assert_eq!(p.update.base_branch, None);
        assert_eq!(
            p.update.repo_bases,
            [RepoBase {
                repo: "r2".into(),
                base_branch: "develop".into(),
            }]
        );
        // Someone moved frontend again: no Undo.
        t.repos[1].base = Base::Branch("develop".into());
        assert!(!still_as_left(&base, &t, None));
    }

    /// A stage's choice has Undo while the stage still has Noyan's choice and hasn't started; Undo sets back the
    /// choice it had, the stage's own agent when nobody had chosen.
    #[test]
    fn undo_of_a_stage_choice_sets_back_the_choice_it_had() {
        use otaq_core::board::stage_choices::{Choice, SetBy, StageChoice, StageOptions};

        let key: TicketKey = "SHOP-9".parse().unwrap();
        let mut choices = TicketChoices {
            key: Some(key.clone()),
            stages: vec![StageOptions {
                stage_id: "dev".into(),
                stage: "Dev".into(),
                can_skip: true,
                choice: Some(StageChoice {
                    stage_id: "dev".into(),
                    choice: Choice::Skip,
                    set_by: SetBy::User,
                    set_at: 1,
                    from: None,
                }),
                locked: false,
                held: false,
                description: None,
            }],
        };
        let change = WhatChanged::StageChoice {
            stage: "Dev".into(),
            stage_id: "dev".into(),
            before: None,
            after: SKIP.into(),
        };
        let t =
            crate::view_models::card_fixtures::ticket("SHOP-9", "Cache previews", Status::Backlog);
        assert!(still_as_left(&change, &t, Some(&choices)));
        assert!(!still_as_left(&change, &t, None));
        assert_eq!(
            undo_request(&t, &change, Some(&choices)),
            Some(Request::TicketSetChoice(SetChoiceParams {
                key: "SHOP-9".into(),
                stage: "dev".into(),
                choice: "required".into(),
            }))
        );
        // The stage started: its choice can't change, so no Undo.
        choices.stages[0].locked = true;
        assert!(!still_as_left(&change, &t, Some(&choices)));
        // Someone chose again: no Undo.
        choices.stages[0].locked = false;
        choices.stages[0].choice = None;
        assert!(!still_as_left(&change, &t, Some(&choices)));
    }

    /// A CHANGED row says what Noyan changed, one row per change, in plain words for each kind (the canvas's
    /// "SHOP-7 · now waits for SHOP-6"), not where the ticket is.
    #[test]
    fn a_changed_row_says_what_changed() {
        let a = agent("a1", "Tidy the backlog", 1);
        let field =
            |ticket: &str, field: Field, before: Option<&str>, after: Option<&str>| TicketChange {
                ticket: ticket.parse().unwrap(),
                change: WhatChanged::Field {
                    field,
                    before: before.map(Into::into),
                    after: after.map(Into::into),
                },
                at: 1,
                undone: false,
            };
        let choice = |stage: &str, after: &str| TicketChange {
            ticket: "SHOP-9".parse().unwrap(),
            change: WhatChanged::StageChoice {
                stage: stage.into(),
                stage_id: stage.to_lowercase(),
                before: None,
                after: after.into(),
            },
            at: 1,
            undone: false,
        };
        let c = CreatedAndChanged {
            edited: vec!["SHOP-3".parse().unwrap(), "SHOP-9".parse().unwrap()],
            changes: vec![
                waits("SHOP-3", "SHOP-2"),
                TicketChange {
                    ticket: "SHOP-3".parse().unwrap(),
                    change: WhatChanged::NoLongerWaitsFor {
                        parent: "SHOP-1".parse().unwrap(),
                    },
                    at: 1,
                    undone: false,
                },
                field("SHOP-3", Field::Title, Some("Old"), Some("Cache previews")),
                field("SHOP-3", Field::Body, None, Some("Steps")),
                field("SHOP-3", Field::Body, Some("Steps"), Some("More steps")),
                field("SHOP-3", Field::Body, Some("Steps"), None),
                field(
                    "SHOP-9",
                    Field::Priority,
                    Some("P3 \u{b7} Normal"),
                    Some("P2 \u{b7} High"),
                ),
                field("SHOP-9", Field::BaseBranch, None, Some("develop")),
                choice("Review", SKIP),
                choice("Dev", "Quick developer"),
            ],
            ..Default::default()
        };
        let edited = [EditedTicket {
            key: "SHOP-3".parse().unwrap(),
            title: "Cache previews".into(),
            place: "Backlog".into(),
            undo: Vec::new(),
        }];
        let panel = created(&a, &c, &edited, &[], None).unwrap();
        assert_eq!(panel.line, "CREATED 0 \u{b7} CHANGED 10");
        assert_eq!(panel.changed_title.as_deref(), Some("CHANGED 10"));
        assert_eq!(
            changed_parts(&panel.changed),
            [
                ("SHOP-3", "now waits for SHOP-2"),
                ("SHOP-3", "no longer waits for SHOP-1"),
                ("SHOP-3", "renamed to \u{201c}Cache previews\u{201d}"),
                ("SHOP-3", "description written"),
                ("SHOP-3", "description changed"),
                ("SHOP-3", "description cleared"),
                ("SHOP-9", "priority now High"),
                ("SHOP-9", "now branches from develop"),
                ("SHOP-9", "now skips Review"),
                ("SHOP-9", "Dev: Quick developer"),
            ]
        );
        assert!(
            panel
                .changed
                .iter()
                .all(|r| r.place.is_empty() && r.icon == IconName::Pencil),
            "the row says what changed, not where the ticket is"
        );
    }

    #[test]
    fn the_switcher_lists_newest_first_with_states() {
        let mut waits = agent("a2", "Import GitHub issues", 2);
        waits.needs_you = Some("Allow gh issue list?".into());
        let mut ended = agent("a1", "Footer audit", 1);
        ended.state = AgentState::Ended;
        let mut unnamed = agent("a3", "New conversation", 3);
        unnamed.name_source = None;
        let agents = list(vec![ended, waits, unnamed]);
        let v = view_of(&agents, Some("a2"));
        let rows: Vec<(&str, &str, bool)> = v
            .switcher
            .rows
            .iter()
            .map(|r| (r.name.as_str(), r.pill.label.as_str(), r.selected))
            .collect();
        assert_eq!(
            rows,
            [
                ("New conversation", "Working", false),
                ("Import GitHub issues", "Waiting for you", true),
                ("Footer audit", "Ended", false),
            ]
        );
        assert!(v.switcher.rows[0].unnamed);
        let resume: Vec<Option<&str>> = v.switcher.rows.iter().map(|r| r.resume).collect();
        assert_eq!(
            resume,
            [None, None, Some("Resume")],
            "an ended conversation continues from the switcher"
        );
        assert!(v.switcher.recent.is_empty());
        assert!(v.switcher.rows.iter().all(|r| r.avatar.is_none()));
        assert_eq!(v.switcher.new_label, "New conversation");
        assert_eq!(v.switcher.new_keys.as_deref(), Some("\u{21e7}\u{2318}L"));
        assert_eq!(
            v.opens_on.as_deref(),
            Some("a3"),
            "the newest running agent"
        );
    }

    /// A recently ended conversation is in the switcher too, with Resume: with nothing open, the switcher is still
    /// there to continue one.
    #[test]
    fn the_switcher_continues_a_recently_ended_conversation() {
        let mut gone = agent("a4", "Footer audit", 1);
        gone.state = AgentState::EndedByRestart;
        let mut agents = list(Vec::new());
        agents.recent = vec![gone];
        let v = view_of(&agents, None);
        assert!(v.header.switcher, "a conversation to continue");
        assert_eq!(v.switcher.recent_title, "RECENTLY ENDED");
        let recent: Vec<(&str, &str, Option<&str>, bool)> = v
            .switcher
            .recent
            .iter()
            .map(|r| (r.id.as_str(), r.pill.label.as_str(), r.resume, r.selected))
            .collect();
        assert_eq!(recent, [("a4", "Ended by restart", Some("Resume"), false)]);
        assert!(!view_of(&list(Vec::new()), None).header.switcher);
    }

    /// The service lists a conversation ended by a restart (not closed) both as open and as recently ended (its
    /// `list` contract: open = not closed, recent = not running): the switcher lists it once, in the top list, while
    /// the empty panel's Recently ended still lists every ended one.
    #[test]
    fn the_switcher_lists_each_conversation_once() {
        let running = agent("a1", "Import GitHub issues", 3);
        let mut restarted = agent("a2", "Suggest shop flow", 2);
        restarted.state = AgentState::EndedByRestart;
        restarted.mid_turn = false;
        let mut closed = agent("a3", "Add Docs stage", 1);
        closed.state = AgentState::Ended;
        closed.mid_turn = false;
        closed.closed = true;
        let mut agents = list(vec![running, restarted.clone()]);
        agents.recent = vec![restarted, closed];
        let v = view_of(&agents, None);
        let top: Vec<&str> = v.switcher.rows.iter().map(|r| r.id.as_str()).collect();
        let ended: Vec<&str> = v.switcher.recent.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(top, ["a1", "a2"]);
        assert_eq!(
            ended,
            ["a3"],
            "the one ended by restart is not listed again"
        );
        let empty: Vec<&str> = v.recent.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            empty,
            ["a2", "a3"],
            "the empty panel lists every ended conversation"
        );
    }

    #[test]
    fn a_closed_or_unknown_agent_shows_the_empty_agent_panel() {
        let agents = list(vec![agent("a1", "Search slowness", 1)]);
        let v = view_of(&agents, Some("gone"));
        assert_eq!(v.agent, None);
        assert!(v.empty.is_some());
        assert!(v.header.switcher, "the running agent is one click away");
        assert_eq!(v.opens_on.as_deref(), Some("a1"));
        let mut ended = agent("a1", "Search slowness", 1);
        ended.state = AgentState::Ended;
        assert_eq!(opens_on(&[ended]), None, "only running agents");
    }

    #[test]
    fn the_more_menu_and_its_disabled_items() {
        let ids = |m: &[MenuItem]| -> Vec<(String, bool)> {
            m.iter().map(|i| (i.id.clone(), i.disabled)).collect()
        };
        let running = agent("a1", "Search slowness", 1);
        let m = menu(Some(&running), std::slice::from_ref(&running));
        assert_eq!(
            m.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            [
                "Rename",
                "End agent",
                "Close ended agents",
                "Recently ended\u{2026}"
            ]
        );
        assert_eq!(m[1].hint.as_deref(), Some("asks first if mid-turn"));
        assert_eq!(
            ids(&m),
            [
                (RENAME.to_owned(), false),
                (END.to_owned(), false),
                (CLOSE_ENDED.to_owned(), true),
                (RECENT.to_owned(), false)
            ],
            "Close ended agents is disabled with none ended"
        );
        let mut ended = agent("a2", "Footer audit", 2);
        ended.state = AgentState::EndedByRestart;
        let m = menu(Some(&ended), &[running.clone(), ended.clone()]);
        assert!(m[1].disabled, "an ended agent can't be ended again");
        assert!(!m[2].disabled);
        let m = menu(None, &[]);
        assert!(m[0].disabled && m[1].disabled && m[2].disabled && !m[3].disabled);
    }

    #[test]
    fn agent_waits_when_one_needs_you() {
        let mut a = agent("a1", "Search slowness", 1);
        assert!(!agent_waits(&a));
        a.needs_you = Some("Allow npm test?".into());
        assert!(agent_waits(&a));
        a.focused = true;
        assert!(!agent_waits(&a), "you are in its terminal");
    }

    #[test]
    fn the_gallery_shows_every_agent_panel_state() {
        let g = gallery();
        let shown: Vec<(Option<&str>, Option<&str>)> = g
            .states
            .iter()
            .map(|s| {
                (
                    s.view.agent.as_deref(),
                    s.view.header.pill.as_ref().map(|p| p.label.as_str()),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (None, None),
                (None, None),
                (Some("a1"), Some("Working")),
                (Some("a1"), Some("Working")),
                (Some("a2"), Some("Waiting for you")),
                (Some("a4"), Some("Ended")),
                (Some("a5"), Some("Ended by restart")),
                (None, None),
                (Some("c1"), Some("Idle")),
                (Some("c1"), Some("Idle")),
                (None, None),
            ]
        );
        let folded = |i: usize| {
            g.states[i]
                .view
                .running
                .as_ref()
                .and_then(|r| r.created.as_ref())
                .map(|c| c.folded)
        };
        assert_eq!((folded(2), folded(3)), (Some(false), Some(true)));
        let line = |i: usize| {
            g.states[i]
                .view
                .empty
                .as_ref()
                .map(|e| e.line.agent.clone())
                .or_else(|| {
                    g.states[i]
                        .view
                        .running
                        .as_ref()
                        .map(|r| r.line.agent.clone())
                })
        };
        assert_eq!(
            (line(0), line(1), line(2)),
            (
                Some("Claude Code".to_owned()),
                Some("Claude Code".to_owned()),
                Some("Strong".to_owned())
            )
        );
    }

    // -----------------------------------------------------------------------------------------------------------
    // Several tools (M23, 18 `VDJkG`)

    fn codex_agent() -> ProjectAgent {
        let mut a = agent("c1", "Checkout slowness", 1);
        a.tool = tool_problems::fixtures::CODEX;
        a.session = Some(session_on("Standard"));
        a
    }

    /// "Noyan starts on" Codex, and the model a conversation may pick instead: Claude Code · sonnet.
    fn named() -> Vec<NoyanStartsOn> {
        vec![
            NoyanStartsOn {
                model: Some(tool_problems::fixtures::CODEX.as_str().to_owned()),
                effort: None,
            },
            sample_agent("Sonnet", Some("sonnet")),
        ]
    }

    #[test]
    fn several_tools_name_the_tool_in_the_line_and_hint() {
        let tools = tool_problems::fixtures::several();
        let named = named();
        let agents = list(Vec::new());
        let e = view(&Facts {
            tools: &tools,
            new_agent: Some(&named[0]),
            ..facts(&agents, None)
        })
        .empty
        .unwrap();
        assert_eq!(e.line.agent, "Codex");
        assert_eq!(e.hint, "Enter starts Codex");
        assert_eq!(e.line.avatar.as_ref().unwrap().letters, "CX");
        assert_eq!(e.notice, None);
    }

    /// A-6, UX-70: before the first message the header shows the model "Noyan starts on" and opens "For this
    /// conversation": the default from Settings → Noyan first, the pairs the flows use, Another model or effort… and
    /// the foot. A conversation switched to sonnet · medium shows and starts on it (the first message names it); the
    /// following new conversation, with no pick, is on the default again.
    #[test]
    fn the_header_switches_the_model_for_a_new_conversation_only() {
        use model_effort::{ANOTHER, CONVERSATION_FOOT, CONVERSATION_TITLE, THE_DEFAULT};
        let tools = tool_problems::fixtures::several();
        let usual = NoyanStartsOn {
            model: Some("claude:opus".into()),
            effort: Some("high".into()),
        };
        let uses = [model_effort::Use {
            model: "codex:gpt-5.5".into(),
            effort: Some("high".into()),
            what: "Validate".into(),
            project: Some("shop-web".into()),
        }];
        let agents = list(Vec::new());
        let base = || Facts {
            tools: &tools,
            new_agent: Some(&usual),
            uses: &uses,
            ..facts(&agents, None)
        };
        let pairs = |m: &HeaderModel| -> Vec<(String, String, bool)> {
            m.pick
                .as_ref()
                .unwrap()
                .menu
                .pairs
                .iter()
                .map(|p| (p.label.clone(), p.places.clone(), p.selected))
                .collect()
        };
        let m = view(&base()).header.model;
        assert_eq!(m.text, "opus \u{b7} high");
        assert_eq!(m.avatar.as_ref().unwrap().letters, "CC");
        assert!(m.tooltip.ends_with(MODEL_SWITCHES));
        let menu = &m.pick.as_ref().unwrap().menu;
        assert_eq!(menu.title, CONVERSATION_TITLE);
        assert_eq!(menu.pairs_heading, Some("FOR THIS CONVERSATION"));
        assert_eq!(menu.another, Some(ANOTHER));
        assert_eq!(menu.foot, CONVERSATION_FOOT);
        assert_eq!(
            pairs(&m),
            [
                ("opus \u{b7} high".to_owned(), THE_DEFAULT.to_owned(), true),
                (
                    "gpt-5.5 \u{b7} high".to_owned(),
                    "Validate in shop-web".to_owned(),
                    false
                ),
            ]
        );
        // Switched to sonnet · medium before typing: the header, its menu and the first message's line are on it.
        let sonnet = NoyanStartsOn {
            model: Some("claude:sonnet".into()),
            effort: Some("medium".into()),
        };
        let v = view(&Facts {
            start_on: Some(&sonnet),
            ..base()
        });
        assert_eq!(v.header.model.text, "sonnet \u{b7} medium");
        assert_eq!(
            pairs(&v.header.model),
            [
                ("opus \u{b7} high".to_owned(), THE_DEFAULT.to_owned(), false),
                ("sonnet \u{b7} medium".to_owned(), String::new(), true),
                (
                    "gpt-5.5 \u{b7} high".to_owned(),
                    "Validate in shop-web".to_owned(),
                    false
                ),
            ]
        );
        let field = v.header.model.pick.as_ref().unwrap();
        let effort: Vec<&str> = field
            .effort
            .as_ref()
            .unwrap()
            .levels
            .iter()
            .filter(|l| l.selected)
            .map(|l| l.id.as_str())
            .collect();
        assert_eq!(effort, ["medium"], "Another model or effort… opens on it");
        assert_eq!(v.empty.unwrap().line.agent, "Claude Code");
        // The following new conversation has no pick: the default again.
        assert_eq!(view(&base()).header.model.text, "opus \u{b7} high");
        // No tool set up: the model shows, with nothing to pick.
        let none = Tools::default();
        let m = view(&Facts {
            tools: &none,
            ..base()
        })
        .header
        .model;
        assert_eq!(m.pick, None);
    }

    /// UX-70: a started conversation's header shows the model and effort its session started on, read-only; a new
    /// conversation is how to change it.
    #[test]
    fn a_started_conversations_model_is_read_only() {
        let tools = tool_problems::fixtures::several();
        let mut a = agent("a1", "Search slowness", 1);
        a.model = Some("sonnet".into());
        let mut session = session_on("Noyan");
        session.effort = Some("medium".into());
        a.session = Some(session);
        let agents = list(vec![a]);
        let m = view(&Facts {
            tools: &tools,
            ..facts(&agents, Some("a1"))
        })
        .header
        .model;
        assert_eq!(m.text, "sonnet \u{b7} medium");
        assert_eq!(m.pick, None, "a started conversation can't switch");
        assert_eq!(
            m.tooltip,
            format!("Claude Code \u{b7} sonnet \u{b7} medium. {MODEL_STARTED}")
        );
        assert_eq!(m.avatar.unwrap().letters, "CC");
    }

    /// Its tool isn't available: the amber notice with Sign in…; at its limit, neutral with Resume after reset; the
    /// conversation never moves tools and no other agent is offered in its place (no fallback agents).
    #[test]
    fn a_running_agents_tool_problem_shows_the_notice() {
        use tool_problems::Tone;
        let named = named();
        let agents = list(vec![codex_agent()]);
        let notice = |tools: &Tools| {
            view(&Facts {
                tools,
                new_agent: Some(&named[0]),
                ..facts(&agents, Some("c1"))
            })
            .running
            .unwrap()
            .notice
        };
        let n = notice(&tool_problems::fixtures::codex_logged_out()).unwrap();
        assert_eq!(n.tone, Tone::Amber);
        assert_eq!(
            n.heading,
            "Codex isn\u{2019}t available \u{b7} signed out. This agent continues after you sign in."
        );
        let labels: Vec<_> = n.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Sign in\u{2026}"]);
        let n = notice(&tool_problems::fixtures::at_limit(
            tool_problems::fixtures::CODEX,
            None,
        ))
        .unwrap();
        assert_eq!(n.tone, Tone::Neutral);
        assert_eq!(n.buttons[0].label, "Resume after reset");
        assert_eq!(notice(&tool_problems::fixtures::several()), None);
    }

    /// Q-O: the held first message's notice, and the empty agent panel after "New agent on Sonnet".
    #[test]
    fn a_held_first_message_and_new_agent_on() {
        use otaq_core::agents::{HoldReason, SessionRole as Role};
        let tools = tool_problems::fixtures::several();
        let named = named();
        let mut agents = list(Vec::new());
        let mut hold = tool_problems::fixtures::hold(
            Role::ProjectAgent,
            HoldReason::ModelUnavailable,
            tool_problems::fixtures::CODEX,
            "standard",
            Some("gpt-5.4"),
        );
        hold.ticket_id = None;
        agents.holds = vec![hold];
        let base = Facts {
            tools: &tools,
            new_agent: Some(&named[0]),
            project: "SHOP",
            ..facts(&agents, None)
        };
        let e = view(&base).empty.unwrap();
        let n = e.notice.unwrap();
        assert_eq!(n.heading, "Model unavailable");
        assert!(n.buttons.is_empty());
        let e = view(&Facts {
            start_on: Some(&named[1]),
            ..base
        })
        .empty
        .unwrap();
        assert_eq!(e.line.agent, "Claude Code");
        assert_eq!(e.notice, None);
    }
}
