//! `repos_guide.*`: the multi-repo setup guide (tuq 134, 137; frame E1-B), a sheet over the board or Settings when a
//! project gets its second repo, and from Project settings → Repos → Shared docs. Its words are `otaq-view`'s
//! `repos_guide.rs`. The page asks for the sheet (`repos_guide.view`, `null` when there is nothing to show: one repo, or
//! a home marked while adding with nothing empty) and sends the answer picked:
//! - `repos_guide.make`: Otaq makes the home from the folder the repos share (`project.home_make`);
//! - `repos_guide.own`: a repo of the project becomes the home (`project.repo_home`), or with `path` a folder is added
//!   as a repo first (`project.repo_add`);
//! - `repos_guide.no_home`: the docs live elsewhere (`project.no_home`).
//!
//! Each answers `null`, or the refusal's message for the sheet to show under the answer.

use otaq_core::protocol::{
    NoHomeParams, ProjectParams, Reply, RepoAddParams, RepoHomeParams, Request,
};
use otaq_core::repos::home::SharedDocs;
use otaq_view::view_models::repos_guide::{self as vm, GuideFrom};
use serde::Deserialize;
use serde_json::Value;
use ts_rs::TS;

use super::settings::{parse, projects, unexpected};
use super::{RequestError, reply, unknown};
use crate::App;

pub async fn request(app: &App, method: &str, params: Value) -> Result<Value, RequestError> {
    match method {
        "repos_guide.view" => {
            let p: ReposGuideOpen = parse(params)?;
            reply(&view(app, &p.project, p.from).await?)
        }
        "repos_guide.make" => {
            let p: ReposGuideProject = parse(params)?;
            app.service
                .send(Request::ProjectHomeMake(ProjectParams { project: p.project }))
                .await?;
            reply(&Value::Null)
        }
        "repos_guide.own" => {
            let p: ReposGuideOwn = parse(params)?;
            let repo = match (p.repo, p.path) {
                (_, Some(path)) => added(app, &p.project, &path).await?,
                (Some(repo), None) => repo,
                (None, None) => return Err(RequestError::plain("Choose a repo first.")),
            };
            app.service
                .send(Request::ProjectRepoHome(RepoHomeParams {
                    project: p.project,
                    repo,
                    home: true,
                }))
                .await?;
            reply(&Value::Null)
        }
        "repos_guide.no_home" => {
            let p: ReposGuideProject = parse(params)?;
            app.service
                .send(Request::ProjectNoHome(NoHomeParams {
                    project: p.project,
                    no_home: true,
                }))
                .await?;
            reply(&Value::Null)
        }
        _ => Err(unknown(method)),
    }
}

/// `{"project": "SHOP", "from": "added"}`.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct ReposGuideOpen {
    pub project: String,
    pub from: GuideFrom,
}

/// `{"project": "SHOP"}`.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct ReposGuideProject {
    pub project: String,
}

/// Use my own home: one of the project's repos by id, or a folder to add as one (`path`).
#[derive(Debug, Clone, Deserialize, TS)]
pub struct ReposGuideOwn {
    pub project: String,
    #[serde(default)]
    #[ts(optional)]
    pub repo: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub path: Option<String>,
}

/// The project's shared docs as the service has them (`project.shared_docs`).
pub async fn shared_docs(app: &App, project: &str) -> Result<SharedDocs, RequestError> {
    let request = Request::ProjectSharedDocs(ProjectParams {
        project: project.to_owned(),
    });
    match app.service.send(request).await? {
        Reply::SharedDocs(docs) => Ok(*docs),
        other => Err(unexpected("project.shared_docs", &other)),
    }
}

async fn view(app: &App, project: &str, from: GuideFrom) -> Result<Option<vm::GuideView>, RequestError> {
    let info = projects(app)
        .await?
        .into_iter()
        .find(|p| p.key == project)
        .ok_or_else(|| RequestError::plain(format!("no project {project}")))?;
    if info.repos.len() < 2 {
        return Ok(None);
    }
    let docs = shared_docs(app, project).await?;
    Ok(vm::guide(&info, &docs, from))
}

/// Adds the folder as a repo of the project (refused as Add repo refuses it) and gives its id.
async fn added(app: &App, project: &str, path: &str) -> Result<String, RequestError> {
    let request = Request::ProjectRepoAdd(RepoAddParams {
        project: project.to_owned(),
        path: path.to_owned(),
    });
    let info = match app.service.send(request).await {
        Ok(Reply::Project(info)) => info,
        Ok(other) => return Err(unexpected("project.repo_add", &other)),
        Err(e) => {
            return Err(RequestError {
                message: otaq_view::view_models::project_settings::add_repo_refused(
                    e.refusal.as_deref(),
                    &e.message,
                    path,
                ),
                ..e
            });
        }
    };
    let root = otaq_core::paths::canonical(path)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.to_owned());
    info.repos
        .iter()
        .find(|r| r.path == root || r.path == path)
        .or_else(|| info.repos.last())
        .map(|r| r.id.clone())
        .ok_or_else(|| RequestError::plain("The repo wasn\u{2019}t added."))
}

/// The types the sheet reads and sends, for `generated.rs`.
#[cfg(test)]
pub fn export_types(cfg: &ts_rs::Config) -> Result<(), ts_rs::ExportError> {
    vm::GuideView::export_all(cfg)?;
    ReposGuideOpen::export_all(cfg)?;
    ReposGuideProject::export_all(cfg)?;
    ReposGuideOwn::export_all(cfg)
}

#[cfg(test)]
mod tests {
    use otaq_core::board::projects::AddProject;
    use otaq_core::git::testing::{TempRepos, git};
    use serde_json::json;

    use super::*;
    use crate::api::request;
    use crate::service::testing::{Harness, connected};

    /// 134 through the page's requests: a one-repo project shows no sheet; a second repo in the same folder shows the
    /// three answers; Make the home makes it, after which the sheet (from adding) has no question and Settings shows the
    /// home made by Otaq.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_guide_offers_and_makes_the_home() {
        let h = Harness::new(None);
        h.wait_for("connected", connected).await;
        let repos = TempRepos::new();
        let backend = repos.repo("shop/backend", 1);
        let frontend = repos.repo("shop/frontend", 1);
        let project = match h
            .app
            .service
            .send(Request::ProjectAdd(AddProject {
                path: backend.display().to_string(),
                key: Some("SHOP".into()),
                base_branch: None,
            }))
            .await
            .unwrap()
        {
            Reply::ProjectAdded { project: p, .. } => p.key,
            other => panic!("{other:?}"),
        };
        let open = |from: &str| request(&h.app, "repos_guide.view", json!({ "project": project, "from": from }));
        assert_eq!(open("added").await.unwrap(), Value::Null, "one repo: nothing new");
        let settings = request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .unwrap();
        assert_eq!(settings.get("shared_docs"), None);

        request(
            &h.app,
            "project_settings.add_repo",
            json!({ "project": project, "path": frontend.display().to_string() }),
        )
        .await
        .unwrap();
        let sheet = open("added").await.unwrap();
        // The project is named after its first repo's folder.
        assert_eq!(sheet["title"], "backend has 2 repos now");
        let answers: Vec<&str> = sheet["question"]["answers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert_eq!(answers, ["make_home", "own_home", "no_home"]);
        assert_eq!(sheet["still_empty"]["rows"][0]["text"], "has no setup command or app yet");
        let settings = request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .unwrap();
        assert_eq!(settings["shared_docs"]["title"], "Shared docs \u{b7} not decided");

        request(&h.app, "repos_guide.make", json!({ "project": project }))
            .await
            .unwrap();
        let home = backend.parent().unwrap();
        assert_eq!(git(home, &["ls-files"]), ".gitignore\nAGENTS.md\nCLAUDE.md");
        let after = open("added").await.unwrap();
        assert_eq!(after["question"], Value::Null);
        assert_eq!(after["done"], "Done");
        let settings = request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .unwrap();
        assert_eq!(settings["shared_docs"]["text"], "Home: shop");
        assert_eq!(
            settings["shared_docs"]["detail"],
            format!("made by {} \u{b7} no remote", otaq_core::naming::PRODUCT_NAME)
        );

        // No home: Settings says where MCP servers and hooks go.
        request(&h.app, "repos_guide.no_home", json!({ "project": project }))
            .await
            .unwrap();
        let settings = request(&h.app, "project_settings.view", json!({ "project": project }))
            .await
            .unwrap();
        assert_eq!(
            settings["shared_docs"]["home_note"]["text"],
            "MCP servers and hooks for every agent go in a home."
        );
        h.service.stop_all().await;
    }
}
