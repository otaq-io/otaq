//! Optional limits (SCH-03; d0016, d0042; T-0080): counting rules, max_concurrency, back-pressure, and that a
//! limit only holds back starts.

use crate::common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::{Fixture, me};
use otaq_core::board::moves::DropTarget;
use otaq_core::board::settings::{AgentLimits, GlobalSettings};
use otaq_core::board::tickets::{Base, NewTicketInput, Ticket};
use otaq_core::board::wait::WaitKind;
use otaq_core::domain::{Actor, Flags, Priority, Status, TicketKey};
use otaq_core::scheduler::{
    Busy, Gate, HOLDS_A_SLOT, Scheduler, StartTickets, ToStart, plan, plan_holding, running_count,
    slot_holders,
};
use otaq_core::service::EventBus;

fn t(key: &str, status: Status, queued_at: i64) -> Ticket {
    Ticket {
        id: key.into(),
        key: key.parse::<TicketKey>().unwrap(),
        title: key.into(),
        body: String::new(),
        plan: String::new(),
        plan_by: None,
        plan_at: None,
        priority: Default::default(),
        place: otaq_core::domain::Place::of(status, None, None),
        status,
        repos: vec![otaq_core::board::tickets::TicketRepoInfo {
            base: Base::Branch("main".into()),
            ..Default::default()
        }],
        base_locked: false,
        depends_on: Vec::new(),
        flags: Flags::default(),
        created_by: Actor::User("me".into()),
        updated_by: None,
        started_at: None,
        created_at: 0,
        updated_at: 0,
        status_since: None,
        queued_at: Some(queued_at),
        ready_since: None,
        wait_kind: Default::default(),
        validation_round: 0,
        auto_merge_conflicts: 0,
        auto_merge_stop: None,
        work: None,
        start_problem: None,
        interrupted_from: None,
        signal: None,
        question: None,
        pushed_differs: None,
    }
}

fn on(max: u32, back_pressure: u32, needs_you: usize) -> Gate {
    Gate {
        limits: AgentLimits {
            enabled: true,
            max_concurrency: max,
            back_pressure,
        },
        needs_you,
    }
}

fn started(tickets: &[Ticket], gate: &Gate) -> Vec<String> {
    plan(tickets, &HashSet::new(), gate)
        .start
        .iter()
        .map(|s| s.key.to_string())
        .collect()
}

#[test]
fn needs_you_and_background_count_review_and_parked_do_not() {
    let tickets = [
        t("SHOP-1", Status::Working, 0),
        t("SHOP-2", Status::WorkingInBackground, 0),
        t("SHOP-3", Status::AsksYou, 0),
        t("SHOP-4", Status::NeedsYou, 0),
        t("SHOP-5", Status::Idle, 0),
        t("SHOP-6", Status::WaitingForYou, 0),
        t("SHOP-7", Status::Parked, 0),
        t("SHOP-8", Status::PrOpen, 0),
        t("SHOP-9", Status::Interrupted, 0),
        t("SHOP-10", Status::Queued, 0),
        t("SHOP-11", Status::WaitingForSlot, 0),
        t("BILL-1", Status::Working, 0),
    ];
    assert_eq!(running_count(&tickets, &HashSet::new()), 6);
    // A ticket whose start runs holds a slot too.
    assert_eq!(
        running_count(&tickets, &HashSet::from(["SHOP-10".to_owned()])),
        7
    );
    assert!(HOLDS_A_SLOT.contains(&Status::WorkingInBackground));
    assert!(!HOLDS_A_SLOT.contains(&Status::WaitingForYou));
}

/// Decision 114: the tickets listed as holding a slot are exactly those the limit counts, a check that gave no
/// result or failed included.
#[test]
fn slot_holders_are_what_the_limit_counts() {
    let tickets = [
        t("SHOP-1", Status::Working, 0),
        t("SHOP-2", Status::WorkingInBackground, 0),
        t("SHOP-3", Status::AsksYou, 0),
        t("SHOP-4", Status::NeedsYou, 0),
        t("SHOP-5", Status::Idle, 0),
        t("SHOP-6", Status::WaitingForYou, 0),
        t("SHOP-7", Status::Parked, 0),
        t("SHOP-8", Status::PrOpen, 0),
        t("SHOP-9", Status::Interrupted, 0),
        t("SHOP-10", Status::Queued, 0),
        t("SHOP-11", Status::WaitingForSlot, 0),
        t("SHOP-12", Status::CheckNoResult, 0),
        t("SHOP-13", Status::CheckFailed, 0),
        t("BILL-1", Status::Working, 0),
    ];
    let busy = HashSet::from(["SHOP-10".to_owned()]);
    let holders: Vec<String> = slot_holders(&tickets, &busy)
        .map(|t| t.key.to_string())
        .collect();
    assert_eq!(
        holders,
        [
            "SHOP-1", "SHOP-2", "SHOP-3", "SHOP-4", "SHOP-5", "SHOP-10", "SHOP-12", "SHOP-13",
            "BILL-1"
        ]
    );
    assert_eq!(holders.len(), running_count(&tickets, &busy));
    assert_eq!(running_count(&tickets, &HashSet::new()), 8);
}

#[test]
fn with_limits_on_at_most_max_minus_running_start_oldest_first() {
    let tickets = [
        t("SHOP-1", Status::Working, 0),
        t("SHOP-2", Status::Idle, 0),
        t("SHOP-3", Status::WorkingInBackground, 0),
        t("SHOP-4", Status::Queued, 40),
        t("SHOP-5", Status::Queued, 10),
        t("SHOP-6", Status::Queued, 30),
        t("BILL-1", Status::Queued, 20),
    ];
    let gate = on(5, 3, 0);
    let pass = plan(&tickets, &HashSet::new(), &gate);
    let keys: Vec<String> = pass.start.iter().map(|s| s.key.to_string()).collect();
    assert_eq!(keys, ["SHOP-5", "BILL-1"], "5 − 3 running = 2 slots");
    let waiting: Vec<(String, Status)> = pass
        .changes
        .iter()
        .map(|c| (c.key.to_string(), c.to))
        .collect();
    assert_eq!(
        waiting,
        [
            ("SHOP-6".into(), Status::WaitingForSlot),
            ("SHOP-4".into(), Status::WaitingForSlot),
        ]
    );
    // Limits off (the default): every ready ticket starts.
    assert_eq!(started(&tickets, &Gate::default()).len(), 4);
}

#[test]
fn a_waiting_ticket_starts_when_a_slot_frees_up() {
    let mut tickets = vec![
        t("SHOP-1", Status::Working, 0),
        t("SHOP-2", Status::WaitingForSlot, 10),
        t("SHOP-3", Status::WaitingForSlot, 5),
    ];
    assert!(started(&tickets, &on(1, 3, 0)).is_empty());
    tickets[0].status = Status::WaitingForYou;
    assert_eq!(started(&tickets, &on(1, 3, 0)), ["SHOP-3"]);
}

#[test]
fn back_pressure_stops_new_starts_until_items_clear() {
    let tickets = [
        t("SHOP-1", Status::Queued, 1),
        t("SHOP-2", Status::Queued, 2),
    ];
    let pass = plan(&tickets, &HashSet::new(), &on(5, 3, 3));
    assert!(pass.start.is_empty());
    assert!(pass.changes.iter().all(|c| c.to == Status::WaitingForSlot));
    assert_eq!(started(&tickets, &on(5, 3, 2)), ["SHOP-1", "SHOP-2"]);
}

#[test]
fn nothing_running_is_touched_by_a_limit() {
    let tickets: Vec<Ticket> = HOLDS_A_SLOT
        .iter()
        .chain([Status::WaitingForYou, Status::Interrupted].iter())
        .enumerate()
        .map(|(i, s)| t(&format!("SHOP-{}", i + 1), *s, 0))
        .collect();
    // Far over the limit, and back-pressure reached: no change to any of them.
    let pass = plan(&tickets, &HashSet::new(), &on(1, 1, 9));
    assert!(pass.changes.is_empty() && pass.start.is_empty());
}

/// A queued ticket that came from one of your checks ([`WaitKind::AfterCheck`]).
fn after_check(key: &str, queued_at: i64) -> Ticket {
    Ticket {
        wait_kind: WaitKind::AfterCheck,
        ..t(key, Status::Queued, queued_at)
    }
}

/// A pinned Urgent ticket waiting to begin.
fn pinned_urgent(key: &str, queued_at: i64) -> Ticket {
    let mut ticket = t(key, Status::Queued, queued_at);
    ticket.priority = Priority::Urgent;
    ticket.flags.pinned_at = Some(1);
    ticket
}

/// Decision 120: after your check a ticket goes ahead of every ticket waiting to begin, a pinned Urgent one that
/// waited longer too.
#[test]
fn after_your_check_a_ticket_goes_ahead_of_a_pinned_urgent_one_waiting_to_begin() {
    let tickets = [
        t("SHOP-1", Status::Working, 0),
        pinned_urgent("SHOP-2", 1),
        after_check("SHOP-3", 50),
    ];
    let pass = plan(&tickets, &HashSet::new(), &on(2, 3, 0));
    let keys: Vec<String> = pass.start.iter().map(|s| s.key.to_string()).collect();
    assert_eq!(keys, ["SHOP-3"]);
    let waiting: Vec<(String, Status)> = pass
        .changes
        .iter()
        .map(|c| (c.key.to_string(), c.to))
        .collect();
    assert_eq!(waiting, [("SHOP-2".into(), Status::WaitingForSlot)]);
}

/// Decision 120: it is still a start: with no free slot, or with back-pressure reached, it waits for a slot.
#[test]
fn after_your_check_a_ticket_still_waits_for_a_free_slot_and_for_back_pressure() {
    let full = [t("SHOP-1", Status::Working, 0), after_check("SHOP-2", 5)];
    let pass = plan(&full, &HashSet::new(), &on(1, 3, 0));
    assert!(pass.start.is_empty());
    assert_eq!(pass.changes.len(), 1);
    assert_eq!(
        (pass.changes[0].key.to_string(), pass.changes[0].to),
        ("SHOP-2".into(), Status::WaitingForSlot)
    );

    let free = [after_check("SHOP-2", 5)];
    let pass = plan(&free, &HashSet::new(), &on(5, 3, 3));
    assert!(pass.start.is_empty(), "back-pressure reached");
    assert_eq!(pass.changes[0].to, Status::WaitingForSlot);
    assert_eq!(started(&free, &on(5, 3, 2)), ["SHOP-2"]);
}

/// Decision 120: among tickets from your checks the usual order holds: pinned → priority → ready the longest; the
/// tickets waiting to begin follow, in their own usual order.
#[test]
fn tickets_after_your_check_keep_pin_then_priority_then_age_among_themselves() {
    let mut urgent = after_check("SHOP-3", 40);
    urgent.priority = Priority::Urgent;
    let mut pinned = after_check("SHOP-4", 50);
    pinned.flags.pinned_at = Some(1);
    let tickets = [
        after_check("SHOP-2", 10),
        urgent,
        pinned,
        after_check("SHOP-5", 5),
        pinned_urgent("SHOP-6", 0),
        t("SHOP-7", Status::Queued, 0),
    ];
    assert_eq!(
        started(&tickets, &Gate::default()),
        ["SHOP-4", "SHOP-3", "SHOP-5", "SHOP-2", "SHOP-6", "SHOP-7"]
    );
}

/// Decision 120: a Send back from Review while every slot is taken waits for a slot ("Waiting for a slot"), and is
/// first in line, ahead of a pinned Urgent ticket that waited to begin before it.
#[tokio::test(flavor = "multi_thread")]
async fn a_send_back_from_review_while_full_waits_first_in_line() {
    use otaq_core::service::testing::TestService;

    let w = TestService::start().await;
    w.add_project("shop-web").await;
    w.board
        .set_global_settings(&GlobalSettings {
            agent_limits: AgentLimits {
                enabled: true,
                max_concurrency: 1,
                back_pressure: 3,
            },
            ..GlobalSettings::default()
        })
        .await
        .unwrap();
    let busy = w.create("SHOP", "running").await; // SHOP-1
    w.force_status(&busy, Status::Working).await;
    let reviewed = w.create("SHOP", "Search results paging").await; // SHOP-2
    w.start_worktree(&reviewed).await;
    w.force_status(&reviewed, Status::WaitingForYou).await;
    w.record_ended_agent(&reviewed, "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b")
        .await;
    for title in ["waits to begin", "pinned, urgent"] {
        let t = w
            .board
            .create_ticket(
                &NewTicketInput {
                    project: "SHOP".into(),
                    title: title.into(),
                    priority: title.starts_with("pinned").then_some(Priority::Urgent),
                    ..Default::default()
                },
                &me(),
            )
            .await
            .unwrap();
        if title.starts_with("pinned") {
            w.board.pin(&t.key.to_string(), &me()).await.unwrap();
        }
        w.board
            .move_ticket(&t.key.to_string(), DropTarget::ReadyForDev, false, &me())
            .await
            .unwrap();
        w.scheduler.pass().await.unwrap();
        assert_eq!(w.status(&t.key.to_string()).await, Status::WaitingForSlot);
    } // SHOP-3, SHOP-4

    w.review
        .fail(
            "SHOP-2",
            "The pager skips page 2.",
            Vec::new(),
            false,
            &me(),
        )
        .await
        .unwrap();
    w.scheduler.pass().await.unwrap();
    assert_eq!(w.status("SHOP-2").await, Status::WaitingForSlot);
    let sent_back = w.board.ticket("SHOP-2").await.unwrap();
    assert_eq!(sent_back.wait_kind, WaitKind::AfterCheck);
    for (key, place) in [
        ("SHOP-2", Some(1)),
        ("SHOP-4", Some(2)),
        ("SHOP-3", Some(3)),
    ] {
        assert_eq!(
            w.board.ticket(key).await.unwrap().flags.in_line,
            place,
            "{key}"
        );
    }
    assert_eq!(w.status("SHOP-1").await, Status::Working);
    w.stop().await;
}

/// A ticket waiting between two Agent stages ([`WaitKind::Kept`]).
fn kept(key: &str, status: Status, queued_at: i64) -> Ticket {
    Ticket {
        wait_kind: WaitKind::Kept,
        ..t(key, status, queued_at)
    }
}

/// Tuq decision 119: a kept ticket holds its slot while it waits, so with Max 1 it starts and an older ticket waiting
/// to begin waits for a slot; it would have gone first by age alone.
#[test]
fn a_kept_ticket_holds_its_slot_and_starts_ahead_of_an_older_one() {
    let tickets = [
        t("SHOP-1", Status::WaitingForSlot, 0),
        kept("SHOP-2", Status::Queued, 50),
    ];
    assert_eq!(running_count(&tickets, &HashSet::new()), 1);
    let holders: Vec<String> = slot_holders(&tickets, &HashSet::new())
        .map(|t| t.key.to_string())
        .collect();
    assert_eq!(holders, ["SHOP-2"]);
    let pass = plan(&tickets, &HashSet::new(), &on(1, 3, 0));
    let keys: Vec<String> = pass.start.iter().map(|s| s.key.to_string()).collect();
    assert_eq!(keys, ["SHOP-2"]);
    assert!(pass.changes.is_empty(), "SHOP-1 stays waiting for a slot");
    // A kept ticket marked Waiting for a slot (before 119) holds and starts the same.
    let tickets = [
        t("SHOP-1", Status::Queued, 0),
        kept("SHOP-2", Status::WaitingForSlot, 50),
    ];
    assert_eq!(started(&tickets, &on(1, 3, 0)), ["SHOP-2"]);
    // A kept ticket's slot is the only one it takes: with Max 2 the older ticket starts beside it.
    assert_eq!(started(&tickets, &on(2, 3, 0)), ["SHOP-2", "SHOP-1"]);
}

/// Tuq decision 119: a hand-over is not a start, so neither back-pressure nor a Max lowered below the count holds a
/// kept ticket back; the tickets waiting to begin still wait.
#[test]
fn a_kept_ticket_starts_with_back_pressure_reached_or_max_lowered() {
    let tickets = [
        t("SHOP-1", Status::Working, 0),
        t("SHOP-2", Status::Working, 0),
        kept("SHOP-3", Status::Queued, 30),
        t("SHOP-4", Status::Queued, 10),
    ];
    // Back-pressure reached (5 needs-you items, 3 allowed), with slots to spare.
    let pass = plan(&tickets, &HashSet::new(), &on(5, 3, 5));
    let keys: Vec<String> = pass.start.iter().map(|s| s.key.to_string()).collect();
    assert_eq!(keys, ["SHOP-3"]);
    let waiting: Vec<(String, Status)> = pass
        .changes
        .iter()
        .map(|c| (c.key.to_string(), c.to))
        .collect();
    assert_eq!(waiting, [("SHOP-4".into(), Status::WaitingForSlot)]);
    // Max lowered to 1 with 3 holding a slot: the count goes over Max by the kept ticket only.
    assert_eq!(running_count(&tickets, &HashSet::new()), 3);
    assert_eq!(started(&tickets, &on(1, 3, 0)), ["SHOP-3"]);
}

/// Architecture decision 3: a paused project's kept ticket doesn't start, yet keeps holding its slot, so another
/// project's ticket waits for a slot.
#[test]
fn a_kept_ticket_in_a_paused_project_is_held_and_counted() {
    let tickets = [
        kept("SHOP-1", Status::Queued, 10),
        t("BILL-1", Status::Queued, 0),
    ];
    let paused = HashSet::from(["SHOP".to_owned()]);
    let pass = plan_holding(
        &tickets,
        &HashSet::new(),
        &on(1, 3, 0),
        &HashMap::new(),
        &paused,
    );
    assert!(pass.start.is_empty());
    let waiting: Vec<(String, Status)> = pass
        .changes
        .iter()
        .map(|c| (c.key.to_string(), c.to))
        .collect();
    assert_eq!(waiting, [("BILL-1".into(), Status::WaitingForSlot)]);
    // With a second slot, BILL-1 starts: SHOP-1 holds only its own.
    let pass = plan_holding(
        &tickets,
        &HashSet::new(),
        &on(2, 3, 0),
        &HashMap::new(),
        &paused,
    );
    let keys: Vec<String> = pass.start.iter().map(|s| s.key.to_string()).collect();
    assert_eq!(keys, ["BILL-1"]);
}

#[test]
fn flagged_zero_values_act_as_one() {
    let tickets = [t("SHOP-1", Status::Queued, 1)];
    assert_eq!(started(&tickets, &on(0, 0, 0)), ["SHOP-1"]);
    assert!(started(&tickets, &on(0, 0, 1)).is_empty());
}

#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);

impl StartTickets for Recorder {
    fn spawn_start(&self, ticket: &ToStart) {
        self.0.lock().unwrap().push(ticket.key.to_string());
    }

    fn starting(&self) -> HashSet<String> {
        HashSet::new()
    }
}

/// Starts that are running, as the start sequence reports them.
struct Starting(HashSet<String>);

impl StartTickets for Starting {
    fn spawn_start(&self, _: &ToStart) {}

    fn starting(&self) -> HashSet<String> {
        self.0.clone()
    }
}

/// A session of `kind` on the ticket, live or ended.
async fn session(f: &Fixture, ticket: &Ticket, kind: &str, live: bool) {
    let project = f.board.project("SHOP").await.unwrap();
    sqlx::query(
        "INSERT INTO sessions (id, project_id, ticket_id, kind, tool, state, started_at, ended_at)
         VALUES (?, ?, ?, ?, 'claude', ?, 1, ?)",
    )
    .bind(otaq_core::store::new_id())
    .bind(&project.id)
    .bind(&ticket.id)
    .bind(kind)
    .bind(if live { "running" } else { "ended" })
    .bind(if live { None } else { Some(2_i64) })
    .execute(f.board.store().pool())
    .await
    .unwrap();
}

async fn queued(f: &Fixture, title: &str) -> Ticket {
    let t = f
        .create_with(NewTicketInput {
            title: title.into(),
            ..common::shop_input()
        })
        .await;
    f.board
        .move_ticket(&t.key.to_string(), DropTarget::ReadyForDev, false, &me())
        .await
        .unwrap()
}

async fn set(f: &Fixture, key: &str, status: Status) {
    let t = f.ticket(key).await;
    sqlx::query("UPDATE tickets SET stage_id = ?, state = ? WHERE id = ?")
        .bind(otaq_core::flow::engine::default_stage(status, None))
        .bind(status.as_str())
        .bind(&t.id)
        .execute(f.board.store().pool())
        .await
        .unwrap();
}

async fn limits(f: &Fixture, limits: AgentLimits) {
    f.board
        .set_global_settings(&GlobalSettings {
            agent_limits: limits,
            ..GlobalSettings::default()
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn the_scheduler_reads_the_settings_and_counts_needs_you_across_projects() {
    let f = Fixture::shop().await;
    f.add_project("billing-api").await;
    let recorder = Arc::new(Recorder::default());
    let scheduler = Scheduler::new(
        f.board.clone(),
        recorder.clone(),
        EventBus::new(16),
        Duration::from_secs(3600),
    );
    // Defaults: off / 5 / 3.
    assert_eq!(
        f.board.global_settings().await.unwrap().agent_limits,
        AgentLimits {
            enabled: false,
            max_concurrency: 5,
            back_pressure: 3
        }
    );
    queued(&f, "a").await;
    queued(&f, "b").await;
    limits(
        &f,
        AgentLimits {
            enabled: true,
            max_concurrency: 1,
            back_pressure: 3,
        },
    )
    .await;
    scheduler.pass().await.unwrap();
    assert_eq!(*recorder.0.lock().unwrap(), ["SHOP-1"]);
    assert_eq!(f.ticket("SHOP-2").await.status, Status::WaitingForSlot);
    // Started, it waits to begin the first stage (its card at the top of Dev): nothing began for it yet.
    assert!(f.ticket("SHOP-2").await.place.waits_to_begin());
    set(&f, "SHOP-1", Status::Working).await;

    // Back-pressure: one item waits in billing-api; with the threshold at 1, nothing new starts.
    let bill = f
        .create_with(NewTicketInput {
            project: "BILL".into(),
            title: "VAT rounding fix".into(),
            ..Default::default()
        })
        .await;
    set(&f, &bill.key.to_string(), Status::WaitingForYou).await;
    limits(
        &f,
        AgentLimits {
            enabled: true,
            max_concurrency: 5,
            back_pressure: 1,
        },
    )
    .await;
    scheduler.pass().await.unwrap();
    assert_eq!(recorder.0.lock().unwrap().len(), 1);
    assert_eq!(
        f.ticket("SHOP-1").await.status,
        Status::Working,
        "never stopped"
    );
    let status = scheduler.status().await.unwrap();
    assert_eq!(
        (
            status.holding,
            status.waiting_for_slot,
            status.needs_you,
            status.starts_paused
        ),
        (1, 1, 1, true)
    );

    // The item is cleared: starts resume.
    set(&f, &bill.key.to_string(), Status::Merged).await;
    scheduler.pass().await.unwrap();
    assert_eq!(*recorder.0.lock().unwrap(), ["SHOP-1", "SHOP-2"]);

    // Limits off again: nothing waits for a slot.
    limits(&f, AgentLimits::default()).await;
    queued(&f, "c").await;
    scheduler.pass().await.unwrap();
    assert_eq!(recorder.0.lock().unwrap().last().unwrap(), "SHOP-3");
}

/// F-B-2 and decision 114: the status names every ticket holding a slot, also those Running doesn't list as working:
/// a check that gave no result with its Developer session live, a limit wait with no session, an agent idle whose
/// session is gone, and a start in progress. The count stays what it was.
#[tokio::test]
async fn the_status_names_every_slot_holder() {
    let f = Fixture::shop().await;
    let no_result = queued(&f, "no result").await;
    let limit_wait = queued(&f, "limit wait").await;
    let gone = queued(&f, "session gone").await;
    let starting = queued(&f, "starting").await;
    let working = queued(&f, "working").await;
    let _waiting = queued(&f, "waiting").await;
    set(&f, "SHOP-1", Status::CheckNoResult).await;
    session(&f, &no_result, "agent", true).await;
    session(&f, &no_result, "validator", false).await;
    set(&f, "SHOP-2", Status::WaitingForLimitReset).await;
    set(&f, "SHOP-3", Status::Idle).await;
    session(&f, &gone, "agent", false).await;
    set(&f, "SHOP-5", Status::Working).await;
    session(&f, &working, "agent", true).await;
    limits(
        &f,
        AgentLimits {
            enabled: true,
            max_concurrency: 1,
            back_pressure: 50,
        },
    )
    .await;
    let scheduler = Scheduler::new(
        f.board.clone(),
        Arc::new(Starting(HashSet::from([starting.id.clone()]))),
        EventBus::new(16),
        Duration::from_secs(3600),
    );
    let status = scheduler.status().await.unwrap();
    let holders: Vec<(String, Status, Option<Busy>)> = status
        .holders
        .iter()
        .map(|h| (h.key.to_string(), h.status, h.busy))
        .collect();
    assert_eq!(
        holders,
        [
            ("SHOP-1".to_owned(), Status::CheckNoResult, None),
            ("SHOP-2".to_owned(), Status::WaitingForLimitReset, None),
            ("SHOP-3".to_owned(), Status::Idle, None),
            ("SHOP-4".to_owned(), Status::Queued, Some(Busy::Starting)),
            ("SHOP-5".to_owned(), Status::Working, None),
        ]
    );
    assert_eq!(status.holding, 5, "the count is unchanged: one per holder");
    assert_eq!(status.holders[0].title, "no result");
    // Running lists only SHOP-5: the others are what the popover adds under it.
    let at_work: Vec<String> =
        otaq_core::usage::activity::working(f.board.store(), f.board.session_prompts())
            .await
            .unwrap()
            .into_iter()
            .map(|w| w.key)
            .collect();
    assert_eq!(at_work, ["SHOP-5"]);
    let _ = (limit_wait, working);
    // The wire: an older service's status, without holders, still reads.
    let old = serde_json::json!({
        "limits": status.limits,
        "holding": 1,
        "waiting_for_slot": 0,
        "needs_you": 0,
        "starts_paused": false,
    });
    let read: otaq_core::scheduler::SchedulerStatus = serde_json::from_value(old).unwrap();
    assert!(read.holders.is_empty());
}

/// Tuq decision 119: a ticket waiting between two Agent stages keeps its slot, and the status lists it as handing
/// over to the stage it waits before; once its start runs it is starting, as any start.
#[tokio::test]
async fn a_kept_ticket_is_listed_as_handing_over_to_its_next_stage() {
    let f = Fixture::shop().await;
    let kept = queued(&f, "kept").await;
    let kept_starting = queued(&f, "kept starting").await;
    let _begin = queued(&f, "begin").await;
    for t in [&kept, &kept_starting] {
        sqlx::query("UPDATE tickets SET stage_id = ?, wait_kind = 'kept' WHERE id = ?")
            .bind(otaq_core::flow::default::DEV)
            .bind(&t.id)
            .execute(f.board.store().pool())
            .await
            .unwrap();
    }
    limits(
        &f,
        AgentLimits {
            enabled: true,
            max_concurrency: 1,
            back_pressure: 50,
        },
    )
    .await;
    let scheduler = Scheduler::new(
        f.board.clone(),
        Arc::new(Starting(HashSet::from([kept_starting.id.clone()]))),
        EventBus::new(16),
        Duration::from_secs(3600),
    );
    let status = scheduler.status().await.unwrap();
    let holders: Vec<(String, Status, Option<Busy>, Option<String>)> = status
        .holders
        .iter()
        .map(|h| (h.key.to_string(), h.status, h.busy, h.next_stage.clone()))
        .collect();
    assert_eq!(
        holders,
        [
            (
                "SHOP-1".to_owned(),
                Status::Queued,
                Some(Busy::HandingOver),
                Some("Dev".to_owned())
            ),
            (
                "SHOP-2".to_owned(),
                Status::Queued,
                Some(Busy::Starting),
                None
            ),
        ],
        "the ticket waiting to begin holds no slot"
    );
    assert_eq!(status.holding, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_settings_change_over_the_socket_reaches_the_scheduler_at_once() {
    use otaq_core::client::{Client, ClientConfig};
    use otaq_core::protocol::{Reply, Request};
    use otaq_core::service::testing::TestService;

    let w = TestService::start().await;
    w.add_project("shop-web").await;
    let client = Client::connect(ClientConfig::new(&w.data)).await.unwrap();
    let mut settings = GlobalSettings {
        agent_limits: AgentLimits {
            enabled: true,
            max_concurrency: 1,
            back_pressure: 3,
        },
        ..GlobalSettings::default()
    };
    client
        .request(Request::SettingsSet(settings.clone()))
        .await
        .unwrap();
    let running = w.create("SHOP", "running").await;
    w.force_status(&running, Status::Working).await;
    let queued = w
        .board
        .create_ticket(
            &NewTicketInput {
                project: "SHOP".into(),
                title: "waits".into(),
                ..Default::default()
            },
            &me(),
        )
        .await
        .unwrap();
    client
        .request(Request::TicketMove(otaq_core::protocol::MoveParams {
            key: queued.key.to_string(),
            target: DropTarget::ReadyForDev,
            confirmed: false,
        }))
        .await
        .unwrap();
    wait_for(&w, &queued.key.to_string(), Status::WaitingForSlot).await;
    let Reply::SchedulerStatus(status) = client.request(Request::SchedulerStatus).await.unwrap()
    else {
        panic!()
    };
    assert_eq!((status.holding, status.waiting_for_slot), (1, 1));

    // Two agents allowed now: it starts (and, with no claude in tests, stops at the launch step). The running
    // ticket is untouched.
    settings.agent_limits.max_concurrency = 2;
    client
        .request(Request::SettingsSet(settings))
        .await
        .unwrap();
    wait_for(&w, &queued.key.to_string(), Status::StartInterrupted).await;
    assert_eq!(w.status(&running.key.to_string()).await, Status::Working);
    drop(client);
    w.stop().await;
}

async fn wait_for(w: &otaq_core::service::testing::TestService, key: &str, status: Status) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while w.status(key).await != status {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{key} never reached {status}"));
}

/// "2nd in line" counts the queue the agent limit takes from, which is every project's: a ticket waiting in
/// billing-api behind one waiting in shop-web is 2nd, and shop-web's next one 3rd.
#[tokio::test]
async fn the_place_in_line_counts_every_projects_waiting_tickets() {
    let f = Fixture::shop().await;
    f.add_project("billing-api").await;
    let recorder = Arc::new(Recorder::default());
    let scheduler = Scheduler::new(
        f.board.clone(),
        recorder.clone(),
        EventBus::new(16),
        Duration::from_secs(3600),
    );
    limits(
        &f,
        AgentLimits {
            enabled: true,
            max_concurrency: 1,
            back_pressure: 3,
        },
    )
    .await;
    queued(&f, "a").await;
    scheduler.pass().await.unwrap();
    set(&f, "SHOP-1", Status::Working).await;
    queued(&f, "b").await;
    scheduler.pass().await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    let bill = f
        .create_with(NewTicketInput {
            project: "BILL".into(),
            title: "VAT rounding fix".into(),
            ..Default::default()
        })
        .await;
    f.board
        .move_ticket(&bill.key.to_string(), DropTarget::ReadyForDev, false, &me())
        .await
        .unwrap();
    scheduler.pass().await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    queued(&f, "c").await;
    scheduler.pass().await.unwrap();
    assert_eq!(*recorder.0.lock().unwrap(), ["SHOP-1"]);
    for (key, place) in [
        ("SHOP-2", Some(1)),
        ("BILL-1", Some(2)),
        ("SHOP-3", Some(3)),
        ("SHOP-1", None),
    ] {
        assert_eq!(f.ticket(key).await.flags.in_line, place, "{key}");
    }
    // The board reads the same places.
    let board = f.board.board_snapshot("SHOP").await.unwrap();
    let places: Vec<(String, Option<u32>)> = board
        .tickets()
        .filter(|t| t.status == Status::WaitingForSlot)
        .map(|t| (t.key.to_string(), t.flags.in_line))
        .collect();
    assert!(places.contains(&("SHOP-3".into(), Some(3))), "{places:?}");
}
