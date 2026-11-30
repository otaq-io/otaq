//! A ticket's review and approval heads, and what its checks judge, across several repos (tuq 122, 129, 130, 116):
//! a submit refuses uncommitted files in any repo and records the head of each; a check round judges every repo and
//! the review starts from what it judged in each; the user's approval holds in each repo, so a later check judges
//! every repo's changes since then (an unchanged repo is read at its base and judged in none); "changed since you
//! reviewed it" compares every repo and names those that changed.
//!
//! The project SHOP has the repos `backend` and `frontend` side by side (no home); `claude` is stood in for by `sh`.

use std::path::{Path, PathBuf};

use otaq_core::agent_tools::LaunchContext;
use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::agents::pause::PauseScope;
use otaq_core::board::Refusal;
use otaq_core::board::projects::AddProject;
use otaq_core::board::review::{ApproveCheck, changed_message_in};
use otaq_core::board::tickets::Ticket;
use otaq_core::domain::{Actor, Place, Status, ValidationTrigger};
use otaq_core::flow::{CheckBy, Delivers, DeliveryMode, FlowFile, Stage, StageKind, yaml};
use otaq_core::git::testing::{commit, git};
use otaq_core::prime::render_validate;
use otaq_core::repos::AddRepo;
use otaq_core::review::PassOutcome;
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::{TestService, said};
use otaq_core::session::SessionKind;

fn me() -> Actor {
    Actor::User("me".into())
}

const KEEPS_RUNNING: &str = "printf 'ARGS %s\\n' \"$*\"; exec sleep 30";

async fn world() -> TestService {
    TestService::start_with(|config| ServiceConfig {
        launch: Some(LaunchContext {
            bin_dir: "/nonexistent".into(),
            plugin_dir: "/nonexistent/plugin".into(),
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: ClaudeLaunch {
                program: vec!["sh".into(), "-c".into(), KEEPS_RUNNING.into(), "sh".into()],
                config_dir: None,
            },
        }),
        ..config
    })
    .await
}

/// The project SHOP with `backend` and `frontend`.
async fn shop(w: &TestService) {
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
}

/// A ticket started in both repos; its worktree in each, backend's first.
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

/// Each repo's row: (name, review head, approved head).
async fn heads(w: &TestService, t: &Ticket) -> Vec<(String, Option<String>, Option<String>)> {
    otaq_core::repos::tickets::of_ticket(w.board.store().pool(), &t.id)
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.name, r.review_head_sha, r.approved_sha))
        .collect()
}

fn head(wt: &Path) -> String {
    git(wt, &["rev-parse", "HEAD"])
}

fn human_check(id: &str, name: &str) -> Stage {
    Stage {
        id: id.into(),
        name: name.into(),
        kind: StageKind::Check { by: CheckBy::You },
        who: Default::default(),
        skill: None,
        options: Vec::new(),
        rounds: None,
        fail_to: None,
        description: None,
    }
}

/// Product spec → Spec review (by you) → Dev → Validate → QA (by you) → a click PR delivery.
fn spec_first() -> FlowFile {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/flows/every-kind.yaml");
    let mut file = yaml::read(&std::fs::read_to_string(path).unwrap()).unwrap();
    file.flow
        .stages
        .remove(file.flow.position("security").unwrap());
    file.flow
        .stages
        .insert(1, human_check("spec-review", "Spec review"));
    file.flow.delivery.mode = DeliveryMode::Click;
    file.flow.delivery.delivers = Delivers::Pr;
    file
}

async fn place_in(w: &TestService, t: &Ticket, stage: &str, status: Status) {
    sqlx::query("UPDATE tickets SET stage_id = ?, state = ?, state_since = ? WHERE id = ?")
        .bind(stage)
        .bind(status.as_str())
        .bind(otaq_core::store::now_ms())
        .bind(&t.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
}

/// tuq 129 with 116: the user approves both repos' spec at Spec review; the check after Dev judges, in each repo, only
/// what changed since, its paths from the room's root, with each repo's approval as context. A repo with nothing new
/// since the approval adds nothing to the diff.
#[tokio::test(flavor = "multi_thread")]
async fn a_check_judges_every_repos_changes_since_the_approval() {
    let w = world().await;
    shop(&w).await;
    w.board.use_flow_for_tests("SHOP", &spec_first()).await;
    w.pause
        .pause(&PauseScope::Project {
            project: "SHOP".into(),
        })
        .await
        .unwrap();
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "api-spec.md", "GET /avatar\n");
    commit(&front, "ui-spec.md", "<Avatar />\n");
    let (back_approved, front_approved) = (head(&back), head(&front));

    place_in(&w, &t, "spec-review", Status::WaitingForYou).await;
    match w
        .review
        .pass(&t.key.to_string(), &w.validation, &me())
        .await
        .unwrap()
    {
        PassOutcome::Moved { ticket } => {
            assert_eq!(ticket.place, Place::Waiting(Some("dev".into())))
        }
        other => panic!("expected a move, got {other:?}"),
    }
    // The approval holds in each repo, at its own head.
    let approved: Vec<(String, Option<String>)> = heads(&w, &t)
        .await
        .into_iter()
        .map(|(name, _, approved)| (name, approved))
        .collect();
    assert_eq!(
        approved,
        [
            ("backend".to_owned(), Some(back_approved.clone())),
            ("frontend".to_owned(), Some(front_approved.clone())),
        ]
    );

    // Dev changes backend only: frontend has nothing new since the approval.
    commit(&back, "avatar.rs", "fn avatar() {}\n");
    place_in(&w, &t, "validate", Status::Checking).await;
    let ctx = w.board.validate_prime(&t.key.to_string()).await.unwrap();
    assert!(ctx.diff.contains("b/backend/avatar.rs"), "{}", ctx.diff);
    for not in ["api-spec.md", "ui-spec.md", "frontend/"] {
        assert!(!ctx.diff.contains(not), "{not}\n{}", ctx.diff);
    }
    assert_eq!(ctx.approved, None, "one repo's approval is for one repo");
    let repos: Vec<(Option<String>, String, Vec<String>)> = ctx
        .approved_in
        .iter()
        .map(|a| (a.repo.clone(), a.sha.clone(), a.files.clone()))
        .collect();
    assert_eq!(
        repos,
        [
            (
                Some("backend".to_owned()),
                back_approved.clone(),
                vec!["A\tbackend/api-spec.md".to_owned()]
            ),
            (
                Some("frontend".to_owned()),
                front_approved.clone(),
                vec!["A\tfrontend/ui-spec.md".to_owned()]
            ),
        ]
    );

    // Then frontend too: the check judges both repos' changes since the approval, and nothing approved.
    commit(&front, "Header.tsx", "<Header />\n");
    let ctx = w.board.validate_prime(&t.key.to_string()).await.unwrap();
    for part in ["b/backend/avatar.rs", "b/frontend/Header.tsx"] {
        assert!(ctx.diff.contains(part), "{part}\n{}", ctx.diff);
    }
    for not in ["api-spec.md", "ui-spec.md"] {
        assert!(!ctx.diff.contains(not), "{not}\n{}", ctx.diff);
    }
    let text = render_validate(&ctx);
    for part in [
        "The user approved this ticket's work at Spec review (".to_owned(),
        format!(
            "): in backend up to `{}`, in frontend up to `{}`. Those changes are context, not in scope",
            &back_approved[..12],
            &front_approved[..12]
        ),
        "Judge only the diff below, the changes made since in every repo.\n\n- A backend/api-spec.md\n- A \
         frontend/ui-spec.md\n"
            .to_owned(),
        "`git -C backend diff ".to_owned(),
    ] {
        assert!(text.contains(&part), "{part}\n---\n{text}");
    }
    w.stop().await;
}

/// tuq 130: a repo the ticket never changed isn't in the check's diff, with no approval either; the changed one is
/// judged whole.
#[tokio::test(flavor = "multi_thread")]
async fn an_unchanged_repo_is_read_at_its_base_and_not_judged() {
    let w = world().await;
    shop(&w).await;
    let (t, _back, front) = started(&w, "Header").await;
    commit(&front, "Header.tsx", "<Header />\n");
    place_in(&w, &t, "validate", Status::Checking).await;
    let ctx = w.board.validate_prime(&t.key.to_string()).await.unwrap();
    assert!(ctx.diff.contains("b/frontend/Header.tsx"), "{}", ctx.diff);
    assert!(!ctx.diff.contains("backend/"), "{}", ctx.diff);
    assert!(ctx.approved_in.is_empty());
    assert!(!render_validate(&ctx).contains("## Approved earlier"));
    w.stop().await;
}

async fn submit_to_check(
    w: &TestService,
    t: &Ticket,
) -> Result<Ticket, otaq_core::board::BoardError> {
    w.force_status(t, Status::Working).await;
    w.validation
        .submit(
            &t.key.to_string(),
            said(&w.board, &t.key.to_string(), "Avatar everywhere.")
                .await
                .as_ref(),
            &Actor::Agent(t.key.clone()),
            ValidationTrigger::Agent,
        )
        .await
}

/// The round's record: its one-repo head and its head in each repo.
async fn round(w: &TestService, t: &Ticket) -> (Option<String>, Option<String>) {
    sqlx::query_as(
        "SELECT head_sha, heads_json FROM validations WHERE ticket_id = ? ORDER BY started_at DESC LIMIT 1",
    )
    .bind(&t.id)
    .fetch_one(w.board.store().pool())
    .await
    .unwrap()
}

/// tuq 122: uncommitted files in the second repo refuse the agent's submit, naming that repo; nothing moves and no
/// round opens. The user's Move to next stage is refused the same way.
#[tokio::test(flavor = "multi_thread")]
async fn uncommitted_files_in_the_second_repo_refuse_the_submit() {
    let w = world().await;
    shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "fn avatar() {}\n");
    std::fs::write(front.join("scratch.txt"), "x").unwrap();

    let err = submit_to_check(&w, &t).await.unwrap_err();
    assert_eq!(err.refusal(), Some(Refusal::Uncommitted));
    assert_eq!(
        err.to_string(),
        "1 file is not committed in frontend. Commit it, or discard it if it's a scratch file"
    );
    assert_eq!(w.status(&t.key.to_string()).await, Status::Working);
    let rounds: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM validations WHERE ticket_id = ?")
        .bind(&t.id)
        .fetch_one(w.board.store().pool())
        .await
        .unwrap();
    assert_eq!(rounds, 0);

    std::fs::write(back.join("notes.txt"), "y").unwrap();
    w.force_status(&t, Status::Idle).await;
    let err = w
        .validation
        .submit_by_user(&t.key.to_string(), "", &me())
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "2 files are not committed: 1 in backend, 1 in frontend. Commit them, or discard them if they're scratch \
         files"
    );
    w.stop().await;
}

/// tuq 129: the round records what it judged in each repo, a commit in the second repo during the check cancels it
/// (the code changed), and a Pass starts the review from each repo's judged head.
#[tokio::test(flavor = "multi_thread")]
async fn a_check_round_records_and_reviews_every_repo() {
    let w = world().await;
    shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "fn avatar() {}\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    let rows = otaq_core::repos::tickets::of_ticket(w.board.store().pool(), &t.id)
        .await
        .unwrap();
    let id = |name: &str| {
        rows.iter()
            .find(|r| r.name == name)
            .unwrap()
            .repo_id
            .clone()
    };

    submit_to_check(&w, &t).await.unwrap();
    let (one, every) = round(&w, &t).await;
    assert_eq!(one, None, "no one commit stands for two repos");
    let every: serde_json::Value = serde_json::from_str(&every.unwrap()).unwrap();
    assert_eq!(
        every,
        serde_json::json!({ id("backend"): head(&back), id("frontend"): head(&front) })
    );

    // The agent commits in frontend while it is checked: the check is cancelled, as with one repo.
    w.validation.agent_working(&t.id).await;
    commit(&front, "Header.tsx", "<Avatar size=\"s\" />\n");
    w.validation.agent_turn_ended(&t.id).await.unwrap();
    let after = w.board.ticket(&t.key.to_string()).await.unwrap();
    assert_eq!(after.status, Status::Working);

    // Submitted again, it passes: the review starts from what the round judged in each repo.
    submit_to_check(&w, &t).await.unwrap();
    let session = w
        .sessions
        .running_of(&t.id, SessionKind::Validator)
        .expect("a checker runs")
        .id;
    let after = w
        .validation
        .verdict(
            &t.key.to_string(),
            true,
            said(&w.board, &t.key.to_string(), "Both sides agree.")
                .await
                .as_ref(),
            &session,
        )
        .await
        .unwrap();
    assert_eq!(after.status, Status::WaitingForYou);
    let reviewed: Vec<(String, Option<String>)> = heads(&w, &t)
        .await
        .into_iter()
        .map(|(name, reviewed, _)| (name, reviewed))
        .collect();
    assert_eq!(
        reviewed,
        [
            ("backend".to_owned(), Some(head(&back))),
            ("frontend".to_owned(), Some(head(&front))),
        ]
    );
    w.stop().await;
}

/// tuq 122: "changed since you reviewed it" compares every repo with its own reviewed head and names the repos that
/// changed; a repo with nothing new since reads as unchanged.
#[tokio::test(flavor = "multi_thread")]
async fn changed_since_review_names_the_second_repo() {
    let w = world().await;
    shop(&w).await;
    w.board
        .edit_flow_for_tests("SHOP", otaq_core::flow::default::testing::without_validate)
        .await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "fn avatar() {}\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    w.force_status(&t, Status::Working).await;
    w.board
        .submit_for_review(
            &t.key.to_string(),
            said(&w.board, &t.key.to_string(), "Avatar everywhere.")
                .await
                .as_ref(),
            &Actor::Agent(t.key.clone()),
        )
        .await
        .unwrap();
    let reviewed: Vec<Option<String>> = heads(&w, &t)
        .await
        .into_iter()
        .map(|(_, reviewed, _)| reviewed)
        .collect();
    assert_eq!(reviewed, [Some(head(&back)), Some(head(&front))]);
    assert_eq!(
        w.board.approve_check(&t.key.to_string()).await.unwrap(),
        ApproveCheck::Unchanged
    );

    let front_reviewed = head(&front);
    commit(&front, "Header.tsx", "<Avatar size=\"s\" />\n");
    let check = w.board.approve_check(&t.key.to_string()).await.unwrap();
    let ApproveCheck::ChangedIn { repos } = &check else {
        panic!("expected a change, got {check:?}");
    };
    assert_eq!(repos.len(), 1, "backend has nothing new: {repos:?}");
    let changed = &repos[0];
    assert_eq!(changed.name, "frontend");
    assert_eq!(changed.reviewed, front_reviewed);
    assert_eq!(changed.head, head(&front));
    assert_eq!(changed.new_commits.len(), 1);
    assert_eq!(changed.files.len(), 1);
    assert_eq!(changed.files[0].path, "Header.tsx");
    assert_eq!(
        changed_message_in("SHOP-1", repos),
        "SHOP-1 changed since you reviewed it \u{b7} 1 new commit in frontend"
    );

    commit(&back, "avatar.rs", "fn avatar() -> Url {}\n");
    let ApproveCheck::ChangedIn { repos } =
        w.board.approve_check(&t.key.to_string()).await.unwrap()
    else {
        panic!("expected a change");
    };
    assert_eq!(
        changed_message_in("SHOP-1", &repos),
        "SHOP-1 changed since you reviewed it \u{b7} 2 new commits in backend and frontend"
    );
    w.stop().await;
}

/// REV-06 with tuq 129: a stopped Delivery moved back to where it is offered reviews from what the last check judged,
/// in every repo, not the first repo only.
#[tokio::test(flavor = "multi_thread")]
async fn back_to_the_delivery_reviews_from_each_repos_checked_head() {
    let w = world().await;
    shop(&w).await;
    let (t, back, front) = started(&w, "Avatar").await;
    commit(&back, "avatar.rs", "fn avatar() {}\n");
    commit(&front, "Header.tsx", "<Avatar />\n");
    let checked = [Some(head(&back)), Some(head(&front))];
    submit_to_check(&w, &t).await.unwrap();
    let session = w
        .sessions
        .running_of(&t.id, SessionKind::Validator)
        .expect("a checker runs")
        .id;
    w.validation
        .verdict(
            &t.key.to_string(),
            true,
            said(&w.board, &t.key.to_string(), "Both sides agree.")
                .await
                .as_ref(),
            &session,
        )
        .await
        .unwrap();
    // The review heads wander off (as after a Delivery that moved the branches), then the Delivery stops.
    sqlx::query("UPDATE ticket_repos SET review_head_sha = NULL WHERE ticket_id = ?")
        .bind(&t.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    w.force_status(&t, Status::DeliveryStopped).await;

    w.validation
        .user_action(
            &t.key.to_string(),
            otaq_core::domain::ValidationAction::MoveToReview,
            "",
            &me(),
        )
        .await
        .unwrap();
    let reviewed: Vec<Option<String>> = heads(&w, &t)
        .await
        .into_iter()
        .map(|(_, reviewed, _)| reviewed)
        .collect();
    assert_eq!(reviewed, checked);
    w.stop().await;
}
