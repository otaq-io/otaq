//! The Needs you strip (T-0459; NYS-01, NYS-02, NYS-03; d0114, d0016, d0024, d0093; *24 → Row · The two
//! views* `s24-03`, *Row · Needs you: the next project, and every group* `s24-12`): under the board's toolbar, in both
//! views, the open project's needs-you items as chips, in the queue's order (d0016) and its groups: what needs you
//! ("Needs you · 3": questions, permission prompts, Idle, a waiting Project agent), Interrupted ("Interrupted · 3"
//! with Resume all), then what waits for your review ("Your review · 1", each chip "ready"). With nothing needing
//! the user anywhere the strip isn't shown; "Needs you · 0 here" only while another project has items.
//!
//! **Next (⌘J)** opens the item after the open one in this project; after this project's last item it reads "Next ·
//! billing-api, 1" and goes to the next project with items, in the rail's order, opening its first. It never moves on
//! by itself (d0016): only the user's press opens anything. Waiting plain Project agents are items too (NYS-02).
//!
//! It replaces the Inbox overlay (d0114): the items, their order and the back-pressure count are the service's
//! (`attention::needs_you`), unchanged.

use otaq_core::attention::needs_you::NeedsYouList;
use otaq_core::board::needs_you::{NeedsYouGroup, NeedsYouItem};
use otaq_core::domain::Status;
use otaq_core::flow::model::Delivers;
use otaq_core::project_agents::AgentNeedsYou;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::icons::IconName;
use crate::view_models::flow_board::tooltip_text;
use crate::view_models::session_tab;
use crate::view_models::sheet::Content;

/// One thing in the strip: a ticket's item, or a Project agent waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Ticket(Box<NeedsYouItem>),
    Agent(Box<AgentNeedsYou>),
}

impl Item {
    pub fn project(&self) -> &str {
        match self {
            Self::Ticket(i) => &i.project,
            Self::Agent(a) => &a.project,
        }
    }

    pub fn project_name(&self) -> &str {
        match self {
            Self::Ticket(i) => &i.project_name,
            Self::Agent(a) => &a.project_name,
        }
    }

    /// Its group: a waiting agent is one of the needs-you items (d0114).
    pub fn group(&self) -> NeedsYouGroup {
        match self {
            Self::Ticket(i) => i.group,
            Self::Agent(_) => NeedsYouGroup::Family,
        }
    }

    /// What opening it shows: a ticket on its tab, a Project agent in the panel.
    pub fn target(&self) -> Target {
        match self {
            Self::Ticket(i) => {
                // A helper's permission prompt opens its own terminal (d0133 audit 3).
                let piece = i
                    .piece
                    .as_ref()
                    .filter(|w| w.kind == otaq_core::domain::PieceWaitKind::NeedsYou)
                    .map(|w| w.label.clone());
                Target::Ticket {
                    project: i.project.clone(),
                    key: i.key.to_string(),
                    // A ticket waiting for your review opens on Overview: what the agent did, then the checker.
                    tab: if i.group == NeedsYouGroup::Review {
                        Content::Overview
                    } else if i.status == otaq_core::domain::Status::AsksYou
                        && i.question.is_some()
                        && i.piece.is_none()
                    {
                        // A question is answered where it shows first: the ticket's Overview.
                        Content::Overview
                    } else if piece.is_none()
                        && matches!(i.status, Status::StartInterrupted | Status::DeliveryStopped)
                    {
                        // A start that failed or a Delivery that stopped (one that kept its place reads as Delivery
                        // stopped here) has nothing to answer in a terminal: its reason and Retry are on Overview. A
                        // session prompt drawn over the stop reads as Needs you and still opens that terminal.
                        Content::Overview
                    } else {
                        // Session, on the side that needs you (the check's while it asks); an Interrupted or Resume
                        // failed ticket's Resume, Retry and Start from scratch are there too.
                        session_tab::lands_on(i.status)
                    },
                    piece,
                }
            }
            Self::Agent(a) => Target::Agent {
                project: a.project.clone(),
                agent: a.agent.clone(),
            },
        }
    }

    /// Whether it is what the page shows now.
    fn is(&self, open: &Open) -> bool {
        match (self.target(), open) {
            (Target::Ticket { key, .. }, Open::Ticket { key: shown }) => &key == shown,
            (Target::Agent { agent, .. }, Open::Agent { agent: shown }) => &agent == shown,
            _ => false,
        }
    }
}

/// Every item of every project, in the strip's order: the service's queue order (by group, then the tickets that
/// block more, the oldest first; d0016), with the waiting Project agents after the tickets of the first group
/// (NYS-02).
pub fn items(list: &NeedsYouList) -> Vec<Item> {
    let at = list
        .items
        .iter()
        .position(|i| i.group != NeedsYouGroup::Family)
        .unwrap_or(list.items.len());
    let ticket = |i: &NeedsYouItem| Item::Ticket(Box::new(i.clone()));
    list.items[..at]
        .iter()
        .map(ticket)
        .chain(
            list.project_agents
                .iter()
                .map(|a| Item::Agent(Box::new(a.clone()))),
        )
        .chain(list.items[at..].iter().map(ticket))
        .collect()
}

/// The projects in the rail's order, by key (the service lists every project in its counts).
pub fn project_order(list: &NeedsYouList) -> Vec<String> {
    list.counts
        .projects
        .iter()
        .map(|p| p.project.clone())
        .collect()
}

/// What opening an item shows. `StripTarget` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(rename = "StripTarget")]
pub enum Target {
    /// A ticket on `tab`; on Session, `piece` names the helper whose terminal opens ("40.3", d0133 audit 3).
    Ticket {
        project: String,
        key: String,
        tab: Content,
        piece: Option<String>,
    },
    /// A plain Project agent in the panel.
    Agent { project: String, agent: String },
}

/// What the page shows now, which Next moves on from. `StripOpen` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(rename = "StripOpen")]
pub enum Open {
    Ticket { key: String },
    Agent { agent: String },
}

/// Where Next goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<'a> {
    /// An item of this project.
    Here(&'a Item),
    /// This project's last item is behind: the next project with items, its count and its first item.
    Elsewhere {
        name: &'a str,
        count: usize,
        first: &'a Item,
    },
}

impl<'a> Step<'a> {
    pub fn item(self) -> &'a Item {
        match self {
            Self::Here(item) | Self::Elsewhere { first: item, .. } => item,
        }
    }
}

/// **Next** (NYS-02) from `open` in `project`: the item after it in this project; after the last (or with none here),
/// the first item of the next project in `order` that has any; with nothing elsewhere, this project's first again.
/// `None` when nothing waits anywhere.
pub fn next<'a>(
    items: &'a [Item],
    project: &str,
    open: Option<&Open>,
    order: &[String],
) -> Option<Step<'a>> {
    let here: Vec<&Item> = items.iter().filter(|i| i.project() == project).collect();
    let at = open.and_then(|o| here.iter().position(|i| i.is(o)));
    let after = match at {
        Some(n) => here.get(n + 1),
        None => here.first(),
    };
    if let Some(item) = after {
        return Some(Step::Here(item));
    }
    elsewhere(items, project, order).or_else(|| here.first().map(|i| Step::Here(i)))
}

/// The next project after `project` (in `order`, wrapping) that has items.
fn elsewhere<'a>(items: &'a [Item], project: &str, order: &[String]) -> Option<Step<'a>> {
    let start = order.iter().position(|p| p == project).map_or(0, |n| n + 1);
    let len = order.len();
    (0..len)
        .map(|n| &order[(start + n) % len])
        .filter(|p| p.as_str() != project)
        .find_map(|p| {
            let mut theirs = items.iter().filter(|i| i.project() == p);
            let first = theirs.next()?;
            Some(Step::Elsewhere {
                name: first.project_name(),
                count: 1 + theirs.count(),
                first,
            })
        })
}

/// A chip's colours, after the status legend: turquoise needs you, red failed, the check's blue, the agents' violet,
/// paused grey. `StripTone` on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "StripTone")]
pub enum Tone {
    Attn,
    Error,
    Review,
    Investigate,
    Paused,
    Approved,
}

/// One item's chip (`s24-03`): its key and a short reason ("SHOP-22 allow a command"); the hover says it whole.
/// `StripChip` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "StripChip")]
pub struct Chip {
    /// "SHOP-22", "Agent".
    pub label: String,
    /// "allow a command", "a question", "decide", "your check".
    pub reason: String,
    pub icon: IconName,
    pub tone: Tone,
    /// The hover: the key, the title and the service's reason ("SHOP-22 Fix flaky login redirect · permission: …").
    pub title: String,
    pub target: Target,
    /// A helper's question the agent in charge passed on (d0133, `s30-02`): the chip opens this first.
    pub asks: Option<AsksPopover>,
    /// A Project agent's question (OTQ-9, d0119): the chip opens it with its answer options, or a free-text box.
    pub agent_asks: Option<crate::view_models::agent_question::AgentQuestion>,
    /// "Open in the agent panel", under the agent's question in its popover: the panel shows the question whole,
    /// above its terminal. `None` without a question.
    pub open_in_panel: Option<String>,
}

/// The link under a Project agent's question in the strip's popover.
pub const OPEN_IN_PANEL: &str = "Open in the agent panel";

/// The passed-on question's popover (`s30-02` "A helper's question comes to you"): the question, drawn as every agent
/// question is (its first line asks, the rest is context), the agent in charge's note, **Answer 40.2…** (the
/// ticket's Overview, where the question reads whole) and **Open in the ticket**. `StripAsks` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "StripAsks")]
pub struct AsksPopover {
    /// "SHOP-40 · 40.2 asks".
    pub title: String,
    /// The question's first line: "Keep the heart filled after sign-out?"
    pub line: String,
    /// Everything after its first line; `None` for a question of one line.
    pub context: Option<String>,
    /// "The agent in charge passed this to you: it's a product question the plan doesn't answer."
    pub note: Option<String>,
    /// "Answer 40.2…": the ticket's answer box, on Overview.
    pub answer: String,
    pub answer_target: Target,
    /// "Open in the ticket": the helper's terminal.
    pub open: String,
    pub open_target: Target,
}

/// The popover of a ticket whose helper's question was passed on to the user; `None` otherwise.
fn asks_popover(item: &NeedsYouItem) -> Option<AsksPopover> {
    use otaq_core::domain::PieceWaitKind;
    let wait = item
        .piece
        .as_ref()
        .filter(|w| w.kind == PieceWaitKind::Asks)?;
    let prefix = format!("{} asks: ", wait.label);
    let question = wait
        .line
        .strip_prefix(&prefix)
        .unwrap_or(&wait.line)
        .trim()
        .to_owned();
    let mut question_chars = question.chars();
    let question: String = match question_chars.next() {
        Some(first) => first.to_uppercase().chain(question_chars).collect(),
        None => question,
    };
    let (line, context) = crate::view_models::answer_options::split_question(&question);
    let ticket = |tab: Content, piece: Option<String>| Target::Ticket {
        project: item.project.clone(),
        key: item.key.to_string(),
        tab,
        piece,
    };
    Some(AsksPopover {
        title: wait.chip.clone(),
        line,
        context,
        note: wait.note.as_deref().map(|n| {
            let n = n.trim().trim_end_matches('.');
            format!("The agent in charge {n}.")
        }),
        answer: format!("Answer {}\u{2026}", wait.label),
        answer_target: ticket(Content::Overview, None),
        open: "Open in the ticket".to_owned(),
        open_target: ticket(Content::Agent, Some(wait.label.clone())),
    })
}

/// A Your review chip's reason ("SHOP-18 ready").
pub const READY: &str = "ready";

/// The groups of 0016's queue. `StripGroupId` on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "StripGroupId")]
pub enum GroupId {
    NeedsYou,
    Interrupted,
    Checks,
}

/// One group: its head ("Needs you · 3", "Interrupted · 3", "Your review · 1") and its chips. `StripGroup` on
/// the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "StripGroup")]
pub struct Group {
    pub id: GroupId,
    pub icon: IconName,
    pub tone: Tone,
    pub title: String,
    pub chips: Vec<Chip>,
    /// "Resume all" on Interrupted while a session can be resumed (d0045): it asks first.
    pub resume_all: Option<&'static str>,
}

/// Next (⌘J): "Next", or "Next · billing-api, 1" when it goes to another project (then the accent button).
/// `StripNext` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "StripNext")]
pub struct NextButton {
    pub label: String,
    pub icon: IconName,
    /// The user's key for it; `None` once it was removed.
    pub keys: Option<String>,
    /// It goes to another project.
    pub elsewhere: bool,
}

/// "Needs you · 0 here" (`s24-12`), and "You’re through shop-web’s items." when another project has some.
/// `StripEmpty` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "StripEmpty")]
pub struct Empty {
    pub icon: IconName,
    pub title: &'static str,
    pub text: Option<String>,
}

/// The strip. `StripView` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "StripView")]
pub struct View {
    pub groups: Vec<Group>,
    pub empty: Option<Empty>,
    pub next: Option<NextButton>,
}

/// The strip of `project` (`project_name` for the empty text) with `open` shown, the projects in the rail's order and
/// the user's key for Next.
pub fn view(
    items: &[Item],
    project: &str,
    project_name: &str,
    open: Option<&Open>,
    order: &[String],
    keys: Option<&str>,
) -> View {
    let here: Vec<&Item> = items.iter().filter(|i| i.project() == project).collect();
    let in_group = |g: NeedsYouGroup| here.iter().copied().filter(move |i| i.group() == g);
    let mut groups = Vec::new();
    let needs_you: Vec<Chip> = in_group(NeedsYouGroup::Family).filter_map(chip).collect();
    if !needs_you.is_empty() {
        groups.push(Group {
            id: GroupId::NeedsYou,
            icon: IconName::Hand,
            tone: Tone::Attn,
            title: format!("Needs you \u{b7} {}", needs_you.len()),
            chips: needs_you,
            resume_all: None,
        });
    }
    let stopped: Vec<&Item> = in_group(NeedsYouGroup::Stopped).collect();
    if !stopped.is_empty() {
        let resumable = stopped
            .iter()
            .any(|i| matches!(i, Item::Ticket(t) if t.status == Status::Interrupted));
        groups.push(Group {
            id: GroupId::Interrupted,
            icon: IconName::CirclePause,
            tone: Tone::Paused,
            title: format!("Interrupted \u{b7} {}", stopped.len()),
            // Interrupted sessions are counted in the head and resumed together; the rest keep a chip.
            chips: stopped.into_iter().filter_map(chip).collect(),
            resume_all: resumable.then_some("Resume all"),
        });
    }
    // Your review: each is ready for you; the sheet says what Approve does.
    let checks: Vec<Chip> = in_group(NeedsYouGroup::Review)
        .filter_map(chip)
        .map(|c| Chip {
            reason: READY.to_owned(),
            ..c
        })
        .collect();
    if !checks.is_empty() {
        groups.push(Group {
            id: GroupId::Checks,
            icon: IconName::UserCheck,
            tone: Tone::Review,
            title: format!("Your review \u{b7} {}", checks.len()),
            chips: checks,
            resume_all: None,
        });
    }
    let step = next(items, project, open, order);
    let next_button = step.map(|step| match step {
        Step::Here(_) => NextButton {
            label: "Next".to_owned(),
            icon: IconName::ArrowRight,
            keys: keys.map(str::to_owned),
            elsewhere: false,
        },
        Step::Elsewhere { name, count, .. } => NextButton {
            label: format!("Next \u{b7} {name}, {count}"),
            icon: IconName::ArrowRight,
            keys: keys.map(str::to_owned),
            elsewhere: true,
        },
    });
    // With nothing needing the user anywhere the strip isn't shown: no groups, no Next, no empty line. Only another
    // project's items keep it, to say this one is done and offer Next.
    let empty =
        (here.is_empty() && next_button.as_ref().is_some_and(|n| n.elsewhere)).then(|| Empty {
            icon: IconName::CircleCheck,
            title: "Needs you \u{b7} 0 here",
            text: Some(format!(
                "You\u{2019}re through {project_name}\u{2019}s items."
            )),
        });
    View {
        groups,
        empty,
        next: next_button,
    }
}

/// An item's chip; `None` for an interrupted session, which Resume all covers.
fn chip(item: &Item) -> Option<Chip> {
    match item {
        Item::Ticket(t) => ticket_chip(t, item.target()),
        Item::Agent(a) => Some(agent_chip(a, item.target())),
    }
}

/// A ticket item's chip, which the status icon's lines share (d0139); `None` for an interrupted session.
pub(crate) fn ticket_chip(item: &NeedsYouItem, target: Target) -> Option<Chip> {
    let status = item.interrupted_from.unwrap_or(item.status);
    let asks = (
        IconName::MessageCircleQuestionMark,
        Tone::Attn,
        "a question".to_owned(),
    );
    let (icon, tone, reason) = if let Some(wait) = item
        .piece
        .as_ref()
        .filter(|_| matches!(item.status, Status::AsksYou | Status::NeedsYou))
    {
        // A helper waits (d0133 audit 3): "SHOP-40 · 40.2 asks", "SHOP-40 · 40.3 needs you".
        let reason = wait
            .chip
            .strip_prefix(&format!("{} \u{b7} ", item.key))
            .unwrap_or(&wait.chip)
            .to_owned();
        match wait.kind {
            otaq_core::domain::PieceWaitKind::Asks => (asks.0, asks.1, reason),
            otaq_core::domain::PieceWaitKind::NeedsYou => (IconName::Hand, Tone::Attn, reason),
        }
    } else if item.message.is_some() {
        asks
    } else if item.missing_skill.is_some() {
        // A stage held because its tool doesn't have its skill: the chip opens the ticket, where Check again is.
        (
            IconName::CircleAlert,
            Tone::Error,
            "missing skill".to_owned(),
        )
    } else if let Some(why) = item
        .stopped
        .as_ref()
        .filter(|_| item.status == Status::Idle)
    {
        // Its tool stopped on an error: red, as the card, with the reason ("stopped · login expired").
        (
            IconName::CircleX,
            Tone::Error,
            format!("stopped \u{b7} {why}"),
        )
    } else if item.group == NeedsYouGroup::Review {
        let reason = match item.waiting_in.as_ref().and_then(|w| w.delivers) {
            Some(Delivers::Pr) => "open the PR",
            Some(Delivers::Local) => "merge it",
            Some(Delivers::Either) => "deliver it",
            None => "your check",
        };
        (IconName::UserCheck, Tone::Review, reason.to_owned())
    } else {
        match status {
            // Its tool stopped at its own sign-in screen (decision 118): its reason says which tool.
            Status::NeedsYou | Status::CheckerNeedsYou
                if otaq_core::signals::sign_in_screen::is_prompt(&item.reason) =>
            {
                (IconName::Hand, Tone::Attn, "sign in".to_owned())
            }
            // Its tool stopped at its own folder-trust prompt (decision 142).
            Status::NeedsYou | Status::CheckerNeedsYou
                if otaq_core::signals::sign_in_screen::is_trust_prompt(&item.reason) =>
            {
                (IconName::Hand, Tone::Attn, "trust the folder".to_owned())
            }
            Status::NeedsYou | Status::CheckerNeedsYou => {
                (IconName::Hand, Tone::Attn, "allow a command".to_owned())
            }
            Status::AsksYou => asks,
            Status::Idle => (IconName::Hand, Tone::Attn, "idle".to_owned()),
            Status::CheckFailed | Status::CheckNoResult => {
                (IconName::CircleX, Tone::Error, "decide".to_owned())
            }
            Status::DeliveryStopped => (IconName::CircleX, Tone::Error, "merge stopped".to_owned()),
            Status::StartInterrupted => (IconName::CircleX, Tone::Error, "start failed".to_owned()),
            Status::ResumeFailed => (IconName::CircleX, Tone::Error, "resume failed".to_owned()),
            Status::ParentClosed => (
                IconName::CirclePause,
                Tone::Paused,
                "parent closed".to_owned(),
            ),
            // A ticket whose helpers were working too is one item with its own Resume panel (d0133 audit 5).
            Status::Interrupted if !item.helpers_to_resume.is_empty() => (
                IconName::CirclePause,
                Tone::Paused,
                "interrupted".to_owned(),
            ),
            // An interrupted session: Resume all's.
            _ => return None,
        }
    };
    Some(Chip {
        label: item.key.to_string(),
        reason,
        icon,
        tone,
        title: format!(
            "{} {} \u{b7} {}",
            item.key,
            item.title,
            tooltip_text(&item.reason)
        ),
        target,
        asks: asks_popover(item),
        agent_asks: None,
        open_in_panel: None,
    })
}

pub(crate) fn agent_chip(a: &AgentNeedsYou, target: Target) -> Chip {
    let reason = match a.status {
        Status::NeedsYou => "allow a command",
        _ => "a question",
    };
    let agent_asks = a
        .question
        .as_ref()
        .filter(|_| a.status == Status::AsksYou)
        .map(|q| crate::view_models::agent_question::of(&a.project, &a.agent, &a.name, q));
    Chip {
        label: "Agent".to_owned(),
        reason: reason.to_owned(),
        icon: IconName::Bot,
        tone: Tone::Investigate,
        title: format!("Noyan \u{b7} {} \u{b7} {}", a.name, tooltip_text(&a.reason)),
        target,
        asks: None,
        open_in_panel: agent_asks.as_ref().map(|_| OPEN_IN_PANEL.to_owned()),
        agent_asks,
    }
}

/// One ticket of the Resume all confirmation. `ResumeTicket` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ResumeTicket")]
pub struct ResumeTicket {
    pub key: String,
    pub title: String,
}

/// The Resume all confirmation (*10 → Resume all · confirm*): what it resumes and what it leaves out. Its confirm
/// resumes; nothing resumes without it (d0045). `ResumeAllDialog` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ResumeAllDialog")]
pub struct ResumeAllDialog {
    /// "Resume 1 interrupted session?"
    pub title: String,
    pub text: &'static str,
    pub included: Vec<ResumeTicket>,
    /// "Not included: SHOP-28 Cart badge count. …" when Start interrupted tickets wait too.
    pub not_included: Option<String>,
    pub cancel: &'static str,
    pub cancel_hint: &'static str,
    /// "Resume 1".
    pub confirm: String,
}

/// Resume all's confirmation for `project`'s items (every project's for `None`, the banner's); `None` when no session
/// is left to resume.
pub fn resume_all_dialog(items: &[Item], project: Option<&str>) -> Option<ResumeAllDialog> {
    let tickets = |status: Status| -> Vec<&NeedsYouItem> {
        items
            .iter()
            .filter(|i| project.is_none_or(|p| i.project() == p))
            .filter_map(|i| match i {
                Item::Ticket(t) if t.status == status => Some(&**t),
                _ => None,
            })
            .collect()
    };
    let included: Vec<ResumeTicket> = tickets(Status::Interrupted)
        .into_iter()
        .map(|t| ResumeTicket {
            key: t.key.to_string(),
            title: t.title.clone(),
        })
        .collect();
    if included.is_empty() {
        return None;
    }
    let n = included.len();
    let plural = if n == 1 { "session" } else { "sessions" };
    let left_out: Vec<String> = tickets(Status::StartInterrupted)
        .into_iter()
        .map(|t| format!("{} {}", t.key, t.title))
        .collect();
    let not_included = (!left_out.is_empty()).then(|| {
        let why = if left_out.len() == 1 {
            "Its start never finished, so there\u{2019}s no session to resume. Use Retry start on its card."
        } else {
            "Their starts never finished, so there\u{2019}s no session to resume. Use Retry start on their cards."
        };
        format!("Not included: {}. {why}", left_out.join(", "))
    });
    Some(ResumeAllDialog {
        title: format!("Resume {n} interrupted {plural}?"),
        text: "Each session continues in its own worktree. This starts agents, so it uses tokens.",
        included,
        not_included,
        cancel: "Cancel",
        cancel_hint: "cancel",
        confirm: format!("Resume {n}"),
    })
}

/// One drawn state of the strip for the Gallery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "StripGalleryState")]
pub struct GalleryState {
    pub label: &'static str,
    pub view: View,
}

/// The strip's states for the Gallery (`gallery.needs_you_strip`): the example's shop-web (`s24-03`), every group
/// (`s24-12`), "Needs you · 0 here" with Next to billing-api, and nothing anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "StripGallery")]
pub struct Gallery {
    pub states: Vec<GalleryState>,
}

pub fn gallery() -> Gallery {
    use samples::*;
    let order = vec!["SHOP".to_owned(), "BILL".to_owned()];
    let keys = Some("\u{2318}J");
    let shop = shop_web();
    let mut every = shop.clone();
    every.extend(every_group());
    let only_bill = vec![bill_7()];
    let draw =
        |items: &[Item], project: &str, name: &str| view(items, project, name, None, &order, keys);
    Gallery {
        states: vec![
            GalleryState {
                label: "shop-web · Needs you · 4 (s24-03)",
                view: draw(&shop, "SHOP", "shop-web"),
            },
            GalleryState {
                label: "Every group (s24-12)",
                view: draw(&every, "SHOP", "shop-web"),
            },
            GalleryState {
                label: "Needs you · 0 here · Next to billing-api (s24-12)",
                view: draw(&only_bill, "SHOP", "shop-web"),
            },
            GalleryState {
                label: "Nothing needs you anywhere",
                view: draw(&[], "SHOP", "shop-web"),
            },
        ],
    }
}

/// The example's items (`tickets/m38-tickets.md` → The example), for the Gallery and the tests.
pub mod samples {
    use otaq_core::board::needs_you::{NeedsYouGroup, NeedsYouItem, WaitingIn};
    use otaq_core::board::questions::HumanQuestion;
    use otaq_core::domain::Status;
    use otaq_core::project_agents::AgentNeedsYou;

    use super::Item;

    pub fn ticket(key: &str, title: &str, status: Status, reason: &str) -> NeedsYouItem {
        let project = key.split('-').next().unwrap_or_default().to_owned();
        let project_name = match project.as_str() {
            "BILL" => "billing-api",
            _ => "shop-web",
        };
        NeedsYouItem {
            group: otaq_core::board::needs_you::group_of(status).unwrap_or(NeedsYouGroup::Family),
            project,
            project_name: project_name.into(),
            id: key.into(),
            key: key.parse().expect("key"),
            title: title.into(),
            status,
            interrupted_from: None,
            question: None,
            reason: reason.into(),
            since: 0,
            age_ms: 0,
            blocked: 0,
            message: None,
            fix_model: None,
            waiting_in: None,
            piece: None,
            helpers_to_resume: Vec::new(),
            missing_skill: None,
            stopped: None,
        }
    }

    pub fn item(t: NeedsYouItem) -> Item {
        Item::Ticket(Box::new(t))
    }

    /// shop-web as `s24-03` draws it: SHOP-22 allow a command, SHOP-12 a question, SHOP-32 decide, SHOP-18 your check.
    pub fn shop_web() -> Vec<Item> {
        let mut check = ticket(
            "SHOP-18",
            "Checkout API",
            Status::WaitingForYou,
            "your check · passed Security",
        );
        check.waiting_in = Some(WaitingIn {
            stage: "review".into(),
            name: "Review".into(),
            rank: 10,
            delivers: None,
        });
        vec![
            item(ticket(
                "SHOP-22",
                "Fix flaky login redirect",
                Status::NeedsYou,
                "permission: allow rm -rf .next && pnpm build",
            )),
            item(ticket(
                "SHOP-12",
                "Add dark mode toggle",
                Status::AsksYou,
                "asks: follow the system setting?",
            )),
            item(ticket(
                "SHOP-32",
                "Address autocomplete",
                Status::CheckFailed,
                "Security failed 3 times · unescaped SQL",
            )),
            item(check),
        ]
    }

    /// What `s24-12` adds: SHOP-44's question, a waiting Project agent and three interrupted sessions (the checks
    /// are shop-web's).
    pub fn every_group() -> Vec<Item> {
        let mut passed = ticket(
            "SHOP-44",
            "Share link",
            Status::AsksYou,
            "asks: Should the share link expire?",
        );
        passed.question = Some(HumanQuestion {
            id: "q4".into(),
            text: "Should the share link expire?".into(),
            options: Vec::new(),
            recommended: Vec::new(),
            multiple: false,
            notes: Vec::new(),
            asked_at: 0,
            send_back: None,
        });
        let interrupted = |key: &str, title: &str| {
            item(ticket(
                key,
                title,
                Status::Interrupted,
                "session ended by restart",
            ))
        };
        vec![
            item(passed),
            Item::Agent(Box::new(agent())),
            interrupted("SHOP-33", "Shipping estimate"),
            interrupted("SHOP-29", "Coupon field"),
            interrupted("SHOP-30", "Order history page"),
        ]
    }

    /// A plain Project agent waiting with a question.
    pub fn agent() -> AgentNeedsYou {
        AgentNeedsYou {
            project: "SHOP".into(),
            project_name: "shop-web".into(),
            agent: "pa3".into(),
            name: "Checkout slowness".into(),
            status: Status::AsksYou,
            reason: "asks: Add an index on orders.created_at?".into(),
            question: Some(HumanQuestion {
                id: "pq1".into(),
                text: "Add an index on orders.created_at?".into(),
                options: vec!["Add the index".into(), "Leave it".into()],
                recommended: vec![1],
                multiple: false,
                notes: vec![
                    Some("Checkout's slow query drops from 900 ms to 20 ms; one migration.".into()),
                    Some("Nothing to migrate, but checkout stays slow on big carts.".into()),
                ],
                asked_at: 0,
                send_back: None,
            }),
            since: 0,
        }
    }

    /// billing-api's one item: BILL-7 asks "keep the old template?".
    pub fn bill_7() -> Item {
        item(ticket(
            "BILL-7",
            "Invoice PDF export",
            Status::AsksYou,
            "asks: keep the old template?",
        ))
    }
}

#[cfg(test)]
mod tests {
    use otaq_core::attention::needs_you::{NeedsYouCounts, NeedsYouList};

    use super::samples::*;
    use super::*;

    const ORDER: [&str; 3] = ["SHOP", "BILL", "NOTE"];

    fn order() -> Vec<String> {
        ORDER.iter().map(|p| (*p).to_owned()).collect()
    }

    fn draw(items: &[Item], open: Option<&Open>) -> View {
        view(items, "SHOP", "shop-web", open, &order(), Some("\u{2318}J"))
    }

    fn chips(group: &Group) -> Vec<String> {
        group
            .chips
            .iter()
            .map(|c| format!("{} {}", c.label, c.reason))
            .collect()
    }

    /// An agent whose tool stopped on an error is red in Needs you with the reason, as its card; a plain Idle stays
    /// turquoise "idle".
    #[test]
    fn a_tool_error_is_a_red_chip_with_its_reason() {
        let mut t = ticket(
            "SHOP-1",
            "Tidy the README",
            Status::Idle,
            "idle \u{b7} stopped on an error: \u{201c}Login expired\u{201d}",
        );
        t.stopped = Some("login expired".into());
        let target = item(t.clone()).target();
        let chip = ticket_chip(&t, target.clone()).unwrap();
        assert_eq!(chip.reason, "stopped \u{b7} login expired");
        assert_eq!(chip.tone, Tone::Error);
        assert_eq!(chip.icon, IconName::CircleX);
        t.stopped = None;
        let chip = ticket_chip(&t, target).unwrap();
        assert_eq!((chip.reason.as_str(), chip.tone), ("idle", Tone::Attn));
    }

    /// A long waiting prompt (a whole SKILL.md written in one command) is cut with "…" in the chip's hover, as Edit
    /// flow's Needs you line cuts it; a short one shows whole.
    #[test]
    fn a_chips_hover_caps_a_long_prompt_like_edit_flows() {
        let long = format!(
            "permission: Run command: {}",
            "line of the skill ".repeat(200)
        );
        let t = ticket("SHOP-31", "Retest4", Status::NeedsYou, &long);
        let title = ticket_chip(&t, item(t.clone()).target()).unwrap().title;
        let lead = "SHOP-31 Retest4 \u{b7} ";
        assert!(title.starts_with(lead), "{title}");
        assert!(title.ends_with('\u{2026}'), "{title}");
        assert_eq!(
            title.chars().count(),
            lead.chars().count() + tooltip_text(&long).chars().count()
        );
        assert!(
            title.chars().count() <= lead.chars().count() + 601,
            "{title}"
        );

        let mut a = agent();
        a.status = Status::NeedsYou;
        a.reason = long.clone();
        let title = agent_chip(&a, item(t).target()).title;
        assert!(title.ends_with('\u{2026}'), "{title}");
        assert!(title.chars().count() < 700, "{title}");

        // Decision 118: an agent at its tool's own sign-in screen reads "sign in".
        let sign_in = ticket(
            "SHOP-23",
            "Order email",
            Status::NeedsYou,
            "Codex needs you to sign in",
        );
        let chip = ticket_chip(&sign_in, item(sign_in.clone()).target()).unwrap();
        assert_eq!(chip.reason, "sign in");
        assert_eq!(chip.tone, Tone::Attn);
        // Decision 142: one at its tool's own folder-trust prompt reads "trust the folder".
        let trust = ticket(
            "SHOP-24",
            "Order email",
            Status::NeedsYou,
            "Claude Code needs you to trust this folder",
        );
        let chip = ticket_chip(&trust, item(trust.clone()).target()).unwrap();
        assert_eq!(chip.reason, "trust the folder");
        assert_eq!(chip.tone, Tone::Attn);
        // The same for a checker (its line is the prompt itself, as an agent's).
        let mut checker_trust = trust.clone();
        checker_trust.status = Status::CheckerNeedsYou;
        let chip = ticket_chip(&checker_trust, item(checker_trust.clone()).target()).unwrap();
        assert_eq!(chip.reason, "trust the folder");
        let mut checker_sign_in = sign_in.clone();
        checker_sign_in.status = Status::CheckerNeedsYou;
        let chip = ticket_chip(&checker_sign_in, item(checker_sign_in.clone()).target()).unwrap();
        assert_eq!(chip.reason, "sign in");

        let short = ticket(
            "SHOP-22",
            "Fix flaky login",
            Status::NeedsYou,
            "permission: x",
        );
        assert_eq!(
            ticket_chip(&short, item(short.clone()).target())
                .unwrap()
                .title,
            "SHOP-22 Fix flaky login \u{b7} permission: x"
        );
    }

    /// OTQ-9: an open question (no options) is a free-text box; a permission prompt has no popover.
    #[test]
    fn a_project_agents_open_question_and_its_permission_prompt() {
        let target = Target::Agent {
            project: "SHOP".into(),
            agent: "pa3".into(),
        };
        let mut a = agent();
        a.question.as_mut().unwrap().options.clear();
        a.question.as_mut().unwrap().recommended.clear();
        a.question.as_mut().unwrap().notes.clear();
        let chip = agent_chip(&a, target.clone());
        let asks = chip.agent_asks.expect("the open question");
        assert!(asks.answer.rows.is_empty());
        assert_eq!(asks.answer.other_placeholder, "Type your answer");
        a.status = Status::NeedsYou;
        a.question = None;
        let chip = agent_chip(&a, target);
        assert_eq!(chip.reason, "allow a command");
        assert_eq!(chip.agent_asks, None);
        assert_eq!(chip.open_in_panel, None);
    }

    /// d0133 (`s30-02`): a helper's wait is its ticket's one chip, in the queue's place (d0016): "SHOP-40 · 40.2 asks"
    /// with the popover (the question, the agent in charge's note, Answer 40.2…, Open in the ticket), "SHOP-40 · 40.3
    /// needs you" opening 40.3's terminal, and "SHOP-40 interrupted" when helpers were working.
    #[test]
    fn a_helpers_wait_is_its_tickets_chip() {
        use crate::view_models::pieces::fixtures::waiting;
        let with = |asks: bool| {
            let status = if asks {
                Status::AsksYou
            } else {
                Status::NeedsYou
            };
            let mut t = ticket("SHOP-40", "Wishlist", status, "…");
            t.piece = Some(waiting(asks).0);
            item(t)
        };
        let items = [
            item(ticket(
                "SHOP-22",
                "Fix flaky login",
                Status::NeedsYou,
                "permission: x",
            )),
            with(true),
        ];
        let v = draw(&items, None);
        assert_eq!(
            chips(&v.groups[0]),
            ["SHOP-22 allow a command", "SHOP-40 40.2 asks"]
        );
        let asks = v.groups[0].chips[1].asks.clone().expect("the popover");
        assert_eq!(asks.title, "SHOP-40 · 40.2 asks");
        assert_eq!(asks.line, "Keep the heart filled after sign-out?");
        assert_eq!(asks.context, None);
        assert_eq!(
            asks.note.as_deref(),
            Some(
                "The agent in charge passed this to you: it’s a product question the plan doesn’t answer."
            )
        );
        assert_eq!(
            (asks.answer.as_str(), asks.open.as_str()),
            ("Answer 40.2…", "Open in the ticket")
        );
        assert!(matches!(
            asks.answer_target,
            Target::Ticket {
                tab: Content::Overview,
                piece: None,
                ..
            }
        ));
        assert!(matches!(
            asks.open_target,
            Target::Ticket { tab: Content::Agent, piece: Some(ref p), .. } if p == "40.2"
        ));
        assert_eq!(v.groups[0].chips[0].asks, None);

        // A long passed-on question: its first line asks, the rest is its context, as everywhere a question shows.
        let mut long = ticket("SHOP-40", "Wishlist", Status::AsksYou, "…");
        let mut wait = waiting(true).0;
        wait.line = "40.2 asks: keep the heart filled after sign-out?\n\nThe wishlist forgets guests' items today.\n- \
                     Keep: a cookie\n- Clear: nothing stored"
            .into();
        long.piece = Some(wait);
        let v = draw(&[item(long)], None);
        let asks = v.groups[0].chips[0].asks.clone().expect("the popover");
        assert_eq!(asks.line, "Keep the heart filled after sign-out?");
        assert_eq!(
            asks.context.as_deref(),
            Some(
                "The wishlist forgets guests' items today.\n- Keep: a cookie\n- Clear: nothing stored"
            )
        );

        let v = draw(&[with(false)], None);
        assert_eq!(chips(&v.groups[0]), ["SHOP-40 40.3 needs you"]);
        assert!(matches!(
            v.groups[0].chips[0].target,
            Target::Ticket { tab: Content::Agent, piece: Some(ref p), .. } if p == "40.3"
        ));

        let mut stopped = ticket(
            "SHOP-40",
            "Wishlist",
            Status::Interrupted,
            "session interrupted",
        );
        stopped.helpers_to_resume = vec!["40.2".into(), "40.3".into()];
        let alone = ticket(
            "SHOP-33",
            "Shipping estimate",
            Status::Interrupted,
            "session interrupted",
        );
        let v = draw(&[item(stopped), item(alone)], None);
        assert_eq!(v.groups[0].title, "Interrupted · 2");
        assert_eq!(chips(&v.groups[0]), ["SHOP-40 interrupted"]);
    }

    fn open_ticket(key: &str) -> Open {
        Open::Ticket { key: key.into() }
    }

    /// NYS-01 (`s24-03`): the open project's items as chips with a short reason, in the queue's order; the checks
    /// after what needs you.
    #[test]
    fn the_example_strip_has_its_chips_in_order() {
        let mut items = shop_web();
        items.push(bill_7());
        let v = draw(&items, None);
        let ids: Vec<GroupId> = v.groups.iter().map(|g| g.id).collect();
        assert_eq!(ids, [GroupId::NeedsYou, GroupId::Checks]);
        assert_eq!(v.groups[0].title, "Needs you \u{b7} 3");
        assert_eq!(
            chips(&v.groups[0]),
            [
                "SHOP-22 allow a command",
                "SHOP-12 a question",
                "SHOP-32 decide"
            ]
        );
        assert_eq!(
            (v.groups[0].chips[0].icon, v.groups[0].chips[0].tone),
            (IconName::Hand, Tone::Attn)
        );
        assert_eq!(v.groups[0].chips[2].tone, Tone::Error);
        // Your review sits in the strip too, each chip "ready".
        assert_eq!(v.groups[1].title, "Your review \u{b7} 1");
        assert_eq!(chips(&v.groups[1]), ["SHOP-18 ready"]);
        // A ticket in Review opens on Overview, not on Changes.
        assert_eq!(
            v.groups[1].chips[0].target,
            Target::Ticket {
                project: "SHOP".into(),
                key: "SHOP-18".into(),
                tab: Content::Overview,
                piece: None,
            }
        );
        assert_eq!(
            v.groups[0].chips[0].title,
            "SHOP-22 Fix flaky login redirect \u{b7} permission: allow rm -rf .next && pnpm build"
        );
        // Not billing-api's: the strip is about the board in view (d0114).
        assert!(
            v.groups
                .iter()
                .all(|g| g.chips.iter().all(|c| !c.label.starts_with("BILL")))
        );
        assert_eq!(v.empty, None);
        let next = v.next.unwrap();
        assert_eq!((next.label.as_str(), next.elsewhere), ("Next", false));
        assert_eq!(next.keys.as_deref(), Some("\u{2318}J"));
    }

    /// NYS-01 (`s24-12`): every group in the queue's order: a passed-on question and a waiting Project agent under
    /// Needs you, "Interrupted · 3" with Resume all and no chips, then
    /// "Your review · 1".
    #[test]
    fn every_group_in_the_queues_order() {
        let mut items = shop_web();
        items.extend(every_group());
        // SHOP-12's question, as the service sends it with the item.
        for i in &mut items {
            if let Item::Ticket(t) = i
                && t.key.to_string() == "SHOP-12"
            {
                t.question = Some(otaq_core::board::questions::HumanQuestion {
                    id: "q12".into(),
                    text: "Should dark mode follow the system setting?".into(),
                    options: Vec::new(),
                    recommended: Vec::new(),
                    multiple: false,
                    notes: Vec::new(),
                    asked_at: 0,
                    send_back: None,
                });
            }
        }
        let list = list(items);
        let v = draw(&super::items(&list), None);
        let titles: Vec<&str> = v.groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Needs you \u{b7} 5",
                "Interrupted \u{b7} 3",
                "Your review \u{b7} 1"
            ]
        );
        assert_eq!(
            chips(&v.groups[0]),
            [
                "SHOP-22 allow a command",
                "SHOP-12 a question",
                "SHOP-32 decide",
                "SHOP-44 a question",
                "Agent a question"
            ]
        );
        // A ticket's question opens on its Overview, where it is answered; a permission prompt on its terminal.
        assert!(matches!(
            v.groups[0].chips[1].target,
            Target::Ticket {
                tab: Content::Overview,
                ..
            }
        ));
        assert!(matches!(
            v.groups[0].chips[0].target,
            Target::Ticket {
                tab: Content::Agent,
                ..
            }
        ));
        let agent = &v.groups[0].chips[4];
        assert_eq!((agent.icon, agent.tone), (IconName::Bot, Tone::Investigate));
        assert_eq!(
            agent.title,
            "Noyan \u{b7} Checkout slowness \u{b7} asks: Add an index on orders.created_at?"
        );
        assert_eq!(
            agent.target,
            Target::Agent {
                project: "SHOP".into(),
                agent: "pa3".into()
            }
        );
        // OTQ-9: its question opens in the chip's popover, answered there like a ticket's.
        let asks = agent.agent_asks.as_ref().expect("the agent's question");
        assert_eq!(asks.title, "Noyan \u{b7} Checkout slowness asks");
        assert_eq!(
            (asks.project.as_str(), asks.agent.as_str()),
            ("SHOP", "pa3")
        );
        assert_eq!(asks.answer.line, "Add an index on orders.created_at?");
        assert_eq!(
            agent.open_in_panel.as_deref(),
            Some("Open in the agent panel")
        );
        assert_eq!(
            asks.answer
                .rows
                .iter()
                .map(|r| (r.label.as_str(), r.recommended, r.picked, r.note.is_some()))
                .collect::<Vec<_>>(),
            [
                ("Add the index", true, true, true),
                ("Leave it", false, false, true),
                ("Something else: type your own answer", false, false, false),
            ]
        );
        assert_eq!(agent.asks, None);
        assert!(v.groups[1].chips.is_empty());
        assert_eq!(v.groups[1].resume_all, Some("Resume all"));
        assert_eq!(v.groups[2].title, "Your review \u{b7} 1");
    }

    /// Start failed and Parent closed keep a chip under Interrupted; Resume all only while a session can resume.
    #[test]
    fn interrupted_without_a_session_keeps_its_chip() {
        let items = vec![
            item(ticket(
                "SHOP-28",
                "Cart badge count",
                Status::StartInterrupted,
                "start failed",
            )),
            item(ticket(
                "SHOP-27",
                "Gift wrap",
                Status::ParentClosed,
                "parent SHOP-26 was closed without merging",
            )),
        ];
        let v = draw(&items, None);
        assert_eq!(v.groups[0].title, "Interrupted \u{b7} 2");
        assert_eq!(
            chips(&v.groups[0]),
            ["SHOP-28 start failed", "SHOP-27 parent closed"]
        );
        assert_eq!(v.groups[0].resume_all, None);
    }

    /// T-0490 (#58; d0045, d0063): after a restart a check interrupted mid-run is under Interrupted (Resume starts a
    /// fresh check); a ticket interrupted while it asked keeps its question with the turquoise items.
    #[test]
    fn an_interrupted_check_is_interrupted_not_a_kept_question() {
        use crate::view_models::card_fixtures;
        use otaq_core::board::needs_you::{ProjectTickets, needs_you_items};
        use otaq_core::board::questions::HumanQuestion;
        use otaq_core::flow::default::VALIDATE;
        use otaq_core::flow::default_flow;

        let mut checking = card_fixtures::ticket("SHOP-15", "Coupon field", Status::Interrupted);
        checking.place = otaq_core::domain::Place::stage_of(VALIDATE);
        checking.interrupted_from = Some(Status::Checking);
        let mut asked = card_fixtures::ticket("SHOP-22", "Login", Status::Interrupted);
        asked.interrupted_from = Some(Status::AsksYou);
        asked.question = Some(HumanQuestion {
            id: "q1".into(),
            text: "Which email provider should I use?".into(),
            options: Vec::new(),
            recommended: Vec::new(),
            multiple: false,
            notes: Vec::new(),
            asked_at: 0,
            send_back: None,
        });
        let flow = default_flow();
        let tickets = [checking, asked];
        let found = needs_you_items(
            &[ProjectTickets {
                key: "SHOP",
                name: "shop-web",
                tickets: &tickets,
                flow: &flow,
            }],
            card_fixtures::NOW,
        );
        let reasons: Vec<(String, NeedsYouGroup, &str)> = found
            .iter()
            .map(|i| (i.key.to_string(), i.group, i.reason.as_str()))
            .collect();
        assert_eq!(
            reasons,
            [
                (
                    "SHOP-22".to_owned(),
                    NeedsYouGroup::Family,
                    "asks: Which email provider should I use?"
                ),
                (
                    "SHOP-15".to_owned(),
                    NeedsYouGroup::Stopped,
                    "session interrupted"
                ),
            ]
        );
        let items: Vec<Item> = found.into_iter().map(item).collect();
        let v = draw(&items, None);
        let heads: Vec<(GroupId, &str)> =
            v.groups.iter().map(|g| (g.id, g.title.as_str())).collect();
        assert_eq!(
            heads,
            [
                (GroupId::NeedsYou, "Needs you \u{b7} 1"),
                (GroupId::Interrupted, "Interrupted \u{b7} 1"),
            ]
        );
        assert_eq!(chips(&v.groups[0]), ["SHOP-22 a question"]);
        assert!(v.groups[1].chips.is_empty());
        assert_eq!(v.groups[1].resume_all, Some("Resume all"));
    }

    /// Where ⌘J and a chip open each kind of item: a terminal only when something waits in it (a prompt, the check's
    /// prompt, a helper's, an Interrupted or Resume failed ticket's Resume); a start that failed or a Delivery that
    /// stopped opens on Overview, where its reason and Retry are (re-test NEW-b4).
    #[test]
    fn each_item_opens_where_its_answer_is() {
        use crate::view_models::pieces::fixtures::waiting;
        use otaq_core::board::questions::HumanQuestion;

        let tab = |t: NeedsYouItem| match item(t).target() {
            Target::Ticket { tab, piece, .. } => (tab, piece),
            Target::Agent { .. } => unreachable!("a ticket"),
        };
        let plain = |status: Status| tab(ticket("SHOP-9", "Search", status, "…"));
        let question = HumanQuestion {
            id: "q1".into(),
            text: "Which email provider should I use?".into(),
            options: Vec::new(),
            recommended: Vec::new(),
            multiple: false,
            notes: Vec::new(),
            asked_at: 0,
            send_back: None,
        };
        let mut asks = ticket("SHOP-9", "Search", Status::AsksYou, "asks: …");
        asks.question = Some(question);

        assert_eq!(tab(asks), (Content::Overview, None));
        assert_eq!(plain(Status::WaitingForYou), (Content::Overview, None));
        assert_eq!(plain(Status::ToDeliver), (Content::Overview, None));
        assert_eq!(plain(Status::StartInterrupted), (Content::Overview, None));
        assert_eq!(plain(Status::DeliveryStopped), (Content::Overview, None));

        assert_eq!(plain(Status::NeedsYou), (Content::Agent, None));
        assert_eq!(plain(Status::Idle), (Content::Agent, None));
        assert_eq!(plain(Status::CheckerNeedsYou), (Content::Check, None));
        assert_eq!(plain(Status::Interrupted), (Content::Agent, None));
        assert_eq!(plain(Status::ResumeFailed), (Content::Agent, None));

        // A helper's permission prompt on a stopped Delivery still opens that helper's terminal.
        let mut helper = ticket("SHOP-40", "Wishlist", Status::DeliveryStopped, "…");
        helper.piece = Some(waiting(false).0);
        assert_eq!(tab(helper), (Content::Agent, Some("40.3".to_owned())));
    }

    /// A Delivery stop that kept its place (a hook refused it) opens on Overview; once its skill session sits at a
    /// permission prompt the item is that prompt's Needs you and opens the terminal (re-test NEW-b4).
    #[test]
    fn a_delivery_stop_opens_overview_until_its_session_asks() {
        use crate::view_models::card_fixtures;
        use otaq_core::board::needs_you::{ProjectTickets, needs_you_items};
        use otaq_core::domain::{AutoMergeStop, PromptTurn, SessionPrompt};
        use otaq_core::flow::default_flow;

        let mut stopped = card_fixtures::ticket("SHOP-18", "Checkout API", Status::WaitingForYou);
        stopped.auto_merge_stop = Some(AutoMergeStop::HookRefused);
        let mut asking = stopped.clone();
        asking.flags.session_prompt = Some(SessionPrompt {
            session: "s-push".into(),
            prompt: format!(
                "Run command: git push origin {}",
                otaq_core::naming::branch("SHOP-18")
            ),
            since: 0,
            turn: PromptTurn::PushToPr,
        });
        let flow = default_flow();
        let found = |t: otaq_core::board::tickets::Ticket| {
            let tickets = [t];
            let items = needs_you_items(
                &[ProjectTickets {
                    key: "SHOP",
                    name: "shop-web",
                    tickets: &tickets,
                    flow: &flow,
                }],
                card_fixtures::NOW,
            );
            assert_eq!(items.len(), 1);
            let i = items.into_iter().next().unwrap();
            let status = i.status;
            match item(i).target() {
                Target::Ticket { tab, .. } => (status, tab),
                Target::Agent { .. } => unreachable!("a ticket"),
            }
        };
        assert_eq!(found(stopped), (Status::DeliveryStopped, Content::Overview));
        assert_eq!(found(asking), (Status::NeedsYou, Content::Agent));
    }

    /// NYS-01 (`s24-12`): "Needs you · 0 here", "You’re through shop-web’s items." and the accent "Next ·
    /// billing-api, 1".
    #[test]
    fn needs_you_0_here_points_to_the_next_project() {
        let v = draw(&[bill_7()], None);
        assert!(v.groups.is_empty());
        let empty = v.empty.unwrap();
        assert_eq!(empty.title, "Needs you \u{b7} 0 here");
        assert_eq!(
            empty.text.as_deref(),
            Some("You\u{2019}re through shop-web\u{2019}s items.")
        );
        let next = v.next.unwrap();
        assert_eq!(
            (next.label.as_str(), next.elsewhere),
            ("Next \u{b7} billing-api, 1", true)
        );
        // Nothing needing the user anywhere: the strip has nothing to draw, so it isn't shown.
        let v = draw(&[], None);
        assert!(v.groups.is_empty());
        assert_eq!((v.empty, v.next), (None, None));
    }

    /// NYS-02: Next walks this project in order, then reads "Next · billing-api, 1" on its last item and opens
    /// billing-api's first; it doesn't wrap while another project has items.
    #[test]
    fn next_walks_this_project_then_the_next_one() {
        let mut items = shop_web();
        items.push(bill_7());
        let order = order();
        let key = |step: Option<Step>| match step.map(|s| s.item().target()) {
            Some(Target::Ticket { key, .. }) => key,
            other => panic!("{other:?}"),
        };
        assert_eq!(key(next(&items, "SHOP", None, &order)), "SHOP-22");
        assert_eq!(
            key(next(&items, "SHOP", Some(&open_ticket("SHOP-22")), &order)),
            "SHOP-12"
        );
        // A ticket that isn't an item (a card the user opened): the first one.
        assert_eq!(
            key(next(&items, "SHOP", Some(&open_ticket("SHOP-41")), &order)),
            "SHOP-22"
        );
        let last = open_ticket("SHOP-18");
        let step = next(&items, "SHOP", Some(&last), &order).unwrap();
        assert!(matches!(
            step,
            Step::Elsewhere {
                name: "billing-api",
                count: 1,
                ..
            }
        ));
        assert_eq!(key(Some(step)), "BILL-7");
        assert_eq!(
            draw(&items, Some(&last)).next.unwrap().label,
            "Next \u{b7} billing-api, 1"
        );
        // From billing-api's last, back round to shop-web (the rail's order wraps).
        assert_eq!(
            key(next(&items, "BILL", Some(&open_ticket("BILL-7")), &order)),
            "SHOP-22"
        );
        // Alone with its items, a project wraps to its first.
        let alone = shop_web();
        assert_eq!(key(next(&alone, "SHOP", Some(&last), &order)), "SHOP-22");
        // Nothing anywhere: nothing opens.
        assert_eq!(next(&[], "SHOP", None, &order), None);
    }

    /// NYS-02: a waiting plain Project agent is an item Next walks, after the tickets that need you and before the
    /// interrupted sessions; the panel showing it counts as open.
    #[test]
    fn a_waiting_project_agent_is_an_item() {
        let mut tickets = shop_web();
        tickets.extend(every_group());
        let list = list(tickets);
        let items = super::items(&list);
        let order = order();
        let after_passed = next(&items, "SHOP", Some(&open_ticket("SHOP-44")), &order);
        assert_eq!(
            after_passed.unwrap().item().target(),
            Target::Agent {
                project: "SHOP".into(),
                agent: "pa3".into()
            }
        );
        let after_agent = next(
            &items,
            "SHOP",
            Some(&Open::Agent {
                agent: "pa3".into(),
            }),
            &order,
        );
        assert!(matches!(
            after_agent.unwrap().item().target(),
            Target::Ticket { ref key, .. } if key == "SHOP-33"
        ));
    }

    /// Resume all asks first, for the project's interrupted sessions, naming those it leaves out.
    #[test]
    fn resume_all_lists_the_projects_sessions() {
        let mut items = every_group();
        items.push(item(ticket(
            "SHOP-28",
            "Cart badge count",
            Status::StartInterrupted,
            "start failed",
        )));
        let mut other = ticket(
            "BILL-9",
            "Refund webhooks",
            Status::Interrupted,
            "session ended by restart",
        );
        other.group = NeedsYouGroup::Stopped;
        items.push(item(other));
        let d = resume_all_dialog(&items, Some("SHOP")).unwrap();
        assert_eq!(d.title, "Resume 3 interrupted sessions?");
        assert_eq!(d.confirm, "Resume 3");
        assert_eq!(
            d.included
                .iter()
                .map(|t| t.key.as_str())
                .collect::<Vec<_>>(),
            ["SHOP-33", "SHOP-29", "SHOP-30"]
        );
        assert_eq!(
            d.not_included.as_deref(),
            Some(
                "Not included: SHOP-28 Cart badge count. Its start never finished, so there\u{2019}s no session to \
                 resume. Use Retry start on its card."
            )
        );
        assert_eq!(resume_all_dialog(&items, None).unwrap().included.len(), 4);
        assert_eq!(resume_all_dialog(&shop_web(), Some("SHOP")), None);
    }

    /// The service's list as it arrives: tickets in queue order, the agents apart.
    fn list(items: Vec<Item>) -> NeedsYouList {
        let mut tickets = Vec::new();
        let mut agents = Vec::new();
        for i in items {
            match i {
                Item::Ticket(t) => tickets.push(*t),
                Item::Agent(a) => agents.push(*a),
            }
        }
        tickets.sort_by_key(|t| t.group);
        NeedsYouList {
            counts: NeedsYouCounts::of(&tickets, &order()),
            items: tickets,
            project_agents: agents,
            running: Vec::new(),
        }
    }
}
