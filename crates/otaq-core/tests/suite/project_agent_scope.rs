//! What a Project agent may do, through the socket (T-0200; CLI-06, PAG-02, PAG-03, PAG-05, TKT-08, CLI-04, MSG-01;
//! d0068, d0031, d0030, d0060): requests sent from inside its session (an ordinary `sh` started as a Project agent,
//! running `nc`) are judged as that Project agent. It creates, edits, links and prioritises Backlog tickets only;
//! its tickets name it; `prime --project`; Created and changed with Delete; `ask <KEY>` and `ask human`, with the
//! answers typed into its session. Noyan is intake only: it never writes or clears a Plan (T11).

use otaq_core::agent_tools::LaunchContext;
use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::board::questions::Choice;
use otaq_core::domain::{Actor, Status};
use otaq_core::git::testing::TempRepos;
use otaq_core::policy::{BACKLOG_ONLY, NOYAN_NO_PLAN};
use otaq_core::project_agents::ProjectAgent;
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::{AgentShell, TestService, path_without_build_folders};
use otaq_core::session::deliveries::Delivery;
use serde_json::{Value, json};

/// The sample board, with `claude` an interactive `sh` in the service's data folder.
async fn world() -> TestService {
    let home = tempfile::TempDir::new().unwrap();
    let data = home.path().join("h");
    let script = format!(
        "export {}='{}'; export PS1=''; exec sh",
        otaq_core::data_dir::DataDir::env_var(),
        data.display()
    );
    let w = TestService::start_in(home, TempRepos::new(), |config| ServiceConfig {
        launch: Some(LaunchContext {
            bin_dir: "/nonexistent".into(),
            plugin_dir: "/nonexistent/plugin".into(),
            path: path_without_build_folders().into(),
            claude: ClaudeLaunch {
                program: vec!["sh".into(), "-c".into(), script, "sh".into()],
                config_dir: None,
            },
        }),
        ..config
    })
    .await;
    w.shop_sample().await;
    w
}

async fn open(w: &TestService) -> (ProjectAgent, AgentShell) {
    let agent = w
        .project_agents
        .open("SHOP", "Look around the checkout code")
        .await
        .unwrap();
    let shell = w.shell_in(&agent.session.as_ref().unwrap().id);
    (agent, shell)
}

async fn send(w: &TestService, shell: &AgentShell, method: &str, params: Value) -> Value {
    let request = json!({"protocol_version": otaq_core::protocol::PROTOCOL_VERSION, "id": 1, "request": {"method": method, "params": params}});
    let ran = shell
        .send_raw(&w.data.socket_path(), &request.to_string())
        .await;
    serde_json::from_str(ran.stdout.lines().next().unwrap_or_default())
        .unwrap_or_else(|e| panic!("{e}: {ran:?}"))
}

fn refused(answer: &Value) -> &str {
    assert_eq!(answer["error"]["kind"], "refused", "{answer}");
    answer["error"]["message"].as_str().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_agent_changes_backlog_tickets_only_and_its_tickets_name_it() {
    let w = world().await;
    let (agent, shell) = open(&w).await;
    let me = format!("project-agent:{}", agent.id);

    // Create (Backlog, with priority), then edit and link it.
    let created = send(
        &w,
        &shell,
        "ticket.create",
        json!({"project": "SHOP", "title": "Slow checkout query", "priority": 2}),
    )
    .await;
    let ticket = &created["reply"]["ticket"];
    assert_eq!(ticket["key"], "SHOP-44", "{created}");
    assert_eq!(ticket["place"], "backlog");
    assert_eq!(ticket["created_by"], me.as_str());
    let edited = send(
        &w,
        &shell,
        "ticket.update",
        json!({"key": "SHOP-44", "title": "Slow checkout queries", "priority": 1}),
    )
    .await;
    assert_eq!(
        edited["reply"]["ticket"]["updated_by"],
        me.as_str(),
        "{edited}"
    );
    let linked = send(
        &w,
        &shell,
        "dep.add",
        json!({"child": "SHOP-44", "parent": "SHOP-19"}),
    )
    .await;
    assert!(linked.get("error").is_none(), "{linked}");
    // A user's Backlog ticket may be edited too.
    let other = send(
        &w,
        &shell,
        "ticket.update",
        json!({"key": "SHOP-13", "priority": 2}),
    )
    .await;
    assert!(other.get("error").is_none(), "{other}");

    // Everything else is refused with the one text.
    for (method, params) in [
        ("ticket.update", json!({"key": "SHOP-19", "title": "x"})),
        ("dep.add", json!({"child": "SHOP-19", "parent": "SHOP-44"})),
        (
            "ticket.move",
            json!({"key": "SHOP-44", "target": "ready_for_dev"}),
        ),
        ("ticket.delete", json!({"key": "SHOP-44"})),
        ("ticket.close", json!({"key": "SHOP-19", "confirm": true})),
        (
            "ticket.stage_next",
            json!({"key": "SHOP-44", "summary": "done"}),
        ),
        (
            "ticket.stage_done",
            json!({"key": "SHOP-44", "summary": "nothing to do"}),
        ),
        (
            "ticket.local_merge",
            json!({"key": "SHOP-18", "message": "m"}),
        ),
        (
            "project_agent.open",
            json!({"project": "SHOP", "message": "m"}),
        ),
    ] {
        let answer = send(&w, &shell, method, params).await;
        assert_eq!(refused(&answer), BACKLOG_ONLY, "{method}");
    }
    assert_eq!(
        w.board.ticket("SHOP-19").await.unwrap().title,
        "Price table"
    );
    assert_eq!(w.status("SHOP-44").await, Status::Backlog);
    w.stop().await;
}

/// Noyan is intake only (T11): a Plan from it, on `create`, on `update` (clearing one too) or on any ticket of a
/// batch, is refused with the one text and writes nothing. Its other Backlog edits pass, and a ticket's agent and
/// the user keep writing Plans.
#[tokio::test(flavor = "multi_thread")]
async fn noyan_writes_no_plan_and_the_stages_and_the_user_still_do() {
    const PLAN: &str = "## Pieces\n\n1. Query index — waits for nothing\n2. Cache — waits for 1\n";
    let w = world().await;
    let (_, shell) = open(&w).await;
    let count = || async { w.board.tickets("SHOP").await.unwrap().len() };
    let before = count().await;
    let refused_plan = |answer: &Value| {
        assert_eq!(
            answer["error"]["data"]["refusal"], "not_allowed",
            "{answer}"
        );
        assert_eq!(refused(answer), NOYAN_NO_PLAN);
    };

    let created = send(
        &w,
        &shell,
        "ticket.create",
        json!({"project": "SHOP", "title": "Slow checkout query", "plan": PLAN}),
    )
    .await;
    refused_plan(&created);
    let batch = send(
        &w,
        &shell,
        "ticket.create_batch",
        json!({"project": "SHOP", "tickets": [
            {"title": "Slow checkout query"},
            {"title": "Cache price table", "plan": PLAN},
        ]}),
    )
    .await;
    refused_plan(&batch);
    assert_eq!(count().await, before, "nothing created");

    // A user's Backlog ticket: writing a Plan, or clearing one, is refused; the description still changes.
    w.board
        .update_ticket(
            "SHOP-13",
            &otaq_core::board::tickets::TicketUpdate {
                plan: Some(PLAN.into()),
                ..Default::default()
            },
            &Actor::User("me".into()),
        )
        .await
        .unwrap();
    for plan in ["1. Only piece — waits for nothing\n", ""] {
        let answer = send(
            &w,
            &shell,
            "ticket.update",
            json!({"key": "SHOP-13", "plan": plan, "body": "x"}),
        )
        .await;
        refused_plan(&answer);
    }
    let unchanged = w.board.ticket("SHOP-13").await.unwrap();
    assert_eq!(unchanged.plan, PLAN);
    assert_ne!(unchanged.body, "x");
    let described = send(
        &w,
        &shell,
        "ticket.update",
        json!({"key": "SHOP-13", "body": "Checkout takes 4s on carts over 20 items."}),
    )
    .await;
    assert!(described.get("error").is_none(), "{described}");
    assert_eq!(
        w.board.ticket("SHOP-13").await.unwrap().body,
        "Checkout takes 4s on carts over 20 items."
    );

    // The ticket's own agent writes its Plan, and the user rewrites it.
    let shop13 = w.board.ticket("SHOP-13").await.unwrap();
    let agent = w.agent_shell(&shop13).await;
    let by_agent = "1. Query index — waits for nothing\n";
    let answer = send(
        &w,
        &agent,
        "ticket.update",
        json!({"key": "SHOP-13", "plan": by_agent}),
    )
    .await;
    assert!(answer.get("error").is_none(), "{answer}");
    assert_eq!(w.board.ticket("SHOP-13").await.unwrap().plan, by_agent);
    let client = otaq_core::client::Client::connect(otaq_core::client::ClientConfig::new(&w.data))
        .await
        .unwrap();
    client
        .request(otaq_core::protocol::Request::TicketUpdate(
            otaq_core::protocol::TicketUpdateParams {
                key: "SHOP-13".into(),
                update: otaq_core::board::tickets::TicketUpdate {
                    plan: Some(PLAN.into()),
                    ..Default::default()
                },
            },
        ))
        .await
        .unwrap();
    assert_eq!(w.board.ticket("SHOP-13").await.unwrap().plan, PLAN);
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn created_and_changed_lists_its_work_and_delete_removes_a_created_ticket() {
    let w = world().await;
    let (agent, shell) = open(&w).await;
    let empty = w
        .project_agents
        .created_and_changed(&agent.id)
        .await
        .unwrap();
    assert_eq!(empty.summary, "Nothing created or changed yet");
    for title in ["Slow checkout query", "Cache price table"] {
        let created = send(
            &w,
            &shell,
            "ticket.create",
            json!({"project": "SHOP", "title": title}),
        )
        .await;
        assert!(created.get("error").is_none(), "{created}");
    }
    send(
        &w,
        &shell,
        "ticket.update",
        json!({"key": "SHOP-13", "priority": 2}),
    )
    .await;
    send(
        &w,
        &shell,
        "ticket.update",
        json!({"key": "SHOP-44", "priority": 1}),
    )
    .await;
    send(
        &w,
        &shell,
        "dep.add",
        json!({"child": "SHOP-44", "parent": "SHOP-19"}),
    )
    .await;
    // The user's own changes aren't the agent's.
    w.board
        .update_ticket(
            "SHOP-14",
            &otaq_core::board::tickets::TicketUpdate {
                title: Some("Fix the cart rounding".into()),
                ..Default::default()
            },
            &Actor::User("me".into()),
        )
        .await
        .unwrap();

    let summary = w
        .project_agents
        .created_and_changed(&agent.id)
        .await
        .unwrap();
    assert_eq!(
        summary.summary,
        "Created SHOP-44, SHOP-45 · edited SHOP-13 · 1 dependency"
    );
    assert!(summary.created.iter().all(|t| t.deletable));
    let shop44 = &summary.created[0];
    assert_eq!(
        shop44
            .waits_for
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["SHOP-19"],
        "what it gave a ticket it created is part of making it"
    );

    // Delete (the user's, after the 0060 confirmation) removes a never-started created ticket.
    w.board.delete_ticket("SHOP-45").await.unwrap();
    let summary = w
        .project_agents
        .created_and_changed(&agent.id)
        .await
        .unwrap();
    assert_eq!(
        summary.summary,
        "Created SHOP-44 · edited SHOP-13 · 1 dependency"
    );
    w.stop().await;
}

/// A ticket it created and then made wait shows once, under Created, with the wait it was given: it is no change
/// (no Changed row, not in `edited`). A wait it gave and took back again is left out.
#[tokio::test(flavor = "multi_thread")]
async fn a_ticket_it_created_and_made_wait_is_created_with_its_wait_not_changed() {
    let w = world().await;
    let (agent, shell) = open(&w).await;
    for title in [
        "Return 0 for an empty list",
        "Check total for an empty list",
    ] {
        let created = send(
            &w,
            &shell,
            "ticket.create",
            json!({"project": "SHOP", "title": title}),
        )
        .await;
        assert!(created.get("error").is_none(), "{created}");
    }
    for (method, params) in [
        ("dep.add", json!({"child": "SHOP-45", "parent": "SHOP-44"})),
        ("dep.add", json!({"child": "SHOP-45", "parent": "SHOP-13"})),
        (
            "dep.remove",
            json!({"child": "SHOP-45", "parent": "SHOP-13"}),
        ),
    ] {
        let reply = send(&w, &shell, method, params).await;
        assert!(reply.get("error").is_none(), "{method}: {reply}");
    }
    let summary = w
        .project_agents
        .created_and_changed(&agent.id)
        .await
        .unwrap();
    let keys = |keys: &[otaq_core::domain::TicketKey]| {
        keys.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    assert_eq!(
        summary
            .created
            .iter()
            .map(|t| (t.key.to_string(), keys(&t.waits_for)))
            .collect::<Vec<_>>(),
        [
            ("SHOP-44".to_owned(), Vec::<String>::new()),
            ("SHOP-45".to_owned(), vec!["SHOP-44".to_owned()]),
        ]
    );
    assert!(summary.edited.is_empty(), "{summary:?}");
    assert!(summary.changes.is_empty(), "{summary:?}");
    assert_eq!(summary.summary, "Created SHOP-44, SHOP-45 · 2 dependencies");
    w.stop().await;
}

/// A ticket shows under Created only in the turn it was made: a wait given in a later turn is a change like any
/// other (a CHANGED row, with Undo), and the Created row keeps its title and what it was given then. The Windows
/// re-test saw the later wait folded into the Created row, with no Changed row.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_in_a_later_turn_to_a_ticket_it_created_is_changed() {
    use otaq_core::project_agents::WhatChanged;
    use otaq_core::signals::Signal;

    let w = world().await;
    let (agent, shell) = open(&w).await;
    for title in ["Retest dep A", "Retest dep B"] {
        let created = send(
            &w,
            &shell,
            "ticket.create",
            json!({"project": "SHOP", "title": title}),
        )
        .await;
        assert!(created.get("error").is_none(), "{created}");
    }
    let given = send(
        &w,
        &shell,
        "dep.add",
        json!({"child": "SHOP-45", "parent": "SHOP-44"}),
    )
    .await;
    assert!(given.get("error").is_none(), "{given}");
    // Its turn ends (twice: one mark), then the user's next message: a later turn.
    for _ in 0..2 {
        w.project_agents
            .hook(&agent.id, &Signal::TurnEnded)
            .await
            .unwrap();
    }
    let later = send(
        &w,
        &shell,
        "dep.add",
        json!({"child": "SHOP-44", "parent": "SHOP-13"}),
    )
    .await;
    assert!(later.get("error").is_none(), "{later}");

    let c = w
        .project_agents
        .created_and_changed(&agent.id)
        .await
        .unwrap();
    let keys = |keys: &[otaq_core::domain::TicketKey]| {
        keys.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    assert_eq!(
        c.created
            .iter()
            .map(|t| (t.key.to_string(), t.title.as_str(), keys(&t.waits_for)))
            .collect::<Vec<_>>(),
        [
            ("SHOP-44".to_owned(), "Retest dep A", Vec::<String>::new()),
            (
                "SHOP-45".to_owned(),
                "Retest dep B",
                vec!["SHOP-44".to_owned()]
            ),
        ],
        "the Created rows keep what they said"
    );
    assert_eq!(
        c.changes
            .iter()
            .map(|c| (c.ticket.to_string(), c.change.clone(), c.undone))
            .collect::<Vec<_>>(),
        [(
            "SHOP-44".to_owned(),
            WhatChanged::WaitsFor {
                parent: "SHOP-13".parse().unwrap()
            },
            false
        )]
    );
    assert_eq!(keys(&c.edited), ["SHOP-44"]);

    // Undo (the user's own edit, then recorded): the change is listed as undone.
    w.board
        .remove_dependency("SHOP-44", "SHOP-13", &Actor::User("me".into()))
        .await
        .unwrap();
    w.project_agents
        .undone(
            &agent.id,
            "SHOP-44",
            &c.changes[0].change,
            &Actor::User("me".into()),
        )
        .await
        .unwrap();
    let c = w
        .project_agents
        .created_and_changed(&agent.id)
        .await
        .unwrap();
    assert!(c.changes[0].undone, "{c:?}");
    // It makes the same change again later: a change of its own once more, not undone.
    let again = send(
        &w,
        &shell,
        "dep.add",
        json!({"child": "SHOP-44", "parent": "SHOP-13"}),
    )
    .await;
    assert!(again.get("error").is_none(), "{again}");
    let c = w
        .project_agents
        .created_and_changed(&agent.id)
        .await
        .unwrap();
    assert!(!c.changes[0].undone, "{c:?}");
    w.stop().await;
}

/// Created and changed says what it changed (the CHANGED rows): one entry per part of a ticket, how it found the
/// part and how it left it; a wait it added and took back again is no change.
#[tokio::test(flavor = "multi_thread")]
async fn created_and_changed_says_what_it_changed_on_each_ticket() {
    use otaq_core::board::tickets::Field;
    use otaq_core::project_agents::WhatChanged;

    let w = world().await;
    let (agent, shell) = open(&w).await;
    for (method, params) in [
        ("dep.add", json!({"child": "SHOP-14", "parent": "SHOP-13"})),
        ("dep.add", json!({"child": "SHOP-16", "parent": "SHOP-13"})),
        (
            "dep.remove",
            json!({"child": "SHOP-16", "parent": "SHOP-13"}),
        ),
        (
            "ticket.update",
            json!({"key": "SHOP-16", "title": "Coupon codes at checkout"}),
        ),
        ("ticket.update", json!({"key": "SHOP-16", "priority": 2})),
        ("ticket.update", json!({"key": "SHOP-16", "priority": 1})),
    ] {
        let reply = send(&w, &shell, method, params).await;
        assert!(reply.get("error").is_none(), "{method}: {reply}");
    }

    let c = w
        .project_agents
        .created_and_changed(&agent.id)
        .await
        .unwrap();
    let changes: Vec<(String, WhatChanged)> = c
        .changes
        .iter()
        .map(|c| (c.ticket.to_string(), c.change.clone()))
        .collect();
    assert_eq!(
        changes,
        [
            (
                "SHOP-14".to_owned(),
                WhatChanged::WaitsFor {
                    parent: "SHOP-13".parse().unwrap()
                }
            ),
            (
                "SHOP-16".to_owned(),
                WhatChanged::Field {
                    field: Field::Title,
                    before: Some("Coupon codes".into()),
                    after: Some("Coupon codes at checkout".into()),
                }
            ),
            (
                "SHOP-16".to_owned(),
                WhatChanged::Field {
                    field: Field::Priority,
                    before: Some("P3 \u{b7} Normal".into()),
                    after: Some("P1 \u{b7} Urgent".into()),
                }
            ),
        ]
    );
    assert_eq!(
        c.edited.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["SHOP-14", "SHOP-16"]
    );
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn prime_project_prints_every_ticket_worktrees_and_the_instructions() {
    let w = world().await;
    let shop19 = w.board.ticket("SHOP-19").await.unwrap();
    let worktree = w.give_worktree(&shop19).await;
    sqlx::query("UPDATE tickets SET started_at = 1 WHERE id = ?")
        .bind(&shop19.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    sqlx::query("UPDATE ticket_repos SET branch_name = 'otaq-x/SHOP-19' WHERE ticket_id = ?")
        .bind(&shop19.id)
        .execute(w.board.store().pool())
        .await
        .unwrap();
    // UX-74: Noyan has no instructions of its own; the project's notes are what it reads.
    let mut settings = w.board.project_settings("SHOP").await.unwrap();
    settings.project_notes = "Split into tickets of about one day.".into();
    w.board
        .set_project_settings("SHOP", &settings)
        .await
        .unwrap();
    let (_, shell) = open(&w).await;
    let answer = send(
        &w,
        &shell,
        "project_agent.prime",
        json!({"project": "SHOP"}),
    )
    .await;
    let prime: otaq_core::project_agents::prime::ProjectPrime =
        serde_json::from_value(answer["reply"]["project_prime"].clone())
            .unwrap_or_else(|e| panic!("{e}: {answer}"));
    let text = otaq_core::project_agents::prime::render(&prime);
    assert!(text.starts_with("# Noyan · shop-web (SHOP)\n"), "{text}");
    assert_eq!(prime.tickets.len(), 43, "every ticket");
    assert!(
        text.contains(
            "- SHOP-20 · Checkout page (Waiting to start · P3 · Normal) · depends on SHOP-18, SHOP-19\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("- SHOP-42 · Wishlist button (Working · P3 · Normal) · depends on SHOP-41\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "  worktree {} · branch `otaq-x/SHOP-19`\n",
            worktree.display()
        )),
        "{text}"
    );
    assert!(text.contains(BACKLOG_ONLY), "{text}");
    assert!(
        text.ends_with(
            "## Notes every agent in shop-web gets\n\nSplit into tickets of about one day.\n"
        ),
        "{text}"
    );
    w.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn its_questions_reach_a_ticket_and_the_user_and_the_answers_come_back() {
    let w = world().await;
    let (agent, shell) = open(&w).await;
    let shop19 = w.board.ticket("SHOP-19").await.unwrap();
    let ticket_agent = w.agent_shell(&shop19).await;

    // ask <KEY>: to any ticket (no link needed), typed into its agent's session; the answer comes back here.
    let asked = send(
        &w,
        &shell,
        "agent.ask",
        json!({"target": "SHOP-19", "question": "Which query builds the price table?"}),
    )
    .await;
    let message = &asked["reply"]["message"];
    assert_eq!(message["to"], "SHOP-19", "{asked}");
    assert!(message.get("from").is_none());
    assert_eq!(message["from_agent"]["id"], agent.id.as_str());
    let id = message["id"].as_str().unwrap().to_owned();
    w.deliveries
        .deliver_now(&ticket_agent.session)
        .await
        .unwrap();
    w.wait_for_output(
        &ticket_agent.session,
        "Noyan · New conversation asks you (question",
    )
    .await;
    let answered = send(
        &w,
        &ticket_agent,
        "message.answer",
        json!({"id": id, "answer": "getPrices in lib/prices.ts"}),
    )
    .await;
    assert!(answered.get("error").is_none(), "{answered}");
    let session = agent.session.as_ref().unwrap().id.clone();
    w.deliveries.deliver_now(&session).await.unwrap();
    w.wait_for_output(&session, "getPrices in lib/prices.ts")
        .await;

    // ask human: waits on the Project agent; the user's answer is typed into its session.
    let asked = send(
        &w,
        &shell,
        "agent.ask_human",
        json!({"question": "Import closed issues too?", "options": ["Yes", "No"], "recommended": 2}),
    )
    .await;
    assert_eq!(
        asked["reply"]["project_agent"]["question"]["text"], "Import closed issues too?",
        "{asked}"
    );
    let delivery = w
        .project_agents
        .answer(&agent.id, &Choice::Option(1), false)
        .await
        .unwrap();
    assert!(matches!(delivery, Delivery::Sent { .. }), "{delivery:?}");
    w.wait_for_output(&session, "Answer to your question: Yes (option 1).")
        .await;
    assert_eq!(
        w.project_agents.get(&agent.id).await.unwrap().question,
        None
    );

    // Only a Project agent asks this way.
    let answer = send(
        &w,
        &ticket_agent,
        "agent.ask_human",
        json!({"question": "q"}),
    )
    .await;
    assert_eq!(
        refused(&answer),
        otaq_core::project_agents::ONLY_A_PROJECT_AGENT
    );
    w.stop().await;
}
