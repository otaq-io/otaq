//! Merge into another ticket across several repos (tuq 122, 133, 136): in each repo the ticket changed, its branch is
//! squashed into the host's branch there, all or nothing. A repo the ticket changed that the host doesn't have (it
//! started without it) refuses before anything moves; a conflict in any repo puts every repo back and names each
//! repo's files; closing the host takes its commits off every repo again.
//!
//! The project SHOP has the repos `backend` and `frontend` side by side (no home).

use std::path::{Path, PathBuf};

use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::{EventKind, Ticket};
use otaq_core::domain::{Actor, Status};
use otaq_core::git::testing::{commit, git};
use otaq_core::repos::AddRepo;
use otaq_core::review::merge_into::{MergeIntoOutcome, RepoConflict, conflict_message_in};
use otaq_core::service::testing::TestService;

fn me() -> Actor {
    Actor::User("me".into())
}

/// Adds the repo at `path` to SHOP.
async fn add_repo(w: &TestService, path: &Path) {
    let project = w.board.project("SHOP").await.unwrap();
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

/// The project SHOP with `backend` and `frontend`; their checkouts.
async fn shop(w: &TestService) -> (PathBuf, PathBuf) {
    let backend = w.repos.repo("backend", 1);
    let frontend = w.repos.repo("frontend", 1);
    w.board
        .add_project(&AddProject {
            path: backend.display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    add_repo(w, &frontend).await;
    (backend, frontend)
}

/// A ticket started in every repo of SHOP, with `commits` (repo name, file, content) made in its worktrees, waiting in
/// Review.
async fn reviewed(w: &TestService, title: &str, commits: &[(&str, &str, &str)]) -> Ticket {
    let t = w.create("SHOP", title).await;
    otaq_core::start::prepare_room(&w.board, &w.data, &t.key.to_string())
        .await
        .expect("room prepared");
    let t = w.board.ticket(&t.key.to_string()).await.unwrap();
    for (repo, file, content) in commits {
        commit(&worktree(&t, repo), file, content);
    }
    w.force_status(&t, Status::WaitingForYou).await;
    w.board.ticket(&t.key.to_string()).await.unwrap()
}

fn worktree(t: &Ticket, repo: &str) -> PathBuf {
    PathBuf::from(
        t.repos
            .iter()
            .find(|r| r.name == repo)
            .and_then(|r| r.worktree.clone())
            .unwrap(),
    )
}

fn branch(t: &Ticket, repo: &str) -> String {
    t.repos
        .iter()
        .find(|r| r.name == repo)
        .and_then(|r| r.branch.clone())
        .unwrap()
}

fn head(checkout: &Path, branch: &str) -> String {
    git(checkout, &["rev-parse", &format!("refs/heads/{branch}")])
}

async fn review_heads(w: &TestService, t: &Ticket) -> Vec<(String, Option<String>)> {
    otaq_core::repos::tickets::of_ticket(w.board.store().pool(), &t.id)
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.name, r.review_head_sha))
        .collect()
}

/// SHOP-2 changed both repos: each lands on SHOP-1's branch there as one squash commit named after SHOP-2, SHOP-2
/// waits as Merged into SHOP-1 with its room gone and its branches kept, and SHOP-1's review starts again at each
/// squash. Closing SHOP-1 sends SHOP-2 back with its room again and SHOP-1's commits off every repo.
#[tokio::test]
async fn merging_lands_every_changed_repo_on_the_hosts_branches() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let host = reviewed(&w, "Profile", &[("backend", "profile.rs", "profile\n")]).await;
    let ticket = reviewed(
        &w,
        "Avatar",
        &[
            ("backend", "avatar.rs", "avatar\n"),
            ("frontend", "Header.tsx", "<Avatar />\n"),
        ],
    )
    .await;
    let before = [
        head(&backend, &branch(&host, "backend")),
        head(&frontend, &branch(&host, "frontend")),
    ];
    let own = [
        head(&backend, &branch(&ticket, "backend")),
        head(&frontend, &branch(&ticket, "frontend")),
    ];

    let outcome = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap();
    let MergeIntoOutcome::MergedInRepos {
        ticket: merged,
        into,
        commits,
    } = outcome
    else {
        panic!("expected merged, got {outcome:?}");
    };
    let names: Vec<&str> = commits.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["backend", "frontend"]);
    for ((checkout, file), (squash, before)) in [(&backend, "avatar.rs"), (&frontend, "Header.tsx")]
        .into_iter()
        .zip(commits.iter().zip(&before))
    {
        let name = squash.name.as_str();
        let after = head(checkout, &branch(&host, name));
        assert_eq!(after, squash.commit);
        assert_eq!(
            git(
                checkout,
                &["rev-list", "--count", &format!("{before}..{after}")]
            ),
            "1"
        );
        assert_eq!(
            git(checkout, &["log", "-1", "--format=%B", &after]),
            format!("SHOP-2: Avatar\n\n- edit {file}")
        );
        assert_eq!(
            git(checkout, &["diff", "--name-only", before, &after]),
            file
        );
        assert_eq!(git(&worktree(&host, name), &["status", "--porcelain"]), "");
    }

    // SHOP-2 waits as Merged into SHOP-1: its room is gone, its branches kept.
    assert_eq!(merged.status, Status::MergedInto);
    assert_eq!(merged.flags.merged_into, Some(host.key.clone()));
    for name in ["backend", "frontend"] {
        assert!(
            !worktree(&ticket, name).exists(),
            "{name}'s worktree removed"
        );
    }
    let link = w.board.merged_into("SHOP-2").await.unwrap().unwrap();
    assert_eq!(link.into, host.key);
    assert_eq!(link.commit, "", "no one commit stands for two repos");
    let squashes: Vec<&str> = link.commits.iter().map(|c| c.sha.as_str()).collect();
    assert_eq!(
        squashes,
        [commits[0].commit.as_str(), commits[1].commit.as_str()]
    );
    let history = w.board.history("SHOP-2").await.unwrap();
    let line = history
        .iter()
        .find(|e| e.kind == EventKind::MergedInto)
        .expect("merged into");
    assert_eq!(line.payload["commits"].as_object().unwrap().len(), 2);

    // SHOP-1 is back in review, from each repo's squash.
    assert_eq!(into.status, Status::WaitingForYou);
    assert_eq!(
        review_heads(&w, &host).await,
        [
            ("backend".to_owned(), Some(commits[0].commit.clone())),
            ("frontend".to_owned(), Some(commits[1].commit.clone())),
        ]
    );

    // Closed without landing, SHOP-1 sends SHOP-2 back with its room again, holding only its own work.
    w.review.close("SHOP-1", false, &me()).await.unwrap();
    let back = w.board.ticket("SHOP-2").await.unwrap();
    assert_eq!(back.status, Status::WaitingForYou);
    assert!(w.board.merged_into("SHOP-2").await.unwrap().is_none());
    for ((checkout, name), own) in [(&backend, "backend"), (&frontend, "frontend")]
        .into_iter()
        .zip(&own)
    {
        assert!(worktree(&back, name).is_dir(), "{name}'s worktree again");
        assert_eq!(
            &head(checkout, &branch(&back, name)),
            own,
            "{name} without SHOP-1's commits"
        );
    }
    w.stop().await;
}

/// When the host lands, the ticket merged into it lands with it in each repo it was merged in, at the host's merge
/// commit there; a repo it never changed stays not landed.
#[tokio::test]
async fn the_ticket_lands_with_its_host_in_each_repo_it_was_merged_in() {
    let w = TestService::start().await;
    shop(&w).await;
    reviewed(
        &w,
        "Profile",
        &[
            ("backend", "profile.rs", "profile\n"),
            ("frontend", "Profile.tsx", "<Profile />\n"),
        ],
    )
    .await;
    let ticket = reviewed(&w, "Avatar", &[("frontend", "Header.tsx", "<Avatar />\n")]).await;
    let outcome = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap();
    assert!(
        matches!(outcome, MergeIntoOutcome::MergedInRepos { ref commits, .. } if commits.len() == 1),
        "{outcome:?}"
    );

    let landed = w
        .review
        .local_merge("SHOP-1", "SHOP-1: Profile", false, &me())
        .await
        .unwrap();
    assert!(
        matches!(landed, otaq_core::review::LocalMergeOutcome::Merged { .. }),
        "{landed:?}"
    );
    assert_eq!(w.status("SHOP-2").await, Status::Merged);
    let host = w.board.ticket("SHOP-1").await.unwrap();
    let host_rows = otaq_core::repos::tickets::of_ticket(w.board.store().pool(), &host.id)
        .await
        .unwrap();
    let rows: Vec<(String, bool, Option<String>)> =
        otaq_core::repos::tickets::of_ticket(w.board.store().pool(), &ticket.id)
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.name, r.landed, r.merge_commit_sha))
            .collect();
    let frontend = host_rows.iter().find(|r| r.name == "frontend").unwrap();
    assert!(frontend.merge_commit_sha.is_some());
    assert_eq!(
        rows,
        [
            ("backend".to_owned(), false, None),
            (
                "frontend".to_owned(),
                true,
                frontend.merge_commit_sha.clone()
            ),
        ]
    );
    w.stop().await;
}

/// tuq 133: SHOP-1 started before `admin` was added, so it keeps backend and frontend; SHOP-2, started after, changed
/// admin. Merging it into SHOP-1 is refused before anything moves, naming the repo.
#[tokio::test]
async fn a_repo_the_host_does_not_have_refuses_before_anything_moves() {
    let w = TestService::start().await;
    let (backend, _) = shop(&w).await;
    let host = reviewed(&w, "Profile", &[("backend", "profile.rs", "profile\n")]).await;
    let admin = w.repos.repo("admin", 1);
    add_repo(&w, &admin).await;
    let ticket = reviewed(
        &w,
        "Avatar",
        &[
            ("backend", "avatar.rs", "avatar\n"),
            ("admin", "avatars.rs", "list\n"),
        ],
    )
    .await;
    assert_eq!(host.repos.len(), 2);
    assert_eq!(ticket.repos.len(), 3);
    let host_before = head(&backend, &branch(&host, "backend"));
    let own_before = head(&backend, &branch(&ticket, "backend"));

    let err = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "SHOP-2 changed admin, which SHOP-1 doesn't have"
    );
    assert_eq!(head(&backend, &branch(&host, "backend")), host_before);
    assert_eq!(head(&backend, &branch(&ticket, "backend")), own_before);
    assert_eq!(w.status("SHOP-2").await, Status::WaitingForYou);
    assert!(w.board.merged_into("SHOP-2").await.unwrap().is_none());
    w.stop().await;
}

/// tuq 136: a conflict in backend stops the merge: frontend, merged cleanly first, is put back too, nothing lands on
/// either of SHOP-1's branches, and the outcome names the repo and its files.
#[tokio::test]
async fn a_conflict_in_one_repo_merges_nothing_in_any() {
    let w = TestService::start().await;
    let (backend, frontend) = shop(&w).await;
    let host = reviewed(
        &w,
        "Pricing",
        &[
            ("backend", "lib.rs", "host\n"),
            ("frontend", "Price.tsx", "<Price />\n"),
        ],
    )
    .await;
    let ticket = reviewed(
        &w,
        "Discounts",
        &[
            ("backend", "lib.rs", "ticket\n"),
            ("frontend", "Discount.tsx", "<Discount />\n"),
        ],
    )
    .await;
    let heads = |t: &Ticket| {
        [
            head(&backend, &branch(t, "backend")),
            head(&frontend, &branch(t, "frontend")),
        ]
    };
    let (host_before, own_before) = (heads(&host), heads(&ticket));

    let outcome = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap();
    let conflicts = vec![RepoConflict {
        repo: "backend".into(),
        files: vec!["lib.rs".into()],
    }];
    assert_eq!(
        outcome,
        MergeIntoOutcome::ConflictInRepos {
            into: host.key.clone(),
            repos: conflicts.clone(),
        }
    );
    assert_eq!(
        conflict_message_in(&ticket.key, &host.key, &conflicts),
        "SHOP-2 conflicts with SHOP-1 in backend (lib.rs): nothing was merged. SHOP-2 stays where it was."
    );
    assert_eq!(heads(&host), host_before, "nothing landed");
    assert_eq!(heads(&ticket), own_before, "every repo put back");
    for name in ["backend", "frontend"] {
        assert_eq!(
            git(&worktree(&ticket, name), &["status", "--porcelain"]),
            ""
        );
    }
    assert_eq!(w.status("SHOP-1").await, Status::WaitingForYou);
    assert_eq!(w.status("SHOP-2").await, Status::WaitingForYou);
    assert!(w.board.merged_into("SHOP-2").await.unwrap().is_none());
    w.stop().await;
}

/// Uncommitted files in the host's worktree of a repo it takes refuse, naming the repo.
#[tokio::test]
async fn uncommitted_files_in_a_repo_it_takes_refuse_naming_the_repo() {
    let w = TestService::start().await;
    shop(&w).await;
    let host = reviewed(&w, "Profile", &[("backend", "profile.rs", "profile\n")]).await;
    reviewed(&w, "Avatar", &[("frontend", "Header.tsx", "<Avatar />\n")]).await;
    std::fs::write(worktree(&host, "frontend").join("scratch.txt"), "x\n").unwrap();

    let outcome = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap();
    assert_eq!(
        outcome,
        MergeIntoOutcome::RefusedUncommitted {
            files: vec!["frontend/scratch.txt".into()],
            message: "SHOP-1 has 1 uncommitted file in frontend".into(),
        }
    );
    w.stop().await;
}
