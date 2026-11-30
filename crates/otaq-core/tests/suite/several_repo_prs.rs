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
use otaq_core::board::tickets::{EventKind, Ticket};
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
    let mut repos: Vec<_> = view.commits.iter().map(|c| c.repo.as_deref()).collect();
    repos.sort();
    assert_eq!(
        repos,
        [Some("backend"), Some("frontend")],
        "each commit names its repo"
    );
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

/// The skills push without `-u` (a sandboxed session can't write the checkout's `.git/config`): once each repo's PR is
/// reported, Otaq sets that repo's branch upstream in the user's checkout, `origin/<branch>`; a repo not reported yet
/// has none.
#[tokio::test(flavor = "multi_thread")]
async fn each_reported_repos_branch_tracks_its_pushed_branch() {
    let w = TestService::start().await;
    let paths = shop(&w, false, false).await;
    let (t, wt) = started(&w).await;
    commit(&wt("backend"), "avatar.rs", "x\n");
    commit(&wt("frontend"), "Header.tsx", "y\n");
    let t = in_review(&w, &t).await;
    let _agent = open_and_confirm(&w, &t).await;
    let branch = "feature/SHOP-1-avatar";
    let upstream = |repo: &Path| {
        std::process::Command::new("git")
            .args([
                "rev-parse",
                "--abbrev-ref",
                &format!("{branch}@{{upstream}}"),
            ])
            .current_dir(repo)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap()
    };
    for repo in &paths {
        git(repo, &["push", "--quiet", "origin", branch]);
        assert_eq!(upstream(repo), "", "a push without -u sets none");
    }
    w.prs
        .opened_in("SHOP-1", &url("backend", 12), Some("backend"), &me())
        .await
        .unwrap();
    assert_eq!(upstream(&paths[0]), format!("origin/{branch}"));
    assert_eq!(upstream(&paths[1]), "", "frontend's PR isn't reported yet");
    w.prs
        .opened_in("SHOP-1", &url("frontend", 31), Some("frontend"), &me())
        .await
        .unwrap();
    assert_eq!(upstream(&paths[1]), format!("origin/{branch}"));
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

/// SHOP-1 Done · partly merged: backend's PR marked merged, frontend's closed. Its branch in frontend, by name.
async fn partly_merged(w: &TestService) -> (Ticket, String) {
    let t = with_two_prs(w).await;
    let branch = t
        .repos
        .iter()
        .find(|r| r.name == "frontend")
        .and_then(|r| r.branch.clone())
        .unwrap();
    w.review
        .mark_pr("SHOP-1", &repo_id(&t, "backend"), true, &me())
        .await
        .unwrap();
    let done = w
        .review
        .mark_pr("SHOP-1", &repo_id(&t, "frontend"), false, &me())
        .await
        .unwrap()
        .ticket;
    assert!(done.flags.partly_merged);
    (*done, branch)
}

/// A repo's checkout, from SHOP-1's rows.
async fn checkout_of(w: &TestService, name: &str) -> PathBuf {
    let t = w.board.ticket("SHOP-1").await.unwrap();
    let rows = rows(w, &t).await;
    PathBuf::from(&row(&rows, name).path)
}

/// The follow-up once its room is prepared, and its worktree in a repo by name.
async fn follow_up_started(
    w: &TestService,
    key: &str,
) -> (Ticket, impl Fn(&str) -> PathBuf + use<>) {
    otaq_core::start::prepare_room(&w.board, &w.data, key)
        .await
        .expect("room prepared");
    let t = w.board.ticket(key).await.unwrap();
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

/// tuq 136, E3-A2: Follow up on frontend files "Follow up on SHOP-1 in frontend" in Backlog, carrying the closed PR's
/// link and its review comments (read through the PR's own provider); its frontend starts at the PR branch's head and
/// counts as changed, backend starts at its base. The old ticket stays Done · partly merged, names the follow-up, and
/// can't follow frontend up twice; a repo that landed can't be followed up.
#[tokio::test(flavor = "multi_thread")]
async fn following_up_a_closed_repo_files_a_ticket_from_its_branch() {
    let w = TestService::start().await;
    let (old, branch) = partly_merged(&w).await;
    let frontend = checkout_of(&w, "frontend").await;
    let backend = checkout_of(&w, "backend").await;
    let pr_head = git(&frontend, &["rev-parse", &format!("refs/heads/{branch}")]);
    // main moved on since the PR's branch left it.
    commit(&frontend, "README.md", "later\n");
    let main_before = git(&frontend, &["rev-parse", "main"]);
    let fork = git(&frontend, &["merge-base", "main", pr_head.trim()]);

    // The PR's comments, from the stand-in `gh`.
    git(
        &frontend,
        &[
            "remote",
            "set-url",
            "origin",
            "git@github.com:shop/frontend.git",
        ],
    );
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("threads.json"),
        r#"{"data": {"repository": {"pullRequest": {"reviewThreads": {"nodes": [
          {"isResolved": false, "path": "src/Header.tsx", "line": 42, "originalLine": 42,
           "comments": {"nodes": [{"author": {"login": "aylin"}, "body": "Use the design system's Avatar."}]}}
        ]}}}}}"#,
    )
    .unwrap();
    otaq_core::process::testing::stub_command(
        tmp.path(),
        "gh",
        &format!("/bin/cat '{}/threads.json'", tmp.path().display()),
    );
    let path = std::ffi::OsString::from(tmp.path());

    // A repo that landed has nothing to follow up.
    assert!(
        w.board
            .follow_up("SHOP-1", &repo_id(&old, "backend"), &path, &me())
            .await
            .is_err()
    );
    let new = w
        .board
        .follow_up("SHOP-1", &repo_id(&old, "frontend"), &path, &me())
        .await
        .unwrap();
    assert_eq!(new.title, "Follow up on SHOP-1 in frontend");
    assert_eq!(new.status, Status::Backlog);
    assert!(new.body.contains(&url("frontend", 31)), "{}", new.body);
    assert!(new.body.contains(&format!("`{branch}`")), "{}", new.body);
    assert!(
        new.body
            .contains("- **aylin** on `src/Header.tsx:42`: Use the design system's Avatar."),
        "{}",
        new.body
    );
    let in_frontend = new.repos.iter().find(|r| r.name == "frontend").unwrap();
    assert_eq!(in_frontend.start_from.as_deref(), Some(branch.as_str()));
    assert_eq!(in_frontend.base.branch(), "main");
    let in_backend = new.repos.iter().find(|r| r.name == "backend").unwrap();
    assert!(in_backend.start_from.is_none());

    // The old ticket stays as it ended, and names its follow-up.
    let old_now = w.board.ticket("SHOP-1").await.unwrap();
    assert_eq!(old_now.status, Status::Merged);
    assert!(old_now.flags.partly_merged);
    let named = old_now.repos.iter().find(|r| r.name == "frontend").unwrap();
    let new_key = new.key.to_string();
    assert_eq!(named.followed_up_in.as_deref(), Some(new_key.as_str()));
    let twice = w
        .board
        .follow_up("SHOP-1", &repo_id(&old, "frontend"), &path, &me())
        .await
        .unwrap_err()
        .to_string();
    assert!(twice.contains("followed up already"), "{twice}");

    // Started: frontend's worktree is at the PR branch's head, its base where that branch left main, so it counts as
    // changed; backend's is at its base.
    let (started, wt) = follow_up_started(&w, &new_key).await;
    assert_eq!(git(&wt("frontend"), &["rev-parse", "HEAD"]), pr_head);
    let in_frontend = started.repos.iter().find(|r| r.name == "frontend").unwrap();
    assert_eq!(in_frontend.base_sha.as_deref(), Some(fork.trim()));
    assert_eq!(
        git(&wt("backend"), &["rev-parse", "HEAD"]),
        git(&backend, &["rev-parse", "main"])
    );
    let changed = otaq_core::repos::tickets::changed(
        w.board.store().pool(),
        &otaq_core::git::Git::find().unwrap(),
        &started.id,
    )
    .await
    .unwrap();
    assert_eq!(
        changed.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["frontend"]
    );
    // Nothing moved in the user's checkout.
    assert_eq!(git(&frontend, &["rev-parse", "main"]), main_before);
    w.stop().await;
}

/// A PR branch only on the remote (the local one deleted, and never fetched here) is fetched from origin at the
/// start, and the follow-up starts at its head there. A ticket that isn't partly merged has nothing to follow up.
#[tokio::test(flavor = "multi_thread")]
async fn a_pr_branch_only_on_the_remote_is_fetched_at_the_start() {
    let w = TestService::start().await;
    let (old, branch) = partly_merged(&w).await;
    let frontend = checkout_of(&w, "frontend").await;
    let head = git(&frontend, &["rev-parse", &format!("refs/heads/{branch}")]);
    git(&frontend, &["push", "--quiet", "origin", &branch]);
    // Its worktree, if the Done cleanup left one, then the branch and its remote-tracking ref.
    if let Some(wt) = old
        .repos
        .iter()
        .find(|r| r.name == "frontend")
        .and_then(|r| r.worktree.clone())
        .filter(|wt| Path::new(wt).exists())
    {
        git(&frontend, &["worktree", "remove", "--force", &wt]);
    }
    git(&frontend, &["worktree", "prune"]);
    git(&frontend, &["branch", "-D", &branch]);
    git(
        &frontend,
        &["update-ref", "-d", &format!("refs/remotes/origin/{branch}")],
    );

    // No `gh` found: the comments' note says why, and the follow-up is filed all the same.
    let new = w
        .board
        .follow_up(
            "SHOP-1",
            &repo_id(&old, "frontend"),
            &std::ffi::OsString::new(),
            &me(),
        )
        .await
        .unwrap();
    assert!(new.body.contains("weren't fetched"), "{}", new.body);
    let (_, wt) = follow_up_started(&w, &new.key.to_string()).await;
    assert_eq!(git(&wt("frontend"), &["rev-parse", "HEAD"]), head);
    w.stop().await;
}

/// A ticket whose PRs are still open has nothing to follow up.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_partly_merged_ticket_is_followed_up() {
    let w = TestService::start().await;
    let open = with_two_prs(&w).await;
    let refused = w
        .board
        .follow_up(
            "SHOP-1",
            &repo_id(&open, "frontend"),
            &std::ffi::OsString::new(),
            &me(),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("isn\u{2019}t partly merged"), "{refused}");
    w.stop().await;
}

/// A home without a remote lands locally on Approve & open PR: History has its own line, as a local merge records one
/// (tuq 134). Reworked after that (new commits in the home, then Push to PR), the home's new commits land locally
/// again, never dropped: History says so, and the home has nothing left to land.
#[tokio::test(flavor = "multi_thread")]
async fn a_homes_local_merge_is_in_history_and_its_later_commits_land_again() {
    let w = TestService::start().await;
    let paths = shop(&w, true, false).await;
    let home = &paths[0];
    let (t, wt) = started(&w).await;
    std::fs::create_dir_all(wt("shop").join("docs")).unwrap();
    commit(&wt("shop"), "docs/api.md", "GET /users/:id/avatar\n");
    commit(&wt("backend"), "avatar.rs", "x\n");
    let t = in_review(&w, &t).await;
    let _agent = open_and_confirm(&w, &t).await;
    let first = git(home, &["rev-parse", "main"]);
    let history = w.board.history("SHOP-1").await.unwrap();
    let locally: Vec<&serde_json::Value> = history
        .iter()
        .filter(|e| e.kind == EventKind::MergedLocally)
        .map(|e| &e.payload)
        .collect();
    assert_eq!(locally.len(), 1, "{locally:?}");
    assert_eq!(locally[0]["repo"], "shop");
    assert_eq!(locally[0]["target"], "main");
    assert_eq!(locally[0]["commit"], first.as_str());
    assert!(locally[0].get("again").is_none());
    // Nothing new: nothing to merge again.
    let repos = w.board.delivered_repos(&t).await.unwrap().unwrap();
    let shop_repo = repos.iter().find(|r| r.name() == "shop").unwrap();
    assert!(shop_repo.landed() && !shop_repo.changed_since_landed);
    assert!(
        w.review
            .merge_without_remote("SHOP-1", "SHOP-1: Avatar", &me())
            .await
            .unwrap()
            .is_none()
    );

    // The rework: a new commit in the home, then Push to PR merges it locally again.
    commit(
        &wt("shop"),
        "docs/api.md",
        "GET /users/:id/avatar (initials)\n",
    );
    let repos = w.board.delivered_repos(&t).await.unwrap().unwrap();
    assert!(
        repos
            .iter()
            .find(|r| r.name() == "shop")
            .unwrap()
            .changed_since_landed
    );
    let again = w
        .review
        .merge_without_remote("SHOP-1", "SHOP-1: Avatar, initials", &me())
        .await
        .unwrap();
    assert!(
        matches!(
            again,
            Some(otaq_core::review::LocalMergeOutcome::Merged { .. })
        ),
        "{again:?}"
    );
    assert_eq!(
        git(home, &["rev-parse", "main~1"]),
        first,
        "on top of the first"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("docs/api.md")).unwrap(),
        "GET /users/:id/avatar (initials)\n"
    );
    let history = w.board.history("SHOP-1").await.unwrap();
    let latest = history
        .iter()
        .filter(|e| e.kind == EventKind::MergedLocally)
        .find(|e| e.payload.get("again").is_some())
        .expect("the second local merge");
    assert_eq!(latest.payload["repo"], "shop");
    let repos = w.board.delivered_repos(&t).await.unwrap().unwrap();
    assert!(
        !repos
            .iter()
            .find(|r| r.name() == "shop")
            .unwrap()
            .changed_since_landed
    );
    w.stop().await;
}

/// A delivery's `skill:` may name a repo's skill (`backend:open-pr`, tuq 135), as Dev and check stages may: the flow's
/// checks pass it, every tool has it, and the delivery's session is given its file to follow, the same in all four
/// tools.
#[tokio::test(flavor = "multi_thread")]
async fn a_deliverys_skill_may_be_a_repos_skill() {
    use otaq_core::agent_tools::Tool;
    use otaq_core::flow::yaml;
    let w = TestService::start().await;
    shop(&w, false, false).await;
    let (t, wt) = started(&w).await;
    let dir = wt("backend").join(".claude/skills/open-pr");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        "---\nname: open-pr\ndescription: Opens the team's PRs.\n---\nOpen the PRs.\n",
    )
    .unwrap();

    let mut flow = yaml::read(otaq_core::naming::DEFAULT_FLOW_YAML).unwrap();
    flow.flow.delivery.skill = Some("backend:open-pr".into());
    let read = yaml::read(&yaml::write(&flow)).unwrap();
    assert_eq!(read.flow.delivery.skill.as_deref(), Some("backend:open-pr"));
    otaq_core::flow::check(&read.flow).unwrap();
    otaq_core::flow::check_skills(&read.flow, |_| false).unwrap();
    w.board.use_flow_for_tests("SHOP", &read).await;
    assert_eq!(
        w.board
            .delivery_skill_name("SHOP", WorkflowStep::OpenPr)
            .await
            .unwrap(),
        "backend:open-pr"
    );
    assert_eq!(
        w.board
            .skill_tools("SHOP", Some("SHOP-1"), "backend:open-pr")
            .await,
        Tool::ALL.to_vec()
    );
    // What the delivery's session is given: the file to follow, then what it is told, whatever its tool.
    assert_eq!(
        w.board
            .repo_skill_prompt(&t, "backend:open-pr", Some("The user confirmed."))
            .await
            .as_deref(),
        Some(
            "Read backend/.claude/skills/open-pr/SKILL.md and follow it: it is your stage's skill, backend \u{b7} \
             open-pr. The user confirmed."
        )
    );
    // Any other skill is typed as the tool types it.
    assert_eq!(w.board.repo_skill_prompt(&t, "my-pr", None).await, None);
    w.stop().await;
}

/// The ticket's branch has one name in every repo the PRs go to, whatever it is called in each now (a repo that already
/// had `otaq/SHOP-1` has `otaq/SHOP-1-2`): the dialog's name check skips only the repos already on it, and `otaq
/// branch rename` renames each repo's own branch.
#[tokio::test(flavor = "multi_thread")]
async fn the_branch_name_is_checked_and_renamed_in_every_repo_whatever_it_is_called_there() {
    let w = TestService::start().await;
    let paths = shop(&w, false, false).await;
    // frontend already has a branch of that name: its ticket branch gets `-2`.
    git(&paths[1], &["branch", "otaq/SHOP-1"]);
    let (t, wt) = started(&w).await;
    let rows_now = rows(&w, &t).await;
    assert_eq!(
        row(&rows_now, "frontend").branch_name.as_deref(),
        Some("otaq/SHOP-1-2")
    );
    commit(&wt("backend"), "avatar.rs", "GET /users/:id/avatar\n");
    commit(&wt("frontend"), "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;

    // backend's own name, but taken by another branch in frontend.
    let check = w
        .board
        .check_branch_name("SHOP-1", "otaq/SHOP-1")
        .await
        .unwrap();
    assert!(
        matches!(check, otaq_core::pr::flow::BranchCheck::Problem { .. }),
        "{check:?}"
    );

    let renamed = w
        .board
        .rename_branch("SHOP-1", "feature/SHOP-1-avatar", &me())
        .await
        .unwrap();
    assert!(
        renamed
            .repos
            .iter()
            .all(|r| r.branch.as_deref() == Some("feature/SHOP-1-avatar")),
        "{:?}",
        renamed.repos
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
    assert!(
        git(&paths[1], &["branch", "--list", "otaq/SHOP-1-2"])
            .trim()
            .is_empty()
    );
    assert!(
        !git(&paths[1], &["branch", "--list", "otaq/SHOP-1"])
            .trim()
            .is_empty(),
        "the other branch of that name stays"
    );
    w.stop().await;
}

/// The PR dialog says where every repo's PR goes, each into its own base, and which repos the one branch name goes to.
#[tokio::test(flavor = "multi_thread")]
async fn the_pr_dialog_names_each_repos_target_and_the_branchs_repos() {
    let w = TestService::start().await;
    let paths = shop(&w, false, false).await;
    git(&paths[1], &["branch", "develop"]);
    let project = w.board.project("SHOP").await.unwrap();
    let frontend = project.repos.iter().find(|r| r.name == "frontend").unwrap();
    w.board
        .set_repo_base("SHOP", &frontend.id, "develop")
        .await
        .unwrap();
    let (t, wt) = started(&w).await;
    commit(&wt("backend"), "avatar.rs", "GET /users/:id/avatar\n");
    commit(&wt("frontend"), "Header.tsx", "<Avatar />\n");
    in_review(&w, &t).await;
    let view = w.board.pr_flow_view("SHOP-1").await.unwrap();
    assert_eq!(view.target, "main in backend, develop in frontend");
    assert_eq!(view.branch_repos, ["backend", "frontend"]);
    w.stop().await;
}

/// The provider a several-repo ticket's Open PR goes through is read from the repos it delivers by a PR: a home
/// without a remote merges locally (134) and has no say.
#[tokio::test(flavor = "multi_thread")]
async fn the_tickets_pr_provider_is_read_from_its_pr_repos() {
    let w = TestService::start().await;
    shop(&w, true, false).await;
    let (t, wt) = started(&w).await;
    commit(&wt("shop"), "NOTES.md", "avatar\n");
    commit(&wt("backend"), "avatar.rs", "GET /users/:id/avatar\n");
    let t = in_review(&w, &t).await;
    let env = otaq_core::tools::CheckEnv {
        path: std::ffi::OsString::new(),
        claude_config_dir: Some(w.data.root().join("claude")),
        managed_settings_dir: w.data.root().join("managed"),
    };
    let found = w.board.ticket_pr_provider(&t, &env).await.unwrap();
    let remote = found.remote.expect("a PR repo's remote");
    assert!(remote.contains("backend"), "{remote}");
    assert_eq!(w.board.open_pr_blocked_for(&t).await.unwrap(), None);
    w.stop().await;
}

/// A project with several repos takes no project-wide base branch (each repo has its own, 137): it is refused, naming
/// the repos, and so is a branch list that names no repo; the name still changes.
#[tokio::test(flavor = "multi_thread")]
async fn a_several_repo_project_takes_no_project_wide_base() {
    let w = TestService::start().await;
    shop(&w, false, false).await;
    let refused = w
        .board
        .update_project(
            "SHOP",
            &otaq_core::board::projects::ProjectUpdate {
                base_branch: Some("develop".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("backend and frontend"), "{refused}");
    let project = w.board.project("SHOP").await.unwrap();
    assert!(project.repos.iter().all(|r| r.base_branch == "main"));
    let renamed = w
        .board
        .update_project(
            "SHOP",
            &otaq_core::board::projects::ProjectUpdate {
                name: Some("Shop".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(renamed.name, "Shop");
    let listed = w
        .board
        .branches_in("SHOP", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(listed.contains("backend and frontend"), "{listed}");
    let backend = project.repos.iter().find(|r| r.name == "backend").unwrap();
    assert!(w.board.branches_in("SHOP", Some(&backend.id)).await.is_ok());
    w.stop().await;
}

/// A ticket that started in one repo keeps it when the project's first repo changes (133): its approve check and its
/// commits read its own repo's branch, not the project's first repo's.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_repo_ticket_reads_its_own_repo_once_the_project_has_another_first() {
    let w = TestService::start().await;
    let backend = w.repos.repo("backend", 1);
    w.board
        .add_project(&AddProject {
            path: backend.display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let (t, wt) = started(&w).await;
    assert_eq!(t.repos.len(), 1);
    let frontend = w.repos.repo("frontend", 1);
    w.board
        .add_repo("SHOP", &frontend.display().to_string())
        .await
        .unwrap();
    let backend_id = repo_id(&t, "backend");
    // Unchanged, so backend can go: the project's first repo is frontend now, SHOP-1 keeps backend.
    w.board
        .remove_repo("SHOP", &backend_id, false)
        .await
        .unwrap();
    let project = w.board.project("SHOP").await.unwrap();
    assert_eq!(project.repos[0].name, "frontend");

    commit(&wt("backend"), "avatar.rs", "one\n");
    let reviewed = git(&wt("backend"), &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    otaq_core::repos::tickets::set(
        w.board.store().pool(),
        &t.id,
        &backend_id,
        otaq_core::repos::tickets::Field::ReviewHead,
        Some(&reviewed),
    )
    .await
    .unwrap();
    commit(&wt("backend"), "avatar.rs", "two\n");
    let t = in_review(&w, &t).await;
    let check = w.board.approve_check("SHOP-1").await.unwrap();
    assert!(
        matches!(
            &check,
            otaq_core::board::review::ApproveCheck::Changed { new_commits, .. } if new_commits.len() == 1
        ),
        "{check:?}"
    );
    assert_eq!(w.board.commits_beyond_base(&t).await.unwrap(), 2);
    w.stop().await;
}
