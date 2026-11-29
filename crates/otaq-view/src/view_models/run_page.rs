//! Run, Shell and the running processes as the Tauri page draws them (T-0232; RUN-01…RUN-05; d0026, d0035, d0046;
//! *13 · Run & Shell*): [`run`], [`run_command`], [`processes`] and [`shell`] turned into plain, serialized shapes.
//! The page keeps only the typed fields, the click and which overlay is open.

use otaq_core::session::SessionInfo;
use otaq_core::terminals::run::{RunInfo, RunState};
use serde::Serialize;
use ts_rs::TS;

use crate::icons::IconName;
use crate::key_labels::KeyLabels;
use crate::keymap::KeyAction;
use crate::view_models::menu::MenuItem;
use crate::view_models::processes;
use crate::view_models::run::{self as vm, RunButton, Tone};
use crate::view_models::run_command::{Phase, RunCommandModel};
use crate::view_models::session_tab;
use crate::view_models::shell;
use crate::view_models::toasts::{NewToast, ToastLevel};

/// The colour of the Run's state words on its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "RunTone")]
pub enum ToneView {
    Neutral,
    Progress,
    Success,
    Danger,
}

impl From<Tone> for ToneView {
    fn from(tone: Tone) -> Self {
        match tone {
            Tone::Neutral => Self::Neutral,
            Tone::Progress => Self::Progress,
            Tone::Success => Self::Success,
            Tone::Danger => Self::Danger,
        }
    }
}

/// What a button on the Run's line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "RunButtonKind")]
pub enum ButtonKind {
    Run,
    Stop,
    Retry,
    CopyLsof,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RunButtonView")]
pub struct ButtonView {
    pub kind: ButtonKind,
    pub label: String,
    pub icon: IconName,
    pub primary: bool,
    /// Copy lsof command's text.
    pub copy: Option<String>,
}

/// The Run's state in the line's words (Q433): "Serving", "Stopped by you at 11:48", "Failed to start · exit 1".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RunStateView")]
pub struct StateView {
    pub text: String,
    pub tone: ToneView,
    pub icon: IconName,
}

/// Session's "Open http://localhost:4022" (SHT-04), while the Run is up and the project sets an Open URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RunOpenUrl")]
pub struct OpenUrlView {
    pub label: String,
    pub url: String,
}

/// "Set by Dev on SHOP-27 · Undo" (agents run the app): under the run command in Settings and on the Run tab, while the command
/// an agent set is the project's. Undo empties it (`run.command_undo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RunCommandSetByView")]
pub struct SetByView {
    pub text: String,
    /// The app whose command it is, in a project with several (`run.command_undo` names it); `None` for the one app.
    pub app: Option<String>,
    pub undo: &'static str,
    /// Undo's tooltip.
    pub undo_hint: &'static str,
}

/// The line for a run command an agent set; none for the user's own.
pub fn set_by_view(
    by: Option<&otaq_core::board::settings::RunCommandSetBy>,
    app: Option<&str>,
) -> Option<SetByView> {
    by.map(|by| SetByView {
        text: by.line(),
        app: app.map(str::to_owned),
        undo: "Undo",
        undo_hint: "Empties the run command the agent set",
    })
}

/// The ⋯ menu's Edit command (RUN-02's dialog).
pub const MENU_EDIT_COMMAND: &str = "edit_command";

/// What `run.tab` answers: Session's Run line and the Run's output session. No state card (Q433): the line says
/// the state, and Run / Stop sit on it, Edit command under its ⋯; the terminal gets the space.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "RunTabView")]
pub struct TabView {
    pub key: String,
    pub project: String,
    /// The app (agents run the app) in a project with several: its section's name and what Run, Stop and Undo name. `None` for a
    /// project's one app.
    pub app: Option<String>,
    /// "pnpm dev · in SHOP-22’s worktree · :4022" (SHT-04); none before a run command is set.
    pub line: Option<String>,
    pub state: StateView,
    /// Why, under the line: a failure's reason, the port's owner, "No run command yet…".
    pub message: Option<String>,
    pub open_url: Option<OpenUrlView>,
    /// Run, Stop, Retry, Copy lsof command: the state's buttons after Open.
    pub buttons: Vec<ButtonView>,
    /// "No Open URL set for billing-api, so there’s no Open button." (*Run · backend*): the line's tooltip.
    pub note: Option<String>,
    /// The line's ⋯: Edit command.
    pub menu: Vec<MenuItem>,
    pub menu_label: &'static str,
    /// The Run's session, attached read-only; `None` before the first Run.
    pub session: Option<String>,
    pub idle: &'static str,
    /// "Set by Dev on SHOP-27 · Undo" when an agent set the run command (agents run the app).
    pub set_by: Option<SetByView>,
}

/// One app's Run line; `several`: the project has several apps, so it names its app.
pub fn tab_view(run: &RunInfo, several: bool, hhmm: impl Fn(i64) -> String) -> TabView {
    let app = several.then(|| run.app.clone());
    let card = vm::card(run, hhmm);
    let port = run.port.map(|p| p.to_string()).unwrap_or_default();
    // Retry leads unless the command is what needs fixing (it's under ⋯ now).
    let fix_first = card.buttons.contains(&RunButton::EditCommand);
    let buttons = card
        .buttons
        .iter()
        .filter_map(|b| {
            let (kind, label, icon, primary, copy) = match b {
                RunButton::Run => (ButtonKind::Run, "Run", IconName::Play, true, None),
                RunButton::Stop => (ButtonKind::Stop, "Stop", IconName::Square, false, None),
                RunButton::Retry => (
                    ButtonKind::Retry,
                    "Retry",
                    IconName::RotateCcw,
                    !fix_first,
                    None,
                ),
                RunButton::CopyLsof => (
                    ButtonKind::CopyLsof,
                    "Copy lsof command",
                    IconName::Copy,
                    false,
                    Some(vm::lsof(&port)),
                ),
                // Open is the line's "Open http://localhost:4022"; Edit command is under ⋯.
                RunButton::Open { .. } | RunButton::EditCommand => return None,
            };
            Some(ButtonView {
                kind,
                label: label.to_owned(),
                icon,
                primary,
                copy,
            })
        })
        .collect();
    let icon = match (run.state, card.tone) {
        (RunState::NotStarted, _) => IconName::Play,
        (_, Tone::Neutral) => IconName::Square,
        (_, Tone::Progress) => IconName::LoaderCircle,
        (_, Tone::Success) => IconName::Dot,
        (_, Tone::Danger) => IconName::TriangleAlert,
    };
    // A set command needs no "Runs the project's run command…": the line says it.
    let message = match run.state {
        RunState::NotStarted if !run.command.is_empty() => None,
        _ => card.message,
    };
    TabView {
        key: run.key.to_string(),
        project: run.project.clone(),
        app: app.clone(),
        line: session_tab::run_line(&run.command, &run.key, run.port),
        state: StateView {
            text: card.title,
            tone: card.tone.into(),
            icon,
        },
        message,
        open_url: session_tab::open_url(run).map(|(label, url)| OpenUrlView { label, url }),
        buttons,
        note: (run.state.is_live() && run.open_url.as_deref().unwrap_or("").is_empty()).then(
            || {
                format!(
                    "No Open URL set for {}, so there\u{2019}s no Open button.",
                    app.as_deref().unwrap_or(&run.project_name)
                )
            },
        ),
        menu: vec![MenuItem::new(MENU_EDIT_COMMAND, "Edit command").icon(IconName::Pencil)],
        menu_label: "Run options",
        session: run.session.clone(),
        idle: "(not running)",
        set_by: set_by_view(run.command_set_by.as_ref(), app.as_deref()),
    }
}

/// Session's Run tab (agents run the app): one section per app, in the project's order; one app reads as before apps had names.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "RunTabsView")]
pub struct TabsView {
    pub key: String,
    pub tabs: Vec<TabView>,
    /// With several repos (137; frame RUN), the apps grouped by repo in the project's order: each group names its
    /// repo and its apps (`tabs` by app), or says it has none. Empty for a one-repo project, whose tabs read as today.
    pub groups: Vec<GroupView>,
}

/// One repo's apps in the Run tab (137).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RunGroupView")]
pub struct GroupView {
    /// The repo's name: "backend".
    pub repo: String,
    /// "home" for the project's home.
    pub home: Option<String>,
    /// Its apps, in its order: the `app` of their tabs.
    pub apps: Vec<String>,
    /// "No apps" when it has none.
    pub empty: Option<String>,
}

/// A repo of a project with several, as the Run tab groups by it: its name, whether it is the home, its apps' names.
pub struct RepoApps<'a> {
    pub name: &'a str,
    pub home: bool,
    pub apps: Vec<&'a str>,
}

/// "No apps": a repo's group without any.
pub const NO_APPS: &str = "No apps";

pub fn tabs_view(runs: &[RunInfo], key: &str, hhmm: impl Fn(i64) -> String) -> TabsView {
    let several = runs.len() > 1;
    TabsView {
        key: key.to_owned(),
        tabs: runs.iter().map(|r| tab_view(r, several, &hhmm)).collect(),
        groups: Vec::new(),
    }
}

/// [`tabs_view`] for a project with several repos (137): every app named, grouped by its repo, in the project's order.
/// An app still running that no repo lists any more has a tab but no group.
pub fn grouped_tabs_view(
    runs: &[RunInfo],
    key: &str,
    repos: &[RepoApps],
    hhmm: impl Fn(i64) -> String,
) -> TabsView {
    if repos.len() < 2 {
        return tabs_view(runs, key, hhmm);
    }
    let groups = repos
        .iter()
        .map(|r| {
            let apps: Vec<String> = r
                .apps
                .iter()
                .filter(|a| runs.iter().any(|run| run.app == **a))
                .map(|a| (*a).to_owned())
                .collect();
            GroupView {
                repo: r.name.to_owned(),
                home: r.home.then(|| "home".to_owned()),
                empty: apps.is_empty().then(|| NO_APPS.to_owned()),
                apps,
            }
        })
        .collect();
    // A project with no app yet lists one, `app`, not started: it belongs to no repo, so the tab stays as today's.
    let none_yet = repos.iter().all(|r| r.apps.is_empty());
    TabsView {
        key: key.to_owned(),
        tabs: runs
            .iter()
            .map(|r| tab_view(r, !none_yet || runs.len() > 1, &hhmm))
            .collect(),
        groups: if none_yet { Vec::new() } else { groups },
    }
}

/// One row of *All running processes · header menu*.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ProcessRowView")]
pub struct ProcessRowView {
    pub project_name: String,
    pub key: String,
    pub title: String,
    pub port: Option<String>,
    pub uptime: Option<String>,
    pub url: Option<String>,
    /// "Open :4020"
    pub open: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ProcessesView")]
pub struct ProcessesView {
    pub title: &'static str,
    pub stop_all: &'static str,
    pub stop: &'static str,
    pub empty: &'static str,
    pub rows: Vec<ProcessRowView>,
}

pub fn processes_view(runs: &[RunInfo], now_ms: i64) -> ProcessesView {
    ProcessesView {
        title: "Run processes",
        stop_all: "Stop all",
        stop: "Stop",
        empty: "Nothing runs.",
        rows: processes::rows(runs, now_ms)
            .into_iter()
            .map(|r| ProcessRowView {
                open: r
                    .url
                    .as_ref()
                    .and(r.port.as_ref())
                    .map(|port| format!("Open {port}")),
                project_name: r.project_name,
                key: r.key.to_string(),
                title: r.title,
                port: r.port,
                uptime: r.uptime,
                url: r.url,
            })
            .collect(),
    }
}

/// "The agent is reading the repo…" and what it looked at (*2 · Claude thinking*).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RunCommandThinking")]
pub struct ThinkingView {
    pub title: &'static str,
    pub lines: Vec<String>,
}

/// The label of Ask the agent, here and on project settings' Run command row (d0086; was "Ask Claude", d0035).
pub const ASK_LABEL: &str = "Ask the agent";

/// Ask the agent's tooltip: who is asked, the agent Noyan uses `agent`: "Asks Noyan (Strong) to suggest a run
/// command"; an agent itself called Noyan is "Asks Noyan to suggest a run command".
pub fn ask_tooltip(agent: &str) -> String {
    let noyan = "Noyan";
    if agent == noyan {
        format!("Asks {noyan} to suggest a run command")
    } else {
        format!("Asks {noyan} ({agent}) to suggest a run command")
    }
}

/// Ask the agent and the line next to it (*1 · Empty*).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RunCommandAsk")]
pub struct AskView {
    pub label: &'static str,
    /// "Asks Noyan (Strong) to suggest a run command".
    pub tooltip: String,
    pub note: &'static str,
}

/// The fields' new values after a suggestion arrived.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RunCommandFill")]
pub struct FillView {
    pub command: String,
    pub open_url: String,
}

/// The Repo choice of a project with several repos (143): which repo the app belongs to. A new app's is a dropdown
/// with nothing picked until the user picks (unless one repo alone can take it); an existing app's shows its repo,
/// locked, since editing never moves it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "RunCommandRepo")]
pub struct RepoPickView {
    /// "Repo"
    pub label: &'static str,
    /// The picked repo's name, else "Choose a repo…".
    pub value: String,
    pub picked: Option<String>,
    /// The project's repos, the picked one checked; one the ticket has no copy of is disabled, saying why.
    pub items: Vec<MenuItem>,
    /// `false` for an existing app: it stays in its repo.
    pub editable: bool,
    /// Under the choice: why Save waits ("Pick the repo this app belongs to."), or that an app stays in its repo.
    pub hint: Option<&'static str>,
}

/// The run-command dialog (RUN-02; *13 → 1 · Empty … 5 · Saved*).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "RunCommandView")]
pub struct CommandView {
    pub project: String,
    pub title: String,
    pub intro: &'static str,
    /// With several repos (143): the repo the app belongs to; `None` for a one-repo project.
    pub repo: Option<RepoPickView>,
    pub command_placeholder: &'static str,
    pub url_label: &'static str,
    pub optional: &'static str,
    pub url_placeholder: &'static str,
    pub url_hint: &'static str,
    pub ask: Option<AskView>,
    pub thinking: Option<ThinkingView>,
    /// The agent's why, after a suggestion (*3 · Suggestion*).
    pub why: Option<String>,
    /// "Saved for shop-web. Running SHOP-19 on :4020… Change it later in project settings."
    pub saved: Option<String>,
    pub error: Option<String>,
    pub save: &'static str,
    pub can_save: bool,
    pub cancel: &'static str,
    pub done: &'static str,
    /// Set once: the fields take the agent's suggestion.
    pub fill: Option<FillView>,
}

/// The Repo choice (143), with several repos only.
fn repo_pick_view(model: &RunCommandModel) -> Option<RepoPickView> {
    if !model.several_repos() {
        return None;
    }
    let ticket = model.ticket.as_ref().map(|(k, _)| k.to_string());
    let items = model
        .repos
        .iter()
        .map(|r| {
            let item = MenuItem::new(r.id.as_str(), r.name.as_str())
                .checked(model.repo.as_deref() == Some(r.id.as_str()));
            match (&ticket, r.not_in_ticket) {
                (Some(key), true) => item
                    .disabled(true)
                    .hint(format!("Not in {key}: added after it started")),
                _ => item,
            }
        })
        .collect();
    let hint = if !model.asks_repo {
        Some("An app stays in its repo.")
    } else if model.needs_repo() {
        Some("Pick the repo this app belongs to.")
    } else {
        None
    };
    Some(RepoPickView {
        label: "Repo",
        value: model
            .repo_name()
            .map_or_else(|| "Choose a repo\u{2026}".to_owned(), str::to_owned),
        picked: model.repo.clone(),
        items,
        editable: model.asks_repo && !matches!(model.phase, Phase::Saved { .. }),
        hint,
    })
}

pub fn command_view(model: &RunCommandModel, command: &str, fill: Option<FillView>) -> CommandView {
    CommandView {
        project: model.project.clone(),
        title: model.title(),
        intro: if model.several_repos() {
            "Runs in the repo\u{2019}s folder, in the ticket\u{2019}s copy of it, when you press Run. Use $PORT if it \
             listens on a port. Saved in project settings, under that repo \u{2014} nothing is written to the repo."
        } else {
            "Runs in the ticket\u{2019}s worktree when you press Run. Use $PORT if it listens on a port. Saved in \
             project settings \u{2014} nothing is written to the repo."
        },
        repo: repo_pick_view(model),
        command_placeholder: "e.g. pnpm dev \u{b7} dotnet run \u{b7} cargo run -- serve \u{b7} python -m app",
        url_label: "Open URL",
        optional: "optional",
        url_placeholder: "e.g. http://localhost:$PORT",
        url_hint: "Leave empty for backends, CLIs and libraries \u{2014} then there\u{2019}s no Open button.",
        ask: model.offers_ask(command).then(|| AskView {
            label: ASK_LABEL,
            tooltip: ask_tooltip(&model.agent),
            note: "The agent looks at the repo and suggests a command.",
        }),
        thinking: match &model.phase {
            Phase::Thinking { lines } => Some(ThinkingView {
                title: "The agent is reading the repo\u{2026}",
                lines: lines.iter().map(|l| format!("\u{b7} {l}")).collect(),
            }),
            _ => None,
        },
        why: match &model.phase {
            Phase::Suggested { why } if !why.is_empty() => Some(why.clone()),
            _ => None,
        },
        saved: match &model.phase {
            Phase::Saved { message } => Some(message.clone()),
            _ => None,
        },
        error: model.error.clone(),
        save: model.save_label(),
        can_save: model.can_save(command),
        cancel: "Cancel",
        done: "Done",
        fill,
    }
}

/// "⌃` leave terminal" while the shell has the keyboard: the user's key for Terminals inside a terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ShellLeave")]
pub struct LeaveView {
    pub text: &'static str,
    pub keys: Option<String>,
}

/// A shell a restart stopped (d0045): it stays stopped until Reopen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ShellStopped")]
pub struct StoppedView {
    pub title: String,
    pub note: String,
}

/// What `run.shell` answers (*13 → Shell tab · BILL-4*).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ShellTabView")]
pub struct ShellView {
    pub key: String,
    pub label: &'static str,
    /// "~/.otaq/wt/billing-api/BILL-4"
    pub path: Option<String>,
    /// "Run port · $PORT=4004"
    pub port: Option<String>,
    pub session: Option<String>,
    pub live: bool,
    /// Why there is no shell (no worktree yet), as the service said.
    pub problem: Option<String>,
    pub stopped: Option<StoppedView>,
    pub reopen: &'static str,
    pub hint: &'static str,
    pub leave: LeaveView,
    /// "BILL-4 · shell"
    pub terminal_label: String,
}

pub struct ShellFacts<'a> {
    pub key: &'a str,
    pub worktree: Option<&'a str>,
    /// The ticket's app ports (agents run the app): one gives `$PORT`, several only `OTAQ_PORT_<NAME>`.
    pub ports: &'a [(String, u16)],
    pub session: Option<&'a SessionInfo>,
    pub problem: Option<String>,
    pub keys: &'a KeyLabels,
}

pub fn shell_view(f: ShellFacts, hhmm: impl Fn(i64) -> String) -> ShellView {
    ShellView {
        key: f.key.to_owned(),
        label: shell::SHELL_LABEL,
        path: f
            .worktree
            .map(|w| crate::view_models::terminal_strip::short_path(&crate::shell::tilde(w))),
        port: shell::ports_label(f.ports),
        session: f.session.map(|s| s.id.clone()),
        live: f.session.is_some_and(SessionInfo::is_running),
        problem: f.problem,
        stopped: f
            .session
            .and_then(|s| shell::stopped_note(s, hhmm))
            .map(|(title, note)| StoppedView { title, note }),
        reopen: "Reopen",
        hint: "Typing goes to the shell, not the agent",
        leave: LeaveView {
            text: "leave terminal",
            keys: f.keys.in_terminal(KeyAction::Terminals),
        },
        terminal_label: format!("{} \u{b7} shell", f.key),
    }
}

/// "Run stopped · SHOP-19 is done" when a Run stops because its ticket reached Done or was closed (RUN-04).
pub fn stopped_toast(event: &otaq_core::protocol::Event) -> Option<NewToast> {
    let otaq_core::protocol::Event::RunStopped { key, message, .. } = event else {
        return None;
    };
    let mut toast = NewToast::new(ToastLevel::Success, message.clone(), None);
    toast.ticket = Some(key.to_string());
    Some(toast)
}

#[cfg(test)]
mod tests {
    use otaq_core::session::{END_STOPPED_BY_RESTART, SessionKind, SessionState};
    use otaq_core::terminals::run::StopCause;
    use otaq_core::terminals::suggest::Suggestion;

    use super::*;

    fn run(state: RunState) -> RunInfo {
        RunInfo {
            project: "SHOP".into(),
            project_name: "shop-web".into(),
            key: "SHOP-19".parse().unwrap(),
            title: "Price table".into(),
            app: otaq_core::board::settings::DEFAULT_APP.into(),
            state,
            port: Some(4020),
            command: "pnpm dev --port $PORT".into(),
            open_url: Some("http://localhost:$PORT".into()),
            session: Some("s1".into()),
            started_at: Some(1_000),
            ended_at: Some(4_000),
            exit_code: Some(1),
            stopped_by: None,
            started_by: None,
            command_set_by: None,
        }
    }

    const HHMM: fn(i64) -> String = |_| "11:48".to_owned();

    fn kinds(v: &TabView) -> Vec<ButtonKind> {
        v.buttons.iter().map(|b| b.kind).collect()
    }

    /// Q433: no state card. Each state reads in the line's words, with its buttons on the line and Edit command
    /// always under ⋯.
    /// The Run tab says who set the run command, with Undo (agents run the app); the user's own command says nothing.
    #[test]
    fn the_tab_says_an_agent_set_the_command() {
        let mut r = run(RunState::Running);
        assert_eq!(tab_view(&r, false, |_| "11:48".into()).set_by, None);
        r.command_set_by = Some(otaq_core::board::settings::RunCommandSetBy {
            stage: "Dev".into(),
            ticket: "SHOP-27".parse().unwrap(),
            at: 0,
            open_url: true,
        });
        let line = tab_view(&r, false, |_| "11:48".into()).set_by.unwrap();
        assert_eq!(line.text, "Set by Dev on SHOP-27");
        assert_eq!(line.undo, "Undo");
    }

    /// With several repos the Run tab lists each repo's apps under its name, in the project's order; a repo without
    /// any says so (137; frame RUN). One repo reads as today, with no groups.
    #[test]
    fn the_apps_are_grouped_by_repo() {
        let app = |name: &str| RunInfo {
            app: name.into(),
            ..run(RunState::NotStarted)
        };
        let runs = [app("api"), app("web"), app("storybook")];
        let repos = [
            RepoApps {
                name: "shop",
                home: true,
                apps: Vec::new(),
            },
            RepoApps {
                name: "backend",
                home: false,
                apps: vec!["api"],
            },
            RepoApps {
                name: "frontend",
                home: false,
                apps: vec!["web", "storybook"],
            },
        ];
        let v = grouped_tabs_view(&runs, "SHOP-19", &repos, HHMM);
        type Group<'a> = (&'a str, Option<&'a str>, Vec<&'a str>, Option<&'a str>);
        let groups: Vec<Group> = v
            .groups
            .iter()
            .map(|g| {
                (
                    g.repo.as_str(),
                    g.home.as_deref(),
                    g.apps.iter().map(String::as_str).collect(),
                    g.empty.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            groups,
            [
                ("shop", Some("home"), vec![], Some(NO_APPS)),
                ("backend", None, vec!["api"], None),
                ("frontend", None, vec!["web", "storybook"], None),
            ]
        );
        // Every app is named, even a repo's only one.
        assert!(v.tabs.iter().all(|t| t.app.is_some()));

        // One repo: today's tabs, no groups.
        let one = grouped_tabs_view(&runs[..1], "SHOP-19", &repos[1..2], HHMM);
        assert!(one.groups.is_empty());
        assert_eq!(one.tabs[0].app, None);
        assert_eq!(one, tabs_view(&runs[..1], "SHOP-19", HHMM));
    }

    #[test]
    fn the_run_line_in_each_state() {
        let line = Some("pnpm dev --port $PORT \u{b7} in SHOP-19\u{2019}s worktree \u{b7} :4020");
        let words = |v: &TabView| (v.state.text.clone(), v.state.tone);

        let idle = tab_view(&run(RunState::NotStarted), false, HHMM);
        assert_eq!(idle.line.as_deref(), line);
        assert_eq!(words(&idle), ("Not running".into(), ToneView::Neutral));
        assert_eq!(idle.state.icon, IconName::Play);
        assert_eq!(idle.message, None, "the line already says what runs");
        assert_eq!(kinds(&idle), [ButtonKind::Run]);
        assert!(idle.buttons[0].primary);
        assert_eq!(idle.open_url, None);
        assert_eq!(
            idle.menu
                .iter()
                .map(|m| (m.id.as_str(), m.label.as_str()))
                .collect::<Vec<_>>(),
            [(MENU_EDIT_COMMAND, "Edit command")]
        );

        let mut unset = run(RunState::NotStarted);
        unset.command = String::new();
        let unset = tab_view(&unset, false, HHMM);
        assert_eq!(unset.line, None);
        assert_eq!(
            unset.message.as_deref(),
            Some("No run command yet. Run asks for the command that starts this project.")
        );
        assert_eq!(kinds(&unset), [ButtonKind::Run]);

        let starting = tab_view(&run(RunState::Starting), false, HHMM);
        assert_eq!(
            words(&starting),
            ("Starting\u{2026}".into(), ToneView::Progress)
        );
        assert_eq!(starting.open_url, None, "Open waits for the port");
        assert_eq!(kinds(&starting), [ButtonKind::Stop]);

        let up = tab_view(&run(RunState::Running), false, HHMM);
        assert_eq!(words(&up), ("Serving".into(), ToneView::Success));
        assert_eq!(
            up.open_url,
            Some(OpenUrlView {
                label: "Open http://localhost:4020".into(),
                url: "http://localhost:4020".into()
            })
        );
        assert_eq!(kinds(&up), [ButtonKind::Stop]);
        assert!(!up.buttons[0].primary);
        assert_eq!(up.note, None);

        let mut stopped = run(RunState::Stopped);
        stopped.stopped_by = Some(StopCause::You);
        let stopped = tab_view(&stopped, false, HHMM);
        assert_eq!(
            words(&stopped),
            ("Stopped by you at 11:48".into(), ToneView::Neutral)
        );
        assert_eq!(kinds(&stopped), [ButtonKind::Run]);
        assert_eq!(
            tab_view(&run(RunState::Stopped), false, HHMM).state.text,
            "Stopped \u{b7} exited 1 at 11:48"
        );

        let failed = tab_view(&run(RunState::FailedToStart), false, HHMM);
        assert_eq!(
            words(&failed),
            ("Failed to start \u{b7} exit 1".into(), ToneView::Danger)
        );
        assert_eq!(
            failed.message.as_deref(),
            Some(
                "pnpm exited after 3s. The command may be wrong for this project, or setup didn\u{2019}t finish."
            )
        );
        assert_eq!(kinds(&failed), [ButtonKind::Retry]);
        assert!(!failed.buttons[0].primary, "fixing the command comes first");
        assert_eq!(failed.menu[0].id, MENU_EDIT_COMMAND);

        let taken = tab_view(&run(RunState::PortInUse), false, HHMM);
        assert_eq!(
            words(&taken),
            ("Port 4020 is in use".into(), ToneView::Danger)
        );
        assert!(
            taken
                .message
                .as_deref()
                .unwrap()
                .starts_with("Another process is listening on 4020.")
        );
        assert_eq!(kinds(&taken), [ButtonKind::Retry, ButtonKind::CopyLsof]);
        assert!(taken.buttons[0].primary);
        assert_eq!(taken.buttons[1].copy.as_deref(), Some("lsof -i :4020"));

        let restarted = tab_view(&run(RunState::StoppedByRestart), false, HHMM);
        assert_eq!(
            restarted.state.text,
            "Stopped by restart \u{b7} was running at 11:48"
        );
        assert_eq!(kinds(&restarted), [ButtonKind::Run]);

        let mut backend = run(RunState::Running);
        backend.project_name = "billing-api".into();
        backend.open_url = None;
        let backend = tab_view(&backend, false, HHMM);
        assert_eq!(backend.open_url, None);
        assert_eq!(kinds(&backend), [ButtonKind::Stop]);
        assert_eq!(
            backend.note.as_deref(),
            Some("No Open URL set for billing-api, so there\u{2019}s no Open button.")
        );
    }

    #[test]
    fn the_processes_menu_lists_every_live_run() {
        let mut other = run(RunState::Running);
        other.project_name = "billing-api".into();
        other.key = "BILL-4".parse().unwrap();
        other.open_url = None;
        let view = processes_view(
            &[run(RunState::Running), other, run(RunState::Stopped)],
            61_000,
        );
        assert_eq!(view.title, "Run processes");
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0].key, "BILL-4");
        assert_eq!(view.rows[0].open, None, "no Open URL, no Open");
        assert_eq!(view.rows[1].open.as_deref(), Some("Open :4020"));
    }

    #[test]
    fn the_run_command_dialog_walks_its_five_steps() {
        let r = run(RunState::NotStarted);
        let mut m = RunCommandModel::new("SHOP", "shop-web", "Strong", Some(&r), "");
        let v = command_view(&m, "", None);
        assert_eq!(v.title, "What command runs shop-web?");
        let ask = v.ask.as_ref().unwrap();
        assert_eq!(
            (ask.label, ask.tooltip.as_str(), ask.note),
            (
                "Ask the agent",
                "Asks Noyan (Strong) to suggest a run command",
                "The agent looks at the repo and suggests a command."
            )
        );
        assert_eq!(ask_tooltip("Noyan"), "Asks Noyan to suggest a run command");
        assert!(!v.can_save);
        assert_eq!(v.save, "Save & start");
        assert!(m.ask());
        m.progress("Read(package.json)");
        let v = command_view(&m, "", None);
        assert!(v.ask.is_none());
        let thinking = v.thinking.unwrap();
        assert_eq!(thinking.title, "The agent is reading the repo\u{2026}");
        assert_eq!(thinking.lines, ["\u{b7} Read(package.json)"]);
        let fill = m.suggested(&Suggestion {
            command: "pnpm dev --port $PORT".into(),
            open_url: "http://localhost:$PORT".into(),
            why: "package.json has \"dev\".".into(),
        });
        let v = command_view(
            &m,
            "pnpm dev --port $PORT",
            fill.map(|(command, open_url)| FillView { command, open_url }),
        );
        assert_eq!(v.why.as_deref(), Some("package.json has \"dev\"."));
        assert_eq!(v.fill.unwrap().command, "pnpm dev --port $PORT");
        assert!(v.can_save);
        m.edited();
        m.saved();
        let v = command_view(&m, "pnpm dev --port $PORT --turbo", None);
        assert_eq!(
            v.saved.as_deref(),
            Some(
                "Saved for shop-web. Running SHOP-19 on :4020\u{2026} Change it later in project settings."
            )
        );
        assert!(!v.can_save);
        assert_eq!(v.repo, None, "one repo: no Repo choice (143)");
    }

    /// tuq 143: the Repo choice of a project with several repos, from a ticket that started before frontend was added
    /// and from the project; an existing app's repo shows locked.
    #[test]
    fn the_run_command_dialog_asks_which_repo_with_several() {
        use crate::view_models::run_command::RepoChoice;
        let repos = |frontend_missing: bool| {
            vec![
                RepoChoice {
                    id: "r-be".into(),
                    name: "backend".into(),
                    not_in_ticket: false,
                },
                RepoChoice {
                    id: "r-fe".into(),
                    name: "frontend".into(),
                    not_in_ticket: frontend_missing,
                },
            ]
        };
        let mut m =
            RunCommandModel::new("SHOP", "shop", "Strong", None, "").with_repos(repos(false), None);
        let v = command_view(&m, "pnpm dev", None);
        assert!(
            v.intro
                .starts_with("Runs in the repo\u{2019}s folder, in the ticket\u{2019}s copy of it")
        );
        let repo = v.repo.unwrap();
        assert_eq!(repo.label, "Repo");
        assert_eq!(repo.value, "Choose a repo\u{2026}");
        assert_eq!(repo.picked, None);
        assert!(repo.editable);
        assert_eq!(repo.hint, Some("Pick the repo this app belongs to."));
        assert_eq!(
            repo.items
                .iter()
                .map(|i| (i.label.as_str(), i.checked, i.disabled))
                .collect::<Vec<_>>(),
            [("backend", false, false), ("frontend", false, false)]
        );
        assert!(!v.can_save, "Save waits for the pick");
        m.pick_repo("r-fe");
        let v = command_view(&m, "pnpm dev", None);
        let repo = v.repo.unwrap();
        assert_eq!((repo.value.as_str(), repo.hint), ("frontend", None));
        assert!(repo.items[1].checked);
        assert!(v.can_save);

        let r = run(RunState::NotStarted);
        let m = RunCommandModel::new("SHOP", "shop", "Strong", Some(&r), "")
            .with_repos(repos(true), None);
        let repo = command_view(&m, "", None).repo.unwrap();
        assert_eq!(repo.value, "backend", "the one repo that can take it");
        assert!(repo.items[1].disabled);
        assert_eq!(
            repo.items[1].hint.as_deref(),
            Some("Not in SHOP-19: added after it started")
        );

        let m = RunCommandModel::new("SHOP", "shop", "Strong", None, "cargo run")
            .with_repos(repos(false), Some("r-be"));
        let repo = command_view(&m, "cargo run", None).repo.unwrap();
        assert_eq!(repo.value, "backend");
        assert!(!repo.editable, "an existing app keeps its repo");
        assert_eq!(repo.hint, Some("An app stays in its repo."));
    }

    #[test]
    fn the_shell_strip_and_its_stopped_state() {
        let session = SessionInfo {
            id: "sh1".into(),
            kind: SessionKind::Shell,
            project: "BILL".into(),
            ticket: Some("BILL-4".parse().unwrap()),
            state: SessionState::Ended,
            started_at: 0,
            ended_at: None,
            end_reason: Some(END_STOPPED_BY_RESTART.into()),
            tool: None,
            tool_session_id: None,
            model: None,
            agent: None,
            effort: None,
            model_ran: None,
            tuq_version: None,
            size: None,
        };
        let v = shell_view(
            ShellFacts {
                key: "BILL-4",
                worktree: Some("/w/billing-api/BILL-4"),
                ports: &[("app".to_owned(), 4004)],
                session: Some(&session),
                problem: None,
                keys: &crate::key_labels::fixtures::base(),
            },
            |_| "08:24".to_owned(),
        );
        assert_eq!(v.label, "Terminal \u{b7} not the agent");
        assert_eq!(v.port.as_deref(), Some("Run port \u{b7} $PORT=4004"));
        assert!(!v.live);
        assert_eq!(
            v.stopped.unwrap().title,
            "Stopped by restart \u{b7} was open at 08:24"
        );
        assert_eq!(v.hint, "Typing goes to the shell, not the agent");
        assert_eq!(v.leave.keys.as_deref(), Some("⌃`"));
    }

    /// KEY-08: "leave terminal" names the user's key for Terminals as it works inside a terminal: a recorded key,
    /// none once removed (its `g` `t` doesn't work there), the Windows/Linux terminal column.
    #[test]
    fn leave_terminal_shows_the_users_key_in_a_terminal() {
        use crate::key_labels::fixtures;
        let leave = |keys: &KeyLabels| {
            shell_view(
                ShellFacts {
                    key: "BILL-4",
                    worktree: None,
                    ports: &[],
                    session: None,
                    problem: None,
                    keys,
                },
                |_| String::new(),
            )
            .leave
            .keys
        };
        assert_eq!(
            leave(&fixtures::replaced("terminals", None, 0, "⌘T")).as_deref(),
            Some("⌘T")
        );
        assert_eq!(leave(&fixtures::removed("terminals", None, 0)), None);
        assert_eq!(leave(&fixtures::letters_off()).as_deref(), Some("⌃`"));
        assert_eq!(
            leave(&KeyLabels::base(crate::keymap::Platform::WinLinux)).as_deref(),
            Some("Ctrl+`")
        );
    }

    #[test]
    fn a_run_stopped_at_done_shows_a_toast() {
        let toast = stopped_toast(&otaq_core::protocol::Event::RunStopped {
            project: "SHOP".into(),
            key: "SHOP-19".parse().unwrap(),
            message: "Run stopped \u{b7} SHOP-19 is done".into(),
        })
        .unwrap();
        assert_eq!(toast.title, "Run stopped \u{b7} SHOP-19 is done");
        assert_eq!(toast.ticket.as_deref(), Some("SHOP-19"));
    }
}
