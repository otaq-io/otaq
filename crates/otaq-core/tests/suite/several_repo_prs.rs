//! PR delivery of a ticket that changed several repos (tuq 136 with 128's linking, 127, 134; tech spec several-repos,
//! decision 8): one PR per changed repo, each reported with its repo; the ticket is PR open once every PR is reported
//! and its push is on that repo's remote, and it ends once every PR is marked: all merged → Done, all closed → Closed ·
//! not merged, a mix → Done · partly merged. A changed home without a remote is merged locally in the same Approve.
//!
//! Each repo's remote is a local bare repository; nothing asks GitHub or Azure DevOps. The project names its own Open
//! PR skill, as for any remote the built-in skill can't read. Unix only: the session is `sh`.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use otaq_core::board::projects::AddProject;
use otaq_core::board::settings::WorkflowStep;
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::{Actor, AutoMergeStop, Outcome, Status};
use otaq_core::git::testing::{commit, git};
use otaq_core::pr::service::PrOutcome;
use otaq_core::service::testing::{AgentShell, TestService};
use otaq_core::skills::testing::skill_folder;

fn me() -> Actor {
    Actor::User("me".into())
}

/// Gives `repo` a bare `origin` holding its `main`.
fn with_origin(w: &TestService, repo: &Path, name: &str) -> PathBuf {
    let origin = w.repos.root().join("origins").join(format!("{name}.git"));
    std::fs::create_dir_all(&origin).unwrap();
    git(
        &origin,
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    git(repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(repo, &["push", "--quiet", "origin", "main"]);
    origin
}

/// The project SHOP: `repos` side by side (no home) or, `home` given, inside it. Every repo but the home has an
/// origin; the home has one only when `home_remote`. The project's own Open PR skill.
async fn shop(w: &TestService, home: bool, home_remote: bool) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if home {
        let shop = w.repos.repo("shop", 1);
        if home_remote {
            with_origin(w, &shop, "shop");
        }
        paths.push(shop);
    }
    let under = if home { "shop/" } else { "" };
    for name in ["backend", "frontend"] {
        let repo = w.repos.repo(&format!("{under}{name}"), 1);
        with_origin(w, &repo, name);
        paths.push(repo);
    }
    let project = w
        .board
        .add_project(&AddProject {
            path: paths[0].display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let git_bin = otaq_core::git::Git::find().unwrap();
    for other in &paths[1..] {
        otaq_core::repos::add(w.board.store(), &git_bin, &project.id, other)
            .await
            .unwrap();
    }
    if home {
        sqlx::query("UPDATE project_repos SET home = TRUE WHERE project_id = ? AND name = 'shop'")
            .bind(&project.id)
            .execute(w.board.store().pool())
            .await
            .unwrap();
    }
    let folder = skill_folder(w.data.root(), "my-pr");
    w.use_step_skill(WorkflowStep::OpenPr, &folder).await;
    paths
}

/// SHOP-1 started in every repo; its worktree in each, by name.
async fn started(w: &TestService) -> (Ticket, impl Fn(&str) -> PathBuf + use<>) {
    let t = w.create("SHOP", "Avatar").await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    let worktrees: Vec<(String, PathBuf)> = t
        .repos
        .iter()
        .map(|r| (r.name.clone(), PathBuf::from(r.worktree.clone().unwrap())))
        .collect();
    let wt = move |name: &str| {
        worktrees
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, p)| p.clone())
            .unwrap()
    };
    (t, wt)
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

fn row<'r>(
    rows: &'r [otaq_core::repos::TicketRepo],
    name: &str,
) -> &'r otaq_core::repos::TicketRepo {
    rows.iter().find(|r| r.name == name).unwrap()
}

fn url(name: &str, n: u32) -> String {
    format!("https://github.com/shop/{name}/pull/{n}")
}

/// Approve & open PR, then the user's confirm: Otaq renames the branch in every repo the PRs go to.
async fn open_and_confirm(w: &TestService, t: &Ticket) -> AgentShell {
    let agent = w.agent_shell(t).await;
    let outcome = w.prs.open("SHOP-1", false, false, &me()).await.unwrap();
    assert!(matches!(outcome, PrOutcome::Started { .. }), "{outcome:?}");
    let flow = w.board.pr_flow(&t.id).await.unwrap().unwrap();
    let mut edits = flow.proposal.unwrap();
    edits.branch = "feature/SHOP-1-avatar".into();
    let outcome = w.prs.confirm("SHOP-1", &edits, false, &me()).await.unwrap();
    assert!(matches!(outcome, PrOutcome::Started { .. }), "{outcome:?}");
    agent
}

/// The ticket in PR open with a PR in backend and in frontend.
async fn with_two_prs(w: &TestService) -> Ticket {
    shop(w, false, false).await;
    let (t, wt) = started(w).await;
    commit(&wt("backend"), "avatar.rs", "GET /users/:id/avatar\n");
    commit(&wt("frontend"), "Header.tsx", "<Avatar />\n");
    for (repo, n) in [("backend", 12), ("frontend", 31)] {
        let id = t
            .repos
            .iter()
            .find(|r| r.name == repo)
            .unwrap()
            .repo
            .clone();
        otaq_core::repos::tickets::set_pr(
            w.board.store().pool(),
            &t.id,
            &id,
            &url(repo, n),
            Some(i64::from(n)),
        )
        .await
        .unwrap();
    }
    w.force_status(&t, Status::PrOpen).await;
    w.board.ticket("SHOP-1").await.unwrap()
}

fn repo_id(t: &Ticket, name: &str) -> String {
    t.repos
        .iter()
        .find(|r| r.name == name)
        .unwrap()
        .repo
        .clone()
}

/// The dialog lists every repo's commits under one branch name; the confirm renames the branch in each; each PR is
/// reported with its repo, and the ticket is PR open only once both are, each push checked on its own remote.
#[tokio::test(flavor = "multi_thread")]
async fn each_repo_gets_its_pr_and_the_ticket_is_pr_open_once_both_are_reported() {
    let w = TestService::start().await;
    let paths = shop(&w, false, false).await;
    let (t, wt) = started(&w).await;
    commit(&wt("backend"), "avatar.rs", "GET /users/:id/avatar\n");
    commit(&wt("frontend"), "Header.tsx", "<Avatar />\n");
    let t = in_review(&w, &t).await;

    let _agent = open_and_confirm(&w, &t).await;
    let view = w.board.pr_flow_view("SHOP-1").await.unwrap();
    assert_eq!(view.commits.len(), 2, "one list, each repo's commits");
    // prime tells the skill each repo's PR, provider and target, and which repo each commit is in.
    let prime = w
        .board
        .prime_context("SHOP-1", w.adapters.for_new_session())
        .await
        .unwrap();
    let pr = prime.pull_request.as_ref().unwrap();
    assert_eq!(
        pr.repos
            .iter()
            .map(|r| (r.name.as_str(), r.delivery.as_str(), r.commits.len()))
            .collect::<Vec<_>>(),
        [("backend", "pr", 1), ("frontend", "pr", 1)]
    );
    for repo in &paths {
        assert!(
            git(repo, &["branch", "--list", "feature/SHOP-1-avatar"])
                .trim()
                .ends_with("feature/SHOP-1-avatar"),
            "renamed in {}",
            repo.display()
        );
    }

    // An unnamed report while both repos wait for their PR is refused, naming them.
    let refused = w
        .board
        .pr_opened("SHOP-1", &url("backend", 12), &me())
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("backend, frontend"), "{refused}");

    // backend's PR first: the flow goes on until frontend's is reported too.
    git(
        &paths[0],
        &["push", "--quiet", "origin", "feature/SHOP-1-avatar"],
    );
    let after = w
        .prs
        .opened_in("SHOP-1", &url("backend", 12), Some("backend"), &me())
        .await
        .unwrap();
    assert_eq!(after.status, Status::WaitingForYou);
    assert!(
        w.board.pr_flow(&t.id).await.unwrap().is_some(),
        "still under way"
    );

    // frontend's, the only one left, may come without --repo.
    git(
        &paths[1],
        &["push", "--quiet", "origin", "feature/SHOP-1-avatar"],
    );
    let after = w
        .prs
        .opened("SHOP-1", &url("frontend", 31), &me())
        .await
        .unwrap();
    assert_eq!(after.status, Status::PrOpen);
    assert!(w.board.pr_flow(&t.id).await.unwrap().is_none());
    let rows = rows(&w, &t).await;
    for (name, n) in [("backend", 12), ("frontend", 31)] {
        let r = row(&rows, name);
        assert_eq!(r.pr_url.as_deref(), Some(url(name, n).as_str()));
        assert_eq!(r.pr_number, Some(i64::from(n)));
        assert_eq!(r.pr_state.as_deref(), Some("open"));
    }
    let ticket = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(
        ticket
            .repos
            .iter()
            .map(|r| (r.name.as_str(), r.pr_number))
            .collect::<Vec<_>>(),
        [("backend", Some(12)), ("frontend", Some(31))]
    );
    w.stop().await;
}

/// tuq 034 per repo: a repo whose push isn't on its own remote stops the delivery with Needs you naming that repo.
#[tokio::test(flavor = "multi_thread")]
async fn a_repo_whose_push_did_not_land_needs_you_with_its_name() {
    let w = TestService::start().await;
    let paths = shop(&w, false, false).await;
    let (t, wt) = started(&w).await;
    commit(&wt("backend"), "avatar.rs", "x\n");
    commit(&wt("frontend"), "Header.tsx", "y\n");
    let t = in_review(&w, &t).await;
    let _agent = open_and_confirm(&w, &t).await;
    git(
        &paths[0],
        &["push", "--quiet", "origin", "feature/SHOP-1-avatar"],
    );
    w.prs
        .opened_in("SHOP-1", &url("backend", 12), Some("backend"), &me())
        .await
        .unwrap();
    // frontend reports a PR it never pushed.
    let after = w
        .prs
        .opened_in("SHOP-1", &url("frontend", 31), Some("frontend"), &me())
        .await
        .unwrap();
    assert_eq!(after.status, Status::WaitingForYou);
    assert_eq!(after.stopped_in_place(), Some(AutoMergeStop::PushNotLanded));
    let said = after.signal.and_then(|s| s.text).unwrap_or_default();
    assert!(
        said.contains("frontend\u{2019}s remote has no branch"),
        "{said}"
    );
    w.stop().await;
}

/// Marking one PR merged keeps the ticket PR open; marking the other closed ends it Done · partly merged, counting as
/// merged, with History's lines per repo.
#[tokio::test(flavor = "multi_thread")]
async fn one_merged_and_one_closed_ends_the_ticket_partly_merged() {
    let w = TestService::start().await;
    let t = with_two_prs(&w).await;
    let marked = w
        .review
        .mark_pr("SHOP-1", &repo_id(&t, "backend"), true, &me())
        .await
        .unwrap();
    assert_eq!(marked.ticket.status, Status::PrOpen);
    let marked = w
        .review
        .mark_pr("SHOP-1", &repo_id(&t, "frontend"), false, &me())
        .await
        .unwrap();
    let done = marked.ticket;
    assert_eq!(done.status, Status::Merged);
    assert!(done.flags.partly_merged);
    assert_eq!(done.status_words(), "Done \u{b7} partly merged");
    let outcome: Option<String> = sqlx::query_scalar("SELECT outcome FROM tickets WHERE id = ?")
        .bind(&t.id)
        .fetch_one(w.board.store().pool())
        .await
        .unwrap();
    assert_eq!(outcome.as_deref(), Some(Outcome::PartlyMerged.as_str()));
    let rows = rows(&w, &t).await;
    assert!(row(&rows, "backend").landed);
    assert!(!row(&rows, "frontend").landed);
    assert_eq!(row(&rows, "frontend").pr_state.as_deref(), Some("closed"));
    // A repo marked can't be marked again.
    assert!(
        w.review
            .mark_pr("SHOP-1", &repo_id(&t, "frontend"), true, &me())
            .await
            .is_err()
    );
    w.stop().await;
}

/// Mark all merged marks every PR merged: Done · Merged. Every PR marked closed: Closed · not merged, as one closed PR
/// ends a ticket today.
#[tokio::test(flavor = "multi_thread")]
async fn all_merged_is_done_and_all_closed_is_not_merged() {
    let w = TestService::start().await;
    let t = with_two_prs(&w).await;
    let marked = w.review.mark_merged("SHOP-1", &me()).await.unwrap();
    assert_eq!(marked.ticket.status, Status::Merged);
    assert!(!marked.ticket.flags.partly_merged);
    assert_eq!(marked.ticket.status_words(), Status::Merged.label());
    assert!(rows(&w, &t).await.iter().all(|r| r.landed));
    w.stop().await;

    let w = TestService::start().await;
    let t = with_two_prs(&w).await;
    for name in ["backend", "frontend"] {
        w.review
            .mark_pr("SHOP-1", &repo_id(&t, name), false, &me())
            .await
            .unwrap();
    }
    let ticket = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(ticket.status, Status::ClosedNotMerged);
    w.stop().await;
}

/// 134: a changed home without a remote is merged locally on the confirm, before anything is pushed; the PR that
/// remains is the other repo's, reported without --repo since it is the only one. A PR for the home is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_home_without_a_remote_lands_locally_while_the_other_repo_opens_a_pr() {
    let w = TestService::start().await;
    let paths = shop(&w, true, false).await;
    let (home, backend) = (&paths[0], &paths[1]);
    let (t, wt) = started(&w).await;
    std::fs::create_dir_all(wt("shop").join("docs")).unwrap();
    commit(&wt("shop"), "docs/api.md", "GET /users/:id/avatar\n");
    commit(&wt("backend"), "avatar.rs", "x\n");
    let t = in_review(&w, &t).await;
    let home_main = git(home, &["rev-parse", "main"]);

    let _agent = open_and_confirm(&w, &t).await;
    // The home landed in its own checkout, once, as a squash commit.
    assert_eq!(git(home, &["rev-parse", "main~1"]), home_main);
    assert!(home.join("docs/api.md").is_file());
    let after = rows(&w, &t).await;
    assert!(row(&after, "shop").landed);
    assert!(!row(&after, "backend").landed);
    assert!(
        git(backend, &["branch", "--list", "feature/SHOP-1-avatar"])
            .trim()
            .ends_with("feature/SHOP-1-avatar")
    );
    let refused = w
        .board
        .pr_opened_in("SHOP-1", &url("shop", 7), Some("shop"), &me())
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("shop has no remote"), "{refused}");

    git(
        backend,
        &["push", "--quiet", "origin", "feature/SHOP-1-avatar"],
    );
    let after = w
        .prs
        .opened("SHOP-1", &url("backend", 12), &me())
        .await
        .unwrap();
    assert_eq!(after.status, Status::PrOpen);
    // Its PR closed: the home landed, so the ticket is partly merged.
    let marked = w
        .review
        .mark_pr("SHOP-1", &repo_id(&t, "backend"), false, &me())
        .await
        .unwrap();
    assert!(
        marked.ticket.flags.partly_merged,
        "{:?}",
        marked.ticket.flags
    );
    w.stop().await;
}

/// Send back with PR comments per repo (tuq 136, 128): `review feedback` reads each open PR's comments with its own
/// repo's provider, and only the PR that has some has comments; the one-repo `pr` field stays empty.
#[tokio::test(flavor = "multi_thread")]
async fn each_open_prs_comments_are_read_from_its_own_repo() {
    let w = TestService::start().await;
    let t = with_two_prs(&w).await;
    for r in &t.repos {
        let checkout = PathBuf::from(r.worktree.clone().unwrap());
        let github = format!("git@github.com:shop/{}.git", r.name);
        git(&checkout, &["remote", "set-url", "origin", &github]);
    }
    let tmp = tempfile::tempdir().unwrap();
    let threads = r#"{"data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": [
      {"isResolved": false, "path": "src/Header.tsx", "line": 42, "originalLine": 42,
       "comments": {"nodes": [{"author": {"login": "aylin"}, "body": "Use the design system's Avatar."}]}}
    ]}}}}}"#;
    let none = r#"{"data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": []}}}}}"#;
    std::fs::write(tmp.path().join("frontend.json"), threads).unwrap();
    std::fs::write(tmp.path().join("backend.json"), none).unwrap();
    otaq_core::process::testing::stub_command(
        tmp.path(),
        "gh",
        &format!(
            "case \"$*\" in *name=frontend*) /bin/cat '{0}/frontend.json';; *) /bin/cat '{0}/backend.json';; esac",
            tmp.path().display()
        ),
    );
    let path = std::ffi::OsString::from(tmp.path());
    assert!(
        w.board
            .pr_feedback("SHOP-1", &path)
            .await
            .unwrap()
            .is_none()
    );
    let prs = w.board.pr_feedback_by_repo("SHOP-1", &path).await.unwrap();
    assert_eq!(
        prs.iter()
            .map(|p| (
                p.repo.as_str(),
                p.feedback.number,
                p.feedback.comments.len()
            ))
            .collect::<Vec<_>>(),
        [("backend", 12, 0), ("frontend", 31, 1)]
    );
    assert_eq!(prs[1].feedback.comments[0].author, "aylin");
    w.stop().await;
}
