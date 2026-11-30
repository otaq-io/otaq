//! Merge into another ticket (the Approve menu's "Merge into another ticket…"), against temporary repositories: the
//! ticket's branch is squashed into its host's branch as one commit, the ticket waits as Merged into the host with its
//! branch kept, and the host goes back to the human check before its Delivery.

use std::path::{Path, PathBuf};

use otaq_core::board::tickets::{EventKind, Ticket};
use otaq_core::domain::{Actor, Place, Status};
use otaq_core::flow::default::REVIEW;
use otaq_core::git::testing::{commit, git};
use otaq_core::review::merge_into::MergeIntoOutcome;
use otaq_core::service::testing::TestService;

fn me() -> Actor {
    Actor::User("me".into())
}

/// Creates tickets until the next one is SHOP-`number`.
async fn fillers_until(w: &TestService, number: u32) {
    let next = w.board.tickets("SHOP").await.unwrap().len() as u32 + 1;
    for _ in next..number {
        w.create("SHOP", "filler").await;
    }
}

/// A ticket in Ready for Review with a commit on each of `files` in its worktree.
async fn reviewed(w: &TestService, title: &str, files: &[(&str, &str)]) -> (Ticket, PathBuf) {
    let t = w.create("SHOP", title).await;
    let wt = w.start_worktree(&t).await;
    for (file, content) in files {
        commit(&wt, file, content);
    }
    w.force_status(&t, Status::WaitingForYou).await;
    (w.board.ticket(&t.key.to_string()).await.unwrap(), wt)
}

fn branch(t: &Ticket) -> String {
    t.branch().map(str::to_owned).unwrap()
}

fn head(repo: &Path, branch: &str) -> String {
    git(repo, &["rev-parse", &format!("refs/heads/{branch}")])
}

#[tokio::test]
async fn merging_shop20_into_shop18_squashes_it_onto_shop18s_branch() {
    let w = TestService::start().await;
    let project = w.add_project("shop-web").await;
    let repo = PathBuf::from(&project.one_repo().path);
    fillers_until(&w, 18).await;
    let (shop18, wt18) = reviewed(&w, "Checkout API", &[("api.ts", "api\n")]).await;
    w.create("SHOP", "filler").await;
    let (shop20, wt20) = reviewed(
        &w,
        "Coupon codes",
        &[("coupon.ts", "coupon\n"), ("coupon.ts", "coupon v2\n")],
    )
    .await;
    assert_eq!(shop20.key.to_string(), "SHOP-20");
    // SHOP-21 waits on SHOP-20.
    let shop21 = w.create("SHOP", "Coupon page").await;
    w.board
        .add_dependency("SHOP-21", "SHOP-20", &me())
        .await
        .unwrap();
    w.force_status(&shop21, Status::Queued).await;

    let hosts = w.board.merge_into_hosts("SHOP-20").await.unwrap();
    let keys: Vec<String> = hosts.iter().map(|t| t.key.to_string()).collect();
    assert_eq!(keys, ["SHOP-18"], "only the other ticket in review");

    let before = head(&repo, &branch(&shop18));
    let outcome = w
        .review
        .merge_into("SHOP-20", "SHOP-18", &me())
        .await
        .unwrap();
    let MergeIntoOutcome::Merged {
        ticket,
        into,
        commit,
    } = outcome
    else {
        panic!("expected merged, got {outcome:?}");
    };

    // SHOP-18's branch has one new squash commit with SHOP-20's changes, named after SHOP-20.
    let after = head(&repo, &branch(&shop18));
    assert_eq!(after, commit);
    assert_eq!(
        git(
            &repo,
            &["rev-list", "--count", &format!("{before}..{after}")]
        ),
        "1"
    );
    assert_eq!(
        git(&repo, &["log", "-1", "--format=%B", &after]),
        "SHOP-20: Coupon codes\n\n- edit coupon.ts\n- edit coupon.ts"
    );
    assert_eq!(
        git(&repo, &["diff", "--name-only", &before, &after]),
        "coupon.ts"
    );
    assert_eq!(
        std::fs::read_to_string(wt18.join("coupon.ts")).unwrap(),
        "coupon v2\n"
    );
    assert_eq!(git(&wt18, &["status", "--porcelain"]), "");

    // SHOP-20 waits as Merged into SHOP-18: its worktree is gone, its branch kept.
    assert_eq!(ticket.status, Status::MergedInto);
    assert_eq!(ticket.flags.merged_into, Some(shop18.key.clone()));
    assert!(!ticket.place.is_done(), "not Done");
    assert!(!wt20.exists(), "worktree removed");
    assert!(ticket.worktree().is_none(), "no worktree recorded");
    git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{}", branch(&shop20)),
        ],
    );
    let link = w.board.merged_into("SHOP-20").await.unwrap().unwrap();
    assert_eq!(link.into, shop18.key);
    assert_eq!(link.commit, commit);
    let merged_in: Vec<String> = w
        .board
        .merged_in("SHOP-18")
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.key.to_string())
        .collect();
    assert_eq!(merged_in, ["SHOP-20"]);
    let history = w.board.history("SHOP-20").await.unwrap();
    assert!(history.iter().any(|e| e.kind == EventKind::MergedInto));

    // SHOP-18 is back in review with the combined diff and a History line naming SHOP-20.
    assert_eq!(into.status, Status::WaitingForYou);
    assert_eq!(into.place, Place::stage_of(REVIEW));
    let diff = w.board.diff_summary("SHOP-18").await.unwrap();
    let mut paths: Vec<_> = diff.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["api.ts", "coupon.ts"]);
    let history = w.board.history("SHOP-18").await.unwrap();
    let line = history
        .iter()
        .find(|e| e.kind == EventKind::MergedIn)
        .expect("merged in");
    assert_eq!(line.payload["ticket"], "SHOP-20");

    // It isn't Done: SHOP-21 keeps waiting for it.
    assert_eq!(w.status("SHOP-21").await, Status::Queued);
    let shop21 = w.board.ticket("SHOP-21").await.unwrap();
    assert!(!otaq_core::board::readiness::ready_to_start(
        &shop21,
        &w.board.tickets("SHOP").await.unwrap()
    ));
    w.stop().await;
}

#[tokio::test]
async fn a_host_with_an_open_pr_goes_back_to_review_and_keeps_its_pr() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    let (host, _) = reviewed(&w, "Checkout API", &[("api.ts", "api\n")]).await;
    w.force_status(&host, Status::PrOpen).await;
    sqlx::query("UPDATE ticket_repos SET pr_number = 481 WHERE ticket_id = ?")
        .bind(&host.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    reviewed(&w, "Coupon codes", &[("coupon.ts", "coupon\n")]).await;

    let outcome = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap();
    let MergeIntoOutcome::Merged { into, .. } = outcome else {
        panic!("expected merged, got {outcome:?}");
    };
    assert_eq!(into.status, Status::WaitingForYou);
    assert_eq!(into.place, Place::stage_of(REVIEW));
    assert_eq!(into.flags.pr_number, Some(481), "Push to PR carries it");
    w.stop().await;
}

#[tokio::test]
async fn a_conflicting_pair_merges_nothing() {
    let w = TestService::start().await;
    let project = w.add_project("shop-web").await;
    let repo = PathBuf::from(&project.one_repo().path);
    let (host, host_wt) = reviewed(&w, "Pricing", &[("lib.ts", "host\n")]).await;
    let (ticket, wt) = reviewed(&w, "Discounts", &[("lib.ts", "ticket\n")]).await;
    let host_head = head(&repo, &branch(&host));
    let ticket_head = head(&repo, &branch(&ticket));

    let outcome = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap();
    assert_eq!(
        outcome,
        MergeIntoOutcome::Conflict {
            into: host.key.clone(),
            files: vec!["lib.ts".into()],
        }
    );
    assert_eq!(head(&repo, &branch(&host)), host_head, "nothing merged");
    assert_eq!(head(&repo, &branch(&ticket)), ticket_head, "put back");
    assert_eq!(git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(git(&host_wt, &["status", "--porcelain"]), "");
    assert_eq!(w.status("SHOP-1").await, Status::WaitingForYou);
    assert_eq!(w.status("SHOP-2").await, Status::WaitingForYou);
    assert!(w.board.merged_into("SHOP-2").await.unwrap().is_none());
    assert!(w.board.merged_in("SHOP-1").await.unwrap().is_empty());
    w.stop().await;
}

#[tokio::test]
async fn uncommitted_files_in_either_worktree_are_refused() {
    let w = TestService::start().await;
    let project = w.add_project("shop-web").await;
    let repo = PathBuf::from(&project.one_repo().path);
    let (host, host_wt) = reviewed(&w, "Pricing", &[("price.ts", "p\n")]).await;
    reviewed(&w, "Discounts", &[("discount.ts", "d\n")]).await;
    std::fs::write(host_wt.join("scratch.txt"), "x\n").unwrap();
    let host_head = head(&repo, &branch(&host));

    let outcome = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap();
    assert_eq!(
        outcome,
        MergeIntoOutcome::RefusedUncommitted {
            files: vec!["scratch.txt".into()],
            message: "SHOP-1 has 1 uncommitted file".into(),
        }
    );
    assert_eq!(head(&repo, &branch(&host)), host_head);
    assert_eq!(w.status("SHOP-2").await, Status::WaitingForYou);
    w.stop().await;
}

#[tokio::test]
async fn the_picker_lists_only_tickets_waiting_with_a_branch_and_no_agent_at_work() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    reviewed(&w, "Discounts", &[("discount.ts", "d\n")]).await; // SHOP-1: the one merged in
    let (working, _) = reviewed(&w, "Working", &[("a.ts", "a\n")]).await;
    w.force_status(&working, Status::Working).await;
    let (merged, _) = reviewed(&w, "Merged", &[("b.ts", "b\n")]).await;
    w.force_status(&merged, Status::Merged).await;
    w.create("SHOP", "No branch").await; // SHOP-4, Backlog
    let (delivering, _) = reviewed(&w, "To deliver", &[("c.ts", "c\n")]).await; // SHOP-5
    w.force_status(&delivering, Status::ToDeliver).await;
    reviewed(&w, "In review", &[("d.ts", "d\n")]).await; // SHOP-6
    let (pr, _) = reviewed(&w, "PR open", &[("e.ts", "e\n")]).await; // SHOP-7
    w.force_status(&pr, Status::PrOpen).await;

    let keys: Vec<String> = w
        .board
        .merge_into_hosts("SHOP-1")
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.key.to_string())
        .collect();
    assert_eq!(keys, ["SHOP-5", "SHOP-6", "SHOP-7"]);
    // A host the picker doesn't list is refused.
    let refused = w.review.merge_into("SHOP-1", "SHOP-2", &me()).await;
    assert!(refused.is_err(), "a working ticket can't take it");
    w.stop().await;
}

#[tokio::test]
async fn a_hosts_pull_request_context_lists_the_tickets_merged_into_it() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    fillers_until(&w, 18).await;
    let (host, _) = reviewed(&w, "Checkout API", &[("api.ts", "api\n")]).await;
    w.force_status(&host, Status::PrOpen).await;
    sqlx::query("UPDATE ticket_repos SET pr_number = 481 WHERE ticket_id = ?")
        .bind(&host.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    w.create("SHOP", "filler").await;
    let (shop20, _) = reviewed(&w, "Coupon codes", &[("coupon.ts", "coupon\n")]).await;
    w.board
        .update_ticket(
            "SHOP-20",
            &otaq_core::board::tickets::TicketUpdate {
                body: Some("Customers enter a coupon code at checkout.".into()),
                ..Default::default()
            },
            &me(),
        )
        .await
        .unwrap();

    // Before anything is merged in, the Pull request section says nothing extra.
    let prime = w
        .board
        .prime_context("SHOP-18", w.adapters.for_new_session())
        .await
        .unwrap();
    let pr = prime.pull_request.as_ref().expect("a PR section");
    assert!(pr.merged_in.is_empty());
    assert!(!otaq_core::prime::render(&prime).contains("merged into this one"));

    w.review
        .merge_into(&shop20.key.to_string(), "SHOP-18", &me())
        .await
        .unwrap();
    let prime = w
        .board
        .prime_context("SHOP-18", w.adapters.for_new_session())
        .await
        .unwrap();
    let pr = prime.pull_request.as_ref().expect("a PR section");
    assert_eq!(pr.merged_in.len(), 1);
    assert_eq!(pr.merged_in[0].key.to_string(), "SHOP-20");
    assert_eq!(pr.merged_in[0].title, "Coupon codes");
    assert_eq!(
        pr.merged_in[0].body,
        "Customers enter a coupon code at checkout."
    );
    let text = otaq_core::prime::render(&prime);
    let section = &text[text.find("## Pull request").unwrap()..];
    assert!(
        section.contains(
            "merged into this one (the PR's description lists each of them, with its key and title"
        ),
        "{section}"
    );
    assert!(
        section.contains(
            "- SHOP-20 \u{b7} Coupon codes\n  > Customers enter a coupon code at checkout.\n"
        ),
        "{section}"
    );
    w.stop().await;
}

/// SHOP-20 merged into SHOP-18, then SHOP-18 closed: SHOP-20 is back in review on its own branch, with a worktree
/// on it, without SHOP-18's commits, and its Approve menu works again: it lands alone.
#[tokio::test]
async fn closing_the_host_sends_the_ticket_merged_in_back_to_review() {
    let w = TestService::start().await;
    let project = w.add_project("shop-web").await;
    let repo = PathBuf::from(&project.one_repo().path);
    fillers_until(&w, 18).await;
    let (shop18, _) = reviewed(&w, "Checkout API", &[("api.ts", "api\n")]).await;
    w.create("SHOP", "filler").await;
    let (shop20, _) = reviewed(&w, "Coupon codes", &[("coupon.ts", "coupon\n")]).await;
    let outcome = w
        .review
        .merge_into("SHOP-20", "SHOP-18", &me())
        .await
        .unwrap();
    assert!(
        matches!(outcome, MergeIntoOutcome::Merged { .. }),
        "{outcome:?}"
    );
    let host_head = head(&repo, &branch(&shop18));

    let closed = w.review.close("SHOP-18", false, &me()).await.unwrap();
    assert_eq!(closed.status, Status::ClosedNotMerged);
    assert_eq!(
        head(&repo, &branch(&shop18)),
        host_head,
        "the host's branch is untouched"
    );

    // Back in review, its link forgotten.
    let back = w.board.ticket("SHOP-20").await.unwrap();
    assert_eq!(back.status, Status::WaitingForYou);
    assert_eq!(back.place, Place::stage_of(REVIEW));
    assert_eq!(back.flags.merged_into, None);
    assert!(w.board.merged_into("SHOP-20").await.unwrap().is_none());
    assert!(w.board.merged_in("SHOP-18").await.unwrap().is_empty());
    let history = w.board.history("SHOP-20").await.unwrap();
    let line = history
        .iter()
        .find(|e| e.kind == EventKind::HostClosed)
        .expect("back to review");
    assert_eq!(line.payload["host"], "SHOP-18");

    // A worktree on its own branch, which holds only its own work.
    let wt = PathBuf::from(back.worktree().unwrap());
    assert!(wt.is_dir(), "worktree added again");
    assert_eq!(
        git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]),
        branch(&shop20)
    );
    assert_eq!(
        std::fs::read_to_string(wt.join("coupon.ts")).unwrap(),
        "coupon\n"
    );
    assert!(!wt.join("api.ts").exists(), "SHOP-18's work came off");
    let diff = w.board.diff_summary("SHOP-20").await.unwrap();
    let paths: Vec<_> = diff.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["coupon.ts"]);

    // The Approve menu works again: no change to review, and it lands alone.
    assert!(matches!(
        w.board.approve_check("SHOP-20").await.unwrap(),
        otaq_core::board::review::ApproveCheck::Unchanged
    ));
    let flow = w.board.effective_flow("SHOP").await.unwrap();
    assert!(otaq_core::board::merge_into::can_be_merged_in(&back, &flow));
    let landed = w
        .review
        .local_merge("SHOP-20", "SHOP-20: Coupon codes", false, &me())
        .await
        .unwrap();
    let otaq_core::review::LocalMergeOutcome::Merged { commit, .. } = landed else {
        panic!("expected merged, got {landed:?}");
    };
    assert_eq!(
        git(
            &repo,
            &["diff", "--name-only", &format!("{commit}^"), &commit]
        ),
        "coupon.ts"
    );
    w.stop().await;
}

/// Mark closed on a host with a PR open takes the same path: the ticket merged in is back in review and can be
/// merged into another ticket.
#[tokio::test]
async fn mark_closed_on_the_host_sends_it_back_and_it_can_be_merged_again() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    let (host, _) = reviewed(&w, "Checkout API", &[("api.ts", "api\n")]).await;
    reviewed(&w, "Coupon codes", &[("coupon.ts", "coupon\n")]).await;
    reviewed(&w, "Cart page", &[("cart.ts", "cart\n")]).await;
    w.review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap();
    w.force_status(&host, Status::PrOpen).await;
    sqlx::query("UPDATE ticket_repos SET pr_number = 481 WHERE ticket_id = ?")
        .bind(&host.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();

    w.review.mark_closed("SHOP-1", true, &me()).await.unwrap();
    let back = w.board.ticket("SHOP-2").await.unwrap();
    assert_eq!(back.status, Status::WaitingForYou);
    assert_eq!(back.flags.merged_into, None);

    let hosts = w.board.merge_into_hosts("SHOP-2").await.unwrap();
    let keys: Vec<String> = hosts.iter().map(|t| t.key.to_string()).collect();
    assert_eq!(keys, ["SHOP-3"]);
    let again = w
        .review
        .merge_into("SHOP-2", "SHOP-3", &me())
        .await
        .unwrap();
    let MergeIntoOutcome::Merged { ticket, into, .. } = again else {
        panic!("expected merged, got {again:?}");
    };
    assert_eq!(ticket.flags.merged_into, Some(into.key.clone()));
    let diff = w.board.diff_summary("SHOP-3").await.unwrap();
    let mut paths: Vec<_> = diff.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["cart.ts", "coupon.ts"], "without SHOP-1's work");
    w.stop().await;
}

/// SHOP-20 merged into SHOP-18, and SHOP-21 waiting on SHOP-20 in the queue.
async fn shop20_in_shop18_and_shop21_waiting(w: &TestService) -> (Ticket, Ticket) {
    fillers_until(w, 18).await;
    let (shop18, _) = reviewed(w, "Checkout API", &[("api.ts", "api\n")]).await;
    w.create("SHOP", "filler").await;
    let (shop20, _) = reviewed(w, "Coupon codes", &[("coupon.ts", "coupon\n")]).await;
    let shop21 = w.create("SHOP", "Coupon page").await;
    w.board
        .add_dependency("SHOP-21", "SHOP-20", &me())
        .await
        .unwrap();
    w.force_status(&shop21, Status::Queued).await;
    w.review
        .merge_into("SHOP-20", "SHOP-18", &me())
        .await
        .unwrap();
    (shop18, shop20)
}

fn landed_line(
    w: &[otaq_core::board::tickets::HistoryEvent],
) -> &otaq_core::board::tickets::HistoryEvent {
    w.iter()
        .find(|e| e.kind == EventKind::Landed)
        .expect("a Landed line")
}

#[tokio::test]
async fn a_local_merge_of_the_host_lands_the_ticket_merged_into_it_and_its_dependent_starts() {
    let w = TestService::start().await;
    let project = w.add_project("shop-web").await;
    let repo = PathBuf::from(&project.one_repo().path);
    let (_, shop20) = shop20_in_shop18_and_shop21_waiting(&w).await;

    let outcome = w
        .review
        .local_merge("SHOP-18", "m", false, &me())
        .await
        .unwrap();
    let otaq_core::review::LocalMergeOutcome::Merged {
        ticket: host,
        started,
        ..
    } = outcome
    else {
        panic!("expected merged, got {outcome:?}");
    };
    assert_eq!(host.status, Status::Merged);

    // SHOP-20 is Done · Merged with SHOP-18's merge commit, its branch kept.
    let landed = w.board.ticket("SHOP-20").await.unwrap();
    assert_eq!(landed.status, Status::Merged);
    assert_eq!(landed.place, Place::Done);
    assert!(!landed.flags.done_without_merge);
    assert_eq!(landed.flags.merged_into, None);
    let row = w.board.store().ticket(&shop20.id).await.unwrap().unwrap();
    let row_repo = otaq_core::repos::tickets::one_of_ticket(w.board.store().pool(), &shop20.id)
        .await
        .unwrap()
        .unwrap();
    let host_row_repo = otaq_core::repos::tickets::one_of_ticket(w.board.store().pool(), &host.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.outcome.as_deref(), Some("merged"));
    assert!(host_row_repo.merge_commit_sha.is_some());
    assert_eq!(row_repo.merge_commit_sha, host_row_repo.merge_commit_sha);
    git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{}", branch(&shop20)),
        ],
    );
    let history = w.board.history("SHOP-20").await.unwrap();
    let line = landed_line(&history);
    assert_eq!(line.payload["with"], "SHOP-18");
    assert_eq!(
        line.payload["commit"].as_str(),
        host_row_repo.merge_commit_sha.as_deref()
    );
    // The link stays as the record.
    assert_eq!(w.board.merged_in("SHOP-18").await.unwrap().len(), 1);

    // SHOP-21, waiting on SHOP-20, starts through readiness as usual.
    assert_eq!(started, ["SHOP-21".parse().unwrap()]);
    w.stop().await;
}

#[tokio::test]
async fn mark_merged_on_the_hosts_pr_lands_the_ticket_merged_into_it() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    let (shop18, _) = shop20_in_shop18_and_shop21_waiting(&w).await;
    w.force_status(&shop18, Status::PrOpen).await;
    sqlx::query("UPDATE ticket_repos SET pr_number = 481 WHERE ticket_id = ?")
        .bind(&shop18.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();

    let marked = w.review.mark_merged("SHOP-18", &me()).await.unwrap();
    assert_eq!(marked.ticket.status, Status::Merged);
    assert_eq!(w.status("SHOP-20").await, Status::Merged);
    assert_eq!(marked.started, ["SHOP-21".parse().unwrap()]);
    let history = w.board.history("SHOP-20").await.unwrap();
    assert_eq!(landed_line(&history).payload["with"], "SHOP-18");
    w.stop().await;
}

/// A host that ends Done without a merge counts as merged: the ticket merged into it is Done · not merged with it.
#[tokio::test]
async fn a_host_done_without_a_merge_lands_the_ticket_merged_into_it_not_merged() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    let (shop18, shop20) = shop20_in_shop18_and_shop21_waiting(&w).await;
    let shop18 = w.board.ticket(&shop18.key.to_string()).await.unwrap();

    let done = w
        .board
        .record_done_without_merge(&shop18, None, &me())
        .await
        .unwrap();
    w.review.finish(&done).await.unwrap();

    let landed = w.board.ticket("SHOP-20").await.unwrap();
    assert_eq!(landed.status, Status::Merged);
    assert!(
        landed.flags.done_without_merge,
        "Done · not merged, as its host"
    );
    let row = w.board.store().ticket(&shop20.id).await.unwrap().unwrap();
    let row_repo = otaq_core::repos::tickets::one_of_ticket(w.board.store().pool(), &shop20.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.outcome.as_deref(), Some("done_without_merge"));
    assert_eq!(row_repo.merge_commit_sha, None);
    let history = w.board.history("SHOP-20").await.unwrap();
    assert_eq!(landed_line(&history).payload["not_merged"], true);
    // It counts as merged: SHOP-21 starts after its host's Done, as Done itself asks.
    let plan = w.scheduler.on_parent_merged("SHOP-18").await.unwrap();
    let started: Vec<String> = plan.start.iter().map(|t| t.key.to_string()).collect();
    assert_eq!(started, ["SHOP-21"]);
    w.stop().await;
}

/// SHOP-1 merged into SHOP-2, then SHOP-2 into SHOP-3: SHOP-3's Local merge lands both, and SHOP-4 waiting on SHOP-1
/// starts.
#[tokio::test]
async fn nested_merges_land_together() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    reviewed(&w, "Coupon codes", &[("coupon.ts", "c\n")]).await;
    reviewed(&w, "Checkout API", &[("api.ts", "a\n")]).await;
    reviewed(&w, "Checkout page", &[("page.ts", "p\n")]).await;
    let shop4 = w.create("SHOP", "Coupon page").await;
    w.board
        .add_dependency("SHOP-4", "SHOP-1", &me())
        .await
        .unwrap();
    w.force_status(&shop4, Status::Queued).await;
    w.review
        .merge_into("SHOP-1", "SHOP-2", &me())
        .await
        .unwrap();
    w.review
        .merge_into("SHOP-2", "SHOP-3", &me())
        .await
        .unwrap();
    assert_eq!(w.status("SHOP-2").await, Status::MergedInto);

    let outcome = w
        .review
        .local_merge("SHOP-3", "m", false, &me())
        .await
        .unwrap();
    let otaq_core::review::LocalMergeOutcome::Merged { started, .. } = outcome else {
        panic!("expected merged, got {outcome:?}");
    };
    assert_eq!(w.status("SHOP-2").await, Status::Merged);
    assert_eq!(w.status("SHOP-1").await, Status::Merged);
    let history = w.board.history("SHOP-1").await.unwrap();
    assert_eq!(landed_line(&history).payload["with"], "SHOP-2");
    assert_eq!(started, ["SHOP-4".parse().unwrap()]);
    w.stop().await;
}

/// A check of yours before Dev (a Spec review, before any code): a ticket waiting there is neither offered as a host
/// nor merged in. A ticket in the review before the Delivery, or with a PR open, is offered.
#[tokio::test]
async fn a_ticket_in_a_spec_review_before_dev_is_not_offered() {
    use otaq_core::board::merge_into::can_be_merged_in;
    use otaq_core::flow::{CheckBy, Stage, StageKind};
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    w.board
        .edit_flow_for_tests("SHOP", |file| {
            file.flow.stages.insert(
                0,
                Stage {
                    id: "spec-review".into(),
                    name: "Spec review".into(),
                    kind: StageKind::Check { by: CheckBy::You },
                    who: Default::default(),
                    skill: None,
                    options: Vec::new(),
                    rounds: None,
                    fail_to: None,
                    description: None,
                },
            );
        })
        .await;
    let flow = w.board.effective_flow("SHOP").await.unwrap();
    let (code, _) = reviewed(&w, "Checkout API", &[("api.ts", "api\n")]).await;
    let (spec, _) = reviewed(&w, "Sign-in check", &[("spec.md", "spec\n")]).await;
    w.force_stage(&spec, "spec-review", Status::WaitingForYou)
        .await;
    let spec = w.board.ticket("SHOP-2").await.unwrap();
    assert_eq!(spec.place, Place::stage_of("spec-review"));
    assert_eq!(code.place, Place::stage_of(REVIEW));

    // In Spec review: not offered, and nothing merges into it.
    let hosts = w.board.merge_into_hosts("SHOP-1").await.unwrap();
    assert!(hosts.is_empty(), "{hosts:?}");
    let refused = w
        .review
        .merge_into("SHOP-1", "SHOP-2", &me())
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("SHOP-2 can't take SHOP-1"),
        "{refused}"
    );
    // Nor is it merged in itself: its Approve menu doesn't show there.
    assert!(!can_be_merged_in(&spec, &flow));
    assert!(can_be_merged_in(&code, &flow));
    let refused = w
        .review
        .merge_into("SHOP-2", "SHOP-1", &me())
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("in the review before its Delivery"),
        "{refused}"
    );

    // In Code review, or with a PR open, it is.
    let (pr, _) = reviewed(&w, "Cart page", &[("cart.ts", "cart\n")]).await;
    w.force_status(&pr, Status::PrOpen).await;
    sqlx::query("UPDATE ticket_repos SET pr_number = 481 WHERE ticket_id = ?")
        .bind(&pr.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    let hosts = w.board.merge_into_hosts("SHOP-1").await.unwrap();
    let keys: Vec<String> = hosts.iter().map(|t| t.key.to_string()).collect();
    assert_eq!(keys, ["SHOP-3"]);
    w.force_stage(&spec, REVIEW, Status::WaitingForYou).await;
    let hosts = w.board.merge_into_hosts("SHOP-1").await.unwrap();
    let keys: Vec<String> = hosts.iter().map(|t| t.key.to_string()).collect();
    assert_eq!(keys, ["SHOP-2", "SHOP-3"]);
    w.stop().await;
}
