//! Each repo has its own run and workspace settings (tuq 137; several-repos piece 4): a second repo arriving rewrites
//! nothing (the settings stay the first repo's, the new one starts empty); each repo's page saves its own setup command
//! and apps; app names are unique across the project ("frontend already has an app called web"), and two default apps
//! are named after their repos; the project's own pages leave the repos' settings alone; the Run reads every repo's
//! apps; an agent's `run set` sets the app on the repo it ran in, and runs it there.

use std::path::Path;
use std::time::Duration;

use otaq_core::board::settings::{DEFAULT_APP, ProjectSettings, RunApp};
use otaq_core::domain::Status;
use otaq_core::ports::PortPool;
use otaq_core::repos::{AddRepo, Repo};
use otaq_core::service::testing::TestService;
use otaq_core::terminals::run::{RunAgent, RunState};

fn app(name: &str, command: &str) -> RunApp {
    RunApp {
        name: name.into(),
        command: command.into(),
        open_url: String::new(),
        set_by: None,
    }
}

/// Project SHOP at `shop-web` with `first` as its settings, then `backend` added: (shop-web's repo, backend's repo).
async fn two_repos(w: &TestService, first: ProjectSettings) -> (Repo, Repo) {
    let project = w.add_project("shop-web").await;
    w.board.save_project_settings("SHOP", &first).await.unwrap();
    let backend = w.repos.repo("backend", 2);
    let added = otaq_core::repos::add(
        w.board.store(),
        &otaq_core::git::Git::find().unwrap(),
        &project.id,
        &backend,
    )
    .await
    .unwrap();
    assert!(matches!(added, AddRepo::Added(_)), "{added:?}");
    let repos = otaq_core::repos::list(w.board.store().pool(), &project.id)
        .await
        .unwrap();
    (repos[0].clone(), repos[1].clone())
}

fn names(s: &ProjectSettings) -> Vec<&str> {
    s.apps.iter().map(|a| a.name.as_str()).collect()
}

#[tokio::test]
async fn each_repo_saves_its_own_settings_and_a_taken_app_name_is_refused() {
    let w = TestService::start().await;
    let first = ProjectSettings {
        setup_command: "npm ci".into(),
        apps: vec![app("web", "npm start")],
        project_notes: "Be kind".into(),
        ..Default::default()
    };
    let (shop, backend) = two_repos(&w, first).await;

    // A second repo rewrites nothing: the settings stay the first repo's, the new one starts empty.
    let in_shop = w.board.settings_in_repo("SHOP", &shop.id).await.unwrap();
    assert_eq!(in_shop.setup_command, "npm ci");
    assert_eq!(names(&in_shop), ["web"]);
    let in_backend = w.board.settings_in_repo("SHOP", &backend.id).await.unwrap();
    assert_eq!(in_backend.setup_command, "");
    assert!(in_backend.apps.is_empty());
    assert_eq!(in_backend.project_notes, "Be kind");

    // backend's page saves backend's own setup command and apps.
    let mine = ProjectSettings {
        setup_command: "make deps".into(),
        apps: vec![app("api", "make run")],
        ..in_backend.clone()
    };
    w.board
        .save_settings_in_repo("SHOP", &backend.id, &mine)
        .await
        .unwrap();
    let in_backend = w.board.settings_in_repo("SHOP", &backend.id).await.unwrap();
    assert_eq!(in_backend.setup_command, "make deps");
    assert_eq!(names(&in_backend), ["api"]);
    let in_shop = w.board.settings_in_repo("SHOP", &shop.id).await.unwrap();
    assert_eq!(in_shop.setup_command, "npm ci");
    assert_eq!(names(&in_shop), ["web"]);

    // A name shop-web has is refused, with the message, and nothing is saved.
    let taken = ProjectSettings {
        apps: vec![app("api", "make run"), app("web", "make docs")],
        ..in_backend.clone()
    };
    let err = w
        .board
        .save_settings_in_repo("SHOP", &backend.id, &taken)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "shop-web already has an app called web");
    let in_backend = w.board.settings_in_repo("SHOP", &backend.id).await.unwrap();
    assert_eq!(names(&in_backend), ["api"]);

    // The Run reads every repo's apps, in the project's order.
    let run = w.board.run_settings("SHOP").await.unwrap();
    assert_eq!(names(&run), ["web", "api"]);
    assert_eq!(
        w.board.app_repo("SHOP", "api").await.unwrap().as_deref(),
        Some(backend.id.as_str())
    );

    // The project's own pages leave the repos' settings alone.
    let page = ProjectSettings {
        project_notes: "Be brief".into(),
        resources_run_in: Some(backend.id.clone()),
        ..w.board.project_settings("SHOP").await.unwrap()
    };
    let stale = ProjectSettings {
        setup_command: "stale".into(),
        apps: Vec::new(),
        ..page
    };
    w.board.save_project_settings("SHOP", &stale).await.unwrap();
    let in_shop = w.board.settings_in_repo("SHOP", &shop.id).await.unwrap();
    assert_eq!(
        (in_shop.setup_command.as_str(), names(&in_shop)),
        ("npm ci", vec!["web"])
    );
    assert_eq!(in_shop.project_notes, "Be brief");
    assert_eq!(
        in_shop.resources_run_in.as_deref(),
        Some(backend.id.as_str())
    );
    w.stop().await;
}

#[tokio::test]
async fn two_default_apps_are_named_after_their_repos() {
    let w = TestService::start().await;
    let first = ProjectSettings {
        apps: vec![app("", "npm start")],
        ..Default::default()
    };
    let (shop, backend) = two_repos(&w, first).await;
    // shop-web's one app is the default one, as before.
    let in_shop = w.board.settings_in_repo("SHOP", &shop.id).await.unwrap();
    assert_eq!(names(&in_shop), [DEFAULT_APP]);

    // backend's one unnamed app would be `app` too: both are named after their repos.
    let in_backend = w.board.settings_in_repo("SHOP", &backend.id).await.unwrap();
    let mine = ProjectSettings {
        apps: vec![app("", "make run")],
        ..in_backend
    };
    w.board
        .save_settings_in_repo("SHOP", &backend.id, &mine)
        .await
        .unwrap();
    let run = w.board.run_settings("SHOP").await.unwrap();
    assert_eq!(names(&run), ["shop-web", "backend"]);
    assert_eq!(run.app("shop-web").unwrap().command, "npm start");
    w.stop().await;
}

/// The room's folder of `repo` for the started ticket.
fn worktree_of(t: &otaq_core::board::tickets::Ticket, repo: &Repo) -> String {
    t.repos
        .iter()
        .find(|r| r.repo == repo.id)
        .and_then(|r| r.worktree.clone())
        .expect("a worktree in the repo")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_sets_a_run_command_on_the_repo_it_ran_in() {
    let w = TestService::start().await;
    let first = ProjectSettings {
        apps: vec![app("", "npm start")],
        ..Default::default()
    };
    let (shop, backend) = two_repos(&w, first).await;
    let t = w.create("SHOP", "Checkout").await;
    w.start_worktree(&t).await;
    PortPool::with_range(w.board.store().clone(), 26_100..=26_199)
        .allocate(&t.id, &[DEFAULT_APP.to_owned(), "backend".to_owned()])
        .await
        .unwrap();
    w.force_status(&t, Status::Working).await;
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    let key = t.key.to_string();
    let dev = RunAgent {
        session: "dev-session".into(),
        stage: "Dev".into(),
        kind: otaq_core::session::SessionKind::Agent,
    };
    let in_backend = worktree_of(&t, &backend);

    // From a folder in no repo of the ticket: refused, saying where to run it.
    let outside = tempfile::TempDir::new().unwrap();
    let err = w
        .runs
        .set_command_in(&key, dev.clone(), None, "true", None, Some(outside.path()))
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("run `otaq run set` inside the repo the app belongs to"),
        "{err}"
    );

    // From backend's folder: tried there, saved on backend once it runs. shop-web has a default app already, so
    // both are named after their repos.
    let ran_in = outside.path().join("ran-in");
    let tried = w
        .runs
        .set_command_in(
            &key,
            dev,
            None,
            &if cfg!(windows) {
                // cmd.exe: `cd` alone prints the folder; no `pwd`, `sleep` or single quotes there.
                format!(
                    "cd > \"{}\"& powershell -NoProfile -Command \"Start-Sleep 30\"",
                    ran_in.display()
                )
            } else {
                format!("pwd > '{}' && sleep 30", ran_in.display())
            },
            None,
            Some(&Path::new(&in_backend).join(".")),
        )
        .await
        .unwrap();
    assert_eq!(tried.app, "backend");
    let port = tried.port.unwrap();
    let listener = std::net::TcpListener::bind(std::net::SocketAddrV4::new(
        std::net::Ipv4Addr::LOCALHOST,
        port,
    ))
    .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while w.runs.info(&key, Some("backend")).await.unwrap().state != RunState::Running {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("running");
    let ran = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match std::fs::read_to_string(&ran_in) {
                Ok(text) if !text.trim().is_empty() => return text,
                _ => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
    })
    .await
    .expect("the command ran");
    assert_eq!(
        std::fs::canonicalize(ran.trim()).unwrap(),
        std::fs::canonicalize(&in_backend).unwrap()
    );
    let in_backend = w.board.settings_in_repo("SHOP", &backend.id).await.unwrap();
    assert_eq!(names(&in_backend), ["backend"]);
    assert_eq!(
        in_backend.apps[0]
            .set_by
            .as_ref()
            .map(|b| b.line())
            .as_deref(),
        Some("Set by Dev on SHOP-1")
    );
    let in_shop = w.board.settings_in_repo("SHOP", &shop.id).await.unwrap();
    assert_eq!(names(&in_shop), ["shop-web"]);
    w.runs.stop(&key, Some("backend")).await.unwrap();
    drop(listener);

    // Undo finds the app in its repo.
    w.board
        .undo_agent_app("SHOP", Some("backend"))
        .await
        .unwrap();
    let in_backend = w.board.settings_in_repo("SHOP", &backend.id).await.unwrap();
    assert!(in_backend.apps.is_empty());
    w.stop().await;
}
