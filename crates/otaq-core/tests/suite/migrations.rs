//! Migrations that change existing rows (SDD §8): a database is written by the migrations up to a version, filled
//! with rows of that time, then opened with [`Store::open`], which runs the rest. Every test uses a temporary
//! folder, never the real data folder.

use std::borrow::Cow;
use std::path::Path;
use std::str::FromStr;

use otaq_core::naming;
use otaq_core::store::Store;
use serde_json::json;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

static ALL: Migrator = sqlx::migrate!("./migrations");

/// A database at `path` with the migrations up to `version` applied, as an older Otaq left it.
async fn database_at(path: &Path, version: i64) -> SqlitePool {
    let options = SqliteConnectOptions::from_str("sqlite:")
        .unwrap()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .connect_with(options)
        .await
        .unwrap();
    let older = Migrator {
        migrations: Cow::Owned(
            ALL.iter()
                .filter(|m| m.version <= version)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    older.run(&pool).await.unwrap();
    pool
}

async fn exec(pool: &SqlitePool, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(pool)
        .await
        .unwrap();
}

/// The database at `path` migrated up to 0127, before migration 0128 moved the agents into the flows and dropped them:
/// what the tests of an older migration about the agents read their rows from.
async fn before_0128(path: &Path) -> Before0128 {
    Before0128(database_at(path, 127).await)
}

struct Before0128(SqlitePool);

impl Before0128 {
    fn pool(&self) -> &SqlitePool {
        &self.0
    }

    /// The agent Noyan used then (the `agents.noyan` setting).
    async fn noyan_agent_id(&self) -> Option<String> {
        let json: Option<String> =
            sqlx::query_scalar("SELECT value_json FROM settings WHERE key = 'agents.noyan'")
                .fetch_optional(&self.0)
                .await
                .unwrap();
        json.and_then(|j| serde_json::from_str(&j).ok())
    }
}

/// T-0175 (TKT-04, d0067): migration 0022 appends each ticket's "Done when" items to its description under a
/// "## Done when" heading, in position order, and drops the table; a ticket without items keeps its body byte
/// for byte.
#[tokio::test]
async fn done_when_items_move_into_the_description() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 21).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    for (id, number, kind, body) in [
        ("t18", 18, "ticket", "Show the prices.\n\n"),
        ("t19", 19, "ticket", "  Keep me exactly.\n\n"),
        ("t20", 20, "ticket", ""),
        ("t40", 40, "ticket", "Wishlist."),
    ] {
        sqlx::query(
            "INSERT INTO tickets (id, project_id, number, kind, title, body, board_column, state, created_by,
                                  created_at, updated_at)
             VALUES (?, 'p', ?, ?, 'T', ?, 'backlog', 'backlog', 'me', 0, 0)",
        )
        .bind(id)
        .bind(number)
        .bind(kind)
        .bind(body)
        .execute(&pool)
        .await
        .unwrap();
    }
    // Stored out of order: the position decides.
    for (ticket, position, text) in [
        ("t18", 1, "works on mobile widths"),
        ("t18", 0, "sorted by price"),
        ("t20", 0, "only item"),
        ("t40", 0, "every piece merged"),
    ] {
        sqlx::query(
            "INSERT INTO ticket_done_when (ticket_id, position, text, added_by) VALUES (?, ?, ?, 'me')",
        )
        .bind(ticket)
        .bind(position)
        .bind(text)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let body = |id: &'static str| {
        let pool = store.pool().clone();
        async move {
            sqlx::query("SELECT body FROM tickets WHERE id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
                .get::<String, _>(0)
        }
    };
    assert_eq!(
        body("t18").await,
        "Show the prices.\n\n## Done when\n\n- sorted by price\n- works on mobile widths"
    );
    assert_eq!(
        body("t19").await,
        "  Keep me exactly.\n\n",
        "no items: untouched"
    );
    assert_eq!(body("t20").await, "## Done when\n\n- only item");
    assert_eq!(
        body("t40").await,
        "Wishlist.\n\n## Done when\n\n- every piece merged"
    );
    let tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'ticket_done_when'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(tables, 0, "the table is dropped");
}

/// T-0177 (TKT-09, d0065): migration 0023 gives existing tickets priority 3; from migration 0066 it is never NULL.
#[tokio::test]
async fn existing_tickets_get_normal() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 22).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, epic_id, child_number, kind, title, board_column, state,
                              created_by, created_at, updated_at)
         VALUES ('t18', 'p', 18, NULL, 0, 'ticket', 'T', 'backlog', 'backlog', 'me', 0, 0),
                ('t19', 'p', 19, NULL, 0, 'ticket', 'U', 'backlog', 'backlog', 'me', 0, 0)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let rows: Vec<(String, i64)> = sqlx::query_as("SELECT id, priority FROM tickets ORDER BY id")
        .fetch_all(store.pool())
        .await
        .unwrap();
    assert_eq!(rows, [("t18".to_owned(), 3), ("t19".to_owned(), 3)]);
    let refused = sqlx::query("UPDATE tickets SET priority = 5 WHERE id = 't18'")
        .execute(store.pool())
        .await;
    assert!(refused.is_err(), "1 to 4 only");
}

/// T-0178 (d0066): migration 0024 moves every queued status to the Ready for Dev column and adds ready_since.
#[tokio::test]
async fn queued_tickets_move_to_ready_for_dev() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 23).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    let states = [
        "queued",
        "waiting_for_slot",
        "held",
        "parent_closed",
        "start_interrupted",
        "working",
        "backlog",
    ];
    for (n, state) in states.iter().enumerate() {
        let column = match *state {
            "backlog" => "backlog",
            _ => "dev",
        };
        sqlx::query(
            "INSERT INTO tickets (id, project_id, number, kind, title, board_column, state, created_by,
                                  created_at, updated_at)
             VALUES (?, 'p', ?, 'ticket', 'T', ?, ?, 'me', 0, 0)",
        )
        .bind(*state)
        .bind(n as i64 + 1)
        .bind(column)
        .bind(*state)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;

    // Read at 0024: 0046 drops the column (T-0400).
    let pool = database_at(&path, 24).await;
    let rows: Vec<(String, String, Option<i64>)> =
        sqlx::query_as("SELECT state, board_column, ready_since FROM tickets ORDER BY number")
            .fetch_all(&pool)
            .await
            .unwrap();
    for (state, column, ready_since) in rows {
        let expected = match state.as_str() {
            "working" => "dev",
            "backlog" => "backlog",
            _ => "ready_for_dev",
        };
        assert_eq!(column, expected, "{state}");
        assert_eq!(ready_since, None, "the scheduler fills it in");
    }
}

/// T-0182 (d0063, d0064): migration 0025 adds the validations table and the ticket columns; a ticket from before
/// M12 has no Review entry.
#[tokio::test]
async fn validation_columns_start_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 24).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, kind, title, board_column, state, created_by, created_at,
                              updated_at)
         VALUES ('t18', 'p', 18, 'ticket', 'T', 'ready_for_review', 'ready_for_review', 'me', 0, 0)",
    )
    .await;
    pool.close().await;

    // Up to 0025 only: 0051 drops the round counter (each check counts its own, T-0417).
    let store = database_at(&path, 25).await;
    let row: (Option<String>, i64, i64, Option<String>, bool) = sqlx::query_as(
        "SELECT review_entry, validation_round, auto_merge_conflicts, auto_merge_stop, merged_automatically
         FROM tickets WHERE id = 't18'",
    )
    .fetch_one(&store)
    .await
    .unwrap();
    assert_eq!(row, (None, 0, 0, None, false));
    exec(
        &store,
        "INSERT INTO validations (id, ticket_id, round, trigger, started_at) VALUES ('v1', 't18', 1, 'agent', 0)",
    )
    .await;
}

/// T-0183 (d0063): migration 0026 rebuilds `sessions` so a validator (and a Project agent) can be stored; every
/// session and the rows that point at it (usage, deliveries) survive.
#[tokio::test]
async fn sessions_take_the_new_kinds_and_keep_their_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 25).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, kind, title, board_column, state, created_by, created_at,
                              updated_at)
         VALUES ('t18', 'p', 18, 'ticket', 'T', 'dev', 'working', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO sessions (id, project_id, ticket_id, kind, claude_session_id, state, started_at, summary_dismissed_at)
         VALUES ('s1', 'p', 't18', 'agent', 'c1', 'running', 5, 7)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO pending_deliveries (id, session_id, kind, text, created_at) VALUES ('d1', 's1', 'agent_message', 'hi', 0)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let row: (String, String, Option<String>, Option<i64>) = sqlx::query_as(
        "SELECT kind, state, tool_session_id, summary_dismissed_at FROM sessions WHERE id = 's1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(
        row,
        ("agent".into(), "running".into(), Some("c1".into()), Some(7))
    );
    let deliveries: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pending_deliveries")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(deliveries, 1, "nothing cascaded");
    for kind in ["validator", "project_agent"] {
        sqlx::query(
            "INSERT INTO sessions (id, project_id, ticket_id, kind, state, started_at) VALUES (?, 'p', 't18', ?, 'running', 0)",
        )
        .bind(format!("s-{kind}"))
        .bind(kind)
        .execute(store.pool())
        .await
        .unwrap();
    }
    assert!(
        sqlx::query(
            "INSERT INTO sessions (id, project_id, kind, state, started_at) VALUES ('x', 'p', 'nope', 'running', 0)",
        )
        .execute(store.pool())
        .await
        .is_err()
    );
    let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(fk, 1, "foreign keys are on again");
}

/// T-0199 (d0068): migration 0028 adds `project_agents` and `sessions.project_agent_id`; existing sessions keep
/// their rows with no Project agent, and deleting a Project agent keeps its sessions.
#[tokio::test]
async fn project_agents_start_empty_and_their_sessions_outlive_them() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 27).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO sessions (id, project_id, kind, state, started_at) VALUES ('s1', 'p', 'project', 'ended', 5)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let agent: Option<String> =
        sqlx::query_scalar("SELECT project_agent_id FROM sessions WHERE id = 's1'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(agent, None);
    exec(
        store.pool(),
        "INSERT INTO project_agents (id, project_id, tool, tool_session_id, state, created_at)
         VALUES ('a1', 'p', 'claude', 'c1', 'running', 0)",
    )
    .await;
    exec(
        store.pool(),
        "INSERT INTO sessions (id, project_id, kind, state, started_at, project_agent_id)
         VALUES ('s2', 'p', 'project_agent', 'running', 6, 'a1')",
    )
    .await;
    let row = sqlx::query(
        "SELECT name, name_source, first_request, limit_stopped, closed_at FROM project_agents WHERE id = 'a1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(row.get::<Option<String>, _>(0), None);
    assert_eq!(row.get::<Option<String>, _>(1), None);
    assert_eq!(row.get::<Option<String>, _>(2), None);
    assert_eq!(row.get::<i64, _>(3), 0);
    assert_eq!(row.get::<Option<i64>, _>(4), None);
    let bad = sqlx::query(
        "INSERT INTO project_agents (id, project_id, tool, tool_session_id, state, created_at)
         VALUES ('a2', 'p', 'claude', 'c2', 'asleep', 0)",
    )
    .execute(store.pool())
    .await;
    assert!(bad.is_err(), "states are checked");
    exec(store.pool(), "DELETE FROM project_agents WHERE id = 'a1'").await;
    let agent: Option<String> =
        sqlx::query_scalar("SELECT project_agent_id FROM sessions WHERE id = 's2'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(agent, None, "the session stays");
}

/// T-0200 (d0068): migration 0029 lets a Project agent ask: messages and human questions keep every row, and a
/// row names exactly one asker (a ticket or a Project agent).
#[tokio::test]
async fn questions_take_a_project_agent_as_the_asker() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 28).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    for (id, n) in [("t18", 18), ("t20", 20)] {
        exec(
            &pool,
            &format!(
                "INSERT INTO tickets (id, project_id, number, kind, title, board_column, state, created_by,
                                      created_at, updated_at)
                 VALUES ('{id}', 'p', {n}, 'ticket', 'T', 'dev', 'working', 'me', 0, 0)"
            ),
        )
        .await;
    }
    exec(
        &pool,
        "INSERT INTO messages (id, from_ticket_id, to_ticket_id, question, answer, delivery, asked_at, answered_at,
                               answer_delivered_at)
         VALUES ('m1', 't20', 't18', 'q?', 'a.', 'live', 1, 2, 3)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO human_questions (id, ticket_id, question, options_json, recommended, asked_at)
         VALUES ('h1', 't18', 'Postmark or SES?', '[\"Postmark\",\"SES\"]', 1, 4)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let m: (Option<String>, Option<String>, String, Option<i64>) = sqlx::query_as(
        "SELECT from_ticket_id, from_agent_id, answer, answer_delivered_at FROM messages WHERE id = 'm1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(m, (Some("t20".into()), None, "a.".into(), Some(3)));
    let h: (Option<String>, String, Option<i64>) = sqlx::query_as(
        "SELECT ticket_id, options_json, recommended FROM human_questions WHERE id = 'h1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(
        h,
        (Some("t18".into()), "[\"Postmark\",\"SES\"]".into(), Some(1))
    );

    exec(
        store.pool(),
        "INSERT INTO project_agents (id, project_id, tool, tool_session_id, state, created_at)
         VALUES ('a1', 'p', 'claude', 'c1', 'running', 0)",
    )
    .await;
    exec(
        store.pool(),
        "INSERT INTO messages (id, from_agent_id, to_ticket_id, question, asked_at) VALUES ('m2', 'a1', 't18', 'q', 5)",
    )
    .await;
    exec(
        store.pool(),
        "INSERT INTO human_questions (id, project_agent_id, question, asked_at) VALUES ('h2', 'a1', 'q', 6)",
    )
    .await;
    for bad in [
        "INSERT INTO messages (id, to_ticket_id, question, asked_at) VALUES ('m3', 't18', 'q', 5)",
        "INSERT INTO messages (id, from_ticket_id, from_agent_id, to_ticket_id, question, asked_at)
         VALUES ('m4', 't20', 'a1', 't18', 'q', 5)",
        "INSERT INTO human_questions (id, question, asked_at) VALUES ('h3', 'q', 6)",
    ] {
        assert!(
            sqlx::query(sqlx::AssertSqlSafe(bad))
                .execute(store.pool())
                .await
                .is_err(),
            "{bad}"
        );
    }
    // Deleting the Project agent takes its questions with it.
    exec(store.pool(), "DELETE FROM project_agents WHERE id = 'a1'").await;
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM messages) + (SELECT COUNT(*) FROM human_questions)",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(left, 2);
}

/// T-0276 (DEC-02, d0084): migration 0032 adds the empty `decisions` table to an M17 database (after 0031): every ticket keeps its
/// row, a decision starts open, and the outcome takes only its values.
#[tokio::test]
async fn decisions_start_empty_and_tickets_keep_their_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 31).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 52, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, epic_id, child_number, kind, title, board_column, state,
                              started_at, created_by, created_at, updated_at, epic_queue_mode)
         VALUES ('t41', 'p', 41, NULL, 0, 'ticket', 'Wishlist API', 'dev', 'working', 3, 'me', 1, 1, 'none'),
                ('t23', 'p', 23, NULL, 0, 'ticket', 'Split user full name', 'ready_for_review',
                 'ready_for_review', 4, 'me', 2, 2, 'none')",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    for (id, title, state) in [
        ("t41", "Wishlist API", "working"),
        ("t23", "Split user full name", "ready_for_review"),
    ] {
        let row = store.ticket(id).await.unwrap().expect("the row is kept");
        assert_eq!(
            (row.title.as_str(), row.state.as_str()),
            (title, state),
            "{id}"
        );
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM decisions")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);

    exec(
        store.pool(),
        "INSERT INTO decisions (id, ticket_id, ordinal, question, built, other_options, why, recorded_by, recorded_at)
         VALUES ('d1', 't23', 1, 'q', 'b', '[\"o\"]', 'w', 'agent:SHOP-23', 5)",
    )
    .await;
    let row = sqlx::query("SELECT outcome, outcome_at FROM decisions WHERE id = 'd1'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("outcome"), "open");
    assert_eq!(row.get::<Option<i64>, _>("outcome_at"), None);
    let refused = sqlx::query("UPDATE decisions SET outcome = 'maybe' WHERE id = 'd1'")
        .execute(store.pool())
        .await;
    assert!(refused.is_err(), "open, kept or changed_sent_back only");
    let duplicate = sqlx::query(
        "INSERT INTO decisions (id, ticket_id, ordinal, question, built, why, recorded_by, recorded_at)
         VALUES ('d2', 't23', 1, 'q', 'b', 'w', 'me', 6)",
    )
    .execute(store.pool())
    .await;
    assert!(duplicate.is_err(), "one number per ticket");
}

/// T-0309 (ADP-04, d0088): migration 0038 makes sessions tool-neutral on an M19 database (after 0037). An agent
/// session and a Project agent ran Claude Code and keep their ids; a Shell session runs no agent
/// tool; nothing passed a model. The index follows the rename, and a Project agent's tool id may now be empty.
#[tokio::test]
async fn sessions_and_project_agents_take_the_tool_and_keep_their_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 37).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, kind, title, board_column, state, created_by, created_at,
                              updated_at)
         VALUES ('t18', 'p', 18, 'ticket', 'T', 'dev', 'working', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO project_agents (id, project_id, name, name_source, claude_session_id, state, first_request,
                                     limit_stopped, created_at, ended_at, closed_at, epic_id)
         VALUES ('a1', 'p', 'Checkout slowness', 'agent', 'c-agent', 'ended', 'Why is checkout slow?', 1, 3, 4, 5,
                 NULL)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO sessions (id, project_id, ticket_id, kind, claude_session_id, state, started_at,
                               project_agent_id)
         VALUES ('s1', 'p', 't18', 'agent', 'c-ticket', 'ended', 5, NULL),
                ('s2', 'p', 't18', 'shell', NULL, 'ended', 6, NULL),
                ('s3', 'p', NULL, 'project_agent', 'c-agent', 'ended', 7, 'a1')",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    /// `(id, tool, tool_session_id, model, project_agent_id)`.
    type SessionRow = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let sessions: Vec<SessionRow> = sqlx::query_as(
        "SELECT id, tool, tool_session_id, model, project_agent_id FROM sessions ORDER BY id",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    let claude = || Some("claude".to_owned());
    assert_eq!(
        sessions,
        [
            ("s1".into(), claude(), Some("c-ticket".into()), None, None),
            ("s2".into(), None, None, None, None),
            (
                "s3".into(),
                claude(),
                Some("c-agent".into()),
                None,
                Some("a1".into())
            ),
        ]
    );
    let agents: Vec<(String, String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT id, tool, tool_session_id, model FROM project_agents ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(
        agents,
        [("a1".into(), "claude".into(), Some("c-agent".into()), None),]
    );
    let row = sqlx::query(
        "SELECT name, name_source, state, first_request, limit_stopped, created_at, ended_at, closed_at
         FROM project_agents WHERE id = 'a1'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>(0), "Checkout slowness");
    assert_eq!(row.get::<String, _>(1), "agent");
    assert_eq!(row.get::<String, _>(2), "ended");
    assert_eq!(row.get::<String, _>(3), "Why is checkout slow?");
    assert_eq!(row.get::<i64, _>(4), 1);
    assert_eq!(
        (
            row.get::<i64, _>(5),
            row.get::<Option<i64>, _>(6),
            row.get::<Option<i64>, _>(7)
        ),
        (3, Some(4), Some(5))
    );
    let indexes: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name IN
         ('sessions_tool_session', 'sessions_claude_session', 'project_agents_project', 'project_agents_epic')
         ORDER BY name",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(indexes, ["project_agents_project", "sessions_tool_session"]);
    // A tool that reports its id after start; the sessions still point at their agent.
    exec(
        store.pool(),
        "INSERT INTO project_agents (id, project_id, tool, state, created_at) VALUES ('a2', 'p', 'claude', 'running', 8)",
    )
    .await;
    exec(store.pool(), "DELETE FROM project_agents WHERE id = 'a1'").await;
    let agent: Option<String> =
        sqlx::query_scalar("SELECT project_agent_id FROM sessions WHERE id = 's3'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(agent, None, "the foreign key still holds");
}

/// T-0304 (M19; d0085, d0086, d0087): migration 0041 (written as 0038, renumbered after M20's 0038–0040) gives
/// tickets their environment columns on an M20 database: existing tickets have their build in the worktree and no
/// ticket resource, and unknown states are refused.
#[tokio::test]
async fn ticket_env_columns_default_and_refuse_bad_values() {
    use otaq_core::domain::{BuildState, ResourceState};

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 40).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 20, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, epic_id, child_number, kind, title, board_column, state,
                              started_at, created_by, created_at, updated_at)
         VALUES ('t18', 'p', 18, NULL, 0, 'ticket', 'Checkout API', 'ready_for_review', 'ready_for_review', 3,
                 'me', 1, 1),
                ('t19', 'p', 19, NULL, 0, 'ticket', 'Price table', 'backlog', 'backlog', NULL, 'me', 2, 2)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    for id in ["t18", "t19"] {
        let row = store.ticket(id).await.unwrap().expect("the row is kept");
        assert_eq!(
            (row.build_state.as_str(), row.resource_state.as_str()),
            ("present", "none"),
            "{id}"
        );
        assert_eq!(
            (
                row.build_problem,
                row.resource_name,
                row.resource_problem,
                row.schema_overlap
            ),
            (None, None, None, None),
            "{id}"
        );
    }
    for bad in [
        "UPDATE tickets SET build_state = 'gone' WHERE id = 't18'",
        "UPDATE tickets SET resource_state = 'x' WHERE id = 't18'",
        "UPDATE tickets SET build_state = NULL WHERE id = 't18'",
    ] {
        let refused = sqlx::query(bad).execute(store.pool()).await;
        assert!(refused.is_err(), "{bad}");
    }

    store
        .set_build_state("t18", BuildState::Freed, Some("a file is open"))
        .await
        .unwrap();
    store
        .set_resource("t18", Some("shop_18"), ResourceState::Created, None)
        .await
        .unwrap();
    store
        .set_schema_overlap("t18", Some(r#"[{"other":"SHOP-19","path":"db/**"}]"#))
        .await
        .unwrap();
    let row = store.ticket("t18").await.unwrap().unwrap();
    assert_eq!(
        (
            row.build_state.as_str(),
            row.build_problem.as_deref(),
            row.resource_name.as_deref(),
            row.resource_state.as_str(),
            row.resource_problem.as_deref(),
            row.schema_overlap.as_deref(),
        ),
        (
            "freed",
            Some("a file is open"),
            Some("shop_18"),
            "created",
            None,
            Some(r#"[{"other":"SHOP-19","path":"db/**"}]"#)
        )
    );
}

/// T-0347 (M23; AGT-08, SCH-04; d0086, d0088): migration 0044 on an M22 database: the agent rows keep their values
/// and take the move columns, all empty; `agent_holds` starts empty and takes one hold per ticket or project and
/// role, with its reasons checked. No rows are copied (0088).
#[tokio::test]
async fn agent_rows_take_the_move_columns_and_holds_start_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 43).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, kind, title, board_column, state, created_by, created_at,
                              updated_at)
         VALUES ('t31', 'p', 31, 'ticket', 'Checkout flow', 'backlog', 'backlog', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO named_agents (id, name, tool, model, use_for, created_at, updated_at)
         VALUES ('strong', 'Strong', 'claude', 'opus', '', 1, 1)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO ticket_agent_rows (ticket_id, role, named_agent_id, set_by, set_at)
         VALUES ('t31', 'developer', 'strong', 'user', 2)",
    )
    .await;
    pool.close().await;

    // Up to 0044 only: 0050 drops the rows (FLW-01).
    let store = database_at(&path, 44).await;
    let row = sqlx::query(
        "SELECT named_agent_id, set_by, set_at, moved_from_agent_id, moved_from_name, moved_reason, moved_tool,
                moved_at
         FROM ticket_agent_rows WHERE ticket_id = 't31'",
    )
    .fetch_one(&store)
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>(0), "strong");
    assert_eq!(row.get::<String, _>(1), "user");
    assert_eq!(row.get::<i64, _>(2), 2);
    for column in 3..7 {
        assert_eq!(
            row.get::<Option<String>, _>(column),
            None,
            "column {column}"
        );
    }
    assert_eq!(row.get::<Option<i64>, _>(7), None);
    let holds: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_holds")
        .fetch_one(&store)
        .await
        .unwrap();
    assert_eq!(holds, 0);

    // The reasons are checked.
    let bad_move =
        sqlx::query("UPDATE ticket_agent_rows SET moved_reason = 'tired' WHERE ticket_id = 't31'")
            .execute(&store)
            .await;
    assert!(bad_move.is_err());
    exec(
        &store,
        "UPDATE ticket_agent_rows SET moved_from_agent_id = 'strong', moved_from_name = 'Strong',
                moved_reason = 'tool_limit', moved_tool = 'claude', moved_at = 3 WHERE ticket_id = 't31'",
    )
    .await;
    let bad_hold = sqlx::query(
        "INSERT INTO agent_holds (id, ticket_id, role, reason, tool, since)
         VALUES ('h0', 't31', 'developer', 'bored', 'claude', 4)",
    )
    .execute(&store)
    .await;
    assert!(bad_hold.is_err());
    exec(
        &store,
        "INSERT INTO agent_holds (id, ticket_id, project_id, role, reason, tool, model, named_agent_id, since)
         VALUES ('h1', 't31', NULL, 'developer', 'tool_limit', 'claude', 'opus', 'strong', 4),
                ('h2', NULL, 'p', 'project_agent', 'tool_unavailable', 'codex', NULL, NULL, 5)",
    )
    .await;
    let missing_scope = sqlx::query(
        "INSERT INTO agent_holds (id, role, reason, tool, since)
         VALUES ('h3', 'lead', 'tool_limit', 'claude', 6)",
    )
    .execute(&store)
    .await;
    assert!(missing_scope.is_err(), "a ticket's or a project's hold");
    let fallback_held: bool =
        sqlx::query_scalar("SELECT fallback_held FROM agent_holds WHERE id = 'h1'")
            .fetch_one(&store)
            .await
            .unwrap();
    assert!(!fallback_held);
}

/// T-0374 (ATT-17, d0061): migration 0045 adds `option_notes_json`; a question asked before it reads as no notes,
/// for its ticket and for the lead.
#[tokio::test]
async fn questions_asked_before_notes_read_as_no_notes() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 44).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, kind, title, board_column, state, created_by, created_at,
                              updated_at)
         VALUES ('t31', 'p', 31, 'ticket', 'Order confirmation email', 'dev', 'asks_you', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO human_questions (id, ticket_id, question, options_json, recommended, asked_at)
         VALUES ('h1', 't31', 'Postmark or SES?', '[\"Postmark\",\"SES\"]', 1, 4)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let stored: Option<String> =
        sqlx::query_scalar("SELECT option_notes_json FROM human_questions WHERE id = 'h1'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(stored, None);
    let data = otaq_core::data_dir::DataDir::new(path.parent().unwrap().join("home"));
    let board = otaq_core::board::Board::new(store, None, data);
    let question = board.open_question("t31").await.unwrap().expect("open");
    assert_eq!(question.options, ["Postmark", "SES"]);
    assert!(question.notes.is_empty());
}

/// T-0400 (STG-04, STG-05; d0108): migration 0046 puts a ticket in each of today's 26 states (and an Interrupted or
/// limit-held validation) in its place and stage of the default flow, drops `board_column`, makes today's
/// validation rounds runs of `validate` and opens a run for each ticket in a stage; nothing else changes.
#[tokio::test]
async fn every_state_moves_to_its_place_and_stage() {
    use otaq_core::domain::{Place, Status};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 45).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'pocket-notes', '/tmp/pocket-notes', 'NOTE', 'main', 41, 0)",
    )
    .await;
    // (state, interrupted_from, today's column) → (state, stage).
    type Row<'a> = (&'a str, Option<&'a str>, &'a str, &'a str, Option<&'a str>);
    let rows: &[Row] = &[
        ("backlog", None, "backlog", "backlog", None),
        ("parked", None, "backlog", "parked", None),
        ("epic_in_progress", None, "backlog", "backlog", None),
        ("queued", None, "ready_for_dev", "queued", None),
        (
            "waiting_for_slot",
            None,
            "ready_for_dev",
            "waiting_for_slot",
            None,
        ),
        ("held", None, "ready_for_dev", "held", None),
        (
            "parent_closed",
            None,
            "ready_for_dev",
            "parent_closed",
            None,
        ),
        (
            "start_interrupted",
            None,
            "ready_for_dev",
            "start_interrupted",
            None,
        ),
        ("working", None, "dev", "working", Some("dev")),
        (
            "working_in_background",
            None,
            "dev",
            "working_in_background",
            Some("dev"),
        ),
        ("asks_you", None, "dev", "asks_you", Some("dev")),
        ("needs_you", None, "dev", "needs_you", Some("dev")),
        ("idle", None, "dev", "idle", Some("dev")),
        (
            "waiting_for_limit_reset",
            None,
            "dev",
            "waiting_for_limit_reset",
            Some("dev"),
        ),
        (
            "interrupted",
            Some("idle"),
            "dev",
            "interrupted",
            Some("dev"),
        ),
        ("resume_failed", None, "dev", "resume_failed", Some("dev")),
        ("validating", None, "dev", "validating", Some("validate")),
        (
            "validator_needs_you",
            None,
            "dev",
            "validator_needs_you",
            Some("validate"),
        ),
        (
            "validation_failed",
            None,
            "dev",
            "validation_failed",
            Some("validate"),
        ),
        (
            "validation_no_result",
            None,
            "dev",
            "validation_no_result",
            Some("validate"),
        ),
        (
            "merge_conflict_fixing",
            None,
            "dev",
            "merge_conflict_fixing",
            Some("dev"),
        ),
        (
            "auto_merge_stopped",
            None,
            "dev",
            "auto_merge_stopped",
            Some("dev"),
        ),
        (
            "ready_for_review",
            None,
            "ready_for_review",
            "ready_for_review",
            Some("review"),
        ),
        // Migration 0085: a PR open ticket is in Review, the flow's last stage (no Delivery stage).
        ("pr_open", None, "approved", "pr_open", Some("review")),
        ("merged", None, "done", "merged", None),
        ("closed_not_merged", None, "done", "closed_not_merged", None),
        (
            "interrupted",
            Some("validating"),
            "dev",
            "interrupted",
            Some("validate"),
        ),
        (
            "waiting_for_limit_reset",
            Some("validating"),
            "dev",
            "waiting_for_limit_reset",
            Some("validate"),
        ),
    ];
    assert_eq!(
        rows.iter()
            .take(26)
            .map(|r| r.0)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        26,
        "each of today's 26 states once"
    );
    for (n, (state, from, column, _, _)) in rows.iter().enumerate() {
        sqlx::query(
            "INSERT INTO tickets (id, project_id, number, kind, title, board_column, state, interrupted_from,
                                  created_by, created_at, updated_at, state_since, validation_round)
             VALUES (?, 'p', ?, 'ticket', ?, ?, ?, ?, 'me', 1, 2, 3, 1)",
        )
        .bind(format!("t{}", n + 1))
        .bind(n as i64 + 1)
        .bind(format!("Ticket {state}"))
        .bind(*column)
        .bind(*state)
        .bind(*from)
        .execute(&pool)
        .await
        .unwrap();
    }
    exec(
        &pool,
        "INSERT INTO sessions (id, project_id, ticket_id, kind, tool, model, model_ran, named_agent_name, state,
                               started_at, ended_at)
         VALUES ('dev9', 'p', 't9', 'agent', 'claude', 'sonnet', 'claude-sonnet-5-5', 'Developer', 'running', 5,
                 NULL),
                ('val17', 'p', 't17', 'validator', 'claude', 'opus', NULL, 'Validator', 'running', 6, NULL)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO validations (id, ticket_id, round, trigger, session_id, started_at, ended_at, outcome, report)
         VALUES ('v1', 't17', 1, 'agent', NULL, 4, 5, 'fail', 'Missing test'),
                ('v2', 't17', 2, 'agent', 'val17', 6, NULL, NULL, NULL)",
    )
    .await;
    // Every column but the dropped one, as text, before the migration.
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('tickets')")
        .fetch_all(&pool)
        .await
        .unwrap();
    let kept: Vec<&String> = columns
        .iter()
        // 0051 drops the round counters too (each check counts its own, T-0417); 0066 the epic columns, and gives
        // every ticket a priority; 0091 the External ID; 0130 moves the branch, worktree, commits and PR to
        // `ticket_repos`.
        .filter(|c| {
            !matches!(
                c.as_str(),
                "board_column"
                    | "base_branch"
                    | "branch_name"
                    | "base_sha"
                    | "review_head_sha"
                    | "worktree_path"
                    | "pr_url"
                    | "pr_number"
                    | "merge_commit_sha"
                    | "state"
                    | "validation_round"
                    | "validation_rounds_extra"
                    | "epic_id"
                    | "child_number"
                    | "next_child_number"
                    | "kind"
                    | "epic_queue_mode"
                    | "epic_queue_mode_at"
                    | "joined_queue_by"
                    | "priority"
                    | "external_id"
            )
        })
        .collect();
    let snapshot = |pool: SqlitePool| {
        let list = kept
            .iter()
            .map(|c| format!("COALESCE(CAST({c} AS TEXT), '∅')"))
            .collect::<Vec<_>>()
            .join(" || '|' || ");
        async move {
            sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!(
                "SELECT {list} FROM tickets ORDER BY number"
            )))
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    let before = snapshot(pool.clone()).await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let after: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT state, stage_id FROM tickets ORDER BY number")
            .fetch_all(store.pool())
            .await
            .unwrap();
    for ((state, from, _, to, stage), (got_state, got_stage)) in rows.iter().zip(&after) {
        assert_eq!(
            (got_state.as_str(), got_stage.as_deref()),
            (*to, *stage),
            "{state} (from {from:?})"
        );
    }
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('tickets')")
        .fetch_all(store.pool())
        .await
        .unwrap();
    assert!(!columns.iter().any(|c| c == "board_column"), "{columns:?}");
    assert_eq!(
        snapshot(store.pool().clone()).await,
        before,
        "nothing else changes"
    );

    // The board reads each place.
    let data = otaq_core::data_dir::DataDir::new(path.parent().unwrap().join("home"));
    let board = otaq_core::board::Board::new(store.clone(), None, data);
    // 0050 stored the default flow with `agent:` on Validate: a check names its one agent so, and it reads.
    let tickets = board.tickets("NOTE").await.unwrap();
    let place = |state: &str, n: usize| {
        let t = tickets
            .iter()
            .find(|t| t.title == format!("Ticket {state}") && t.key.number as usize == n)
            .unwrap();
        (t.place.clone(), t.status)
    };
    assert_eq!(place("parked", 2), (Place::Backlog, Status::Parked));
    assert_eq!(place("held", 6), (Place::Waiting(None), Status::Held));
    assert_eq!(
        place("working", 9),
        (Place::stage_of("dev"), Status::Working)
    );
    assert_eq!(
        place("validating", 17),
        (Place::stage_of("validate"), Status::Checking)
    );
    assert_eq!(
        place("ready_for_review", 23),
        (Place::stage_of("review"), Status::WaitingForYou)
    );
    assert_eq!(
        place("pr_open", 24),
        (Place::stage_of("review"), Status::PrOpen)
    );
    assert_eq!(place("merged", 25), (Place::Done, Status::Merged));
    assert_eq!(
        place("interrupted", 27),
        (Place::stage_of("validate"), Status::Interrupted)
    );

    // The rounds are runs of `validate`; tickets in a stage have an open run, with their live session.
    let runs = board.stage_runs("NOTE-17").await.unwrap();
    let runs: Vec<_> = runs
        .iter()
        .map(|r| {
            (
                r.stage.as_str(),
                r.kind.as_str(),
                r.round,
                r.result.map(|r| r.as_str()),
                r.session.as_deref(),
                r.model.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        runs,
        [
            ("validate", "check", Some(1), Some("failed"), None, None),
            (
                "validate",
                "check",
                Some(2),
                None,
                Some("val17"),
                Some("opus")
            )
        ]
    );
    let dev = board.stage_runs("NOTE-9").await.unwrap();
    assert_eq!(dev.len(), 1);
    assert_eq!(
        (
            dev[0].stage.as_str(),
            dev[0].session.as_deref(),
            dev[0].agent.as_deref(),
            dev[0].model.as_deref(),
            dev[0].result
        ),
        (
            "dev",
            Some("dev9"),
            Some("Developer"),
            Some("claude-sonnet-5-5"),
            None
        )
    );
    assert!(board.stage_runs("NOTE-1").await.unwrap().is_empty());
    assert!(board.stage_runs("NOTE-25").await.unwrap().is_empty());
    assert_eq!(
        board.stage_runs("NOTE-24").await.unwrap()[0].stage,
        "deliver"
    );
}

/// The example's M31 data (`tickets/m32-tickets.md`, "The example"), as M31's store wrote it: named agents Strong
/// (Claude Code · opus) and Light (Claude Code · haiku); the app's role defaults Developer = Light, Validator =
/// Strong, Epic lead = Strong, Project agent = Light (`agents.defaults`); the global Agent instructions, Project agent
/// instructions and imported Validate skill `team-validate` (settings rows); pocket-notes (NOTE, Validation on, 2
/// rounds, its own Agent instructions) and pocket-api (API, Validation off, its own Developer = Strong and its own
/// imported Commit skill); NOTE-1 in Review, NOTE-2 waiting for NOTE-1, NOTE-3 in Backlog with a Developer row set by
/// you (Strong), NOTE-4 in Dev on Light, API-1 in Dev, the epic NOTE-10 with NOTE-10.1 merged and NOTE-10.2 in Dev.
async fn m31_example(pool: &SqlitePool) {
    let notes = json!({
        "validation": true, "validation_rounds": 2, "agent_instructions": "use pnpm, not npm",
    });
    let api = json!({
        "validation": false,
        "agents": {"developer": "strong"},
        "workflow_skills": {"commit": {"id": "api-commit", "name": "api-commit", "original": "/team/api-commit",
                                       "imported_at": 7, "fingerprint": "f1"},
                            "push": "", "open_pr": "", "validate": ""},
    });
    for (id, name, key, settings) in [
        ("pn", "pocket-notes", "NOTE", notes),
        ("pa", "pocket-api", "API", api),
    ] {
        sqlx::query(
            "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at,
                                   settings_json)
             VALUES (?, ?, ?, ?, 'main', 11, 0, ?)",
        )
        .bind(id)
        .bind(name)
        .bind(format!("/tmp/{name}"))
        .bind(key)
        .bind(settings.to_string())
        .execute(pool)
        .await
        .unwrap();
    }
    exec(
        pool,
        "INSERT INTO named_agents (id, name, tool, model, use_for, created_at, updated_at)
         VALUES ('strong', 'Strong', 'claude', 'opus', 'Complex features, tricky bugs', 1, 1),
                ('light', 'Light', 'claude', 'haiku', 'Typos, docs, small config', 2, 2)",
    )
    .await;
    let team_validate = json!({"id": "team-validate", "name": "team-validate", "original": "/team/validate",
                               "imported_at": 5, "fingerprint": "f0", "warnings": []});
    for (key, value) in [
        (
            "agents.defaults",
            json!({"developer": "light", "validator": "strong", "epic_lead": "strong",
                   "project_agent": "light"}),
        ),
        ("agents.auto_fallback", json!(false)),
        (
            "agent_instructions",
            json!("Run `just test` before committing"),
        ),
        ("project_agent_instructions", json!("Keep tickets small")),
        (
            "workflow_skills",
            json!({"commit": "/otaq:commit", "push": "", "open_pr": "", "validate": team_validate}),
        ),
    ] {
        sqlx::query("INSERT INTO settings (key, value_json, updated_at) VALUES (?, ?, 0)")
            .bind(key)
            .bind(value.to_string())
            .execute(pool)
            .await
            .unwrap();
    }
    exec(
        pool,
        "INSERT INTO tickets (id, project_id, number, child_number, epic_id, kind, title, state, stage_id, created_by,
                              created_at, updated_at)
         VALUES ('n1', 'pn', 1, 0, NULL, 'ticket', 'Sort notes by date', 'ready_for_review', 'review', 'me', 0, 0),
                ('n2', 'pn', 2, 0, NULL, 'ticket', 'Note colors', 'queued', NULL, 'me', 0, 0),
                ('n3', 'pn', 3, 0, NULL, 'ticket', 'Fix README typo', 'backlog', NULL, 'me', 0, 0),
                ('n4', 'pn', 4, 0, NULL, 'ticket', 'Search', 'queued', NULL, 'me', 0, 0),
                ('a1', 'pa', 1, 0, NULL, 'ticket', 'Rate limits', 'working', 'dev', 'me', 0, 0),
                ('n10', 'pn', 10, 0, NULL, 'epic', 'Sharing', 'backlog', NULL, 'me', 0, 0),
                ('n10a', 'pn', 10, 1, 'n10', 'ticket', 'Share link', 'merged', NULL, 'me', 0, 0),
                ('n10b', 'pn', 10, 2, 'n10', 'ticket', 'Share page', 'working', 'dev', 'me', 0, 0)",
    )
    .await;
    exec(
        pool,
        "INSERT INTO ticket_deps (ticket_id, depends_on_id) VALUES ('n2', 'n1')",
    )
    .await;
    exec(
        pool,
        "INSERT INTO ticket_agent_rows (ticket_id, role, named_agent_id, set_by, set_at)
         VALUES ('n3', 'developer', 'strong', 'user', 3)",
    )
    .await;
    // NOTE-4's Dev session on Light (M22 stored the named agent on it; 0046's trigger copied it onto its run).
    exec(
        pool,
        "INSERT INTO sessions (id, project_id, ticket_id, kind, tool, tool_session_id, model, model_ran,
                               named_agent_id, named_agent_name, state, started_at)
         VALUES ('s4', 'pn', 'n4', 'agent', 'claude', 'c-4', 'haiku', 'claude-haiku-5-5', 'light', 'Light',
                 'running', 5)",
    )
    .await;
    // Its start: the ticket enters Dev, and its run takes the live session (0046's trigger).
    exec(
        pool,
        "UPDATE tickets SET state = 'working', stage_id = 'dev' WHERE id = 'n4'",
    )
    .await;
}

/// A project's stored settings.
async fn project_json(store: &Store, key: &str) -> serde_json::Value {
    let json: String = sqlx::query_scalar("SELECT settings_json FROM projects WHERE key = ?")
        .bind(key)
        .fetch_one(store.pool())
        .await
        .unwrap();
    serde_json::from_str(&json).unwrap()
}

/// A table's presence.
async fn has_table(pool: &SqlitePool, name: &str) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?)",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Every agent row, as text: what a second start must leave as it is.
/// A column's presence.
async fn has_column(pool: &SqlitePool, table: &str, column: &str) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pragma_table_info(?) WHERE name = ?)")
        .bind(table)
        .bind(column)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// T-0412 (FLW-01; d0108, no migration from M32): an M31 database's data isn't moved over: M31's named agents, role
/// defaults, instructions, workflow skills and ticket rows are gone, the Validation settings with them, and every
/// project is on the default flow as its version 1, each stage on `default` (UX-65: no named agents, nothing to apply
/// at the first start). A second start changes nothing.
#[tokio::test]
async fn an_m31_database_starts_clean_with_no_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 46).await;
    m31_example(&pool).await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    assert_eq!(store.default_model().await.unwrap(), None);
    for gone in [
        "named_agents",
        "ticket_agent_rows",
        "agents",
        "agents_before_0128",
    ] {
        assert!(!has_table(store.pool(), gone).await, "{gone}");
    }
    assert_eq!(
        store.setting("noyan.starts_on").await.unwrap(),
        None,
        "Noyan starts on `default`"
    );
    for key in ["NOTE", "API"] {
        let json = project_json(&store, key).await;
        for gone in ["validation", "validation_rounds", "auto_merge"] {
            assert!(json.get(gone).is_none(), "{key}: {gone}");
        }
        // Version 1 as 0085 (and 0128) left it; version 2, Otaq's rename of its skills (0124), is the current one.
        let versions = store.flow_versions(key).await.unwrap();
        assert_eq!(versions[0].yaml, default_as_0085_upgraded(), "{key}");
        let flow = store.current_flow(key).await.unwrap().expect("a flow");
        assert_eq!(
            (flow.version, flow.yaml.as_str(), flow.preset.as_deref()),
            (
                2,
                default_as_0124_renamed().as_str(),
                Some("otaq-default.yaml")
            ),
            "{key}"
        );
    }

    let before = store.flow_versions("NOTE").await.unwrap();
    store.close().await;
    let store = Store::open(&path).await.unwrap();
    assert_eq!(store.flow_versions("NOTE").await.unwrap(), before);
}

/// The default flow as 0050 stored it for the projects already there: before T-0415 named `open-pr` on its Delivery
/// (Q254), which changes nothing (the PR path runs `open-pr` when the Delivery names no skill), before d0130's
/// `agents:` on an agent check (no conversion: such a stored flow no longer reads, T-0525), and with its agents' skill
/// lists, which a stored flow keeps and Otaq now reads and ignores (T6), and before its stages had descriptions.
fn default_as_0050_stored() -> String {
    "agents:
  - name: Developer
    skills: [work-ticket, commit]
    model: default
  - name: Validator
    skills: [validate]
    model: default
flow:
  - id: dev
    name: Dev
    kind: agent
    column: own
    agent: Developer
    skill: work-ticket
  - id: validate
    name: Validate
    kind: check
    by: agent
    column: own
    agent: Validator
    skill: validate
    rounds: 3
  - id: review
    name: Review
    kind: check
    by: you
    column: own
  - id: deliver
    name: Done
    kind: delivery
    column: with-previous
    agent: Developer
    mode: click
    delivers: either
"
    .to_owned()
}

/// [`default_as_0050_stored`] as migrations 0085 and 0128 rewrote it: its Delivery stage is the flow's `delivery:`
/// setting, the columns gone, and each stage and the delivery on its agent's model (`default`: no default model is set
/// in these databases), the agents gone (and their skill lists, which nothing reads).
fn default_as_0085_upgraded() -> String {
    let upgraded = otaq_core::flow::yaml::upgraded(&default_as_0050_stored()).expect("an old form");
    assert!(upgraded.contains("delivery:\n  delivers: either\n  mode: click\n  model: default\n"));
    assert!(
        !upgraded.contains("agent:") && !upgraded.contains("agents"),
        "{upgraded}"
    );
    assert!(!upgraded.contains("kind: delivery") && !upgraded.contains("column:"));
    upgraded
}

/// [`default_as_0085_upgraded`] as Otaq's rename of its skills wrote it after 0124: `otaq:work-ticket`,
/// `otaq:validate`, `otaq:open-pr` (tuq decision 075).
fn default_as_0124_renamed() -> String {
    let mut file = otaq_core::flow::yaml::read(&default_as_0085_upgraded()).unwrap();
    assert!(otaq_core::flow::skill_names::name_own_skills(&mut file));
    let renamed = otaq_core::flow::yaml::write(&file);
    assert!(
        renamed.contains("skill: otaq:work-ticket\n") && renamed.contains("skill: otaq:validate\n")
    );
    renamed
}

/// T-0412 (FLW-01, Q296): 0050 drops what M32's move-over and the old settings kept: the Validation, Validation
/// rounds and Auto-merge settings (global and per project), the move-over's record and the names it bound,
/// `agent_skills.stands_for`; it gives every project the default flow as version 1, and leaves everything else.
#[tokio::test]
async fn migration_0050_drops_the_old_settings_and_gives_each_project_its_flow() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 49).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at, settings_json)
         VALUES ('pn', 'pocket-notes', '/tmp/pocket-notes', 'NOTE', 'main', 1, 0,
                 '{\"validation\": true, \"validation_rounds\": 2, \"auto_merge\": \"all\", \"project_notes\": \"pnpm\"}')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO settings (key, value_json, updated_at)
         VALUES ('validation', 'false', 0), ('validation_rounds', '4', 0), ('auto_merge', '\"epic_children\"', 0),
                ('agents.moved_over', '{\"at\": 1}', 0), ('agents.flow_names', '{\"Developer\": \"d\"}', 0),
                ('theme', '\"dracula\"', 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, came_from, created_at, updated_at)
         VALUES ('v', 'Validator', 'default_preset', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agent_skills (agent_id, position, imported_id, name, original, imported_at, fingerprint,
                                   stands_for)
         VALUES ('v', 0, 'team-validate', 'team-validate', '/team/validate', 1, 'f', 'validate')",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    for key in [
        "validation",
        "validation_rounds",
        "auto_merge",
        "agents.moved_over",
        "agents.flow_names",
    ] {
        assert_eq!(store.setting(key).await.unwrap(), None, "{key}");
    }
    assert_eq!(
        store.setting("theme").await.unwrap().as_deref(),
        Some(r#"{"mode":"dark","light":"otaq-light","dark":"dracula"}"#),
        "a later migration turns the theme into a mode"
    );
    assert_eq!(
        project_json(&store, "NOTE").await,
        json!({"project_notes": "pnpm"})
    );
    // Migration 0078: the agents' skills are gone (an agent has none); 0128: the agents too (UX-65).
    assert!(!has_table(store.pool(), "agent_skills").await);
    assert!(!has_table(store.pool(), "agents").await);
    let versions = store.flow_versions("NOTE").await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].yaml, default_as_0085_upgraded());
    assert_eq!(versions[0].applied_by, otaq_core::flow::AppliedBy::Shipped);
    assert!(!versions[0].current);
    assert_eq!(versions[1].yaml, default_as_0124_renamed());
    assert_eq!(
        versions[1].applied_by,
        otaq_core::flow::AppliedBy::SkillRename
    );
    assert!(versions[1].current);
}

/// T-0405 (AGM-02, UX-65): a fresh install has no agents to apply; the default model waits for the first connected
/// tool, and Noyan starts on `default` until the user picks.
#[tokio::test]
async fn a_fresh_install_has_no_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let store = Store::open(&path).await.unwrap();
    assert_eq!(store.default_model().await.unwrap(), None);
    assert_eq!(
        store.noyan_starts_on().await.unwrap(),
        otaq_core::agents::NoyanStartsOn::default()
    );
    for gone in ["named_agents", "agents", "agents_before_0128"] {
        assert!(!has_table(store.pool(), gone).await, "{gone}");
    }
}

/// T-0433 (ASK-03, ASK-04): 0054 keeps the open proposals with no tool, lets a project hold several, goes on
/// numbering from where it was (numbers are never reused), and starts every project outside Flow setup.
#[tokio::test]
async fn migration_0054_keeps_the_proposals_and_their_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 53).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('pn', 'pocket-notes', '/tmp/pocket-notes', 'NOTE', 'main', 1, 0)",
    )
    .await;
    // Proposals 1 to 3 were opened; 2 is open, 1 and 3 were dropped (one open at a time).
    for id in [1, 3, 2] {
        exec(
            &pool,
            &format!(
                "INSERT INTO flow_proposals (id, project_id, yaml, source_json, proposed_by_json, created_at)
                 VALUES ({id}, 'pn', 'flow: []', '{{\"kind\": \"preset\", \"file\": \"x.yaml\"}}',
                         '{{\"by\": \"user\"}}', {id})"
            ),
        )
        .await;
        if id != 2 {
            exec(
                &pool,
                &format!("DELETE FROM flow_proposals WHERE id = {id}"),
            )
            .await;
        }
    }
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();
    let kept: Vec<(i64, Option<String>, String)> =
        sqlx::query_as("SELECT id, tool, proposed_by_json FROM flow_proposals")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(kept, [(2, None, "{\"by\": \"user\"}".to_owned())]);
    let next: i64 = sqlx::query_scalar(
        "INSERT INTO flow_proposals (project_id, tool, yaml, source_json, proposed_by_json, created_at)
         VALUES ('pn', 'opencode', 'flow: []', '{}', '{}', 4) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        next, 4,
        "a second open proposal of the project, the next number"
    );
    let since: Option<i64> =
        sqlx::query_scalar("SELECT flow_setup_since FROM projects WHERE key = 'NOTE'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(since, None);
}

/// T-0455 (PAU-01, PAU-03; d0112): migration 0057 starts every project unpaused and rebuilds `project_agents` so an
/// agent can be `paused`, keeping every row, column and the sessions and questions that point at it.
#[tokio::test]
async fn projects_start_unpaused_and_project_agents_can_be_paused() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 56).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, kind, title, state, created_by, created_at, updated_at)
         VALUES ('t40', 'p', 40, 'ticket', 'Wishlist', 'backlog', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO project_agents (id, project_id, name, name_source, tool, tool_session_id, model, state,
                                     first_request, limit_stopped, created_at, ended_at, closed_at, epic_id,
                                     agent_id, agent_name, model_ran, effort)
         VALUES ('a1', 'p', 'Import GitHub issues', 'agent', 'claude', 'c-agent', 'opus', 'ended_by_restart',
                 'Import the issues', 1, 3, 4, NULL, NULL, 'ag', 'Noyan', 'opus', 'high')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO sessions (id, project_id, kind, tool, tool_session_id, state, started_at, project_agent_id)
         VALUES ('s1', 'p', 'project_agent', 'claude', 'c-agent', 'ended', 5, 'a1')",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let paused: Option<i64> =
        sqlx::query_scalar("SELECT paused_since FROM projects WHERE id = 'p'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(paused, None);
    let rows = sqlx::query("SELECT * FROM project_agents ORDER BY id")
        .fetch_all(store.pool())
        .await
        .unwrap();
    let a1 = &rows[0];
    assert_eq!(
        (
            a1.get::<String, _>("name"),
            a1.get::<String, _>("state"),
            a1.get::<String, _>("agent_name"),
            a1.get::<String, _>("effort"),
            a1.get::<i64, _>("limit_stopped"),
        ),
        (
            "Import GitHub issues".to_owned(),
            "ended_by_restart".to_owned(),
            "Noyan".to_owned(),
            "high".to_owned(),
            1
        )
    );
    exec(
        store.pool(),
        "UPDATE project_agents SET state = 'paused' WHERE id = 'a1'",
    )
    .await;
    let session: Option<String> =
        sqlx::query_scalar("SELECT project_agent_id FROM sessions WHERE id = 's1'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(session.as_deref(), Some("a1"));
}

/// T-0491 (d0120): migration 0059 adds `tickets.merge_check_due` (off), keeping every row.
#[tokio::test]
async fn merge_check_due_starts_off() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 58).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, epic_id, child_number, kind, title, state, created_by,
                              created_at, updated_at)
         VALUES ('t402', 'p', 42, NULL, 0, 'ticket', 'Wishlist button', 'working', 'me', 1, 1)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let due: bool = sqlx::query_scalar("SELECT merge_check_due FROM tickets WHERE id = 't402'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert!(!due);
}

/// T-0517 (d0128, d0108; Q511): migration 0063 stores the Project agent role as `noyan`. An agent holding
/// `project-agent` holds `noyan` and its shipped skill reads `noyan`; its skills and the stage choices that name it
/// stay (the rebuild cascades nothing). Since migration 0088 that agent is the one Noyan uses, an app setting, and
/// agents have no role column.
#[tokio::test]
async fn the_project_agent_role_is_stored_as_noyan() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 62).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, kind, title, state, created_by, created_at, updated_at)
         VALUES ('t40', 'p', 40, 'ticket', 'Wishlist', 'backlog', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, instructions, tool, model, role, came_from, created_at, updated_at)
         VALUES ('ag', 'Noyan', 'Split small.', 'claude', 'opus', 'project-agent', 'agents_file', 1, 2),
                ('el', 'Epic lead', '', NULL, NULL, 'epic-lead', 'agents_file', 1, 1),
                ('dev', 'Developer', '', NULL, NULL, NULL, 'default_preset', 1, 1)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agent_skills (agent_id, position, shipped)
         VALUES ('ag', 0, 'project-agent'), ('ag', 1, 'flow'), ('dev', 0, 'work-ticket')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO ticket_stage_choices (ticket_id, stage_id, choice, agent_id, set_by, set_at)
         VALUES ('t40', 'dev', 'agent', 'ag', 'user', 3)",
    )
    .await;
    pool.close().await;

    let store = before_0128(&path).await;
    let agents: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, name, instructions FROM agents ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(
        agents,
        [
            ("ag".into(), "Noyan".into(), "Split small.".into()),
            ("dev".into(), "Developer".into(), String::new()),
            // Migration 0066: the `epic-lead` role is gone (d0133); the agent stays.
            ("el".into(), "Epic lead".into(), String::new()),
        ]
    );
    assert_eq!(store.noyan_agent_id().await.as_deref(), Some("ag"));
    assert!(!has_column(store.pool(), "agents", "role").await);
    // Migration 0078: the agents' skill lists are gone with their table.
    assert!(!has_table(store.pool(), "agent_skills").await);
    let choice: String =
        sqlx::query_scalar("SELECT agent_id FROM ticket_stage_choices WHERE ticket_id = 't40'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(choice, "ag");
}

/// T-0533 (d0133, d0059, d0108): migration 0066 removes the epic type and the lead. Epics, their children and their
/// leads go (no data is carried over); a ticket keeps its row, its External ID and its priority (never NULL again,
/// Normal for one that had none) and gets an empty Plan; the epic columns, the key aliases and the lead's tables are
/// gone; the `epic-lead` role is refused and its holder keeps its row without it.
#[tokio::test]
async fn one_card_drops_the_epic_type_and_the_lead() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 65).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, epic_id, child_number, kind, title, state, created_by,
                              created_at, updated_at, priority, external_id)
         VALUES ('t18', 'p', 18, NULL, 0, 'ticket', 'Checkout', 'backlog', 'me', 0, 0, 2, 'PAY-7'),
                ('t19', 'p', 19, NULL, 0, 'ticket', 'Cart', 'backlog', 'me', 0, 0, NULL, NULL),
                ('t40', 'p', 40, NULL, 0, 'epic', 'Wishlist', 'backlog', 'me', 0, 0, 3, 'PAY-123'),
                ('t401', 'p', 40, 't40', 1, 'ticket', 'Wishlist API', 'backlog', 'me', 0, 0, NULL, NULL)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO ticket_deps (ticket_id, depends_on_id) VALUES ('t19', 't18'), ('t18', 't401')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO project_agents (id, project_id, tool, state, created_at, epic_id)
         VALUES ('l40', 'p', 'claude', 'ended', 1, 't40'), ('pa', 'p', 'claude', 'ended', 2, NULL)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, instructions, role, came_from, created_at, updated_at)
         VALUES ('el', 'Epic lead', '', 'epic-lead', 'agents_file', 1, 1)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    // The External ID went later (migration 0091), so only the priority and the Plan are read here.
    let rows: Vec<(String, i64, String)> =
        sqlx::query_as("SELECT id, priority, plan FROM tickets ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(
        rows,
        [
            ("t18".into(), 2, String::new()),
            ("t19".into(), 3, String::new()),
        ]
    );
    let deps: Vec<(String, String)> =
        sqlx::query_as("SELECT ticket_id, depends_on_id FROM ticket_deps")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(deps, [("t19".to_owned(), "t18".to_owned())]);
    let agents: Vec<String> = sqlx::query_scalar("SELECT id FROM project_agents")
        .fetch_all(store.pool())
        .await
        .unwrap();
    assert_eq!(agents, ["pa"]);
    for column in [
        "epic_id",
        "child_number",
        "next_child_number",
        "kind",
        "epic_queue_mode",
        "epic_queue_mode_at",
        "joined_queue_by",
    ] {
        assert!(
            !has_column(store.pool(), "tickets", column).await,
            "{column}"
        );
    }
    for column in ["plan", "plan_by", "plan_at", "priority"] {
        assert!(
            has_column(store.pool(), "tickets", column).await,
            "{column}"
        );
    }
    assert!(!has_column(store.pool(), "project_agents", "epic_id").await);
    for column in [
        "lead_id",
        "lead_epic_id",
        "lead_state",
        "lead_reason",
        "lead_at",
    ] {
        assert!(
            !has_column(store.pool(), "human_questions", column).await,
            "{column}"
        );
    }
    for table in [
        "ticket_key_aliases",
        "lead_notes",
        "lead_stuck",
        "lead_suggestions",
    ] {
        assert!(!has_table(store.pool(), table).await, "{table}");
    }
    // The lead's agent kept its row (agents had no role at all since migration 0088), until 0128 dropped every agent.
    assert!(!has_table(store.pool(), "agents").await);
    let null = sqlx::query("UPDATE tickets SET priority = NULL WHERE id = 't18'")
        .execute(store.pool())
        .await;
    assert!(null.is_err(), "priority is never NULL");
    exec(
        store.pool(),
        "INSERT INTO sessions (id, project_id, kind, state, started_at) VALUES ('s', 'p', 'project', 'running', 0)",
    )
    .await;
    let lead_wake = sqlx::query(
        "INSERT INTO pending_deliveries (id, session_id, kind, text, created_at)
         VALUES ('d', 's', 'lead_wake', 'x', 0)",
    )
    .execute(store.pool())
    .await;
    assert!(lead_wake.is_err(), "the lead's deliveries are gone");
}

/// Agents run the app (T4, monorepos): migration 0071 moves each ticket's Run port to `app_ports` as app `app` (the one app every
/// project had) and leaves `tickets.run_port` empty; the agent port and the projects' settings are untouched.
#[tokio::test]
async fn migration_0071_moves_each_run_port_to_app_app() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 70).await;
    let settings = r#"{"run_command":"pnpm dev","open_url":"http://localhost:$PORT"}"#;
    exec(
        &pool,
        &format!(
            "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at, settings_json)
             VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0, '{settings}')"
        ),
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at,
                              agent_port, run_port)
         VALUES ('t1', 'p', 1, 'Price table', 'working', 'me', 0, 0, 4019, 4020),
                ('t2', 'p', 2, 'Cart', 'backlog', 'me', 0, 0, NULL, NULL)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();
    let moved: Vec<(String, String, i64)> =
        sqlx::query_as("SELECT ticket_id, app, port FROM app_ports ORDER BY ticket_id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(moved, [("t1".to_owned(), "app".to_owned(), 4020)]);
    let ports: Vec<(Option<i64>, Option<i64>)> =
        sqlx::query_as("SELECT agent_port, run_port FROM tickets ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(ports, [(Some(4019), None), (None, None)]);
    // 0130 moved the run command to the project's repo, unchanged (as JSON: the move writes its keys in order).
    let kept: String =
        sqlx::query_scalar("SELECT settings_json FROM project_repos WHERE project_id = 'p'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&kept).unwrap(),
        serde_json::from_str::<serde_json::Value>(settings).unwrap(),
        "settings are read as apps, never rewritten here"
    );
}

/// Noyan is intake only, and only the user skips a stage (T8): migration 0072 clears, on stages the ticket hasn't
/// started, every choice Noyan set on its own and every skip a ticket's agent set, each with a History event by Otaq.
/// The user's choices (an agent's `--by-user` one is stored as the user's), a ticket agent's agent picks and required
/// choices, and anything on a stage that has a run stay.
#[tokio::test]
async fn migration_0072_clears_the_choices_agents_may_no_longer_set() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 71).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'Price table', 'backlog', 'me', 0, 0),
                ('t2', 'p', 2, 'Cart', 'working', 'me', 0, 0),
                ('t3', 'p', 3, 'Wishlist', 'backlog', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, instructions, came_from, created_at, updated_at)
         VALUES ('quick', 'Quick developer', '', 'agents_file', 1, 1),
                ('strong', 'Strong validator', '', 'agents_file', 1, 1)",
    )
    .await;
    // SHOP-2 has started: Product spec ran, so did Dev, and QA (so the later clearing of agents' picks keeps its pick).
    exec(
        &pool,
        "INSERT INTO stage_runs (id, ticket_id, stage_id, kind, result, started_at)
         VALUES ('r1', 't2', 'spec', 'agent', 'done', 1), ('r2', 't2', 'dev', 'agent', NULL, 2),
                ('r3', 't2', 'qa', 'agent', NULL, 3)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO ticket_stage_choices (ticket_id, stage_id, choice, agent_id, set_by, by_name, reason, set_at)
         VALUES ('t1', 'spec', 'skip', NULL, 'project_agent', 'Noyan', 'small fix', 1),
                ('t1', 'dev', 'agent', 'quick', 'project_agent', 'Noyan', 'typo', 1),
                ('t2', 'spec', 'skip', NULL, 'project_agent', 'Noyan', 'small fix', 1),
                ('t2', 'validate', 'skip', NULL, 'agent', 'Developer', 'nothing to check', 3),
                ('t2', 'qa', 'agent', 'strong', 'agent', 'Developer', 'risky change', 3),
                ('t2', 'review', 'usual', NULL, 'agent', 'Developer', 'needs a look', 3),
                ('t3', 'spec', 'skip', NULL, 'user', NULL, NULL, 1),
                ('t3', 'validate', 'skip', NULL, 'user', NULL, NULL, 2)",
    )
    .await;
    // SHOP-1's skip was recorded when it was set, naming the stage; its Dev pick wasn't.
    exec(
        &pool,
        r#"INSERT INTO events (id, ticket_id, kind, actor, payload_json, at)
           VALUES ('e1', 't1', 'stage_choice_set', 'project-agent:pa',
                   '{"stage":"Product spec","stage_id":"spec","choice":"skip","from":null,"set_by":"project_agent","by":"Noyan","reason":"small fix"}', 1)"#,
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();
    let kept: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT ticket_id, stage_id, choice, set_by FROM ticket_stage_choices ORDER BY ticket_id, stage_id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let row = |t: &str, s: &str, c: &str, by: &str| (t.into(), s.into(), c.into(), by.into());
    assert_eq!(
        kept,
        [
            // t2's pick of another agent for QA went with migration 0128 (UX-72).
            row("t2", "review", "usual", "agent"),
            row("t2", "spec", "skip", "project_agent"),
            row("t3", "spec", "skip", "user"),
            row("t3", "validate", "skip", "user"),
        ]
    );
    let cleared: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT ticket_id, actor, payload_json FROM events WHERE kind = 'stage_choice_cleared'
         ORDER BY ticket_id, json_extract(payload_json, '$.stage_id')",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let cleared: Vec<(String, String, serde_json::Value)> = cleared
        .into_iter()
        .map(|(t, a, p)| (t, a, serde_json::from_str(&p).unwrap()))
        .collect();
    assert_eq!(
        cleared,
        [
            (
                "t1".into(),
                "otaq".into(),
                json!({"stage": "dev", "stage_id": "dev", "choice": "Quick developer",
                       "set_by": "project_agent", "by": "Noyan"})
            ),
            (
                "t1".into(),
                "otaq".into(),
                json!({"stage": "Product spec", "stage_id": "spec", "choice": "skip",
                       "set_by": "project_agent", "by": "Noyan"})
            ),
            (
                "t2".into(),
                "otaq".into(),
                json!({"stage": "validate", "stage_id": "validate", "choice": "skip",
                       "set_by": "agent", "by": "Developer"})
            ),
        ]
    );
    let data = otaq_core::data_dir::DataDir::new(path.parent().unwrap().join("home"));
    let board = otaq_core::board::Board::new(store.clone(), None, data);
    let history = board.history("SHOP-1").await.unwrap();
    let read = history
        .iter()
        .filter(|e| e.kind == otaq_core::board::tickets::EventKind::StageChoiceCleared)
        .count();
    assert_eq!(read, 2, "the History reads the cleared choices");
}

/// The agent in charge drops a piece (T10): migration 0073 rebuilds `helpers` so its status takes `dropped`. Every
/// row stays with its id, and a helper's question still points at it.
#[tokio::test]
async fn migration_0073_lets_a_helper_be_dropped_and_keeps_the_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 72).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 40, 'Wishlist', 'working', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO helpers (id, ticket_id, piece, title, branch, worktree, status, note, port, started_at, updated_at,
                              resume_prompt)
         VALUES ('h1', 't1', 1, 'Wishlist API', 'otaq/SHOP-40.1', '/wt/SHOP-40.1', 'merged', NULL, NULL, 1, 2, NULL),
                ('h3', 't1', 3, 'Wishlist page', 'otaq/SHOP-40.3', '/wt/SHOP-40.3', 'working', 'No empty state.',
                 4100, 1, 3, 'Carry on')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO human_questions (id, ticket_id, helper_id, helper_state, question, asked_at)
         VALUES ('q1', 't1', 'h3', 'with_in_charge', 'Keep the heart filled?', 4)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();
    type HelperRow = (String, String, Option<String>, Option<i64>, Option<String>);
    let rows: Vec<HelperRow> =
        sqlx::query_as("SELECT id, status, note, port, resume_prompt FROM helpers ORDER BY piece")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        [
            ("h1".into(), "merged".into(), None, None, None),
            (
                "h3".into(),
                "working".into(),
                Some("No empty state.".into()),
                Some(4100),
                Some("Carry on".into())
            ),
        ]
    );
    let asked: String = sqlx::query_scalar("SELECT helper_id FROM human_questions WHERE id = 'q1'")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(asked, "h3");
    exec(
        pool,
        "UPDATE helpers SET status = 'dropped' WHERE id = 'h3'",
    )
    .await;
    let refused = sqlx::query("UPDATE helpers SET status = 'gone' WHERE id = 'h3'")
        .execute(pool)
        .await;
    assert!(refused.is_err(), "the statuses are still checked");
    // Deleting the ticket still takes its helpers and their questions with it.
    exec(pool, "DELETE FROM tickets WHERE id = 't1'").await;
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM human_questions")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

/// "Done, nothing to merge": migration 0074 lets `tickets.outcome` and `reviews.action` take `done_without_merge`,
/// keeping every row (the Plan included) and still refusing an unknown value.
#[tokio::test]
async fn done_without_merge_is_a_stored_outcome_and_rows_stay() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 73).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, plan, plan_by, state, outcome, branch_name, created_by,
                              created_at, updated_at)
         VALUES ('t18', 'p', 18, 'Checkout API', '1. Piece', 'me', 'merged', 'merged', 'otaq/SHOP-18', 'me', 1, 1)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO reviews (id, ticket_id, round, action, at) VALUES ('r1', 't18', 1, 'approve_local', 2)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let row = store.ticket("t18").await.unwrap().unwrap();
    let repo_row = otaq_core::repos::tickets::one_of_ticket(store.pool(), "t18")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            row.plan.as_str(),
            row.outcome.as_deref(),
            repo_row.branch_name.as_deref()
        ),
        ("1. Piece", Some("merged"), Some("otaq/SHOP-18"))
    );
    exec(
        store.pool(),
        "UPDATE tickets SET outcome = 'done_without_merge' WHERE id = 't18'",
    )
    .await;
    exec(
        store.pool(),
        "INSERT INTO reviews (id, ticket_id, round, action, at) VALUES ('r2', 't18', 1, 'done_without_merge', 3)",
    )
    .await;
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM reviews WHERE ticket_id = 't18' ORDER BY at")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(actions, ["approve_local", "done_without_merge"]);
    assert!(
        sqlx::query("UPDATE tickets SET outcome = 'shipped' WHERE id = 't18'")
            .execute(store.pool())
            .await
            .is_err(),
        "an unknown outcome is still refused"
    );
}

/// tuq 001 (migration 0076): every comment's report becomes its attachment 1, with its name (a copied file's own,
/// "Pasted text" for pasted text), size, lines (text only) and kind; a comment without one has none; 0055's report
/// columns go; the board shows and opens the old report as before, and Delete removes it.
#[tokio::test]
async fn migration_0076_moves_each_report_into_the_comments_attachments() {
    let tmp = tempfile::tempdir().unwrap();
    let data = otaq_core::data_dir::DataDir::new(tmp.path().join("home"));
    std::fs::create_dir_all(data.root()).unwrap();
    let pool = database_at(&data.database_path(), 75).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t18', 'p', 18, 'Export orders as CSV', 'backlog', 'me', 1, 1)",
    )
    .await;
    sqlx::query(
        "INSERT INTO project_flows (project_id, version, yaml, applied_by, applied_at, current)
         VALUES ('p', 1, ?, 'shipped', 0, TRUE)",
    )
    .bind(naming::DEFAULT_FLOW_YAML)
    .execute(&pool)
    .await
    .unwrap();
    for (id, n, file, bytes, lines) in [
        (
            "c1",
            1,
            Some("reports/shop-web/SHOP-18/c1/test-run-login.md"),
            49152,
            2310,
        ),
        ("c2", 2, Some("reports/shop-web/SHOP-18/c2.txt"), 7, 2),
        (
            "c3",
            3,
            Some("reports/shop-web/SHOP-18/c3/Screen Shot.PNG"),
            120_000,
            40,
        ),
        ("c4", 4, None, 0, 0),
    ] {
        sqlx::query(
            "INSERT INTO ticket_comments (id, ticket_id, n, author_kind, author_name, body, report_file,
                                          report_bytes, report_lines, posted_at)
             VALUES (?, 't18', ?, 'user', 'me', 'Comment', ?, ?, ?, 1)",
        )
        .bind(id)
        .bind(n)
        .bind(file)
        .bind(file.map(|_| bytes))
        .bind(file.map(|_| lines))
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;
    // The old report's file, where 0055 put it.
    let old = data.root().join("reports/shop-web/SHOP-18/c1");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("test-run-login.md"), "2 failed\n").unwrap();

    let store = Store::open(&data.database_path()).await.unwrap();
    type Moved = (String, i64, String, String, String, i64, Option<i64>);
    let rows: Vec<Moved> = sqlx::query_as(
        "SELECT comment_id, n, file, name, kind, bytes, lines FROM comment_attachments ORDER BY comment_id",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    let moved = |id: &str, file: &str, name: &str, kind: &str, bytes: i64, lines: Option<i64>| {
        (
            id.to_owned(),
            1,
            file.to_owned(),
            name.to_owned(),
            kind.to_owned(),
            bytes,
            lines,
        )
    };
    assert_eq!(
        rows,
        [
            moved(
                "c1",
                "reports/shop-web/SHOP-18/c1/test-run-login.md",
                "test-run-login.md",
                "text",
                49152,
                Some(2310)
            ),
            moved(
                "c2",
                "reports/shop-web/SHOP-18/c2.txt",
                "Pasted text",
                "text",
                7,
                Some(2)
            ),
            moved(
                "c3",
                "reports/shop-web/SHOP-18/c3/Screen Shot.PNG",
                "Screen Shot.PNG",
                "image",
                120_000,
                None
            ),
        ]
    );
    for column in ["report_file", "report_bytes", "report_lines"] {
        assert!(
            !has_column(store.pool(), "ticket_comments", column).await,
            "{column} is gone"
        );
    }

    // The board shows the old comment's report as its attachment, and opens it.
    let board = otaq_core::board::Board::new(store, None, data.clone());
    let comments = board.ticket_comments("SHOP-18").await.unwrap().comments;
    assert_eq!(
        comments[0]
            .attachments
            .iter()
            .map(|a| (a.n, a.name.as_str(), a.bytes, a.lines))
            .collect::<Vec<_>>(),
        [(1, "test-run-login.md", 49152, Some(2310))]
    );
    assert!(comments[3].attachments.is_empty());
    let report = board.ticket_report("SHOP-18", 1, None).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&report.attachment.path).unwrap(),
        "2 failed\n"
    );
    // Deleting the ticket removes the old report too (d0060).
    board.delete_ticket("SHOP-18").await.unwrap();
    assert!(!old.exists());
}

/// Agents have no skills (T6): migration 0078 drops `agent_skills`, shipped and imported rows alike, with no carry-over
/// to a stage's `skill:`. Every agent keeps everything else: its name, instructions, model, effort, role, where it came
/// from and its mark.
#[tokio::test]
async fn migration_0078_drops_the_agents_skills_and_keeps_the_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 77).await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, instructions, tool, model, effort, role, came_from, mark_text, marked_at,
                             created_at, updated_at)
         VALUES ('ag', 'Noyan', 'Split small.', 'claude', 'opus', 'high', 'noyan', 'agents_file', NULL, NULL, 1, 2),
                ('val', 'Validator', 'Run the tests.', 'codex', NULL, NULL, NULL, 'default_preset',
                 'Model refused', 5, 1, 3)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agent_skills (agent_id, position, shipped, imported_id, name, original, imported_at, fingerprint)
         VALUES ('ag', 0, 'noyan', NULL, NULL, NULL, NULL, NULL),
                ('ag', 1, 'flow', NULL, NULL, NULL, NULL, NULL),
                ('val', 0, NULL, 'c1', 'team-validate', '/team/validate', 4, 'f')",
    )
    .await;
    pool.close().await;

    let store = before_0128(&path).await;
    assert!(!has_table(store.pool(), "agent_skills").await);
    type AgentRow = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        Option<String>,
        i64,
    );
    let agents: Vec<AgentRow> = sqlx::query_as(
        "SELECT name, instructions, tool, model, effort, came_from, mark_text, updated_at FROM agents
         ORDER BY id",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(
        agents,
        [
            (
                "Noyan".into(),
                "Split small.".into(),
                Some("claude".into()),
                Some("opus".into()),
                Some("high".into()),
                "agents_file".into(),
                None,
                2
            ),
            (
                "Validator".into(),
                "Run the tests.".into(),
                Some("codex".into()),
                None,
                None,
                "default_preset".into(),
                Some("Model refused".into()),
                3
            ),
        ]
    );
}

/// Otaq has no other tool to move work to: migration 0080 drops the stored setting per tool and the holds' and
/// sessions' columns about it, with no notice. A hold the user had sent elsewhere stays and waits for its own tool; a
/// session that ran elsewhere keeps its tool and model; History keeps its old lines.
#[tokio::test]
async fn migration_0080_drops_the_other_tool_settings_and_keeps_holds_sessions_and_history() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 79).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 40, 'Wishlist', 'held', 'me', 0, 0),
                ('t2', 'p', 39, 'Footer', 'working', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        r#"INSERT INTO settings (key, value_json, updated_at)
           VALUES ('agents.fallback', '{"claude": {"tool": "codex"}}', 0),
                  ('agents.default_model', '{"tool": "claude"}', 0)"#,
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agent_holds (id, ticket_id, project_id, role, reason, tool, model, agent_id, fallback_tool,
                                  fallback_held, fallback_asked, since, check_agent)
         VALUES ('h1', 't1', NULL, 'developer', 'tool_limit', 'claude', 'opus', NULL, 'claude', FALSE, TRUE, 7, '')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO sessions (id, project_id, ticket_id, kind, state, started_at, tool, model, fallback_from,
                               fallback_reason)
         VALUES ('s1', 'p', 't2', 'agent', 'running', 5, 'codex', 'gpt-5.5', 'claude', 'tool_limit')",
    )
    .await;
    exec(
        &pool,
        r#"INSERT INTO events (id, ticket_id, kind, actor, payload_json, at)
           VALUES ('e1', 't2', 'fallback_used', 'user',
                   '{"role": "developer", "tool": "codex", "model": "gpt-5.5", "from_tool": "claude", "reason": "tool_limit"}', 5)"#,
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();
    let keys: Vec<String> =
        sqlx::query_scalar("SELECT key FROM settings WHERE key LIKE 'agents.%' ORDER BY key")
            .fetch_all(pool)
            .await
            .unwrap();
    // No agent held the Noyan role, so there was no agent Noyan uses (migration 0088), and 0128 has no Noyan agent
    // to start Noyan on.
    assert_eq!(keys, ["agents.default_model"]);
    for (table, column) in [
        ("agent_holds", "fallback_tool"),
        ("agent_holds", "fallback_held"),
        ("agent_holds", "fallback_asked"),
        ("sessions", "fallback_from"),
        ("sessions", "fallback_reason"),
    ] {
        assert!(!has_column(pool, table, column).await, "{table}.{column}");
    }
    let holds = store.ticket_holds("t1").await.unwrap();
    assert_eq!(
        holds
            .iter()
            .map(|h| (h.reason.as_str(), h.tool.as_str(), h.since))
            .collect::<Vec<_>>(),
        [("tool_limit", "claude", 7)],
        "it waits for its own tool"
    );
    let session: (String, String) =
        sqlx::query_as("SELECT tool, model FROM sessions WHERE id = 's1'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(session, ("codex".into(), "gpt-5.5".into()));
    let kinds: Vec<String> = sqlx::query_scalar("SELECT kind FROM events WHERE ticket_id = 't2'")
        .fetch_all(pool)
        .await
        .unwrap();
    assert_eq!(kinds, ["fallback_used"], "History keeps its old line");
}

/// Only the user picks a stage's agent: migration 0082 clears, on stages the ticket hasn't started, every agent pick a
/// ticket's own agent set, each with a History event by Otaq. The user's picks, a ticket agent's required choice, and
/// a pick on a stage that has a run stay.
#[tokio::test]
async fn migration_0082_clears_the_agent_picks_of_ticket_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 81).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'Price table', 'working', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, instructions, came_from, created_at, updated_at)
         VALUES ('strong', 'Strong', '', 'agents_file', 1, 1), ('light', 'Light', '', 'agents_file', 1, 1)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO stage_runs (id, ticket_id, stage_id, kind, result, started_at)
         VALUES ('r1', 't1', 'dev', 'agent', NULL, 1)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO ticket_stage_choices (ticket_id, stage_id, choice, agent_id, set_by, by_name, reason, set_at)
         VALUES ('t1', 'dev', 'agent', 'light', 'agent', 'Spec writer', 'small fix', 1),
                ('t1', 'validate', 'agent', 'strong', 'agent', 'Developer', 'risky change', 2),
                ('t1', 'review', 'usual', NULL, 'agent', 'Developer', 'needs a look', 2),
                ('t1', 'security', 'agent', 'strong', 'user', NULL, NULL, 3)",
    )
    .await;
    exec(
        &pool,
        r#"INSERT INTO events (id, ticket_id, kind, actor, payload_json, at)
           VALUES ('e1', 't1', 'stage_choice_set', 'agent:SHOP-1',
                   '{"stage":"Validate","stage_id":"validate","choice":"Strong","from":null,"set_by":"agent","by":"Developer","reason":"risky change"}', 2)"#,
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();
    let kept: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT stage_id, choice, set_by FROM ticket_stage_choices ORDER BY stage_id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let row = |s: &str, c: &str, by: &str| (s.into(), c.into(), by.into());
    assert_eq!(
        kept,
        // The picks of another agent that 0082 kept went with migration 0128 (UX-72): only the required choice stays.
        [row("review", "usual", "agent")]
    );
    let cleared: Vec<(String, String)> = sqlx::query_as(
        "SELECT actor, payload_json FROM events WHERE kind = 'stage_choice_cleared'",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let cleared: Vec<(String, serde_json::Value)> = cleared
        .into_iter()
        .map(|(a, p)| (a, serde_json::from_str(&p).unwrap()))
        .collect();
    assert_eq!(
        cleared,
        [(
            "otaq".into(),
            json!({"stage": "Validate", "stage_id": "validate", "choice": "Strong", "set_by": "agent",
                   "by": "Developer"})
        )]
    );
}

/// A human check's choice that it happens reads "required" again: migration 0084 turns History's `choice` and `from`
/// of "you" into "required"; the `by` ("you", the user) and other events stay.
#[tokio::test]
async fn migration_0084_turns_a_stored_you_choice_into_required() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 83).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'Price table', 'working', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        r#"INSERT INTO events (id, ticket_id, kind, actor, payload_json, at)
           VALUES ('e1', 't1', 'stage_choice_set', 'user:me',
                   '{"stage":"Spec review","stage_id":"spec-review","choice":"skip","from":"you","set_by":"user","by":"you","reason":null}', 1),
                  ('e2', 't1', 'stage_choice_set', 'user:me',
                   '{"stage":"Spec review","stage_id":"spec-review","choice":"you","from":"skip","set_by":"user","by":"you","reason":null}', 2),
                  ('e3', 't1', 'comment_added', 'user:me', '{"choice":"you"}', 3)"#,
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let rows: Vec<(String,)> = sqlx::query_as("SELECT payload_json FROM events ORDER BY at")
        .fetch_all(store.pool())
        .await
        .unwrap();
    let payloads: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(p,)| serde_json::from_str(&p).unwrap())
        .collect();
    let read = |p: &serde_json::Value, k: &str| p[k].as_str().map(str::to_owned);
    assert_eq!(
        (read(&payloads[0], "choice"), read(&payloads[0], "from")),
        (Some("skip".into()), Some("required".into()))
    );
    assert_eq!(
        (read(&payloads[1], "choice"), read(&payloads[1], "from")),
        (Some("required".into()), Some("skip".into()))
    );
    assert_eq!(read(&payloads[1], "by"), Some("you".into()));
    assert_eq!(payloads[2], json!({"choice": "you"}));
}

/// Noyan's agent is one app setting, and agents have no role: migration 0088 makes the agent that held the Noyan role
/// the agent Noyan uses (the `agents.noyan` setting) and drops the role column. Every agent keeps everything else; a
/// database where no agent held the role gets no setting.
#[tokio::test]
async fn migration_0088_keeps_todays_noyan_agent_as_the_setting() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 87).await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, instructions, tool, model, effort, role, came_from, created_at, updated_at)
         VALUES ('noyan', 'Noyan', 'Keep tickets small.', NULL, NULL, NULL, NULL, 'agents_file', 1, 1),
                ('strong', 'Strong', 'Think hard.', 'claude', 'opus', 'high', 'noyan', 'you', 1, 2)",
    )
    .await;
    pool.close().await;

    let store = before_0128(&path).await;
    assert!(!has_column(store.pool(), "agents", "role").await);
    assert_eq!(
        store.noyan_agent_id().await.as_deref(),
        Some("strong"),
        "the agent that held the role, not the one called Noyan"
    );
    let strong: (String, String, Option<String>) =
        sqlx::query_as("SELECT name, instructions, effort FROM agents WHERE id = 'strong'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(
        strong,
        ("Strong".into(), "Think hard.".into(), Some("high".into()))
    );
    let agents: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agents")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(agents, 2);

    // No agent held the role: no setting.
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 87).await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, instructions, came_from, created_at, updated_at)
         VALUES ('dev', 'Developer', '', 'default_preset', 1, 1)",
    )
    .await;
    pool.close().await;
    let store = before_0128(&path).await;
    assert_eq!(store.noyan_agent_id().await, None);
}

/// Tickets have no External ID: migration 0091 drops the column and every ticket still loads. History forgets the
/// External ID's changes: an edit that changed only it goes, an edit that changed more keeps its other fields, and a
/// fix an agent made to a ticket it filed loses it from its fields the same way.
#[tokio::test]
async fn migration_0091_drops_the_external_id_and_its_history() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 84).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at, external_id)
         VALUES ('t1', 'p', 1, 'Price table', 'backlog', 'me', 0, 0, 'PAY-123'),
                ('t2', 'p', 2, 'Cart', 'backlog', 'me', 0, 0, NULL)",
    )
    .await;
    exec(
        &pool,
        r#"INSERT INTO events (id, ticket_id, kind, actor, payload_json, at)
           VALUES ('e1', 't1', 'updated', 'agent:SHOP-9',
                   '{"changes":[{"field":"external_id","after":"PAY-123"}]}', 1),
                  ('e2', 't1', 'updated', 'user:me',
                   '{"changes":[{"field":"title","before":"Prices","after":"Price table"},{"field":"external_id","before":"PAY-1","after":"PAY-123"}],"author":"me"}', 2),
                  ('e3', 't1', 'updated', 'user:me', '{"changes":[{"field":"priority","before":"3","after":"2"}]}', 3),
                  ('e4', 't2', 'fixed_created_ticket', 'agent:SHOP-2',
                   '{"ticket":"SHOP-1","change":"edited","fields":["external_id"]}', 4),
                  ('e5', 't2', 'fixed_created_ticket', 'agent:SHOP-2',
                   '{"ticket":"SHOP-1","change":"edited","fields":["title","external_id","priority"]}', 5),
                  ('e6', 't2', 'comment_added', 'user:me', '{"field":"external_id"}', 6)"#,
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    assert!(!has_column(store.pool(), "tickets", "external_id").await);
    let tickets: Vec<(String, String)> =
        sqlx::query_as("SELECT id, title FROM tickets ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(
        tickets,
        [
            ("t1".to_owned(), "Price table".to_owned()),
            ("t2".to_owned(), "Cart".to_owned())
        ]
    );
    let events: Vec<(String, String)> =
        sqlx::query_as("SELECT id, payload_json FROM events ORDER BY at")
            .fetch_all(store.pool())
            .await
            .unwrap();
    let events: Vec<(String, serde_json::Value)> = events
        .into_iter()
        .map(|(id, p)| (id, serde_json::from_str(&p).unwrap()))
        .collect();
    assert_eq!(
        events,
        [
            (
                "e2".to_owned(),
                json!({"changes": [{"field": "title", "before": "Prices", "after": "Price table"}], "author": "me"})
            ),
            (
                "e3".to_owned(),
                json!({"changes": [{"field": "priority", "before": "3", "after": "2"}]})
            ),
            (
                "e5".to_owned(),
                json!({"ticket": "SHOP-1", "change": "edited", "fields": ["title", "priority"]})
            ),
            ("e6".to_owned(), json!({"field": "external_id"})),
        ]
    );
}

/// Migration 0085: a flow's delivery is a setting of the flow, not a stage. Every stored flow version with a
/// Delivery stage is rewritten with its `delivery:`; a ticket that was in the Delivery stage (Review's Approved
/// section on the default flow) is in Review, its status kept (To deliver, PR open), its Delivery run ended; a
/// ticket elsewhere is left where it is.
#[tokio::test]
async fn migration_0085_makes_the_delivery_a_setting_and_puts_approved_tickets_in_review() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 84).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    sqlx::query(
        "INSERT INTO project_flows (project_id, version, yaml, applied_by, applied_at, current)
         VALUES ('p', 1, ?, 'shipped', 1, TRUE)",
    )
    .bind(default_as_0050_stored())
    .execute(&pool)
    .await
    .unwrap();
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, stage_id, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'Approved, to deliver', 'deliver', 'to_deliver', 'me', 0, 0),
                ('t2', 'p', 2, 'PR open', 'deliver', 'pr_open', 'me', 0, 0),
                ('t3', 'p', 3, 'Waiting for review', 'review', 'ready_for_review', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO stage_runs (id, ticket_id, stage_id, kind, result, started_at, ended_at)
         VALUES ('r1', 't1', 'review', 'you', 'passed', 1, 1)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO stage_runs (id, ticket_id, stage_id, kind, result, started_at)
         VALUES ('r2', 't1', 'deliver', 'delivery', NULL, 2)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();
    let tickets: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT id, state, stage_id FROM tickets ORDER BY number")
            .fetch_all(pool)
            .await
            .unwrap();
    let row = |id: &str, state: &str, stage: &str| (id.into(), state.into(), Some(stage.into()));
    assert_eq!(
        tickets,
        [
            row("t1", "to_deliver", "review"),
            row("t2", "pr_open", "review"),
            row("t3", "ready_for_review", "review"),
        ]
    );
    let runs: Vec<(String, Option<String>, bool)> = sqlx::query_as(
        "SELECT stage_id, result, ended_at IS NOT NULL FROM stage_runs WHERE ticket_id = 't1' ORDER BY rowid",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        runs,
        [
            ("review".into(), Some("passed".into()), true),
            ("deliver".into(), Some("done".into()), true),
        ],
        "the Delivery run ended; being delivered in Review opens no run"
    );
    let flow = store.current_flow("SHOP").await.unwrap().unwrap();
    assert_eq!(flow.yaml, default_as_0124_renamed());
    let file = flow.file().unwrap();
    assert_eq!(file.flow.stages.len(), 3);
    assert_eq!(
        file.flow.delivery.delivers,
        otaq_core::flow::Delivers::Either
    );
    store.close().await;

    // Opened again, nothing changes: the rewrite ran once, with the migration.
    let store = Store::open(&path).await.unwrap();
    assert_eq!(
        store.current_flow("SHOP").await.unwrap().unwrap().yaml,
        default_as_0124_renamed()
    );
}

/// The stored `theme` row after the migrations, as the settings read it, for a row stored before 0090 as `value`.
async fn theme_after_0090(value: &str) -> otaq_core::board::settings::ThemeSetting {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 84).await;
    sqlx::query(
        "INSERT INTO settings (key, value_json, updated_at)
         VALUES ('theme', ?, 0), ('notifications', 'false', 0)",
    )
    .bind(value)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT key, value_json FROM settings")
        .fetch_all(store.pool())
        .await
        .unwrap();
    let object: serde_json::Map<String, serde_json::Value> = rows
        .into_iter()
        .map(|(key, value)| (key, serde_json::from_str(&value).unwrap()))
        .collect();
    assert_eq!(object["notifications"], json!(false), "the other rows stay");
    serde_json::from_value(object["theme"].clone()).unwrap()
}

/// The theme becomes a mode with a light and a dark pick: migration 0090 makes a picked light theme the light pick
/// with the mode Light, a picked dark theme the dark pick with the mode Dark, and a setting still waiting for the OS
/// Match system with its two themes.
#[tokio::test]
async fn migration_0090_keeps_the_picked_theme_as_the_pick_of_its_kind() {
    use otaq_core::board::settings::{Theme, ThemeMode, ThemeSetting};
    let with = |mode, light, dark| ThemeSetting { mode, light, dark };
    assert_eq!(
        theme_after_0090("\"daylight\"").await,
        with(ThemeMode::Light, Theme::Daylight, Theme::OtaqDark)
    );
    assert_eq!(
        theme_after_0090(&format!("\"{}\"", naming::THEME_LIGHT)).await,
        with(ThemeMode::Light, Theme::OtaqLight, Theme::OtaqDark)
    );
    assert_eq!(
        theme_after_0090("\"tokyo-night\"").await,
        with(ThemeMode::Dark, Theme::OtaqLight, Theme::TokyoNight)
    );
    assert_eq!(
        theme_after_0090(r#"{"dark":"dracula","light":"rose-pine-dawn"}"#).await,
        with(ThemeMode::System, Theme::RosePineDawn, Theme::Dracula)
    );
}

/// Migration 0093: the Ready for Dev column goes. A ticket that waited there keeps its row (started, nothing begun for
/// it, no stage): it now waits at the top of its flow's first stage. A project that had folded the column forgets that
/// fold and keeps its others; a project without it is left as it was.
#[tokio::test]
async fn migration_0093_forgets_the_ready_for_dev_column_and_keeps_its_tickets_waiting() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 91).await;
    exec(
        &pool,
        r#"INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at, settings_json)
           VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0,
                   '{"view":{"folded_columns":["done","ready_for_dev","validate"],"fold_empty_columns":true}}'),
                  ('q', 'billing', '/tmp/billing', 'BILL', 'main', 3, 0, '{"view":{"folded_columns":["done"]}}')"#,
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'Checkout page', 'queued', 'me', 0, 0),
                ('t2', 'p', 2, 'Coupons', 'waiting_for_slot', 'me', 0, 0)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    assert_eq!(
        project_json(&store, "SHOP").await["view"],
        json!({"folded_columns": ["done", "validate"], "fold_empty_columns": true})
    );
    assert_eq!(
        project_json(&store, "BILL").await["view"],
        json!({"folded_columns": ["done"]})
    );
    let tickets: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT id, state, stage_id FROM tickets ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(
        tickets,
        [
            ("t1".to_owned(), "queued".to_owned(), None),
            ("t2".to_owned(), "waiting_for_slot".to_owned(), None)
        ]
    );
    let place = otaq_core::domain::Place::of(otaq_core::domain::Status::Queued, None, None);
    assert!(place.waits_to_begin());
}

/// A new user's first run is for a data folder without projects: migration 0111 counts one that already has projects
/// as past it (its first-run hints seen, its first approve reached, so the box for new work stays), and leaves an empty
/// one alone. No project waits in Flow setup afterwards.
#[tokio::test]
async fn migration_0111_counts_a_data_folder_with_projects_as_past_its_first_run() {
    use otaq_core::store::settings::Hint;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 108).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at,
                               flow_setup_since)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0, 5)",
    )
    .await;
    pool.close().await;
    let store = Store::open(&path).await.unwrap();
    assert_eq!(store.hints_seen().await.unwrap(), Hint::FIRST_RUN);
    assert!(store.first_approve().await.unwrap());
    let setup: Option<i64> = sqlx::query_scalar("SELECT flow_setup_since FROM projects")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(setup, None, "out of Flow setup");

    // A fresh data folder gets the first run.
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("otaq.db")).await.unwrap();
    assert_eq!(store.hints_seen().await.unwrap(), vec![]);
    assert!(!store.first_approve().await.unwrap());
}

/// A 0.2 flow naming Otaq's skills and the team's own (tuq decision 075).
const FLOW_0_2: &str = "agents:
  - name: Developer
    model: default
  - name: Checker
    model: default
flow:
  - id: spec
    name: Product spec
    kind: agent
    agent: Developer
    skill: product-spec
  - id: dev
    name: Dev
    kind: agent
    agent: Developer
    skill: work-ticket
  - id: validate
    name: Validate
    kind: check
    by: agent
    agent: Checker
    skill: validate
    rounds: 3
  - id: team
    name: Team check
    kind: check
    by: agent
    agent: Checker
    skill: team-validate
    rounds: 2
  - id: review
    name: Review
    kind: check
    by: you
delivery:
  delivers: either
  mode: click
  agent: Developer
  skill: open-pr
";

/// [`FLOW_0_2`] with Otaq's skills in their namespace.
fn flow_0_2_renamed() -> String {
    let own = |bare: &str| format!("skill: {}", otaq_core::skills::namespaced(bare).unwrap());
    FLOW_0_2
        .replace("skill: product-spec", &own("product-spec"))
        .replace("skill: work-ticket", &own("work-ticket"))
        .replace("skill: validate\n", &format!("{}\n", own("validate")))
        .replace("skill: open-pr", &own("open-pr"))
}

/// Tuq decisions 063, 075: on the first start of the version that names Otaq's skills `otaq:` and `tuq:`, every
/// project whose current flow names them bare gets one new version, applied by Otaq: `tuq:product-spec`,
/// `otaq:work-ticket`, `otaq:validate`, `otaq:open-pr`, the team's `team-validate` kept. Earlier versions stay as
/// stored; a project naming none of Otaq's skills gets no version; open proposals, waiting changes and a sent-back
/// ticket's skill are renamed in place. Opened again, nothing changes.
#[tokio::test]
async fn migration_0124_names_otaqs_skills_in_every_flow_once() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 123).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0),
                ('q', 'pocket-api', '/tmp/pocket-api', 'API', 'main', 1, 0)",
    )
    .await;
    let custom = FLOW_0_2
        .replace("skill: product-spec", "skill: my-spec")
        .replace("skill: work-ticket", "skill: my-work")
        .replace("skill: validate\n", "skill: my-check\n")
        .replace("skill: open-pr", "skill: my-pr");
    for (project, version, text, current) in [
        ("p", 1, default_as_0124_bare(), false),
        ("p", 2, FLOW_0_2.to_owned(), true),
        ("q", 1, custom.clone(), true),
    ] {
        sqlx::query(
            "INSERT INTO project_flows (project_id, version, yaml, applied_by, preset, applied_at, current)
             VALUES (?, ?, ?, 'user', NULL, 1, ?)",
        )
        .bind(project)
        .bind(version)
        .bind(text)
        .bind(current)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO flow_proposals (project_id, yaml, source_json, proposed_by_json, created_at)
         VALUES ('p', ?, '{}', '{}', 1)",
    )
    .bind(FLOW_0_2)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO flow_waiting (project_id, yaml, applied_by, changes_json, since)
         VALUES ('q', ?, 'user', '[]', 1)",
    )
    .bind(FLOW_0_2)
    .execute(&pool)
    .await
    .unwrap();
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, stage_id, state, created_by, created_at, updated_at,
                              resume_skill)
         VALUES ('t1', 'p', 1, 'Sent back', 'dev', 'queued', 'me', 0, 0, 'address-review'),
                ('t2', 'p', 2, 'Their own', 'dev', 'queued', 'me', 0, 0, 'my-fix')",
    )
    .await;
    pool.close().await;

    let renamed = flow_0_2_renamed();
    for _ in 0..2 {
        // Opened twice: the second time nothing changes, as the rename ran once, with the migration.
        let store = Store::open(&path).await.unwrap();
        let versions = store.flow_versions("SHOP").await.unwrap();
        let rows: Vec<(u32, otaq_core::flow::AppliedBy, bool)> = versions
            .iter()
            .map(|v| (v.version, v.applied_by, v.current))
            .collect();
        use otaq_core::flow::AppliedBy::{SkillRename, User};
        assert_eq!(
            rows,
            [(1, User, false), (2, User, false), (3, SkillRename, true)]
        );
        // Earlier versions stay as stored, but for their agents, each stage on its own model since 0128.
        let today =
            |text: &str| otaq_core::flow::yaml::upgraded(text).unwrap_or_else(|| text.to_owned());
        assert_eq!(
            versions[0].yaml,
            today(&default_as_0124_bare()),
            "earlier versions stay as stored"
        );
        assert_eq!(
            versions[1].yaml,
            today(FLOW_0_2),
            "earlier versions stay as stored"
        );
        assert_eq!(
            versions[2].file().unwrap(),
            otaq_core::flow::yaml::read(&renamed).unwrap()
        );
        assert!(versions[2].yaml.contains("skill: team-validate\n"));
        // A flow naming none of Otaq's skills keeps every name, and gets no version.
        let api = store.flow_versions("API").await.unwrap();
        assert_eq!(api.len(), 1);
        assert_eq!(api[0].yaml, today(&custom));
        let proposal: String = sqlx::query_scalar("SELECT yaml FROM flow_proposals")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(proposal, today(&renamed));
        let waiting: String = sqlx::query_scalar("SELECT yaml FROM flow_waiting")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(waiting, today(&renamed));
        let skills: Vec<Option<String>> =
            sqlx::query_scalar("SELECT resume_skill FROM tickets ORDER BY number")
                .fetch_all(store.pool())
                .await
                .unwrap();
        assert_eq!(
            skills,
            [
                Some(otaq_core::review::ADDRESS_REVIEW_SKILL.to_owned()),
                Some("my-fix".to_owned())
            ]
        );
        assert!(store.skills_namespaced_at().await.unwrap().is_some());
        store.close().await;
    }
}

/// The shipped default flow as a 0.2 project stored it: Otaq's skills by their bare names.
fn default_as_0124_bare() -> String {
    let mut text = naming::DEFAULT_FLOW_YAML.to_owned();
    for bare in ["work-ticket", "validate", "open-pr"] {
        text = text.replace(
            &format!("skill: {}\n", otaq_core::skills::own_name(bare)),
            &format!("skill: {bare}\n"),
        );
    }
    assert!(!text.contains(&format!("{}:", naming::PLUGIN_NAMESPACE)));
    text
}

/// SHOP's flow as stored at 0127: Dev and Security naming one agent (Rust developer), Validate naming Checker (on
/// `default`), the delivery naming Rust developer, with the file's own (older) copies of the agents, whose models the
/// stored agents override.
const SHOP_AT_0127: &str = "agents:
  - name: Rust developer
    model: default
  - name: Checker
    model: default
flow:
  - id: dev
    name: Dev
    kind: agent
    agent: Rust developer
    skill: otaq:work-ticket
  - id: validate
    name: Validate
    kind: check
    by: agent
    agent: Checker
    skill: otaq:validate
    rounds: 3
  - id: security
    name: Security
    kind: check
    by: agent
    agent: Rust developer
    skill: team-security
    rounds: 2
  - id: review
    name: Review
    kind: check
    by: you
delivery:
  delivers: pr
  mode: click
  agent: Rust developer
  skill: otaq:open-pr
";

/// A database at 0127 as the plan's check draws it: named agents with instructions, a shared agent on two stages, an
/// agent on `default` with a default model set, a ticket's override of a stage's agent, a skip, the agent Noyan uses,
/// holds, sessions, a stage run, a Noyan conversation, an open proposal and a waiting change naming agents.
async fn agents_at_0127(path: &Path) {
    let pool = database_at(path, 127).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agents (id, name, instructions, tool, model, effort, came_from, mark_text, marked_at, created_at,
                             updated_at)
         VALUES ('rust', 'Rust developer', 'No unwrap in library code.', 'claude', 'opus', 'high', 'you',
                 'Claude Code couldn''t run opus on SHOP-1', 5, 1, 1),
                ('checker', 'Checker', '', NULL, NULL, NULL, 'default_preset', NULL, NULL, 2, 2),
                ('noyan', 'Noyan', 'Keep tickets small.', 'codex', 'gpt-5.5', 'medium', 'agents_file', NULL, NULL,
                 3, 3),
                ('unused', 'Unused', 'Nobody runs me.', 'copilot', NULL, NULL, 'you', NULL, NULL, 4, 4)",
    )
    .await;
    exec(
        &pool,
        r#"INSERT INTO settings (key, value_json, updated_at)
           VALUES ('agents.noyan', '"noyan"', 0), ('agents.default_model', '{"tool": "claude", "model": "sonnet"}', 0)"#,
    )
    .await;
    sqlx::query(
        "INSERT INTO project_flows (project_id, version, yaml, applied_by, applied_at, current)
         VALUES ('p', 1, ?, 'user', 1, TRUE)",
    )
    .bind(SHOP_AT_0127)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO flow_waiting (project_id, yaml, applied_by, changes_json, since)
         VALUES ('p', ?, 'user', '[]', 1)",
    )
    .bind(SHOP_AT_0127.replace("    rounds: 2\n", "    rounds: 1\n"))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO flow_proposals (project_id, yaml, source_json, proposed_by_json, created_at)
           VALUES ('p', ?, '{"kind": "document"}', '{"by": "user"}', 1),
                  ('p', 'agents: []', '{"kind": "agents_file"}', '{"by": "user"}', 2)"#,
    )
    .bind(SHOP_AT_0127.replace("    rounds: 3\n", "    rounds: 4\n"))
    .execute(&pool)
    .await
    .unwrap();
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'Price table', 'working', 'me', 0, 0),
                ('t2', 'p', 2, 'Footer', 'held', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO ticket_stage_choices (ticket_id, stage_id, choice, agent_id, set_by, by_name, reason, set_at)
         VALUES ('t1', 'validate', 'agent', 'rust', 'user', NULL, NULL, 1),
                ('t1', 'security', 'skip', NULL, 'user', NULL, NULL, 2),
                ('t2', 'dev', 'usual', NULL, 'user', NULL, NULL, 3)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO agent_holds (id, ticket_id, role, reason, tool, model, agent_id, skill, since)
         VALUES ('h1', 't2', 'developer', 'tool_limit', 'claude', 'opus', 'rust', NULL, 7)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO sessions (id, project_id, ticket_id, kind, state, started_at, tool, model, effort, agent_id,
                               agent_name, model_ran)
         VALUES ('s1', 'p', 't1', 'agent', 'ended', 5, 'claude', 'opus', 'high', 'rust', 'Rust developer',
                 'claude-opus-5-5')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO project_agents (id, project_id, tool, model, state, created_at, agent_id, agent_name, effort)
         VALUES ('a1', 'p', 'codex', 'gpt-5.5', 'ended', 6, 'noyan', 'Noyan', 'medium')",
    )
    .await;
    pool.close().await;
}

/// UX-71…UX-74, migration 0128: a store at 0127 with named agents opens with every stage and the delivery carrying its
/// agent's model, effort and instructions as stored (an agent on `default` on the account's default model, `tool:model`,
/// so nothing changes; two stages naming one agent each with their own copy), and so do the waiting change and the open
/// proposal; the agents file's proposal goes; Noyan's agent becomes "Noyan starts on" (its model and effort; its
/// instructions dropped); a ticket's override of a stage's agent goes and its skip stays; holds, sessions, stage runs
/// and Noyan's conversations lose their agent's id, sessions keep their tool, model, effort and name; the agents go.
/// Once: a second start changes nothing.
#[tokio::test]
async fn migration_0128_moves_each_agent_onto_its_stages() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    agents_at_0127(&path).await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();
    let flow = store.current_flow("SHOP").await.unwrap().unwrap();
    let file = otaq_core::flow::yaml::read(&flow.yaml).unwrap();
    assert!(
        !flow.yaml.contains("agent:") && !flow.yaml.contains("agents"),
        "{}",
        flow.yaml
    );
    let rust = otaq_core::flow::WhoDoesIt {
        model: Some("claude:opus".into()),
        effort: Some("high".into()),
        instructions: Some("No unwrap in library code.".into()),
    };
    let who = |id: &str| file.flow.stage(id).unwrap().who.clone();
    assert_eq!(who("dev"), rust);
    assert_eq!(who("security"), rust, "each its own copy");
    assert_eq!(
        who("validate"),
        otaq_core::flow::WhoDoesIt::on("claude:sonnet"),
        "default: the default model as it was"
    );
    assert_eq!(who("review"), otaq_core::flow::WhoDoesIt::default());
    assert_eq!(file.flow.delivery.who, rust);
    assert_eq!(
        (flow.version, flow.applied_by),
        (1, otaq_core::flow::AppliedBy::User),
        "rewritten in place, not a new version"
    );
    // The waiting change and the open proposal the same way; the agents file's proposal is gone.
    let waiting: String =
        sqlx::query_scalar("SELECT yaml FROM flow_waiting WHERE project_id = 'p'")
            .fetch_one(pool)
            .await
            .unwrap();
    let waiting = otaq_core::flow::yaml::read(&waiting).unwrap();
    assert_eq!(waiting.flow.stage("dev").unwrap().who, rust);
    assert_eq!(waiting.flow.stage("security").unwrap().rounds, Some(1));
    let proposals: Vec<String> = sqlx::query_scalar("SELECT yaml FROM flow_proposals")
        .fetch_all(pool)
        .await
        .unwrap();
    let [proposal] = &proposals[..] else {
        panic!("{proposals:?}")
    };
    let proposal = otaq_core::flow::yaml::read(proposal).unwrap();
    assert_eq!(proposal.flow.stage("security").unwrap().who, rust);
    assert_eq!(proposal.flow.stage("validate").unwrap().rounds, Some(4));

    // Noyan starts on its agent's model and effort; its instructions are gone.
    assert_eq!(
        store.noyan_starts_on().await.unwrap(),
        otaq_core::agents::NoyanStartsOn {
            model: Some("codex:gpt-5.5".into()),
            effort: Some("medium".into()),
        }
    );
    assert_eq!(store.setting("agents.noyan").await.unwrap(), None);
    assert!(
        store
            .setting("agents.default_model")
            .await
            .unwrap()
            .is_some(),
        "the account's default model stays"
    );

    // The override goes, the skip and the usual choice stay.
    let choices: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT ticket_id, stage_id, choice FROM ticket_stage_choices ORDER BY ticket_id, stage_id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let row = |t: &str, s: &str, c: &str| (t.to_owned(), s.to_owned(), c.to_owned());
    assert_eq!(
        choices,
        [row("t1", "security", "skip"), row("t2", "dev", "usual")]
    );

    // No agent ids left; what History and the Session tab show stays.
    for (table, column) in [
        ("ticket_stage_choices", "agent_id"),
        ("agent_holds", "agent_id"),
        ("sessions", "agent_id"),
        ("stage_runs", "agent_id"),
        ("project_agents", "agent_id"),
    ] {
        assert!(!has_column(pool, table, column).await, "{table}.{column}");
    }
    for gone in ["agents", "agents_before_0128"] {
        assert!(!has_table(pool, gone).await, "{gone}");
    }
    let holds = store.ticket_holds("t2").await.unwrap();
    assert_eq!(
        holds
            .iter()
            .map(|h| (h.reason.as_str(), h.tool.as_str(), h.model.as_deref()))
            .collect::<Vec<_>>(),
        [("tool_limit", "claude", Some("opus"))]
    );
    let session: (String, String, String, String, String, Option<String>) = sqlx::query_as(
        "SELECT tool, model, effort, agent_name, model_ran, runs_for FROM sessions WHERE id = 's1'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        session,
        (
            "claude".into(),
            "opus".into(),
            "high".into(),
            "Rust developer".into(),
            "claude-opus-5-5".into(),
            None
        )
    );
    let conversation: (String, String, String) =
        sqlx::query_as("SELECT tool, model, effort FROM project_agents WHERE id = 'a1'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        conversation,
        ("codex".into(), "gpt-5.5".into(), "medium".into())
    );
    // A model's mark is on what it is about now: none moved, and the table is there for the next one.
    assert!(has_table(pool, "model_marks").await);

    // Once.
    let before = flow.yaml.clone();
    store.close().await;
    let store = Store::open(&path).await.unwrap();
    assert_eq!(
        store.current_flow("SHOP").await.unwrap().unwrap().yaml,
        before
    );
    assert_eq!(store.flow_versions("SHOP").await.unwrap().len(), 1);
}

/// Migration 0128: an agent only the stored flow's own `agents:` defines (no stored agent of that name) runs on the
/// file's model, a `default` there the account's default model; one neither defines falls back to the default model, so
/// the flow still reads. With no Noyan agent set, "Noyan starts on" stays `default`.
#[tokio::test]
async fn migration_0128_reads_an_agent_the_store_never_had() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 127).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 41, 0)",
    )
    .await;
    exec(
        &pool,
        r#"INSERT INTO settings (key, value_json, updated_at)
           VALUES ('agents.default_model', '{"tool": "codex"}', 0)"#,
    )
    .await;
    let yaml = "agents:
  - name: Spec writer
    instructions: Ask one question at a time.
    model: claude:haiku
  - name: Developer
    model: default
flow:
  - id: spec
    name: Spec
    kind: agent
    agent: Spec writer
  - id: dev
    name: Dev
    kind: agent
    agent: Developer
  - id: qa
    name: QA
    kind: check
    by: agent
    agent: Ghost
    rounds: 1
delivery:
  delivers: local
  mode: click
";
    sqlx::query(
        "INSERT INTO project_flows (project_id, version, yaml, applied_by, applied_at, current)
         VALUES ('p', 1, ?, 'user', 1, TRUE)",
    )
    .bind(yaml)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let flow = store.current_flow("SHOP").await.unwrap().unwrap();
    let file = otaq_core::flow::yaml::read(&flow.yaml).unwrap();
    let who = |id: &str| file.flow.stage(id).unwrap().who.clone();
    assert_eq!(
        who("spec"),
        otaq_core::flow::WhoDoesIt {
            model: Some("claude:haiku".into()),
            effort: None,
            instructions: Some("Ask one question at a time.".into()),
        }
    );
    assert_eq!(who("dev"), otaq_core::flow::WhoDoesIt::on("codex"));
    assert_eq!(who("qa"), otaq_core::flow::WhoDoesIt::on("codex"));
    assert_eq!(
        store.noyan_starts_on().await.unwrap(),
        otaq_core::agents::NoyanStartsOn::default()
    );
}

/// Migration 0129 (tuq decisions 119, 120; tech spec slot-between-stages): every ticket waiting before an Agent stage
/// waited the way it always did, so it reads as waiting to begin (`begin`); a ticket that doesn't wait has no kind,
/// and a missing one reads as `begin` too.
#[tokio::test]
async fn migration_0129_reads_every_waiting_ticket_as_waiting_to_begin() {
    use otaq_core::board::wait::WaitKind;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 128).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at)
         VALUES ('p', 'shop-web', '/tmp/shop-web', 'SHOP', 'main', 10, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'a', 'queued', 'me', 0, 0),
                ('t2', 'p', 2, 'b', 'waiting_for_slot', 'me', 0, 0),
                ('t3', 'p', 3, 'c', 'held', 'me', 0, 0),
                ('t4', 'p', 4, 'd', 'parent_closed', 'me', 0, 0),
                ('t5', 'p', 5, 'e', 'start_interrupted', 'me', 0, 0),
                ('t6', 'p', 6, 'f', 'working', 'me', 0, 0),
                ('t7', 'p', 7, 'g', 'backlog', 'me', 0, 0),
                ('t8', 'p', 8, 'h', 'ready_for_review', 'me', 0, 0)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let kinds: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT id, wait_kind FROM tickets ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    let begin = Some("begin".to_owned());
    assert_eq!(
        kinds,
        [
            ("t1".to_owned(), begin.clone()),
            ("t2".to_owned(), begin.clone()),
            ("t3".to_owned(), begin.clone()),
            ("t4".to_owned(), begin.clone()),
            ("t5".to_owned(), begin.clone()),
            ("t6".to_owned(), None),
            ("t7".to_owned(), None),
            ("t8".to_owned(), None),
        ]
    );
    for (_, kind) in &kinds {
        assert_eq!(WaitKind::stored(kind.as_deref()), WaitKind::Begin);
    }
    let row = store.ticket("t1").await.unwrap().unwrap();
    assert_eq!(row.wait_kind.as_deref(), Some("begin"));
}

/// several-repos piece 1 (tuq 121, 123, 137; tech spec "Repos become rows"): a store at 0129 with two projects, a
/// running ticket, one in Review with an approved head, one with its PR open and a Done one. Migration 0130 moves each
/// project into one repo row (named after its folder, at its path and base, with its repo settings) and each ticket
/// into one row on it, every value carried over; the single columns go, and the running ticket's worktree is still
/// the one its work reads.
#[tokio::test]
async fn migration_0130_moves_each_project_and_ticket_into_one_repo_row() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 129).await;
    let shop_settings = json!({
        "setup_command": "npm ci",
        "apps": [{"name": "app", "command": "npm start", "open_url": "http://localhost:$PORT"}],
        "env_files": [".env.local"],
        "merge_check": "npm test",
        "warm_builds": false,
        "project_notes": "Use pnpm",
        "env_vars": [{"name": "API", "value": "1"}],
        "let_finished_tickets_answer": false,
        "resource_create": "createdb x",
        "view": {"view": "board"}
    });
    sqlx::query(
        "INSERT INTO projects (id, name, repo_path, key, base_branch, next_ticket_number, created_at, settings_json)
         VALUES ('p1', 'Shop', '/code/shop-web', 'SHOP', 'main', 5, 1, ?),
                ('p2', 'Billing', 'C:\\code\\billing-api', 'BILL', 'develop', 2, 2, '{}')",
    )
    .bind(shop_settings.to_string())
    .execute(&pool)
    .await
    .unwrap();
    for project in ["p1", "p2"] {
        sqlx::query(
            "INSERT INTO project_flows (project_id, version, yaml, applied_by, applied_at, current)
             VALUES (?, 1, ?, 'user', 1, TRUE)",
        )
        .bind(project)
        .bind(naming::DEFAULT_FLOW_YAML)
        .execute(&pool)
        .await
        .unwrap();
    }
    let worktree = tmp.path().join("wt").join("shop-web").join("SHOP-1");
    std::fs::create_dir_all(&worktree).unwrap();
    exec(
        &pool,
        &format!(
            "INSERT INTO tickets (id, project_id, number, title, state, stage_id, created_by, created_at, updated_at,
                                  base_branch, branch_name, branch_locked, base_sha, worktree_path, agent_port,
                                  review_head_sha, approved_sha, approved_stage_id, approved_at, pr_url, pr_number,
                                  merge_commit_sha, outcome, started_at)
             VALUES
               ('t1', 'p1', 1, 'Running', 'working', 'dev', 'user', 1, 1,
                'main', 'otaq/SHOP-1', TRUE, 'aaa1', '{wt}', 4100, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 1),
               ('t2', 'p1', 2, 'In review', 'waiting_for_you', 'review', 'user', 1, 1,
                'main', 'otaq/SHOP-2', TRUE, 'bbb1', NULL, NULL, 'bbb9', 'bbb5', 'spec', 7, NULL, NULL, NULL, NULL, 1),
               ('t3', 'p1', 3, 'PR open', 'pr_open', 'review', 'user', 1, 1,
                'release/2.3', 'feature/SHOP-3', TRUE, 'ccc1', NULL, NULL, 'ccc9', NULL, NULL, NULL,
                'https://github.com/acme/shop-web/pull/481', 481, NULL, NULL, 1),
               ('t4', 'p1', 4, 'Done', 'merged', NULL, 'user', 1, 1,
                'main', 'otaq/SHOP-4', TRUE, 'ddd1', NULL, NULL, 'ddd9', NULL, NULL, NULL, NULL, NULL, 'ddd7',
                'merged', 1),
               ('t5', 'p2', 1, 'Backlog', 'backlog', NULL, 'user', 1, 1,
                'develop', NULL, FALSE, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
            wt = worktree.display()
        ),
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let pool = store.pool();

    // One repo per project, named after its folder (either OS's), at its path and base.
    let repos: Vec<(String, String, String, String, bool, String)> = sqlx::query_as(
        "SELECT project_id, name, path, base_branch, home, settings_json FROM project_repos ORDER BY project_id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(repos.len(), 2, "{repos:?}");
    assert_eq!(
        (
            repos[0].0.as_str(),
            repos[0].1.as_str(),
            repos[0].2.as_str(),
            repos[0].3.as_str(),
            repos[0].4
        ),
        ("p1", "shop-web", "/code/shop-web", "main", false)
    );
    assert_eq!(
        (
            repos[1].1.as_str(),
            repos[1].2.as_str(),
            repos[1].3.as_str()
        ),
        ("billing-api", "C:\\code\\billing-api", "develop")
    );
    // The settings split (137): what runs in the repo is the repo's, the rest stays the project's.
    let repo_settings: serde_json::Value = serde_json::from_str(&repos[0].5).unwrap();
    assert_eq!(
        repo_settings,
        json!({
            "setup_command": "npm ci",
            "apps": [{"name": "app", "command": "npm start", "open_url": "http://localhost:$PORT"}],
            "env_files": [".env.local"],
            "merge_check": "npm test",
            "warm_builds": false
        })
    );
    assert_eq!(
        project_json(&store, "SHOP").await,
        json!({
            "project_notes": "Use pnpm",
            "env_vars": [{"name": "API", "value": "1"}],
            "let_finished_tickets_answer": false,
            "resource_create": "createdb x",
            "view": {"view": "board"}
        })
    );
    assert_eq!(repos[1].5, "{}");

    // One row per ticket, on its project's repo, every value carried over.
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT tr.ticket_id || '|' || COALESCE(tr.base_branch, '-') || '|' || COALESCE(tr.branch_name, '-') || '|'
                || COALESCE(tr.base_sha, '-') || '|' || COALESCE(tr.review_head_sha, '-') || '|'
                || COALESCE(tr.approved_sha, '-') || '|' || COALESCE(tr.merge_commit_sha, '-') || '|'
                || COALESCE(tr.pr_url, '-') || '|' || COALESCE(tr.pr_number, '-') || '|'
                || COALESCE(tr.pr_state, '-') || '|' || tr.landed
         FROM ticket_repos tr JOIN project_repos r ON r.id = tr.repo_id
         JOIN tickets t ON t.id = tr.ticket_id AND t.project_id = r.project_id
         ORDER BY tr.ticket_id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            "t1|main|otaq/SHOP-1|aaa1|-|-|-|-|-|-|0",
            "t2|main|otaq/SHOP-2|bbb1|bbb9|bbb5|-|-|-|-|0",
            "t3|release/2.3|feature/SHOP-3|ccc1|ccc9|-|-|https://github.com/acme/shop-web/pull/481|481|open|0",
            "t4|main|otaq/SHOP-4|ddd1|ddd9|-|ddd7|-|-|-|1",
            "t5|develop|-|-|-|-|-|-|-|-|0",
        ]
    );
    let wt = worktree.display().to_string();
    let running_worktree: Option<String> =
        sqlx::query_scalar("SELECT worktree_path FROM ticket_repos WHERE ticket_id = 't1'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(running_worktree.as_deref(), Some(wt.as_str()));
    // The approval's stage and time stay the ticket's.
    let approved: (Option<String>, Option<i64>) =
        sqlx::query_as("SELECT approved_stage_id, approved_at FROM tickets WHERE id = 't2'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(approved, (Some("spec".to_owned()), Some(7)));

    // The single columns are gone, the other ticket columns kept.
    for (table, gone) in [
        ("projects", &["repo_path", "base_branch"][..]),
        (
            "tickets",
            &[
                "base_branch",
                "branch_name",
                "base_sha",
                "review_head_sha",
                "worktree_path",
                "pr_url",
                "pr_number",
                "merge_commit_sha",
                "approved_sha",
            ][..],
        ),
    ] {
        for column in gone {
            assert!(!has_column(pool, table, column).await, "{table}.{column}");
        }
    }
    let kept: (i64, Option<i64>, bool) =
        sqlx::query_as("SELECT agent_port, started_at, branch_locked FROM tickets WHERE id = 't1'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(kept, (4100, Some(1), true));

    // The board reads them back: the running ticket works in its worktree; the PR's base, link and number are there.
    let data = otaq_core::data_dir::DataDir::new(path.parent().unwrap().join("home"));
    let board = otaq_core::board::Board::new(store.clone(), None, data);
    let running = board.ticket("SHOP-1").await.unwrap();
    assert_eq!(running.worktree(), Some(wt.as_str()));
    assert_eq!(running.branch(), Some("otaq/SHOP-1"));
    assert_eq!(running.work.as_ref().and_then(|w| w.agent_port), Some(4100));
    let pr = board.ticket("SHOP-3").await.unwrap();
    assert_eq!(pr.base().branch(), "release/2.3");
    assert_eq!(
        pr.pr_url(),
        Some("https://github.com/acme/shop-web/pull/481")
    );
    assert_eq!(pr.flags.pr_number, Some(481));
    let settings = board.project_settings("SHOP").await.unwrap();
    assert_eq!(
        (
            settings.setup_command.as_str(),
            settings.project_notes.as_str(),
            settings.warm_builds
        ),
        ("npm ci", "Use pnpm", false)
    );
    let info = board.project_info_of("BILL").await.unwrap();
    let listed: Vec<(&str, &str)> = info
        .repos
        .iter()
        .map(|r| (r.name.as_str(), r.base_branch.as_str()))
        .collect();
    assert_eq!(listed, [("billing-api", "develop")]);

    // A second start changes nothing.
    let before: Vec<(String, String)> =
        sqlx::query_as("SELECT id, name FROM project_repos ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    store.close().await;
    let store = Store::open(&path).await.unwrap();
    let after: Vec<(String, String)> =
        sqlx::query_as("SELECT id, name FROM project_repos ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(after, before);
    store.close().await;
}

/// The rest of migration 0130 runs on the next start when the first was cut short after its SQL: the repo it made
/// has no name yet, and its project's settings are whole until then.
#[tokio::test]
async fn migration_0130s_rest_names_the_repo_on_the_next_start() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 129).await;
    exec(
        &pool,
        r#"INSERT INTO projects (id, name, repo_path, key, base_branch, created_at, settings_json)
           VALUES ('p', 'Shop', '/code/shop-web/', 'SHOP', 'main', 1, '{"setup_command":"make"}')"#,
    )
    .await;
    pool.close().await;
    // Only the SQL of 0130, as a start cut short leaves it.
    let pool = database_at(&path, 130).await;
    let unnamed: String = sqlx::query_scalar("SELECT name FROM project_repos")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(unnamed, "");
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let (name, settings): (String, String) =
        sqlx::query_as("SELECT name, settings_json FROM project_repos")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(name, "shop-web");
    assert_eq!(settings, r#"{"setup_command":"make"}"#);
    assert_eq!(project_json(&store, "SHOP").await, json!({}));
    store.close().await;
}

/// Migration 0131 (tuq 133; several-repos piece 2): a repo removed from its project is kept as a row, marked
/// removed. No repo was removed before it, so every repo stays its project's.
#[tokio::test]
async fn migration_0131_keeps_every_repo_its_projects() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 130).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, key, created_at) VALUES ('p', 'shop', 'SHOP', 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO project_repos (id, project_id, name, path, base_branch, position, created_at)
         VALUES ('r1', 'p', 'shop-web', '/code/shop-web', 'main', 0, 0),
                ('r2', 'p', 'backend', '/code/backend', 'main', 1, 0)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let removed: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT id, removed_at FROM project_repos ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(removed, [("r1".to_owned(), None), ("r2".to_owned(), None)]);
    let listed = otaq_core::repos::list(store.pool(), "p").await.unwrap();
    assert_eq!(listed.len(), 2);
    store.close().await;
}

/// Migration 0135 (several-repos; tuq 122, 129): every round's head, all of tickets with one repo row, becomes that
/// repo's entry in `heads_json`; `head_sha` stays. A round with no head keeps none.
#[tokio::test]
async fn migration_0135_records_each_rounds_head_in_its_one_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 134).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, key, created_at) VALUES ('p', 'shop', 'SHOP', 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO project_repos (id, project_id, name, path, base_branch, position, created_at)
         VALUES ('r1', 'p', 'shop-web', '/code/shop-web', 'main', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'Checkout', 'ready_for_review', 'me', 0, 0),
                ('t2', 'p', 2, 'Coupons', 'merged_into', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO ticket_repos (ticket_id, repo_id, branch_name) VALUES ('t1', 'r1', 'otaq/SHOP-1'),
                                                                        ('t2', 'r1', 'otaq/SHOP-2')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO validations (id, ticket_id, round, trigger, started_at, head_sha)
         VALUES ('v1', 't1', 1, 'agent', 0, 'abc'), ('v2', 't1', 2, 'agent', 1, NULL)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let rounds: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT id, head_sha, heads_json FROM validations ORDER BY id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(
        rounds,
        [
            (
                "v1".to_owned(),
                Some("abc".to_owned()),
                Some(r#"{"r1":"abc"}"#.to_owned())
            ),
            ("v2".to_owned(), None, None),
        ]
    );
    store.close().await;
}

/// Migration 0136 (several-repos; tuq 122, 136): a merge into another ticket's squash commit, its host with one repo
/// row, becomes that repo's entry in `commits_json`; `commit_sha` stays, and the rebuilt table still reads by host.
#[tokio::test]
async fn migration_0136_records_each_merges_squash_in_its_one_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("otaq.db");
    let pool = database_at(&path, 135).await;
    exec(
        &pool,
        "INSERT INTO projects (id, name, key, created_at) VALUES ('p', 'shop', 'SHOP', 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO project_repos (id, project_id, name, path, base_branch, position, created_at)
         VALUES ('r1', 'p', 'shop-web', '/code/shop-web', 'main', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO tickets (id, project_id, number, title, state, created_by, created_at, updated_at)
         VALUES ('t1', 'p', 1, 'Checkout', 'ready_for_review', 'me', 0, 0),
                ('t2', 'p', 2, 'Coupons', 'merged_into', 'me', 0, 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO ticket_repos (ticket_id, repo_id, branch_name) VALUES ('t1', 'r1', 'otaq/SHOP-1'),
                                                                        ('t2', 'r1', 'otaq/SHOP-2')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO merged_into (ticket_id, into_id, commit_sha, merged_at) VALUES ('t2', 't1', 'def', 5)",
    )
    .await;
    pool.close().await;

    let store = Store::open(&path).await.unwrap();
    let merged = otaq_core::store::merged_into::of_host(store.pool(), "t1")
        .await
        .unwrap();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].commit, "def");
    assert_eq!(merged[0].commits.of("r1"), Some("def"));
    assert_eq!(merged[0].merged_at, 5);
    store.close().await;
}
