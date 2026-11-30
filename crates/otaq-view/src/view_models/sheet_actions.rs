//! The sheet's action bar for each state (UI-04, TKT-08; brief 05, *05 · Ticket side panel → Action bar · every
//! state*; d0015, d0018, d0033, d0052, d0060).
//!
//! The primary button is always the one thing that unblocks the ticket. Actions whose features arrive in later
//! milestones are listed here with the ticket that enables them and stay **hidden** (not disabled) until then.

use otaq_core::agents::facts::TicketAgents;
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::Status;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::icons::IconName;
use crate::view_models::delete;
use crate::view_models::menu::MenuItem;
use crate::view_models::{card, card_menu};

/// A button of the action bar. `SheetAction` on the page, which sends it back to do it (T-0222).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "SheetAction")]
pub enum Action {
    /// Backlog → Dev (⌘D).
    Start,
    Edit,
    /// Shows Session → Agent, where typing goes to the agent: labelled for that (Q467); the Shell is the tab beside it.
    OpenTerminal,
    /// A hand-off the agent hasn't picked up (d0118): types it again, as the user's click (d0048).
    SendAgain,
    /// Run (M9, T-0134).
    Run,
    /// Needs-you family: the Terminal tab, focused.
    AnswerInTerminal,
    /// Queued and waiting for a parent: show the first parent in the sheet.
    ViewParent,
    /// Interrupted (T-0121).
    Resume,
    /// Resume failed: the same resume again (REC-03).
    RetryResume,
    /// Resume failed: a new conversation in the same worktree, after a confirmation (REC-03).
    StartFromScratch,
    /// Start interrupted (T-0063).
    RetryStart,
    /// Ready for Review on the default flow, a To deliver ticket: the delivery choices
    /// (M6, T-0095).
    Approve,
    /// Every human check (M6, T-0094; d0093, d0131): the Send back dialog, to the stage the check's fails go to.
    SendBack,
    /// A human check in another flow (FLW-14): its Pass moves it on, or offers the delivery choices when a click
    /// Delivery comes next. Labelled Approve (d0093).
    Pass,
    /// PR open (FLW-16): the "Send SHOP-26 back with PR comments?" dialog.
    SendBackPr,
    /// PR open (M10, T-0150).
    OpenPrInBrowser,
    MarkMerged,
    MarkClosed,
    /// Done (M6, T-0091).
    ViewDiff,
    /// Closed (M6, T-0106).
    Reopen,
    /// Validating…: the Terminal tab on the validator's side (d0063, T-0237).
    OpenValidator,
    /// Needs you · validator: the turquoise "Answer in terminal · Validator".
    AnswerValidator,
    /// Validation failed N times or ended without a result: Ready for Review without a pass (VAL-07).
    MoveOnAnyway,
    /// Validation failed N times: the findings go to the agent with one more round.
    AnotherRound,
    /// Validation failed N times: the user's note goes with the findings (opens the note box).
    AnswerAgent,
    /// Validation ended without a result: a fresh validator.
    RetryValidation,
    /// Auto-merge stopped: the merge again (AMG-03).
    RetryMerge,
    /// Auto-merge stopped: Ready for Review, not merged again (AMG-04).
    MoveToReview,
    /// A project's git hook refused Approve & merge: the Approve & merge confirmation again, on the message the user
    /// edited, to change it and merge from where it stopped.
    EditMessage,
    /// The project's commit-msg hook refused one of the PR's commit messages: the Approve & open PR dialog again, on
    /// the messages the user edited, to fix it and open the PR from where it stopped.
    EditPrMessages,
    /// The delivery's agent reported a push the remote doesn't have: Push to PR again, which only pushes.
    RetryPush,
    /// Rare, several repos (tuq 136): some repos landed and the rest didn't. The Approve & merge confirmation
    /// again, which prepares and lands only what is left.
    RetryLanding,
    /// A model the tool refused (AGT-05: Start failed, or a check's No result on the model): Edit flow… on that
    /// stage, as the card's (UX-65: the stage says who does it; it replaced Open agent…, d0108 second gap review rule 7).
    EditFlow,
    /// "Merging · running the merge check" (d0120, Q475): the check ends and nothing is merged.
    StopMergeCheck,
    /// "Merging · running your pre-commit hook", "Starting · making its worktree": the git step and its hook end, and
    /// the merge or start leaves things as a refusal does.
    StopGitStep,
}

/// How a button looks. `SheetButtonLook` on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "SheetButtonLook")]
pub enum Look {
    Primary,
    Secondary,
    /// The turquoise "Answer in terminal".
    Attention,
    /// Mark closed.
    Danger,
}

impl Action {
    /// The button's tooltip, where the label alone doesn't say where it goes.
    pub fn tooltip(self) -> Option<&'static str> {
        match self {
            Self::Start => Some("Moves it into the first stage"),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Edit => "Edit",
            Self::OpenTerminal => "Open agent session",
            Self::SendAgain => "Send again",
            Self::Run => "Run",
            Self::AnswerInTerminal => "Answer in terminal",
            Self::ViewParent => "View parent",
            Self::Resume => "Resume",
            Self::RetryResume => "Retry",
            Self::StartFromScratch => "Start from scratch",
            Self::RetryStart => "Retry start",
            Self::Approve => "Approve & merge",
            Self::SendBack => SEND_BACK,
            Self::Pass => APPROVE,
            Self::SendBackPr => crate::view_models::card::SEND_BACK_WITH_PR_COMMENTS,
            Self::OpenPrInBrowser => "Open PR in browser",
            Self::MarkMerged => "Mark merged",
            Self::MarkClosed => "Mark closed",
            Self::ViewDiff => "View diff",
            Self::Reopen => "Reopen",
            Self::OpenValidator => "Open terminal \u{b7} Checker",
            Self::AnswerValidator => "Answer in terminal \u{b7} Checker",
            Self::MoveOnAnyway => "Move on anyway",
            Self::AnotherRound => "Give it another round",
            Self::AnswerAgent => "Answer the agent\u{2026}",
            Self::RetryValidation => "Retry validation",
            Self::RetryMerge => "Retry merge",
            Self::MoveToReview => "Move to Review",
            Self::EditMessage => "Edit message and retry",
            Self::EditPrMessages => "Edit messages and retry",
            Self::RetryPush => "Retry push",
            Self::RetryLanding => "Retry",
            Self::EditFlow => crate::view_models::card::EDIT_FLOW,
            Self::StopMergeCheck | Self::StopGitStep => crate::view_models::card::STOP,
        }
    }

    pub fn icon(self) -> Option<IconName> {
        Some(match self {
            Self::Start => IconName::Play,
            Self::Edit => IconName::Pencil,
            Self::OpenTerminal
            | Self::AnswerInTerminal
            | Self::OpenValidator
            | Self::AnswerValidator => IconName::SquareTerminal,
            // *Action bar · every state → Validation failed 3 times, … ended without a result, Auto-merge stopped*.
            Self::MoveOnAnyway | Self::MoveToReview => IconName::Eye,
            Self::AnotherRound
            | Self::RetryValidation
            | Self::RetryMerge
            | Self::RetryPush
            | Self::RetryLanding => IconName::RotateCcw,
            Self::EditMessage | Self::EditPrMessages => IconName::Pencil,
            Self::AnswerAgent => IconName::MessageSquare,
            Self::SendAgain => IconName::Send,
            Self::Run => IconName::Play,
            Self::ViewParent => IconName::Link2,
            Self::Resume => IconName::Play,
            // Resume failed: Retry and Start from scratch (*16 → Resume · in progress → resumed → failed*).
            Self::RetryResume => IconName::RefreshCw,
            Self::RetryStart | Self::StartFromScratch => IconName::RotateCcw,
            Self::SendBack | Self::SendBackPr => IconName::Undo2,
            Self::OpenPrInBrowser => IconName::ExternalLink,
            Self::MarkMerged => IconName::GitMerge,
            Self::ViewDiff => IconName::FileDiff,
            Self::Reopen => IconName::RotateCcw,
            Self::StopMergeCheck | Self::StopGitStep => IconName::Square,
            // *05 → Start failed on the model*, *No result: the validator's model*: labels only.
            Self::Approve | Self::Pass | Self::MarkClosed | Self::EditFlow => {
                return None;
            }
        })
    }

    /// `None` when it works in this build; otherwise the ticket that wires it (until then it is hidden).
    pub fn arrives_with(self) -> Option<&'static str> {
        match self {
            Self::Start
            | Self::Edit
            | Self::OpenTerminal
            | Self::SendAgain
            | Self::AnswerInTerminal
            | Self::ViewParent
            | Self::RetryStart
            | Self::ViewDiff
            | Self::SendBack
            | Self::Pass
            | Self::SendBackPr
            | Self::Approve => None,
            Self::Run => Some("T-0134"),
            Self::Resume | Self::RetryResume | Self::StartFromScratch => None,
            Self::OpenPrInBrowser | Self::MarkMerged | Self::MarkClosed => None,
            Self::Reopen => None,
            Self::EditFlow | Self::StopMergeCheck | Self::StopGitStep => None,
            Self::OpenValidator
            | Self::AnswerValidator
            | Self::MoveOnAnyway
            | Self::AnotherRound
            | Self::AnswerAgent
            | Self::RetryValidation
            | Self::RetryMerge
            | Self::MoveToReview
            | Self::EditMessage
            | Self::EditPrMessages
            | Self::RetryPush
            | Self::RetryLanding => None,
        }
    }
}

/// What Send again types, as the unsent-text question names it: "The hand-off again (Sent back)".
pub fn send_again_sending(kind: otaq_core::domain::HandOffKind) -> String {
    format!("The hand-off again ({})", card::hand_off_label(kind))
}

/// A human check's Approve (d0093; Pass in the decisions and the CLI, FLW-14).
pub const APPROVE: &str = "Approve";
/// Send back where the stage isn't named: the dialog it opens names it ("Send back to Product spec", d0093).
pub const SEND_BACK: &str = "Send back\u{2026}";

/// A human check's Approve (d0093; DEC-05, d0084): "Approve", or "Approve · keeps 1 decision" / "Approve · keeps 3
/// decisions" while the review has open recorded decisions.
pub fn approve_label(open_decisions: u32) -> String {
    match open_decisions {
        0 => APPROVE.to_owned(),
        1 => "Approve \u{b7} keeps 1 decision".to_owned(),
        n => format!("Approve \u{b7} keeps {n} decisions"),
    }
}

/// With open decisions Local merge / Open PR move into the ▾ menu, so the button opens that choice instead of the
/// Local merge confirmation.
pub fn approve_opens_menu(open_decisions: u32) -> bool {
    open_decisions > 0
}

/// The bar's buttons for a ticket on the default flow (its Validate not skippable), in order, with how each looks.
/// Includes the ones that arrive later.
pub fn all_buttons(ticket: &Ticket) -> Vec<(Action, Look)> {
    all_buttons_in(ticket, false, false)
}

/// [`all_buttons`] in a flow that isn't the default's shape (`custom`, `flow_columns::keeps_default_look`): a human
/// check's Approve is its Pass there (FLW-14), which moves it on; on the default flow it opens the delivery choices.
/// Every human check offers Send back (d0093). Every flow offers Send back with PR comments on an open PR (FLW-16).
/// Move on anyway after no result only on a check the flow marks skippable (`skippable`,
/// [`otaq_core::flow::engine::user_may_move_past`]); a check that ran out of rounds can always be sent on.
pub fn all_buttons_in(ticket: &Ticket, custom: bool, skippable: bool) -> Vec<(Action, Look)> {
    use Action as A;
    use Look::*;
    let s = ticket.status;
    // While Local merge runs the Merge check, Stop is all there is to do (d0120): the merge finishes on its own.
    if ticket.flags.merge_check == Some(otaq_core::domain::MergeCheckState::Running) {
        return vec![(A::StopMergeCheck, Secondary)];
    }
    // While a merge or a start runs a git step, Stop is all there is to do (none once the target moves).
    if ticket
        .flags
        .git
        .as_ref()
        .is_some_and(|git| git.step.is_none_or(otaq_core::git::GitStep::stoppable))
    {
        return vec![(A::StopGitStep, Secondary)];
    }
    // A hand-off typed in that the agent hasn't picked up (d0118): Send again first.
    if card::pending_hand_off(ticket, s).is_some() {
        let mut bar = vec![(A::SendAgain, Primary), (A::OpenTerminal, Secondary)];
        if s == Status::Working {
            bar.push((A::Run, Secondary));
        }
        return bar;
    }
    // A session's prompt shown without changing the ticket's status: Answer in terminal first, and every action the
    // ticket has where it waits stays as it is.
    if ticket.session_prompt().is_some() {
        let mut plain = ticket.clone();
        plain.flags.session_prompt = None;
        let mut bar = all_buttons_in(&plain, custom, skippable);
        bar.retain(|(action, _)| *action != A::AnswerInTerminal);
        bar.insert(0, (A::AnswerInTerminal, Secondary));
        return bar;
    }
    // A hook refused the merge or a PR's commit message, or the push didn't land: the ticket waits where it was
    // (Review, To deliver) and its retry leads, the merge or the PR dialog again on the user's kept edits, or Push to
    // PR again. Send back and Run stay as in Review.
    if let Some(stop) = ticket.stopped_in_place() {
        let retry = match stop {
            otaq_core::domain::AutoMergeStop::PushNotLanded => A::RetryPush,
            otaq_core::domain::AutoMergeStop::PartlyLanded => A::RetryLanding,
            _ if card::refused_pr_message(ticket) => A::EditPrMessages,
            _ => A::EditMessage,
        };
        let mut bar = vec![(retry, Primary)];
        if s == Status::WaitingForYou {
            bar.push((A::SendBack, Secondary));
        }
        bar.push((A::Run, Secondary));
        return bar;
    }
    match s {
        Status::Backlog => vec![(A::Start, Primary), (A::Edit, Secondary)],
        Status::Parked => vec![(A::Start, Primary), (A::Edit, Secondary)],
        // Held because the base diverged: once pushed or pulled, Retry start (d0059).
        Status::Held
            if ticket
                .start_problem
                .as_ref()
                .is_some_and(|p| p.step == otaq_core::domain::StartStep::SyncBase) =>
        {
            vec![(A::RetryStart, Primary), (A::Edit, Secondary)]
        }
        Status::Queued | Status::WaitingForSlot | Status::Held | Status::ParentClosed => {
            let mut bar = vec![(A::Edit, Secondary)];
            if !ticket.depends_on.is_empty() {
                bar.push((A::ViewParent, Secondary));
            }
            bar
        }
        // Start failed on the model (update Y §3): Edit flow…, and Retry start beside it.
        Status::StartInterrupted if card::start_refusal(ticket).is_some() => {
            vec![(A::EditFlow, Primary), (A::RetryStart, Secondary)]
        }
        Status::StartInterrupted => vec![(A::RetryStart, Primary)],
        Status::Working | Status::WorkingInBackground | Status::WaitingForLimitReset => {
            vec![(A::OpenTerminal, Secondary), (A::Run, Secondary)]
        }
        // Its tool stopped on an error: once the cause is fixed (signed in), Resume has the agent go on.
        Status::Idle if otaq_core::signals::stopped_on_error(ticket).is_some() => {
            vec![(A::Resume, Primary), (A::AnswerInTerminal, Secondary)]
        }
        Status::AsksYou | Status::NeedsYou | Status::Idle => vec![(A::AnswerInTerminal, Attention)],
        Status::Interrupted => vec![(A::Resume, Primary)],
        // *16 → Resume · in progress → resumed → failed*: Start from scratch is the primary, Retry beside it.
        Status::ResumeFailed => vec![(A::RetryResume, Secondary), (A::StartFromScratch, Primary)],
        // Your check (FLW-14, d0093): Pass offers today's delivery choices when a click Delivery comes next. Run tries
        // the change, as during Dev (d0125); it brings a set-aside build back first.
        Status::WaitingForYou if custom => vec![
            (A::Pass, Primary),
            (A::SendBack, Secondary),
            (A::Run, Secondary),
        ],
        Status::WaitingForYou => vec![
            (A::Approve, Primary),
            (A::SendBack, Secondary),
            (A::Run, Secondary),
        ],
        // Waits for the Delivery click (not on the default flow): Local merge or Open PR; Run too (d0125).
        Status::ToDeliver => vec![(A::Approve, Primary), (A::Run, Secondary)],
        // Several repos' PRs (tuq 136): each PR's row on Overview has its own marks, and the section Mark all merged;
        // the bar keeps Send back with PR comments, which takes every PR's comments.
        Status::PrOpen if crate::view_models::ticket_repos::prs_per_repo(ticket) => {
            vec![(A::SendBackPr, Secondary)]
        }
        Status::PrOpen => vec![
            (A::OpenPrInBrowser, Secondary),
            (A::SendBackPr, Secondary),
            (A::MarkMerged, Primary),
            (A::MarkClosed, Danger),
        ],
        Status::Merged | Status::MergedInto => vec![(A::ViewDiff, Secondary)],
        Status::ClosedNotMerged => vec![(A::Reopen, Secondary)],
        // The M12 rows (d0063, d0064): Stop this check and Skip this check are in the "…" menu.
        Status::Checking => vec![(A::OpenValidator, Secondary), (A::Run, Secondary)],
        Status::CheckerNeedsYou => vec![(A::AnswerValidator, Attention)],
        Status::CheckFailed => vec![
            (A::MoveOnAnyway, Primary),
            (A::AnotherRound, Secondary),
            (A::AnswerAgent, Secondary),
        ],
        // No result on the validator's model: Edit flow… first, then today's two.
        Status::CheckNoResult if card::validator_refusal(ticket).is_some() => {
            let mut bar = vec![(A::EditFlow, Primary), (A::RetryValidation, Secondary)];
            if skippable {
                bar.push((A::MoveOnAnyway, Secondary));
            }
            bar
        }
        Status::CheckNoResult if skippable => {
            vec![(A::RetryValidation, Primary), (A::MoveOnAnyway, Secondary)]
        }
        Status::CheckNoResult => vec![(A::RetryValidation, Primary)],
        Status::DeliveryStopped => vec![(A::RetryMerge, Primary), (A::MoveToReview, Secondary)],
        // The agent fixes the Auto-merge conflict in its own terminal.
        Status::MergeConflictFixing => vec![(A::OpenTerminal, Secondary)],
    }
}

/// The callout above the bar when the tool refused a model (AGT-05; *05 → Start failed on the model (SHOP-48)*,
/// *No result: the validator's model (SHOP-29)*): what couldn't run, and the tool's own message in quotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// "Claude Code couldn't run claude-fable-5-1", "The validator couldn't run claude-fable-5-1 · not counted as a
    /// round".
    pub heading: String,
    pub message: String,
    /// Start failed: red; No result: the needs-you family's turquoise (d0077).
    pub error: bool,
}

/// `agents`: the ticket's rows and sessions (`ticket.agents`); the refused Developer session names the model.
pub fn refusal(ticket: &Ticket, agents: Option<&TicketAgents>) -> Option<Refusal> {
    let quoted = |m: &str| format!("\u{201c}{}\u{201d}", m.trim());
    if let Some(message) = card::start_refusal(ticket) {
        return Some(Refusal {
            heading: card::couldnt_run(agents.and_then(refused_model)),
            message: quoted(message),
            error: true,
        });
    }
    let (model, message) = card::validator_refusal(ticket)?;
    Some(Refusal {
        heading: format!(
            "The checker couldn\u{2019}t run {} \u{b7} not counted as a round",
            model.as_deref().unwrap_or("its model")
        ),
        message: quoted(&message),
        error: false,
    })
}

/// The model of the ticket's last ended Developer session (the one the tool refused): the exact model the tool
/// reported, else the model as passed.
fn refused_model(agents: &TicketAgents) -> Option<&str> {
    agents
        .sessions
        .iter()
        .rev()
        .find(|s| s.role == otaq_core::agents::SessionRole::Developer && !s.running)
        .and_then(|s| s.model_ran.as_deref().or(s.model.as_deref()))
}

/// The buttons shown now: the ones whose features exist in this build.
pub fn buttons(ticket: &Ticket) -> Vec<(Action, Look)> {
    all_buttons(ticket)
        .into_iter()
        .filter(|(a, _)| a.arrives_with().is_none())
        .collect()
}

pub const EDIT_TICKET: &str = "edit-ticket";
pub const COPY_BRANCH: &str = "copy-branch";
/// Ask Noyan about this: Noyan's panel opens on a new conversation whose box is addressed to the ticket
/// ([`ask_noyan_draft`]). No agent starts before the user's first words; earlier conversations continue from the
/// panel's switcher.
pub const ASK_NOYAN: &str = "ask-noyan";

/// The start of Ask Noyan about this's first message: "About SHOP-19: ", the user's words after it.
pub fn ask_noyan_draft(key: &impl std::fmt::Display) -> String {
    format!("About {key}: ")
}
pub const STOP_VALIDATION: &str = "stop-validation";
pub const SKIP_TO_REVIEW: &str = "skip-to-review";

/// Validating… and Needs you · validator: the validator runs (VAL-06).
pub fn validating(ticket: &Ticket) -> bool {
    matches!(ticket.status, Status::Checking | Status::CheckerNeedsYou)
}

/// The "…" menu: Stop this check, and Skip this check on a check the flow marks skippable (`skippable`), while it
/// validates (d0063), then Edit ticket… (Overview turns into the form), Ask Noyan about this, Pin / Unpin, Copy branch
/// name, Move to next stage… (unavailable while the agent works, saying so), Close ticket…, and Delete… (only for
/// never-started tickets, saying why otherwise). The attach command is on Session's strip, not here.
pub fn menu(ticket: &Ticket, has_branch: bool, skippable: bool) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if validating(ticket) {
        items.push(
            MenuItem::new(STOP_VALIDATION, "Stop this check")
                .icon(IconName::Square)
                .hint("round not counted"),
        );
        if skippable {
            items.push(
                MenuItem::new(SKIP_TO_REVIEW, "Skip this check")
                    .icon(IconName::SkipForward)
                    .hint("delivered without this check"),
            );
        }
    }
    let edit = MenuItem::new(EDIT_TICKET, "Edit ticket\u{2026}").icon(IconName::Pencil);
    items.push(if items.is_empty() {
        edit
    } else {
        edit.separated()
    });
    items.push(MenuItem::new(ASK_NOYAN, "Ask Noyan about this").icon(IconName::Bot));
    let pin = if ticket.flags.is_pinned() {
        MenuItem::new(card_menu::UNPIN, "Unpin").icon(IconName::PinOff)
    } else {
        MenuItem::new(card_menu::PIN, "Pin to top").icon(IconName::Pin)
    };
    items.push(pin);
    if has_branch {
        items.push(MenuItem::new(COPY_BRANCH, "Copy branch name").icon(IconName::GitBranch));
    }
    if let Some(submit) = crate::view_models::close::submit_item(ticket) {
        items.push(submit);
    }
    items.extend(crate::view_models::close::close_item(ticket));
    items.push(delete::menu_item(ticket));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_models::card_fixtures::ticket;
    use Action as A;

    fn shown(status: Status) -> Vec<Action> {
        buttons(&ticket("SHOP-1", "t", status))
            .into_iter()
            .map(|(a, _)| a)
            .collect()
    }

    /// d0120: while Local merge runs the Merge check, the sheet's only button is Stop (Approve can't run twice).
    #[test]
    fn a_running_merge_check_offers_only_stop() {
        for status in [Status::WaitingForYou, Status::ToDeliver] {
            let mut t = ticket("SHOP-1", "t", status);
            t.flags.merge_check = Some(otaq_core::domain::MergeCheckState::Running);
            assert_eq!(buttons(&t), [(A::StopMergeCheck, Look::Secondary)]);
            assert_eq!(
                all_buttons_in(&t, true, false),
                [(A::StopMergeCheck, Look::Secondary)]
            );
        }
        assert_eq!(A::StopMergeCheck.label(), "Stop");
        let mut t = ticket("SHOP-1", "t", Status::MergeConflictFixing);
        t.flags.merge_check = Some(otaq_core::domain::MergeCheckState::Failed);
        assert_eq!(
            buttons(&t),
            [(A::OpenTerminal, Look::Secondary)],
            "the agent fixes it"
        );
    }

    /// While a merge or a start runs a git step (a hook that hangs), Stop is all there is; not once the target moves.
    #[test]
    fn a_running_git_step_offers_only_stop() {
        use otaq_core::domain::{GitOperation, GitProgress};
        use otaq_core::git::GitStep;
        let running = |operation, step| GitProgress {
            operation,
            target: "main".into(),
            step: Some(step),
            earlier: Vec::new(),
            hook: None,
        };
        let mut t = ticket("SHOP-1", "t", Status::WaitingForYou);
        t.flags.git = Some(running(GitOperation::Merge, GitStep::Commit));
        assert_eq!(buttons(&t), [(A::StopGitStep, Look::Secondary)]);
        t.flags.git = Some(running(GitOperation::Merge, GitStep::MoveTarget));
        assert!(!buttons(&t).contains(&(A::StopGitStep, Look::Secondary)));
        let mut t = ticket("SHOP-2", "t", Status::Queued);
        t.flags.git = Some(running(GitOperation::Start, GitStep::AddWorktree));
        assert_eq!(buttons(&t), [(A::StopGitStep, Look::Secondary)]);
        assert_eq!(A::StopGitStep.label(), "Stop");
    }

    fn all(status: Status) -> Vec<(Action, Look)> {
        all_buttons(&ticket("SHOP-1", "t", status))
    }

    /// A session's prompt shown without changing the ticket's status: Answer in terminal comes first, and Review's
    /// Approve and Send back stay as they are.
    #[test]
    fn a_skill_turns_prompt_in_review_adds_answer_in_terminal() {
        let mut t = ticket("SHOP-1", "t", Status::WaitingForYou);
        let review = all_buttons(&t);
        t.flags.session_prompt = Some(otaq_core::domain::SessionPrompt {
            session: "s1".into(),
            prompt: "Run command: git push origin main".into(),
            since: 0,
            turn: otaq_core::domain::PromptTurn::PushToPr,
        });
        let waiting = all_buttons(&t);
        assert_eq!(waiting[0], (Action::AnswerInTerminal, Look::Secondary));
        assert_eq!(waiting[1..], review[..]);
    }

    /// DEC-05: the label for 0, 1 and 3 open decisions; with any, Local merge and Open PR are the ▾ menu's choices.
    #[test]
    fn approve_says_what_it_keeps() {
        use crate::view_models::approve::{ApproveChoice, options};
        assert_eq!(approve_label(0), "Approve");
        assert_eq!(approve_label(1), "Approve \u{b7} keeps 1 decision");
        assert_eq!(approve_label(3), "Approve \u{b7} keeps 3 decisions");
        assert!(
            !approve_opens_menu(0),
            "as before: Local merge's confirmation"
        );
        assert!(approve_opens_menu(1) && approve_opens_menu(3));
        let shop23 = ticket("SHOP-23", "Split user full name", Status::WaitingForYou);
        let menu: Vec<_> = options(
            &shop23,
            "main",
            &[],
            None,
            Some(2),
            &crate::view_models::approve::test_flow(otaq_core::flow::Delivers::Either),
        )
        .into_iter()
        .map(|o| o.choice)
        .collect();
        assert_eq!(
            menu,
            [
                ApproveChoice::LocalMerge,
                ApproveChoice::OpenPr,
                ApproveChoice::MergeInto,
                ApproveChoice::Done,
                ApproveChoice::DoneNotMerged
            ]
        );
    }

    /// Every row of *Action bar · every state*, as designed (later features included).
    /// An agent whose tool stopped on an error: Resume leads (it goes on once signed in), the terminal beside it.
    #[test]
    fn a_tool_error_offers_resume() {
        use Look::*;
        let mut t = ticket("SHOP-1", "Tidy the README", Status::Idle);
        t.signal = Some(otaq_core::board::tickets::AgentSignal {
            text: Some(otaq_core::signals::tool_error_text(
                "authentication_failed",
                Some("Login expired \u{b7} Please run /login"),
            )),
            since: None,
            wakeup_at: None,
        });
        assert_eq!(
            all_buttons(&t),
            [(A::Resume, Primary), (A::AnswerInTerminal, Secondary)]
        );
    }

    #[test]
    fn every_row_of_the_frame() {
        use Look::*;
        assert_eq!(
            all(Status::Backlog),
            [(A::Start, Primary), (A::Edit, Secondary)]
        );
        assert_eq!(
            all(Status::Working),
            [(A::OpenTerminal, Secondary), (A::Run, Secondary)]
        );
        for s in [Status::NeedsYou, Status::AsksYou, Status::Idle] {
            assert_eq!(all(s), [(A::AnswerInTerminal, Attention)]);
        }
        let mut waiting = ticket("SHOP-20", "t", Status::Queued);
        waiting.depends_on = vec!["SHOP-18".parse().unwrap()];
        assert_eq!(
            all_buttons(&waiting),
            [(A::Edit, Secondary), (A::ViewParent, Secondary)]
        );
        assert_eq!(all(Status::Interrupted), [(A::Resume, Primary)]);
        assert_eq!(all(Status::StartInterrupted), [(A::RetryStart, Primary)]);
        assert_eq!(
            all(Status::WaitingForYou),
            [
                (A::Approve, Primary),
                (A::SendBack, Secondary),
                (A::Run, Secondary)
            ]
        );
        assert_eq!(
            all(Status::PrOpen),
            [
                (A::OpenPrInBrowser, Secondary),
                (A::SendBackPr, Secondary),
                (A::MarkMerged, Primary),
                (A::MarkClosed, Danger)
            ]
        );
        assert_eq!(all(Status::Merged), [(A::ViewDiff, Secondary)]);
        assert_eq!(all(Status::ClosedNotMerged), [(A::Reopen, Secondary)]);
    }

    /// d0125: a ticket waiting in a human check or for its delivery click offers Run next to Approve, as during Dev;
    /// an open PR and a merged ticket don't.
    #[test]
    fn run_at_review() {
        use Look::*;
        let review = ticket("SHOP-22", "Offline habits", Status::WaitingForYou);
        assert!(all_buttons(&review).contains(&(A::Run, Secondary)));
        assert!(all_buttons_in(&review, true, false).contains(&(A::Run, Secondary)));
        assert_eq!(
            all(Status::ToDeliver),
            [(A::Approve, Primary), (A::Run, Secondary)]
        );
        for status in [Status::PrOpen, Status::Merged, Status::Backlog] {
            assert!(!all(status).iter().any(|(a, _)| *a == A::Run), "{status}");
        }
    }

    /// FLW-14, FLW-16 (`s03-46`), d0093: in another flow a human check offers Approve (its Pass) · Send back; an
    /// open PR Send back with PR comments on every flow.
    #[test]
    fn other_flows_approve_send_back_and_send_back_pr_comments() {
        use Look::*;
        let custom = |t: &Ticket| all_buttons_in(t, true, false);
        let review = ticket("SHOP-18", "Checkout API", Status::WaitingForYou);
        assert_eq!(
            custom(&review),
            [
                (A::Pass, Primary),
                (A::SendBack, Secondary),
                (A::Run, Secondary)
            ]
        );
        let mut pr = ticket("SHOP-26", "Add sitemap", Status::PrOpen);
        pr.flags.pr_number = Some(481);
        assert_eq!(
            custom(&pr),
            [
                (A::OpenPrInBrowser, Secondary),
                (A::SendBackPr, Secondary),
                (A::MarkMerged, Primary),
                (A::MarkClosed, Danger)
            ]
        );
        assert_eq!(A::Pass.label(), "Approve", "d0093: Pass isn't UI text");
        assert_eq!(A::SendBack.label(), "Send back\u{2026}");
        assert_eq!(A::SendBackPr.label(), "Send back with PR comments");
    }

    #[test]
    fn later_features_are_hidden_not_disabled() {
        assert_eq!(shown(Status::Backlog), [A::Start, A::Edit]);
        assert_eq!(
            shown(Status::Working),
            [A::OpenTerminal],
            "Run comes with M9"
        );
        assert_eq!(shown(Status::WaitingForYou), [A::Approve, A::SendBack]);
        assert_eq!(
            shown(Status::PrOpen),
            [
                A::OpenPrInBrowser,
                A::SendBackPr,
                A::MarkMerged,
                A::MarkClosed
            ],
            "M10, FLW-16"
        );
        assert_eq!(shown(Status::Interrupted), [A::Resume]);
        assert_eq!(
            shown(Status::ResumeFailed),
            [A::RetryResume, A::StartFromScratch]
        );
        assert_eq!(shown(Status::NeedsYou), [A::AnswerInTerminal]);
        assert_eq!(shown(Status::StartInterrupted), [A::RetryStart]);
        // *16 → Resume · in progress → resumed → failed*; Retry start as on the 05 action bar.
        assert_eq!(A::RetryResume.icon(), Some(IconName::RefreshCw));
        assert_eq!(
            buttons(&ticket(
                "BILL-4",
                "Invoice PDF export",
                Status::ResumeFailed
            )),
            [
                (A::RetryResume, Look::Secondary),
                (A::StartFromScratch, Look::Primary)
            ],
            "Start from scratch is the primary"
        );
        assert_eq!(A::StartFromScratch.icon(), Some(IconName::RotateCcw));
        assert_eq!(A::RetryStart.icon(), Some(IconName::RotateCcw));
    }

    #[test]
    fn a_diverged_hold_offers_retry_start() {
        let mut held = ticket("BILL-6", "Invoices", Status::Held);
        assert_eq!(buttons(&held), [(A::Edit, Look::Secondary)]);
        held.start_problem = Some(otaq_core::board::tickets::StartProblem {
            step: otaq_core::domain::StartStep::SyncBase,
            message: "`develop` and `origin/develop` have diverged. Push or pull, then retry"
                .into(),
            hook: None,
        });
        assert_eq!(buttons(&held)[0], (A::RetryStart, Look::Primary));
    }

    #[test]
    fn menu_delete_only_for_never_started() {
        let fresh = ticket("SHOP-21", "Order confirmation email", Status::Backlog);
        let items = menu(&fresh, false, false);
        let delete = items.last().unwrap();
        assert_eq!(delete.label, "Delete…");
        assert!(!delete.disabled);
        assert_eq!(
            delete.hint.as_deref(),
            Some("Never started · nothing on disk")
        );

        let mut started = ticket("SHOP-19", "Price table", Status::Working);
        started.started_at = Some(1);
        let items = menu(&started, true, false);
        let delete = items.last().unwrap();
        assert!(delete.disabled);
        assert_eq!(
            delete.hint.as_deref(),
            Some("Started tickets can only be closed.")
        );
        let labels: Vec<_> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Edit ticket\u{2026}",
                "Ask Noyan about this",
                "Pin to top",
                "Copy branch name",
                "Move to next stage…",
                "Close ticket…",
                "Delete…"
            ]
        );
        assert!(items[4].disabled, "mid-turn");
        assert_eq!(items[4].hint.as_deref(), Some("agent is working"));
        assert_eq!(items[1].id, ASK_NOYAN);
    }

    /// The M12 rows of *Action bar · every state* (d0063, d0064).
    #[test]
    fn the_validation_rows() {
        use Look::*;
        assert_eq!(
            all(Status::Checking),
            [(A::OpenValidator, Secondary), (A::Run, Secondary)]
        );
        assert_eq!(shown(Status::Checking), [A::OpenValidator]);
        assert_eq!(
            all(Status::CheckerNeedsYou),
            [(A::AnswerValidator, Attention)]
        );
        // A check out of rounds is sent on whether or not the flow marks it skippable; after no result, Move on
        // anyway only on a skippable one (not the default flow's Validate).
        let failed = [
            (A::MoveOnAnyway, Primary),
            (A::AnotherRound, Secondary),
            (A::AnswerAgent, Secondary),
        ];
        assert_eq!(all(Status::CheckFailed), failed);
        assert_eq!(all(Status::CheckNoResult), [(A::RetryValidation, Primary)]);
        let skippable = |status| all_buttons_in(&ticket("SHOP-1", "t", status), false, true);
        assert_eq!(skippable(Status::CheckFailed), failed);
        assert_eq!(
            skippable(Status::CheckNoResult),
            [(A::RetryValidation, Primary), (A::MoveOnAnyway, Secondary)]
        );
        assert_eq!(
            all(Status::DeliveryStopped),
            [(A::RetryMerge, Primary), (A::MoveToReview, Secondary)]
        );
        assert_eq!(A::OpenValidator.label(), "Open terminal \u{b7} Checker");
        // It opens the agent's session, not a shell (dogfood #42, Q467).
        assert_eq!(A::OpenTerminal.label(), "Open agent session");
        assert_eq!(A::AnswerAgent.label(), "Answer the agent\u{2026}");
        assert_eq!(A::MoveOnAnyway.icon(), Some(IconName::Eye));
    }

    /// While it validates: Stop this check and Skip this check first; both submit items hidden.
    #[test]
    fn the_menu_while_validating() {
        let mut t = ticket("SHOP-29", "Coupon field", Status::Checking);
        t.started_at = Some(1);
        let items = menu(&t, true, true);
        let labels: Vec<_> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Stop this check",
                "Skip this check",
                "Edit ticket\u{2026}",
                "Ask Noyan about this",
                "Pin to top",
                "Copy branch name",
                "Close ticket…",
                "Delete…"
            ]
        );
        assert_eq!(items[0].hint.as_deref(), Some("round not counted"));
        assert_eq!(
            items[1].hint.as_deref(),
            Some("delivered without this check")
        );
        assert!(items[2].separated);
        let mut idle = ticket("SHOP-19", "Price table", Status::Idle);
        idle.started_at = Some(1);
        let items = menu(&idle, false, false);
        assert_eq!(items[0].label, "Edit ticket\u{2026}");
        assert!(!items[0].separated);
        assert!(
            items
                .iter()
                .any(|i| i.label == "Move to next stage…" && !i.disabled)
        );
        t.status = Status::CheckerNeedsYou;
        assert_eq!(menu(&t, true, true)[0].id, STOP_VALIDATION);
    }

    /// Skip this check only on a check the flow marks skippable: on another (the default flow's Validate) the menu
    /// keeps Stop this check alone.
    #[test]
    fn no_skip_this_check_on_a_check_not_marked_skippable() {
        let mut t = ticket("SHOP-29", "Coupon field", Status::Checking);
        t.started_at = Some(1);
        for status in [Status::Checking, Status::CheckerNeedsYou] {
            t.status = status;
            let items = menu(&t, true, false);
            assert_eq!(items[0].id, STOP_VALIDATION);
            assert!(!items.iter().any(|i| i.id == SKIP_TO_REVIEW), "{status}");
            assert!(
                items[1].separated,
                "Edit ticket… right after Stop this check"
            );
        }
    }

    /// SHOP-48's facts after the refusal: one ended Developer session on Fable test, `fable` → `claude-fable-5-1`.
    fn refused_session() -> TicketAgents {
        use otaq_core::agents::store::SessionAgentRun;
        TicketAgents {
            key: Some("SHOP-48".parse().unwrap()),
            status: Some(Status::StartInterrupted),
            stages: Vec::new(),
            sessions: vec![SessionAgentRun {
                id: "s1".into(),
                role: otaq_core::agents::SessionRole::Developer,
                running: false,
                started_at: 1,
                ended_at: Some(2),
                tool: None,
                runs_for: Some("fable".into()),
                agent_name: Some("Fable test".into()),
                model: Some("fable".into()),
                model_ran: Some("claude-fable-5-1".into()),
                effort: None,
                tokens: None,
                round_outcome: None,
                moved_on: None,
            }],
            tokens: Vec::new(),
            holds: Vec::new(),
            place: None,
            path: Vec::new(),
            runs: Vec::new(),
            choices: Vec::new(),
        }
    }

    /// AGT-05, update Y §3, UX-65: Start failed on the model offers Edit flow… (on that stage, as the card's) and
    /// Retry start; No result on the validator's model Edit flow…, Retry validation and (on a check the flow marks
    /// skippable) Move on anyway; each with its callout.
    #[test]
    fn a_refused_model_opens_edit_flow() {
        use crate::view_models::card_fixtures::{MODEL_ISSUE_MESSAGE, agent_variants};
        let fixture = |name: &str| {
            agent_variants()
                .into_iter()
                .find(|v| v.name == name)
                .unwrap()
                .ticket
        };
        let start = fixture("Start failed on the model");
        assert_eq!(
            buttons(&start),
            [
                (A::EditFlow, Look::Primary),
                (A::RetryStart, Look::Secondary)
            ]
        );
        assert_eq!(
            refusal(&start, None).unwrap().heading,
            "Claude Code couldn\u{2019}t run the model",
            "no session to name it"
        );
        let r = refusal(&start, Some(&refused_session())).unwrap();
        assert_eq!(
            r.heading,
            "Claude Code couldn\u{2019}t run claude-fable-5-1"
        );
        assert_eq!(r.message, format!("\u{201c}{MODEL_ISSUE_MESSAGE}\u{201d}"));
        assert!(r.error);
        let no_result = fixture("No result \u{b7} the checker\u{2019}s model");
        assert_eq!(
            buttons(&no_result),
            [
                (A::EditFlow, Look::Primary),
                (A::RetryValidation, Look::Secondary),
            ]
        );
        assert_eq!(
            all_buttons_in(&no_result, false, true),
            [
                (A::EditFlow, Look::Primary),
                (A::RetryValidation, Look::Secondary),
                (A::MoveOnAnyway, Look::Secondary),
            ]
        );
        let r = refusal(&no_result, None).unwrap();
        assert_eq!(
            r.heading,
            "The checker couldn\u{2019}t run claude-fable-5-1 \u{b7} not counted as a round"
        );
        assert!(!r.error);
        assert_eq!(A::EditFlow.label(), "Edit flow\u{2026}");
        // Other start problems and No results: as before, no callout.
        assert_eq!(shown(Status::StartInterrupted), [A::RetryStart]);
        assert_eq!(shown(Status::CheckNoResult), [A::RetryValidation]);
        assert_eq!(
            refusal(&ticket("SHOP-28", "t", Status::StartInterrupted), None),
            None
        );
    }

    /// Send again leads the bar while a hand-off waits for the agent (d0118), for each kind; gone once picked up.
    #[test]
    fn send_again_while_a_hand_off_waits_for_the_agent() {
        use otaq_core::domain::HandOffKind;
        for kind in HandOffKind::ALL {
            let status = match kind {
                HandOffKind::MergeConflict | HandOffKind::MergeCheck => Status::MergeConflictFixing,
                _ => Status::Working,
            };
            let mut t = ticket("SHOP-18", "t", status);
            t.flags.hand_off = Some(kind);
            let bar = buttons(&t);
            assert_eq!(bar[0], (A::SendAgain, Look::Primary), "{kind:?}");
            assert!(bar.iter().any(|(a, _)| *a == A::OpenTerminal), "{kind:?}");
            t.flags.hand_off = None;
            assert!(
                !buttons(&t).iter().any(|(a, _)| *a == A::SendAgain),
                "{kind:?}"
            );
        }
        assert_eq!(A::SendAgain.label(), "Send again");
        assert_eq!(
            send_again_sending(HandOffKind::SendBack),
            "The hand-off again (Sent back)"
        );
    }
}
