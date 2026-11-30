//! Approve & merge of a ticket that changed several repos (tuq 136, 137; tech spec several-repos, decisions 6 and 7):
//! every changed repo is prepared before any target moves, so all land or none. A conflict lands nothing and goes to
//! the agent; a repo's merge check runs in a scratch room holding the other repos at their latest; a target that
//! moves between preparing and landing leaves the landed repos landed, Needs you, and Retry lands the rest.
//!
//! Each repo's own folder stands for the user's checkout, with `main` checked out. Unix only: the hooks are `sh`.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::{EventKind, Ticket};
use otaq_core::domain::{Actor, AutoMergeStop, Status};
use otaq_core::git::testing::{commit, git};
use otaq_core::repos::{AddRepo, RepoSettings};
use otaq_core::review::LocalMergeOutcome;
use otaq_core::service::testing::TestService;

fn me() -> Actor {
    Actor::User("me".into())
}

/// The project SHOP with the repos `backend` and `frontend` side by side (no home); their checkouts.
async fn shop(w: &TestService) -> (PathBuf, PathBuf) {
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    let project = w
        .board
        .add_project(&AddProject {
            path: backend.display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let added = otaq_core::repos::add(
        w.board.store(),
        &otaq_core::git::Git::find().unwrap(),
        &project.id,
        &frontend,
    )
    .await
    .unwrap();
    assert!(matches!(added, AddRepo::Added(_)), "{added:?}");
    (backend, frontend)
}

/// Sets `repo`'s merge check (137).
async fn merge_check(w: &TestService, name: &str, command: &str) {
    let project = w.board.project("SHOP").await.unwrap();
    let repo = project.repos.iter().find(|r| r.name == name).unwrap();
    let settings = RepoSettings {
        merge_check: Some(command.to_owned()),
        warm_builds: false,
        ..RepoSettings::read(&repo.settings_json)
    };
    otaq_core::repos::set_settings(w.board.store().pool(), &repo.id, &settings)
        .await
        .unwrap();
}

/// A ticket started in both repos, waiting in Review; its worktree in each, backend's first.
async fn started(w: &TestService, title: &str) -> (Ticket, PathBuf, PathBuf) {
    let t = w.create("SHOP", title).await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    let wt = |name: &str| {
        PathBuf::from(
            t.repos
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.worktree.clone())
                .unwrap(),
        )
    };
    let (back, front) = (wt("backend"), wt("frontend"));
    (t, back, front)
}

async fn in_review(w: &TestService, t: &Ticket) -> Ticket {
    w.force_status(t, Status::WaitingForYou).await;
    w.board.ticket(&t.key.to_string()).await.unwrap()
}

async fn rows(w: &TestService, t: &Ticket) -> Vec<otaq_core::repos::TicketRepo> {
    otaq_core::repos::tickets::of_ticket(w.board.store().pool(), &t.id)
        .await
        .unwrap()
}

fn main_of(repo: &Path) -> String {
    git(repo, &["rev-parse", "main"])
}

/// A hook script in the repository's `.git/hooks` (shared by its worktrees and Otaq's scratch worktree).
fn hook(repo: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = repo.join(".git/hooks").join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn two_changed_repos_land_together_as_one_squash_commit_each() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "GET /users/:id/avatar\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    let t = in_review(&w, &t).await;
    let (back_main, front_main) = (main_of(&backend), main_of(&frontend));

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", false, &me())
        .await
        .unwrap();
    let LocalMergeOutcome::Merged {
        ticket,
        target,
        commit,
        repos,
        ..
    } = outcome
    else {
        panic!("expected merged, got {outcome:?}");
    };
    assert_eq!(ticket.status, Status::Merged);
    // No first repo stands for the others: every landed repo with its own target and commit.
    assert_eq!((target.as_str(), commit.as_str()), ("", ""));
    // One squash commit on each main, with the one message, and each user's checkout fast-forwarded.
    for (repo, before, file) in [
        (&backend, &back_main, "avatar.rs"),
        (&frontend, &front_main, "Header.tsx"),
    ] {
        assert_eq!(&git(repo, &["rev-parse", "main~1"]), before);
        assert_eq!(
            git(repo, &["log", "-1", "--format=%B", "main"]),
            "SHOP-1: Avatar"
        );
        assert!(repo.join(file).is_file(), "{file} in the checkout");
        assert_eq!(git(repo, &["status", "--porcelain"]), "");
    }
    assert_eq!(
        repos
            .iter()
            .map(|r| (r.repo.as_str(), r.target.as_str(), r.commit.clone()))
            .collect::<Vec<_>>(),
        [
            ("backend", "main", main_of(&backend)),
            ("frontend", "main", main_of(&frontend))
        ]
    );
    let rows = rows(&w, &t).await;
    assert!(rows.iter().all(|r| r.landed), "{rows:?}");
    assert_eq!(
        rows.iter()
            .map(|r| r.merge_commit_sha.clone().unwrap())
            .collect::<Vec<_>>(),
        [main_of(&backend), main_of(&frontend)]
    );
    let history = w.board.history("SHOP-1").await.unwrap();
    let merged = history
        .iter()
        .find(|e| e.kind == EventKind::Merged)
        .expect("merged");
    let repos: Vec<&str> = merged.payload["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["repo"].as_str().unwrap())
        .collect();
    assert_eq!(repos, ["backend", "frontend"]);
    // The scratch room is Otaq's, in the data folder, with a scratch worktree per repo.
    let room = w.data.scratch_room_path("SHOP").unwrap();
    assert!(room.join("backend").is_dir() && room.join("frontend").is_dir());
    w.stop().await;
}

/// Only the repos the ticket changed land: an unchanged repo's main stays as it was.
#[tokio::test(flavor = "multi_thread")]
async fn an_unchanged_repo_gets_no_commit() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, _, front) = started(&w, "Header").await;
    commit(&front, "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;
    let back_main = main_of(&backend);

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Header", false, &me())
        .await
        .unwrap();
    assert!(
        matches!(outcome, LocalMergeOutcome::Merged { .. }),
        "{outcome:?}"
    );
    assert_eq!(main_of(&backend), back_main, "backend untouched");
    assert!(frontend.join("Header.tsx").is_file());
    let rows = rows(&w, &t).await;
    assert_eq!(
        rows.iter()
            .map(|r| (r.name.as_str(), r.landed))
            .collect::<Vec<_>>(),
        [("backend", false), ("frontend", true)]
    );
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conflict_in_the_second_repo_lands_nothing_and_goes_to_the_agent() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, back, front) = started(&w, "Pricing").await;
    commit(&back, "price.rs", "fn price()\n");
    commit(&front, "lib.ts", "ticket\n");
    // Another change landed on frontend's main meanwhile, on the same file.
    commit(&frontend, "lib.ts", "main\n");
    let t = in_review(&w, &t).await;
    w.agent_shell(&t).await;
    let (back_main, front_main) = (main_of(&backend), main_of(&frontend));

    let outcome = w
        .review
        .local_merge("SHOP-1", "m", false, &me())
        .await
        .unwrap();
    assert_eq!(
        outcome,
        LocalMergeOutcome::Conflict {
            target: "main".into(),
            // Named from the room's root, where the agent works: the repo is in the path.
            files: vec!["frontend/lib.ts".into()],
        }
    );
    assert_eq!(main_of(&backend), back_main, "backend didn't land");
    assert_eq!(main_of(&frontend), front_main, "frontend didn't land");
    assert!(!backend.join("price.rs").exists());
    assert_eq!(w.status("SHOP-1").await, Status::MergeConflictFixing);
    let ticket = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(ticket.flags.conflict_files, ["frontend/lib.ts"]);
    assert!(rows(&w, &t).await.iter().all(|r| !r.landed));
    w.stop().await;
}

/// frontend's own main didn't move, but backend got another ticket's commit since this one started: frontend's merge
/// check is due, and runs with backend at its latest main beside it (137).
#[tokio::test(flavor = "multi_thread")]
async fn frontends_merge_check_sees_a_backend_commit_another_ticket_landed() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    merge_check(&w, "frontend", "grep -q v2 ../backend/api.txt").await;
    let (t, _, front) = started(&w, "Header").await;
    commit(&front, "Header.tsx", "<Avatar />\n");
    // Another ticket landed in backend after this one started.
    commit(&backend, "api.txt", "v2\n");
    in_review(&w, &t).await;

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Header", false, &me())
        .await
        .unwrap();
    assert!(
        matches!(outcome, LocalMergeOutcome::Merged { .. }),
        "{outcome:?}"
    );
    let log = std::fs::read_to_string(w.data.merge_check_log_path("SHOP-1").unwrap()).unwrap();
    assert!(log.contains("$ grep -q v2 ../backend/api.txt"), "{log}");
    assert!(frontend.join("Header.tsx").is_file());
    w.stop().await;
}

/// With a home, the scratch room is shaped like the ticket's: the home's scratch worktree at its root, at its prepared
/// commit, holding the others' (137). backend's check reads the home's new doc from `../docs`; it is due because
/// frontend, which the ticket didn't change, got a commit since the ticket started.
#[tokio::test(flavor = "multi_thread")]
async fn with_a_home_each_repos_check_runs_inside_the_homes_prepared_scratch_worktree() {
    let w = TestService::start().await;
    let home = w.repos.repo("shop", 1);
    let backend = w.repos.repo("shop/backend", 1);
    let frontend = w.repos.repo("shop/frontend", 1);
    let project = w
        .board
        .add_project(&AddProject {
            path: home.display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    for other in [&backend, &frontend] {
        let git = otaq_core::git::Git::find().unwrap();
        otaq_core::repos::add(w.board.store(), &git, &project.id, other)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE project_repos SET home = TRUE WHERE project_id = ? AND name = 'shop'")
        .bind(&project.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    merge_check(&w, "backend", "grep -q avatar ../docs/api.md").await;
    let t = w.create("SHOP", "Avatar").await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    let t = w.board.ticket("SHOP-1").await.unwrap();
    let wt = |name: &str| {
        PathBuf::from(
            t.repos
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.worktree.clone())
                .unwrap(),
        )
    };
    std::fs::create_dir_all(wt("shop").join("docs")).unwrap();
    commit(&wt("shop"), "docs/api.md", "GET /users/:id/avatar\n");
    commit(&wt("backend"), "avatar.rs", "x\n");
    commit(&frontend, "other.ts", "another ticket\n");
    in_review(&w, &t).await;
    let home_main = main_of(&home);

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", false, &me())
        .await
        .unwrap();
    assert!(
        matches!(outcome, LocalMergeOutcome::Merged { .. }),
        "{outcome:?}"
    );
    let log = std::fs::read_to_string(w.data.merge_check_log_path("SHOP-1").unwrap()).unwrap();
    assert!(log.contains("$ grep -q avatar ../docs/api.md"), "{log}");
    assert_eq!(git(&home, &["rev-parse", "main~1"]), home_main);
    assert!(home.join("docs/api.md").is_file());
    assert!(
        backend.join("avatar.rs").is_file(),
        "the home's checkout kept its repos"
    );
    let room = w.data.scratch_room_path("SHOP").unwrap();
    assert!(
        room.join("docs/api.md").is_file(),
        "the home's scratch worktree is the root"
    );
    assert!(room.join("backend/avatar.rs").is_file());
    w.stop().await;
}

/// The same check against a backend that doesn't have what frontend needs fails: nothing lands, and the agent gets a
/// comment naming frontend.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_merge_check_in_one_repo_lands_nothing_and_names_the_repo() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    merge_check(&w, "frontend", "grep -q v3 ../backend/api.txt").await;
    let (t, back, front) = started(&w, "Header").await;
    commit(&back, "avatar.rs", "x\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    commit(&backend, "api.txt", "v2\n");
    let t = in_review(&w, &t).await;
    w.agent_shell(&t).await;
    let (back_main, front_main) = (main_of(&backend), main_of(&frontend));

    let outcome = w
        .review
        .local_merge("SHOP-1", "m", false, &me())
        .await
        .unwrap();
    assert!(
        matches!(&outcome, LocalMergeOutcome::CheckFailed { command, .. } if command.contains("v3")),
        "{outcome:?}"
    );
    assert_eq!(main_of(&backend), back_main);
    assert_eq!(main_of(&frontend), front_main);
    assert_eq!(w.status("SHOP-1").await, Status::MergeConflictFixing);
    let comments = w.board.ticket_comments("SHOP-1").await.unwrap().comments;
    assert!(
        comments.iter().any(|c| c
            .body
            .starts_with("frontend\u{2019}s merge check `grep -q v3")),
        "{comments:?}"
    );
    w.stop().await;
}

/// A refusing hook in one repo (tuq 026): nothing lands, the ticket stays in Review with Needs you, the repo named.
#[tokio::test(flavor = "multi_thread")]
async fn a_hook_refusing_one_repos_squash_lands_nothing() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "x\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;
    // Only Otaq's squash commit runs it: the ticket's own commits are made already.
    hook(
        &frontend,
        "pre-commit",
        "echo 'lint-staged found 2 problems' >&2\nexit 1",
    );
    let (back_main, front_main) = (main_of(&backend), main_of(&frontend));

    let outcome = w
        .review
        .local_merge("SHOP-1", "m", false, &me())
        .await
        .unwrap();
    let LocalMergeOutcome::HookRefused { message, .. } = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    assert_eq!(message, "pre-commit hook refused frontend\u{2019}s merge");
    assert_eq!(main_of(&backend), back_main);
    assert_eq!(main_of(&frontend), front_main);
    let ticket = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(ticket.status, Status::WaitingForYou);
    assert_eq!(ticket.auto_merge_stop, Some(AutoMergeStop::HookRefused));
    w.stop().await;
}

/// Rare (136): backend lands, then frontend's main moves before frontend lands (injected by backend's post-merge
/// hook in the user's checkout, which runs once backend's main has moved there; the squash in Otaq's scratch worktree
/// runs it too, so it acts only on `main`). backend stays landed; the ticket waits in Review with Needs you; Retry
/// prepares and lands only frontend.
#[tokio::test(flavor = "multi_thread")]
async fn a_target_moved_between_prepare_and_land_leaves_needs_you_and_retry_lands_the_rest() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "x\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;
    let marker = w.repos.root().join("moved-once");
    hook(
        &backend,
        "post-merge",
        &format!(
            "[ \"$(git rev-parse --abbrev-ref HEAD)\" = main ] || exit 0\n[ -e '{marker}' ] && exit 0\ntouch '{marker}'\nenv -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C '{front}' \
             commit --quiet --allow-empty -m 'someone pushed'",
            marker = marker.display(),
            front = frontend.display()
        ),
    );
    let back_main = main_of(&backend);

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", false, &me())
        .await
        .unwrap();
    let LocalMergeOutcome::PartlyLanded {
        landed,
        left,
        message,
    } = outcome
    else {
        panic!("expected partly landed, got {outcome:?}");
    };
    assert_eq!(landed, ["backend"]);
    assert_eq!(left, ["frontend"]);
    assert_eq!(
        message,
        "frontend didn\u{2019}t land: main moved between preparing and landing. Retry lands what\u{2019}s left."
    );
    assert_eq!(
        git(&backend, &["rev-parse", "main~1"]),
        back_main,
        "backend landed"
    );
    let moved = main_of(&frontend);
    assert_eq!(
        git(&frontend, &["log", "-1", "--format=%s", "main"]),
        "someone pushed"
    );
    let ticket = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(ticket.status, Status::WaitingForYou);
    assert_eq!(ticket.auto_merge_stop, Some(AutoMergeStop::PartlyLanded));
    assert_eq!(
        ticket
            .repos
            .iter()
            .map(|r| (r.name.as_str(), r.landed))
            .collect::<Vec<_>>(),
        [("backend", true), ("frontend", false)]
    );
    let backend_landed = main_of(&backend);

    // Retry: only frontend is prepared and lands; backend gets nothing more.
    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", false, &me())
        .await
        .unwrap();
    assert!(
        matches!(outcome, LocalMergeOutcome::Merged { .. }),
        "{outcome:?}"
    );
    assert_eq!(main_of(&backend), backend_landed, "backend landed once");
    assert_eq!(git(&frontend, &["rev-parse", "main~1"]), moved);
    assert_eq!(
        git(&frontend, &["log", "-1", "--format=%B", "main"]),
        "SHOP-1: Avatar"
    );
    let ticket = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(ticket.status, Status::Merged);
    assert_eq!(ticket.auto_merge_stop, None);
    assert!(rows(&w, &t).await.iter().all(|r| r.landed));
    w.stop().await;
}

/// frontend merges into `develop`, backend into `main` (each repo's own base).
async fn frontend_on_develop(w: &TestService, frontend: &Path) {
    git(frontend, &["branch", "develop", "main"]);
    let project = w.board.project("SHOP").await.unwrap();
    sqlx::query(
        "UPDATE project_repos SET base_branch = 'develop' WHERE project_id = ? AND name = 'frontend'",
    )
    .bind(&project.id)
    .execute(w.board.store().pool())
    .await
    .unwrap();
}

/// The merge proposal, its commits and where it goes are every repo's, each on its own base: "main in backend, develop
/// in frontend", 2 commits in backend and 1 in frontend. What lands names every repo, each with its target and commit,
/// and History's Merged row has every repo's target.
#[tokio::test(flavor = "multi_thread")]
async fn the_proposal_and_what_landed_are_every_repos_on_its_own_base() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    frontend_on_develop(&w, &frontend).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "GET /users/:id/avatar\n");
    commit(&back, "avatar_test.rs", "test\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    let t = in_review(&w, &t).await;

    let target = w.board.merge_target(&t).await.unwrap();
    assert_eq!(target.target, "main in backend, develop in frontend");
    let targets: Vec<(String, String)> = w
        .board
        .merge_targets(&t)
        .await
        .unwrap()
        .into_iter()
        .map(|t| (t.repo, t.target))
        .collect();
    assert_eq!(
        targets,
        [
            ("backend".to_owned(), "main".to_owned()),
            ("frontend".to_owned(), "develop".to_owned())
        ]
    );
    let proposal = w.board.merge_proposal("SHOP-1").await.unwrap();
    assert_eq!(proposal.target, "main in backend, develop in frontend");
    assert_eq!(proposal.commits, 3);
    assert_eq!(
        proposal
            .repos
            .iter()
            .map(|r| (r.repo.as_str(), r.target.as_str(), r.commits))
            .collect::<Vec<_>>(),
        [("backend", "main", 2), ("frontend", "develop", 1)]
    );
    assert_eq!(w.board.commits_beyond_base(&t).await.unwrap(), 3);
    let front_main = main_of(&frontend);

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", false, &me())
        .await
        .unwrap();
    let LocalMergeOutcome::Merged { repos, .. } = outcome else {
        panic!("expected merged, got {outcome:?}");
    };
    assert_eq!(
        repos
            .iter()
            .map(|r| (r.repo.as_str(), r.target.as_str(), r.commit.clone()))
            .collect::<Vec<_>>(),
        [
            ("backend", "main", main_of(&backend)),
            (
                "frontend",
                "develop",
                git(&frontend, &["rev-parse", "develop"])
            )
        ]
    );
    assert_eq!(main_of(&frontend), front_main, "frontend's main untouched");
    let history = w.board.history("SHOP-1").await.unwrap();
    let merged = history
        .iter()
        .find(|e| e.kind == EventKind::Merged)
        .expect("merged");
    assert!(merged.payload.get("target").is_none(), "{}", merged.payload);
    let targets: Vec<&str> = merged.payload["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["target"].as_str().unwrap())
        .collect();
    assert_eq!(targets, ["main", "develop"]);
    w.stop().await;
}

/// Each repo signs its squash commit with its own git identity: one whose own settings have none stops the merge,
/// naming it, before anything lands.
#[tokio::test(flavor = "multi_thread")]
async fn a_repo_without_a_git_identity_is_named_and_nothing_lands() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "x\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;
    // backend's own settings have a name and email; frontend's have none, and nothing else gives one.
    let global = w.repos.root().join("empty-gitconfig");
    std::fs::write(&global, "").unwrap();
    git(&frontend, &["config", "--unset", "user.name"]);
    git(&frontend, &["config", "--unset", "user.email"]);
    git(&frontend, &["config", "user.useConfigOnly", "true"]);
    let mut settings = w.board.project_settings("SHOP").await.unwrap();
    settings.env_vars = vec![
        otaq_core::board::settings::EnvVar::new("GIT_CONFIG_GLOBAL", global.to_str().unwrap()),
        otaq_core::board::settings::EnvVar::new("GIT_CONFIG_NOSYSTEM", "1"),
    ];
    w.board
        .save_project_settings("SHOP", &settings)
        .await
        .unwrap();
    let (back_main, front_main) = (main_of(&backend), main_of(&frontend));

    let outcome = w
        .review
        .local_merge("SHOP-1", "m", false, &me())
        .await
        .unwrap();
    assert_eq!(
        outcome,
        LocalMergeOutcome::NeedsIdentity {
            has: otaq_core::git::Identity::default(),
            repo: Some("frontend".into()),
        }
    );
    assert_eq!(main_of(&backend), back_main);
    assert_eq!(main_of(&frontend), front_main);
    assert_eq!(w.status("SHOP-1").await, Status::WaitingForYou);
    w.stop().await;
}

/// A failed merge check names its repo in the outcome (the dialog), and History's line says it was the check, in
/// which repo and on which target.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_merge_check_names_its_repo_in_the_outcome_and_history() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    frontend_on_develop(&w, &frontend).await;
    merge_check(&w, "frontend", "exit 1").await;
    let (t, back, front) = started(&w, "Header").await;
    commit(&back, "avatar.rs", "x\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    commit(&backend, "api.txt", "another ticket\n");
    let t = in_review(&w, &t).await;
    w.agent_shell(&t).await;

    let outcome = w
        .review
        .local_merge("SHOP-1", "m", false, &me())
        .await
        .unwrap();
    let LocalMergeOutcome::CheckFailed { target, repo, .. } = &outcome else {
        panic!("expected a failed check, got {outcome:?}");
    };
    assert_eq!(
        (target.as_str(), repo.as_deref()),
        ("develop", Some("frontend"))
    );
    let history = w.board.history("SHOP-1").await.unwrap();
    let sent = history
        .iter()
        .find(|e| e.kind == EventKind::SentToFix)
        .expect("sent to fix");
    assert_eq!(sent.payload["repo"], "frontend");
    assert_eq!(sent.payload["target"], "develop");
    assert_eq!(sent.payload["check"], true);
    w.stop().await;
}

/// No repo changed: nothing lands anywhere (no empty squash commit in any repo), and the ticket ends as Done ·
/// nothing to merge, as the Approve menu's Done ends it.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_changed_in_any_repo_lands_nothing_and_ends_done_nothing_to_merge() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, _, _) = started(&w, "Nothing").await;
    in_review(&w, &t).await;
    let (back_main, front_main) = (main_of(&backend), main_of(&frontend));

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Nothing", false, &me())
        .await
        .unwrap();
    assert!(
        matches!(outcome, LocalMergeOutcome::NothingToMerge { .. }),
        "{outcome:?}"
    );
    assert_eq!(main_of(&backend), back_main, "no commit in backend");
    assert_eq!(main_of(&frontend), front_main, "no commit in frontend");
    let ticket = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(ticket.status, Status::Merged);
    assert_eq!(ticket.flags.nothing_to_merge.as_deref(), Some(""));
    assert!(rows(&w, &t).await.iter().all(|r| !r.landed));
    let history = w.board.history("SHOP-1").await.unwrap();
    assert!(
        history
            .iter()
            .any(|e| e.kind == EventKind::DoneWithoutMerge)
    );
    assert!(!history.iter().any(|e| e.kind == EventKind::Merged));
    w.stop().await;
}

/// Both repos' remotes can't be reached: each repo's warning is kept on the ticket and in History, naming its repo.
#[tokio::test(flavor = "multi_thread")]
async fn every_repos_fetch_warning_is_kept_naming_the_repo() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "x\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;
    for (repo, name) in [(&backend, "backend"), (&frontend, "frontend")] {
        let url = format!("/nonexistent/{name}-origin.git");
        git(repo, &["remote", "add", "origin", &url]);
    }

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", false, &me())
        .await
        .unwrap();
    let LocalMergeOutcome::Merged { ticket, .. } = outcome else {
        panic!("expected merged, got {outcome:?}");
    };
    let work = ticket.work.unwrap();
    assert_eq!(
        work.remote_warnings
            .iter()
            .map(|w| (
                w.repo.as_str(),
                w.warning.branch.as_str(),
                w.warning.went_on
            ))
            .collect::<Vec<_>>(),
        [
            ("backend", "main", otaq_core::domain::WentOn::Merged),
            ("frontend", "main", otaq_core::domain::WentOn::Merged)
        ]
    );
    assert!(work.remote_warnings.iter().all(|w| {
        w.warning
            .reason
            .starts_with("git fetch --quiet origin failed")
    }));
    let history = w.board.history("SHOP-1").await.unwrap();
    let logged: Vec<&str> = history
        .iter()
        .filter(|e| e.kind == EventKind::RemoteUnreachable)
        .map(|e| e.payload["repo"].as_str().unwrap())
        .collect();
    assert_eq!(logged.len(), 2);
    assert!(logged.contains(&"backend") && logged.contains(&"frontend"));
    w.stop().await;
}

/// Each repo's row follows its own step (tuq 136, E4-A): while frontend's merge check runs, backend is ready and
/// frontend is checking; once the merge ends no repo has a step.
#[tokio::test(flavor = "multi_thread")]
async fn each_repo_says_its_own_step_while_the_merge_runs() {
    use otaq_core::domain::RepoMergeStep;
    let w = TestService::start().await;
    let (_, frontend) = shop(&w).await;
    let mark = w.repos.root().join("checking");
    let go = w.repos.root().join("go");
    merge_check(
        &w,
        "frontend",
        &format!(
            "touch '{}'; while [ ! -e '{}' ]; do sleep 0.1; done",
            mark.display(),
            go.display()
        ),
    )
    .await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "x\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    // frontend brings in a new commit: its check is due.
    commit(&frontend, "other.ts", "another ticket\n");
    in_review(&w, &t).await;

    let review = w.review.clone();
    let merging = tokio::spawn(async move {
        review
            .local_merge("SHOP-1", "SHOP-1: Avatar", false, &me())
            .await
    });
    for _ in 0..1200 {
        if mark.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(mark.exists(), "frontend's check started");
    let steps = |t: &Ticket| -> Vec<(String, Option<RepoMergeStep>)> {
        t.repos
            .iter()
            .map(|r| (r.name.clone(), r.merge_step))
            .collect()
    };
    let now = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(
        steps(&now),
        [
            ("backend".to_owned(), Some(RepoMergeStep::Ready)),
            ("frontend".to_owned(), Some(RepoMergeStep::Checking))
        ]
    );
    std::fs::write(&go, "").unwrap();
    let outcome = merging.await.unwrap().unwrap();
    assert!(
        matches!(outcome, LocalMergeOutcome::Merged { .. }),
        "{outcome:?}"
    );
    let after = w.board.ticket("SHOP-1").await.unwrap();
    assert!(after.repos.iter().all(|r| r.merge_step.is_none()));
    w.stop().await;
}

/// A formatter's pre-commit changes what lands in both repos: the merge's hook changes name every repo's files across
/// repos (`backend/avatar.rs`, `frontend/Header.tsx`), each with its own repo's commits, in the outcome and in
/// History's Merged row.
#[tokio::test(flavor = "multi_thread")]
async fn hook_changes_in_every_repo_are_named_across_repos() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "GET /users/:id/avatar\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;
    // Only Otaq's squash commits run them: the ticket's own commits are made already.
    hook(
        &backend,
        "pre-commit",
        "[ -f avatar.rs ] || exit 0\necho '// formatted' >> avatar.rs\ngit add avatar.rs",
    );
    hook(
        &frontend,
        "pre-commit",
        "[ -f Header.tsx ] || exit 0\necho '// formatted' >> Header.tsx\ngit add Header.tsx",
    );

    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", false, &me())
        .await
        .unwrap();
    let LocalMergeOutcome::Merged {
        hook_changed: Some(changes),
        ..
    } = outcome
    else {
        panic!("expected merged with hook changes, got {outcome:?}");
    };
    assert_eq!(changes.files, ["backend/avatar.rs", "frontend/Header.tsx"]);
    assert_eq!(changes.hook.as_deref(), Some("pre-commit"));
    assert_eq!(changes.sentence(), "Your pre-commit hook changed 2 files");
    assert_eq!(
        changes
            .repos
            .iter()
            .map(|r| (r.repo.as_str(), r.landed.clone()))
            .collect::<Vec<_>>(),
        [
            ("backend", main_of(&backend)),
            ("frontend", main_of(&frontend))
        ]
    );
    assert_eq!(
        changes.range_of("frontend/Header.tsx").1,
        main_of(&frontend).as_str()
    );
    let history = w.board.history("SHOP-1").await.unwrap();
    let merged = history
        .iter()
        .find(|e| e.kind == EventKind::Merged)
        .expect("merged");
    let files: Vec<&str> = merged.payload["hook_changed"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert_eq!(files, ["backend/avatar.rs", "frontend/Header.tsx"]);
    assert_eq!(
        merged.payload["hook_changed"]["repos"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    w.stop().await;
}
