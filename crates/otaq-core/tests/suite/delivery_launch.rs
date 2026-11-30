//! A PR step's sessions in a several-repo room get the room's launch additions per kind (several-repos open issue 2):
//! a delivery session (the message writer's, Open PR's, Push's) commits and pushes in every repo, so it gets the
//! room's git folders as the agent does (Codex: `--add-dir` for each worktree's git folders, git's automatic
//! maintenance off in its environment), and no repo's MCP servers (piece 7); the ticket's agent resumed for a PR step
//! gets everything it had when it started, servers too, the `--add-dir` options before `resume` (top-level options);
//! a one-repo delivery launch is as it was.
//!
//! A stand-in tool (an `sh` script: `codex` first on the agent's PATH, Claude Code's program) prints its arguments
//! and its `GIT_CONFIG_*` environment, then waits: no test starts a real tool. Claude Code shows the servers (a
//! Codex repo's servers need Codex's own trust, which a test can't give without its home); Codex shows the git
//! folders and config (Claude Code's sandbox doesn't stop git, so it gets none). Unix only: the stand-ins are `sh`
//! scripts (Q598).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::agent_tools::claude::trust::ClaudeConfig;
use otaq_core::agent_tools::{
    Adapters, FirstPrompt, LaunchContext, LaunchRequest, LaunchRole, Launched, Tool,
};
use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::Status;
use otaq_core::git::testing::{commit, git};
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::TestService;
use otaq_core::session::SessionKind;
use tempfile::TempDir;

use crate::common::stand_in::plugin;

/// Prints each argument (its newlines as `~`), then its `GIT_CONFIG_*` variables, then waits.
const SCRIPT: &str = r#"for a in "$@"; do printf 'ARG %s\n' "$(printf '%s' "$a" | tr '\n' '~')"; done
env | grep '^GIT_CONFIG_' | sed 's/^/ENV /'
printf 'READY\n'
exec cat"#;

const ID: &str = "01a2296b-fd07-7c03-b96e-8f7557586707";

struct World {
    w: TestService,
    _dir: TempDir,
}

/// Who runs the delivery: its own agent (a delivery session), or the Dev stage's (the ticket's agent, resumed for the
/// step); both on the world's tool.
#[derive(Clone, Copy, PartialEq)]
enum Delivers {
    OwnAgent,
    DevsAgent,
}

/// A service whose agents run on `tool`, the stand-in.
async fn world(tool: Tool) -> World {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let codex = bin.join(Tool::Codex.command_name());
    std::fs::write(&codex, format!("#!/bin/sh\n{SCRIPT}\n")).unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let plugin_dir = plugin(dir.path());
    let claude_file = dir.path().join("claude.json");
    std::fs::write(&claude_file, "{}").unwrap();
    let trust = ClaudeConfig::new(&claude_file, None);
    let claude = match tool {
        Tool::Claude => vec!["sh".into(), "-c".into(), SCRIPT.into(), "sh".into()],
        _ => vec!["false".into()],
    };
    let w = TestService::start_with(move |config| ServiceConfig {
        claude: Some(trust),
        launch: Some(LaunchContext {
            bin_dir: bin,
            plugin_dir,
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: ClaudeLaunch {
                program: claude,
                config_dir: None,
            },
        }),
        ..config
    })
    .await;
    World { w, _dir: dir }
}

/// The project SHOP on `tool` with `n` repos side by side (backend, frontend), each with an MCP server `db` of its own
/// for Claude Code and for Codex, added as Project settings adds them (Claude Code then trusts each checkout); SHOP-1
/// started in every one with a commit in each, waiting in Review.
async fn in_review(w: &TestService, tool: Tool, n: usize, delivers: Delivers) -> Ticket {
    let names = ["backend", "frontend"];
    let paths: Vec<PathBuf> = names[..n]
        .iter()
        .map(|name| w.repos.repo(name, 1))
        .collect();
    for path in &paths {
        std::fs::create_dir_all(path.join(".codex")).unwrap();
        std::fs::write(
            path.join(".codex").join("config.toml"),
            "[mcp_servers.db]\ncommand = \"db-server\"\n",
        )
        .unwrap();
        std::fs::write(
            path.join(".mcp.json"),
            r#"{"mcpServers": {"db": {"command": "db-server"}}}"#,
        )
        .unwrap();
        git(path, &["add", ".codex", ".mcp.json"]);
        git(path, &["commit", "-q", "-m", "mcp"]);
    }
    w.board
        .add_project(&AddProject {
            path: paths[0].display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    for other in &paths[1..] {
        w.board
            .add_repo("SHOP", &other.display().to_string())
            .await
            .unwrap();
    }
    let model = tool.as_str().to_owned();
    w.board
        .edit_flow_for_tests("SHOP", |file| {
            let flow = &mut file.flow;
            flow.delivery.who.model = Some(model.clone());
            for stage in &mut flow.stages {
                if stage.who.model.is_some() {
                    stage.who.model = Some(model.clone());
                }
            }
            if delivers == Delivers::OwnAgent {
                flow.delivery.who.instructions = Some("Write the pull request.".into());
            }
        })
        .await;
    let t = w.create("SHOP", "Avatar").await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    for repo in &t.repos {
        commit(
            Path::new(repo.worktree.as_deref().unwrap()),
            "avatar.txt",
            "avatar\n",
        );
    }
    w.force_status(&t, Status::WaitingForYou).await;
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    let kind = match delivers {
        Delivers::OwnAgent => SessionKind::Delivery,
        Delivers::DevsAgent => SessionKind::Agent,
    };
    assert_eq!(w.board.delivery_session_kind(&t).await, kind);
    t
}

/// Records an ended agent session of `t` on `tool` whose conversation is [`ID`], as its Dev stage would have.
async fn ended_agent(w: &TestService, t: &Ticket, tool: Tool) {
    let project = w.board.project("SHOP").await.unwrap();
    sqlx::query(
        "INSERT INTO sessions (id, project_id, ticket_id, kind, tool, tool_session_id, state, started_at, ended_at)
         VALUES (?, ?, ?, 'agent', ?, ?, 'ended', ?, ?)",
    )
    .bind(otaq_core::store::new_id())
    .bind(&project.id)
    .bind(&t.id)
    .bind(tool.as_str())
    .bind(ID)
    .bind(otaq_core::store::now_ms() - 1000)
    .bind(otaq_core::store::now_ms())
    .execute(w.board.store().pool())
    .await
    .unwrap();
}

/// The servers of a Claude Code launch's `--mcp-config`, by name; none without one.
fn claude_servers(args: &[String]) -> Vec<String> {
    let Some(at) = args.iter().position(|a| a == "--mcp-config") else {
        return Vec::new();
    };
    let config: serde_json::Value = serde_json::from_str(&args[at + 1]).unwrap();
    config["mcpServers"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

/// What the stand-in printed: its arguments and its `GIT_CONFIG_*` variables.
async fn launched_as(w: &TestService, session: &str) -> (Vec<String>, Vec<String>) {
    let out = w.wait_for_output(session, "READY").await;
    let lines = |prefix: &str| -> Vec<String> {
        out.lines()
            .filter_map(|l| l.trim_end().strip_prefix(prefix))
            .map(str::to_owned)
            .collect()
    };
    (lines("ARG "), lines("ENV "))
}

/// The live session of `kind` the ticket's PR step started.
async fn started(w: &TestService, t: &Ticket, kind: SessionKind) -> String {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(s) = w.sessions.running_of(&t.id, kind) {
                return s.id;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("a session started")
}

/// The room's git folders outside it, as Codex is to be given them.
async fn git_folders(w: &TestService, t: &Ticket) -> Vec<String> {
    let project = w.board.project("SHOP").await.unwrap();
    let room = otaq_core::repos::room::ticket_room(
        w.board.store().pool(),
        w.board.data(),
        &project,
        &t.id,
        &t.key.to_string(),
    )
    .await
    .unwrap();
    otaq_core::repos::config::git_folders(&room)
        .iter()
        .map(|f| f.display().to_string())
        .collect()
}

/// The folders of each `--add-dir`, in order.
fn added_dirs(args: &[String]) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == "--add-dir")
        .map(|w| w[1].clone())
        .collect()
}

/// Git's automatic maintenance is off in the environment ([`otaq_core::agent_tools`]'s room git config).
fn maintenance_off(env: &[String]) -> bool {
    let key = |k: &str| {
        env.iter()
            .any(|e| e.starts_with("GIT_CONFIG_KEY_") && e.ends_with(&format!("={k}")))
    };
    key("maintenance.auto") && key("gc.auto")
}

const COMMON: [&str; 3] = ["--no-daemon", "-c", "check_for_update_on_startup=false"];

/// The message writer's delivery session on Codex in a two-repo room: every worktree's git folders (each worktree's
/// own and its checkout's objects, refs and logs, right after the common flags) and git's maintenance off, and no
/// repo's MCP server though both have one.
#[tokio::test(flavor = "multi_thread")]
async fn a_two_repo_delivery_session_gets_the_rooms_git_folders_and_no_servers() {
    let world = world(Tool::Codex).await;
    let w = &world.w;
    let t = in_review(w, Tool::Codex, 2, Delivers::OwnAgent).await;
    assert!(w.prs.prepare_message(&t.id).await.unwrap());
    let session = started(w, &t, SessionKind::Delivery).await;
    let (args, env) = launched_as(w, &session).await;

    let folders = git_folders(w, &t).await;
    assert_eq!(folders.len(), 8, "{folders:?}");
    assert_eq!(added_dirs(&args), folders);
    assert!(
        !folders
            .iter()
            .any(|f| f.ends_with("hooks") || f.ends_with("config") || f.ends_with(".git")),
        "{folders:?}"
    );
    assert_eq!(args[..3], COMMON);
    assert_eq!(args[3], "--add-dir");
    assert!(maintenance_off(&env), "{env:?}");
    assert!(
        !args.iter().any(|a| a.contains("mcp_servers")),
        "no repo's servers: {args:?}"
    );
    world.w.stop().await;
}

/// On Claude Code, whose checkouts are trusted, the writer's delivery session has no repo's servers either.
#[tokio::test(flavor = "multi_thread")]
async fn a_two_repo_delivery_session_on_claude_code_has_no_servers() {
    let world = world(Tool::Claude).await;
    let w = &world.w;
    let t = in_review(w, Tool::Claude, 2, Delivers::OwnAgent).await;
    assert!(w.prs.prepare_message(&t.id).await.unwrap());
    let session = started(w, &t, SessionKind::Delivery).await;
    let (args, _) = launched_as(w, &session).await;
    assert_eq!(claude_servers(&args), Vec::<String>::new(), "{args:?}");
    world.w.stop().await;
}

/// A one-repo ticket's delivery session starts as it did: the common flags, then the rest, with no folder, server or
/// git config added.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_repo_delivery_session_starts_as_before() {
    let world = world(Tool::Codex).await;
    let w = &world.w;
    let t = in_review(w, Tool::Codex, 1, Delivers::OwnAgent).await;
    assert!(w.prs.prepare_message(&t.id).await.unwrap());
    let session = started(w, &t, SessionKind::Delivery).await;
    let (args, env) = launched_as(w, &session).await;
    assert_eq!(args[..3], COMMON);
    assert!(
        !args
            .iter()
            .any(|a| a == "--add-dir" || a.contains("mcp_servers")),
        "{args:?}"
    );
    assert!(!maintenance_off(&env), "{env:?}");
    world.w.stop().await;
}

/// The ticket's agent resumed on Claude Code for a PR step (the delivery runs as Dev does) has both repos' servers, as
/// when it started.
#[tokio::test(flavor = "multi_thread")]
async fn the_agent_resumed_for_a_pr_step_gets_the_rooms_servers() {
    let world = world(Tool::Claude).await;
    let w = &world.w;
    let t = in_review(w, Tool::Claude, 2, Delivers::DevsAgent).await;
    ended_agent(w, &t, Tool::Claude).await;
    assert!(w.prs.prepare_message(&t.id).await.unwrap());
    let session = started(w, &t, SessionKind::Agent).await;
    let (args, _) = launched_as(w, &session).await;
    let resume = args.iter().position(|a| a == "--resume").expect("resumed");
    assert_eq!(args[resume + 1], ID);
    assert_eq!(claude_servers(&args), ["backend-db", "frontend-db"]);
    world.w.stop().await;
}

/// The ticket's agent resumed on Codex for a PR step has the git folders before `resume` (top-level options, which
/// `resume` keeps: `codex … --add-dir <f> … resume <id> -m …`) and git's maintenance off.
#[tokio::test(flavor = "multi_thread")]
async fn the_agent_resumed_for_a_pr_step_on_codex_gets_the_git_folders_before_resume() {
    let world = world(Tool::Codex).await;
    let w = &world.w;
    let t = in_review(w, Tool::Codex, 2, Delivers::DevsAgent).await;
    ended_agent(w, &t, Tool::Codex).await;
    assert!(w.prs.prepare_message(&t.id).await.unwrap());
    let session = started(w, &t, SessionKind::Agent).await;
    let (args, env) = launched_as(w, &session).await;
    let resume = args.iter().position(|a| a == "resume").expect("resumed");
    assert_eq!(args[resume + 1], ID);
    assert_eq!(args[..3], COMMON);
    assert_eq!(added_dirs(&args), git_folders(w, &t).await);
    let last_dir = args.iter().rposition(|a| a == "--add-dir").unwrap();
    assert!(
        last_dir < resume,
        "the folders come before resume: {args:?}"
    );
    assert!(maintenance_off(&env), "{env:?}");
    world.w.stop().await;
}

/// The message writer's delivery session, ended, resumed on Codex for Approve & open PR: the git folders before
/// `resume` and the git config again, and no servers.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_delivery_session_gets_the_git_folders_before_resume() {
    let world = world(Tool::Codex).await;
    let w = &world.w;
    let t = in_review(w, Tool::Codex, 2, Delivers::OwnAgent).await;
    // The project's own Open PR skill, as for any remote the built-in skill can't read: backend's, which every tool
    // is given as its file to follow.
    let backend = PathBuf::from(t.repos[0].worktree.clone().unwrap());
    let skill = backend.join(".claude/skills/open-pr");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: open-pr\ndescription: Opens the team's PRs.\n---\nOpen the PRs.\n",
    )
    .unwrap();
    git(&backend, &["add", ".claude"]);
    git(&backend, &["commit", "-q", "-m", "open-pr skill"]);
    w.board
        .edit_flow_for_tests("SHOP", |file| {
            file.flow.delivery.skill = Some("backend:open-pr".into());
        })
        .await;
    assert!(w.prs.prepare_message(&t.id).await.unwrap());
    let writer = started(w, &t, SessionKind::Delivery).await;
    launched_as(w, &writer).await;
    w.sessions.stop(&writer).await.unwrap();
    sqlx::query("UPDATE sessions SET tool_session_id = ? WHERE id = ?")
        .bind(ID)
        .bind(&writer)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    w.board
        .store_delivery_message(
            "SHOP-1",
            r#"{"title": "SHOP-1 Avatar", "description": "Adds the avatar.", "branch": "otaq/SHOP-1"}"#,
        )
        .await
        .unwrap();

    let me = otaq_core::domain::Actor::User("me".into());
    let outcome = w.prs.open("SHOP-1", true, false, &me).await.unwrap();
    assert!(
        matches!(outcome, otaq_core::pr::service::PrOutcome::Started { .. }),
        "{outcome:?}"
    );
    let flow = w.board.pr_flow(&t.id).await.unwrap().unwrap();
    let outcome = w
        .prs
        .confirm("SHOP-1", &flow.proposal.unwrap(), false, &me)
        .await
        .unwrap();
    assert!(
        matches!(outcome, otaq_core::pr::service::PrOutcome::Started { .. }),
        "{outcome:?}"
    );
    let session = started(w, &t, SessionKind::Delivery).await;
    assert_ne!(session, writer);
    let (args, env) = launched_as(w, &session).await;
    let resume = args.iter().position(|a| a == "resume").expect("resumed");
    assert_eq!(args[resume + 1], ID);
    assert_eq!(added_dirs(&args), git_folders(w, &t).await);
    let last_dir = args.iter().rposition(|a| a == "--add-dir").unwrap();
    assert!(
        last_dir < resume,
        "the folders come before resume: {args:?}"
    );
    assert!(!args.iter().any(|a| a.contains("mcp_servers")), "{args:?}");
    assert!(maintenance_off(&env), "{env:?}");
    world.w.stop().await;
}

/// The launch itself: [`otaq_core::repos::config::add_git_to_launch`] leaves a one-repo delivery launch, new or
/// resumed, byte for byte as it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_repo_delivery_launch_is_unchanged_byte_for_byte() {
    let world = world(Tool::Codex).await;
    let w = &world.w;
    let t = in_review(w, Tool::Codex, 1, Delivers::OwnAgent).await;
    let project = w.board.project("SHOP").await.unwrap();
    let cwd = PathBuf::from(t.repos[0].worktree.clone().unwrap());
    let adapters = Adapters::launching_only(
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
    );
    for resume in [None, Some(ID.to_owned())] {
        let before: Launched = adapters
            .launch(
                Some(Tool::Codex),
                &LaunchRequest {
                    role: LaunchRole::Delivery,
                    cwd: cwd.clone(),
                    project: "SHOP".into(),
                    ticket: Some(t.key.clone()),
                    port: 0,
                    first_prompt: Some(FirstPrompt::Text("Write the message.".into())),
                    resume,
                    model: None,
                    effort: None,
                    title: Some(t.title.clone()),
                    theme: otaq_core::board::settings::Theme::OtaqDark,
                },
            )
            .unwrap();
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
    }
    world.w.stop().await;
}
