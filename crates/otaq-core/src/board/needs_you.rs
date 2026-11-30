//! Needs-you items (ATT-06, SCH-03; d0016, d0042, d0024): everything that waits for the user, **across all
//! projects**, in the needs-you order. Back-pressure (T-0080) counts them; Needs you (M7) lists them. Derived from
//! the tickets every time, never stored (SDD §8).
//!
//! Groups, in order:
//! 1. the needs-you family: Asks you, Needs you, Idle, also when a restart interrupted them and they kept their label
//!    (d0045; M10 adds agent-to-agent questions routed to Needs you);
//! 2. Interrupted, Start interrupted, Resume failed, Parent closed;
//! 3. "Waiting for you in a check or a delivery" (FLW-14, FLW-15, STG-11; d0108 smaller rule 13): waiting in a human
//!    check (on the default flow Ready for Review), or To deliver with a **click** delivery only (Q265): an automatic
//!    delivery's card delivers by itself. Each item names its stage ([`WaitingIn`]).
//!
//! Inside a group, tickets that block more tickets come first, then the oldest (the longest in that status),
//! then key order. Group 3 comes closest to Done first, by the stage's position in the ticket's flow (Q264): a
//! later human check before an earlier one, a ticket To deliver (past the last stage) before both (a default-flow
//! ticket rarely waits To deliver: its Review's Approve delivers). A status belongs to a group by [`group_of`]
//! (and, for group 3, the stage's mode), so the states that later milestones set (Interrupted, Resume failed) slot
//! in as their tickets land.
//!
//! A ticket whose terminal has focus raises no item (ATT-03, [`crate::domain::Flags::your_turn`]); the item
//! appears as soon as the user leaves the terminal. While the plan-limit banner is up, agents stopped by the
//! limit raise none either ([`crate::attention::limit_stops`]). Back-pressure follows the same list.

use serde::{Deserialize, Serialize};

use super::merge::DELIVERY_CONFLICT_LIMIT;
use super::order::blocked_counts;
use super::readiness::{ReadyState, readiness};
use super::tickets::Ticket;
use super::{Board, BoardError};
use crate::agents::SessionRole;
use crate::attention::Suppression;
use crate::domain::validation::{NO_RESULT, failed_times};
use crate::domain::{AutoMergeStop, StartStep, Status, StatusSet, TicketKey};
use crate::flow::Flow;
use crate::signals::hooks::HELPER_PROMPT_PREFIX;

/// Needs you groups of ATT-06, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedsYouGroup {
    /// Asks you, Needs you, Idle.
    Family,
    /// Interrupted, Start interrupted, Resume failed, Parent closed.
    Stopped,
    /// Waiting in a human check or a click Delivery: Ready for Review (and To deliver).
    Review,
}

/// The group a status puts a ticket in; `None` when it doesn't need the user.
pub fn group_of(status: Status) -> Option<NeedsYouGroup> {
    match status {
        Status::AsksYou
        | Status::NeedsYou
        | Status::Idle
        | Status::CheckerNeedsYou
        | Status::CheckFailed
        | Status::CheckNoResult
        | Status::DeliveryStopped => Some(NeedsYouGroup::Family),
        Status::Interrupted
        | Status::StartInterrupted
        | Status::ResumeFailed
        | Status::ParentClosed => Some(NeedsYouGroup::Stopped),
        // A human check waits for the user's Pass or Fail; To deliver for the Local merge or Open PR click (an
        // automatic Delivery under way is left out, [`waits_for_click`]).
        status if status.set() == StatusSet::HumanCheck || status == Status::ToDeliver => {
            Some(NeedsYouGroup::Review)
        }
        _ => None,
    }
}

/// Whether a group 3 ticket waits for the user (FLW-15, Q265): anything but an automatic Delivery under way, which
/// delivers with no click. A card at an automatic Delivery that waits all the same (left there because it couldn't
/// start) is the user's.
pub fn waits_for_click(ticket: &Ticket) -> bool {
    ticket.status != Status::ToDeliver || !ticket.flags.delivering_automatically
}

/// The stage a group 3 ticket waits in, with its place in the flow (FLW-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingIn {
    pub stage: String,
    /// Its name: "Review", "QA".
    pub name: String,
    /// Closest to Done ranks highest: twice the stage's position in the project's flow.
    pub rank: u32,
    /// To deliver: what the click does, a Local merge or Open PR. `None` waiting in a human check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivers: Option<crate::flow::model::Delivers>,
}

/// Where a group 3 ticket waits, from its project's flow; `None` for a stage the flow doesn't have.
fn waiting_in(ticket: &Ticket, flow: &Flow) -> Option<WaitingIn> {
    let id = ticket.place.stage()?;
    let i = flow.position(id)?;
    let name = flow.stages[i].name.clone();
    // To deliver is past its stage, the last: it ranks above a ticket waiting in that stage.
    let to_deliver = ticket.status == Status::ToDeliver;
    let rank = u32::try_from(i * 2 + usize::from(to_deliver)).unwrap_or(u32::MAX);
    let delivers = to_deliver.then_some(flow.delivery.delivers);
    Some(WaitingIn {
        stage: id.to_owned(),
        name,
        rank,
        delivers,
    })
}

/// Group 3's order (d0108 smaller rule 13, Q264): closest to Done first, by the stage's position in the flow. Equal
/// for every other item.
fn closest_to_done(item: &NeedsYouItem) -> std::cmp::Reverse<Option<u32>> {
    std::cmp::Reverse(
        item.waiting_in
            .as_ref()
            .filter(|_| item.group == NeedsYouGroup::Review)
            .map(|w| w.rank),
    )
}

/// The needs-you order: by group, then (group 3) closest to Done, then the tickets that block more, the oldest, and key
/// order.
fn needs_you_order(a: &NeedsYouItem, b: &NeedsYouItem) -> std::cmp::Ordering {
    a.group
        .cmp(&b.group)
        .then(closest_to_done(a).cmp(&closest_to_done(b)))
        .then(b.blocked.cmp(&a.blocked))
        .then(a.since.cmp(&b.since))
        .then(a.key.cmp(&b.key))
}

/// One thing that waits for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeedsYouItem {
    pub group: NeedsYouGroup,
    /// The project's key and name ("shop-web").
    pub project: String,
    pub project_name: String,
    pub id: String,
    pub key: TicketKey,
    pub title: String,
    pub status: Status,
    /// Interrupted only: the needs-you status it kept (d0045); answering it resumes the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted_from: Option<Status>,
    /// Asks you: the open question with its answer options (ATT-12, d0061).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<super::questions::HumanQuestion>,
    /// "asks: Should dark mode follow the system setting?", "parent SHOP-26 was closed without merging".
    pub reason: String,
    /// When the ticket entered this status.
    pub since: i64,
    /// How long it has waited, in milliseconds.
    pub age_ms: i64,
    /// How many tickets wait on it, directly or further down ("blocks 2"; the board's "blocks more" count).
    pub blocked: u32,
    /// An agent's question to a finished ticket, sent to the user (MSG-05): the item is the asker's, `id` is the
    /// question's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<QuestionItem>,
    /// The tool refused the model of this role's stage (AGT-05, SDD §7.2 `[M22]`): the item offers Edit flow (the
    /// Developer's stage: a Start failed ticket; the Validator's: No result) in place of its first action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_model: Option<SessionRole>,
    /// Group 3: the stage it waits in (FLW-14: each row names its stage).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_in: Option<WaitingIn>,
    /// A helper of the ticket waits (d0133 audit 3): the item reads "SHOP-40 · 40.2 asks" (with the agent in charge's
    /// note) or "SHOP-40 · 40.3 needs you", and the chip and ⌘J open that helper's terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piece: Option<crate::domain::PieceWait>,
    /// Interrupted: the helpers Resume brings back with the agent in charge ("40.2", "40.3"; d0133 audit 5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helpers_to_resume: Vec<String>,
    /// A stage held because its tool doesn't have the stage's skill: the item reads "Codex doesn't have the skill
    /// `/team-validate`", and the ticket offers Check again and Change agent….
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_skill: Option<crate::domain::MissingSkill>,
    /// Its agent's tool stopped on an error and waits: why, in short ("login expired", "API Error: 500"). The chip
    /// reads "stopped · login expired" in red, as the card does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
}

/// "SHOP-21 asks SHOP-17 (Done): which Stripe API version?" (MSG-05).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionItem {
    pub id: String,
    pub target: TicketKey,
    pub target_status: Status,
    pub question: String,
}

/// One project's tickets, as [`needs_you_items`] reads them, with its applied flow (group 3's modes and order).
#[derive(Debug, Clone, Copy)]
pub struct ProjectTickets<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub tickets: &'a [Ticket],
    pub flow: &'a Flow,
}

/// The needs-you items of every project, in needs-you order.
pub fn needs_you_items(projects: &[ProjectTickets<'_>], now: i64) -> Vec<NeedsYouItem> {
    needs_you_items_with(projects, now, &Suppression::default())
}

/// [`needs_you_items`], leaving out the tickets `suppression` hides (agents stopped by the plan limit while its
/// banner is up, ATT-09).
pub fn needs_you_items_with(
    projects: &[ProjectTickets<'_>],
    now: i64,
    suppression: &Suppression,
) -> Vec<NeedsYouItem> {
    let mut items: Vec<NeedsYouItem> = projects
        .iter()
        .flat_map(|project| {
            let blocks = blocked_counts(project.tickets);
            project.tickets.iter().filter_map(move |ticket| {
                if ticket.flags.your_turn || suppression.hides(ticket) {
                    return None;
                }
                // A Delivery a hook refused, or whose push didn't land, waits where it was (Review, To deliver) and is
                // listed as any Delivery stop: with the turquoise items, its stop's line and notification.
                // A session's prompt shown without changing the ticket's status reads as any Needs you, from when it
                // was drawn, naming the prompt.
                let stopped;
                // An agent's question in a check of the user's reads as any Asks you, from when it was asked.
                let ticket = match ticket.stopped_in_place() {
                    _ if let Some(waiting) = ticket.as_needs_you() => {
                        stopped = waiting;
                        &stopped
                    }
                    _ if let Some(asking) = ticket.as_asks_you() => {
                        stopped = asking;
                        &stopped
                    }
                    Some(_) => {
                        stopped = Ticket {
                            status: Status::DeliveryStopped,
                            ..ticket.clone()
                        };
                        &stopped
                    }
                    None => ticket,
                };
                // A needs-you ticket interrupted by a restart keeps its label (d0045): it stays with the turquoise
                // items, where answering it resumes and delivers. An interrupted check is Interrupted (d0063). A
                // stage held for its skill waits for the user too: only they can make the skill reach its tool.
                let group = match ticket.interrupted_from {
                    Some(s) if s.is_needs_you_family() => NeedsYouGroup::Family,
                    _ if ticket.flags.missing_skill.is_some() => NeedsYouGroup::Family,
                    _ => group_of(ticket.status)?,
                };
                let waiting_in = match group {
                    NeedsYouGroup::Review if !waits_for_click(ticket) => return None,
                    NeedsYouGroup::Review => waiting_in(ticket, project.flow),
                    _ => None,
                };
                let since = since(ticket);
                Some(NeedsYouItem {
                    group,
                    project: project.key.to_owned(),
                    project_name: project.name.to_owned(),
                    id: ticket.id.clone(),
                    key: ticket.key.clone(),
                    title: ticket.title.clone(),
                    status: ticket.status,
                    interrupted_from: ticket.interrupted_from,
                    question: ticket.question.clone(),
                    reason: reason(ticket, project.tickets, waiting_in.as_ref()),
                    since,
                    age_ms: (now - since).max(0),
                    blocked: u32::try_from(blocks.get(&ticket.key).copied().unwrap_or(0))
                        .unwrap_or(u32::MAX),
                    message: None,
                    fix_model: fix_model(ticket),
                    waiting_in,
                    piece: ticket.flags.piece_wait.clone(),
                    helpers_to_resume: ticket.flags.helpers_to_resume.clone(),
                    missing_skill: ticket.flags.missing_skill.clone(),
                    stopped: crate::signals::stopped_on_error(ticket)
                        .map(|error| crate::signals::ToolStop::of(error).reason()),
                })
            })
        })
        .collect();
    items.sort_by(needs_you_order);
    items
}

/// The number back-pressure compares with its threshold (SCH-03, T-0080): **every** needs-you item, all three
/// groups of ATT-06 across all projects, the same count Needs you shows.
pub fn needs_you_count(items: &[NeedsYouItem]) -> usize {
    items.len()
}

/// Whose stage's model to fix when the tool refused it: the Developer of a Start failed ticket (Start interrupted at
/// the `model` step), the Validator of a No result the validator's model caused.
pub fn fix_model(ticket: &Ticket) -> Option<SessionRole> {
    match ticket.status {
        Status::StartInterrupted => ticket
            .start_problem
            .as_ref()
            .filter(|p| p.step == StartStep::Model)
            .map(|_| SessionRole::Developer),
        Status::CheckNoResult => ticket
            .signal
            .as_ref()
            .and_then(|s| s.text.as_deref())
            .filter(|t| crate::validation::refused_its_model(t))
            .map(|_| SessionRole::Validator),
        _ => None,
    }
}

/// The needs-you label an Interrupted ticket kept (d0045); `None` for an interrupted check, whose Resume starts a
/// fresh check (d0063).
fn kept_label(ticket: &Ticket) -> Option<Status> {
    ticket.interrupted_from.filter(|s| s.is_needs_you_family())
}

/// When the item began: the needs-you signal's start, else when the ticket entered its status.
fn since(ticket: &Ticket) -> i64 {
    let signal = ticket
        .signal
        .as_ref()
        .filter(|_| ticket.status.is_needs_you_family() || kept_label(ticket).is_some())
        .and_then(|s| s.since);
    signal.or(ticket.status_since).unwrap_or(ticket.updated_at)
}

/// The item's line in Needs you (brief 10); `waiting_in` names a group 3 ticket's human check.
fn reason(ticket: &Ticket, tickets: &[Ticket], waiting_in: Option<&WaitingIn>) -> String {
    // A stage held for its skill: "Codex doesn't have the skill `$team-validate`".
    if let Some(missing) = &ticket.flags.missing_skill {
        return missing.text();
    }
    // Interrupted with its label kept: the label's own line (Needs you adds "session ended by restart").
    if let Some(label) = kept_label(ticket) {
        let kept = Ticket {
            status: label,
            interrupted_from: None,
            ..ticket.clone()
        };
        return reason(&kept, tickets, waiting_in);
    }
    let signal = ticket
        .signal
        .as_ref()
        .and_then(|s| s.text.as_deref())
        .map(str::trim)
        .filter(|t| !t.is_empty());
    // A helper's wait reads as its piece's (d0133 audit 3): "40.2 asks: …", "40.3 needs you: allow …".
    if let Some(wait) = &ticket.flags.piece_wait
        && matches!(ticket.status, Status::AsksYou | Status::NeedsYou)
    {
        return wait.line.clone();
    }
    match ticket.status {
        Status::AsksYou => {
            let question = ticket.question.as_ref().map(|q| q.text.trim()).or(signal);
            match question {
                Some(q) => format!("asks: {q}"),
                None => "asks you".into(),
            }
        }
        Status::NeedsYou => match signal {
            Some(prompt) if prompt.starts_with(HELPER_PROMPT_PREFIX) => prompt.to_owned(),
            // The tool's own sign-in screen (decision 118): "Codex needs you to sign in"; its own folder-trust prompt
            // (decision 142): "Claude Code needs you to trust this folder".
            Some(prompt)
                if crate::signals::sign_in_screen::is_prompt(prompt)
                    || crate::signals::sign_in_screen::is_trust_prompt(prompt) =>
            {
                prompt.to_owned()
            }
            Some(prompt) => format!("permission: {prompt}"),
            None => "needs you".into(),
        },
        Status::Idle => match signal {
            // A failed turn (F10): the tool's own message.
            Some(text) if let Some(error) = crate::signals::tool_error(text) => {
                format!("idle · stopped on an error: “{error}”")
            }
            Some(line) => format!("idle · ended its turn: “{line}”"),
            None => "idle · ended its turn without a message".into(),
        },
        // "session interrupted · 2 helpers were working" (d0133 audit 5): Resume brings them back too.
        Status::Interrupted => match ticket.flags.helpers_to_resume.len() {
            0 => "session interrupted".into(),
            n => format!(
                "session interrupted \u{b7} {}",
                crate::helpers::restart::helpers_were_working(n)
            ),
        },
        Status::ResumeFailed => "resume failed".into(),
        Status::StartInterrupted => match &ticket.start_problem {
            // Start failed on the model (AGT-05): shown as Start interrupted, with its own word.
            Some(problem) if problem.step == StartStep::Model => {
                format!("start failed · {}", problem.step.failure_label())
            }
            Some(problem) => format!("start failed · {}", problem.step.failure_label()),
            None => "start failed".into(),
        },
        Status::ParentClosed => match readiness(ticket, tickets) {
            ReadyState::ParentClosed { parents } => match parents.as_slice() {
                [one] => format!("parent {one} was closed without merging"),
                many => format!(
                    "parents {} were closed without merging",
                    many.iter()
                        .map(|k| k.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            },
            _ => "a parent was closed without merging".into(),
        },
        // The M12 items of frame *10 → New item types · group 1 (M12)* (d0063, d0064).
        Status::CheckerNeedsYou => match signal {
            // A checker's tool at its own sign-in screen or folder-trust prompt reads as an agent's does (decisions
            // 118, 142), so the strip says "sign in" / "trust the folder", not "allow a command".
            Some(prompt)
                if crate::signals::sign_in_screen::is_prompt(prompt)
                    || crate::signals::sign_in_screen::is_trust_prompt(prompt) =>
            {
                prompt.to_owned()
            }
            Some(prompt) => format!("checker permission: {prompt}"),
            None => "checker permission".into(),
        },
        Status::CheckFailed => {
            let failed = failed_times(ticket.validation_round.max(1)).to_lowercase();
            match &ticket.flags.verdict {
                Some(finding) => format!("{failed} · “{finding}”"),
                None => failed,
            }
        }
        Status::CheckNoResult => signal.map_or_else(
            || NO_RESULT.to_lowercase(),
            |text| lower_first(&text.replace('`', "")),
        ),
        Status::DeliveryStopped => {
            let text = signal.unwrap_or("stopped").replace('`', "");
            let tries = if ticket.auto_merge_stop == Some(AutoMergeStop::KeepsConflicting) {
                format!(" after {DELIVERY_CONFLICT_LIMIT} tries in a row")
            } else {
                String::new()
            };
            format!("Delivery stopped · {}{tries}", lower_first(&text))
        }
        // "ready for review · validated · round 2": the human check, and how it got there (d0063); "ready for QA".
        Status::WaitingForYou => {
            let ready = format!(
                "ready for {}",
                waiting_in.map_or_else(|| "review".to_owned(), |w| lower_name(&w.name))
            );
            match ticket.flags.review_entry {
                Some(entry) => format!("{ready} · {}", lower_first(&entry.to_string())),
                None => ready,
            }
        }
        other => other.label().to_lowercase(),
    }
}

/// A stage's name inside the line: "Review" → "review", "Security review" → "security review"; "QA" stays.
fn lower_name(name: &str) -> String {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(_), Some(second)) if second.is_uppercase() => name.to_owned(),
        _ => lower_first(name),
    }
}

/// "Keeps conflicting" → "keeps conflicting"; Needs you line reads on after a "·".
fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A ticket an agent works on now (d0139 G4: the agent in charge, its helpers and checks, validators included), for
/// the status icon's Running list: "SHOP-18 · Dev · working", "WEB-9 · Validate · checking".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningItem {
    /// The project's key and name ("shop-web").
    pub project: String,
    pub project_name: String,
    pub id: String,
    pub key: TicketKey,
    pub title: String,
    pub status: Status,
    /// The name of the stage it is in ("Dev", "Validate"); `None` for a stage the flow doesn't have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
}

/// The tickets an agent works on now (`working`: their ids, [`crate::store::Store::working_tickets`]), every
/// project's, in project order and then key order.
pub fn running_items(
    projects: &[ProjectTickets<'_>],
    working: &std::collections::HashSet<String>,
) -> Vec<RunningItem> {
    projects
        .iter()
        .flat_map(|project| {
            let mut tickets: Vec<&Ticket> = project
                .tickets
                .iter()
                .filter(|t| working.contains(&t.id))
                .collect();
            tickets.sort_by_key(|t| t.key.number);
            tickets.into_iter().map(move |t| RunningItem {
                project: project.key.to_owned(),
                project_name: project.name.to_owned(),
                id: t.id.clone(),
                key: t.key.clone(),
                title: t.title.clone(),
                status: t.status,
                stage: t
                    .place
                    .stage()
                    .and_then(|id| project.flow.stage(id))
                    .map(|s| s.name.clone()),
            })
        })
        .collect()
}

impl Board {
    /// The needs-you items of every project, in needs-you order.
    pub async fn needs_you_items(&self, now: i64) -> Result<Vec<NeedsYouItem>, BoardError> {
        Ok(self.needs_you_and_running(now).await?.0)
    }

    /// The needs-you items of every project, in needs-you order, and the tickets an agent works on now
    /// ([`running_items`]), from one read of every project.
    pub async fn needs_you_and_running(
        &self,
        now: i64,
    ) -> Result<(Vec<NeedsYouItem>, Vec<RunningItem>), BoardError> {
        let projects = self.projects().await?;
        let mut loaded = Vec::with_capacity(projects.len());
        let mut flows = Vec::with_capacity(projects.len());
        for project in &projects {
            loaded.push(self.tickets(&project.key).await?);
            flows.push(self.effective_flow(&project.key).await?);
        }
        let views: Vec<ProjectTickets<'_>> = projects
            .iter()
            .zip(&loaded)
            .zip(&flows)
            .map(|((p, tickets), flow)| ProjectTickets {
                key: &p.key,
                name: &p.name,
                tickets,
                flow,
            })
            .collect();
        let mut items = needs_you_items_with(&views, now, &self.limit_stops().snapshot());
        // Agents' questions to finished tickets that this project sends to the user (MSG-05): with the needs-you items.
        let routed: Vec<(String, String, String, String, i64)> = sqlx::query_as(
            "SELECT id, from_ticket_id, to_ticket_id, question, asked_at FROM messages
             WHERE delivery = 'inbox' AND answer IS NULL ORDER BY asked_at, id",
        )
        .fetch_all(self.store().pool())
        .await?;
        for (id, from, to, question, asked_at) in routed {
            let (Some((project, asker)), Some((_, target))) =
                (find(&views, &from), find(&views, &to))
            else {
                continue;
            };
            items.push(NeedsYouItem {
                group: NeedsYouGroup::Family,
                project: project.key.to_owned(),
                project_name: project.name.to_owned(),
                id,
                key: asker.key.clone(),
                title: asker.title.clone(),
                status: asker.status,
                interrupted_from: None,
                question: None,
                reason: format!(
                    "asks {} ({}): {}",
                    target.key,
                    target.status.label(),
                    question.lines().next().unwrap_or_default()
                ),
                since: asked_at,
                age_ms: (now - asked_at).max(0),
                blocked: 0,
                message: Some(QuestionItem {
                    id: String::new(),
                    target: target.key.clone(),
                    target_status: target.status,
                    question,
                }),
                fix_model: None,
                waiting_in: None,
                piece: None,
                helpers_to_resume: Vec::new(),
                missing_skill: None,
                stopped: None,
            });
        }
        for item in &mut items {
            if let Some(m) = &mut item.message {
                m.id = item.id.clone();
            }
        }
        items.sort_by(needs_you_order);
        let working = self.store().working_tickets(self.session_prompts()).await?;
        Ok((items, running_items(&views, &working)))
    }
}

/// A ticket by id among the loaded projects.
fn find<'a>(
    views: &'a [ProjectTickets<'a>],
    id: &str,
) -> Option<(&'a ProjectTickets<'a>, &'a Ticket)> {
    views
        .iter()
        .find_map(|p| p.tickets.iter().find(|t| t.id == id).map(|t| (p, t)))
}
