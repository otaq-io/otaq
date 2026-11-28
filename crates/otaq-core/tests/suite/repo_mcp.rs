//! Each repo's MCP servers in a session started above the repos (tuq 140, several-repos piece 7): a ticket's agent in a
//! two-repo room is started with both repos' servers, named after their repos and started in each repo's folder of
//! the room, the one switched off left out; a one-repo ticket's agent starts with exactly today's flags.
//!
//! The agent tool is a stand-in `sh` that prints its arguments and the folder it starts in; repos, `OTAQ_HOME` and
//! Claude Code's config are temporary. Unix only: the stand-in is an `sh` script (Q598).
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use otaq_core::agent_tools::LaunchContext;
use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::agent_tools::claude::trust::ClaudeConfig;
use otaq_core::board::moves::DropTarget;
use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::Actor;
use otaq_core::git::testing::git;
use otaq_core::repos::RepoSettings;
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::TestService;
use otaq_core::session::SessionKind;
use serde_json::Value;
use tempfile::TempDir;

use crate::common::stand_in::plugin;

/// Prints each argument, then the folder it starts in, then echoes what is typed.
const SCRIPT: &str =
    "for a in \"$@\"; do printf 'ARG %s\\n' \"$a\"; done; printf 'CWD %s\\n' \"$PWD\"; exec cat";

fn me() -> Actor {
    Actor::User("me".into())
}

struct World {
    w: TestService,
    bin: PathBuf,
    _dir: TempDir,
}

async fn world() -> World {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let plugin_dir = plugin(dir.path());
    let claude_file = dir.path().join("claude.json");
    std::fs::write(&claude_file, "{}").unwrap();
    let trust = ClaudeConfig::new(&claude_file, None);
    let bin_dir = bin.clone();
    let w = TestService::start_with(move |config| ServiceConfig {
        claude: Some(trust),
        launch: Some(LaunchContext {
            bin_dir,
            plugin_dir,
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: ClaudeLaunch {
                program: vec!["sh".into(), "-c".into(), SCRIPT.into(), "sh".into()],
                config_dir: None,
            },
        }),
        ..config
    })
    .await;
    World { w, bin, _dir: dir }
}

/// Commits a `.mcp.json` with a `db` (and `extra`) server into `repo`.
fn servers(repo: &Path, extra: &str) {
    let name = repo.file_name().unwrap().to_string_lossy();
    std::fs::write(
        repo.join(".mcp.json"),
        format!(
            r#"{{"mcpServers": {{"db": {{"command": "node", "args": ["tools/db.js", "{name}"]}}{extra}}}}}"#
        ),
    )
    .unwrap();
    git(repo, &["add", ".mcp.json"]);
    git(repo, &["commit", "-q", "-m", "mcp"]);
}

impl World {
    /// Adds the project at `first` (key SHOP), then `others` as more of its repos, with no setup or warm builds.
    async fn project(&self, first: &Path, others: &[&Path]) -> String {
        let w = &self.w;
        let project = w
            .board
            .add_project(&AddProject {
                path: first.display().to_string(),
                key: Some("SHOP".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        // As Project settings adds it: its checkout is trusted in the tools then (139), so its servers apply.
        for other in others {
            w.board
                .add_repo("SHOP", &other.display().to_string())
                .await
                .unwrap();
        }
        for repo in otaq_core::repos::list(w.board.store().pool(), &project.id)
            .await
            .unwrap()
        {
            let settings = RepoSettings {
                warm_builds: false,
                ..RepoSettings::default()
            };
            otaq_core::repos::set_settings(w.board.store().pool(), &repo.id, &settings)
                .await
                .unwrap();
        }
        project.id
    }

    /// Starts `t`; its agent's arguments and the folder it started in.
    async fn start(&self, t: &Ticket) -> (Vec<String>, PathBuf) {
        let w = &self.w;
        let key = t.key.to_string();
        w.board
            .move_ticket(&key, DropTarget::ReadyForDev, true, &me())
            .await
            .unwrap();
        let outcome = w
            .starter
            .start(&key, &me(), otaq_core::session::Start::Auto)
            .await
            .unwrap();
        let agent = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(s) = w.sessions.running_of(&t.id, SessionKind::Agent) {
                    return s;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{key}'s agent never ran: {outcome:?}"));
        let out = w.wait_for_output(&agent.id, "CWD ").await;
        let args = out
            .lines()
            .filter_map(|l| l.trim_end().strip_prefix("ARG "))
            .map(str::to_owned)
            .collect();
        let cwd = out
            .lines()
            .find_map(|l| l.trim().strip_prefix("CWD "))
            .expect("the folder it started in");
        (args, canonical(Path::new(cwd.trim())))
    }
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned())
}

fn mcp_config(args: &[String]) -> Option<Value> {
    let at = args.iter().position(|a| a == "--mcp-config")?;
    Some(serde_json::from_str(&args[at + 1]).unwrap())
}

#[tokio::test]
async fn a_two_repo_rooms_agent_gets_each_repos_servers_in_its_folder() {
    let world = world().await;
    let w = &world.w;
    let shop = w.repos.repo("shop-web", 1);
    let backend = w.repos.repo("backend", 1);
    servers(&shop, "");
    servers(&backend, r#", "stripe": {"command": "stripe"}"#);
    let project = world.project(&shop, &[&backend]).await;
    // backend's stripe is switched off for the project's tickets.
    let repos = otaq_core::repos::list(w.board.store().pool(), &project)
        .await
        .unwrap();
    let backend_row = repos.iter().find(|r| r.name == "backend").unwrap();
    otaq_core::repos::config::set_on(w.board.store().pool(), &backend_row.id, "stripe", false)
        .await
        .unwrap();
    let t = w.create("SHOP", "Coupons").await;

    let (args, cwd) = world.start(&t).await;
    let root = canonical(&w.data.root().join("rooms/SHOP/SHOP-1"));
    assert_eq!(cwd, root);
    let config = mcp_config(&args).expect("--mcp-config");
    let servers = config["mcpServers"].as_object().unwrap();
    assert_eq!(
        servers.keys().collect::<Vec<_>>(),
        ["backend-db", "shop-web-db"],
        "both db servers, named after their repos; stripe is off"
    );
    let otaq = world.bin.join("otaq").display().to_string();
    for name in ["backend", "shop-web"] {
        let entry = &servers[&format!("{name}-db")];
        assert_eq!(entry["command"], otaq.as_str());
        let wrapped: Vec<&str> = entry["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        assert_eq!(wrapped[0], "run-in");
        assert_eq!(canonical(Path::new(wrapped[1])), root.join(name));
        assert_eq!(wrapped[2..], ["--", "node", "tools/db.js", name]);
    }
}

#[tokio::test]
async fn a_one_repo_tickets_agent_starts_with_todays_flags() {
    let world = world().await;
    let w = &world.w;
    let shop = w.repos.repo("shop-web", 1);
    servers(&shop, "");
    world.project(&shop, &[]).await;
    let t = w.create("SHOP", "Coupons").await;
    let (args, _) = world.start(&t).await;
    assert!(mcp_config(&args).is_none(), "{args:?}");
    assert_eq!(args[0], "--plugin-dir");
}

/// A repo whose checkout Claude Code doesn't trust adds no servers, as none of its hooks run (139): here backend is
/// stored without Project settings' trust step.
#[tokio::test]
async fn an_untrusted_repo_adds_no_servers() {
    let world = world().await;
    let w = &world.w;
    let shop = w.repos.repo("shop-web", 1);
    let backend = w.repos.repo("backend", 1);
    servers(&shop, "");
    servers(&backend, "");
    let project = world.project(&shop, &[]).await;
    otaq_core::repos::add(
        w.board.store(),
        &otaq_core::git::Git::find().unwrap(),
        &project,
        &backend,
    )
    .await
    .unwrap();
    let t = w.create("SHOP", "Coupons").await;
    let (args, _) = world.start(&t).await;
    let config = mcp_config(&args).expect("--mcp-config");
    assert_eq!(
        config["mcpServers"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["shop-web-db"]
    );
}
