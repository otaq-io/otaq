//! A background service in a temporary data folder, for tests (d0056), and **agent shells**: an ordinary `sh`
//! running as a ticket's agent session, so commands typed into it reach the service as that agent (CLI-01)
//! without any real `claude`.
//!
//! ```ignore
//! let mut world = TestService::start().await;
//! world.add_project("shop-web").await;
//! let shop1 = world.create("SHOP", "Split user full name").await;
//! let agent = world.agent_shell(&shop1).await;
//! let ran = agent.run("otaq show").await;
//! ```

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use tempfile::TempDir;

use super::{Service, ServiceConfig, Stopper};
use crate::attention::NeedsYouQueue;
use crate::board::Board;
use crate::board::projects::AddProject;
use crate::board::tickets::{NewTicketInput, Ticket};
use crate::data_dir::DataDir;
use crate::domain::{Actor, Status};
use crate::git::testing::TempRepos;
use crate::naming;
use crate::recovery::Recovery;
use crate::recovery::cleanup::Cleanup;
use crate::review::Review;
use crate::session::deliveries::Deliveries;
use crate::session::{SessionKind, SessionTicket, Sessions, SpawnSpec, Start, TerminalSize};
use crate::signals::Signals;
use crate::start::Starter;
use crate::store::projects::Project;
use crate::store::tickets::set_state_since;
use crate::usage::Usage;

/// A running service with its own data folder and repositories. Stop it with [`TestService::stop`].
pub struct TestService {
    pub home: TempDir,
    pub data: DataDir,
    pub repos: TempRepos,
    pub board: Board,
    pub sessions: Sessions,
    pub deliveries: Deliveries,
    pub signals: Signals,
    pub review: Review,
    pub starter: Starter,
    pub recovery: Recovery,
    pub pause: crate::agents::pause::Pause,
    pub needs_you: NeedsYouQueue,
    pub cleanup: Cleanup,
    pub uninstall: crate::uninstall::Uninstall,
    pub usage: Usage,
    pub plan_limit: crate::usage::limit::PlanLimit,
    pub runs: crate::terminals::run::Runs,
    pub suggester: crate::terminals::suggest::Suggester,
    pub shells: crate::terminals::shell::Shells,
    pub prs: crate::pr::service::Prs,
    pub messages: crate::messages::Messages,
    pub validation: crate::validation::Validation,
    pub helpers: crate::helpers::Helpers,
    pub project_agents: crate::project_agents::ProjectAgents,
    pub scheduler: crate::scheduler::Scheduler,
    pub warm: crate::warm::store::WarmBuilds,
    pub adapters: crate::agent_tools::Adapters,
    pub ticket_env: crate::ticket_env::TicketEnv,
    pub events: super::EventBus,
    pub gate: crate::agents::gate::LaunchGate,
    pub connected: crate::agent_tools::connected::ConnectedTools,
    pub models: crate::agent_tools::models::ModelLists,
    stopper: Stopper,
    task: tokio::task::JoinHandle<()>,
    /// The running service's state, for applying a tool's events as it does.
    shared: std::sync::Weak<super::Shared>,
}

/// Who does a stage (or Noyan), as a test edits it ([`TestService::edit_agent`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub model: crate::agents::AgentModel,
    pub effort: Option<String>,
    /// Empty when there are none.
    pub instructions: String,
}

impl Page {
    fn of(who: &crate::flow::WhoDoesIt) -> Self {
        Self {
            model: who
                .model
                .as_deref()
                .and_then(|m| crate::agents::AgentModel::parse(m).ok())
                .unwrap_or(crate::agents::AgentModel::Default),
            effort: who.effort.clone(),
            instructions: who.instructions.clone().unwrap_or_default(),
        }
    }

    fn who(&self) -> crate::flow::WhoDoesIt {
        crate::flow::WhoDoesIt {
            model: Some(self.model.text()),
            effort: self.effort.clone(),
            instructions: Some(self.instructions.clone()).filter(|i| !i.trim().is_empty()),
        }
    }
}

impl TestService {
    pub async fn start() -> Self {
        Self::start_with(|config| config).await
    }

    /// Starts with a changed configuration.
    pub async fn start_with(configure: impl FnOnce(ServiceConfig) -> ServiceConfig) -> Self {
        // Short: the socket path must fit a Unix socket address.
        let home = TempDir::new().expect("temporary folder");
        Self::start_in(home, TempRepos::new(), configure).await
    }

    /// Adds a repository with one commit on `main` as a project (`shop-web` gets the key SHOP).
    pub async fn add_project(&self, name: &str) -> Project {
        let repo = self.repos.repo(name, 1);
        self.board
            .add_project(&AddProject {
                path: repo.display().to_string(),
                ..Default::default()
            })
            .await
            .expect("project added")
    }

    /// Puts what the shipped default flow's agent `name` did on `model` (no model-list check), with no effort, keeping
    /// its instructions ([`Self::edit_agent`]).
    pub async fn set_agent_model(&self, name: &str, model: crate::agents::AgentModel) {
        self.edit_agent(name, |page| {
            page.model = model;
            page.effort = None;
        })
        .await;
    }

    /// Changes who does what the shipped default flow's agent `name` did, as `edit` says (no checks), in every
    /// project's flow, as Edit flow would save it: `Developer` is every Agent stage and the delivery, `Checker` every
    /// agent check, `Noyan` "Noyan starts on" (its instructions are dropped, UX-74). A model change clears the marks.
    pub async fn edit_agent(&self, name: &str, edit: impl FnOnce(&mut Page)) {
        let store = self.board.store();
        if name == "Noyan" {
            let now = store.noyan_starts_on().await.expect("Noyan's setting");
            let mut page = Page {
                model: now.who().model,
                effort: now.effort.clone(),
                instructions: String::new(),
            };
            edit(&mut page);
            store
                .set_noyan_starts_on(&crate::agents::NoyanStartsOn {
                    model: Some(page.model.text()),
                    effort: page.effort,
                })
                .await
                .expect("Noyan's setting saved");
            crate::agents::mark::clear(store, &crate::agents::About::Noyan)
                .await
                .expect("Noyan's mark cleared");
            return;
        }
        let developer = match name {
            "Developer" => true,
            "Checker" => false,
            other => panic!("no agent {other}: name a stage's model in the flow"),
        };
        let mut edit = Some(edit);
        let mut page = None;
        for project in store.projects().await.expect("projects") {
            let file = self
                .board
                .current_flow_file(&project.key)
                .await
                .expect("the project's flow");
            let first = file
                .flow
                .stages
                .iter()
                .find(|s| match developer {
                    true => s.is_agent_stage(),
                    false => s.is_agent_check(),
                })
                .expect("a stage for the agent");
            let page = match &page {
                Some(page) => page,
                None => {
                    let mut new = Page::of(&first.who);
                    (edit.take().expect("edited once"))(&mut new);
                    page.insert(new)
                }
            };
            let who = page.who();
            self.board
                .edit_flow_for_tests(&project.key, |file| {
                    for stage in &mut file.flow.stages {
                        let runs = match developer {
                            true => stage.is_agent_stage(),
                            false => stage.is_agent_check(),
                        };
                        if runs {
                            stage.who = who.clone();
                        }
                    }
                    if developer && file.flow.delivery.who.model.is_some() {
                        file.flow.delivery.who = who.clone();
                    }
                })
                .await;
        }
    }

    /// The user's skill in `folder` (its SKILL.md's `name:`) for `step`: for Validate and Open PR named on that stage
    /// of every project's flow (Q296: a flow names the stage's skill). Nothing is copied or imported: the folder stays
    /// where it is, as the user's own skills do.
    pub async fn use_step_skill(
        &self,
        step: crate::board::settings::WorkflowStep,
        folder: &std::path::Path,
    ) {
        use crate::board::settings::WorkflowStep;
        let text = std::fs::read_to_string(folder.join(crate::skills::folder::SKILL_FILE))
            .expect("the skill's SKILL.md");
        let name = crate::skills::folder::skill_name(&text).expect("the skill's name");
        if matches!(step, WorkflowStep::Validate | WorkflowStep::OpenPr) {
            self.name_stage_skill(step, Some(&name)).await;
        }
        self.claude_has_skill(&name).await;
    }

    /// Gives Claude Code the user's skill `name` in every project: a folder in the checkout's `.claude/skills`
    /// (Claude Code's own fallback; kept out of git, so the checkout stays clean). A stage runs only on a tool that
    /// has its skill, so a test whose stage names a skill of the user's gives it to the tool first.
    pub async fn claude_has_skill(&self, name: &str) {
        for project in self.board.store().projects().await.expect("projects") {
            let checkout = std::path::Path::new(&project.one_repo().path);
            let folder = checkout.join(".claude").join("skills").join(name);
            std::fs::create_dir_all(&folder).expect("the skill's folder");
            std::fs::write(
                folder.join(crate::skills::folder::SKILL_FILE),
                format!("---\nname: {name}\ndescription: The user's {name}.\n---\n\nDo it.\n"),
            )
            .expect("the skill's SKILL.md");
            let exclude = checkout.join(".git").join("info").join("exclude");
            let mut text = std::fs::read_to_string(&exclude).unwrap_or_default();
            if !text.lines().any(|l| l == ".claude/skills/") {
                text.push_str("\n.claude/skills/\n");
                if let Some(dir) = exclude.parent() {
                    std::fs::create_dir_all(dir).expect("git's info folder");
                }
                std::fs::write(&exclude, text).expect("git's exclude file");
            }
        }
    }

    /// Names `skill` on what runs `step` in every project's flow (the Validate stage, or the delivery for Open PR);
    /// `None` puts it back on Otaq's skill.
    pub async fn name_stage_skill(
        &self,
        step: crate::board::settings::WorkflowStep,
        skill: Option<&str>,
    ) {
        use crate::board::settings::WorkflowStep;
        for project in self.board.store().projects().await.expect("projects") {
            self.board
                .edit_flow_for_tests(&project.key, |file| {
                    if step == WorkflowStep::OpenPr {
                        file.flow.delivery.skill = skill.map(str::to_owned);
                    }
                    for stage in &mut file.flow.stages {
                        let runs = match step {
                            WorkflowStep::Validate => stage.id == crate::flow::default::VALIDATE,
                            _ => false,
                        };
                        if runs {
                            stage.skill = match (step, skill) {
                                (_, Some(skill)) => Some(skill.to_owned()),
                                (WorkflowStep::Validate, None) => Some(step.own_skill().to_owned()),
                                (_, None) => None,
                            };
                        }
                    }
                })
                .await;
        }
    }

    /// Puts `step` back on the shipped skill: the stage names Otaq's skill again.
    pub async fn drop_step_skill(&self, step: crate::board::settings::WorkflowStep) {
        self.name_stage_skill(step, None).await;
    }

    /// Creates a ticket in Backlog as the user.
    pub async fn create(&self, project: &str, title: &str) -> Ticket {
        self.board
            .create_ticket(
                &NewTicketInput {
                    project: project.into(),
                    title: title.into(),
                    ..Default::default()
                },
                &Actor::User("me".into()),
            )
            .await
            .expect("ticket created")
    }

    /// The sample board of `design-briefs/00-README.md`, as far as the CLI tests need it: project SHOP
    /// (`shop-web`), fillers SHOP-1…11 and 29…39 (Backlog), SHOP-12…SHOP-28 with the brief's titles, statuses and
    /// links (SHOP-20 depends on SHOP-18 and SHOP-19, SHOP-21 on SHOP-20), and SHOP-40 Wishlist
    /// with SHOP-41 (Merged), SHOP-42 (Working, depends on SHOP-41) and SHOP-43 (Backlog).
    pub async fn shop_sample(&self) -> Project {
        let project = self.add_project("shop-web").await;
        let me = Actor::User("me".into());
        for _ in 1..12 {
            self.create("SHOP", "filler").await;
        }
        let rows: [(&str, Status); 17] = [
            ("Add dark mode toggle", Status::AsksYou),
            ("Seed demo data", Status::Backlog),
            ("Fix cart rounding", Status::Backlog),
            ("Product images", Status::Backlog),
            ("Coupon codes", Status::Backlog),
            ("Add Stripe client", Status::Merged),
            ("Checkout API", Status::WaitingForYou),
            ("Price table", Status::Working),
            ("Checkout page", Status::Queued),
            ("Order confirmation email", Status::Queued),
            ("Fix flaky login redirect", Status::NeedsYou),
            ("Split user full name", Status::AsksYou),
            ("Update footer links", Status::Backlog),
            ("Upgrade to Next.js 15", Status::Interrupted),
            ("Add sitemap", Status::PrOpen),
            ("Search results paging", Status::Working),
            ("Cart badge count", Status::StartInterrupted),
        ];
        for (title, status) in rows {
            let ticket = self.create("SHOP", title).await;
            self.force_status(&ticket, status).await;
        }
        for (child, parent) in [
            ("SHOP-20", "SHOP-18"),
            ("SHOP-20", "SHOP-19"),
            ("SHOP-21", "SHOP-20"),
        ] {
            self.board
                .add_dependency(child, parent, &me)
                .await
                .expect("link added");
        }
        for _ in 29..40 {
            self.create("SHOP", "filler").await;
        }
        self.board
            .create_ticket(
                &NewTicketInput {
                    project: "SHOP".into(),
                    title: "Wishlist".into(),
                    ..Default::default()
                },
                &me,
            )
            .await
            .expect("ticket created");
        for (title, status) in [
            ("Wishlist API", Status::Merged),
            ("Wishlist button", Status::Working),
            ("Wishlist page", Status::Backlog),
        ] {
            let ticket = self.create("SHOP", title).await;
            self.force_status(&ticket, status).await;
        }
        self.board
            .add_dependency("SHOP-42", "SHOP-41", &me)
            .await
            .expect("link added");
        project
    }

    /// Puts a ticket straight into `status` (and its column), as if the board had got it there.
    pub async fn force_status(&self, ticket: &Ticket, status: Status) {
        sqlx::query(concat!(
            "UPDATE tickets SET stage_id = ?, state = ?, ",
            set_state_since!(),
            " WHERE id = ?"
        ))
        .bind(crate::flow::engine::default_stage(status, None))
        .bind(status.as_str())
        .bind(status.as_str())
        .bind(crate::store::now_ms())
        .bind(&ticket.id)
        .execute(self.board.store().pool())
        .await
        .expect("status set");
    }

    /// Puts a ticket straight into `status` in the stage `stage` of its project's flow (a test flow's stage).
    pub async fn force_stage(&self, ticket: &Ticket, stage: &str, status: Status) {
        self.force_status(ticket, status).await;
        sqlx::query("UPDATE tickets SET stage_id = ? WHERE id = ?")
            .bind(stage)
            .bind(&ticket.id)
            .execute(self.board.store().pool())
            .await
            .expect("stage set");
    }

    /// Gives `ticket` a worktree: a fresh repository with one commit on `main`, standing in for the one the start
    /// sequence makes. Returns its folder.
    pub async fn give_worktree(&self, ticket: &Ticket) -> PathBuf {
        let worktree = self.repos.repo(&format!("wt-{}", ticket.key), 1);
        crate::repos::tickets::set_one(
            self.board.store().pool(),
            &ticket.id,
            crate::repos::tickets::Field::Worktree,
            Some(&worktree.display().to_string()),
        )
        .await
        .expect("worktree set");
        worktree
    }

    /// [`Self::give_worktree`], with the ticket's base at the worktree's first commit, as the start sequence records
    /// it: commits made in it count as the ticket's own (`otaq stage done`).
    pub async fn give_worktree_at_base(&self, ticket: &Ticket) -> PathBuf {
        let worktree = self.give_worktree(ticket).await;
        let head = crate::git::Git::find()
            .expect("git")
            .run(&worktree, &["rev-parse", "HEAD"])
            .await
            .expect("worktree head");
        crate::repos::tickets::set_one(
            self.board.store().pool(),
            &ticket.id,
            crate::repos::tickets::Field::BaseSha,
            Some(head.trim()),
        )
        .await
        .expect("base set");
        worktree
    }

    /// Puts the ticket in Validating with an open round 1 judged by `session` (tests report the verdict from it).
    pub async fn validating_with(&self, ticket: &Ticket, session: &str) {
        self.force_status(ticket, Status::Checking).await;
        sqlx::query(
            "INSERT INTO validations (id, ticket_id, round, trigger, session_id, started_at) VALUES (?, ?, 1, 'agent', ?, ?)",
        )
        .bind(crate::store::new_id())
        .bind(&ticket.id)
        .bind(session)
        .bind(crate::store::now_ms())
        .execute(self.board.store().pool())
        .await
        .expect("round opened");
    }

    /// Puts the ticket in Validating with an open round 1 as stored from when a check could have several agents, each
    /// `(agent, session)` a row of the round judged by that session.
    pub async fn validating_with_agents(&self, ticket: &Ticket, checkers: &[(&str, &str)]) {
        self.force_status(ticket, Status::Checking).await;
        let round = crate::store::new_id();
        let now = crate::store::now_ms();
        for (i, (agent, session)) in checkers.iter().enumerate() {
            let id = if i == 0 {
                round.clone()
            } else {
                crate::store::new_id()
            };
            sqlx::query(
                "INSERT INTO validations (id, ticket_id, round, trigger, started_at, agent, round_id)
                 VALUES (?, ?, 1, 'agent', ?, ?, ?)",
            )
            .bind(&id)
            .bind(&ticket.id)
            .bind(now)
            .bind(agent)
            .bind(&round)
            .execute(self.board.store().pool())
            .await
            .expect("round opened");
            // As a checker's start stores it: its row's run takes the session.
            sqlx::query("UPDATE validations SET session_id = ? WHERE id = ?")
                .bind(session)
                .bind(&id)
                .execute(self.board.store().pool())
                .await
                .expect("checker stored");
        }
    }

    /// The ticket's status now.
    pub async fn status(&self, key: &str) -> Status {
        self.board.ticket(key).await.expect("ticket").status
    }

    /// An `sh` running as `ticket`'s agent session, in the project's repository, with `$OTAQ_TICKET` and
    /// `$OTAQ_HOME` set like an agent's.
    pub async fn agent_shell(&self, ticket: &Ticket) -> AgentShell {
        self.shell(ticket, SessionKind::Agent).await
    }

    /// An `sh` running as a session of `kind` for `ticket`.
    pub async fn shell(&self, ticket: &Ticket, kind: SessionKind) -> AgentShell {
        self.shell_on(ticket, kind, None).await
    }

    /// [`Self::shell`] as a session of the agent tool `tool` (`None`: no tool recorded, read as a new session's).
    pub async fn shell_on(
        &self,
        ticket: &Ticket,
        kind: SessionKind,
        tool: Option<crate::agent_tools::Tool>,
    ) -> AgentShell {
        let size = TerminalSize {
            cols: 400,
            rows: 50,
        };
        self.shell_spawn(ticket, kind, tool, Vec::new(), size).await
    }

    /// [`Self::shell_on`] in a terminal of `size` whose first output is the file `screen` (a capture of the tool's own
    /// screen), drawn before the shell starts.
    pub async fn shell_showing(
        &self,
        ticket: &Ticket,
        kind: SessionKind,
        tool: crate::agent_tools::Tool,
        screen: &Path,
        size: TerminalSize,
    ) -> AgentShell {
        let file = screen.display().to_string().replace('\\', "/");
        // A capture of a Windows tool turns on win32-input-mode (`ESC[?9001h`, as Codex does). The ConPTY then hands
        // the shell after it each key as an `ESC[…_` sequence, so the line a run types never ends ("…;28;13;1;0;1_"
        // in place of Return): it is turned off again once the screen is drawn, which leaves the screen as it is.
        let args = vec![
            "-c".to_owned(),
            format!("cat '{file}'; printf '\\033[?9001l'; exec sh"),
        ];
        self.shell_spawn(ticket, kind, Some(tool), args, size).await
    }

    /// [`Self::shell_showing`] drawing `screen` one second after the session starts: time for a test to make the
    /// session a checker's or a helper's before Otaq looks at it.
    pub async fn shell_showing_later(
        &self,
        ticket: &Ticket,
        kind: SessionKind,
        tool: crate::agent_tools::Tool,
        screen: &Path,
        size: TerminalSize,
    ) -> AgentShell {
        let file = screen.display().to_string().replace('\\', "/");
        let args = vec![
            "-c".to_owned(),
            format!("sleep 1; cat '{file}'; printf '\\033[?9001l'; exec sh"),
        ];
        self.shell_spawn(ticket, kind, Some(tool), args, size).await
    }

    async fn shell_spawn(
        &self,
        ticket: &Ticket,
        kind: SessionKind,
        tool: Option<crate::agent_tools::Tool>,
        args: Vec<String>,
        size: TerminalSize,
    ) -> AgentShell {
        let project = self
            .board
            .project(ticket.key.project.as_str())
            .await
            .expect("project");
        let dir = TempDir::new().expect("temporary folder");
        let info = self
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
                args,
                cwd: PathBuf::from(&project.one_repo().path),
                env: vec![
                    (naming::ticket_env_var(), ticket.key.to_string()),
                    (DataDir::env_var(), self.data.root().display().to_string()),
                    ("PS1".into(), String::new()),
                    ("PATH".into(), path_without_build_folders()),
                ],
                size,
                tool,
                tool_session_id: None,
                model: None,
                agent: None,
                effort: None,
                theme: None,
            })
            .await
            .expect("session starts");
        AgentShell {
            sessions: self.sessions.clone(),
            session: info.id,
            dir,
            next: AtomicU32::new(0),
        }
    }

    /// Records that `shell`'s session runs for `runs_for` (a stage's scope, [`crate::agents::About::scope`]) named
    /// `name` on Claude Code, as a session started for a stage does (its comments are that session's, CMT-04).
    pub async fn run_as_agent(&self, shell: &AgentShell, runs_for: &str, name: &str) {
        sqlx::query(
            "UPDATE sessions SET runs_for = ?, agent_name = ?, tool = 'claude' WHERE id = ?",
        )
        .bind(runs_for)
        .bind(name)
        .bind(&shell.session)
        .execute(self.board.store().pool())
        .await
        .expect("session agent set");
    }

    /// Types commands into an existing session whose program is `sh` (a Project agent's stand-in, say).
    pub fn shell_in(&self, session: &str) -> AgentShell {
        AgentShell {
            sessions: self.sessions.clone(),
            session: session.to_owned(),
            dir: TempDir::new().expect("temporary folder"),
            next: AtomicU32::new(0),
        }
    }

    /// Waits until the session's output contains `needle` (30 s at most) and returns the output so far; on a
    /// timeout the panic shows what it printed. A session not in memory yet has printed nothing: its row is
    /// written (and reads as running) before its program starts and it joins the sessions in memory.
    pub async fn wait_for_output(&self, session: &str, needle: &str) -> String {
        let sessions = self.sessions.clone();
        let output = || match sessions.attach(session) {
            Ok(attached) => String::from_utf8_lossy(&attached.scrollback).into_owned(),
            Err(crate::session::SessionError::NotFound(_)) => String::new(),
            Err(e) => panic!("session {session}: {e}"),
        };
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let text = output();
                if text.contains(needle) {
                    return text;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the session never printed {needle:?}; it printed:\n{}",
                output()
            )
        })
    }

    /// Gives `ticket` its branch and worktree as the start sequence does; returns the worktree.
    pub async fn start_worktree(&self, ticket: &Ticket) -> PathBuf {
        crate::start::prepare_worktree(&self.board, &self.data, &ticket.key.to_string())
            .await
            .expect("worktree prepared")
            .path
    }

    /// Records an ended Claude Code agent session of `ticket` with `tool_session_id`, as an earlier start would
    /// have.
    pub async fn record_ended_agent(&self, ticket: &Ticket, tool_session_id: &str) {
        let project = self
            .board
            .project(ticket.key.project.as_str())
            .await
            .expect("project");
        sqlx::query(
            "INSERT INTO sessions (id, project_id, ticket_id, kind, tool, tool_session_id, state, started_at,
                                   ended_at)
             VALUES (?, ?, ?, 'agent', ?, ?, 'ended', ?, ?)",
        )
        .bind(crate::store::new_id())
        .bind(&project.id)
        .bind(&ticket.id)
        .bind(crate::agent_tools::Tool::Claude.as_str())
        .bind(tool_session_id)
        .bind(crate::store::now_ms() - 1000)
        .bind(crate::store::now_ms())
        .execute(self.board.store().pool())
        .await
        .expect("session recorded");
    }

    pub async fn stop(self) {
        self.stopper.stop();
        self.task.await.expect("service task");
    }

    /// Stops the service cleanly and starts a new one on the same data folder and repositories, as a
    /// user-clicked restart does (the startup reconcile runs).
    pub async fn restart(self) -> Self {
        self.restart_with(|config| config).await
    }

    /// [`restart`](Self::restart) with a changed configuration.
    pub async fn restart_with(
        self,
        configure: impl FnOnce(ServiceConfig) -> ServiceConfig,
    ) -> Self {
        let Self {
            home,
            data,
            repos,
            stopper,
            task,
            ..
        } = self;
        stopper.stop();
        task.await.expect("service task");
        Self::bind_in(home, data, repos, configure).await
    }

    /// The Claude Code folder a test service reads when its test names none: `claude-config` in the test's folder, empty
    /// until the test writes into it.
    pub fn claude_dir(&self) -> PathBuf {
        Self::claude_dir_in(self.home.path())
    }

    fn claude_dir_in(home: &Path) -> PathBuf {
        home.join("claude-config")
    }

    /// Starts a service on an existing data folder (after a crash, say).
    pub async fn start_in(
        home: TempDir,
        repos: TempRepos,
        configure: impl FnOnce(ServiceConfig) -> ServiceConfig,
    ) -> Self {
        let data = DataDir::new(home.path().join("h"));
        Self::bind_in(home, data, repos, configure).await
    }

    async fn bind_in(
        home: TempDir,
        data: DataDir,
        repos: TempRepos,
        configure: impl FnOnce(ServiceConfig) -> ServiceConfig,
    ) -> Self {
        let mut config = ServiceConfig::new(data.clone());
        // Never the user's own Claude Code folder (their transcripts and settings): an empty one in
        // the test's folder, unless the test gives its own.
        config.tools.claude_config_dir = Some(Self::claude_dir_in(home.path()));
        let service = Service::bind(configure(config))
            .await
            .expect("service starts");
        let needs_you = service.needs_you();
        let pause = service.pause();
        let cleanup = service.cleanup();
        let uninstall = service.uninstall();
        let usage = service.usage();
        let plan_limit = service.plan_limit();
        let runs = service.runs();
        let suggester = service.suggester();
        let shells = service.shells();
        let prs = service.prs();
        let messages = service.messages();
        let validation = service.validation();
        let helpers = service.helpers();
        let project_agents = service.project_agents();
        let scheduler = service.scheduler();
        let warm = service.warm();
        let adapters = service.adapters();
        let ticket_env = service.ticket_env();
        let events = service.events();
        let (gate, connected, models) = (service.gate(), service.connected(), service.models());
        let (board, sessions, deliveries, signals, review, starter, recovery, stopper) = (
            service.board(),
            service.sessions(),
            service.deliveries(),
            service.signals(),
            service.review(),
            service.starter(),
            service.recovery(),
            service.stopper(),
        );
        let shared = std::sync::Arc::downgrade(&service.shared);
        let task = tokio::spawn(service.serve());
        Self {
            home,
            data,
            repos,
            board,
            sessions,
            deliveries,
            signals,
            review,
            starter,
            recovery,
            pause,
            needs_you,
            cleanup,
            uninstall,
            usage,
            plan_limit,
            runs,
            suggester,
            shells,
            prs,
            messages,
            validation,
            helpers,
            project_agents,
            scheduler,
            warm,
            adapters,
            ticket_env,
            events,
            gate,
            connected,
            models,
            stopper,
            task,
            shared,
        }
    }

    /// Applies `caller`'s events from `tool` as the service applies a hook's: the signals, then what follows them for
    /// a checker, a helper or a Project agent.
    pub async fn tool_events(
        &self,
        caller: &crate::caller::Caller,
        tool: crate::agent_tools::Tool,
        events: Vec<crate::agent_tools::ToolEvent>,
    ) {
        let shared = self.shared.upgrade().expect("the service runs");
        shared
            .watched(crate::signals::watch::Watched {
                caller: caller.clone(),
                tool,
                events,
            })
            .await;
    }
}

/// The test's PATH without cargo's build folders, for every stand-in agent that is a plain `sh` (an agent shell, or
/// a `LaunchContext` whose `claude` is `sh`): a message typed into it runs as commands. On Windows, cargo puts the
/// build folders (`target/debug`, with the real `otaq`, and its `deps`) on PATH for the tests; without them, as on
/// macOS and Linux, a message's `otaq answer … --stdin` fails at once instead of
/// reading the next command typed into the shell as its input. Any other folder holding an `otaq` (one installed with
/// `scripts/install-local.sh`, say `~/.local/bin`) goes too: what Otaq types into a returning agent names `` `otaq
/// prime` ``, which `sh` runs as a command substitution, and no test may run a real `otaq` against its data folder.
pub fn path_without_build_folders() -> String {
    let test = std::env::current_exe().expect("the test's path");
    let build: Vec<PathBuf> = test
        .ancestors()
        .skip(1)
        .take(2)
        .map(Path::to_path_buf)
        .collect();
    let otaq = format!("{}{}", naming::COMMAND_NAME, std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let kept = std::env::split_paths(&path)
        .filter(|dir| !build.contains(dir))
        .filter(|dir| !dir.join(&otaq).exists());
    std::env::join_paths(kept)
        .expect("PATH entries")
        .to_string_lossy()
        .into_owned()
}

/// A shell inside a session. Each [`run`](AgentShell::run) types one command line into it.
pub struct AgentShell {
    sessions: Sessions,
    pub session: String,
    dir: TempDir,
    next: AtomicU32,
}

/// What a command printed, and how it exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

impl AgentShell {
    /// Runs `command` (shell syntax) in the session and waits for it.
    pub async fn run(&self, command: &str) -> Ran {
        self.run_with_stdin(command, "").await
    }

    /// Sends one raw protocol line to the service at `socket` from inside the session, with an ordinary
    /// command (`nc -U`; on Windows a PowerShell pipe client), and returns what it printed: the answer line. `nc`
    /// waits up to 5 s for it: the service closes the connection once it has answered, and under load (every test in
    /// its own process, in parallel) an answer can take more than a second.
    pub async fn send_raw(&self, socket: &Path, line: &str) -> Ran {
        let command = self.raw_command(socket, line);
        self.run(&command).await
    }

    /// Sends one raw protocol line as [`send_raw`](Self::send_raw) does, without waiting for it: for a request after
    /// which the service ends the session (a checker's turn that ends without a verdict stops it), whose shell may be
    /// gone before it writes the command's exit status.
    pub fn post_raw(&self, socket: &Path, line: &str) {
        let command = self.raw_command(socket, line);
        self.type_command(&command);
    }

    /// The command [`send_raw`](Self::send_raw) and [`post_raw`](Self::post_raw) run.
    fn raw_command(&self, socket: &Path, line: &str) -> String {
        if cfg!(windows) {
            let n = self.next.load(Ordering::SeqCst);
            let script = self.dir.path().join(format!("request.{n}.ps1"));
            let name = crate::ipc::endpoint_name(socket);
            // With a byte-order mark: Windows PowerShell reads a script without one in the ANSI code page, which
            // would turn a request's UTF-8 ("—") into other characters. Its output is written in the console's code
            // page too unless told otherwise, which turned an answer's "…" into "."; so the answer goes out as UTF-8.
            std::fs::write(
                &script,
                format!(
                    "\u{feff}[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)\n\
                     $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', '{name}', \
                     [System.IO.Pipes.PipeDirection]::InOut)\n\
                     $pipe.Connect(5000)\n\
                     $writer = New-Object System.IO.StreamWriter($pipe)\n\
                     $writer.AutoFlush = $true\n\
                     $reader = New-Object System.IO.StreamReader($pipe)\n\
                     $writer.WriteLine('{line}')\n\
                     [Console]::Out.WriteLine($reader.ReadLine())\n",
                    line = line.replace('\'', "''"),
                ),
            )
            .expect("request script");
            format!(
                "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File '{}'",
                script.display()
            )
        } else {
            format!(
                "printf '%s\\n' '{line}' | nc -U -w 5 '{}'",
                socket.display()
            )
        }
    }

    /// Types `command` (shell syntax) into the session, from a script as [`run`](Self::run) does, and doesn't wait
    /// for it.
    fn type_command(&self, command: &str) {
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        let script = self.dir.path().join(format!("sh.{n}"));
        std::fs::write(&script, format!("set +m; {command}\n")).expect("command script");
        let line = format!(
            ". '{}'{}",
            script.display(),
            if cfg!(windows) { "\r" } else { "\n" }
        );
        self.sessions
            .write(&self.session, line.as_bytes())
            .expect("typed into the shell");
    }

    /// Runs `command` with `stdin` as its standard input.
    pub async fn run_with_stdin(&self, command: &str, stdin: &str) -> Ran {
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        let file = |name: &str| self.dir.path().join(format!("{name}.{n}"));
        std::fs::write(file("in"), stdin).expect("stdin file");
        // The command goes into a script and the shell is typed only the short line that sources it. Git for
        // Windows' `sh` loses typeahead when it falls behind (tests in parallel, each with several sessions): of a
        // long line only the first hundred-odd characters arrived, which left the shell inside an open quote.
        // `set +m`: without job control the shell doesn't move each command into a process group of its own.
        // On macOS the shell and its child both make that group, and under load the loser of that race prints
        // "child setpgid (…): Operation not permitted" into the command's error output.
        std::fs::write(
            file("sh"),
            format!(
                ": > '{started}'\nset +m; {{ {command} ; }} < '{input}' > '{out}' 2> '{err}'; echo $? > '{tmp}'; \
                 mv '{tmp}' '{status}'\n",
                started = file("started").display(),
                input = file("in").display(),
                out = file("out").display(),
                err = file("err").display(),
                tmp = file("tmp").display(),
                status = file("status").display(),
            ),
        )
        .expect("command script");
        let line = format!(
            ". '{script}'{enter}",
            script = file("sh").display(),
            // A Unix terminal turns Return into a newline; a Windows console passes Return on as it is.
            enter = if cfg!(windows) { "\r" } else { "\n" },
        );
        self.sessions
            .write(&self.session, line.as_bytes())
            .expect("typed into the shell");
        // A line that still didn't arrive whole never started: Ctrl+C drops what did arrive, and it is typed again.
        for _ in 0..4 {
            if wait_for_file(&file("started"), Duration::from_secs(10))
                .await
                .is_some()
            {
                break;
            }
            self.sessions
                .write(&self.session, b"\x03")
                .expect("typed into the shell");
            tokio::time::sleep(Duration::from_millis(500)).await;
            self.sessions
                .write(&self.session, line.as_bytes())
                .expect("typed into the shell");
        }
        let status = match wait_for_file(&file("status"), Duration::from_secs(30)).await {
            Some(status) => status,
            None => {
                let scrollback = self
                    .sessions
                    .attach(&self.session)
                    .map(|a| String::from_utf8_lossy(&a.scrollback).into_owned())
                    .unwrap_or_default();
                let tail: String = scrollback
                    .chars()
                    .rev()
                    .take(3000)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                panic!(
                    "{} never written (started: {}); the session shows: {tail:?}",
                    file("status").display(),
                    file("started").exists(),
                )
            }
        };
        Ran {
            status: status.trim().parse().expect("exit status"),
            stdout: std::fs::read_to_string(file("out")).unwrap_or_default(),
            stderr: std::fs::read_to_string(file("err")).unwrap_or_default(),
        }
    }
}

async fn wait_for_file(path: &Path, limit: Duration) -> Option<String> {
    tokio::time::timeout(limit, async {
        loop {
            if let Ok(text) = std::fs::read_to_string(path) {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .ok()
}

/// Tests that drive the board without a session: `text` as an agent's hand-over on `key` (its `stage next` summary or
/// a verdict, CMT-05), by an agent with no session facts; `None` when `text` is empty.
pub async fn said(
    board: &Board,
    key: &str,
    text: &str,
) -> Option<crate::board::hand_over::HandOver> {
    let ticket = board.ticket(key).await.expect("the ticket");
    let author = crate::board::ticket_comments::CommentAuthor::Agent {
        id: None,
        name: None,
        tool: None,
        stage: None,
        round: None,
    };
    board
        .hand_over(&ticket, author, text, Vec::new())
        .await
        .expect("a hand-over within the limit")
}

/// What [`colour_asker`] reads: the file to write the answer to (`OTAQ_TEST_ASK_FILE`), the file to wait for first
/// (`…_GATE`), and the marker to print the answer after instead (`…_MARKER`, `seen-<marker>:<hex>.`).
pub fn ask_file_var() -> String {
    crate::naming::env_var("TEST_ASK_FILE")
}

pub fn ask_gate_var() -> String {
    crate::naming::env_var("TEST_ASK_GATE")
}

pub fn ask_marker_var() -> String {
    crate::naming::env_var("TEST_ASK_MARKER")
}

/// The arguments that start a test binary as [`colour_asker`] alone: its `#[ignore]`d test `name` (Q601).
pub fn colour_asker_args(name: &str) -> Vec<String> {
    [
        "--exact",
        name,
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Windows' stand-in for a program asking its terminal for the background (`ESC ] 11 ; ? BEL`) and reading what
/// comes back within a second, run by a test binary started again ([`colour_asker_args`]) from an `#[ignore]`d test
/// that calls this. On macOS and Linux the tests use `sh` with `stty` and `dd`; Git's `sh` (MSYS) drops the question
/// on its way out on Windows, so it can't stand in there (Q601). Nothing happens without [`ask_file_var`] or
/// [`ask_marker_var`] (an ordinary run of ignored tests).
#[cfg(windows)]
pub fn colour_asker() {
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Storage::FileSystem::ReadFile;
    use windows_sys::Win32::System::Console::{
        ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
    };

    let file = std::env::var_os(ask_file_var()).map(PathBuf::from);
    let marker = std::env::var(ask_marker_var()).ok();
    if file.is_none() && marker.is_none() {
        return;
    }
    if let Some(gate) = std::env::var_os(ask_gate_var()).map(PathBuf::from) {
        while !gate.exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    // Raw input with escape sequences as they come (as `stty -icanon -echo` does), VT output; put back after.
    let (input, output) = unsafe {
        (
            GetStdHandle(STD_INPUT_HANDLE),
            GetStdHandle(STD_OUTPUT_HANDLE),
        )
    };
    let (mut input_mode, mut output_mode) = (0, 0);
    unsafe {
        GetConsoleMode(input, &mut input_mode);
        GetConsoleMode(output, &mut output_mode);
        SetConsoleMode(
            output,
            ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        );
        SetConsoleMode(input, ENABLE_VIRTUAL_TERMINAL_INPUT);
    }
    let mut stdout = std::io::stdout();
    let _ = stdout
        .write_all(b"asking\r\n\x1b]11;?\x07")
        .and_then(|()| stdout.flush());
    let read = Arc::new(Mutex::new(Vec::new()));
    let reading = read.clone();
    let input_handle = input as usize;
    // Left blocked in its read when the process ends.
    std::thread::spawn(move || {
        let mut buf = [0u8; 256];
        loop {
            let mut n = 0u32;
            let ok = unsafe {
                ReadFile(
                    input_handle as _,
                    buf.as_mut_ptr(),
                    256,
                    &mut n,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || n == 0 {
                break;
            }
            reading
                .lock()
                .expect("read")
                .extend_from_slice(&buf[..n as usize]);
        }
    });
    std::thread::sleep(Duration::from_secs(1));
    let answer: String = read
        .lock()
        .expect("read")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    unsafe {
        SetConsoleMode(input, input_mode);
        SetConsoleMode(output, output_mode);
    }
    if let Some(file) = file {
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, format!("{answer}\ndone\n")).expect("the answer");
        std::fs::rename(&tmp, &file).expect("the answer");
    }
    if let Some(marker) = marker {
        let _ = stdout
            .write_all(format!("seen-{marker}:{answer}.\r\n").as_bytes())
            .and_then(|()| stdout.flush());
    }
}
