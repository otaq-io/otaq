//! Turn ends no tool reports (T-0359; ADP-12, ADP-08, ADP-06, SES-07; d0086, d0088, d0048): a Codex, Copilot or
//! OpenCode turn end leaves the card Working in background while a command it started still runs, naming it, and
//! Idle once it ends; a new turn first cancels that; the tool's own helpers don't count; Claude Code reports its
//! own background work and is unchanged. A user's key at Copilot's own prompt is an answer, Otaq's deliveries never
//! are. A multi-line draft a tool can't clear is the user's to clear. The agent is an ordinary interactive `sh` in
//! a PTY with the session's tool set: no test starts a real tool.

use std::path::PathBuf;
use std::time::Duration;

use otaq_core::agent_tools::{Tool, ToolEvent};
use otaq_core::board::tickets::Ticket;
use otaq_core::caller::Caller;
use otaq_core::client::{Client, ClientConfig};
use otaq_core::domain::Status;
use otaq_core::protocol::{Event, InputParams, Request, encode_bytes};
use otaq_core::service::testing::TestService;
use otaq_core::session::deliveries::Delivery;
use otaq_core::session::{SessionKind, SessionTicket, SpawnSpec, Start, TerminalSize};
use otaq_core::signals::background::BackgroundWork;
use otaq_core::signals::hooks::Signal;
use otaq_core::signals::quiet::QuietTiming;

/// Short waits: a recheck every 100 ms, 300 ms after a key.
const TIMING: QuietTiming = QuietTiming {
    recheck: Duration::from_millis(100),
    answer_wait: Duration::from_millis(300),
};

async fn world() -> (TestService, Ticket) {
    let w = TestService::start().await;
    w.signals.set_quiet_timing(TIMING);
    // These are the tools' turn ends; the stage reminder before Idle (d0042 2026-10-28) has its own tests.
    w.signals.set_stage_reminders(false);
    w.add_project("shop-web").await;
    let ticket = w.create("SHOP", "Add coupon codes").await;
    w.force_status(&ticket, Status::Working).await;
    (w, ticket)
}

/// An interactive `sh` as `ticket`'s agent on `tool` (or `program` with `args`), and its caller.
async fn agent_on(
    w: &TestService,
    ticket: &Ticket,
    tool: Tool,
    program: &str,
    args: &[&str],
) -> Caller {
    let project = w.board.project("SHOP").await.unwrap();
    let info = w
        .sessions
        .spawn(SpawnSpec {
            kind: SessionKind::Agent,
            start: Start::User,
            project_id: project.id.clone(),
            project_key: project.key.clone(),
            ticket: Some(SessionTicket {
                id: ticket.id.clone(),
                key: ticket.key.clone(),
            }),
            program: program.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            cwd: PathBuf::from(&project.one_repo().path),
            env: vec![("PS1".into(), prompt_of(tool).into())],
            size: TerminalSize {
                cols: 200,
                rows: 50,
            },
            tool: Some(tool),
            tool_session_id: Some("conversation-1".into()),
            model: None,
            agent: None,
            effort: None,
            theme: None,
        })
        .await
        .unwrap();
    Caller::Agent {
        ticket: ticket.key.clone(),
        ticket_id: ticket.id.clone(),
        session: info.id,
    }
}

/// The shell's prompt as `tool`'s input line, a prompt marker (`>`: the shell may show Copilot's `┃` as escaped
/// bytes): Otaq reads Copilot's screen for its input line before it takes a quiet Copilot as done after a key at its
/// prompt. None for the others.
fn prompt_of(tool: Tool) -> &'static str {
    if tool == Tool::Copilot { "> " } else { "" }
}

/// An interactive `sh` as `ticket`'s agent on `tool`, once its prompt is drawn (a key before it would be echoed in
/// front of the prompt, and the row would read as no input line).
async fn sh_on(w: &TestService, ticket: &Ticket, tool: Tool) -> Caller {
    let caller = agent_on(w, ticket, tool, "sh", &[]).await;
    if !prompt_of(tool).is_empty() {
        let drawn = tokio::time::timeout(Duration::from_secs(10), async {
            while !w.sessions.shows_input_line(session_of(&caller)) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(drawn.is_ok(), "the shell's prompt never showed");
    }
    caller
}

fn session_of(caller: &Caller) -> &str {
    match caller {
        Caller::Agent { session, .. } => session,
        other => panic!("{other:?}"),
    }
}

/// Types `command` into the agent's shell and waits until the shell has run it (it prints `marker`; the typed line's
/// echo spells it apart) and what it started is settled ([`exec_settled`]).
async fn run(w: &TestService, caller: &Caller, command: &str, marker: &str) {
    let session = session_of(caller);
    let (head, tail) = marker.split_at(1);
    w.sessions
        .write(
            session,
            format!("{command}\recho '{head}''{tail}'\r").as_bytes(),
        )
        .unwrap();
    w.wait_for_output(session, marker).await;
    exec_settled(w, caller).await;
}

/// Windows: Git Bash's `&` forks the shell (a new `sh` process) and that `exec`s the command a moment later, which
/// starts it as a new process and ends the forked one another moment later; until then the command isn't running
/// yet, or looks like a child of that process. Waits until every process in the agent's tree is at its top and
/// none is a forked `sh` (no test leaves a shell running), as on macOS and Linux right away.
async fn exec_settled(w: &TestService, caller: &Caller) {
    if !cfg!(windows) {
        return;
    }
    let session = session_of(caller);
    let forked_sh = |p: &otaq_core::process::TreeProcess| {
        p.program
            .as_ref()
            .and_then(|p| p.file_name()?.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("sh.exe") || n.eq_ignore_ascii_case("bash.exe"))
    };
    let settled = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let tree = w.sessions.process_tree(session);
            if tree
                .iter()
                .all(|p| tree.iter().all(|q| q.pid != p.parent) && !forked_sh(p))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(settled.is_ok(), "{:?}", w.sessions.process_tree(session));
}

async fn event(w: &TestService, caller: &Caller, tool: Tool, event: ToolEvent) {
    w.signals
        .apply_events(caller, tool, &[event])
        .await
        .unwrap();
}

fn new_turn() -> ToolEvent {
    ToolEvent::NewTurn { prompt: None }
}

fn quiet_end() -> ToolEvent {
    ToolEvent::TurnEnded {
        background: BackgroundWork::default(),
        last_message: Some("Started the test run.".into()),
    }
}

/// The card's status and its line.
async fn card(w: &TestService) -> (Status, Option<String>) {
    let ticket = w.board.ticket("SHOP-1").await.unwrap();
    (ticket.status, ticket.signal.and_then(|s| s.text))
}

async fn until(w: &TestService, what: &str, want: (Status, Option<&str>)) {
    let reached = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (status, text) = card(w).await;
            if status == want.0 && (want.1.is_none() || text.as_deref() == want.1) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(reached.is_ok(), "never {what}: {:?}", card(w).await);
}

/// SHOP-18 on Codex: `sleep … &` and the turn ends → Working in background naming it; it ends → Idle within a
/// recheck. The test ends each command itself (`kill`), so a slow machine can't end it before a look. The tool's helper (here `tail`, running before the turn) and a later one of the same program don't count.
#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_turn_end_shows_what_still_runs_until_it_ends() {
    let (w, ticket) = world().await;
    let agent = sh_on(&w, &ticket, Tool::Codex).await;
    run(&w, &agent, "tail -f /dev/null &", "HELPER").await;
    event(&w, &agent, Tool::Codex, new_turn()).await;
    run(&w, &agent, "tail -f /dev/null & sleep 30 &", "STARTED").await;
    event(&w, &agent, Tool::Codex, quiet_end()).await;
    assert_eq!(
        card(&w).await,
        (
            Status::WorkingInBackground,
            Some("background: sleep 30".to_owned())
        )
    );
    // Once it ends: the turn's normal end, with the agent's last line.
    run(&w, &agent, "kill $!", "KILLED").await;
    until(&w, "Idle", (Status::Idle, Some("Started the test run."))).await;
    // The helpers still run and never counted.
    tokio::time::sleep(TIMING.recheck * 3).await;
    assert_eq!(card(&w).await.0, Status::Idle);
    w.stop().await;
}

/// SHOP-13 on Codex: Codex starts its code-mode host during the turn (after the turn's start, so it isn't one of the
/// helpers already running) and keeps it while it sits idle at its prompt. The turn end is Idle, not Working in
/// background, so the user is asked to act; a command the turn left running still counts beside it.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_codex_starts_mid_turn_is_not_background_work() {
    let (w, ticket) = world().await;
    let agent = sh_on(&w, &ticket, Tool::Codex).await;
    event(&w, &agent, Tool::Codex, new_turn()).await;
    // A program named as Codex's host (a copy of `sleep`, signed again on macOS, which kills an unsigned copy of a
    // system program), started in the turn and left running. Where `sleep` is a multi-call binary (uutils, Ubuntu
    // 26.04's coreutils), a copy under another name refuses to run at all, even run as `sleep` with `exec -a`
    // ("coreutils: unknown program"): there the host is a copy of `sh` waiting in its own `read` on a FIFO, so it
    // starts no command of its own.
    run(
        &w,
        &agent,
        "cp \"$(command -v sleep)\" ./codex-code-mode-host; \
         command -v codesign >/dev/null && codesign -f -s - ./codex-code-mode-host 2>/dev/null; \
         if ./codex-code-mode-host 0 2>/dev/null; then ./codex-code-mode-host 300 & \
         else cp \"$(command -v sh)\" ./codex-code-mode-host; mkfifo ./codex-code-mode-host.fifo; \
         ./codex-code-mode-host -c 'read x < ./codex-code-mode-host.fifo' & fi; echo $! > host.pid",
        "STARTED",
    )
    .await;
    // The background job runs the copy a moment after its shell forks.
    let host = |p: &otaq_core::process::TreeProcess| {
        p.program
            .as_ref()
            .and_then(|p| p.file_stem()?.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("codex-code-mode-host"))
    };
    let running = tokio::time::timeout(Duration::from_secs(10), async {
        while !w.sessions.process_tree(session_of(&agent)).iter().any(host) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        running.is_ok(),
        "the host never ran: {:?}",
        w.sessions.process_tree(session_of(&agent))
    );
    event(&w, &agent, Tool::Codex, quiet_end()).await;
    assert_eq!(
        card(&w).await,
        (Status::Idle, Some("Started the test run.".to_owned()))
    );
    // The next turn leaves a command of its own running beside the host: only that one is named.
    event(&w, &agent, Tool::Codex, new_turn()).await;
    run(&w, &agent, "sleep 30 &", "SLEEPING").await;
    event(&w, &agent, Tool::Codex, quiet_end()).await;
    assert_eq!(
        card(&w).await,
        (
            Status::WorkingInBackground,
            Some("background: sleep 30".to_owned())
        )
    );
    run(&w, &agent, "kill $!", "KILLED").await;
    until(&w, "Idle", (Status::Idle, Some("Started the test run."))).await;
    // The `sh` host never ends by itself, and Stop reaches only the session's own process group.
    run(&w, &agent, "kill $(cat host.pid)", "HOST GONE").await;
    w.stop().await;
}

/// A command whose shell ended (`sh -c 'sleep … &'`) still runs in the agent's session: it counts.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_whose_shell_ended_still_counts() {
    let (w, ticket) = world().await;
    let agent = sh_on(&w, &ticket, Tool::OpenCode).await;
    event(&w, &agent, Tool::OpenCode, new_turn()).await;
    run(
        &w,
        &agent,
        "sh -c 'sleep 30 & echo $! > sleep.pid'",
        "STARTED",
    )
    .await;
    event(&w, &agent, Tool::OpenCode, quiet_end()).await;
    assert_eq!(
        card(&w).await,
        (
            Status::WorkingInBackground,
            Some("background: sleep 30".to_owned())
        )
    );
    run(&w, &agent, "kill $(cat sleep.pid)", "KILLED").await;
    until(&w, "Idle", (Status::Idle, None)).await;
    w.stop().await;
}

/// A new turn before the command ends: the recheck is dropped, the card stays Working.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_turn_cancels_the_recheck() {
    let (w, ticket) = world().await;
    let agent = sh_on(&w, &ticket, Tool::Codex).await;
    event(&w, &agent, Tool::Codex, new_turn()).await;
    run(&w, &agent, "sleep 30 &", "STARTED").await;
    event(&w, &agent, Tool::Codex, quiet_end()).await;
    assert_eq!(card(&w).await.0, Status::WorkingInBackground);
    event(&w, &agent, Tool::Codex, new_turn()).await;
    assert_eq!(card(&w).await.0, Status::Working);
    // A recheck that wasn't dropped would end the turn once the command ends.
    run(&w, &agent, "kill $!", "KILLED").await;
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while !w.sessions.process_tree(session_of(&agent)).is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        ended.is_ok(),
        "{:?}",
        w.sessions.process_tree(session_of(&agent))
    );
    tokio::time::sleep(TIMING.recheck * 5).await;
    assert_eq!(card(&w).await, (Status::Working, None), "no late Idle");
    w.stop().await;
}

/// Claude Code says what its turn left running: an empty report is Idle at once, whatever runs.
#[tokio::test(flavor = "multi_thread")]
async fn claude_code_turn_ends_are_unchanged() {
    let (w, ticket) = world().await;
    let agent = sh_on(&w, &ticket, Tool::Claude).await;
    event(&w, &agent, Tool::Claude, new_turn()).await;
    run(&w, &agent, "sleep 2 &", "STARTED").await;
    event(&w, &agent, Tool::Claude, quiet_end()).await;
    assert_eq!(
        card(&w).await,
        (Status::Idle, Some("Started the test run.".to_owned()))
    );
    w.stop().await;
}

async fn needs_you(w: &TestService, caller: &Caller, tool: Tool) {
    event(w, caller, tool, new_turn()).await;
    let prompt = ToolEvent::NeedsYou {
        prompt: "Run command: curl https://example.com".into(),
        helper_agent: false,
    };
    event(w, caller, tool, prompt).await;
    assert_eq!(card(w).await.0, Status::NeedsYou);
}

/// The user's key, as the app's terminal sends it.
async fn key(client: &Client, caller: &Caller, bytes: &[u8]) {
    client
        .request(Request::SessionInput(InputParams {
            session: session_of(caller).to_owned(),
            data: encode_bytes(bytes),
            reply: false,
            if_empty: false,
        }))
        .await
        .unwrap();
}

/// Copilot sends nothing after Esc at its prompt: the key makes the card Working, and with no signal and nothing
/// running the turn ends (Idle) after the wait. A hook during the wait keeps it Working.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_at_copilots_prompt_answers_it() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let agent = sh_on(&w, &ticket, Tool::Copilot).await;
    needs_you(&w, &agent, Tool::Copilot).await;
    key(&client, &agent, b"\x1b").await;
    assert_eq!(card(&w).await.0, Status::Working);
    until(&w, "Idle after the wait", (Status::Idle, None)).await;

    // A signal within the wait: the tool goes on, the card stays Working.
    needs_you(&w, &agent, Tool::Copilot).await;
    key(&client, &agent, b"\x1b[B").await;
    assert_eq!(card(&w).await.0, Status::Working);
    w.signals
        .hook(&agent, Tool::Copilot, "postToolUse", &serde_json::json!({}))
        .await
        .unwrap();
    tokio::time::sleep(TIMING.answer_wait * 3).await;
    assert_eq!(card(&w).await.0, Status::Working);
    w.stop().await;
}

/// Codex takes "y" alone at its approval prompt and sends nothing until the command's turn goes on to its end or its
/// next prompt: the key itself makes the card Working at once, and it stays Working while the turn runs.
#[tokio::test(flavor = "multi_thread")]
async fn y_at_codexs_prompt_makes_it_working_at_once() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let agent = sh_on(&w, &ticket, Tool::Codex).await;
    needs_you(&w, &agent, Tool::Codex).await;
    key(&client, &agent, b"y").await;
    assert_eq!(card(&w).await, (Status::Working, None));
    tokio::time::sleep(TIMING.answer_wait * 2).await;
    assert_eq!(card(&w).await.0, Status::Working);
    w.stop().await;
}

/// An interactive `sh` as Project agent `id` of SHOP on `tool`, and its caller.
async fn project_agent_on(w: &TestService, id: &str, tool: Tool) -> Caller {
    let project = w.board.project("SHOP").await.unwrap();
    sqlx::query(
        "INSERT INTO project_agents (id, project_id, tool, state, created_at) VALUES (?, ?, ?, 'running', 1)",
    )
    .bind(id)
    .bind(&project.id)
    .bind(tool.as_str())
    .execute(w.board.store().pool())
    .await
    .unwrap();
    let info = w
        .sessions
        .prepared(None)
        .for_project_agent(id)
        .spawn(SpawnSpec {
            kind: SessionKind::ProjectAgent,
            start: Start::User,
            project_id: project.id.clone(),
            project_key: project.key.clone(),
            ticket: None,
            program: "sh".into(),
            args: Vec::new(),
            cwd: PathBuf::from(&project.one_repo().path),
            env: vec![("PS1".into(), String::new())],
            size: TerminalSize::default(),
            tool: Some(tool),
            tool_session_id: Some("conversation-1".into()),
            model: None,
            agent: None,
            effort: None,
            theme: None,
        })
        .await
        .unwrap();
    Caller::ProjectAgent {
        project: project.key.to_string(),
        agent: id.to_owned(),
        session: info.id,
    }
}

/// Codex's "y" at a Project agent's prompt (Noyan drafting a flow) answers it: it no longer waits for the user, so
/// Needs you gives way to the drafting line while the approved command runs, and its next prompt names the new
/// command. On Claude Code a key alone changes nothing (only Enter does).
#[tokio::test(flavor = "multi_thread")]
async fn y_at_a_codex_project_agents_prompt_answers_it() {
    let (w, _) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let waits = async |id: &str| w.project_agents.get(id).await.unwrap().needs_you;
    // The tool's prompt, as the service applies a Project agent's hook to it.
    let prompt = async |id: &str, command: &str| {
        let prompt = format!("Run command: {command}");
        w.project_agents
            .hook(id, &Signal::NeedsYou { prompt })
            .await
            .unwrap();
    };
    let input = async |caller: &Caller, bytes: &[u8]| {
        let Caller::ProjectAgent { session, .. } = caller else {
            panic!("{caller:?}")
        };
        client
            .request(Request::SessionInput(InputParams {
                session: session.clone(),
                data: encode_bytes(bytes),
                reply: false,
                if_empty: false,
            }))
            .await
            .unwrap();
    };

    let codex = project_agent_on(&w, "pa-codex", Tool::Codex).await;
    prompt("pa-codex", "Get-ChildItem .agents").await;
    assert_eq!(
        waits("pa-codex").await.as_deref(),
        Some("Run command: Get-ChildItem .agents")
    );
    input(&codex, b"y").await;
    assert_eq!(waits("pa-codex").await, None, "answered by the key");
    prompt("pa-codex", "Get-Content SKILL.md").await;
    assert_eq!(
        waits("pa-codex").await.as_deref(),
        Some("Run command: Get-Content SKILL.md")
    );

    let claude = project_agent_on(&w, "pa-claude", Tool::Claude).await;
    prompt("pa-claude", "npm test").await;
    input(&claude, b"1").await;
    assert!(
        waits("pa-claude").await.is_some(),
        "a key alone on Claude Code"
    );
    input(&claude, b"\r").await;
    assert_eq!(waits("pa-claude").await, None, "Enter answers it");
    w.stop().await;
}

/// An interactive `sh` as `ticket`'s session of `kind` on `tool`: its id.
async fn sh_of_kind(w: &TestService, ticket: &Ticket, kind: SessionKind, tool: Tool) -> String {
    let project = w.board.project("SHOP").await.unwrap();
    w.sessions
        .spawn(SpawnSpec {
            kind,
            start: Start::User,
            project_id: project.id.clone(),
            project_key: project.key.clone(),
            ticket: Some(SessionTicket {
                id: ticket.id.clone(),
                key: ticket.key.clone(),
            }),
            program: "sh".into(),
            args: Vec::new(),
            cwd: PathBuf::from(&project.one_repo().path),
            env: vec![("PS1".into(), String::new())],
            size: TerminalSize::default(),
            tool: Some(tool),
            tool_session_id: Some("conversation-1".into()),
            model: None,
            agent: None,
            effort: None,
            theme: None,
        })
        .await
        .unwrap()
        .id
}

/// The user's key in `session`'s terminal, as the app's terminal sends it.
async fn key_in(client: &Client, session: &str, bytes: &[u8]) {
    client
        .request(Request::SessionInput(InputParams {
            session: session.to_owned(),
            data: encode_bytes(bytes),
            reply: false,
            if_empty: false,
        }))
        .await
        .unwrap();
}

fn permission_prompt() -> Signal {
    Signal::NeedsYou {
        prompt: "Run command: npm test".into(),
    }
}

/// Codex's "y" at a checker's prompt answers it: the ticket is Validating… again while the approved command runs. On
/// Claude Code a key alone changes nothing and Enter answers it. A key at a checker with no prompt open changes
/// nothing.
#[tokio::test(flavor = "multi_thread")]
async fn y_at_a_codex_validators_prompt_answers_it() {
    let (w, _) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    for (tool, title, answer) in [
        (Tool::Codex, "Coupon field", &b"y"[..]),
        (Tool::Claude, "Gift cards", &b"\r"[..]),
    ] {
        let ticket = w.create("SHOP", title).await;
        let key = ticket.key.to_string();
        let validator = sh_of_kind(&w, &ticket, SessionKind::Validator, tool).await;
        w.validating_with(&ticket, &validator).await;
        key_in(&client, &validator, b"y").await;
        assert_eq!(
            w.status(&key).await,
            Status::Checking,
            "{tool:?}: no prompt"
        );
        w.validation
            .validator_signal(&ticket.id, &validator, &permission_prompt())
            .await
            .unwrap();
        assert_eq!(w.status(&key).await, Status::CheckerNeedsYou, "{tool:?}");
        if tool == Tool::Claude {
            key_in(&client, &validator, b"1").await;
            assert_eq!(
                w.status(&key).await,
                Status::CheckerNeedsYou,
                "a key alone on Claude Code"
            );
        }
        key_in(&client, &validator, answer).await;
        assert_eq!(w.status(&key).await, Status::Checking, "{tool:?}: answered");
    }
    w.stop().await;
}

/// Codex's "y" at a helper's prompt answers it: the helper no longer waits and the ticket is Working again. On Claude
/// Code a key alone changes nothing and Enter answers it. A key at a helper with no prompt open changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn y_at_a_codex_helpers_prompt_answers_it() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let prompt_of = async |piece: u32| {
        w.helpers
            .of_ticket(&ticket.id)
            .await
            .unwrap()
            .into_iter()
            .find(|h| h.piece == piece)
            .unwrap()
            .prompt
    };
    for (piece, tool, answer) in [(1, Tool::Codex, &b"y"[..]), (2, Tool::Claude, &b"\r"[..])] {
        let session = sh_of_kind(&w, &ticket, SessionKind::Helper, tool).await;
        sqlx::query(
            "INSERT INTO helpers (id, ticket_id, piece, title, branch, worktree, session_id, status, started_at,
                                  updated_at)
             VALUES (?, ?, ?, 'A piece', 'otaq/SHOP-1-piece', '/nonexistent', ?, 'working', 1, 1)",
        )
        .bind(format!("helper-{piece}"))
        .bind(&ticket.id)
        .bind(piece)
        .bind(&session)
        .execute(w.board.store().pool())
        .await
        .unwrap();
        let caller = Caller::Helper {
            ticket: ticket.key.clone(),
            ticket_id: ticket.id.clone(),
            session: session.clone(),
        };
        key_in(&client, &session, b"y").await;
        assert_eq!(card(&w).await.0, Status::Working, "{tool:?}: no prompt");
        w.helpers
            .after_signals(&caller, &[permission_prompt()])
            .await
            .unwrap();
        assert_eq!(card(&w).await.0, Status::NeedsYou, "{tool:?}");
        if tool == Tool::Claude {
            key_in(&client, &session, b"1").await;
            assert!(
                prompt_of(piece).await.is_some(),
                "a key alone on Claude Code"
            );
            assert_eq!(card(&w).await.0, Status::NeedsYou);
        }
        key_in(&client, &session, answer).await;
        assert_eq!(prompt_of(piece).await, None, "{tool:?}: answered");
        assert_eq!(card(&w).await.0, Status::Working, "{tool:?}");
    }
    w.stop().await;
}

/// The events the app was sent since the last call: the ticket changes (by key) and the card statuses.
fn sent(events: &mut tokio::sync::broadcast::Receiver<Event>) -> (Vec<String>, Vec<Status>) {
    let (mut changed, mut statuses) = (Vec::new(), Vec::new());
    while let Ok(event) = events.try_recv() {
        match event {
            Event::TicketChanged { key, .. } => changed.push(key.to_string()),
            Event::CardStatusChanged { status, .. } => statuses.push(status),
            _ => {}
        }
    }
    (changed, statuses)
}

/// A checker's Codex prompt reads Needs you at once (re-test 3: the card and the sheet read "Checking" for about 30 s
/// while the prompt was drawn, until something else about the ticket changed): the app is told the moment its hook
/// comes, and again when "y" makes it Validating… while the approved command runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_checkers_codex_prompt_tells_the_app_at_once() {
    let (w, _) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let ticket = w.create("SHOP", "Coupon field").await;
    let key = ticket.key.to_string();
    let validator = sh_of_kind(&w, &ticket, SessionKind::Validator, Tool::Codex).await;
    w.validating_with(&ticket, &validator).await;
    let mut events = w.events.subscribe();

    w.validation
        .validator_signal(&ticket.id, &validator, &permission_prompt())
        .await
        .unwrap();
    assert_eq!(w.status(&key).await, Status::CheckerNeedsYou);
    let (changed, statuses) = sent(&mut events);
    assert!(changed.contains(&key), "the prompt: {changed:?}");
    assert_eq!(statuses, [Status::CheckerNeedsYou]);

    key_in(&client, &validator, b"y").await;
    assert_eq!(w.status(&key).await, Status::Checking);
    let (changed, statuses) = sent(&mut events);
    assert!(changed.contains(&key), "the answer: {changed:?}");
    assert_eq!(statuses, [Status::Checking]);
    w.stop().await;
}

/// A helper's Codex prompt shows on its row at once while the ticket already shows another prompt (the agent in
/// charge's own, which it keeps), and its row reads working again at once after "y" (re-test 3: the row read
/// "working" for 4–14 s with the prompt drawn, and "needs you" for seconds after the answer, until something else
/// about the ticket changed).
#[tokio::test(flavor = "multi_thread")]
async fn a_helpers_codex_prompt_tells_the_app_at_once_behind_another_prompt() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let in_charge = sh_on(&w, &ticket, Tool::Codex).await;
    let own = ToolEvent::NeedsYou {
        prompt: "Run command: git status".into(),
        helper_agent: false,
    };
    event(&w, &in_charge, Tool::Codex, own).await;
    assert_eq!(
        card(&w).await,
        (Status::NeedsYou, Some("Run command: git status".into()))
    );
    let session = sh_of_kind(&w, &ticket, SessionKind::Helper, Tool::Codex).await;
    sqlx::query(
        "INSERT INTO helpers (id, ticket_id, piece, title, branch, worktree, session_id, status, started_at,
                              updated_at)
         VALUES ('helper-1', ?, 1, 'A piece', 'otaq/SHOP-1.1', '/nonexistent', ?, 'working', 1, 1)",
    )
    .bind(&ticket.id)
    .bind(&session)
    .execute(w.board.store().pool())
    .await
    .unwrap();
    let helper = Caller::Helper {
        ticket: ticket.key.clone(),
        ticket_id: ticket.id.clone(),
        session: session.clone(),
    };
    let prompt_of_helper = async || {
        w.helpers.of_ticket(&ticket.id).await.unwrap()[0]
            .prompt
            .clone()
    };
    let mut events = w.events.subscribe();

    w.helpers
        .after_signals(&helper, &[permission_prompt()])
        .await
        .unwrap();
    assert_eq!(
        prompt_of_helper().await.as_deref(),
        Some("Run command: npm test")
    );
    assert_eq!(
        card(&w).await,
        (Status::NeedsYou, Some("Run command: git status".into())),
        "the agent in charge's prompt still shows on the card"
    );
    assert_eq!(sent(&mut events).0, ["SHOP-1"], "the helper's prompt");

    key_in(&client, &session, b"y").await;
    assert_eq!(prompt_of_helper().await, None);
    assert_eq!(sent(&mut events).0, ["SHOP-1"], "the helper's answer");
    w.stop().await;
}

/// Codex's "y" at the prompt of a finished ticket's answer session answers it: the session no longer waits. On Claude
/// Code a key alone changes nothing and Enter answers it.
#[tokio::test(flavor = "multi_thread")]
async fn y_at_a_codex_answer_sessions_prompt_answers_it() {
    let (w, _) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    for (tool, title, answer) in [
        (Tool::Codex, "Coupon field", &b"y"[..]),
        (Tool::Claude, "Gift cards", &b"\r"[..]),
    ] {
        let ticket = w.create("SHOP", title).await;
        w.force_status(&ticket, Status::Merged).await;
        let session = sh_of_kind(&w, &ticket, SessionKind::Answer, tool).await;
        let caller = Caller::Agent {
            ticket: ticket.key.clone(),
            ticket_id: ticket.id.clone(),
            session: session.clone(),
        };
        let prompt = ToolEvent::NeedsYou {
            prompt: "Run command: git log".into(),
            helper_agent: false,
        };
        event(&w, &caller, tool, prompt).await;
        assert!(w.signals.open_prompt(&session).is_some(), "{tool:?}");
        if tool == Tool::Claude {
            key_in(&client, &session, b"1").await;
            assert!(
                w.signals.open_prompt(&session).is_some(),
                "a key alone on Claude Code"
            );
        }
        key_in(&client, &session, answer).await;
        assert_eq!(w.signals.open_prompt(&session), None, "{tool:?}: answered");
    }
    w.stop().await;
}

/// Something running under Copilot after the key (the command it was allowed to run): the card stays Working until
/// it ends.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_key_a_running_command_keeps_the_turn() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let agent = sh_on(&w, &ticket, Tool::Copilot).await;
    needs_you(&w, &agent, Tool::Copilot).await;
    run(&w, &agent, "sleep 30 &", "STARTED").await;
    key(&client, &agent, b"y").await;
    tokio::time::sleep(TIMING.answer_wait * 2).await;
    assert_eq!(card(&w).await.0, Status::Working);
    // Ctrl-U first: the key is still on the shell's line.
    run(&w, &agent, "\x15kill $!", "KILLED").await;
    until(&w, "Idle once it ended", (Status::Idle, None)).await;
    w.stop().await;
}

/// Otaq's own typing never answers; on Claude Code a key at Needs you changes nothing (only Enter does).
#[tokio::test(flavor = "multi_thread")]
async fn deliveries_and_other_tools_dont_count() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let agent = sh_on(&w, &ticket, Tool::Copilot).await;
    needs_you(&w, &agent, Tool::Copilot).await;
    // Otaq's own bytes, as a delivery types them (a click is held at a prompt the tool told of).
    w.sessions
        .write(session_of(&agent), b"echo typed by Otaq\r")
        .unwrap();
    tokio::time::sleep(TIMING.answer_wait * 2).await;
    assert_eq!(card(&w).await.0, Status::NeedsYou);
    w.sessions.stop(session_of(&agent)).await.unwrap();

    let agent = sh_on(&w, &ticket, Tool::Claude).await;
    needs_you(&w, &agent, Tool::Claude).await;
    key(&client, &agent, b"\x1b").await;
    tokio::time::sleep(TIMING.answer_wait * 2).await;
    assert_eq!(card(&w).await.0, Status::NeedsYou);
    w.stop().await;
}

/// SES-07 on Codex: a multi-line draft offers only Keep it and cancel ("Clear it and send" refuses too, never
/// Ctrl+C); a one-line draft clears with Ctrl+E Ctrl+U, then the text goes.
#[tokio::test(flavor = "multi_thread")]
async fn a_multi_line_draft_is_the_users_to_clear() {
    let (w, ticket) = world().await;
    let raw = ["-c", "stty -icanon -echo; echo 'REA''DY'; exec cat -v"];
    let agent = agent_on(&w, &ticket, Tool::Codex, "sh", &raw).await;
    let session = session_of(&agent).to_owned();
    w.wait_for_output(&session, "READY").await;
    w.sessions.input(&session, b"first line\nsecond").unwrap();
    let unclearable = Delivery::NeedsConfirmation {
        ticket: Some(ticket.key.clone()),
        unclearable_by: Some("Codex".into()),
        prompt: None,
    };
    assert_eq!(
        w.deliveries
            .deliver_from_click(&session, "address the review")
            .await
            .unwrap(),
        unclearable
    );
    assert_eq!(
        w.deliveries
            .clear_and_send(&session, Some("address the review"))
            .await
            .unwrap(),
        unclearable
    );
    let output = w.wait_for_output(&session, "second").await;
    assert!(!output.contains("address the review"), "{output}");
    assert!(!output.contains("^C"), "never Ctrl+C: {output}");
    w.sessions.stop(&session).await.unwrap();

    let agent = agent_on(&w, &ticket, Tool::Codex, "sh", &raw).await;
    let session = session_of(&agent).to_owned();
    w.wait_for_output(&session, "READY").await;
    w.sessions.input(&session, b"one line").unwrap();
    assert_eq!(
        w.deliveries
            .deliver_from_click(&session, "address the review")
            .await
            .unwrap(),
        Delivery::NeedsConfirmation {
            ticket: Some(ticket.key.clone()),
            unclearable_by: None,
            prompt: None,
        }
    );
    assert_eq!(
        w.deliveries
            .clear_and_send(&session, Some("address the review"))
            .await
            .unwrap(),
        Delivery::Sent { count: 1 }
    );
    let output = w.wait_for_output(&session, "address the review").await;
    assert!(
        output.contains("one line^E^Uaddress the review"),
        "{output}"
    );

    // Claude Code clears a multi-line draft itself.
    w.sessions.stop(&session).await.unwrap();
    let agent = agent_on(&w, &ticket, Tool::Claude, "sh", &raw).await;
    let session = session_of(&agent).to_owned();
    w.wait_for_output(&session, "READY").await;
    w.sessions.input(&session, b"first line\nsecond").unwrap();
    assert_eq!(
        w.deliveries
            .clear_and_send(&session, Some("address the review"))
            .await
            .unwrap(),
        Delivery::Sent { count: 1 }
    );
    w.stop().await;
}

/// Waits that leave a slow draw room: the turn ends only after a second of quiet; the stand-ins below draw every fifth
/// of it.
const SCREEN_TIMING: QuietTiming = QuietTiming {
    recheck: Duration::from_millis(100),
    answer_wait: Duration::from_secs(1),
};

/// How often the stand-in draws while at work.
const STEP: Duration = Duration::from_millis(200);

/// A stand-in for Copilot's terminal that draws what the test writes into it (`cat`, without echo or line editing):
/// the test draws the tool's input line, its work and its prompts, and whatever Otaq types lands on screen too.
/// Nothing runs under it, as under Copilot while its model thinks.
async fn copilot_screen(w: &TestService, ticket: &Ticket, kind: SessionKind) -> String {
    w.signals.set_quiet_timing(SCREEN_TIMING);
    let project = w.board.project("SHOP").await.unwrap();
    let session = w
        .sessions
        .spawn(SpawnSpec {
            kind,
            start: Start::User,
            project_id: project.id.clone(),
            project_key: project.key.clone(),
            ticket: Some(SessionTicket {
                id: ticket.id.clone(),
                key: ticket.key.clone(),
            }),
            program: "sh".into(),
            args: ["-c", "stty -icanon -echo; echo 'REA''DY'; exec cat"]
                .iter()
                .map(|a| (*a).to_owned())
                .collect(),
            cwd: PathBuf::from(&project.one_repo().path),
            env: Vec::new(),
            size: TerminalSize {
                cols: 100,
                rows: 30,
            },
            tool: Some(Tool::Copilot),
            tool_session_id: Some("conversation-1".into()),
            model: None,
            agent: None,
            effort: None,
            theme: None,
        })
        .await
        .unwrap()
        .id;
    w.wait_for_output(&session, "READY").await;
    draw(w, &session, &idle("Ready")).await;
    session
}

/// Copilot's screen as captured on 1.0.112 (`tests/fixtures/input-line/copilot-*.bin`): `above` over its empty input
/// line (the `┃` marker, the cursor after it) and its footer, `footer`.
fn copilot(above: &str, footer: &str) -> String {
    format!("\x1b[?25h\x1b[2J\x1b[1;1H{above}\x1b[22;1H{footer}\x1b[20;1H\u{2503} ")
}

/// Copilot idle at its input line.
fn idle(above: &str) -> String {
    copilot(
        above,
        " \u{2190} open sidebar \u{b7} Interactive \u{b7} Manual Approval \u{b7} / commands",
    )
}

/// Copilot at work: its input line in sight as when idle, and its footer with a spinner.
fn working(above: &str) -> String {
    copilot(above, " \u{25c9} Working \u{b7} 123 B ctrl+c interrupt")
}

/// Copilot's permission prompt, drawn where its input line was: no input line, the cursor hidden.
const PROMPT: &str = "\x1b[?25l\x1b[2J\x1b[12;1H\u{2502} Run command: git checkout -- calc.js test.js\
    \x1b[14;1H\u{2502} Do you want to run this command?\
    \x1b[15;1H\u{2502} \u{276f} 1. Yes\
    \x1b[16;1H\u{2502}   2. No, and tell Copilot what to do differently (Esc to stop)\
    \x1b[18;1H\u{2502} \u{2191}/\u{2193} to navigate \u{b7} enter to select \u{b7} esc to cancel";

/// Its question, as Otaq tells it.
const QUESTION: &str = "Do you want to run this command?";

/// Draws `screen` in the stand-in's terminal and waits until it is drawn (a mark on its last row, the cursor put
/// back where `screen` left it).
async fn draw(w: &TestService, session: &str, screen: &str) {
    let mark = format!("DRAWN-{}", otaq_core::store::new_id());
    w.sessions
        .write(
            session,
            format!("{screen}\x1b7\x1b[30;1H{mark}\x1b[2K\x1b8").as_bytes(),
        )
        .unwrap();
    w.wait_for_output(session, &mark).await;
}

/// Copilot at work for a while (about twice the answer wait), drawing as it goes.
async fn works_on(w: &TestService, session: &str) {
    for step in 0..10 {
        draw(w, session, &working(&format!("Thinking {step}"))).await;
        tokio::time::sleep(STEP).await;
    }
}

/// Waits until no message waits for `session` (a typed one is taken off the queue after its Enter).
async fn nothing_waits(w: &TestService, session: &str) {
    let emptied = tokio::time::timeout(Duration::from_secs(10), async {
        while !w.deliveries.pending(session).await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(emptied.is_ok(), "still waiting");
}

/// Everything the session's terminal has shown.
fn shown(w: &TestService, session: &str) -> String {
    String::from_utf8_lossy(&w.sessions.attach(session).unwrap().scrollback).into_owned()
}

fn agent_of(ticket: &Ticket, session: &str) -> Caller {
    Caller::Agent {
        ticket: ticket.key.clone(),
        ticket_id: ticket.id.clone(),
        session: session.to_owned(),
    }
}

/// The release run's tech spec stage (Copilot 1.0.112): the user refused a command with "No, and tell Copilot what
/// to do differently" and feedback. Copilot goes on with the turn and sends nothing: it draws its work, then its next
/// permission prompt before any hook says so. No turn end is made up meanwhile; quiet at that prompt, the card shows
/// Needs you with its question; the stage's task skill waiting for the turn's end is never typed into it (its Enter
/// approved the command), and it is typed once the turn really ends at the input line.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_the_turn_goes_on_from_never_ends_it() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    needs_you(&w, &agent, Tool::Copilot).await;
    w.deliveries
        .queue_task_skill(&session, "/tuq:tuq-tech-spec")
        .await
        .unwrap();
    draw(&w, &session, PROMPT).await;
    key(&client, &agent, b"2").await;
    key(&client, &agent, b"use git stash instead\r").await;
    assert_eq!(card(&w).await.0, Status::Working);

    works_on(&w, &session).await;
    assert_eq!(card(&w).await.0, Status::Working, "at work");
    // Then its next prompt, and nothing more: no hook ever comes.
    draw(&w, &session, PROMPT).await;
    until(&w, "Needs you at its next prompt", (Status::NeedsYou, None)).await;
    assert!(
        !shown(&w, &session).contains("tuq-tech-spec"),
        "typed into the prompt"
    );
    assert_eq!(w.deliveries.pending(&session).await.unwrap().len(), 1);

    // The user approves; the turn ends at the input line: the skill is typed, once.
    key(&client, &agent, b"1").await;
    assert_eq!(card(&w).await.0, Status::Working);
    works_on(&w, &session).await;
    draw(&w, &session, &idle("Done")).await;
    event(&w, &agent, Tool::Copilot, quiet_end()).await;
    // What follows a hook's turn end in the service.
    w.deliveries.deliver_if_ready(&session).await.unwrap();
    w.wait_for_output(&session, "/tuq:tuq-tech-spec").await;
    assert_eq!(shown(&w, &session).matches("tuq-tech-spec").count(), 1);
    nothing_waits(&w, &session).await;
    w.stop().await;
}

/// The card says which question Otaq raised Needs you for: the prompt's own, read off the screen.
#[tokio::test(flavor = "multi_thread")]
async fn needs_you_at_an_unreported_prompt_names_its_question() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    needs_you(&w, &agent, Tool::Copilot).await;
    draw(&w, &session, PROMPT).await;
    key(&client, &agent, b"2").await;
    draw(&w, &session, PROMPT).await;
    until(&w, "Needs you", (Status::NeedsYou, None)).await;
    assert_eq!(w.signals.open_prompt(&session).as_deref(), Some(QUESTION));
    w.stop().await;
}

/// Esc at Copilot's prompt with the user's numbered message echoed above the input line (`❯ 1. … / 2. …`): an idle
/// screen, so the turn ends after the wait and the waiting skill is typed.
#[tokio::test(flavor = "multi_thread")]
async fn a_numbered_message_over_the_input_line_holds_nothing() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    needs_you(&w, &agent, Tool::Copilot).await;
    w.deliveries
        .queue_task_skill(&session, "/tuq:tuq-tech-spec")
        .await
        .unwrap();
    draw(&w, &session, PROMPT).await;
    key(&client, &agent, b"\x1b").await;
    let echo = "  \u{276f} 1. Fix the coupon field\r\n     2. Fix the gift card total\r\n\r\n \u{25cf} On it.";
    draw(&w, &session, &idle(echo)).await;
    assert!(!w.sessions.shows_dialog(&session));
    assert!(w.sessions.shows_input_line(&session));
    // The made-up turn end goes through the service as a hook's: the skill is typed after it.
    w.wait_for_output(&session, "/tuq:tuq-tech-spec").await;
    nothing_waits(&w, &session).await;
    w.stop().await;
}

/// A message waiting for an idle agent isn't typed while the tool's own prompt is on screen, whatever made the agent
/// idle: it waits, and goes once the prompt has left the screen and the input line is back.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_waits_for_the_tools_prompt_to_go() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    event(&w, &agent, Tool::Copilot, new_turn()).await;
    draw(&w, &session, PROMPT).await;
    event(&w, &agent, Tool::Copilot, quiet_end()).await;
    w.deliveries
        .queue_task_skill(&session, "/tuq:tuq-tech-spec")
        .await
        .unwrap();
    assert!(w.deliveries.waits_behind_dialog(&session));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !shown(&w, &session).contains("tuq-tech-spec"),
        "typed into the prompt"
    );
    assert_eq!(w.deliveries.pending(&session).await.unwrap().len(), 1);

    draw(&w, &session, &idle("Done")).await;
    w.wait_for_output(&session, "/tuq:tuq-tech-spec").await;
    nothing_waits(&w, &session).await;
    assert!(!w.deliveries.waits_behind_dialog(&session));
    w.stop().await;
}

/// The session ends while its message waits behind the tool's prompt: the look at its screen stops, and nothing is
/// typed anywhere.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_ends_behind_a_prompt_stops_the_wait() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    event(&w, &agent, Tool::Copilot, new_turn()).await;
    draw(&w, &session, PROMPT).await;
    event(&w, &agent, Tool::Copilot, quiet_end()).await;
    w.deliveries
        .queue_task_skill(&session, "/tuq:tuq-tech-spec")
        .await
        .unwrap();
    assert!(w.deliveries.waits_behind_dialog(&session));
    w.sessions.stop(&session).await.unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(5), async {
        while w.deliveries.waits_behind_dialog(&session) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(stopped.is_ok(), "still looking at an ended session");
    assert!(!shown(&w, &session).contains("tuq-tech-spec"));
    w.stop().await;
}

/// The tool draws its prompt while a waiting message's condition is asked (it awaits): the message isn't typed into
/// it, and goes once the prompt has gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_drawn_while_a_delivery_is_on_its_way_holds_it() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    event(&w, &agent, Tool::Copilot, new_turn()).await;
    event(&w, &agent, Tool::Copilot, quiet_end()).await;
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (sessions, id) = (w.sessions.clone(), session.clone());
    let still_wanted: otaq_core::session::deliveries::StillWanted =
        std::sync::Arc::new(move || {
            let (sessions, id, asked) = (sessions.clone(), id.clone(), asked.clone());
            Box::pin(async move {
                if !asked.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    sessions.write(&id, PROMPT.as_bytes()).unwrap();
                    while !sessions.shows_dialog(&id) {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
                true
            })
        });
    w.deliveries
        .queue_while(
            &session,
            otaq_core::session::deliveries::DeliveryKind::Skill,
            "/otaq:otaq-restack",
            still_wanted,
        )
        .await
        .unwrap();
    assert!(
        !shown(&w, &session).contains("otaq-restack"),
        "typed into the prompt"
    );
    assert!(w.deliveries.waits_behind_dialog(&session));
    draw(&w, &session, &idle("Done")).await;
    w.wait_for_output(&session, "/otaq:otaq-restack").await;
    nothing_waits(&w, &session).await;
    w.stop().await;
}

/// The user's clicks don't type over the tool's prompt either: Deliver now, an answer and "Clear it and send" come
/// back with its question, and nothing is typed or cleared.
#[tokio::test(flavor = "multi_thread")]
async fn clicks_dont_type_into_the_tools_prompt() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    // No hook told of this prompt: only the screen does.
    event(&w, &agent, Tool::Copilot, new_turn()).await;
    w.deliveries
        .queue_task_skill(&session, "/tuq:tuq-tech-spec")
        .await
        .unwrap();
    draw(&w, &session, PROMPT).await;
    let over_prompt = Delivery::NeedsConfirmation {
        ticket: Some(ticket.key.clone()),
        unclearable_by: None,
        prompt: Some(QUESTION.to_owned()),
    };
    assert_eq!(
        w.deliveries.deliver_now(&session).await.unwrap(),
        over_prompt
    );
    assert_eq!(
        w.deliveries
            .deliver_from_click(&session, "address the review")
            .await
            .unwrap(),
        over_prompt
    );
    assert_eq!(
        w.deliveries
            .clear_and_send(&session, Some("address the review"))
            .await
            .unwrap(),
        over_prompt
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let output = shown(&w, &session);
    assert!(!output.contains("address the review"), "{output}");
    assert!(!output.contains("tuq-tech-spec"), "{output}");
    assert!(!output.contains('\u{5}'), "never cleared: {output:?}");

    // Once it has gone, a click types at once.
    draw(&w, &session, &idle("Done")).await;
    assert_eq!(
        w.deliveries
            .deliver_from_click(&session, "address the review")
            .await
            .unwrap(),
        Delivery::Sent { count: 1 }
    );
    w.stop().await;
}

/// The release run's validate stage: the user refused the checker's command, and Copilot started its next turn at
/// once without a hook. While it works the check isn't taken as having ended; quiet at its next prompt, the checker
/// needs the user: never "Check gave no result".
#[tokio::test(flavor = "multi_thread")]
async fn a_checker_working_on_after_its_answer_isnt_stopped() {
    let (w, _) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let ticket = w.create("SHOP", "Coupon field").await;
    let key = ticket.key.to_string();
    let validator = copilot_screen(&w, &ticket, SessionKind::Validator).await;
    w.validating_with(&ticket, &validator).await;
    let caller = Caller::Validator {
        ticket: ticket.key.clone(),
        ticket_id: ticket.id.clone(),
        session: validator.clone(),
    };
    event(&w, &caller, Tool::Copilot, new_turn()).await;
    event(
        &w,
        &caller,
        Tool::Copilot,
        ToolEvent::NeedsYou {
            prompt: "Run command: npm test".into(),
            helper_agent: false,
        },
    )
    .await;
    // What the service makes of that hook for the check.
    w.validation
        .validator_signal(&ticket.id, &validator, &permission_prompt())
        .await
        .unwrap();
    assert_eq!(w.status(&key).await, Status::CheckerNeedsYou);
    draw(&w, &validator, PROMPT).await;
    key_in(&client, &validator, b"2").await;
    key_in(&client, &validator, b"run the tests with node instead\r").await;
    assert_eq!(w.status(&key).await, Status::Checking, "answered");
    works_on(&w, &validator).await;
    assert_eq!(w.status(&key).await, Status::Checking, "at work");
    draw(&w, &validator, PROMPT).await;
    let raised = tokio::time::timeout(Duration::from_secs(10), async {
        while w.status(&key).await == Status::Checking {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(raised.is_ok(), "never left Validating");
    assert_eq!(
        w.status(&key).await,
        Status::CheckerNeedsYou,
        "at its next prompt"
    );
    assert!(w.sessions.info(&validator).unwrap().is_running());
    w.stop().await;
}

/// Copilot's prompt with the pointer on "No, and tell Copilot…", now a text field: the cursor visible in it.
const FIELD: &str = "\x1b[?25l\x1b[2J\x1b[12;1H\u{2502} Run command: git checkout -- calc.js test.js\
    \x1b[14;1H\u{2502} Do you want to run this command?\
    \x1b[15;1H\u{2502}   1. Yes\
    \x1b[16;1H\u{2502} \u{276f} 2. use git stash\
    \x1b[18;1H\u{2502} \u{2191}/\u{2193} to navigate \u{b7} enter to select \u{b7} esc to cancel\
    \x1b[16;18H\x1b[?25h";

/// A prompt the tool told of (its hook: Needs you) holds a click even where the screen says nothing of it: the click
/// comes back with that prompt, nothing typed.
#[tokio::test(flavor = "multi_thread")]
async fn a_click_waits_for_a_prompt_the_tool_told_of() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    needs_you(&w, &agent, Tool::Copilot).await;
    assert!(!w.sessions.shows_dialog(&session));
    assert_eq!(
        w.deliveries
            .deliver_from_click(&session, "address the review")
            .await
            .unwrap(),
        Delivery::NeedsConfirmation {
            ticket: Some(ticket.key.clone()),
            unclearable_by: None,
            prompt: Some("Run command: curl https://example.com".to_owned()),
        }
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!shown(&w, &session).contains("address the review"));
    w.stop().await;
}

/// Deliver now finds the tool's dialog drawn only once it is on its way (a waiting message's condition awaited
/// meanwhile): nothing is typed, and the click hears so instead of "sent".
#[tokio::test(flavor = "multi_thread")]
async fn deliver_now_stopped_by_a_dialog_says_so() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    event(&w, &agent, Tool::Copilot, new_turn()).await;
    let (sessions, id) = (w.sessions.clone(), session.clone());
    let still_wanted: otaq_core::session::deliveries::StillWanted =
        std::sync::Arc::new(move || {
            let (sessions, id) = (sessions.clone(), id.clone());
            Box::pin(async move {
                sessions.write(&id, PROMPT.as_bytes()).unwrap();
                while !sessions.shows_dialog(&id) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                true
            })
        });
    w.deliveries
        .queue_while(
            &session,
            otaq_core::session::deliveries::DeliveryKind::Skill,
            "/otaq:otaq-restack",
            still_wanted,
        )
        .await
        .unwrap();
    assert_eq!(
        w.deliveries.deliver_now(&session).await.unwrap(),
        Delivery::NeedsConfirmation {
            ticket: Some(ticket.key.clone()),
            unclearable_by: None,
            prompt: Some(QUESTION.to_owned()),
        }
    );
    assert!(!shown(&w, &session).contains("otaq-restack"));
    assert_eq!(w.deliveries.pending(&session).await.unwrap().len(), 1);
    w.stop().await;
}

/// The user pauses while typing feedback into the prompt's field: they are answering, so the card stays Working
/// rather than flipping to Needs you; once the prompt shows without the field (the cursor hidden), it does.
#[tokio::test(flavor = "multi_thread")]
async fn feedback_being_typed_is_no_needs_you() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    needs_you(&w, &agent, Tool::Copilot).await;
    draw(&w, &session, PROMPT).await;
    key(&client, &agent, b"\x1b[B").await;
    draw(&w, &session, FIELD).await;
    assert!(w.sessions.in_dialog_field(&session));
    tokio::time::sleep(SCREEN_TIMING.answer_wait * 3).await;
    assert_eq!(card(&w).await.0, Status::Working, "typing feedback");
    draw(&w, &session, PROMPT).await;
    until(&w, "Needs you", (Status::NeedsYou, None)).await;
    w.stop().await;
}

/// Copilot idle in a terminal that has lost focus (`ESC[O`): its screen as before, then the frame it draws on
/// focus-out, its logo redrawn with the cursor hidden and left there
/// (`tests/fixtures/input-line/copilot-idle-unfocused.bin`).
fn unfocused(above: &str) -> String {
    format!(
        "{}\x1b[?25l\x1b[2;60H\u{2588} \u{2598}\u{259d} \u{2588}",
        idle(above)
    )
}

/// The release run's case (F-E2-2): the user clicked into an idle Copilot's terminal and out again. Its screen is no
/// dialog: Deliver now and an answer are typed, not held over "Choose one of the options in its terminal".
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_copilot_in_an_unfocused_terminal_takes_clicks() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    event(&w, &agent, Tool::Copilot, new_turn()).await;
    w.deliveries
        .queue_task_skill(&session, "/tuq:tuq-tech-spec")
        .await
        .unwrap();
    draw(&w, &session, &unfocused("Done")).await;
    assert!(!w.sessions.shows_dialog(&session));
    assert_eq!(w.sessions.dialog_prompt(&session), None);
    assert_eq!(
        w.deliveries.deliver_now(&session).await.unwrap(),
        Delivery::Sent { count: 1 }
    );
    w.wait_for_output(&session, "/tuq:tuq-tech-spec").await;
    draw(&w, &session, &unfocused("Done")).await;
    assert_eq!(
        w.deliveries
            .deliver_from_click(&session, "beta")
            .await
            .unwrap(),
        Delivery::Sent { count: 1 }
    );
    w.wait_for_output(&session, "beta").await;
    w.stop().await;
}

/// A message waiting for the turn's end reaches an idle Copilot whose terminal isn't focused: typed at once, with no
/// wait behind a dialog.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_reaches_an_idle_copilot_in_an_unfocused_terminal() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    event(&w, &agent, Tool::Copilot, new_turn()).await;
    draw(&w, &session, &unfocused("Done")).await;
    event(&w, &agent, Tool::Copilot, quiet_end()).await;
    w.deliveries
        .queue_task_skill(&session, "/tuq:tuq-tech-spec")
        .await
        .unwrap();
    assert!(!w.deliveries.waits_behind_dialog(&session));
    w.wait_for_output(&session, "/tuq:tuq-tech-spec").await;
    nothing_waits(&w, &session).await;
    w.stop().await;
}

/// Esc at Copilot's prompt, then the user leaves its terminal before the answer wait is over: no Needs you is made
/// up from the idle screen ("Choose one of the options in its terminal"). The turn end then waits for Copilot's own
/// signal or for focus to come back (with the cursor hidden its input line can't be read).
#[tokio::test(flavor = "multi_thread")]
async fn no_needs_you_when_the_user_leaves_copilots_terminal_after_answering() {
    let (w, ticket) = world().await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    needs_you(&w, &agent, Tool::Copilot).await;
    draw(&w, &session, PROMPT).await;
    key(&client, &agent, b"\x1b").await;
    draw(&w, &session, &unfocused("Cancelled")).await;
    tokio::time::sleep(SCREEN_TIMING.answer_wait * 3).await;
    assert_ne!(card(&w).await.0, Status::NeedsYou);
    assert_eq!(w.signals.open_prompt(&session), None);
    w.stop().await;
}

/// A dialog on screen with nothing waiting: a look (what a hook's turn end does) is no reason to keep looking. The
/// recheck stops after its first round instead of starting itself again every half second.
#[tokio::test(flavor = "multi_thread")]
async fn a_dialog_with_nothing_waiting_isnt_looked_at_again_and_again() {
    let (w, ticket) = world().await;
    let session = copilot_screen(&w, &ticket, SessionKind::Agent).await;
    let agent = agent_of(&ticket, &session);
    event(&w, &agent, Tool::Copilot, new_turn()).await;
    draw(&w, &session, PROMPT).await;
    event(&w, &agent, Tool::Copilot, quiet_end()).await;
    assert!(w.deliveries.pending(&session).await.unwrap().is_empty());
    w.deliveries.deliver_if_ready(&session).await.unwrap();
    // The recheck is every 500 ms: a few rounds' time later it has stopped, and stays stopped.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    for _ in 0..10 {
        assert!(!w.deliveries.waits_behind_dialog(&session), "still looking");
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    // Something queued later still waits behind the dialog, and goes once it has left.
    w.deliveries
        .queue_task_skill(&session, "/tuq:tuq-tech-spec")
        .await
        .unwrap();
    assert!(w.deliveries.waits_behind_dialog(&session));
    draw(&w, &session, &idle("Done")).await;
    w.wait_for_output(&session, "/tuq:tuq-tech-spec").await;
    nothing_waits(&w, &session).await;
    w.stop().await;
}
