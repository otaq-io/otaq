//! `project_settings.*`: the project's Settings page, in its main area (`otaq-view`'s `project_settings.rs`). The page
//! asks for its view (`project_settings.view`), sends one edit at a time (`project_settings.edit`: a field and its
//! value) and gets the fresh view back. Most edits are the project's settings or the project itself (name, base
//! branch), as `settings_page::edit_project` says; Deliver as is the flow's own setting, so it writes a new flow
//! version the way the flow editor does: the flow with the new delivery as the project's draft
//! (`flow.draft_update`), then applied (`flow.apply`). The PR provider line (`project_settings.provider`) and Remove
//! project (`project_settings.remove_preview`, `project_settings.remove`) are here too; the Flow card's requests are
//! `settings.flow*`, the base branch's list `settings.branches`.
//!
//! Repos (133, 121, 138; frame E2-A): Add repo (`project_settings.add_repo`, a folder the page picked), Remove
//! (`project_settings.remove_repo_check` answers the question to ask, or the refusal naming the tickets that changed
//! it; `project_settings.remove_repo` removes it), and Mark as home / Not the home (`project_settings.set_home`). Each
//! answers with the fresh view.

use otaq_core::flow::apply::ApplyParams;
use otaq_core::flow::draft::{Draft, DraftEdit, DraftUpdateParams};
use otaq_core::flow::model::Delivery;
use otaq_core::flow::yaml;
use otaq_core::protocol::{
    KeyParams, ProjectParams, ProjectSettingsParams, ProjectUpdateParams, Reply, RepoAddParams,
    RepoHomeParams, RepoMcpServerParams, RepoRemoveParams, RepoSettingsParams, Request,
};
use otaq_view::view_models::project_settings::{self as vm, deliver_as, is_delivery_field};
use otaq_view::view_models::settings_page::{self as page, ProjectChange, ProjectInputs, WarmInputs};
use otaq_view::view_models::warm_build;
use serde::Deserialize;
use serde_json::Value;
use ts_rs::TS;

use super::settings::{global, parse, project_settings, projects, unexpected};
use super::{RequestError, reply, unknown};
use crate::App;

pub async fn request(app: &App, method: &str, params: Value) -> Result<Value, RequestError> {
    match method {
        "project_settings.view" => {
            let p: ProjectSettingsOpen = parse(params)?;
            reply(&view(app, &p.project).await?)
        }
        "project_settings.edit" => {
            let p: ProjectSettingsEdit = parse(params)?;
            // A repo's app name another repo has is refused (137): the page shows why under the row it typed in.
            let refused = match edit(app, &p).await {
                Ok(()) => None,
                Err(e) if p.repo.is_some() && is_app_field(&p.field) && e.refusal.is_some() => {
                    Some(e.message)
                }
                Err(e) => return Err(e),
            };
            let problem = refused.map(|message| RefusedEdit {
                repo: p.repo.clone().unwrap_or_default(),
                field: p.field.clone(),
                message,
            });
            reply(&view_with(app, &p.project, problem.as_ref()).await?)
        }
        "project_settings.provider" => {
            let p: ProjectSettingsOpen = parse(params)?;
            reply(&provider(app, &p.project).await?)
        }
        "project_settings.remove_preview" => {
            let p: ProjectSettingsOpen = parse(params)?;
            remove_preview(app, &p.project).await
        }
        "project_settings.remove" => {
            let p: ProjectSettingsOpen = parse(params)?;
            app.service
                .send(Request::ProjectRemove(KeyParams { key: p.project }))
                .await?;
            reply(&Value::Null)
        }
        "project_settings.add_repo" => {
            let p: ProjectSettingsAddRepo = parse(params)?;
            let request = Request::ProjectRepoAdd(RepoAddParams {
                project: p.project.clone(),
                path: p.path.clone(),
            });
            app.service.send(request).await.map_err(|e| RequestError {
                message: vm::add_repo_refused(e.refusal.as_deref(), &e.message, &p.path),
                ..e
            })?;
            reply(&view(app, &p.project).await?)
        }
        "project_settings.remove_repo_check" => {
            let p: ProjectSettingsRepo = parse(params)?;
            reply(&remove_repo_check(app, &p).await?)
        }
        "project_settings.remove_repo" => {
            let p: ProjectSettingsRepo = parse(params)?;
            let request = Request::ProjectRepoRemove(RepoRemoveParams {
                project: p.project.clone(),
                repo: p.repo,
                check: false,
            });
            app.service.send(request).await?;
            reply(&view(app, &p.project).await?)
        }
        "project_settings.set_home" => {
            let p: ProjectSettingsHome = parse(params)?;
            let request = Request::ProjectRepoHome(RepoHomeParams {
                project: p.project.clone(),
                repo: p.repo,
                home: p.home,
            });
            app.service.send(request).await?;
            reply(&view(app, &p.project).await?)
        }
        _ => Err(unknown(method)),
    }
}

/// `{"project": "SHOP"}`.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct ProjectSettingsOpen {
    pub project: String,
}

/// `project_settings.provider`: the project's PR provider from its `origin`; with several repos (137), each repo's
/// from its own `origin`, named on one line ([`vm::providers`]).
async fn provider(app: &App, project: &str) -> Result<vm::ProviderView, RequestError> {
    let ask = |request: Request| async {
        match app.service.send(request).await? {
            Reply::PrProvider(provider) => Ok(provider),
            other => Err(unexpected("project.pr_provider", &other)),
        }
    };
    let repos = match app.service.send(Request::ProjectList).await? {
        Reply::Projects(list) => list
            .into_iter()
            .find(|p| p.key == project)
            .map(|p| p.repos)
            .unwrap_or_default(),
        other => return Err(unexpected("project.list", &other)),
    };
    if repos.len() < 2 {
        let found = ask(Request::ProjectPrProvider(ProjectParams {
            project: project.to_owned(),
        }))
        .await?;
        return Ok(vm::provider(Some(&found)));
    }
    let mut found = Vec::new();
    for repo in &repos {
        let request = Request::ProjectRepoPrProvider(otaq_core::protocol::ProjectRepoParams {
            project: project.to_owned(),
            repo: repo.id.clone(),
        });
        found.push((repo.name.as_str(), ask(request).await.ok()));
    }
    let each: Vec<(&str, Option<&otaq_core::pr::provider::PrProvider>)> =
        found.iter().map(|(name, p)| (*name, p.as_ref())).collect();
    Ok(vm::providers(&each))
}

/// One edit on the project's page.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct ProjectSettingsEdit {
    pub project: String,
    pub field: String,
    pub value: page::Value,
    /// The repo whose page it is on, with several repos (137): the edit is that repo's setting. Absent: the project's.
    #[serde(default)]
    #[ts(optional)]
    pub repo: Option<String>,
}

/// A repo page's edit the service refused, shown under its row.
struct RefusedEdit {
    repo: String,
    field: String,
    message: String,
}

/// Whether an edit is of an app's name or command (the fields a taken app name is refused on).
fn is_app_field(field: &str) -> bool {
    field.starts_with("apps.") || field == "run_command" || field == "open_url"
}

/// The project's settings as the service answers them, each repo's too with several repos.
async fn settings_reply(
    app: &App,
    key: &str,
) -> Result<otaq_core::protocol::ProjectSettingsReply, RequestError> {
    let request = Request::ProjectSettingsGet(ProjectParams {
        project: key.to_owned(),
    });
    match app.service.send(request).await? {
        Reply::ProjectSettings(r) => Ok(*r),
        other => Err(unexpected("project_settings.get", &other)),
    }
}

/// `{"project": "SHOP", "path": "/Users/me/code/backend"}`: the folder Add repo picked.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct ProjectSettingsAddRepo {
    pub project: String,
    pub path: String,
}

/// `{"project": "SHOP", "repo": "<id>"}`: one of the project's repos.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct ProjectSettingsRepo {
    pub project: String,
    pub repo: String,
}

/// `{"project": "SHOP", "repo": "<id>", "home": true}`: Mark as home, or Not the home.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct ProjectSettingsHome {
    pub project: String,
    pub repo: String,
    pub home: bool,
}

/// Remove on a repo: the question to ask when no open ticket changed it; else the service's refusal ("backend has
/// changes in SHOP-40 and SHOP-42. …"), which the page shows under the repo's row.
async fn remove_repo_check(
    app: &App,
    p: &ProjectSettingsRepo,
) -> Result<vm::RemoveRepoDialog, RequestError> {
    let info = projects(app)
        .await?
        .into_iter()
        .find(|i| i.key == p.project)
        .ok_or_else(|| RequestError::plain(format!("no project {}", p.project)))?;
    let repo = info
        .repos
        .iter()
        .find(|r| r.id == p.repo)
        .ok_or_else(|| RequestError::plain(format!("{} has no such repo", info.name)))?;
    let request = Request::ProjectRepoRemove(RepoRemoveParams {
        project: p.project.clone(),
        repo: p.repo.clone(),
        check: true,
    });
    app.service.send(request).await?;
    Ok(vm::remove_repo_dialog(&info.name, repo))
}

/// The types the page reads and sends, for `generated.rs`.
#[cfg(test)]
pub fn export_types(cfg: &ts_rs::Config) -> Result<(), ts_rs::ExportError> {
    vm::View::export_all(cfg)?;
    vm::ProviderView::export_all(cfg)?;
    vm::RemoveRepoDialog::export_all(cfg)?;
    ProjectSettingsOpen::export_all(cfg)?;
    ProjectSettingsEdit::export_all(cfg)?;
    ProjectSettingsAddRepo::export_all(cfg)?;
    ProjectSettingsRepo::export_all(cfg)?;
    ProjectSettingsHome::export_all(cfg)
}

/// The project's flow as it is now; `None` when it doesn't read.
async fn current_delivery(app: &App, project: &str) -> Option<Delivery> {
    let request = Request::FlowCurrent(ProjectParams {
        project: project.to_owned(),
    });
    match app.service.send(request).await {
        Ok(Reply::FlowVersion(v)) => v.file().ok().map(|f| f.flow.delivery),
        _ => None,
    }
}

/// The page from the project, its settings and its flow's delivery.
async fn view(app: &App, key: &str) -> Result<vm::View, RequestError> {
    view_with(app, key, None).await
}

/// [`view`], with a repo page's refused edit shown under its row.
async fn view_with(
    app: &App,
    key: &str,
    refused: Option<&RefusedEdit>,
) -> Result<vm::View, RequestError> {
    let info = projects(app)
        .await?
        .into_iter()
        .find(|p| p.key == key)
        .ok_or_else(|| RequestError::plain(format!("no project {key}")))?;
    let (global, _) = global(app).await?;
    let mut reply = settings_reply(app, key).await?;
    if let Some(refused) = refused
        && let Some(repo) = reply.repos.iter_mut().find(|r| r.repo.id == refused.repo)
    {
        let field = match refused.field.as_str() {
            "run_command" => otaq_core::board::settings::app_field(0, "command"),
            "open_url" => otaq_core::board::settings::app_field(0, "open_url"),
            other => other.to_owned(),
        };
        repo.problems.push(otaq_core::board::settings::SettingProblem {
            field,
            message: refused.message.clone(),
        });
    }
    let (settings, problems) = (&reply.settings, &reply.problems);
    // The warm build switch (T-0301): whether the disk can clone, and the project's warm build.
    let warm = super::recovery::warm_list(app).await.ok();
    // Run command's Ask the agent names Noyan's agent (T-0342).
    let project_agent = otaq_view::view_models::agent_panel::new_agent_name(
        super::agent_panel::project_agent(app).await?.as_ref(),
        &super::agent_panel::tools(app).await,
    );
    // Ask the agent is hidden only when no agent tool is connected (RUN-02, d0086).
    let tool_connected = match super::agent_tools::list(app, Request::AgentToolsList).await {
        Ok(list) => list.tools.iter().any(|t| t.state.is_connected()),
        Err(_) => true,
    };
    let delivery = current_delivery(app, key).await;
    // With several repos, Repos → Shared docs (134); a one-repo project sees nothing new.
    let shared_docs = if info.repos.len() > 1 {
        let docs = super::repos_guide::shared_docs(app, key).await?;
        otaq_view::view_models::repos_guide::shared_docs(&info, &docs)
    } else {
        None
    };
    let repos: Vec<vm::RepoInputs> = reply
        .repos
        .iter()
        .map(|r| vm::RepoInputs {
            repo: &r.repo.id,
            settings: &r.settings,
            problems: &r.problems,
        })
        .collect();
    let input = ProjectInputs {
        info: &info,
        settings,
        problems,
        global: &global,
        warm: warm.as_ref().map(|list| WarmInputs {
            list,
            now: otaq_core::store::now_ms(),
        }),
        project_agent: &project_agent,
        tool_connected,
        delivery: delivery.as_ref(),
    };
    let mut view = vm::view_in_repos(&input, &repos);
    // Each repo's MCP servers, with a switch each, at the end of its page (140).
    for repo in &reply.repos {
        vm::add_mcp_servers(&mut view, &repo.repo, &repo.mcp_servers);
    }
    view.shared_docs = shared_docs;
    Ok(view)
}

/// Applies one edit. A refused value comes back as the request's error.
async fn edit(app: &App, edit: &ProjectSettingsEdit) -> Result<(), RequestError> {
    let key = &edit.project;
    if is_delivery_field(&edit.field) {
        let value = match &edit.value {
            page::Value::Text(text) => text.as_str(),
            _ => return Err(RequestError::plain("Deliver as takes a word")),
        };
        return deliver(app, key, &edit.field, value).await;
    }
    if let Some(repo) = &edit.repo {
        return edit_in_repo(app, key, repo, edit).await;
    }
    let (mut settings, _) = project_settings(app, key).await?;
    // Turning the warm build switch off clears the project's warm build after saving (the service does it; the page
    // asked first). Its toast comes once it is gone, after any copy it waits for (WRM-06).
    let clears = if edit.field == "warm_builds" && edit.value == page::Value::Flag(false) {
        warm_build_of(app, key).await
    } else {
        None
    };
    match page::edit_project(&mut settings, &edit.field, &edit.value).map_err(RequestError::plain)? {
        ProjectChange::Settings => {
            let request = Request::ProjectSettingsSet(ProjectSettingsParams {
                project: key.clone(),
                settings: Box::new(settings),
            });
            app.service.send(request).await?;
            if let Some((repo, name)) = clears {
                let toast = warm_build::switched_off_toast(&name);
                super::recovery::follow_clear(app, &repo, &name, toast);
            }
        }
        ProjectChange::Project(update) => {
            let request = Request::ProjectUpdate(ProjectUpdateParams {
                project: key.clone(),
                update,
            });
            app.service.send(request).await?;
        }
        ProjectChange::Nothing => {}
    }
    Ok(())
}

/// One edit on a repo's page (137): the repo's own settings, saved with `project_settings.set_in_repo`. Add app names
/// the new app so no repo of the project has it yet (`app2`, `app3`…). Turning its warm build off clears that repo's warm
/// build (the service), with the toast once it is gone.
async fn edit_in_repo(
    app: &App,
    key: &str,
    repo: &str,
    edit: &ProjectSettingsEdit,
) -> Result<(), RequestError> {
    // A server's switch is saved on its own (140).
    if let Some(server) = vm::mcp_server_of(&edit.field) {
        let page::Value::Flag(on) = edit.value else {
            return Err(RequestError::plain("an MCP server's switch is on or off"));
        };
        app.service
            .send(Request::ProjectRepoMcpServerSet(RepoMcpServerParams {
                project: key.to_owned(),
                repo: repo.to_owned(),
                server: server.to_owned(),
                on,
            }))
            .await?;
        return Ok(());
    }
    let reply = settings_reply(app, key).await?;
    let Some(own) = reply.repos.iter().find(|r| r.repo.id == repo) else {
        return Err(RequestError::plain(format!("{key} has no such repo")));
    };
    let mut settings = own.settings.clone();
    if edit.field == "apps.add" {
        let taken = |name: &str| {
            reply
                .repos
                .iter()
                .any(|r| r.settings.app(name).is_some())
        };
        let name = (2..)
            .map(|n| format!("{}{n}", otaq_core::board::settings::DEFAULT_APP))
            .find(|n| !taken(n))
            .expect("a free name");
        settings.apps.push(otaq_core::board::settings::RunApp {
            name,
            command: String::new(),
            open_url: String::new(),
            set_by: None,
        });
    } else {
        match page::edit_project(&mut settings, &edit.field, &edit.value)
            .map_err(RequestError::plain)?
        {
            ProjectChange::Settings => {}
            // The repo's Base branch row: that repo's base alone (`repos::set_base_branch`), the others' kept.
            ProjectChange::Project(update) if update.base_branch.is_some() => {
                app.service
                    .send(Request::ProjectRepoBase(otaq_core::protocol::RepoBaseParams {
                        project: key.to_owned(),
                        repo: repo.to_owned(),
                        base_branch: update.base_branch.unwrap_or_default(),
                    }))
                    .await?;
                return Ok(());
            }
            // The name is the project's row, not a repo's.
            ProjectChange::Project(_) | ProjectChange::Nothing => return Ok(()),
        }
    }
    let stock = format!("{key}/{}", own.repo.name);
    let clears = edit.field == "warm_builds"
        && edit.value == page::Value::Flag(false)
        && super::recovery::warm_list(app)
            .await
            .is_ok_and(|list| list.builds.iter().any(|b| b.repo == stock));
    app.service
        .send(Request::ProjectRepoSettingsSet(RepoSettingsParams {
            project: key.to_owned(),
            repo: repo.to_owned(),
            settings: Box::new(settings),
        }))
        .await?;
    if clears {
        let toast = warm_build::switched_off_toast(&own.repo.name);
        super::recovery::follow_clear(app, &stock, &own.repo.name, toast);
    }
    Ok(())
}

/// Deliver as: the flow with the new delivery becomes the project's draft and is applied at once, a new flow version
/// as the flow editor's Save makes. A change the user is still making in the flow editor is theirs: the page then
/// says to finish it there first, and changes nothing.
async fn deliver(app: &App, project: &str, field: &str, value: &str) -> Result<(), RequestError> {
    let open = draft(app, Request::FlowDraft(ProjectParams {
        project: project.to_owned(),
    }))
    .await?;
    if open.proposal.id != 0 {
        return Err(RequestError::plain(
            "The flow has a change that isn\u{2019}t saved yet: save or cancel it in Edit flow first.",
        ));
    }
    let mut file = yaml::read(&open.proposal.yaml)
        .map_err(|e| RequestError::plain(format!("The flow doesn\u{2019}t read: {e}")))?;
    let delivery = deliver_as(&file.flow.delivery, field, value).map_err(RequestError::plain)?;
    if delivery == file.flow.delivery {
        return Ok(());
    }
    file.flow.delivery = delivery;
    let drafted = draft(
        app,
        Request::FlowDraftUpdate(DraftUpdateParams {
            project: project.to_owned(),
            edit: DraftEdit::Document {
                yaml: yaml::write(&file),
            },
        }),
    )
    .await?;
    let apply = Request::FlowApply(ApplyParams {
        project: project.to_owned(),
        proposal: drafted.proposal.id,
        choices: Default::default(),
    });
    match app.service.send(apply).await {
        Ok(Reply::FlowApplied(_)) => Ok(()),
        Ok(other) => Err(unexpected("flow.apply", &other)),
        Err(e) => {
            // Nothing is left behind in Edit flow's draft.
            let _ = app
                .service
                .send(Request::FlowCancelProposal(ProjectParams {
                    project: project.to_owned(),
                }))
                .await;
            Err(e)
        }
    }
}

async fn draft(app: &App, request: Request) -> Result<Draft, RequestError> {
    match app.service.send(request).await? {
        Reply::FlowDraft(draft) => Ok(*draft),
        other => Err(unexpected("flow.draft", &other)),
    }
}

/// The project's own warm build, by its folder, and the project's name; `None` when it has none.
async fn warm_build_of(app: &App, key: &str) -> Option<(String, String)> {
    let list = super::recovery::warm_list(app).await.ok()?;
    let build = list
        .builds
        .into_iter()
        .find(|b| b.project.as_deref() == Some(key))?;
    let name = projects(app)
        .await
        .ok()?
        .into_iter()
        .find(|p| p.key == key)
        .map_or_else(|| build.repo.clone(), |p| p.name);
    Some((build.repo, name))
}

/// The Remove project confirmation, with the project's ticket count.
async fn remove_preview(app: &App, key: &str) -> Result<Value, RequestError> {
    let info = projects(app)
        .await?
        .into_iter()
        .find(|i| i.key == key)
        .ok_or_else(|| RequestError::plain(format!("no project {key}")))?;
    let request = Request::BoardSnapshot(ProjectParams {
        project: key.to_owned(),
    });
    let tickets = match app.service.send(request).await? {
        Reply::Board(board) => board.tickets().count(),
        _ => 0,
    };
    reply(&page::remove_dialog(&info, tickets))
}

#[cfg(test)]
mod tests {
    use otaq_core::board::projects::AddProject;
    use otaq_core::flow::model::{Delivers, DeliveryMode};
    use otaq_core::flow::store::FlowVersion;
    use otaq_core::git::testing::TempRepos;
    use serde_json::json;

    use super::*;
    use crate::api::request;
    use crate::service::testing::{Harness, connected};

    async fn versions(h: &Harness, project: &str) -> Vec<FlowVersion> {
        match h
            .app
            .service
            .send(Request::FlowVersions(ProjectParams {
                project: project.to_owned(),
            }))
            .await
            .unwrap()
        {
            Reply::FlowVersions(v) => v,
            other => panic!("{other:?}"),
        }
    }

    /// Deliver as on the project's page changes the flow's file: a new flow version with the new delivery.
    #[tokio::test(flavor = "multi_thread")]
    async fn deliver_as_writes_a_new_flow_version_and_the_page_shows_it() {
        let h = Harness::new(None);
        h.wait_for("connected", connected).await;
        let repos = TempRepos::new();
        let path = repos.repo("shop-web", 1);
        let project = match h
            .app
            .service
            .send(Request::ProjectAdd(AddProject {
                path: path.display().to_string(),
                key: None,
                base_branch: None,
            }))
            .await
            .unwrap()
        {
            Reply::ProjectAdded { project: p, .. } => p.key,
            other => panic!("{other:?}"),
        };
        let page = request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .unwrap();
        assert_eq!(page["nav"][1]["label"], "Repository");
        let before = versions(&h, &project).await.len();

        let edited = request(
            &h.app,
            "project_settings.edit",
            json!({ "project": project, "field": "delivery.delivers", "value": "pr" }),
        )
        .await
        .unwrap();
        let after = versions(&h, &project).await;
        assert_eq!(after.len(), before + 1, "a new flow version");
        let current = after.iter().find(|v| v.current).unwrap().file().unwrap();
        assert_eq!(current.flow.delivery.delivers, Delivers::Pr);
        let delivery = &edited["page"]["sections"][1]["rows"][2];
        assert_eq!(delivery["control"]["kind"], "delivery");
        assert_eq!(delivery["control"]["delivers_value"], "pr");

        request(
            &h.app,
            "project_settings.edit",
            json!({ "project": project, "field": "delivery.mode", "value": "automatic" }),
        )
        .await
        .unwrap();
        let current = versions(&h, &project).await;
        let file = current.iter().find(|v| v.current).unwrap().file().unwrap();
        assert_eq!(
            (file.flow.delivery.delivers, file.flow.delivery.mode),
            (Delivers::Pr, DeliveryMode::Automatic)
        );
        // The same value again writes nothing.
        request(
            &h.app,
            "project_settings.edit",
            json!({ "project": project, "field": "delivery.mode", "value": "automatic" }),
        )
        .await
        .unwrap();
        assert_eq!(versions(&h, &project).await.len(), current.len());

        // A project setting is saved as before.
        let edited = request(
            &h.app,
            "project_settings.edit",
            json!({ "project": project, "field": "setup_command", "value": "pnpm install" }),
        )
        .await
        .unwrap();
        let workspace = &edited["page"]["sections"][3]["rows"][0];
        assert_eq!(workspace["control"]["value"], "pnpm install");

        request(&h.app, "project_settings.remove", json!({ "project": project }))
            .await
            .unwrap();
        assert!(request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .is_err());
        h.service.stop_all().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn environment_variables_are_saved_and_a_duplicate_is_marked() {
        use otaq_core::board::projects::AddProject;
        use otaq_core::board::settings::EnvVar;
        use otaq_core::git::testing::TempRepos;

        let h = Harness::new(None);
        h.wait_for("connected", connected).await;
        let repos = TempRepos::new();
        let path = repos.repo("shop-web", 1);
        let project = match h
            .app
            .service
            .send(Request::ProjectAdd(AddProject {
                path: path.display().to_string(),
                key: None,
                base_branch: None,
            }))
            .await
            .unwrap()
        {
            Reply::ProjectAdded { project: p, .. } => p.key,
            other => panic!("{other:?}"),
        };
        let edit = |field: &str, value: Value| {
            request(
                &h.app,
                "project_settings.edit",
                json!({ "project": project, "field": field, "value": value }),
            )
        };
        let env_row = |view: &Value| -> Value {
            view["page"]["sections"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s["rows"].as_array().unwrap())
                .find(|r| r["field"] == "env_vars")
                .unwrap()["control"]
                .clone()
        };
        let view = edit("env_vars.add", json!({ "name": "CI", "value": "true" }))
            .await
            .unwrap();
        assert_eq!(env_row(&view)["rows"][0]["name"], "CI");
        let view = edit("env_vars.add", json!({ "name": "CI", "value": "false" }))
            .await
            .unwrap();
        let rows = env_row(&view)["rows"].clone();
        assert_eq!(rows[0]["problem"], Value::Null);
        assert_eq!(
            rows[1]["problem"],
            "CI is already set above. Only the first row applies; remove one of them."
        );
        edit("env_vars.1.name", json!("DEBUG")).await.unwrap();
        edit("env_vars.0.value", json!("1")).await.unwrap();
        let (stored, problems) = super::project_settings(&h.app, &project).await.unwrap();
        assert_eq!(stored.env_vars, [EnvVar::new("CI", "1"), EnvVar::new("DEBUG", "false")]);
        assert!(problems.is_empty(), "{problems:?}");
        let view = edit("env_vars.remove", json!(0)).await.unwrap();
        assert_eq!(env_row(&view)["rows"][0]["name"], "DEBUG");
        h.service.stop_all().await;
    }

    /// Repos (133, 121; several-repos piece 2): a one-repo project's page offers Add a repo…; a second repo makes the
    /// Repos card list both with a page each; a non-git folder is refused as the user knows it; Remove asks, then
    /// removes; Mark as home marks it.
    #[tokio::test(flavor = "multi_thread")]
    async fn repos_are_added_listed_marked_and_removed_from_the_page() {
        let h = Harness::new(None);
        h.wait_for("connected", connected).await;
        let repos = TempRepos::new();
        let path = repos.repo("shop-web", 1);
        let project = match h
            .app
            .service
            .send(Request::ProjectAdd(AddProject {
                path: path.display().to_string(),
                key: None,
                base_branch: None,
            }))
            .await
            .unwrap()
        {
            Reply::ProjectAdded { project: p, .. } => p.key,
            other => panic!("{other:?}"),
        };
        let one = request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .unwrap();
        assert_eq!(one["add_repo"]["label"], "Add a repo\u{2026}");
        let ids = |view: &Value| -> Vec<String> {
            view["nav"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert!(!ids(&one).contains(&"repos".to_owned()));

        let backend = repos.repo("backend", 1);
        let two = request(
            &h.app,
            "project_settings.add_repo",
            json!({ "project": project, "path": backend.display().to_string() }),
        )
        .await
        .unwrap();
        assert_eq!(two.get("add_repo"), None);
        let nav = ids(&two);
        assert_eq!(nav[1], "repos");
        assert!(nav[2].starts_with("repo:") && nav[3].starts_with("repo:"), "{nav:?}");
        let list = two["page"]["sections"][1]["rows"][0]["control"].clone();
        assert_eq!(list["kind"], "repos");
        let names: Vec<&str> = list["repos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["shop-web", "backend"]);

        let plain = repos.plain_folder("notes");
        let refused = request(
            &h.app,
            "project_settings.add_repo",
            json!({ "project": project, "path": plain.display().to_string() }),
        )
        .await
        .unwrap_err();
        assert!(
            refused.message.ends_with(
                "notes isn\u{2019}t a git repository. Choose a folder that has one, or run git init in it first."
            ),
            "{}",
            refused.message
        );

        let backend_id = list["repos"][1]["id"].as_str().unwrap().to_owned();
        let marked = request(
            &h.app,
            "project_settings.set_home",
            json!({ "project": project, "repo": backend_id, "home": true }),
        )
        .await
        .unwrap();
        assert_eq!(
            marked["page"]["sections"][1]["rows"][0]["control"]["repos"][1]["home"],
            "home"
        );
        let asked = request(
            &h.app,
            "project_settings.remove_repo_check",
            json!({ "project": project, "repo": backend_id }),
        )
        .await
        .unwrap();
        assert_eq!(asked["title"], "Remove backend from shop-web?");
        let back = request(
            &h.app,
            "project_settings.remove_repo",
            json!({ "project": project, "repo": backend_id }),
        )
        .await
        .unwrap();
        assert_eq!(back["add_repo"]["label"], "Add a repo\u{2026}");
        assert!(backend.join(".git").is_dir());
        h.service.stop_all().await;
    }

    /// Each repo's page saves its own settings (137; several-repos piece 4): an edit carrying the repo is that repo's
    /// (its setup command, its apps), the other repo's stay; an app name the other repo has is refused, shown under
    /// the row it was typed in; the Run tab's apps are grouped by repo.
    #[tokio::test(flavor = "multi_thread")]
    async fn each_repo_page_saves_its_own_settings() {
        let h = Harness::new(None);
        h.wait_for("connected", connected).await;
        let repos = TempRepos::new();
        let path = repos.repo("shop-web", 1);
        let project = match h
            .app
            .service
            .send(Request::ProjectAdd(AddProject {
                path: path.display().to_string(),
                key: None,
                base_branch: None,
            }))
            .await
            .unwrap()
        {
            Reply::ProjectAdded { project: p, .. } => p.key,
            other => panic!("{other:?}"),
        };
        let edit = |field: &str, value: Value, repo: Option<&str>| {
            let mut params = json!({ "project": project, "field": field, "value": value });
            if let Some(repo) = repo {
                params["repo"] = json!(repo);
            }
            request(&h.app, "project_settings.edit", params)
        };
        // One repo: today's page; its apps `app` and `web`.
        edit("run_command", json!("npm start"), None).await.unwrap();
        edit("apps.add", json!(""), None).await.unwrap();
        edit("apps.1.name", json!("web"), None).await.unwrap();
        edit("apps.1.command", json!("npm run docs"), None)
            .await
            .unwrap();
        let backend = repos.repo("backend", 1);
        let two = request(
            &h.app,
            "project_settings.add_repo",
            json!({ "project": project, "path": backend.display().to_string() }),
        )
        .await
        .unwrap();
        let ids: Vec<String> = two["nav"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n["id"].as_str()?.strip_prefix("repo:").map(str::to_owned))
            .collect();
        let (shop_id, backend_id) = (ids[0].clone(), ids[1].clone());
        let page_of = |view: &Value, id: &str| -> Value {
            view["page"]["sections"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["id"] == format!("repo:{id}"))
                .cloned()
                .unwrap()
        };
        let row = |page: &Value, field: &str| -> Value {
            page["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["field"] == field)
                .cloned()
                .unwrap_or_else(|| panic!("no {field} in {page}"))
        };
        // A second repo rewrites nothing: shop-web keeps its app, backend starts empty.
        assert_eq!(
            row(&page_of(&two, &shop_id), "apps.0.command")["control"]["value"],
            "npm start"
        );
        assert_eq!(
            row(&page_of(&two, &backend_id), "setup_command")["control"]["value"],
            ""
        );

        // backend's page saves backend's setup command and app.
        edit("setup_command", json!("make deps"), Some(&backend_id))
            .await
            .unwrap();
        edit("apps.add", json!(""), Some(&backend_id)).await.unwrap();
        let view = edit("apps.0.name", json!("api"), Some(&backend_id))
            .await
            .unwrap();
        let mine = page_of(&view, &backend_id);
        assert_eq!(row(&mine, "setup_command")["control"]["value"], "make deps");
        assert_eq!(row(&mine, "apps.0.name")["control"]["value"], "api");
        assert_eq!(
            row(&page_of(&view, &shop_id), "setup_command")["control"]["value"],
            ""
        );

        // shop-web has an app called web: backend can't have one by that name.
        let view = edit("apps.0.name", json!("web"), Some(&backend_id))
            .await
            .unwrap();
        let name = row(&page_of(&view, &backend_id), "apps.0.name");
        assert_eq!(name["control"]["value"], "api");
        assert_eq!(
            name["control"]["problem"],
            "shop-web already has an app called web"
        );

        // The Run tab of a ticket groups the apps by repo.
        let ticket = match h
            .app
            .service
            .send(Request::TicketCreate(otaq_core::board::tickets::NewTicketInput {
                project: project.clone(),
                title: "Coupons".into(),
                ..Default::default()
            }))
            .await
            .unwrap()
        {
            Reply::Ticket(t) => t.key.to_string(),
            other => panic!("{other:?}"),
        };
        let tab = request(&h.app, "run.tab", json!({ "key": ticket }))
            .await
            .unwrap();
        let groups: Vec<(String, Vec<String>)> = tab["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                (
                    g["repo"].as_str().unwrap().to_owned(),
                    g["apps"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|a| a.as_str().unwrap().to_owned())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            groups,
            [
                ("shop-web".to_owned(), vec!["app".to_owned(), "web".to_owned()]),
                ("backend".to_owned(), vec!["api".to_owned()])
            ]
        );
        h.service.stop_all().await;
    }

    /// Each repo's MCP servers on its page (140; several-repos piece 7): listed from its own files with their name in
    /// a session, on by default; a switch turns one off for the project's tickets and on again. A one-repo page lists
    /// none.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_repo_page_lists_its_mcp_servers_and_switches_them() {
        let h = Harness::new(None);
        h.wait_for("connected", connected).await;
        let repos = TempRepos::new();
        let path = repos.repo("shop-web", 1);
        let backend = repos.repo("backend", 1);
        std::fs::write(
            backend.join(".mcp.json"),
            r#"{"mcpServers": {"db": {"command": "node"}, "stripe": {"command": "stripe"}}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(backend.join(".codex")).unwrap();
        std::fs::write(
            backend.join(".codex/config.toml"),
            "[mcp_servers.db]\ncommand = \"node\"\n",
        )
        .unwrap();
        std::fs::write(
            path.join(".mcp.json"),
            r#"{"mcpServers": {"db": {"command": "node"}}}"#,
        )
        .unwrap();
        let project = match h
            .app
            .service
            .send(Request::ProjectAdd(AddProject {
                path: path.display().to_string(),
                key: None,
                base_branch: None,
            }))
            .await
            .unwrap()
        {
            Reply::ProjectAdded { project: p, .. } => p.key,
            other => panic!("{other:?}"),
        };
        let mcp_rows = |view: &Value| -> Vec<(String, String, Value)> {
            view["page"]["sections"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s["rows"].as_array().unwrap().clone())
                .filter(|r| r["label"] == "MCP servers" || r["field"].as_str().unwrap().starts_with("mcp_servers."))
                .map(|r| {
                    (
                        r["field"].as_str().unwrap().to_owned(),
                        r["description"].as_str().unwrap().to_owned(),
                        r["control"].clone(),
                    )
                })
                .collect()
        };
        let one = request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .unwrap();
        assert!(mcp_rows(&one).is_empty(), "a one-repo page lists none");
        let two = request(
            &h.app,
            "project_settings.add_repo",
            json!({ "project": project, "path": backend.display().to_string() }),
        )
        .await
        .unwrap();
        let backend_id = two["nav"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n["id"].as_str()?.strip_prefix("repo:").map(str::to_owned))
            .nth(1)
            .unwrap();
        let backend_rows = |view: &Value| -> Vec<(String, String, Value)> {
            let page = view["page"]["sections"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["id"] == format!("repo:{backend_id}"))
                .cloned()
                .unwrap();
            mcp_rows(&json!({"page": {"sections": [page]}}))
        };
        let toggle = |on: bool| json!({"kind": "toggle", "on": on});
        let listed = backend_rows(&two);
        assert_eq!(listed.len(), 3, "{listed:?}");
        assert_eq!(listed[0].0, "");
        assert_eq!(
            listed[1],
            (
                "mcp_servers.db".to_owned(),
                "from backend/.mcp.json and backend/.codex/config.toml \u{b7} in a session: backend-db".to_owned(),
                toggle(true)
            )
        );
        assert_eq!(
            listed[2],
            (
                "mcp_servers.stripe".to_owned(),
                "from backend/.mcp.json \u{b7} in a session: backend-stripe".to_owned(),
                toggle(true)
            )
        );
        let switch = |on: bool| {
            request(
                &h.app,
                "project_settings.edit",
                json!({ "project": project, "field": "mcp_servers.stripe", "value": on, "repo": backend_id }),
            )
        };
        let off = switch(false).await.unwrap();
        assert_eq!(backend_rows(&off)[2].2, toggle(false));
        assert_eq!(backend_rows(&off)[1].2, toggle(true));
        // Read back from the service, which keeps it.
        let again = request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .unwrap();
        assert_eq!(backend_rows(&again)[2].2, toggle(false));
        let on = switch(true).await.unwrap();
        assert_eq!(backend_rows(&on)[2].2, toggle(true));
        h.service.stop_all().await;
    }

    /// The warm build switch (T-0301; WRM-05): turning it off with a warm build shows the confirmation's texts,
    /// saves, clears it and toasts; turning it on asks nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn turning_the_warm_build_switch_off_clears_the_warm_build() {
        use otaq_core::board::projects::AddProject;
        use otaq_core::git::testing::TempRepos;

        let h = Harness::new(None);
        h.wait_for("connected", connected).await;
        let repos = TempRepos::new();
        let path = repos.repo("shop-web", 1);
        let project = match h
            .app
            .service
            .send(Request::ProjectAdd(AddProject {
                path: path.display().to_string(),
                key: None,
                base_branch: None,
            }))
            .await
            .unwrap()
        {
            Reply::ProjectAdded { project: p, .. } => p.key,
            other => panic!("{other:?}"),
        };
        let open = || request(&h.app, "project_settings.view", json!({ "project": project }));
        let edit = |value: bool| {
            request(
                &h.app,
                "project_settings.edit",
                json!({ "project": project, "field": "warm_builds", "value": value }),
            )
        };
        let switch = |view: &Value| -> Value {
            view["page"]["sections"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s["rows"].as_array().unwrap())
                .find(|r| r["field"] == "warm_builds")
                .unwrap()["control"]
                .clone()
        };
        let view = open().await.unwrap();
        // No agent tool is connected in the test service: Run command has no Ask the agent (RUN-02, d0086).
        let run = view["page"]["sections"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["rows"].as_array().unwrap())
            .find(|r| r["field"] == "run_command")
            .unwrap()
            .clone();
        assert_eq!(run["button"], Value::Null);
        let control = switch(&view);
        assert_eq!(control["kind"], "warm_build");
        // On every disk (M19-b): where it can't clone, the build is handed over instead.
        assert_eq!(control["disabled"], false);
        assert_eq!(control["reason"], Value::Null);
        assert_eq!(control["on"], true);
        assert_eq!(control["confirm"], Value::Null, "nothing to delete: no question");

        // A warm build of the project's (its folder is the repo's name).
        let data = h.app.service.data().unwrap();
        let folder = data.warm_entry_path("SHOP/shop-web", 0).unwrap();
        std::fs::create_dir_all(folder.join("out")).unwrap();
        std::fs::write(folder.join("out").join("built.bin"), vec![0u8; 4096]).unwrap();
        let control = switch(&open().await.unwrap());
        assert_eq!(control["confirm"]["title"], "Clear shop-web’s warm build (up to 4 KB)?");
        assert_eq!(control["confirm"]["confirm"], "Turn off and clear up to 4 KB");

        let control = switch(&edit(false).await.unwrap());
        assert_eq!(control["on"], false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !h.app.notices.view().toasts.iter().any(|t| t.title == "Cleared shop-web’s warm build") {
            assert!(std::time::Instant::now() < deadline, "no toast");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(!folder.exists());
        let (stored, _) = super::project_settings(&h.app, &project).await.unwrap();
        assert!(!stored.warm_builds);

        let control = switch(&edit(true).await.unwrap());
        assert_eq!(control["on"], true);
        assert_eq!(control["confirm"], Value::Null);
        h.service.stop_all().await;
    }
}
