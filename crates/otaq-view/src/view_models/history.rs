//! The History tab (UI-04, CMT-14; d0045, d0109): every session the ticket had, with its time, duration, end reason
//! and full tool session id (copyable, so the tool's resume finds the conversation), and the ticket's events
//! (created, moved, start interrupted, held, retried, edited…), newest first; one entry per validation round
//! (VAL-12, `validation_report.rs`).
//!
//! **Description and comments** (*05 → Row · History* `s05-45` / `s05-46`): every description change by anyone
//! ("Spec writer · Product spec edited the description · added Agreed (4 lines)", "You edited the description · 1 line
//! changed") and every comment posted ("Validator · Validate · round 2 commented · with a report (48 KB)"), edited
//! ("You edited Rust developer's comment") or deleted ("You deleted a comment"), each with its author's mark, opening a
//! before / after or what the comment said, with its report (a deleted comment's still opens). Agents never see
//! History.
//!
//! **Activity** (SHT-05, T-0466; canvas `s25-07`): the sheet's tab shows these rows newest first ([`NEWEST_FIRST`]),
//! each tagged with its [`Kind`], under the filters **All · Comments · Stages · Description** ([`Filter`]).

use std::collections::BTreeMap;

use otaq_core::board::reports::{Attachment, with_attachments};
use otaq_core::board::ticket_comments::CommentAuthor;
use otaq_core::board::tickets::{EventKind, HistoryEvent};
use otaq_core::board::validation::ValidationRecord;
use otaq_core::domain::plan::PlanBy;
use otaq_core::domain::{Actor, StartStep, Status};
use otaq_core::session::{SessionInfo, SessionKind};
use otaq_core::usage::SessionUsage;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::view_models::card::{DONE_NOT_MERGED, DONE_NOTHING_TO_MERGE};
use crate::view_models::clock;
use crate::view_models::review_page::{HookChangesView, hook_changes_view};
use crate::view_models::stage_choices::{self, HistoryLine};
use crate::view_models::ticket_comments::{self as comments, AttachmentChip, Mark, Thumbnail};
use crate::view_models::tool_problems::tool_word;
use crate::view_models::validation_report;

/// What History knows beyond the events: the flow's stage names (a comment's author names its stage by id) and
/// whether tool avatars show (SHL-08).
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Stage id → its name in the ticket's flow now.
    pub stages: BTreeMap<String, String>,
    pub avatars: bool,
    /// The ticket's agent sessions' starts and agents, oldest first: who was in charge at a helper's row (d0133);
    /// filled from the sessions by [`rows_in`].
    pub agents: Vec<(i64, String)>,
}

/// The agent in charge at `at`: the agent of the ticket's latest agent session started by then ("Developer").
fn in_charge_at(facts: &Facts, at: i64) -> String {
    facts
        .agents
        .iter()
        .rev()
        .find(|(started, _)| *started <= at)
        .map_or_else(
            || "The agent in charge".to_owned(),
            |(_, name)| name.clone(),
        )
}

/// A helper's row (d0133): `who` is the agent in charge then. "Developer started a helper for 40.3" · "Wishlist page";
/// "Developer sent 40.3 back: no empty state"; "40.3 handed its piece back" · its summary; "Developer merged 40.1" ·
/// "Wishlist API"; "40.3 is waiting for limit reset"; "Developer dropped 40.3" · its reason (T10).
fn helper_line(p: &serde_json::Value, who: &str) -> (String, Option<String>) {
    let label = text(p, "label").unwrap_or_default();
    let title = text(p, "title").filter(|t| !t.is_empty());
    let note = text(p, "note")
        .map(|n| {
            n.lines()
                .next()
                .unwrap_or_default()
                .trim()
                .trim_end_matches('.')
                .to_owned()
        })
        .filter(|n| !n.is_empty());
    match text(p, "what").as_deref() {
        Some("started") => (format!("{who} started a helper for {label}"), title),
        Some("sent_back") => (
            match note {
                Some(note) => format!(
                    "{who} sent {label} back: {}",
                    crate::view_models::card::lowered(&note)
                ),
                None => format!("{who} sent {label} back"),
            },
            title,
        ),
        Some("handed_back") => (format!("{label} handed its piece back"), note),
        Some("merged") => (format!("{who} merged {label}"), title),
        Some("dropped") => (format!("{who} dropped {label}"), note),
        Some("held") => (format!("{label} is waiting for limit reset"), title),
        // Its questions (d0133 audit 3, d0030): who answered is in the line.
        Some("asked") => (format!("{label} asked the agent in charge"), note),
        Some("answered") => (format!("{who} answered {label}\u{2019}s question"), note),
        Some("passed_on") => (
            format!("{who} passed {label}\u{2019}s question to you"),
            note,
        ),
        Some("you_answered") => (format!("You answered {label}\u{2019}s question"), note),
        other => (
            format!("{label} \u{b7} {}", other.unwrap_or_default()),
            note,
        ),
    }
}

/// How a line of a before / after reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "HistoryLineKind")]
pub enum LineKind {
    Same,
    Added,
    Removed,
    /// Lines left out between two changes: "…".
    Gap,
}

/// A line of a before / after: "+", "-" or nothing before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "HistoryDiffLine")]
pub struct DiffLine {
    pub kind: LineKind,
    pub sign: String,
    pub text: String,
}

/// One attachment of a comment in History: "test-run.txt · 48 KB" and, for text, Open (comment `n`'s, also once
/// deleted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "HistoryAttachment")]
pub struct OpenAttachment {
    /// The comment's number.
    pub n: u32,
    pub chip: AttachmentChip,
    /// On an edit's row (tuq 008): "Removed" or "Added", by the chip.
    pub change: Option<String>,
}

/// One image of a comment in History: a thumbnail that opens comment `n`'s image full size (tuq 004), also once the
/// comment is deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "HistoryThumbnail")]
pub struct OpenThumbnail {
    /// The comment's number.
    pub n: u32,
    pub thumbnail: Thumbnail,
    /// On an edit's row (tuq 008): "Removed" or "Added", under the thumbnail.
    pub change: Option<String>,
}

/// What a row opens (`s05-45`): "DESCRIPTION" or "COMMENT", "Before / after" on an edit, the lines, the comment's
/// attachments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "HistoryOpens")]
pub struct Opens {
    pub label: String,
    pub caption: Option<String>,
    pub lines: Vec<DiffLine>,
    /// The comment's images, as thumbnails (tuq 004).
    pub thumbnails: Vec<OpenThumbnail>,
    /// Its text and other attachments, as chips.
    pub attachments: Vec<OpenAttachment>,
}

/// What a row is about, for History's filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ActivityKind")]
pub enum Kind {
    /// A question asked or answered, a decision recorded, kept or changed: under Questions.
    Question,
    /// A check: its rounds and verdicts, a check you passed, a manual check ticked: under Checks.
    Check,
    /// An agent session (its quiet row with its id), one interrupted, resumed or started again: under Sessions.
    Session,
    /// A comment posted, edited or deleted: only under All.
    Comment,
    /// Where it went: moves, send-backs, merges, PRs: only under All.
    Stage,
    /// A change of the description (with its before / after): only under All.
    Description,
    /// The rest (created, pinned, a dependency…): only under All.
    Other,
}

/// History's filters, in order: All · Questions · Checks · Sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ActivityFilter")]
pub enum Filter {
    All,
    Questions,
    Checks,
    Sessions,
}

impl Filter {
    pub const ALL: [Filter; 4] = [
        Filter::All,
        Filter::Questions,
        Filter::Checks,
        Filter::Sessions,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Questions => "Questions",
            Self::Checks => "Checks",
            Self::Sessions => "Sessions",
        }
    }

    /// The row kind it shows (`None`: every kind).
    pub fn kind(self) -> Option<Kind> {
        match self {
            Self::All => None,
            Self::Questions => Some(Kind::Question),
            Self::Checks => Some(Kind::Check),
            Self::Sessions => Some(Kind::Session),
        }
    }

    pub fn shows(self, kind: Kind) -> bool {
        self.kind().is_none_or(|k| k == kind)
    }
}

/// Activity's order note beside the filters: it lists History's rows as they are built, newest first.
pub const NEWEST_FIRST: &str = "newest first";

/// The rows `filter` shows, in their order.
pub fn filtered(rows: &[HistoryRow], filter: Filter) -> Vec<&HistoryRow> {
    rows.iter().filter(|r| filter.shows(r.kind)).collect()
}

/// The kind of an event's row (descriptions and comments are told apart in [`comment_row`]).
fn kind_of(kind: EventKind) -> Kind {
    match kind {
        EventKind::QuestionAsked
        | EventKind::QuestionAnswered
        | EventKind::DecisionRecorded
        | EventKind::DecisionsKept
        | EventKind::DecisionChanged => Kind::Question,
        EventKind::ValidationEnded | EventKind::Passed | EventKind::ManualCheckTicked => {
            Kind::Check
        }
        EventKind::Interrupted
        | EventKind::SessionEnded
        | EventKind::Resumed
        | EventKind::ResumeFailed
        | EventKind::StartedFromScratch => Kind::Session,
        EventKind::Moved
        | EventKind::Dragged
        | EventKind::StageFinished
        | EventKind::ReviewSubmitted
        | EventKind::SentToFix
        | EventKind::SentBack
        | EventKind::SentBackWithPrComments
        | EventKind::Merged
        | EventKind::MergedLocally
        | EventKind::PostMergeHook
        | EventKind::DoneWithoutMerge
        | EventKind::MergedAutomatically
        | EventKind::MergedInto
        | EventKind::MergedIn
        | EventKind::HostClosed
        | EventKind::Landed
        | EventKind::Reopened
        | EventKind::Parked
        | EventKind::Closed
        | EventKind::StartInterrupted
        | EventKind::StartRetried
        | EventKind::PrProposed
        | EventKind::PrConfirmed
        | EventKind::PrCancelled
        | EventKind::PrOpened
        | EventKind::PrMarked
        | EventKind::AutoMergeStopped
        | EventKind::HookRefused
        | EventKind::Helper => Kind::Stage,
        _ => Kind::Other,
    }
}

/// One row of Activity's timeline (Q432, `s25-07`): the time, who (you, the agent, Otaq), a plain sentence, and on a
/// row where an agent ran its duration and tokens as quiet text after it ([`HistoryRow::cost`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub title: String,
    pub detail: Option<String>,
    /// Unix milliseconds; shown as HH:MM.
    pub at: i64,
    /// "72 min", "running", or "—".
    pub duration: String,
    /// The session's tokens ("226k"); "—" for events, other sessions, and unknown counts (USG-01).
    pub tokens: String,
    /// An agent ran in this row (a session's end, a check's round): its duration and tokens trail the sentence.
    pub ran: bool,
    /// The full tool session id, for the copy button.
    pub tool_session_id: Option<String>,
    /// A session's start: it comes before an event at the same moment.
    pub is_session: bool,
    /// A session row's session id (its title names the tool and model, [`with_agents`]).
    pub session: Option<String>,
    /// Who: you, the agent (its tool avatar), or Otaq.
    pub mark: Mark,
    /// What the row opens: a before / after, or what a comment said.
    pub opens: Option<Opens>,
    /// A merge whose landing commit a hook changed: the row's Show changes.
    pub hook_changes: Option<HookChangesView>,
    /// Activity's filter it shows under.
    pub kind: Kind,
    /// An agent session's start: its quiet row's words, "Session · Dev · Claude Code · opus" ([`one_row_per_session`]
    /// makes it that row).
    pub quiet: Option<String>,
    /// An agent session's quiet row: when the session ended (`None` while it runs).
    pub ended: Option<i64>,
    /// An agent session's start: the tuq release its tool had, as the session's record names it ("2026.11.12";
    /// decisions 069, 102). Its quiet row ends with "· tuq 2026.11.12" ([`one_row_per_session`]).
    pub tuq: Option<String>,
}

impl HistoryRow {
    /// An agent session's own row: drawn quiet, with its id and its times.
    pub fn is_quiet(&self) -> bool {
        self.is_session && self.kind == Kind::Session
    }

    /// "c41e9a07-…": the start of the tool session id the quiet row shows; the copy button copies all of it.
    pub fn short_id(&self) -> Option<String> {
        let id = self.tool_session_id.as_deref()?;
        let head: String = id.chars().take(9).collect();
        Some(if id.chars().count() > 9 {
            format!("{head}\u{2026}")
        } else {
            head
        })
    }

    /// "· 18 min · 64k tokens" after the sentence of a row where an agent ran (Q432); none on other rows, and none
    /// when nothing was recorded (never "0 tokens"; tokens and time only, never a dollar figure, d0086).
    pub fn cost(&self) -> Option<String> {
        if !self.ran {
            return None;
        }
        let known = |s: &str| !s.is_empty() && s != "\u{2014}";
        let mut parts = Vec::new();
        if known(&self.duration) && self.duration != "running" {
            parts.push(self.duration.clone());
        }
        if known(&self.tokens) && self.tokens != "0" {
            parts.push(format!("{} tokens", self.tokens));
        }
        (!parts.is_empty()).then(|| format!("\u{b7} {}", parts.join(" \u{b7} ")))
    }
}

/// "Built: only in the profile form · Other option: everywhere"; several other options read "Other options: a · b".
fn decision_detail(p: &serde_json::Value) -> String {
    let others: Vec<&str> = p
        .get("other_options")
        .and_then(|o| o.as_array())
        .map(|o| o.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let built = format!("Built: {}", text(p, "built").unwrap_or_default());
    match others.as_slice() {
        [] => built,
        [one] => format!("{built} \u{b7} Other option: {one}"),
        many => format!("{built} \u{b7} Other options: {}", many.join(" \u{b7} ")),
    }
}

/// Sessions and events merged, newest first, with each session's tokens from `usage`.
pub fn rows(
    events: &[HistoryEvent],
    sessions: &[SessionInfo],
    usage: &[SessionUsage],
) -> Vec<HistoryRow> {
    rows_in(events, sessions, usage, &Facts::default())
}

/// [`rows`] knowing the flow's stage names and whether avatars show.
pub fn rows_in(
    events: &[HistoryEvent],
    sessions: &[SessionInfo],
    usage: &[SessionUsage],
    facts: &Facts,
) -> Vec<HistoryRow> {
    let mut rows: Vec<HistoryRow> = sessions
        .iter()
        .flat_map(|s| session_rows(s, usage, facts))
        .collect();
    // Who was in charge at each helper row (d0133): the ticket's agent sessions.
    let mut facts = facts.clone();
    if facts.agents.is_empty() {
        facts.agents = sessions
            .iter()
            .filter(|s| s.kind == SessionKind::Agent)
            .filter_map(|s| Some((s.started_at, s.agent.as_ref()?.name.clone())))
            .collect();
        facts.agents.sort();
    }
    let facts = &facts;
    rows.extend(events.iter().filter_map(|e| event_row_in(e, facts)));
    // Newest first; a session row comes before an event at the same moment.
    rows.sort_by(|a, b| b.at.cmp(&a.at).then(b.is_session.cmp(&a.is_session)));
    rows
}

/// [`rows`] with one entry per validation round from `records` (in place of the rounds' bare events), `rounds`
/// being the project's Validation rounds.
pub fn rows_with_rounds(
    events: &[HistoryEvent],
    sessions: &[SessionInfo],
    usage: &[SessionUsage],
    records: &[ValidationRecord],
    rounds: u32,
    facts: &Facts,
) -> Vec<HistoryRow> {
    // A failed round that sent the ticket back names its check and the stage (d0131) on each failing agent's record:
    // "Validate failed · back to Dev" · "round 2 · Security reviewer · agent submitted". Its round's event ended it,
    // within moments of the round's end.
    let sent_back = |r: &ValidationRecord| {
        if r.outcome != Some(otaq_core::domain::ValidationOutcome::Fail) {
            return None;
        }
        let ended = r.ended_at?;
        events
            .iter()
            .filter(|e| e.kind == EventKind::ValidationEnded)
            .filter(|e| e.payload.get("round").and_then(|v| v.as_u64()) == Some(u64::from(r.round)))
            .filter(|e| (e.at - ended).abs() < 5_000)
            .min_by_key(|e| (e.at - ended).abs())
            .and_then(|e| Some((text(&e.payload, "check")?, text(&e.payload, "back_to")?)))
    };
    let mut rows = {
        let events: Vec<HistoryEvent> = events
            .iter()
            .filter(|e| e.kind != EventKind::ValidationEnded)
            .cloned()
            .collect();
        rows_in(&events, sessions, usage, facts)
    };
    rows.extend(records.iter().map(|r| {
        let mut round = validation_report::round_row_in(r, rounds, records);
        if let Some((check, stage)) = sent_back(r) {
            round.title = format!("{check} failed \u{b7} back to {stage}");
            let parts: Vec<String> = std::iter::once(format!("round {}", r.round))
                .chain(r.agent.clone())
                .chain(round.detail)
                .collect();
            round.detail = Some(parts.join(" \u{b7} "));
        }
        // The check's agent ran the round: its tool's avatar, from its session.
        let tool = sessions
            .iter()
            .find(|s| r.session.as_ref() == Some(&s.id))
            .and_then(|s| s.tool);
        HistoryRow {
            title: round.title,
            detail: round.detail,
            at: round.at,
            duration: round.duration,
            tokens: round.tokens,
            ran: true,
            tool_session_id: None,
            is_session: false,
            session: None,
            mark: comments::agent_mark(tool, facts.avatars),
            opens: None,
            hook_changes: None,
            kind: Kind::Check,
            quiet: None,
            ended: None,
            tuq: None,
        }
    }));
    rows.sort_by(|a, b| b.at.cmp(&a.at).then(b.is_session.cmp(&a.is_session)));
    rows
}

/// Whether a session is an agent's (its end carries its duration and tokens); a shell, the Run and the project
/// terminal are yours.
fn agent_ran(kind: SessionKind) -> bool {
    !matches!(
        kind,
        SessionKind::Shell | SessionKind::Run | SessionKind::Project
    )
}

/// A session's rows: its start ("Agent session started", named by [`with_agents`]: "Product spec started · Spec
/// writer") and, once an agent's session ended, its end with the duration and tokens ("Agent session ended · 18 min ·
/// 64k tokens").
fn session_rows(s: &SessionInfo, usage: &[SessionUsage], facts: &Facts) -> Vec<HistoryRow> {
    let title = match s.kind {
        SessionKind::Agent => "Agent session",
        SessionKind::Answer => "Answer session",
        SessionKind::Delivery => "PR session",
        SessionKind::Shell => "Terminal",
        SessionKind::Project => "Project terminal",
        SessionKind::Run => "Run",
        SessionKind::Validator => "Checker session",
        SessionKind::ProjectAgent => "Noyan",
        SessionKind::Helper => "Helper session",
    };
    let agent = agent_ran(s.kind);
    let duration = match s.ended_at {
        Some(end) => clock::duration(end - s.started_at),
        None => "running".to_owned(),
    };
    // "Claude Code · sonnet": the tool and the model asked for; the conversation's id is copied, not shown.
    let detail = s
        .tool
        .map(|tool| match &s.model {
            Some(model) => format!("{} \u{b7} {model}", tool_word(tool)),
            None => tool_word(tool).to_owned(),
        })
        .filter(|_| agent);
    let mark = match agent {
        true => comments::agent_mark(s.tool, facts.avatars),
        false => Mark::You,
    };
    let kind = match agent {
        true => Kind::Session,
        // The Run's and the Shell's sessions aren't an agent's work.
        false => Kind::Other,
    };
    // Its quiet row's words until the stage lines name it ([`with_agents`]): "Session · Claude Code" by its tool
    // (UX-65), else "Session · Checker", "Session · Agent".
    let quiet = agent.then(|| {
        let who = s.tool.map(tool_word).unwrap_or(match s.kind {
            SessionKind::Validator => "Checker",
            SessionKind::Helper => "Helper",
            SessionKind::Answer => "Answer",
            SessionKind::Delivery => "PR",
            SessionKind::ProjectAgent => "Noyan",
            _ => "Agent",
        });
        format!("Session \u{b7} {who}")
    });
    let start = HistoryRow {
        title: match agent {
            true => format!("{title} started"),
            false => title.to_owned(),
        },
        detail: match agent {
            true => detail,
            false => s.end_reason.clone(),
        },
        at: s.started_at,
        duration: duration.clone(),
        tokens: crate::view_models::usage::session_label(usage, &s.id),
        ran: false,
        tool_session_id: s.tool_session_id.clone(),
        is_session: true,
        session: Some(s.id.clone()),
        mark: mark.clone(),
        opens: None,
        hook_changes: None,
        kind,
        quiet,
        ended: s.ended_at,
        tuq: s.tuq_version.clone().filter(|_| agent),
    };
    let end = s.ended_at.filter(|_| agent).map(|at| HistoryRow {
        title: format!("{title} ended"),
        // "service stopped", "exited".
        detail: s.end_reason.clone(),
        at,
        ran: true,
        tool_session_id: None,
        is_session: false,
        quiet: None,
        tuq: None,
        ..start.clone()
    });
    std::iter::once(start).chain(end).collect()
}

fn who(actor: &Actor) -> String {
    match actor {
        Actor::User(_) => "by you".to_owned(),
        Actor::Agent(key) => format!("by {key}'s agent"),
        Actor::ProjectAgent(_) => "by Noyan".to_owned(),
    }
}

/// A decision's question cut short for a "Kept by you" line: "Split fullName …"; a short one stays whole.
fn short_question(question: &str) -> String {
    let question = question.trim();
    if question.chars().count() <= 24 {
        return question.to_owned();
    }
    let mut out = String::new();
    for word in question.split_whitespace() {
        let word = word.trim_end_matches([',', ';', ':']);
        if !out.is_empty() && out.chars().count() + 1 + word.chars().count() > 20 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    format!("{out} \u{2026}")
}

/// "description", "title · priority": the fields an update changed, as History names them.
fn fields(names: impl Iterator<Item = String>) -> String {
    names
        .map(|f| match f.as_str() {
            "body" => "description".to_owned(),
            "base_branch" => "base branch".to_owned(),
            _ => f,
        })
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// A change to a ticket the agent filed (d0129), on the creating ticket: "Edited SHOP-42" with what changed
/// ("title · priority", "depends on SHOP-40", "Dev: Quick developer"), or "Deleted SHOP-43" with the agent's reason.
fn fix_line(p: &serde_json::Value) -> (String, Option<String>) {
    let ticket = text(p, "ticket").unwrap_or_default();
    let list = |field: &str| {
        p.get(field)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let parent = text(p, "parent").unwrap_or_default();
    match text(p, "change").as_deref() {
        Some("deleted") => (format!("Deleted {ticket}"), text(p, "reason")),
        Some("dependency_added") => (
            format!("Edited {ticket}"),
            Some(format!("depends on {parent}")),
        ),
        Some("dependency_removed") => (
            format!("Edited {ticket}"),
            Some(format!("no longer depends on {parent}")),
        ),
        Some("choices_set") => (
            format!("Edited {ticket}"),
            Some(list("choices").join(" \u{b7} ")),
        ),
        _ => {
            let changed = fields(list("fields").into_iter());
            (
                format!("Edited {ticket}"),
                (!changed.is_empty()).then_some(changed),
            )
        }
    }
}

/// A stage choice (AGM-08): "Dev: Quick developer (set by Noyan)" · "typo fix".
fn choice_line(p: &serde_json::Value) -> (String, Option<String>) {
    let stage = text(p, "stage").unwrap_or_default();
    let choice = text(p, "choice").unwrap_or_default();
    let by = text(p, "by").unwrap_or_else(|| "you".to_owned());
    (
        format!("{stage}: {choice} (set by {by})"),
        text(p, "reason"),
    )
}

/// A stage choice an agent stored, cleared once by migration 0072 because the service now refuses it (T8): "Product
/// spec: Noyan's skip cleared" · "only the user skips stages now", "Dev: Noyan's choice of Quick developer cleared" ·
/// "Noyan sets only the stage choices the user names". The migration names the stage by its id when no earlier
/// event named it; the flow's name for that id reads then.
fn cleared_choice_line(p: &serde_json::Value, facts: &Facts) -> (String, Option<String>) {
    let stage_id = text(p, "stage_id").unwrap_or_default();
    let stage = text(p, "stage")
        .filter(|s| *s != stage_id)
        .or_else(|| facts.stages.get(&stage_id).cloned())
        .unwrap_or(stage_id);
    let choice = text(p, "choice").unwrap_or_default();
    let by = text(p, "by").unwrap_or_else(|| "Noyan".to_owned());
    if choice == otaq_core::board::stage_choices::SKIP {
        (
            format!("{stage}: {by}\u{2019}s skip cleared"),
            Some("only the user skips stages now".to_owned()),
        )
    } else if text(p, "set_by").as_deref() == Some("agent") {
        (
            format!("{stage}: {by}\u{2019}s choice of {choice} cleared"),
            Some("only the user picks a stage\u{2019}s agent now".to_owned()),
        )
    } else {
        (
            format!("{stage}: {by}\u{2019}s choice of {choice} cleared"),
            Some("Noyan sets only the stage choices the user names".to_owned()),
        )
    }
}

/// `detail` with the stage Apply now's move came from, when it did: "by you · Security was removed" (APN-04).
fn removed(payload: &serde_json::Value, detail: String) -> String {
    match text(payload, "removed") {
        Some(stage) => format!(
            "{detail} \u{b7} {}",
            otaq_core::flow::apply_now::removed_note(&stage)
        ),
        None => detail,
    }
}

fn text(payload: &serde_json::Value, field: &str) -> Option<String> {
    payload
        .get(field)
        .and_then(|v| v.as_str())
        .map(str::to_owned)
}

/// How much of a comment a row quotes: "“Agreed with you: CSV only, admins only…”".
const QUOTE_CHARS: usize = 40;

/// The start of `text` in quotes, cut at a word to [`QUOTE_CHARS`] with "…".
fn quote(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out = String::new();
    let mut cut = false;
    for word in &words {
        let len = out.chars().count() + usize::from(!out.is_empty()) + word.chars().count();
        if len > QUOTE_CHARS && !out.is_empty() {
            cut = true;
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if cut {
        out = out.trim_end_matches(['.', ',', ';', ':']).to_owned();
        out.push('\u{2026}');
    }
    format!("\u{201c}{out}\u{201d}")
}

/// A comment's quoted text under its row; none for a comment of only attachments (tuq 007), whose title names them.
fn said(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| quote(text))
}

/// "Rust developer · Dev", "Validator · Validate · round 2", "You".
fn author_label(author: &CommentAuthor, facts: &Facts) -> String {
    match author {
        CommentAuthor::User { .. } => "You".to_owned(),
        CommentAuthor::Agent {
            name, stage, round, ..
        } => {
            let mut parts = vec![name.clone().unwrap_or_else(|| "Agent".to_owned())];
            parts.extend(
                stage
                    .as_ref()
                    .map(|id| facts.stages.get(id).cloned().unwrap_or_else(|| id.clone())),
            );
            parts.extend(round.map(|r| format!("round {r}")));
            parts.join(" \u{b7} ")
        }
    }
}

fn author_mark(author: &CommentAuthor, facts: &Facts) -> Mark {
    match author {
        CommentAuthor::User { .. } => Mark::You,
        CommentAuthor::Agent { tool, .. } => comments::agent_mark(*tool, facts.avatars),
    }
}

/// The payload's comment author.
fn author_of(p: &serde_json::Value) -> Option<CommentAuthor> {
    serde_json::from_value(p.get("author")?.clone()).ok()
}

/// "Rust developer's", "your".
fn whose(author: &CommentAuthor) -> String {
    match author {
        CommentAuthor::User { .. } => "your".to_owned(),
        CommentAuthor::Agent { name, .. } => {
            format!("{}\u{2019}s", name.as_deref().unwrap_or("an agent"))
        }
    }
}

fn line(kind: LineKind, text: &str) -> DiffLine {
    let sign = match kind {
        LineKind::Added => "+",
        LineKind::Removed => "-",
        LineKind::Same | LineKind::Gap => "",
    };
    DiffLine {
        kind,
        sign: sign.to_owned(),
        text: text.to_owned(),
    }
}

/// Above this many line pairs the before / after is shown as all removed, then all added.
const DIFF_CELLS: usize = 1_000_000;

/// `before` and `after` line by line: the lines both keep (a longest common subsequence) and what went and came.
fn line_diff(before: &str, after: &str) -> Vec<DiffLine> {
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let (n, m) = (a.len(), b.len());
    if n.saturating_mul(m) > DIFF_CELLS {
        return a
            .iter()
            .map(|l| line(LineKind::Removed, l))
            .chain(b.iter().map(|l| line(LineKind::Added, l)))
            .collect();
    }
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            out.push(line(LineKind::Same, a[i]));
            i += 1;
            j += 1;
        } else if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
            // In a change the removed lines come first, then the added ones.
            out.push(line(LineKind::Removed, a[i]));
            i += 1;
        } else {
            out.push(line(LineKind::Added, b[j]));
            j += 1;
        }
    }
    out
}

/// Only the changes and `context` unchanged lines around each; a "…" line where more were left out.
fn around_changes(lines: Vec<DiffLine>, context: usize) -> Vec<DiffLine> {
    let changed: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind != LineKind::Same)
        .map(|(i, _)| i)
        .collect();
    let near = |i: usize| changed.iter().any(|&c| c.abs_diff(i) <= context);
    let mut out = Vec::new();
    let mut skipped = false;
    for (i, l) in lines.into_iter().enumerate() {
        if l.kind != LineKind::Same || near(i) {
            if skipped && !out.is_empty() {
                out.push(line(LineKind::Gap, "\u{2026}"));
            }
            skipped = false;
            out.push(l);
        } else {
            skipped = true;
        }
    }
    out
}

/// A Markdown line as words: "## Agreed" → "Agreed", "- admins only" → "admins only".
fn plain(text: &str) -> String {
    let t = text.trim().trim_start_matches('#').trim_start();
    let t = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .unwrap_or(t);
    quote(t.trim())
        .trim_matches(['\u{201c}', '\u{201d}'])
        .to_owned()
}

fn lines_count(n: usize) -> String {
    match n {
        1 => "1 line".to_owned(),
        n => format!("{n} lines"),
    }
}

/// What a description change did: "added Agreed (4 lines)", "removed Out of scope (2 lines)", "1 line changed".
fn change_summary(diff: &[DiffLine]) -> String {
    let added: Vec<&DiffLine> = diff.iter().filter(|l| l.kind == LineKind::Added).collect();
    let removed: Vec<&DiffLine> = diff
        .iter()
        .filter(|l| l.kind == LineKind::Removed)
        .collect();
    let first = |lines: &[&DiffLine]| {
        lines
            .iter()
            .map(|l| plain(&l.text))
            .find(|t| !t.is_empty())
            .unwrap_or_default()
    };
    match (added.len(), removed.len()) {
        (0, 0) => "no line changed".to_owned(),
        (a, 0) => format!("added {} ({})", first(&added), lines_count(a)),
        (0, r) => format!("removed {} ({})", first(&removed), lines_count(r)),
        (a, r) => format!("{} changed", lines_count(a.max(r))),
    }
}

/// Who made a change the event doesn't name a comment author for: "You", "SHOP-34's agent", "Noyan".
fn changed_by(e: &HistoryEvent) -> String {
    match &e.actor {
        Actor::User(_) => "You".to_owned(),
        Actor::Agent(key) => format!("{key}\u{2019}s agent"),
        Actor::ProjectAgent(_) => "Noyan".to_owned(),
    }
}

/// The attachments a comment event names: `"attachments": [{"n", "name", "kind", "bytes", "lines"?}]`, or, in events
/// written before migration 0076, `"report": {"bytes", "lines"}`, which became the comment's attachment 1 (its name
/// isn't in the event: "Report").
fn attachments_of(p: &serde_json::Value) -> Vec<Attachment> {
    if p.get("attachments").is_some() {
        return attachment_list(p, "attachments");
    }
    p.get("report")
        .and_then(|r| {
            Some(Attachment {
                n: 1,
                name: OLD_REPORT.to_owned(),
                kind: otaq_core::board::reports::AttachmentKind::Text,
                bytes: r.get("bytes")?.as_u64()?,
                lines: r.get("lines").and_then(serde_json::Value::as_u64),
                path: String::new(),
            })
        })
        .into_iter()
        .collect()
}

/// The attachments listed under `field` in a comment event (`"attachments"`; an edit's `"removed"` and `"added"`, tuq
/// 008): `[{"n", "name", "kind", "bytes", "lines"?}]`; none when it isn't there.
fn attachment_list(p: &serde_json::Value, field: &str) -> Vec<Attachment> {
    p.get(field)
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    Some(Attachment {
                        n: u32::try_from(a.get("n")?.as_u64()?).ok()?,
                        name: a.get("name")?.as_str()?.to_owned(),
                        kind: serde_json::from_value(a.get("kind")?.clone()).ok()?,
                        bytes: a.get("bytes")?.as_u64()?,
                        lines: a.get("lines").and_then(serde_json::Value::as_u64),
                        path: String::new(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What an edit's row says of the attachments it took off the comment and those it added (tuq 008), by each chip and
/// thumbnail and in its line.
pub const REMOVED: &str = "Removed";
pub const ADDED: &str = "Added";

/// An edit's attachment changes (tuq 008): "Removed shot.png · added fixed.png", "Removed shot.png, run.txt", "Added
/// fixed.png"; `None` when it changed only the text.
fn attachment_changes(removed: &[Attachment], added: &[Attachment]) -> Option<String> {
    let names = |list: &[Attachment]| {
        list.iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    if !removed.is_empty() {
        parts.push(format!("{REMOVED} {}", names(removed)));
    }
    if !added.is_empty() {
        parts.push(format!("{} {}", ADDED.to_lowercase(), names(added)));
    }
    let line = parts.join(" \u{b7} ");
    // "Added …" starts the line when nothing was removed.
    let mut chars = line.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
}

/// What an event from before migration 0076 calls its comment's report.
const OLD_REPORT: &str = "Report";

/// A comment event's text and other attachments as chips that open comment `n`'s (its images are thumbnails,
/// [`open_thumbnails`]; tuq 004, the thread's rule).
fn open_attachments(attachments: &[Attachment], n: u32) -> Vec<OpenAttachment> {
    comments::thumbnails_and_chips(attachments)
        .1
        .into_iter()
        .map(|chip| OpenAttachment {
            n,
            chip,
            change: None,
        })
        .collect()
}

/// A comment event's images as thumbnails that open comment `n`'s full size (tuq 004), a deleted comment's too.
fn open_thumbnails(attachments: &[Attachment], n: u32) -> Vec<OpenThumbnail> {
    comments::thumbnails_and_chips(attachments)
        .0
        .into_iter()
        .map(|thumbnail| OpenThumbnail {
            n,
            thumbnail,
            change: None,
        })
        .collect()
}

/// An edit's removed and added attachments (tuq 008), removed first, each marked: the removed ones still open.
fn changed_attachments(
    removed: &[Attachment],
    added: &[Attachment],
    n: u32,
) -> (Vec<OpenThumbnail>, Vec<OpenAttachment>) {
    let mut thumbnails = Vec::new();
    let mut chips = Vec::new();
    for (list, change) in [(removed, REMOVED), (added, ADDED)] {
        thumbnails.extend(open_thumbnails(list, n).into_iter().map(|t| OpenThumbnail {
            change: Some(change.to_owned()),
            ..t
        }));
        chips.extend(
            open_attachments(list, n)
                .into_iter()
                .map(|a| OpenAttachment {
                    change: Some(change.to_owned()),
                    ..a
                }),
        );
    }
    (thumbnails, chips)
}

fn told(
    e: &HistoryEvent,
    title: String,
    detail: Option<String>,
    mark: Mark,
    opens: Opens,
    kind: Kind,
) -> HistoryRow {
    HistoryRow {
        title,
        detail,
        at: e.at,
        duration: "\u{2014}".to_owned(),
        tokens: "\u{2014}".to_owned(),
        ran: false,
        tool_session_id: None,
        is_session: false,
        session: None,
        mark,
        opens: Some(opens),
        hook_changes: None,
        kind,
        quiet: None,
        ended: None,
        tuq: None,
    }
}

const BEFORE_AFTER: &str = "Before / after";

/// A Plan change (d0133, d0109: History logs every change of the Plan, as of the description): "Milestone plan wrote
/// the plan · 4 pieces", "You edited the plan · 1 line changed", "You cleared the plan", opening its before / after.
/// Listed under the Description filter, the Plan being the description's neighbour. `None` without a Plan change.
fn plan_row(e: &HistoryEvent, changes: &[serde_json::Value], facts: &Facts) -> Option<HistoryRow> {
    let plan = changes
        .iter()
        .find(|c| text(c, "field").as_deref() == Some("plan"))?;
    let p = &e.payload;
    let before = text(plan, "before").unwrap_or_default();
    let after = text(plan, "after").unwrap_or_default();
    let writer = text(p, "plan_by").and_then(|by| by.parse::<PlanBy>().ok());
    let (who, mark) = match (author_of(p), &writer) {
        (Some(a), _) => (author_label(&a, facts), author_mark(&a, facts)),
        (None, Some(PlanBy::User(_))) => ("You".to_owned(), Mark::You),
        (None, _) if matches!(e.actor, Actor::User(_)) => ("You".to_owned(), Mark::You),
        (None, Some(by)) => (by.label().to_owned(), Mark::Agent),
        (None, None) => (changed_by(e), Mark::Agent),
    };
    let diff = line_diff(&before, &after);
    let title = if after.is_empty() {
        format!("{who} cleared the plan")
    } else if before.is_empty() {
        match otaq_core::domain::plan::pieces(&after).len() {
            0 => format!("{who} wrote the plan"),
            1 => format!("{who} wrote the plan \u{b7} 1 piece"),
            n => format!("{who} wrote the plan \u{b7} {n} pieces"),
        }
    } else {
        format!("{who} edited the plan \u{b7} {}", change_summary(&diff))
    };
    let others = fields(
        changes
            .iter()
            .filter_map(|c| text(c, "field"))
            .filter(|f| f != "plan"),
    );
    Some(told(
        e,
        title,
        (!others.is_empty()).then_some(others),
        mark,
        Opens {
            label: "PLAN".to_owned(),
            caption: Some(BEFORE_AFTER.to_owned()),
            lines: around_changes(diff, 1),
            thumbnails: Vec::new(),
            attachments: Vec::new(),
        },
        Kind::Description,
    ))
}

/// The rows of CMT-14: a description change, and a comment posted, edited or deleted. `None` for anything else.
fn comment_row(e: &HistoryEvent, facts: &Facts) -> Option<HistoryRow> {
    let p = &e.payload;
    let n = p
        .get("n")
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    let by_user = matches!(e.actor, Actor::User(_));
    match e.kind {
        EventKind::Updated => {
            let changes = p.get("changes")?.as_array()?;
            let Some(body) = changes
                .iter()
                .find(|c| text(c, "field").as_deref() == Some("body"))
            else {
                return plan_row(e, changes, facts);
            };
            let diff = line_diff(
                &text(body, "before").unwrap_or_default(),
                &text(body, "after").unwrap_or_default(),
            );
            let author = author_of(p);
            let (who, mark) = match &author {
                Some(a) => (author_label(a, facts), author_mark(a, facts)),
                None if by_user => ("You".to_owned(), Mark::You),
                None => (changed_by(e), Mark::Agent),
            };
            let others = fields(
                changes
                    .iter()
                    .filter_map(|c| text(c, "field"))
                    .filter(|f| f != "body"),
            );
            Some(told(
                e,
                format!(
                    "{who} edited the description \u{b7} {}",
                    change_summary(&diff)
                ),
                (!others.is_empty()).then_some(others),
                mark,
                Opens {
                    label: "DESCRIPTION".to_owned(),
                    caption: Some(BEFORE_AFTER.to_owned()),
                    lines: around_changes(diff, 1),
                    thumbnails: Vec::new(),
                    attachments: Vec::new(),
                },
                Kind::Description,
            ))
        }
        EventKind::CommentPosted => {
            let author = author_of(p)?;
            let excerpt = text(p, "excerpt").unwrap_or_default();
            let attached = attachments_of(p);
            // "· with test-run.txt (48 KB)", "· with 3 attachments (2.1 MB)"; an event from before migration 0076 names
            // no file: "· with a report (48 KB)".
            let with = match p.get("attachments") {
                Some(_) => with_attachments(attached.iter().map(|a| (a.name.as_str(), a.bytes))),
                None => with_attachments(attached.iter().map(|a| ("a report", a.bytes))),
            }
            .map(|w| format!(" \u{b7} {w}"))
            .unwrap_or_default();
            Some(told(
                e,
                format!("{} commented{with}", author_label(&author, facts)),
                said(&excerpt),
                author_mark(&author, facts),
                Opens {
                    label: "COMMENT".to_owned(),
                    caption: None,
                    lines: excerpt.lines().map(|l| line(LineKind::Same, l)).collect(),
                    thumbnails: open_thumbnails(&attached, n),
                    attachments: open_attachments(&attached, n),
                },
                Kind::Comment,
            ))
        }
        EventKind::CommentEdited => {
            let author = author_of(p)?;
            let (title, mark) = match by_user {
                true => (format!("You edited {} comment", whose(&author)), Mark::You),
                false => (
                    format!("{} edited its comment", author_label(&author, facts)),
                    author_mark(&author, facts),
                ),
            };
            // tuq 008: the attachments it removed and added, named under the title and shown (removed ones still
            // open) after the text's before / after.
            let removed = attachment_list(p, "removed");
            let added = attachment_list(p, "added");
            let (thumbnails, attachments) = changed_attachments(&removed, &added, n);
            Some(told(
                e,
                title,
                attachment_changes(&removed, &added),
                mark,
                Opens {
                    label: "COMMENT".to_owned(),
                    caption: Some(BEFORE_AFTER.to_owned()),
                    lines: line_diff(
                        &text(p, "before").unwrap_or_default(),
                        &text(p, "after").unwrap_or_default(),
                    ),
                    thumbnails,
                    attachments,
                },
                Kind::Comment,
            ))
        }
        EventKind::CommentDeleted => {
            let author = author_of(p)?;
            let body = text(p, "body").unwrap_or_default();
            let attached = attachments_of(p);
            let (title, mark) = match by_user {
                true => ("You deleted a comment".to_owned(), Mark::You),
                false => (
                    format!("{} deleted its comment", author_label(&author, facts)),
                    author_mark(&author, facts),
                ),
            };
            // A comment of only attachments (tuq 007) has no text to quote: the title names them instead, "You
            // deleted a comment · with shot.png (1.2 MB)".
            let title = match with_attachments(attached.iter().map(|a| (a.name.as_str(), a.bytes)))
            {
                Some(with) if body.trim().is_empty() => format!("{title} \u{b7} {with}"),
                _ => title,
            };
            Some(told(
                e,
                title,
                said(&body),
                mark,
                Opens {
                    label: "COMMENT".to_owned(),
                    caption: None,
                    lines: body.lines().map(|l| line(LineKind::Same, l)).collect(),
                    thumbnails: open_thumbnails(&attached, n),
                    attachments: open_attachments(&attached, n),
                },
                Kind::Comment,
            ))
        }
        _ => None,
    }
}

/// A start a hook refused: "Start failed" · "post-checkout hook refused the start", opening the hook's whole output,
/// kept after the worktree it ran in is gone. `None` for any other event.
fn refused_hook_row(e: &HistoryEvent, facts: &Facts) -> Option<HistoryRow> {
    // A start, Approve & merge (the click or the automatic delivery) or a PR's commit message: the same row, its
    // title naming what stopped.
    if !matches!(e.kind, EventKind::StartInterrupted | EventKind::HookRefused) {
        return None;
    }
    let hook: otaq_core::git::RefusedHook =
        serde_json::from_value(e.payload.get("hook")?.clone()).ok()?;
    let title = match e.kind {
        EventKind::StartInterrupted => "Start failed",
        _ if hook.step == Some(otaq_core::git::GitStep::Reword) => "PR didn\u{2019}t go through",
        _ => "Merge didn\u{2019}t go through",
    };
    let output = super::sheet::hook_output(&hook);
    Some(told(
        e,
        title.to_owned(),
        Some(hook.line()),
        event_mark(e, facts),
        hook_output_opens(
            &output.label,
            // The message it refused, when it checked a PR's.
            hook.message
                .as_deref()
                .map(|m| format!("The message it refused: \u{201c}{}\u{201d}", m.trim())),
            output.note.as_deref(),
            &output.output,
        ),
        kind_of(e.kind),
    ))
}

/// What a hook's row opens: "OUTPUT OF YOUR POST-MERGE HOOK" and its output, line by line. A sentence above the
/// output (a hook that asks in the terminal) comes first, set apart by an empty line.
fn hook_output_opens(
    label: &str,
    caption: Option<String>,
    note: Option<&str>,
    output: &str,
) -> Opens {
    Opens {
        label: label.to_uppercase(),
        caption,
        lines: note
            .into_iter()
            .flat_map(|note| [note, ""])
            .chain(output.lines())
            .map(|line| DiffLine {
                kind: LineKind::Same,
                sign: String::new(),
                text: line.to_owned(),
            })
            .collect(),
        thumbnails: Vec::new(),
        attachments: Vec::new(),
    }
}

/// The user's post-merge hook that ran in their own folder as a merge moved the target there: "Your post-merge hook
/// ran in ~/shop-web" (or "failed in ~/shop-web (exit 1)") · the last line it printed, opening its whole output.
/// Passed or failed it is only told: the merge had landed. `None` for any other event.
fn post_merge_row(e: &HistoryEvent, facts: &Facts) -> Option<HistoryRow> {
    if e.kind != EventKind::PostMergeHook {
        return None;
    }
    let hook: otaq_core::git::merge::PostMergeHook =
        serde_json::from_value(e.payload.get("hook")?.clone()).ok()?;
    let last = hook
        .output
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned);
    let output = match hook.output.trim() {
        "" => "(the hook printed nothing)",
        _ => hook.output.as_str(),
    };
    Some(told(
        e,
        hook.sentence(),
        last,
        event_mark(e, facts),
        hook_output_opens("Output of your post-merge hook", None, None, output),
        kind_of(e.kind),
    ))
}

#[cfg(test)]
fn event_row(e: &HistoryEvent) -> Option<HistoryRow> {
    event_row_in(e, &Facts::default())
}

fn event_row_in(e: &HistoryEvent, facts: &Facts) -> Option<HistoryRow> {
    if let Some(row) = comment_row(e, facts) {
        return Some(row);
    }
    if let Some(row) = refused_hook_row(e, facts) {
        return Some(row);
    }
    if let Some(row) = post_merge_row(e, facts) {
        return Some(row);
    }
    let p = &e.payload;
    let first_line = |s: String| s.lines().next().unwrap_or_default().to_owned();
    let (title, detail) = match e.kind {
        // The session row stands for a successful start.
        EventKind::Started | EventKind::AgentEditsSeen | EventKind::NoyanChangeUndone => {
            return None;
        }
        // Each drawn by `comment_row`, a hook's refusal by `hook_refused_row`.
        EventKind::CommentPosted
        | EventKind::CommentEdited
        | EventKind::CommentDeleted
        | EventKind::HookRefused => {
            return None;
        }
        // Drawn by `post_merge_row`; one it can't read has nothing to say.
        EventKind::PostMergeHook => return None,
        // "You created the ticket" (Q432, `s25-07`).
        // A follow-up of a partly merged ticket's repo (tuq 136, E3-A2): "Filed from SHOP-40 by Follow up on frontend".
        EventKind::Created => match (text(p, "follow_up_of"), text(p, "repo")) {
            (Some(from), Some(repo)) => (
                format!("Filed from {from} by Follow up on {repo}"),
                Some(who(&e.actor)),
            ),
            _ => (format!("{} created the ticket", changed_by(e)), None),
        },
        // The agent filed another ticket (#47): "Created DEMO-12 Fix the build" · "by DEMO-7's agent · in Backlog".
        EventKind::CreatedTicket => (
            format!(
                "Created {} {}",
                text(p, "child").unwrap_or_default(),
                text(p, "title").unwrap_or_default()
            )
            .trim_end()
            .to_owned(),
            Some(match text(p, "to").and_then(|s| s.parse::<Status>().ok()) {
                Some(to) => format!("{} \u{b7} in {}", who(&e.actor), to.label()),
                None => who(&e.actor),
            }),
        ),
        // The agent fixed a ticket it filed (d0129): "Edited SHOP-42" · "title · priority", "Deleted SHOP-43" ·
        // "merged into SHOP-42".
        EventKind::FixedCreatedTicket => fix_line(p),
        EventKind::Moved => {
            let to = text(p, "to").and_then(|s| s.parse::<Status>().ok());
            let from = text(p, "from").and_then(|s| s.parse::<Status>().ok());
            let title = match to {
                // Out of Backlog: started, into the first stage (it waits there until it can begin).
                Some(Status::Queued) if matches!(from, Some(Status::Backlog | Status::Parked)) => {
                    "Started".to_owned()
                }
                Some(s) => s.label().to_owned(),
                None => "moved".to_owned(),
            };
            (title, Some(who(&e.actor)))
        }
        EventKind::StartInterrupted => {
            let step = text(p, "step")
                .and_then(|s| s.parse::<StartStep>().ok())
                .map_or("start stopped", StartStep::failure_label);
            (
                "Start failed".to_owned(),
                Some(match text(p, "message") {
                    Some(m) => format!("{step}: {}", first_line(m)),
                    None => step.to_owned(),
                }),
            )
        }
        EventKind::StartRetried => ("Retry start".to_owned(), Some(who(&e.actor))),
        EventKind::Held => ("Held".to_owned(), text(p, "message").map(first_line)),
        EventKind::StartNote => ("Note".to_owned(), text(p, "message").map(first_line)),
        // d0121: "Couldn't update main from origin · started from your local main", git's reason under it.
        // Several repos: the repo is named, "frontend: Couldn't update develop from origin · …" (tuq 136).
        EventKind::RemoteUnreachable => (
            {
                let line = serde_json::from_value(p.clone()).map_or_else(
                    |_| "Couldn\u{2019}t update the base from its remote".to_owned(),
                    |w| super::card::remote_warning_text(&w),
                );
                match text(p, "repo") {
                    Some(repo) => format!("{repo}: {line}"),
                    None => line,
                }
            },
            text(p, "reason").map(first_line),
        ),
        EventKind::TemplateRefreshFailed => (
            "Template refresh failed".to_owned(),
            text(p, "message").map(first_line),
        ),
        EventKind::AgentRowSet => stage_choices::row_change_line(p),
        EventKind::StageChoiceSet => choice_line(p),
        EventKind::StageChoiceCleared => cleared_choice_line(p, facts),
        // FLW-05: "Quick developer is no longer an option for Dev · runs Rust developer".
        EventKind::ChoiceDropped => (
            otaq_core::flow::apply::dropped_choice_line(
                &text(p, "chose").unwrap_or_default(),
                &text(p, "stage").unwrap_or_default(),
                &text(p, "runs").unwrap_or_default(),
            ),
            None,
        ),
        EventKind::StartedOnAnotherTool => (stage_choices::started_elsewhere_line(p), None),
        EventKind::SchemaOverlap => (
            match text(p, "other") {
                Some(other) => format!("Schema path shared with {other}"),
                None => "Schema path shared".to_owned(),
            },
            text(p, "path"),
        ),
        EventKind::Updated => match (&e.actor, author_of(p)) {
            // Another ticket's agent fixing what it filed (d0129): "Edited by Milestone plan · SHOP-40".
            (
                Actor::Agent(key),
                Some(CommentAuthor::Agent {
                    stage: Some(stage), ..
                }),
            ) => {
                let stage = facts.stages.get(&stage).cloned().unwrap_or(stage);
                let names = p
                    .get("changes")
                    .and_then(|c| c.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|c| text(c, "field"));
                let changed = fields(names);
                (
                    format!("Edited by {stage} \u{b7} {key}"),
                    (!changed.is_empty()).then_some(changed),
                )
            }
            _ => ("Edited".to_owned(), Some(who(&e.actor))),
        },
        EventKind::Pinned => ("Pinned".to_owned(), None),
        EventKind::Unpinned => ("Unpinned".to_owned(), None),
        EventKind::DependencyAdded => (
            "Dependency added".to_owned(),
            text(p, "parent").map(|k| match &e.actor {
                Actor::Agent(_) => format!("depends on {k} \u{b7} {}", who(&e.actor)),
                _ => format!("depends on {k}"),
            }),
        ),
        EventKind::DependencyRemoved => (
            "Dependency removed".to_owned(),
            text(p, "parent").map(|k| match &e.actor {
                Actor::Agent(_) => format!("no longer depends on {k} \u{b7} {}", who(&e.actor)),
                _ => format!("no longer depends on {k}"),
            }),
        ),
        // Closed by `otaq stage done` (AGM-10) before it finished as Done: the agent's reason.
        EventKind::Closed if p.get("nothing_to_merge").is_some() => (
            "Closed \u{b7} nothing to merge".to_owned(),
            text(p, "reason").map(first_line),
        ),
        EventKind::Closed => ("Closed".to_owned(), Some(who(&e.actor))),
        EventKind::ReviewSubmitted => (
            "Submitted for review".to_owned(),
            text(p, "summary").map(first_line),
        ),
        // An Agent stage's `stage next` into anything but a human check (Q263): "Finished Dev".
        EventKind::StageFinished => (
            format!("Finished {}", text(p, "stage").unwrap_or_default()),
            text(p, "summary").map(first_line),
        ),
        // "Merged" · "into main · Your pre-commit hook changed 2 files" when a hook changed what landed (with Show
        // changes); nothing extra otherwise.
        // Several repos' PRs ended mixed (tuq 136): "Done · partly merged".
        EventKind::Merged if text(p, "outcome").as_deref() == Some("partly_merged") => (
            otaq_core::domain::outcome::DONE_PARTLY_MERGED.to_owned(),
            None,
        ),
        // Several repos (tuq 136): every repo that landed, "into main in backend, develop in frontend".
        EventKind::Merged => (
            "Merged".to_owned(),
            text(p, "target")
                .or_else(|| landed_targets(p))
                .map(|t| match landed_changes(e) {
                    Some(changes) => format!("into {t} \u{b7} {}", changes.sentence()),
                    None => format!("into {t}"),
                }),
        ),
        // A home without a remote in a PR delivery (tuq 134): "shop merged locally into main" · "no remote".
        EventKind::MergedLocally => (
            format!(
                "{} merged locally into {}",
                text(p, "repo").unwrap_or_default(),
                text(p, "target").unwrap_or_default()
            ),
            Some({
                let mut detail = match p.get("again").is_some() {
                    true => format!("its new commits \u{b7} {NO_REMOTE}"),
                    false => NO_REMOTE.to_owned(),
                };
                if let Some(changes) = landed_changes(e) {
                    detail.push_str(&format!(" \u{b7} {}", changes.sentence()));
                }
                detail
            }),
        ),
        // Finished without a merge (the Approve menu, or `otaq stage done` with its reason): it counts as merged.
        EventKind::DoneWithoutMerge if p.get("nothing_to_merge").is_some() => (
            DONE_NOTHING_TO_MERGE.to_owned(),
            Some(text(p, "reason").map_or_else(|| who(&e.actor), first_line)),
        ),
        EventKind::DoneWithoutMerge => (DONE_NOT_MERGED.to_owned(), Some(who(&e.actor))),
        // Merged into another ticket's branch: "Merged into SHOP-18" · "waits for it to land".
        EventKind::MergedInto => (
            format!("Merged into {}", text(p, "into").unwrap_or_default()),
            Some("waits for it to land".to_owned()),
        ),
        // On the ticket that took it: "SHOP-20 merged in" · "Coupon codes · back to review with the combined diff".
        EventKind::MergedIn => (
            format!("{} merged in", text(p, "ticket").unwrap_or_default()),
            Some(match text(p, "title") {
                Some(title) => format!("{title} \u{b7} back to review with the combined diff"),
                None => "back to review with the combined diff".to_owned(),
            }),
        ),
        // The ticket it was merged into was closed: "SHOP-18 was closed; back to review" · "by you".
        EventKind::HostClosed => (
            format!(
                "{} was closed; back to review",
                text(p, "host").unwrap_or_default()
            ),
            Some(who(&e.actor)),
        ),
        // The ticket it was merged into landed, and it with it: "Landed with SHOP-18" (· "Done · not merged" when that
        // ticket finished without a merge).
        EventKind::Landed => (
            format!("Landed with {}", text(p, "with").unwrap_or_default()),
            p.get("not_merged")
                .is_some()
                .then(|| DONE_NOT_MERGED.to_owned()),
        ),
        EventKind::Reopened => ("Reopened".to_owned(), Some(who(&e.actor))),
        // A human check's Pass (FLW-14), its Approve (d0093): "You approved it at QA".
        EventKind::Passed => (
            format!(
                "{} approved it at {}",
                changed_by(e),
                text(p, "stage").unwrap_or_default()
            ),
            None,
        ),
        EventKind::Parked => ("Parked".to_owned(), Some(removed(p, who(&e.actor)))),
        // A manual check the user ticked at review (d0125): "Ticked a manual check" · "“Reload a page offline” ·
        // by you".
        EventKind::ManualCheckTicked => (
            match p.get("ticked").and_then(serde_json::Value::as_bool) {
                Some(false) => "Unticked a manual check".to_owned(),
                _ => "Ticked a manual check".to_owned(),
            },
            Some(format!(
                "{} \u{b7} {}",
                quote(&text(p, "text").unwrap_or_default()),
                who(&e.actor)
            )),
        ),
        // A helper's change (d0133, `s30-03`): "Developer started a helper for 40.3" · "Wishlist page", "Developer sent
        // 40.3 back: no empty state", "Developer merged 40.1" · "Wishlist API"; who is the agent in charge then.
        EventKind::Helper => helper_line(p, &in_charge_at(facts, e.at)),
        // A drag to another stage (FLW-18): "Moved back to Dev" · "Product spec · run by you", the note, or "by you";
        // "Moved to Review" · "Skipped Validate · by you". Apply now's moves add the stage that went (APN-04):
        // "Moved to Review" · "by you · Security was removed".
        // The user's Send back on an agent's send-back question: "Sent back to Product spec" · "Dev asked: refunds over
        // 30 days aren't specified · you sent it back · no longer skipped".
        EventKind::Dragged if p.get("reason").is_some() => {
            let stage = text(p, "stage").unwrap_or_default();
            let reason = text(p, "reason").map(first_line).unwrap_or_default();
            let mut detail = match text(p, "asked_by") {
                Some(by) => format!("{by} asked: {reason}"),
                None => format!("Asked: {reason}"),
            };
            detail.push_str(" \u{b7} you sent it back");
            if p.get("skip_cleared").and_then(|v| v.as_bool()) == Some(true) {
                detail.push_str(" \u{b7} no longer skipped");
            }
            (format!("Sent back to {stage}"), Some(detail))
        }
        EventKind::Dragged => {
            let stage = text(p, "stage").unwrap_or_default();
            let skipped: Vec<&str> = p
                .get("skipped")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            let flag = |field: &str| p.get(field).and_then(|v| v.as_bool()) == Some(true);
            let title = match flag("back") {
                true => format!("Moved back to {stage}"),
                false => format!("Moved to {stage}"),
            };
            let detail = if flag("run_by_you") {
                format!("{stage} \u{b7} run by you")
            } else if !skipped.is_empty() {
                format!("Skipped {} \u{b7} by you", skipped.join(", "))
            } else {
                text(p, "note")
                    .map(first_line)
                    .unwrap_or_else(|| who(&e.actor))
            };
            (title, Some(removed(p, detail)))
        }
        // Main merged into the branch; events from before Otaq stopped rebasing say so.
        EventKind::UpdatedFromBase if text(p, "how").as_deref() == Some("merge") => (
            "Brought up to date".to_owned(),
            text(p, "onto").map(|b| match p.get("conflict") {
                Some(_) => format!("{b} conflicts: the agent merges it in first"),
                None => format!("merged {b} in"),
            }),
        ),
        EventKind::UpdatedFromBase => (
            "Rebased".to_owned(),
            text(p, "onto").map(|b| match p.get("conflict") {
                Some(_) => format!("onto {b}: conflicts, the agent resolves them first"),
                None => format!("onto {b}"),
            }),
        ),
        // A Delivery's conflict went to the agent with restack, no click (FLW-17).
        // A failed Merge check (`check`) or a conflict; with several repos, the repo it happened in (tuq 137).
        EventKind::SentToFix if p.get("check").is_some() => (
            "Merge check failed \u{b7} sent to the agent".to_owned(),
            text(p, "target").map(|t| match text(p, "repo") {
                Some(repo) => format!("on {t} in {repo}"),
                None => format!("on {t}"),
            }),
        ),
        EventKind::SentToFix => (
            "Merge conflict \u{b7} sent to the agent".to_owned(),
            text(p, "target").map(|t| match text(p, "repo") {
                Some(repo) => format!("conflicts with {t} in {repo}"),
                None => format!("conflicts with {t}"),
            }),
        ),
        EventKind::SentBackWithPrComments => (
            "Sent back with PR comments".to_owned(),
            text(p, "note").filter(|n| !n.is_empty()).map(first_line),
        ),
        // *16 → History · Claude session IDs*: "Interrupted by restart · conversation saved".
        EventKind::Interrupted => match text(p, "reason").as_deref() {
            Some("restart") | None => (
                "Interrupted by restart".to_owned(),
                Some("conversation saved".to_owned()),
            ),
            // The user's Pause (PAU-03, d0112).
            Some(otaq_core::recovery::REASON_PAUSED) => {
                ("Paused".to_owned(), Some("conversation saved".to_owned()))
            }
            // "codex exited (crash) · conversation saved": the session's tool, by its command (Q77).
            Some(reason) => {
                let program = text(p, "tool")
                    .and_then(|t| t.parse::<otaq_core::agent_tools::Tool>().ok())
                    .map_or("the agent", |t| t.command_name());
                (
                    "Interrupted".to_owned(),
                    Some(format!("{program} exited ({reason}) · conversation saved")),
                )
            }
        },
        EventKind::SessionEnded => match text(p, "reason").as_deref() {
            Some(otaq_core::recovery::REASON_PAUSED) => ("Session ended (paused)".to_owned(), None),
            _ => ("Session ended (restart)".to_owned(), None),
        },
        EventKind::Resumed => (
            if p.get("retry").is_some() {
                "Retry resume"
            } else {
                "Resumed"
            }
            .to_owned(),
            Some(format!("same conversation · {}", who(&e.actor))),
        ),
        EventKind::ResumeFailed => (
            "Resume failed".to_owned(),
            Some(match text(p, "tool_session_id") {
                Some(id) => format!("conversation {id} not found"),
                None => "conversation not found".to_owned(),
            }),
        ),
        EventKind::LimitMarked => (
            "Marked as usage limit".to_owned(),
            Some(format!("waiting for limit reset · {}", who(&e.actor))),
        ),
        EventKind::StartedFromScratch => (
            "Started from scratch (resume failed)".to_owned(),
            Some(match text(p, "old_tool_session_id") {
                Some(id) => format!("same worktree · old conversation {id}"),
                None => "same worktree".to_owned(),
            }),
        ),
        EventKind::BranchRenamed => (
            "Branch renamed".to_owned(),
            match (text(p, "from"), text(p, "to")) {
                (Some(from), Some(to)) => Some(format!("{from} \u{2192} {to}")),
                _ => None,
            },
        ),
        EventKind::PrProposed => ("PR proposed".to_owned(), text(p, "branch")),
        EventKind::PrConfirmed => (
            match text(p, "kind").as_deref() {
                Some("push") => "Push confirmed",
                _ => "PR confirmed",
            }
            .to_owned(),
            Some(format!(
                "{} \u{b7} {}",
                text(p, "branch").unwrap_or_default(),
                who(&e.actor)
            )),
        ),
        EventKind::PrCancelled => ("PR cancelled".to_owned(), Some(who(&e.actor))),
        EventKind::QuestionAsked => match (text(p, "to"), text(p, "from")) {
            (Some(to), _) => (format!("Asked {to}"), text(p, "question").map(first_line)),
            (_, Some(from)) => (format!("{from} asked"), text(p, "question").map(first_line)),
            _ => ("Question".to_owned(), text(p, "question").map(first_line)),
        },
        EventKind::QuestionAnswered => (
            match text(p, "with") {
                Some(with) => format!("Question answered \u{b7} {with}"),
                None => "Question answered".to_owned(),
            },
            text(p, "answer").map(first_line),
        ),
        EventKind::MergedAutomatically => (
            otaq_core::domain::validation::MERGED_AUTOMATICALLY.to_owned(),
            text(p, "target").map(
                |t| match p.get("without_checks").and_then(|w| w.as_bool()) {
                    Some(true) => format!(
                        "into {t} \u{b7} {}",
                        otaq_core::domain::validation::DELIVERED_WITHOUT_CHECKS
                    ),
                    _ => format!("into {t}"),
                },
            ),
        ),
        EventKind::AutoMergeStopped => ("Delivery stopped".to_owned(), text(p, "message")),
        // *05 · Ticket side sheet → Row · Recorded decisions (0084)*.
        EventKind::DecisionRecorded => (
            format!(
                "Recorded a decision: {}",
                text(p, "question").unwrap_or_default()
            ),
            Some(decision_detail(p)),
        ),
        // Approve kept them (DEC-05; *05 → Row · Recorded decisions (0084)*).
        EventKind::DecisionsKept => {
            let count = p.get("count").and_then(|c| c.as_u64()).unwrap_or(0);
            let kept: Vec<String> = p
                .get("decisions")
                .and_then(|d| d.as_array())
                .map(|d| {
                    d.iter()
                        .map(|d| {
                            format!(
                                "{} \u{2192} {}",
                                short_question(&text(d, "question").unwrap_or_default()),
                                text(d, "built").unwrap_or_default()
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (
                format!(
                    "Kept {} \u{b7} {count} decision{}",
                    who(&e.actor),
                    if count == 1 { "" } else { "s" }
                ),
                (!kept.is_empty()).then(|| kept.join(" \u{b7} ")),
            )
        }
        // Change… (DEC-06): sent back.
        EventKind::DecisionChanged => (
            format!("Changed {} \u{2192} sent back", who(&e.actor)),
            Some(format!(
                "\u{201c}{}\u{201d} \u{b7} round {} starts",
                text(p, "text").unwrap_or_default(),
                p.get("round").and_then(|r| r.as_u64()).unwrap_or(0)
            )),
        ),
        // One row per validation round; T-0195 opens its report.
        EventKind::ValidationEnded => (
            format!(
                "Validation round {} \u{b7} {}",
                p.get("round").and_then(|r| r.as_u64()).unwrap_or(0),
                text(p, "outcome").unwrap_or_default()
            ),
            None,
        ),
        // Several repos (tuq 136): "PR #12 opened in backend".
        EventKind::PrOpened if let Some(repo) = text(p, "repo") => (
            match p.get("number").and_then(|n| n.as_u64()) {
                Some(n) => format!("PR #{n} opened in {repo}"),
                None => format!("PR opened in {repo}"),
            },
            text(p, "url"),
        ),
        EventKind::PrOpened => (
            match p.get("number").and_then(|n| n.as_u64()) {
                Some(n) => format!("PR #{n} opened"),
                None => "PR opened".to_owned(),
            },
            text(p, "url"),
        ),
        // One repo's PR marked (tuq 136): "PR #31 marked closed in frontend".
        EventKind::PrMarked => {
            let repo = text(p, "repo").unwrap_or_default();
            let state = text(p, "state").unwrap_or_default();
            (
                match p.get("number").and_then(|n| n.as_u64()) {
                    Some(n) => format!("PR #{n} marked {state} in {repo}"),
                    None => format!("PR marked {state} in {repo}"),
                },
                None,
            )
        }
        // "You sent it back to Product spec", the stage the check's fails go to (d0131, d0093); with line comments
        // "2 comments · round 1".
        EventKind::SentBack => {
            let n = p.get("comments").and_then(|v| v.as_u64()).unwrap_or(0);
            let round = p.get("round").and_then(|v| v.as_u64()).unwrap_or(0);
            let plural = if n == 1 { "" } else { "s" };
            let by = changed_by(e);
            let title = match text(p, "stage") {
                Some(stage) => format!("{by} sent it back to {stage}"),
                None => format!("{by} sent it back"),
            };
            (
                title,
                (n > 0).then(|| format!("{n} comment{plural} \u{b7} round {round}")),
            )
        }
    };
    let hook_changes = landed_changes(e).map(|c| hook_changes_view(&c));
    Some(HistoryRow {
        title,
        detail,
        at: e.at,
        duration: "—".to_owned(),
        tokens: "—".to_owned(),
        ran: false,
        tool_session_id: None,
        is_session: false,
        session: None,
        mark: event_mark(e, facts),
        opens: None,
        hook_changes,
        kind: kind_of(e.kind),
        quiet: None,
        ended: None,
        tuq: None,
    })
}

/// The detail of a home merged locally in a PR delivery (tuq 134).
pub const NO_REMOTE: &str = "no remote";

/// A several-repo merge's every landed repo from its `repos` (tuq 136): "main", or "main in backend, develop in
/// frontend". `None` without any.
fn landed_targets(p: &serde_json::Value) -> Option<String> {
    let repos = p.get("repos")?.as_array()?;
    let pairs: Vec<(&str, &str)> = repos
        .iter()
        .filter_map(|r| Some((r.get("repo")?.as_str()?, r.get("target")?.as_str()?)))
        .collect();
    (!pairs.is_empty()).then(|| otaq_core::board::merge::targets_line(&pairs))
}

/// A merge's record of a hook that changed what landed.
fn landed_changes(e: &HistoryEvent) -> Option<otaq_core::git::merge::HookChanges> {
    if !matches!(e.kind, EventKind::Merged | EventKind::MergedLocally) {
        return None;
    }
    serde_json::from_value(e.payload.get("hook_changed")?.clone()).ok()
}

/// Who an event's row shows (Q432): Otaq for what happened on its own (a restart, a start that failed, an automatic
/// merge…), the agent for its own doings, else you.
fn event_mark(e: &HistoryEvent, facts: &Facts) -> Mark {
    let otaq = matches!(
        e.kind,
        EventKind::StartInterrupted
            | EventKind::Held
            | EventKind::StartNote
            | EventKind::RemoteUnreachable
            | EventKind::TemplateRefreshFailed
            | EventKind::PostMergeHook
            | EventKind::ChoiceDropped
            | EventKind::StageChoiceCleared
            | EventKind::SchemaOverlap
            | EventKind::Interrupted
            | EventKind::SessionEnded
            | EventKind::ResumeFailed
            | EventKind::StartedFromScratch
            | EventKind::MergedAutomatically
            | EventKind::AutoMergeStopped
            | EventKind::HookRefused
            | EventKind::ValidationEnded
            | EventKind::SentToFix
            | EventKind::UpdatedFromBase
    );
    if otaq {
        return Mark::Otaq;
    }
    match e.actor {
        Actor::User(_) => Mark::You,
        Actor::Agent(_) | Actor::ProjectAgent(_) => comments::agent_mark(None, facts.avatars),
    }
}

/// The sessions in Activity by stage, tool and model (AGT-05, d0086; Q432; UX-65): each session's start reads
/// "Product spec started · Claude Code · sonnet" over "claude-sonnet-5-6" (with "(Sonnet → claude-sonnet-5-6)" when
/// it moved on, and the swap note after it), its end "Product spec finished · Claude Code · sonnet" with its duration
/// and tokens, and a Done ticket's sessions are lines of their own, newest first like the rest.
pub fn with_agents(mut rows: Vec<HistoryRow>, lines: &[HistoryLine]) -> Vec<HistoryRow> {
    for line in lines {
        match line {
            HistoryLine::Session {
                session,
                started,
                detail,
                note,
                ended,
                quiet,
            } => {
                for row in rows
                    .iter_mut()
                    .filter(|r| r.session.as_ref() == Some(session))
                {
                    if row.is_session {
                        row.title = started.clone();
                        if row.quiet.is_some() {
                            row.quiet = Some(quiet.clone());
                        }
                        // "asked for gpt-5.5, ran on auto" (AGT-05).
                        row.detail = Some(match note {
                            Some(note) => format!("{detail} \u{b7} {note}"),
                            None => detail.clone(),
                        });
                    } else {
                        row.title = ended.clone();
                    }
                }
            }
            HistoryLine::Line { at, title, tokens } => rows.push(HistoryRow {
                title: title.clone(),
                detail: None,
                at: *at,
                duration: "\u{2014}".to_owned(),
                tokens: tokens.clone(),
                ran: false,
                tool_session_id: None,
                is_session: false,
                session: None,
                mark: Mark::Otaq,
                opens: None,
                hook_changes: None,
                kind: Kind::Session,
                quiet: None,
                ended: None,
                tuq: None,
            }),
        }
    }
    rows.sort_by(|a, b| b.at.cmp(&a.at).then(b.is_session.cmp(&a.is_session)));
    rows
}

/// History keeps one quiet row per agent session: its start becomes "Session · Dev · Claude Code · opus" with its tool
/// session id (copyable, for resuming it by hand) and its times, the duration and tokens its end carried; the end's
/// own row goes. The Shell's and the Run's rows, and every event, stay as they are.
pub fn one_row_per_session(rows: Vec<HistoryRow>) -> Vec<HistoryRow> {
    let ends: BTreeMap<String, HistoryRow> = rows
        .iter()
        .filter(|r| !r.is_session && r.kind == Kind::Session)
        .filter_map(|r| Some((r.session.clone()?, r.clone())))
        .collect();
    let quiet_sessions: Vec<String> = rows
        .iter()
        .filter(|r| r.is_session && r.quiet.is_some())
        .filter_map(|r| r.session.clone())
        .collect();
    rows.into_iter()
        .filter(|r| {
            r.is_session
                || r.kind != Kind::Session
                || r.session
                    .as_ref()
                    .is_none_or(|s| !quiet_sessions.contains(s))
        })
        .map(|mut r| {
            let Some(quiet) = r.quiet.take().filter(|_| r.is_session) else {
                return r;
            };
            r.title = match &r.tuq {
                Some(version) => format!("{quiet} \u{b7} tuq {version}"),
                None => quiet,
            };
            if let Some(end) = r.session.as_ref().and_then(|s| ends.get(s)) {
                r.ended = Some(end.at);
                r.duration = end.duration.clone();
                r.tokens = end.tokens.clone();
            }
            r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use otaq_core::agent_tools::Tool;
    use otaq_core::session::SessionState;
    use serde_json::json;

    /// The rows in the order they happened, for tests that read a story from its start.
    fn oldest_first(mut rows: Vec<HistoryRow>) -> Vec<HistoryRow> {
        rows.reverse();
        rows
    }

    fn session(id: &str, start: i64, end: Option<i64>, reason: Option<&str>) -> SessionInfo {
        SessionInfo {
            id: id.into(),
            kind: SessionKind::Agent,
            project: "SHOP".into(),
            ticket: Some("SHOP-28".parse().unwrap()),
            state: if end.is_some() {
                SessionState::Ended
            } else {
                SessionState::Running
            },
            started_at: start,
            ended_at: end,
            end_reason: reason.map(str::to_owned),
            tool: Some(Tool::Claude),
            tool_session_id: Some(format!("3be94c10-{id}")),
            model: None,
            agent: None,
            effort: None,
            model_ran: None,
            tuq_version: None,
            size: None,
        }
    }

    fn event(kind: EventKind, at: i64, payload: serde_json::Value) -> HistoryEvent {
        HistoryEvent {
            kind,
            actor: Actor::User("me".into()),
            at,
            payload,
        }
    }

    const MIN: i64 = 60_000;

    /// A start a hook refused stays in History with the hook's whole output, which the row opens; a start that failed
    /// for another reason keeps its one line.
    #[test]
    fn a_start_a_hook_refused_keeps_the_hooks_output() {
        let row = event_row(&event(
            EventKind::StartInterrupted,
            0,
            serde_json::json!({
                "step": "worktree",
                "message": "Your post-checkout hook refused the start.",
                "hook": {
                    "name": "post-checkout",
                    "step": "add_worktree",
                    "what": "the start",
                    "output": "npm install\nERR! missing ~/.npmrc",
                },
            }),
        ))
        .unwrap();
        assert_eq!(row.title, "Start failed");
        assert_eq!(
            row.detail.as_deref(),
            Some("post-checkout hook refused the start")
        );
        assert_eq!(row.mark, Mark::Otaq);
        let opens = row.opens.unwrap();
        assert_eq!(opens.label, "OUTPUT OF YOUR POST-CHECKOUT HOOK");
        let lines: Vec<&str> = opens.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(lines, ["npm install", "ERR! missing ~/.npmrc"]);

        // A merge refused by a hook that asks in the terminal: the sheet's sentence above the output.
        let tty = event_row(&event(
            EventKind::HookRefused,
            0,
            serde_json::json!({
                "hook": {
                    "name": "pre-push",
                    "what": "the merge",
                    "output": ".git/hooks/pre-push: line 3: /dev/tty: Device not configured",
                },
            }),
        ))
        .unwrap();
        let lines: Vec<String> = tty
            .opens
            .unwrap()
            .lines
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(
            lines,
            [
                crate::view_models::sheet::terminal_note("pre-push").as_str(),
                "",
                ".git/hooks/pre-push: line 3: /dev/tty: Device not configured",
            ]
        );

        let plain = event_row(&event(
            EventKind::StartInterrupted,
            0,
            serde_json::json!({ "step": "setup", "message": "setup command failed (exit 1)" }),
        ))
        .unwrap();
        assert_eq!(plain.opens, None);
    }

    /// The post-merge hook that ran in the user's folder as main moved there: its own line, passed or failed, with
    /// the last line it printed, opening its whole output.
    #[test]
    fn the_post_merge_hook_in_the_users_folder_is_a_line_with_its_output() {
        let ran = |exit: i64, output: &str| {
            event_row(&event(
                EventKind::PostMergeHook,
                MIN,
                serde_json::json!({
                    "target": "main",
                    "hook": {
                        "folder": "~/code/shop-web",
                        "exit": exit,
                        "output": output,
                        "started_ms": 0,
                        "ended_ms": 20_000,
                    },
                }),
            ))
            .unwrap()
        };
        let failed = ran(1, "npm install\nnpm ERR! code EACCES\n");
        assert_eq!(
            failed.title,
            "Your post-merge hook failed in ~/code/shop-web (exit 1)"
        );
        assert_eq!(failed.detail.as_deref(), Some("npm ERR! code EACCES"));
        assert_eq!(failed.mark, Mark::Otaq);
        let opens = failed.opens.unwrap();
        assert_eq!(opens.label, "OUTPUT OF YOUR POST-MERGE HOOK");
        let lines: Vec<&str> = opens.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(lines, ["npm install", "npm ERR! code EACCES"]);

        let passed = ran(0, "added 3 packages");
        assert_eq!(passed.title, "Your post-merge hook ran in ~/code/shop-web");
        assert_eq!(passed.detail.as_deref(), Some("added 3 packages"));

        let quiet = ran(0, "");
        assert_eq!(quiet.detail, None);
        let lines: Vec<String> = quiet
            .opens
            .unwrap()
            .lines
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(lines, ["(the hook printed nothing)"]);
    }

    /// A hook changed the commit that landed: the Merged row says which hook changed how many files, with Show
    /// changes from what was reviewed to what landed; a merge no hook changed says nothing extra.
    #[test]
    fn a_merge_a_hook_changed_says_so_with_show_changes() {
        let changed = event(
            EventKind::Merged,
            MIN,
            serde_json::json!({
                "target": "main",
                "commit": "bbb",
                "hook_changed": {
                    "hook": "pre-commit",
                    "files": ["calc.js", "util.js"],
                    "reviewed": "aaa",
                    "landed": "bbb",
                },
            }),
        );
        let row = event_row_in(&changed, &Facts::default()).unwrap();
        assert_eq!(row.title, "Merged");
        assert_eq!(
            row.detail.as_deref(),
            Some("into main \u{b7} Your pre-commit hook changed 2 files")
        );
        let show = row.hook_changes.expect("Show changes");
        assert_eq!(show.title, "Your pre-commit hook changed 2 files");
        assert_eq!(show.show, "Show changes");
        assert_eq!(
            (show.reviewed.as_str(), show.landed.as_str()),
            ("aaa", "bbb")
        );
        assert_eq!(show.files, ["calc.js", "util.js"]);

        let plain = event(
            EventKind::Merged,
            MIN,
            serde_json::json!({"target": "main", "commit": "bbb"}),
        );
        let row = event_row_in(&plain, &Facts::default()).unwrap();
        assert_eq!(row.detail.as_deref(), Some("into main"));
        assert_eq!(row.hook_changes, None);
    }

    /// d0133 (`s30-03`): a helper's rows name the agent in charge then, under the Stages filter: "Developer started a
    /// helper for 40.3" · "Wishlist page", "Developer sent 40.3 back: no empty state", "Developer merged 40.1",
    /// "Developer dropped 40.2" · its reason (T10).
    #[test]
    fn a_helpers_rows_name_the_agent_in_charge() {
        let mut dev = session("s1", 0, None, None);
        dev.agent = Some(otaq_core::session::SessionAgent {
            runs_for: "dev".into(),
            name: "Developer".into(),
        });
        let helper = |at, what: &str, label: &str, title: &str, note: Option<&str>| HistoryEvent {
            actor: Actor::Agent("SHOP-40".parse().unwrap()),
            ..event(
                EventKind::Helper,
                at,
                serde_json::json!({"piece": 3, "label": label, "title": title, "what": what, "note": note}),
            )
        };
        let events = [
            helper(MIN, "started", "40.3", "Wishlist page", None),
            helper(
                2 * MIN,
                "handed_back",
                "40.3",
                "Wishlist page",
                Some("Page done, with tests."),
            ),
            helper(
                3 * MIN,
                "sent_back",
                "40.3",
                "Wishlist page",
                Some("No empty state.\nAdd one."),
            ),
            helper(4 * MIN, "merged", "40.1", "Wishlist API", None),
            helper(
                5 * MIN,
                "dropped",
                "40.2",
                "Wishlist button",
                Some("The button moved to SHOP-41.\nNothing to keep."),
            ),
        ];
        let rows = oldest_first(rows_in(&events, &[dev], &[], &Facts::default()));
        let shown: Vec<(String, Option<String>, Kind)> = rows
            .iter()
            .filter(|r| !r.is_session)
            .map(|r| (r.title.clone(), r.detail.clone(), r.kind))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "Developer started a helper for 40.3".to_owned(),
                    Some("Wishlist page".to_owned()),
                    Kind::Stage
                ),
                (
                    "40.3 handed its piece back".to_owned(),
                    Some("Page done, with tests".to_owned()),
                    Kind::Stage
                ),
                (
                    "Developer sent 40.3 back: no empty state".to_owned(),
                    Some("Wishlist page".to_owned()),
                    Kind::Stage
                ),
                (
                    "Developer merged 40.1".to_owned(),
                    Some("Wishlist API".to_owned()),
                    Kind::Stage
                ),
                (
                    "Developer dropped 40.2".to_owned(),
                    Some("The button moved to SHOP-41".to_owned()),
                    Kind::Stage
                ),
            ]
        );
        // Without its agent session, the row still says who.
        let alone = event_row(&events[0]).unwrap();
        assert_eq!(alone.title, "The agent in charge started a helper for 40.3");
    }

    /// A Send back names the stage the check's fails went to (d0131, d0093): "You sent it back to Product spec", with
    /// the line comments it carried and the round; an Approve is "You approved it at Spec review" (no Pass, d0093).
    #[test]
    fn a_send_back_names_its_stage() {
        let row = |kind, payload| {
            let row = event_row(&event(kind, 0, payload)).unwrap();
            (row.title, row.detail)
        };
        assert_eq!(
            row(
                EventKind::SentBack,
                json!({"round": 1, "comments": 0, "to": "working", "stage": "Product spec"})
            ),
            ("You sent it back to Product spec".into(), None)
        );
        assert_eq!(
            row(
                EventKind::SentBack,
                json!({"round": 2, "comments": 3, "to": "working", "stage": "Dev"})
            ),
            (
                "You sent it back to Dev".into(),
                Some("3 comments \u{b7} round 2".into())
            )
        );
        assert_eq!(
            row(EventKind::Passed, json!({"stage": "Spec review"})),
            ("You approved it at Spec review".into(), None)
        );
    }

    /// #47: the ticket whose agent filed another one says so, under All.
    #[test]
    fn a_ticket_s_agent_created_another() {
        let row = event_row(&HistoryEvent {
            actor: Actor::Agent("DEMO-7".parse().unwrap()),
            ..event(
                EventKind::CreatedTicket,
                MIN,
                json!({"child": "DEMO-12", "title": "Fix the build", "to": "backlog"}),
            )
        })
        .unwrap();
        assert_eq!(row.title, "Created DEMO-12 Fix the build");
        assert_eq!(
            row.detail.as_deref(),
            Some("by DEMO-7's agent \u{b7} in Backlog")
        );
        assert_eq!(row.kind, Kind::Other);
    }

    /// E3-A2 (tuq 136): a follow-up's creation names the ticket and repo it was filed from.
    #[test]
    fn a_follow_up_says_where_it_was_filed_from() {
        let row = event_row_in(
            &event(
                EventKind::Created,
                MIN,
                json!({"title": "Follow up on SHOP-40 in frontend", "follow_up_of": "SHOP-40", "repo": "frontend"}),
            ),
            &Facts::default(),
        )
        .unwrap();
        assert_eq!(row.title, "Filed from SHOP-40 by Follow up on frontend");
    }

    /// T-0542 (d0129): SHOP-40's agent fixing a ticket it filed reads on both tickets: "Edited SHOP-42" and "Deleted
    /// SHOP-43 · merged into SHOP-42" on SHOP-40, "Edited by Milestone plan · SHOP-40" on SHOP-42.
    #[test]
    fn an_agent_fixing_what_it_filed() {
        let by_shop40 = |kind: EventKind, payload: serde_json::Value| HistoryEvent {
            actor: Actor::Agent("SHOP-40".parse().unwrap()),
            ..event(kind, MIN, payload)
        };
        let line = |e: HistoryEvent| {
            let row = event_row_in(
                &e,
                &Facts {
                    stages: BTreeMap::from([("plan".to_owned(), "Milestone plan".to_owned())]),
                    avatars: false,
                    agents: Vec::new(),
                },
            )
            .unwrap();
            (row.title, row.detail)
        };
        let rows = [
            (
                json!({"ticket": "SHOP-42", "change": "edited", "fields": ["title", "priority"]}),
                ("Edited SHOP-42", Some("title \u{b7} priority")),
            ),
            (
                json!({"ticket": "SHOP-41", "change": "dependency_added", "parent": "SHOP-40"}),
                ("Edited SHOP-41", Some("depends on SHOP-40")),
            ),
            (
                json!({"ticket": "SHOP-41", "change": "dependency_removed", "parent": "SHOP-42"}),
                ("Edited SHOP-41", Some("no longer depends on SHOP-42")),
            ),
            (
                json!({"ticket": "SHOP-42", "change": "choices_set", "choices": ["Dev: Quick developer"]}),
                ("Edited SHOP-42", Some("Dev: Quick developer")),
            ),
            (
                json!({"ticket": "SHOP-43", "change": "deleted", "title": "Order email",
                       "reason": "merged into SHOP-42"}),
                ("Deleted SHOP-43", Some("merged into SHOP-42")),
            ),
            (
                json!({"ticket": "SHOP-43", "change": "deleted", "title": "Order email"}),
                ("Deleted SHOP-43", None),
            ),
            (
                json!({"ticket": "SHOP-42", "change": "edited", "fields": ["plan"]}),
                ("Edited SHOP-42", Some("plan")),
            ),
        ];
        for (payload, (title, detail)) in rows {
            assert_eq!(
                line(by_shop40(EventKind::FixedCreatedTicket, payload)),
                (title.to_owned(), detail.map(str::to_owned))
            );
        }
        // On the ticket it changed.
        assert_eq!(
            line(by_shop40(
                EventKind::Updated,
                json!({"changes": [{"field": "title", "before": "a", "after": "b"}],
                       "author": {"kind": "agent", "name": "Planner", "stage": "plan"}}),
            )),
            (
                "Edited by Milestone plan \u{b7} SHOP-40".to_owned(),
                Some("title".to_owned())
            )
        );
        assert_eq!(
            line(by_shop40(
                EventKind::DependencyAdded,
                json!({"parent": "SHOP-40"})
            )),
            (
                "Dependency added".to_owned(),
                Some("depends on SHOP-40 \u{b7} by SHOP-40's agent".to_owned())
            )
        );
    }

    /// d0121: the warning's own words, git's reason under it.
    #[test]
    fn an_unreachable_remote() {
        let row = event_row(&event(
            EventKind::RemoteUnreachable,
            MIN,
            json!({ "went_on": "started", "branch": "main", "remote": "origin",
                    "reason": "git fetch --quiet origin failed (exit 128): Host key verification failed." }),
        ))
        .unwrap();
        assert_eq!(
            row.title,
            "Couldn\u{2019}t update main from origin \u{b7} started from your local main"
        );
        assert_eq!(
            row.detail.as_deref(),
            Some("git fetch --quiet origin failed (exit 128): Host key verification failed.")
        );
    }

    /// A hook's refusal stays in History with the hook's whole output, which the row opens.
    #[test]
    fn a_hook_refusal_keeps_its_output() {
        let row = event_row(&event(
            EventKind::HookRefused,
            MIN,
            json!({ "hook": { "name": "commit-msg", "step": "commit", "what": "the merge",
                    "output": "commitlint: subject may not be empty\ncommitlint: type must be one of [feat, fix]\n",
                    } }),
        ))
        .unwrap();
        assert_eq!(row.title, "Merge didn\u{2019}t go through");
        assert_eq!(
            row.detail.as_deref(),
            Some("commit-msg hook refused the merge")
        );
        assert_eq!(row.mark, Mark::Otaq);
        assert_eq!(row.kind, Kind::Stage);
        let opens = row.opens.unwrap();
        let lines: Vec<&str> = opens.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            lines,
            [
                "commitlint: subject may not be empty",
                "commitlint: type must be one of [feat, fix]"
            ]
        );
    }

    /// A PR's commit message the commit-msg hook refused: its own title, and the message above the hook's output.
    #[test]
    fn a_refused_pr_message_keeps_the_message() {
        let row = event_row(&event(
            EventKind::HookRefused,
            MIN,
            json!({ "hook": { "name": "commit-msg", "step": "reword", "what": "the PR",
                    "output": "commitlint: type must be one of [feat, fix]", "message": "update stuff" } }),
        ))
        .unwrap();
        assert_eq!(row.title, "PR didn\u{2019}t go through");
        assert_eq!(
            row.detail.as_deref(),
            Some("commit-msg hook refused the PR")
        );
        let opens = row.opens.unwrap();
        assert_eq!(
            opens.caption.as_deref(),
            Some("The message it refused: \u{201c}update stuff\u{201d}")
        );
        assert_eq!(opens.lines.len(), 1);
    }

    /// A failed round that sent the ticket back names its check and where it went (d0131), the nearest stage or not.
    #[test]
    fn a_failed_round_names_where_it_went() {
        use otaq_core::domain::ValidationOutcome;
        use otaq_core::domain::validation::ValidationTrigger;
        let record = |round| ValidationRecord {
            agent: None,
            round,
            trigger: ValidationTrigger::Agent,
            outcome: Some(ValidationOutcome::Fail),
            started_at: 20 * MIN,
            ended_at: Some(24 * MIN),
            duration_ms: Some(4 * MIN),
            session: None,
            report: Some("a.ts:1: wrong".into()),
            notes: Vec::new(),
            tokens: None,
        };
        let title = |back_to: &str| {
            let rows = rows_with_rounds(
                &[event(
                    EventKind::ValidationEnded,
                    24 * MIN + 3,
                    json!({ "round": 2, "outcome": "fail", "check": "Validate", "back_to": back_to }),
                )],
                &[],
                &[],
                &[record(2)],
                3,
                &Facts::default(),
            );
            (rows[0].title.clone(), rows[0].detail.clone().unwrap())
        };
        assert_eq!(
            title("Dev"),
            (
                "Validate failed \u{b7} back to Dev".into(),
                "round 2 \u{b7} agent submitted".into()
            )
        );
        assert_eq!(
            title("Product spec").0,
            "Validate failed \u{b7} back to Product spec"
        );
    }

    /// One entry per validation round in place of its bare event, sorted with the rest (VAL-12).
    #[test]
    fn validation_rounds_replace_their_events() {
        use otaq_core::domain::ValidationOutcome;
        use otaq_core::domain::validation::ValidationTrigger;
        let record = ValidationRecord {
            agent: None,
            round: 1,
            trigger: ValidationTrigger::Agent,
            outcome: Some(ValidationOutcome::Fail),
            started_at: 20 * MIN,
            ended_at: Some(24 * MIN),
            duration_ms: Some(4 * MIN),
            session: None,
            report: Some("a.ts:1: wrong".into()),
            notes: Vec::new(),
            tokens: None,
        };
        let rows = rows_with_rounds(
            &[
                event(EventKind::Created, 0, json!({})),
                event(
                    EventKind::ValidationEnded,
                    24 * MIN,
                    json!({ "round": 1, "outcome": "fail" }),
                ),
            ],
            &[],
            &[],
            &[record],
            3,
            &Facts::default(),
        );
        let titles: Vec<_> = rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["Round 1 · failed", "You created the ticket"]);
        // The check's agent ran the round: its time and tokens trail it.
        assert!(rows[0].ran);
        assert_eq!(rows[0].mark, Mark::Agent);
        // The verdict is the checker's comment (its own row, with its report): the round opens nothing (CMT-14).
        assert_eq!(rows[0].opens, None);
    }

    /// A round of two check agents is two entries, one per agent's record (d0130; their texts are T-0531's).
    #[test]
    fn a_round_of_two_check_agents_is_one_entry_per_agent() {
        use otaq_core::domain::ValidationOutcome;
        use otaq_core::domain::validation::ValidationTrigger;
        let record = |agent: &str, outcome| ValidationRecord {
            agent: Some(agent.into()),
            round: 1,
            trigger: ValidationTrigger::Agent,
            outcome: Some(outcome),
            started_at: 20 * MIN,
            ended_at: Some(24 * MIN),
            duration_ms: Some(4 * MIN),
            session: None,
            report: Some(format!("{agent}'s report")),
            notes: Vec::new(),
            tokens: None,
        };
        let rows = rows_with_rounds(
            &[],
            &[],
            &[],
            &[
                record("Security reviewer", ValidationOutcome::Fail),
                record("Validator", ValidationOutcome::Pass),
            ],
            3,
            &Facts::default(),
        );
        let titles: Vec<_> = rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Round 1 · Security reviewer failed",
                "Round 1 · Validator passed"
            ]
        );
        // The round sent the ticket back (d0131): the failing agent's entry names the check and where it went.
        let rows = rows_with_rounds(
            &[event(
                EventKind::ValidationEnded,
                24 * MIN,
                json!({ "round": 1, "outcome": "fail", "check": "Security", "back_to": "Product spec" }),
            )],
            &[],
            &[],
            &[
                record("Security reviewer", ValidationOutcome::Fail),
                record("Validator", ValidationOutcome::Pass),
            ],
            3,
            &Facts::default(),
        );
        let rows: Vec<_> = rows
            .iter()
            .map(|r| (r.title.as_str(), r.detail.as_deref().unwrap_or_default()))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "Security failed \u{b7} back to Product spec",
                    "round 1 \u{b7} Security reviewer \u{b7} agent submitted"
                ),
                ("Round 1 · Validator passed", "agent submitted")
            ]
        );
    }

    fn agent(name: &str, stage: &str, round: Option<u32>, tool: Tool) -> serde_json::Value {
        let mut a = json!({"kind": "agent", "id": name.to_lowercase(), "name": name, "tool": tool, "stage": stage});
        if let Some(r) = round {
            a["round"] = json!(r);
        }
        a
    }

    fn by_agent(kind: EventKind, at: i64, payload: serde_json::Value) -> HistoryEvent {
        HistoryEvent {
            actor: Actor::Agent("SHOP-34".parse().unwrap()),
            ..event(kind, at, payload)
        }
    }

    fn sign(lines: &[DiffLine]) -> Vec<String> {
        lines
            .iter()
            .map(|l| format!("{}{}", l.sign, l.text))
            .collect()
    }

    /// *05 → Row · History* (`s05-45` / `s05-46`), SHOP-34 word for word (the "Done when" sample built as "You edited
    /// the description · 1 line changed", 0067): description edits with their before / after, comments posted (one
    /// with a report), an edit with the original, a deleted comment with what it said and its report.
    #[test]
    fn description_and_comment_lines_read_like_the_frame() {
        let plan = "Admins can export the orders table as CSV, with the filters on screen.";
        let agreed =
            format!("{plan}\n## Agreed\n- CSV only, no Excel\n- admins only\n- up to 10,000 rows");
        let facts = Facts {
            stages: [
                ("product-spec", "Product spec"),
                ("dev", "Dev"),
                ("validate", "Validate"),
            ]
            .into_iter()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect(),
            avatars: true,
            agents: Vec::new(),
        };
        let events = [
            by_agent(
                EventKind::Updated,
                MIN,
                json!({"changes": [{"field": "body", "before": plan, "after": agreed}],
                       "author": agent("Spec writer", "product-spec", None, Tool::Claude)}),
            ),
            by_agent(
                EventKind::CommentPosted,
                2 * MIN,
                json!({"n": 1, "excerpt": "Agreed with you: CSV only, admins only. Reuse the CSV writer in export.rs from SHOP-12.",
                       "report": null, "author": agent("Spec writer", "product-spec", None, Tool::Claude)}),
            ),
            event(
                EventKind::CommentPosted,
                3 * MIN,
                json!({"n": 2, "excerpt": "Also keep the column order the same as the table on screen.",
                       "report": null, "author": {"kind": "user", "name": "me"}}),
            ),
            by_agent(
                EventKind::CommentPosted,
                4 * MIN,
                json!({"n": 3, "excerpt": "Done. Excel not added; left a TODO where it would go.",
                       "report": null, "author": agent("Rust developer", "dev", None, Tool::Claude)}),
            ),
            by_agent(
                EventKind::CommentPosted,
                5 * MIN,
                json!({"n": 4, "excerpt": "Fail: the 10,000 row limit isn't enforced; 3 tests fail in export_tests.rs.",
                       "report": {"bytes": 48 * 1024, "lines": 2310},
                       "author": agent("Validator", "validate", Some(2), Tool::Codex)}),
            ),
            event(
                EventKind::CommentEdited,
                6 * MIN,
                json!({"n": 3, "before": "Done. Excel not added; left a TODO where it would go.",
                       "after": "Done. Excel not added; left a TODO in export.rs where it would go.",
                       "author": agent("Rust developer", "dev", None, Tool::Claude)}),
            ),
            event(
                EventKind::Updated,
                7 * MIN,
                json!({"changes": [{"field": "body", "before": agreed,
                                    "after": agreed.replace("up to 10,000 rows", "up to 10,000 rows, then a message")}]}),
            ),
            event(
                EventKind::CommentDeleted,
                8 * MIN,
                json!({"n": 5, "body": "Retry with the old writer if this fails.",
                       "report": {"bytes": 6 * 1024, "lines": 120},
                       "author": agent("Rust developer", "dev", None, Tool::Claude)}),
            ),
        ];
        let rows = rows_in(&events, &[], &[], &facts);
        let lines: Vec<_> = rows
            .iter()
            .rev()
            .map(|r| (r.title.as_str(), r.detail.as_deref()))
            .collect();
        assert_eq!(
            lines,
            [
                (
                    "Spec writer \u{b7} Product spec edited the description \u{b7} added Agreed (4 lines)",
                    None
                ),
                (
                    "Spec writer \u{b7} Product spec commented",
                    Some("\u{201c}Agreed with you: CSV only, admins only\u{2026}\u{201d}")
                ),
                (
                    "You commented",
                    Some("\u{201c}Also keep the column order the same as\u{2026}\u{201d}")
                ),
                (
                    "Rust developer \u{b7} Dev commented",
                    Some("\u{201c}Done. Excel not added; left a TODO where\u{2026}\u{201d}")
                ),
                (
                    "Validator \u{b7} Validate \u{b7} round 2 commented \u{b7} with a report (48 KB)",
                    Some("\u{201c}Fail: the 10,000 row limit isn't\u{2026}\u{201d}")
                ),
                ("You edited Rust developer\u{2019}s comment", None),
                ("You edited the description \u{b7} 1 line changed", None),
                (
                    "You deleted a comment",
                    Some("\u{201c}Retry with the old writer if this fails.\u{201d}")
                ),
            ]
        );
        let at = |title: &str| rows.iter().find(|r| r.title.starts_with(title)).unwrap();
        // The description edit opens its before / after: the line before and the four added.
        let product_spec = at("Spec writer \u{b7} Product spec edited")
            .opens
            .clone()
            .unwrap();
        assert_eq!(
            (product_spec.label.as_str(), product_spec.caption.as_deref()),
            ("DESCRIPTION", Some("Before / after"))
        );
        assert_eq!(
            sign(&product_spec.lines),
            [
                plan.to_owned(),
                "+## Agreed".into(),
                "+- CSV only, no Excel".into(),
                "+- admins only".into(),
                "+- up to 10,000 rows".into()
            ]
        );
        assert_eq!(
            at("Spec writer \u{b7} Product spec edited").mark,
            Mark::Tool {
                avatar: crate::view_models::tool_avatar::ToolAvatarView::of(Tool::Claude, None)
            }
        );
        // Only the changed line and one around it, with "…" where lines were left out.
        let yours = at("You edited the description").opens.clone().unwrap();
        assert_eq!(
            sign(&yours.lines),
            [
                "- admins only".to_owned(),
                "-- up to 10,000 rows".into(),
                "+- up to 10,000 rows, then a message".into()
            ]
        );
        assert_eq!(at("You edited the description").mark, Mark::You);
        // The edited comment: before / after.
        let edited = at("You edited Rust").opens.clone().unwrap();
        assert_eq!(
            (edited.label.as_str(), edited.caption.as_deref()),
            ("COMMENT", Some("Before / after"))
        );
        assert_eq!(
            sign(&edited.lines),
            [
                "-Done. Excel not added; left a TODO where it would go.",
                "+Done. Excel not added; left a TODO in export.rs where it would go."
            ]
        );
        // Validate's comment and the deleted one open their reports (the deleted one's still opens).
        // These events are from before migration 0076: their report is the comment's attachment 1.
        let validate = at("Validator").opens.clone().unwrap();
        let report = &validate.attachments[0];
        assert_eq!(
            (
                report.n,
                report.chip.attachment,
                report.chip.size.as_str(),
                report.chip.open.as_deref()
            ),
            (4, 1, "\u{b7} 48 KB", Some("Open"))
        );
        let deleted = at("You deleted").opens.clone().unwrap();
        assert_eq!(
            sign(&deleted.lines),
            ["Retry with the old writer if this fails."]
        );
        assert_eq!(deleted.attachments[0].n, 5);
        // Never "Done when" (0067).
        assert!(rows.iter().all(|r| !r.title.contains("Done when")));
    }

    /// Activity (SHT-05, `s25-07`): SHOP-22's story newest first, under All · Comments · Stages · Description.
    #[test]
    fn activity_lists_newest_first_under_its_filters() {
        let before =
            "Users land on /login again right after signing in, about 1 in 20 times on Safari.";
        let after = format!(
            "{before}\n- the redirect waits for the session cookie\n- e2e/login.spec passes 20 times in a row"
        );
        let facts = Facts {
            stages: [("product-spec", "Product spec"), ("dev", "Dev")]
                .into_iter()
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
                .collect(),
            avatars: false,
            agents: Vec::new(),
        };
        let events = [
            event(EventKind::Created, MIN, json!({})),
            by_agent(
                EventKind::Updated,
                3 * MIN,
                json!({"changes": [{"field": "body", "before": before, "after": after}],
                       "author": agent("Spec writer", "product-spec", None, Tool::Claude)}),
            ),
            by_agent(
                EventKind::CommentPosted,
                4 * MIN,
                json!({"n": 1, "excerpt": "Repro: 18 of 20 pass on Safari.", "report": null,
                       "author": agent("Spec writer", "product-spec", None, Tool::Claude)}),
            ),
            event(
                EventKind::StageFinished,
                5 * MIN,
                json!({"stage": "product-spec", "to": "dev"}),
            ),
            event(
                EventKind::CommentPosted,
                6 * MIN,
                json!({"n": 2, "excerpt": "Don't touch the auth middleware's public API.", "report": null,
                       "author": {"kind": "user", "name": "me"}}),
            ),
            event(EventKind::Pinned, 7 * MIN, json!({})),
        ];
        let sessions = [session("dev", 5 * MIN, None, None)];
        let rows = rows_in(&events, &sessions, &[], &facts);
        let kinds: Vec<Kind> = rows.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Other,
                Kind::Comment,
                Kind::Session,
                Kind::Stage,
                Kind::Comment,
                Kind::Description,
                Kind::Other
            ]
        );
        assert_eq!(rows[6].title, "You created the ticket", "newest first");
        assert_eq!(filtered(&rows, Filter::All).len(), rows.len());
        assert_eq!(filtered(&rows, Filter::Sessions).len(), 1);
        assert!(filtered(&rows, Filter::Questions).is_empty());
        assert!(filtered(&rows, Filter::Checks).is_empty());
        // The description edit opens its before / after.
        let opens = rows
            .iter()
            .find(|r| r.kind == Kind::Description)
            .and_then(|r| r.opens.clone())
            .unwrap();
        assert_eq!(opens.caption.as_deref(), Some("Before / after"));
        assert_eq!(
            Filter::ALL.map(Filter::label),
            ["All", "Questions", "Checks", "Sessions"]
        );
    }

    #[test]
    fn other_description_changes_and_who_made_them() {
        let facts = Facts::default();
        let row = |e: HistoryEvent| event_row_in(&e, &facts).unwrap();
        // Lines removed; another field changed with it; an agent with no author recorded.
        let removed = row(event(
            EventKind::Updated,
            MIN,
            json!({"changes": [{"field": "body", "before": "Plan\n## Out of scope\n- Excel", "after": "Plan"},
                               {"field": "title", "before": "a", "after": "b"}]}),
        ));
        assert_eq!(
            removed.title,
            "You edited the description \u{b7} removed Out of scope (2 lines)"
        );
        assert_eq!(removed.detail.as_deref(), Some("title"));
        // An agent that edits or deletes its own comment.
        let own = row(by_agent(
            EventKind::CommentEdited,
            MIN,
            json!({"n": 3, "before": "a", "after": "b", "author": agent("Rust developer", "dev", None, Tool::Claude)}),
        ));
        assert_eq!(own.title, "Rust developer \u{b7} dev edited its comment");
        assert_eq!(own.mark, Mark::Agent, "avatars hidden");
        let gone = row(by_agent(
            EventKind::CommentDeleted,
            MIN,
            json!({"n": 3, "body": "x", "report": null, "author": agent("Rust developer", "dev", None, Tool::Claude)}),
        ));
        assert_eq!(gone.title, "Rust developer \u{b7} dev deleted its comment");
        assert_eq!(gone.opens.unwrap().attachments, []);
        // tuq 001: a comment with three attachments, and a deleted one that still opens each.
        let three = json!([
            {"n": 1, "name": "shot.png", "kind": "image", "bytes": 1024 * 1024},
            {"n": 2, "name": "run.txt", "kind": "text", "bytes": 1024 * 1024, "lines": 40},
            {"n": 3, "name": "repro.zip", "kind": "other", "bytes": 102 * 1024},
        ]);
        let posted = row(event(
            EventKind::CommentPosted,
            MIN,
            json!({"n": 6, "excerpt": "Three files.", "attachments": three,
                   "author": {"kind": "user", "name": "me"}}),
        ));
        assert_eq!(
            posted.title,
            "You commented \u{b7} with 3 attachments (2.1 MB)"
        );
        let one = row(event(
            EventKind::CommentPosted,
            MIN,
            json!({"n": 7, "excerpt": "One.", "author": {"kind": "user", "name": "me"},
                   "attachments": [{"n": 1, "name": "run.txt", "kind": "text", "bytes": 48 * 1024, "lines": 9}]}),
        ));
        assert_eq!(one.title, "You commented \u{b7} with run.txt (48 KB)");
        let deleted = row(event(
            EventKind::CommentDeleted,
            MIN,
            json!({"n": 6, "body": "Three files.", "attachments": three,
                   "author": {"kind": "user", "name": "me"}}),
        ));
        let deleted = deleted.opens.unwrap();
        // tuq 004: its image is a thumbnail that still opens full size.
        let thumbnails: Vec<(u32, u32, &str, &str)> = deleted
            .thumbnails
            .iter()
            .map(|t| {
                (
                    t.n,
                    t.thumbnail.attachment,
                    t.thumbnail.name.as_str(),
                    t.thumbnail.open.as_str(),
                )
            })
            .collect();
        assert_eq!(thumbnails, [(6, 1, "shot.png", "Open shot.png full size")]);
        let opens: Vec<(u32, u32, String, Option<String>)> = deleted
            .attachments
            .into_iter()
            .map(|a| (a.n, a.chip.attachment, a.chip.name, a.chip.open))
            .collect();
        assert_eq!(
            opens,
            [
                (6, 2, "run.txt".to_owned(), Some("Open".to_owned())),
                (6, 3, "repro.zip".to_owned(), None),
            ]
        );
        // The user's own comment edited.
        let mine = row(event(
            EventKind::CommentEdited,
            MIN,
            json!({"n": 2, "before": "a", "after": "b", "author": {"kind": "user", "name": "me"}}),
        ));
        assert_eq!(mine.title, "You edited your comment");
        assert_eq!(mine.detail, None, "only its text changed");
        // tuq 008: an edit that removed one attachment and added another names both, and still opens the removed one.
        let changed = row(event(
            EventKind::CommentEdited,
            MIN,
            json!({"n": 2, "before": "a", "after": "a", "author": {"kind": "user", "name": "me"},
                   "removed": [{"n": 1, "name": "shot.png", "kind": "image", "bytes": 1024}],
                   "added": [{"n": 3, "name": "run.txt", "kind": "text", "bytes": 2048, "lines": 4},
                             {"n": 4, "name": "fixed.png", "kind": "image", "bytes": 1024}]}),
        ));
        assert_eq!(changed.title, "You edited your comment");
        assert_eq!(
            changed.detail.as_deref(),
            Some("Removed shot.png \u{b7} added run.txt, fixed.png")
        );
        let opens = changed.opens.unwrap();
        let thumbnails: Vec<(u32, u32, &str, Option<&str>)> = opens
            .thumbnails
            .iter()
            .map(|t| {
                (
                    t.n,
                    t.thumbnail.attachment,
                    t.thumbnail.name.as_str(),
                    t.change.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            thumbnails,
            [
                (2, 1, "shot.png", Some("Removed")),
                (2, 4, "fixed.png", Some("Added")),
            ]
        );
        let chips: Vec<(u32, &str, Option<&str>, Option<&str>)> = opens
            .attachments
            .iter()
            .map(|a| {
                (
                    a.chip.attachment,
                    a.chip.name.as_str(),
                    a.chip.open.as_deref(),
                    a.change.as_deref(),
                )
            })
            .collect();
        assert_eq!(chips, [(3, "run.txt", Some("Open"), Some("Added"))]);
        let only_added = row(event(
            EventKind::CommentEdited,
            MIN,
            json!({"n": 2, "before": "a", "after": "a", "author": {"kind": "user", "name": "me"},
                   "added": [{"n": 3, "name": "fixed.png", "kind": "image", "bytes": 1024}]}),
        ));
        assert_eq!(only_added.detail.as_deref(), Some("Added fixed.png"));
        // An edit of other fields only stays "Edited · by you".
        let title = row(event(
            EventKind::Updated,
            MIN,
            json!({"changes": [{"field": "title", "before": "a", "after": "b"}]}),
        ));
        assert_eq!((title.title.as_str(), title.opens), ("Edited", None));
    }

    /// A recorded decision (DEC-02; *05 · Ticket side sheet → Row · Recorded decisions (0084)*).
    #[test]
    fn a_recorded_decision_reads_as_the_frame() {
        let rows = rows(
            &[
                event(
                    EventKind::DecisionRecorded,
                    MIN,
                    json!({
                        "ordinal": 1,
                        "question": "Split fullName everywhere, or only in the profile form?",
                        "built": "only in the profile form",
                        "other_options": ["everywhere"],
                        "why": "the description only mentions the profile form",
                    }),
                ),
                event(
                    EventKind::DecisionRecorded,
                    2 * MIN,
                    json!({
                        "ordinal": 2,
                        "question": "Order of saved items?",
                        "built": "newest first",
                        "other_options": ["oldest first", "by price"],
                        "why": "w",
                    }),
                ),
            ],
            &[],
            &[],
        );
        assert_eq!(
            rows[1].title,
            "Recorded a decision: Split fullName everywhere, or only in the profile form?"
        );
        assert_eq!(
            rows[1].detail.as_deref(),
            Some("Built: only in the profile form \u{b7} Other option: everywhere")
        );
        assert_eq!(
            rows[0].detail.as_deref(),
            Some("Built: newest first \u{b7} Other options: oldest first \u{b7} by price")
        );
    }

    /// Approve kept them, and Change… sent back (DEC-05, DEC-06; *05 → Row · Recorded decisions (0084)*).
    #[test]
    fn kept_and_changed_decisions_read_as_the_frame() {
        let rows = rows(
            &[
                event(
                    EventKind::DecisionsKept,
                    MIN,
                    json!({
                        "count": 1,
                        "decisions": [{
                            "ordinal": 1,
                            "question": "Split fullName everywhere, or only in the profile form?",
                            "built": "only in the profile form",
                        }],
                    }),
                ),
                event(
                    EventKind::DecisionChanged,
                    2 * MIN,
                    json!({
                        "ordinal": 1,
                        "question": "Split fullName everywhere, or only in the profile form?",
                        "to": "sent_back",
                        "text": "Split fullName everywhere",
                        "round": 2,
                    }),
                ),
            ],
            &[],
            &[],
        );
        assert_eq!(rows[1].title, "Kept by you \u{b7} 1 decision");
        assert_eq!(
            rows[1].detail.as_deref(),
            Some("Split fullName \u{2026} \u{2192} only in the profile form")
        );
        assert_eq!(rows[0].title, "Changed by you \u{2192} sent back");
        assert_eq!(
            rows[0].detail.as_deref(),
            Some("\u{201c}Split fullName everywhere\u{201d} \u{b7} round 2 starts")
        );
        assert_eq!(
            short_question("Order of saved items?"),
            "Order of saved items?"
        );
    }

    /// T-0406 (Q263, AGM-10): "Finished Product spec" and "Finished Dev" for stages that end on their way to anything
    /// but a human check, "Submitted for review" before one, and "Closed · nothing to merge" with the reason on a
    /// ticket `stage done` closed before it finished as Done.
    #[test]
    fn how_stages_ended() {
        let rows = rows(
            &[
                event(
                    EventKind::StageFinished,
                    MIN,
                    json!({"stage": "Product spec", "stage_id": "product-spec", "summary": "Agreed: CSV.\nWith a header."}),
                ),
                event(
                    EventKind::StageFinished,
                    2 * MIN,
                    json!({"stage": "Dev", "stage_id": "dev", "summary": "CSV export."}),
                ),
                event(
                    EventKind::ReviewSubmitted,
                    3 * MIN,
                    json!({"summary": "CSV export, sorted."}),
                ),
                event(
                    EventKind::Closed,
                    4 * MIN,
                    json!({"from": "working", "nothing_to_merge": true, "reason": "Already fixed in SHOP-31."}),
                ),
            ],
            &[],
            &[],
        );
        let lines: Vec<_> = rows
            .iter()
            .map(|r| (r.title.as_str(), r.detail.as_deref()))
            .collect();
        assert_eq!(
            lines,
            [
                (
                    "Closed \u{b7} nothing to merge",
                    Some("Already fixed in SHOP-31.")
                ),
                ("Submitted for review", Some("CSV export, sorted.")),
                ("Finished Dev", Some("CSV export.")),
                ("Finished Product spec", Some("Agreed: CSV.")),
            ]
        );
    }

    /// Done from the Approve menu with nothing to merge: "Done · nothing to merge", by whom.
    #[test]
    fn done_with_nothing_to_merge_reads_so() {
        let by_user = rows(
            &[event(
                EventKind::DoneWithoutMerge,
                MIN,
                json!({"from": "ready_for_review", "nothing_to_merge": true}),
            )],
            &[],
            &[],
        );
        assert_eq!(by_user[0].title, "Done \u{b7} nothing to merge");
        assert!(by_user[0].detail.is_some());

        // An agent's `otaq stage done`: its reason's first line.
        let by_agent = rows(
            &[event(
                EventKind::DoneWithoutMerge,
                MIN,
                json!({"from": "working", "nothing_to_merge": true, "reason": "Already fixed in SHOP-31.\nNo change."}),
            )],
            &[],
            &[],
        );
        assert_eq!(by_agent[0].title, "Done \u{b7} nothing to merge");
        assert_eq!(
            by_agent[0].detail.as_deref(),
            Some("Already fixed in SHOP-31.")
        );
    }

    /// The ticket it was merged into was closed: "SHOP-18 was closed; back to review", by whom.
    #[test]
    fn a_closed_host_reads_back_to_review() {
        let rows = rows(
            &[event(
                EventKind::HostClosed,
                MIN,
                json!({"from": "merged_into", "host": "SHOP-18"}),
            )],
            &[],
            &[],
        );
        assert_eq!(rows[0].title, "SHOP-18 was closed; back to review");
        assert_eq!(rows[0].detail.as_deref(), Some("by you"));
    }

    /// A ticket merged into another lands with it: "Landed with SHOP-18", and "Done · not merged" when that ticket
    /// finished without a merge.
    #[test]
    fn landing_with_the_host_reads_so() {
        let landed = |payload| rows(&[event(EventKind::Landed, MIN, payload)], &[], &[]);
        let merged = landed(json!({"from": "merged_into", "with": "SHOP-18", "commit": "abc"}));
        assert_eq!(merged[0].title, "Landed with SHOP-18");
        assert_eq!(merged[0].detail, None);
        let not_merged =
            landed(json!({"from": "merged_into", "with": "SHOP-18", "not_merged": true}));
        assert_eq!(
            not_merged[0].detail.as_deref(),
            Some("Done \u{b7} not merged")
        );
    }

    /// Q77: the exit row names the session's tool by its command.
    #[test]
    fn an_exit_names_the_tool() {
        let exit = |payload| {
            rows(&[event(EventKind::Interrupted, MIN, payload)], &[], &[])[0]
                .detail
                .clone()
        };
        assert_eq!(
            exit(json!({"reason": "crash", "session": "s1", "tool": "codex", "from": "working"})),
            Some("codex exited (crash) · conversation saved".to_owned())
        );
        assert_eq!(
            exit(json!({"reason": "exit 1", "session": "s1", "tool": "claude"})),
            Some("claude exited (exit 1) · conversation saved".to_owned())
        );
        assert_eq!(
            exit(json!({"reason": "crash", "session": "s1"})),
            Some("the agent exited (crash) · conversation saved".to_owned())
        );
    }

    #[test]
    fn recovery_events_read_like_the_frame() {
        let rows = rows(
            &[
                event(
                    EventKind::Interrupted,
                    3 * MIN,
                    json!({"reason": "restart", "from": "working"}),
                ),
                event(EventKind::Resumed, 4 * MIN, json!({"from": "interrupted"})),
                event(
                    EventKind::StartedFromScratch,
                    5 * MIN,
                    json!({"tool": "claude", "old_tool_session_id": "3be94c10-x"}),
                ),
                event(
                    EventKind::ResumeFailed,
                    6 * MIN,
                    json!({"tool": "claude", "tool_session_id": "3be94c10-x"}),
                ),
            ],
            &[],
            &[],
        );
        let shown: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r.title.as_str(), r.detail.as_deref().unwrap_or_default()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Resume failed", "conversation 3be94c10-x not found"),
                (
                    "Started from scratch (resume failed)",
                    "same worktree · old conversation 3be94c10-x"
                ),
                ("Resumed", "same conversation · by you"),
                ("Interrupted by restart", "conversation saved"),
            ]
        );
    }

    #[test]
    fn a_pause_reads_paused() {
        let rows = rows(
            &[
                event(
                    EventKind::Interrupted,
                    3 * MIN,
                    json!({"reason": "paused", "from": "working"}),
                ),
                event(
                    EventKind::SessionEnded,
                    4 * MIN,
                    json!({"reason": "paused", "session": "s2"}),
                ),
            ],
            &[],
            &[],
        );
        let shown: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r.title.as_str(), r.detail.as_deref().unwrap_or_default()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Session ended (paused)", ""),
                ("Paused", "conversation saved"),
            ]
        );
    }

    #[test]
    fn sessions_and_events_newest_first() {
        let sessions = vec![
            session("b", 100 * MIN, None, None),
            session("a", 10 * MIN, Some(82 * MIN), Some("service stopped")),
        ];
        let events = vec![
            event(EventKind::Started, 10 * MIN, json!({})),
            event(
                EventKind::StartInterrupted,
                5 * MIN,
                json!({"step": "setup", "message": "setup command failed (exit 1):\nERR"}),
            ),
            event(
                EventKind::Moved,
                2 * MIN,
                json!({"from": "backlog", "to": "queued"}),
            ),
            event(EventKind::Created, MIN, json!({})),
        ];
        let rows = rows(&events, &sessions, &[]);
        let titles: Vec<_> = rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Agent session started",
                "Agent session ended",
                "Agent session started",
                "Start failed",
                "Started",
                "You created the ticket"
            ]
        );
        assert_eq!(rows[0].duration, "running");
        assert_eq!(
            rows[0].cost(),
            None,
            "a running session's end is still to come"
        );
        assert_eq!(rows[1].duration, "72 min");
        assert_eq!(rows[1].detail.as_deref(), Some("service stopped"));
        assert_eq!(rows[1].cost().as_deref(), Some("\u{b7} 72 min"));
        assert_eq!(rows[2].detail.as_deref(), Some("Claude Code"));
        assert_eq!(rows[2].tool_session_id.as_deref(), Some("3be94c10-a"));
        assert_eq!(
            rows[3].detail.as_deref(),
            Some("setup command failed: setup command failed (exit 1):")
        );
        assert_eq!(rows[3].mark, Mark::Otaq);
        assert_eq!(rows[5].detail, None);
        assert_eq!(rows[5].mark, Mark::You);
        assert!(rows.iter().all(|r| r.tokens == "—"));
    }

    /// Q432 (`s25-07`): Activity reads as a timeline: who, a plain sentence, and the duration and tokens only after
    /// a row where an agent ran, never as "0 tokens" or a dollar figure.
    #[test]
    fn activity_rows_read_as_a_timeline() {
        let events = vec![event(EventKind::Created, 0, json!({}))];
        let mut spec_writer = session("g", 5 * MIN, Some(23 * MIN), Some("exited"));
        spec_writer.model = Some("sonnet".into());
        let shell = SessionInfo {
            kind: SessionKind::Shell,
            ..session("sh", 6 * MIN, Some(30 * MIN), None)
        };
        let usage = vec![SessionUsage {
            session: "g".into(),
            tokens: Some(otaq_core::usage::Tokens {
                input: 60_000,
                cached: 0,
                output: 4_000,
                reasoning: None,
            }),
        }];
        let base = rows_in(
            &events,
            &[spec_writer.clone(), shell],
            &usage,
            &Facts::default(),
        );
        // Before the named agents are read: the session's own words.
        let plain = oldest_first(base.clone());
        assert_eq!(plain[1].title, "Agent session started");
        assert_eq!(
            plain[1].detail.as_deref(),
            Some("Claude Code \u{b7} sonnet")
        );
        assert_eq!(plain[3].title, "Agent session ended");
        let named = oldest_first(with_agents(
            base,
            &[HistoryLine::Session {
                session: "g".into(),
                started: "Product spec started \u{b7} Claude Code \u{b7} sonnet".into(),
                detail: "claude-sonnet-5-5".into(),
                note: None,
                ended: "Product spec finished \u{b7} Claude Code \u{b7} sonnet".into(),
                quiet: "Session \u{b7} Product spec \u{b7} Claude Code \u{b7} sonnet".into(),
            }],
        ));
        // History keeps one quiet row per agent session, with its id, its times and its tokens; the Shell's stays.
        let one = one_row_per_session(named.clone());
        let quiet: Vec<_> = one
            .iter()
            .map(|r| (r.title.as_str(), r.is_quiet()))
            .collect();
        assert_eq!(
            quiet,
            [
                ("You created the ticket", false),
                (
                    "Session \u{b7} Product spec \u{b7} Claude Code \u{b7} sonnet",
                    true
                ),
                ("Terminal", false),
            ]
        );
        assert_eq!(one[1].tool_session_id.as_deref(), Some("3be94c10-g"));
        assert_eq!(one[1].ended, Some(23 * MIN));
        assert_eq!(one[1].tokens, "64k");
        assert_eq!(one[1].short_id().as_deref(), Some("3be94c10-\u{2026}"));
        assert_eq!(one[1].kind, Kind::Session);
        let read: Vec<_> = named
            .iter()
            .map(|r| (r.title.as_str(), r.mark.clone(), r.cost()))
            .collect();
        assert_eq!(
            read,
            [
                ("You created the ticket", Mark::You, None),
                (
                    "Product spec started \u{b7} Claude Code \u{b7} sonnet",
                    Mark::Agent,
                    None
                ),
                ("Terminal", Mark::You, None),
                (
                    "Product spec finished \u{b7} Claude Code \u{b7} sonnet",
                    Mark::Agent,
                    Some("\u{b7} 18 min \u{b7} 64k tokens".to_owned())
                ),
            ]
        );
        assert_eq!(named[1].detail.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(named[1].tool_session_id.as_deref(), Some("3be94c10-g"));
        assert_eq!(named[3].detail.as_deref(), Some("exited"));
        // With avatars on, the agent's rows show its tool.
        let facts = Facts {
            avatars: true,
            ..Facts::default()
        };
        let shown = session_rows(&spec_writer, &usage, &facts);
        assert!(matches!(shown[0].mark, Mark::Tool { .. }));
        // An agent row with nothing recorded has no trailing text; tokens alone read alone.
        let end = &named[3];
        let unknown = HistoryRow {
            duration: "\u{2014}".into(),
            tokens: "\u{2014}".into(),
            ..end.clone()
        };
        assert_eq!(unknown.cost(), None);
        let none = HistoryRow {
            duration: "\u{2014}".into(),
            tokens: "0".into(),
            ..end.clone()
        };
        assert_eq!(none.cost(), None, "never \"0 tokens\"");
        let tokens_only = HistoryRow {
            duration: "running".into(),
            ..end.clone()
        };
        assert_eq!(tokens_only.cost().as_deref(), Some("\u{b7} 64k tokens"));
        // What happened on its own is Otaq's.
        let restart = event_row(&event(
            EventKind::Interrupted,
            0,
            json!({"reason": "restart"}),
        ))
        .unwrap();
        assert_eq!((restart.cost(), restart.mark), (None, Mark::Otaq));
    }

    /// Decisions 069, 102: a session's quiet row names the tuq its tool had, from the session's record; a session
    /// with none recorded (no tuq on its tool, or from before tuq was recorded) says nothing about tuq, and a shell's
    /// row never does.
    #[test]
    fn a_session_row_names_the_tuq_it_ran() {
        let events = vec![event(EventKind::Created, 0, json!({}))];
        let spec = SessionInfo {
            tuq_version: Some("2026.11.12".into()),
            ..session("g", 5 * MIN, Some(23 * MIN), Some("exited"))
        };
        let dev = session("d", 30 * MIN, None, None);
        let shell = SessionInfo {
            kind: SessionKind::Shell,
            tuq_version: Some("2026.11.12".into()),
            ..session("sh", 6 * MIN, Some(7 * MIN), None)
        };
        let rows = with_agents(
            rows_in(&events, &[spec, dev, shell], &[], &Facts::default()),
            &[HistoryLine::Session {
                session: "g".into(),
                started: "Product spec started \u{b7} Claude Code \u{b7} sonnet".into(),
                detail: "default".into(),
                note: None,
                ended: "Product spec finished \u{b7} Claude Code \u{b7} sonnet".into(),
                quiet: "Session \u{b7} Product spec \u{b7} Claude Code \u{b7} sonnet".into(),
            }],
        );
        let titles: Vec<_> = oldest_first(one_row_per_session(rows))
            .into_iter()
            .map(|r| r.title)
            .collect();
        assert_eq!(
            titles,
            [
                "You created the ticket",
                "Session \u{b7} Product spec \u{b7} Claude Code \u{b7} sonnet \u{b7} tuq 2026.11.12",
                "Terminal",
                // A session no stage line names reads by its tool (UX-65).
                "Session \u{b7} Claude Code",
            ]
        );
    }

    #[test]
    fn durations_round_to_minutes() {
        let facts = Facts::default();
        let r = session_rows(
            &session("x", 0, Some(125 * MIN + 30_000), Some("exit 0")),
            &[],
            &facts,
        );
        assert_eq!(r[1].duration, "2 h 5 min");
        let r = session_rows(&session("y", 0, Some(30_000), None), &[], &facts);
        assert_eq!(r[1].duration, "0 min");
    }

    /// AGM-08: a stage choice's line.
    #[test]
    fn a_stage_choice_line() {
        let p = serde_json::json!({
            "stage": "Dev", "choice": "Quick developer", "set_by": "project_agent", "by": "Noyan",
            "reason": "typo fix"
        });
        assert_eq!(
            choice_line(&p),
            (
                "Dev: Quick developer (set by Noyan)".to_owned(),
                Some("typo fix".to_owned())
            )
        );
    }

    /// FLW-05: a choice the flow no longer offers, dropped when its stage started.
    #[test]
    fn a_dropped_choice_line() {
        let e = event(
            EventKind::ChoiceDropped,
            1,
            serde_json::json!({
                "stage": "Dev", "stage_id": "dev", "chose": "Quick developer", "runs": "Rust developer"
            }),
        );
        let row = event_row(&e).unwrap();
        assert_eq!(
            row.title,
            "Quick developer is no longer an option for Dev \u{b7} runs Rust developer"
        );
        assert_eq!(row.detail, None);
    }

    /// T8: a choice an agent stored that the service now refuses, cleared once: by Otaq, saying why.
    #[test]
    fn a_cleared_choice_line() {
        let row = |payload| event_row(&event(EventKind::StageChoiceCleared, 1, payload)).unwrap();
        let skip = row(serde_json::json!({
            "stage": "Product spec", "stage_id": "spec", "choice": "skip", "set_by": "project_agent", "by": "Noyan"
        }));
        assert_eq!(skip.title, "Product spec: Noyan\u{2019}s skip cleared");
        assert_eq!(
            skip.detail.as_deref(),
            Some("only the user skips stages now")
        );
        assert_eq!(skip.mark, Mark::Otaq);
        let agents_skip = row(serde_json::json!({
            "stage": "Validate", "stage_id": "validate", "choice": "skip", "set_by": "agent", "by": "Spec writer"
        }));
        assert_eq!(
            agents_skip.title,
            "Validate: Spec writer\u{2019}s skip cleared"
        );
        let pick = row(serde_json::json!({
            "stage": "Dev", "stage_id": "dev", "choice": "Quick developer", "set_by": "project_agent", "by": "Noyan"
        }));
        assert_eq!(
            pick.title,
            "Dev: Noyan\u{2019}s choice of Quick developer cleared"
        );
        assert_eq!(
            pick.detail.as_deref(),
            Some("Noyan sets only the stage choices the user names")
        );
        // Only the user picks a stage's agent: a ticket agent's pick, cleared.
        let agents_pick = row(serde_json::json!({
            "stage": "Validate", "stage_id": "validate", "choice": "Strong", "set_by": "agent", "by": "Developer"
        }));
        assert_eq!(
            agents_pick.title,
            "Validate: Developer\u{2019}s choice of Strong cleared"
        );
        assert_eq!(
            agents_pick.detail.as_deref(),
            Some("only the user picks a stage\u{2019}s agent now")
        );
        // Named by its id only: the flow's name for it reads.
        let facts = Facts {
            stages: [("spec".to_owned(), "Product spec".to_owned())].into(),
            ..Facts::default()
        };
        let by_id = event_row_in(
            &event(
                EventKind::StageChoiceCleared,
                1,
                serde_json::json!({"stage": "spec", "stage_id": "spec", "choice": "skip", "by": "Noyan"}),
            ),
            &facts,
        )
        .unwrap();
        assert_eq!(by_id.title, "Product spec: Noyan\u{2019}s skip cleared");
    }

    /// APN-04: Apply now's moves name the stage that went: "Moved to Review" · "by you · Security was removed".
    #[test]
    fn apply_now_moves_name_the_removed_stage() {
        let row = |kind, payload| event_row(&event(kind, 1, payload)).unwrap();
        let moved = row(
            EventKind::Dragged,
            serde_json::json!({ "stage": "Review", "back": false, "skipped": [], "removed": "Security" }),
        );
        assert_eq!(moved.title, "Moved to Review");
        assert_eq!(
            moved.detail.as_deref(),
            Some("by you \u{b7} Security was removed")
        );
        let skipped = row(
            EventKind::Dragged,
            serde_json::json!({ "stage": "QA", "back": false, "skipped": ["Dev"], "removed": "Product spec" }),
        );
        assert_eq!(
            skipped.detail.as_deref(),
            Some("Skipped Dev \u{b7} by you \u{b7} Product spec was removed")
        );
        let parked = row(
            EventKind::Parked,
            serde_json::json!({ "removed": "Product spec" }),
        );
        assert_eq!(
            parked.detail.as_deref(),
            Some("by you \u{b7} Product spec was removed")
        );
        let dragged = row(
            EventKind::Dragged,
            serde_json::json!({ "stage": "Dev", "back": true }),
        );
        assert_eq!(
            dragged.detail.as_deref(),
            Some("by you"),
            "an ordinary drag says nothing more"
        );
    }

    /// An agent asked to send the ticket back and the user did: the row names the stage, who asked, the reason and
    /// the user's answer, and that a skip was cleared (only the user skips a stage, so only the user undoes a skip).
    #[test]
    fn a_send_back_the_user_chose_names_the_reason_and_the_answer() {
        let row = |payload| event_row(&event(EventKind::Dragged, 1, payload)).unwrap();
        let sent = row(serde_json::json!({
            "stage": "Product spec", "back": true, "skipped": [], "run_by_you": false,
            "note": "Dev sent it back to Product spec: Refunds over 30 days aren't specified.",
            "asked_by": "Dev", "reason": "Refunds over 30 days aren't specified.\nMore lines.",
            "skip_cleared": true,
        }));
        assert_eq!(sent.title, "Sent back to Product spec");
        assert_eq!(
            sent.detail.as_deref(),
            Some(
                "Dev asked: Refunds over 30 days aren't specified. \u{b7} you sent it back \u{b7} no longer skipped"
            )
        );
        let ran = row(serde_json::json!({
            "stage": "Dev", "back": true, "asked_by": "Validate", "reason": "The API shape is wrong.",
            "skip_cleared": false,
        }));
        assert_eq!(
            ran.detail.as_deref(),
            Some("Validate asked: The API shape is wrong. \u{b7} you sent it back")
        );
    }

    /// T-0498 (d0125): ticking a manual check at review is a History line with the item.
    #[test]
    fn ticking_a_manual_check_is_a_history_line() {
        let row = |ticked| {
            event_row(&event(
                EventKind::ManualCheckTicked,
                1,
                serde_json::json!({ "n": 2, "text": "Reload a never-visited page offline", "ticked": ticked }),
            ))
            .unwrap()
        };
        let ticked = row(true);
        assert_eq!(ticked.title, "Ticked a manual check");
        assert_eq!(
            ticked.detail.as_deref(),
            Some("\u{201c}Reload a never-visited page offline\u{201d} \u{b7} by you")
        );
        assert_eq!(row(false).title, "Unticked a manual check");
    }

    /// tuq 007: a comment of only attachments has no empty quote under its row: the title names what it carried, and
    /// opening it shows only its attachments.
    #[test]
    fn a_comment_of_only_attachments_has_no_empty_line() {
        let shot = serde_json::json!([{"n": 1, "name": "shot.png", "kind": "image", "bytes": 1024 * 1024}]);
        let me = serde_json::json!({"kind": "user", "name": "me"});
        let posted = event_row(&event(
            EventKind::CommentPosted,
            MIN,
            serde_json::json!({"n": 3, "excerpt": "", "attachments": shot, "author": me}),
        ))
        .unwrap();
        assert_eq!(posted.title, "You commented \u{b7} with shot.png (1 MB)");
        assert_eq!(posted.detail, None);
        let opens = posted.opens.unwrap();
        assert!(opens.lines.is_empty());
        assert_eq!(opens.thumbnails.len(), 1);
        let deleted = event_row(&event(
            EventKind::CommentDeleted,
            MIN,
            serde_json::json!({"n": 3, "body": "", "attachments": shot, "author": me}),
        ))
        .unwrap();
        assert_eq!(
            deleted.title,
            "You deleted a comment \u{b7} with shot.png (1 MB)"
        );
        assert_eq!(deleted.detail, None);
        // With text, the deleted row keeps its quote and its plain title.
        let worded = event_row(&event(
            EventKind::CommentDeleted,
            MIN,
            serde_json::json!({"n": 4, "body": "Look here.", "attachments": shot, "author": me}),
        ))
        .unwrap();
        assert_eq!(worded.title, "You deleted a comment");
        assert_eq!(worded.detail.as_deref(), Some("\u{201c}Look here.\u{201d}"));
    }

    /// Several repos (tuq 136, 134, 137): the Merged row names every repo's target; a home merged locally in a PR
    /// delivery has its own row; a fetch warning and a failed merge check name their repo.
    #[test]
    fn several_repos_name_every_repo_in_history() {
        let one = |kind, payload| rows(&[event(kind, MIN, payload)], &[], &[]).remove(0);
        let merged = one(
            EventKind::Merged,
            json!({"from": "ready_for_review", "repos": [
                {"repo": "backend", "target": "main", "commit": "a"},
                {"repo": "frontend", "target": "develop", "commit": "b"}
            ]}),
        );
        assert_eq!(merged.title, "Merged");
        assert_eq!(
            merged.detail.as_deref(),
            Some("into main in backend, develop in frontend")
        );
        let same = one(
            EventKind::Merged,
            json!({"from": "ready_for_review", "repos": [
                {"repo": "backend", "target": "main", "commit": "a"},
                {"repo": "frontend", "target": "main", "commit": "b"}
            ]}),
        );
        assert_eq!(same.detail.as_deref(), Some("into main"));

        let locally = one(
            EventKind::MergedLocally,
            json!({"repo": "shop", "target": "main", "commit": "c"}),
        );
        assert_eq!(locally.title, "shop merged locally into main");
        assert_eq!(locally.detail.as_deref(), Some("no remote"));
        let again = one(
            EventKind::MergedLocally,
            json!({"repo": "shop", "target": "main", "commit": "d", "again": true}),
        );
        assert_eq!(
            again.detail.as_deref(),
            Some("its new commits \u{b7} no remote")
        );

        let unreachable = one(
            EventKind::RemoteUnreachable,
            json!({"repo": "frontend", "went_on": "merged", "branch": "develop", "remote": "origin",
                   "reason": "git fetch failed"}),
        );
        assert_eq!(
            unreachable.title,
            "frontend: Couldn\u{2019}t update develop from origin \u{b7} merged into your local develop"
        );
        let check = one(
            EventKind::SentToFix,
            json!({"target": "develop", "to": "working", "check": true, "repo": "frontend"}),
        );
        assert_eq!(check.title, "Merge check failed \u{b7} sent to the agent");
        assert_eq!(check.detail.as_deref(), Some("on develop in frontend"));
        // One repo's conflict reads as before.
        let conflict = one(
            EventKind::SentToFix,
            json!({"target": "main", "to": "working"}),
        );
        assert_eq!(conflict.title, "Merge conflict \u{b7} sent to the agent");
        assert_eq!(conflict.detail.as_deref(), Some("conflicts with main"));
    }
}
