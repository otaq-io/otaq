//! The project's Settings page (`project_settings.view`): everything about this repository on one page in the
//! project's main area, opened from the view switch's Settings. A section list on the left (it follows the scroll
//! and jumps on a click) and one card per section, in this order: Flow (the strip, Export, Edit flow; drawn from
//! `settings.flow`, [`super::flow_settings`]), Repository (name, base branch, the flow's delivery, the PR provider,
//! the merge check), Run (the apps), Workspace (setup command, the variables the user sets, files to copy, ticket
//! resources, finished tickets, warm build), Notes for agents, Remove project. App settings (you and your machine)
//! are elsewhere, under the rail's gear.
//!
//! With several repos (133, 121; frame E2-A), Repos follows Flow: the repos with their folders and base branches and
//! which is the home, Mark as home and Remove on each, and Add repo; then a page per repo (`ProjectSection::Repo`),
//! listed under Repos, holding its name and folder until its own settings move there. A one-repo project's page is
//! today's, with a quiet "Add a repo…" at the end of its Repository card ([`View::add_repo`]).
//!
//! The rows are [`super::settings_page`]'s, and an edit goes through [`super::settings_page::edit_project`], except
//! Deliver as: the delivery is the flow's own setting, so changing it here writes a new flow version ([`deliver_as`]),
//! as the flow editor does. The PR provider is a fact of the repository, not of the flow: one line, detected from
//! the remote ([`provider`]).

use otaq_core::board::settings::{ProjectSettings, SettingProblem};
use otaq_core::board::snapshot::ProjectInfo;
use otaq_core::flow::model::{Delivers, Delivery, DeliveryMode};
use otaq_core::naming::PRODUCT_NAME;
use otaq_core::pr::provider::PrProvider;
use serde::Serialize;
use ts_rs::TS;

use crate::icons::IconName;
use crate::shell::tilde;
use crate::view_models::agents::and_list;
use crate::view_models::settings::problem_for;
use crate::view_models::settings_page::{
    AddRepoButton, ButtonAction, Choice, Control, Page, ProjectInputs, ProjectSection, RepoRow,
    Row, Section, app_rows, app_rows_in, env_vars_row, merge_check_row, multiline, row, text,
    ticket_resource_rows, warm_builds_row, warm_builds_row_in,
};

/// One entry of the section list on the left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ProjectSettingsNavItem")]
pub struct NavItem {
    pub id: ProjectSection,
    pub label: String,
}

/// The whole page (`project_settings.view`): the project's name and folder over the section list, the list, the
/// line under it, and the cards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ProjectSettingsView")]
pub struct View {
    pub key: String,
    pub name: String,
    /// "~/code/shop-web".
    pub path: String,
    pub nav: Vec<NavItem>,
    /// "App-wide settings (agents, notifications, appearance) are under the gear on the rail."
    pub app_settings: String,
    /// The cards, as a project page of rows (the Flow card's rows come from `settings.flow`).
    pub page: Page,
    /// A one-repo project's quiet "Add a repo…" at the end of the Repository card (frame FE); with several repos Add
    /// repo is in the Repos card instead, so this is `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub add_repo: Option<AddRepoButton>,
    /// With several repos: Repos → Shared docs, where the project's shared docs live (134; frames S-1, E2-A5), from
    /// [`super::repos_guide::shared_docs`]. `None` for one repo.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shared_docs: Option<super::repos_guide::SharedDocsView>,
}

/// The section list's words, in the page's order. A repo's page is listed by the repo's name.
pub fn nav_label(id: &ProjectSection) -> &'static str {
    match id {
        ProjectSection::Flow => "Flow",
        ProjectSection::Repos => "Repos",
        ProjectSection::Repo(_) => "",
        ProjectSection::Repository => "Repository",
        ProjectSection::Run => "Run",
        ProjectSection::Workspace => "Workspace",
        ProjectSection::ProjectNotes => "Notes for agents",
        ProjectSection::RemoveProject => "Remove project",
    }
}

pub const APP_SETTINGS_LINE: &str =
    "App-wide settings (agents, notifications, appearance) are under the gear on the rail.";

/// The page from the project's settings, its flow's delivery and the rest of [`ProjectInputs`].
pub fn view(input: &ProjectInputs) -> View {
    view_in_repos(input, &[])
}

/// One repo's settings for its page (137): the project's settings as they apply in that repo, and their problems.
pub struct RepoInputs<'a> {
    /// The repo's id.
    pub repo: &'a str,
    pub settings: &'a ProjectSettings,
    pub problems: &'a [SettingProblem],
}

/// [`view`] with each repo's own settings, for a project with several repos: each repo's page holds its setup command,
/// env files, apps, merge check and warm builds (137). A repo missing from `repos` shows empty settings.
pub fn view_in_repos(input: &ProjectInputs, repos: &[RepoInputs]) -> View {
    let page = page_in_repos(input, repos);
    let nav = match &page {
        Page::Project { sections, .. } => sections
            .iter()
            .map(|s| NavItem {
                id: s.id.clone(),
                label: match &s.id {
                    // A repo's page by its repo's name; Repositories with several repos.
                    ProjectSection::Repo(_) | ProjectSection::Repository => {
                        s.title.clone().unwrap_or_default()
                    }
                    other => nav_label(other).to_owned(),
                },
            })
            .collect(),
        Page::Global { .. } => Vec::new(),
    };
    View {
        key: input.info.key.clone(),
        name: input.info.name.clone(),
        path: tilde(&input.info.folder()),
        nav,
        app_settings: APP_SETTINGS_LINE.to_owned(),
        page,
        add_repo: (input.info.repos.len() <= 1).then(|| add_repo(ADD_A_REPO, ADD_A_REPO_HINT)),
        shared_docs: None,
    }
}

fn card(id: ProjectSection, intro: &str, rows: Vec<Row>) -> Section<ProjectSection> {
    Section {
        title: Some(nav_label(&id).to_owned()),
        id,
        intro: (!intro.is_empty()).then(|| intro.to_owned()),
        rows,
        note: None,
    }
}

/// The cards, in the page's order.
pub fn page(input: &ProjectInputs) -> Page {
    page_in_repos(input, &[])
}

/// [`page`] with each repo's own settings ([`view_in_repos`]). With several repos the project's cards keep only what is
/// the project's (137): Repository without the merge check, no Run card (apps are on the repos' pages), and Workspace with
/// the variables, ticket resources (with "Runs in") and finished tickets.
pub fn page_in_repos(input: &ProjectInputs, repo_inputs: &[RepoInputs]) -> Page {
    let (info, s, p) = (input.info, input.settings, input.problems);
    let several = info.repos.len() > 1;
    let flow = card(
        ProjectSection::Flow,
        "The stages every ticket goes through, and who works in each. Backlog and Done are fixed.",
        Vec::new(),
    );
    let mut repository_rows = vec![row(
        "name",
        "Name",
        "",
        text(&info.name, "Project name", false, None),
    )];
    // With several repos each repo's base branch is on its page.
    if let [only] = info.repos.as_slice() {
        repository_rows.push(base_branch_row(only, None));
    }
    // With several repos each merges into its own base branch, named here ("Merge into main in backend, develop
    // in frontend"), and each repo's page says its own origin (137).
    repository_rows.push(delivery_row_into(
        input.delivery,
        &crate::view_models::ticket_repos::project_into(&info.repos),
    ));
    repository_rows.push(provider_row());
    // With several repos the merge check is each repo's, on its page (137).
    if !several {
        repository_rows.push(merge_check_row(s, p));
    }
    let mut repository = card(
        ProjectSection::Repository,
        if several {
            "Where agents start and how work leaves."
        } else {
            "Where agents start, how work leaves, and what runs before a merge."
        },
        repository_rows,
    );
    // With several repos the card speaks of them all (0.4 regression issue 5); one repo's card is today's (121).
    if several {
        repository.title = Some(REPOSITORIES.to_owned());
    }
    // A one-repo project whose repo another project has too says so under its name (138).
    if let Some(folder) = shared_folder_row(info) {
        repository.rows.insert(1, folder);
    }
    let run = card(
        ProjectSection::Run,
        "How a ticket\u{2019}s copy of your app starts, for you and for the checkers.",
        app_rows(s, p, input.tool_connected, input.project_agent),
    );
    let workspace = if several {
        card(
            ProjectSection::Workspace,
            SHARED_WORKSPACE_INTRO,
            shared_workspace_rows(info, s, p),
        )
    } else {
        card(
            ProjectSection::Workspace,
            "What each ticket\u{2019}s own copy of the repo gets before its agent starts.",
            workspace_rows(info, s, p, input),
        )
    };
    let notes = card(
        ProjectSection::ProjectNotes,
        &format!("Every agent working on {} reads these first.", info.name),
        vec![row(
            "project_notes",
            "Notes",
            "Added to every agent\u{2019}s instructions here, whatever stage it runs.",
            multiline(
                &s.project_notes,
                "Notes for every agent here, e.g. \u{201c}Run the tests with make test.\u{201d}",
            ),
        )],
    );
    let remove = card(
        ProjectSection::RemoveProject,
        "",
        vec![row(
            "",
            "Remove project",
            format!(
                "Removes {} from {PRODUCT_NAME}: its tickets, copies and branches made by {PRODUCT_NAME}. Your {} \
                 and your own branches aren\u{2019}t touched.",
                info.name,
                // With several repos (0.4 regression issue 5).
                if several { "repos" } else { "repository" }
            ),
            Control::Button {
                label: format!("Remove {}\u{2026}", info.name),
                icon: IconName::Trash2,
                destructive: true,
                action: ButtonAction::RemoveProject,
            },
        )],
    );
    let mut sections = vec![flow];
    // With several repos, the list and a page per repo come after the flow (frame E2-A); a one-repo project's page is
    // today's.
    if several {
        sections.push(repos_card(info));
        sections.extend(info.repos.iter().map(|repo| {
            let own = repo_inputs.iter().find(|r| r.repo == repo.id);
            repo_page(info, repo, own, input)
        }));
        sections.extend([repository, workspace, notes, remove]);
    } else {
        sections.extend([repository, run, workspace, notes, remove]);
    }
    Page::Project {
        key: info.key.clone(),
        title: info.name.clone(),
        intro: String::new(),
        sections,
    }
}

/// The Repository card's title with several repos (0.4 regression issue 5).
pub const REPOSITORIES: &str = "Repositories";

/// Add repo's words with several repos (the Repos card) and with one (the Repository card's quiet line).
pub const ADD_REPO: &str = "Add repo\u{2026}";
pub const ADD_REPO_HINT: &str =
    "Pick any git repository on your machine, even one in another project.";
pub const ADD_A_REPO: &str = "Add a repo\u{2026}";
pub const ADD_A_REPO_HINT: &str = "For a product kept in several repos.";
pub const REPO_PICKER_TITLE: &str = "Choose a git repository";
pub const REPOS_INTRO: &str =
    "Agents see every repo. Each repo\u{2019}s own settings are on its page.";
pub const MARK_HOME: &str = "Mark as home";
pub const UNMARK_HOME: &str = "Not the home";

fn add_repo(label: &str, hint: &str) -> AddRepoButton {
    AddRepoButton {
        label: label.to_owned(),
        hint: hint.to_owned(),
        picker_title: REPO_PICKER_TITLE.to_owned(),
    }
}

/// Repos (133, 121; frame E2-A S-1): each repo's folder, base branch and whether it is the home, with Mark as home
/// (or Not the home) and Remove; then Add repo. Tickets that started keep the repos they started with.
fn repos_card(info: &ProjectInfo) -> Section<ProjectSection> {
    let repos = info
        .repos
        .iter()
        .map(|r| RepoRow {
            id: r.id.clone(),
            name: r.name.clone(),
            folder: tilde(&r.path),
            base_branch: r.base_branch.clone(),
            home: r.home.then(|| "home".to_owned()),
            home_action: if r.home { UNMARK_HOME } else { MARK_HOME }.to_owned(),
            remove: "Remove\u{2026}".to_owned(),
            remove_label: format!("Remove {}", r.name),
            also_in: (!r.also_in.is_empty()).then(|| format!("also in {}", and_list(&r.also_in))),
        })
        .collect();
    card(
        ProjectSection::Repos,
        REPOS_INTRO,
        vec![row(
            "",
            "",
            "",
            Control::Repos {
                columns: vec!["Repo".into(), "Folder".into(), "Base branch".into()],
                repos,
                add: add_repo(ADD_REPO, ADD_REPO_HINT),
            },
        )],
    )
}

/// A repo's own page (137; frames E2-A1, E2-A2), listed under Repos: its folder, then what runs in its folder or
/// names its files: the setup command, env files, apps (each named: names are unique across the project), merge check
/// and warm builds. Its edits are the repo's (`project_settings.edit` with the repo). Without `own` (no settings read)
/// its rows are empty.
fn repo_page(
    info: &ProjectInfo,
    repo: &otaq_core::repos::RepoInfo,
    own: Option<&RepoInputs>,
    input: &ProjectInputs,
) -> Section<ProjectSection> {
    let home = repo.home.then(|| {
        format!(
            "{} is the project\u{2019}s home: its own files are the shared ones.",
            repo.name
        )
    });
    let description = [home, also_in_note(repo)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    let empty = ProjectSettings::default();
    let (s, p) = own.map_or((&empty, &[][..]), |o| (o.settings, o.problems));
    let mut rows = vec![
        row(
            "",
            "Folder",
            description,
            Control::Value {
                text: tilde(&repo.path),
                mono: true,
                boxed: false,
            },
        ),
        base_branch_row(repo, Some(&repo.name)),
        row(
            "setup_command",
            "Setup command",
            repo_setup_help(&repo.name),
            text(
                &s.setup_command,
                "none \u{2014} e.g. pnpm install",
                true,
                problem_for(p, "setup_command"),
            ),
        ),
        Row {
            label: "Env files".to_owned(),
            description: format!(
                "Copied from {}\u{2019}s folder into each ticket\u{2019}s copy, like .env.local. Never committed; \
                 {PRODUCT_NAME} never reads or shows what\u{2019}s in them.",
                repo.name
            ),
            ..files_to_copy_row(s, p)
        },
    ];
    // With no app yet, the run command row has Ask the agent, as a one-repo project's has: the dialog opens with this
    // repo chosen (143 refined, 0.4 regression issue 7).
    rows.extend(app_rows_in(
        s,
        p,
        input.tool_connected,
        input.project_agent,
        true,
    ));
    rows.push(merge_check_row(s, p));
    rows.push(warm_builds_row_in(info, Some(&repo.name), s, input.warm));
    Section {
        id: ProjectSection::Repo(repo.id.clone()),
        title: Some(repo.name.clone()),
        intro: Some(format!(
            "These run in {}\u{2019}s folder, in every ticket\u{2019}s copy of it.",
            repo.name
        )),
        rows,
        note: None,
    }
}

/// The field of a repo server's switch on its repo's page: `mcp_servers.<its own name>` (140).
pub const MCP_SERVER_FIELD: &str = "mcp_servers.";

/// The server a repo page's edit of `field` switches (`mcp_servers.db` → `db`), if it is one.
pub fn mcp_server_of(field: &str) -> Option<&str> {
    field
        .strip_prefix(MCP_SERVER_FIELD)
        .filter(|name| !name.is_empty())
}

/// A repo's MCP servers (140; frame E2-A1) at the end of its page, after warm builds: a row that says what they are,
/// then one per server ("db", "from backend/.mcp.json · in a session: backend-db") with its switch, on by default. The
/// home's servers load as each tool loads them, as agents start in it, so its page only says so. A page not in `view`
/// (one repo) gets nothing.
pub fn add_mcp_servers(
    view: &mut View,
    repo: &otaq_core::repos::RepoInfo,
    servers: &[otaq_core::protocol::RepoMcpServer],
) {
    let Page::Project { sections, .. } = &mut view.page else {
        return;
    };
    let Some(section) = sections
        .iter_mut()
        .find(|s| s.id == ProjectSection::Repo(repo.id.clone()))
    else {
        return;
    };
    let name = &repo.name;
    let (description, none) = if repo.home {
        (
            format!(
                "{name} is the home: agents start in it, so its own servers load as each tool loads them."
            ),
            "",
        )
    } else {
        (
            format!(
                "{name}\u{2019}s own servers start in its folder for every ticket, named after it. On by default."
            ),
            if servers.is_empty() { "None" } else { "" },
        )
    };
    section.rows.push(row(
        "",
        "MCP servers",
        description,
        Control::Note {
            text: none.to_owned(),
        },
    ));
    if repo.home {
        return;
    }
    for server in servers {
        section.rows.push(row(
            &format!("{MCP_SERVER_FIELD}{}", server.server),
            &server.server,
            format!(
                "from {} \u{b7} in a session: {}",
                and_list(&server.sources),
                server.name
            ),
            Control::Toggle { on: server.on },
        ));
    }
}

/// Where else a repo is (138): "frontend is also in SHOP. Each project keeps its own settings and tickets." `None` for a
/// repo only this project has. A note: nothing is linked or shared between the projects.
fn also_in_note(repo: &otaq_core::repos::RepoInfo) -> Option<String> {
    (!repo.also_in.is_empty()).then(|| {
        format!(
            "{} is also in {}. Each project keeps its own settings and tickets.",
            repo.name,
            and_list(&repo.also_in)
        )
    })
}

/// The Base branch row: a one-repo project's on its Repository card, as always; with several repos, each repo's on its
/// page (`repo` set), saved for that repo alone.
fn base_branch_row(repo: &otaq_core::repos::RepoInfo, on_page: Option<&str>) -> Row {
    row(
        "base_branch",
        "Base branch",
        match on_page {
            Some(name) => format!("Agents start here in {name}; its work merges here."),
            None => "Agents start here; work merges here.".to_owned(),
        },
        Control::Branch {
            value: repo.base_branch.clone(),
            repo: on_page.map(|_| repo.id.clone()),
            search: crate::view_models::menu::MenuSearch::branches(),
        },
    )
}

/// The PR provider row: the repository's `origin`, and how its tool stands here; with several repos, each repo's
/// ([`providers`]).
fn provider_row() -> Row {
    row(
        "",
        PROVIDER_LABEL,
        "Providers are set up once per computer, in Settings → Git & pull requests.",
        Control::Provider,
    )
}

/// The one-repo Repository card's Folder row, only for a repo other projects have too (138; frame FE): its folder
/// and [`also_in_note`]. A repo only this project has gets no row: today's card.
fn shared_folder_row(info: &ProjectInfo) -> Option<Row> {
    let [repo] = info.repos.as_slice() else {
        return None;
    };
    let note = also_in_note(repo)?;
    Some(row(
        "",
        "Folder",
        note,
        Control::Value {
            text: tilde(&repo.path),
            mono: true,
            boxed: false,
        },
    ))
}

/// A repo page's Setup command help (DESIGN-AGENT-FOLLOWUP-3 §7): "Runs in backend's folder when a ticket starts."
pub fn repo_setup_help(repo: &str) -> String {
    format!("Runs in {repo}\u{2019}s folder when a ticket starts.")
}

/// The Workspace card's intro with several repos: only what every repo shares is here (137).
pub const SHARED_WORKSPACE_INTRO: &str =
    "What every agent gets, in every repo. Each repo\u{2019}s own setup is on its page.";

/// "Runs in" (137; frame E2-A4): the repo ticket resources' commands run in.
pub const RUNS_IN_LABEL: &str = "Runs in";

/// Workspace with several repos (137; frame E2-A4): the variables the user sets (in every repo), ticket resources with
/// the repo their commands run in (the first repo by default), and finished tickets.
fn shared_workspace_rows(
    info: &ProjectInfo,
    s: &ProjectSettings,
    p: &[SettingProblem],
) -> Vec<Row> {
    let runs_in = s
        .resources_run_in
        .as_deref()
        .filter(|id| info.repos.iter().any(|r| r.id == *id))
        .unwrap_or_else(|| info.one_repo().id.as_str());
    let mut rows = vec![
        Row {
            description: format!(
                "Set in everything {PRODUCT_NAME} starts, in every repo. A repo\u{2019}s own values go in its env \
                 files."
            ),
            ..env_vars_row(s, p)
        },
        row(
            "resources_run_in",
            RUNS_IN_LABEL,
            format!(
                "Ticket resources are one per ticket, shared by every repo. Create, Remove and Template refresh run \
                 in this repo; schema paths are its own. {}, {} and {} are set in every repo.",
                otaq_core::naming::db_name_env_var(),
                otaq_core::naming::db_template_env_var(),
                otaq_core::naming::resource_dir_env_var(),
            ),
            Control::Select {
                choices: info
                    .repos
                    .iter()
                    .map(|r| Choice {
                        id: r.id.clone(),
                        label: r.name.clone(),
                    })
                    .collect(),
                value: runs_in.to_owned(),
            },
        ),
    ];
    rows.extend(ticket_resource_rows(s, p));
    rows.push(finished_tickets_row(s));
    rows
}

/// "Finished tickets": Let finished tickets answer (d0030).
fn finished_tickets_row(s: &ProjectSettings) -> Row {
    row(
        "let_finished_tickets_answer",
        "Finished tickets",
        format!(
            "Let finished tickets answer questions about their work: when an agent asks a Done ticket something, \
             {PRODUCT_NAME} resumes its session answer-only (it changes nothing). Off: those questions come to you."
        ),
        Control::Toggle {
            on: s.let_finished_tickets_answer,
        },
    )
}

/// Remove repo's question (133; frame E2-A S-3), asked once the service says no open ticket changed the repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "RemoveRepoDialog")]
pub struct RemoveRepoDialog {
    pub repo: String,
    /// "Remove frontend from shop?"
    pub title: String,
    pub text: String,
    /// "Tickets already running keep the repos they started with."
    pub note: String,
    pub cancel: String,
    /// "Remove frontend".
    pub confirm: String,
}

pub fn remove_repo_dialog(project: &str, repo: &otaq_core::repos::RepoInfo) -> RemoveRepoDialog {
    RemoveRepoDialog {
        repo: repo.id.clone(),
        title: format!("Remove {} from {project}?", repo.name),
        text: if repo.also_in.is_empty() {
            format!(
                "No open ticket in {project} changed it. Tickets that start from now on won\u{2019}t see it. Its folder \
                 and branches aren\u{2019}t touched."
            )
        } else {
            // A repo other projects have too (138; frame E2-A S-3): their use of it stays as it is.
            let others = repo
                .also_in
                .iter()
                .map(|key| format!("{key}\u{2019}s"))
                .collect::<Vec<_>>();
            format!(
                "No open ticket in {project} changed it. Tickets that start from now on won\u{2019}t see it. Its folder, \
                 branches, and {} use of it aren\u{2019}t touched.",
                and_list(&others)
            )
        },
        note: "Tickets already running keep the repos they started with.".to_owned(),
        cancel: "Cancel".to_owned(),
        confirm: format!("Remove {}", repo.name),
    }
}

/// Why Add repo refused a folder, as the page says it: a folder that isn't a git repo is named the way the user knows
/// it (`~/Downloads`); the other refusals read as the service wrote them.
pub fn add_repo_refused(code: Option<&str>, message: &str, folder: &str) -> String {
    if code == Some(otaq_core::board::Refusal::NotAGitRepo.as_str()) {
        return format!(
            "{} isn\u{2019}t a git repository. Choose a folder that has one, or run git init in it first.",
            tilde(folder)
        );
    }
    message.to_owned()
}

/// Workspace: the setup command, the variables the user sets (none are read from env files), the files to copy
/// (named, never read or shown), the ticket resources, finished tickets and the warm build.
fn workspace_rows(
    info: &ProjectInfo,
    s: &ProjectSettings,
    p: &[SettingProblem],
    input: &ProjectInputs,
) -> Vec<Row> {
    let mut rows = vec![
        row(
            "setup_command",
            "Setup command",
            "Runs once in each new copy, before the agent starts.",
            text(
                &s.setup_command,
                "none \u{2014} e.g. pnpm install",
                true,
                problem_for(p, "setup_command"),
            ),
        ),
        env_vars_row(s, p),
        files_to_copy_row(s, p),
    ];
    rows.extend(ticket_resource_rows(s, p));
    rows.push(finished_tickets_row(s));
    rows.push(warm_builds_row(info, s, input.warm));
    rows
}

/// "Files to copy": `.env.local` and the like, copied into each copy by name. Otaq never reads them or shows what's
/// in them.
fn files_to_copy_row(s: &ProjectSettings, p: &[SettingProblem]) -> Row {
    use crate::view_models::settings::env_file_problem;
    use crate::view_models::settings_page::EnvFileRow;
    row(
        "env_files",
        "Files to copy",
        format!(
            "Copied from your folder into each copy, like .env.local. Never committed; {PRODUCT_NAME} never reads \
             or shows what\u{2019}s in them."
        ),
        Control::EnvFiles {
            rows: s
                .env_files
                .iter()
                .map(|f| EnvFileRow {
                    value: f.clone(),
                    problem: env_file_problem(p, f),
                })
                .collect(),
            add_placeholder: "Add file".into(),
            remove_label: "Remove file".into(),
        },
    )
}

/// Deliver as's fields.
pub const DELIVERS_FIELD: &str = "delivery.delivers";
pub const MODE_FIELD: &str = "delivery.mode";
/// The delivery's model (Edit flow's Done panel, UX-69): it writes the message and opens the PR. `default`, a tool or
/// `tool:model`.
pub const MODEL_FIELD: &str = "delivery.model";
/// The skill the delivery opens a PR with (Edit flow's Done panel): the user's own Open PR skill, else Otaq's.
pub const SKILL_FIELD: &str = "delivery.skill";
pub const DELIVERY_LABEL: &str = "Delivery";
pub const DELIVERY_NOTE: &str =
    "This is the flow\u{2019}s setting: changing it here changes the flow, and the flow file.";
pub const EITHER_NOTE: &str = "With Either, you choose at Approve.";
pub const PROVIDER_LABEL: &str = "Pull requests through";

/// The Delivery row: the flow's `delivery:` shown as the flow's own (Merge into <base> · Pull request · Either; On
/// Approve · Automatically). Either is chosen at your click, so with Either the modes stay on On Approve, switched off,
/// and a line says why. A flow that doesn't read
/// shows why instead.
pub fn delivery_row(delivery: Option<&Delivery>, base: &str) -> Row {
    delivery_row_into(delivery, &format!("into {base}"))
}

/// [`delivery_row`] with where a local merge goes as a phrase: "into main", or with several repos on different bases
/// "into main in backend, develop in frontend" (the choice reads "Merge into main in backend, develop in frontend").
pub fn delivery_row_into(delivery: Option<&Delivery>, into: &str) -> Row {
    let description = "How work leaves the flow.";
    let Some(d) = delivery else {
        return row(
            "",
            DELIVERY_LABEL,
            description,
            Control::Note {
                text: "The flow doesn\u{2019}t read: open Edit flow to fix it.".to_owned(),
            },
        );
    };
    let choice = |id: &str, label: &str| Choice {
        id: id.to_owned(),
        label: label.to_owned(),
    };
    let either = d.delivers == Delivers::Either;
    row(
        "delivery",
        DELIVERY_LABEL,
        description,
        Control::Delivery {
            delivers: vec![
                choice("local", &format!("Merge {into}")),
                choice("pr", "Pull request"),
                choice("either", "Either"),
            ],
            delivers_value: delivers_id(d.delivers).to_owned(),
            modes: vec![
                choice("click", "On Approve"),
                choice("automatic", "Automatically"),
            ],
            mode_value: d.mode.as_str().to_owned(),
            modes_off: either,
            either: either.then(|| EITHER_NOTE.to_owned()),
            note: DELIVERY_NOTE.to_owned(),
        },
    )
}

fn delivers_id(d: Delivers) -> &'static str {
    match d {
        Delivers::Local => "local",
        Delivers::Pr => "pr",
        Delivers::Either => "either",
    }
}

/// The flow's delivery with Deliver as's edit `field` = `value` (`delivery.delivers`: local / pr / either;
/// `delivery.mode`: click / automatic). A local merge opens no PR, so it drops the PR's skill but keeps the agent, which
/// writes its squash message (and opens the PR again on a later switch back); Either is chosen at your click, so
/// picking it sets On Approve, and Automatically isn't offered with it. `delivery.agent` names the delivery's agent
/// (empty: none, only for a local merge, which then uses Otaq's plain message); `delivery.skill` the skill it opens a PR
/// with (empty: Otaq's own `open-pr`).
pub fn deliver_as(delivery: &Delivery, field: &str, value: &str) -> Result<Delivery, String> {
    let mut out = delivery.clone();
    match field {
        DELIVERS_FIELD => {
            out.delivers = match value {
                "local" => Delivers::Local,
                "pr" => Delivers::Pr,
                "either" => Delivers::Either,
                other => return Err(format!("not a delivery: {other}")),
            };
            if out.delivers == Delivers::Local {
                out.skill = None;
            }
            if out.delivers == Delivers::Either {
                out.mode = DeliveryMode::Click;
            }
        }
        MODE_FIELD => {
            out.mode = match value {
                "click" => DeliveryMode::Click,
                "automatic" => DeliveryMode::Automatic,
                other => return Err(format!("not a delivery mode: {other}")),
            };
            if out.mode == DeliveryMode::Automatic && out.delivers == Delivers::Either {
                return Err(
                    "Either is chosen at your click: pick Merge or Pull request to deliver automatically".to_owned(),
                );
            }
        }
        MODEL_FIELD => {
            let model = value.trim();
            if model.is_empty() && out.can_open_pr() {
                return Err(
                    "A delivery that opens a PR needs a model to write and open it".to_owned(),
                );
            }
            if !model.is_empty() {
                otaq_core::agents::AgentModel::parse(model)?;
            }
            out.who.model = (!model.is_empty()).then(|| model.to_owned());
        }
        SKILL_FIELD => {
            let name = value.trim().trim_start_matches(['/', '$']);
            if !out.can_open_pr() {
                return Err("A local merge opens no PR, so it has no PR skill".to_owned());
            }
            out.skill = (!name.is_empty()).then(|| name.to_owned());
        }
        other => return Err(format!("unknown setting: {other}")),
    }
    Ok(out)
}

/// Whether `field` is one of Deliver as's: the flow's, not the project's settings.
pub fn is_delivery_field(field: &str) -> bool {
    field == DELIVERS_FIELD || field == MODE_FIELD
}

/// How the provider line looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ProviderLook")]
pub enum ProviderLook {
    Ready,
    Attention,
    NotDetected,
}

/// The Repository card's PR provider line (`settings.provider`): "GitHub · acme/shop-web", with how its tool
/// stands on this computer and "Set up…" when it isn't ready here. Detected from the remote: a fact of the
/// repository, not a setting and not the flow's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "SettingsProvider")]
pub struct ProviderView {
    /// "GitHub · acme/shop-web"; "None detected" when no provider matches the remote.
    pub line: String,
    /// "gh: signed in", "gh isn't installed", "origin is git.acme.internal/web/handbook".
    pub status: String,
    pub icon: IconName,
    pub look: ProviderLook,
    /// "Set up…" when the provider's tool isn't ready on this computer: it opens app Settings where it is set up.
    pub set_up: Option<String>,
}

pub const SET_UP: &str = "Set up\u{2026}";

/// The provider line of a project with several repos (137): each repo's own, named, from its own `origin`:
/// "backend: GitHub · acme/backend · frontend: GitHub · acme/frontend". The status is the one every repo shares
/// ("gh: signed in"), else each repo's, named; the look and Set up… are the worst repo's. A repo without an origin is
/// named in its own words: "frontend has no origin remote", and "No repo has an origin remote" when none has one
/// (0.4 regression issue 5).
pub fn providers(each: &[(&str, Option<&PrProvider>)]) -> ProviderView {
    let no_origin =
        |p: &Option<&PrProvider>| p.is_some_and(|p| p.provider.is_none() && p.remote.is_none());
    let views: Vec<(&str, ProviderView)> =
        each.iter().map(|(name, p)| (*name, provider(*p))).collect();
    let Some((_, first)) = views.first() else {
        return provider(None);
    };
    let line = views
        .iter()
        .map(|(name, v)| format!("{name}: {}", v.line))
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let status = if each.iter().all(|(_, p)| no_origin(p)) {
        "No repo has an origin remote".to_owned()
    } else if views.iter().all(|(_, v)| v.status == first.status) {
        first.status.clone()
    } else {
        views
            .iter()
            .zip(each)
            .filter(|((_, v), _)| !v.status.is_empty())
            .map(|((name, v), (_, p))| {
                if no_origin(p) {
                    format!("{name} has no origin remote")
                } else {
                    format!("{name}: {}", v.status)
                }
            })
            .collect::<Vec<_>>()
            .join(" \u{b7} ")
    };
    let rank = |look: &ProviderLook| match look {
        ProviderLook::Ready => 0,
        ProviderLook::NotDetected => 1,
        ProviderLook::Attention => 2,
    };
    let worst = views
        .iter()
        .map(|(_, v)| v)
        .max_by_key(|v| rank(&v.look))
        .unwrap_or(first);
    ProviderView {
        line,
        status,
        icon: worst.icon,
        look: worst.look,
        set_up: views.iter().find_map(|(_, v)| v.set_up.clone()),
    }
}

/// The provider line from what was detected; `None` while it is being checked.
pub fn provider(detected: Option<&PrProvider>) -> ProviderView {
    let Some(p) = detected else {
        return ProviderView {
            line: "Checking\u{2026}".to_owned(),
            status: String::new(),
            icon: IconName::CircleDashed,
            look: ProviderLook::Attention,
            set_up: None,
        };
    };
    let Some(provider) = p.provider else {
        return ProviderView {
            line: "None detected".to_owned(),
            status: match &p.remote {
                Some(remote) => format!("origin is {remote}: no GitHub or Azure DevOps repository"),
                None => "This repository has no origin remote".to_owned(),
            },
            icon: IconName::CircleQuestionMark,
            look: ProviderLook::NotDetected,
            set_up: None,
        };
    };
    let repo = p.remote.as_deref().map(repository_path).unwrap_or_default();
    let line = if repo.is_empty() {
        provider.name().to_owned()
    } else {
        format!("{} \u{b7} {repo}", provider.name())
    };
    let cli = provider.tool().command();
    let (status, ready) = match (p.cli_found, p.logged_in) {
        (false, _) => (format!("{cli} isn\u{2019}t installed"), false),
        (true, Some(true)) => (format!("{cli}: signed in"), true),
        (true, Some(false)) => (format!("{cli}: not signed in"), false),
        (true, None) => (format!("{cli}: sign-in unknown"), false),
    };
    ProviderView {
        line,
        status,
        icon: if ready {
            IconName::CircleCheck
        } else {
            IconName::TriangleAlert
        },
        look: if ready {
            ProviderLook::Ready
        } else {
            ProviderLook::Attention
        },
        set_up: (!ready).then(|| SET_UP.to_owned()),
    }
}

/// "acme/shop-web" from "github.com/acme/shop-web": the remote without its host.
fn repository_path(remote: &str) -> String {
    remote
        .split_once('/')
        .map_or(remote, |(_, path)| path)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use otaq_core::board::settings::GlobalSettings;
    use otaq_core::pr::provider::Provider;

    fn info() -> ProjectInfo {
        ProjectInfo {
            key: "SHOP".into(),
            name: "shop-web".into(),
            repos: vec![otaq_core::repos::RepoInfo::at("/code/shop-web", "main")],
            agents_working: 0,
            needs_you: 0,
            paused_since: None,
            paused_by: None,
        }
    }

    fn page_of(delivery: Option<&Delivery>) -> View {
        let settings = ProjectSettings::default();
        let global = GlobalSettings::default();
        view(&ProjectInputs {
            info: &info(),
            settings: &settings,
            problems: &[],
            global: &global,
            warm: None,
            project_agent: "Noyan",
            tool_connected: true,
            delivery,
        })
    }

    fn sections(v: &View) -> &[Section<ProjectSection>] {
        match &v.page {
            Page::Project { sections, .. } => sections,
            Page::Global { .. } => panic!("a project page"),
        }
    }

    #[test]
    fn the_page_has_its_cards_in_order_with_the_section_list() {
        let v = page_of(Some(&Delivery::default()));
        let labels: Vec<&str> = v.nav.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Flow",
                "Repository",
                "Run",
                "Workspace",
                "Notes for agents",
                "Remove project"
            ]
        );
        assert_eq!(v.path, "/code/shop-web");
        let repository: Vec<&str> = sections(&v)[1]
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(
            repository,
            [
                "Name",
                "Base branch",
                "Delivery",
                "Pull requests through",
                "Merge check \u{b7} optional"
            ]
        );
        let workspace: Vec<&str> = sections(&v)[3]
            .rows
            .iter()
            .map(|r| r.field.as_str())
            .collect();
        assert_eq!(workspace[..3], ["setup_command", "env_vars", "env_files"]);
        assert!(workspace.contains(&"resource_create"));
        assert_eq!(
            workspace[workspace.len() - 2..],
            ["let_finished_tickets_answer", "warm_builds"]
        );
        assert_eq!(sections(&v)[1].title.as_deref(), Some("Repository"));
    }

    fn repo(id: &str, path: &str, base: &str, home: bool) -> otaq_core::repos::RepoInfo {
        otaq_core::repos::RepoInfo {
            id: id.into(),
            home,
            ..otaq_core::repos::RepoInfo::at(path, base)
        }
    }

    /// Two repos on different bases: no project-wide Base branch; each repo's page has its own, which edits that repo;
    /// Delivery names each repo's target; the header shows the home's folder, else the one the repos share.
    #[test]
    fn with_two_repos_each_repo_page_has_its_own_base_branch() {
        let info = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop/backend", "main", false),
                repo("r2", "/code/shop/frontend", "develop", false),
            ],
            ..info()
        };
        let settings = ProjectSettings::default();
        let global = GlobalSettings::default();
        let v = view(&ProjectInputs {
            info: &info,
            settings: &settings,
            problems: &[],
            global: &global,
            warm: None,
            project_agent: "Noyan",
            tool_connected: true,
            delivery: Some(&Delivery::default()),
        });
        let all = sections(&v);
        let repository = all
            .iter()
            .find(|s| s.id == ProjectSection::Repository)
            .unwrap();
        assert!(repository.rows.iter().all(|r| r.field != "base_branch"));
        let Some(Control::Delivery { delivers, .. }) = repository
            .rows
            .iter()
            .find(|r| r.field == "delivery")
            .map(|r| &r.control)
        else {
            panic!("a Delivery row")
        };
        assert_eq!(
            delivers[0].label,
            "Merge into main in backend, develop in frontend"
        );
        for (id, base) in [("r1", "main"), ("r2", "develop")] {
            let page = all
                .iter()
                .find(|s| s.id == ProjectSection::Repo(id.into()))
                .unwrap();
            let row = page.rows.iter().find(|r| r.field == "base_branch").unwrap();
            assert!(
                matches!(&row.control, Control::Branch { value, repo: Some(r), .. } if value == base && r == id),
                "{:?}",
                row.control
            );
        }
        // The folder the repos share is built from their path parts: the platform's separator.
        assert_eq!(
            v.path,
            "/code/shop".replace('/', std::path::MAIN_SEPARATOR_STR)
        );
        let home = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop/backend", "main", false),
                repo("r2", "/code/shop", "develop", true),
            ],
            ..info.clone()
        };
        assert_eq!(view_of(&home).path, "/code/shop");
        // One repo: the Repository card's Base branch, for the project.
        let one = view_of(&super::tests::info());
        let repository = sections(&one)
            .iter()
            .find(|s| s.id == ProjectSection::Repository)
            .unwrap();
        assert!(repository.rows.iter().any(|r| matches!(
            &r.control,
            Control::Branch { value, repo: None, .. } if value == "main"
        )));
    }

    fn view_of(info: &ProjectInfo) -> View {
        let settings = ProjectSettings::default();
        let global = GlobalSettings::default();
        view(&ProjectInputs {
            info,
            settings: &settings,
            problems: &[],
            global: &global,
            warm: None,
            project_agent: "Noyan",
            tool_connected: true,
            delivery: None,
        })
    }

    #[test]
    fn a_one_repo_project_gets_a_quiet_add_a_repo_and_no_repos_card() {
        let v = page_of(None);
        assert!(
            !v.nav
                .iter()
                .any(|n| matches!(n.id, ProjectSection::Repo(_) | ProjectSection::Repos))
        );
        let add = v.add_repo.expect("Add a repo");
        assert_eq!(
            (add.label.as_str(), add.hint.as_str()),
            (ADD_A_REPO, ADD_A_REPO_HINT)
        );
    }

    #[test]
    fn several_repos_are_listed_with_the_home_and_get_a_page_each() {
        let info = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop", "main", true),
                repo("r2", "/code/shop/backend", "main", false),
                repo("r3", "/code/shop/frontend", "develop", false),
            ],
            ..info()
        };
        let v = view_of(&info);
        let nav: Vec<(&str, bool)> = v
            .nav
            .iter()
            .map(|n| (n.label.as_str(), matches!(n.id, ProjectSection::Repo(_))))
            .collect();
        assert_eq!(
            nav,
            [
                ("Flow", false),
                ("Repos", false),
                ("shop", true),
                ("backend", true),
                ("frontend", true),
                // With several repos the card speaks of them all (0.4 regression issue 5).
                ("Repositories", false),
                // The apps are on each repo's page (137): no Run card.
                ("Workspace", false),
                ("Notes for agents", false),
                ("Remove project", false),
            ]
        );
        assert_eq!(v.nav[3].id, ProjectSection::Repo("r2".into()));
        assert_eq!(v.add_repo, None);

        let repos = &sections(&v)[1];
        assert_eq!(repos.intro.as_deref(), Some(REPOS_INTRO));
        let Control::Repos {
            columns,
            repos,
            add,
        } = &repos.rows[0].control
        else {
            panic!("{:?}", repos.rows)
        };
        assert_eq!(columns, &["Repo", "Folder", "Base branch"]);
        let rows: Vec<(&str, &str, &str, Option<&str>, &str)> = repos
            .iter()
            .map(|r| {
                (
                    r.name.as_str(),
                    r.folder.as_str(),
                    r.base_branch.as_str(),
                    r.home.as_deref(),
                    r.home_action.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("shop", "/code/shop", "main", Some("home"), UNMARK_HOME),
                ("backend", "/code/shop/backend", "main", None, MARK_HOME),
                (
                    "frontend",
                    "/code/shop/frontend",
                    "develop",
                    None,
                    MARK_HOME
                ),
            ]
        );
        assert_eq!(repos[1].remove_label, "Remove backend");
        assert_eq!(add.label, ADD_REPO);
        assert_eq!(add.hint, ADD_REPO_HINT);

        // A repo's page: its name and folder (its settings come later).
        let backend = &sections(&v)[3];
        assert_eq!(backend.title.as_deref(), Some("backend"));
        assert_eq!(
            backend.intro.as_deref(),
            Some("These run in backend\u{2019}s folder, in every ticket\u{2019}s copy of it.")
        );
        assert!(matches!(
            &backend.rows[0].control,
            Control::Value { text, .. } if text == "/code/shop/backend"
        ));
    }

    fn run_app(name: &str, command: &str) -> otaq_core::board::settings::RunApp {
        otaq_core::board::settings::RunApp {
            name: name.into(),
            command: command.into(),
            open_url: "http://localhost:$PORT".into(),
            set_by: None,
        }
    }

    /// Each repo's page holds its own settings (137; frame E2-A1, E2-A2); the project's cards keep what is the
    /// project's: Repository without the merge check, no Run card, Workspace with the variables, ticket resources and
    /// "Runs in", finished tickets.
    #[test]
    fn each_repo_page_holds_its_own_settings_and_the_project_keeps_its_own() {
        let info = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop/backend", "main", false),
                repo("r2", "/code/shop/frontend", "develop", false),
            ],
            ..info()
        };
        let project = ProjectSettings {
            resources_run_in: Some("r2".into()),
            ..ProjectSettings::default()
        };
        let backend = ProjectSettings {
            setup_command: "pnpm install".into(),
            env_files: vec![".env.local".into()],
            apps: vec![run_app("api", "pnpm dev --port $PORT")],
            merge_check: Some("pnpm test".into()),
            ..ProjectSettings::default()
        };
        let taken = [SettingProblem {
            field: "apps.0.name".into(),
            message: "frontend already has an app called web".into(),
        }];
        let global = GlobalSettings::default();
        let v = view_in_repos(
            &ProjectInputs {
                info: &info,
                settings: &project,
                problems: &[],
                global: &global,
                warm: None,
                project_agent: "Noyan",
                tool_connected: true,
                delivery: None,
            },
            &[RepoInputs {
                repo: "r1",
                settings: &backend,
                problems: &taken,
            }],
        );
        let ids: Vec<String> = sections(&v).iter().map(|s| s.id.id()).collect();
        assert_eq!(
            ids,
            [
                "flow",
                "repos",
                "repo:r1",
                "repo:r2",
                "repository",
                "workspace",
                "project_notes",
                "remove_project"
            ]
        );

        // backend's page: its folder, base branch, setup command, env files, its one app by name, merge check, warm builds.
        let page = &sections(&v)[2];
        let rows: Vec<(&str, &str)> = page
            .rows
            .iter()
            .map(|r| (r.field.as_str(), r.label.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("", "Folder"),
                ("base_branch", "Base branch"),
                ("setup_command", "Setup command"),
                ("env_files", "Env files"),
                ("apps.0.name", "App"),
                ("apps.0.command", "Run command \u{b7} api"),
                ("apps.0.open_url", "Open URL \u{b7} api"),
                ("apps.0.remove", ""),
                ("apps.add", "More apps"),
                ("merge_check", "Merge check \u{b7} optional"),
                ("warm_builds", "Start new worktrees from a warm build"),
            ]
        );
        assert_eq!(
            page.rows[2].description,
            "Runs in backend\u{2019}s folder when a ticket starts."
        );
        assert!(matches!(
            &page.rows[2].control,
            Control::Text { value, .. } if value == "pnpm install"
        ));
        assert!(
            page.rows[4]
                .description
                .ends_with(crate::view_models::settings_page::UNIQUE_APP_NAMES)
        );
        assert!(matches!(
            &page.rows[4].control,
            Control::Text { value, problem: Some(p), .. }
                if value == "api" && p == "frontend already has an app called web"
        ));
        assert!(matches!(
            &page.rows[9].control,
            Control::Text { value, .. } if value == "pnpm test"
        ));
        // A repo with an app has no Ask the agent: its app's rows are named.
        assert!(page.rows.iter().all(|r| r.button.is_none()));

        // frontend's page, nothing set yet: a run command to fill, as a one-app project's.
        let empty: Vec<&str> = sections(&v)[3]
            .rows
            .iter()
            .map(|r| r.field.as_str())
            .collect();
        assert_eq!(
            empty,
            [
                "",
                "base_branch",
                "setup_command",
                "env_files",
                "run_command",
                "open_url",
                "merge_check",
                "warm_builds"
            ]
        );
        // With no run command yet, Ask the agent is on it, as on a one-repo project's Run card (143 refined, 0.4
        // regression issue 7).
        let asks: Vec<(&str, &str)> = sections(&v)[3]
            .rows
            .iter()
            .filter_map(|r| {
                r.button
                    .as_ref()
                    .map(|b| (r.field.as_str(), b.label.as_str()))
            })
            .collect();
        assert_eq!(
            asks,
            [("run_command", crate::view_models::run_page::ASK_LABEL)]
        );

        // The project's cards.
        let repository: Vec<&str> = sections(&v)[4]
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(repository, ["Name", "Delivery", "Pull requests through"]);
        let workspace = &sections(&v)[5];
        assert_eq!(workspace.intro.as_deref(), Some(SHARED_WORKSPACE_INTRO));
        let fields: Vec<&str> = workspace.rows.iter().map(|r| r.field.as_str()).collect();
        assert_eq!(
            fields,
            [
                "env_vars",
                "resources_run_in",
                "resource_create",
                "resource_remove",
                "resource_template_refresh",
                "schema_paths",
                "let_finished_tickets_answer"
            ]
        );
        let Control::Select { choices, value } = &workspace.rows[1].control else {
            panic!("{:?}", workspace.rows[1].control)
        };
        assert_eq!(workspace.rows[1].label, RUNS_IN_LABEL);
        assert_eq!(value, "r2");
        let names: Vec<&str> = choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(names, ["backend", "frontend"]);
    }

    /// Ticket resources run in the first repo until the project picks another (137).
    #[test]
    fn a_repo_page_ends_with_its_mcp_servers_each_with_a_switch() {
        use otaq_core::protocol::RepoMcpServer;
        let info = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop/frontend", "main", false),
                repo("r2", "/code/shop/backend", "main", false),
            ],
            ..info()
        };
        let mut v = view_of(&info);
        let server = |server: &str, sources: &[&str], on: bool| RepoMcpServer {
            server: server.to_owned(),
            name: format!("backend-{server}"),
            sources: sources.iter().map(|s| (*s).to_owned()).collect(),
            on,
        };
        add_mcp_servers(
            &mut v,
            &info.repos[1],
            &[
                server(
                    "db",
                    &["backend/.mcp.json", "backend/.codex/config.toml"],
                    true,
                ),
                server("stripe", &["backend/.mcp.json"], false),
            ],
        );
        add_mcp_servers(&mut v, &info.repos[0], &[]);
        let page = |id: &str| {
            sections(&v)
                .iter()
                .find(|s| s.id == ProjectSection::Repo(id.to_owned()))
                .unwrap()
                .rows
                .iter()
                .map(|r| {
                    (
                        r.field.as_str(),
                        r.label.as_str(),
                        r.description.as_str(),
                        &r.control,
                    )
                })
                .collect::<Vec<_>>()
        };
        let backend = page("r2");
        // After warm builds.
        assert_eq!(backend[backend.len() - 4].0, "warm_builds");
        assert_eq!(
            backend[backend.len() - 3..],
            [
                (
                    "",
                    "MCP servers",
                    "backend\u{2019}s own servers start in its folder for every ticket, named after it. On by default.",
                    &Control::Note {
                        text: String::new()
                    }
                ),
                (
                    "mcp_servers.db",
                    "db",
                    "from backend/.mcp.json and backend/.codex/config.toml \u{b7} in a session: backend-db",
                    &Control::Toggle { on: true }
                ),
                (
                    "mcp_servers.stripe",
                    "stripe",
                    "from backend/.mcp.json \u{b7} in a session: backend-stripe",
                    &Control::Toggle { on: false }
                ),
            ]
        );
        let frontend = page("r1");
        assert_eq!(
            frontend.last().unwrap().3,
            &Control::Note {
                text: "None".to_owned()
            }
        );
        assert_eq!(mcp_server_of("mcp_servers.db"), Some("db"));
        assert_eq!(mcp_server_of("warm_builds"), None);
        assert_eq!(mcp_server_of("mcp_servers."), None);
        // A one-repo page has no repo page to add them to.
        let one = self::info();
        let mut v = view_of(&one);
        let before = v.clone();
        add_mcp_servers(
            &mut v,
            &one.repos[0],
            &[server("db", &["shop/.mcp.json"], true)],
        );
        assert_eq!(v, before);
    }

    #[test]
    fn the_homes_page_says_its_servers_load_as_the_tools_load_them() {
        let info = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop", "main", true),
                repo("r2", "/code/shop/backend", "main", false),
            ],
            ..info()
        };
        let mut v = view_of(&info);
        add_mcp_servers(
            &mut v,
            &info.repos[0],
            &[otaq_core::protocol::RepoMcpServer {
                server: "db".into(),
                name: "shop-db".into(),
                sources: vec!["shop/.mcp.json".into()],
                on: true,
            }],
        );
        let rows = &sections(&v)
            .iter()
            .find(|s| s.id == ProjectSection::Repo("r1".into()))
            .unwrap()
            .rows;
        let last = rows.last().unwrap();
        assert_eq!(last.label, "MCP servers");
        assert!(last.description.contains("load as each tool loads them"));
        assert!(rows.iter().all(|r| !r.field.starts_with(MCP_SERVER_FIELD)));
    }

    #[test]
    fn ticket_resources_run_in_the_first_repo_by_default() {
        let info = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop/backend", "main", false),
                repo("r2", "/code/shop/frontend", "develop", false),
            ],
            ..info()
        };
        let rows = shared_workspace_rows(&info, &ProjectSettings::default(), &[]);
        assert!(matches!(
            &rows[1].control,
            Control::Select { value, .. } if value == "r1"
        ));
    }

    #[test]
    fn a_section_is_a_word_on_the_wire_and_a_repo_page_names_its_repo() {
        for section in [
            ProjectSection::Flow,
            ProjectSection::Repos,
            ProjectSection::Repo("abc".into()),
            ProjectSection::RemoveProject,
        ] {
            let json = serde_json::to_value(&section).unwrap();
            assert!(json.is_string(), "{json}");
            assert_eq!(
                serde_json::from_value::<ProjectSection>(json).unwrap(),
                section
            );
        }
        assert_eq!(ProjectSection::Repo("abc".into()).id(), "repo:abc");
        assert_eq!(ProjectSection::from_id("nope"), None);
    }

    /// 138: a repo another project has says so: "also in FE" in the Repos list, a note on its page and in a one-repo
    /// project's Repository card, and the remove question leaves FE's use of it alone. A repo only here: no note.
    #[test]
    fn a_repo_in_another_project_says_where_else_it_is() {
        let frontend = otaq_core::repos::RepoInfo {
            also_in: vec!["FE".into()],
            ..repo("r3", "/code/shop/frontend", "develop", false)
        };
        let shop = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop/backend", "main", false),
                frontend.clone(),
            ],
            ..info()
        };
        let v = view_of(&shop);
        let Control::Repos { repos, .. } = &sections(&v)[1].rows[0].control else {
            panic!("the Repos list");
        };
        assert_eq!(repos[0].also_in, None);
        assert_eq!(repos[1].also_in.as_deref(), Some("also in FE"));
        let page = sections(&v)
            .iter()
            .find(|s| s.id == ProjectSection::Repo("r3".into()))
            .unwrap();
        assert_eq!(
            page.rows[0].description,
            "frontend is also in FE. Each project keeps its own settings and tickets."
        );
        let d = remove_repo_dialog("shop", &frontend);
        assert_eq!(
            d.text,
            "No open ticket in shop changed it. Tickets that start from now on won\u{2019}t see it. Its folder, \
             branches, and FE\u{2019}s use of it aren\u{2019}t touched."
        );

        // FE, whose only repo is in SHOP too: its Repository card says so under the name (frame FE).
        let fe = ProjectInfo {
            key: "FE".into(),
            name: "FE".into(),
            repos: vec![otaq_core::repos::RepoInfo {
                also_in: vec!["SHOP".into()],
                ..repo("f1", "/code/shop/frontend", "develop", false)
            }],
            ..info()
        };
        let v = view_of(&fe);
        let repository = sections(&v)
            .iter()
            .find(|s| s.id == ProjectSection::Repository)
            .unwrap();
        assert_eq!(repository.rows[1].label, "Folder");
        assert_eq!(
            repository.rows[1].description,
            "frontend is also in SHOP. Each project keeps its own settings and tickets."
        );
        // A repo only this project has: today's card, no Folder row.
        let v = page_of(None);
        let repository = sections(&v)
            .iter()
            .find(|s| s.id == ProjectSection::Repository)
            .unwrap();
        assert!(repository.rows.iter().all(|r| r.label != "Folder"));
    }

    #[test]
    fn removing_a_repo_asks_and_a_refused_folder_reads_as_the_user_knows_it() {
        let d = remove_repo_dialog("shop", &repo("r3", "/code/shop/frontend", "develop", false));
        assert_eq!(d.title, "Remove frontend from shop?");
        assert_eq!(d.confirm, "Remove frontend");
        assert!(d.text.starts_with("No open ticket in shop changed it."));
        assert_eq!(
            d.note,
            "Tickets already running keep the repos they started with."
        );
        assert_eq!(
            add_repo_refused(Some("not_a_git_repo"), "x", "/tmp/Downloads"),
            "/tmp/Downloads isn\u{2019}t a git repository. Choose a folder that has one, or run git init in it \
             first."
        );
        assert_eq!(
            add_repo_refused(
                Some("already_in_project"),
                "backend is already in shop",
                "/x"
            ),
            "backend is already in shop"
        );
    }

    #[test]
    fn files_to_copy_are_named_and_never_read() {
        let v = page_of(None);
        let files = sections(&v)[3]
            .rows
            .iter()
            .find(|r| r.field == "env_files")
            .unwrap();
        assert_eq!(files.label, "Files to copy");
        assert!(files.description.contains("never reads or shows"));
    }

    #[test]
    fn the_delivery_row_shows_the_flows_setting() {
        let pr = Delivery {
            delivers: Delivers::Pr,
            mode: DeliveryMode::Automatic,
            who: otaq_core::flow::WhoDoesIt::on("claude"),
            skill: Some(otaq_core::own_skill!("open-pr").into()),
        };
        let row = delivery_row(Some(&pr), "develop");
        let Control::Delivery {
            delivers,
            delivers_value,
            modes,
            mode_value,
            modes_off,
            either,
            note,
        } = row.control
        else {
            panic!("{row:?}")
        };
        let labels: Vec<&str> = delivers.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["Merge into develop", "Pull request", "Either"]);
        assert_eq!(
            (delivers_value.as_str(), mode_value.as_str()),
            ("pr", "automatic")
        );
        assert_eq!(modes.len(), 2);
        assert!(!modes_off);
        assert_eq!(either, None);
        assert_eq!(note, DELIVERY_NOTE);
        // Either is chosen at your click: the modes show On Approve, switched off, and the line says why.
        let either_row = delivery_row(
            Some(&Delivery {
                delivers: Delivers::Either,
                ..Delivery::default()
            }),
            "main",
        );
        let Control::Delivery {
            modes,
            mode_value,
            modes_off,
            either,
            ..
        } = either_row.control
        else {
            panic!()
        };
        let labels: Vec<&str> = modes.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["On Approve", "Automatically"]);
        assert_eq!(mode_value, "click");
        assert!(modes_off);
        assert_eq!(either.as_deref(), Some(EITHER_NOTE));
        // A flow that doesn't read.
        assert!(matches!(
            delivery_row(None, "main").control,
            Control::Note { .. }
        ));
    }

    #[test]
    fn deliver_as_changes_the_flows_delivery() {
        let pr = Delivery {
            delivers: Delivers::Pr,
            mode: DeliveryMode::Automatic,
            who: otaq_core::flow::WhoDoesIt::on("claude"),
            skill: Some(otaq_core::own_skill!("open-pr").into()),
        };
        // A local merge opens no PR: no skill, but its model stays to write the squash message.
        let local = deliver_as(&pr, DELIVERS_FIELD, "local").unwrap();
        assert_eq!(
            (
                local.delivers,
                local.mode,
                local.who.model.as_deref(),
                local.skill.as_deref()
            ),
            (
                Delivers::Local,
                DeliveryMode::Automatic,
                Some("claude"),
                None
            )
        );
        // So switching back to Either or a PR still has the model that opens it.
        let back = deliver_as(&local, DELIVERS_FIELD, "either").unwrap();
        assert_eq!(back.who.model.as_deref(), Some("claude"));
        // Either is chosen at your click.
        let either = deliver_as(&pr, DELIVERS_FIELD, "either").unwrap();
        assert_eq!(
            (either.delivers, either.mode),
            (Delivers::Either, DeliveryMode::Click)
        );
        assert_eq!(either.who.model.as_deref(), Some("claude"));
        assert!(deliver_as(&either, MODE_FIELD, "automatic").is_err());
        let click = deliver_as(&pr, MODE_FIELD, "click").unwrap();
        assert_eq!(
            (click.delivers, click.mode),
            (Delivers::Pr, DeliveryMode::Click)
        );
        assert!(deliver_as(&pr, DELIVERS_FIELD, "carrier pigeon").is_err());
        assert!(is_delivery_field(MODE_FIELD) && !is_delivery_field("merge_check"));
    }

    #[test]
    fn the_provider_line() {
        let mut p = PrProvider {
            remote: Some("github.com/acme/shop-web".into()),
            provider: Some(Provider::GitHub),
            logged_in: Some(true),
            cli_found: true,
            open_pr_skill: otaq_core::own_skill!("open-pr").into(),
        };
        let v = provider(Some(&p));
        assert_eq!(v.line, "GitHub \u{b7} acme/shop-web");
        assert_eq!(v.status, "gh: signed in");
        assert_eq!((v.look, v.set_up), (ProviderLook::Ready, None));
        // Not ready on this computer: Set up….
        p.logged_in = Some(false);
        let v = provider(Some(&p));
        assert_eq!(v.status, "gh: not signed in");
        assert_eq!(v.set_up.as_deref(), Some(SET_UP));
        p.cli_found = false;
        assert_eq!(provider(Some(&p)).status, "gh isn\u{2019}t installed");
        // No provider matches the remote.
        p.provider = None;
        p.remote = Some("git.acme.internal/web/handbook".into());
        let v = provider(Some(&p));
        assert_eq!(v.line, "None detected");
        assert_eq!(v.look, ProviderLook::NotDetected);
        assert_eq!(v.set_up, None);
        assert_eq!(provider(None).line, "Checking\u{2026}");
    }

    /// Several repos (137): each repo's own origin, named; one status when they share it, else each repo's.
    #[test]
    fn the_provider_line_names_each_repos_origin() {
        // (The no-origin wording: [`a_several_repo_project_speaks_of_its_repos`].)
        let github = |repo: &str, logged_in| PrProvider {
            remote: Some(format!("github.com/acme/{repo}")),
            provider: Some(Provider::GitHub),
            logged_in: Some(logged_in),
            cli_found: true,
            open_pr_skill: otaq_core::own_skill!("open-pr").into(),
        };
        let (backend, frontend) = (github("backend", true), github("frontend", true));
        let v = providers(&[("backend", Some(&backend)), ("frontend", Some(&frontend))]);
        assert_eq!(
            v.line,
            "backend: GitHub \u{b7} acme/backend \u{b7} frontend: GitHub \u{b7} acme/frontend"
        );
        assert_eq!(v.status, "gh: signed in");
        assert_eq!(v.look, ProviderLook::Ready);
        let mut other = github("frontend", true);
        other.provider = None;
        other.remote = Some("git.acme.internal/frontend".into());
        let v = providers(&[("backend", Some(&backend)), ("frontend", Some(&other))]);
        assert_eq!(
            v.status,
            "backend: gh: signed in \u{b7} frontend: origin is git.acme.internal/frontend: no GitHub or Azure DevOps \
             repository"
        );
        assert_eq!(v.look, ProviderLook::NotDetected);
    }

    /// 0.4 regression issue 5: with several repos the Repository card is Repositories, a repo without an origin is
    /// named ("frontend has no origin remote", "No repo has an origin remote" when none has one), and Remove project
    /// speaks of the repos. One repo keeps today's words (121).
    #[test]
    fn a_several_repo_project_speaks_of_its_repos() {
        let remove_text = |v: &View| {
            let remove = sections(v)
                .iter()
                .find(|s| s.id == ProjectSection::RemoveProject)
                .unwrap();
            remove.rows[0].description.clone()
        };
        let card_title = |v: &View| {
            sections(v)
                .iter()
                .find(|s| s.id == ProjectSection::Repository)
                .and_then(|s| s.title.clone())
        };
        let info = ProjectInfo {
            repos: vec![
                repo("r1", "/code/shop/backend", "main", false),
                repo("r2", "/code/shop/frontend", "main", false),
            ],
            ..info()
        };
        let several = view_of(&info);
        assert_eq!(card_title(&several).as_deref(), Some(REPOSITORIES));
        assert!(
            remove_text(&several)
                .ends_with("Your repos and your own branches aren\u{2019}t touched."),
            "{}",
            remove_text(&several)
        );
        // One repo: today's card and words.
        let one = page_of(None);
        assert_eq!(card_title(&one).as_deref(), Some("Repository"));
        assert_eq!(one.nav[1].label, "Repository");
        assert!(
            remove_text(&one)
                .ends_with("Your repository and your own branches aren\u{2019}t touched.")
        );

        let none = |remote: Option<&str>| PrProvider {
            remote: remote.map(str::to_owned),
            provider: None,
            logged_in: None,
            cli_found: true,
            open_pr_skill: otaq_core::own_skill!("open-pr").into(),
        };
        let github = PrProvider {
            remote: Some("github.com/acme/backend".into()),
            provider: Some(Provider::GitHub),
            logged_in: Some(true),
            cli_found: true,
            open_pr_skill: otaq_core::own_skill!("open-pr").into(),
        };
        let (backend, frontend) = (none(None), none(None));
        let v = providers(&[("backend", Some(&backend)), ("frontend", Some(&frontend))]);
        assert_eq!(
            v.line,
            "backend: None detected \u{b7} frontend: None detected"
        );
        assert_eq!(v.status, "No repo has an origin remote");
        let v = providers(&[("backend", Some(&github)), ("frontend", Some(&frontend))]);
        assert_eq!(
            v.status,
            "backend: gh: signed in \u{b7} frontend has no origin remote"
        );
        let elsewhere = none(Some("git.acme.internal/backend"));
        let v = providers(&[("backend", Some(&elsewhere)), ("frontend", Some(&frontend))]);
        assert_eq!(
            v.status,
            "backend: origin is git.acme.internal/backend: no GitHub or Azure DevOps repository \u{b7} frontend \
             has no origin remote"
        );
        // One repo: today's words.
        assert_eq!(
            provider(Some(&frontend)).status,
            "This repository has no origin remote"
        );
    }
}
