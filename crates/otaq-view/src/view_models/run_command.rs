//! The run-command dialog (RUN-02; *13 · Run & Shell → 1 · Empty … 5 · Saved*): the first Run in a project asks
//! "What command runs shop-web?" (with an optional Open URL); **Ask the agent** is a click that has the Project
//! agent's named agent suggest one with a short why (d0086); the user confirms or edits it; Save stores it in the
//! project's settings (never in the repo, d0023) and starts the Run. Nothing is saved without Save. With several
//! repos (tuq 143) a new app's form asks which repo it belongs to, and Save waits for the pick; an existing app stays
//! in its repo.

use otaq_core::domain::TicketKey;
use otaq_core::terminals::run::RunInfo;
use otaq_core::terminals::suggest::Suggestion;

/// Where the dialog is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// 1 · Empty: no command yet.
    Empty,
    /// 2 · The agent thinking: what it looked at so far ("Read(package.json)").
    Thinking { lines: Vec<String> },
    /// 3 · Suggestion: the fields hold the agent's answer; the why is shown.
    Suggested { why: String },
    /// 4 · Editing: the user typed.
    Editing,
    /// 5 · Saved: the Run starts.
    Saved { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCommandModel {
    /// The project's key and name.
    pub project: String,
    pub project_name: String,
    /// The named agent Ask the agent asks: the project's Project agent ("Strong").
    pub agent: String,
    /// The ticket whose Run starts after Save, with its Run port.
    pub ticket: Option<(TicketKey, Option<u16>)>,
    pub phase: Phase,
    /// The agent's failure (or a failed save), shown under the fields; the fields stay editable.
    pub error: Option<String>,
    /// An agent tool is connected: Ask the agent is hidden only without one (RUN-02, d0086).
    pub tool_connected: bool,
    /// With several repos (143), the project's repos in its order; empty for a one-repo project.
    pub repos: Vec<RepoChoice>,
    /// The app is new and the project has several repos: the dialog asks which repo it belongs to (143).
    pub asks_repo: bool,
    /// The repo the app is saved in and tried in: the user's pick, the one repo that can take it, or an existing
    /// app's own (editing never moves it). `None` for a one-repo project, or before the pick.
    pub repo: Option<String>,
    /// With several repos (143), the app the dialog is for ([`Self::for_app`]): the title names it.
    pub app: Option<String>,
}

/// One repo of the project in the Repo choice (143).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoChoice {
    /// Its id (`ProjectInfo.repos`).
    pub id: String,
    pub name: String,
    /// It can't take the app: the ticket started before it was added, so its room has no copy of it (133).
    pub not_in_ticket: bool,
}

impl RunCommandModel {
    /// The dialog for a project, opened from a ticket's Run (or from project settings without one). `agent` is the
    /// agent Noyan uses.
    pub fn new(
        project: &str,
        project_name: &str,
        agent: &str,
        run: Option<&RunInfo>,
        current_command: &str,
    ) -> Self {
        Self {
            project: project.to_owned(),
            project_name: project_name.to_owned(),
            agent: agent.to_owned(),
            ticket: run.map(|r| (r.key.clone(), r.port)),
            phase: if current_command.trim().is_empty() {
                Phase::Empty
            } else {
                Phase::Editing
            },
            error: None,
            tool_connected: true,
            repos: Vec::new(),
            asks_repo: false,
            repo: None,
            app: None,
        }
    }

    /// The app the dialog is for, in a project with several repos (143 refined): the title names it.
    pub fn for_app(mut self, name: &str) -> Self {
        self.app = Some(name.to_owned());
        self
    }

    /// The dialog with no agent tool connected: no Ask the agent.
    pub fn with_tool_connected(mut self, connected: bool) -> Self {
        self.tool_connected = connected;
        self
    }

    /// The project's repos (143), and the repo already holding the app (`existing`): that app stays in its repo; a
    /// new one asks which repo, picked for the user only when one repo alone can take it. A one-repo project's
    /// dialog is unchanged.
    pub fn with_repos(mut self, repos: Vec<RepoChoice>, existing: Option<&str>) -> Self {
        if repos.len() < 2 {
            return self;
        }
        match existing.filter(|id| repos.iter().any(|r| r.id == *id)) {
            Some(id) => {
                self.repo = Some(id.to_owned());
                self.asks_repo = false;
            }
            None => {
                self.asks_repo = true;
                let mut open = repos.iter().filter(|r| !r.not_in_ticket);
                self.repo = match (open.next(), open.next()) {
                    (Some(only), None) => Some(only.id.clone()),
                    _ => None,
                };
            }
        }
        self.repos = repos;
        self
    }

    /// The user picked a repo for the new app: `false` (nothing changes) for one it can't go in, or once saved.
    pub fn pick_repo(&mut self, id: &str) -> bool {
        if !self.asks_repo || matches!(self.phase, Phase::Saved { .. }) {
            return false;
        }
        match self.repos.iter().find(|r| r.id == id) {
            Some(r) if !r.not_in_ticket => {
                self.repo = Some(r.id.clone());
                true
            }
            _ => false,
        }
    }

    /// The repo the app is saved in, by name.
    pub fn repo_name(&self) -> Option<&str> {
        let id = self.repo.as_deref()?;
        self.repos
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.name.as_str())
    }

    /// The project has several repos (143).
    pub fn several_repos(&self) -> bool {
        self.repos.len() > 1
    }

    /// "What command runs shop-web?". With several repos it names the app (143 refined): "What command runs
    /// backend?"; a new app is named by the repo it goes in once that is chosen, else by the project.
    pub fn title(&self) -> String {
        let runs = if !self.several_repos() {
            None
        } else if self.asks_repo {
            self.repo_name()
        } else {
            self.app.as_deref()
        };
        format!("What command runs {}?", runs.unwrap_or(&self.project_name))
    }

    pub fn thinking(&self) -> bool {
        matches!(self.phase, Phase::Thinking { .. })
    }

    /// Ask the agent is offered while there is no command to keep (empty field, or after a failed suggestion).
    pub fn offers_ask(&self, command: &str) -> bool {
        if !self.tool_connected {
            return false;
        }
        match self.phase {
            Phase::Empty => true,
            Phase::Editing => command.trim().is_empty(),
            Phase::Thinking { .. } | Phase::Suggested { .. } | Phase::Saved { .. } => false,
        }
    }

    /// Ask the agent was clicked: `false` when one is already running.
    pub fn ask(&mut self) -> bool {
        if !self.tool_connected || self.thinking() || matches!(self.phase, Phase::Saved { .. }) {
            return false;
        }
        self.phase = Phase::Thinking { lines: Vec::new() };
        self.error = None;
        true
    }

    /// The agent looked at something.
    pub fn progress(&mut self, line: &str) {
        if let Phase::Thinking { lines } = &mut self.phase {
            lines.push(line.to_owned());
        }
    }

    /// The agent answered: the fields take the suggestion (returned: command and Open URL).
    pub fn suggested(&mut self, suggestion: &Suggestion) -> Option<(String, String)> {
        if !self.thinking() {
            return None;
        }
        self.phase = Phase::Suggested {
            why: suggestion.why.clone(),
        };
        Some((suggestion.command.clone(), suggestion.open_url.clone()))
    }

    /// The agent gave no usable answer: an error, and the fields stay as they were.
    pub fn failed(&mut self, message: &str, command: &str) {
        if !self.thinking() {
            return;
        }
        self.phase = if command.trim().is_empty() {
            Phase::Empty
        } else {
            Phase::Editing
        };
        self.error = Some(message.to_owned());
    }

    /// Cancel while the agent thinks: the process stops and the dialog stays.
    pub fn cancel_ask(&mut self, command: &str) {
        if self.thinking() {
            self.phase = if command.trim().is_empty() {
                Phase::Empty
            } else {
                Phase::Editing
            };
        }
    }

    /// The user typed in a field.
    pub fn edited(&mut self) {
        if matches!(self.phase, Phase::Suggested { .. } | Phase::Empty) {
            self.phase = Phase::Editing;
        }
    }

    /// Save (& start) is enabled with a command, and not while the agent thinks; a new app in a project with several
    /// repos needs its repo picked first (143).
    pub fn can_save(&self, command: &str) -> bool {
        !command.trim().is_empty()
            && !self.thinking()
            && !matches!(self.phase, Phase::Saved { .. })
            && !self.needs_repo()
    }

    /// A new app's repo is still to be picked (143).
    pub fn needs_repo(&self) -> bool {
        self.asks_repo && self.repo.is_none()
    }

    pub fn save_label(&self) -> &'static str {
        if self.ticket.is_some() {
            "Save & start"
        } else {
            "Save"
        }
    }

    /// Saved: "Saved for shop-web. Running SHOP-19 on :4020… Change it later in project settings."
    pub fn saved(&mut self) {
        let running = match &self.ticket {
            Some((key, Some(port))) => format!(" Running {key} on :{port}…"),
            Some((key, None)) => format!(" Running {key}…"),
            None => String::new(),
        };
        let saved_for = match self.repo_name().filter(|_| self.several_repos()) {
            Some(repo) => format!("{} in {repo}", self.project_name),
            None => self.project_name.clone(),
        };
        self.phase = Phase::Saved {
            message: format!(
                "Saved for {saved_for}.{running} Change it later in project settings."
            ),
        };
        self.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use otaq_core::terminals::run::RunState;

    fn run() -> RunInfo {
        RunInfo {
            project: "SHOP".into(),
            project_name: "shop-web".into(),
            key: "SHOP-19".parse().unwrap(),
            title: "Price table".into(),
            app: otaq_core::board::settings::DEFAULT_APP.into(),
            state: RunState::NotStarted,
            port: Some(4020),
            command: String::new(),
            open_url: None,
            session: None,
            started_at: None,
            ended_at: None,
            exit_code: None,
            stopped_by: None,
            started_by: None,
            command_set_by: None,
        }
    }

    fn suggestion() -> Suggestion {
        Suggestion {
            command: "pnpm dev --port $PORT".into(),
            open_url: "http://localhost:$PORT".into(),
            why: "package.json has \"dev\": \"next dev\".".into(),
        }
    }

    #[test]
    fn the_five_states() {
        // 1 · Empty
        let mut m = RunCommandModel::new("SHOP", "shop-web", "Strong", Some(&run()), "");
        assert_eq!(m.title(), "What command runs shop-web?");
        assert_eq!(m.phase, Phase::Empty);
        assert!(m.offers_ask(""));
        assert!(!m.can_save(""));
        assert_eq!(m.save_label(), "Save & start");

        // 2 · The agent thinking
        assert!(m.ask());
        assert!(!m.ask(), "one at a time");
        m.progress("Read(package.json)");
        m.progress("Read(next.config.mjs)");
        assert_eq!(
            m.phase,
            Phase::Thinking {
                lines: vec!["Read(package.json)".into(), "Read(next.config.mjs)".into()]
            }
        );
        assert!(!m.can_save("anything"), "not while the agent thinks");
        assert!(!m.offers_ask(""));

        // 3 · Suggestion
        let filled = m.suggested(&suggestion()).unwrap();
        assert_eq!(
            filled,
            (
                "pnpm dev --port $PORT".into(),
                "http://localhost:$PORT".into()
            )
        );
        assert!(matches!(&m.phase, Phase::Suggested { why } if why.starts_with("package.json")));
        assert!(m.can_save("pnpm dev --port $PORT"));

        // 4 · Editing
        m.edited();
        assert_eq!(m.phase, Phase::Editing);
        assert!(m.can_save("pnpm dev --port $PORT --turbo"));
        assert!(!m.can_save("   "));

        // 5 · Saved
        m.saved();
        assert_eq!(
            m.phase,
            Phase::Saved {
                message: "Saved for shop-web. Running SHOP-19 on :4020… Change it later in project settings."
                    .into()
            }
        );
        assert!(!m.can_save("x"), "saved once");
    }

    #[test]
    fn a_failed_suggestion_leaves_the_fields_editable() {
        let mut m = RunCommandModel::new("SHOP", "shop-web", "Strong", Some(&run()), "");
        m.ask();
        m.failed("The agent couldn't suggest a command.", "");
        assert_eq!(m.phase, Phase::Empty);
        assert_eq!(
            m.error.as_deref(),
            Some("The agent couldn't suggest a command.")
        );
        assert!(m.offers_ask(""));
        // A late answer after a failure changes nothing.
        assert_eq!(m.suggested(&suggestion()), None);
        // Asking again clears the error.
        m.ask();
        assert_eq!(m.error, None);
    }

    #[test]
    fn cancel_stops_thinking_and_keeps_the_dialog() {
        let mut m = RunCommandModel::new("SHOP", "shop-web", "Strong", None, "cargo run");
        assert_eq!(m.phase, Phase::Editing, "a command exists already");
        assert_eq!(m.save_label(), "Save");
        assert!(!m.offers_ask("cargo run"));
        m.phase = Phase::Thinking { lines: vec![] };
        m.cancel_ask("cargo run");
        assert_eq!(m.phase, Phase::Editing);
        m.saved();
        assert_eq!(
            m.phase,
            Phase::Saved {
                message: "Saved for shop-web. Change it later in project settings.".into()
            }
        );
    }

    fn repos(frontend_in_ticket: bool) -> Vec<RepoChoice> {
        vec![
            RepoChoice {
                id: "r-be".into(),
                name: "backend".into(),
                not_in_ticket: false,
            },
            RepoChoice {
                id: "r-fe".into(),
                name: "frontend".into(),
                not_in_ticket: !frontend_in_ticket,
            },
        ]
    }

    /// tuq 143: a new app in a project with several repos needs its repo picked before Save; picking frontend saves
    /// there.
    #[test]
    fn a_new_app_with_several_repos_waits_for_its_repo() {
        let mut m = RunCommandModel::new("SHOP", "shop", "Strong", Some(&run()), "")
            .with_repos(repos(true), None);
        assert!(m.asks_repo);
        assert_eq!(m.repo, None, "nothing picked for the user");
        assert!(m.needs_repo());
        assert!(!m.can_save("pnpm dev"), "no pick, no Save");
        assert!(!m.pick_repo("r-nope"), "not one of the project's repos");
        assert!(m.pick_repo("r-fe"));
        assert_eq!(m.repo.as_deref(), Some("r-fe"));
        assert_eq!(m.repo_name(), Some("frontend"));
        assert!(m.can_save("pnpm dev"));
        m.saved();
        assert_eq!(
            m.phase,
            Phase::Saved {
                message: "Saved for shop in frontend. Running SHOP-19 on :4020… Change it later in project settings."
                    .into()
            }
        );
        assert!(!m.pick_repo("r-be"), "saved: the pick stays");
    }

    /// tuq 143: from a ticket, a repo it has no copy of can't take the app; with one repo left it is picked.
    #[test]
    fn the_one_repo_that_can_take_the_app_is_picked() {
        let mut m = RunCommandModel::new("SHOP", "shop", "Strong", Some(&run()), "")
            .with_repos(repos(false), None);
        assert!(m.asks_repo);
        assert_eq!(m.repo.as_deref(), Some("r-be"));
        assert!(m.can_save("cargo run"));
        assert!(!m.pick_repo("r-fe"), "not in the ticket");
        assert_eq!(m.repo.as_deref(), Some("r-be"));
    }

    /// tuq 143: an existing app keeps its repo; the dialog never asks for another.
    #[test]
    fn an_existing_app_keeps_its_repo() {
        let mut m = RunCommandModel::new("SHOP", "shop", "Strong", None, "pnpm dev")
            .with_repos(repos(true), Some("r-fe"));
        assert!(!m.asks_repo);
        assert_eq!(m.repo.as_deref(), Some("r-fe"));
        assert!(m.can_save("pnpm dev --turbo"));
        assert!(!m.pick_repo("r-be"), "editing never moves it");
        assert_eq!(m.repo.as_deref(), Some("r-fe"));
    }

    /// tuq 143 refined (0.4 regression issue 7): with several repos the title names the app, not the project; a new
    /// app's names the repo it goes in once chosen.
    #[test]
    fn with_several_repos_the_title_names_the_app() {
        let existing = RunCommandModel::new("SHOP", "product", "Strong", None, "pnpm dev")
            .with_repos(repos(true), Some("r-be"))
            .for_app("backend");
        assert_eq!(existing.title(), "What command runs backend?");
        let mut new = RunCommandModel::new("SHOP", "product", "Strong", Some(&run()), "")
            .with_repos(repos(true), None)
            .for_app("app");
        assert_eq!(
            new.title(),
            "What command runs product?",
            "nothing chosen yet"
        );
        assert!(new.pick_repo("r-fe"));
        assert_eq!(new.title(), "What command runs frontend?");
        // One repo: the project, as before.
        let one = RunCommandModel::new("SHOP", "shop-web", "Strong", None, "").for_app("app");
        assert_eq!(one.title(), "What command runs shop-web?");
    }

    /// tuq 143: a one-repo project's dialog is unchanged: no Repo choice, Save as before.
    #[test]
    fn one_repo_is_unchanged() {
        let one = vec![RepoChoice {
            id: "r-be".into(),
            name: "backend".into(),
            not_in_ticket: false,
        }];
        let mut m =
            RunCommandModel::new("SHOP", "shop-web", "Strong", None, "").with_repos(one, None);
        assert!(!m.asks_repo);
        assert!(m.repos.is_empty());
        assert_eq!(m.repo, None);
        assert!(m.can_save("pnpm dev"));
        m.saved();
        assert_eq!(
            m.phase,
            Phase::Saved {
                message: "Saved for shop-web. Change it later in project settings.".into()
            }
        );
    }

    /// RUN-02 (d0086): "Ask the agent" is hidden only when no agent tool is connected.
    #[test]
    fn ask_the_agent_is_hidden_only_with_no_tool() {
        let m = RunCommandModel::new("SHOP", "shop-web", "Strong", None, "");
        assert!(m.offers_ask(""));
        let mut none = m.with_tool_connected(false);
        assert!(!none.offers_ask(""));
        assert!(!none.ask(), "nothing to ask");
        assert_eq!(none.phase, Phase::Empty);
        let v = crate::view_models::run_page::command_view(&none, "", None);
        assert!(v.ask.is_none());
    }
}
