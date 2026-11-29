//! What a ticket card shows: **Ticket Card v2** (SHL-07, d0087; *04 · Ticket card variants → Update U + V · Ticket
//! Card v2 · all variants (0086 · V)*, master *01 · Components → Ticket Card v2*). It replaces UI-03's anatomy (the
//! pill, the callout, the Entry row, the bars and the meta row); the states and flags of SDD §7.2 are unchanged and
//! each keeps a place on the card.
//!
//! - **Head:** the tool avatar of whoever **has the turn** (the validator while it validates or asks, else the
//!   developer; hidden while one tool is connected, [`tool_avatar::shown`]), the key, the pin (d0047), the priority
//!   chip (d0065) and **one short flag** (≤ 12 characters at every width).
//! - **Title**, two lines.
//! - **Situation line:** one line with a 2 px edge in the state's colour, mono only for a command. The flag that
//!   wins the head says its words here first; every flag that loses the head joins it with " · " in the flag order
//!   ("Allow rm -rf .next? · also running :4022"), then the quiet facts that never take the head (waits, background
//!   work, messages waiting, the review entry, the diff).
//! - **Origin line** of a card an agent created ("Created by Noyan · Checkout slowness", violet, d0068).
//! - **Footer, only when it has something to say:** while an agent runs, the tokens its tool reports and the last
//!   signal ("182k · 40s"; "not reported" when Otaq can't read the usage file, d0086); and the card's one action.
//!   Its **agent part** (M22, AGT-04, AGM-09; [`footer_agent`]): while an agent runs, the agent of whoever has the
//!   turn and its model ("Rust developer · sonnet"); a ticket waiting before an Agent stage says where it starts
//!   ("Product spec · Spec writer · sonnet"); a held role names the agent it would start on. No choice line before the
//!   start (the sheet and the form show the choices), and nothing names an agent while there is only one (d0086).
//! - **Hover:** the full status ("Needs you · permission"), and what the card has no room for.
//!
//! **The flag order** (head slot, highest first, [`Rank`]): Validator / Needs you / Asks you / Idle
//! → Interrupted · Resume fail · Start failed · Parent closed · Conflicts ×3 · Diverged · Dirty repo · Failed ×3 · No
//! result → Limit (neutral) → Validating… · Conflict → the review outcome (Validated · Skipped · Did not pass · PR
//! #481 · Closed) → :port (running) → Working. Turquoise stays the needs-you family's (d0077); Limit is neutral; the
//! tool never takes the slot. Everything else (Queued waits, Parked · has work, a quiet agent, Asked SHOP-41,
//! Merged automatically…) goes to the situation line only (Q-D).
//!
//! **Several tools** (M23, d0086, d0087; *04 → Variants · several tools (M23)*, the held cards of *Ticket Card v2 ·
//! all variants*): once two tools are connected the head's avatar shows the tool of whoever has the turn. A
//! role held before it starts ([`AgentFacts::holds`], T-0357's `agent_holds`) takes the head with **Unavailable**
//! (amber: its tool isn't available, or its model is no longer listed) or **Limit** (neutral: its tool is at its
//! limit), never turquoise and never in Needs you. A model that can't run (its tool not available, the model no
//! longer listed) says **Can't start** ("Spec writer's model can't run: Claude Code isn't available"). A held agent
//! waits for its own tool: the card says why and offers **Edit flow…** (AGM-03, d0108 second gap review rule 7), or
//! Skip this check on a check held for the plan limit that the flow marks skippable. A swapped model changes nothing
//! on the card (the sheet says it).
//!
//! Data that the service doesn't fill yet comes in through [`CardExtras`]; fixtures fill it.

use otaq_core::agents::facts::{BoardAgents, CardAgents, CardHold, CardStart, RunsOnTool};
use otaq_core::agents::{HoldReason, SessionRole as Role};
use otaq_core::board::human_check::Arrival;
use otaq_core::board::needs_you::fix_model;
use otaq_core::board::tickets::{Base, Ticket};
use otaq_core::domain::{Actor, HandOffKind, MergeCheckState, Priority, Status, TicketKey};
use otaq_core::flow::model::Delivers;
use otaq_core::signals::background::{minutes, wakeup_text};
use otaq_core::signals::{HELPER_PROMPT_PREFIX, is_stale, prompt_line, tool_error};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::icons::IconName;
use crate::theme::{Palette, Status as Legend};
use crate::view_models::tool_avatar::{AvatarTool, ToolAvatarView};
use crate::view_models::{priority, status, ticket_comments};

/// The last signal in the footer turns amber after this long ("not you, but soon", *Foundations → amber*); past
/// the core's threshold ([`otaq_core::signals::STALE_AFTER_MS`], ATT-05) the situation line says so instead.
pub const SIGNAL_AMBER_MS: i64 = 3 * 60 * 1000;

/// A head flag is at most this many characters at every width (designer decision B12)…
pub const FLAG_MAX_CHARS: usize = 12;
/// …except "Parent closed", the design's own label (13)…
pub const PARENT_CLOSED: &str = "Parent closed";
/// …and "Validator asks" (14), the glossary's short flag for the validator's question (d0093).
pub const VALIDATOR_ASKS: &str = "Checker asks";
/// The full label of an Idle that a failed turn left (F10): the tool stopped on an error of its own.
pub const IDLE_ON_ERROR: &str = "Idle \u{b7} stopped on an error";
/// The delivery's click on a PR: what happens, in the button's words.
pub const APPROVE_AND_OPEN_PR: &str = "Approve & open PR";

/// The delivery's click on a local merge: "Approve & merge into main".
pub fn approve_and_merge_into(base: &str) -> String {
    format!("Approve & merge into {base}")
}

/// Facts about a ticket that aren't on [`Ticket`] yet or come from elsewhere on the board.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardExtras {
    /// The project's base branch; a ticket on another base says so ("on release/2.3").
    pub project_base: Option<String>,
    /// With several repos (137): each repo's own base in the project, by repo id. A repo of the ticket on another base
    /// than its own says so, whether or not the repos share one. Empty for one repo, which reads `project_base`.
    pub project_bases: Vec<(String, String)>,
    /// Queued: what it waits for ("waits for SHOP-20 to merge", T-0077, T-0083).
    pub waits_for: Option<String>,
    /// A parent only waits for the user's merge (Review, PR open).
    pub waits_for_merge: bool,
    /// Every dependency is merged and the scheduler is starting it ("Starting…").
    pub starting: bool,
    /// Waits for a free agent: its place in the start order among those waiting for one (1 is next).
    pub in_line: Option<usize>,
    /// The question or prompt of a needs-you ticket.
    pub question: Option<String>,
    /// The prompt comes from a helper agent inside the session.
    pub helper_agent: bool,
    /// Parent closed: the parent's key.
    pub closed_parent: Option<TicketKey>,
    /// Held: why ("`develop` and `origin/develop` have diverged. Push or pull, then retry.").
    pub held_reason: Option<String>,
    /// Held by the plan's usage limit (SCH-04): it starts by itself after the reset, so no Retry.
    pub held_by_limit: bool,
    /// Start interrupted: the step that failed ("setup command failed").
    pub start_failure: Option<String>,
    /// Working in background: what runs ("test run, 1 helper agent · 6 min") or a wakeup time.
    pub background: Option<String>,
    pub background_wakeup: bool,
    /// Lines added, removed and files changed (Review).
    pub diff: Option<(u32, u32, u32)>,
    /// The PR provider's name ("GitHub").
    pub pr_provider: Option<String>,
    /// The user's terminal has focus on this ticket and the agent waits: its alerts are held back ("in terminal · no alert").
    pub your_turn: bool,
    /// The branch name shown on a parked ticket.
    pub branch: Option<String>,
    /// Interrupted while it was validating (the startup report's `was_validating`, REC-01's M12 row, d0063).
    pub was_validating: bool,
    /// The current name of the Project agent that created it (d0068).
    pub agent_name: Option<String>,
    /// The developer's tool (and model) for the head's avatar; `None` until it has a session.
    pub developer: Option<ToolAvatarView>,
    /// The validator's tool (and model), while a validator has a session.
    pub validator: Option<ToolAvatarView>,
    /// Its named agents (`board.agents`, T-0345): the footer's agent part.
    pub agents: AgentFacts,
    /// Two or more agent tools are connected (`board.agents`'s `connected`): the head shows the avatar (SHL-08).
    pub several_tools: bool,
    /// What its Delivery delivers, from its project's flow (FLW-15): a To
    /// deliver card is "Ready to merge" or "Ready for PR".
    pub delivers: Option<Delivers>,
    /// The agent of its project's Delivery stage, who opens and pushes the PR: "Opened by Shipper · 2 h ago".
    pub delivery_agent: Option<String>,
    /// Its project's flow isn't the default's shape ([`crate::view_models::flow_columns::keeps_default_look`]): its
    /// human checks, To deliver cards and failed checks read as `s03-44`…`s03-54` draw them. On the default flow
    /// those cards stay today's (d0108: "a project that never changes its flow sees today's board"; STG-06); the
    /// renames and new features (PR comments, conflicts) show on every flow.
    pub custom_flow: bool,
    /// It stands in an agent check its flow marks skippable (`options: [skip]`,
    /// [`otaq_core::flow::engine::user_may_move_past`]): only there is Skip this check (held for the plan limit)
    /// offered. Move on anyway after the last failed round shows on every check.
    pub skippable_check: bool,
    /// Its project is paused (PAU-03, d0112): a ticket the pause stopped reads "Paused" in amber with what it was
    /// doing, its timer held; one that needs the user keeps its question.
    pub paused: bool,
    /// It hasn't started and waits for a parent (DPV-01): "Blocked · waits for SHOP-18 and SHOP-29 to merge" is its
    /// one line ([`crate::view_models::dependencies::blocked_line`]).
    pub blocked: Option<String>,
    /// Others wait for it (DPV-01): "Blocks SHOP-20", "blocks 1".
    pub blocks: Option<crate::view_models::dependencies::Blocks>,
    /// The name of the stage it is in ([`crate::view_models::plan::stage_in`]): its Plan is being written while that
    /// stage's agent wrote it last ("Plan · 2 pieces so far").
    pub stage_name: Option<String>,
    /// The ticket's helpers (`board.helpers`, d0133): the piece rows of its build stage.
    pub helpers: Vec<otaq_core::helpers::Helper>,
    /// The stage after the one it is in: "4 pieces merged · moving to Validate".
    pub next_stage: Option<String>,
    /// What its agent is doing in a stage that runs a skill Otaq ships ([`crate::view_models::planning::working_on`]):
    /// "Working · writing the architecture" (`s30-01`).
    pub working_on: Option<String>,
    /// It waits in a human check that reviews planning ([`crate::view_models::planning::check_line`]): "Your check · the
    /// decisions and the plan" (`s30-01`).
    pub check_line: Option<String>,
    /// It waits in the waiting column and starts past planning ([`crate::view_models::planning::skips_line`]): "Dev
    /// next · skips planning" (`s30-01`).
    pub skips: Option<String>,
}

/// What the card knows about its sessions (`board.agents`, AGT-04): who has the turn ([`who`]) and the footer's part
/// ([`footer_agent`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentFacts {
    /// How many tools are connected: with one, the card names none (d0086, "only what's needed").
    pub count: usize,
    /// The name of the running developer session and of the running validator: its tool's (an older session's
    /// agent's).
    pub running_developer: Option<String>,
    pub running_validator: Option<String>,
    /// The roles held before they start (M23): a Developer's while it waits to begin, a Validator's in Dev.
    pub holds: Vec<CardHold>,
    /// The tool and model each running session runs on.
    pub developer_on: Option<RunsOnTool>,
    pub validator_on: Option<RunsOnTool>,
    /// Waiting before an Agent stage: where it starts (AGM-09).
    pub starts: Option<CardStart>,
    /// The stage (its id) whose model the tool refused (Edit flow…).
    pub refused_stage: Option<String>,
    /// The tool the stage the ticket is in or waits before runs on.
    pub stage_agent: Option<String>,
    /// The ticket is in an agent check stage of its flow: the check, not the developer, has it (C3c).
    pub at_check: bool,
    /// The stages the user chose to skip for the ticket, by name.
    pub skips: Vec<String>,
}

impl AgentFacts {
    /// From the service's facts for one card, with the number of tools connected (the card names one only when there
    /// are several).
    pub fn of(card: &CardAgents, count: usize) -> Self {
        Self {
            count,
            running_developer: card.running_developer.clone(),
            running_validator: card.running_validator.clone(),
            holds: card.holds.clone(),
            developer_on: card.running_developer_on.clone(),
            validator_on: card.running_validator_on.clone(),
            starts: card.starts.clone(),
            refused_stage: card.refused_stage.clone(),
            stage_agent: card.stage_agent.clone(),
            at_check: card.at_check,
            skips: card.skips.clone(),
        }
    }

    /// The hold of `role`, if it has one.
    pub fn hold(&self, role: Role) -> Option<&CardHold> {
        self.holds.iter().find(|h| h.role == role)
    }
}

impl CardExtras {
    /// The card's agents from `board.agents` (T-0345, T-0362): the footer's facts, whether several tools are
    /// connected, and the avatars: each role's running session's tool and model, else a held role's tool.
    pub fn with_agents(mut self, board: &BoardAgents, key: &TicketKey) -> Self {
        self.several_tools = board.connected.len() > 1;
        let Some(card) = board.cards.iter().find(|c| &c.key == key) else {
            return self;
        };
        self.agents = AgentFacts::of(card, board.connected.len());
        let avatar = |on: &Option<RunsOnTool>, role: Role| match on {
            Some(on) => Some(ToolAvatarView::of(on.tool, on.model.as_deref())),
            None => card
                .holds
                .iter()
                .find(|h| h.role == role)
                .map(|h| ToolAvatarView::of(h.tool, h.model.as_deref())),
        };
        self.developer = avatar(&card.running_developer_on, Role::Developer);
        self.validator = avatar(&card.running_validator_on, Role::Validator);
        self
    }

    /// The extras that come from the agent's live signal (T-0075; d0042): the question, prompt or last line of
    /// a needs-you ticket (and whether a helper agent asks), or what a ticket works on in the background with how
    /// long it has run ("test run, 1 helper agent · 6 min"), or when it wakes up ("wakes up at 4:10pm").
    pub fn with_signal(mut self, ticket: &Ticket, now_ms: i64) -> Self {
        // A session's prompt shown without changing the ticket's status: the prompt, as any Needs you's; a question
        // in a check of the user's, the question, as any Asks you's. Not a finished card's answer session's: that card
        // only says it answers.
        let waiting = ticket.waiting_in_place();
        let ticket = waiting.as_ref().unwrap_or(ticket);
        let Some(signal) = &ticket.signal else {
            return self;
        };
        if ticket.status.is_needs_you_family() || ticket.stopped_in_place().is_some() {
            // A permission prompt shows its first line: a command that writes a whole file would fill the card (the
            // ticket's Overview and its terminal have it whole).
            let prompt = matches!(ticket.status, Status::NeedsYou | Status::CheckerNeedsYou);
            let shown = |text: &str| {
                if prompt {
                    prompt_line(text)
                } else {
                    text.to_owned()
                }
            };
            match signal
                .text
                .as_deref()
                .and_then(|t| t.strip_prefix(HELPER_PROMPT_PREFIX))
            {
                Some(text) => {
                    self.helper_agent = true;
                    self.question = Some(shown(text));
                }
                None => self.question = signal.text.as_deref().map(shown),
            }
        } else if ticket.status == Status::WorkingInBackground {
            match (&signal.text, signal.wakeup_at) {
                (Some(text), _) => {
                    let tasks = text.strip_prefix("background: ").unwrap_or(text);
                    let since = signal.since.unwrap_or(now_ms);
                    self.background = Some(format!("{tasks} · {}", minutes(now_ms - since)));
                }
                (None, Some(at)) => {
                    self.background = Some(wakeup_text(at));
                    self.background_wakeup = true;
                }
                (None, None) => {}
            }
        }
        self
    }
}

/// The hint on an unblocked Backlog card.
pub const READY_TO_START: &str = "Ready to start";

/// A colour of the situation line (its edge and its text) or of a hover's icon. `CardTone` on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "CardTone")]
pub enum Tone {
    /// Neutral: the edge in `border-strong`, the text in `text-muted`.
    Muted,
    Attention,
    Error,
    /// Amber: "not you, but soon".
    Warning,
    Working,
    Review,
    Accent,
    /// Secondary text (the situation's words next to a coloured edge).
    Secondary,
    /// A green edge with calm text: how it passed ("Passed Security · round 2", `s03-46`).
    Passed,
    /// An amber edge with calm text: a skip, a move by the user, a conflict being fixed ("Skipped Security · by you",
    /// "Merge conflict · fixing", "Delivered without all checks"; `s03-46`, `s03-48`).
    Paused,
}

impl Tone {
    /// The text's colour next to an edge of this tone: red, amber and violet lines are coloured, the rest calm.
    fn text(self) -> Tone {
        match self {
            Tone::Error | Tone::Warning => self,
            _ => Tone::Secondary,
        }
    }
}

/// A small card shown on hover (*04 → Row · Unread notes & same file (0083 · T) → HOVER*; *03 → 25*): an icon and a
/// title, then short sections. `CardHover` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardHover")]
pub struct Hover {
    pub icon: IconName,
    /// The icon's colour.
    pub tone: Tone,
    pub title: String,
    pub sections: Vec<HoverSection>,
}

/// One section of a [`Hover`]: an optional mono eyebrow ("SHOP-18 · lib/cart.ts") and its text. `CardHoverSection` on the
/// page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardHoverSection")]
pub struct HoverSection {
    pub label: Option<String>,
    pub text: String,
    /// Quiet text: the footnote.
    pub muted: bool,
}

/// On the page: `"resume"`, `{ "pick_option": 2 }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CardActionKind {
    /// "Deliver now": a message waits to be typed (SES-06).
    DeliverNow,
    /// A Backlog card's Start (`board.start`): into the first stage, where it waits at the top until it can begin.
    Start,
    /// A click on an answer option (ATT-12): the sheet opens with it picked (the last number is Other…).
    PickOption(u32),
    /// "Send answer" with the preselected (recommended) option.
    SendAnswer,
    /// "Answer", "Reply" or "Open": the ticket's sheet, where the prompt, the question or the stop is dealt with
    /// (*Ticket Card v2*'s one action on a needs-you card).
    Open,
    Resume,
    /// Resume failed: the same resume again.
    RetryResume,
    /// Resume failed: a new session in the same worktree, after the sheet's confirmation.
    StartFromScratch,
    RetryStart,
    Review,
    /// A ticket back from PR rework and submitted again: its new commits go to the PR (REV-14).
    PushToPr,
    MarkMerged,
    MarkClosed,
    Reopen,
    Retry,
    /// The run port: its menu (Open, Stop; RUN-01).
    RunChip,
    /// Validation ended without a result: a fresh validator (VAL-07).
    RetryValidation,
    /// Auto-merge stopped: run the merge again (AMG-03, AMG-04).
    RetryMerge,
    /// Auto-merge stopped: back to Ready for Review, still validated, not merged again.
    MoveToReview,
    /// A model that can't run, or a held stage (AGM-03, UX-65): Edit flow opens on that stage (the card's
    /// [`edit_flow_stage`]), where its model is picked.
    EditFlow,
    /// A stage held because its tool doesn't have its skill: Otaq's finder is asked again and the stage starts if the
    /// skill is found now (`ticket.check_again`).
    CheckAgain,
    /// Your check (FLW-14): Pass moves it on, or offers the delivery choices when a click Delivery comes next
    /// (`ticket.pass`).
    Pass,
    /// Your check: the Send back dialog ("Send back to Dev", d0093).
    Fail,
    /// A To deliver card (FLW-15): the Local merge confirmation…
    LocalMerge,
    /// …or the Open PR dialog.
    OpenPr,
    /// An automatic PR delivery that found no PR provider for the remote: app Settings → Git & pull requests, where
    /// providers are set up.
    SetUpProvider,
    /// A PR open (FLW-16): the "Send SHOP-26 back with PR comments?" dialog.
    SendBackPr,
    /// An agent check's last round failed (FLW-13): on to the next stage; its Delivery as the flow says.
    MoveOnAnyway,
    /// A check out of rounds (BRD-03): the card's one action opens the ticket, where Move on anyway, another round
    /// and answering the agent are.
    Decide,
    /// An agent check held for the plan limit (FLW-13, Q277).
    SkipCheck,
    /// "Merging · running the merge check" (d0120, Q475): Stop ends the check and nothing is merged.
    StopMergeCheck,
    /// "Merging · running your pre-commit hook · 2 min", "Starting · making its worktree": Stop ends the git step and
    /// its hook; the merge or start leaves things as a refusal does. Never on the target's move, once merged.
    StopGitStep,
}

impl CardActionKind {
    /// The validation action a card button sends (T-0187, T-0189), if it is one.
    pub fn validation_action(self) -> Option<otaq_core::domain::ValidationAction> {
        use otaq_core::domain::ValidationAction as A;
        match self {
            Self::RetryValidation => Some(A::Retry),
            Self::RetryMerge => Some(A::RetryMerge),
            Self::MoveToReview => Some(A::MoveToReview),
            Self::MoveOnAnyway => Some(A::MoveOnAnyway),
            Self::SkipCheck => Some(A::Skip),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CardAction {
    pub kind: CardActionKind,
    #[ts(type = "string")]
    pub label: std::borrow::Cow<'static, str>,
    pub icon: Option<IconName>,
    pub primary: bool,
}

/// The card's outline. `CardOutline` on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "CardOutline")]
pub enum Outline {
    Normal,
    /// Turquoise: blocked on the user.
    Attention,
    /// Red: a closed parent blocks it.
    Error,
}

/// Where a flag stands in the race for the head slot, highest first (*Flag order* `Uuk99`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    /// Validator · Needs you · Asks you · Idle: turquoise.
    NeedsYou,
    /// Interrupted · Resume fail · Start failed · Parent closed · Conflicts ×3 · Diverged · Dirty repo · Failed ×3 ·
    /// No result.
    Stopped,
    /// Limit: neutral.
    Limit,
    /// Validating… · Conflict.
    Busy,
    /// How it got where it is in Review and Done: Validated · Skipped · Did not pass · PR #481 · Closed.
    Outcome,
    /// :4020.
    Running,
    /// Working.
    Working,
}

/// The one short flag in the head and what the hover says in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadFlag {
    pub rank: Rank,
    /// "Failed ×3" (≤ 12 characters).
    pub label: String,
    /// "Validation failed 3 times": the hover's status.
    pub full: String,
    pub palette: Palette,
    pub icon: IconName,
}

impl HeadFlag {
    fn new(rank: Rank, label: impl Into<String>, full: impl Into<String>, legend: Legend) -> Self {
        let (_, palette, icon) = legend.spec();
        Self {
            rank,
            label: label.into(),
            full: full.into(),
            palette,
            icon,
        }
    }

    /// The flag in another colour than its legend entry's (the frame's).
    fn colored(self, palette: Palette) -> Self {
        Self { palette, ..self }
    }

    pub fn pill(&self) -> status::PillView {
        status::PillView {
            palette: self.palette,
            icon: self.icon,
            label: self.label.clone(),
        }
    }
}

/// The situation line. `CardSituation` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardSituation")]
pub struct Situation {
    /// The words, already joined with " · ".
    pub text: String,
    /// The 2 px left edge's colour: the state's.
    pub edge: Tone,
    pub text_tone: Tone,
    /// Mono: the whole line is a command ("Allow rm -rf .next?").
    pub mono: bool,
    /// The files both tickets changed, the schema paths: shown on hover, in order.
    pub hovers: Vec<Hover>,
}

/// The footer's token count: "182k", or "not reported" with why on hover (d0086: never a made-up number).
/// `CardTokens` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardTokens")]
pub struct Tokens {
    pub text: String,
    pub tooltip: Option<String>,
}

/// The footer's time: how long it has been at it in its status ("26m", the same as Running's row), amber once its
/// agent's last signal is getting old. `CardSignal` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardSignal")]
pub struct Signal {
    pub text: String,
    pub stale: bool,
}

/// The footer's agent part, on its left: "Fable test · set by you" (neutral), "Light · picked by Checkout slowness"
/// (violet: an agent picked it, d0077), "Strong" while it runs. `CardAgent` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardAgent")]
pub struct FooterAgent {
    pub text: String,
    /// Violet.
    pub picked: bool,
    /// The agent's reason for its pick, on hover.
    pub tooltip: Option<String>,
}

/// The footer, only when it has something to say: the agent part, while an agent runs its tokens and last signal,
/// and the card's one action. `CardFooter` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardFooter")]
pub struct Footer {
    /// Boxed: most cards have none, and the board keeps every card's view model.
    pub agent: Option<Box<FooterAgent>>,
    pub tokens: Option<Tokens>,
    pub signal: Option<Signal>,
    pub action: Option<CardAction>,
    /// A second button after the action: Edit flow… next to Skip this check (`s03-54`).
    pub second: Option<CardAction>,
    /// The two buttons stand one under the other, each its own width: Send back with PR comments over Mark merged,
    /// Skip this check over Edit flow… (`s03-46`, `s03-54`).
    pub stacked: bool,
}

/// The full status on hover ("Needs you · permission") and the facts the card has no room for ("Tokens: 241k",
/// "Branch otaq/SHOP-25"). `CardStatusHover` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardStatusHover")]
pub struct StatusHover {
    pub status: String,
    pub details: Vec<String>,
}

/// The card's one status line in words (BRD-03; *24 · The two views*): "Needs you: allow rm -rf .next?", "Working ·
/// back from Security", "Waits for a free agent · 2nd in line". `CardStatusLine` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "CardStatusLine")]
pub struct StatusLine {
    pub text: String,
    /// The dot's colour: the state's.
    pub dot: Palette,
    /// The words' colour: secondary, or the edge's while the card needs the user.
    pub tone: Tone,
    /// An icon in place of the dot: the link of a blocked ticket (DPV-01).
    pub icon: Option<IconName>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CardViewModel {
    pub key: TicketKey,
    /// The avatar of whoever has the turn; `None` while avatars are hidden or nobody has a session yet.
    pub avatar: Option<ToolAvatarView>,
    pub pinned: bool,
    /// The Priority chip after the key: P1, P2 and P4; `None` for Normal (TKT-09, d0065).
    pub priority: Option<Priority>,
    pub flag: Option<HeadFlag>,
    pub title: String,
    pub situation: Option<Situation>,
    /// "Created by Noyan · Checkout slowness" (d0068).
    pub origin: Option<String>,
    pub footer: Option<Footer>,
    pub hover: StatusHover,
    pub outline: Outline,
    /// Done cards fade back: the opacity.
    pub faded: Option<f32>,
    /// Asks you with answer options (ATT-12, d0061): listed compactly under the title.
    pub options: Option<crate::view_models::answer_options::AnswerOptions>,
    /// A Project agent just created it: the subtle highlight that fades (*18 → live board feedback*).
    pub fresh: bool,
    /// The one-line card of BRD-03, from the parts above. Boxed: the board keeps every card's view model.
    pub one_line: Box<OneLine>,
    /// "Plan · 4 pieces", "Plan · 2 pieces so far" (d0133, `s30-01`); none without pieces. After the build stage of a
    /// ticket that split: "4 pieces merged".
    pub plan: Option<String>,
    /// Its build stage's pieces, a row each (d0133, `s30-02`); `None` before a helper started. Boxed: most cards
    /// have none.
    pub pieces: Option<Box<crate::view_models::pieces::CardPieces>>,
}

/// What the one-line card shows (BRD-03, *24 · The two views*) besides its key and title.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OneLine {
    /// The one status line: the head flag's words and the situation's, joined ([`status_line`]).
    pub line: Option<StatusLine>,
    /// Who: the tool of whoever has the turn, or of where it starts ("Claude Code"; UX-65); named only while two or
    /// more tools are connected (d0086). The model stays in the sheet.
    pub who: Option<String>,
    /// How long ago the working agent last said something ("3m").
    pub time: Option<Signal>,
    /// The coloured edge of a card that needs the user: turquoise, the review colour for your check, red for a
    /// closed parent.
    pub edge: Option<Tone>,
    /// The card's one action: the needs-you card's (Answer, Reply, Review, **Decide** for a check out of rounds,
    /// Resume…) or another primary one (Open PR, Local merge).
    pub action: Option<CardAction>,
    /// DPV-01's blocked line, which takes the line's place ([`CardExtras::blocked`]).
    pub blocked: Option<String>,
    /// What waits for it (DPV-01).
    pub blocks: Option<crate::view_models::dependencies::Blocks>,
    /// The muted line under the status line, only when set ([`crate::view_models::card_line::note`]).
    pub note: Option<crate::view_models::card_line::Note>,
}

/// "setup command failed" → "Setup command failed".
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Why a token count shows "not reported" (USG-01): never an error, only a display that can't be filled.
pub const TOKENS_UNKNOWN: &str =
    "Token count unknown: the agent tool's session file couldn't be read";
/// The footer's words for it (d0086).
pub const TOKENS_NOT_REPORTED: &str = "not reported";

/// "182k", "1.84M", "12.4M", "950".
pub fn tokens_label(tokens: u64) -> String {
    if tokens >= 10_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.)
    } else if tokens >= 1_000_000 {
        format!("{:.2}M", tokens as f64 / 1_000_000.)
    } else if tokens >= 1_000 {
        format!("{}k", (tokens as f64 / 1_000.).round() as u64)
    } else {
        tokens.to_string()
    }
}

/// "40s", "4m", "2h".
pub fn age_label(ms: i64) -> String {
    let secs = (ms / 1000).max(0);
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}h", secs / 3600)
    }
}

/// Whether a ticket shows a time that moves on its own: a last signal or a background run on a Dev card.
pub fn ticks(ticket: &Ticket) -> bool {
    otaq_core::signals::LIVE.contains(&ticket.status) && ticket.flags.last_signal_at.is_some()
}

/// The states in which an agent runs: the footer shows its tokens.
fn runs(status: Status) -> bool {
    matches!(
        status,
        Status::Working
            | Status::WorkingInBackground
            | Status::Checking
            | Status::MergeConflictFixing
    )
}

/// The states in which the agent's own last signal says something: the footer shows it.
fn shows_signal(status: Status) -> bool {
    matches!(status, Status::Working | Status::MergeConflictFixing)
}

/// One thing the card has to say, before the card decides where it goes: a flag that may take the head, and its
/// words on the situation line when it wins (`text`) or when it loses (`lost`).
#[derive(Debug, Clone)]
struct Part {
    flag: Option<HeadFlag>,
    text: Option<String>,
    lost: Option<String>,
    tone: Tone,
    mono: bool,
    hover: Option<Hover>,
}

impl Part {
    /// A fact for the situation line only.
    fn quiet(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            flag: None,
            text: Some(text.into()),
            lost: None,
            tone,
            mono: false,
            hover: None,
        }
    }

    /// A flag and its words; when it loses the head, the same words join the line.
    fn flag(flag: HeadFlag, text: Option<String>, tone: Tone) -> Self {
        Self {
            flag: Some(flag),
            lost: text.clone(),
            text,
            tone,
            mono: false,
            hover: None,
        }
    }

    fn lost(self, lost: impl Into<String>) -> Self {
        Self {
            lost: Some(lost.into()),
            ..self
        }
    }

    fn mono(self) -> Self {
        Self { mono: true, ..self }
    }

    fn hover(self, hover: Option<Hover>) -> Self {
        Self { hover, ..self }
    }
}

/// The head flag and the situation line from the parts: the highest flag takes the head (the first of equals),
/// its words lead the line, the flags that lost follow in the flag order, then the quiet facts in their order.
fn arrange(parts: Vec<Part>) -> (Option<HeadFlag>, Option<Situation>) {
    let winner = parts
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.flag.as_ref().map(|f| (f.rank, i)))
        .min()
        .map(|(_, i)| i);
    let mut line: Vec<&Part> = Vec::new();
    let mut texts: Vec<String> = Vec::new();
    if let Some(w) = winner
        && let Some(text) = &parts[w].text
    {
        line.push(&parts[w]);
        texts.push(text.clone());
    }
    let mut losers: Vec<(usize, &Part)> = parts
        .iter()
        .enumerate()
        .filter(|(i, p)| Some(*i) != winner && p.flag.is_some())
        .collect();
    losers.sort_by_key(|(i, p)| (p.flag.as_ref().map(|f| f.rank), *i));
    for (_, part) in losers {
        if let Some(lost) = &part.lost {
            line.push(part);
            texts.push(lost.clone());
        }
    }
    for part in parts.iter().filter(|p| p.flag.is_none()) {
        if let Some(text) = &part.text {
            line.push(part);
            texts.push(text.clone());
        }
    }
    let flag = winner.and_then(|w| parts[w].flag.clone());
    let situation = line.first().map(|first| Situation {
        text: texts.join(" \u{b7} "),
        edge: first.tone,
        text_tone: first.tone.text(),
        mono: line.len() == 1 && first.mono,
        hovers: line.iter().filter_map(|p| p.hover.clone()).collect(),
    });
    (flag, situation)
}

/// The status's own part: its head flag (if it has one in the flag order) and its words.
fn status_part(ticket: &Ticket, status: Status, x: &CardExtras, now_ms: i64) -> Option<Part> {
    use Rank as R;
    use otaq_core::domain::{AutoMergeStop, validation};
    let flags = &ticket.flags;
    let flag = |rank, label: &str, full: &str, legend| HeadFlag::new(rank, label, full, legend);
    // Local merge runs the project's Merge check before the target moves (d0120): calm, with Stop
    // ([`action`]), whatever column the ticket waits in.
    if flags.merge_check == Some(MergeCheckState::Running) {
        return Some(Part::flag(
            flag(
                R::Busy,
                MERGING,
                validation::MERGE_CHECK_RUNNING,
                Legend::Validating,
            )
            .colored(Palette::Working),
            Some(validation::MERGE_CHECK_RUNNING.to_owned()),
            Tone::Muted,
        ));
    }
    // Approve & merge or a start running its git steps: the step git is really on, and the hook that runs and for how
    // long, whether the Merging dialog is open or not.
    if let Some(git) = &flags.git {
        let line = crate::view_models::git_progress::ticket_line(ticket, git, now_ms);
        return Some(match git.operation {
            otaq_core::domain::GitOperation::Merge => Part::flag(
                flag(R::Busy, MERGING, &line, Legend::Validating).colored(Palette::Working),
                Some(line),
                Tone::Muted,
            ),
            otaq_core::domain::GitOperation::Start => Part::quiet(line, Tone::Muted),
        });
    }
    Some(match status {
        Status::NeedsYou => {
            let text = x
                .question
                .clone()
                .unwrap_or_else(|| "Waiting for your permission".into());
            if x.helper_agent {
                Part::flag(
                    flag(
                        R::NeedsYou,
                        "Needs you",
                        "Needs you \u{b7} helper agent",
                        Legend::NeedsYou,
                    ),
                    Some(format!("helper agent asks: {text}")),
                    Tone::Attention,
                )
            } else {
                Part::flag(
                    flag(
                        R::NeedsYou,
                        "Needs you",
                        "Needs you \u{b7} permission",
                        Legend::NeedsYou,
                    ),
                    Some(text),
                    Tone::Attention,
                )
                .mono()
            }
        }
        // The validator's permission prompt (VAL-11).
        Status::CheckerNeedsYou => Part::flag(
            flag(
                R::NeedsYou,
                VALIDATOR_ASKS,
                validation::VALIDATOR_NEEDS_YOU,
                Legend::ValidatorNeedsYou,
            ),
            Some(format!(
                "checker: {}",
                x.question
                    .clone()
                    .unwrap_or_else(|| "Waiting for your permission".into())
            )),
            Tone::Attention,
        )
        .mono(),
        Status::AsksYou => {
            let question = x
                .question
                .clone()
                .unwrap_or_else(|| "Asks you a question".into());
            Part::flag(
                flag(R::NeedsYou, "Asks you", "Asks you", Legend::AsksYou),
                Some(question),
                Tone::Attention,
            )
        }
        // A failed turn (F10): the tool stopped on an error of its own; its message, short.
        Status::Idle => match x.question.as_deref().and_then(tool_error) {
            Some(error) => Part::flag(
                flag(R::NeedsYou, "Idle", IDLE_ON_ERROR, Legend::Idle),
                Some(format!("Stopped on an error: {error}")),
                Tone::Attention,
            ),
            None => Part::flag(
                flag(R::NeedsYou, "Idle", "Idle", Legend::Idle),
                Some(match &x.question {
                    Some(q) => format!("Ended its turn: \u{201c}{q}\u{201d}"),
                    None => "Ended its turn".into(),
                }),
                Tone::Attention,
            ),
        },
        Status::Interrupted => Part::flag(
            flag(
                R::Stopped,
                "Interrupted",
                "Interrupted",
                Legend::Interrupted,
            ),
            // *16 → Validating ticket after a restart (SHOP-29)*.
            Some(if x.was_validating {
                "Validation stopped by restart \u{b7} Resume starts it fresh (not counted)".into()
            } else {
                "Session lost after reboot".into()
            }),
            Tone::Error,
        ),
        Status::ResumeFailed => Part::flag(
            flag(
                R::Stopped,
                "Resume fail",
                "Resume failed",
                Legend::Interrupted,
            ),
            Some("Resume failed \u{b7} retry or start from scratch".into()),
            Tone::Error,
        ),
        // Start failed on the model (AGT-05, SDD §7.2 `[M22]`): what couldn't run, the tool's message on hover.
        Status::StartInterrupted if let Some(message) = start_refusal(ticket) => Part::flag(
            flag(
                R::Stopped,
                "Start failed",
                "Start failed \u{b7} couldn\u{2019}t run the model",
                Legend::StartInterrupted,
            ),
            Some(couldnt_run_on(developer_tool(x), None)),
            Tone::Error,
        )
        // The tool's message names the model itself.
        .hover(Some(refusal_hover(
            couldnt_run_on(developer_tool(x), None),
            message,
        ))),
        Status::StartInterrupted => Part::flag(
            flag(
                R::Stopped,
                "Start failed",
                "Start failed",
                Legend::StartInterrupted,
            ),
            Some(match &x.start_failure {
                Some(step) => format!("{} \u{b7} agent never started", capitalized(step)),
                None => "Start didn\u{2019}t finish \u{b7} agent never started".into(),
            }),
            Tone::Error,
        ),
        Status::ParentClosed => Part::flag(
            flag(
                R::Stopped,
                PARENT_CLOSED,
                "Parent closed",
                Legend::ParentClosed,
            ),
            Some(match &x.closed_parent {
                Some(p) => format!(
                    "{p} was closed without merging. Can\u{2019}t be approved until you reopen it or remove the \
                     dependency."
                ),
                None => "A parent was closed without merging".into(),
            }),
            Tone::Error,
        ),
        // The last round failed: its verdict, pointing at the checker's comment (VAL-06, CMT-10; `s05-41`: "10,000 row
        // limit isn't enforced · see comment").
        Status::CheckFailed if !x.custom_flow => {
            let n = ticket.validation_round.max(1);
            Part::flag(
                flag(
                    R::Stopped,
                    &format!("Failed \u{d7}{n}"),
                    &validation::failed_times(n),
                    Legend::ValidationFailed,
                ),
                Some(
                    flags
                        .verdict
                        .as_deref()
                        .map(ticket_comments::verdict_line)
                        .unwrap_or_else(|| validation::failed_times(n)),
                ),
                Tone::Attention,
            )
        }
        Status::CheckFailed => {
            let n = ticket.validation_round.max(1);
            let times = check_failed_times(flags.check.as_deref(), n);
            Part::flag(
                flag(
                    R::Stopped,
                    &format!("Failed \u{d7}{n}"),
                    &times,
                    Legend::ValidationFailed,
                ),
                Some(match flags.verdict.as_deref() {
                    Some(verdict) => {
                        format!("{times} \u{b7} {}", ticket_comments::verdict_line(verdict))
                    }
                    None => times.clone(),
                }),
                Tone::Attention,
            )
        }
        // The validator's model was refused (AGT-05): not a round; its message on hover.
        Status::CheckNoResult if let Some((model, message)) = validator_refusal(ticket) => {
            Part::flag(
                flag(
                    R::Stopped,
                    "No result",
                    validation::NO_RESULT,
                    Legend::ValidationNoResult,
                ),
                Some(VALIDATOR_COULDNT_RUN_ITS_MODEL.to_owned()),
                Tone::Attention,
            )
            .hover(Some(refusal_hover(
                format!(
                    "The checker couldn\u{2019}t run {}",
                    model.as_deref().unwrap_or("its model")
                ),
                &message,
            )))
        }
        // No verdict, or a discarded one: the core's text says which (VAL-02, VAL-07).
        Status::CheckNoResult => Part::flag(
            flag(
                R::Stopped,
                "No result",
                validation::NO_RESULT,
                Legend::ValidationNoResult,
            ),
            Some(
                x.question
                    .clone()
                    .unwrap_or_else(|| validation::NO_RESULT.to_owned()),
            ),
            Tone::Attention,
        ),
        // "Keeps conflicting with main" after 3 conflicts in a row (FLW-17, `s03-46`), or
        // the Local merge's message.
        Status::DeliveryStopped => {
            let n = ticket.auto_merge_conflicts.max(1);
            let (label, full) = match ticket.auto_merge_stop {
                Some(AutoMergeStop::BaseDiverged) => ("Diverged".to_owned(), "Base diverged"),
                Some(AutoMergeStop::CheckoutDirty) => ("Dirty repo".to_owned(), "Checkout dirty"),
                Some(AutoMergeStop::KeepsFailingMergeCheck) => (
                    format!("Check failed \u{d7}{n}"),
                    "Merge check keeps failing",
                ),
                Some(AutoMergeStop::DeliveryFailed) => {
                    ("Not delivered".to_owned(), "Couldn\u{2019}t deliver")
                }
                // The delivery agent reported a push the remote doesn't have: "Needs you: the branch isn't on the
                // remote as expected · the remote has no branch `…`".
                Some(AutoMergeStop::PushNotLanded) => {
                    ("Needs you".to_owned(), "Branch not on the remote")
                }
                // A project's git hook refused Approve & merge, or a PR's commit message: "Needs you", its text
                // "commit-msg hook refused the merge" (the stop's own).
                Some(AutoMergeStop::HookRefused) if refused_pr_message(ticket) => {
                    ("Needs you".to_owned(), "Hook refused the PR")
                }
                Some(AutoMergeStop::HookRefused) => {
                    ("Needs you".to_owned(), "Hook refused the merge")
                }
                // Rare, several repos: some landed and the rest didn't; Retry lands what's left (tuq 136).
                Some(AutoMergeStop::PartlyLanded) => ("Needs you".to_owned(), "Didn\u{2019}t land"),
                _ => (format!("Conflicts \u{d7}{n}"), "Keeps conflicting"),
            };
            Part::flag(
                flag(R::Stopped, &label, full, Legend::AutoMergeStopped),
                Some(match ticket.auto_merge_stop {
                    Some(AutoMergeStop::KeepsConflicting) => keeps_conflicting(ticket, x),
                    _ => x
                        .question
                        .clone()
                        .unwrap_or_else(|| Status::DeliveryStopped.label().to_owned()),
                }),
                Tone::Attention,
            )
        }
        // Stopped by the plan limit (neutral, not in Needs you).
        Status::WaitingForLimitReset => Part::flag(
            flag(
                R::Limit,
                "At limit",
                "Waiting for limit reset",
                Legend::WaitingForLimitReset,
            ),
            None,
            Tone::Muted,
        )
        .lost("waiting for limit reset"),
        // Held by the plan's usage limit (SCH-04): neutral like the other limit waits.
        Status::Held if x.held_by_limit => Part::flag(
            flag(R::Limit, "At limit", "Held", Legend::WaitingForLimitReset),
            Some(x.held_reason.clone().unwrap_or_else(|| "Held".into())),
            Tone::Muted,
        ),
        Status::Held => Part::quiet(
            x.held_reason.clone().unwrap_or_else(|| "Held".into()),
            Tone::Warning,
        ),
        // Calm, like working (*Validating… (0063)*): which round and how long. Any other agent check reads
        // "Checking" (FLW-13, `s03-44`).
        Status::Checking if is_validate(flags.check.as_deref()) => Part::flag(
            flag(
                R::Busy,
                "Validating\u{2026}",
                "Validating\u{2026}",
                Legend::Validating,
            )
            .colored(Palette::Queued),
            validating_text(ticket, now_ms),
            Tone::Muted,
        ),
        Status::Checking => Part::flag(
            flag(
                R::Busy,
                CHECKING,
                &format!(
                    "{CHECKING} \u{b7} {}",
                    flags.check.as_deref().unwrap_or_default()
                ),
                Legend::Validating,
            ),
            validating_text(ticket, now_ms),
            Tone::Muted,
        ),
        // A hand-off typed in that the agent hasn't picked up: what it waits for, not "Working" (d0118).
        Status::Working | Status::MergeConflictFixing if let Some(kind) = flags.hand_off => {
            Part::quiet(hand_off_line(kind), Tone::Muted)
        }
        // The Merge check failed on the result with the target merged in (d0120): back with the agent, as after a conflict.
        Status::MergeConflictFixing if flags.merge_check == Some(MergeCheckState::Failed) => {
            let f = flag(
                R::Busy,
                CHECK_FAILED,
                validation::MERGE_CHECK_FAILED_FIXING,
                Legend::MergeConflictFixing,
            );
            Part::flag(
                if x.custom_flow {
                    f
                } else {
                    f.colored(Palette::Working)
                },
                Some(validation::MERGE_CHECK_FAILED_FIXING.to_owned()),
                if x.custom_flow {
                    Tone::Paused
                } else {
                    Tone::Muted
                },
            )
        }
        // The agent of the nearest earlier Agent stage merges the target in with restack, no click (FLW-17; amber, `s03-46`). A
        // conflict the test merge found in Review says which branch: "Conflicts with main · fixing" (d0127).
        Status::MergeConflictFixing => {
            let fixing = match flags.conflicts_with.as_deref() {
                Some(target) if flags.conflict_in_review => validation::conflicts_fixing(target),
                _ => validation::MERGE_CONFLICT_FIXING.to_owned(),
            };
            Part::flag(
                {
                    let f = flag(R::Busy, "Conflict", &fixing, Legend::MergeConflictFixing);
                    // Today's calm pill on the default flow.
                    if x.custom_flow {
                        f
                    } else {
                        f.colored(Palette::Working)
                    }
                },
                Some(match flags.conflict_files.as_slice() {
                    [] => fixing.clone(),
                    [file] => format!("{fixing} \u{b7} {file}"),
                    [file, rest @ ..] => format!("{fixing} \u{b7} {file} +{}", rest.len()),
                }),
                if x.custom_flow {
                    Tone::Paused
                } else {
                    Tone::Muted
                },
            )
        }
        Status::Working => Part::flag(
            flag(R::Working, "Working", "Working", Legend::AgentWorking),
            x.working_on.clone(),
            Tone::Working,
        ),
        Status::WorkingInBackground => Part::flag(
            flag(
                R::Working,
                "Working",
                "Working in background",
                Legend::AgentWorking,
            ),
            x.background.as_ref().map(|text| {
                if x.background_wakeup {
                    text.clone()
                } else {
                    format!("background: {text}")
                }
            }),
            Tone::Muted,
        ),
        Status::WaitingForYou if !x.custom_flow => return review_part(ticket),
        Status::WaitingForYou => return your_check_part(ticket, x),
        Status::ToDeliver => return delivery_part(ticket, x),
        // Stays in the last stage until marked merged (FLW-16, `s03-46`): "PR #481 open · Opened by Shipper · 2 h
        // ago".
        Status::PrOpen => {
            // Several repos (tuq 136): "2 PRs open", then the one left, as the card's line.
            let open = match crate::view_models::card_line::prs_open_line(ticket) {
                Some(line) => line,
                None => format!("PR #{} open", flags.pr_number?),
            };
            Part::flag(
                flag(R::Outcome, &open, &open, Legend::PrOpen),
                Some(pr_opened_line(ticket, x, now_ms)),
                Tone::Muted,
            )
            .lost(open.clone())
        }
        // Merged into another ticket's branch: it lands with that ticket ("Merged into SHOP-18 · lands with it").
        Status::MergedInto => {
            let host = flags.merged_into.as_ref()?;
            let into = format!("Merged into {host}");
            Part::flag(
                flag(R::Outcome, &into, &into, Legend::PrOpen),
                Some(format!("lands with {host}")),
                Tone::Muted,
            )
            .lost(into.clone())
        }
        // Closed by an agent's `otaq stage done` before it finished as Done (AGM-10, Q276): "Nothing to merge · already
        // fixed in SHOP-31".
        Status::ClosedNotMerged if let Some(reason) = &flags.nothing_to_merge => Part::flag(
            flag(
                R::Outcome,
                "Closed",
                "Closed \u{b7} nothing to merge",
                Legend::ClosedNotMerged,
            )
            .colored(Palette::Queued),
            Some(nothing_to_merge_line(reason)),
            Tone::Muted,
        ),
        Status::ClosedNotMerged => Part::flag(
            flag(
                R::Outcome,
                "Closed",
                "Closed \u{b7} not merged",
                Legend::ClosedNotMerged,
            )
            .colored(Palette::Queued),
            Some("closed without merging".into()),
            Tone::Muted,
        ),
        // Finished without a merge (the Approve menu, or `otaq stage done`); it counts as merged: "Done · nothing to
        // merge".
        Status::Merged if flags.done_without_merge => {
            let line = match &flags.nothing_to_merge {
                Some(reason) => nothing_to_merge_line(reason),
                None => "finished without merging".to_owned(),
            };
            Part::flag(
                flag(R::Outcome, "Done", ticket.status_words(), Legend::Merged),
                Some(line),
                Tone::Muted,
            )
        }
        // An automatic Delivery with a check before it not passed (skipped, moved past; `s03-48`): amber, once.
        Status::Merged if flags.delivered_without_checks => {
            Part::quiet(validation::DELIVERED_WITHOUT_CHECKS, Tone::Paused)
        }
        Status::Merged if flags.merged_automatically => {
            Part::quiet(validation::MERGED_AUTOMATICALLY.to_owned(), Tone::Muted)
        }
        Status::Parked => Part::quiet(PARKED, Tone::Warning),
        Status::WaitingForSlot => Part::quiet(waits_for_an_agent(x.in_line), Tone::Muted),
        Status::Queued if flags.resuming_conversation => {
            Part::quiet("Resuming conversation\u{2026}", Tone::Muted)
        }
        // Past planning, where it starts says more than "Starting…" (`s30-01`).
        Status::Queued if x.starting && x.skips.is_none() => {
            Part::quiet("Starting\u{2026}", Tone::Muted)
        }
        Status::Queued => Part::quiet(
            x.waits_for
                .as_deref()
                .map(capitalized)
                .or_else(|| x.skips.clone())?,
            Tone::Muted,
        ),
        Status::Backlog if flags.ready_to_start => Part::quiet(READY_TO_START, Tone::Muted),
        Status::Backlog | Status::Merged => return None,
    })
}

/// The line of a hand-off typed into the live session that its agent hasn't picked up yet (d0118).
pub const WAITING_FOR_PICK_UP: &str = "waiting for the agent to pick it up";

/// What the hand-off was, as the card names it: "Sent back", "Merge conflict", "Open PR".
pub fn hand_off_label(kind: HandOffKind) -> &'static str {
    match kind {
        HandOffKind::SendBack => "Sent back",
        HandOffKind::MergeConflict => "Merge conflict",
        HandOffKind::MergeCheck => "Merge check failed",
        HandOffKind::OpenPr => "Open PR",
        HandOffKind::Push => "Push to PR",
    }
}

/// "Sent back · waiting for the agent to pick it up" (d0118): the card's and the sheet's line in place of the working
/// one, until the agent's tool reports activity.
pub fn hand_off_line(kind: HandOffKind) -> String {
    format!("{} \u{b7} {WAITING_FOR_PICK_UP}", hand_off_label(kind))
}

/// The hand-off the ticket's agent hasn't picked up, while it is at work (Working, Merge conflict · fixing).
pub fn pending_hand_off(ticket: &Ticket, status: Status) -> Option<HandOffKind> {
    ticket
        .flags
        .hand_off
        .filter(|_| matches!(status, Status::Working | Status::MergeConflictFixing))
}

/// The situation line of a No result on the validator's model (update Y §3).
pub const VALIDATOR_COULDNT_RUN_ITS_MODEL: &str = "Checker couldn\u{2019}t run its model";

/// *Approved · PR open*'s line: Otaq doesn't follow the PR (d0017).
pub fn pr_not_watched() -> String {
    format!(
        "{} doesn\u{2019}t watch PRs. Mark it once it\u{2019}s merged on GitHub.",
        otaq_core::naming::PRODUCT_NAME
    )
}
/// A parked ticket's line (d0052).
pub const PARKED: &str = "Parked \u{b7} has work \u{b7} branch, files and conversation kept";
/// A started ticket that waits for a free agent (the optional agent limit is full, 0016).
pub const WAITING_FOR_SLOT: &str = "Waits for a free agent";

/// "Waits for a free agent · 2nd in line" ("· next in line" for the first): where it is in the start order among the
/// tickets waiting for an agent.
pub fn waits_for_an_agent(in_line: Option<usize>) -> String {
    match in_line {
        None => WAITING_FOR_SLOT.to_owned(),
        Some(1) => format!("{WAITING_FOR_SLOT} \u{b7} next in line"),
        Some(n) => format!("{WAITING_FOR_SLOT} \u{b7} {} in line", ordinal(n)),
    }
}

/// "2nd", "3rd", "11th", "22nd".
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// The Start of a card that hasn't started (Backlog, or Parked with its work kept): into the first stage.
pub const START: &str = "Start";

/// A Backlog card's one action: Start, whatever it waits for (it then waits at the top of the first stage).
fn start_action(ticket: &Ticket) -> Option<CardAction> {
    (ticket.place.is_backlog() && matches!(ticket.status, Status::Backlog | Status::Parked))
        .then_some(CardAction {
            kind: CardActionKind::Start,
            label: START.into(),
            icon: Some(IconName::Play),
            primary: false,
        })
}

/// "round 1 of 3 · 2 min": which round the validator checks and how long it has run.
fn validating_text(ticket: &Ticket, now_ms: i64) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(r) = ticket.flags.validating_round {
        parts.push(format!("round {} of {}", r.round, r.of));
    }
    if let Some(since) = ticket.status_since {
        parts.push(minutes(now_ms - since));
    }
    (!parts.is_empty()).then(|| parts.join(" \u{b7} "))
}

/// The Run flag's label and what serves (agents run the app): one app `:4020` and ":4020" as before apps had names; several, their
/// names while they fit the flag ("web · api", else "3 apps") and "web :4020 · api :4021" for the hover and status
/// text, where the ports go.
fn running_label(apps: &[otaq_core::domain::RunningApp]) -> (String, String) {
    if let [only] = apps {
        let port = format!(":{}", only.port);
        return (port.clone(), port);
    }
    let names = apps
        .iter()
        .map(|a| a.app.as_str())
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let label = if names.chars().count() <= FLAG_MAX_CHARS {
        names
    } else {
        format!("{} apps", apps.len())
    };
    let serving = apps
        .iter()
        .map(|a| format!("{} :{}", a.app, a.port))
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    (label, serving)
}

/// How a ticket in Ready for Review got there (*Note · M12*): Validated · Skipped · Did not pass take the head;
/// "Submitted by you · not validated" is a quiet line.
fn review_part(ticket: &Ticket) -> Option<Part> {
    use otaq_core::domain::ReviewEntry;
    let flag = ticket.flags.review_entry?;
    let label = flag.entry.label(flag.round);
    let f = |short: &str, legend| HeadFlag::new(Rank::Outcome, short, label.clone(), legend);
    Some(match flag.entry {
        ReviewEntry::Validated => Part::flag(
            f("Validated", Legend::Validated).colored(Palette::Approved),
            Some(format!("round {}", flag.round)),
            Tone::Muted,
        )
        .lost(label.clone()),
        ReviewEntry::Skipped => {
            Part::flag(f("Skipped", Legend::ValidationSkipped), None, Tone::Muted)
                .lost(label.clone())
        }
        // Reads as "did not pass": red, never like a pass.
        ReviewEntry::FailedMoved => {
            let mut rest = label.chars();
            let first = rest.next().map(|c| c.to_lowercase().to_string());
            let text = format!("{}{}", first.unwrap_or_default(), rest.as_str());
            Part::flag(
                f("Did not pass", Legend::FailedMoved),
                Some(text.clone()),
                Tone::Error,
            )
            .lost(format!("Did not pass \u{b7} {text}"))
        }
        // With a note, the note's line says it (see [`marker`]).
        ReviewEntry::SubmittedByUser if has_note(&ticket.flags) => return None,
        ReviewEntry::SubmittedByUser => {
            Part::quiet(format!("{label} \u{b7} not validated"), Tone::Muted)
        }
    })
}

/// A card in a human check (FLW-14, `s03-46`; `s03-54`): "Your check".
pub const YOUR_CHECK: &str = "Your check";
/// A To deliver card (FLW-15, `s03-46`): its Delivery waits for the user's Local merge (14 characters, the frame's
/// own flag like [`PARENT_CLOSED`])…
pub const READY_TO_MERGE: &str = "Ready to merge";
/// …or Open PR.
pub const READY_FOR_PR: &str = "Ready for PR";
/// A running agent check other than the default flow's Validate (FLW-13, `s03-44`).
pub const CHECKING: &str = "Checking";
/// The default flow's agent check, whose cards keep today's words ("Validating…", "Validation failed 3 times").
pub const VALIDATE: &str = "Validate";

/// Whether the check the card counts for is the default flow's Validate (or unnamed): today's words.
fn is_validate(check: Option<&str>) -> bool {
    check.is_none_or(|c| c == VALIDATE)
}

/// "1 time", "3 times".
fn times(n: u32) -> String {
    if n == 1 {
        "1 time".to_owned()
    } else {
        format!("{n} times")
    }
}

/// "Security failed 3 times" (`s03-44`); on Validate today's "Validation failed 3 times".
pub fn check_failed_times(check: Option<&str>, n: u32) -> String {
    match check.filter(|c| !is_validate(Some(c))) {
        Some(check) => format!("{check} failed {}", times(n)),
        None => otaq_core::domain::validation::failed_times(n),
    }
}

/// "Security failed · round 2 of 3" while the agent fixes the findings (`s03-44`); on Validate today's "Validation
/// failed · round 1 of 3".
pub fn check_failed_round(
    check: Option<&str>,
    round: otaq_core::domain::ValidationRound,
) -> String {
    match check.filter(|c| !is_validate(Some(c))) {
        Some(check) => format!(
            "{check} failed \u{b7} round {} of {}",
            round.round, round.of
        ),
        None => round.to_string(),
    }
}

/// The colour of how a card got where it is: green for a pass, amber for a skip or a move by the user (`s03-46`).
fn arrival_tone(arrival: &Arrival) -> Tone {
    match arrival {
        Arrival::Passed { .. } => Tone::Passed,
        Arrival::Finished { .. } => Tone::Muted,
        Arrival::Skipped { .. } | Arrival::FailedMovedOn { .. } | Arrival::MovedBack => {
            Tone::Paused
        }
    }
}

/// Your check (FLW-14, `s03-46`, `s03-54`): "Your check" and how it got here ("Passed Security · round 2", "Skipped
/// Security · by you", "Moved back by you"); Pass and Fail are its buttons.
fn your_check_part(ticket: &Ticket, x: &CardExtras) -> Option<Part> {
    let flag = HeadFlag::new(
        Rank::Outcome,
        YOUR_CHECK,
        YOUR_CHECK,
        Legend::ReadyForReview,
    );
    // A check of planning says what it reviews, not how the card got there (`s30-01`).
    if let Some(line) = &x.check_line {
        return Some(Part::flag(flag, Some(line.clone()), Tone::Muted));
    }
    Some(match &ticket.flags.arrival {
        Some(arrival) => Part::flag(flag, Some(arrival.label()), arrival_tone(arrival)),
        None => Part::flag(flag, None, Tone::Muted),
    })
}

/// An automatic PR delivery's card when no PR provider matches the remote: what is wrong and what to do.
pub const NO_PR_PROVIDER: &str = "Can\u{2019}t open the PR: no PR provider for this repository. Set one up, or use your own Open PR skill";
/// Its button: app Settings → Git & pull requests.
pub const SET_UP_PROVIDER: &str = "Set up\u{2026}";

/// A To deliver card (FLW-15, `s03-46`, `s03-54`): "Ready to merge" or "Ready for PR", with the checks it was moved
/// past ("Failed Security 3 times · moved by you · open the PR when ready") or how it got here ("Passed Review"). An
/// automatic Delivery under way says its agent opens the PR.
fn delivery_part(ticket: &Ticket, x: &CardExtras) -> Option<Part> {
    let flags = &ticket.flags;
    let pr = x.delivers == Some(Delivers::Pr);
    let label = if pr { READY_FOR_PR } else { READY_TO_MERGE };
    let flag = HeadFlag::new(Rank::Outcome, label, label, Legend::ReadyForReview);
    // Delivery problems say what to do: no PR provider matches the remote, so the PR can't open by itself.
    if pr && flags.pr_provider_not_detected {
        return Some(Part::flag(
            flag,
            Some(NO_PR_PROVIDER.to_owned()),
            Tone::Attention,
        ));
    }
    if flags.delivering_automatically {
        let text = match &x.delivery_agent {
            Some(agent) => format!("{agent} is opening the PR"),
            None => "The PR is being opened".to_owned(),
        };
        return Some(Part::flag(flag, Some(text), Tone::Muted));
    }
    let when = if pr {
        "open the PR when ready"
    } else {
        "merge when ready"
    };
    Some(match (&flags.moved_past_check, &flags.arrival) {
        (Some(reason), _) => {
            Part::flag(flag, Some(format!("{reason} \u{b7} {when}")), Tone::Paused)
        }
        (None, Some(arrival)) => Part::flag(flag, Some(arrival.label()), arrival_tone(arrival)),
        (None, None) => Part::flag(flag, None, Tone::Muted),
    })
}

/// An age as a card says it: "now", "6 min", "3 h", "2 d".
fn age(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    match minutes {
        0 => "now".to_owned(),
        m if m < 60 => format!("{m} min"),
        m if m < 24 * 60 => format!("{} h", m / 60),
        m => format!("{} d", m / (24 * 60)),
    }
}

/// "Opened by Shipper · 2 h ago" (FLW-15, `s03-46`): the Delivery stage's agent and when the PR opened; with one
/// agent (nobody to name, d0086) or no time, today's line that Otaq doesn't watch PRs.
fn pr_opened_line(ticket: &Ticket, x: &CardExtras, now_ms: i64) -> String {
    match (&x.delivery_agent, ticket.status_since) {
        (Some(agent), Some(since)) if x.agents.count > 1 => {
            let age = age(now_ms - since);
            let ago = if age == "now" {
                "just now".to_owned()
            } else {
                format!("{age} ago")
            };
            format!("Opened by {agent} \u{b7} {ago}")
        }
        _ => pr_not_watched(),
    }
}

/// What a card names as the ticket's base when the conflict doesn't say: the project's base for a one-repo ticket, as
/// always; with several repos the ticket's own, each once ("main and develop").
pub(crate) fn its_base(ticket: &Ticket, x: &CardExtras) -> Option<String> {
    if crate::view_models::ticket_repos::several(ticket) {
        Some(crate::view_models::ticket_repos::targets_short(ticket))
    } else {
        x.project_base.clone()
    }
}

/// "Keeps conflicting with main" (FLW-17, `s03-46`).
fn keeps_conflicting(ticket: &Ticket, x: &CardExtras) -> String {
    let target = ticket
        .flags
        .conflicts_with
        .clone()
        .or_else(|| its_base(ticket, x));
    match target {
        Some(target) => format!("Keeps conflicting with {target}"),
        None => "Keeps conflicting".to_owned(),
    }
}

impl CardViewModel {
    pub fn from(ticket: &Ticket, extras: &CardExtras, now_ms: i64) -> Self {
        // A session's prompt shown without changing the ticket's status reads as any Needs you card: the turquoise
        // edge, the prompt's command and Open. Only the card reads so; the ticket and its actions are as they are. A
        // finished card answering another ticket's question stays a finished card ([`card_line::words`]). An agent's
        // question in a check of the user's reads as any Asks you card the same way: its question, options and Send
        // answer.
        let waiting = ticket.waiting_in_place();
        let ticket = waiting.as_ref().unwrap_or(ticket);
        Self::build(ticket, extras, now_ms, extras.several_tools)
    }

    /// [`Self::from`] with avatars shown or hidden on purpose.
    fn build(ticket: &Ticket, x: &CardExtras, now_ms: i64, avatars: bool) -> Self {
        // The user in its terminal changes no state: a waiting agent reads Needs you as the sheet's pill does, with a
        // quiet "in terminal · no alert" for why none came (ATT-03, d0042).
        let status = status::shown(ticket);
        let flags = &ticket.flags;
        let paused = paused_stop(ticket, status, x);
        // A needs-you ticket interrupted by a restart keeps its flag (d0045); answering resumes it. Only a question
        // is kept: a check or a working agent the restart stopped has nothing to answer (as `paused_stop`, T-0490).
        let kept = ticket
            .interrupted_from
            .filter(|was| was.is_needs_you_family() && status == Status::Interrupted && !paused);
        let stale = is_stale(status, flags.last_signal_at, now_ms);

        let mut parts = Vec::new();
        match kept {
            // A pause leaves the question as it was (PAU-03, `s24-07`); a restart says what ended the session.
            Some(was) if x.paused => parts.extend(status_part(ticket, was, x, now_ms)),
            Some(was) => {
                if let Some(part) = status_part(ticket, was, x, now_ms) {
                    parts.push(Part {
                        text: Some("Session ended by restart \u{b7} answering resumes it".into()),
                        mono: false,
                        ..part
                    });
                }
            }
            None if paused => parts.push(paused_part(ticket)),
            // A role held before it starts: the hold says why, not "Held", "Validating…" or the limit wait (M23).
            None if held(ticket, status, x).is_some() && !status.is_needs_you_family() => {}
            None => parts.extend(status_part(ticket, status, x, now_ms)),
        }
        if let Some(hold) = held(ticket, status, x) {
            parts.push(hold_part(hold, x, now_ms));
        }
        if let Some(base) = flags.conflicts_with.as_ref().filter(|_| {
            !matches!(
                status,
                Status::MergeConflictFixing | Status::DeliveryStopped
            )
        }) {
            parts.push(
                Part::flag(
                    HeadFlag::new(
                        Rank::Busy,
                        "Conflict",
                        format!("Conflicts with {base}"),
                        Legend::Conflicts,
                    ),
                    Some(format!(
                        "Conflicts with {base} \u{b7} found after the last merge"
                    )),
                    Tone::Warning,
                )
                .lost(format!("conflicts with {base}")),
            );
        }
        if !flags.run_apps.is_empty() {
            let (label, serving) = running_label(&flags.run_apps);
            // Who started it, when an agent did (agents run the app): "Serving :4020 · started by Dev".
            let by = flags
                .run_apps
                .iter()
                .find_map(|a| a.started_by.as_ref())
                .map_or(String::new(), |stage| format!(" \u{b7} started by {stage}"));
            parts.push(
                Part::flag(
                    HeadFlag::new(
                        Rank::Running,
                        label,
                        format!("Serving {serving}{by}"),
                        Legend::Running,
                    ),
                    None,
                    Tone::Muted,
                )
                .lost(format!("also running {serving}{by}")),
            );
        }
        if stale {
            let quiet = flags.last_signal_at.map_or(0, |at| now_ms - at) / 60_000;
            parts.push(Part::quiet(
                format!("agent last active {quiet} min ago"),
                Tone::Warning,
            ));
        }
        if ticket.flags.your_turn {
            parts.push(Part::quiet("in terminal \u{b7} no alert", Tone::Accent));
        }
        parts.extend(marker(ticket));
        if flags.messages_waiting > 0 {
            let n = flags.messages_waiting;
            parts.push(Part::quiet(
                format!("{n} message{} waiting", if n == 1 { "" } else { "s" }),
                Tone::Accent,
            ));
        }
        parts.extend(asked_parts(flags));
        parts.extend(fact_parts(ticket, x));
        let (flag, situation) = arrange(parts);

        let shown_status = kept.unwrap_or(status);
        let options = (status == Status::AsksYou)
            .then_some(ticket.question.as_ref())
            .flatten()
            .and_then(crate::view_models::answer_options::AnswerOptions::of);
        let (action, second) = if options.as_ref().is_some_and(|o| o.has_pick()) {
            (
                Some(CardAction {
                    kind: CardActionKind::SendAnswer,
                    label: "Send answer".into(),
                    icon: Some(IconName::CornerDownLeft),
                    primary: true,
                }),
                None,
            )
        } else {
            (
                action(shown_status, kept.is_some(), ticket, x),
                second_action(shown_status, ticket, x),
            )
        };
        let footer = footer(
            ticket,
            status,
            stale,
            now_ms,
            (action, second),
            footer_agent(ticket, status, x).map(Box::new),
        );
        let outline = if status.is_needs_you_family() || kept.is_some() {
            Outline::Attention
        } else if status == Status::ParentClosed {
            Outline::Error
        } else {
            Outline::Normal
        };
        let hover = StatusHover {
            status: match &flag {
                Some(f) => f.full.clone(),
                None => status::pill(status).1.to_owned(),
            },
            details: details(ticket, status, x, footer.as_ref(), now_ms),
        };
        Self {
            key: ticket.key.clone(),
            avatar: avatars.then(|| turn(ticket, status, x)).flatten(),
            pinned: flags.is_pinned(),
            priority: priority::on_card(ticket.priority),
            flag,
            title: ticket.title.clone(),
            situation,
            origin: origin(ticket, x),
            footer,
            hover,
            outline,
            // Finished cards keep full strength: their line says how they ended.
            faded: None,
            options,
            fresh: crate::view_models::agent_activity::fresh_from_project_agent(ticket, now_ms),
            one_line: Box::new(OneLine {
                who: who(ticket, status, x),
                blocked: x.blocked.clone(),
                blocks: x.blocks.clone(),
                ..OneLine::default()
            }),
            plan: crate::view_models::plan::card_line(ticket, x.stage_name.as_deref()),
            pieces: None,
        }
        .with_one_line(ticket, kept.is_some(), paused)
        .with_plain_words(ticket, x, now_ms, kept.is_some(), paused)
        .with_pieces(ticket, x)
    }

    /// The board's plain words over the line the parts built ([`crate::view_models::card_line`]): the status line
    /// and its edge, the one action's label, the muted note, and when a finished card finished. A finished card names
    /// nobody.
    fn with_plain_words(
        mut self,
        ticket: &Ticket,
        x: &CardExtras,
        now_ms: i64,
        kept: bool,
        paused: bool,
    ) -> Self {
        use crate::view_models::card_line;
        let status = status::shown(ticket);
        let one = &mut self.one_line;
        // A question a pause interrupted keeps its words; one a restart ended says answering resumes it.
        let shown = match kept {
            true => ticket.interrupted_from.unwrap_or(status),
            false => status,
        };
        let words = (!kept || x.paused)
            .then(|| card_line::words(ticket, shown, x, paused))
            .flatten();
        if let Some(words) = words {
            one.line = Some(words.line);
            one.edge = words.edge;
        }
        if let Some(words) = card_line::git_words(ticket, now_ms) {
            one.line = Some(words.line);
            one.edge = words.edge;
        }
        if !kept {
            one.action = card_line::action(status, ticket, one.action.take());
        }
        one.note = card_line::note(ticket, x);
        if ticket.place.is_done() || status == Status::MergedInto {
            one.who = None;
            one.time = card_line::finished(ticket, now_ms);
        } else if !paused {
            one.time = card_line::how_long(ticket, status, now_ms, one.time.take());
        }
        self
    }

    /// A ticket whose build stage split its work among helpers (d0133, `s30-02`…`s30-04`): the piece rows, "Working · 2
    /// helpers", "Developer · in charge"; after the build stage "4 pieces merged" and "Checking the whole ticket".
    fn with_pieces(mut self, ticket: &Ticket, x: &CardExtras) -> Self {
        use crate::view_models::pieces;
        let f = pieces::Facts::new(ticket, &x.helpers);
        if !f.split() {
            return self;
        }
        self.pieces = pieces::card(&f, x.next_stage.as_deref()).map(Box::new);
        let one = &mut self.one_line;
        if let Some(line) = one.line.as_mut() {
            if let Some(text) = pieces::wait_line(ticket) {
                line.text = text;
            } else if let Some(text) = pieces::card_line(&f) {
                line.text = text;
            } else if matches!(ticket.status, Status::Checking) {
                line.text = pieces::whole_ticket(&line.text);
            }
        }
        if self.pieces.is_some()
            && let Some(agent) = &x.agents.running_developer
        {
            one.who = Some(pieces::in_charge(agent));
        }
        if let Some(merged) = pieces::merged_line(&f) {
            self.plan = Some(merged);
        }
        self
    }

    /// The one-line card of BRD-03 from the parts already worded: the line, the edge, the time and the one action.
    fn with_one_line(mut self, ticket: &Ticket, kept: bool, paused: bool) -> Self {
        let status = status::shown(ticket);
        let one = &mut self.one_line;
        if let Some(text) = one.blocked.clone() {
            // A ticket that waits for its parents (DPV-01): amber, the link in place of the dot. In Backlog it can
            // still be started: it then waits at the top of the first stage and begins once they merge.
            one.line = Some(StatusLine {
                text,
                dot: Palette::Paused,
                tone: Tone::Paused,
                icon: Some(crate::view_models::dependencies::ICON),
            });
            one.action = start_action(ticket);
            return self;
        }
        if paused {
            // What the pause stopped (PAU-03, `s24-07`): amber words, no edge and no action (Resume is the title
            // bar's, or the sheet's for this one ticket), and the time it had when it stopped.
            one.line = status_line(
                ticket,
                status,
                self.flag.as_ref(),
                self.situation.as_ref(),
                None,
            )
            .map(|line| StatusLine {
                dot: Palette::Paused,
                tone: Tone::Paused,
                ..line
            });
            one.time = held_time(ticket);
            one.action = start_action(ticket);
            return self;
        }
        one.edge = edge(ticket, status, kept, self.outline, self.footer.as_ref());
        one.line = status_line(
            ticket,
            status,
            self.flag.as_ref(),
            self.situation.as_ref(),
            one.edge,
        );
        one.time = self.footer.as_ref().and_then(|f| f.signal.clone());
        one.action = one_action(ticket, self.footer.as_ref(), one.edge.is_some())
            .or_else(|| start_action(ticket));
        self
    }
}

/// "Paused": the card's word for a ticket the user's Pause stopped (PAU-03, d0112).
pub const PAUSED: &str = "Paused";

/// Whether the user's Pause stopped this ticket's agent (PAU-03): Interrupted in a paused project, unless it waited
/// for the user (then it keeps its question).
fn paused_stop(ticket: &Ticket, status: Status, x: &CardExtras) -> bool {
    x.paused
        && status == Status::Interrupted
        && !ticket
            .interrupted_from
            .is_some_and(|s| s.is_needs_you_family())
}

/// The pause's part (`s24-07`): "Paused", and for a check what it was doing ("validating · round 1 of 3",
/// "checking · round 1 of 3"); the card's other facts follow ("Paused · back from Security").
fn paused_part(ticket: &Ticket) -> Part {
    let flags = &ticket.flags;
    let text = (ticket.interrupted_from == Some(Status::Checking)).then(|| {
        let doing = if is_validate(flags.check.as_deref()) {
            "validating"
        } else {
            "checking"
        };
        match flags.validating_round {
            Some(r) => format!("{doing} \u{b7} round {} of {}", r.round, r.of),
            None => doing.to_owned(),
        }
    });
    Part::flag(
        HeadFlag::new(Rank::Busy, PAUSED, PAUSED, Legend::Idle).colored(Palette::Paused),
        text,
        Tone::Paused,
    )
}

/// The timer a pause holds (PAU-03): how long the agent had been quiet when it stopped, as the card last showed it.
fn held_time(ticket: &Ticket) -> Option<Signal> {
    let stopped = ticket.status_since?;
    let at = ticket.flags.last_signal_at?;
    Some(Signal {
        text: age_label(stopped - at),
        stale: false,
    })
}

/// The card's coloured edge (BRD-03): a card that needs the user (turquoise; red for a closed parent), and your
/// check (the review colour, `s24-03`'s SHOP-18), which waits for the user too.
fn edge(
    ticket: &Ticket,
    status: Status,
    kept: bool,
    outline: Outline,
    footer: Option<&Footer>,
) -> Option<Tone> {
    if outline == Outline::Error {
        return Some(Tone::Error);
    }
    if kept || ticket.needs_user() {
        return Some(Tone::Attention);
    }
    let reviews = footer
        .and_then(|f| f.action.as_ref())
        .is_some_and(|a| matches!(a.kind, CardActionKind::Pass | CardActionKind::Review));
    (status == Status::WaitingForYou && reviews).then_some(Tone::Review)
}

/// The card's one action (BRD-03): Review for your check (Pass and Fail are in the sheet), **Decide** for a check
/// that failed its rounds (Move on anyway, another round or answering the agent are in the sheet); otherwise the
/// action the card already had, when the card needs the user or the action is a primary one. Second buttons leave
/// the card.
fn one_action(ticket: &Ticket, footer: Option<&Footer>, edge: bool) -> Option<CardAction> {
    if ticket.status == Status::CheckFailed {
        return Some(CardAction {
            kind: CardActionKind::Decide,
            label: DECIDE.into(),
            icon: None,
            primary: true,
        });
    }
    let action = footer.and_then(|f| f.action.clone())?;
    match action.kind {
        CardActionKind::Pass => Some(CardAction {
            kind: CardActionKind::Review,
            label: "Review".into(),
            icon: Some(IconName::Eye),
            primary: true,
        }),
        // The answer options are the sheet's: Reply opens it.
        CardActionKind::SendAnswer => Some(CardAction {
            kind: CardActionKind::Open,
            label: "Reply".into(),
            icon: None,
            primary: true,
        }),
        // Stop is quiet, but it is all the card offers while the Merge check runs (d0120).
        CardActionKind::StopMergeCheck | CardActionKind::StopGitStep => Some(action),
        _ if edge || action.primary => Some(action),
        _ => None,
    }
}

/// A check out of rounds: the card's one action opens the ticket, where the choices are (BRD-03).
pub const DECIDE: &str = "Decide";

/// The one status line (BRD-03): the head flag's words, then the situation's ("Needs you: allow rm -rf .next?" after
/// a needs-you or stopped flag, "Checking · round 1 of 3" otherwise); the situation alone when it already says what the flag
/// says ("Security failed 3 times · …" under "Failed ×3"). The priority is the card's chip after its key, not part of
/// the line (#36). The words keep their case, as drawn ("Checking · round 1 of 3"); a blocked ticket's line is DPV-01's.
/// Nothing to say: no line (a calm Backlog card).
pub fn status_line(
    ticket: &Ticket,
    status: Status,
    flag: Option<&HeadFlag>,
    situation: Option<&Situation>,
    edge: Option<Tone>,
) -> Option<StatusLine> {
    // Waiting for the agent to pick up a hand-off: that alone, in the neutral tone (d0118).
    if let Some(kind) = pending_hand_off(ticket, status) {
        return Some(StatusLine {
            text: hand_off_line(kind),
            dot: Palette::Queued,
            tone: Tone::Secondary,
            icon: None,
        });
    }
    // An unblocked Backlog card says "Ready to start": nothing starts until it is started (#36).
    let words = situation.map(|s| s.text.clone());
    let text = match (flag, words) {
        (None, None) => return None,
        (None, Some(words)) => words,
        (Some(flag), None) => flag_words(flag),
        (Some(flag), Some(words)) => {
            let head = flag_words(flag);
            let words = words
                .strip_prefix("checker: ")
                .map_or(words.clone(), str::to_owned);
            if says(&words, &head) {
                words
            } else if matches!(flag.rank, Rank::NeedsYou | Rank::Stopped) {
                format!("{head}: {}", lowered(&words))
            } else {
                format!("{head} \u{b7} {words}")
            }
        }
    };
    let dot = match (edge, flag) {
        (Some(Tone::Attention), _) => Palette::Attn,
        (Some(Tone::Error), _) => Palette::Error,
        (Some(Tone::Review), _) => Palette::Review,
        (_, Some(flag)) => flag.palette,
        (_, None) => status::pill(status).0.spec().1,
    };
    Some(StatusLine {
        text,
        dot,
        tone: edge.unwrap_or(Tone::Secondary),
        icon: None,
    })
}

/// A flag's words on the line: "Validating" without its dots, "Failed 3 times" for "Failed ×3".
fn flag_words(flag: &HeadFlag) -> String {
    if flag.rank == Rank::Running {
        // ":4020" says nothing alone: "Serving :4020".
        return flag.full.clone();
    }
    let label = flag.label.trim_end_matches('\u{2026}');
    match label.split_once(" \u{d7}") {
        Some((word, n)) => format!("{word} {}", times(n.parse().unwrap_or(0))),
        None => label.to_owned(),
    }
}

/// Whether `words` already say `head` ("Merge conflict · fixing" says "Conflict"; "Security failed 3 times" says
/// "Failed 3 times").
fn says(words: &str, head: &str) -> bool {
    let words = words.to_lowercase();
    let head = head.to_lowercase();
    let stem = head.trim_end_matches('s');
    !stem.is_empty() && words.contains(stem)
}

/// The agent's own words after "Needs you:": "Allow rm -rf .next?" reads "allow rm -rf .next?"; a word in
/// capitals ("SHOP-18", "API") stays.
pub(crate) fn lowered(words: &str) -> String {
    let mut chars = words.chars();
    match (chars.next(), chars.next()) {
        (Some(first), Some(second)) if first.is_uppercase() && second.is_lowercase() => {
            first.to_lowercase().chain(words.chars().skip(1)).collect()
        }
        _ => words.to_owned(),
    }
}

/// Who the card names (BRD-03): the agent of whoever has the turn while one runs, a held role's agent, where a
/// waiting ticket starts; nobody while there is only one agent (d0086).
pub fn who(ticket: &Ticket, status: Status, x: &CardExtras) -> Option<String> {
    let a = &x.agents;
    if a.count < 2 {
        return None;
    }
    if let Some(hold) = held(ticket, status, x) {
        return Some(tool_word(hold.tool).to_owned());
    }
    // The tool the session runs on, even for a session an older agent started (UX-65).
    let named = |name: &Option<String>, on: &Option<RunsOnTool>| match on {
        Some(on) => Some(tool_word(on.tool).to_owned()),
        None => name.clone(),
    };
    match status {
        Status::Checking | Status::CheckerNeedsYou => named(&a.running_validator, &a.validator_on),
        // The check has it (C3c): the check stage's tool, not the developer's live session.
        _ if check_has_it(ticket, status, x) => a
            .stage_agent
            .clone()
            .or_else(|| named(&a.running_validator, &a.validator_on)),
        _ if a.running_developer.is_some() => named(&a.running_developer, &a.developer_on),
        _ if ticket.place.is_waiting() => a.starts.as_ref().map(|s| match &s.model {
            Some(model) => tool_word(model.tool).to_owned(),
            None => s.agent.clone(),
        }),
        _ => None,
    }
}

/// A tool as the card names it: "Claude Code", "Codex", "Copilot".
fn tool_word(tool: otaq_core::agent_tools::Tool) -> &'static str {
    crate::view_models::tool_problems::tool_word(tool)
}

/// An agent check that ended without passing holds the ticket: No result, or failed out of its rounds (C3c, the
/// maintainer's 2026-11-17 choice under UX-65). The card, its avatar and the ticket's header name the check stage's
/// tool then, not the developer's live session.
pub fn check_holds(status: Status) -> bool {
    matches!(status, Status::CheckNoResult | Status::CheckFailed)
}

/// The check, not the developer, has the ticket (C3c): a check that ended without passing ([`check_holds`]), or its
/// checker waits in an agent check stage for its tool's limit or was interrupted
/// ([`otaq_core::agents::facts::check_waits`]). Not the developer asking while the check runs (Asks you, Needs you,
/// Idle there), and not a ticket sent back to Dev, which is in Dev. Checking and Checker needs you name the checker
/// on their own.
pub fn check_has_it(ticket: &Ticket, status: Status, x: &CardExtras) -> bool {
    check_holds(status)
        || otaq_core::agents::facts::check_waits(x.agents.at_check, status, ticket.interrupted_from)
}

/// Whose avatar the head shows (*Has the turn*): the validator while the ticket validates, the validator asks or
/// its round is held, the check stage's tool while the check holds it ([`check_holds`]), else the developer.
fn turn(ticket: &Ticket, status: Status, x: &CardExtras) -> Option<ToolAvatarView> {
    if check_has_it(ticket, status, x)
        && held(ticket, status, x).is_none_or(|h| h.role == Role::Validator)
    {
        return x.validator.clone().or_else(|| {
            let name = x.agents.stage_agent.as_deref()?;
            let tool = otaq_core::agent_tools::Tool::ALL
                .iter()
                .copied()
                .find(|t| t.display_name() == name)?;
            Some(ToolAvatarView::of(tool, None))
        });
    }
    let validator = matches!(status, Status::Checking | Status::CheckerNeedsYou)
        || held(ticket, status, x).is_some_and(|h| h.role == Role::Validator);
    match validator {
        true => x.validator.clone(),
        false => x.developer.clone(),
    }
}

/// The hold the card shows (M23, SCH-04): the Developer's while the ticket waits to begin its first stage, the
/// Validator's while it is in Dev (the round didn't start). A needs-you state still wins the head.
pub fn held<'a>(ticket: &Ticket, status: Status, x: &'a CardExtras) -> Option<&'a CardHold> {
    match status {
        Status::Queued | Status::Held | Status::WaitingForSlot => x.agents.hold(Role::Developer),
        _ if crate::view_models::flow_columns::place_set(ticket).at_work() => {
            x.agents.hold(Role::Validator)
        }
        _ => None,
    }
}

/// "Codex not available", "Claude Code limit".
pub fn hold_reason_text(reason: HoldReason, tool: &str) -> String {
    match reason {
        HoldReason::ToolUnavailable => format!("{tool} not available"),
        HoldReason::ToolLimit => format!("{tool} limit"),
        HoldReason::ModelUnavailable => MODEL_UNAVAILABLE.to_owned(),
        HoldReason::MissingSkill => MISSING_SKILL.to_owned(),
    }
}

/// A stage held because its tool doesn't have the skill it names: the card's line ("Missing skill"); the sentence
/// naming the tool and the skill is the card's own line under it.
pub const MISSING_SKILL: &str = "Missing skill";
/// "Check again": the finder is asked again and the held stage starts if its skill is found (`ticket.check_again`).
pub const CHECK_AGAIN: &str = "Check again";

/// The flag and line of a held role (0086, SDD §7.2; *03 → A model that can't run*): **Can't start** (red) for a
/// model that can't run, its tool not available or the model no longer listed ("Spec writer's model can't run: Claude
/// Code isn't available"); Limit (neutral) for a tool at its limit ("Claude Code limit · resets 3:45 pm"). The
/// buttons say what helps (Edit flow…, Skip this check). It waits for its own tool.
fn hold_part(h: &CardHold, x: &CardExtras, now_ms: i64) -> Part {
    let tool = AvatarTool::from(h.tool).name();
    let agent = "The stage";
    let cant_run = |why: String| format!("{agent}\u{2019}s model can\u{2019}t run: {why}");
    let flag = |label: &str, full: String, palette: Palette, icon: IconName| HeadFlag {
        rank: Rank::Limit,
        label: label.to_owned(),
        full,
        palette,
        icon,
    };
    match h.reason {
        HoldReason::ToolLimit => {
            // A limit with its tool's reset: "Claude Code limit · resets 3:45 pm" (Q154).
            let cause = match h.resets_at {
                Some(at) => format!(
                    "{} \u{b7} resets {}",
                    hold_reason_text(h.reason, tool),
                    crate::view_models::clock::reset_label(at, now_ms)
                ),
                None => hold_reason_text(h.reason, tool),
            };
            let text = cause.clone();
            Part::flag(
                flag("At limit", cause, Palette::Queued, IconName::Hourglass),
                Some(text),
                Tone::Muted,
            )
        }
        HoldReason::ToolUnavailable => Part::flag(
            flag(
                CANT_START,
                format!("{CANT_START} \u{b7} {tool} isn\u{2019}t available"),
                Palette::Error,
                IconName::CircleAlert,
            ),
            Some(cant_run(format!("{tool} isn\u{2019}t available"))),
            Tone::Error,
        ),
        // "Can't start · Codex doesn't have the skill `$team-validate`" (the sentence also under the line).
        HoldReason::MissingSkill => {
            let why = match &h.skill {
                Some(skill) => otaq_core::flow::proposal::missing_skill_text(h.tool, skill),
                None => MISSING_SKILL.to_owned(),
            };
            Part::flag(
                flag(
                    CANT_START,
                    format!("{CANT_START} \u{b7} {why}"),
                    Palette::Error,
                    IconName::CircleAlert,
                ),
                Some(format!(
                    "{agent} can\u{2019}t start: {}",
                    MISSING_SKILL.to_lowercase()
                )),
                Tone::Error,
            )
        }
        // The model on hover: "Old GPT · Codex · gpt-5.4 is no longer in Codex's list".
        HoldReason::ModelUnavailable => {
            let _ = x;
            let mut named = vec![tool.to_owned()];
            named.extend(h.model.clone());
            let why = match &h.model {
                Some(model) => format!("{tool} no longer lists {model}"),
                None => MODEL_UNAVAILABLE.to_owned(),
            };
            Part::flag(
                flag(
                    CANT_START,
                    format!("{CANT_START} \u{b7} {MODEL_UNAVAILABLE}"),
                    Palette::Error,
                    IconName::CircleAlert,
                ),
                Some(cant_run(why)),
                Tone::Error,
            )
            .hover(Some(Hover {
                icon: IconName::CircleAlert,
                tone: Tone::Error,
                title: format!(
                    "{} is no longer in {tool}\u{2019}s list",
                    named.join(" \u{b7} ")
                ),
                sections: Vec::new(),
            }))
        }
    }
}

/// How a ticket finished without a merge reads: the card's status, History's line, the sheet and `otaq list` share
/// them (`Ticket::status_words`).
pub use otaq_core::domain::outcome::{DONE_NOT_MERGED, DONE_NOTHING_TO_MERGE};

/// "Nothing to merge · already fixed in SHOP-31": the agent's reason as the line goes on (its first line, without
/// the closing full stop, starting lower case).
pub fn nothing_to_merge_line(reason: &str) -> String {
    let first = reason
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .trim_end_matches('.');
    let mut chars = first.chars();
    match chars.next() {
        // "Already fixed" reads lower case after the dot; "PR #12 …" stays as it is.
        Some(c) if chars.clone().next().is_some_and(char::is_lowercase) => format!(
            "Nothing to merge \u{b7} {}{}",
            c.to_lowercase(),
            chars.as_str()
        ),
        Some(_) => format!("Nothing to merge \u{b7} {first}"),
        None => "Nothing to merge".to_owned(),
    }
}

/// The head flag of a held role whose model can't run: its tool isn't available, or its model is no longer listed
/// (≤ 12 characters; `s03-54`).
pub const CANT_START: &str = "Can\u{2019}t start";
/// The line's words for a model no longer in its tool's list (SDD §7.2).
pub const MODEL_UNAVAILABLE: &str = "Model unavailable";

/// The old callout's markers on a card that isn't stopped: the first that applies (they never pile up).
fn marker(ticket: &Ticket) -> Option<Part> {
    let flags = &ticket.flags;
    if ticket.status == Status::WaitingForYou && flags.pr_rework {
        // PR rework (d0041): dragged back from Approved; Send back starts the agent.
        return Some(Part::quiet(
            "Back for rework \u{b7} Send back to start the agent",
            Tone::Review,
        ));
    }
    if ticket.status.is_needs_you_family()
        || matches!(
            ticket.status,
            Status::Interrupted
                | Status::StartInterrupted
                | Status::ResumeFailed
                | Status::ParentClosed
                | Status::Held
                | Status::MergeConflictFixing
        )
    {
        return None;
    }
    if let Some(answering) = &flags.answering {
        return Some(Part::quiet(
            format!("answering {answering} \u{b7} resumed, answer-only"),
            Tone::Working,
        ));
    }
    if flags.changed_since_review {
        // After a push the PR's content differs from the review (REV-06, T-0145).
        return Some(Part::quiet(
            "Changed since you reviewed it \u{b7} the pushed content differs",
            Tone::Warning,
        ));
    }
    if let Some(note) = flags
        .submitted_by_you
        .as_ref()
        // With no note, the review entry already says "Submitted by you · not validated" (d0063).
        .filter(|note| !note.trim().is_empty() || !submitted_entry(flags))
    {
        let line = crate::view_models::close::submitted_line(note);
        return Some(Part::quiet(
            match submitted_entry(flags) {
                true => format!("{line} \u{b7} not validated"),
                false => line,
            },
            Tone::Review,
        ));
    }
    if let Some(marker) = flags.validation_round {
        // The agent fixes what the check found (VAL-04): the verdict, pointing at the checker's comment (CMT-10,
        // `s05-41`); without one, the round, counted on the check that failed it (FLW-13).
        return Some(Part::quiet(
            match flags.verdict.as_deref() {
                Some(verdict) => ticket_comments::verdict_line(verdict),
                None => check_failed_round(flags.check.as_deref(), marker),
            },
            Tone::Muted,
        ));
    }
    if let Some(sent) = flags.sent_back {
        return Some(Part::quiet(sent_back_text(sent), Tone::Warning));
    }
    crate::view_models::queue::started_line(ticket).map(|line| Part::quiet(line, Tone::Working))
}

/// MSG-06: the question this ticket's agent asked another agent, calm, never turquoise.
fn asked_parts(flags: &otaq_core::domain::Flags) -> Vec<Part> {
    let mut parts = Vec::new();
    if let Some(text) = asked_meta(flags) {
        parts.push(Part::quiet(
            match &flags.asked_question {
                Some(q) => format!("{text}: {}", quoted(q)),
                None => text,
            },
            Tone::Muted,
        ));
    }
    parts
}

/// The quiet facts at the end of the line: the diff, another base, open decisions, a schema overlap. The parents
/// are DPV-01's blocked line ([`crate::view_models::dependencies`]), no longer "after SHOP-18".
fn fact_parts(ticket: &Ticket, x: &CardExtras) -> Vec<Part> {
    let mut parts = Vec::new();
    if let Some((added, removed, files)) = x.diff {
        parts.push(Part::quiet(
            format!("+{added} \u{2212}{removed} \u{b7} {files} files"),
            Tone::Muted,
        ));
    }
    let delivered = matches!(ticket.status, Status::Merged | Status::ClosedNotMerged);
    if crate::view_models::ticket_repos::several(ticket) {
        // Several repos: those off their own repo's base in the project ("frontend on release/2.3"), each against its
        // own, so it shows when the repos' bases differ too; unread, against the base the repos share, if any.
        let own_base = |repo: &str| -> Option<&str> {
            match x.project_bases.is_empty() {
                false => x
                    .project_bases
                    .iter()
                    .find(|(id, _)| id == repo)
                    .map(|(_, base)| base.as_str()),
                true => x.project_base.as_deref(),
            }
        };
        if !delivered {
            let off: Vec<(&str, &str)> = ticket
                .repos
                .iter()
                .filter(|r| own_base(&r.repo).is_some_and(|base| r.base.branch() != base))
                .map(|r| (r.name.as_str(), r.base.branch()))
                .collect();
            if !off.is_empty() {
                let text = crate::view_models::ticket_repos::repos_by_base(off, "on");
                parts.push(Part::quiet(text, Tone::Muted));
            }
        }
    } else if let (Base::Branch(base), Some(project)) = (&ticket.base(), &x.project_base)
        && base != project
        && !delivered
    {
        parts.push(Part::quiet(format!("on {base}"), Tone::Muted));
    }
    // "1 decision": neutral, only in Ready for Review (DEC-03).
    if let Some(text) = decisions_label(ticket) {
        parts.push(Part::quiet(text, Tone::Muted));
    }
    // M19-e: another Review ticket adds files under the same schema path; the files on hover.
    if let Some(work) = &ticket.work
        && let Some(text) = schema_overlap_text(&work.schema_overlap)
    {
        parts.push(
            Part::quiet(text, Tone::Warning).hover(schema_overlap_hover(&work.schema_overlap)),
        );
    }
    // d0121: it went on without its remote; git's reason on hover. Gone at the next fetch that works. With several
    // repos, every repo whose fetch failed, each naming its repo (tuq 136): "frontend: Couldn't update develop…".
    let delivered = matches!(ticket.status, Status::Merged | Status::ClosedNotMerged);
    let several = ticket
        .work
        .as_ref()
        .map_or(&[][..], |w| w.remote_warnings.as_slice());
    if !delivered && !several.is_empty() {
        for w in several {
            let mut hover = remote_warning_hover(&w.warning);
            hover.title = format!("{}: {}", w.repo, hover.title);
            parts.push(
                Part::quiet(
                    format!("{}: {}", w.repo, remote_warning_text(&w.warning)),
                    Tone::Warning,
                )
                .hover(Some(hover)),
            );
        }
    } else if let Some(warning) = ticket.work.as_ref().and_then(|w| w.remote_warning.as_ref())
        && !delivered
    {
        parts.push(
            Part::quiet(remote_warning_text(warning), Tone::Warning)
                .hover(Some(remote_warning_hover(warning))),
        );
    }
    parts
}

/// The hook refusal of Approve & merge the ticket shows now: a project's git hook refused a step of the merge and the
/// ticket's Delivery is still stopped for it (a refused start keeps its hook on its Start interrupted problem). The
/// card's Needs you line and the sheet's callout read it from here.
pub fn hook_refusal(ticket: &Ticket) -> Option<&otaq_core::git::RefusedHook> {
    let stopped = ticket.stopped_in_place() == Some(otaq_core::domain::AutoMergeStop::HookRefused);
    ticket.flags.hook_refusal.as_ref().filter(|_| stopped)
}

/// "Needs you · commit-msg hook refused the merge": the card's line while a hook's refusal waits for the user.
pub fn hook_refusal_line(ticket: &Ticket) -> Option<String> {
    hook_refusal(ticket).map(|r| format!("Needs you \u{b7} {}", r.line()))
}

/// The repos a partly landed merge left (tuq 136): those of the ticket not landed, when the ticket stopped so;
/// `None` otherwise.
pub fn not_landed(ticket: &Ticket) -> Option<Vec<&str>> {
    if ticket.stopped_in_place() != Some(otaq_core::domain::AutoMergeStop::PartlyLanded) {
        return None;
    }
    let landed = ticket.repos.iter().filter(|r| r.landed).count();
    // The stop's own words name the repos that didn't land: "frontend didn’t land: …".
    let named = ticket
        .signal
        .as_ref()
        .and_then(|s| s.text.as_deref())
        .and_then(|t| t.split_once(" didn\u{2019}t land"))
        .map(|(repos, _)| repos.split(", ").collect::<Vec<_>>());
    Some(named.unwrap_or_else(|| {
        ticket
            .repos
            .iter()
            .filter(|r| !r.landed && landed > 0)
            .map(|r| r.name.as_str())
            .collect()
    }))
}

/// "Needs you · frontend didn't land" (E4-A5): a merge that landed some repos and not these.
pub fn partly_landed_line(ticket: &Ticket) -> Option<String> {
    let left = not_landed(ticket)?;
    Some(format!(
        "Needs you \u{b7} {} didn\u{2019}t land",
        left.join(", ")
    ))
}

/// The hook refused one of the PR's commit messages (Approve & open PR), not a step of the merge: the way on is the PR
/// dialog again, on the user's kept edits.
pub fn refused_pr_message(ticket: &Ticket) -> bool {
    hook_refusal(ticket).is_some_and(|r| r.step == Some(otaq_core::git::GitStep::Reword))
}

/// "Couldn't update main from origin · started from your local main" (or "· merged into your local main"): the fetch
/// before the start or the Local merge failed and the ticket went on from the local base branch (d0121).
pub fn remote_warning_text(w: &otaq_core::domain::RemoteWarning) -> String {
    let went_on = match w.went_on {
        otaq_core::domain::WentOn::Started => "started from",
        otaq_core::domain::WentOn::Merged => "merged into",
    };
    format!(
        "Couldn\u{2019}t update {b} from {r} \u{b7} {went_on} your local {b}",
        b = w.branch,
        r = w.remote
    )
}

/// The hover of the remote warning: git's reason.
pub fn remote_warning_hover(w: &otaq_core::domain::RemoteWarning) -> Hover {
    Hover {
        icon: IconName::TriangleAlert,
        tone: Tone::Warning,
        title: remote_warning_text(w),
        sections: vec![HoverSection {
            label: None,
            text: w.reason.clone(),
            muted: false,
        }],
    }
}

/// The origin line of a card an agent created, while it waits in Backlog (d0019, d0068): "Created by Noyan · Checkout
/// slowness" for a Project agent (its conversation's current name), "Created by SHOP-40.2" for a ticket's agent.
fn origin(ticket: &Ticket, x: &CardExtras) -> Option<String> {
    use crate::view_models::agent_activity::{origin_label, project_agent_label};
    if project_agent_label(ticket, x.agent_name.as_deref()).is_some() {
        return Some(match &x.agent_name {
            Some(name) => format!("Created by Noyan \u{b7} {name}"),
            None => "Created by Noyan".to_owned(),
        });
    }
    origin_label(ticket)?;
    match &ticket.created_by {
        Actor::Agent(key) => Some(format!("Created by {key}")),
        _ => None,
    }
}

/// The footer: while an agent runs, its tokens and (while the agent itself is active and not quiet for long) its
/// last signal; and the card's one action. Nothing at all when it has nothing to say.
fn footer(
    ticket: &Ticket,
    status: Status,
    stale: bool,
    now_ms: i64,
    (action, second): (Option<CardAction>, Option<CardAction>),
    agent: Option<Box<FooterAgent>>,
) -> Option<Footer> {
    let flags = &ticket.flags;
    let running = runs(status);
    let tokens = running.then(|| tokens_of(flags)).flatten();
    let signal = flags
        .last_signal_at
        .filter(|_| running && shows_signal(status) && !stale)
        .map(|at| Signal {
            // How long it has been at it, as Running counts it; the amber is about the agent's last signal.
            text: age_label(now_ms - ticket.status_since.unwrap_or(at)),
            stale: now_ms - at >= SIGNAL_AMBER_MS,
        });
    let stacked = second.is_some()
        && action.as_ref().is_some_and(|a| {
            matches!(
                a.kind,
                CardActionKind::SendBackPr | CardActionKind::SkipCheck
            )
        });
    (agent.is_some() || tokens.is_some() || signal.is_some() || action.is_some()).then_some(
        Footer {
            agent,
            tokens,
            signal,
            action,
            second,
            stacked,
        },
    )
}

/// The footer's agent part (update Y §8, AGT-04, AGM-09; *03 → Two projects, two flows*): never while there is only
/// one agent (d0086). While an agent runs, whoever has the turn's with its model ("Rust developer · sonnet", the
/// validator while it validates); a ticket waiting before an Agent stage says where it starts ("Product spec · Spec
/// writer · sonnet"); a held role names the agent it would start on. No choice line before the start.
pub fn footer_agent(ticket: &Ticket, status: Status, x: &CardExtras) -> Option<FooterAgent> {
    let a = &x.agents;
    if a.count < 2 {
        return None;
    }
    let plain = |text: String| FooterAgent {
        text,
        picked: false,
        tooltip: None,
    };
    if let Some(hold) = held(ticket, status, x) {
        return Some(plain(
            crate::view_models::tool_problems::tool_word(hold.tool).to_owned(),
        ));
    }
    if runs(status) {
        let (name, on) = match status {
            Status::Checking => (a.running_validator.as_ref(), a.validator_on.as_ref()),
            _ => (a.running_developer.as_ref(), a.developer_on.as_ref()),
        };
        let name = name?;
        return Some(plain(
            match on.and_then(|on| on.passed.as_deref().or(on.model.as_deref())) {
                Some(model) => format!("{name} \u{b7} {}", footer_model(Some(model))),
                None => name.clone(),
            },
        ));
    }
    if ticket.place.is_waiting() && !ticket.status.is_needs_you_family() {
        let start = a.starts.as_ref()?;
        return Some(plain(match &start.model {
            Some(model) => format!(
                "{} \u{b7} {} \u{b7} {}",
                start.stage,
                start.agent,
                footer_model(model.model.as_deref())
            ),
            None => format!("{} \u{b7} {}", start.stage, start.agent),
        }));
    }
    None
}

/// A model as the footer names it ([`crate::view_models::stage_choices::short_model`]; the card has no lists).
fn footer_model(model: Option<&str>) -> String {
    crate::view_models::stage_choices::short_model(model, None)
}

/// The tool the user's agents run on (M22: the one connected tool), by the name people read.
fn tool_name() -> &'static str {
    AvatarTool::from(otaq_core::agent_tools::Tool::ALL[0]).name()
}

/// The developer's tool by name: its session's or its row's ([`CardExtras::developer`]), else the first tool.
fn developer_tool(x: &CardExtras) -> &'static str {
    x.developer
        .as_ref()
        .map_or_else(tool_name, |a| a.tool.name())
}

/// A Start failed ticket's refusal (AGT-05): the tool's own message, kept on the start problem.
pub fn start_refusal(ticket: &Ticket) -> Option<&str> {
    (fix_model(ticket) == Some(Role::Developer))
        .then(|| ticket.start_problem.as_ref().map(|p| p.message.as_str()))
        .flatten()
}

/// A No result on the validator's model (AGT-05): the model and the tool's message, from the round's text ("The
/// validator couldn't run `claude-fable-5-1`: There's an issue…", `validation::couldnt_run_text`).
pub fn validator_refusal(ticket: &Ticket) -> Option<(Option<String>, String)> {
    if fix_model(ticket) != Some(Role::Validator) {
        return None;
    }
    let text = ticket.signal.as_ref()?.text.as_deref()?;
    let rest = otaq_core::validation::couldnt_run_rest(text)?.trim_start();
    Some(
        match rest.strip_prefix('`').and_then(|r| r.split_once("`:")) {
            Some((model, message)) => (Some(model.to_owned()), message.trim().to_owned()),
            None => (None, rest.trim_start_matches(':').trim().to_owned()),
        },
    )
}

/// "Claude Code couldn't run claude-fable-5-1" (the sheet's callout heading, the model from the refused session), or
/// "… the model" (the card's line and hover title, whose message names it).
pub fn couldnt_run(model: Option<&str>) -> String {
    couldnt_run_on(tool_name(), model)
}

/// [`couldnt_run`] on a given tool: "Codex couldn't run the model" (*Start failed · several tools*).
pub fn couldnt_run_on(tool: &str, model: Option<&str>) -> String {
    format!(
        "{tool} couldn\u{2019}t run {}",
        model.unwrap_or("the model")
    )
}

/// The hover of a refused model's line: what couldn't run, then the tool's own message.
fn refusal_hover(title: String, message: &str) -> Hover {
    Hover {
        icon: IconName::TriangleAlert,
        tone: Tone::Error,
        title,
        sections: vec![HoverSection {
            label: None,
            text: message.to_owned(),
            muted: false,
        }],
    }
}

fn tokens_of(flags: &otaq_core::domain::Flags) -> Option<Tokens> {
    match flags.tokens {
        Some(tokens) => Some(Tokens {
            text: tokens_label(tokens),
            tooltip: None,
        }),
        None => flags.tokens_unknown.then(|| Tokens {
            text: TOKENS_NOT_REPORTED.to_owned(),
            tooltip: Some(TOKENS_UNKNOWN.to_owned()),
        }),
    }
}

/// What the card has no room for, on hover: the tokens and last signal outside the footer, a parked branch, the PR
/// provider, how a Done ticket reached Review.
fn details(
    ticket: &Ticket,
    status: Status,
    x: &CardExtras,
    footer: Option<&Footer>,
    now_ms: i64,
) -> Vec<String> {
    let flags = &ticket.flags;
    let mut details = Vec::new();
    if footer.is_none_or(|f| f.tokens.is_none())
        && let Some(tokens) = tokens_of(flags)
    {
        details.push(format!("Tokens: {}", tokens.text));
    }
    if footer.is_none_or(|f| f.signal.is_none())
        && otaq_core::signals::LIVE.contains(&status)
        && let Some(at) = flags.last_signal_at
    {
        details.push(format!("Last signal: {} ago", age_label(now_ms - at)));
    }
    // The tool's own message when it refused the model: on the flag's hover too.
    if let Some(message) = start_refusal(ticket)
        .map(str::to_owned)
        .or_else(|| validator_refusal(ticket).map(|(_, m)| m))
    {
        details.push(message);
    }
    if let Some(branch) = &x.branch {
        details.push(format!("Branch {branch}"));
    }
    if let Some(provider) = x.pr_provider.clone().or_else(|| pr_provider_label(ticket)) {
        details.push(provider);
    }
    if status != Status::WaitingForYou
        && let Some(entry) = flags.review_entry
    {
        details.push(entry.entry.label(entry.round));
    }
    details
}

/// The Merge check's head flags (d0120): "Merging…" while it runs, "Check failed" while the agent fixes what it
/// found; the line says the rest.
pub const MERGING: &str = "Merging\u{2026}";
pub const CHECK_FAILED: &str = "Check failed";
/// Stop on "Merging · running the merge check" (d0120, Q475): nothing is merged.
pub const STOP: &str = "Stop";

/// "Edit flow…": the flow editor on the stage whose model can't run, or that waits for its tool (UX-65).
pub const EDIT_FLOW: &str = crate::view_models::tool_problems::EDIT_FLOW;

/// "Skip this check" on a check held for the plan limit (FLW-13, `s03-54`).
pub const SKIP_THIS_CHECK: &str = "Skip this check";
/// The buttons of a human check (FLW-14, `s03-46`; d0093: its Pass and Fail read Approve and Send back, the dialog
/// naming the stage).
pub const PASS: &str = crate::view_models::sheet_actions::APPROVE;
pub const FAIL: &str = crate::view_models::sheet_actions::SEND_BACK;
/// A PR open (FLW-16, `s03-46`).
pub const SEND_BACK_WITH_PR_COMMENTS: &str = "Send back with PR comments";
/// An agent check's last round failed (FLW-13, `s03-44`; d0108 "Move on anyway").
pub const MOVE_ON_ANYWAY: &str = "Move on anyway";

/// The second button: on a held session Edit flow… after Check again or Skip this check
/// (`s03-54`); Fail after Pass, Mark merged after Send back with PR comments (`s03-46`).
fn second_action(status: Status, ticket: &Ticket, x: &CardExtras) -> Option<CardAction> {
    let quiet = |kind, label: &'static str| {
        Some(CardAction {
            kind,
            label: label.into(),
            icon: None,
            primary: false,
        })
    };
    if ticket.flags.merge_check == Some(MergeCheckState::Running) || ticket.flags.git.is_some() {
        return None;
    }
    if let Some(hold) = held(ticket, status, x) {
        return match hold.can_skip_check && x.skippable_check {
            _ if hold.reason == HoldReason::MissingSkill => {
                quiet(CardActionKind::EditFlow, EDIT_FLOW)
            }
            true => quiet(CardActionKind::EditFlow, EDIT_FLOW),
            false => None,
        };
    }
    match status {
        Status::WaitingForYou if x.custom_flow && your_check_buttons(ticket) => {
            quiet(CardActionKind::Fail, FAIL)
        }
        // Several repos' PRs: it marks every PR not marked yet, as the Pull requests section's header (tuq 136).
        Status::PrOpen if crate::view_models::ticket_repos::prs_per_repo(ticket) => quiet(
            CardActionKind::MarkMerged,
            crate::view_models::ticket_repos::MARK_ALL_MERGED,
        ),
        Status::PrOpen if ticket.flags.pr_number.is_some() => {
            quiet(CardActionKind::MarkMerged, "Mark merged")
        }
        _ => None,
    }
}

/// Whether a card in a human check offers Pass · Fail: not while it is back for PR rework or holds new commits for
/// its open PR (Push to PR, REV-14).
fn your_check_buttons(ticket: &Ticket) -> bool {
    ticket.flags.pr_number.is_none() && !ticket.flags.pr_rework
}

/// The stage (its id) Edit flow… opens on: a held session's, else the one whose model the tool refused.
pub fn edit_flow_stage(ticket: &Ticket, x: &CardExtras) -> Option<String> {
    held(ticket, ticket.status, x)
        .and_then(|h| h.stage_id.clone())
        .or_else(|| x.agents.refused_stage.clone())
}

/// The card's one action (*Ticket Card v2 → footer*): Answer, Reply, Open, Resume, Review, Mark merged, Retry
/// start…; the others stay in the sheet.
fn action(status: Status, kept: bool, ticket: &Ticket, x: &CardExtras) -> Option<CardAction> {
    let has_pr = ticket.flags.pr_number.is_some();
    let a = |kind, label: &'static str, icon, primary| {
        Some(CardAction {
            kind,
            label: label.into(),
            icon,
            primary,
        })
    };
    // Answer, Reply and Open unblock the card: the frame's filled button.
    let open = |label| a(CardActionKind::Open, label, None, true);
    // The only thing to do while the Merge check runs (d0120): the merge finishes on its own.
    if ticket.flags.merge_check == Some(MergeCheckState::Running) {
        return a(
            CardActionKind::StopMergeCheck,
            STOP,
            Some(IconName::Square),
            false,
        );
    }
    // While a merge or a start runs its git steps nothing on the card starts another: Stop is all there is, with no
    // time limit (a hook runs until it ends or the user stops it); none once the target moves, the merge landed.
    if let Some(git) = &ticket.flags.git {
        if !git.step.is_none_or(otaq_core::git::GitStep::stoppable) {
            return None;
        }
        return a(
            CardActionKind::StopGitStep,
            STOP,
            Some(IconName::Square),
            false,
        );
    }
    // A model the tool refused (AGT-05): Edit flow on its stage; Retry start / Retry validation stay in the sheet.
    // A held role (M23, AGM-03) waits for its own tool: Edit flow…, or on a check at the plan limit the flow marks
    // skippable Skip this check then Edit flow… ([`second_action`]); quiet buttons.
    // A stage held for its skill: Check again, then Edit flow….
    if let Some(hold) = held(ticket, status, x) {
        return match hold.can_skip_check && x.skippable_check {
            _ if hold.reason == HoldReason::MissingSkill => a(
                CardActionKind::CheckAgain,
                CHECK_AGAIN,
                Some(IconName::RotateCcw),
                false,
            ),
            true => a(CardActionKind::SkipCheck, SKIP_THIS_CHECK, None, false),
            false => a(CardActionKind::EditFlow, EDIT_FLOW, None, false),
        };
    }
    if fix_model(ticket).is_some() {
        return a(CardActionKind::EditFlow, EDIT_FLOW, None, true);
    }
    if kept {
        // Answered from the sheet: that answer resumes it.
        return match status {
            Status::NeedsYou | Status::CheckerNeedsYou => open("Answer"),
            _ => open("Reply"),
        };
    }
    match status {
        Status::NeedsYou | Status::CheckerNeedsYou => open("Answer"),
        Status::AsksYou | Status::Idle => open("Reply"),
        Status::ParentClosed | Status::DeliveryStopped => open("Open"),
        Status::CheckFailed if !x.custom_flow => open("Open"),
        // Only Move on anyway (FLW-13, `s03-44`), on every check; another round and Answer the agent stay in the sheet.
        Status::CheckFailed => a(CardActionKind::MoveOnAnyway, MOVE_ON_ANYWAY, None, false),
        Status::Interrupted => a(CardActionKind::Resume, "Resume", Some(IconName::Play), true),
        // *16 → Resume failed*: Start from scratch, the frame's primary; Retry stays in the sheet.
        Status::ResumeFailed => a(
            CardActionKind::StartFromScratch,
            "Start from scratch",
            Some(IconName::RotateCcw),
            true,
        ),
        Status::StartInterrupted => a(
            CardActionKind::RetryStart,
            "Retry start",
            Some(IconName::RotateCcw),
            true,
        ),
        // Back from PR rework and submitted again: the new commits go to the PR (REV-14).
        Status::WaitingForYou if has_pr && !ticket.flags.pr_rework => a(
            CardActionKind::PushToPr,
            "Push to PR",
            Some(IconName::Upload),
            true,
        ),
        Status::WaitingForYou if has_pr => None,
        // Your check (FLW-14): Pass, then Fail ([`second_action`]).
        Status::WaitingForYou if x.custom_flow => a(CardActionKind::Pass, PASS, None, true),
        Status::WaitingForYou => a(CardActionKind::Review, "Review", Some(IconName::Eye), true),
        // To deliver (FLW-15): the click the delivery waits for, on any flow (a ticket waits To deliver in its last
        // stage, Review on the default flow); nothing while an automatic one runs.
        Status::ToDeliver if ticket.flags.delivering_automatically => None,
        Status::ToDeliver
            if x.delivers == Some(Delivers::Pr) && ticket.flags.pr_provider_not_detected =>
        {
            a(CardActionKind::SetUpProvider, SET_UP_PROVIDER, None, true)
        }
        // The button says what happens, as Review's Approve does: "Approve & open PR", "Approve & merge into main".
        Status::ToDeliver if x.delivers == Some(Delivers::Pr) => {
            a(CardActionKind::OpenPr, APPROVE_AND_OPEN_PR, None, true)
        }
        Status::ToDeliver => Some(CardAction {
            kind: CardActionKind::LocalMerge,
            label: approve_and_merge_into(&super::ticket_repos::targets_short(ticket)).into(),
            icon: None,
            primary: true,
        }),
        // Send back with PR comments, then Mark merged (FLW-16); Mark closed stays in the sheet and the card's menu.
        Status::PrOpen if has_pr => a(
            CardActionKind::SendBackPr,
            SEND_BACK_WITH_PR_COMMENTS,
            None,
            false,
        ),
        Status::PrOpen if has_pr => a(CardActionKind::MarkMerged, "Mark merged", None, false),
        Status::ClosedNotMerged => a(
            CardActionKind::Reopen,
            "Reopen",
            Some(IconName::RotateCcw),
            false,
        ),
        Status::Held if x.held_reason.is_some() && !x.held_by_limit => a(
            CardActionKind::Retry,
            "Retry",
            Some(IconName::RotateCcw),
            false,
        ),
        // VAL-07: a fresh validator; Move on anyway stays in the sheet.
        Status::CheckNoResult => a(
            CardActionKind::RetryValidation,
            "Retry validation",
            Some(IconName::RotateCcw),
            true,
        ),
        _ if ticket.flags.messages_waiting > 0 => {
            a(CardActionKind::DeliverNow, "Deliver now", None, false)
        }
        _ => None,
    }
}

/// "“first line”".
fn quoted(text: &str) -> String {
    format!(
        "\u{201c}{}\u{201d}",
        text.lines().next().unwrap_or_default()
    )
}

/// Move to next stage came with a note (d0052).
fn has_note(flags: &otaq_core::domain::Flags) -> bool {
    flags
        .submitted_by_you
        .as_ref()
        .is_some_and(|note| !note.trim().is_empty())
}

/// The review entry is the user's Move to next stage.
fn submitted_entry(flags: &otaq_core::domain::Flags) -> bool {
    flags
        .review_entry
        .is_some_and(|e| e.entry == otaq_core::domain::ReviewEntry::SubmittedByUser)
}

/// "Sent back · 3 comments · round 2"; with decisions Change… sent back, "Sent back · 1 decision changed · round 2"
/// (comments named too when there are any; DEC-06); with neither, "Sent back · round 2" (the Send back dialog's own
/// comment is the hand-over, #20).
fn sent_back_text(sent: otaq_core::domain::flags::SentBack) -> String {
    let plural = |n: u32| if n == 1 { "" } else { "s" };
    let mut parts = Vec::new();
    if sent.comments > 0 {
        parts.push(format!(
            "{} comment{}",
            sent.comments,
            plural(sent.comments)
        ));
    }
    if sent.decisions > 0 {
        parts.push(format!(
            "{} decision{} changed",
            sent.decisions,
            plural(sent.decisions)
        ));
    }
    parts.push(format!("round {}", sent.round));
    format!("Sent back \u{b7} {}", parts.join(" \u{b7} "))
}

/// "adds migrations next to SHOP-21 (db/migrations/**)", "… next to SHOP-21 +1 (…)" (M19-e): another Review ticket
/// adds files under one of the project's schema paths too.
pub fn schema_overlap_text(overlap: &[otaq_core::domain::SchemaOverlap]) -> Option<String> {
    let first = overlap.first()?;
    let more = match overlap.len() {
        1 => String::new(),
        n => format!(" +{}", n - 1),
    };
    Some(format!(
        "adds migrations next to {}{more} ({})",
        first.other, first.path
    ))
}

/// The hover of "adds migrations next to …": per other ticket and schema path, the files it adds.
pub fn schema_overlap_hover(overlap: &[otaq_core::domain::SchemaOverlap]) -> Option<Hover> {
    let title = schema_overlap_text(overlap)?;
    let mut sections: Vec<HoverSection> = overlap
        .iter()
        .map(|o| HoverSection {
            label: Some(format!("{} \u{b7} {}", o.other, o.path)),
            text: o.files.join("\n"),
            muted: false,
        })
        .collect();
    sections.push(HoverSection {
        label: None,
        text: SCHEMA_OVERLAP_HINT.to_owned(),
        muted: true,
    });
    Some(Hover {
        icon: IconName::Database,
        tone: Tone::Warning,
        title,
        sections,
    })
}

/// Under the schema-path warning's files: nothing was changed, the merge order is the user's call.
pub const SCHEMA_OVERLAP_HINT: &str = "Whichever merges second may need its migration renumbered or regenerated. No files were changed.";

/// "N decisions" (DEC-03, d0084): the open recorded decisions of a card in Ready for Review; nothing in other columns
/// or after approval.
pub fn decisions_label(ticket: &Ticket) -> Option<String> {
    let n = ticket.flags.open_decisions;
    (n > 0 && ticket.status == Status::WaitingForYou)
        .then(|| format!("{n} decision{}", if n == 1 { "" } else { "s" }))
}

/// MSG-06: "asked SHOP-40.1 · waiting", "asked SHOP-40.1 +1 · waiting".
pub fn asked_meta(flags: &otaq_core::domain::Flags) -> Option<String> {
    let to = flags.asked.as_ref()?;
    Some(match flags.asked_more {
        0 => format!("asked {to} \u{b7} waiting"),
        n => format!("asked {to} +{n} \u{b7} waiting"),
    })
}

/// "GitHub" / "Azure DevOps" for a ticket with a PR, from the PR's URL (no setting, REV-11). With PRs in several repos
/// (tuq 136), each repo's PR's provider once ("GitHub", or "GitHub and Azure DevOps"); a repo without a PR (a home
/// merged locally) has no say.
pub fn pr_provider_label(ticket: &Ticket) -> Option<String> {
    ticket.flags.pr_number?;
    let mut names: Vec<&str> = Vec::new();
    for url in ticket.repos.iter().filter_map(|r| r.pr_url.as_deref()) {
        if let Some(name) = otaq_core::pr::provider::Provider::detect(url).map(|p| p.name())
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    (!names.is_empty()).then(|| crate::view_models::agent_tools_page::and_list(&names))
}

/// Parents: the first `shown` keys, then "+N" ("SHOP-17, SHOP-18 +1").
pub fn deps_label(keys: &[String], shown: usize) -> String {
    if keys.len() <= shown {
        keys.join(", ")
    } else {
        format!("{} +{}", keys[..shown].join(", "), keys.len() - shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_models::card_fixtures::{self, NOW, ticket};
    use crate::view_models::tool_avatar::AvatarTool;
    use otaq_core::domain::ValidationRound;

    fn main_project() -> CardExtras {
        CardExtras {
            project_base: Some("main".into()),
            ..Default::default()
        }
    }

    fn card(t: &Ticket) -> CardViewModel {
        CardViewModel::from(t, &main_project(), NOW)
    }

    /// Two repos on different bases: the card names both bases where it names one for a one-repo ticket (Merged, the
    /// local merge's button, a conflict), and a repo moved off the base the project's repos share says so.
    #[test]
    fn a_two_repo_card_names_each_base() {
        let text = |vm: &CardViewModel| format!("{vm:?}");
        let two = |status| card_fixtures::in_two_repos(ticket("SHOP-40", "Profile", status));
        let merged = card(&two(Status::Merged));
        assert!(
            text(&merged).contains("Merged into main and develop"),
            "{}",
            text(&merged)
        );
        let one = card(&ticket("SHOP-40", "Profile", Status::Merged));
        assert!(text(&one).contains("Merged into main"));
        let deliver = card(&two(Status::ToDeliver));
        assert_eq!(
            deliver
                .one_line
                .action
                .as_ref()
                .map(|a| a.label.to_string())
                .as_deref(),
            Some("Approve & merge into main and develop")
        );
        let fixing = card(&two(Status::MergeConflictFixing));
        assert!(
            text(&fixing).contains("Conflicts with main and develop"),
            "{}",
            text(&fixing)
        );
        // The project's repos share main: frontend moved off it says so; differing project bases leave it unsaid.
        let mut moved = two(Status::Backlog);
        moved.repos[1].base = Base::Branch("release/2.3".into());
        assert!(text(&card(&moved)).contains("frontend on release/2.3"));
        let differing = CardViewModel::from(&moved, &CardExtras::default(), NOW);
        assert!(!text(&differing).contains(" on release/2.3"));
    }

    /// 137: when the project's repos have bases of their own (backend `main`, frontend `develop`), each of the ticket's
    /// repos is compared with its own: frontend on `release/2.3` says so, a ticket on each repo's own base says
    /// nothing.
    #[test]
    fn a_two_repo_card_compares_each_repo_with_its_own_project_base() {
        let text = |vm: &CardViewModel| format!("{vm:?}");
        let x = CardExtras {
            project_bases: crate::view_models::ticket_repos::repo_bases(&card_fixtures::two_repos()),
            ..CardExtras::default()
        };
        let on_own = card_fixtures::in_two_repos(ticket("SHOP-40", "Profile", Status::Backlog));
        let shown = text(&CardViewModel::from(&on_own, &x, NOW));
        assert!(
            !shown.contains(" on develop") && !shown.contains(" on main"),
            "{shown}"
        );
        let mut moved = on_own.clone();
        moved.repos[1].base = Base::Branch("release/2.3".into());
        let shown = text(&CardViewModel::from(&moved, &x, NOW));
        assert!(shown.contains("frontend on release/2.3"), "{shown}");
        assert!(!shown.contains("backend on"), "{shown}");
    }

    /// Several repos' PRs (tuq 136): the provider label names each repo's PR's provider once, and the success toast
    /// names the repos rather than one PR's number.
    #[test]
    fn a_two_repo_prs_provider_and_toast_name_every_repo() {
        let mut t = card_fixtures::in_two_repos(ticket("SHOP-40", "Profile", Status::PrOpen));
        t.flags.pr_number = Some(12);
        t.repos[0].pr_url = Some("https://github.com/shop/backend/pull/12".into());
        t.repos[1].pr_url =
            Some("https://dev.azure.com/shop/web/_git/frontend/pullrequest/31".into());
        assert_eq!(
            pr_provider_label(&t).as_deref(),
            Some("GitHub and Azure DevOps")
        );
        let toast = crate::view_models::pr_page::success_toast(
            &t,
            otaq_core::pr::flow::FlowKind::Open,
            "main and develop",
        )
        .unwrap();
        assert_eq!(
            toast.title,
            "PRs opened on GitHub and Azure DevOps in backend and frontend"
        );
        // A home merged locally has no PR: the label is the other repo's.
        t.repos[0].pr_url = None;
        assert_eq!(pr_provider_label(&t).as_deref(), Some("Azure DevOps"));
    }

    /// Frame D2-C (tuq 122): in your check, a several-repo ticket that changed more than one repo counts them on its
    /// line; one changed repo, or a one-repo ticket, reads as today.
    #[test]
    fn a_ticket_in_review_counts_the_repos_it_changed() {
        let one = |vm: &CardViewModel| vm.one_line.line.as_ref().map(|l| l.text.clone());
        let mut t = card_fixtures::ticket(
            "SHOP-40",
            "Show the user\u{2019}s avatar",
            Status::WaitingForYou,
        );
        assert_eq!(
            one(&card(&t)),
            Some("Ready for you".to_owned()),
            "one repo: today's card"
        );
        let repo = |id: &str, changed: bool| otaq_core::board::tickets::TicketRepoInfo {
            repo: id.into(),
            name: id.into(),
            changed,
            ..Default::default()
        };
        t.repos = vec![
            repo("backend", true),
            repo("frontend", false),
            repo("admin", false),
        ];
        assert_eq!(
            one(&card(&t)),
            Some("Ready for you".to_owned()),
            "one changed repo"
        );
        t.repos[1].changed = true;
        assert_eq!(
            one(&card(&t)),
            Some("Ready for you \u{b7} 2 repos".to_owned())
        );
    }

    /// Agents run the app (T4): several apps keep the 12-character flag: their names while they fit, else how many; the ports go
    /// to the hover and the line. One app reads `:4020` as before apps had names.
    #[test]
    fn several_running_apps_name_the_flag_and_put_the_ports_in_the_hover() {
        let running = |apps: &[(&str, u16)], by: Option<&str>| {
            apps.iter()
                .map(|(app, port)| otaq_core::domain::RunningApp {
                    app: (*app).into(),
                    port: *port,
                    started_by: by.map(str::to_owned),
                })
                .collect::<Vec<_>>()
        };
        let (mut t, _) = variant("Running (Run, 0035) · pinned (0047)");
        t.flags.run_apps = running(&[("web", 4020), ("api", 4021)], Some("Dev"));
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("web \u{b7} api"));
        assert_eq!(
            vm.hover.status,
            "Serving web :4020 \u{b7} api :4021 \u{b7} started by Dev"
        );
        t.flags.run_apps = running(
            &[("frontend", 4020), ("backend", 4021), ("worker", 4022)],
            None,
        );
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("3 apps"));
        assert!(flag_of(&vm).unwrap().chars().count() <= FLAG_MAX_CHARS);
        assert_eq!(
            vm.hover.status,
            "Serving frontend :4020 \u{b7} backend :4021 \u{b7} worker :4022"
        );
        t.flags.run_apps = running(&[("app", 4020)], None);
        assert_eq!(flag_of(&card(&t)), Some(":4020"));
    }

    fn flag_of(vm: &CardViewModel) -> Option<&str> {
        vm.flag.as_ref().map(|f| f.label.as_str())
    }

    fn line(vm: &CardViewModel) -> Option<&str> {
        vm.situation.as_ref().map(|s| s.text.as_str())
    }

    /// What the footer says: tokens, the last signal (with `!` when amber) and the action's label.
    fn foot(vm: &CardViewModel) -> Option<String> {
        let f = vm.footer.as_ref()?;
        let mut parts = Vec::new();
        parts.extend(
            f.agent
                .as_ref()
                .map(|a| format!("{}{}", a.text, if a.picked { " (violet)" } else { "" })),
        );
        parts.extend(f.tokens.as_ref().map(|t| t.text.clone()));
        parts.extend(
            f.signal
                .as_ref()
                .map(|s| format!("{}{}", s.text, if s.stale { "!" } else { "" })),
        );
        parts.extend(f.action.as_ref().map(|a| format!("[{}]", a.label)));
        parts.extend(f.second.as_ref().map(|a| format!("[{}]", a.label)));
        Some(parts.join(" "))
    }

    fn variant(name: &str) -> (Ticket, CardViewModel) {
        let v = card_fixtures::variants()
            .into_iter()
            .chain(card_fixtures::agent_variants())
            .chain(card_fixtures::flow_variants())
            .find(|v| v.name == name)
            .unwrap_or_else(|| panic!("no fixture {name}"));
        let vm = CardViewModel::from(&v.ticket, &v.extras, NOW);
        (v.ticket, vm)
    }

    /// Everywhere a card can say something: the head flag, the hover's status and details, the situation line,
    /// the origin line, the footer.
    fn places(vm: &CardViewModel) -> String {
        let mut all = vec![vm.hover.status.clone()];
        all.extend(vm.flag.as_ref().map(|f| f.label.clone()));
        all.extend(line(vm).map(str::to_owned));
        all.extend(vm.origin.clone());
        all.extend(foot(vm));
        all.extend(vm.hover.details.clone());
        all.join(" | ")
    }

    /// The head flag, the situation line and the footer of every M21 variant of *Ticket Card v2 · all variants*
    /// (`SPy9r`), in the frame's order.
    #[test]
    fn every_m21_variant_of_the_frame() {
        type Row = (
            &'static str,
            Option<&'static str>,
            Option<&'static str>,
            Option<&'static str>,
        );
        let rows: &[Row] = &[
            ("Backlog · calm", None, Some("on release/2.3"), None),
            ("Ready to start (0066)", None, Some("Ready to start"), None),
            ("Created by Noyan (0068)", None, None, None),
            (
                "Waits for merge (0049)",
                None,
                Some("Waits for SHOP-18, SHOP-19 to merge"),
                None,
            ),
            (
                "Start failed (0018)",
                Some("Start failed"),
                Some("Setup command failed · agent never started"),
                Some("[Retry start]"),
            ),
            (
                "Waiting for a free slot (0016)",
                None,
                Some("Waits for a free agent"),
                None,
            ),
            ("Working", Some("Working"), None, Some("182k 40s")),
            (
                "Working · stale signal (0027)",
                Some("Working"),
                Some("agent last active 6 min ago"),
                Some("64k"),
            ),
            (
                "Working in background (0042)",
                Some("Working"),
                Some("background: test run, 1 helper agent · 6 min"),
                Some("182k"),
            ),
            (
                "Running (Run, 0035) · pinned (0047)",
                Some(":4020"),
                None,
                Some("182k 40s"),
            ),
            (
                "Tokens not reported",
                Some("Working"),
                None,
                Some("not reported 12s"),
            ),
            (
                "Needs you · permission (0042)",
                Some("Needs you"),
                Some("Allow rm -rf .next?"),
                Some("[Answer]"),
            ),
            (
                "Asks you (0037)",
                Some("Asks you"),
                Some("Should dark mode follow the system setting?"),
                Some("[Reply]"),
            ),
            (
                "Idle (0042)",
                Some("Idle"),
                Some("Ended its turn: “Should I also update the tests?”"),
                Some("[Reply]"),
            ),
            (
                "Interrupted (0018)",
                Some("Interrupted"),
                Some("Session lost after reboot"),
                Some("[Resume]"),
            ),
            (
                "Needs you · checker (0063)",
                Some("Checker asks"),
                Some("checker: Allow Bash(pnpm test)?"),
                Some("[Answer]"),
            ),
            (
                "Validation failed 3 times (0063)",
                Some("Failed ×3"),
                Some("Arrow keys do nothing in the list \u{b7} see comment"),
                Some("[Open]"),
            ),
            (
                "Validation ended without a result",
                Some("No result"),
                Some("Check ended without a result"),
                Some("[Retry validation]"),
            ),
            (
                "Parent closed (0033)",
                Some("Parent closed"),
                Some(
                    "SHOP-18 was closed without merging. Can’t be approved until you reopen it or remove the \
                     dependency.",
                ),
                Some("[Open]"),
            ),
            (
                "Validating… (0063)",
                Some("Validating…"),
                Some("round 1 of 3 · 2 min"),
                Some("23k"),
            ),
            (
                "Validation failed · round 2 of 3",
                Some("Working"),
                Some("the list isn't paginated \u{b7} see comment"),
                Some("141k 20s"),
            ),
            (
                "Merge conflict · fixing (0064)",
                Some("Conflict"),
                Some("Merge conflict · fixing · lib/wishlist.ts"),
                Some("77k 10s"),
            ),
            (
                "Keeps conflicting (0064)",
                Some("Conflicts ×3"),
                // FLW-17 (`s03-46`).
                Some("Keeps conflicting with main"),
                Some("[Open]"),
            ),
            (
                "Merging · running the merge check (0120)",
                Some("Merging\u{2026}"),
                Some("Merging \u{b7} running the merge check"),
                Some("[Stop]"),
            ),
            (
                "Merge check failed · fixing (0120)",
                Some("Check failed"),
                Some("Merge check failed \u{b7} fixing"),
                Some("91k 10s"),
            ),
            (
                "Waits for a dependency",
                None,
                Some("Waits for SHOP-42 to merge"),
                None,
            ),
            (
                "Validated · round 2",
                Some("Validated"),
                Some("round 2 · +412 −38 · 9 files"),
                Some("[Review]"),
            ),
            (
                "Validation skipped by you",
                Some("Skipped"),
                Some("+412 −38 · 9 files"),
                Some("[Review]"),
            ),
            (
                "Failed 3 times · moved by you",
                Some("Did not pass"),
                Some("failed 3 times · moved by you"),
                Some("[Review]"),
            ),
            (
                "Approved · PR open (0017)",
                Some("PR #481 open"),
                Some("{pr line}"),
                Some("[Send back with PR comments] [Mark merged]"),
            ),
            ("Merged", None, None, None),
            (
                "Merged automatically (0064)",
                None,
                Some("Merged automatically"),
                None,
            ),
            (
                "Closed · not merged (0033)",
                Some("Closed"),
                Some("closed without merging"),
                Some("[Reopen]"),
            ),
            (
                "Only one tool connected (0086)",
                Some("Working"),
                None,
                Some("182k 40s"),
            ),
            (
                "Needs you + running + 2 dependencies",
                Some("Needs you"),
                Some("Allow rm -rf .next? · also running :4022"),
                Some("[Answer]"),
            ),
        ];
        let fixtures = card_fixtures::variants();
        for (name, flag, situation, footer) in rows {
            let (_, vm) = variant(name);
            assert_eq!(flag_of(&vm), *flag, "{name}: flag");
            // The name is spelled out only in `otaq_core::naming` (d0028).
            let situation = situation.map(|s| s.replace("{pr line}", &pr_not_watched()));
            assert_eq!(line(&vm), situation.as_deref(), "{name}: situation");
            assert_eq!(foot(&vm).as_deref(), *footer, "{name}: footer");
            assert_eq!(vm.avatar, None, "{name}: one tool, no avatar");
        }
        // Every plain fixture is in the table, in the frame's order; the rest are *Interaction states*.
        let plain: Vec<&str> = fixtures
            .iter()
            .filter(|v| v.look == card_fixtures::Look::Plain)
            .map(|v| v.name)
            .collect();
        let named: Vec<&str> = rows.iter().map(|r| r.0).collect();
        assert_eq!(plain, named);
        assert_eq!(fixtures.len(), rows.len() + 5);
    }

    /// The cards of checks and deliveries in any flow (FLW-13…FLW-17), as `s03-44`, `s03-46`, `s03-48` and `s03-54`
    /// word them: the head flag, the situation line and the footer.
    #[test]
    fn every_m33_card_of_the_frames() {
        type Row = (
            &'static str,
            Option<&'static str>,
            Option<&'static str>,
            Option<&'static str>,
        );
        let rows: &[Row] = &[
            (
                "Checking \u{b7} Security",
                Some("Checking"),
                Some("round 1 of 3"),
                Some("Security reviewer \u{b7} opus 18k"),
            ),
            (
                "Security failed \u{b7} back in Dev",
                Some("Working"),
                Some("Security failed \u{b7} round 2 of 3"),
                Some("Rust developer \u{b7} sonnet 141k 20s"),
            ),
            (
                "Security failed \u{d7}3",
                Some("Failed \u{d7}3"),
                Some("Security failed 3 times \u{b7} unescaped SQL in search \u{b7} see comment"),
                Some("[Move on anyway]"),
            ),
            (
                "Your check \u{b7} passed Security",
                Some("Your check"),
                Some("Passed Security \u{b7} round 2"),
                Some("[Approve] [Send back\u{2026}]"),
            ),
            (
                "Your check \u{b7} skipped Security",
                Some("Your check"),
                Some("Skipped Security \u{b7} by you"),
                Some("[Approve] [Send back\u{2026}]"),
            ),
            (
                "Your check \u{b7} skipped by Noyan",
                Some("Your check"),
                Some("Skipped Product spec \u{b7} by Noyan"),
                Some("[Approve] [Send back\u{2026}]"),
            ),
            (
                "Your check \u{b7} moved back",
                Some("Your check"),
                Some("Moved back by you"),
                Some("[Approve] [Send back\u{2026}]"),
            ),
            (
                "Ready to merge \u{b7} passed Review",
                Some("Ready to merge"),
                Some("Passed Review"),
                Some("[Approve & merge into main]"),
            ),
            (
                "Ready to merge \u{b7} moved past Validate",
                Some("Ready to merge"),
                Some("Failed Validate 3 times \u{b7} moved by you \u{b7} merge when ready"),
                Some("[Approve & merge into main]"),
            ),
            (
                "Ready for PR \u{b7} moved past Security",
                Some("Ready for PR"),
                Some("Failed Security 3 times \u{b7} moved by you \u{b7} open the PR when ready"),
                Some("[Approve & open PR]"),
            ),
            (
                "Ready for PR \u{b7} skipped Security",
                Some("Ready for PR"),
                Some("Skipped Security \u{b7} by you \u{b7} open the PR when ready"),
                Some("[Approve & open PR]"),
            ),
            (
                "Ready for PR \u{b7} delivering automatically",
                Some("Ready for PR"),
                Some("Shipper is opening the PR"),
                None,
            ),
            (
                "PR #481 open \u{b7} opened by Shipper",
                Some("PR #481 open"),
                Some("Opened by Shipper \u{b7} 2 h ago"),
                Some("[Send back with PR comments] [Mark merged]"),
            ),
            (
                "Merge conflict \u{b7} fixing in Dev",
                Some("Conflict"),
                Some("Merge conflict \u{b7} fixing"),
                Some("Rust developer \u{b7} sonnet 77k 10s"),
            ),
            (
                "Conflicts \u{d7}3 \u{b7} main",
                Some("Conflicts \u{d7}3"),
                Some("Keeps conflicting with main"),
                Some("[Open]"),
            ),
            (
                "Delivered without all checks",
                None,
                Some("Delivered without all checks"),
                None,
            ),
            (
                "Plan limit \u{b7} Skip this check",
                Some("At limit"),
                Some("Claude Code limit"),
                Some("Claude Code [Skip this check] [Edit flow\u{2026}]"),
            ),
        ];
        let names: Vec<&str> = card_fixtures::flow_variants()
            .iter()
            .map(|v| v.name)
            .collect();
        assert_eq!(names, rows.iter().map(|r| r.0).collect::<Vec<_>>());
        for (name, flag, situation, footer) in rows {
            let (_, vm) = variant(name);
            assert_eq!(flag_of(&vm), *flag, "{name}: flag");
            assert_eq!(line(&vm), *situation, "{name}: situation");
            assert_eq!(foot(&vm).as_deref(), *footer, "{name}: footer");
        }
    }

    /// Skip this check only on a check the flow marks skippable: the held card on a check that isn't offers Edit
    /// flow… (it waits for its tool). A check out of rounds offers Move on anyway either way.
    #[test]
    fn no_skip_on_a_check_not_marked_skippable() {
        for (name, footer) in [
            (
                "Plan limit \u{b7} Skip this check",
                "Claude Code [Edit flow\u{2026}]",
            ),
            ("Security failed \u{d7}3", "[Move on anyway]"),
        ] {
            let mut v = card_fixtures::flow_variants()
                .into_iter()
                .find(|v| v.name == name)
                .unwrap();
            assert!(
                v.extras.skippable_check,
                "{name}: the frame's flow marks it skippable"
            );
            v.extras.skippable_check = false;
            let vm = CardViewModel::from(&v.ticket, &v.extras, NOW);
            assert_eq!(foot(&vm).as_deref(), Some(footer), "{name}");
        }
    }

    /// The frames' colours for the M33 cards (`s03-44`, `s03-46`, `s03-48`): a green edge for a pass, amber for a skip,
    /// a move by you, a conflict being fixed and a delivery without checks; turquoise for the stops that need you.
    #[test]
    fn the_m33_cards_colours() {
        let look = |name| {
            let (_, vm) = variant(name);
            let s = vm.situation.expect("a line");
            (
                vm.flag.map(|f| f.palette),
                s.edge,
                s.text_tone,
                vm.outline,
                vm.faded,
            )
        };
        use Palette as P;
        assert_eq!(
            look("Checking \u{b7} Security"),
            (
                Some(P::Working),
                Tone::Muted,
                Tone::Secondary,
                Outline::Normal,
                None
            )
        );
        assert_eq!(
            look("Security failed \u{d7}3"),
            (
                Some(P::Attn),
                Tone::Attention,
                Tone::Secondary,
                Outline::Attention,
                None
            )
        );
        assert_eq!(
            look("Your check \u{b7} passed Security"),
            (
                Some(P::Review),
                Tone::Passed,
                Tone::Secondary,
                Outline::Normal,
                None
            )
        );
        for name in [
            "Your check \u{b7} skipped Security",
            "Your check \u{b7} moved back",
        ] {
            assert_eq!(
                look(name),
                (
                    Some(P::Review),
                    Tone::Paused,
                    Tone::Secondary,
                    Outline::Normal,
                    None
                ),
                "{name}"
            );
        }
        assert_eq!(
            look("Ready for PR \u{b7} moved past Security"),
            (
                Some(P::Review),
                Tone::Paused,
                Tone::Secondary,
                Outline::Normal,
                None
            )
        );
        assert_eq!(
            look("PR #481 open \u{b7} opened by Shipper").0,
            Some(P::Review)
        );
        assert_eq!(
            look("Merge conflict \u{b7} fixing in Dev"),
            (
                Some(P::Paused),
                Tone::Paused,
                Tone::Secondary,
                Outline::Normal,
                None
            )
        );
        assert_eq!(
            look("Conflicts \u{d7}3 \u{b7} main"),
            (
                Some(P::Attn),
                Tone::Attention,
                Tone::Secondary,
                Outline::Attention,
                None
            )
        );
        assert_eq!(
            look("Delivered without all checks"),
            (None, Tone::Paused, Tone::Secondary, Outline::Normal, None),
            "amber, not faded"
        );
        // Send back with PR comments over Mark merged, Skip this check over Edit flow…; Pass · Fail side by side.
        let stacked = |name| variant(name).1.footer.expect("a footer").stacked;
        assert!(stacked("PR #481 open \u{b7} opened by Shipper"));
        assert!(stacked("Plan limit \u{b7} Skip this check"));
        assert!(!stacked("Your check \u{b7} passed Security"));
    }

    /// The colours and the mono line of the frame: the edge is the winning state's, the text coloured only for red,
    /// amber and violet lines; mono only for a lone command.
    #[test]
    fn the_situation_lines_edge_and_mono() {
        let look = |name| {
            let (_, vm) = variant(name);
            let s = vm.situation.unwrap();
            (s.edge, s.text_tone, s.mono)
        };
        assert_eq!(
            look("Needs you · permission (0042)"),
            (Tone::Attention, Tone::Secondary, true)
        );
        assert_eq!(
            look("Needs you · checker (0063)"),
            (Tone::Attention, Tone::Secondary, true)
        );
        assert_eq!(
            look("Needs you + running + 2 dependencies"),
            (Tone::Attention, Tone::Secondary, false),
            "a joined line is never mono"
        );
        assert_eq!(
            look("Start failed (0018)"),
            (Tone::Error, Tone::Error, false)
        );
        assert_eq!(
            look("Failed 3 times · moved by you"),
            (Tone::Error, Tone::Error, false)
        );
        assert_eq!(
            look("Working · stale signal (0027)"),
            (Tone::Warning, Tone::Warning, false),
            "amber: not you, but soon"
        );
        assert_eq!(
            look("Waits for merge (0049)"),
            (Tone::Muted, Tone::Secondary, false)
        );
        assert_eq!(
            look("Asks you (0037)"),
            (Tone::Attention, Tone::Secondary, false)
        );
    }

    /// The head flag's colours: turquoise only for the needs-you family (d0077), Limit neutral, the frame's
    /// colours for the rest.
    #[test]
    fn turquoise_stays_the_needs_you_familys() {
        for v in card_fixtures::variants() {
            let vm = CardViewModel::from(&v.ticket, &v.extras, NOW);
            if let Some(f) = &vm.flag {
                assert_eq!(
                    f.palette == Palette::Attn,
                    f.rank == Rank::NeedsYou || v.ticket.status.is_needs_you_family(),
                    "{}",
                    v.name
                );
            }
            if vm
                .situation
                .as_ref()
                .is_some_and(|s| s.edge == Tone::Attention)
            {
                assert!(v.ticket.status.is_needs_you_family(), "{}", v.name);
            }
        }
        let limit = card(&ticket(
            "SHOP-19",
            "Price table",
            Status::WaitingForLimitReset,
        ));
        let f = limit.flag.unwrap();
        assert_eq!((f.label.as_str(), f.palette), ("At limit", Palette::Queued));
        assert_eq!(f.rank, Rank::Limit);
        let palette = |name| variant(name).1.flag.unwrap().palette;
        assert_eq!(palette("Validating… (0063)"), Palette::Queued);
        assert_eq!(palette("Merge conflict · fixing (0064)"), Palette::Working);
        assert_eq!(palette("Validated · round 2"), Palette::Approved);
        assert_eq!(palette("Failed 3 times · moved by you"), Palette::Error);
        assert_eq!(
            palette("Running (Run, 0035) · pinned (0047)"),
            Palette::Approved
        );
        assert_eq!(
            palette("Interrupted (0018)"),
            Palette::Error,
            "red, not turquoise"
        );
    }

    /// Every short flag in its place in the flag order (*Flag order* `Uuk99`), and ≤ 12 characters.
    #[test]
    fn every_short_flag_in_the_flag_order() {
        use otaq_core::domain::AutoMergeStop;
        let of = |t: Ticket, x: CardExtras| {
            let f = CardViewModel::from(&t, &x, NOW).flag.expect("a flag");
            (f.label, f.rank)
        };
        let st = |s| of(ticket("SHOP-1", "x", s), main_project());
        let stop = |stop| {
            let mut t = ticket("SHOP-1", "x", Status::DeliveryStopped);
            t.auto_merge_stop = Some(stop);
            t.auto_merge_conflicts = 3;
            of(t, main_project())
        };
        let mut failed = ticket("SHOP-1", "x", Status::CheckFailed);
        failed.validation_round = 3;
        let mut conflicts = ticket("SHOP-1", "x", Status::WaitingForYou);
        conflicts.flags.conflicts_with = Some("main".into());
        let mut port = ticket("SHOP-1", "x", Status::Working);
        port.flags.run_apps = crate::view_models::card_fixtures::running(4020, None);
        let mut pr = ticket("SHOP-1", "x", Status::PrOpen);
        pr.flags.pr_number = Some(481);
        let review = |entry| {
            let mut t = ticket("SHOP-1", "x", Status::WaitingForYou);
            t.flags.review_entry = Some(otaq_core::domain::ReviewEntryFlag { entry, round: 3 });
            of(t, main_project())
        };
        use otaq_core::domain::ReviewEntry as E;
        let flags = [
            st(Status::CheckerNeedsYou),
            st(Status::NeedsYou),
            st(Status::AsksYou),
            st(Status::Idle),
            st(Status::Interrupted),
            st(Status::ResumeFailed),
            st(Status::StartInterrupted),
            st(Status::ParentClosed),
            stop(AutoMergeStop::KeepsConflicting),
            stop(AutoMergeStop::BaseDiverged),
            stop(AutoMergeStop::CheckoutDirty),
            of(failed, main_project()),
            st(Status::CheckNoResult),
            st(Status::WaitingForLimitReset),
            of(
                ticket("SHOP-1", "x", Status::Held),
                CardExtras {
                    held_by_limit: true,
                    ..main_project()
                },
            ),
            st(Status::Checking),
            st(Status::MergeConflictFixing),
            of(conflicts, main_project()),
            review(E::Validated),
            review(E::Skipped),
            review(E::FailedMoved),
            of(pr, main_project()),
            st(Status::ClosedNotMerged),
            of(port, main_project()),
            st(Status::Working),
            st(Status::WorkingInBackground),
        ];
        let labels: Vec<&str> = flags.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Checker asks",
                "Needs you",
                "Asks you",
                "Idle",
                "Interrupted",
                "Resume fail",
                "Start failed",
                "Parent closed",
                "Conflicts ×3",
                "Diverged",
                "Dirty repo",
                "Failed ×3",
                "No result",
                "At limit",
                "At limit",
                "Validating…",
                "Conflict",
                "Conflict",
                "Validated",
                "Skipped",
                "Did not pass",
                "PR #481 open",
                "Closed",
                ":4020",
                "Working",
                "Working",
            ]
        );
        let ranks: Vec<Rank> = flags.iter().map(|(_, r)| *r).collect();
        assert!(ranks.is_sorted(), "{ranks:?}");
        for (label, _) in &flags {
            let n = label.chars().count();
            assert!(
                n <= FLAG_MAX_CHARS || label == PARENT_CLOSED || label == VALIDATOR_ASKS,
                "{label}: {n} characters"
            );
        }
    }

    /// Each pair of neighbours in the flag order: on one card, the higher takes the head and the lower joins the
    /// situation line.
    #[test]
    fn the_flag_order_neighbour_by_neighbour() {
        // Needs you over a stop, through the head's own rule (two statuses never meet on one card).
        let part = |rank, label: &str, lost: &str| {
            Part::flag(
                HeadFlag::new(rank, label, label, Legend::NeedsYou),
                None,
                Tone::Muted,
            )
            .lost(lost)
        };
        let order = [
            Rank::NeedsYou,
            Rank::Stopped,
            Rank::Limit,
            Rank::Busy,
            Rank::Outcome,
            Rank::Running,
            Rank::Working,
        ];
        for pair in order.windows(2) {
            let (high, low) = (pair[0], pair[1]);
            // The lower one comes first on the card: the order decides, not the insertion.
            let (flag, situation) =
                arrange(vec![part(low, "low", "lost low"), part(high, "high", "")]);
            assert_eq!(flag.unwrap().rank, high, "{high:?} over {low:?}");
            assert_eq!(situation.unwrap().text, "lost low", "{high:?} over {low:?}");
        }

        // On real cards: a stop over Conflicts with main (Busy).
        let mut t = ticket("SHOP-25", "Upgrade", Status::Interrupted);
        t.flags.conflicts_with = Some("main".into());
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("Interrupted"));
        assert_eq!(
            line(&vm),
            Some("Session lost after reboot · conflicts with main")
        );
        // Limit over Conflict.
        let mut t = ticket("SHOP-19", "Price table", Status::WaitingForLimitReset);
        t.flags.conflicts_with = Some("main".into());
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("At limit"));
        assert_eq!(line(&vm), Some("conflicts with main"));
        // Conflict over the review outcome.
        let (mut t, _) = variant("Validated · round 2");
        t.flags.conflicts_with = Some("main".into());
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("Conflict"));
        assert_eq!(
            line(&vm),
            Some("Conflicts with main · found after the last merge · Validated · round 2")
        );
        // The outcome over the running port.
        let (mut t, _) = variant("Approved · PR open (0017)");
        t.flags.run_apps = crate::view_models::card_fixtures::running(4020, None);
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("PR #481 open"));
        assert_eq!(
            line(&vm),
            Some(format!("{} · also running :4020", pr_not_watched()).as_str())
        );
        // The port over Working.
        let (_, vm) = variant("Running (Run, 0035) · pinned (0047)");
        assert_eq!(flag_of(&vm), Some(":4020"));
        assert_eq!(vm.hover.status, "Serving :4020");
        // A Run an agent started says so (agents run the app); the chip stays short.
        let (mut t, _) = variant("Running (Run, 0035) · pinned (0047)");
        t.flags.run_apps = crate::view_models::card_fixtures::running(4020, Some("Dev"));
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some(":4020"));
        assert_eq!(vm.hover.status, "Serving :4020 · started by Dev");
        let (mut t, _) = variant("Approved · PR open (0017)");
        t.flags.run_apps = crate::view_models::card_fixtures::running(4020, Some("Dev"));
        assert_eq!(
            line(&card(&t)),
            Some(format!("{} · also running :4020 · started by Dev", pr_not_watched()).as_str())
        );
        // Needs you over the port (the frame's combined card).
        let (_, vm) = variant("Needs you + running + 2 dependencies");
        assert_eq!(flag_of(&vm), Some("Needs you"));
    }

    /// Flags that lose the head join the situation line in the flag order, after the winner's words and before
    /// the quiet facts.
    #[test]
    fn losers_join_the_line_in_order() {
        let mut t = ticket("SHOP-22", "Fix flaky login redirect", Status::NeedsYou);
        t.depends_on = vec!["SHOP-17".parse().unwrap()];
        t.flags.run_apps = crate::view_models::card_fixtures::running(4024, None);
        t.flags.conflicts_with = Some("main".into());
        t.flags.messages_waiting = 2;
        let x = CardExtras {
            question: Some("Allow rm -rf .next?".into()),
            ..main_project()
        };
        let vm = CardViewModel::from(&t, &x, NOW);
        assert_eq!(flag_of(&vm), Some("Needs you"));
        assert_eq!(
            line(&vm),
            Some(
                "Allow rm -rf .next? · conflicts with main · also running :4024 · 2 messages waiting"
            )
        );
        // Synthetic: whatever order the card collects them in.
        let part = |rank, lost: &str| {
            Part::flag(
                HeadFlag::new(rank, "f", "f", Legend::AgentWorking),
                None,
                Tone::Muted,
            )
            .lost(lost)
        };
        let (_, s) = arrange(vec![
            Part::quiet("quiet", Tone::Muted),
            part(Rank::Working, "working"),
            part(Rank::Running, "running"),
            part(Rank::Busy, "busy"),
            part(Rank::NeedsYou, "winner"),
        ]);
        assert_eq!(s.unwrap().text, "busy · running · working · quiet");
    }

    /// The avatar follows whoever has the turn: the validator while it validates or asks, the check's while an ended
    /// check holds the ticket (C3c), else the developer.
    #[test]
    fn the_avatar_follows_the_turn() {
        let x = CardExtras {
            developer: Some(ToolAvatarView::of(AvatarTool::ClaudeCode, None)),
            validator: Some(ToolAvatarView::of(AvatarTool::Codex, Some("gpt-5.4"))),
            ..main_project()
        };
        let shown = |status| {
            CardViewModel::build(&ticket("SHOP-29", "Coupon field", status), &x, NOW, true)
                .avatar
                .map(|a| a.letters)
        };
        assert_eq!(shown(Status::Checking).as_deref(), Some("CX"));
        assert_eq!(shown(Status::CheckerNeedsYou).as_deref(), Some("CX"));
        assert_eq!(shown(Status::CheckFailed).as_deref(), Some("CX"));
        assert_eq!(shown(Status::CheckNoResult).as_deref(), Some("CX"));
        for status in [Status::Working, Status::NeedsYou, Status::WaitingForYou] {
            assert_eq!(shown(status).as_deref(), Some("CC"), "{status}");
        }
        // Hidden while one tool is connected.
        let hidden = CardViewModel::from(
            &ticket("SHOP-29", "Coupon field", Status::Checking),
            &x,
            NOW,
        );
        assert_eq!(hidden.avatar, None);
        // Nobody has a session yet: no avatar.
        let none = CardViewModel::build(
            &ticket("SHOP-29", "Coupon field", Status::Backlog),
            &main_project(),
            NOW,
            true,
        );
        assert_eq!(none.avatar, None);
    }

    /// The footer only when it has something to say: an agent runs, or there is one action.
    #[test]
    fn the_footer_only_when_it_has_something_to_say() {
        for status in [
            Status::Backlog,
            Status::Queued,
            Status::WaitingForSlot,
            Status::Parked,
            Status::Merged,
            Status::WaitingForLimitReset,
        ] {
            let mut t = ticket("SHOP-19", "Price table", status);
            t.flags.tokens = Some(10_000);
            assert_eq!(card(&t).footer, None, "{status}");
            assert!(
                card(&t).hover.details.contains(&"Tokens: 10k".to_owned()),
                "{status}"
            );
        }
        // A waiting agent: its action, no tokens.
        let (_, vm) = variant("Needs you · permission (0042)");
        let footer = vm.footer.unwrap();
        assert_eq!((footer.tokens, footer.signal), (None, None));
        let answer = footer.action.unwrap();
        assert_eq!(answer.kind, CardActionKind::Open);
        // Answer, Reply and Open are the frame's filled button; Mark merged is the outlined one (T-0323).
        assert!(answer.primary);
        let (_, pr) = variant("Approved · PR open (0017)");
        assert!(!pr.footer.unwrap().action.unwrap().primary);
        // A running agent: tokens and the last signal, amber after 3 min, gone to the line once quiet.
        let mut t = ticket("BILL-4", "Invoice PDF export", Status::Working);
        t.flags.tokens = Some(205_000);
        t.flags.last_signal_at = Some(NOW);
        let at = |ms| foot(&CardViewModel::from(&t, &main_project(), NOW + ms));
        assert_eq!(at(40_000).as_deref(), Some("205k 40s"));
        assert_eq!(at(4 * 60_000).as_deref(), Some("205k 4m!"));
        assert_eq!(
            at(5 * 60_000).as_deref(),
            Some("205k 5m!"),
            "exactly 5 min isn't stale yet"
        );
        assert_eq!(at(6 * 60_000).as_deref(), Some("205k"));
        assert_eq!(
            line(&CardViewModel::from(&t, &main_project(), NOW + 6 * 60_000)),
            Some("agent last active 6 min ago")
        );
        // Tokens Otaq can't read: "not reported", with why on hover; never a made-up number (d0086).
        let (_, vm) = variant("Tokens not reported");
        let tokens = vm.footer.unwrap().tokens.unwrap();
        assert_eq!(tokens.text, TOKENS_NOT_REPORTED);
        assert_eq!(tokens.tooltip.as_deref(), Some(TOKENS_UNKNOWN));
        // A message waiting on a working card: Deliver now next to the tokens.
        let mut t = ticket("SHOP-19", "Price table", Status::Working);
        t.flags.messages_waiting = 1;
        t.flags.tokens = Some(1_000);
        let vm = card(&t);
        assert_eq!(foot(&vm).as_deref(), Some("1k [Deliver now]"));
        assert_eq!(line(&vm), Some("1 message waiting"));
    }

    /// The origin line of an agent-made card (d0068), in Backlog only, as before.
    #[test]
    fn the_origin_line() {
        let (mut t, vm) = variant("Created by Noyan (0068)");
        assert_eq!(
            vm.origin.as_deref(),
            Some("Created by Noyan \u{b7} Checkout slowness")
        );
        assert_eq!(
            card(&t).origin.as_deref(),
            Some("Created by Noyan"),
            "an agent that isn't listed any more"
        );
        t.created_by = Actor::Agent("SHOP-42".parse().unwrap());
        assert_eq!(card(&t).origin.as_deref(), Some("Created by SHOP-42"));
        t.status = Status::Working;
        t.place = otaq_core::domain::Place::stage_of("dev");
        assert_eq!(card(&t).origin, None);
        t.created_by = Actor::User("me".into());
        t.status = Status::Backlog;
        t.place = otaq_core::domain::Place::Backlog;
        assert_eq!(card(&t).origin, None);
    }

    /// SDD §7.2 is unchanged: every state and every flag keeps a place on the card (head, situation line, footer or
    /// hover), so no state silently loses its signal.
    #[test]
    fn no_state_of_7_2_without_a_place() {
        for status in Status::ALL {
            let vm = card(&ticket("SHOP-1", "x", *status));
            let want = match &vm.flag {
                Some(f) => f.full.clone(),
                None => status::pill(*status).1.to_owned(),
            };
            assert_eq!(vm.hover.status, want, "{status}");
            assert!(!want.is_empty(), "{status}");
        }
        use otaq_core::domain::{ReviewEntry as E, ReviewEntryFlag};
        type Setup = fn(&mut Ticket, &mut CardExtras);
        let cases: &[(&str, Status, Setup, &str)] = &[
            ("parked", Status::Parked, |_, _| {}, "Parked · has work"),
            (
                "ready to start",
                Status::Backlog,
                |t, _| t.flags.ready_to_start = true,
                "Ready to start",
            ),
            (
                "waits",
                Status::Queued,
                |_, x| x.waits_for = Some("waits for SHOP-18 to merge".into()),
                "Waits for SHOP-18",
            ),
            (
                "slot",
                Status::WaitingForSlot,
                |_, _| {},
                "Waits for a free agent",
            ),
            (
                "held",
                Status::Held,
                |_, x| x.held_reason = Some("diverged".into()),
                "diverged",
            ),
            (
                "held by limit",
                Status::Held,
                |_, x| x.held_by_limit = true,
                "At limit",
            ),
            (
                "parent closed",
                Status::ParentClosed,
                |_, _| {},
                "Parent closed",
            ),
            (
                "start interrupted",
                Status::StartInterrupted,
                |_, _| {},
                "Start failed",
            ),
            ("working", Status::Working, |_, _| {}, "Working"),
            (
                "background",
                Status::WorkingInBackground,
                |_, _| {},
                "Working in background",
            ),
            ("asks you", Status::AsksYou, |_, _| {}, "Asks you"),
            ("needs you", Status::NeedsYou, |_, _| {}, "Needs you"),
            ("idle", Status::Idle, |_, _| {}, "Idle"),
            (
                "limit",
                Status::WaitingForLimitReset,
                |_, _| {},
                "Waiting for limit reset",
            ),
            ("interrupted", Status::Interrupted, |_, _| {}, "Interrupted"),
            (
                "resume failed",
                Status::ResumeFailed,
                |_, _| {},
                "Resume failed",
            ),
            ("validating", Status::Checking, |_, _| {}, "Validating…"),
            (
                "round",
                Status::Working,
                |t, _| t.flags.validation_round = Some(ValidationRound { round: 1, of: 3 }),
                "round 1 of 3",
            ),
            (
                "validator",
                Status::CheckerNeedsYou,
                |_, _| {},
                "Needs you · checker",
            ),
            (
                "failed",
                Status::CheckFailed,
                |t, _| t.validation_round = 3,
                "Check failed 3 times",
            ),
            (
                "no result",
                Status::CheckNoResult,
                |_, _| {},
                "without a result",
            ),
            (
                "fixing",
                Status::MergeConflictFixing,
                |_, _| {},
                "Merge conflict · fixing",
            ),
            (
                "keeps",
                Status::DeliveryStopped,
                |t, _| t.auto_merge_stop = Some(otaq_core::domain::AutoMergeStop::KeepsConflicting),
                "Keeps conflicting",
            ),
            (
                "diverged",
                Status::DeliveryStopped,
                |t, _| t.auto_merge_stop = Some(otaq_core::domain::AutoMergeStop::BaseDiverged),
                "Base diverged",
            ),
            (
                "dirty",
                Status::DeliveryStopped,
                |t, _| t.auto_merge_stop = Some(otaq_core::domain::AutoMergeStop::CheckoutDirty),
                "Checkout dirty",
            ),
            ("review", Status::WaitingForYou, |_, _| {}, "Ready for you"),
            (
                "pr open",
                Status::PrOpen,
                |t, _| t.flags.pr_number = Some(481),
                "PR #481",
            ),
            ("merged", Status::Merged, |_, _| {}, "Merged"),
            (
                "merged automatically",
                Status::Merged,
                |t, _| t.flags.merged_automatically = true,
                "Merged automatically",
            ),
            (
                "closed",
                Status::ClosedNotMerged,
                |_, _| {},
                "Closed · not merged",
            ),
            // The flags.
            (
                "priority",
                Status::Backlog,
                |t, _| t.priority = Priority::High,
                "",
            ),
            (
                "validated",
                Status::WaitingForYou,
                |t, _| {
                    t.flags.review_entry = Some(ReviewEntryFlag {
                        entry: E::Validated,
                        round: 2,
                    })
                },
                "Validated · round 2",
            ),
            (
                "skipped",
                Status::WaitingForYou,
                |t, _| {
                    t.flags.review_entry = Some(ReviewEntryFlag {
                        entry: E::Skipped,
                        round: 1,
                    })
                },
                "Validation skipped by you",
            ),
            (
                "submitted",
                Status::WaitingForYou,
                |t, _| {
                    t.flags.review_entry = Some(ReviewEntryFlag {
                        entry: E::SubmittedByUser,
                        round: 0,
                    })
                },
                "Submitted by you",
            ),
            (
                "failed moved",
                Status::WaitingForYou,
                |t, _| {
                    t.flags.review_entry = Some(ReviewEntryFlag {
                        entry: E::FailedMoved,
                        round: 3,
                    })
                },
                "Did not pass",
            ),
            (
                "entry after review",
                Status::Merged,
                |t, _| {
                    t.flags.review_entry = Some(ReviewEntryFlag {
                        entry: E::Validated,
                        round: 2,
                    })
                },
                "Validated · round 2",
            ),
            (
                "sent back",
                Status::Working,
                |t, _| {
                    t.flags.sent_back = Some(otaq_core::domain::SentBack {
                        comments: 3,
                        round: 2,
                        decisions: 0,
                    })
                },
                "Sent back · 3 comments",
            ),
            (
                "conflicts",
                Status::WaitingForYou,
                |t, _| t.flags.conflicts_with = Some("main".into()),
                "Conflicts with main",
            ),
            (
                "changed",
                Status::PrOpen,
                |t, _| t.flags.changed_since_review = true,
                "Changed since you reviewed it",
            ),
            (
                "messages",
                Status::Working,
                |t, _| t.flags.messages_waiting = 1,
                "1 message waiting",
            ),
            (
                "run",
                Status::WaitingForYou,
                |t, _| t.flags.run_apps = crate::view_models::card_fixtures::running(4020, None),
                "Serving :4020",
            ),
            (
                "answering",
                Status::Merged,
                |t, _| t.flags.answering = Some("SHOP-42".parse().unwrap()),
                "answering SHOP-42",
            ),
            (
                "asked",
                Status::Working,
                |t, _| t.flags.asked = Some("SHOP-41".parse().unwrap()),
                "asked SHOP-41 · waiting",
            ),
            (
                "last signal (running)",
                Status::Working,
                |t, _| t.flags.last_signal_at = Some(NOW - 40_000),
                "40s",
            ),
            (
                // The same time as Running's row: how long it has been at it, not since its last signal.
                "time at it (running)",
                Status::Working,
                |t, _| {
                    t.status_since = Some(NOW - 12_000);
                    t.flags.last_signal_at = Some(NOW - 2_000);
                },
                "12s",
            ),
            (
                "last signal (waiting)",
                Status::AsksYou,
                |t, _| t.flags.last_signal_at = Some(NOW - 40_000),
                "Last signal: 40s ago",
            ),
            (
                "tokens (running)",
                Status::Working,
                |t, _| t.flags.tokens = Some(182_000),
                "182k",
            ),
            (
                "tokens (stopped)",
                Status::Interrupted,
                |t, _| t.flags.tokens = Some(182_000),
                "Tokens: 182k",
            ),
            (
                "pr provider",
                Status::PrOpen,
                |t, x| {
                    t.flags.pr_number = Some(1);
                    x.pr_provider = Some("GitHub".into())
                },
                "GitHub",
            ),
            (
                "in terminal",
                Status::Idle,
                |t, _| t.flags.your_turn = true,
                "in terminal · no alert",
            ),
            (
                "parked branch",
                Status::Parked,
                |_, x| x.branch = Some(otaq_core::naming::branch("SHOP-25")),
                "Branch ",
            ),
            (
                "decisions",
                Status::WaitingForYou,
                |t, _| t.flags.open_decisions = 1,
                "1 decision",
            ),
        ];
        for (what, status, setup, want) in cases {
            let mut t = ticket("SHOP-1", "x", *status);
            let mut x = main_project();
            setup(&mut t, &mut x);
            let vm = CardViewModel::from(&t, &x, NOW);
            assert!(places(&vm).contains(want), "{what}: {:?}", places(&vm));
            if *what == "priority" {
                assert_eq!(vm.priority, Some(Priority::High));
            }
        }
        // Pinned is not a flag: the pin icon after the key (d0047).
        let mut t = ticket("SHOP-19", "Price table", Status::Idle);
        t.flags.pinned_at = Some(1);
        let vm = card(&t);
        assert!(vm.pinned);
        assert_eq!(flag_of(&vm), Some("Idle"));
    }

    fn live(key: &str, status: Status, text: Option<&str>, since_min: i64) -> Ticket {
        let mut t = ticket(key, "Price table", status);
        t.flags.last_signal_at = Some(NOW - 40_000);
        t.signal = Some(otaq_core::board::tickets::AgentSignal {
            text: text.map(Into::into),
            since: Some(NOW - since_min * 60_000),
            wakeup_at: None,
        });
        t
    }

    fn from_signal(t: &Ticket, now: i64) -> CardViewModel {
        CardViewModel::from(t, &main_project().with_signal(t, now), now)
    }

    /// A session that ended on its tool's error: the status line names why, in red with the red edge (it broke and
    /// waits), and the card opens the sheet rather than offering an answer; a plain Idle stays turquoise.
    #[test]
    fn a_tool_error_says_why_the_agent_stopped() {
        let text = otaq_core::signals::tool_error_text(
            "authentication_failed",
            Some("Login expired \u{b7} Please run /login"),
        );
        let vm = from_signal(&live("SHOP-1", Status::Idle, Some(&text), 0), NOW);
        let line = vm.one_line.line.as_ref().unwrap();
        assert_eq!(line.text, "Stopped \u{b7} login expired");
        assert_eq!(line.tone, Tone::Error);
        assert_eq!(line.dot, Palette::Error);
        assert_eq!(vm.one_line.edge, Some(Tone::Error));
        assert_eq!(vm.one_line.action.as_ref().unwrap().label, "Open");

        let text = otaq_core::signals::tool_error_text("server_error", Some("API Error: 500"));
        let vm = from_signal(&live("SHOP-1", Status::Idle, Some(&text), 0), NOW);
        assert_eq!(
            vm.one_line.line.as_ref().unwrap().text,
            "Stopped \u{b7} API Error: 500"
        );

        let vm = from_signal(&live("SHOP-1", Status::Idle, Some("All done."), 0), NOW);
        assert_eq!(vm.one_line.line.as_ref().unwrap().text, "Idle");
        assert_eq!(vm.one_line.edge, Some(Tone::Attention));
        assert_eq!(vm.one_line.action.as_ref().unwrap().label, "Answer");
    }

    /// A permission prompt for a command that writes a whole file (`@' … '@ | Set-Content`) shows the command's
    /// first line on the card, cut with "…", for the agent and for the checker.
    #[test]
    fn a_long_commands_prompt_shows_its_first_line() {
        let body = "Update the docs for the ticket. ".repeat(60);
        let command = format!(
            "Run command: @'\n---\nname: update-docs\n---\n\n{body}\n'@ | Set-Content -LiteralPath SKILL.md"
        );
        for status in [Status::NeedsYou, Status::CheckerNeedsYou] {
            let vm = from_signal(&live("SHOP-1", status, Some(&command), 0), NOW);
            let line = &vm.one_line.line.as_ref().unwrap().text;
            assert!(
                !line.contains('\n') && !line.contains("update-docs"),
                "{line}"
            );
            assert!(line.ends_with("@' \u{2026}"), "{line}");
        }
        let helper = format!("{HELPER_PROMPT_PREFIX}{command}");
        let x =
            main_project().with_signal(&live("SHOP-1", Status::NeedsYou, Some(&helper), 0), NOW);
        assert_eq!(x.question.as_deref(), Some("Run command: @' \u{2026}"));
    }

    /// T-0075: the live signal states map to the card.
    #[test]
    fn signals_map_to_card_content() {
        let vm = from_signal(
            &live(
                "SHOP-22",
                Status::NeedsYou,
                Some("Allow `rm -rf .next`?"),
                0,
            ),
            NOW,
        );
        assert_eq!(vm.outline, Outline::Attention);
        assert_eq!(flag_of(&vm), Some("Needs you"));
        let s = vm.situation.unwrap();
        assert_eq!((s.text.as_str(), s.mono), ("Allow `rm -rf .next`?", true));

        let vm = from_signal(
            &live(
                "SHOP-19",
                Status::NeedsYou,
                Some("helper agent asks: Allow pnpm test --update-snapshots?"),
                0,
            ),
            NOW,
        );
        assert_eq!(
            line(&vm),
            Some("helper agent asks: Allow pnpm test --update-snapshots?")
        );
        assert!(!vm.situation.unwrap().mono);
        assert_eq!(vm.hover.status, "Needs you · helper agent");

        let t = live(
            "SHOP-19",
            Status::WorkingInBackground,
            Some("background: test run, 1 helper agent"),
            6,
        );
        let vm = from_signal(&t, NOW);
        assert_eq!(vm.outline, Outline::Normal);
        assert_eq!(
            line(&vm),
            Some("background: test run, 1 helper agent · 6 min")
        );
        assert!(
            line(&from_signal(&t, NOW + 60_000))
                .unwrap()
                .ends_with("· 7 min")
        );

        // F10: a failed turn's Idle shows the tool's message instead of a last line; a waiting message stays on
        // the card.
        let text = otaq_core::signals::tool_error_text("provider.auth", Some("Invalid API key"));
        let mut t = live("SHOP-19", Status::Idle, Some(&text), 0);
        t.flags.messages_waiting = 1;
        let vm = from_signal(&t, NOW);
        assert_eq!(vm.outline, Outline::Attention);
        assert_eq!(flag_of(&vm), Some("Idle"));
        assert_eq!(vm.hover.status, "Idle · stopped on an error");
        let s = vm.situation.as_ref().unwrap();
        assert_eq!(
            s.text,
            "Stopped on an error: Invalid API key \u{b7} 1 message waiting"
        );
        assert_eq!(s.edge, Tone::Attention);
        let vm = from_signal(&live("SHOP-19", Status::Idle, Some("All done."), 0), NOW);
        assert_eq!(line(&vm), Some("Ended its turn: \u{201c}All done.\u{201d}"));

        let mut t = live("SHOP-19", Status::WorkingInBackground, None, 0);
        let at = otaq_core::signals::background::next_fire("10 16 * * *", NOW).unwrap();
        t.signal.as_mut().unwrap().wakeup_at = Some(at);
        assert_eq!(line(&from_signal(&t, NOW)), Some("wakes up at 4:10pm"));
        assert!(super::ticks(&t));
        assert!(!super::ticks(&ticket("SHOP-17", "x", Status::Merged)));
    }

    #[test]
    fn held_and_parked_and_queued_lines() {
        let held = ticket("SHOP-30", "Coupons", Status::Held);
        let x = CardExtras {
            held_reason: Some("Claude Code limit reached".into()),
            held_by_limit: true,
            ..main_project()
        };
        let vm = CardViewModel::from(&held, &x, NOW);
        assert_eq!(flag_of(&vm), Some("At limit"));
        assert_eq!(line(&vm), Some("Claude Code limit reached"));
        assert_eq!(vm.footer, None, "no Retry: it starts by itself");
        let x = CardExtras {
            held_reason: Some("develop and origin/develop have diverged.".into()),
            ..main_project()
        };
        let vm = CardViewModel::from(&held, &x, NOW);
        assert_eq!(flag_of(&vm), None);
        assert_eq!(vm.situation.as_ref().unwrap().edge, Tone::Warning);
        assert_eq!(
            vm.footer.unwrap().action.unwrap().kind,
            CardActionKind::Retry
        );

        let vm = card(&ticket("SHOP-25", "Upgrade", Status::Parked));
        assert_eq!((flag_of(&vm), line(&vm)), (None, Some(PARKED)));
        assert_eq!(vm.hover.status, "Parked · has work");
        let mut back = ticket("SHOP-25", "Upgrade", Status::Queued);
        back.flags.resuming_conversation = true;
        assert_eq!(line(&card(&back)), Some("Resuming conversation…"));
        let starting = CardViewModel::from(
            &ticket("SHOP-34", "Zoom", Status::Queued),
            &CardExtras {
                starting: true,
                ..main_project()
            },
            NOW,
        );
        assert_eq!(line(&starting), Some("Starting…"));
    }

    #[test]
    fn a_question_with_options_lists_them_on_the_card() {
        let mut t = ticket("SHOP-21", "Order confirmation email", Status::AsksYou);
        t.question = Some(otaq_core::board::questions::HumanQuestion {
            id: "q".into(),
            text: "Which email provider should the order confirmation use?".into(),
            options: vec!["Postmark".into(), "SES".into(), "Resend".into()],
            recommended: vec![1],
            multiple: false,
            notes: Vec::new(),
            asked_at: 0,
            send_back: None,
        });
        let vm = card(&t);
        let rows = vm.options.as_ref().unwrap().rows();
        assert_eq!(rows.len(), 4);
        assert!(rows[0].recommended && rows[0].picked);
        assert_eq!(foot(&vm).as_deref(), Some("[Send answer]"));
        // Without a recommendation: Reply, which opens the sheet.
        t.question.as_mut().unwrap().recommended.clear();
        assert_eq!(foot(&card(&t)).as_deref(), Some("[Reply]"));
        t.question.as_mut().unwrap().options.clear();
        assert!(card(&t).options.is_none());
    }

    /// Re-test 5: with the agent's terminal focused, a Codex prompt left the card "Working" while the sheet's pill read
    /// "Needs you". Being in the terminal holds back only the alert: the card reads the real state, as the pill does.
    #[test]
    fn a_focused_waiting_ticket_reads_its_real_state() {
        for status in [Status::NeedsYou, Status::AsksYou, Status::Idle] {
            let mut t = ticket("SHOP-19", "Price table", status);
            t.flags.your_turn = true;
            let vm = card(&t);
            let pill = status::PillView::of(t.status).label;
            assert_eq!(flag_of(&vm), Some(pill.as_str()), "{status:?}");
            assert_eq!(vm.outline, Outline::Attention, "{status:?}");
            assert_eq!(vm.one_line.edge, Some(Tone::Attention), "{status:?}");
            let text = line(&vm).unwrap_or_default();
            assert!(
                text.ends_with("in terminal · no alert"),
                "{status:?}: {text}"
            );
            t.flags.your_turn = false;
            let unfocused = card(&t);
            assert_eq!(flag_of(&unfocused), Some(pill.as_str()), "{status:?}");
            assert_eq!(unfocused.outline, Outline::Attention, "{status:?}");
        }
    }

    /// Re-test 6: Push to PR's skill stopped at a Codex prompt while the card still read "Ready for you". A session's
    /// prompt shown without changing the ticket's status reads Needs you naming the command, with the turquoise edge;
    /// answered, the card is the Review card it was.
    #[test]
    fn a_skill_turns_prompt_in_review_reads_needs_you() {
        let mut t = ticket("SHOP-35", "Push the fix", Status::WaitingForYou);
        t.flags.pr_number = Some(2);
        let calm = card(&t);
        t.flags.session_prompt = Some(otaq_core::domain::SessionPrompt {
            session: "s1".into(),
            prompt: "Run command: git push origin main".into(),
            since: NOW - 60_000,
            turn: otaq_core::domain::PromptTurn::PushToPr,
        });
        let vm = CardViewModel::from(&t, &main_project().with_signal(&t, NOW), NOW);
        assert_eq!(flag_of(&vm), Some("Needs you"));
        assert_eq!(vm.outline, Outline::Attention);
        assert_eq!(vm.one_line.edge, Some(Tone::Attention));
        let text = vm
            .one_line
            .line
            .as_ref()
            .map(|l| l.text.clone())
            .unwrap_or_default();
        assert!(text.contains("git push origin main"), "{text}");
        assert_eq!(t.status, Status::WaitingForYou, "only the card reads so");
        assert_eq!(status::shown(&t), Status::NeedsYou);
        t.flags.session_prompt = None;
        assert_eq!(card(&t), calm);
    }

    /// Re-test 8 (NEW-b2): an agent's question on a ticket waiting in Review was stored and shown nowhere. It reads
    /// Asks you on the card, with the question, its options and Send answer, and the turquoise edge; the pill reads
    /// Asks you; a prompt in place shows on top of it. Answered, the card is the Review card it was.
    #[test]
    fn a_question_in_review_reads_asks_you() {
        let mut t = ticket("SHOP-13", "Hooks", Status::WaitingForYou);
        let calm = card(&t);
        t.question = Some(otaq_core::board::questions::HumanQuestion {
            id: "q".into(),
            text: "Should this show?".into(),
            options: vec!["Yes".into(), "No".into()],
            recommended: vec![1],
            multiple: false,
            notes: Vec::new(),
            asked_at: NOW - 60_000,
            send_back: None,
        });
        let vm = CardViewModel::from(&t, &main_project().with_signal(&t, NOW), NOW);
        assert_eq!(flag_of(&vm), Some("Asks you"));
        assert_eq!(vm.outline, Outline::Attention);
        assert_eq!(vm.one_line.edge, Some(Tone::Attention));
        assert_eq!(vm.options.as_ref().map(|o| o.rows().len()), Some(3));
        assert_eq!(foot(&vm).as_deref(), Some("[Send answer]"));
        assert_eq!(t.status, Status::WaitingForYou, "only the card reads so");
        assert_eq!(status::shown(&t), Status::AsksYou);
        assert_eq!(status::PillView::of_ticket(&t).label, "Asks you");
        // A custom flow's "Your check" doesn't hide it.
        assert_eq!(
            crate::view_models::validation_texts::pill_label(&t, true),
            None
        );
        t.flags.session_prompt = Some(otaq_core::domain::SessionPrompt {
            session: "s1".into(),
            prompt: "Run command: git push origin main".into(),
            since: NOW,
            turn: otaq_core::domain::PromptTurn::PushToPr,
        });
        assert_eq!(status::shown(&t), Status::NeedsYou, "a prompt on top");
        t.flags.session_prompt = None;
        t.question = None;
        assert_eq!(card(&t), calm);
    }

    /// Re-test 6 (NEW-4): SHOP-35, merged and answering SHOP-36's question, read "Merged into main" while its answer
    /// session waited at a Codex prompt. Its line reads "answering SHOP-36" while the session runs and "Needs you ·
    /// answering SHOP-36" with the Needs you edge at a prompt; the card stays a finished card (its status, its pill,
    /// its finished time, no float) and reads as before once the prompt is answered.
    #[test]
    fn a_finished_cards_answer_session_reads_answering() {
        let mut t = ticket("SHOP-35", "Retest6 restack", Status::Merged);
        t.status_since = Some(NOW - 60_000);
        let merged = card(&t);
        let asking: TicketKey = "SHOP-36".parse().unwrap();
        t.flags.answering = Some(asking.clone());
        let line_of = |vm: &CardViewModel| vm.one_line.line.as_ref().map(|l| l.text.clone());
        let running = card(&t);
        assert_eq!(line_of(&running).as_deref(), Some("answering SHOP-36"));
        assert_eq!(running.one_line.edge, None);
        assert_eq!(
            running.one_line.time, merged.one_line.time,
            "its finished time"
        );
        let answered_card = running.clone();

        t.flags.session_prompt = Some(otaq_core::domain::SessionPrompt {
            session: "answer".into(),
            prompt: "Run command: git show --stat HEAD".into(),
            since: NOW - 5_000,
            turn: otaq_core::domain::PromptTurn::Answering { asking },
        });
        let vm = CardViewModel::from(&t, &main_project().with_signal(&t, NOW), NOW);
        assert_eq!(
            line_of(&vm).as_deref(),
            Some("Needs you \u{b7} answering SHOP-36")
        );
        assert_eq!(vm.one_line.edge, Some(Tone::Attention));
        assert_eq!(vm.one_line.time, merged.one_line.time, "never reads live");
        assert_eq!(vm.one_line.who, None);
        assert_eq!(status::shown(&t), Status::Merged, "the pill keeps Merged");
        assert!(!t.needs_user() && !t.shows_needs_you(), "it doesn't float");
        assert_eq!(t.prompt_in_place(), None);
        assert!(t.as_needs_you().is_some(), "its Needs you item reads it");

        t.flags.session_prompt = None;
        assert_eq!(card(&t), answered_card);
        t.flags.answering = None;
        assert_eq!(card(&t), merged);
    }

    /// An interrupted question keeps its flag and is answered, not resumed, from the card (d0045).
    #[test]
    fn restarts_keep_the_needs_you_flag() {
        let mut asked = ticket("SHOP-23", "Split user full name", Status::Interrupted);
        asked.interrupted_from = Some(Status::AsksYou);
        let vm = card(&asked);
        assert_eq!(flag_of(&vm), Some("Asks you"));
        assert_eq!(vm.outline, Outline::Attention);
        assert_eq!(
            line(&vm),
            Some("Session ended by restart · answering resumes it")
        );
        assert_eq!(foot(&vm).as_deref(), Some("[Reply]"));
        let validating = CardViewModel::from(
            &ticket("SHOP-29", "Coupon field", Status::Interrupted),
            &CardExtras {
                was_validating: true,
                ..main_project()
            },
            NOW,
        );
        assert_eq!(
            line(&validating),
            Some("Validation stopped by restart · Resume starts it fresh (not counted)")
        );
        let failed = card(&ticket(
            "BILL-4",
            "Invoice PDF export",
            Status::ResumeFailed,
        ));
        assert_eq!(flag_of(&failed), Some("Resume fail"));
        assert_eq!(
            failed.footer.unwrap().action.unwrap().kind,
            CardActionKind::StartFromScratch
        );
    }

    /// A check the restart stopped (`interrupted_from` Checking) keeps no question on its card: no "answering resumes
    /// it", no Reply; it says the validation stopped and Resume starts it fresh (#58).
    #[test]
    fn a_check_interrupted_by_a_restart_keeps_no_question() {
        let mut checking = ticket("SHOP-15", "Weekly summary", Status::Interrupted);
        checking.interrupted_from = Some(Status::Checking);
        let vm = CardViewModel::from(
            &checking,
            &CardExtras {
                was_validating: true,
                ..main_project()
            },
            NOW,
        );
        assert_eq!(
            line(&vm),
            Some("Validation stopped by restart · Resume starts it fresh (not counted)")
        );
        assert_ne!(foot(&vm).as_deref(), Some("[Reply]"));
        assert_ne!(vm.outline, Outline::Attention);
    }

    /// MSG-06: asking another agent is calm, on the situation line.
    #[test]
    fn asked_another_agent() {
        let mut t = ticket("SHOP-42", "Wishlist button", Status::Working);
        t.flags.asked = Some("SHOP-41".parse().unwrap());
        t.flags.asked_question = Some("Which endpoint returns the wishlist?".into());
        assert_eq!(
            line(&card(&t)),
            Some("asked SHOP-41 · waiting: “Which endpoint returns the wishlist?”")
        );
        t.flags.asked_more = 1;
        t.status = Status::Idle;
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("Idle"));
        assert!(
            line(&vm)
                .unwrap()
                .ends_with("asked SHOP-41 +1 · waiting: “Which endpoint returns the wishlist?”")
        );
    }

    #[test]
    fn answering_moved_and_rework_lines() {
        let mut t = ticket("SHOP-41", "Wishlist API", Status::Merged);
        t.flags.answering = Some("SHOP-42".parse().unwrap());
        assert_eq!(
            line(&card(&t)),
            Some("answering SHOP-42 · resumed, answer-only")
        );

        let mut t = ticket("SHOP-26", "Add sitemap", Status::PrOpen);
        t.flags.pr_number = Some(481);
        t.work = Some(otaq_core::board::tickets::Work {
            ..Default::default()
        });
        t.repos[0].pr_url = Some("https://github.com/acme/shop-web/pull/481".into());
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("PR #481 open"));
        assert!(vm.hover.details.contains(&"GitHub".to_owned()));
        // FLW-16 on every flow.
        assert_eq!(
            foot(&vm).as_deref(),
            Some("[Send back with PR comments] [Mark merged]")
        );
        t.flags.changed_since_review = true;
        assert!(
            line(&card(&t))
                .unwrap()
                .contains("Changed since you reviewed it")
        );
        t.flags.changed_since_review = false;

        t.status = Status::WaitingForYou;
        t.place = otaq_core::domain::Place::stage_of("dev");
        t.flags.pr_rework = true;
        let vm = card(&t);
        assert_eq!(
            line(&vm),
            Some("Back for rework · Send back to start the agent")
        );
        assert_eq!(vm.footer, None, "no Review / Push until the fix");
        t.flags.pr_rework = false;
        assert_eq!(
            card(&t).footer.unwrap().action.unwrap().kind,
            CardActionKind::PushToPr
        );
    }

    /// P1 and P2 sit after the key; P3 and P4 show nothing; the priority never takes the flag.
    #[test]
    fn priority_chip_per_priority() {
        let mut t = ticket("SHOP-31", "Hotfix: checkout crash", Status::Backlog);
        assert_eq!(card(&t).priority, None, "P3 Normal is hidden on cards");
        for p in [Priority::Urgent, Priority::High] {
            t.priority = p;
            assert_eq!(card(&t).priority, Some(p));
            assert_eq!(card(&t).flag, None);
        }
        t.priority = Priority::Low;
        assert_eq!(card(&t).priority, None, "P4 Low is hidden on cards");
    }

    /// M19-e and DEC-03: the schema overlap (with its files on hover) and the open decisions join the line.
    #[test]
    fn schema_overlap_and_decisions() {
        use otaq_core::domain::SchemaOverlap;
        let mut t = ticket("SHOP-18", "Add orders table", Status::WaitingForYou);
        assert_eq!(line(&card(&t)), None);
        let overlap = |other: &str, file: &str| SchemaOverlap {
            other: other.parse().unwrap(),
            path: "db/migrations/**".into(),
            files: vec![file.into()],
        };
        t.work = Some(otaq_core::board::tickets::Work {
            schema_overlap: vec![overlap("SHOP-21", "db/migrations/0042_coupons.sql")],
            ..Default::default()
        });
        t.flags.open_decisions = 1;
        let vm = card(&t);
        assert_eq!(
            line(&vm),
            Some("1 decision · adds migrations next to SHOP-21 (db/migrations/**)")
        );
        let hover = &vm.situation.as_ref().unwrap().hovers[0];
        assert_eq!(
            hover.sections[0].label.as_deref(),
            Some("SHOP-21 · db/migrations/**")
        );
        assert_eq!(hover.sections[1].text, SCHEMA_OVERLAP_HINT);
        t.work
            .as_mut()
            .unwrap()
            .schema_overlap
            .push(overlap("SHOP-22", "x.sql"));
        assert!(line(&card(&t)).unwrap().contains("next to SHOP-21 +1"));
        t.flags.open_decisions = 3;
        assert_eq!(decisions_label(&t).as_deref(), Some("3 decisions"));
        for status in [Status::Working, Status::Merged] {
            t.status = status;
            assert_eq!(decisions_label(&t), None, "{status:?}");
        }
    }

    /// Two repos on different bases whose fetches both failed: the card names each repo's warning, not only the first.
    #[test]
    fn a_two_repo_card_shows_every_repos_remote_warning() {
        use otaq_core::domain::{RemoteWarning, RepoRemoteWarning, WentOn};
        let warning = |repo: &str, branch: &str| RepoRemoteWarning {
            repo: repo.into(),
            warning: RemoteWarning {
                went_on: WentOn::Started,
                branch: branch.into(),
                remote: "origin".into(),
                reason: format!("{repo}: Host key verification failed."),
            },
        };
        let mut t = card_fixtures::in_two_repos(ticket("SHOP-18", "Checkout API", Status::Working));
        t.work = Some(otaq_core::board::tickets::Work {
            remote_warning: Some(warning("backend", "main").warning),
            remote_warnings: vec![warning("backend", "main"), warning("frontend", "develop")],
            ..Default::default()
        });
        let shown = format!("{:?}", card(&t));
        for line in [
            "backend: Couldn\u{2019}t update main from origin \u{b7} started from your local main",
            "frontend: Couldn\u{2019}t update develop from origin \u{b7} started from your local develop",
        ] {
            assert!(shown.contains(line), "{line} in {shown}");
        }
    }

    /// d0121: a ticket that went on without its remote says so, git's reason on hover, until a fetch for it works
    /// (the core clears it then); a Done card doesn't.
    #[test]
    fn remote_warning() {
        use otaq_core::domain::{RemoteWarning, WentOn};
        let reason = "git fetch --quiet origin failed (exit 128): Host key verification failed.";
        let mut t = ticket("SHOP-18", "Checkout API", Status::Working);
        t.work = Some(otaq_core::board::tickets::Work {
            remote_warning: Some(RemoteWarning {
                went_on: WentOn::Started,
                branch: "main".into(),
                remote: "origin".into(),
                reason: reason.into(),
            }),
            ..Default::default()
        });
        let vm = card(&t);
        assert_eq!(
            line(&vm),
            Some("Couldn\u{2019}t update main from origin \u{b7} started from your local main")
        );
        let hover = &vm.situation.as_ref().unwrap().hovers[0];
        assert_eq!(hover.tone, Tone::Warning);
        assert_eq!(hover.sections[0].text, reason);

        let warning = t.work.as_mut().unwrap().remote_warning.as_mut().unwrap();
        warning.went_on = WentOn::Merged;
        warning.branch = "develop".into();
        t.status = Status::WaitingForYou;
        assert_eq!(
            line(&card(&t)),
            Some(
                "Couldn\u{2019}t update develop from origin \u{b7} merged into your local develop"
            )
        );
        t.status = Status::Merged;
        assert!(!line(&card(&t)).unwrap_or_default().contains("origin"));
        // After a good fetch.
        t.status = Status::Working;
        t.work.as_mut().unwrap().remote_warning = None;
        assert_eq!(line(&card(&t)), None);
    }

    /// d0121: an automatic Delivery whose git step failed: "Couldn't deliver · <reason>", Retry merge.
    #[test]
    fn a_failed_delivery() {
        use otaq_core::domain::AutoMergeStop;
        let mut t = ticket("BILL-6", "Late fee rule", Status::DeliveryStopped);
        t.auto_merge_stop = Some(AutoMergeStop::DeliveryFailed);
        let text =
            otaq_core::domain::validation::delivery_failed("git commit failed (exit 1): lint");
        let x = CardExtras {
            question: Some(text.clone()),
            ..main_project()
        };
        let vm = CardViewModel::from(&t, &x, NOW);
        assert_eq!(
            (flag_of(&vm), line(&vm)),
            (Some("Not delivered"), Some(text.as_str()))
        );
        assert_eq!(
            text,
            "Couldn\u{2019}t deliver \u{b7} git commit failed (exit 1): lint"
        );
        assert_eq!(vm.outline, Outline::Attention);
    }

    /// A project's git hook refused Approve & merge (the click or the automatic delivery): the ticket stays in Review
    /// with Needs you, naming the hook and the step; the sheet offers Edit message and retry, and Send back and Run
    /// as in Review.
    #[test]
    fn a_hook_that_refused_the_merge() {
        use crate::view_models::sheet_actions::{Action as A, Look, all_buttons};
        use otaq_core::domain::AutoMergeStop;
        let mut t = ticket("HOOK-1", "Add subtract", Status::WaitingForYou);
        t.auto_merge_stop = Some(AutoMergeStop::HookRefused);
        let refused = otaq_core::git::RefusedHook {
            name: "pre-commit".into(),
            step: Some(otaq_core::git::GitStep::Commit),
            what: "the merge".into(),
            output: "lint failed".into(),
            message: None,
        };
        t.flags.hook_refusal = Some(refused.clone());
        let x = CardExtras {
            question: Some(refused.line()),
            ..main_project()
        };
        let vm = CardViewModel::from(&t, &x, NOW);
        assert_eq!(
            (flag_of(&vm), line(&vm)),
            (Some("Needs you"), Some("pre-commit hook refused the merge"))
        );
        assert_eq!(vm.outline, Outline::Attention);
        assert_eq!(
            hook_refusal_line(&t).as_deref(),
            Some("Needs you \u{b7} pre-commit hook refused the merge")
        );
        assert_eq!(
            all_buttons(&t),
            [
                (A::EditMessage, Look::Primary),
                (A::SendBack, Look::Secondary),
                (A::Run, Look::Secondary),
            ]
        );
        // A PR's commit message refused: Edit messages and retry instead.
        t.flags.hook_refusal = Some(otaq_core::git::RefusedHook {
            step: Some(otaq_core::git::GitStep::Reword),
            ..refused.clone()
        });
        assert!(refused_pr_message(&t));
        assert_eq!(all_buttons(&t)[0], (A::EditPrMessages, Look::Primary));
        // Waiting To deliver (an automatic delivery's refusal): the retry and Run.
        t.flags.hook_refusal = Some(refused);
        t.status = Status::ToDeliver;
        assert_eq!(
            all_buttons(&t),
            [(A::EditMessage, Look::Primary), (A::Run, Look::Secondary)]
        );
        // Once the ticket left Review (sent back to the agent), the refusal kept on it shows nowhere.
        t.status = Status::Working;
        assert_eq!(hook_refusal(&t), None);
    }

    /// A PR delivery's agent reported a push the remote doesn't have: still in Review, "Needs you: the branch isn't on
    /// the remote as expected · the remote has …", and Retry push leads the sheet's bar.
    #[test]
    fn a_push_that_did_not_land() {
        use crate::view_models::sheet_actions::{Action as A, Look, all_buttons};
        use otaq_core::domain::AutoMergeStop;
        use otaq_core::pr::verify::PushNotLanded;
        let mut t = ticket("SHOP-1", "Login redirect", Status::WaitingForYou);
        t.auto_merge_stop = Some(AutoMergeStop::PushNotLanded);
        let text = PushNotLanded {
            branch: "feature/SHOP-1-login".into(),
            expected: "5d6e7f8a9b".into(),
            remote: None,
        }
        .message();
        let x = CardExtras {
            question: Some(text.clone()),
            ..main_project()
        };
        let vm = CardViewModel::from(&t, &x, NOW);
        assert_eq!(flag_of(&vm), Some("Needs you"));
        // What the remote has is the hover's and the sheet's; the card's one line says it needs the user.
        assert_eq!(line(&vm), Some(text.as_str()));
        assert_eq!(
            text,
            "The branch isn\u{2019}t on the remote as expected \u{b7} the remote has no branch \
             `feature/SHOP-1-login`"
        );
        let one = vm.one_line.line.as_ref().unwrap();
        assert_eq!(
            one.text,
            "Needs you \u{b7} the branch isn\u{2019}t on the remote as expected"
        );
        assert_eq!(one.tone, Tone::Attention);
        assert_eq!(vm.outline, Outline::Attention);
        assert_eq!(
            all_buttons(&t),
            [
                (A::RetryPush, Look::Primary),
                (A::SendBack, Look::Secondary),
                (A::Run, Look::Secondary),
            ]
        );
    }

    #[test]
    fn labels() {
        assert_eq!(tokens_label(182_400), "182k");
        assert_eq!(tokens_label(1_250_000), "1.25M");
        assert_eq!(tokens_label(12_400_000), "12.4M");
        assert_eq!(tokens_label(950), "950");
        assert_eq!(age_label(40_000), "40s");
        assert_eq!(age_label(3 * 60_000), "3m");
        assert_eq!(age_label(2 * 3_600_000), "2h");
        let keys: Vec<String> = ["SHOP-17", "SHOP-18", "SHOP-19"].map(String::from).to_vec();
        assert_eq!(deps_label(&keys, 2), "SHOP-17, SHOP-18 +1");
        assert_eq!(deps_label(&keys[..2], 2), "SHOP-17, SHOP-18");
    }

    #[test]
    fn done_cards_keep_full_strength() {
        // Their line says how they ended ("Merged into main", "Done · not merged").
        assert_eq!(variant("Merged").1.faded, None);
        assert_eq!(variant("Closed · not merged (0033)").1.faded, None);
        assert_eq!(
            variant("Merged automatically (0064)").1.hover.details,
            ["Validated · round 1"]
        );
    }

    #[test]
    fn the_validation_and_merge_stops() {
        // Without a report, the count.
        let mut t = ticket("SHOP-32", "Address autocomplete", Status::CheckFailed);
        t.validation_round = 1;
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("Failed ×1"));
        assert_eq!(line(&vm), Some("Check failed 1 time"));
        // A discarded verdict says why (VAL-02).
        let mut t = ticket("SHOP-34", "Tax display", Status::CheckNoResult);
        t.signal = Some(otaq_core::board::tickets::AgentSignal {
            text: Some(otaq_core::domain::validation::DISCARDED.into()),
            since: None,
            wakeup_at: None,
        });
        assert_eq!(
            line(&from_signal(&t, NOW)),
            Some("Validation discarded: the checker changed files")
        );
        let (_, vm) = variant("Validation ended without a result");
        let action = vm.footer.unwrap().action.unwrap();
        assert_eq!(
            action.kind.validation_action(),
            Some(otaq_core::domain::ValidationAction::Retry)
        );
        // Merge conflict · fixing never shows a stop; more files count up.
        let mut t = ticket(
            "SHOP-44",
            "Wishlist share link",
            Status::MergeConflictFixing,
        );
        t.flags.conflict_files = vec!["a.ts".into(), "b.ts".into(), "c.ts".into()];
        t.flags.conflicts_with = Some(otaq_core::naming::branch("SHOP-40"));
        let vm = card(&t);
        assert_eq!(line(&vm), Some("Merge conflict · fixing · a.ts +2"));
        assert_eq!(vm.outline, Outline::Normal);
        // The test merge's conflict, found while it waited in Review, names the branch (d0127); the Review flag is
        // gone while the agent fixes it.
        let mut t = ticket("SHOP-19", "Price table", Status::MergeConflictFixing);
        t.flags.conflicts_with = Some("main".into());
        t.flags.conflict_in_review = true;
        let vm = card(&t);
        assert_eq!(line(&vm), Some("Conflicts with main · fixing"));
        assert_eq!(
            vm.flag.as_ref().map(|f| f.full.as_str()),
            Some("Conflicts with main · fixing")
        );
        t.flags.conflict_files = vec!["lib/pricing.ts".into()];
        assert_eq!(
            line(&card(&t)),
            Some("Conflicts with main · fixing · lib/pricing.ts")
        );
        // Still in Review (its PR is open, or the project is paused): only the flag.
        t.status = Status::WaitingForYou;
        assert!(
            !line(&card(&t)).unwrap_or_default().contains("fixing"),
            "{:?}",
            line(&card(&t))
        );
        // The other Auto-merge stops show the Local merge's message.
        use otaq_core::domain::AutoMergeStop;
        for (stop, label) in [
            (AutoMergeStop::BaseDiverged, "Diverged"),
            (AutoMergeStop::CheckoutDirty, "Dirty repo"),
        ] {
            let mut t = ticket("BILL-6", "Late fee rule", Status::DeliveryStopped);
            t.auto_merge_stop = Some(stop);
            let x = CardExtras {
                question: Some("the message".into()),
                ..main_project()
            };
            let vm = CardViewModel::from(&t, &x, NOW);
            assert_eq!(
                (flag_of(&vm), line(&vm)),
                (Some(label), Some("the message"))
            );
            assert_eq!(vm.outline, Outline::Attention);
        }
        // A submitted note keeps its line next to the entry (d0052).
        let mut t = ticket("SHOP-18", "Checkout API", Status::WaitingForYou);
        t.flags.review_entry = Some(otaq_core::domain::ReviewEntryFlag {
            entry: otaq_core::domain::ReviewEntry::SubmittedByUser,
            round: 0,
        });
        t.flags.submitted_by_you = Some(String::new());
        assert_eq!(line(&card(&t)), Some("Submitted by you · not validated"));
        t.flags.submitted_by_you = Some("Paging works, tests pending".into());
        assert_eq!(
            line(&card(&t)),
            Some("Submitted by you · “Paging works, tests pending” · not validated")
        );
    }

    /// A To deliver card's button says what happens, in Review's Approve words: "Approve & merge into <its base>"
    /// or "Approve & open PR".
    #[test]
    fn the_delivery_button_says_what_happens() {
        let label = |delivers: Delivers, t: &Ticket| {
            let x = CardExtras {
                custom_flow: true,
                delivers: Some(delivers),
                ..main_project()
            };
            let vm = CardViewModel::from(t, &x, NOW);
            let action = vm.footer.as_ref().unwrap().action.as_ref().unwrap();
            (action.kind, action.label.to_string())
        };
        let t = ticket("SHOP-2", "Card", Status::ToDeliver);
        assert_eq!(
            label(Delivers::Local, &t),
            (
                CardActionKind::LocalMerge,
                "Approve & merge into main".to_owned()
            )
        );
        assert_eq!(
            label(Delivers::Pr, &t),
            (CardActionKind::OpenPr, "Approve & open PR".to_owned())
        );
    }

    /// Delivery problems say what to do: an automatic PR delivery that found no PR provider for the remote says so on
    /// its card, with Set up… (app Settings, where providers are set up).
    #[test]
    fn an_automatic_pr_with_no_provider_says_what_to_do() {
        let mut t = ticket("SHOP-2", "Card", Status::ToDeliver);
        t.flags.pr_provider_not_detected = true;
        let x = CardExtras {
            custom_flow: true,
            delivers: Some(Delivers::Pr),
            ..main_project()
        };
        let vm = CardViewModel::from(&t, &x, NOW);
        assert_eq!(line(&vm), Some(NO_PR_PROVIDER));
        let action = vm.footer.as_ref().unwrap().action.as_ref().unwrap();
        assert_eq!(
            (action.kind, action.label.as_ref()),
            (CardActionKind::SetUpProvider, "Set up\u{2026}")
        );
    }

    /// d0120: "Merging · running the merge check" with Stop (and nothing else) while Local merge runs the check, in
    /// Review or To deliver; "Merge check failed · fixing" while the agent fixes what it found.
    #[test]
    fn the_merge_check_states() {
        for (status, custom) in [
            (Status::WaitingForYou, false),
            (Status::WaitingForYou, true),
            (Status::ToDeliver, true),
        ] {
            let mut t = ticket("SHOP-2", "Card", status);
            t.flags.merge_check = Some(MergeCheckState::Running);
            let x = CardExtras {
                custom_flow: custom,
                ..main_project()
            };
            let vm = CardViewModel::from(&t, &x, NOW);
            assert_eq!(flag_of(&vm), Some("Merging\u{2026}"), "{status:?}");
            assert_eq!(line(&vm), Some("Merging \u{b7} running the merge check"));
            let footer = vm.footer.as_ref().unwrap();
            let stop = footer.action.as_ref().unwrap();
            assert_eq!(
                (stop.kind, stop.label.as_ref(), stop.primary),
                (CardActionKind::StopMergeCheck, "Stop", false)
            );
            assert_eq!(footer.second, None, "no Fail beside it");
            let one = &vm.one_line;
            assert_eq!(
                one.line.as_ref().map(|l| l.text.as_str()),
                Some("Merging \u{b7} running the merge check")
            );
            assert_eq!(
                one.action.as_ref().map(|a| a.kind),
                Some(CardActionKind::StopMergeCheck)
            );
            assert_eq!(one.edge, None, "nothing to review while it merges");
        }

        let mut t = ticket("SHOP-2", "Card", Status::MergeConflictFixing);
        t.flags.merge_check = Some(MergeCheckState::Failed);
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("Check failed"));
        assert_eq!(line(&vm), Some("Merge check failed \u{b7} fixing"));
        assert_eq!(
            vm.one_line.line.as_ref().map(|l| l.text.as_str()),
            Some("Merge check failed \u{b7} fixing")
        );
        assert_eq!(vm.outline, Outline::Normal, "the agent has it");
        assert_eq!(vm.one_line.action, None);
    }

    /// While Approve & merge runs its git steps the card says the step git is really on and, while one of the user's
    /// hooks runs, which one and for how long; Stop is the only thing to click meanwhile, and none once the target
    /// moves (the merge has landed). A start says the same.
    #[test]
    fn a_running_git_step_and_hook_show_on_the_card() {
        use otaq_core::domain::{GitHookRunning, GitOperation, GitProgress};
        use otaq_core::git::GitStep;
        let mut t = ticket("SHOP-2", "Card", Status::WaitingForYou);
        t.flags.git = Some(GitProgress {
            operation: GitOperation::Merge,
            target: "main".into(),
            step: Some(GitStep::Squash),
            earlier: vec![GitStep::UpdateTarget, GitStep::UpdateBranch],
            hook: None,
        });
        let vm = CardViewModel::from(&t, &main_project(), NOW);
        assert_eq!(flag_of(&vm), Some("Merging\u{2026}"));
        let one = &vm.one_line;
        assert_eq!(
            one.line.as_ref().map(|l| l.text.as_str()),
            Some("Merging \u{b7} squashing into main")
        );
        assert_eq!(
            (one.action.as_ref().map(|a| a.kind), one.edge),
            (Some(CardActionKind::StopGitStep), None)
        );

        let git = t.flags.git.as_mut().unwrap();
        git.step = Some(GitStep::Commit);
        git.hook = Some(GitHookRunning {
            name: "pre-commit".into(),
            folder: "~/code/shop-web".into(),
            since_ms: NOW - 40_000,
        });
        let vm = CardViewModel::from(&t, &main_project(), NOW);
        assert_eq!(
            vm.one_line.line.as_ref().map(|l| l.text.as_str()),
            Some("Merging \u{b7} running your pre-commit hook \u{b7} 40 s")
        );
        let later = CardViewModel::from(&t, &main_project(), NOW + 5_000);
        assert_eq!(
            later.one_line.line.as_ref().map(|l| l.text.as_str()),
            Some("Merging \u{b7} running your pre-commit hook \u{b7} 45 s")
        );
        let stop = vm.footer.as_ref().and_then(|f| f.action.as_ref()).unwrap();
        assert_eq!(
            (stop.kind, stop.label.as_ref(), stop.primary),
            (CardActionKind::StopGitStep, "Stop", false)
        );
        assert_eq!(vm.footer.as_ref().and_then(|f| f.second.as_ref()), None);

        let mut landed = t.clone();
        let git = landed.flags.git.as_mut().unwrap();
        git.step = Some(GitStep::MoveTarget);
        git.hook = None;
        let vm = CardViewModel::from(&landed, &main_project(), NOW);
        assert_eq!(vm.footer.as_ref().and_then(|f| f.action.as_ref()), None);
        assert_eq!(vm.one_line.action, None);

        let mut start = ticket("SHOP-3", "Card", Status::Queued);
        start.flags.git = Some(GitProgress {
            operation: GitOperation::Start,
            target: "main".into(),
            step: Some(GitStep::AddWorktree),
            earlier: vec![GitStep::UpdateTarget],
            hook: Some(GitHookRunning {
                name: "post-checkout".into(),
                folder: "~/worktrees/shop-web/SHOP-3".into(),
                since_ms: NOW - 3_000,
            }),
        });
        let vm = CardViewModel::from(&start, &main_project(), NOW);
        assert_eq!(
            vm.one_line.line.as_ref().map(|l| l.text.as_str()),
            Some("Starting \u{b7} running your post-checkout hook \u{b7} 3 s")
        );
        assert_eq!(
            vm.one_line.action.as_ref().map(|a| a.kind),
            Some(CardActionKind::StopGitStep)
        );
    }

    /// "Sent back · 1 decision changed · round 2" (DEC-06); no line comments, "Sent back · round 2" (#20).
    #[test]
    fn sent_back_counts_changed_decisions() {
        use otaq_core::domain::flags::SentBack;
        let sent = |comments, decisions| SentBack {
            comments,
            round: 2,
            decisions,
        };
        assert_eq!(
            sent_back_text(sent(3, 0)),
            "Sent back · 3 comments · round 2"
        );
        assert_eq!(sent_back_text(sent(0, 0)), "Sent back · round 2");
        assert_eq!(
            sent_back_text(sent(0, 1)),
            "Sent back · 1 decision changed · round 2"
        );
        assert_eq!(
            sent_back_text(sent(1, 2)),
            "Sent back · 1 comment · 2 decisions changed · round 2"
        );
    }

    /// The M22 cards (`uUqnz`, the picked-by cards of `SPy9r`; update Y §3, §8): the footer's agent part, Start
    /// failed and No result on a refused model, each with its flag, line, hover, action and the row it opens.
    #[test]
    fn the_m22_cards_name_their_agents() {
        let rows = [
            (
                "Start failed on the model",
                Some("Start failed"),
                Some("Claude Code couldn\u{2019}t run the model"),
                Some("[Edit flow\u{2026}]"),
            ),
            (
                "No result \u{b7} the checker\u{2019}s model",
                Some("No result"),
                Some("Checker couldn\u{2019}t run its model"),
                Some("[Edit flow\u{2026}]"),
            ),
            (
                "Project default \u{b7} no footer",
                None,
                Some("Ready to start"),
                None,
            ),
            (
                "Working \u{b7} two or more named agents",
                Some("Working"),
                None,
                Some("Strong 182k 40s"),
            ),
            // Q-A: with one named agent, M21's footer.
            (
                "Working \u{b7} one named agent",
                Some("Working"),
                None,
                Some("182k 40s"),
            ),
        ];
        for (name, flag, situation, footer) in rows {
            let (_, vm) = variant(name);
            assert_eq!(
                (flag_of(&vm), line(&vm), foot(&vm).as_deref()),
                (flag, situation, footer),
                "{name}"
            );
        }
    }

    /// Start failed on the model (AGT-05): red, the tool's message on the line's hover and the flag's, Edit flow…
    /// opens the stage whose model the tool refused (UX-65); No result keeps turquoise and opens the check's.
    #[test]
    fn a_refused_model_says_what_couldnt_run_and_opens_edit_flow() {
        let (t, vm) = variant("Start failed on the model");
        let flag = vm.flag.as_ref().unwrap();
        assert_eq!(flag.palette, Palette::Error);
        assert_eq!(
            vm.hover.status,
            "Start failed \u{b7} couldn\u{2019}t run the model"
        );
        assert!(
            vm.hover
                .details
                .contains(&card_fixtures::MODEL_ISSUE_MESSAGE.to_owned())
        );
        let situation = vm.situation.as_ref().unwrap();
        assert_eq!(
            (situation.edge, situation.text_tone),
            (Tone::Error, Tone::Error)
        );
        let hover = &situation.hovers[0];
        assert_eq!(hover.title, "Claude Code couldn\u{2019}t run the model");
        assert_eq!(hover.sections[0].text, card_fixtures::MODEL_ISSUE_MESSAGE);
        let action = vm.footer.as_ref().unwrap().action.as_ref().unwrap();
        assert_eq!(
            (action.kind, action.primary, action.label.as_ref()),
            (CardActionKind::EditFlow, true, "Edit flow\u{2026}")
        );
        assert_eq!(start_refusal(&t), Some(card_fixtures::MODEL_ISSUE_MESSAGE));

        let (t, vm) = variant("No result \u{b7} the checker\u{2019}s model");
        assert_eq!(vm.flag.as_ref().unwrap().palette, Palette::Attn);
        assert_eq!(vm.outline, Outline::Attention);
        let hover = &vm.situation.as_ref().unwrap().hovers[0];
        assert_eq!(
            hover.title,
            "The checker couldn\u{2019}t run claude-fable-5-1"
        );
        let action = vm.footer.as_ref().unwrap().action.as_ref().unwrap();
        assert_eq!(action.kind, CardActionKind::EditFlow);
        assert_eq!(
            validator_refusal(&t),
            Some((
                Some("claude-fable-5-1".into()),
                card_fixtures::MODEL_ISSUE_MESSAGE.into()
            ))
        );
        assert_eq!(
            serde_json::to_value(CardActionKind::EditFlow).unwrap(),
            "edit_flow"
        );

        // Another start problem and another No result keep today's line and action.
        let mut other = ticket("SHOP-28", "Cart badge count", Status::StartInterrupted);
        other.start_problem = Some(otaq_core::board::tickets::StartProblem {
            step: otaq_core::domain::StartStep::Setup,
            message: "exit 1".into(),
            hook: None,
        });
        assert_eq!(start_refusal(&other), None);
        let vm = card(&other);
        assert_eq!(
            vm.footer.unwrap().action.unwrap().kind,
            CardActionKind::RetryStart
        );
        let vm = card(&ticket("SHOP-34", "Tax display", Status::CheckNoResult));
        assert_eq!(
            vm.footer.unwrap().action.unwrap().kind,
            CardActionKind::RetryValidation
        );
    }

    /// d0086, "only what's needed": with one named agent no card names an agent, not even a refused one; and with
    /// one tool no card names the tool beside an agent.
    #[test]
    fn one_named_agent_names_nothing() {
        for v in card_fixtures::agent_variants() {
            let extras = CardExtras {
                agents: AgentFacts {
                    count: 1,
                    ..v.extras.agents.clone()
                },
                ..v.extras.clone()
            };
            let vm = CardViewModel::from(&v.ticket, &extras, NOW);
            assert!(
                vm.footer.as_ref().is_none_or(|f| f.agent.is_none()),
                "{}",
                v.name
            );
            assert!(vm.avatar.is_none(), "{}: one tool, no avatar", v.name);
        }
        for v in card_fixtures::agent_variants() {
            let vm = CardViewModel::from(&v.ticket, &v.extras, NOW);
            let said = vm
                .footer
                .and_then(|f| f.agent)
                .map(|a| a.text)
                .unwrap_or_default();
            assert!(
                !said.contains(" \u{b7} Claude Code"),
                "{}: no tool name beside an agent",
                v.name
            );
        }
    }

    /// A limit's hold says when its tool resets, when that is known (Q154): "Claude Code limit · resets 3:45 pm".
    #[test]
    fn a_limits_hold_says_when_its_tool_resets() {
        let v = card_fixtures::tool_variants()
            .into_iter()
            .find(|v| v.name == "Tool at its limit (0086)")
            .unwrap();
        let at = NOW + 2 * 3_600_000;
        let mut extras = v.extras.clone();
        extras.agents.holds[0].resets_at = Some(at);
        let vm = CardViewModel::from(&v.ticket, &extras, NOW);
        assert_eq!(
            vm.situation.unwrap().text,
            format!(
                "Claude Code limit \u{b7} resets {}",
                crate::view_models::clock::reset_label(at, NOW)
            )
        );
    }

    /// What each M23 card says (*04 → Variants · several tools (M23)*, the held and limit cards of `SPy9r`): avatar,
    /// head flag and its colour, the situation line and its edge, the hover's title, the footer, and the action's
    /// kind. A model that can't run is red (Can't start, with Edit flow…, `s03-54`), Limit neutral; never turquoise.
    /// A held card waits for its own tool.
    #[test]
    fn the_m23_cards_hold_move_and_name_the_tool() {
        type Row = (
            &'static str,
            &'static str,
            Option<(&'static str, Palette)>,
            &'static str,
            Tone,
            Option<&'static str>,
            &'static str,
            Option<(CardActionKind, bool)>,
        );
        use CardActionKind as K;
        let want: [Row; 8] = [
            (
                "Start failed \u{b7} several tools",
                "CC",
                Some(("Start failed", Palette::Error)),
                "Claude Code couldn\u{2019}t run the model",
                Tone::Error,
                Some("Claude Code couldn\u{2019}t run the model"),
                "[Edit flow\u{2026}]",
                Some((K::EditFlow, true)),
            ),
            (
                "Start failed \u{b7} Codex",
                "CX",
                Some(("Start failed", Palette::Error)),
                "Codex couldn\u{2019}t run the model",
                Tone::Error,
                Some("Codex couldn\u{2019}t run the model"),
                "[Edit flow\u{2026}]",
                Some((K::EditFlow, true)),
            ),
            (
                "Model unavailable",
                "CX",
                Some(("Can\u{2019}t start", Palette::Error)),
                "The stage\u{2019}s model can\u{2019}t run: Codex no longer lists gpt-5.4",
                Tone::Error,
                Some("Codex \u{b7} gpt-5.4 is no longer in Codex\u{2019}s list"),
                "Codex [Edit flow\u{2026}]",
                Some((K::EditFlow, false)),
            ),
            (
                "Model unavailable \u{b7} the checker",
                "CX",
                Some(("Can\u{2019}t start", Palette::Error)),
                "The stage\u{2019}s model can\u{2019}t run: Codex no longer lists gpt-5.4",
                Tone::Error,
                Some("Codex \u{b7} gpt-5.4 is no longer in Codex\u{2019}s list"),
                "Codex [Edit flow\u{2026}]",
                Some((K::EditFlow, false)),
            ),
            (
                "Swapped model \u{b7} not on the card",
                "CP",
                Some(("Validating\u{2026}", Palette::Queued)),
                "round 1 of 3 \u{b7} 2 min",
                Tone::Muted,
                None,
                "Verifier 23k",
                None,
            ),
            (
                "Tool at its limit (0086)",
                "CC",
                Some(("At limit", Palette::Queued)),
                "Claude Code limit",
                Tone::Muted,
                None,
                "Claude Code [Edit flow\u{2026}]",
                Some((K::EditFlow, false)),
            ),
            (
                "Tool not available (0086)",
                "CX",
                Some(("Can\u{2019}t start", Palette::Error)),
                "The stage\u{2019}s model can\u{2019}t run: Codex isn\u{2019}t available",
                Tone::Error,
                None,
                "Codex [Edit flow\u{2026}]",
                Some((K::EditFlow, false)),
            ),
            (
                "Checker held \u{b7} tool not available",
                "CP",
                Some(("Can\u{2019}t start", Palette::Error)),
                "The stage\u{2019}s model can\u{2019}t run: GitHub Copilot isn\u{2019}t available",
                Tone::Error,
                None,
                "Copilot [Edit flow\u{2026}]",
                Some((K::EditFlow, false)),
            ),
        ];
        let variants = card_fixtures::tool_variants();
        assert_eq!(variants.len(), want.len());
        for (v, (name, avatar, flag, text, edge, hover, footer, act)) in variants.iter().zip(want) {
            assert_eq!(v.name, name);
            let vm = CardViewModel::from(&v.ticket, &v.extras, NOW);
            assert_eq!(
                vm.avatar.as_ref().map(|a| a.letters.as_str()),
                Some(avatar),
                "{name}"
            );
            assert_eq!(
                vm.flag.as_ref().map(|f| (f.label.as_str(), f.palette)),
                flag,
                "{name}"
            );
            let situation = vm.situation.as_ref().unwrap();
            assert_eq!(
                (situation.text.as_str(), situation.edge),
                (text, edge),
                "{name}"
            );
            assert_eq!(
                situation.hovers.first().map(|h| h.title.as_str()),
                hover,
                "{name}"
            );
            assert_eq!(foot(&vm).as_deref(), Some(footer), "{name}");
            assert_eq!(
                vm.footer
                    .as_ref()
                    .and_then(|f| f.action.as_ref())
                    .map(|a| (a.kind, a.primary)),
                act,
                "{name}"
            );
            // Tools are never turquoise (d0077), and holds never outline the card.
            assert_ne!(
                vm.flag.as_ref().map(|f| f.palette),
                Some(Palette::Attn),
                "{name}"
            );
            assert_eq!(vm.outline, Outline::Normal, "{name}");
            assert!(
                vm.flag
                    .as_ref()
                    .is_none_or(|f| f.label.chars().count() <= FLAG_MAX_CHARS)
            );
        }
    }

    /// AGM-09 (`s03-38`, `s03-42`): a running card's footer names the agent and the model passed; a ticket waiting
    /// before an Agent stage says where it starts; nothing names a choice before it starts (Backlog).
    #[test]
    fn footers_name_the_agent_and_its_model() {
        use otaq_core::agent_tools::Tool;
        use otaq_core::agents::ModelRef;
        let running = CardExtras {
            agents: AgentFacts {
                running_developer: Some("Rust developer".into()),
                developer_on: Some(RunsOnTool {
                    tool: Tool::Claude,
                    model: Some("claude-sonnet-5-5".into()),
                    passed: Some("sonnet".into()),
                }),
                running_validator: Some("Validator".into()),
                validator_on: Some(RunsOnTool {
                    tool: Tool::Codex,
                    model: Some("gpt-5.5".into()),
                    passed: Some("gpt-5.5".into()),
                }),
                ..card_fixtures::named("Rust developer")
            },
            ..main_project()
        };
        let agent_of = |status, x: &CardExtras| {
            CardViewModel::from(&ticket("SHOP-33", "Shipping estimate", status), x, NOW)
                .footer
                .and_then(|f| f.agent)
                .map(|a| a.text)
        };
        assert_eq!(
            agent_of(Status::Working, &running).as_deref(),
            Some("Rust developer \u{b7} sonnet")
        );
        assert_eq!(
            agent_of(Status::Checking, &running).as_deref(),
            Some("Validator \u{b7} gpt-5.5")
        );
        let waiting = CardExtras {
            agents: AgentFacts {
                starts: Some(CardStart {
                    stage: "Product spec".into(),
                    agent: "Spec writer".into(),
                    model: Some(ModelRef {
                        tool: Tool::Claude,
                        model: Some("sonnet".into()),
                    }),
                }),
                ..card_fixtures::named("Spec writer")
            },
            ..main_project()
        };
        assert_eq!(
            agent_of(Status::Queued, &waiting).as_deref(),
            Some("Product spec \u{b7} Spec writer \u{b7} sonnet")
        );
        assert_eq!(agent_of(Status::Backlog, &waiting), None);
        // One agent only: nothing (d0086).
        let one = CardExtras {
            agents: AgentFacts {
                count: 1,
                ..running.agents.clone()
            },
            ..main_project()
        };
        assert_eq!(agent_of(Status::Working, &one), None);
    }

    /// A stage held because its tool doesn't have its skill: "Can't start", the hover naming the tool and the skill,
    /// and Check again then Edit flow….
    #[test]
    fn a_stage_held_for_its_skill_offers_check_again_and_edit_flow() {
        use otaq_core::agent_tools::Tool;
        use otaq_core::agents::HoldReason as H;
        let mut hold = card_fixtures::hold(
            Role::Developer,
            H::MissingSkill,
            Tool::Codex,
            None,
            "Validator",
        );
        hold.skill = Some("team-validate".into());
        let held = CardExtras {
            agents: AgentFacts {
                holds: vec![hold],
                ..card_fixtures::named("Validator")
            },
            ..main_project()
        };
        let t = ticket("SHOP-44", "Saved carts", Status::Held);
        let vm = CardViewModel::from(&t, &held, NOW);
        assert_eq!(flag_of(&vm), Some("Can\u{2019}t start"));
        assert_eq!(
            line(&vm),
            Some("The stage can\u{2019}t start: missing skill")
        );
        let footer = vm.footer.unwrap();
        assert_eq!(
            (
                footer.action.as_ref().map(|a| (a.kind, a.label.as_ref())),
                footer.second.as_ref().map(|a| (a.kind, a.label.as_ref()))
            ),
            (
                Some((CardActionKind::CheckAgain, "Check again")),
                Some((CardActionKind::EditFlow, "Edit flow\u{2026}"))
            )
        );
    }

    /// AGM-03, `s03-54`, UX-65: a held session waits for its own tool and offers Edit flow…, which opens the held
    /// stage; a refused model opens the stage that ran it.
    #[test]
    fn a_card_that_cant_run_offers_edit_flow() {
        use otaq_core::agent_tools::Tool;
        use otaq_core::agents::HoldReason as H;
        let mut hold = card_fixtures::hold(
            Role::Developer,
            H::ToolUnavailable,
            Tool::Claude,
            None,
            "Spec writer",
        );
        hold.stage_id = Some("spec-writer".into());
        let x = CardExtras {
            agents: AgentFacts {
                holds: vec![hold],
                ..card_fixtures::named("Spec writer")
            },
            ..main_project()
        };
        let t = ticket("SHOP-44", "Saved carts", Status::Queued);
        let vm = CardViewModel::from(&t, &x, NOW);
        assert_eq!(flag_of(&vm), Some("Can\u{2019}t start"));
        assert_eq!(
            line(&vm),
            Some("The stage\u{2019}s model can\u{2019}t run: Claude Code isn\u{2019}t available")
        );
        let footer = vm.footer.unwrap();
        assert_eq!(
            (
                footer.action.as_ref().map(|a| (a.kind, a.label.as_ref())),
                footer.second.as_ref().map(|a| (a.kind, a.label.as_ref()))
            ),
            (Some((CardActionKind::EditFlow, "Edit flow\u{2026}")), None)
        );
        assert_eq!(edit_flow_stage(&t, &x).as_deref(), Some("spec-writer"));
        let refused = CardExtras {
            agents: AgentFacts {
                refused_stage: Some("fable".into()),
                ..card_fixtures::named("Fable test")
            },
            ..main_project()
        };
        assert_eq!(
            edit_flow_stage(
                &ticket("SHOP-48", "Gift wrap", Status::StartInterrupted),
                &refused
            )
            .as_deref(),
            Some("fable")
        );
    }

    /// Q276, AGM-10 (`s03-48`): a ticket closed by `otaq stage done` (before it finished as Done) still says "Closed ·
    /// nothing to merge" with the agent's reason.
    #[test]
    fn a_ticket_closed_with_nothing_to_merge_says_so() {
        let mut t = ticket(
            "SHOP-48",
            "Fix rounding in cart total",
            Status::ClosedNotMerged,
        );
        t.flags.nothing_to_merge = Some("Already fixed in SHOP-31.".into());
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("Closed"));
        assert_eq!(vm.hover.status, "Closed \u{b7} nothing to merge");
        assert_eq!(
            line(&vm),
            Some("Nothing to merge \u{b7} already fixed in SHOP-31")
        );
        assert_eq!(
            nothing_to_merge_line("PR #12 already did it"),
            "Nothing to merge \u{b7} PR #12 already did it"
        );
        assert_eq!(nothing_to_merge_line(""), "Nothing to merge");
        t.flags.nothing_to_merge = None;
        assert_eq!(line(&card(&t)), Some("closed without merging"));
    }

    /// Finished without a merge: "Done · nothing to merge" (it counts as merged), from the Approve menu with no
    /// reason, or from an agent's `otaq stage done` with its reason.
    #[test]
    fn a_ticket_done_with_nothing_to_merge_says_so() {
        let mut t = ticket("SHOP-48", "Configure the CI secret", Status::Merged);
        t.flags.done_without_merge = true;
        t.flags.nothing_to_merge = Some(String::new());
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("Done"));
        assert_eq!(vm.hover.status, "Done \u{b7} nothing to merge");
        assert_eq!(line(&vm), Some("Nothing to merge"));

        t.flags.nothing_to_merge = Some("Already fixed in SHOP-31.".into());
        let vm = card(&t);
        assert_eq!(vm.hover.status, "Done \u{b7} nothing to merge");
        assert_eq!(
            line(&vm),
            Some("Nothing to merge \u{b7} already fixed in SHOP-31")
        );

        // "Done, don't merge" with commits on the branch.
        t.flags.nothing_to_merge = None;
        let vm = card(&t);
        assert_eq!(flag_of(&vm), Some("Done"));
        assert_eq!(vm.hover.status, "Done \u{b7} not merged");
        assert_eq!(line(&vm), Some("finished without merging"));
    }

    /// With one tool connected the same cards show no avatar and name no tool beside the agent (d0086): the model's
    /// hover reads "Old GPT · gpt-5.4 …".
    #[test]
    fn one_tool_connected_shows_no_avatar() {
        for v in card_fixtures::tool_variants() {
            let one = CardExtras {
                several_tools: false,
                ..v.extras.clone()
            };
            let vm = CardViewModel::from(&v.ticket, &one, NOW);
            assert_eq!(vm.avatar, None, "{}", v.name);
            let two = CardViewModel::from(&v.ticket, &v.extras, NOW);
            assert_eq!(vm.flag, two.flag, "{}", v.name);
            assert_eq!(vm.footer, two.footer, "{}", v.name);
        }
        let (t, x) = card_fixtures::tool_variants()
            .into_iter()
            .find(|v| v.name == "Model unavailable")
            .map(|v| (v.ticket, v.extras))
            .unwrap();
        let vm = CardViewModel::from(
            &t,
            &CardExtras {
                several_tools: false,
                ..x
            },
            NOW,
        );
        assert_eq!(
            vm.situation.unwrap().hovers[0].title,
            "Codex \u{b7} gpt-5.4 is no longer in Codex\u{2019}s list"
        );
    }

    /// A hold shows only where its role waits: the Developer's waiting to begin, the Validator's in Dev; a needs-you
    /// state still wins the head, and the user's own move says nothing; a move says nothing once it no longer runs.
    #[test]
    fn holds_and_moves_show_where_they_apply() {
        use otaq_core::agent_tools::Tool;
        use otaq_core::agents::HoldReason as H;
        let developer = card_fixtures::hold(
            Role::Developer,
            H::ToolUnavailable,
            Tool::Codex,
            None,
            "Standard",
        );
        let x = CardExtras {
            several_tools: true,
            agents: AgentFacts {
                holds: vec![developer],
                ..card_fixtures::named("Standard")
            },
            ..main_project()
        };
        for status in [Status::Queued, Status::Held, Status::WaitingForSlot] {
            let vm = CardViewModel::from(&ticket("SHOP-36", "Cache", status), &x, NOW);
            assert_eq!(flag_of(&vm), Some(CANT_START), "{status}");
            assert_eq!(
                line(&vm),
                Some("The stage\u{2019}s model can\u{2019}t run: Codex isn\u{2019}t available"),
                "{status}"
            );
        }
        for status in [Status::Backlog, Status::Working, Status::WaitingForYou] {
            let vm = CardViewModel::from(&ticket("SHOP-36", "Cache", status), &x, NOW);
            assert_ne!(flag_of(&vm), Some(CANT_START), "{status}");
        }
        // A validator's hold while the developer's agent asks: the question wins the head, the hold joins the line.
        let validator = card_fixtures::hold(
            Role::Validator,
            H::ToolLimit,
            Tool::Copilot,
            None,
            "Verifier",
        );
        let x = CardExtras {
            agents: AgentFacts {
                holds: vec![validator],
                ..card_fixtures::named("Standard")
            },
            question: Some("Which Stripe API version?".into()),
            ..x
        };
        let vm = CardViewModel::from(&ticket("SHOP-33", "Shipping", Status::AsksYou), &x, NOW);
        assert_eq!(flag_of(&vm), Some("Asks you"));
        assert_eq!(
            line(&vm),
            Some("Which Stripe API version? \u{b7} GitHub Copilot limit")
        );
        // The held round of a validator at its tool's limit waits as "Waiting for limit reset" (T-0357): the hold's
        // words, neutral.
        let vm = CardViewModel::from(
            &ticket("SHOP-33", "Shipping", Status::WaitingForLimitReset),
            &x,
            NOW,
        );
        assert_eq!(flag_of(&vm), Some("At limit"));
        assert_eq!(line(&vm), Some("GitHub Copilot limit"));
        assert_eq!(
            vm.footer.unwrap().action.unwrap().kind,
            CardActionKind::EditFlow
        );
    }

    /// The swapped model changes nothing on the card (*Swapped model · not on the card*): only the avatar's hover
    /// says the model that ran.
    #[test]
    fn a_swapped_model_leaves_the_card_unchanged() {
        let v = card_fixtures::tool_variants()
            .into_iter()
            .find(|v| v.name.starts_with("Swapped"))
            .unwrap();
        let asked = CardExtras {
            validator: Some(ToolAvatarView::of(AvatarTool::Copilot, Some("gpt-5.5"))),
            ..v.extras.clone()
        };
        let ran = CardViewModel::from(&v.ticket, &v.extras, NOW);
        let would = CardViewModel::from(&v.ticket, &asked, NOW);
        assert_eq!(
            ran.avatar.as_ref().unwrap().hover,
            "GitHub Copilot \u{b7} auto"
        );
        assert_eq!(
            CardViewModel {
                avatar: None,
                ..ran
            },
            CardViewModel {
                avatar: None,
                ..would
            }
        );
    }

    /// `board.agents` reaches the card (T-0362): avatars only with two tools connected; the running session's tool
    /// and model, else a held role's tool; the head follows whoever has the turn.
    #[test]
    fn the_board_brings_tools_and_holds() {
        use otaq_core::agent_tools::Tool;
        use otaq_core::agents::facts::{CardAgents, RunsOnTool};
        let card = CardAgents {
            key: "SHOP-29".parse().unwrap(),
            running_developer: Some("Standard".into()),
            running_validator: Some("Verifier".into()),
            running_developer_on: Some(RunsOnTool {
                tool: Tool::Codex,
                model: None,
                passed: None,
            }),
            running_validator_on: Some(RunsOnTool {
                tool: Tool::Copilot,
                model: Some("auto".into()),
                passed: Some("gpt-5.5".into()),
            }),
            holds: Vec::new(),
            starts: None,
            refused_stage: None,
            stage_agent: None,
            at_check: false,
            skips: Vec::new(),
        };
        let board = |connected: Vec<Tool>| BoardAgents {
            cards: vec![card.clone()],
            connected,
        };
        let key: TicketKey = "SHOP-29".parse().unwrap();
        let x = main_project().with_agents(&board(vec![Tool::Claude, Tool::Codex]), &key);
        assert!(x.several_tools);
        assert_eq!(x.agents.developer_on, card.running_developer_on);
        assert_eq!(x.developer.as_ref().unwrap().hover, "Codex");
        assert_eq!(
            x.validator.as_ref().unwrap().hover,
            "GitHub Copilot \u{b7} auto"
        );
        let head = |status, x: &CardExtras| {
            CardViewModel::from(&ticket("SHOP-29", "Coupon field", status), x, NOW)
                .avatar
                .map(|a| a.letters)
        };
        assert_eq!(head(Status::Checking, &x).as_deref(), Some("CP"));
        assert_eq!(head(Status::Working, &x).as_deref(), Some("CX"));
        // One tool connected, or an older service that sends none: no avatar.
        for connected in [vec![Tool::Claude], Vec::new()] {
            let one = main_project().with_agents(&board(connected), &key);
            assert!(!one.several_tools);
            assert_eq!(head(Status::Checking, &one), None);
        }
        // A card the board doesn't list keeps its extras.
        let other: TicketKey = "SHOP-1".parse().unwrap();
        assert_eq!(
            main_project()
                .with_agents(&board(vec![Tool::Claude]), &other)
                .agents,
            AgentFacts::default()
        );
    }

    /// C3c (the maintainer's 2026-11-17 choice under UX-65): while a check that ended without passing holds the ticket
    /// (No result, failed out of rounds), the card and its head name the check stage's tool, not the developer's live
    /// session; once the ticket works again it names the developer.
    #[test]
    fn a_card_held_at_its_check_names_the_checks_tool() {
        use crate::view_models::card_page::TicketCardView;
        use otaq_core::agent_tools::Tool;
        use otaq_core::agents::facts::{CardAgents, RunsOnTool};
        let card = CardAgents {
            key: "SHOP-4".parse().unwrap(),
            running_developer: Some("Claude Code".into()),
            running_validator: None,
            running_developer_on: Some(RunsOnTool {
                tool: Tool::Claude,
                model: Some("claude-opus-5-5".into()),
                passed: None,
            }),
            running_validator_on: None,
            holds: Vec::new(),
            starts: None,
            refused_stage: Some("validate".into()),
            stage_agent: Some("Codex".into()),
            at_check: false,
            skips: Vec::new(),
        };
        let key: TicketKey = "SHOP-4".parse().unwrap();
        let x = main_project().with_agents(
            &BoardAgents {
                cards: vec![card],
                connected: vec![Tool::Claude, Tool::Codex],
            },
            &key,
        );
        let face = |status| {
            let t = ticket("SHOP-4", "Fix the broken docs link", status);
            let view = TicketCardView::of(&t, &x, NOW);
            let head = CardViewModel::from(&t, &x, NOW).avatar.map(|a| a.letters);
            (view.who, head)
        };
        for status in [Status::CheckNoResult, Status::CheckFailed] {
            assert_eq!(
                face(status),
                (Some("Codex".to_owned()), Some("CX".to_owned())),
                "{status:?}"
            );
        }
        assert_eq!(
            face(Status::Working),
            (Some("Claude Code".to_owned()), Some("CC".to_owned()))
        );
    }

    /// C3c: a ticket is the check's while it is in an agent check stage of its flow, whatever its status; not in an
    /// Agent stage, a check of yours, or waiting before a stage.
    #[test]
    fn a_ticket_in_an_agent_check_stage_is_the_checks() {
        use otaq_core::agents::facts::at_agent_check;
        use otaq_core::domain::Place;
        let flow = &otaq_core::flow::default_file().flow;
        let mut t = ticket(
            "SHOP-3",
            "Fix the broken docs link",
            Status::WaitingForLimitReset,
        );
        let at = |t: &Ticket, place: Place| {
            let mut t = t.clone();
            t.place = place;
            at_agent_check(&t, flow)
        };
        assert!(at(&t, Place::InStage("validate".into())));
        t.status = Status::Working;
        assert!(!at(&t, Place::InStage("dev".into())));
        assert!(!at(&t, Place::InStage("review".into())), "a check of yours");
        assert!(!at(&t, Place::Waiting(Some("dev".into()))));
    }

    /// C3c follow-up (Windows VM, R7): in an agent check stage a checker waiting for its tool's plan limit (or
    /// interrupted) names the check's tool ("CX Codex"), not the developer's live session; the developer asking there
    /// while the check runs (Needs you, Asks you, Idle) and the same ticket back in Dev name the developer.
    #[test]
    fn a_check_waiting_for_its_tools_limit_names_the_checks_tool() {
        use crate::view_models::card_page::TicketCardView;
        use otaq_core::agent_tools::Tool;
        use otaq_core::agents::facts::{CardAgents, RunsOnTool};
        let at_validate = CardAgents {
            key: "SHOP-3".parse().unwrap(),
            running_developer: Some("Claude Code".into()),
            running_validator: Some("Codex".into()),
            running_developer_on: Some(RunsOnTool {
                tool: Tool::Claude,
                model: None,
                passed: None,
            }),
            running_validator_on: Some(RunsOnTool {
                tool: Tool::Codex,
                model: Some("gpt-5.5".into()),
                passed: None,
            }),
            holds: Vec::new(),
            starts: None,
            refused_stage: None,
            stage_agent: Some("Codex".into()),
            at_check: true,
            skips: Vec::new(),
        };
        let in_dev = CardAgents {
            running_validator: None,
            running_validator_on: None,
            stage_agent: Some("Claude Code".into()),
            at_check: false,
            ..at_validate.clone()
        };
        let key: TicketKey = "SHOP-3".parse().unwrap();
        let face = |card: &CardAgents, status| {
            let x = main_project().with_agents(
                &BoardAgents {
                    cards: vec![card.clone()],
                    connected: vec![Tool::Claude, Tool::Codex],
                },
                &key,
            );
            let t = ticket("SHOP-3", "Fix the broken docs link", status);
            let view = TicketCardView::of(&t, &x, NOW);
            let head = CardViewModel::from(&t, &x, NOW).avatar.map(|a| a.letters);
            (view.who, head)
        };
        let codex = (Some("Codex".to_owned()), Some("CX".to_owned()));
        let claude = (Some("Claude Code".to_owned()), Some("CC".to_owned()));
        for status in [
            Status::WaitingForLimitReset,
            Status::Interrupted,
            Status::Checking,
        ] {
            assert_eq!(face(&at_validate, status), codex, "{status:?}");
        }
        // The developer asking while its check runs (its prompt or question; the place stays Validate): Claude Code.
        for status in [Status::NeedsYou, Status::AsksYou, Status::Idle] {
            assert_eq!(face(&at_validate, status), claude, "{status:?}");
        }
        for status in [Status::Working, Status::WaitingForLimitReset] {
            assert_eq!(face(&in_dev, status), claude, "{status:?}");
        }
    }

    /// A-9, UX-65: a card names the tool where it named the agent ("Claude Code · 26m"), and the model stays off
    /// the card, a session an older agent started included; the checker's tool while it checks, the tool a waiting
    /// ticket starts on; with one tool connected it names none (d0086).
    #[test]
    fn a_working_card_names_its_tool_not_its_model() {
        use crate::view_models::card_page::TicketCardView;
        use otaq_core::agent_tools::Tool;
        use otaq_core::agents::ModelRef;
        use otaq_core::agents::facts::{CardAgents, CardStart, RunsOnTool};
        let card = CardAgents {
            key: "SHOP-27".parse().unwrap(),
            running_developer: Some("Strong".into()),
            running_validator: Some("Codex".into()),
            running_developer_on: Some(RunsOnTool {
                tool: Tool::Claude,
                model: Some("claude-opus-5-5".into()),
                passed: Some("opus".into()),
            }),
            running_validator_on: Some(RunsOnTool {
                tool: Tool::Codex,
                model: Some("gpt-5.5".into()),
                passed: None,
            }),
            holds: Vec::new(),
            starts: None,
            refused_stage: None,
            stage_agent: Some("Claude Code".into()),
            at_check: false,
            skips: Vec::new(),
        };
        let board = |card: &CardAgents, connected: Vec<Tool>| BoardAgents {
            cards: vec![card.clone()],
            connected,
        };
        let key: TicketKey = "SHOP-27".parse().unwrap();
        let both = vec![Tool::Claude, Tool::Codex];
        let x = main_project().with_agents(&board(&card, both.clone()), &key);
        let face = |status, x: &CardExtras| {
            let mut t = ticket("SHOP-27", "Wishlist share link", status);
            t.status_since = Some(NOW - 26 * 60_000);
            let view = TicketCardView::of(&t, x, NOW);
            [view.who, view.time.map(|t| t.text)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" \u{b7} ")
        };
        assert_eq!(face(Status::Working, &x), "Claude Code \u{b7} 26m");
        assert_eq!(face(Status::Checking, &x), "Codex \u{b7} 26m");
        // Waiting before its stage: the tool it starts on.
        let waiting = CardAgents {
            running_developer: None,
            running_developer_on: None,
            running_validator: None,
            running_validator_on: None,
            starts: Some(CardStart {
                stage: "Dev".into(),
                agent: "Codex".into(),
                model: Some(ModelRef {
                    tool: Tool::Codex,
                    model: Some("gpt-5.5".into()),
                }),
            }),
            ..card.clone()
        };
        let w = main_project().with_agents(&board(&waiting, both), &key);
        let mut t = ticket("SHOP-27", "Wishlist share link", Status::Queued);
        t.place = otaq_core::domain::Place::Waiting(None);
        assert_eq!(who(&t, Status::Queued, &w).as_deref(), Some("Codex"));
        // One tool connected: nobody is named.
        let one = main_project().with_agents(&board(&card, vec![Tool::Claude]), &key);
        assert_eq!(face(Status::Working, &one), "26m");
    }

    /// A hand-off typed in that the agent hasn't picked up (d0118): the one line says what it waits for, in the
    /// neutral tone, in place of the working line; once picked up the card reads as before.
    #[test]
    fn a_hand_off_waiting_for_the_agent_replaces_the_working_line() {
        let words = [
            (HandOffKind::SendBack, "Sent back"),
            (HandOffKind::MergeConflict, "Merge conflict"),
            (HandOffKind::MergeCheck, "Merge check failed"),
            (HandOffKind::OpenPr, "Open PR"),
            (HandOffKind::Push, "Push to PR"),
        ];
        for (kind, label) in words {
            let status = match kind {
                HandOffKind::MergeConflict | HandOffKind::MergeCheck => Status::MergeConflictFixing,
                _ => Status::Working,
            };
            let mut t = ticket("SHOP-18", "Login redirect", status);
            t.flags.hand_off = Some(kind);
            let vm = card(&t);
            let one = vm.one_line.line.as_ref().unwrap();
            assert_eq!(
                one.text,
                format!("{label} \u{b7} waiting for the agent to pick it up"),
                "{kind:?}"
            );
            assert_eq!(one.tone, Tone::Secondary, "{kind:?}");
            assert_eq!(one.dot, Palette::Queued, "{kind:?}");
            assert_eq!(vm.one_line.edge, None, "{kind:?}: not the user's turn");

            t.flags.hand_off = None;
            let one = card(&t).one_line.line.unwrap();
            assert!(
                !one.text.contains("waiting for the agent"),
                "{kind:?}: {}",
                one.text
            );
        }
        // Only while its agent is at it.
        let mut t = ticket("SHOP-18", "Login redirect", Status::WaitingForYou);
        t.flags.hand_off = Some(HandOffKind::SendBack);
        assert!(
            !card(&t)
                .one_line
                .line
                .is_some_and(|l| l.text.contains("waiting for the agent"))
        );
    }
}
