//! The repos a several-repo ticket's Local merge lands (tuq 136; open issue 4 of several-repos), read once by
//! `Board::landing` for the merge and for everything that names where it goes: the dialog's title and lead (the
//! merge target's line and `MergeProposal.repos`' `lands`), the Approve menu, the Merging steps and the message
//! writer's prompt. A repo lands when the ticket changed it (commits beyond where it left the base, or uncommitted
//! files) and it hasn't landed; a landed repo whose branch moved lands again only when asked (the Retry of a home
//! without a remote, 134). Git that can't say is never a guess: the reading says so and the merge lands nothing.
//!
//! Each repo's own folder stands for the user's checkout, with `main` checked out. Unix only: an `sh` stands in for
//! the message writer.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use otaq_core::agent_tools::LaunchContext;
use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::{Actor, Status};
use otaq_core::git::testing::{commit, git};
use otaq_core::repos::AddRepo;
use otaq_core::review::LocalMergeOutcome;
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::TestService;

fn me() -> Actor {
    Actor::User("me".into())
}

/// The project SHOP with four repos side by side (no home): backend, frontend (on `develop`), admin (on `stable`)
/// and docs. Their checkouts, by name.
async fn shop(w: &TestService) -> Vec<(String, PathBuf)> {
    let names = ["backend", "frontend", "admin", "docs"];
    let paths: Vec<PathBuf> = names.iter().map(|n| w.repos.repo(n, 1)).collect();
    let project = w
        .board
        .add_project(&AddProject {
            path: paths[0].display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    for path in &paths[1..] {
        let added = otaq_core::repos::add(
            w.board.store(),
            &otaq_core::git::Git::find().unwrap(),
            &project.id,
            path,
        )
        .await
        .unwrap();
        assert!(matches!(added, AddRepo::Added(_)), "{added:?}");
    }
    for (name, base) in [("frontend", "develop"), ("admin", "stable")] {
        let path = &paths[names.iter().position(|n| *n == name).unwrap()];
        git(path, &["branch", base, "main"]);
        sqlx::query("UPDATE project_repos SET base_branch = ? WHERE project_id = ? AND name = ?")
            .bind(base)
            .bind(&project.id)
            .bind(name)
            .execute(w.board.store().pool())
            .await
            .unwrap();
    }
    names.iter().map(|n| n.to_string()).zip(paths).collect()
}

/// A ticket started in every repo; its worktree in each, by name.
async fn started(w: &TestService, title: &str) -> (Ticket, Vec<(String, PathBuf)>) {
    let t = w.create("SHOP", title).await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    let worktrees = t
        .repos
        .iter()
        .map(|r| (r.name.clone(), PathBuf::from(r.worktree.clone().unwrap())))
        .collect();
    (t, worktrees)
}

fn at<'a>(all: &'a [(String, PathBuf)], name: &str) -> &'a Path {
    &all.iter().find(|(n, _)| n == name).unwrap().1
}

async fn in_review(w: &TestService, t: &Ticket) -> Ticket {
    w.force_status(t, Status::WaitingForYou).await;
    w.board.ticket(&t.key.to_string()).await.unwrap()
}

/// Which repos `Board::landing` says land, by name.
async fn landing(
    w: &TestService,
    t: &Ticket,
    only: Option<&[String]>,
) -> Vec<(String, Result<bool, String>)> {
    w.board
        .landing(t, only)
        .await
        .unwrap()
        .into_iter()
        .map(|l| (l.target.repo, l.lands))
        .collect()
}

fn head(repo: &Path, rev: &str) -> String {
    git(repo, &["rev-parse", rev])
}

/// A sh that writes its arguments (the prompt among them) to `args` and stays, for the message writer.
fn world_writing_args_to(args: &Path) -> impl FnOnce(ServiceConfig) -> ServiceConfig {
    let script = format!(
        "printf '%s\\n' \"$@\" > '{}'; exec sleep 60",
        args.display()
    );
    move |config| ServiceConfig {
        launch: Some(LaunchContext {
            bin_dir: "/nonexistent".into(),
            plugin_dir: "/nonexistent/plugin".into(),
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: ClaudeLaunch {
                program: vec!["sh".into(), "-c".into(), script, "sh".into()],
                config_dir: None,
            },
        }),
        ..config
    }
}

/// Four repos, the ticket changed two: backend with a commit, frontend with only uncommitted files. The landing
/// reading, the merge's target line (the dialog's title and the Merging steps), each repo of the proposal with its
/// `lands` (the dialog's lead and the menu), the merge's targets and the message writer's prompt name exactly those
/// two; admin, on a base of its own, and docs are named nowhere.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_two_changed_repos_are_named_everywhere() {
    let args = tempfile::TempDir::new().unwrap();
    let args = args.path().join("writer-args");
    let w = TestService::start_with(world_writing_args_to(&args)).await;
    shop(&w).await;
    w.board
        .edit_flow_for_tests("SHOP", |file| {
            file.flow.delivery.who.instructions = Some("Write the merge message.".into());
        })
        .await;
    let (t, wts) = started(&w, "Avatar").await;
    commit(at(&wts, "backend"), "avatar.rs", "GET /users/:id/avatar\n");
    std::fs::write(at(&wts, "frontend").join("Header.tsx"), "<Avatar />\n").unwrap();
    let t = in_review(&w, &t).await;

    assert_eq!(
        landing(&w, &t, None).await,
        [
            ("backend".to_owned(), Ok(true)),
            ("frontend".to_owned(), Ok(true)),
            ("admin".to_owned(), Ok(false)),
            ("docs".to_owned(), Ok(false)),
        ]
    );
    let line = "main in backend, develop in frontend";
    assert_eq!(w.board.merge_target(&t).await.unwrap().target, line);
    assert_eq!(
        w.board
            .merge_targets(&t)
            .await
            .unwrap()
            .into_iter()
            .map(|t| (t.repo, t.target))
            .collect::<Vec<_>>(),
        [
            ("backend".to_owned(), "main".to_owned()),
            ("frontend".to_owned(), "develop".to_owned())
        ]
    );
    let proposal = w.board.merge_proposal("SHOP-1").await.unwrap();
    assert_eq!(proposal.target, line);
    assert_eq!(
        proposal
            .repos
            .iter()
            .map(|r| (r.repo.as_str(), r.target.as_str(), r.commits, r.lands))
            .collect::<Vec<_>>(),
        [
            ("backend", "main", 1, Some(true)),
            ("frontend", "develop", 0, Some(true)),
            ("admin", "stable", 0, Some(false)),
            ("docs", "main", 0, Some(false)),
        ]
    );

    // The message writer's prompt names the same two.
    assert!(
        w.prs.prepare_message(&t.id).await.unwrap(),
        "the writer is asked"
    );
    let mut written = String::new();
    for _ in 0..100 {
        written = std::fs::read_to_string(&args).unwrap_or_default();
        if written.contains("is waiting in Review") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        written.contains(&format!("merged into {line}, or the pull request"))
            && written.contains(&format!("recent commits on {line}.")),
        "{written}"
    );
    assert!(
        !written.contains("admin") && !written.contains("stable"),
        "{written}"
    );

    // The merge picks the same two: frontend's uncommitted files stop it, and nothing lands.
    let mains: Vec<String> = shop_heads(&w, &t).await;
    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", true, &me())
        .await
        .unwrap();
    assert!(
        !matches!(
            outcome,
            LocalMergeOutcome::Merged { .. } | LocalMergeOutcome::NothingToMerge { .. }
        ),
        "{outcome:?}"
    );
    assert_eq!(shop_heads(&w, &t).await, mains, "nothing landed");
    w.stop().await;
}

/// Every repo's target head in its checkout, in the room's order.
async fn shop_heads(w: &TestService, t: &Ticket) -> Vec<String> {
    let rows = otaq_core::repos::tickets::of_ticket(w.board.store().pool(), &t.id)
        .await
        .unwrap();
    rows.iter()
        .map(|r| {
            head(
                Path::new(&r.path),
                r.base_branch
                    .as_deref()
                    .filter(|b| !b.is_empty())
                    .unwrap_or("main"),
            )
        })
        .collect()
}

/// Two of four repos changed: they land, and only they; the others' targets don't move.
#[tokio::test(flavor = "multi_thread")]
async fn the_merge_lands_exactly_the_repos_the_reading_names() {
    let w = TestService::start().await;
    let checkouts = shop(&w).await;
    let (t, wts) = started(&w, "Avatar").await;
    commit(at(&wts, "backend"), "avatar.rs", "GET /users/:id/avatar\n");
    commit(at(&wts, "frontend"), "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;
    let (admin, docs) = (
        head(at(&checkouts, "admin"), "stable"),
        head(at(&checkouts, "docs"), "main"),
    );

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
            .map(|r| (r.repo.as_str(), r.target.as_str()))
            .collect::<Vec<_>>(),
        [("backend", "main"), ("frontend", "develop")]
    );
    assert_eq!(head(at(&checkouts, "admin"), "stable"), admin);
    assert_eq!(head(at(&checkouts, "docs"), "main"), docs);
    w.stop().await;
}

/// The Retry rule: a landed repo isn't landed again by a plain merge, even with new commits on its branch; asked for
/// (`only`), it lands again once its branch moved past what landed, and not while it hasn't.
#[tokio::test(flavor = "multi_thread")]
async fn a_landed_repo_lands_again_only_when_asked_and_its_branch_moved() {
    let w = TestService::start().await;
    shop(&w).await;
    let (t, wts) = started(&w, "Avatar").await;
    let backend = at(&wts, "backend");
    commit(backend, "avatar.rs", "GET /users/:id/avatar\n");
    let t = in_review(&w, &t).await;
    // backend landed at its branch's head (as a merge records it).
    let backend_id = t
        .repos
        .iter()
        .find(|r| r.name == "backend")
        .unwrap()
        .repo
        .clone();
    let landed_at = head(backend, "HEAD");
    otaq_core::repos::tickets::set_landed(
        w.board.store().pool(),
        &t.id,
        &backend_id,
        true,
        Some("abc"),
    )
    .await
    .unwrap();
    otaq_core::repos::tickets::set_landed_head(
        w.board.store().pool(),
        &t.id,
        &backend_id,
        Some(&landed_at),
    )
    .await
    .unwrap();
    let only = [backend_id.clone()];
    let lands = |all: Vec<(String, Result<bool, String>)>| {
        all.into_iter()
            .find(|(n, _)| n == "backend")
            .map(|(_, l)| l)
            .unwrap()
    };
    assert_eq!(
        lands(landing(&w, &t, None).await),
        Ok(false),
        "landed: not again"
    );
    assert_eq!(
        lands(landing(&w, &t, Some(&only)).await),
        Ok(false),
        "asked for, but nothing new"
    );

    commit(backend, "avatar_test.rs", "test\n");
    assert_eq!(
        lands(landing(&w, &t, None).await),
        Ok(false),
        "a plain merge leaves it"
    );
    let read = w.board.landing(&t, Some(&only)).await.unwrap();
    let again = read.iter().find(|l| l.target.repo == "backend").unwrap();
    assert_eq!((again.lands.clone(), again.again), (Ok(true), true));
    assert!(
        read.iter()
            .filter(|l| l.target.repo != "backend")
            .all(|l| l.lands == Ok(false)),
        "a repo not asked for never lands: {read:?}"
    );
    w.stop().await;
}

/// Git can't say whether a repo changed (its base commit is gone): the reading says so for that repo, the proposal
/// marks it unread, the target line names no guess, and the merge lands nothing rather than leave its work out.
#[tokio::test(flavor = "multi_thread")]
async fn unreadable_git_is_said_and_the_merge_lands_nothing() {
    let w = TestService::start().await;
    shop(&w).await;
    let (t, wts) = started(&w, "Avatar").await;
    commit(at(&wts, "backend"), "avatar.rs", "GET /users/:id/avatar\n");
    commit(at(&wts, "frontend"), "Header.tsx", "<Avatar />\n");
    let t = in_review(&w, &t).await;
    let frontend_id = t
        .repos
        .iter()
        .find(|r| r.name == "frontend")
        .unwrap()
        .repo
        .clone();
    otaq_core::repos::tickets::set(
        w.board.store().pool(),
        &t.id,
        &frontend_id,
        otaq_core::repos::tickets::Field::BaseSha,
        Some("0123456789012345678901234567890123456789"),
    )
    .await
    .unwrap();

    let read = landing(&w, &t, None).await;
    assert_eq!(read[0], ("backend".to_owned(), Ok(true)));
    assert!(read[1].1.is_err(), "{read:?}");
    let proposal = w.board.merge_proposal("SHOP-1").await.unwrap();
    assert_eq!(
        proposal.repos.iter().map(|r| r.lands).collect::<Vec<_>>(),
        [Some(true), None, Some(false), Some(false)]
    );
    assert_eq!(proposal.target, "main", "only what git could read: backend");
    let heads = shop_heads(&w, &t).await;
    let refused = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Avatar", true, &me())
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("couldn\u{2019}t read whether frontend changed"),
        "{refused}"
    );
    assert_eq!(shop_heads(&w, &t).await, heads, "nothing landed");
    assert_eq!(
        w.board.ticket("SHOP-1").await.unwrap().status,
        Status::WaitingForYou
    );
    w.stop().await;
}

/// Nothing changed in any repo: the reading lands none, the proposal says so per repo with an empty target line (no
/// list to name), and the merge ends as its existing Done · nothing to merge.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_to_land_is_the_merges_nothing_to_merge() {
    let w = TestService::start().await;
    shop(&w).await;
    let (t, _) = started(&w, "Nothing").await;
    let t = in_review(&w, &t).await;

    assert!(
        landing(&w, &t, None)
            .await
            .iter()
            .all(|(_, l)| *l == Ok(false))
    );
    let proposal = w.board.merge_proposal("SHOP-1").await.unwrap();
    assert_eq!(proposal.target, "");
    assert_eq!(proposal.commits, 0);
    assert!(proposal.repos.iter().all(|r| r.lands == Some(false)));
    let outcome = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Nothing", false, &me())
        .await
        .unwrap();
    assert!(
        matches!(outcome, LocalMergeOutcome::NothingToMerge { .. }),
        "{outcome:?}"
    );
    w.stop().await;
}

/// A one-repo ticket: its proposal and target are as before, with no repos listed.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_repo_ticket_reads_as_before() {
    let w = TestService::start().await;
    let repo = w.repos.repo("shop-web", 1);
    w.board
        .add_project(&AddProject {
            path: repo.display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let t = w.create("SHOP", "Checkout").await;
    let worktree = w.start_worktree(&t).await;
    commit(&worktree, "api.ts", "retry\n");
    let t = in_review(&w, &t).await;
    let target = w.board.merge_target(&t).await.unwrap();
    assert_eq!(target.target, "main");
    let proposal = w.board.merge_proposal("SHOP-1").await.unwrap();
    assert_eq!((proposal.target.as_str(), proposal.commits), ("main", 1));
    assert!(proposal.repos.is_empty());
    w.stop().await;
}
