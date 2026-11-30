//! A ticket's delivery session (the message writer's, Open PR's, Push's) in a several-repo room commits and pushes in
//! every repo, so its launch gets the room's git folders as the agent's does (Codex: `--add-dir` for each worktree's
//! git folders, git's automatic maintenance off in its environment), and no repo's MCP servers (piece 7). A one-repo
//! delivery launch stays as it was. Codex isn't started: the launch is built and read.

use std::path::{Path, PathBuf};

use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::agent_tools::{Adapters, LaunchContext, LaunchRequest, LaunchRole, Launched, Tool};
use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::Ticket;
use otaq_core::service::testing::TestService;

fn adapters(w: &TestService) -> Adapters {
    Adapters::launching_only(
        Some(LaunchContext {
            bin_dir: "/nonexistent".into(),
            plugin_dir: "/nonexistent/plugin".into(),
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: ClaudeLaunch {
                program: vec!["sh".into()],
                config_dir: None,
            },
        }),
        w.data.clone(),
    )
}

fn delivery(adapters: &Adapters, t: &Ticket, cwd: &Path) -> Launched {
    adapters
        .launch(
            Some(Tool::Codex),
            &LaunchRequest {
                role: LaunchRole::Delivery,
                cwd: cwd.to_path_buf(),
                project: t.key.project.to_string(),
                ticket: Some(t.key.clone()),
                port: 0,
                first_prompt: Some(otaq_core::agent_tools::FirstPrompt::Skill {
                    name: "open-pr".into(),
                    message: None,
                }),
                resume: None,
                model: None,
                effort: None,
                title: Some(t.title.clone()),
                theme: Default::default(),
            },
        )
        .unwrap()
}

/// Every `--add-dir` folder of a launch.
fn added_folders(launched: &Launched) -> Vec<PathBuf> {
    launched
        .plan
        .args
        .windows(2)
        .filter(|w| w[0] == "--add-dir")
        .map(|w| PathBuf::from(&w[1]))
        .collect()
}

/// A project with `n` repos, side by side, the first with a Codex MCP server of its own; SHOP-1 started in every one.
async fn started(w: &TestService, n: usize) -> (Ticket, otaq_core::store::projects::Project) {
    let names = ["backend", "frontend"];
    let paths: Vec<PathBuf> = names[..n].iter().map(|name| w.repos.repo(name, 1)).collect();
    std::fs::create_dir_all(paths[0].join(".codex")).unwrap();
    std::fs::write(
        paths[0].join(".codex").join("config.toml"),
        "[mcp_servers.db]\ncommand = \"db-server\"\n",
    )
    .unwrap();
    let project = w
        .board
        .add_project(&AddProject {
            path: paths[0].display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let git = otaq_core::git::Git::find().unwrap();
    for other in &paths[1..] {
        otaq_core::repos::add(w.board.store(), &git, &project.id, other)
            .await
            .unwrap();
    }
    let t = w.create("SHOP", "Avatar").await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    let project = w.board.project("SHOP").await.unwrap();
    (t, project)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_two_repo_delivery_gets_the_rooms_git_folders_and_no_servers() {
    let w = TestService::start().await;
    let (t, project) = started(&w, 2).await;
    let root = t.room_root().expect("the room's root");
    let adapters = adapters(&w);
    let before = delivery(&adapters, &t, &root);
    let mut launched = before.clone();
    otaq_core::repos::config::add_git_to_launch(
        &w.board,
        &adapters,
        &mut launched,
        &project,
        &t.id,
        &t.key.to_string(),
        &root,
    )
    .await;
    // Each repo's worktree git folder and its checkout's objects, refs and logs: never its config or hooks.
    let room = otaq_core::repos::room::ticket_room(
        w.board.store().pool(),
        w.board.data(),
        &project,
        &t.id,
        &t.key.to_string(),
    )
    .await
    .unwrap();
    let folders = otaq_core::repos::config::git_folders(&room);
    assert_eq!(folders.len(), 8, "{folders:?}");
    assert_eq!(added_folders(&launched), folders);
    assert!(
        !folders
            .iter()
            .any(|f| f.ends_with("hooks") || f.ends_with("config") || f.ends_with(".git")),
        "{folders:?}"
    );
    // Git's automatic maintenance off, after what the launch had.
    assert_eq!(launched.plan.env[..before.plan.env.len()], before.plan.env[..]);
    let added: Vec<&str> = launched.plan.env[before.plan.env.len()..]
        .iter()
        .map(|(k, v)| if k.starts_with("GIT_CONFIG_KEY_") { v.as_str() } else { "" })
        .filter(|v| !v.is_empty())
        .collect();
    assert_eq!(added, ["maintenance.auto", "gc.auto"]);
    // No repo's MCP server, though backend has one.
    assert!(
        !launched.plan.args.iter().any(|a| a.contains("mcp_servers")),
        "{:?}",
        launched.plan.args
    );
    assert_eq!(launched.plan.cwd, before.plan.cwd);
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_one_repo_delivery_launch_is_unchanged() {
    let w = TestService::start().await;
    let (t, project) = started(&w, 1).await;
    let cwd = PathBuf::from(t.repos[0].worktree.clone().unwrap());
    let adapters = adapters(&w);
    let before = delivery(&adapters, &t, &cwd);
    let mut launched = before.clone();
    otaq_core::repos::config::add_git_to_launch(
        &w.board,
        &adapters,
        &mut launched,
        &project,
        &t.id,
        &t.key.to_string(),
        &cwd,
    )
    .await;
    assert_eq!(launched, before);
    w.stop().await;
}
