//! The sheet's Session tab (SHT-04; d0022, d0035, d0048, d0063, d0108, d0130; canvas `s25-06`, `s29-04`): the ticket's
//! terminals under its header, with the switch **Agent · <check stage> · Run · Terminal**, each side named by what it
//! is. The check's side shows while a check stage runs on the ticket or after one ran (the running check, else the
//! last), named by its stage ("Validate", "Security"); its terminal attaches with `--stage <id>`. A check has one agent; a round stored from when a check could
//! have several agents still has one side per check agent, each with its verdict ("Security reviewer ✓", "Performance
//! reviewer"). The dots say which side waits for you (turquoise) or runs (green). Over the
//! terminal, the line "Rust developer · Codex · gpt-5.5 · ~/.otaq/wt/shop-web/SHOP-22" and "Typing goes to Rust
//! developer"; Run's line "pnpm dev · in SHOP-22’s worktree · :4022" with Open URL. Replaces the panel's Terminal, Run
//! and Shell tabs.

use std::collections::BTreeMap;

use otaq_core::agent_tools::Tool;
use otaq_core::board::stage_runs::StageRun;
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::{Status, TicketKey};
use otaq_core::flow::engine::RunResult;
use otaq_core::session::{SessionInfo, SessionKind};
use otaq_core::terminals::run::{RunInfo, RunState};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::view_models::sheet::Content;

/// Below this width the terminal's strip drops the path and the port and shortens the attach command.
pub const NARROW_BELOW: f32 = 560.;

/// A part's dot in the switch (SHT-04): turquoise while it waits for you, green while it runs, red when the Run
/// failed to start or its port is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "SessionDot")]
pub enum Dot {
    Waiting,
    Running,
    Problem,
}

/// One button of the switch: "Agent", "Security reviewer", "Run", "Terminal".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "SessionPartView")]
pub struct PartView {
    pub content: Content,
    /// "Security reviewer ✓" (d0130: each check agent's side with its verdict).
    pub label: String,
    pub dot: Option<Dot>,
    /// A check agent's side of a check of several agents: its name as the stage lists it, which `terminal_tab.view`'s
    /// checks are found by; `None` for every other part and for a check of one agent.
    pub agent: Option<String>,
}

/// The check's side: the ticket's running check session, else its last one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckSide {
    pub session: String,
    /// The check stage's id (`--stage security`) and its name ("Security").
    pub stage_id: Option<String>,
    pub stage: Option<String>,
    /// Its agent's name: the switch's label.
    pub agent: String,
    pub running: bool,
    /// Its verdict once its run ended with one (d0130: "Security reviewer ✓").
    pub verdict: Option<RunResult>,
    /// One of several check agents of a round stored from when a check could have several: its label says its verdict.
    pub several: bool,
}

impl CheckSide {
    /// The switch's label: the check's stage ("Validate"), since the switch names each side by what it is, not by the
    /// checker agent (its agent when the stage can't be named). One of several check agents of an old round is its
    /// agent, with ✓ once it passed and ✗ once it failed (`s29-04`): the stage would name them all alike.
    pub fn label(&self) -> String {
        match (self.several, self.verdict) {
            (true, Some(RunResult::Passed)) => format!("{} \u{2713}", self.agent),
            (true, Some(RunResult::Failed)) => format!("{} \u{2717}", self.agent),
            (true, _) => self.agent.clone(),
            (false, _) => self.stage.clone().unwrap_or_else(|| self.agent.clone()),
        }
    }
}

/// The switch's label when a check's agent can't be named.
const CHECK: &str = "Check";

/// The ticket's check session: the running one, else the newest.
pub fn check_session(sessions: &[SessionInfo]) -> Option<&SessionInfo> {
    let checks = || sessions.iter().filter(|s| s.kind == SessionKind::Validator);
    checks()
        .find(|s| s.is_running())
        .or_else(|| checks().max_by_key(|s| s.started_at))
}

/// The check's side from the ticket's sessions, its stage runs and the flow's stage names (id → name): the stage the
/// session ran for (the ticket's stage while it runs) and the agent it ran as. With several check agents, the first
/// of [`check_sides`].
pub fn check_side(
    ticket: &Ticket,
    sessions: &[SessionInfo],
    runs: &[StageRun],
    stages: &BTreeMap<String, String>,
) -> Option<CheckSide> {
    check_sides(ticket, sessions, runs, stages)
        .into_iter()
        .next()
}

/// Every check side (d0130 row 17: one terminal tab per check agent): the check session Session shows (the running
/// one, else the newest), and with it the other check agents of its stage's round, each its running or newest
/// session, in the round's order. A round of one agent is one side, as today.
pub fn check_sides(
    ticket: &Ticket,
    sessions: &[SessionInfo],
    runs: &[StageRun],
    stages: &BTreeMap<String, String>,
) -> Vec<CheckSide> {
    let Some(first) = check_session(sessions) else {
        return Vec::new();
    };
    let run_of = |session: &SessionInfo| {
        runs.iter()
            .rev()
            .find(|r| r.session.as_deref() == Some(session.id.as_str()))
    };
    let agent_of = |session: &SessionInfo| {
        session
            .agent
            .as_ref()
            .map(|a| a.name.clone())
            .or_else(|| run_of(session).and_then(|r| r.agent.clone()))
            .unwrap_or_else(|| CHECK.to_owned())
    };
    let side = |session: &SessionInfo, several: bool| {
        let running = session.is_running();
        let run = run_of(session);
        let stage_id = run
            .map(|r| r.stage.clone())
            .or_else(|| ticket.place.stage().filter(|_| running).map(str::to_owned));
        CheckSide {
            session: session.id.clone(),
            stage: stage_id.as_ref().and_then(|id| stages.get(id).cloned()),
            stage_id,
            agent: agent_of(session),
            running,
            verdict: run.and_then(|r| r.result),
            several,
        }
    };
    // The round the shown session checks in: its run's stage and round number.
    let Some(round) = run_of(first).map(|r| (r.stage.clone(), r.round)) else {
        return vec![side(first, false)];
    };
    let mut ordered: Vec<(usize, &SessionInfo)> = sessions
        .iter()
        .filter(|s| s.kind == SessionKind::Validator)
        .filter_map(|s| {
            let at = runs
                .iter()
                .position(|r| r.session.as_deref() == Some(s.id.as_str()))?;
            let run = &runs[at];
            ((run.stage.clone(), run.round) == round).then_some((at, s))
        })
        .collect();
    ordered.sort_by_key(|(at, _)| *at);
    // Each agent's running session, else its newest.
    let mut picked: Vec<&SessionInfo> = Vec::new();
    for (_, session) in ordered {
        let agent = agent_of(session);
        match picked.iter_mut().find(|p| agent_of(p) == agent) {
            Some(slot)
                if !slot.is_running()
                    && (session.is_running() || session.started_at >= slot.started_at) =>
            {
                *slot = session;
            }
            Some(_) => {}
            None => picked.push(session),
        }
    }
    if picked.len() < 2 {
        return vec![side(first, false)];
    }
    picked.into_iter().map(|s| side(s, true)).collect()
}

/// Whether the ticket is in a check round now: its check is the side to look at.
pub fn checking(status: Status) -> bool {
    matches!(status, Status::Checking | Status::CheckerNeedsYou)
}

/// The part Session lands on (opening it, ⌘J, a notification): the check while one runs or needs you, else the agent.
pub fn lands_on(status: Status) -> Content {
    if checking(status) {
        Content::Check
    } else {
        Content::Agent
    }
}

/// The ticket's agent session: the running one, else a running answer session (a finished ticket's agent started
/// again to answer another ticket's question, reached like any agent session), else the newest agent session.
pub fn agent_session(sessions: &[SessionInfo]) -> Option<&SessionInfo> {
    otaq_core::session::agent_terminal(sessions)
}

/// What the switch is made of.
pub struct Facts<'a> {
    pub ticket: &'a Ticket,
    pub sessions: &'a [SessionInfo],
    /// [`check_sides`]: one per check agent.
    pub checks: &'a [CheckSide],
    pub run: Option<&'a RunInfo>,
}

/// Run's dot: green while it runs, red when it failed to start or its port is taken.
pub fn run_dot(run: Option<&RunInfo>) -> Option<Dot> {
    match run?.state {
        state if state.is_live() => Some(Dot::Running),
        RunState::FailedToStart | RunState::PortInUse => Some(Dot::Problem),
        _ => None,
    }
}

/// Whether the ticket can be run: the project has a run command, or a Run is up. Overview's Run and the switch's Run
/// show only then.
pub fn runnable(run: Option<&RunInfo>) -> bool {
    run.is_some_and(|r| !r.command.trim().is_empty() || r.state.is_live())
}

/// Whether Run shows for the ticket (Overview's Run and the switch's Run): [`runnable`]; with several repos also a
/// started ticket whose project has no run command yet, so Run opens the new app's form with its Repo choice (tuq
/// 143 refined, 0.4 regression issue 7). A one-repo ticket's Run shows only once there is a command, as before.
pub fn shows_run(ticket: &Ticket, run: Option<&RunInfo>) -> bool {
    runnable(run) || (run.is_some() && super::ticket_repos::several(ticket))
}

/// The switch (SHT-04): Agent, the check's agent once a check ran, Run (once the ticket can be run), Shell, each with
/// its dot.
pub fn parts(f: &Facts) -> Vec<PartView> {
    let ticket = f.ticket;
    let checking = checking(ticket.status);
    let agent_dot = agent_session(f.sessions)
        .filter(|s| s.is_running() && !checking)
        .map(|s| {
            // A prompt on its screen waits for the user too (a finished ticket's answer session's).
            if ticket.shows_needs_you() || ticket.flags.prompts_drawn_in.contains(&s.id) {
                Dot::Waiting
            } else {
                Dot::Running
            }
        });
    let check = f.checks.iter().map(|c| PartView {
        content: Content::Check,
        label: c.label(),
        dot: c
            .running
            .then_some(if ticket.status == Status::CheckerNeedsYou {
                Dot::Waiting
            } else {
                Dot::Running
            }),
        agent: c.several.then(|| c.agent.clone()),
    });
    let shell_dot = f
        .sessions
        .iter()
        .any(|s| s.kind == SessionKind::Shell && s.is_running())
        .then_some(Dot::Running);
    [PartView {
        content: Content::Agent,
        label: "Agent".to_owned(),
        dot: agent_dot,
        agent: None,
    }]
    .into_iter()
    .chain(check)
    .chain(shows_run(f.ticket, f.run).then(|| PartView {
        content: Content::Run,
        label: "Run".to_owned(),
        dot: run_dot(f.run),
        agent: None,
    }))
    .chain([PartView {
        content: Content::Shell,
        label: "Terminal".to_owned(),
        dot: shell_dot,
        agent: None,
    }])
    .collect()
}

/// The Session tab's own dot (`s25-03`): turquoise when a side waits for you, green while one works.
pub fn tab_dot(parts: &[PartView]) -> Option<Dot> {
    let dots = || {
        parts
            .iter()
            .filter(|p| p.content != Content::Run)
            .filter_map(|p| p.dot)
    };
    dots()
        .find(|d| *d == Dot::Waiting)
        .or_else(|| dots().find(|d| *d == Dot::Running))
}

/// A session started on its tool's own model: `default`, as the stage's model menu names it (UX-68).
pub const DEFAULT_MODEL: &str = "default";

/// "Claude Code · opus · high", "Codex · gpt-5.5", "Claude Code · default": what the terminal runs on (UX-65: the
/// ticket's Session tab shows tool, model and effort), the model as the stage chose it, not the exact id the tool
/// reported, the effort only when one was passed, and no worktree path. `name` is said only when the tool isn't known
/// (a session from before tools were recorded).
pub fn agent_line(
    name: &str,
    tool: Option<Tool>,
    model: Option<&str>,
    effort: Option<&str>,
) -> String {
    let Some(tool) = tool else {
        return name.to_owned();
    };
    let model = model.filter(|m| !m.is_empty()).unwrap_or(DEFAULT_MODEL);
    [
        Some(tool.display_name()),
        Some(model),
        effort.filter(|e| !e.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

/// The command that attaches to a check's terminal while it runs: `otaq attach SHOP-19 --stage security` (a check has
/// one agent, so the stage names it); the ticket's own attach command once it ended.
pub fn check_attach_command(key: &TicketKey, side: &CheckSide) -> String {
    let stage = side.stage_id.as_deref().filter(|_| side.running);
    crate::view_models::terminal_strip::validator_attach_command(key, stage)
}

/// Who typing reaches, with the ticket's key so a wrong ticket shows (finding 55 of the 2026-10-24 dogfood report). The
/// page shows `focused` only while that terminal has the keyboard, else `unfocused`. `SessionTyping` on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "SessionTyping")]
pub struct Typing {
    /// "Typing goes to Spec writer · DEMO-15".
    pub focused: String,
    /// "Click to type to Spec writer · DEMO-15".
    pub unfocused: String,
}

/// Who typing reaches while the agent's terminal takes input.
pub fn typing_goes_to(agent: &str, key: &TicketKey) -> Typing {
    Typing {
        focused: format!("Typing goes to {agent} \u{b7} {key}"),
        unfocused: format!("Click to type to {agent} \u{b7} {key}"),
    }
}

/// Run's line: "pnpm dev · in SHOP-22’s worktree · :4022"; none before a run command is set.
pub fn run_line(command: &str, key: &TicketKey, port: Option<u16>) -> Option<String> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let port = port.map(|p| format!(" \u{b7} :{p}")).unwrap_or_default();
    Some(format!("{command} \u{b7} in {key}\u{2019}s worktree{port}"))
}

/// "Open http://localhost:4022": Run's Open URL once its port answers, only when the project sets one (RUN-03).
pub fn open_url(run: &RunInfo) -> Option<(String, String)> {
    let url = run.url().filter(|_| run.state == RunState::Running)?;
    Some((format!("Open {url}"), url))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_models::card_fixtures::ticket;
    use otaq_core::domain::Place;
    use otaq_core::session::{SessionAgent, SessionState};

    fn session(id: &str, kind: SessionKind, running: bool, agent: Option<&str>) -> SessionInfo {
        SessionInfo {
            id: id.into(),
            kind,
            project: "SHOP".into(),
            ticket: Some("SHOP-30".parse().unwrap()),
            state: if running {
                SessionState::Running
            } else {
                SessionState::Ended
            },
            started_at: 10,
            ended_at: (!running).then_some(20),
            end_reason: None,
            tool: Some(Tool::Codex),
            tool_session_id: None,
            model: Some("gpt-5.5".into()),
            agent: agent.map(|name| SessionAgent {
                runs_for: name.to_lowercase(),
                name: name.into(),
            }),
            effort: None,
            model_ran: None,
            tuq_version: None,
            size: None,
        }
    }

    fn run_of(stage: &str, session: &str, agent: &str) -> StageRun {
        StageRun {
            stage: stage.into(),
            kind: "check".into(),
            session: Some(session.into()),
            agent: Some(agent.into()),
            model: None,
            round: Some(1),
            result: None,
            summary: None,
            started_at: 10,
            ended_at: None,
        }
    }

    fn stages() -> BTreeMap<String, String> {
        [
            ("validate", "Validate"),
            ("security", "Security"),
            ("dev", "Dev"),
        ]
        .into_iter()
        .map(|(id, name)| (id.to_owned(), name.to_owned()))
        .collect()
    }

    fn labels(parts: &[PartView]) -> Vec<(&str, Option<Dot>)> {
        parts.iter().map(|p| (p.label.as_str(), p.dot)).collect()
    }

    #[test]
    fn shop_30_validating_shows_the_validator_running_and_lands_on_it() {
        let mut t = ticket("SHOP-30", "Order history page", Status::Checking);
        t.place = Place::InStage("validate".into());
        let sessions = [
            session("dev", SessionKind::Agent, false, Some("Rust developer")),
            session("val", SessionKind::Validator, true, Some("Validator")),
        ];
        let check = check_side(
            &t,
            &sessions,
            &[run_of("validate", "val", "Validator")],
            &stages(),
        )
        .expect("a check ran");
        assert_eq!(check.stage_id.as_deref(), Some("validate"));
        assert_eq!(check.stage.as_deref(), Some("Validate"));
        assert!(check.running);
        let parts = parts(&Facts {
            ticket: &t,
            sessions: &sessions,
            checks: std::slice::from_ref(&check),
            run: None,
        });
        assert_eq!(
            labels(&parts),
            [
                ("Agent", None),
                ("Validate", Some(Dot::Running)),
                ("Terminal", None)
            ]
        );
        assert_eq!(parts[1].content, Content::Check);
        assert_eq!(lands_on(t.status), Content::Check);
        assert_eq!(tab_dot(&parts), Some(Dot::Running));
        // The validator asks for you: turquoise.
        t.status = Status::CheckerNeedsYou;
        let waiting = super::parts(&Facts {
            ticket: &t,
            sessions: &sessions,
            checks: std::slice::from_ref(&check),
            run: None,
        });
        assert_eq!(waiting[1].dot, Some(Dot::Waiting));
        assert_eq!(tab_dot(&waiting), Some(Dot::Waiting));
    }

    /// A round stored from when a check could have several agents (`s29-04`): one side per check agent of the round,
    /// each with its verdict, attaching with `--stage validate`; an older round's session of the same agent isn't a
    /// side.
    #[test]
    fn shop_33_two_check_agents_have_a_side_each() {
        let mut t = ticket("SHOP-33", "Shipping estimate", Status::Checking);
        t.place = Place::InStage("validate".into());
        let mut old = session(
            "sec0",
            SessionKind::Validator,
            false,
            Some("Security reviewer"),
        );
        old.started_at = 1;
        let sessions = [
            session("dev", SessionKind::Agent, false, Some("Developer")),
            old,
            session(
                "sec",
                SessionKind::Validator,
                false,
                Some("Security reviewer"),
            ),
            session(
                "perf",
                SessionKind::Validator,
                true,
                Some("Performance reviewer"),
            ),
        ];
        let mut first = run_of("validate", "sec0", "Security reviewer");
        first.result = Some(RunResult::Failed);
        first.round = Some(0);
        let mut passed = run_of("validate", "sec", "Security reviewer");
        passed.result = Some(RunResult::Passed);
        let runs = [
            first,
            passed,
            run_of("validate", "perf", "Performance reviewer"),
        ];
        let sides = check_sides(&t, &sessions, &runs, &stages());
        assert_eq!(
            sides
                .iter()
                .map(|s| (s.session.as_str(), s.several))
                .collect::<Vec<_>>(),
            [("sec", true), ("perf", true)]
        );
        let parts = parts(&Facts {
            ticket: &t,
            sessions: &sessions,
            checks: &sides,
            run: None,
        });
        assert_eq!(
            labels(&parts),
            [
                ("Agent", None),
                ("Security reviewer \u{2713}", None),
                ("Performance reviewer", Some(Dot::Running)),
                ("Terminal", None)
            ]
        );
        assert_eq!(parts[2].agent.as_deref(), Some("Performance reviewer"));
        let key: TicketKey = "SHOP-33".parse().unwrap();
        let attach = crate::view_models::terminal_strip::attach_command(&key);
        assert_eq!(
            check_attach_command(&key, &sides[1]),
            format!("{attach} --stage validate")
        );
        assert_eq!(check_attach_command(&key, &sides[0]), attach, "it ended");
        // One check agent: one side, no --agent, named by its stage.
        let one = check_sides(&t, &sessions[..2], &runs[..1], &stages());
        assert_eq!(one.len(), 1);
        assert!(!one[0].several);
        assert_eq!(one[0].label(), "Validate");
    }

    #[test]
    fn shop_19_in_security_names_the_security_reviewer() {
        let mut t = ticket("SHOP-19", "Price table", Status::Checking);
        t.place = Place::InStage("security".into());
        // Its session started before the stage run was read: the ticket's stage names it.
        let sessions = [session(
            "sec",
            SessionKind::Validator,
            true,
            Some("Security reviewer"),
        )];
        let check = check_side(&t, &sessions, &[], &stages()).expect("a check runs");
        assert_eq!(check.agent, "Security reviewer");
        assert_eq!(check.stage.as_deref(), Some("Security"));
        let parts = parts(&Facts {
            ticket: &t,
            sessions: &sessions,
            checks: std::slice::from_ref(&check),
            run: None,
        });
        assert_eq!(
            parts.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(),
            ["Agent", "Security", "Terminal"]
        );
    }

    #[test]
    fn the_last_check_stays_after_it_ended_and_the_agent_side_is_back() {
        let mut t = ticket("SHOP-29", "Coupon field", Status::Working);
        t.place = Place::InStage("dev".into());
        let sessions = [
            session("sec", SessionKind::Validator, false, None),
            session("dev2", SessionKind::Agent, true, Some("Rust developer")),
        ];
        let runs = [run_of("security", "sec", "Security reviewer")];
        let check = check_side(&t, &sessions, &runs, &stages()).expect("a check ran");
        assert_eq!(check.agent, "Security reviewer", "named by its stage run");
        assert_eq!(check.stage_id.as_deref(), Some("security"));
        assert!(!check.running);
        let parts = parts(&Facts {
            ticket: &t,
            sessions: &sessions,
            checks: std::slice::from_ref(&check),
            run: None,
        });
        assert_eq!(parts[0].dot, Some(Dot::Running));
        assert_eq!(parts[1].dot, None);
        assert_eq!(lands_on(t.status), Content::Agent);
    }

    #[test]
    fn no_check_no_check_side_and_waiting_agents_are_turquoise() {
        let t = ticket("SHOP-22", "Fix flaky login redirect", Status::NeedsYou);
        let sessions = [session(
            "dev",
            SessionKind::Agent,
            true,
            Some("Rust developer"),
        )];
        assert_eq!(check_side(&t, &sessions, &[], &stages()), None);
        let parts = parts(&Facts {
            ticket: &t,
            sessions: &sessions,
            checks: &[],
            run: None,
        });
        assert_eq!(
            labels(&parts),
            [("Agent", Some(Dot::Waiting)), ("Terminal", None)]
        );
    }

    /// A merged ticket's running answer session is its Agent part: running, and turquoise while a prompt is on its
    /// screen; its old ended agent session isn't what Session shows.
    #[test]
    fn a_merged_tickets_answer_session_is_its_agent_part() {
        let mut t = ticket("SHOP-35", "Retest6 restack", Status::Merged);
        let mut answer = session("answer", SessionKind::Answer, true, Some("Developer"));
        answer.started_at = 30;
        let sessions = [
            session("dev", SessionKind::Agent, false, Some("Developer")),
            answer,
        ];
        assert_eq!(
            agent_session(&sessions).map(|s| s.id.as_str()),
            Some("answer")
        );
        let dot = |t: &Ticket| {
            labels(&parts(&Facts {
                ticket: t,
                sessions: &sessions,
                checks: &[],
                run: None,
            }))[0]
                .1
        };
        assert_eq!(dot(&t), Some(Dot::Running));
        t.flags.prompts_drawn_in = vec!["answer".into()];
        assert_eq!(dot(&t), Some(Dot::Waiting));
    }

    fn run(state: RunState) -> RunInfo {
        RunInfo {
            project: "SHOP".into(),
            project_name: "shop-web".into(),
            key: "SHOP-22".parse().unwrap(),
            title: "Fix flaky login redirect".into(),
            app: otaq_core::board::settings::DEFAULT_APP.into(),
            state,
            port: Some(4022),
            command: "pnpm dev".into(),
            open_url: Some("http://localhost:$PORT".into()),
            session: Some("run".into()),
            started_at: Some(1),
            ended_at: None,
            exit_code: None,
            stopped_by: None,
            started_by: None,
            command_set_by: None,
        }
    }

    #[test]
    fn runs_line_its_open_url_and_its_dot() {
        let key: TicketKey = "SHOP-22".parse().unwrap();
        assert_eq!(
            run_line("pnpm dev", &key, Some(4022)).as_deref(),
            Some("pnpm dev \u{b7} in SHOP-22\u{2019}s worktree \u{b7} :4022")
        );
        assert_eq!(
            run_line("cargo run", &key, None).as_deref(),
            Some("cargo run \u{b7} in SHOP-22\u{2019}s worktree")
        );
        assert_eq!(run_line("  ", &key, Some(4022)), None);
        let running = run(RunState::Running);
        assert_eq!(
            open_url(&running),
            Some((
                "Open http://localhost:4022".to_owned(),
                "http://localhost:4022".to_owned()
            ))
        );
        assert_eq!(open_url(&run(RunState::Stopped)), None);
        assert_eq!(
            open_url(&run(RunState::Starting)),
            None,
            "it waits for the port"
        );
        assert_eq!(
            open_url(&RunInfo {
                open_url: None,
                ..running.clone()
            }),
            None
        );
        assert_eq!(run_dot(Some(&running)), Some(Dot::Running));
        assert_eq!(run_dot(Some(&run(RunState::PortInUse))), Some(Dot::Problem));
        assert_eq!(run_dot(Some(&run(RunState::Stopped))), None);
        assert_eq!(run_dot(None), None);
        // Run's dot is its own: the tab's dot is the agents'.
        let t = ticket("SHOP-22", "Fix flaky login redirect", Status::Working);
        let parts = parts(&Facts {
            ticket: &t,
            sessions: &[session("sh", SessionKind::Shell, true, None)],
            checks: &[],
            run: Some(&running),
        });
        assert_eq!(
            labels(&parts),
            [
                ("Agent", None),
                ("Run", Some(Dot::Running)),
                ("Terminal", Some(Dot::Running))
            ]
        );
    }

    /// UX-65: the Session tab names the tool, the model and the effort, never an agent; an older session's agent
    /// name stays only where its tool wasn't recorded.
    #[test]
    fn the_line_names_the_tool_model_and_effort_in_plain_words() {
        assert_eq!(
            agent_line(
                "Claude Code",
                Some(Tool::Claude),
                Some("opus"),
                Some("high")
            ),
            "Claude Code \u{b7} opus \u{b7} high"
        );
        assert_eq!(
            agent_line("Rust developer", Some(Tool::Codex), Some("gpt-5.5"), None),
            "Codex \u{b7} gpt-5.5"
        );
        assert_eq!(
            agent_line("Validator", Some(Tool::Claude), None, Some("")),
            "Claude Code \u{b7} default"
        );
        assert_eq!(
            agent_line("Spec writer", None, None, Some("high")),
            "Spec writer"
        );
    }

    /// Finding 55: the label names the ticket, and says "Typing goes to" only while that terminal has the keyboard.
    #[test]
    fn typing_names_the_agent_and_the_ticket_focused_or_not() {
        let typing = typing_goes_to("Spec writer", &"DEMO-15".parse().unwrap());
        assert_eq!(typing.focused, "Typing goes to Spec writer \u{b7} DEMO-15");
        assert_eq!(
            typing.unfocused,
            "Click to type to Spec writer \u{b7} DEMO-15"
        );
    }

    /// tuq 143 refined (0.4 regression issue 7): with several repos a started ticket has Run before the project has
    /// any run command, so Run opens the new app's form; a one-repo ticket's Run waits for a command, as before.
    #[test]
    fn with_several_repos_run_shows_before_there_is_a_command() {
        let none_yet = RunInfo {
            command: String::new(),
            session: None,
            started_at: None,
            ..run(RunState::NotStarted)
        };
        let has_run = |t: &Ticket, run: Option<&RunInfo>| {
            parts(&Facts {
                ticket: t,
                sessions: &[],
                checks: &[],
                run,
            })
            .iter()
            .any(|p| p.content == Content::Run)
        };
        let one = ticket("SHOP-22", "Fix flaky login redirect", Status::Working);
        assert!(!shows_run(&one, Some(&none_yet)));
        assert!(
            !has_run(&one, Some(&none_yet)),
            "one repo: no command, no Run"
        );
        let mut two = one.clone();
        let repo = |id: &str, name: &str| otaq_core::board::tickets::TicketRepoInfo {
            repo: id.into(),
            name: name.into(),
            ..Default::default()
        };
        two.repos = vec![repo("r1", "backend"), repo("r2", "frontend")];
        assert!(shows_run(&two, Some(&none_yet)));
        assert!(has_run(&two, Some(&none_yet)));
        // Not started (no Run to ask about): none.
        assert!(!shows_run(&two, None));
    }
}
