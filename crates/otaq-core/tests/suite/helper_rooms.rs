//! A helper's room in a several-repo ticket (tuq 122, 047; several-repos piece 5): the helper of piece `n` works in
//! `rooms/<PROJECT>/<KEY>.<n>/`, shaped like the ticket's room, every repo on `otaq/<KEY>.<n>` from the ticket's branch
//! in that repo. Merging the piece brings each repo the helper changed into the ticket's branch of that repo and says
//! so per repo; a repo it didn't change keeps its branch untouched; a conflict names its repo. Dropping the piece, or
//! the ticket's Done, removes the whole room. One-repo helpers are `helpers.rs`'s.
//!
//! The tools are `sh` printing what they were given; repositories, `OTAQ_HOME` and the tools' home are temporary.
//! Unix only: the tool is an `sh` script.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use otaq_core::agent_tools::LaunchContext;
use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::board::BoardError;
use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::Ticket;
use otaq_core::caller::Caller;
use otaq_core::domain::{Actor, Status};
use otaq_core::git::testing::{commit, git};
use otaq_core::helpers::{Helper, HelperStatus};
use otaq_core::repos::{AddRepo, RepoSettings};
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::{AgentShell, TestService};

/// Keeps running, printing the folder it started in.
const PRINTS_ITS_FOLDER: &str = "printf 'CWD %s\\n' \"$PWD\"; exec sleep 60";

fn sh_launch(config: ServiceConfig) -> ServiceConfig {
    ServiceConfig {
        launch: Some(LaunchContext {
            bin_dir: "/nonexistent".into(),
            plugin_dir: "/nonexistent/plugin".into(),
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: ClaudeLaunch {
                program: vec![
                    "sh".into(),
                    "-c".into(),
                    PRINTS_ITS_FOLDER.into(),
                    "sh".into(),
                ],
                config_dir: None,
            },
        }),
        ..config
    }
}

fn me() -> Actor {
    Actor::User("me".into())
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned())
}

fn head(at: &Path, rev: &str) -> String {
    git(at, &["rev-parse", rev]).trim().to_owned()
}

fn has_branch(repo: &Path, name: &str) -> bool {
    !git(repo, &["branch", "--list", name]).trim().is_empty()
}

fn refusal(e: BoardError) -> String {
    assert!(e.refusal().is_some(), "{e:?}");
    e.to_string()
}

/// The project SHOP at `first`, with `others` as more of its repos (no setup, no warm builds); `home` marks one repo
/// (by name) as the home.
async fn project(w: &TestService, first: &Path, others: &[&Path], home: Option<&str>) {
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
            warm_builds: false,
            ..RepoSettings::default()
        };
        otaq_core::repos::set_settings(w.board.store().pool(), &repo.id, &settings)
            .await
            .unwrap();
    }
    if let Some(home) = home {
        sqlx::query("UPDATE project_repos SET home = TRUE WHERE project_id = ? AND name = ?")
            .bind(&project.id)
            .bind(home)
            .execute(w.board.store().pool())
            .await
            .unwrap();
    }
}

/// A ticket at work in Dev in its room (as the start makes it) with its agent in charge.
async fn at_work(w: &TestService) -> (Ticket, AgentShell, Caller) {
    let t = w.create("SHOP", "Avatar").await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    w.force_status(&t, Status::Working).await;
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    let agent = w.agent_shell(&t).await;
    let caller = Caller::Agent {
        ticket: t.key.clone(),
        ticket_id: t.id.clone(),
        session: agent.session.clone(),
    };
    (t, agent, caller)
}

/// The ticket's worktree of repo `name`.
fn ticket_worktree(t: &Ticket, name: &str) -> PathBuf {
    let row = t.repos.iter().find(|r| r.name == name).expect("its row");
    PathBuf::from(row.worktree.as_deref().expect("its worktree"))
}

async fn start(w: &TestService, caller: &Caller, piece: u32, title: &str) -> Helper {
    w.helpers
        .start(caller, "SHOP-1", piece, title, None)
        .await
        .unwrap()
        .helper
}

/// Two repos without a home: the helper's room holds both, side by side, each on the helper's branch from the
/// ticket's; its session starts at the room's root. A piece changing both repos merges into both of the ticket's
/// branches, one squash each, and the room goes.
#[tokio::test(flavor = "multi_thread")]
async fn a_piece_changing_two_repos_merges_into_both() {
    let w = TestService::start_with(sh_launch).await;
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    project(&w, &backend, &[&frontend], None).await;
    let (t, _agent, caller) = at_work(&w).await;
    let (t_back, t_front) = (
        ticket_worktree(&t, "backend"),
        ticket_worktree(&t, "frontend"),
    );
    commit(&t_back, "api.rs", "fn api() {}\n");
    let ticket_back_head = head(&t_back, "HEAD");

    let helper = start(&w, &caller, 1, "Avatar endpoint and header").await;
    let root = w.data.room_path("SHOP", "SHOP-1.1").unwrap();
    assert_eq!(PathBuf::from(&helper.worktree), root, "the room's root");
    let (h_back, h_front) = (root.join("backend"), root.join("frontend"));
    for (at, from) in [(&h_back, &t_back), (&h_front, &t_front)] {
        assert!(at.join(".git").exists(), "{}", at.display());
        assert_eq!(
            git(at, &["branch", "--show-current"]).trim(),
            "otaq/SHOP-1.1"
        );
        assert_eq!(
            head(at, "HEAD"),
            head(from, "HEAD"),
            "from the ticket's head"
        );
    }
    assert_eq!(head(&h_back, "HEAD"), ticket_back_head);
    let session = helper.session.clone().unwrap();
    let out = w.wait_for_output(&session, "CWD ").await;
    let cwd = out
        .lines()
        .find_map(|l| l.trim().strip_prefix("CWD "))
        .expect("where it started");
    assert_eq!(canonical(Path::new(cwd.trim())), canonical(&root));

    // Uncommitted work in one repo refuses the merge, naming the repo.
    std::fs::write(h_front.join("wip.tsx"), "x").unwrap();
    let e = w.helpers.merge(&caller, "SHOP-1", 1).await.unwrap_err();
    assert_eq!(refusal(e), "1.1 has 1 uncommitted file in frontend");
    std::fs::remove_file(h_front.join("wip.tsx")).unwrap();

    commit(&h_back, "avatar.rs", "pub fn avatar() {}\n");
    commit(&h_front, "header.tsx", "<Avatar />\n");
    let diff = w.helpers.diff(&caller, "SHOP-1", 1).await.unwrap();
    let mut files: Vec<&str> = diff.files.iter().map(|f| f.path.as_str()).collect();
    files.sort();
    assert_eq!(files, ["backend/avatar.rs", "frontend/header.tsx"]);
    assert!(diff.patch.contains("b/backend/avatar.rs"), "{}", diff.patch);
    assert!(
        diff.patch.contains("b/frontend/header.tsx"),
        "{}",
        diff.patch
    );

    let reply = w.helpers.merge(&caller, "SHOP-1", 1).await.unwrap();
    assert_eq!(
        reply.text,
        "Merged 1.1 (Avatar endpoint and header): backend into otaq/SHOP-1 (1 file), frontend into otaq/SHOP-1 \
         (1 file). Its room is removed; its branches stay until SHOP-1 is Done."
    );
    assert_eq!(reply.helper.status, HelperStatus::Merged);
    let mut recorded = reply.helper.files.clone();
    recorded.sort();
    assert_eq!(recorded, ["backend/avatar.rs", "frontend/header.tsx"]);
    // One squash commit on each of the ticket's branches, in its worktree.
    for (at, file) in [(&t_back, "avatar.rs"), (&t_front, "header.tsx")] {
        assert!(at.join(file).is_file(), "{file}");
        assert_eq!(
            git(at, &["log", "-1", "--format=%s"]).trim(),
            "Avatar endpoint and header (1.1)"
        );
        assert!(git(at, &["status", "--porcelain"]).trim().is_empty());
    }
    assert!(!root.exists(), "the room is removed");
    assert!(has_branch(&backend, "otaq/SHOP-1.1"), "its branches stay");
    assert!(has_branch(&frontend, "otaq/SHOP-1.1"));

    // Done takes the helper's branches in every repo.
    w.review.close("SHOP-1", true, &me()).await.unwrap();
    for repo in [&backend, &frontend] {
        assert!(!has_branch(repo, "otaq/SHOP-1.1"), "{}", repo.display());
    }
    w.stop().await;
}

/// A piece changing one of two repos merges into that repo's branch only: the other ticket branch is untouched. A
/// conflict names its repo and merges nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_piece_changing_one_repo_leaves_the_other_untouched() {
    let w = TestService::start_with(sh_launch).await;
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    project(&w, &backend, &[&frontend], None).await;
    let (t, _agent, caller) = at_work(&w).await;
    let (t_back, t_front) = (
        ticket_worktree(&t, "backend"),
        ticket_worktree(&t, "frontend"),
    );
    let front_before = head(&t_front, "HEAD");

    let helper = start(&w, &caller, 2, "Avatar endpoint").await;
    let root = PathBuf::from(&helper.worktree);
    let h_back = root.join("backend");
    commit(&h_back, "file1.txt", "helper\n");
    // The ticket's branch changed the same file meanwhile: a conflict in backend.
    commit(&t_back, "file1.txt", "ticket\n");
    let e = w.helpers.merge(&caller, "SHOP-1", 2).await.unwrap_err();
    let text = refusal(e);
    assert!(
        text.starts_with(
            "1.2 conflicts with otaq/SHOP-1 in backend (file1.txt): nothing was merged."
        ),
        "{text}"
    );
    assert!(
        text.contains("`git -C backend merge otaq/SHOP-1`"),
        "{text}"
    );
    assert_eq!(
        git(&t_back, &["log", "-1", "--format=%s"]).trim(),
        "edit file1.txt",
        "nothing merged"
    );

    // The helper merges it in and resolves; the piece then lands in backend only.
    git(&h_back, &["merge", "--quiet", "-X", "ours", "otaq/SHOP-1"]);
    let reply = w.helpers.merge(&caller, "SHOP-1", 2).await.unwrap();
    assert_eq!(
        reply.text,
        "Merged 1.2 (Avatar endpoint): backend into otaq/SHOP-1 (1 file); frontend unchanged. Its room is removed; its \
         branches stay until SHOP-1 is Done."
    );
    assert_eq!(reply.helper.files, ["backend/file1.txt"]);
    assert_eq!(
        git(&t_back, &["log", "-1", "--format=%s"]).trim(),
        "Avatar endpoint (1.2)"
    );
    assert_eq!(head(&t_front, "HEAD"), front_before, "frontend untouched");
    assert_eq!(head(&frontend, "otaq/SHOP-1"), front_before);
    assert!(!root.exists());
    w.stop().await;
}

/// With a home, the helper's room is the home's worktree with the other repo inside it, where it sits in the
/// ticket's room; dropping the piece removes the whole room and its branch in every repo.
#[tokio::test(flavor = "multi_thread")]
async fn with_a_home_the_room_has_the_ticket_shape_and_drop_removes_it_all() {
    let w = TestService::start_with(sh_launch).await;
    let home = w.repos.repo("shop", 1);
    let backend = w.repos.repo("shop/services/backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    project(&w, &home, &[&backend, &frontend], Some("shop")).await;
    let (t, _agent, caller) = at_work(&w).await;
    assert_eq!(
        canonical(&ticket_worktree(&t, "backend")),
        canonical(&t.room_root().unwrap().join("services/backend"))
    );

    let helper = start(&w, &caller, 1, "Avatar").await;
    let root = w.data.room_path("SHOP", "SHOP-1.1").unwrap();
    assert_eq!(PathBuf::from(&helper.worktree), root);
    for at in [
        root.clone(),
        root.join("services/backend"),
        root.join("frontend"),
    ] {
        assert!(at.join(".git").exists(), "{}", at.display());
        assert_eq!(
            git(&at, &["branch", "--show-current"]).trim(),
            "otaq/SHOP-1.1"
        );
    }
    // The other repos are never the home's uncommitted files: the helper can hand back.
    commit(&root.join("services/backend"), "avatar.rs", "x\n");
    let helper_caller = Caller::Helper {
        ticket: t.key.clone(),
        ticket_id: t.id.clone(),
        session: helper.session.clone().unwrap(),
    };
    w.helpers
        .done(&helper_caller, "Avatar done.")
        .await
        .unwrap();

    w.helpers
        .drop_piece(&caller, "SHOP-1", 1, "Not needed after all.")
        .await
        .unwrap();
    assert!(!root.exists(), "the whole room goes");
    for repo in [&home, &backend, &frontend] {
        assert!(!has_branch(repo, "otaq/SHOP-1.1"), "{}", repo.display());
        assert_eq!(
            git(repo, &["worktree", "list"]).lines().count(),
            2,
            "only the ticket's worktree is left in {}",
            repo.display()
        );
    }
    w.stop().await;
}

/// A several-repo helper's prime (several-repos piece 6): "in this room", the ticket's branch per repo it merges
/// into, and the Repos section read in its own room, each repo's skill pointing at its file there.
#[tokio::test(flavor = "multi_thread")]
async fn a_helpers_prime_lists_its_rooms_repos() {
    let w = TestService::start_with(sh_launch).await;
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    project(&w, &backend, &[&frontend], None).await;
    let (t, _agent, caller) = at_work(&w).await;
    let helper = start(&w, &caller, 1, "Avatar").await;
    let root = PathBuf::from(&helper.worktree);
    let skill = root.join("frontend/.claude/skills/run-tests");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: run-tests\ndescription: Runs the UI's tests.\n---\nRun them.\n",
    )
    .unwrap();
    std::fs::write(root.join("backend/AGENTS.md"), "API rules.\n").unwrap();
    let helper_caller = Caller::Helper {
        ticket: t.key.clone(),
        ticket_id: t.id.clone(),
        session: helper.session.clone().unwrap(),
    };
    let prime = w.helpers.prime(&helper_caller).await.unwrap();
    let text = otaq_core::helpers::prime::render(&prime);
    assert!(
        text.contains(
            "Work only on this piece, in this room, on the branch otaq/SHOP-1.1 in every repo. The agent in charge \
             of SHOP-1 reviews your work and merges it into the ticket's branch of each repo you change: backend \
             `otaq/SHOP-1`, frontend `otaq/SHOP-1`.\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("\n## Repos\n\nYour room holds the project's 2 repos"),
        "{text}"
    );
    assert!(
        text.contains("- backend (`backend/`): read backend/AGENTS.md before changing it.\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "  - frontend \u{b7} run-tests: Runs the UI's tests. Read frontend/.claude/skills/run-tests/SKILL.md \
             and follow it when relevant.\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("- Commit your work in each repo you change;"),
        "{text}"
    );
    w.stop().await;
}

/// A helper's start that fails part-way (frontend's setup command fails after both worktrees were made) leaves nothing
/// half-made in any repo (tuq 035): no worktree and no branch of the helper in either repo, and no room folder. The
/// next start is a fresh one, which goes through once the setup works.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_start_removes_what_it_made_in_every_repo() {
    let w = TestService::start_with(sh_launch).await;
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    project(&w, &backend, &[&frontend], None).await;
    let set_setup = |command: &'static str| {
        let w = &w;
        async move {
            let project = w.board.project("SHOP").await.unwrap();
            let repo = project.repos.iter().find(|r| r.name == "frontend").unwrap();
            let settings = RepoSettings {
                setup_command: command.to_owned(),
                warm_builds: false,
                ..RepoSettings::read(&repo.settings_json)
            };
            otaq_core::repos::set_settings(w.board.store().pool(), &repo.id, &settings)
                .await
                .unwrap();
        }
    };
    set_setup("exit 3").await;
    let (_t, _agent, caller) = at_work(&w).await;
    let room = w.data.room_path("SHOP", "SHOP-1.2").unwrap();

    let failed = w
        .helpers
        .start(&caller, "SHOP-1", 2, "Avatar endpoint", None)
        .await;
    assert!(failed.is_err(), "{failed:?}");
    for repo in [&backend, &frontend] {
        assert!(!has_branch(repo, "otaq/SHOP-1.2"), "{}", repo.display());
        let worktrees = git(repo, &["worktree", "list", "--porcelain"]);
        assert!(!worktrees.contains("SHOP-1.2"), "{worktrees}");
    }
    assert!(!room.exists(), "the room's folder is gone");

    // Retry: a fresh start, every repo's worktree made again and set up.
    set_setup("true").await;
    let helper = start(&w, &caller, 2, "Avatar endpoint").await;
    let root = PathBuf::from(&helper.worktree);
    assert!(root.join("backend").join(".git").exists());
    assert!(root.join("frontend").join(".git").exists());
    assert!(has_branch(&backend, "otaq/SHOP-1.2") && has_branch(&frontend, "otaq/SHOP-1.2"));
    w.stop().await;
}

/// The project SHOP with a home `product` holding `backend` and `frontend`, as an Otaq-made home is laid out (0.4
/// regression issue 8's PROD), and a ticket at work in its room.
async fn home_with_two_repos(w: &TestService) -> ([PathBuf; 3], Caller) {
    let home = w.repos.repo("product", 1);
    let backend = w.repos.repo("product/backend", 1);
    let frontend = w.repos.repo("product/frontend", 1);
    project(w, &home, &[&backend, &frontend], Some("product")).await;
    let (_t, _agent, caller) = at_work(w).await;
    ([home, backend, frontend], caller)
}

/// No folder and no worktree record of the helper's room is left in any repo: only the repo's own checkout and the
/// ticket's worktree.
fn no_helper_room_left(root: &Path, repos: &[PathBuf]) {
    assert!(!root.exists(), "the whole room goes: {}", root.display());
    for repo in repos {
        let worktrees = git(repo, &["worktree", "list", "--porcelain"]);
        assert_eq!(
            worktrees.matches("worktree ").count(),
            2,
            "only the ticket's worktree is left in {}: {worktrees}",
            repo.display()
        );
    }
}

/// With a home, a piece changing one repo (frontend) is brought back and its whole room goes: the home's worktree, both
/// repos' worktrees inside it and what a repo held beside its tracked files (an ignored `node_modules/`).
#[tokio::test(flavor = "multi_thread")]
async fn with_a_home_bringing_back_a_piece_changing_one_repo_removes_its_whole_room() {
    let w = TestService::start_with(sh_launch).await;
    let (repos, caller) = home_with_two_repos(&w).await;
    std::fs::write(repos[2].join(".git/info/exclude"), "node_modules/\n").unwrap();
    let helper = start(&w, &caller, 2, "Tests line in the frontend guide").await;
    let root = PathBuf::from(&helper.worktree);
    let h_front = root.join("frontend");
    commit(&h_front, "guide.md", "Tests: run node test.js\n");
    std::fs::create_dir_all(h_front.join("node_modules/pkg")).unwrap();
    std::fs::write(h_front.join("node_modules/pkg/index.js"), "x").unwrap();

    let reply = w.helpers.merge(&caller, "SHOP-1", 2).await.unwrap();
    assert_eq!(reply.helper.files, ["frontend/guide.md"]);
    no_helper_room_left(&root, &repos);
    w.stop().await;
}

/// With a home, a piece changing two repos (backend and frontend, inside the home) is brought back and its whole room
/// goes, as a dropped piece's does.
#[tokio::test(flavor = "multi_thread")]
async fn with_a_home_bringing_back_a_piece_changing_two_repos_removes_its_whole_room() {
    let w = TestService::start_with(sh_launch).await;
    let (repos, caller) = home_with_two_repos(&w).await;
    let helper = start(&w, &caller, 1, "Tests line in both AGENTS.md").await;
    let root = PathBuf::from(&helper.worktree);
    commit(
        &root.join("backend"),
        "AGENTS.md",
        "Tests: run node test.js\n",
    );
    commit(
        &root.join("frontend"),
        "AGENTS.md",
        "Tests: run node test.js\n",
    );

    let reply = w.helpers.merge(&caller, "SHOP-1", 1).await.unwrap();
    let mut files = reply.helper.files.clone();
    files.sort();
    assert_eq!(files, ["backend/AGENTS.md", "frontend/AGENTS.md"]);
    no_helper_room_left(&root, &repos);

    let helper = start(&w, &caller, 3, "Not needed").await;
    let root = PathBuf::from(&helper.worktree);
    commit(&root.join("backend"), "x.md", "x\n");
    commit(&root.join("frontend"), "x.md", "x\n");
    w.helpers
        .drop_piece(&caller, "SHOP-1", 3, "Not needed after all.")
        .await
        .unwrap();
    no_helper_room_left(&root, &repos);
    w.stop().await;
}

/// A room that can't be removed yet (as Windows refuses a folder a process still holds; here its root can't be
/// written) is tried again later: once it can go, the whole room and its worktree records go without anyone asking.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_room_that_cant_go_yet_is_removed_on_a_later_try() {
    use std::os::unix::fs::PermissionsExt;

    let w = TestService::start_with(sh_launch).await;
    let (repos, caller) = home_with_two_repos(&w).await;
    let helper = start(&w, &caller, 1, "Tests line in both AGENTS.md").await;
    let root = PathBuf::from(&helper.worktree);
    commit(
        &root.join("backend"),
        "AGENTS.md",
        "Tests: run node test.js\n",
    );
    commit(
        &root.join("frontend"),
        "AGENTS.md",
        "Tests: run node test.js\n",
    );
    let held = |mode: u32| {
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    held(0o555);
    w.helpers.merge(&caller, "SHOP-1", 1).await.unwrap();
    assert!(root.exists(), "the room couldn't go yet");
    held(0o755);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while root.exists() && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // A record git kept goes right after the folder.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    no_helper_room_left(&root, &repos);
    w.stop().await;
}

/// Waits up to 10 s for `done`.
async fn eventually(mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !done() && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// A user's own worktree of `repo` whose folder they deleted: git keeps its record until the user prunes it. The list
/// of `repo`'s worktrees then.
fn users_gone_worktree(w: &TestService, repo: &Path) -> String {
    let mine = w.repos.root().join("mine");
    git(
        repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "mine",
            &mine.display().to_string(),
        ],
    );
    std::fs::remove_dir_all(&mine).unwrap();
    git(repo, &["worktree", "list", "--porcelain"])
}

/// Removing a helper's room touches no other worktree record of the user's repo (0.4 regression issue 8, reviewed):
/// one of the user's own whose folder is gone stays listed, as git keeps it until the user prunes.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_room_going_leaves_the_users_own_worktree_records() {
    let w = TestService::start_with(sh_launch).await;
    let (repos, caller) = home_with_two_repos(&w).await;
    let before = users_gone_worktree(&w, &repos[1]);
    let helper = start(&w, &caller, 1, "Tests line in backend").await;
    let root = PathBuf::from(&helper.worktree);
    commit(&root.join("backend"), "AGENTS.md", "Tests\n");
    w.helpers.merge(&caller, "SHOP-1", 1).await.unwrap();
    assert!(!root.exists());
    assert!(before.contains("branch refs/heads/mine"), "{before}");
    let after = git(&repos[1], &["worktree", "list", "--porcelain"]);
    assert!(after.contains("branch refs/heads/mine"), "{after}");
    w.stop().await;
}

/// A dropped piece's branch that a worktree record still held while its room couldn't go (here a locked worktree in a
/// room whose root can't be written) is deleted on the later try that removes the room (0.4 regression issue 8,
/// reviewed).
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_pieces_branch_held_by_its_room_goes_with_the_room() {
    use std::os::unix::fs::PermissionsExt;

    let w = TestService::start_with(sh_launch).await;
    let (repos, caller) = home_with_two_repos(&w).await;
    let helper = start(&w, &caller, 1, "Not needed").await;
    let root = PathBuf::from(&helper.worktree);
    let front = root.join("frontend");
    commit(&front, "x.md", "x\n");
    git(
        &repos[2],
        &["worktree", "lock", &front.display().to_string()],
    );
    let held = |mode: u32| {
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    held(0o555);
    w.helpers
        .drop_piece(&caller, "SHOP-1", 1, "Not needed after all.")
        .await
        .unwrap();
    assert!(root.exists(), "the room couldn't go yet");
    assert!(
        has_branch(&repos[2], &helper.branch),
        "the locked worktree still holds frontend's branch"
    );
    assert!(!has_branch(&repos[1], &helper.branch));
    held(0o755);
    eventually(|| !root.exists() && !has_branch(&repos[2], &helper.branch)).await;
    assert!(
        !has_branch(&repos[2], &helper.branch),
        "the branch goes with the room"
    );
    no_helper_room_left(&root, &repos);
    w.stop().await;
}

/// The later tries stop once the helper no longer has that room (0.4 regression issue 8, reviewed): its folder is then
/// left alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_room_isnt_tried_again_once_its_helper_moved_on() {
    use std::os::unix::fs::PermissionsExt;

    let w = TestService::start_with(sh_launch).await;
    let (_repos, caller) = home_with_two_repos(&w).await;
    let helper = start(&w, &caller, 1, "Tests line in backend").await;
    let root = PathBuf::from(&helper.worktree);
    commit(&root.join("backend"), "AGENTS.md", "Tests\n");
    let held = |mode: u32| {
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    held(0o555);
    w.helpers.merge(&caller, "SHOP-1", 1).await.unwrap();
    assert!(root.exists(), "the room couldn't go yet");
    sqlx::query("UPDATE helpers SET worktree = ? WHERE id = ?")
        .bind("/elsewhere")
        .bind(&helper.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    held(0o755);
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert!(root.exists(), "no longer tried");
    w.stop().await;
}
