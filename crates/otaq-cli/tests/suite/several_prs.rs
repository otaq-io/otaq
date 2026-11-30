//! `otaq pr opened <url> --repo <name>` for a ticket that changed several repos (tuq 136; tech spec several-repos,
//! decision 8): the delivery's agent reports each repo's PR through the CLI, each is recorded on its repo, and the
//! ticket is PR open once both are. Each repo's `origin` is a local bare repository; nothing asks GitHub.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use otaq_core::board::projects::AddProject;
use otaq_core::board::settings::WorkflowStep;
use otaq_core::domain::{Actor, Status};
use otaq_core::git::testing::{commit, git};
use otaq_core::pr::service::PrOutcome;
use otaq_core::service::testing::TestService;
use otaq_core::skills::testing::skill_folder;
use serde_json::Value;

const CB: &str = env!("CARGO_BIN_EXE_otaq");

fn me() -> Actor {
    Actor::User("me".into())
}

fn with_origin(w: &TestService, repo: &Path, name: &str) {
    let origin = w.repos.root().join("origins").join(format!("{name}.git"));
    std::fs::create_dir_all(&origin).unwrap();
    git(
        &origin,
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    git(repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(repo, &["push", "--quiet", "origin", "main"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn pr_opened_with_repo_records_each_repos_pr() {
    let w = TestService::start().await;
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    with_origin(&w, &backend, "backend");
    with_origin(&w, &frontend, "frontend");
    let project = w
        .board
        .add_project(&AddProject {
            path: backend.display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    otaq_core::repos::add(
        w.board.store(),
        &otaq_core::git::Git::find().unwrap(),
        &project.id,
        &frontend,
    )
    .await
    .unwrap();
    let folder = skill_folder(w.data.root(), "my-pr");
    w.use_step_skill(WorkflowStep::OpenPr, &folder).await;
    let t = w.create("SHOP", "Avatar").await;
    otaq_core::start::prepare_room(&w.board, &w.data, "SHOP-1")
        .await
        .expect("room prepared");
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    let wt = |name: &str| -> PathBuf {
        PathBuf::from(
            t.repos
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.worktree.clone())
                .unwrap(),
        )
    };
    commit(&wt("backend"), "avatar.rs", "GET /users/:id/avatar\n");
    commit(&wt("frontend"), "Header.tsx", "<Avatar />\n");
    w.force_status(&t, Status::WaitingForYou).await;
    let agent = w.agent_shell(&t).await;

    let outcome = w.prs.open("SHOP-1", false, false, &me()).await.unwrap();
    assert!(matches!(outcome, PrOutcome::Started { .. }), "{outcome:?}");
    let mut edits = w
        .board
        .pr_flow(&t.id)
        .await
        .unwrap()
        .unwrap()
        .proposal
        .unwrap();
    edits.branch = "feature/SHOP-1-avatar".into();
    let outcome = w.prs.confirm("SHOP-1", &edits, false, &me()).await.unwrap();
    assert!(matches!(outcome, PrOutcome::Started { .. }), "{outcome:?}");
    // The skill is told the ticket has several repos and to report each PR with its repo.
    w.wait_for_output(&agent.session, "--repo <name>").await;
    // prime lists each repo's PR, its target and provider, and which repo each commit is in.
    let ran = agent.run(&format!("'{CB}' prime")).await;
    for line in [
        "this ticket changed several",
        "  - `backend` (folder `backend/`): **PR** into `main`",
        "report it with `otaq pr opened <url> --repo frontend`",
        "(in frontend)",
    ] {
        assert!(ran.stdout.contains(line), "{line}: {}", ran.stdout);
    }
    assert!(!ran.stdout.contains("- Target branch:"), "{}", ran.stdout);
    for repo in [&backend, &frontend] {
        git(
            repo,
            &["push", "--quiet", "origin", "feature/SHOP-1-avatar"],
        );
    }

    // A repo the ticket didn't change is refused, naming the repos that take a PR.
    let ran = agent
        .run(&format!(
            "'{CB}' pr opened https://github.com/shop/admin/pull/3 --repo admin"
        ))
        .await;
    assert_ne!(ran.status, 0, "{ran:?}");
    assert!(ran.stderr.contains("backend, frontend"), "{ran:?}");

    let ran = agent
        .run(&format!(
            "'{CB}' pr opened https://github.com/shop/backend/pull/12 --repo backend"
        ))
        .await;
    assert_eq!(ran.status, 0, "{ran:?}");
    assert!(
        ran.stdout
            .contains("SHOP-1 has PR #12 in backend. Report each changed repo's PR the same way."),
        "{ran:?}"
    );
    let ran = agent
        .run(&format!(
            "'{CB}' pr opened https://github.com/shop/frontend/pull/31 --repo frontend --json"
        ))
        .await;
    assert_eq!(ran.status, 0, "{ran:?}");
    let ticket: Value = serde_json::from_str(&ran.stdout).unwrap();
    assert_eq!(ticket["status"], "pr_open");
    let repos: Vec<(String, u64)> = ticket["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["name"].as_str().unwrap().to_owned(),
                r["pr_number"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        repos,
        [("backend".to_owned(), 12), ("frontend".to_owned(), 31)]
    );
    w.stop().await;
}
