//! Counts of agents for the "Service update ready · Restart now (3 agents working, 2 waiting)" banner (d0022) and
//! for the question Quit Otaq asks while agents work. Computed from stored state; zero until sessions exist (M3).

use std::collections::HashSet;

use super::{Store, StoreError};
use crate::board::session_prompts::{FlowUnderWay, SessionPrompts};
use crate::domain::Status;
use crate::session::SessionKind;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgentCounts {
    pub working: u32,
    pub waiting: u32,
}

impl Store {
    /// Tickets with a live agent session (not ended), once each, split into waiting for the user (the needs-you
    /// family) and working. Working is the one count of Running, the rail and the tray's "1 agent running"
    /// ([`SessionKind::works_now`]): a ticket's checker during its check, a helper, a delivery or answer session
    /// count as well as the ticket's own agent, and a session kept while the ticket waits for your review doesn't.
    /// So Quit Otaq asks whenever the tray says an agent runs. A delivery skill turn waiting at a prompt that reads
    /// Needs you (`prompts`, tuq 044) waits.
    pub async fn agent_counts(&self, prompts: &SessionPrompts) -> Result<AgentCounts, StoreError> {
        let mut working = HashSet::new();
        let mut waiting = HashSet::new();
        for live in self.live_ticket_sessions().await? {
            if !live.kind.runs_agent_tool() {
                continue;
            }
            if live.works_now(prompts) {
                working.insert(live.ticket_id);
            } else if live.status.is_needs_you_family() || live.asks_you(prompts) {
                waiting.insert(live.ticket_id);
            }
        }
        let to_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Ok(AgentCounts {
            working: to_u32(working.len()),
            waiting: to_u32(waiting.len()),
        })
    }

    /// The ids of the tickets with an agent working now ([`SessionKind::works_now`]), every project's: what the
    /// tray's Running list shows, so it counts what Running in the title bar and Quit Otaq's question count.
    pub async fn working_tickets(
        &self,
        prompts: &SessionPrompts,
    ) -> Result<HashSet<String>, StoreError> {
        Ok(self
            .live_ticket_sessions()
            .await?
            .into_iter()
            .filter(|live| live.works_now(prompts))
            .map(|live| live.ticket_id)
            .collect())
    }

    /// Every live session of a ticket, with the ticket's status and its PR flow under way. Rows this build can't read
    /// are left out.
    async fn live_ticket_sessions(&self) -> Result<Vec<LiveSession>, StoreError> {
        let rows: Vec<LiveRow> = sqlx::query_as(
            "SELECT s.id, t.id, t.state, s.kind, f.kind, f.state, f.automatic
             FROM sessions s JOIN tickets t ON t.id = s.ticket_id
             LEFT JOIN pr_flows f ON f.ticket_id = t.id
             WHERE s.ended_at IS NULL",
        )
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().filter_map(LiveSession::of_row).collect())
    }
}

/// A live session's row: its id, the ticket's id and status, the session's kind, and the ticket's PR flow's kind,
/// state and automatic (`NULL` without one).
pub(crate) type LiveRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<bool>,
);

/// A live session of a ticket, as the counts of agents working read it.
pub(crate) struct LiveSession {
    pub session: String,
    pub ticket_id: String,
    pub status: Status,
    pub kind: SessionKind,
    /// The ticket's PR flow under way; a flow this build can't read counts as one with no turn.
    pub flow: Option<FlowUnderWay>,
    /// Whether a PR flow of the ticket exists (it delivers now).
    pub delivering: bool,
}

impl LiveSession {
    pub(crate) fn of_row(
        (session, ticket_id, state, kind, flow_kind, flow_state, automatic): LiveRow,
    ) -> Option<Self> {
        Some(Self {
            delivering: flow_kind.is_some(),
            flow: FlowUnderWay::of_row(flow_kind.as_deref(), flow_state.as_deref(), automatic),
            session,
            ticket_id,
            status: state.parse().ok()?,
            kind: kind.parse().ok()?,
        })
    }

    /// Whether it is an agent working now: [`SessionKind::works_now`], unless the prompt on its screen reads Needs you
    /// while the ticket keeps its status ([`Self::asks_you`]).
    pub(crate) fn works_now(&self, prompts: &SessionPrompts) -> bool {
        self.kind.works_now(self.status, self.delivering) && !self.asks_you(prompts)
    }

    /// Whether the prompt on its screen reads Needs you while the ticket keeps its status (tuq 044).
    pub(crate) fn asks_you(&self, prompts: &SessionPrompts) -> bool {
        prompts.asks_you(&self.session, self.status, self.flow)
    }
}
