//! A ticket's room (tuq 121, 130, 137; tech spec several-repos, "A ticket gets a room"): starting a ticket in a project
//! with several repos checks every repo out on `otaq/<KEY>` at its base, runs each repo's own setup in its worktree,
//! and starts the agent at the room's root: `rooms/<PROJECT>/<KEY>` holding the repos side by side, or the home's
//! worktree with the other repos inside it. A one-repo ticket starts in today's `wt/<repo>/<KEY>`. Closing the ticket
//! removes every worktree, the room's folder, and the branches of the repos it never committed on.
//!
//! The agent tool is a stand-in `sh` printing the folder it starts in; repos, `OTAQ_HOME` and the tools' home are
//! temporary. Unix only: the stand-in is an `sh` script (Q598).
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use otaq_core::agent_tools::LaunchContext;
use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::agent_tools::claude::trust::{ClaudeConfig, trust_key};
use otaq_core::board::moves::DropTarget;
use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::Actor;
use otaq_core::git::testing::{commit, git};
use otaq_core::repos::{AddRepo, RepoSettings};
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::TestService;
use otaq_core::session::SessionKind;
use tempfile::TempDir;

use crate::common::stand_in::plugin;

/// Prints the folder it starts in, then echoes what is typed.
const SCRIPT: &str = "printf 'CWD %s\\n' \"$PWD\"; exec cat";

fn me() -> Actor {
    Actor::User("me".into())
}

struct World {
    w: TestService,
    /// Claude Code's config file, a scratch one: where the start records a room's trust.
    claude: ClaudeConfig,
    /// Each repo's setup command appends the folder it ran in here.
    setup_log: PathBuf,
    _dir: TempDir,
}

async fn world() -> World {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let plugin_dir = plugin(dir.path());
    let claude_file = dir.path().join("claude.json");
    std::fs::write(&claude_file, "{}").unwrap();
    let claude = ClaudeConfig::new(&claude_file, None);
    let trust = claude.clone();
    let w = TestService::start_with(move |config| ServiceConfig {
        claude: Some(trust),
        launch: Some(LaunchContext {
            bin_dir: bin,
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
    let setup_log = dir.path().join("setup-ran.txt");
    World {
        w,
        claude,
        setup_log,
        _dir: dir,
    }
}

impl World {
    /// Adds the project at `first` (key SHOP), then `others` as more of its repos; each repo's setup command records
    /// where it ran. Returns the project's id.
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
        for other in others {
            let added = otaq_core::repos::add(
                w.board.store(),
                &otaq_core::git::Git::find().unwrap(),
                &project.id,
                other,
            )
            .await
            .unwrap();
            assert!(matches!(added, AddRepo::Added(_)), "{added:?}");
        }
        for repo in otaq_core::repos::list(w.board.store().pool(), &project.id)
            .await
            .unwrap()
        {
            let settings = RepoSettings {
                setup_command: format!("pwd >> '{}'", self.setup_log.display()),
                warm_builds: false,
                ..RepoSettings::default()
            };
            otaq_core::repos::set_settings(w.board.store().pool(), &repo.id, &settings)
                .await
                .unwrap();
        }
        project.id
    }

    /// Starts `t` and returns the folder its agent started in.
    async fn start(&self, t: &Ticket) -> PathBuf {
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
        let line = out
            .lines()
            .find_map(|l| l.trim().strip_prefix("CWD "))
            .expect("the folder it started in")
            .to_owned();
        canonical(Path::new(line.trim()))
    }

    /// Where each repo's setup ran, in order.
    fn setup_ran(&self) -> Vec<PathBuf> {
        std::fs::read_to_string(&self.setup_log)
            .unwrap_or_default()
            .lines()
            .map(|l| canonical(Path::new(l.trim())))
            .collect()
    }
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned())
}

fn head(at: &Path) -> String {
    git(at, &["rev-parse", "HEAD"]).trim().to_owned()
}

fn branch(at: &Path) -> String {
    git(at, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_owned()
}

fn has_branch(repo: &Path, name: &str) -> bool {
    !git(repo, &["branch", "--list", name]).trim().is_empty()
}

/// Each repo's worktree of the started ticket, by repo name.
fn worktree(t: &Ticket, name: &str) -> PathBuf {
    let row = t
        .repos
        .iter()
        .find(|r| r.name == name)
        .expect("the repo's row");
    canonical(Path::new(row.worktree.as_deref().expect("its worktree")))
}

#[tokio::test]
async fn two_repos_without_a_home_sit_side_by_side_in_the_room() {
    let world = world().await;
    let w = &world.w;
    let shop = w.repos.repo("shop-web", 1);
    let backend = w.repos.repo("backend", 2);
    world.project(&shop, &[&backend]).await;
    let t = w.create("SHOP", "Coupons").await;

    let cwd = world.start(&t).await;
    let t = w.board.ticket("SHOP-1").await.unwrap();
    let root = canonical(&w.data.root().join("rooms/SHOP/SHOP-1"));
    assert_eq!(cwd, root, "the agent starts at the room's root");
    // In no repo, so trusted on its own, as a worktree is through its repo.
    let started_in = w.data.root().join("rooms/SHOP/SHOP-1");
    assert_eq!(world.claude.is_trusted(&trust_key(&started_in)), Ok(true));
    assert_eq!(t.room_root().map(|r| canonical(&r)), Some(root.clone()));
    // Every repo on the ticket's branch at its base, by name in the room.
    for (name, repo) in [("shop-web", &shop), ("backend", &backend)] {
        let at = worktree(&t, name);
        assert_eq!(at, root.join(name));
        assert_eq!(branch(&at), "otaq/SHOP-1");
        assert_eq!(head(&at), head(repo), "{name} at its base");
    }
    // Each repo's own setup ran in its worktree.
    let mut ran = world.setup_ran();
    ran.sort();
    let mut expected = vec![root.join("backend"), root.join("shop-web")];
    expected.sort();
    assert_eq!(ran, expected);
    // Nothing changed yet.
    assert!(
        otaq_core::repos::changed(
            w.board.store().pool(),
            &otaq_core::git::Git::find().unwrap(),
            &t.id
        )
        .await
        .unwrap()
        .is_empty()
    );

    // backend gets a commit; shop-web stays at its base.
    commit(&root.join("backend"), "api.txt", "v2\n");
    let changed = otaq_core::repos::changed(
        w.board.store().pool(),
        &otaq_core::git::Git::find().unwrap(),
        &t.id,
    )
    .await
    .unwrap();
    assert_eq!(
        changed.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["backend"]
    );

    // Closing it removes the whole room, and the branch of the repo it never committed on.
    w.review.close("SHOP-1", true, &me()).await.unwrap();
    assert!(!root.exists(), "the room is gone");
    assert!(
        !has_branch(&shop, "otaq/SHOP-1"),
        "shop-web never changed: its branch goes"
    );
    assert!(
        has_branch(&backend, "otaq/SHOP-1"),
        "backend's work stays on its branch"
    );
    let t = w.board.ticket("SHOP-1").await.unwrap();
    assert!(t.repos.iter().all(|r| r.worktree.is_none()));
    assert!(git(&shop, &["worktree", "list"]).lines().count() == 1);
    assert!(git(&backend, &["worktree", "list"]).lines().count() == 1);
}

#[tokio::test]
async fn with_a_home_the_room_is_the_homes_worktree_with_the_repos_inside() {
    let world = world().await;
    let w = &world.w;
    let home = w.repos.repo("shop", 1);
    std::fs::write(home.join("AGENTS.md"), "Shop\n").unwrap();
    git(&home, &["add", "AGENTS.md"]);
    git(&home, &["commit", "--quiet", "-m", "docs"]);
    let backend = w.repos.repo("shop/services/backend", 1);
    // frontend is kept outside the home's folder: it sits in the room at its name, and the home's git is never told
    // to ignore `frontend/`, which could be the home's own content in the user's checkout.
    let frontend = w.repos.repo("frontend", 1);
    let project = world.project(&home, &[&backend, &frontend]).await;
    sqlx::query("UPDATE project_repos SET home = TRUE WHERE project_id = ? AND name = 'shop'")
        .bind(&project)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    let t = w.create("SHOP", "Coupons").await;

    let cwd = world.start(&t).await;
    let t = w.board.ticket("SHOP-1").await.unwrap();
    let root = canonical(&w.data.root().join("rooms/SHOP/SHOP-1"));
    assert_eq!(cwd, root);
    assert_eq!(
        worktree(&t, "shop"),
        root,
        "the home's worktree is the root"
    );
    assert!(root.join("AGENTS.md").is_file());
    assert_eq!(branch(&root), "otaq/SHOP-1");
    let inside = worktree(&t, "backend");
    assert_eq!(
        inside,
        root.join("services/backend"),
        "backend sits where it does in the home"
    );
    assert_eq!(branch(&inside), "otaq/SHOP-1");
    assert_eq!(head(&inside), head(&backend));
    assert_eq!(worktree(&t, "frontend"), root.join("frontend"));
    assert_eq!(
        world
            .claude
            .is_trusted(&trust_key(&w.data.root().join("rooms/SHOP/SHOP-1"))),
        Ok(false),
        "the home's worktree is trusted through the home"
    );
    // The home's git ignores only the repo that sits inside its folder in the user's checkout too.
    let common = git(
        &home,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let exclude =
        std::fs::read_to_string(Path::new(common.trim()).join("info/exclude")).unwrap_or_default();
    assert!(
        exclude.lines().any(|l| l == "/services/backend/"),
        "{exclude}"
    );
    assert!(!exclude.contains("frontend"), "{exclude}");
    assert_eq!(
        git(&root, &["status", "--porcelain"]).trim(),
        "?? frontend/"
    );
    // Neither the inside repo nor the one at its name is the home's change: nothing changed.
    assert!(
        otaq_core::repos::changed(
            w.board.store().pool(),
            &otaq_core::git::Git::find().unwrap(),
            &t.id
        )
        .await
        .unwrap()
        .is_empty()
    );
    let mut ran = world.setup_ran();
    ran.sort();
    let mut expected = vec![root.clone(), inside.clone(), root.join("frontend")];
    expected.sort();
    assert_eq!(ran, expected);

    w.review.close("SHOP-1", true, &me()).await.unwrap();
    assert!(!root.exists());
    assert!(!has_branch(&home, "otaq/SHOP-1"));
    assert!(!has_branch(&backend, "otaq/SHOP-1"));
    assert!(!has_branch(&frontend, "otaq/SHOP-1"));
}

#[tokio::test]
async fn a_one_repo_ticket_starts_in_todays_worktree() {
    let world = world().await;
    let w = &world.w;
    let shop = w.repos.repo("shop-web", 1);
    world.project(&shop, &[]).await;
    let t = w.create("SHOP", "Coupons").await;

    let cwd = world.start(&t).await;
    let t = w.board.ticket("SHOP-1").await.unwrap();
    let wt = canonical(&w.data.root().join("wt/shop-web/SHOP-1"));
    assert_eq!(cwd, wt);
    assert_eq!(t.room_root().map(|r| canonical(&r)), Some(wt.clone()));
    assert_eq!(world.setup_ran(), vec![wt.clone()]);
    assert!(
        !w.data.root().join("rooms").exists(),
        "no room folder for one repo"
    );
    assert_eq!(
        world
            .claude
            .is_trusted(&trust_key(&w.data.root().join("wt/shop-web/SHOP-1"))),
        Ok(false),
        "a worktree's trust is its repo's"
    );

    w.review.close("SHOP-1", true, &me()).await.unwrap();
    assert!(!wt.exists());
    assert!(
        has_branch(&shop, "otaq/SHOP-1"),
        "a one-repo ticket's branch stays, as today"
    );
}

#[tokio::test]
async fn a_failed_setup_in_one_repo_leaves_nothing_in_any() {
    let world = world().await;
    let w = &world.w;
    let shop = w.repos.repo("shop-web", 1);
    let backend = w.repos.repo("backend", 1);
    let project = world.project(&shop, &[&backend]).await;
    let repos = otaq_core::repos::list(w.board.store().pool(), &project)
        .await
        .unwrap();
    let failing = RepoSettings {
        setup_command: "exit 3".into(),
        warm_builds: false,
        ..RepoSettings::default()
    };
    otaq_core::repos::set_settings(w.board.store().pool(), &repos[1].id, &failing)
        .await
        .unwrap();
    let t = w.create("SHOP", "Coupons").await;
    w.board
        .move_ticket("SHOP-1", DropTarget::ReadyForDev, true, &me())
        .await
        .unwrap();
    let outcome = w
        .starter
        .start("SHOP-1", &me(), otaq_core::session::Start::Auto)
        .await
        .unwrap();
    assert!(
        matches!(outcome, otaq_core::start::StartOutcome::Interrupted { .. }),
        "{outcome:?}"
    );
    assert!(!w.data.root().join("rooms/SHOP/SHOP-1").exists());
    for repo in [&shop, &backend] {
        assert!(!has_branch(repo, "otaq/SHOP-1"));
        assert_eq!(git(repo, &["worktree", "list"]).lines().count(), 1);
    }
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    assert!(
        t.repos
            .iter()
            .all(|r| r.worktree.is_none() && r.branch.is_none())
    );
}

/// A repo removed from the project while a ticket works keeps its row for that ticket (133): the room keeps its
/// worktree, and closing the ticket removes it with the rest.
#[tokio::test]
async fn closing_removes_the_worktree_of_a_repo_removed_meanwhile() {
    let world = world().await;
    let w = &world.w;
    let shop = w.repos.repo("shop-web", 1);
    let backend = w.repos.repo("backend", 1);
    let project = world.project(&shop, &[&backend]).await;
    let t = w.create("SHOP", "Coupons").await;
    world.start(&t).await;
    let root = canonical(&w.data.root().join("rooms/SHOP/SHOP-1"));
    assert!(root.join("backend").is_dir());

    let repos = otaq_core::repos::list(w.board.store().pool(), &project)
        .await
        .unwrap();
    let removed = otaq_core::repos::remove(
        w.board.store(),
        &otaq_core::git::Git::find().unwrap(),
        &repos[1].id,
    )
    .await
    .unwrap();
    assert_eq!(removed, otaq_core::repos::RemoveRepo::Removed);
    let t = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(t.room_root().map(|r| canonical(&r)), Some(root.clone()));

    w.review.close("SHOP-1", true, &me()).await.unwrap();
    assert!(
        !root.exists(),
        "the whole room is gone, the removed repo's worktree too"
    );
    assert_eq!(git(&backend, &["worktree", "list"]).lines().count(), 1);
    assert!(!has_branch(&backend, "otaq/SHOP-1"));
}

/// Done in a project with a home, its builds kept (warm builds on): each repo's build is kept and its worktree
/// removed inside ones first, so the home's build never takes the worktrees of the repos inside it (its git ignores
/// them). Every repo's `git worktree list` is back to its own checkout alone, nothing prunable, and the ticket's
/// branch is checked out nowhere.
#[tokio::test]
async fn done_with_a_home_and_kept_builds_leaves_no_worktree_record_in_any_repo() {
    let world = world().await;
    let w = &world.w;
    let home = w.repos.repo("shop", 1);
    let backend = w.repos.repo("shop/backend", 1);
    let frontend = w.repos.repo("shop/frontend", 1);
    let project = world.project(&home, &[&backend, &frontend]).await;
    sqlx::query("UPDATE project_repos SET home = TRUE WHERE project_id = ? AND name = 'shop'")
        .bind(&project)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    for repo in otaq_core::repos::list(w.board.store().pool(), &project)
        .await
        .unwrap()
    {
        let settings = RepoSettings {
            warm_builds: true,
            ..RepoSettings::default()
        };
        otaq_core::repos::set_settings(w.board.store().pool(), &repo.id, &settings)
            .await
            .unwrap();
    }
    let t = w.create("SHOP", "Coupons").await;
    world.start(&t).await;
    let root = canonical(&w.data.root().join("rooms/SHOP/SHOP-1"));
    assert!(root.join("backend").is_dir() && root.join("frontend").is_dir());
    // A build in the inside repo, gitignored there, and work on its branch.
    let inside = root.join("backend");
    std::fs::write(inside.join(".gitignore"), "dist/\n").unwrap();
    git(&inside, &["add", ".gitignore"]);
    git(&inside, &["commit", "--quiet", "-m", "ignore dist"]);
    std::fs::create_dir_all(inside.join("dist")).unwrap();
    std::fs::write(inside.join("dist/app.js"), "built\n").unwrap();

    w.review.close("SHOP-1", true, &me()).await.unwrap();
    assert!(!root.exists(), "the room is gone");
    for (name, repo) in [
        ("shop", &home),
        ("backend", &backend),
        ("frontend", &frontend),
    ] {
        let list = git(repo, &["worktree", "list", "--porcelain"]);
        assert!(!list.contains("rooms/SHOP/SHOP-1"), "{name}: {list}");
        assert!(!list.contains("prunable"), "{name}: {list}");
        assert_eq!(
            list.lines().filter(|l| l.starts_with("worktree ")).count(),
            1,
            "{name}: {list}"
        );
    }
    assert!(
        has_branch(&backend, "otaq/SHOP-1"),
        "backend's work stays on its branch"
    );
    // Checked out nowhere: it can be deleted.
    git(&backend, &["branch", "-D", "otaq/SHOP-1"]);
}
