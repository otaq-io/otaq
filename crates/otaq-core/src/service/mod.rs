//! The background service, `otaq daemon` (d0022): owns the store, and later every PTY and process, the
//! scheduler and git. App and CLI talk to it over a Unix domain socket in the data folder (a named pipe on
//! Windows; PLT-01, PLT-02, [`crate::ipc`]) using [`crate::protocol`].
//!
//! Keep this small and boring (SVC-07, d0027): it is the component whose crash interrupts every agent. It never
//! restarts itself and nothing installs it as a login item (d0055); the app or `otaq daemon start` starts it.
//!
//! Life cycle: [`Service::bind`] takes the lock file (one service per data folder), replaces a stale socket left
//! by a crash, opens the store and listens. [`Service::serve`] answers requests until a [`Stopper`] fires (a
//! `service.stop` request or a signal), then removes the socket, closes the store and removes the lock file.

pub mod access;
mod agent_requests;
mod agents_requests;
mod board_requests;
mod connection;
mod events;
mod helper_requests;
pub mod lock;
mod permissions;
mod session_requests;
mod terminal_requests;
pub mod testing;

use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::agent_tools::claude::trust::ClaudeConfig;
use crate::agent_tools::claude::{ClaudeCode, ClaudeContext};
use crate::agent_tools::connected::ConnectedTools;
use crate::agent_tools::{Adapters, Tool, ToolContext, ToolEvent};
use crate::attention::NeedsYouQueue;
use crate::attention::notify::{NoNotifier, Notifier, Opener};
use crate::board::Board;
use crate::caller::Caller;
use crate::data_dir::DataDir;
use crate::ipc::{self, UserId};
use crate::ports::PortPool;
use crate::protocol::{self, PROTOCOL_VERSION, ServiceStatus};
use crate::recovery::cleanup::Cleanup;
use crate::recovery::{self, Recovery};
use crate::review::Review;
use crate::scheduler::{self, Scheduler};
use crate::session::Sessions;
use crate::session::deliveries::Deliveries;
use crate::signals::watch::{Watched, Watcher};
use crate::signals::{Signal, Signals};
use crate::start::Starter;
use crate::store::{Store, StoreError, now_ms};
use crate::terminals::TerminalEnv;
use crate::terminals::run::Runs;
use crate::terminals::shell::Shells;
use crate::terminals::suggest::Suggester;
use crate::terminals::tool::ToolTerminals;
use crate::tools::CheckEnv;
use crate::usage::limit::PlanLimit;
use crate::usage::{self, Usage};
use access::{OsPeerCredentials, PeerCredentials};
pub use events::EventBus;
use lock::{LockError, ServiceLock};
pub use permissions::AgentActivity;

/// How long a stopping service waits for connections to send what they have queued.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct ServiceConfig {
    pub data: DataDir,
    /// Reported in `service.status`; the app compares it with its own (d0022). Tests override it.
    pub build_id: String,
    /// Only connections from this user are served (SVC-02). Defaults to the current user.
    pub owner: UserId,
    pub peer_credentials: Arc<dyn PeerCredentials>,
    /// Events kept for subscribers that are behind; a subscriber further behind is disconnected.
    pub event_capacity: usize,
    /// Messages queued for one client; a subscriber whose queue is full is disconnected.
    pub client_queue: usize,
    /// Where `tools.check` and the agent tools' detect look (PATH, Claude Code settings). Its PATH is empty by
    /// default (and in tests, which put stand-in programs on a test PATH), so no test runs a real tool's
    /// `--version`; the daemon uses its own PATH ([`ServiceConfig::for_daemon`]).
    pub tools: CheckEnv,
    /// How agents are launched. `None` (the default, and in tests) makes the start sequence stop at its launch
    /// step, so no test ever starts a real agent tool; the daemon sets it ([`ServiceConfig::for_daemon`]).
    pub launch: Option<crate::agent_tools::LaunchContext>,
    /// The scheduler's slow tick (SCH-01).
    pub scheduler_tick: Duration,
    /// Posts OS notifications (ATT-11). Posts nothing by default (and in tests); the daemon sets the platform's.
    pub notifier: Arc<dyn Notifier>,
    /// The app a click on a notification starts when no app is connected (T-0159). `None` (the default, and in
    /// tests) starts nothing; the daemon sets the app next to its binary.
    pub app: Option<std::path::PathBuf>,
    /// The time the notifications' quiet period counts in (d0090): the system's; tests move a fake one.
    pub clock: Arc<dyn crate::attention::notify::pace::Clock>,
    /// The token usage reader's slow tick (USG-01). It reads Claude Code's folder from [`Self::tools`].
    pub usage_tick: Duration,
    /// What Run, Shell and the Project terminal start with (the `otaq` folder, PATH, the user's shell).
    pub terminals: TerminalEnv,
    /// Whether the data folder's disk can clone (WRM-01): probed once, at service start. Tests force an answer
    /// ([`crate::warm::clone::CloneProbe::forced`]).
    pub clone_probe: Arc<crate::warm::clone::CloneProbe>,
    /// Whether the data folder's disk records reads (OTAQ-5, [`crate::warm::usage`]): probed once, at service start,
    /// next to the clone probe. Where it doesn't, warm builds are handed on whole. Tests force an answer
    /// ([`crate::warm::usage::ReadProbe::forced`]).
    pub read_probe: Arc<crate::warm::usage::ReadProbe>,
    /// Claude Code's config file, where the service records the folder trust of added projects (PRJ-06, d0085).
    /// Agents get the service's environment, so it is the service's file. `None` (the default, and in tests unless
    /// they pass a temporary one) records nothing; the daemon locates the real one ([`ServiceConfig::for_daemon`]).
    pub claude: Option<ClaudeConfig>,
    /// Whether the service reads the agent tools' model lists (AGT-02): at start, on `agents.models_refresh` /
    /// `agents.models_retry` and once a day, with the models.dev catalog behind their families. Off by default (and
    /// in tests: no test starts a tool for its list or reads models.dev); the daemon turns it on.
    pub read_model_lists: bool,
    /// The user's home folder, under which Codex, Copilot and OpenCode keep their own config (their adapters'
    /// [`crate::agent_tools::ToolContext`]). `None` (the default, and in tests) reads and writes none of those
    /// tools' files; the daemon sets it.
    pub tool_home: Option<std::path::PathBuf>,
    /// Whether the data folder isn't the default one in [`Self::tool_home`] ([`DataDir::is_default`]): a second
    /// Otaq, such as a dev build with its own `OTAQ_HOME`, which leaves a tool home shared machine-wide alone unless
    /// told ([`crate::agent_tools::ToolContext::own_data`]: Codex's `~/.codex` without `CODEX_HOME`). Off by default
    /// (and in tests, whose tool homes are temporary, unless a test turns it on); the daemon works it out.
    pub own_data_folder: bool,
    /// Whether the check before every launch asks the agent tools' detected states (SCH-04 `[M23]`, d0086). Off by
    /// default (and in tests, whose empty tools PATH finds no tool): every tool counts as available, as the tests'
    /// stand-in agents run as them, and a failed launch rechecks nothing; the daemon turns it on. Limits and model
    /// lists are checked either way.
    pub check_tool_states: bool,
    /// Whether agents and terminals get this build's runtime copy of `otaq` and the plugin (UPD-02, d0140,
    /// [`crate::runtime`]), made at start if it isn't there, with the other builds' folders cleaned. Off by default
    /// (and in tests, unless a test turns it on), so [`Self::launch`] and [`Self::terminals`] are used as they are;
    /// the daemon turns it on.
    pub runtime_copy: bool,
    /// What installs tuq on a tool when a stage needs a `tuq:` skill its tuq doesn't have ([`crate::tuq`], decision
    /// 103). `None` (the default, and in tests unless they pass a stand-in) installs nothing; the daemon runs tuq's
    /// published installer.
    pub tuq_installer: Option<crate::tuq::Installer>,
}

impl ServiceConfig {
    pub fn new(data: DataDir) -> Self {
        Self {
            data,
            build_id: protocol::build_id().to_owned(),
            owner: access::current_user(),
            peer_credentials: Arc::new(OsPeerCredentials),
            event_capacity: 1024,
            client_queue: 256,
            tools: CheckEnv {
                path: std::ffi::OsString::new(),
                ..CheckEnv::from_process()
            },
            launch: None,
            scheduler_tick: scheduler::DEFAULT_TICK,
            notifier: Arc::new(NoNotifier),
            app: None,
            clock: Arc::new(crate::attention::notify::pace::SystemClock),
            usage_tick: usage::DEFAULT_TICK,
            terminals: TerminalEnv::from_process(),
            clone_probe: Arc::new(crate::warm::clone::CloneProbe::new()),
            read_probe: Arc::new(crate::warm::usage::ReadProbe::new()),
            claude: None,
            read_model_lists: false,
            tool_home: None,
            own_data_folder: false,
            check_tool_states: false,
            runtime_copy: false,
            tuq_installer: None,
        }
    }

    /// The configuration of `otaq daemon run`: launches the real agent tools with the plugin found next to
    /// the binary (or the repository's in a dev build), through this build's runtime copy. `installed` is the
    /// installed app's folder when the service runs from the runtime copy (Windows and Linux), where a notification's
    /// click finds the app; else the app is looked for next to the binary.
    pub fn for_daemon(data: DataDir, installed: Option<std::path::PathBuf>) -> Self {
        let launch = crate::agent_tools::LaunchContext::from_process();
        if launch.is_none() {
            tracing::warn!("the Claude Code plugin folder wasn't found; agents can't start");
        }
        // Located once, here: the only place the service reads Claude Code's config location (PRJ-06).
        let claude = ClaudeConfig::for_service();
        let tool_home = std::env::home_dir();
        let own_data_folder = tool_home
            .as_deref()
            .is_some_and(|home| !data.is_default(home));
        Self {
            launch,
            notifier: crate::attention::notify::platform_notifier(),
            app: installed
                .or_else(|| Some(std::env::current_exe().ok()?.parent()?.to_path_buf()))
                .map(|dir| dir.join(crate::naming::app_binary_name()))
                .filter(|app| app.is_file()),
            claude,
            tools: CheckEnv::from_process(),
            read_model_lists: true,
            tool_home,
            own_data_folder,
            check_tool_states: true,
            runtime_copy: true,
            tuq_installer: Some(crate::tuq::Installer::Published),
            ..Self::new(data)
        }
    }
}

/// A service that holds the lock and listens on the socket, ready to [`serve`](Service::serve).
pub struct Service {
    listener: ipc::Listener,
    shared: Arc<Shared>,
    lock: ServiceLock,
}

/// State every connection can read.
struct Shared {
    config: ServiceConfig,
    store: Store,
    board: Board,
    sessions: Sessions,
    deliveries: Deliveries,
    starter: Starter,
    scheduler: Scheduler,
    review: Review,
    signals: Signals,
    recovery: Recovery,
    needs_you: NeedsYouQueue,
    /// What macOS allows Otaq's notifications, the ask and the blocked banner (ATT-13, ATT-14).
    notifications: crate::attention::os_permission::OsPermission,
    cleanup: Cleanup,
    /// `otaq uninstall`'s scan (d0134).
    uninstall: crate::uninstall::Uninstall,
    usage: Usage,
    plan_limit: PlanLimit,
    runs: Runs,
    suggester: Suggester,
    shells: Shells,
    tool_terminals: ToolTerminals,
    prs: crate::pr::service::Prs,
    messages: crate::messages::Messages,
    validation: crate::validation::Validation,
    /// The agents in charge's helpers (d0133).
    helpers: crate::helpers::Helpers,
    project_agents: crate::project_agents::ProjectAgents,
    /// Pause and Resume per project (d0112).
    pause: crate::agents::pause::Pause,
    warm: crate::warm::store::WarmBuilds,
    /// Every agent tool's adapter, built once.
    adapters: Adapters,
    /// The copies of the tools' model lists (AGT-02).
    models: crate::agent_tools::models::ModelLists,
    /// The check before every launch (T-0357).
    gate: crate::agents::gate::LaunchGate,
    /// Each agent tool's state on Settings → Agent tools (ADP-10, d0086).
    connected: ConnectedTools,
    ticket_env: crate::ticket_env::TicketEnv,
    /// This run, in `service_runs`; a clean stop records its end.
    run: recovery::Run,
    started_at: i64,
    /// An app opened the after-restart dialog for this start (`service.summary_shown`, REC-06).
    summary_shown: AtomicBool,
    started: Instant,
    stop: Arc<watch::Sender<bool>>,
    events: EventBus,
    /// Counts the clients subscribed to events, for notification clicks.
    opener: Opener,
}

impl Shared {
    /// What follows the signals of `caller`'s hook (or watched file) from `tool`: a Project agent's own effects,
    /// then [`Self::after_signal`].
    async fn after_signals(&self, caller: &Caller, tool: Tool, signals: &[Signal]) {
        for signal in signals {
            if let Some((agent, _)) = caller.project_agent()
                && let Err(e) = self.project_agents.hook(agent, signal).await
            {
                tracing::warn!(agent, error = %e, "can't apply the Project agent's hook");
            }
            self.sign_in_after(tool, signal);
            self.after_signal(caller, tool, signal);
        }
        // A helper's prompt and its Idle (d0133 audit 3).
        if let Err(e) = self.helpers.after_signals(caller, signals).await {
            tracing::warn!(error = %e, "can't apply the helper's hook");
        }
    }

    /// A stop of `tool`'s, whoever's agent it came from, because its sign-in ran out or is missing ("Login expired")
    /// has the tool read signed out at once, so Sign in… is offered straight away rather than after a check of the
    /// tools. The next check (after Sign in…'s terminal, Re-check, a failed launch) takes the tool's own answer.
    fn sign_in_after(&self, tool: Tool, signal: &Signal) {
        let Signal::Failed { error, message } = signal else {
            return;
        };
        let text = crate::signals::tool_error_text(error, message.as_deref());
        if crate::signals::tool_error(&text)
            .is_some_and(|stop| crate::signals::ToolStop::of(stop).needs_sign_in())
        {
            tracing::info!(%tool, "the tool stopped on its sign-in: signed out");
            self.connected.signed_out(tool);
        }
    }

    /// The watcher of the agents' own files (ADP-07): a read's limit windows are recorded as `tool`'s, its other
    /// events are applied like a hook's.
    fn watcher(shared: &Arc<Self>) -> Watcher {
        let weak = Arc::downgrade(shared);
        Watcher::new(
            shared.sessions.clone(),
            shared.adapters.clone(),
            shared.connected.clone(),
            Arc::new(move |watched: Watched| {
                let weak = weak.clone();
                Box::pin(async move {
                    if let Some(shared) = weak.upgrade() {
                        shared.watched(watched).await;
                    }
                })
            }),
        )
    }

    /// What applies a permission prompt its session's screen now shows ([`crate::signals::asks`]): to the session's
    /// kind as its hook's would be.
    fn on_shown(shared: &Arc<Self>) -> crate::signals::asks::OnShown {
        let weak = Arc::downgrade(shared);
        Arc::new(move |caller: Caller, tool: Tool, signal: Signal| {
            let weak = weak.clone();
            Box::pin(async move {
                if let Some(shared) = weak.upgrade() {
                    match shared.signals.prompt_shown(&caller, signal).await {
                        Ok(signal) => shared.after_signals(&caller, tool, &[signal]).await,
                        Err(e) => tracing::warn!(error = %e, "can't apply the prompt drawn"),
                    }
                }
            })
        })
    }

    async fn watched(&self, watched: Watched) {
        let Watched {
            caller,
            tool,
            events,
        } = watched;
        let (windows, events): (Vec<ToolEvent>, Vec<ToolEvent>) = events
            .into_iter()
            .partition(|e| matches!(e, ToolEvent::LimitWindows { .. }));
        for report in windows {
            if let ToolEvent::LimitWindows { windows } = report
                && let Err(e) = self
                    .plan_limit
                    .record_windows(tool, &windows, now_ms())
                    .await
            {
                tracing::warn!(%tool, error = %e, "can't record the limit windows");
            }
        }
        if events.is_empty() {
            return;
        }
        self.signals.tool_reported(&caller, &events);
        match self.signals.apply_events(&caller, tool, &events).await {
            Ok(signals) => self.after_signals(&caller, tool, &signals).await,
            Err(e) => tracing::warn!(%tool, error = %e, "can't apply the watched file's events"),
        }
    }

    /// What follows a hook signal of `tool`'s: a turn that ended makes the agent idle, so waiting messages may go
    /// now (SES-06); a limit is recorded as `tool`'s.
    fn after_signal(&self, caller: &Caller, tool: Tool, signal: &Signal) {
        // A Project agent's turn ended: what waits for it (answers, "continue") may go now; the plan limit is
        // recorded as for agents (d0068).
        if let Some((_, session)) = caller.project_agent() {
            if let Signal::LimitReached { hit, resets_at } = signal {
                let plan_limit = self.plan_limit.clone();
                let (hit, resets_at) = (hit.clone(), *resets_at);
                tokio::spawn(async move {
                    if let Err(e) = plan_limit
                        .record_hit_reset(tool, &hit, resets_at, now_ms())
                        .await
                    {
                        tracing::warn!(error = %e, "can't record the plan limit");
                    }
                });
            } else if signal.ends_turn() {
                let deliveries = self.deliveries.clone();
                let session = session.to_owned();
                tokio::spawn(async move {
                    if let Err(e) = deliveries.deliver_if_ready(&session).await {
                        tracing::warn!(session, error = %e, "delivery failed");
                    }
                });
            }
            return;
        }
        // A helper's turn ended: a note waiting for it may go now. Its limit is recorded as the tool's; it never stops
        // the ticket (the agent in charge is the ticket's agent, d0133). Its prompt and idle follow in
        // `after_signals`.
        if let Caller::Helper { session, .. } = caller {
            if let Signal::LimitReached { hit, resets_at } = signal {
                let plan_limit = self.plan_limit.clone();
                let (hit, resets_at) = (hit.clone(), *resets_at);
                tokio::spawn(async move {
                    if let Err(e) = plan_limit
                        .record_hit_reset(tool, &hit, resets_at, now_ms())
                        .await
                    {
                        tracing::warn!(error = %e, "can't record the plan limit");
                    }
                });
            } else if signal.ends_turn() {
                let deliveries = self.deliveries.clone();
                let session = session.clone();
                tokio::spawn(async move {
                    if let Err(e) = deliveries.deliver_if_ready(&session).await {
                        tracing::warn!(session, error = %e, "delivery failed");
                    }
                });
            }
            return;
        }
        // A validator's hooks are its validation's (§11.4 M12 rows); the usage limit is the plan's as for agents.
        if let Caller::Validator {
            session, ticket_id, ..
        } = caller
        {
            let validation = self.validation.clone();
            let plan_limit = self.plan_limit.clone();
            let deliveries = self.deliveries.clone();
            let (session, ticket_id, signal) = (session.clone(), ticket_id.clone(), signal.clone());
            tokio::spawn(async move {
                if let Err(e) = validation
                    .validator_signal(&ticket_id, &session, &signal)
                    .await
                {
                    tracing::warn!(session, error = %e, "can't apply the validator's hook");
                }
                // Then its check's task skill, if one waits (decision 113). The order matters: typed first, the
                // same turn end would read as a check that ended with no result. A checker with nothing waiting (Otaq's
                // own `validate`) is left as it was.
                if signal.ends_turn()
                    && deliveries
                        .pending(&session)
                        .await
                        .is_ok_and(|p| !p.is_empty())
                    && let Err(e) = deliveries.deliver_if_ready(&session).await
                {
                    tracing::warn!(session, error = %e, "delivery failed");
                }
                if let Signal::LimitReached { hit, resets_at } = &signal {
                    // A check agent held while its round's others run on doesn't stop the ticket (d0130 row 17):
                    // the limit is recorded, the ticket isn't marked as one it stopped.
                    let waits = plan_limit
                        .board()
                        .ticket_by_id(&ticket_id)
                        .await
                        .is_ok_and(|t| t.status == crate::domain::Status::WaitingForLimitReset);
                    let recorded = if waits {
                        plan_limit
                            .hit(tool, hit, *resets_at, &ticket_id, now_ms())
                            .await
                    } else {
                        plan_limit
                            .record_hit_reset(tool, hit, *resets_at, now_ms())
                            .await
                    };
                    if let Err(e) = recorded {
                        tracing::warn!(error = %e, "can't record the plan limit");
                    }
                }
            });
            return;
        }
        let Caller::Agent {
            session, ticket_id, ..
        } = caller
        else {
            return;
        };
        // An answer session that ends its turn without the answer is ended, and its question goes to Needs you.
        if self
            .sessions
            .info(session)
            .is_ok_and(|info| info.kind == crate::session::SessionKind::Answer)
            && self.messages.answer_turn_ended(session, signal)
        {
            let (messages, session) = (self.messages.clone(), session.clone());
            tokio::spawn(async move {
                if let Err(e) = messages.end_unanswered_turn(&session).await {
                    tracing::warn!(session, error = %e, "can't end the answer session");
                }
            });
        }
        // The plan limit (USG-03): it becomes active once, for every agent it stops. Waiting messages stay
        // queued: typing them now would only hit the limit again.
        if let Signal::LimitReached { hit, resets_at } = signal {
            let plan_limit = self.plan_limit.clone();
            let (hit, resets_at, ticket_id) = (hit.clone(), *resets_at, ticket_id.clone());
            tokio::spawn(async move {
                if let Err(e) = plan_limit
                    .hit(tool, &hit, resets_at, &ticket_id, now_ms())
                    .await
                {
                    tracing::warn!(error = %e, "can't record the plan limit");
                }
            });
            return;
        }
        // While its ticket validates, a turn of the agent may change the code (VAL-08).
        if matches!(signal, Signal::Working { .. }) {
            let validation = self.validation.clone();
            let ticket_id = ticket_id.clone();
            tokio::spawn(async move { validation.agent_working(&ticket_id).await });
        }
        if signal.ends_turn() {
            let deliveries = self.deliveries.clone();
            let validation = self.validation.clone();
            let review = self.review.clone();
            let prs = self.prs.clone();
            // A turn that really ended, with no prompt open: a delivery session's work may be done (tuq 010).
            let done = matches!(signal, Signal::TurnEnded | Signal::Idle { .. })
                && self.signals.open_prompt(session).is_none();
            let (session, ticket_id) = (session.clone(), ticket_id.clone());
            tokio::spawn(async move {
                if let Err(e) = validation.agent_turn_ended(&ticket_id).await {
                    tracing::warn!(session, error = %e, "can't check the code under validation");
                }
                // After `otaq stage done` from this session: the Done cleanup ends it now (AGM-10).
                if let Err(e) = review.after_agent_turn(&ticket_id).await {
                    tracing::warn!(session, error = %e, "can't clean up after stage done");
                }
                match deliveries.deliver_if_ready(&session).await {
                    // Nothing typed: a delivery session that wrote its message stops.
                    Ok(0) if done => {
                        if let Err(e) = prs.delivery_turn_ended(&session).await {
                            tracing::warn!(session, error = %e, "can't end the delivery session");
                        }
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(session, error = %e, "delivery failed"),
                }
            });
        }
    }

    async fn status(&self) -> ServiceStatus {
        let report = self.recovery.startup_report();
        let counts = self
            .store
            .agent_counts(self.board.session_prompts())
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "can't count agents");
                Default::default()
            });
        ServiceStatus {
            pid: std::process::id(),
            build_id: self.config.build_id.clone(),
            protocol_version: PROTOCOL_VERSION,
            started_at: self.started_at,
            uptime_secs: self.started.elapsed().as_secs(),
            agents_working: counts.working,
            agents_waiting: counts.waiting,
            unclean_start: report.unclean,
            // A paused project's tickets wait for its Resume, not the reboot summary (PAU-07).
            interrupted_at_start: u32::try_from(
                report
                    .interrupted
                    .iter()
                    .filter(|k| !report.paused.contains(&k.project.to_string()))
                    .count(),
            )
            .unwrap_or(u32::MAX),
            summary_shown: Some(self.summary_shown.load(Ordering::Relaxed)),
            paused: self.pause.paused().await.unwrap_or_else(|e| {
                tracing::warn!(error = %e, "can't read the paused projects");
                Vec::new()
            }),
            stopped_to_quit: crate::agents::pause::stop_record(&self.store)
                .await
                .unwrap_or_else(|e| {
                    tracing::warn!(error = %e, "can't read the last stop");
                    None
                }),
        }
    }
}

/// Points agents and terminals at this build's runtime copy (UPD-02, d0140) when [`ServiceConfig::runtime_copy`]
/// is on: their PATH's first entry, the plugin folder every tool gets and Claude Code's status line. The fixed
/// plugin folder (Codex's) is refreshed whenever the service has a plugin folder (gap review R4), so its marketplace path
/// never changes. Without a copy (it couldn't be made, logged) the installed folders are used.
async fn use_runtime_copy(mut config: ServiceConfig) -> ServiceConfig {
    let Some(launch) = config.launch.clone() else {
        return config;
    };
    let (data, build, copy) = (
        config.data.clone(),
        config.build_id.clone(),
        config.runtime_copy,
    );
    let prepared = tokio::task::spawn_blocking(move || {
        let folder = copy
            .then(|| crate::runtime::prepare(&data, &build, &launch.bin_dir, &launch.plugin_dir))
            .flatten();
        let plugin = folder
            .as_ref()
            .map_or(launch.plugin_dir, crate::runtime::RuntimeFolder::plugin_dir);
        crate::agent_tools::refresh_fixed_plugins(&data, &plugin);
        folder
    })
    .await
    .ok()
    .flatten();
    if let Some(folder) = prepared {
        tracing::info!(folder = %folder.dir.display(), "agents and terminals use the runtime copy");
        if let Some(launch) = config.launch.as_mut() {
            launch.plugin_dir = folder.plugin_dir();
            launch.bin_dir = folder.dir.clone();
        }
        config.terminals.bin_dir = Some(folder.dir);
    }
    config
}

/// Sets the default model for new agents to the first connected tool's when none is set (AGM-02), in the
/// background, when onboarding adds a project (every check of the tools does the same, [`ConnectedTools`]).
fn spawn_default_model(connected: &ConnectedTools, store: &Store) {
    let tools = connected.connected();
    let store = store.clone();
    tokio::spawn(async move {
        if let Err(e) = crate::agents::shipped::ensure_default_model(&store, &tools).await {
            tracing::warn!(error = %e, "can't set the default model for new agents");
        }
    });
}

/// Asks a running service to shut down. Cheap to clone.
#[derive(Clone)]
pub struct Stopper(Arc<watch::Sender<bool>>);

impl Stopper {
    pub fn stop(&self) {
        self.0.send_replace(true);
    }
}

impl Service {
    /// Takes the lock, replaces a stale socket, opens the store and starts listening.
    pub async fn bind(config: ServiceConfig) -> Result<Self, ServiceError> {
        DataDir::ensure_dir(config.data.root()).map_err(ServiceError::Io)?;
        // The socket's folder: user-only even if it existed with looser permissions.
        access::restrict(config.data.root(), 0o700).map_err(ServiceError::Io)?;
        let lock = ServiceLock::acquire(&config.data.service_lock_path()).map_err(|e| match e {
            LockError::Held { pid } => ServiceError::AlreadyRunning { pid },
            LockError::Io(e) => ServiceError::Io(e),
        })?;
        // After the lock: no other service of this data folder runs while the runtime folders are cleaned.
        let config = use_runtime_copy(config).await;
        // Before the first session, so the log says at start which ConPTY sessions run in (d0117 point 4).
        if cfg!(windows) {
            crate::session::conpty::preload();
        }
        let data = &config.data;

        let socket = data.socket_path();

        let store = Store::open_in(data).await.map_err(ServiceError::Store)?;
        let run = recovery::Run::begin(&store, &config.build_id)
            .await
            .map_err(ServiceError::Store)?;
        // Sessions of a service that is gone ended with it; the reconcile below decides what that means for
        // their tickets (REC-01).
        let leftovers = Sessions::end_leftovers(&store)
            .await
            .map_err(ServiceError::Store)?;
        if leftovers > 0 {
            tracing::warn!(
                leftovers,
                "sessions of the previous service recorded as ended"
            );
        }
        let board = Board::with_path_git(store.clone(), data.clone());
        let tool_context = ToolContext {
            launch: config.launch.clone(),
            path: config.tools.path.clone(),
            home: config.tool_home.clone(),
            data: config.data.clone(),
            own_data: config.own_data_folder,
        };
        // The skills the user already has are read from the same home as the adapters' (T3), each tool's variables
        // from the environment its sessions get.
        board.set_skill_home(tool_context.home.clone());
        // tuq is installed where the tools are found (decision 103).
        board.tuq().set_installer(config.tuq_installer.clone());
        board.tuq().set_path(config.tools.path.clone());
        let adapters = Adapters::new(
            ClaudeCode::new(ClaudeContext {
                launch: config.launch.clone(),
                check: config.tools.clone(),
                data: config.data.clone(),
                trust: config.claude.clone(),
            }),
            tool_context,
        );
        // The tools' states start unchecked, with the user's Hidden tools (d0086); checked once the service is built.
        let connected = ConnectedTools::load(&store)
            .await
            .map_err(ServiceError::Store)?;
        board.trust().set_adapters(adapters.clone());
        // Otaq keeps no skills (T6): the folders an older Otaq kept them in go, with no notice. Once gone, a later
        // start finds nothing to delete.
        let old_skills = data.old_skill_dirs();
        tokio::task::spawn_blocking(move || {
            for dir in old_skills.iter().filter(|d| d.exists()) {
                match std::fs::remove_dir_all(dir) {
                    Ok(()) => tracing::info!(dir = %dir.display(), "an old skill folder removed"),
                    Err(e) => tracing::warn!(dir = %dir.display(), error = %e, "can't remove an old skill folder"),
                }
            }
        })
        .await
        .expect("skill folder removal panicked");
        // Starts cut short by the previous service stopping are shown, never re-run silently (SES-02).
        match Starter::interrupt_cut_short(&board).await {
            Ok(0) => {}
            Ok(cut) => tracing::warn!(
                cut,
                "starts cut short by the previous service: Start failed"
            ),
            Err(e) => tracing::warn!(error = %e, "can't check for starts cut short"),
        }
        // We hold the lock, so a socket file already there was left by a service that crashed: replaced.
        let listener = ipc::Listener::bind(&socket).map_err(ServiceError::Io)?;
        let (stop, _) = watch::channel(false);
        let events = EventBus::new(config.event_capacity);
        let sessions = Sessions::with_focus(store.clone(), events.clone(), board.focus().clone());
        // Every agent session records the tuq its tool has (tuq decision 102).
        {
            let board = board.clone();
            sessions.set_tuq_version_provider(Arc::new(move |project_id, tool| {
                let board = board.clone();
                Box::pin(async move { board.tuq_version(&project_id, tool).await })
            }));
        }
        // Every session gets its project's variables, read at each spawn (ENV-02).
        {
            let board = board.clone();
            sessions.set_env_provider(Arc::new(move |project_id| {
                let board = board.clone();
                Box::pin(async move {
                    board.project_env(&project_id).await.unwrap_or_else(|e| {
                        tracing::warn!(project = %project_id, error = %e, "can't read the project's variables");
                        Vec::new()
                    })
                })
            }));
        }
        // Every ticket session gets the ticket's resource variables, read at each spawn (d0087).
        {
            let board = board.clone();
            let data = config.data.clone();
            sessions.set_ticket_env_provider(Arc::new(move |ticket_id| {
                let board = board.clone();
                let data = data.clone();
                Box::pin(async move {
                    crate::ticket_env::resources::session_vars(&board, &data, &ticket_id).await
                })
            }));
        }
        // Every session is told the theme in use when it starts (d0117 point 4).
        {
            let board = board.clone();
            sessions.set_theme_provider(Arc::new(move || {
                let board = board.clone();
                Box::pin(async move { board.theme_in_use().await })
            }));
        }
        // Warm builds (d0082): stocks of the layout before tuq 138 move to their project's folder, what a crash left
        // half-done goes, then the disk is probed once.
        crate::warm::store::carry_over_old_stocks(data, &board).await;
        let trash = recovery::remove_interrupted_warm_work(data).await;
        let warm = crate::warm::store::WarmBuilds::with_probes(
            config.data.clone(),
            config.clone_probe.clone(),
            config.read_probe.clone(),
            board.clone(),
            events.clone(),
        );
        // The trash a crash left is emptied in the background: start doesn't wait for it.
        for repo in &trash {
            warm.empty_trash_later(repo);
        }
        {
            let warm = warm.clone();
            // One after the other: both probes use `warm/.probe`.
            let (support, reads) = tokio::task::spawn_blocking(move || {
                (warm.support().clone(), warm.reads_recorded())
            })
            .await
            .map_err(|e| ServiceError::Io(io::Error::other(e)))?;
            tracing::info!(
                available = support.available,
                file_system = %support.file_system,
                volume = %support.volume,
                reads_recorded = reads,
                "copy-on-write cloning for warm builds"
            );
        }
        let ports = PortPool::new(store.clone());
        // The copies read earlier; `serve` reads every list again at once, then daily. A debug build may leave one
        // model out of every read, for the hand checks (T-0357).
        #[cfg(debug_assertions)]
        let dropped = crate::agent_tools::models::dev_drop_model(
            std::env::var(crate::agent_tools::models::dev_drop_model_var())
                .ok()
                .as_deref(),
        );
        #[cfg(not(debug_assertions))]
        let dropped = None;
        let models = crate::agent_tools::models::ModelLists::load(
            store.clone(),
            adapters.clone(),
            config.read_model_lists,
            crate::agent_tools::catalog::Catalogs::load(&config.data),
        )
        .await
        .drop_model(dropped);
        // The check before every launch (SCH-04 `[M23]`, AGT-05, AGT-08).
        let gate = crate::agents::gate::LaunchGate::new(
            board.clone(),
            connected.clone(),
            models.clone(),
            events.clone(),
            config.check_tool_states,
            adapters.for_new_session().tool(),
        );
        let starter = Starter::new(
            board.clone(),
            config.data.clone(),
            ports.clone(),
            sessions.clone(),
            adapters.clone(),
            events.clone(),
        );
        let scheduler = Scheduler::new(
            board.clone(),
            Arc::new(starter.clone()),
            events.clone(),
            config.scheduler_tick,
        );
        // Hook signals say when an agent is idle between turns (T-0067).
        let signals = Signals::new(
            board.clone(),
            events.clone(),
            adapters.clone(),
            sessions.clone(),
        );
        let deliveries = Deliveries::new(
            store.clone(),
            sessions.clone(),
            events.clone(),
            Arc::new(signals.clone()),
            adapters.clone(),
        )
        .with_hand_offs(board.hand_offs().clone())
        .with_session_prompts(board.session_prompts().clone());
        starter.set_deliveries(deliveries.clone());
        // The stage reminder before Idle is typed as an automatic delivery (d0042 2026-10-28).
        signals.set_deliveries(deliveries.clone());
        starter.set_gate(gate.clone());
        signals.set_models(models.clone());
        let seeder = crate::warm::seed::Seeder::new(
            warm.clone(),
            crate::ticket_env::stock::Stock::new(warm.clone(), board.clone()),
            Arc::new(crate::warm::clone::FsCloner),
            Arc::new(crate::ticket_env::handoff::FsMover),
        );
        starter.set_seeder(seeder.clone());
        let helper_seeder = seeder.clone();
        // The ticket environment (M19): Free at Review, Bring back for more work, Release at Done.
        let ticket_env = crate::ticket_env::TicketEnv::new(
            board.clone(),
            config.data.clone(),
            warm.clone(),
            seeder,
            sessions.clone(),
            events.clone(),
        );
        starter.set_ticket_env(ticket_env.clone());
        let cleanup = Cleanup::new(
            board.clone(),
            config.data.clone(),
            sessions.clone(),
            ports.clone(),
            ticket_env.clone(),
        );
        let uninstall = crate::uninstall::Uninstall::new(
            board.clone(),
            config.data.clone(),
            sessions.clone(),
            cleanup.clone(),
            events.clone(),
            ticket_env.clone(),
        );
        // "Merging · running the merge check" shows and goes at once (d0120).
        board.merge_checks().set_events(events.clone());
        // The step a merge or a start is on, and the hook that runs, show at once.
        board.git_steps().set_events(events.clone());
        // The agents in charge's helpers (d0133): their own worktrees, ports and sessions.
        let helpers = crate::helpers::Helpers::new(
            board.clone(),
            config.data.clone(),
            sessions.clone(),
            deliveries.clone(),
            adapters.clone(),
            events.clone(),
            ports.clone(),
        );
        helpers.set_seeder(helper_seeder);
        helpers.set_gate(gate.clone());
        helpers.set_signals(signals.clone());
        // Resume and un-park continue the agent in charge, then the helpers that were working (d0133 audit 5).
        {
            let helpers = helpers.clone();
            starter.on_resumed(Arc::new(move |ticket, session| {
                let helpers = helpers.clone();
                Box::pin(async move {
                    if let Err(e) = helpers.resume_after(&ticket, &session).await {
                        tracing::warn!(ticket, error = %e, "can't resume the helpers");
                    }
                })
            }));
        }
        let review = Review::new(
            board.clone(),
            config.data.clone(),
            sessions.clone(),
            deliveries.clone(),
            starter.clone(),
            scheduler.clone(),
            ports.clone(),
            ticket_env.clone(),
        );
        // A flow stored before a check had one agent reads with its checks split: their tickets' skips and moves
        // past carry over to the copies once.
        if let Err(e) = board.carry_split_checks().await {
            tracing::error!(error = %e, "can't carry tickets over to split checks");
        }
        // Startup reconcile (REC-01): tickets whose agent was at work are Interrupted; nothing resumes.
        let recovery = Recovery::new(
            board.clone(),
            sessions.clone(),
            adapters.clone(),
            events.clone(),
        );
        starter.set_recovery(recovery.clone());
        if let Err(e) = recovery.startup(run.previous).await {
            tracing::error!(error = %e, "startup reconcile failed");
        }
        // The agent tools' trust for the projects added earlier (PRJ-08): in the background, so a slow or broken
        // config file never holds up the start; every problem is an outcome or a log line.
        {
            let (trust, store, events) = (board.trust().clone(), store.clone(), events.clone());
            tokio::spawn(async move {
                if trust.startup_pass(&store).await {
                    events.publish(protocol::Event::TrustChanged);
                }
            });
        }
        let opener = Opener::new(events.clone(), config.app.clone());
        // A notifier whose clicks arrive by themselves (macOS's delegate) opens their targets here.
        {
            let opener = opener.clone();
            config
                .notifier
                .on_clicks(Arc::new(move |target| opener.open(target)));
        }
        let needs_you = NeedsYouQueue::new(
            board.clone(),
            sessions.clone(),
            deliveries.clone(),
            signals.clone(),
            review.clone(),
            events.clone(),
            crate::attention::notify::Notifications {
                notifier: config.notifier.clone(),
                opener: opener.clone(),
                clock: config.clock.clone(),
            },
        );
        let notifications = crate::attention::os_permission::OsPermission::new(
            store.clone(),
            board.clone(),
            needs_you.clone(),
            config.notifier.clone(),
            events.clone(),
        );
        let usage = Usage::new(
            store.clone(),
            events.clone(),
            adapters.clone(),
            config.usage_tick,
        );
        let plan_limit = PlanLimit::new(
            board.clone(),
            events.clone(),
            needs_you.clone(),
            sessions.clone(),
            deliveries.clone(),
            adapters.clone(),
        );
        if let Err(e) = plan_limit.restore().await {
            tracing::warn!(error = %e, "can't read the plan limit");
        }
        // Run (RUN-01): stops at Done and Close; "stopped by restart" after a restart, never started again.
        let runs = Runs::new(
            board.clone(),
            sessions.clone(),
            config.data.clone(),
            events.clone(),
            config.terminals.clone(),
            ticket_env.clone(),
            ports.clone(),
        );
        {
            let runs = runs.clone();
            review.on_ticket_finished(Arc::new(move |ticket| {
                let (runs, ticket) = (runs.clone(), ticket.clone());
                Box::pin(async move { runs.finished(&ticket).await })
            }));
        }
        // The Shell (RUN-05) closes at Done and Close.
        // A checklist row's Install / Log in terminal (git, gh, az).
        let tool_terminals = ToolTerminals::new(
            sessions.clone(),
            config.data.clone(),
            config.terminals.clone(),
            config.tools.clone(),
        );
        let shells = Shells::new(
            board.clone(),
            sessions.clone(),
            config.data.clone(),
            config.terminals.clone(),
            ticket_env.clone(),
            ports.clone(),
        );
        {
            let shells = shells.clone();
            review.on_ticket_finished(Arc::new(move |ticket| {
                let (shells, ticket) = (shells.clone(), ticket.clone());
                Box::pin(async move { shells.finished(&ticket).await })
            }));
        }
        // Park frees the ports, so the Run stops first (Q30); the Shell holds no port and stays.
        {
            let runs = runs.clone();
            review.on_ticket_parked(Arc::new(move |ticket| {
                let (runs, ticket) = (runs.clone(), ticket.clone());
                Box::pin(async move { runs.parked(&ticket).await })
            }));
        }
        {
            let runs = runs.clone();
            recovery.on_stopped_by_restart(Arc::new(move |info| runs.stopped_by_restart(info)));
        }
        let suggester = Suggester::new(board.clone(), events.clone(), adapters.clone());
        let prs = crate::pr::service::Prs::new(
            board.clone(),
            sessions.clone(),
            deliveries.clone(),
            adapters.clone(),
            events.clone(),
        );
        let messages = crate::messages::Messages::new(
            board.clone(),
            sessions.clone(),
            deliveries.clone(),
            events.clone(),
            config.data.clone(),
            adapters.clone(),
        );
        // A question whose answer session went with the previous run goes to Needs you (a pause's waits for Resume).
        if let Err(e) = messages.answer_sessions_gone().await {
            tracing::warn!(error = %e, "can't look at the questions of the answer sessions gone");
        }
        let validation = crate::validation::Validation::new(
            board.clone(),
            sessions.clone(),
            deliveries.clone(),
            adapters.clone(),
            events.clone(),
        );
        validation.set_gate(gate.clone());
        validation.set_recovery(recovery.clone());
        prs.set_gate(gate.clone());
        prs.set_review(review.clone());
        needs_you.set_tools(gate.clone(), connected.clone());
        // A model the tool refused (AGT-05): back to not started, No result, or a failed turn.
        signals.set_refusals(crate::signals::Refusals {
            starter: starter.clone(),
            validation: validation.clone(),
            sessions: sessions.clone(),
        });
        {
            let review = review.clone();
            validation.on_resume_agent(Arc::new(move |id, prompt, start| {
                let review = review.clone();
                Box::pin(async move {
                    let ticket = review.board().ticket_by_id(&id).await?;
                    review
                        .resume_with_prompt(
                            &ticket.key.to_string(),
                            &prompt,
                            &crate::domain::Actor::current_user(),
                            start,
                        )
                        .await
                        .map(|_| ())
                })
            }));
        }
        {
            // An automatic Delivery runs as soon as a move put a ticket into it (FLW-15).
            let (review, prs, events) = (review.clone(), prs.clone(), events.clone());
            board.delivery().set(Arc::new(move |id| {
                let (review, prs, events) = (review.clone(), prs.clone(), events.clone());
                Box::pin(async move {
                    match crate::review::delivery::run_automatic(&review, &prs, &id).await {
                        // The toast (UI-07); never a notification (d0064).
                        Ok(crate::review::delivery::Delivered::Merged { toast }) => {
                            events.publish(*toast)
                        }
                        // On the user's click: the delivery's agent writes its message while the ticket waits, so
                        // Approve's confirmation opens at once.
                        Ok(crate::review::delivery::Delivered::NotAutomatic) => {
                            if let Err(e) = prs.prepare_message(&id).await {
                                tracing::warn!(ticket = id, error = %e, "the delivery's message wasn't asked for");
                            }
                        }
                        // Left for the user's click: the card may now say why (no PR provider, with Set up…).
                        Ok(crate::review::delivery::Delivered::Left) => {
                            if let Ok(t) = review.board().ticket_by_id(&id).await {
                                events.publish(crate::protocol::Event::TicketChanged {
                                    project: t.key.project.to_string(),
                                    id: t.id.clone(),
                                    key: t.key.clone(),
                                });
                            }
                        }
                        Ok(_) => {}
                        // A git step failed: the card says so, with Retry merge (d0121).
                        Err(crate::board::BoardError::Git(e)) => {
                            tracing::warn!(ticket = id, error = %e, "automatic Delivery failed");
                            if let Err(e) = review.board().automatic_delivery_failed(&id, &e).await {
                                tracing::warn!(ticket = id, error = %e, "can't record the failed Delivery");
                            }
                        }
                        Err(e) => {
                            tracing::warn!(ticket = id, error = %e, "automatic Delivery failed")
                        }
                    }
                })
            }));
        }
        {
            let validation = validation.clone();
            review.on_resume_validation(Arc::new(move |id, start| {
                let validation = validation.clone();
                Box::pin(async move { validation.resume_interrupted(&id, start).await })
            }));
        }
        // A prompt that kept its calm while the ticket waited in Review (the message writer's) reads Needs you once a
        // conflict or a failed Merge check sends the ticket back to its agent's running session.
        {
            let signals = signals.clone();
            review.on_back_at_work(Arc::new(move |ticket| {
                let (signals, id) = (signals.clone(), ticket.id.clone());
                Box::pin(async move {
                    if let Err(e) = signals.back_at_work(&id).await {
                        tracing::warn!(ticket = id, error = %e, "can't read the prompt left open again");
                    }
                })
            }));
        }
        // Park and Close stop the validator too; the validation is recorded as stopped (CLS-01, CLS-06).
        for parked in [false, true] {
            let validation = validation.clone();
            let hook: crate::review::finish::FinishedHook = Arc::new(move |ticket| {
                let (validation, id) = (validation.clone(), ticket.id.clone());
                Box::pin(async move {
                    if let Err(e) = validation.abandon(&id).await {
                        tracing::warn!(ticket = id, error = %e, "can't stop the validation");
                    }
                })
            });
            if parked {
                review.on_ticket_parked(hook);
            } else {
                review.on_ticket_finished(hook);
            }
        }
        let project_agents = crate::project_agents::ProjectAgents::new(
            board.clone(),
            sessions.clone(),
            adapters.clone(),
            events.clone(),
            Arc::new(signals.clone()),
            deliveries.clone(),
        );
        match project_agents.startup().await {
            Ok(agents) => recovery.record_project_agents(&agents),
            Err(e) => tracing::warn!(error = %e, "can't reconcile the Project agents"),
        }
        // The skill copies an older Otaq left go from every worktree and every project's checkout (T5).
        crate::skills::copy::remove_everywhere(&board).await;
        let pause = crate::agents::pause::Pause::new(crate::agents::pause::PauseParts {
            board: board.clone(),
            sessions: sessions.clone(),
            recovery: recovery.clone(),
            review: review.clone(),
            project_agents: project_agents.clone(),
            scheduler: scheduler.clone(),
            events: events.clone(),
        });
        // The starts kept while a project was paused run on its Resume (PAU-04, PAU-06).
        crate::agents::kept::register(
            &pause,
            crate::agents::kept::KeptParts {
                board: board.clone(),
                gate: gate.clone(),
                messages: messages.clone(),
                project_agents: project_agents.clone(),
            },
        );
        plan_limit.set_project_agents(project_agents.clone());
        needs_you.set_project_agents(project_agents.clone());
        project_agents.set_gate(gate.clone());
        gate.set_restarts(crate::agents::gate::Restarts {
            validation: validation.clone(),
            helpers: helpers.clone(),
        });
        // Park and a drag back stop every helper with the agent in charge and keep their worktrees (d0133 audit 5);
        // Park returns their ports too.
        for parked in [true, false] {
            let helpers = helpers.clone();
            let hook: crate::review::finish::FinishedHook = Arc::new(move |ticket| {
                let (helpers, id) = (helpers.clone(), ticket.id.clone());
                Box::pin(async move {
                    if let Err(e) = helpers.stopped_with_ticket(&id, parked).await {
                        tracing::warn!(ticket = id, error = %e, "can't stop the helpers");
                    }
                })
            });
            if parked {
                review.on_ticket_parked(hook);
            } else {
                review.on_agent_stopped_by_drag(hook);
            }
        }
        needs_you.set_helpers(helpers.clone());
        // Done ends the helpers, removes their worktrees left behind and their branches (d0133, d0018).
        {
            let helpers = helpers.clone();
            review.on_ticket_finished(Arc::new(move |ticket| {
                let (helpers, id) = (helpers.clone(), ticket.id.clone());
                Box::pin(async move {
                    if let Err(e) = helpers.finished(&id).await {
                        tracing::warn!(ticket = id, error = %e, "can't clean up the helpers");
                    }
                })
            }));
        }
        // The agent tools are checked at start (d0086), in the background as detect runs each tool's program; a
        // tool that became Connected since the last run is set up, and with no default model yet the first connected
        // tool's becomes it (AGM-02).
        connected.wire(crate::agent_tools::connected::Wiring {
            adapters: adapters.clone(),
            store: store.clone(),
            trust: board.trust().clone(),
            sessions: sessions.clone(),
            events: events.clone(),
            terminals: config.terminals.clone(),
            data: config.data.clone(),
            path: config.tools.path.clone(),
            home: config.tool_home.clone(),
        });
        {
            let connected = connected.clone();
            tokio::spawn(async move {
                if let Err(e) = connected.recheck(None).await {
                    tracing::warn!(error = %e, "can't check the agent tools");
                }
            });
        }
        let shared = Arc::new(Shared {
            pause,
            adapters,
            models,
            gate,
            connected,
            warm,
            ticket_env,
            project_agents,
            validation,
            helpers,
            messages,
            prs,
            shells,
            tool_terminals,
            suggester,
            runs,
            plan_limit,
            usage,
            cleanup,
            uninstall,
            needs_you,
            notifications,
            recovery,
            run,
            review,
            config,
            signals,
            board,
            sessions,
            deliveries,
            starter,
            scheduler,
            store,
            started_at: now_ms(),
            summary_shown: AtomicBool::new(false),
            started: Instant::now(),
            stop: Arc::new(stop),
            events,
            opener,
        });
        // Codex's session file (ADP-07): watched like a hook while its agent runs, again after a restart.
        shared.signals.set_watcher(Shared::watcher(&shared));
        // A permission prompt queued behind another, applied once its session's screen draws it.
        shared.signals.set_on_shown(Shared::on_shown(&shared));
        shared.signals.rewatch_running();
        tracing::info!(
            pid = std::process::id(),
            build_id = %shared.config.build_id,
            socket = %socket.display(),
            "service listening"
        );
        Ok(Self {
            listener,
            shared,
            lock,
        })
    }

    pub fn stopper(&self) -> Stopper {
        Stopper(self.shared.stop.clone())
    }

    /// Publishes events to every subscribed client.
    pub fn events(&self) -> EventBus {
        self.shared.events.clone()
    }

    /// The service's sessions.
    pub fn sessions(&self) -> Sessions {
        self.shared.sessions.clone()
    }

    /// Types automatic and click deliveries into sessions.
    pub fn deliveries(&self) -> Deliveries {
        self.shared.deliveries.clone()
    }

    /// Runs start sequences.
    pub fn starter(&self) -> Starter {
        self.shared.starter.clone()
    }

    /// The scheduler.
    pub fn scheduler(&self) -> Scheduler {
        self.shared.scheduler.clone()
    }

    /// Review actions (Send back, Local merge, …).
    pub fn review(&self) -> Review {
        self.shared.review.clone()
    }

    /// Leftover scan and delete (REC-04).
    pub fn cleanup(&self) -> Cleanup {
        self.shared.cleanup.clone()
    }

    /// `otaq uninstall`'s scan (d0134).
    pub fn uninstall(&self) -> crate::uninstall::Uninstall {
        self.shared.uninstall.clone()
    }

    /// The token usage reader.
    pub fn usage(&self) -> Usage {
        self.shared.usage.clone()
    }

    /// The plan limit (hit, reset bookkeeping).
    pub fn plan_limit(&self) -> PlanLimit {
        self.shared.plan_limit.clone()
    }

    /// Shells and Project terminals (RUN-05, RUN-06).
    pub fn messages(&self) -> crate::messages::Messages {
        self.shared.messages.clone()
    }

    /// Validators (d0063).
    pub fn validation(&self) -> crate::validation::Validation {
        self.shared.validation.clone()
    }

    /// The agents in charge's helpers (d0133).
    pub fn helpers(&self) -> crate::helpers::Helpers {
        self.shared.helpers.clone()
    }

    /// Project agents (d0068).
    pub fn project_agents(&self) -> crate::project_agents::ProjectAgents {
        self.shared.project_agents.clone()
    }

    pub fn prs(&self) -> crate::pr::service::Prs {
        self.shared.prs.clone()
    }

    pub fn shells(&self) -> Shells {
        self.shared.shells.clone()
    }

    /// Ask the agent for run commands (RUN-02).
    pub fn suggester(&self) -> Suggester {
        self.shared.suggester.clone()
    }

    /// Run processes (RUN-01).
    pub fn runs(&self) -> Runs {
        self.shared.runs.clone()
    }

    /// Needs you's actions (answers).
    pub fn needs_you(&self) -> NeedsYouQueue {
        self.shared.needs_you.clone()
    }

    /// Startup reconcile and agent exits.
    pub fn recovery(&self) -> Recovery {
        self.shared.recovery.clone()
    }

    /// Pause and Resume per project (d0112).
    pub fn pause(&self) -> crate::agents::pause::Pause {
        self.shared.pause.clone()
    }

    /// The warm builds (d0082).
    pub fn warm(&self) -> crate::warm::store::WarmBuilds {
        self.shared.warm.clone()
    }

    /// Every agent tool's adapter (ADP-01).
    pub fn adapters(&self) -> Adapters {
        self.shared.adapters.clone()
    }

    /// The ticket environment (M19).
    pub fn ticket_env(&self) -> crate::ticket_env::TicketEnv {
        self.shared.ticket_env.clone()
    }

    /// The agents' signal state.
    pub fn signals(&self) -> Signals {
        self.shared.signals.clone()
    }

    /// The check before every launch (T-0357).
    pub fn gate(&self) -> crate::agents::gate::LaunchGate {
        self.shared.gate.clone()
    }

    /// The agent tools' states (d0086).
    pub fn connected(&self) -> ConnectedTools {
        self.shared.connected.clone()
    }

    /// Otaq's copies of the tools' model lists (AGT-02).
    pub fn models(&self) -> crate::agent_tools::models::ModelLists {
        self.shared.models.clone()
    }

    /// The service's board (store and git).
    pub fn board(&self) -> Board {
        self.shared.board.clone()
    }

    /// Answers connections until stopped, then cleans up.
    pub async fn serve(self) {
        let Self {
            mut listener,
            shared,
            lock,
        } = self;
        let mut stopped = shared.stop.subscribe();
        let scheduler = tokio::spawn(shared.scheduler.clone().run(shared.stop.subscribe()));
        let recovery = tokio::spawn(shared.recovery.clone().run(shared.stop.subscribe()));
        let needs_you = tokio::spawn(shared.needs_you.clone().run(shared.stop.subscribe()));
        let notifications = tokio::spawn(shared.notifications.clone().run(shared.stop.subscribe()));
        let usage = tokio::spawn(shared.usage.clone().run(shared.stop.subscribe()));
        let plan_limit = tokio::spawn(shared.plan_limit.clone().run(shared.stop.subscribe()));
        let messages = tokio::spawn(shared.messages.clone().run(shared.stop.subscribe()));
        let ticket_env = tokio::spawn(shared.ticket_env.clone().run(shared.stop.subscribe()));
        let models = tokio::spawn(shared.models.clone().run(shared.stop.subscribe()));
        let gate = tokio::spawn(shared.gate.clone().run(shared.stop.subscribe()));
        let deliveries = tokio::spawn(shared.deliveries.clone().run(shared.stop.subscribe()));
        // A tool's own sign-in screen at a session's start (decision 118).
        let sign_in_screens = tokio::spawn(crate::signals::sign_in_screen::run(
            shared.signals.clone(),
            shared.connected.clone(),
            shared.stop.subscribe(),
        ));
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                _ = until_stopped(&mut stopped) => break,
                accepted = listener.accept() => match accepted {
                    Ok(stream) => {
                        let peer = shared.config.peer_credentials.peer_user(&stream);
                        if access::peer_allowed(&shared.config.owner, peer) {
                            connections.spawn(connection::serve(stream, shared.clone()));
                        }
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "accept failed");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                },
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }

        tracing::info!("service stopping");
        drop(listener);
        let _ = scheduler.await;
        let _ = recovery.await;
        let _ = needs_you.await;
        let _ = notifications.await;
        let _ = usage.await;
        let _ = plan_limit.await;
        let _ = messages.await;
        let _ = ticket_env.await;
        let _ = models.await;
        let _ = gate.await;
        let _ = deliveries.await;
        let _ = sign_in_screens.await;
        shared.sessions.shutdown().await;
        let _ = std::fs::remove_file(shared.config.data.socket_path());
        let drained = tokio::time::timeout(DRAIN_TIMEOUT, async {
            while connections.join_next().await.is_some() {}
        })
        .await;
        if drained.is_err() {
            connections.shutdown().await;
        }
        if let Err(e) = shared.run.end(&shared.store).await {
            tracing::warn!(error = %e, "can't record the clean stop");
        }
        shared.store.clone().close().await;
        drop(lock);
        tracing::info!("service stopped");
    }
}

/// Resolves once the stop flag is set (or its sender is gone).
async fn until_stopped(stopped: &mut watch::Receiver<bool>) {
    let _ = stopped.wait_for(|s| *s).await;
}

/// Runs the service in this process until `service.stop`, SIGTERM or SIGINT. SIGHUP is ignored, so closing the
/// terminal that started it doesn't stop it.
pub async fn run_until_signal(config: ServiceConfig) -> Result<(), ServiceError> {
    let service = Service::bind(config).await?;
    let stopper = service.stopper();
    tokio::spawn(async move {
        if shutdown_signal().await.is_ok() {
            stopper.stop();
        }
    });
    service.serve().await;
    Ok(())
}

#[cfg(unix)]
async fn shutdown_signal() -> io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    // Registering a handler replaces the default action (exit), so SIGHUP is ignored from here on.
    let mut hup = signal(SignalKind::hangup())?;
    loop {
        tokio::select! {
            _ = term.recv() => return Ok(()),
            _ = int.recv() => return Ok(()),
            _ = hup.recv() => tracing::info!("SIGHUP ignored"),
        }
    }
}

/// Windows has no SIGTERM: Ctrl+C, Ctrl+Break, closing the console and logging off stop the service.
#[cfg(windows)]
async fn shutdown_signal() -> io::Result<()> {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
    let mut c = ctrl_c()?;
    let mut brk = ctrl_break()?;
    let mut close = ctrl_close()?;
    let mut logoff = ctrl_logoff()?;
    let mut shutdown = ctrl_shutdown()?;
    tokio::select! {
        _ = c.recv() => {}
        _ = brk.recv() => {}
        _ = close.recv() => {}
        _ = logoff.recv() => {}
        _ = shutdown.recv() => {}
    }
    Ok(())
}

#[derive(Debug)]
pub enum ServiceError {
    /// Another service already runs for this data folder.
    AlreadyRunning {
        pid: Option<u32>,
    },
    Io(io::Error),
    Store(StoreError),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning { pid: Some(pid) } => write!(f, "already running (PID {pid})"),
            Self::AlreadyRunning { pid: None } => write!(f, "already running"),
            Self::Io(e) => write!(f, "{e}"),
            Self::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ServiceError {}
