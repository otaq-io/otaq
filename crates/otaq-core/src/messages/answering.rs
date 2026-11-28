//! Finished tickets answer automatically (MSG-03; d0030, the one explicit exception to d0018's "nothing launches
//! an agent without a click"). A question to a ticket with no live session but a stored conversation (normally a
//! merged parent), with "Let finished tickets answer questions" on: Otaq recreates the worktree **at the same
//! path** on the ticket's kept branch, resumes the conversation answer-only on the tool it ran on, with the
//! answer-question skill as its first prompt (session kind `answer`), and once `otaq answer` arrives ends the session and
//! removes the worktree, unless files changed there (then it is kept and listed in Cleanup). While the tool the
//! target's conversation ran on has an active usage limit the question waits, until that tool's Resume (USG-10;
//! d0020: nothing resumes by itself, so not at the reset alone); another tool's limit doesn't hold it. It waits as
//! well while the target's project is paused (PAU-04, d0112): the project's Resume routes it again. The user's
//! **Resume SHOP-17** on it starts the answer session anyway (PAU-05).
//!
//! An answer session that ends without the answer (it crashed, was stopped, or ended its turn without `otaq answer`)
//! puts its question in Needs you on the asking ticket and is never started again by itself; its worktree is tidied
//! as after an answer. The same at startup for a question whose answer session went with the service. One a pause
//! stopped waits for the project's Resume instead. A worktree a live ticket uses is never removed.

use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::{broadcast, watch};

use super::{Messages, PART_QUESTION, Route, question_text};
use crate::agent_tools::{FirstPrompt, LaunchRequest, LaunchRole, Tool};
use crate::agents::RunsOn;
use crate::board::tickets::Ticket;
use crate::board::{BoardError, Refusal};
use crate::naming;
use crate::protocol::Event;
use crate::session::{
    END_PAUSED, END_SERVICE_STOPPED, SessionInfo, SessionKind, SessionTicket, SpawnSpec, Start,
    StoredConversation, TerminalSize,
};
use crate::signals::hooks::Signal;
use crate::store::now_ms;

/// The skill an answer session starts with.
pub const ANSWER_SKILL: &str = crate::own_skill!("answer-question");

/// How often waiting questions are looked at again (a limit that reset, a target that came back).
pub const ROUTE_TICK: Duration = Duration::from_secs(30);

const INITIAL_SIZE: TerminalSize = TerminalSize {
    rows: 40,
    cols: 120,
};

/// "SHOP-18's conversation is no longer available" (MSG-04).
pub fn no_longer_available(key: &crate::domain::TicketKey) -> String {
    format!(
        "{key}'s conversation is no longer available. Ask the human instead (`{} ask human`).",
        naming::COMMAND_NAME
    )
}

impl Messages {
    /// The target's stored conversation, if it can be resumed: the newest agent session's tool, tool session id
    /// and model, which its tool's adapter says is still there to resume.
    pub(super) async fn stored_conversation(
        &self,
        target: &Ticket,
    ) -> Result<Option<StoredConversation>, BoardError> {
        let Some(conversation) = self.recorded_conversation(target).await? else {
            return Ok(None);
        };
        let cwd = self.room_of(target).await?.root;
        let adapter = self.inner.adapters.get(conversation.tool);
        Ok(adapter
            .can_resume(&conversation.id, &cwd)
            .then_some(conversation))
    }

    /// The target's newest agent session's conversation as its history records it, without asking its tool whether
    /// it is still there (OpenCode's check runs `opencode`): enough to know the tool an answer session would run on.
    async fn recorded_conversation(
        &self,
        target: &Ticket,
    ) -> Result<Option<StoredConversation>, BoardError> {
        let history = self
            .inner
            .sessions
            .history(&SessionTicket {
                id: target.id.clone(),
                key: target.key.clone(),
            })
            .await
            .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        Ok(history
            .iter()
            .filter(|s| s.kind == SessionKind::Agent)
            .find_map(StoredConversation::of))
    }

    /// A ticket's room where its conversation ran ([`crate::start::worktree::start_room`]).
    async fn room_of(&self, ticket: &Ticket) -> Result<crate::repos::room::Room, BoardError> {
        let board = &self.inner.board;
        let project = board.project(ticket.key.project.as_str()).await?;
        crate::start::worktree::start_room(
            board,
            &self.inner.data,
            &project,
            &ticket.id,
            &ticket.key.to_string(),
        )
        .await
        .map_err(|e| BoardError::refused(Refusal::NoWorktree, e.to_string()))
    }

    /// Makes the finished ticket's room again where its conversation ran ([`crate::repos::room`]: `<data>/wt/<repo>/<KEY>`
    /// for one repo, `<data>/rooms/<PROJECT>/<KEY>` for several), each repo on its kept branch, the home's first; a
    /// repo whose branch went at Done because the ticket never committed there is checked out at the ticket's base.
    /// Its root, where the answer session resumes.
    async fn remake_room(
        &self,
        ticket: &Ticket,
        project: &crate::store::projects::Project,
    ) -> Result<PathBuf, BoardError> {
        let board = &self.inner.board;
        let git = board.git()?;
        let key = ticket.key.to_string();
        let room = crate::repos::room::ticket_room(
            board.store().pool(),
            &self.inner.data,
            project,
            &ticket.id,
            &key,
        )
        .await?;
        let no_branch = || {
            BoardError::refused(
                Refusal::NoBranch,
                format!("{} has no branch to answer from", ticket.key),
            )
        };
        if room.repos.is_empty() || room.repos.iter().all(|r| r.branch().is_none()) {
            return Err(no_branch());
        }
        // A worktree Done removed is made again where the room puts it now.
        let (_, placed) = crate::repos::room::layout(
            &self.inner.data,
            project,
            &room
                .repos
                .iter()
                .map(|r| r.repo.clone())
                .collect::<Vec<_>>(),
            &key,
        )
        .map_err(|e| BoardError::refused(Refusal::NoWorktree, e.to_string()))?;
        let refused =
            |e: crate::start::StartError| BoardError::refused(Refusal::NoWorktree, e.to_string());
        let mut made = Vec::new();
        for in_room in &room.repos {
            let repo = PathBuf::from(&in_room.repo.path);
            let path = placed
                .iter()
                .find(|(r, _)| r.id == in_room.repo.id)
                .map_or_else(|| in_room.worktree.clone(), |(_, at)| at.clone());
            match (in_room.branch(), in_room.base_sha()) {
                (Some(branch), _)
                    if git
                        .resolve(&repo, &format!("refs/heads/{branch}"))
                        .await?
                        .is_some() =>
                {
                    crate::start::worktree::add_worktree(git, &repo, &path, branch)
                        .await
                        .map_err(refused)?;
                }
                (_, Some(base)) if !room.is_one_repo() => {
                    if !path.join(".git").exists() {
                        let at = path.display().to_string();
                        git.run(
                            &repo,
                            &["worktree", "add", "--quiet", "--detach", &at, base],
                        )
                        .await?;
                    }
                }
                _ => return Err(no_branch()),
            }
            crate::repos::tickets::set(
                board.store().pool(),
                &ticket.id,
                &in_room.repo.id,
                crate::repos::tickets::Field::Worktree,
                Some(&path.display().to_string()),
            )
            .await?;
            made.push((&in_room.repo, path));
        }
        if let Some((home_repo, home)) = made
            .iter()
            .find(|(repo, _)| repo.home)
            .filter(|_| !room.is_one_repo())
        {
            let inside: Vec<PathBuf> = made
                .iter()
                .filter(|(r, _)| !r.home && crate::repos::room::sits_in_home(home_repo, r))
                .map(|(_, p)| p.clone())
                .collect();
            crate::repos::room::ignore_in_home(git, home, &inside).await?;
        }
        let paths: Vec<&std::path::Path> = made.iter().map(|(_, p)| p.as_path()).collect();
        Ok(crate::repos::room::root_of(&paths).unwrap_or(room.root))
    }

    /// Whether `tool`'s usage limit holds an answer session on it (USG-10): its active limit, until that tool's Resume
    /// (d0020), even once its reset was seen. Only that tool's: another tool's limit holds nothing here.
    async fn limit_holds(&self, tool: Tool) -> bool {
        crate::usage::plan::limit_of(self.inner.board.store(), tool)
            .await
            .ok()
            .flatten()
            .is_some()
    }

    /// The tool whose limit holds `target`'s answer session: the one its recorded conversation ran on, read from
    /// history only. `None` when nothing holds it (or there is no conversation, which fails the start its own way).
    async fn held_by_limit(&self, target: &Ticket) -> Option<Tool> {
        let conversation = self.recorded_conversation(target).await.ok().flatten()?;
        self.limit_holds(conversation.tool)
            .await
            .then_some(conversation.tool)
    }

    /// Takes the questions that wait for a target without a live session: typed into a target that is live again,
    /// put in Needs you when finished tickets don't answer (MSG-05), or answered by resuming the target (MSG-03).
    pub async fn route_waiting(&self) -> Result<(), BoardError> {
        let _one = self.inner.routing.lock().await;
        let board = &self.inner.board;
        let waiting: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, to_ticket_id FROM messages WHERE delivery IS NULL AND answer IS NULL ORDER BY asked_at, id",
        )
        .fetch_all(board.store().pool())
        .await?;
        let mut busy: Vec<String> = Vec::new();
        for (id, target_id) in waiting {
            if busy.contains(&target_id) {
                continue;
            }
            let target = board.ticket_by_id(&target_id).await?;
            let message = board.message(&id).await?;
            let sessions = &self.inner.sessions;
            if let Some(live) = sessions.running_of(&target.id, SessionKind::Agent) {
                self.set_route(&id, Route::Live).await?;
                self.inner
                    .deliveries
                    .queue_message(&live.id, &question_text(&message), &id, PART_QUESTION)
                    .await
                    .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
                continue;
            }
            // One answer session per ticket at a time; the next question waits for it.
            if sessions
                .running_of(&target.id, SessionKind::Answer)
                .is_some()
            {
                busy.push(target_id);
                continue;
            }
            let settings = board.project_settings(target.key.project.as_str()).await?;
            if !settings.let_finished_tickets_answer {
                self.set_route(&id, Route::NeedsYou).await?;
                self.changed_message(&message).await;
                continue;
            }
            if self.held_by_limit(&target).await.is_some() {
                continue;
            }
            // Kept for the project's Resume, which routes the waiting questions again.
            if crate::agents::pause::is_paused(board.store(), target.key.project.as_str()).await? {
                continue;
            }
            busy.push(target_id);
            match self.start_answer_session(&target, Start::Auto).await {
                Ok(_) => {
                    sqlx::query(
                        "UPDATE messages SET delivery = 'resumed', delivered_at = ? WHERE id = ?",
                    )
                    .bind(now_ms())
                    .bind(&id)
                    .execute(board.store().pool())
                    .await?;
                    self.changed_message(&message).await;
                }
                Err(e) => {
                    tracing::warn!(id, target = %target.key, error = %e, "can't resume the target to answer")
                }
            }
        }
        Ok(())
    }

    /// **Resume SHOP-17** on a question sent to the user (MSG-05): the user's click lets the finished ticket answer
    /// it itself, as MSG-03 would with the setting on. The limit of the tool its conversation ran on still refuses a
    /// start; a live target gets the question typed whatever the limits.
    pub async fn resume_target(&self, id: &str) -> Result<super::Message, BoardError> {
        // Never while an ended answer session's question is moved to Needs you.
        let _one = self.inner.routing.lock().await;
        let board = &self.inner.board;
        let message = board.message(id).await?;
        if message.answer.is_some() {
            return Err(BoardError::refused(
                Refusal::BadQuestion,
                format!("Question {} was answered already", message.id),
            ));
        }
        let target = board.ticket(&message.to.to_string()).await?;
        if let Some(live) = self
            .inner
            .sessions
            .running_of(&target.id, SessionKind::Agent)
        {
            self.set_route(id, Route::Live).await?;
            self.inner
                .deliveries
                .queue_message(&live.id, &question_text(&message), id, PART_QUESTION)
                .await
                .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        } else {
            // Checked before the tool is asked whether the conversation is still there (OpenCode's check runs it).
            if let Some(tool) = self.held_by_limit(&target).await {
                return Err(BoardError::refused(
                    Refusal::NotAllowed,
                    format!(
                        "{}'s usage limit is active: {} answers once it resets",
                        tool.display_name(),
                        target.key
                    ),
                ));
            }
            if self.stored_conversation(&target).await?.is_none() {
                return Err(BoardError::refused(
                    Refusal::NotAllowed,
                    no_longer_available(&target.key),
                ));
            }
            self.start_answer_session(&target, Start::User).await?;
            sqlx::query("UPDATE messages SET delivery = 'resumed', delivered_at = ? WHERE id = ?")
                .bind(now_ms())
                .bind(id)
                .execute(board.store().pool())
                .await?;
        }
        self.changed_message(&message).await;
        board.message(id).await
    }

    async fn set_route(&self, id: &str, route: Route) -> Result<(), BoardError> {
        sqlx::query("UPDATE messages SET delivery = ? WHERE id = ?")
            .bind(route.as_str())
            .bind(id)
            .execute(self.inner.board.store().pool())
            .await?;
        Ok(())
    }

    /// Recreates the worktree at its path on the kept branch and resumes the conversation answer-only, as `start`
    /// says.
    async fn start_answer_session(
        &self,
        target: &Ticket,
        start: Start,
    ) -> Result<SessionInfo, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        // Follow-up (investigate-3): this checks the new-session tool, not the conversation's; it should be
        // `unavailable(Some(conversation.tool))` once the conversation is known.
        inner.adapters.unavailable(None)?;
        let conversation = self.stored_conversation(target).await?.ok_or_else(|| {
            BoardError::refused(Refusal::SessionEnded, no_longer_available(&target.key))
        })?;
        let project = board.project(target.key.project.as_str()).await?;
        let path = self.remake_room(target, &project).await?;
        // Answer resumes the finished session with its own stored tool, model and named agent (Q-D).
        let runs_on = RunsOn::resumed(&conversation);
        // Otaq's answer skill by its name; nothing is written into the worktree (T2).
        let first_prompt = Some(FirstPrompt::Skill {
            name: ANSWER_SKILL.to_owned(),
            message: None,
        });
        let launched = inner.adapters.launch(
            runs_on.tool,
            &LaunchRequest {
                role: LaunchRole::Answer,
                cwd: path,
                project: project.key.clone(),
                ticket: Some(target.key.clone()),
                port: 0,
                first_prompt,
                resume: Some(conversation.id),
                model: runs_on.model,
                effort: runs_on.effort.clone(),
                title: Some(target.title.clone()),
                theme: board.theme_in_use().await,
            },
        )?;
        let session = inner
            .sessions
            .prepared(launched.prepare)
            .spawn(SpawnSpec {
                kind: SessionKind::Answer,
                start,
                project_id: project.id,
                project_key: project.key,
                ticket: Some(SessionTicket {
                    id: target.id.clone(),
                    key: target.key.clone(),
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
            .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        tracing::info!(key = %target.key, session = session.id, "resumed to answer a question");
        Ok(session)
    }

    /// After the answer: the answer session ends and its worktree goes, unless files changed there (kept, listed in
    /// Cleanup).
    pub(super) async fn end_answer_session(&self, target: &Ticket) -> Result<(), BoardError> {
        let inner = &self.inner;
        let Some(session) = inner.sessions.running_of(&target.id, SessionKind::Answer) else {
            return Ok(());
        };
        inner
            .sessions
            .stop(&session.id)
            .await
            .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        self.tidy_answer_worktree(target).await
    }

    /// The worktree an answer session re-made, once no answer session runs: removed when clean, else kept and listed
    /// in Cleanup. A worktree a live ticket uses is never touched: only while the ticket is still Done and neither its
    /// agent nor another answer session runs.
    async fn tidy_answer_worktree(&self, target: &Ticket) -> Result<(), BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let ticket = board.ticket_by_id(&target.id).await?;
        let sessions = &inner.sessions;
        if !ticket.place.is_done()
            || sessions
                .running_of(&ticket.id, SessionKind::Agent)
                .is_some()
            || sessions
                .running_of(&ticket.id, SessionKind::Answer)
                .is_some()
        {
            tracing::info!(key = %ticket.key, "answer worktree left as it is: the ticket uses it");
            return Ok(());
        }
        let room = self.room_of(&ticket).await?;
        if !room.repos.iter().any(|r| r.worktree.is_dir()) {
            return Ok(());
        }
        let git = board.git()?;
        let dirty = crate::review::finish::room_uncommitted(git, &room).await?;
        if dirty.is_empty() {
            let project = board.project(ticket.key.project.as_str()).await?;
            crate::review::finish::remove_room(
                &board.project_git(&project.key).await?,
                board,
                &inner.data,
                &ticket.id,
                &room,
            )
            .await?;
            let mut tx = board.store().begin_write().await?;
            sqlx::query("UPDATE tickets SET worktree_kept = FALSE WHERE id = ?")
                .bind(&ticket.id)
                .execute(&mut *tx)
                .await?;
            crate::repos::tickets::set_all(
                &mut *tx,
                &ticket.id,
                crate::repos::tickets::Field::Worktree,
                None,
            )
            .await?;
            tx.commit().await?;
        } else {
            sqlx::query("UPDATE tickets SET worktree_kept = TRUE WHERE id = ?")
                .bind(&ticket.id)
                .execute(board.store().pool())
                .await?;
            tracing::info!(key = %ticket.key, files = dirty.len(), "answer worktree kept: files changed");
        }
        Ok(())
    }

    /// A signal of the answer session `session`: whether it ended a turn that started there (an Idle, a turn end, the
    /// plan limit or a failed turn; background work still running isn't an end). Only a turn the session itself
    /// started counts, never a turn end before its first prompt.
    pub fn answer_turn_ended(&self, session: &str, signal: &Signal) -> bool {
        let mut started = self.inner.answer_turns.lock().expect("answer turns");
        match signal {
            Signal::Working { .. } => {
                started.insert(session.to_owned());
                false
            }
            Signal::Idle { .. }
            | Signal::TurnEnded
            | Signal::LimitReached { .. }
            | Signal::Failed { .. } => started.remove(session),
            _ => false,
        }
    }

    /// The answer session `session` ended a turn: if its question still has no answer, Otaq ends the session, and the
    /// question goes to Needs you once it has ended ([`Self::answer_session_ended`]).
    pub async fn end_unanswered_turn(&self, session: &str) -> Result<(), BoardError> {
        let inner = &self.inner;
        let Ok(info) = inner.sessions.info(session) else {
            return Ok(());
        };
        let Some(key) = info.ticket.as_ref().filter(|_| info.is_running()) else {
            return Ok(());
        };
        let target = inner.board.ticket(&key.to_string()).await?;
        if self.serving(&target.id).await?.is_empty() {
            return Ok(());
        }
        tracing::info!(key = %target.key, session, "the answer session ended its turn without answering");
        inner
            .sessions
            .stop(session)
            .await
            .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))
    }

    /// The questions to `target_id` an answer session was started for that have no answer yet.
    async fn serving(&self, target_id: &str) -> Result<Vec<String>, BoardError> {
        Ok(sqlx::query_scalar(
            "SELECT id FROM messages WHERE to_ticket_id = ? AND delivery = 'resumed' AND answer IS NULL
             ORDER BY asked_at, id",
        )
        .bind(target_id)
        .fetch_all(self.inner.board.store().pool())
        .await?)
    }

    /// An answer session ended. Without the answer (it crashed, was stopped, or ended its turn) its question goes to
    /// Needs you on the asking ticket, to answer there or to Resume the answering ticket: Otaq never starts it again by
    /// itself. Stopped by its project's pause, the question waits for the project's Resume, which carries on. The
    /// worktree is tidied, except after a pause. A service that stops leaves it all to its next start.
    pub async fn answer_session_ended(&self, info: &SessionInfo) -> Result<(), BoardError> {
        if info.kind != SessionKind::Answer || info.is_running() {
            return Ok(());
        }
        self.inner
            .answer_turns
            .lock()
            .expect("answer turns")
            .remove(&info.id);
        let reason = info.end_reason.as_deref().unwrap_or_default();
        if reason == END_SERVICE_STOPPED {
            return Ok(());
        }
        let Some(key) = &info.ticket else {
            return Ok(());
        };
        let target = match self.inner.board.ticket(&key.to_string()).await {
            Ok(target) => target,
            Err(BoardError::NotFound(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        {
            // Never while a routing pass starts the next answer session.
            let _one = self.inner.routing.lock().await;
            if self
                .inner
                .sessions
                .running_of(&target.id, SessionKind::Answer)
                .is_some()
            {
                return Ok(());
            }
            if reason != END_PAUSED {
                self.unanswered_to_needs_you(&target).await?;
                return self.tidy_answer_worktree(&target).await;
            }
            self.wait_again(&target).await?;
        }
        // Kept while the project is paused; routed now if it was resumed in the meantime.
        self.route_waiting().await
    }

    /// The questions whose answer session is gone (with the previous run, or an end missed): as when an answer
    /// session ends without the answer ([`Self::answer_session_ended`]); one a pause stopped waits for its project's
    /// Resume. Runs when the service starts, before anything is routed, and on each routing tick.
    pub async fn answer_sessions_gone(&self) -> Result<(), BoardError> {
        let board = &self.inner.board;
        let _one = self.inner.routing.lock().await;
        let targets: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT to_ticket_id FROM messages WHERE delivery = 'resumed' AND answer IS NULL",
        )
        .fetch_all(board.store().pool())
        .await?;
        for target_id in targets {
            if self
                .inner
                .sessions
                .running_of(&target_id, SessionKind::Answer)
                .is_some()
            {
                continue;
            }
            let target = board.ticket_by_id(&target_id).await?;
            let last: Option<Option<String>> = sqlx::query_scalar(
                "SELECT end_reason FROM sessions WHERE ticket_id = ? AND kind = 'answer'
                 ORDER BY started_at DESC, id DESC LIMIT 1",
            )
            .bind(&target_id)
            .fetch_optional(board.store().pool())
            .await?;
            if last.flatten().as_deref() == Some(END_PAUSED) {
                self.wait_again(&target).await?;
            } else {
                self.unanswered_to_needs_you(&target).await?;
                self.tidy_answer_worktree(&target).await?;
            }
        }
        Ok(())
    }

    /// The target's questions whose answer session is gone without the answer go to Needs you.
    async fn unanswered_to_needs_you(&self, target: &Ticket) -> Result<(), BoardError> {
        for id in self.serving(&target.id).await? {
            self.set_route(&id, Route::NeedsYou).await?;
            tracing::info!(id, key = %target.key, "the answer session ended without the answer: Needs you");
            let message = self.inner.board.message(&id).await?;
            self.changed_message(&message).await;
        }
        Ok(())
    }

    /// The target's questions whose answer session a pause stopped wait to be routed again.
    async fn wait_again(&self, target: &Ticket) -> Result<(), BoardError> {
        for id in self.serving(&target.id).await? {
            sqlx::query("UPDATE messages SET delivery = NULL, delivered_at = NULL WHERE id = ?")
                .bind(&id)
                .execute(self.inner.board.store().pool())
                .await?;
            tracing::info!(id, key = %target.key, "the answer session was paused: the question waits");
            let message = self.inner.board.message(&id).await?;
            self.changed_message(&message).await;
        }
        Ok(())
    }

    /// Looks at waiting questions every [`ROUTE_TICK`], and at the answer sessions that end, until the service stops.
    pub async fn run(self, mut stop: watch::Receiver<bool>) {
        let mut listener = self.inner.events.listen();
        let mut tick = tokio::time::interval(ROUTE_TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let event = tokio::select! {
                _ = stop.wait_for(|s| *s) => return,
                _ = tick.tick() => None,
                event = listener.receiver.recv() => Some(event),
            };
            match event {
                None => {
                    // An end missed while the events fell behind.
                    if let Err(e) = self.answer_sessions_gone().await {
                        tracing::warn!(error = %e, "can't look at the answer sessions gone");
                    }
                    if let Err(e) = self.route_waiting().await {
                        tracing::warn!(error = %e, "can't route the waiting questions");
                    }
                }
                Some(Ok(Event::SessionState { session }))
                    if session.kind == SessionKind::Answer && !session.is_running() =>
                {
                    if let Err(e) = self.answer_session_ended(&session).await {
                        tracing::warn!(session = session.id, error = %e, "can't handle the answer session's end");
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(broadcast::error::RecvError::Lagged(missed))) => {
                    tracing::warn!(missed, "the questions fell behind on session events");
                }
                Some(Err(broadcast::error::RecvError::Closed)) => return,
            }
        }
    }
}
