//! Validation before Review (VAL-01, VAL-13, SCH-04; d0063): the agent's `review submit` starts a separate,
//! read-only **validator** instead of moving the ticket to Ready for Review.
//!
//! A submit is checked as before (REV-07: refused with uncommitted files), its summary and head are recorded, a
//! round opens in `validations` (round = counted rounds + 1, who started it, the head) and the ticket shows
//! **Validating…**. The service then starts the validator: a fresh agent session in the ticket's worktree with the
//! project's Validate skill as its prompt, the validator role and no `PORT` (its tool's adapter builds the
//! launch, [`crate::agent_tools::LaunchRole::Validator`]). The agent's submit is the go-ahead (a P1 exception, like
//! answering another agent). One validator per ticket; its tool and tool id are stored like every session's
//! (d0045).
//!
//! **Read-only** (VAL-02, VAL-08): the round's head is recorded when it opens (the worktree has no uncommitted
//! files then). If tracked files or the head differ when the verdict lands and the agent's session took no turn
//! meanwhile, the validator changed them: the verdict is discarded ("Validation discarded: the validator changed
//! files"). If the agent took a turn and changed them, or the user edited the description, the validation is
//! cancelled: the validator stops, the round doesn't count, the agent works again and is told so. Changes are
//! noticed on the agent's turn ends and on verdicts; Otaq never stashes or touches the worktree to check.
//!
//! **Any agent check of any flow** runs this way (FLW-13, d0108 second gap review rule 9): each counts its own fails
//! in a row ([`crate::board::validation::CheckCounts`]) against its own rounds; a pass into another agent check opens
//! that check's round and starts its checker; 0063's rules (VAL-02, VAL-07, VAL-08) and Stop this check hold
//! whatever the check's skill. **Move on anyway** after the last failed round, on every check, and **Skip this
//! check** (and Move on anyway after no result) only on a check the flow marks skippable (`options: [skip]`; refused
//! on any other), take the card to the engine's next stage,
//! and its Delivery then does what the flow says (automatic stays automatic); Skip this check is also offered on a check
//! held for the plan limit (Q277), never on a held Agent stage.
//!
//! With validation off for the project the submit goes straight to Ready for Review, as before M12. Every round's
//! validator goes through the check before every launch (SCH-04 `[M23]`, [`crate::agents::gate`]): when its
//! tool is at its limit the round opens but no validator starts and the ticket shows "Waiting for limit reset";
//! when its tool isn't available or its model isn't listed the round stays open without a validator (Validating…,
//! with the hold). The validator starts once the hold
//! lifts ([`Validation::start_held`]), or with its tool's Resume ([`Validation::start_waiting`]).
//!
//! **While the project is paused** (PAU-04, d0112) a checker Otaq would start on its own ([`Start::Auto`]: after a
//! submit or a pass, a drag into a check, a lifted hold, a tool's Resume) doesn't start: the ticket is taken the
//! pause's way ([`crate::recovery::Recovery::kept_paused`]: interrupted from its check, the round not counted), and the
//! project's Resume starts a fresh check. The user's Retry validation, or Resume on the one ticket, starts it.

use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use crate::agent_tools::{Adapters, FirstPrompt, LaunchRequest, LaunchRole};
use crate::agents::gate::{Gated, Held, LaunchGate, Scope};
use crate::agents::store::HoldScope;
use crate::agents::{AgentHold, HoldReason, RunsOn, SessionRole, resolve};
use crate::board::hand_over::{HandOver, check_failed_text, settled};
use crate::board::tickets::Ticket;
use crate::board::validation::{
    OpenRound, RoundClose, RowEnd, ValidationEvent, ValidationState, check_name, transition,
};
use crate::board::{Board, BoardError, Refusal};
use crate::domain::validation::{CancelledBy, cancelled_toast};
use crate::domain::{
    Actor, MovedPast, Status, ValidationAction, ValidationOutcome, ValidationTrigger,
};
use crate::protocol::Event;
use crate::service::EventBus;
use crate::session::deliveries::{Deliveries, DeliveryKind};
use crate::session::{
    END_MODEL_REFUSED, SessionInfo, SessionKind, SessionTicket, Sessions, SpawnSpec, Start,
    TerminalSize,
};
use crate::signals::{LIVE, Signal};
use crate::store::tickets::set_state_since;

/// What the agent is told when its check is cancelled (VAL-08), naming the check (Q344): "Security was cancelled
/// because the code changed. Run `otaq stage next` when you're done."
pub fn cancelled_message(check: &str) -> String {
    format!(
        "{check} was cancelled because the code changed. Run `{} stage next` when you're done.",
        crate::naming::COMMAND_NAME
    )
}

/// Starts the No result text of a round whose checker's model the tool refused (AGT-05): "The checker couldn't
/// run `claude-fable-5-1`: There's an issue with the selected model …". [`refused_its_model`] tells it apart.
pub const VALIDATOR_COULDNT_RUN: &str = "The checker couldn't run";

/// The same start as written before the checker had its plain name: a ticket that stopped on it then still reads as
/// a refused model.
const COULDNT_RUN_BEFORE: &str = "The validator couldn't run";

/// The No result text of a refused checker's model (`model`: as the mark names it).
pub fn couldnt_run_text(model: &str, message: &str) -> String {
    format!("{VALIDATOR_COULDNT_RUN} `{model}`: {}", message.trim())
}

/// What follows the start of a refused model's No result text ("`model`: message"), `None` for any other text.
pub fn couldnt_run_rest(signal_text: &str) -> Option<&str> {
    signal_text
        .strip_prefix(VALIDATOR_COULDNT_RUN)
        .or_else(|| signal_text.strip_prefix(COULDNT_RUN_BEFORE))
}

/// Whether a No result's text says the tool refused the checker's model (Change checker, T-0345).
pub fn refused_its_model(signal_text: &str) -> bool {
    couldnt_run_rest(signal_text).is_some()
}

/// The size a validator starts with until a terminal attaches.
const INITIAL_SIZE: TerminalSize = TerminalSize {
    rows: 40,
    cols: 120,
};

/// Starts and tracks validators. Cheap to clone.
#[derive(Clone)]
pub struct Validation {
    inner: Arc<Inner>,
}

struct Inner {
    board: Board,
    sessions: Sessions,
    deliveries: Deliveries,
    adapters: Adapters,
    /// For the cancel toast (UI-07).
    events: EventBus,
    /// Tickets whose agent took a turn since their validation started (VAL-08 tells it from VAL-02).
    agent_turned: Mutex<HashSet<String>>,
    /// The checkers waiting on a prompt, per ticket.
    asking: Mutex<std::collections::HashMap<String, HashSet<String>>>,
    /// One checker start at a time per ticket: a tool's Resume and the hold lifting it causes both start a waiting
    /// round's checker, and two overlapping starts would leave the round naming a checker that was stopped.
    starting: Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// One end of a round's checker at a time per ticket (a verdict, a turn without one, a cancel).
    ending: Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Resumes a gone agent with a first prompt (Review's resume; set by the service).
    resume_agent: Mutex<Option<AgentResume>>,
    /// The check before every launch (set by the service; unset, nothing is checked).
    gate: std::sync::OnceLock<LaunchGate>,
    /// Keeps a checker's start while the project is paused (set by the service; unset, the ticket is left as it is).
    recovery: std::sync::OnceLock<crate::recovery::Recovery>,
}

/// How a validator's start went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidatorStart {
    Started(Box<SessionInfo>),
    /// The check before the launch held it: the round waits without a validator.
    Held(Box<Held>),
    /// The project is paused and the start was automatic: the ticket was taken the pause's way (PAU-04).
    Kept,
}

impl ValidatorStart {
    /// The validator's session, if it started.
    pub fn session(self) -> Option<Box<SessionInfo>> {
        match self {
            Self::Started(session) => Some(session),
            Self::Held(_) | Self::Kept => None,
        }
    }
}

/// Resumes the agent of a ticket (its id) with a first prompt, started as `Start` says.
pub type AgentResume = Arc<
    dyn Fn(String, String, Start) -> Pin<Box<dyn Future<Output = Result<(), BoardError>> + Send>>
        + Send
        + Sync,
>;

impl Validation {
    pub fn new(
        board: Board,
        sessions: Sessions,
        deliveries: Deliveries,
        adapters: Adapters,
        events: EventBus,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                board,
                sessions,
                deliveries,
                adapters,
                events,
                agent_turned: Mutex::new(HashSet::new()),
                asking: Mutex::new(std::collections::HashMap::new()),
                starting: Mutex::new(std::collections::HashMap::new()),
                ending: Mutex::new(std::collections::HashMap::new()),
                resume_agent: Mutex::new(None),
                gate: std::sync::OnceLock::new(),
                recovery: std::sync::OnceLock::new(),
            }),
        }
    }

    /// Gives the validators the service's check before every launch (SCH-04 `[M23]`).
    pub fn set_gate(&self, gate: LaunchGate) {
        let _ = self.inner.gate.set(gate);
    }

    /// Gives the validators the service's recovery, which keeps a checker's start while its project is paused.
    pub fn set_recovery(&self, recovery: crate::recovery::Recovery) {
        let _ = self.inner.recovery.set(recovery);
    }

    /// Whether an automatic checker start for `ticket` is kept because its project is paused (PAU-04): then the
    /// ticket is taken the pause's way, once.
    async fn kept(&self, ticket: &Ticket, start: Start) -> Result<bool, BoardError> {
        if start == Start::User
            || !crate::agents::pause::is_paused(
                self.inner.board.store(),
                ticket.key.project.as_str(),
            )
            .await?
        {
            return Ok(false);
        }
        tracing::info!(key = %ticket.key, "checker start kept: the project is paused");
        if let Some(recovery) = self.inner.recovery.get() {
            recovery.kept_paused(&ticket.id).await?;
        }
        self.forget_turns(&ticket.id);
        Ok(true)
    }

    /// `otaq check pass|fail --stdin [--report-file PATH]` from the ticket's checker (VAL-03 … VAL-06): the verdict's
    /// text is the checker's comment (`hand_over`; `--report-file` is a document attached to the comment, CMT-05). Pass: Ready for Review, "Validated ·
    /// round N". Fail with rounds left: the agent is told "Validate failed round 2. Run `otaq prime`." and works
    /// again, "Validation failed · round N of M". The last round: "Validation failed M times", nothing delivered. The
    /// validator ends once its turn ends. A refused verdict posts nothing.
    pub async fn verdict(
        &self,
        key: &str,
        pass: bool,
        hand_over: Option<&HandOver>,
        session: &str,
    ) -> Result<Ticket, BoardError> {
        let result = self.verdict_with(key, pass, hand_over, session).await;
        settled(&self.inner.board, hand_over, result).await
    }

    async fn verdict_with(
        &self,
        key: &str,
        pass: bool,
        hand_over: Option<&HandOver>,
        session: &str,
    ) -> Result<Ticket, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket(key).await?;
        let lock = self.end_lock(&ticket.id);
        let _one_end = lock.lock().await;
        let ticket = board.ticket(key).await?;
        let not_running = || {
            BoardError::refused(
                Refusal::NotAllowed,
                format!("This isn't {}'s running check", ticket.key),
            )
        };
        // The calling session's own row of the open round.
        let Some((round, row)) = board.open_round(&ticket.id).await?.and_then(|round| {
            let row = round.open_row_of(session)?.id.clone();
            Some((round, row))
        }) else {
            return Err(not_running());
        };
        // The worktree must still be what was submitted (VAL-02, VAL-08).
        if let Some(head) = &round.heads
            && board.worktree_changed(&ticket, head).await?
        {
            return Err(self.changed_under_validation(&ticket).await?);
        }
        let facts = self.check_facts(&ticket).await?;
        let (event, outcome) = if pass {
            (ValidationEvent::Pass, ValidationOutcome::Pass)
        } else {
            (ValidationEvent::Fail, ValidationOutcome::Fail)
        };
        // Refused where the ticket doesn't validate.
        transition(facts.state(&ticket), event)
            .map_err(|e| BoardError::refused(Refusal::MoveRefused, e.0))?;
        let end = RowEnd {
            row: &row,
            outcome,
            reason: "",
            hand_over,
        };
        let actor = Actor::Agent(ticket.key.clone());
        if !self
            .row_ended(&ticket, &facts, &round, end, None, &actor)
            .await?
        {
            return Err(not_running());
        }
        board.ticket_by_id(&ticket.id).await
    }

    /// The checker's row of the open round ended (its verdict, or none), and with it the round. Pass, Fail (the
    /// round counted once), or it ended without a verdict: `signal` is then the card's text. `false` when the row had
    /// ended already (the round was cancelled meanwhile): nothing is written.
    async fn row_ended(
        &self,
        ticket: &Ticket,
        facts: &CheckFacts,
        round: &OpenRound,
        end: RowEnd<'_>,
        signal: Option<&str>,
        actor: &Actor,
    ) -> Result<bool, BoardError> {
        let board = &self.inner.board;
        self.not_asking(&ticket.id, round, end.row);
        let event = match end.outcome {
            ValidationOutcome::Pass => ValidationEvent::Pass,
            ValidationOutcome::Fail => ValidationEvent::Fail,
            _ => ValidationEvent::NoVerdict,
        };
        let step = transition(facts.state(ticket), event)
            .map_err(|e| BoardError::refused(Refusal::MoveRefused, e.0))?;
        if event == ValidationEvent::NoVerdict {
            let close = RoundClose {
                step: &step,
                reason: "",
                signal,
                resumed: false,
            };
            let ended = board
                .end_in_round(ticket, round, Some(end), Some(close), actor)
                .await?;
            if ended {
                tracing::info!(key = %ticket.key, "validation ended without a result");
            }
            return Ok(ended);
        }
        let close = RoundClose {
            step: &step,
            reason: "",
            signal: None,
            resumed: step.deliver_findings,
        };
        if !board
            .end_in_round(ticket, round, Some(end), Some(close), actor)
            .await?
        {
            return Ok(false);
        }
        if step.deliver_findings {
            // The findings are the checker's comment: the agent reads it in `prime` (CMT-05).
            let check = check_name(&facts.flow, &ticket.place);
            let text = check_failed_text(&check, facts.fails + 1);
            self.tell_agent(ticket, &text, Start::Auto).await;
        }
        if step.start_validator {
            // A pass into the next agent check: its own round and checker (FLW-13).
            self.start_next_check(&ticket.id, ValidationTrigger::Agent)
                .await?;
        }
        // A pass into an automatic Delivery delivers now, unless the user moved the card past a check (FLW-15).
        board.delivery().arrived(&ticket.id).await;
        Ok(true)
    }

    /// What the rules need about the ticket's agent check ([`CheckFacts`]).
    async fn check_facts(&self, ticket: &Ticket) -> Result<CheckFacts, BoardError> {
        let board = &self.inner.board;
        let flow = board.effective_flow(ticket.key.project.as_str()).await?;
        let skips = board.ticket_skips(ticket, &flow).await?;
        let counts = board.check_counts(&ticket.id).await?;
        let count = counts
            .counting(&flow, &ticket.place)
            .map(|check| counts.of(&check.id))
            .unwrap_or_default();
        let rounds = flow.check_rounds(
            counts
                .counting(&flow, &ticket.place)
                .map(|check| check.id.as_str()),
            count.extra,
        );
        Ok(CheckFacts {
            flow,
            skips,
            fails: count.fails,
            rounds,
        })
    }

    /// The ticket has just entered another agent check from one (a pass, a skip, Move on anyway): that check's round
    /// opens and its checker starts; a checker that can't start ends the round without a result, as a submit's.
    async fn start_next_check(
        &self,
        ticket_id: &str,
        trigger: ValidationTrigger,
    ) -> Result<(), BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket_by_id(ticket_id).await?;
        if !validating(ticket.status) {
            return Ok(());
        }
        board.open_next_check(&ticket, trigger).await?;
        self.forget_turns(ticket_id);
        if let Err(e) = self.start_validator(ticket_id, Start::Auto).await {
            tracing::warn!(key = %ticket.key, error = %e, "the next check's checker didn't start");
            board
                .validator_did_not_start(ticket_id, &e.to_string())
                .await?;
        }
        Ok(())
    }

    /// The worktree changed during validation: cancelled when the agent took a turn, else discarded (the
    /// validator changed it). Returns the refusal the validator's verdict gets.
    async fn changed_under_validation(&self, ticket: &Ticket) -> Result<BoardError, BoardError> {
        if self.agent_took_a_turn(&ticket.id) {
            self.cancel_locked(ticket, CancelledBy::Code).await?;
            Ok(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{}'s validation was cancelled: the code changed",
                    ticket.key
                ),
            ))
        } else {
            self.discard(ticket).await?;
            Ok(BoardError::refused(
                Refusal::MoveRefused,
                format!("{}: {}", ticket.key, crate::domain::validation::DISCARDED),
            ))
        }
    }

    /// VAL-02: the validator changed tracked files or committed. Its verdict is thrown away; the ticket shows
    /// "Validation discarded: the validator changed files" with the no-result actions. Not a round.
    async fn discard(&self, ticket: &Ticket) -> Result<(), BoardError> {
        let step = self
            .step(ticket, ValidationEvent::ValidatorChangedFiles)
            .await?;
        // Which checker changed them can't be told: the whole round is discarded (d0130).
        self.stop_validator(ticket).await;
        self.inner
            .board
            .end_round(
                ticket,
                &step,
                "",
                Some(crate::domain::validation::DISCARDED),
                &Actor::current_user(),
            )
            .await?;
        tracing::warn!(key = %ticket.key, "validator changed files: verdict discarded");
        Ok(())
    }

    /// VAL-08: the code changed through the agent, or the user edited the description. Every checker of the round
    /// stops (0108 rule 9, d0130 row 17), the round doesn't count, the agent works again and is told so; clients get
    /// the cancel toast (UI-07). A verdict that arrives after it is refused.
    pub async fn cancel(&self, ticket: &Ticket, by: CancelledBy) -> Result<(), BoardError> {
        let lock = self.end_lock(&ticket.id);
        let _one_end = lock.lock().await;
        self.cancel_locked(ticket, by).await
    }

    async fn cancel_locked(&self, ticket: &Ticket, by: CancelledBy) -> Result<(), BoardError> {
        let step = self.step(ticket, ValidationEvent::CodeChanged).await?;
        let flow = self
            .inner
            .board
            .effective_flow(ticket.key.project.as_str())
            .await?;
        let check = check_name(&flow, &ticket.place);
        self.stop_validator(ticket).await;
        self.inner
            .board
            .end_round(ticket, &step, "", None, &Actor::current_user())
            .await?;
        self.forget_turns(&ticket.id);
        if step.tell_cancelled {
            self.tell_agent(ticket, &cancelled_message(&check), Start::Auto)
                .await;
        }
        let (title, message) = cancelled_toast(&ticket.key.to_string(), by);
        self.inner.events.publish(Event::ValidationCancelled {
            project: ticket.key.project.to_string(),
            key: ticket.key.clone(),
            title,
            message,
        });
        tracing::info!(key = %ticket.key, ?by, "validation cancelled");
        Ok(())
    }

    /// The rules' row for `event` where the ticket stands.
    async fn step(
        &self,
        ticket: &Ticket,
        event: ValidationEvent,
    ) -> Result<crate::board::validation::Transition, BoardError> {
        let facts = self.check_facts(ticket).await?;
        transition(facts.state(ticket), event)
            .map_err(|e| BoardError::refused(Refusal::MoveRefused, e.0))
    }

    /// A drag takes the card out of its agent check (FLW-18): its checker stops (or a held one is let go) and the
    /// open round ends Stopped (a drag back), or Skipped (forward: "Skipped Security · by you"), neither of which
    /// counts; the drag moves the card.
    pub(crate) async fn stop_for_drag(
        &self,
        ticket: &Ticket,
        skipped: bool,
    ) -> Result<(), BoardError> {
        let board = &self.inner.board;
        self.stop_validator(ticket).await;
        // Any held check agent is let go, the others running or not (d0130 row 17).
        self.let_go_held(ticket).await?;
        sqlx::query("UPDATE validations SET ended_at = ?, outcome = ? WHERE ticket_id = ? AND ended_at IS NULL")
            .bind(crate::store::now_ms())
            .bind(match skipped {
                true => crate::domain::ValidationOutcome::Skipped,
                false => crate::domain::ValidationOutcome::Stopped,
            }
            .as_str())
            .bind(&ticket.id)
            .execute(board.store().pool())
            .await?;
        self.forget_turns(&ticket.id);
        Ok(())
    }

    /// A fresh checker for a card a drag put in an agent check (FLW-18), once its round is open.
    pub(crate) async fn start_dragged_check(&self, ticket_id: &str) -> Result<(), BoardError> {
        self.forget_turns(ticket_id);
        self.start_held(ticket_id).await
    }

    /// Stops every checker of the ticket (d0130: one per check agent).
    async fn stop_validator(&self, ticket: &Ticket) {
        for session in self
            .inner
            .sessions
            .running_all_of(&ticket.id, SessionKind::Validator)
        {
            if let Err(e) = self.inner.sessions.stop(&session.id).await {
                tracing::warn!(key = %ticket.key, error = %e, "can't stop the validator");
            }
        }
    }

    /// Stops one checker, if it runs.
    async fn stop_session(&self, ticket: &Ticket, session: &str) {
        let running = self
            .inner
            .sessions
            .info(session)
            .is_ok_and(|info| info.is_running());
        if running && let Err(e) = self.inner.sessions.stop(session).await {
            tracing::warn!(key = %ticket.key, error = %e, "can't stop the validator");
        }
    }

    fn agent_took_a_turn(&self, ticket_id: &str) -> bool {
        self.inner
            .agent_turned
            .lock()
            .expect("turns")
            .contains(ticket_id)
    }

    /// A round ends or opens: the agent's turns and the checkers' prompts are forgotten.
    fn forget_turns(&self, ticket_id: &str) {
        self.inner
            .agent_turned
            .lock()
            .expect("turns")
            .remove(ticket_id);
        self.inner.asking.lock().expect("asking").remove(ticket_id);
    }

    /// The agent's session started a turn (its prompt was submitted). While its ticket validates, that turn may
    /// change the code (VAL-08).
    pub async fn agent_working(&self, ticket_id: &str) {
        if let Ok(ticket) = self.inner.board.ticket_by_id(ticket_id).await
            && validating(ticket.status)
        {
            self.inner
                .agent_turned
                .lock()
                .expect("turns")
                .insert(ticket_id.to_owned());
        }
    }

    /// The agent's turn ended: if its ticket validates and tracked files or the head changed, the validation is
    /// cancelled (VAL-08).
    pub async fn agent_turn_ended(&self, ticket_id: &str) -> Result<(), BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket_by_id(ticket_id).await?;
        if !validating(ticket.status) || !self.agent_took_a_turn(ticket_id) {
            return Ok(());
        }
        let Some(head) = board.open_round(ticket_id).await?.and_then(|r| r.heads) else {
            return Ok(());
        };
        if board.worktree_changed(&ticket, &head).await? {
            self.cancel(&ticket, CancelledBy::Code).await?;
        }
        Ok(())
    }

    /// The user saved a change to the ticket (SES-08). A description or Plan edit (d0133) while it validates cancels
    /// the validation (VAL-08); a title-only edit doesn't.
    pub async fn ticket_edited(&self, before: &Ticket, after: &Ticket) -> Result<(), BoardError> {
        if !validating(after.status) {
            return Ok(());
        }
        if before.body.trim() != after.body.trim() {
            self.cancel(after, CancelledBy::Description).await?;
        } else if before.plan.trim() != after.plan.trim() {
            self.cancel(after, CancelledBy::Plan).await?;
        }
        Ok(())
    }

    /// The user's actions on a check (VAL-06, VAL-07, VAL-09). None of these routes to Review auto-merges.
    pub async fn user_action(
        &self,
        key: &str,
        action: ValidationAction,
        note: &str,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket(key).await?;
        match action {
            ValidationAction::Stop => {
                // Every checker of the round stops, a held one is let go (d0130 row 17); the round isn't counted.
                let step = self.step(&ticket, ValidationEvent::StopValidation).await?;
                self.stop_validator(&ticket).await;
                self.let_go_held(&ticket).await?;
                board.end_round(&ticket, &step, "", None, actor).await?;
                self.forget_turns(&ticket.id);
            }
            ValidationAction::Skip => {
                // Refused on a check the flow doesn't mark skippable, and on a held one not at its tool's limit.
                let step = self.step(&ticket, ValidationEvent::SkipCheck).await?;
                if ticket.status == Status::WaitingForLimitReset {
                    self.may_skip_held(&ticket).await?;
                }
                // The whole stage is skipped, every check agent's checker stopped and its holds let go (d0130 row 17).
                self.stop_validator(&ticket).await;
                self.let_go_held(&ticket).await?;
                board.end_round(&ticket, &step, "", None, actor).await?;
                if let Some(check) = ticket.place.stage() {
                    board
                        .moved_past_check(&ticket.id, check, MovedPast::Skipped)
                        .await?;
                }
                self.forget_turns(&ticket.id);
                if step.start_validator {
                    self.start_next_check(&ticket.id, ValidationTrigger::User)
                        .await?;
                }
            }
            ValidationAction::MoveOnAnyway => {
                let step = self.step(&ticket, ValidationEvent::MoveOnAnyway).await?;
                let how = if ticket.status == Status::CheckFailed {
                    MovedPast::Failed
                } else {
                    MovedPast::Skipped
                };
                board.move_on_from_check(&ticket, &step, how, actor).await?;
                if step.start_validator {
                    self.start_next_check(&ticket.id, ValidationTrigger::User)
                        .await?;
                }
            }
            ValidationAction::AnotherRound | ValidationAction::AnswerAgent => {
                let event = if action == ValidationAction::AnotherRound {
                    ValidationEvent::AnotherRound
                } else {
                    ValidationEvent::AnswerAgent
                };
                let step = self.step(&ticket, event).await?;
                let findings = board.last_report(&ticket.id).await?.unwrap_or_default();
                board.back_to_agent(&ticket, &step, actor).await?;
                let after = board.ticket_by_id(&ticket.id).await?;
                let text = user_findings_message(&after, &findings, note, step.extra_round);
                // The user's Give it another round / Answer the agent: a click on this one agent (PAU-05).
                self.tell_agent(&after, &text, Start::User).await;
            }
            // A stopped Delivery's (FLW-17): back to where it is offered; Retry merge runs an automatic one again.
            ValidationAction::RetryMerge | ValidationAction::MoveToReview => {
                board.back_to_delivery(&ticket, actor).await?;
                if action == ValidationAction::RetryMerge {
                    board.delivery().arrived(&ticket.id).await;
                }
            }
            ValidationAction::Retry => {
                self.step(&ticket, ValidationEvent::RetryValidation).await?;
                let head = board.submit_heads(&ticket).await?;
                self.let_go_held(&ticket).await?;
                board.reopen_round(&ticket, &head, actor).await?;
                self.forget_turns(&ticket.id);
                // Retry validation: the user's click on this one check (PAU-05).
                if let Err(e) = self.start_validator(&ticket.id, Start::User).await {
                    board
                        .validator_did_not_start(&ticket.id, &e.to_string())
                        .await?;
                }
            }
        }
        if matches!(
            action,
            ValidationAction::Skip | ValidationAction::MoveOnAnyway
        ) {
            // On into a Delivery: an automatic one delivers now, as the flow says (FLW-15); the hook decides.
            board.delivery().arrived(&ticket.id).await;
        }
        board.ticket_by_id(&ticket.id).await
    }

    /// Skip this check on a held check is the user's only while a check agent of it waits for its tool's plan limit
    /// (Q277); the flow marking the check skippable is the transition's rule.
    async fn may_skip_held(&self, ticket: &Ticket) -> Result<(), BoardError> {
        let at_limit = self
            .inner
            .board
            .store()
            .ticket_holds(&ticket.id)
            .await?
            .iter()
            .any(skip_at_limit);
        match at_limit {
            true => Ok(()),
            false => Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{}'s check isn't waiting for its tool's plan limit",
                    ticket.key
                ),
            )),
        }
    }

    /// Resume of a ticket interrupted while it validated (REC-01, VAL-07): a fresh validator on a new row with
    /// the same round number (not counted); the old validator conversation is never resumed and the agent's
    /// session is left alone. `start` is who asked (the user's Resume, or Resume all).
    pub async fn resume_interrupted(
        &self,
        ticket_id: &str,
        start: Start,
    ) -> Result<(), BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket_by_id(ticket_id).await?;
        let head = board.submit_heads(&ticket).await?;
        // Every check agent starts fresh: no verdict of the interrupted round is kept (0063, d0130 row 17).
        self.let_go_held(&ticket).await?;
        board
            .reopen_round(&ticket, &head, &Actor::current_user())
            .await?;
        self.forget_turns(ticket_id);
        if let Err(e) = self.start_validator(ticket_id, start).await {
            board
                .validator_did_not_start(ticket_id, &e.to_string())
                .await?;
        }
        tracing::info!(key = %ticket.key, "validation resumed: a fresh validator");
        Ok(())
    }

    /// Park and Close stop the agent and the validator: the validation is discarded, recorded as stopped
    /// (CLS-01, CLS-06).
    pub async fn abandon(&self, ticket_id: &str) -> Result<(), BoardError> {
        for session in self
            .inner
            .sessions
            .running_all_of(ticket_id, SessionKind::Validator)
        {
            self.inner.sessions.stop(&session.id).await.map_err(other)?;
        }
        if self
            .inner
            .board
            .abandon_round(ticket_id, crate::domain::ValidationOutcome::Stopped)
            .await?
        {
            tracing::info!(ticket = ticket_id, "validation stopped with its ticket");
        }
        self.forget_turns(ticket_id);
        Ok(())
    }

    /// How a gone agent is resumed (the service registers Review's resume).
    pub fn on_resume_agent(&self, hook: AgentResume) {
        *self.inner.resume_agent.lock().expect("resume agent") = Some(hook);
    }

    /// Queues `text` for the ticket's agent (SES-06 rules: typed once it is idle and its input line is empty).
    /// An agent whose session is gone (a restart ended it) is resumed with `text` as its first prompt: the only
    /// time a validation resumes the agent (VAL-07); an automatic one (`start`) waits while the project is paused.
    async fn tell_agent(&self, ticket: &Ticket, text: &str, start: Start) {
        let inner = &self.inner;
        // The stage the Fail sent it to (as it is now): a live session of another stage stops, its own conversation
        // resumes (d0131).
        let now = inner.board.ticket_by_id(&ticket.id).await.ok();
        let stage = now.as_ref().and_then(|t| t.place.stage());
        let own =
            crate::start::own_agent_session(&inner.board, &inner.sessions, ticket, stage).await;
        let Some(session) = own.unwrap_or_else(|e| {
            tracing::warn!(key = %ticket.key, error = %e, "can't tell the stage's session");
            None
        }) else {
            let hook = inner.resume_agent.lock().expect("resume agent").clone();
            match hook {
                Some(hook) => {
                    if let Err(e) = hook(ticket.id.clone(), text.to_owned(), start).await {
                        tracing::warn!(key = %ticket.key, error = %e, "can't resume the agent");
                    }
                }
                None => tracing::warn!(key = %ticket.key, "no agent session to tell"),
            }
            return;
        };
        if let Err(e) = inner
            .deliveries
            .queue_delivery(&session.id, DeliveryKind::Validation, text)
            .await
        {
            tracing::warn!(key = %ticket.key, error = %e, "can't queue the validation message");
        }
    }

    /// The validator's turn ended: once its round has a verdict, it is done and its session ends (VAL-03).
    pub async fn after_validator_turn(&self, session: &str) -> Result<(), BoardError> {
        if self.inner.board.round_of_session_ended(session).await? {
            self.inner.sessions.stop(session).await.map_err(other)?;
        }
        Ok(())
    }

    /// A hook of the ticket's validator (SDD §11.4 M12 rows, VAL-07, VAL-11): a permission prompt is "Needs you ·
    /// validator"; the user typing into it makes it Validating… again; its turn ending without `validate
    /// pass|fail` is "Validation ended without a result" (or "discarded" when it changed files); the usage limit
    /// is "Waiting for limit reset" until its tool's Resume starts a fresh validator. Otaq never nudges it (d0018).
    pub async fn validator_signal(
        &self,
        ticket_id: &str,
        session: &str,
        signal: &Signal,
    ) -> Result<(), BoardError> {
        let board = &self.inner.board;
        if signal.ends_turn() && board.round_of_session_ended(session).await? {
            return self.after_validator_turn(session).await;
        }
        let lock = self.end_lock(ticket_id);
        let _one_end = lock.lock().await;
        // The open round's checker.
        let Some((round, row)) = board.open_round(ticket_id).await?.and_then(|round| {
            let row = round.open_row_of(session)?.id.clone();
            Some((round, row))
        }) else {
            return Ok(());
        };
        let head = round.heads.clone();
        let ticket = board.ticket_by_id(ticket_id).await?;
        match signal {
            Signal::NeedsYou { prompt } => {
                self.asking_of(ticket_id, |asking| {
                    asking.insert(session.to_owned());
                });
                // Also from Needs you: the prompt now on screen replaces the one answered or not drawn.
                let set = board
                    .set_validation_status(
                        ticket_id,
                        &[Status::Checking, Status::CheckerNeedsYou],
                        Status::CheckerNeedsYou,
                        Some(prompt),
                        false,
                    )
                    .await?;
                self.status_set(&ticket, set, Status::CheckerNeedsYou);
            }
            Signal::Working { .. } => {
                // Validating… again once the checker no longer waits on a prompt.
                let still = self.asking_of(ticket_id, |asking| {
                    asking.remove(session);
                    !asking.is_empty()
                });
                if !still {
                    let set = board
                        .set_validation_status(
                            ticket_id,
                            &[Status::CheckerNeedsYou],
                            Status::Checking,
                            None,
                            false,
                        )
                        .await?;
                    self.status_set(&ticket, set, Status::Checking);
                }
            }
            Signal::Idle { .. } | Signal::TurnEnded if validating(ticket.status) => {
                // `check-ticket`'s first turn: the stage's task skill is typed next (the service types it after this),
                // so no verdict yet is no missing verdict (decision 113).
                if board.task_skill_queued(session).await? {
                    return Ok(());
                }
                // No verdict this turn.
                if let Some(head) = head
                    && board.worktree_changed(&ticket, &head).await?
                {
                    let _ = self.changed_under_validation(&ticket).await?;
                    return Ok(());
                }
                // Its row ends without one, and with it the round.
                self.stop_session(&ticket, session).await;
                let facts = self.check_facts(&ticket).await?;
                let end = RowEnd {
                    row: &row,
                    outcome: ValidationOutcome::NoResult,
                    reason: "",
                    hand_over: None,
                };
                self.row_ended(&ticket, &facts, &round, end, None, &Actor::current_user())
                    .await?;
            }
            Signal::LimitReached { .. } if validating(ticket.status) => {
                let set = board
                    .set_validation_status(
                        ticket_id,
                        &[Status::Checking, Status::CheckerNeedsYou],
                        Status::WaitingForLimitReset,
                        None,
                        true,
                    )
                    .await?;
                self.status_set(&ticket, set, Status::WaitingForLimitReset);
            }
            _ => {}
        }
        Ok(())
    }

    /// A checker's hook moved the ticket to `status` (`set`: the store's update took): clients are told at once, so the
    /// card and the sheet show its prompt as it is drawn (or Validating… once it is answered), not at the next change.
    fn status_set(&self, ticket: &Ticket, set: bool, status: Status) {
        if !set {
            return;
        }
        let project = ticket.key.project.to_string();
        self.inner.events.publish(Event::TicketChanged {
            project: project.clone(),
            id: ticket.id.clone(),
            key: ticket.key.clone(),
        });
        // Another prompt on screen changes only the line.
        if ticket.status == status {
            return;
        }
        self.inner.events.publish(Event::CardStatusChanged {
            project,
            id: ticket.id.clone(),
            key: ticket.key.clone(),
            status,
        });
    }

    /// The user answered the checker `session`'s permission prompt in its terminal (Enter, or Codex's "y" alone, after
    /// which its tool sends nothing until its turn ends or asks again): as when its turn goes on, the ticket is
    /// Validating… again once no checker waits on one. A checker with no prompt open is left as it is.
    pub async fn prompt_answered(&self, ticket_id: &str, session: &str) -> Result<(), BoardError> {
        // The tool's own Working for this answer may be under way (its hook, or Otaq's own new turn after a key at
        // Copilot's prompt, both applied in the background): it clears the wait and sets the status under the
        // ticket's lock. Once the lock is free, a wait already cleared has its status set too.
        drop(self.end_lock(ticket_id).lock().await);
        if !self.asking_of(ticket_id, |asking| asking.contains(session)) {
            return Ok(());
        }
        self.validator_signal(ticket_id, session, &Signal::Working { prompt: None })
            .await
    }

    /// The tool refused the validator's model (AGT-05, SDD §7.2 `[M22]` "No result: validator's model", VAL-07): the
    /// round ends as No result with the tool's message and **doesn't count** (the round number stays; the ticket
    /// stays in Dev and doesn't go back to its developer). Change validator, Retry validation and Move to Review
    /// anyway are the user's; Otaq never retries (d0018). The validator's session ends as [`END_MODEL_REFUSED`].
    /// Whether the open round was this session's.
    pub async fn model_refused(
        &self,
        ticket_id: &str,
        session: &str,
        model: &str,
        message: &str,
    ) -> Result<bool, BoardError> {
        let board = &self.inner.board;
        let lock = self.end_lock(ticket_id);
        let one_end = lock.lock().await;
        let own = board.open_round(ticket_id).await?.and_then(|round| {
            let row = round.open_row_of(session)?.id.clone();
            Some((round, row))
        });
        let ticket = board.ticket_by_id(ticket_id).await?;
        let ended = match own {
            Some((round, row)) if validating(ticket.status) => {
                // Its row ends without a verdict, and with it the round.
                let facts = self.check_facts(&ticket).await?;
                let text = couldnt_run_text(model, message);
                let end = RowEnd {
                    row: &row,
                    outcome: ValidationOutcome::NoResult,
                    reason: &text,
                    hand_over: None,
                };
                self.row_ended(
                    &ticket,
                    &facts,
                    &round,
                    end,
                    Some(&text),
                    &Actor::current_user(),
                )
                .await?
            }
            _ => false,
        };
        drop(one_end);
        if ended {
            tracing::warn!(key = %ticket.key, %message, "the tool refused the validator's model: no result");
            let after = board.ticket_by_id(ticket_id).await?;
            let project = ticket.key.project.to_string();
            self.inner.events.publish(Event::TicketChanged {
                project: project.clone(),
                id: ticket.id.clone(),
                key: ticket.key.clone(),
            });
            if after.status != ticket.status {
                self.inner.events.publish(Event::CardStatusChanged {
                    project,
                    id: ticket.id.clone(),
                    key: ticket.key.clone(),
                    status: after.status,
                });
            }
        }
        if let Err(e) = self
            .inner
            .sessions
            .stop_as(session, END_MODEL_REFUSED)
            .await
        {
            tracing::warn!(key = %ticket.key, error = %e, "can't end the refused validator");
        }
        Ok(ended)
    }

    /// The user's **Move to next stage** (CLS-05, d0108 rule 10): the agent's own `stage next`, started by the user
    /// when the agent isn't mid-turn. Into an agent check the check runs (and an automatic Delivery may follow its pass);
    /// anything else is [`Board::submit_by_user`]. The note, if any, is the user's comment (CMT-05); History says
    /// "Submitted by you".
    pub async fn submit_by_user(
        &self,
        key: &str,
        note: &str,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket(key).await?;
        crate::board::review::user_may_submit(&ticket)?;
        let hand_over = board
            .user_hand_over(&ticket, note, Vec::new(), actor)
            .await?;
        let result = async {
            if !self.next_is_agent_check(&ticket).await? {
                let after = board.submit_by_user(key, hand_over.as_ref(), actor).await?;
                // Into a Delivery: automatic only after passed checks (none walked over, FLW-15).
                board.delivery().arrived(&after.id).await;
                return board.ticket_by_id(&after.id).await;
            }
            self.submit(key, hand_over.as_ref(), actor, ValidationTrigger::User)
                .await
        }
        .await;
        settled(board, hand_over.as_ref(), result).await
    }

    /// Whether the ticket's next stage is an agent check (STG-06).
    async fn next_is_agent_check(&self, ticket: &Ticket) -> Result<bool, BoardError> {
        let flow = self
            .inner
            .board
            .effective_flow(ticket.key.project.as_str())
            .await?;
        let skips = self.inner.board.ticket_skips(ticket, &flow).await?;
        Ok(crate::flow::engine::step(
            crate::flow::engine::At {
                skips: &skips,
                ..crate::flow::engine::At::new(&flow, &ticket.place, Status::Working)
            },
            crate::flow::engine::Move::NextStage,
        )
        .ok()
        .and_then(|step| step.stage)
        .is_some_and(crate::flow::Stage::is_agent_check))
    }

    /// The agent's `stage next` (or `review submit`; with `trigger` user, the user's Move to next stage): into an
    /// agent check, Validating… and a checker; anything else (Ready for Review when validation is off, another Agent
    /// stage) is [`Board::submit_for_review`]. The summary (or the user's note) is `hand_over`'s comment, posted with
    /// the move (CMT-05); the caller discards its report when this fails ([`settled`]).
    pub async fn submit(
        &self,
        key: &str,
        hand_over: Option<&HandOver>,
        actor: &Actor,
        trigger: ValidationTrigger,
    ) -> Result<Ticket, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket(key).await?;
        // History's line: the agent's summary, or "Submitted by you".
        let summary = match trigger {
            ValidationTrigger::Agent => hand_over.map_or("", |h| h.body.as_str()),
            ValidationTrigger::User => crate::board::review::SUBMITTED_BY_YOU,
        };
        // The agent's "next stage" (STG-06): an agent check validates; anything else (Validation off: Review) is
        // the plain submit.
        if !self.next_is_agent_check(&ticket).await? {
            let after = board.submit_for_review(key, hand_over, actor).await?;
            // Straight into an automatic Delivery (a flow with no check before it, FLW-15).
            board.delivery().arrived(&after.id).await;
            return board.ticket_by_id(&after.id).await;
        }
        // The user's Move to next stage checked the statuses it starts from (Interrupted too).
        if trigger == ValidationTrigger::Agent
            && !LIVE.contains(&ticket.status)
            && ticket.status != Status::MergeConflictFixing
        {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is {}; only a ticket whose agent is working can be submitted",
                    ticket.key,
                    ticket.status.label()
                ),
            ));
        }
        let event = match trigger {
            ValidationTrigger::Agent => ValidationEvent::AgentSubmit,
            ValidationTrigger::User => ValidationEvent::UserNextStage,
        };
        let facts = self.check_facts(&ticket).await?;
        let step = transition(facts.state(&ticket), event)
            .map_err(|e| BoardError::refused(Refusal::MoveRefused, e.0))?;
        let head = board.submit_heads(&ticket).await?;
        board
            .enter_validation(
                &ticket, &step, &head, summary, hand_over, trigger, false, actor,
            )
            .await?;
        self.forget_turns(&ticket.id);
        // Automatic, even after the user's Move to next stage: the check isn't the agent the user clicked (PAU-04).
        if let Err(e) = self.start_validator(&ticket.id, Start::Auto).await {
            // Shown, never retried by itself (P2): Retry validation is the user's click.
            tracing::warn!(key = %ticket.key, error = %e, "the validator didn't start");
            board
                .validator_did_not_start(&ticket.id, &e.to_string())
                .await?;
        }
        board.ticket_by_id(&ticket.id).await
    }

    /// A validator's hold lifted (T-0357): the open round's validator starts, checked once more; a start that fails
    /// ends the round without a result, as a submit's would.
    pub async fn start_held(&self, ticket_id: &str) -> Result<(), BoardError> {
        // Started meanwhile (the tool's Resume): kept, not started again.
        if let Err(e) = self.start_waiting_checker(ticket_id, Start::Auto).await {
            tracing::warn!(ticket = ticket_id, error = %e, "the held validator didn't start");
            self.inner
                .board
                .validator_did_not_start(ticket_id, &e.to_string())
                .await?;
        }
        Ok(())
    }

    /// The round waits for its held validator: "Waiting for limit reset" for a tool at its limit (marked as a
    /// validation that waits), Validating… otherwise.
    async fn hold_round(&self, ticket: &Ticket, held: &Held) -> Result<(), BoardError> {
        let limit = held.blocked == crate::agents::gate::Blocked::AtLimit;
        self.round_waits(ticket, limit).await?;
        tracing::info!(key = %ticket.key, message = held.message(), "the validator is held");
        Ok(())
    }

    /// The round waits without a running checker: "Waiting for limit reset" when `limit` (marked as a validation
    /// that waits), Validating… otherwise.
    async fn round_waits(&self, ticket: &Ticket, limit: bool) -> Result<(), BoardError> {
        let (from, to, interrupted_from) = if limit {
            (
                Status::Checking,
                Status::WaitingForLimitReset,
                Some(Status::Checking.as_str()),
            )
        } else {
            (Status::WaitingForLimitReset, Status::Checking, None)
        };
        let now = crate::store::now_ms();
        sqlx::query(concat!(
            "UPDATE tickets SET state = ?, interrupted_from = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ? AND state = ?"
        ))
        .bind(to.as_str())
        .bind(interrupted_from)
        .bind(now)
        .bind(to.as_str())
        .bind(now)
        .bind(&ticket.id)
        .bind(from.as_str())
        .execute(self.inner.board.store().pool())
        .await?;
        let project = ticket.key.project.to_string();
        self.inner.events.publish(Event::CardStatusChanged {
            project,
            id: ticket.id.clone(),
            key: ticket.key.clone(),
            status: if ticket.status == from {
                to
            } else {
                ticket.status
            },
        });
        Ok(())
    }

    /// Lets go the ticket's held checker (Stop this check, Skip this check, Retry, Resume).
    async fn let_go_held(&self, ticket: &Ticket) -> Result<(), BoardError> {
        self.inner
            .board
            .store()
            .clear_agent_hold(HoldScope::Ticket(&ticket.id), SessionRole::Validator)
            .await?;
        Ok(())
    }

    /// `f` on the ticket's checkers waiting on a prompt.
    fn asking_of<T>(&self, ticket_id: &str, f: impl FnOnce(&mut HashSet<String>) -> T) -> T {
        let mut asking = self.inner.asking.lock().expect("asking");
        let set = asking.entry(ticket_id.to_owned()).or_default();
        let out = f(set);
        if set.is_empty() {
            asking.remove(ticket_id);
        }
        out
    }

    /// `row`'s checker no longer waits on a prompt (its row ended or it stopped).
    fn not_asking(&self, ticket_id: &str, round: &OpenRound, row: &str) {
        if let Some(session) = round
            .rows
            .iter()
            .find(|r| r.id == row)
            .and_then(|r| r.session.clone())
        {
            self.asking_of(ticket_id, |asking| {
                asking.remove(&session);
            });
        }
    }

    /// Starts the validator of the ticket's open round (a submit, Retry validation, a tool's Resume after its limit, a
    /// lifted hold), after the check before every launch: held, the round waits without one. Any validator still
    /// running for the ticket is stopped first: one per ticket.
    pub async fn start_validator(
        &self,
        ticket_id: &str,
        start: Start,
    ) -> Result<ValidatorStart, BoardError> {
        let lock = self.start_lock(ticket_id);
        let _one_start = lock.lock().await;
        self.start_validator_locked(ticket_id, start).await
    }

    /// Starts the checker of a round that waits for it (a lifted hold, a tool's Resume): a checker that already runs
    /// for the round is kept, so the first of two overlapping starts wins.
    async fn start_waiting_checker(
        &self,
        ticket_id: &str,
        start: Start,
    ) -> Result<ValidatorStart, BoardError> {
        let lock = self.start_lock(ticket_id);
        let _one_start = lock.lock().await;
        self.start_validator_locked(ticket_id, start).await
    }

    fn start_lock(&self, ticket_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.inner
            .starting
            .lock()
            .expect("starting")
            .entry(ticket_id.to_owned())
            .or_default()
            .clone()
    }

    fn end_lock(&self, ticket_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.inner
            .ending
            .lock()
            .expect("ending")
            .entry(ticket_id.to_owned())
            .or_default()
            .clone()
    }

    /// Starts the open round's checker: one fresh read-only session in the ticket's worktree, on the check's agent
    /// and model. A checker that already runs for the round's row keeps it; any other checker of the ticket stops
    /// first. It goes through the check before every launch: held, the round waits for it. One that can't start is
    /// the caller's error (the round ends without a result).
    async fn start_validator_locked(
        &self,
        ticket_id: &str,
        start: Start,
    ) -> Result<ValidatorStart, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let ticket = board.ticket_by_id(ticket_id).await?;
        if self.kept(&ticket, start).await? {
            return Ok(ValidatorStart::Kept);
        }
        let flow = board.effective_flow(ticket.key.project.as_str()).await?;
        let skips = board.ticket_skips(&ticket, &flow).await?;
        if let Some(stage) = resolve::check_stage_of(&flow, &ticket, &skips) {
            board.name_round_agent(&ticket, stage).await?;
        }
        // The round's open row (a round-less start, in tests, runs a checker all the same).
        let row = board
            .open_round(&ticket.id)
            .await?
            .and_then(|round| round.open().last().cloned());
        let running = inner
            .sessions
            .running_all_of(&ticket.id, SessionKind::Validator);
        let keeps = |s: &SessionInfo| {
            row.as_ref()
                .is_some_and(|row| row.session.as_deref() == Some(s.id.as_str()))
        };
        if let Some(kept) = running.iter().find(|s| keeps(s)) {
            return Ok(ValidatorStart::Started(Box::new(kept.clone())));
        }
        for old in &running {
            inner.sessions.stop(&old.id).await.map_err(other)?;
        }
        // The check's agent and launch, after the check before every launch.
        let (agent, runs_on) = match self.ready_one(&ticket).await? {
            Ok(ready) => ready,
            Err(held) => {
                self.hold_round(&ticket, &held).await?;
                return Ok(ValidatorStart::Held(held));
            }
        };
        // The checker runs the check's own skill by its name; Otaq writes no skill into the worktree (T2).
        let prompt = self.check_prompt(&ticket).await?;
        let row = row.map(|r| r.id);
        match self
            .launch_one(&ticket, row.as_deref(), &agent, runs_on, prompt, start)
            .await?
        {
            ValidatorStart::Held(held) => {
                self.hold_round(&ticket, &held).await?;
                Ok(ValidatorStart::Held(held))
            }
            started => Ok(started),
        }
    }

    /// The check's agent (the ticket's choice for it, else the stage's) and how it launches, after the check before
    /// every launch; `Err` the hold that keeps it.
    async fn ready_one(
        &self,
        ticket: &Ticket,
    ) -> Result<Result<(crate::agents::Who, RunsOn), Box<Held>>, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        // Every round resolves its agent again: the agent's model may change between rounds (AGM-05, d0088).
        let agent = resolve::session_who(board, ticket, SessionRole::Validator).await?;
        let scope = Scope::ticket(ticket);
        let runs_on = match inner.gate.get() {
            Some(gate) => match gate
                .before_launch(SessionRole::Validator, scope, &agent)
                .await?
            {
                Gated::Launch(runs_on) => runs_on,
                Gated::Held(held) => return Ok(Err(held)),
            },
            None => RunsOn::who(&agent, board.store().default_model().await?.as_ref()),
        };
        Ok(Ok((agent, runs_on)))
    }

    /// The checker for the round's row (`row`), with its first prompt.
    async fn launch_one(
        &self,
        ticket: &Ticket,
        row: Option<&str>,
        agent: &crate::agents::Who,
        runs_on: RunsOn,
        prompt: CheckPrompt,
        start: Start,
    ) -> Result<ValidatorStart, BoardError> {
        match self
            .launch_validator(ticket, runs_on, row, prompt, start)
            .await
        {
            Ok(session) => Ok(ValidatorStart::Started(Box::new(session))),
            // The backstop refused it: the project was paused meanwhile.
            Err(_) if self.kept(ticket, start).await? => Ok(ValidatorStart::Kept),
            Err(e) => {
                // A launch that failed because of its tool: checked again, then held if it can't start now (ADP-10).
                if let Some(gate) = self.inner.gate.get()
                    && let Some(held) = gate
                        .after_failed_launch(SessionRole::Validator, Scope::ticket(ticket), agent)
                        .await?
                {
                    return Ok(ValidatorStart::Held(Box::new(held)));
                }
                Err(e)
            }
        }
    }

    /// The ticket's room's root, where its checkers start (129: above every repo; a one-repo ticket's worktree).
    fn worktree_of(ticket: &Ticket) -> Result<PathBuf, BoardError> {
        ticket.room_root().ok_or_else(|| {
            BoardError::refused(
                Refusal::MoveRefused,
                format!("{} has no worktree to validate", ticket.key),
            )
        })
    }

    /// A checker's first prompt: the check's own skill (Q261) by its name when it is Otaq's (the stage's `skill:`, else
    /// Otaq's `validate`, which starts alone); any other (the user's `team-validate`, a `tuq:` one) is the stage's task
    /// skill, typed after Otaq's `check-ticket` once that first turn ends (decision 113). Nothing is written into the
    /// worktree, so the round's recorded head and tracked files stay as they were (VAL-02).
    async fn check_prompt(&self, ticket: &Ticket) -> Result<CheckPrompt, BoardError> {
        let board = &self.inner.board;
        Self::worktree_of(ticket)?;
        let flow = board.effective_flow(ticket.key.project.as_str()).await?;
        let skips = board.ticket_skips(ticket, &flow).await?;
        let skill = resolve::check_stage_of(&flow, ticket, &skips)
            .and_then(|stage| stage.skill.clone())
            .unwrap_or_else(|| {
                crate::board::settings::WorkflowStep::Validate
                    .own_skill()
                    .to_owned()
            });
        let task = crate::skills::task_skill(Some(&skill)).map(str::to_owned);
        let name = match task {
            Some(_) => crate::agent_tools::CHECK_TICKET_SKILL.to_owned(),
            None => skill,
        };
        Ok(CheckPrompt {
            first: FirstPrompt::Skill {
                name,
                message: None,
            },
            task,
        })
    }

    async fn launch_validator(
        &self,
        ticket: &Ticket,
        runs_on: RunsOn,
        row: Option<&str>,
        prompt: CheckPrompt,
        start: Start,
    ) -> Result<SessionInfo, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        inner.adapters.unavailable(runs_on.tool)?;
        let worktree = Self::worktree_of(ticket)?;
        let mut launched = inner.adapters.launch(
            runs_on.tool,
            &LaunchRequest {
                role: LaunchRole::Validator,
                cwd: worktree,
                project: ticket.key.project.to_string(),
                ticket: Some(ticket.key.clone()),
                port: 0,
                first_prompt: Some(prompt.first),
                resume: None,
                model: runs_on.model,
                effort: runs_on.effort.clone(),
                title: Some(ticket.title.clone()),
                theme: board.theme_in_use().await,
            },
        )?;
        let project = board.project(ticket.key.project.as_str()).await?;
        let root = launched.plan.cwd.clone();
        // Above several repos, each repo's MCP servers, started in its folder (tuq 140), and its git folders; one repo: nothing.
        crate::repos::config::add_to_launch(
            board,
            &inner.adapters,
            &mut launched,
            &project,
            &ticket.id,
            &ticket.key.to_string(),
            &root,
        )
        .await;
        let mut prepared = inner.sessions.prepared(launched.prepare);
        // The task skill waits from the session's first instant: a first turn that ends before it is stored would end
        // the check with no result.
        if let Some(task) = &prompt.task {
            let adapter = inner.adapters.of_session(Some(launched.tool));
            prepared =
                prepared.with_task_skill(board.task_skill_prompt(ticket, adapter, task).await);
        }
        let session = prepared
            .spawn(SpawnSpec {
                kind: SessionKind::Validator,
                start,
                project_id: project.id,
                project_key: project.key,
                ticket: Some(SessionTicket {
                    id: ticket.id.clone(),
                    key: ticket.key.clone(),
                }),
                program: launched.plan.program,
                args: launched.plan.args,
                cwd: launched.plan.cwd,
                env: launched.plan.env,
                size: INITIAL_SIZE,
                tool: Some(launched.tool),
                tool_session_id: launched.tool_session_id,
                model: launched.model,
                agent: runs_on.agent,
                effort: runs_on.effort,
                theme: Some(launched.theme),
            })
            .await
            .map_err(other)?;
        board
            .validator_started(&ticket.id, row, &session.id)
            .await?;
        if prompt.task.is_some()
            && let Err(e) = inner.deliveries.task_skill_stored(&session.id).await
        {
            tracing::warn!(key = %ticket.key, error = %e, "can't take on the check's task skill");
        }
        tracing::info!(key = %ticket.key, session = %session.id, "validator started");
        Ok(session)
    }

    /// A tool's Resume after its usage limit (SCH-04): starts the validators that waited for a reset. Returns their
    /// tickets' ids.
    pub async fn start_waiting(&self) -> Result<Vec<String>, BoardError> {
        let waiting = self.inner.board.validations_waiting_for_limit().await?;
        let mut started = Vec::new();
        for id in waiting {
            match self.start_waiting_checker(&id, Start::Auto).await {
                Ok(ValidatorStart::Started(_)) => started.push(id),
                Ok(ValidatorStart::Held(_) | ValidatorStart::Kept) => {}
                Err(e) => {
                    tracing::warn!(ticket = %id, error = %e, "can't start a waiting validator")
                }
            }
        }
        Ok(started)
    }
}

/// A checker's start: its first prompt, and the stage's task skill typed once its first turn ended (decision 113).
struct CheckPrompt {
    first: FirstPrompt,
    task: Option<String>,
}

/// What the agent gets on Give it another round or Answer the agent: the user's note first, then the findings.
fn user_findings_message(ticket: &Ticket, findings: &str, note: &str, extra: bool) -> String {
    let mut text = String::new();
    if !note.trim().is_empty() {
        text.push_str(&format!("The user answered: {}\n\n", note.trim()));
    }
    let what = if extra {
        "The user gave you another round"
    } else {
        "The validation's findings"
    };
    text.push_str(&format!(
        "{what} for {}. Fix these, commit, and submit again:\n\n{}",
        ticket.key,
        findings.trim()
    ));
    text
}

/// Whether a hold offers **Skip this check** (FLW-13, Q277): an agent check's checker held for its tool's plan
/// limit. An Agent stage held for the limit never offers it, nor does any other hold. It is offered only on a check
/// the flow marks skippable ([`crate::flow::engine::user_may_move_past`]), which the screens add.
pub fn skip_at_limit(hold: &AgentHold) -> bool {
    hold.role == SessionRole::Validator && hold.reason == HoldReason::ToolLimit
}

/// What the rules need about a ticket's agent check: the flow, the stages it skips, and the counter of the check it
/// counts rounds for ([`CheckCounts::counting`]): its fails in a row and its rounds with the extra ones.
struct CheckFacts {
    flow: crate::flow::Flow,
    skips: Vec<String>,
    fails: u32,
    rounds: u32,
}

impl CheckFacts {
    fn state<'a>(&'a self, ticket: &'a Ticket) -> ValidationState<'a> {
        ValidationState {
            flow: &self.flow,
            place: &ticket.place,
            status: ticket.status,
            fails: self.fails,
            rounds: self.rounds,
            skips: &self.skips,
        }
    }
}

/// Validating…, or its validator waits on a prompt.
fn validating(status: Status) -> bool {
    matches!(status, Status::Checking | Status::CheckerNeedsYou)
}

fn other(e: impl std::fmt::Display) -> BoardError {
    BoardError::refused(Refusal::SessionEnded, e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refused model's No result reads the same whether it was written with the checker's plain name or with the
    /// name it had before; any other text is no refusal.
    #[test]
    fn a_refused_models_text_reads_under_either_name() {
        let now = couldnt_run_text("claude-fable-5-1", " gone ");
        assert_eq!(now, "The checker couldn't run `claude-fable-5-1`: gone");
        assert_eq!(couldnt_run_rest(&now), Some(" `claude-fable-5-1`: gone"));
        let before = "The validator couldn't run `claude-fable-5-1`: gone";
        assert_eq!(couldnt_run_rest(before), Some(" `claude-fable-5-1`: gone"));
        assert!(refused_its_model(&now) && refused_its_model(before));
        assert!(!refused_its_model("The agent ended its turn"));
    }
}
