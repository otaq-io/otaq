//! The start sequence (SES-01, SES-02; d0018, d0007, d0059), in order:
//!
//! 1. resolve the base;
//! 2. sync the base: fetch, fast-forward if only behind, **hold** in Queued if diverged;
//! 3. branch `otaq/<KEY>`, worktree and `base_sha`; a new worktree is then seeded from the project's warm build
//!    or the user's checkout ([`crate::warm::seed`], WRM-04), as part of the same step;
//! 4. env files; then the ticket's resources (the project's Create command, d0087); 5. setup command; 6. the ports (the agent's, one per app);
//! 7. launch the agent through its tool's adapter, store the tool and tool id, and set the ticket to Agent
//!    Working.
//!
//! **A new conversation's first prompt** is the stage's skill when it is one of Otaq's own (`otaq:work-ticket` for
//! Dev). A stage naming any other skill, tuq's (`tuq:product-spec`) or the user's (`team-dev`), runs two (decisions
//! 081, 098): Otaq's `work-ticket` first, which gets the context and says how the work meets Otaq, then the stage's
//! **task skill**, typed into the session once that first turn ends ([`crate::skills::task_skill`]), after the same
//! check as any skill typed into a session ([`Board::skill_missing_on`]: a missing `tuq:` skill installs tuq first).
//!
//! Every step reuses what exists, so the whole sequence can run again (SES-02). A step that fails leaves the
//! ticket in Queued · **Start interrupted** with the step and its message. The worktree is **ready** once steps 3 to 5
//! are done (the worktree, its seeding, env files, resources and setup: where the start's hooks run and the worktree
//! is prepared; [`StartStep::worktree_ready`]). A new ticket's start that fails before then leaves nothing half-made:
//! the worktree and branch this start made go again ([`super::worktree::discard`]), so Retry start does the whole
//! start again and the start's hooks (post-checkout) run again. A start that fails after (the ports, launching the
//! agent) keeps the ready worktree, marked `worktree_ready` until an agent launches in it, so Retry start reuses it and
//! only launches again: no hook, seeding, env files, resources or setup again, and the warm build it took stays.
//! Nothing else is rolled back or deleted, and a reopened ticket's worktree, with its earlier work, always stays.
//! Only **Retry start** (a user's click, [`Starter::retry`]) runs it again; no code path re-runs a failed start
//! by itself (P2, d0018). The step a running start is at is stored too, so a start that the service stopping
//! cut short becomes Start interrupted at the next service start ([`Starter::interrupt_cut_short`]) rather
//! than being picked up again by the scheduler.
//!
//! **Returning to Dev** (Send back, a Delivery's conflict, a parked ticket dragged back) goes through the same
//! sequence, but the ticket already has its worktree: base sync, env files and setup are skipped while the
//! worktree is there, and step 7 continues the stored conversation (its tool's resume) instead of starting
//! a new one, with the skill still to run (`resume_skill`, followed by what came back in `resume_prompt`: "SHOP-18 was
//! sent back to Dev with a comment. Run `otaq prime`.", CMT-05; or a needs-you answer in `resume_prompt`) as its first
//! prompt; both stay stored until the agent's first hook or command shows the conversation got them. If the agent's session is still
//! live, it is reused and the skill waits as an automatic delivery for an empty input line (d0048). A returning
//! ticket whose build was freed at Review gets it back before its ports and agent ([`TicketEnv::fetch_build`],
//! M19-c); a setup that fails there is Start interrupted at the setup step, like a new worktree's.
//!
//! **The next Agent stage** (STG-07, d0108): a ticket that finished one Agent stage waits before the next one as a
//! queued ticket does (dependencies, the limit, the holds), and the same sequence starts it there: it keeps its
//! worktree (no base sync, env files or setup), the previous stage's session is stopped, and a new conversation
//! begins, checked before its launch like any new one. The ticket enters the stage it waited before
//! ([`crate::flow::engine::Move::Begin`]).
//!
//! **While the project is paused** (PAU-04, d0112) an automatic start ([`Start::Auto`]: the scheduler, a drag, a
//! conflict's `restack`) does nothing: the ticket stays waiting where it is ([`StartOutcome::Kept`]) and the scheduler
//! starts it once the user resumes the project. Only the user's click on this one ticket ([`Start::User`]: its Resume,
//! an answer) starts it while paused, and the pause stays.
//!
//! **A model the tool refused** on the Developer's first turn (AGT-05) sends the ticket back the same way, as Start
//! interrupted at the `model` step (Start failed), counted as not started ([`Starter::model_refused`]).
//!
//! **The check before every launch** (SCH-04 `[M23]`, AGT-08; [`crate::agents::gate`]) runs first for a new
//! conversation, before any step, on the agent of the Agent stage it starts (AGM-05): a tool that isn't available or
//! is at its limit, or a model no longer listed, holds the ticket waiting to begin (Held, its step naming the reason;
//! nothing is created and nothing locks) until its tool can run it. A resumed conversation isn't checked. A launch that fails because of its tool has the tool checked again, then the
//! check decides once more (ADP-10).

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};

use super::{StartError, begin_setup_log, copy_env_files, prepare_room, run_setup};
use crate::agent_tools::{Adapters, FirstPrompt, LaunchRequest, LaunchRole, WORK_TICKET_SKILL};
use crate::agents::gate::{Gated, Held, LaunchGate, Scope};
use crate::agents::{RunsOn, SessionRole, Who, resolve};
use crate::board::stage_runs::{Moved, end_open};
use crate::board::tickets::{EventKind, Ticket, record_event};
use crate::board::{Board, BoardError, Refusal};
use crate::data_dir::DataDir;
use crate::domain::{
    Actor, BuildState, GitOperation, HandOffKind, Place, RemoteWarning, StartStep, Status, WentOn,
};
use crate::flow::engine::{Move, RunResult, first_stage};
use crate::git::{BaseSync, GitStep};
use crate::naming;
use crate::ports::PortPool;
use crate::protocol::Event;
use crate::recovery::Recovery;
use crate::service::EventBus;
use crate::session::deliveries::{Deliveries, DeliveryKind};
use crate::session::env::applied;
use crate::session::hand_offs::HandOff;
use crate::session::{
    END_MODEL_REFUSED, SessionInfo, SessionKind, SessionTicket, Sessions, SpawnSpec, Start,
    StoredConversation, TerminalSize,
};
use crate::store::now_ms;
use crate::store::tickets::set_state_since;
use crate::ticket_env::TicketEnv;
use crate::ticket_env::fetch::FetchWhy;
use crate::ticket_env::resources::{Resources, command_vars};
use crate::tools::Os;
use crate::warm::seed::Seeder;

/// Why a reopened ticket's update from its base stopped its start: a hook that refused the merge of the base into its
/// branch is kept with its whole output; the branch and its files are as they were.
fn update_refused(e: crate::git::checkpoint::UpdateError, key: &str, base: &str) -> StartError {
    use crate::git::checkpoint::UpdateError;
    use crate::git::{GitError, GitStep, RefusedHook};
    match e {
        UpdateError::Git(GitError::HookRefused(refusal)) => {
            let hook = RefusedHook::of(
                &refusal,
                GitStep::UpdateBranch,
                format!("the update from {base}"),
            );
            let message = format!(
                "Your {} hook refused the merge of {base} into {key}\u{2019}s branch. The branch and its files are \
                 as they were. Fix what the hook says, then Retry start.",
                hook.name
            );
            StartError::HookRefused {
                hook: Box::new(hook),
                message,
            }
        }
        UpdateError::Git(e) => e.into(),
    }
}

/// The agent's terminal size until a client attaches and resizes it.
const INITIAL_SIZE: TerminalSize = TerminalSize {
    cols: 120,
    rows: 36,
};

/// The statuses a start can begin from: Queued, and Queued while waiting for a slot (d0016).
pub const WAITING_TO_START: &[Status] = &[Status::Queued, Status::WaitingForSlot];

/// Why a start waits while git has no name and email for the agent's commits: the card's "Held · git doesn't know
/// your name and email yet", and where to give them.
pub const NEEDS_IDENTITY: &str = "git doesn\u{2019}t know your name and email yet. Add them in Settings \u{2192} Git \
                                  & pull requests, or press Start on a ticket to be asked.";

/// The message of a start that the service stopping cut short.
const CUT_SHORT: &str = "the background service stopped during this step";

/// How a start ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartOutcome {
    /// Agent Working, with this session.
    Started(Box<SessionInfo>),
    /// Held in Queued: the base diverged from its remote, or the check before the launch held it (its tool isn't
    /// available or is at its limit, or its model isn't listed).
    Held { message: String },
    /// Start interrupted at `step`.
    Interrupted { step: StartStep, message: String },
    /// The ticket isn't Queued (any more), or a start for it is already running: nothing was done.
    Skipped,
    /// Its project is paused and the start was automatic: it stays waiting, and starts once the user resumes the
    /// project (PAU-04). Nothing was done.
    Kept,
    /// The start entered a human check (the ticket skips every Agent stage before it): it waits there for you, and
    /// no agent started.
    InCheck,
}

/// Runs start sequences. Cheap to clone.
#[derive(Clone)]
pub struct Starter {
    inner: Arc<Inner>,
}

struct Inner {
    board: Board,
    data: DataDir,
    ports: PortPool,
    sessions: Sessions,
    /// The agent tools. Without a launch context (the plugin can't be found, and in tests that never launch)
    /// the launch step fails.
    adapters: Adapters,
    events: EventBus,
    /// Tickets whose start is running, so one ticket never runs two at once.
    running: Mutex<HashSet<String>>,
    /// Types a returning ticket's skill into its live session (set once the service has its deliveries).
    deliveries: OnceLock<Deliveries>,
    /// Interrupts a ticket whose agent exited before its start finished (set once the service has it).
    recovery: OnceLock<Recovery>,
    /// Seeds new worktrees (set once the service has its warm builds; unset, nothing is seeded).
    seeder: OnceLock<Seeder>,
    /// Brings a returning ticket's freed build back (set once the service has it; unset, nothing is brought back).
    ticket_env: OnceLock<TicketEnv>,
    /// Runs Create where no ticket environment is set (standalone starters).
    resources: Resources,
    /// The check before every launch (set once the service has it; unset, nothing is checked).
    gate: OnceLock<LaunchGate>,
    /// Run once a ticket's agent came back in its own conversation (d0133: its helpers resume with it).
    resumed_hooks: Mutex<Vec<ResumedHook>>,
}

/// Run once a ticket's agent came back in its own conversation (Resume, Retry, un-park): the ticket's id and its new
/// session's (d0133 audit 5: the helpers that were working resume with it).
pub type ResumedHook = Arc<
    dyn Fn(String, String) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

impl Starter {
    pub fn new(
        board: Board,
        data: DataDir,
        ports: PortPool,
        sessions: Sessions,
        adapters: Adapters,
        events: EventBus,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                board,
                data,
                ports,
                sessions,
                adapters,
                events,
                running: Mutex::new(HashSet::new()),
                deliveries: OnceLock::new(),
                recovery: OnceLock::new(),
                seeder: OnceLock::new(),
                ticket_env: OnceLock::new(),
                resources: Resources::default(),
                gate: OnceLock::new(),
                resumed_hooks: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Registers what runs once a ticket's agent came back in its own conversation (d0133: its helpers resume).
    pub fn on_resumed(&self, hook: ResumedHook) {
        self.inner
            .resumed_hooks
            .lock()
            .expect("resumed hooks")
            .push(hook);
    }

    /// Gives the starter the service's deliveries, for skills a returning ticket still has to run in a live
    /// session.
    pub fn set_deliveries(&self, deliveries: Deliveries) {
        let _ = self.inner.deliveries.set(deliveries);
    }

    /// Gives the starter the service's seeder, for new worktrees (WRM-04).
    pub fn set_seeder(&self, seeder: Seeder) {
        let _ = self.inner.seeder.set(seeder);
    }

    /// Gives the starter the service's ticket environment, for a returning ticket whose build was freed (M19-c).
    pub fn set_ticket_env(&self, ticket_env: TicketEnv) {
        let _ = self.inner.ticket_env.set(ticket_env);
    }

    /// The ticket resource commands: the service's (shared with Template refresh), else the starter's own.
    fn resources(&self) -> &Resources {
        self.inner
            .ticket_env
            .get()
            .map_or(&self.inner.resources, TicketEnv::resources)
    }

    /// Gives the starter the service's check before every launch (SCH-04 `[M23]`).
    pub fn set_gate(&self, gate: LaunchGate) {
        let _ = self.inner.gate.set(gate);
    }

    /// Gives the starter the service's recovery, for an agent that exits before its start is recorded.
    pub fn set_recovery(&self, recovery: Recovery) {
        let _ = self.inner.recovery.set(recovery);
    }

    /// Runs the whole start sequence for a ticket waiting to start (Queued, or waiting for a slot). The
    /// scheduler decides when (T-0079); this never checks dependencies or limits.
    ///
    /// The ticket is claimed before its status is read, so two callers can't both start it: the second one
    /// either finds the claim or, once the first has finished, a ticket that isn't waiting any more. `start` says who
    /// asked: an automatic start in a paused project is kept ([`StartOutcome::Kept`]).
    pub async fn start(
        &self,
        key: &str,
        actor: &Actor,
        start: Start,
    ) -> Result<StartOutcome, BoardError> {
        let id = self.inner.board.ticket(key).await?.id;
        if !self
            .inner
            .running
            .lock()
            .expect("running starts")
            .insert(id.clone())
        {
            return Ok(StartOutcome::Skipped);
        }
        let outcome = match self.inner.board.ticket_by_id(&id).await {
            Ok(ticket) if WAITING_TO_START.contains(&ticket.status) => {
                match self.kept(&ticket, start).await {
                    Ok(true) => Ok(StartOutcome::Kept),
                    Ok(false) => match self.inner.board.begin_in_check(&ticket, actor).await {
                        Ok(Some(after)) => {
                            self.publish(&after, true);
                            Ok(StartOutcome::InCheck)
                        }
                        Ok(None) => self.run(&ticket, actor, start).await,
                        Err(e) => Err(e),
                    },
                    Err(e) => Err(e),
                }
            }
            Ok(_) => Ok(StartOutcome::Skipped),
            Err(e) => Err(e),
        };
        self.inner
            .running
            .lock()
            .expect("running starts")
            .remove(&id);
        outcome
    }

    /// Whether an automatic start of `ticket` is kept because its project is paused (PAU-04).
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
        tracing::info!(ticket = %ticket.key, "start kept: the project is paused");
        Ok(true)
    }

    /// The ids of the tickets whose start sequence is running now.
    pub fn starting(&self) -> HashSet<String> {
        self.inner.running.lock().expect("running starts").clone()
    }

    /// Marks the step a start is at, so a start cut short by the service stopping (or crashing) is found at the
    /// next service start and shown as Start interrupted instead of being run again silently (SES-02).
    async fn mark_step(&self, ticket: &Ticket, step: StartStep) {
        let result = sqlx::query(
            "UPDATE tickets SET start_problem_step = ?, start_problem_message = NULL, start_problem_hook = NULL
             WHERE id = ?",
        )
        .bind(step.as_str())
        .bind(&ticket.id)
        .execute(self.inner.board.store().pool())
        .await;
        if let Err(e) = result {
            tracing::warn!(ticket = %ticket.key, error = %e, "can't record the start step");
        }
    }

    /// At service start: tickets still waiting to start with a step marked had their start cut short when the
    /// previous service stopped. They become Start interrupted at that step; only Retry start runs them again.
    pub async fn interrupt_cut_short(board: &Board) -> Result<u64, BoardError> {
        let now = now_ms();
        let result = sqlx::query(concat!(
            "UPDATE tickets SET state = ?, start_problem_message = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE state IN (?, ?) AND start_problem_step IS NOT NULL AND start_problem_message IS NULL"
        ))
        .bind(Status::StartInterrupted.as_str())
        .bind(CUT_SHORT)
        .bind(now)
        .bind(Status::StartInterrupted.as_str())
        .bind(now)
        .bind(Status::Queued.as_str())
        .bind(Status::WaitingForSlot.as_str())
        .execute(board.store().pool())
        .await?;
        Ok(result.rows_affected())
    }

    /// **Retry start** (the user's click): puts a ticket whose start stopped (Start interrupted, or Held
    /// because its base diverged) back to Queued so the whole sequence runs again. The caller then runs
    /// [`start`](Self::start).
    pub async fn retry(&self, key: &str, actor: &Actor) -> Result<Ticket, BoardError> {
        let ticket = self.inner.board.ticket(key).await?;
        let retryable = ticket.status == Status::StartInterrupted
            || (ticket.status == Status::Held
                && ticket.start_problem.as_ref().is_some_and(|p| {
                    matches!(p.step, StartStep::SyncBase | StartStep::GitIdentity)
                }));
        if !retryable {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!("{} has no stopped start to retry", ticket.key),
            ));
        }
        self.set_state(
            &ticket,
            Status::Queued,
            None,
            actor,
            EventKind::StartRetried,
            json!({}),
        )
        .await
    }

    /// Once the user saved the name and email git signs commits with: every ticket held for them goes back to waiting
    /// (Queued), its start problem cleared, for the scheduler to start as it was asked to. How many went back.
    pub async fn lift_identity_holds(&self) -> Result<usize, BoardError> {
        let board = &self.inner.board;
        let ids: Vec<(String,)> =
            sqlx::query_as("SELECT id FROM tickets WHERE state = ? AND start_problem_step = ?")
                .bind(Status::Held.as_str())
                .bind(StartStep::GitIdentity.as_str())
                .fetch_all(board.store().pool())
                .await?;
        let mut lifted = 0;
        for (id,) in ids {
            let ticket = board.ticket_by_id(&id).await?;
            self.set_state(
                &ticket,
                Status::Queued,
                None,
                &Actor::current_user(),
                EventKind::Moved,
                json!({ "from": Status::Held, "to": Status::Queued }),
            )
            .await?;
            lifted += 1;
        }
        Ok(lifted)
    }

    /// The tool refused the Developer's model on its first turn (AGT-05, SDD §7.2 `[M22]`, d0088): the ticket
    /// counts as **not started**. It goes back to waiting to begin as Start failed: Start interrupted at
    /// [`StartStep::Model`] with the tool's message, `started_at` cleared. The session ends as
    /// [`END_MODEL_REFUSED`], so the Developer row unlocks and its conversation isn't resumed (Retry start begins a
    /// fresh one); the worktree and branch stay. Nothing starts it again by itself (d0018): only Retry start or a new
    /// Developer row. Whether the ticket went back (its agent was at work on `session`).
    pub async fn model_refused(
        &self,
        ticket_id: &str,
        session: &str,
        message: &str,
    ) -> Result<bool, BoardError> {
        let board = &self.inner.board;
        let ticket = board.ticket_by_id(ticket_id).await?;
        let own = self
            .inner
            .sessions
            .running_of(ticket_id, SessionKind::Agent)
            .is_none_or(|running| running.id == session);
        if !own || !crate::signals::LIVE.contains(&ticket.status) {
            return Ok(false);
        }
        let to = Status::StartInterrupted;
        let now = now_ms();
        let actor = Actor::Agent(ticket.key.clone());
        // Not started: waiting again before the Agent stage it was starting (waiting to begin, before the first).
        let waits_before = waits_before(board, &ticket).await?;
        let mut tx = board.store().begin_write().await?;
        end_open(&mut tx, &ticket.id, RunResult::Cancelled, None).await?;
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = ?, state = ?, start_problem_step = ?, start_problem_message = ?,
                                start_problem_hook = NULL,
                                started_at = NULL, signal_text = NULL, signal_since = NULL, wakeup_at = NULL,
                                interrupted_from = NULL, updated_by = ?, updated_at = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(waits_before)
        .bind(to.as_str())
        .bind(StartStep::Model.as_str())
        .bind(message)
        .bind(actor.to_string())
        .bind(now)
        .bind(to.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::StartInterrupted,
            &actor,
            json!({ "step": StartStep::Model, "message": message, "session": session }),
        )
        .await?;
        tx.commit().await?;
        if let Err(e) = self
            .inner
            .sessions
            .stop_as(session, END_MODEL_REFUSED)
            .await
        {
            tracing::warn!(ticket = %ticket.key, error = %e, "can't end the refused session");
        }
        let after = board.ticket_by_id(&ticket.id).await?;
        self.publish(&after, true);
        tracing::warn!(ticket = %ticket.key, %message, "the tool refused the model: not started");
        Ok(true)
    }

    async fn run(
        &self,
        ticket: &Ticket,
        actor: &Actor,
        start: Start,
    ) -> Result<StartOutcome, BoardError> {
        let key = ticket.key.to_string();
        // Resume, Retry and un-park continue the agent's own conversation: what worked beside it comes back too.
        let came_back = match self.inner.board.store().ticket(&ticket.id).await {
            Ok(Some(row)) => {
                row.parked || row.return_mode.as_deref() == Some(crate::recovery::RETURN_RESUME)
            }
            _ => false,
        };
        let mut made = Vec::new();
        let done = self.steps(ticket, actor, start, &mut made).await;
        if let Err((step, _)) = &done
            && !step.worktree_ready()
            && !made.is_empty()
        {
            self.discard(ticket, &made).await;
        }
        match done {
            Ok(Done::Started(session)) => {
                self.set_state(
                    ticket,
                    Status::Working,
                    None,
                    actor,
                    EventKind::Started,
                    json!({
                        "session": session.id,
                        "tool": session.tool,
                        "tool_session_id": session.tool_session_id,
                    }),
                )
                .await?;
                // The start is the agent's first sign of life (the card's "active … ago", ATT-05). A returning
                // ticket is no longer parked. Its first prompt (a Send back's skill, a needs-you answer) stays until
                // the agent shows it got it ([`Board::first_prompt_delivered`]): a resume that can't find its
                // conversation never ran it, and Retry or Resume must send it again (T-0086, T-0112).
                // A ticket whose first turn was refused on the model counted as not started (T-0337): it has
                // started again now.
                sqlx::query(
                    "UPDATE tickets SET last_signal_at = ?, parked = FALSE, reopened = FALSE, return_mode = NULL,
                                        started_at = COALESCE(started_at, ?), worktree_ready = FALSE
                     WHERE id = ?",
                )
                    .bind(now_ms())
                    .bind(now_ms())
                    .bind(&ticket.id)
                    .execute(self.inner.board.store().pool())
                    .await?;
                tracing::info!(ticket = %key, session = %session.id, "agent started");
                // An agent that exited before the ticket was Working wasn't seen as an exit (d0018): check now.
                if let (Ok(now), Some(recovery)) = (
                    self.inner.sessions.info(&session.id),
                    self.inner.recovery.get(),
                ) && !now.is_running()
                    && let Err(e) = recovery.agent_session_ended(&now).await
                {
                    tracing::warn!(ticket = %key, error = %e, "can't record the agent's exit");
                }
                if came_back {
                    let hooks = self
                        .inner
                        .resumed_hooks
                        .lock()
                        .expect("resumed hooks")
                        .clone();
                    for hook in hooks {
                        hook(ticket.id.clone(), session.id.clone()).await;
                    }
                }
                Ok(StartOutcome::Started(session))
            }
            Ok(Done::AgentHeld(held)) => {
                let message = held.message();
                let step = held.step();
                self.set_state(
                    ticket,
                    Status::Held,
                    Some((step, &message)),
                    actor,
                    EventKind::Held,
                    json!({ "step": step, "message": message, "tool": held.on.tool,
                            "agent": held.on.tool.display_name() }),
                )
                .await?;
                tracing::info!(ticket = %key, %message, "held before launch");
                if let Some(gate) = self.inner.gate.get() {
                    gate.nudge();
                }
                Ok(StartOutcome::Held { message })
            }
            // Paused while its steps ran: it waits as it was, its worktree kept, and the step mark goes so a restart
            // doesn't take it for a cut-short start.
            Ok(Done::Kept) => {
                sqlx::query(
                    "UPDATE tickets SET start_problem_step = NULL, start_problem_message = NULL WHERE id = ?",
                )
                .bind(&ticket.id)
                .execute(self.inner.board.store().pool())
                .await?;
                self.publish_changed(ticket).await;
                tracing::info!(ticket = %key, "start kept at the launch: the project is paused");
                Ok(StartOutcome::Kept)
            }
            Ok(Done::NeedsIdentity) => {
                let message = NEEDS_IDENTITY.to_owned();
                self.set_state(
                    ticket,
                    Status::Held,
                    Some((StartStep::GitIdentity, &message)),
                    actor,
                    EventKind::Held,
                    json!({ "step": StartStep::GitIdentity, "message": message }),
                )
                .await?;
                tracing::info!(ticket = %key, "start held: git has no name and email for commits");
                Ok(StartOutcome::Held { message })
            }
            Ok(Done::Held(message)) => {
                self.set_state(
                    ticket,
                    Status::Held,
                    Some((StartStep::SyncBase, &message)),
                    actor,
                    EventKind::Held,
                    json!({ "step": StartStep::SyncBase, "message": message }),
                )
                .await?;
                tracing::info!(ticket = %key, %message, "start held");
                Ok(StartOutcome::Held { message })
            }
            Err((step, e)) => {
                let message = e.to_string();
                // A hook's refusal is kept with its whole output, on the ticket and in its History, though a new
                // ticket's worktree it ran in is gone by now.
                let hook = e.refused_hook();
                let mut payload = json!({ "step": step, "message": message });
                if let Some(hook) = &hook {
                    payload["hook"] = json!(hook);
                }
                self.set_state_with_hook(
                    ticket,
                    Status::StartInterrupted,
                    Some((step, &message)),
                    hook.as_ref(),
                    actor,
                    EventKind::StartInterrupted,
                    payload,
                )
                .await?;
                tracing::warn!(ticket = %key, %step, %message, "start interrupted");
                Ok(StartOutcome::Interrupted { step, message })
            }
        }
    }

    /// `made` gets each repo's worktree when this start made it or its branch for a new ticket, for
    /// [`Starter::discard`] if a later step fails before the room is ready.
    async fn steps(
        &self,
        ticket: &Ticket,
        actor: &Actor,
        start: Start,
        made: &mut Vec<super::Worktree>,
    ) -> Result<Done, (StartStep, StartError)> {
        let inner = &self.inner;
        let board = &inner.board;
        let key = ticket.key.to_string();
        let at = |step: StartStep| move |e: StartError| (step, e);
        let project = board
            .project(ticket.key.project.as_str())
            .await
            .map_err(|e| (StartStep::Base, e.into()))?;
        // The ticket's repos (its rows: a repo added since it was made has one while it hasn't started, 133), each
        // checked out in its room (130).
        let rows = crate::repos::tickets::of_ticket(board.store().pool(), &ticket.id)
            .await
            .map_err(|e| (StartStep::Base, BoardError::from(e).into()))?;
        // With the project's variables, for the user's hooks (ENV-02).
        let git = &board
            .project_git(&project.key)
            .await
            .map_err(|e| (StartStep::Base, e.into()))?;
        // The Agent stage it starts or continues in, and the stages it skips (AGM-08).
        let flow = board
            .effective_flow(&project.key)
            .await
            .map_err(|e| (StartStep::Base, e.into()))?;
        let skips = board
            .ticket_skips(ticket, &flow)
            .await
            .map_err(|e| (StartStep::Base, e.into()))?;
        let agent_stage = resolve::agent_stage_of(&flow, ticket, &skips);
        let returning = Returning::of(board, ticket, agent_stage.map(|s| s.id.as_str()))
            .await
            .map_err(|e| (StartStep::Base, e.into()))?;
        // Waiting before a later Agent stage, not coming back to it (Resume, Retry, a Send back's skill, Park): a new
        // conversation in the worktree it has (STG-07), unless the ticket ran that stage before: walked again (after
        // a Fail to an earlier stage, a drag back), it continues that stage's own conversation (d0131 row 8).
        let next_stage = matches!(ticket.place, Place::Waiting(Some(_))) && returning.is_none();
        let rewalk = match (next_stage, agent_stage) {
            (true, Some(stage)) => {
                StoredConversation::of_stage(board.store().pool(), &ticket.id, &stage.id)
                    .await
                    .map_err(|e| (StartStep::Base, BoardError::from(e).into()))?
                    .map(|c| (c, stage))
            }
            _ => None,
        };
        // The stage's own live session, a later stage's stopped (d0131: a Fail to an earlier stage than the live
        // one); the previous stage's stops at the launch of the next one.
        let own = match next_stage {
            true => None,
            false => own_agent_session(
                board,
                &inner.sessions,
                ticket,
                agent_stage.map(|s| s.id.as_str()),
            )
            .await
            .map_err(|e| (StartStep::Base, e.into()))?,
        };
        // The check before every launch, for a new conversation only (AGT-05, d0088: once, at session start).
        let new_conversation = rewalk.is_none()
            && (next_stage
                || (!returning.as_ref().is_some_and(|r| r.conversation.is_some())
                    && own.is_none()));
        let mut checked = None;
        // An agent never commits under a borrowed name: a session about to launch, a new conversation or a resumed one
        // (Resume, a Send back, Park → Dev), waits until git knows the user's name and email, which only the user's own
        // Save writes ([`Starter::lift_identity_holds`]). A live session it continues launches nothing.
        if own.is_none() {
            for row in &rows {
                if git
                    .missing_identity(Path::new(&row.path))
                    .await
                    .map_err(|e| (StartStep::Base, e.into()))?
                    .is_some()
                {
                    return Ok(Done::NeedsIdentity);
                }
            }
        }
        if new_conversation {
            // The running agent of the Agent stage it starts (AGM-05).
            let agent = resolve::session_who(board, ticket, SessionRole::Developer)
                .await
                .map_err(|e| (StartStep::Base, e.into()))?;
            let runs_on = match inner.gate.get() {
                Some(gate) => match gate
                    .before_launch(SessionRole::Developer, Scope::ticket(ticket), &agent)
                    .await
                    .map_err(|e| (StartStep::Base, e.into()))?
                {
                    Gated::Held(held) => return Ok(Done::AgentHeld(held)),
                    Gated::Launch(runs_on) => runs_on,
                },
                None => RunsOn::who(
                    &agent,
                    board
                        .store()
                        .default_model()
                        .await
                        .map_err(|e| (StartStep::Base, BoardError::from(e).into()))?
                        .as_ref(),
                ),
            };
            checked = Some((runs_on, agent));
        }
        // Its room is there: the root and every repo's worktree.
        let keep_worktree = (returning.is_some() || next_stage)
            && ticket.room_root().is_some_and(|root| root.is_dir())
            && ticket
                .worktrees()
                .iter()
                .all(|(_, w)| Path::new(w).is_dir());

        // The card follows the step git is really on and the hook that runs, until the worktree is ready.
        let running = board
            .git_steps()
            .begin(ticket, GitOperation::Start, ticket.base().branch());
        let git = &git.watched(running.watch());

        // 1. The base, and which base branch to bring up to date.
        self.mark_step(ticket, StartStep::Base).await;
        // Each repo's base branch (the ticket's pick, else the repo's), in the repo's checkout.
        let mut to_sync: Vec<(&Path, String, &str)> = Vec::new();
        if !keep_worktree {
            for row in &rows {
                match row.base_branch.as_deref() {
                    Some(branch) if !branch.is_empty() => {
                        to_sync.push((Path::new(&row.path), branch.to_owned(), &row.name));
                    }
                    _ => {
                        return Err((
                            StartStep::Base,
                            StartError::Other(format!("{key} has no base branch")),
                        ));
                    }
                }
            }
        }

        // 2. Keep the base current, in every repo.
        self.mark_step(ticket, StartStep::SyncBase).await;
        let mut fetched_all = !to_sync.is_empty();
        // Several repos: every repo whose fetch failed is named on the ticket, all at once (tuq 136).
        let several = to_sync.len() > 1;
        let mut warnings = Vec::new();
        for (repo, branch, name) in to_sync {
            git.step(GitStep::UpdateTarget);
            let synced = git
                .sync_base(repo, &branch)
                .await
                .map_err(|e| (StartStep::SyncBase, e.into()))?;
            let fetched = !matches!(synced, BaseSync::FetchFailed(_));
            match synced {
                BaseSync::Diverged { message } => return Ok(Done::Held(message)),
                BaseSync::CheckoutDirty { message } => {
                    self.note(
                        ticket,
                        actor,
                        "base_not_updated",
                        json!({ "message": message }),
                    )
                    .await;
                }
                // d0121: a local (or the user's pick) Delivery starts from the local base as it is, with a warning;
                // a PR flow needs the remote and stops as before.
                BaseSync::FetchFailed(failure) => {
                    let goes_on = board
                        .goes_on_without_remote(ticket)
                        .await
                        .map_err(|e| (StartStep::SyncBase, e.into()))?;
                    if !goes_on {
                        return Err((StartStep::SyncBase, failure.error().into()));
                    }
                    let warning = RemoteWarning {
                        went_on: WentOn::Started,
                        reason: failure.reason(),
                        remote: failure.remote,
                        branch: branch.clone(),
                    };
                    if several {
                        warnings.push(crate::domain::RepoRemoteWarning {
                            repo: name.to_owned(),
                            warning,
                        });
                    } else {
                        board
                            .record_remote_warning(&ticket.id, &warning, actor)
                            .await
                            .map_err(|e| (StartStep::SyncBase, e.into()))?;
                    }
                }
                _ => {}
            }
            fetched_all &= fetched;
        }
        board
            .record_remote_warnings(&ticket.id, &warnings, actor)
            .await
            .map_err(|e| (StartStep::SyncBase, e.into()))?;
        if fetched_all {
            board
                .clear_remote_warning(&ticket.id)
                .await
                .map_err(|e| (StartStep::SyncBase, e.into()))?;
        }

        // 3. Branch, worktree, base_sha.
        self.mark_step(ticket, StartStep::Worktree).await;
        // A folder an earlier attempt made is reused, never seeded twice (SES-02): the repos whose worktree is made
        // afresh now.
        let room = super::worktree::start_room(board, &inner.data, &project, &ticket.id, &key)
            .await
            .map_err(at(StartStep::Worktree))?;
        let afresh: HashSet<String> = match keep_worktree {
            true => HashSet::new(),
            false => room
                .repos
                .iter()
                .filter(|r| !r.worktree.join(".git").exists())
                .map(|r| r.repo.id.clone())
                .collect(),
        };
        let new_worktree = !afresh.is_empty();
        // A worktree an earlier attempt set up whose agent didn't launch (a launch that failed, a pause at the launch)
        // is ready: env files, resources and setup aren't done again. A worktree made afresh never is.
        let ready = !keep_worktree
            && !new_worktree
            && sqlx::query_scalar::<_, bool>("SELECT worktree_ready FROM tickets WHERE id = ?")
                .bind(&ticket.id)
                .fetch_optional(board.store().pool())
                .await
                .map_err(|e| (StartStep::Worktree, BoardError::from(e).into()))?
                .unwrap_or(false);
        if new_worktree {
            self.set_worktree_ready(ticket, false)
                .await
                .map_err(|e| (StartStep::Worktree, e.into()))?;
        }
        let prepared = prepare_room(board, &inner.data, &key)
            .await
            .map_err(at(StartStep::Worktree))?;
        made.extend(
            prepared
                .worktrees
                .iter()
                .filter(|w| !w.made.is_empty())
                .cloned(),
        );
        // A room without a home is in no repo: its tools trust it as they trust a worktree of a project's repo.
        if !prepared.worktrees.iter().any(|w| w.path == prepared.root) {
            board.trust().record_folder(&prepared.root).await;
        }
        let checkout = |repo_id: &str| -> &Path {
            rows.iter()
                .find(|r| r.repo_id == repo_id)
                .map_or(Path::new(&project.one_repo().path), |r| Path::new(&r.path))
        };
        if board
            .store()
            .ticket(&ticket.id)
            .await
            .map_err(|e| (StartStep::Worktree, e.into()))?
            .is_some_and(|row| row.reopened)
        {
            for worktree in &prepared.worktrees {
                self.update_reopened(ticket, worktree, checkout(&worktree.repo_id), actor)
                    .await
                    .map_err(at(StartStep::Worktree))?;
            }
        }
        drop(running);
        self.publish_changed(ticket).await;
        // Seeding never fails a start (WRM-04): each repo's worktree made afresh, from that repo's warm build.
        let mut seeded = Vec::new();
        if let Some(seeder) = inner.seeder.get() {
            for worktree in prepared
                .worktrees
                .iter()
                .filter(|w| afresh.contains(&w.repo_id))
            {
                let Some(in_repo) = project.for_repo(&worktree.repo_id) else {
                    continue;
                };
                if let Some(seed) = seeder
                    .seed(board, git, &in_repo, &key, &worktree.path, false)
                    .await
                {
                    seeded.push(seed);
                }
            }
        }

        // 4 and 5. Env files and the setup command, from each repo's settings (d0023, 137).
        self.mark_step(ticket, StartStep::EnvFiles).await;
        let settings = board
            .project_settings(&project.key)
            .await
            .map_err(|e| (StartStep::EnvFiles, e.into()))?;
        let mut in_repo = Vec::new();
        for worktree in &prepared.worktrees {
            let own = board
                .settings_in_repo(&project.key, &worktree.repo_id)
                .await
                .map_err(|e| (StartStep::EnvFiles, e.into()))?;
            in_repo.push((worktree, own));
        }
        if !keep_worktree && !ready {
            // The log begins with where each worktree was seeded from, even if the env files fail.
            let log = inner
                .data
                .setup_log_path(&key)
                .map_err(|e| (StartStep::Setup, e.into()))?;
            let first_line = (!seeded.is_empty()).then(|| {
                seeded
                    .iter()
                    .map(|s| s.log_line())
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            if let Err(e) = begin_setup_log(&log, first_line.as_deref()) {
                tracing::warn!(ticket = %key, error = %e, "can't begin the setup log");
            }
            for (worktree, own) in &in_repo {
                copy_env_files(checkout(&worktree.repo_id), &worktree.path, &own.env_files)
                    .map_err(at(StartStep::EnvFiles))?;
            }
            // The ticket's own resources, before setup so setup can use them (M19-d, d0087): once, in the repo the
            // project picked ("Runs in", 137), else its first.
            self.mark_step(ticket, StartStep::Resources).await;
            let runs_in =
                crate::repos::room::resources_repo(&project, settings.resources_run_in.as_deref());
            let resources_in = prepared
                .worktrees
                .iter()
                .find(|w| w.repo_id == runs_in.id)
                .unwrap_or(&prepared.worktrees[0]);
            self.resources()
                .create(
                    board,
                    &inner.data,
                    &project,
                    ticket,
                    &resources_in.path,
                    &log,
                )
                .await
                .map_err(at(StartStep::Resources))?;
            self.mark_step(ticket, StartStep::Setup).await;
            let recorded = board
                .store()
                .ticket(&ticket.id)
                .await
                .map_err(|e| (StartStep::Setup, e.into()))?
                .and_then(|row| row.resource_name);
            let own = command_vars(
                &inner.data,
                &project,
                &ticket.key,
                recorded.as_deref(),
                &settings,
            );
            let project_env = applied(&settings.env_vars, Os::current());
            // Every repo is set up, changed or not (137), each in its own worktree.
            for (worktree, in_repo) in &in_repo {
                run_setup(
                    &in_repo.setup_command,
                    &worktree.path,
                    &log,
                    &project_env,
                    &own,
                )
                .await
                .map_err(at(StartStep::Setup))?;
            }
            // The worktree was set up afresh: whatever build it has is in it.
            if build_state(ticket) != BuildState::Present {
                board
                    .store()
                    .set_build_state(&ticket.id, BuildState::Present, None)
                    .await
                    .map_err(|e| (StartStep::Setup, e.into()))?;
            }
            // Ready: from here on a failed start keeps the worktree, and Retry start only launches again.
            self.set_worktree_ready(ticket, true)
                .await
                .map_err(|e| (StartStep::Setup, e.into()))?;
        } else if keep_worktree && let Some(env) = inner.ticket_env.get() {
            // A returning ticket whose build was freed at Review (a full limit or a gone session): it comes back
            // before the agent does (M19-c). Always asked, never judged from `ticket` (read without the ticket's
            // lock): a Free still moving the build out when the ticket was queued again finishes first, and the
            // fetch reads the ticket again under the lock (a build still there costs one read).
            if build_state(ticket) != BuildState::Present {
                self.mark_step(ticket, StartStep::Setup).await;
            }
            env.fetch_build(ticket, FetchWhy::Start)
                .await
                .map_err(at(StartStep::Setup))?;
        }

        // 6. The ports: the agent's and one per app (agents run the app).
        self.mark_step(ticket, StartStep::Ports).await;
        // One port per app, keyed by its name, across every repo's apps (137: names are unique in the project).
        let mut apps: Vec<String> = Vec::new();
        for (_, in_repo) in &in_repo {
            for app in in_repo.port_apps() {
                if !apps.contains(&app) {
                    apps.push(app);
                }
            }
        }
        if in_repo.is_empty() {
            apps = settings.port_apps();
        }
        let ports = inner
            .ports
            .allocate(&ticket.id, &apps)
            .await
            .map_err(|e| (StartStep::Ports, StartError::Other(e.to_string())))?;

        // 7. The agent. The stage's own session still running from an earlier attempt is reused; the previous
        // stage's is stopped.
        self.mark_step(ticket, StartStep::Launch).await;
        if next_stage
            && let Some(previous) = inner.sessions.running_of(&ticket.id, SessionKind::Agent)
            && let Err(e) = inner.sessions.stop(&previous.id).await
        {
            tracing::warn!(ticket = %key, error = %e, "can't stop the previous stage's session");
        }
        let own = match own {
            // Still live after the steps.
            Some(_) => own_agent_session(
                board,
                &inner.sessions,
                ticket,
                agent_stage.map(|s| s.id.as_str()),
            )
            .await
            .map_err(|e| (StartStep::Launch, e.into()))?,
            None => None,
        };
        if let Some(running) = own {
            if let (Some(skill), Some(deliveries)) = (
                returning.as_ref().and_then(|r| r.skill.as_deref()),
                inner.deliveries.get(),
            ) {
                // A skill runs only on a tool that has it: nothing is typed, and the start stops saying which skill
                // the session's tool doesn't have (Retry start asks again). Otaq's own skills always pass.
                if let Some(tool) = running.tool
                    && let Some(missing) = board.skill_missing_on(ticket, tool, Some(skill)).await
                {
                    return Err((
                        StartStep::Launch,
                        StartError::Other(crate::flow::proposal::missing_skill_text(
                            tool, &missing,
                        )),
                    ));
                }
                // Typed by its name (T2); what came back follows the skill (CMT-05), never a note's text.
                let text = deliveries.skill_text(
                    &running.id,
                    skill,
                    returning.as_ref().and_then(|r| r.prompt.as_deref()),
                );
                // A Send back or a conflict waiting for the agent's slot: pending for it once typed (d0118).
                let queued = match HandOffKind::of_skill(skill) {
                    Some(kind) => {
                        deliveries
                            .queue_hand_off(&running.id, HandOff::new(kind, text))
                            .await
                    }
                    None => {
                        deliveries
                            .queue_delivery(&running.id, DeliveryKind::Skill, &text)
                            .await
                    }
                };
                queued.map_err(|e| (StartStep::Launch, StartError::Other(e.to_string())))?;
            }
            return Ok(Done::Started(Box::new(running)));
        }
        // A new conversation's own first message: the instructions of a drag back into a stage that never ran.
        let instructions = returning
            .as_ref()
            .filter(|r| r.conversation.is_none())
            .and_then(|r| r.prompt.clone());
        let conversation = returning.and_then(|r| {
            let prompt = r.first_prompt();
            r.conversation.map(|c| (c, prompt))
        });
        // A new conversation runs on the agent resolved at the check (AGM-05: the start, Retry start, Start from
        // scratch); a resumed one on the tool, model and agent it ran on (ADP-04, d0088).
        let mut agent_new: Option<Who> = None;
        // A new conversation of a stage whose skill isn't Otaq's: typed once Otaq's workflow skill's turn ended.
        let mut task_skill: Option<String> = None;
        let (runs_on, resume, first_prompt) = match (conversation, rewalk) {
            (Some((c, prompt)), _) => (RunsOn::resumed(&c), Some(c.id), prompt),
            // Walked again: its own conversation, on the tool and model it ran on, told why it is back (d0122's
            // first prompt, never a slash command).
            (None, Some((c, stage))) => {
                let text = rewalk_text(board, ticket, &flow, stage)
                    .await
                    .map_err(|e| (StartStep::Launch, e.into()))?;
                (
                    RunsOn::resumed(&c),
                    Some(c.id),
                    Some(FirstPrompt::Text(text)),
                )
            }
            (None, None) => {
                // The stage's own skill (Q261) when it is Otaq's (`otaq:work-ticket` for Dev); any other
                // (`tuq:product-spec`, the user's `team-dev`) is the stage's task skill, typed after Otaq's
                // `work-ticket` (decision 081).
                let named = agent_stage.and_then(|stage| stage.skill.as_deref());
                task_skill = crate::skills::task_skill(named).map(str::to_owned);
                let skill = match named.map(str::trim).filter(|n| !n.is_empty()) {
                    Some(own) if task_skill.is_none() => own.to_owned(),
                    _ => WORK_TICKET_SKILL.to_owned(),
                };
                let runs_on = match checked {
                    Some((runs_on, agent)) => {
                        agent_new = Some(agent);
                        runs_on
                    }
                    None => {
                        let agent = resolve::session_who(board, ticket, SessionRole::Developer)
                            .await
                            .map_err(|e| (StartStep::Launch, e.into()))?;
                        let default = board
                            .store()
                            .default_model()
                            .await
                            .map_err(|e| (StartStep::Launch, BoardError::from(e).into()))?;
                        RunsOn::who(&agent, default.as_ref())
                    }
                };
                (
                    runs_on,
                    None,
                    Some(FirstPrompt::Skill {
                        name: skill,
                        message: instructions,
                    }),
                )
            }
        };
        // The task skill runs only on a tool that has it (a `tuq:` one installs tuq first, decision 103): the check
        // before the launch held the stage already when it didn't; this is the same check, so nothing launches
        // that can't run its task skill.
        if let Some(task) = &task_skill {
            let tool = inner.adapters.of_session(runs_on.tool).tool();
            if let Some(missing) = board.skill_missing_on(ticket, tool, Some(task)).await {
                return Err((
                    StartStep::Launch,
                    StartError::Other(crate::flow::proposal::missing_skill_text(tool, &missing)),
                ));
            }
        }
        match self
            .launch(
                ticket,
                &project,
                &prepared.root,
                ports.agent,
                runs_on,
                resume,
                first_prompt,
                start,
            )
            .await
        {
            Ok(session) => {
                if let Some(task) = &task_skill {
                    self.queue_task_skill(ticket, &session, task).await;
                }
                Ok(Done::Started(Box::new(session)))
            }
            // The backstop refused it: the project was paused meanwhile.
            Err(_)
                if self
                    .kept(ticket, start)
                    .await
                    .map_err(|e| (StartStep::Launch, e.into()))? =>
            {
                Ok(Done::Kept)
            }
            Err(e) => {
                // A launch that failed because of its tool: checked again, then held if it can't start now.
                if let (Some(gate), Some(agent)) = (inner.gate.get(), agent_new.as_ref())
                    && let Some(held) = gate
                        .after_failed_launch(SessionRole::Developer, Scope::ticket(ticket), agent)
                        .await
                        .map_err(|e| (StartStep::Launch, e.into()))?
                {
                    return Ok(Done::AgentHeld(Box::new(held)));
                }
                Err((StartStep::Launch, e))
            }
        }
    }

    /// The stage's task skill (decision 081), queued for the new `session`: Otaq's `work-ticket` runs first, and the
    /// task skill is typed once that turn ends and the input line is empty (d0048), as the session's tool types a skill
    /// (`/tuq:product-spec`, `$tuq:product-spec`). The agent's own `stage next` / `stage done` waits for it (refused
    /// until it is typed: the task skill decides whether the stage has anything to do, decision 098). Otaq's own stage
    /// ends and the user's moves end the stage's run, which removes it ([`Deliveries::queue_task_skill`]).
    async fn queue_task_skill(&self, ticket: &Ticket, session: &SessionInfo, task: &str) {
        let Some(deliveries) = self.inner.deliveries.get() else {
            tracing::warn!(ticket = %ticket.key, task, "no deliveries: the stage's task skill can't be typed");
            return;
        };
        // A repo's skill (`backend:run-tests`, tuq 135) is typed as its file to follow, in every tool.
        let text = match self
            .inner
            .board
            .repo_skill(
                ticket.key.project.as_str(),
                Some(&ticket.key.to_string()),
                task,
            )
            .await
        {
            Some((repo, skill, _)) => crate::skills::in_repos::follow_prompt(&repo, &skill),
            None => deliveries.skill_text(&session.id, task, None),
        };
        if let Err(e) = deliveries.queue_task_skill(&session.id, &text).await {
            tracing::warn!(ticket = %ticket.key, task, error = %e, "can't queue the stage's task skill");
        }
    }

    /// Builds the agent's launch and spawns its session.
    #[allow(clippy::too_many_arguments)]
    async fn launch(
        &self,
        ticket: &Ticket,
        project: &crate::store::projects::Project,
        cwd: &Path,
        port: u16,
        runs_on: RunsOn,
        resume: Option<String>,
        first_prompt: Option<FirstPrompt>,
        start: Start,
    ) -> Result<SessionInfo, StartError> {
        let inner = &self.inner;
        // A resume on a model its tool no longer runs goes on another one, said in History (decision 117).
        let resumed_note = resume.as_ref().and_then(|_| {
            inner
                .adapters
                .of_session(runs_on.tool)
                .resume_note(runs_on.model.as_deref())
        });
        // Otaq writes no skill into the worktree: the tool loads Otaq's own from its plugin and the user's itself (T2).
        let mut launched = inner
            .adapters
            .launch(
                runs_on.tool,
                &LaunchRequest {
                    role: LaunchRole::TicketAgent,
                    cwd: cwd.to_owned(),
                    project: project.key.clone(),
                    ticket: Some(ticket.key.clone()),
                    port,
                    first_prompt,
                    resume,
                    model: runs_on.model,
                    effort: runs_on.effort.clone(),
                    title: Some(ticket.title.clone()),
                    theme: inner.board.theme_in_use().await,
                },
            )
            .map_err(|e| StartError::Other(e.to_string()))?;
        // Above several repos, each repo's MCP servers, started in its folder (tuq 140), and its git folders; one repo: nothing.
        crate::repos::config::add_to_launch(
            &inner.board,
            &inner.adapters,
            &mut launched,
            project,
            &ticket.id,
            &ticket.key.to_string(),
            cwd,
        )
        .await;
        let session = inner
            .sessions
            .prepared(launched.prepare)
            .spawn(SpawnSpec {
                kind: SessionKind::Agent,
                start,
                project_id: project.id.clone(),
                project_key: project.key.clone(),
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
            .map_err(|e| StartError::Other(e.to_string()))?;
        if let Some(message) = resumed_note {
            self.note(
                ticket,
                &Actor::current_user(),
                "resumed_on_another_model",
                json!({ "message": message }),
            )
            .await;
        }
        Ok(session)
    }

    /// Records whether the ticket's worktree is set up for an agent that hasn't launched yet (`worktree_ready`).
    async fn set_worktree_ready(&self, ticket: &Ticket, ready: bool) -> Result<(), BoardError> {
        sqlx::query("UPDATE tickets SET worktree_ready = ? WHERE id = ?")
            .bind(ready)
            .bind(&ticket.id)
            .execute(self.inner.board.store().pool())
            .await?;
        Ok(())
    }

    /// A new ticket's start failed before its worktree was ready, after making its worktree or branch: what it made
    /// goes, so that Retry start does the whole start again with every start hook (a reopened ticket's worktree is
    /// never in `worktree.made`).
    async fn discard(&self, ticket: &Ticket, made: &[super::Worktree]) {
        let board = &self.inner.board;
        let key = ticket.key.to_string();
        let (project, git) = match board.project(ticket.key.project.as_str()).await {
            Ok(project) => match board.project_git(&project.key).await {
                Ok(git) => (project, git),
                Err(e) => {
                    tracing::warn!(ticket = %key, error = %e, "can't remove a failed start's worktree");
                    return;
                }
            },
            Err(e) => {
                tracing::warn!(ticket = %key, error = %e, "can't remove a failed start's worktree");
                return;
            }
        };
        let room = match crate::repos::room::ticket_room(
            board.store().pool(),
            &self.inner.data,
            &project,
            &ticket.id,
            &key,
        )
        .await
        {
            Ok(room) => room,
            Err(e) => {
                tracing::warn!(ticket = %key, error = %e, "can't remove a failed start's worktree");
                return;
            }
        };
        super::worktree::discard_all(board, &ticket.id, &git, &self.inner.data, &room, made).await;
        tracing::info!(ticket = %key, "what a failed start made is removed");
    }

    /// A reopened ticket's old branch is first brought up to date with no tokens: the current base is merged into
    /// it, never rebased (GIT-06; the checkpoint rule keeps uncommitted files). Clean: the new `base_sha` is recorded.
    /// A conflict leaves the branch as it was and records "conflicts with `main`" for `otaq prime`; the agent still
    /// starts. A hook that refuses the merge commit stops the start, kept on the ticket with its output (GIT-02); the checkpoint that keeps uncommitted
    /// files for a moment runs no hook, so half-done work or its message never stops a start.
    async fn update_reopened(
        &self,
        ticket: &Ticket,
        worktree: &super::Worktree,
        repo: &Path,
        actor: &Actor,
    ) -> Result<(), StartError> {
        use crate::board::conflicts::{Conflict, ConflictReason};
        use crate::git::checkpoint::UpdateOutcome;
        let board = &self.inner.board;
        let git = &board
            .ticket_git(ticket.key.project.as_str(), &ticket.id)
            .await?;
        let onto = super::worktree::branch_commit(git, repo, &worktree.base_branch).await?;
        // By the base's name while it points at `onto`: the merge message is git's plain "Merge branch 'main' into …".
        let local = git
            .resolve(repo, &format!("refs/heads/{}", worktree.base_branch))
            .await?;
        let rev = match local {
            Some(at) if at == onto => worktree.base_branch.as_str(),
            _ => onto.as_str(),
        };
        let outcome = match git.merge_with_checkpoint(&worktree.path, rev).await {
            Ok(outcome) => outcome,
            Err(e) => {
                return Err(update_refused(
                    e,
                    &ticket.key.to_string(),
                    &worktree.base_branch,
                ));
            }
        };
        let payload = match outcome {
            UpdateOutcome::Clean => {
                crate::repos::tickets::set(
                    board.store().pool(),
                    &ticket.id,
                    &worktree.repo_id,
                    crate::repos::tickets::Field::BaseSha,
                    Some(&onto),
                )
                .await?;
                board.clear_conflict(&ticket.id).await?;
                json!({ "onto": worktree.base_branch, "sha": onto, "how": "merge" })
            }
            UpdateOutcome::Conflict { files } | UpdateOutcome::UndoConflict { files } => {
                board
                    .set_conflict(
                        &ticket.id,
                        &Conflict {
                            target: worktree.base_branch.clone(),
                            files: files.clone(),
                            reason: ConflictReason::Reopen,
                            moved: Vec::new(),
                        },
                    )
                    .await?;
                json!({ "onto": worktree.base_branch, "conflict": files, "how": "merge" })
            }
        };
        let mut tx = board
            .store()
            .begin_write()
            .await
            .map_err(crate::store::StoreError::from)?;
        record_event(
            &mut tx,
            &ticket.id,
            EventKind::UpdatedFromBase,
            actor,
            payload,
        )
        .await?;
        tx.commit().await.map_err(crate::store::StoreError::from)?;
        Ok(())
    }

    /// Sets the ticket's status and start problem, records the event and tells clients.
    async fn set_state(
        &self,
        ticket: &Ticket,
        status: Status,
        problem: Option<(StartStep, &str)>,
        actor: &Actor,
        kind: EventKind,
        payload: Value,
    ) -> Result<Ticket, BoardError> {
        self.set_state_with_hook(ticket, status, problem, None, actor, kind, payload)
            .await
    }

    /// [`Starter::set_state`], with the hook that refused the start kept beside its problem.
    #[allow(clippy::too_many_arguments)]
    async fn set_state_with_hook(
        &self,
        ticket: &Ticket,
        status: Status,
        problem: Option<(StartStep, &str)>,
        hook: Option<&crate::git::RefusedHook>,
        actor: &Actor,
        kind: EventKind,
        payload: Value,
    ) -> Result<Ticket, BoardError> {
        let hook = hook.and_then(|h| serde_json::to_string(h).ok());
        let board = &self.inner.board;
        let now = now_ms();
        // Started: into the Agent stage it waited before (the first one it runs while waiting to begin), past the stages
        // it skips. Any other status keeps it waiting where it is.
        let begun = match status {
            Status::Working => Some(self.begin(ticket).await?),
            _ => None,
        };
        let mut tx = board.store().begin_write().await?;
        if let Some(begun) = &begun {
            begun.record(&mut tx, &ticket.id, None).await?;
        }
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = COALESCE(?, stage_id), state = ?, start_problem_step = ?,
                                start_problem_message = ?, start_problem_hook = ?, updated_by = ?, updated_at = ?,
                                wait_kind = CASE WHEN ? THEN wait_kind ELSE NULL END, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(begun.as_ref().and_then(|b| b.place.stage_id()))
        .bind(status.as_str())
        .bind(problem.map(|(step, _)| step.as_str()))
        .bind(problem.map(|(_, message)| message))
        .bind(hook)
        .bind(actor.to_string())
        .bind(now)
        // Begun (or anything else that leaves the wait), it waits no more; still waiting, it keeps how it came to.
        .bind(status.is_queued())
        .bind(status.as_str())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        record_event(&mut tx, &ticket.id, kind, actor, payload).await?;
        tx.commit().await?;
        let after = board.ticket_by_id(&ticket.id).await?;
        self.publish(&after, ticket.status != after.status);
        Ok(after)
    }

    /// Where the scheduler's start takes a waiting ticket in its project's flow ([`Move::Begin`]). A stage the flow
    /// no longer has (the flow changed while it waited) starts it in the first Agent stage instead.
    async fn begin(&self, ticket: &Ticket) -> Result<Moved, BoardError> {
        let board = &self.inner.board;
        let waiting = if ticket.place.is_waiting() {
            ticket.place.clone()
        } else {
            Place::Waiting(None)
        };
        let at = Ticket {
            place: waiting,
            ..ticket.clone()
        };
        match board.moved(&at, Status::Queued, Move::Begin).await {
            Ok(begun) => Ok(begun),
            Err(_) => {
                let first = Ticket {
                    place: Place::Waiting(None),
                    ..ticket.clone()
                };
                board.moved(&first, Status::Queued, Move::Begin).await
            }
        }
    }

    /// Records a note in the ticket's history without changing its status.
    async fn note(&self, ticket: &Ticket, actor: &Actor, what: &str, payload: Value) {
        let result = async {
            let mut tx = self.inner.board.store().begin_write().await?;
            let mut payload = payload;
            payload["note"] = json!(what);
            record_event(&mut tx, &ticket.id, EventKind::StartNote, actor, payload).await?;
            tx.commit().await?;
            Ok::<_, BoardError>(())
        }
        .await;
        if let Err(e) = result {
            tracing::warn!(ticket = %ticket.key, error = %e, "can't record a start note");
        }
    }

    async fn publish_changed(&self, ticket: &Ticket) {
        if let Ok(after) = self.inner.board.ticket_by_id(&ticket.id).await {
            self.publish(&after, false);
        }
    }

    fn publish(&self, ticket: &Ticket, status_changed: bool) {
        let project = ticket.key.project.to_string();
        self.inner.events.publish(Event::TicketChanged {
            project: project.clone(),
            id: ticket.id.clone(),
            key: ticket.key.clone(),
        });
        if status_changed {
            self.inner.events.publish(Event::CardStatusChanged {
                project,
                id: ticket.id.clone(),
                key: ticket.key.clone(),
                status: ticket.status,
            });
        }
    }
}

/// Where the ticket's build was when it was read.
fn build_state(ticket: &Ticket) -> BuildState {
    ticket
        .work
        .as_ref()
        .map(|w| w.build_state)
        .unwrap_or_default()
}

enum Done {
    Started(Box<SessionInfo>),
    /// The base diverged.
    Held(String),
    /// The check before the launch held it.
    AgentHeld(Box<Held>),
    /// The project was paused before the launch (an automatic start).
    Kept,
    /// git has no name and email to sign the agent's commits with: nothing started.
    NeedsIdentity,
}

/// A ticket coming back to Dev with its work: parked, sent back to its agent with a skill to run, or resumed
/// after it was interrupted (or started from scratch in the same worktree).
struct Returning {
    /// The skill to run once the agent is live (`address-review`, `restack`); `None` for a parked ticket.
    skill: Option<String>,
    /// The user's answer from Needs you to an Interrupted question (ATT-08), sent as the resumed
    /// conversation's first prompt; with a skill, what follows it (a Send back's "SHOP-18 was sent back to Dev with
    /// a comment. Run `otaq prime`.", CMT-05).
    prompt: Option<String>,
    /// The conversation of its latest agent session, continued with its tool's resume.
    conversation: Option<StoredConversation>,
    /// The user's Resume, Resume all or Retry brought it back (`return_mode` "resume").
    resumed: bool,
    /// It was dragged back from Parked.
    parked: bool,
}

impl Returning {
    /// What the resumed conversation gets first: the skill followed by its text, else the needs-you answer, else (a
    /// Resume, or a drag back from Parked, with nothing waiting) "Carry on where you left off" (d0122): an agent
    /// that comes back with no prompt would sit idle at it while the card says Working.
    fn first_prompt(&self) -> Option<FirstPrompt> {
        match (&self.skill, &self.prompt) {
            (Some(name), message) => Some(FirstPrompt::Skill {
                name: name.clone(),
                message: message.clone(),
            }),
            (None, Some(prompt)) => Some(FirstPrompt::Text(prompt.clone())),
            (None, None) if self.resumed => {
                Some(FirstPrompt::Text(crate::recovery::carry_on_text()))
            }
            (None, None) if self.parked => Some(FirstPrompt::Text(
                crate::recovery::carry_on_after_park_text(),
            )),
            (None, None) => None,
        }
    }
}

impl Returning {
    /// `stage`: the Agent stage it comes back to, whose own conversation continues when it has one.
    async fn of(
        board: &Board,
        ticket: &Ticket,
        stage: Option<&str>,
    ) -> Result<Option<Self>, BoardError> {
        let Some(row) = board.store().ticket(&ticket.id).await? else {
            return Ok(None);
        };
        if row.resume_skill.is_none() && !row.parked && row.return_mode.is_none() {
            return Ok(None);
        }
        // Start from scratch: the same worktree, a new conversation; a drag back into a stage that never ran gives
        // it the user's instructions (FLW-18, Start from scratch keeps none).
        if row.return_mode.as_deref() == Some(crate::recovery::RETURN_SCRATCH) {
            return Ok(Some(Self {
                skill: None,
                prompt: row.resume_prompt,
                conversation: None,
                resumed: false,
                parked: row.parked,
            }));
        }
        let pool = board.store().pool();
        let conversation = match stage {
            Some(stage) => StoredConversation::coming_back_to(pool, &ticket.id, stage).await?,
            None => StoredConversation::latest_agent(pool, &ticket.id).await?,
        };
        Ok(Some(Self {
            skill: row.resume_skill,
            prompt: row.resume_prompt,
            conversation,
            resumed: row.return_mode.as_deref() == Some(crate::recovery::RETURN_RESUME),
            parked: row.parked,
        }))
    }
}

/// Where a ticket whose Agent stage didn't start waits again (Start failed): before the stage it was starting, or
/// waiting to begin (no stage) when that is the flow's first stage, as [`Starter::model_refused`] places it.
pub async fn waits_before(board: &Board, ticket: &Ticket) -> Result<Option<String>, BoardError> {
    let flow = board.effective_flow(ticket.key.project.as_str()).await?;
    let skips = board.ticket_skips(ticket, &flow).await?;
    Ok(ticket
        .place
        .stage()
        .filter(|id| {
            first_stage(&flow, &skips)
                .1
                .is_none_or(|first| first.id != *id)
        })
        .map(str::to_owned))
}

/// The ticket's live agent session when it is the Agent stage `stage`'s own ([`crate::session::own_stage`]; one that
/// ran no stage yet counts as any stage's), and any live one when `stage` isn't an Agent stage. A live session of
/// another Agent stage is stopped first: the card left that stage, and `stage`'s own conversation resumes in its place
/// (d0131: a Fail to a stage before the live one; d0108 sessions rule 4).
pub async fn own_agent_session(
    board: &Board,
    sessions: &Sessions,
    ticket: &Ticket,
    stage: Option<&str>,
) -> Result<Option<SessionInfo>, BoardError> {
    let Some(live) = sessions.running_of(&ticket.id, SessionKind::Agent) else {
        return Ok(None);
    };
    let flow = board.effective_flow(ticket.key.project.as_str()).await?;
    let Some(stage) = stage.filter(|id| flow.stage(id).is_some_and(|s| s.is_agent_stage())) else {
        return Ok(Some(live));
    };
    match crate::session::own_stage(board.store().pool(), &live.id).await? {
        Some(own) if own != stage => {
            if let Err(e) = sessions.stop(&live.id).await {
                tracing::warn!(ticket = %ticket.key, error = %e, "can't stop the other stage's session");
            }
            Ok(None)
        }
        _ => Ok(Some(live)),
    }
}

/// What a re-walked Agent stage's conversation is told first (d0131 row 8, d0122): why the card is back, from its
/// stage runs. "SHOP-40 is back in Tech spec: Spec review sent it to Product spec, which finished. Run `otaq prime`.";
/// after a drag back "…: you moved it back to Product spec, which finished. …"; else "…: Product spec finished. …".
async fn rewalk_text(
    board: &Board,
    ticket: &Ticket,
    flow: &crate::flow::Flow,
    stage: &crate::flow::Stage,
) -> Result<String, BoardError> {
    let key = ticket.key.to_string();
    let runs = board.stage_runs(&key).await?;
    let history = board.history(&key).await?;
    let name = |id: &str| flow.stage(id).map_or(id, |s| s.name.as_str()).to_owned();
    let dragged = history
        .iter()
        .rfind(|e| matches!(e.kind, EventKind::SentBack | EventKind::Dragged))
        .is_some_and(|e| e.kind == EventKind::Dragged);
    let why = rewalk_why(&runs, &stage.id, dragged, name);
    let why = why.map_or_else(String::new, |why| format!(": {why}"));
    Ok(format!(
        "{key} is back in {}{why}. Run `{} prime`.",
        stage.name,
        naming::COMMAND_NAME
    ))
}

/// Why the card is back in the Agent stage `here` ([`rewalk_text`]), from the ticket's runs (oldest first): the Agent
/// stage that just finished, and the visit before its latest one, every consecutive run of one stage (a round
/// stored from when a check could have several agents has one run per agent; it failed when any of them did). `dragged`: the latest way back was a drag.
fn rewalk_why(
    runs: &[crate::board::stage_runs::StageRun],
    here: &str,
    dragged: bool,
    name: impl Fn(&str) -> String,
) -> Option<String> {
    let at = runs
        .iter()
        .rposition(|r| r.kind == "agent" && r.stage != here && r.result == Some(RunResult::Done))?;
    let done = &runs[at].stage;
    // The runs of the visit before the finished stage's (consecutive runs of that stage are one visit too).
    let before: Vec<_> = runs[..=at]
        .iter()
        .rev()
        .skip_while(|r| r.stage == *done)
        .collect();
    let visit: Vec<_> = before
        .iter()
        .take_while(|r| before.first().is_some_and(|f| f.stage == r.stage))
        .collect();
    let failed = visit.iter().any(|r| r.result == Some(RunResult::Failed));
    let check = visit.iter().any(|r| r.kind == "check");
    Some(match visit.first() {
        Some(prev) if failed && check => format!(
            "{} sent it to {}, which finished",
            name(&prev.stage),
            name(done)
        ),
        Some(_) if dragged => format!("you moved it back to {}, which finished", name(done)),
        Some(prev) if failed => format!(
            "{} sent it to {}, which finished",
            name(&prev.stage),
            name(done)
        ),
        _ => format!("{} finished", name(done)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::stage_runs::StageRun;

    fn run(stage: &str, kind: &str, result: RunResult) -> StageRun {
        StageRun {
            stage: stage.into(),
            kind: kind.into(),
            session: None,
            agent: None,
            model: None,
            round: None,
            result: Some(result),
            summary: None,
            started_at: 0,
            ended_at: Some(0),
        }
    }

    /// A check of two agents whose passing agent's run comes last still sent the card back (the visit failed when
    /// any of its runs did).
    #[test]
    fn the_rewalk_names_a_failed_check_of_several_agents() {
        let name = |id: &str| match id {
            "product-spec" => "Product spec".to_owned(),
            "security" => "Security".to_owned(),
            other => other.to_owned(),
        };
        let runs = [
            run("product-spec", "agent", RunResult::Done),
            run("dev", "agent", RunResult::Done),
            run("security", "check", RunResult::Failed),
            run("security", "check", RunResult::Passed),
            run("product-spec", "agent", RunResult::Cancelled),
            run("product-spec", "agent", RunResult::Done),
        ];
        assert_eq!(
            rewalk_why(&runs, "dev", false, name).as_deref(),
            Some("Security sent it to Product spec, which finished")
        );
        let passed = [
            run("security", "check", RunResult::Passed),
            run("product-spec", "agent", RunResult::Done),
        ];
        assert_eq!(
            rewalk_why(&passed, "dev", false, name).as_deref(),
            Some("Product spec finished")
        );
        assert_eq!(
            rewalk_why(&passed, "dev", true, name).as_deref(),
            Some("you moved it back to Product spec, which finished")
        );
    }
}
