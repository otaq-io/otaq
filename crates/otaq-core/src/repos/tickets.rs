//! A ticket's git state, one row per repo of its project (`ticket_repos`): its branch, worktree, base and base
//! commit, review and approved heads, merge commit and PR. Made with the ticket ([`insert_for_ticket_in`]).

use std::path::Path;

use sqlx::{FromRow, Sqlite, SqliteExecutor, Transaction};

use crate::git::Git;
use crate::store::StoreError;

/// A ticket's state in one repo, with the repo's name and checkout.
#[derive(Debug, Clone, Default, PartialEq, Eq, FromRow)]
pub struct TicketRepo {
    pub ticket_id: String,
    pub repo_id: String,
    /// The repo's name and the user's checkout (`project_repos`).
    pub name: String,
    pub path: String,
    /// The branch the ticket starts from and merges into in this repo (d0051).
    pub base_branch: Option<String>,
    pub branch_name: Option<String>,
    pub worktree_path: Option<String>,
    /// Where the ticket left its base.
    pub base_sha: Option<String>,
    pub review_head_sha: Option<String>,
    /// The head the user last approved (tuq 116).
    pub approved_sha: Option<String>,
    pub merge_commit_sha: Option<String>,
    pub pr_url: Option<String>,
    pub pr_number: Option<i64>,
    /// `open`, `merged` or `closed`; `None` without a PR.
    pub pr_state: Option<String>,
    /// Its work reached its target.
    pub landed: bool,
    /// When the repo was removed from the project (133); the ticket keeps its row there. `None` while it is the
    /// project's.
    pub repo_removed_at: Option<i64>,
    /// The branch the ticket's branch here is made from at its start, in place of its base: a follow-up's closed PR
    /// branch (tuq 136). It still merges into `base_branch`.
    pub start_from: Option<String>,
    /// On a partly merged ticket's row in a repo that didn't land: the ticket its Follow up filed (tuq 136).
    pub followed_up_by: Option<String>,
    /// That ticket's number in the project.
    pub follow_up_number: Option<i64>,
    /// The ticket's branch head here when its work landed by a local merge (the commit squashed); a head past it is
    /// work not landed yet (a home without a remote reworked after Push to PR, tuq 134). `None` otherwise.
    pub landed_head: Option<String>,
}

/// A single git value of a ticket's row in one repo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    BaseBranch,
    Branch,
    Worktree,
    BaseSha,
    ReviewHead,
    Approved,
    MergeCommit,
}

impl Field {
    fn column(self) -> &'static str {
        match self {
            Self::BaseBranch => "base_branch",
            Self::Branch => "branch_name",
            Self::Worktree => "worktree_path",
            Self::BaseSha => "base_sha",
            Self::ReviewHead => "review_head_sha",
            Self::Approved => "approved_sha",
            Self::MergeCommit => "merge_commit_sha",
        }
    }
}

const SELECT: &str = "SELECT tr.*, r.name, r.path, r.removed_at AS repo_removed_at,
    (SELECT f.number FROM tickets f WHERE f.id = tr.followed_up_by) AS follow_up_number
    FROM ticket_repos tr JOIN project_repos r ON r.id = tr.repo_id";

/// A ticket's rows, in its project's repo order. A repo removed from the project since the ticket started is still
/// among them (133): the ticket keeps working in it, or keeps its history there, and cleanup finds its worktree.
pub async fn of_ticket(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
) -> Result<Vec<TicketRepo>, StoreError> {
    let sql = format!("{SELECT} WHERE tr.ticket_id = ? ORDER BY r.position, r.created_at");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(ticket_id)
        .fetch_all(e)
        .await?)
}

/// Every row of a project's tickets, in repo order: for assembling a board.
pub async fn of_project(
    e: impl SqliteExecutor<'_>,
    project_id: &str,
) -> Result<Vec<TicketRepo>, StoreError> {
    let sql =
        format!("{SELECT} WHERE r.project_id = ? ORDER BY tr.ticket_id, r.position, r.created_at");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(project_id)
        .fetch_all(e)
        .await?)
}

/// The root of the room of a ticket with `rows` ([`crate::board::tickets::Ticket::room_root`]): where its sessions
/// start, once every repo has its worktree. A one-repo ticket's is its worktree.
pub fn room_root_of(rows: &[TicketRepo]) -> Option<String> {
    let worktrees: Option<Vec<&Path>> = rows
        .iter()
        .map(|r| r.worktree_path.as_deref().map(Path::new))
        .collect();
    crate::repos::room::root_of(&worktrees?).map(|root| root.display().to_string())
}

/// The root of `ticket_id`'s room ([`room_root_of`]), where its agent's and checkers' sessions start.
pub async fn room_root(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
) -> Result<Option<String>, StoreError> {
    Ok(room_root_of(&of_ticket(e, ticket_id).await?))
}

/// Each ticket's room root ([`room_root_of`]), by ticket id, for the tickets that have one.
pub async fn room_roots(
    e: impl SqliteExecutor<'_>,
) -> Result<std::collections::HashMap<String, String>, StoreError> {
    let sql = format!("{SELECT} ORDER BY tr.ticket_id, r.position, r.created_at");
    let rows: Vec<TicketRepo> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_all(e)
        .await?;
    let mut by_ticket: std::collections::HashMap<String, Vec<TicketRepo>> =
        std::collections::HashMap::new();
    for row in rows {
        by_ticket
            .entry(row.ticket_id.clone())
            .or_default()
            .push(row);
    }
    Ok(by_ticket
        .into_iter()
        .filter_map(|(ticket, rows)| Some((ticket, room_root_of(&rows)?)))
        .collect())
}

/// A ticket's row in one repo.
pub async fn row(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
) -> Result<Option<TicketRepo>, StoreError> {
    let sql = format!("{SELECT} WHERE tr.ticket_id = ? AND tr.repo_id = ?");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(ticket_id)
        .bind(repo_id)
        .fetch_optional(e)
        .await?)
}

/// A ticket's row while its project has one repo (every project until a second repo can be added): what callers that
/// work on one repo read, as [`crate::board::tickets::Ticket::one_repo`]. Work across repos goes over [`of_ticket`].
pub async fn one_of_ticket(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
) -> Result<Option<TicketRepo>, StoreError> {
    Ok(of_ticket(e, ticket_id).await?.into_iter().next())
}

/// Gives a new ticket a row in every repo of its project, at `base` (the ticket's pick) or each repo's base branch.
pub async fn insert_for_ticket_in(
    tx: &mut Transaction<'_, Sqlite>,
    ticket_id: &str,
    project_id: &str,
    base: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO ticket_repos (ticket_id, repo_id, base_branch)
         SELECT ?, id, COALESCE(?, base_branch) FROM project_repos WHERE project_id = ? AND removed_at IS NULL",
    )
    .bind(ticket_id)
    .bind(base)
    .bind(project_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Sets one value of a ticket's row in one repo (`None` clears it).
pub async fn set(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
    field: Field,
    value: Option<&str>,
) -> Result<(), StoreError> {
    let sql = format!(
        "UPDATE ticket_repos SET {} = ? WHERE ticket_id = ? AND repo_id = ?",
        field.column()
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(value)
        .bind(ticket_id)
        .bind(repo_id)
        .execute(e)
        .await?;
    Ok(())
}

/// Sets one value of a ticket's row in one repo only while it is `expected`: `false` when it changed meanwhile.
pub async fn set_if(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
    field: Field,
    value: Option<&str>,
    expected: &str,
) -> Result<bool, StoreError> {
    let column = field.column();
    let sql = format!(
        "UPDATE ticket_repos SET {column} = ? WHERE ticket_id = ? AND repo_id = ? AND {column} = ?"
    );
    let done = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(value)
        .bind(ticket_id)
        .bind(repo_id)
        .bind(expected)
        .execute(e)
        .await?;
    Ok(done.rows_affected() > 0)
}

/// Sets a ticket's review or approved head (or any commit field) in each repo `heads` names, to its commit there.
pub async fn set_heads(
    conn: &mut sqlx::SqliteConnection,
    ticket_id: &str,
    field: Field,
    heads: &super::Heads,
) -> Result<(), StoreError> {
    for head in heads.iter() {
        set(&mut *conn, ticket_id, &head.repo, field, Some(&head.sha)).await?;
    }
    Ok(())
}

/// Sets one value of a ticket's row while its project has one repo ([`one_of_ticket`]): what callers that work on
/// one repo write.
pub async fn set_one(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    field: Field,
    value: Option<&str>,
) -> Result<(), StoreError> {
    let sql = format!(
        "UPDATE ticket_repos SET {} = ? WHERE ticket_id = ? AND repo_id = (
             SELECT tr.repo_id FROM ticket_repos tr JOIN project_repos r ON r.id = tr.repo_id
             WHERE tr.ticket_id = ? ORDER BY r.position, r.created_at LIMIT 1)",
        field.column()
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(value)
        .bind(ticket_id)
        .bind(ticket_id)
        .execute(e)
        .await?;
    Ok(())
}

/// Sets one value in every row of a ticket: what concerns its whole folder (a removed room clears every worktree,
/// a Reopen every approval, a base the ticket picks every repo's base).
pub async fn set_all(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    field: Field,
    value: Option<&str>,
) -> Result<(), StoreError> {
    let sql = format!(
        "UPDATE ticket_repos SET {} = ? WHERE ticket_id = ?",
        field.column()
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(value)
        .bind(ticket_id)
        .execute(e)
        .await?;
    Ok(())
}

/// Records a ticket's start in one repo: its branch, base commit and worktree.
pub async fn set_started(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
    branch: &str,
    base_sha: &str,
    worktree: &str,
) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE ticket_repos SET branch_name = ?, base_sha = ?, worktree_path = ? WHERE ticket_id = ? AND repo_id = ?",
    )
    .bind(branch)
    .bind(base_sha)
    .bind(worktree)
    .bind(ticket_id)
    .bind(repo_id)
    .execute(e)
    .await?;
    Ok(())
}

/// Forgets what a failed start made in one repo: the worktree it made, and with a branch it deleted, the branch and
/// where it left its base.
pub async fn forget_made(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
    worktree: bool,
    branch_gone: bool,
) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE ticket_repos SET worktree_path = CASE WHEN ? THEN NULL ELSE worktree_path END,
                                 base_sha = CASE WHEN ? THEN NULL ELSE base_sha END,
                                 branch_name = CASE WHEN ? THEN NULL ELSE branch_name END
         WHERE ticket_id = ? AND repo_id = ?",
    )
    .bind(worktree)
    .bind(branch_gone)
    .bind(branch_gone)
    .bind(ticket_id)
    .bind(repo_id)
    .execute(e)
    .await?;
    Ok(())
}

/// Records the PR a delivery reported for one repo: open.
pub async fn set_pr(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
    url: &str,
    number: Option<i64>,
) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE ticket_repos SET pr_url = ?, pr_number = ?, pr_state = 'open' WHERE ticket_id = ? AND repo_id = ?",
    )
    .bind(url)
    .bind(number)
    .bind(ticket_id)
    .bind(repo_id)
    .execute(e)
    .await?;
    Ok(())
}

/// Records how a ticket's work in one repo ended: landed at `merge_commit` (or without one), or not landed.
pub async fn set_landed(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
    landed: bool,
    merge_commit: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE ticket_repos SET landed = ?, merge_commit_sha = ?,
                pr_state = CASE WHEN pr_state IS NULL THEN NULL WHEN ? THEN 'merged' ELSE pr_state END
         WHERE ticket_id = ? AND repo_id = ?",
    )
    .bind(landed)
    .bind(merge_commit)
    .bind(landed)
    .bind(ticket_id)
    .bind(repo_id)
    .execute(e)
    .await?;
    Ok(())
}

/// The ticket's branch head in a repo when its work landed there by a local merge ([`TicketRepo::landed_head`]).
pub async fn set_landed_head(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
    head: Option<&str>,
) -> Result<(), StoreError> {
    sqlx::query("UPDATE ticket_repos SET landed_head = ? WHERE ticket_id = ? AND repo_id = ?")
        .bind(head)
        .bind(ticket_id)
        .bind(repo_id)
        .execute(e)
        .await?;
    Ok(())
}

/// Records a ticket's PR in one repo as closed without a merge.
pub async fn set_pr_closed(
    e: impl SqliteExecutor<'_>,
    ticket_id: &str,
    repo_id: &str,
) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE ticket_repos SET pr_state = 'closed' WHERE ticket_id = ? AND repo_id = ? AND pr_state IS NOT NULL",
    )
    .bind(ticket_id)
    .bind(repo_id)
    .execute(e)
    .await?;
    Ok(())
}

/// The ticket of a project whose work in some repo landed as `merge_commit`.
pub async fn ticket_with_merge_commit(
    e: impl SqliteExecutor<'_>,
    project_id: &str,
    merge_commit: &str,
) -> Result<Option<String>, StoreError> {
    Ok(sqlx::query_scalar(
        "SELECT tr.ticket_id FROM ticket_repos tr JOIN project_repos r ON r.id = tr.repo_id
         WHERE r.project_id = ? AND tr.merge_commit_sha = ? LIMIT 1",
    )
    .bind(project_id)
    .bind(merge_commit)
    .fetch_optional(e)
    .await?)
}

/// Whether a ticket has a branch or a worktree in any repo: it has been worked on.
pub async fn has_work(e: impl SqliteExecutor<'_>, ticket_id: &str) -> Result<bool, StoreError> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM ticket_repos WHERE ticket_id = ? AND (branch_name IS NOT NULL OR worktree_path IS NOT NULL)
         LIMIT 1",
    )
    .bind(ticket_id)
    .fetch_optional(e)
    .await?;
    Ok(found.is_some())
}

/// The repos a ticket changed so far (123): those whose worktree has commits beyond the ticket's base commit or
/// uncommitted files, or, without a worktree any more, whose branch has commits beyond it. Asked of git every time,
/// never stored.
pub async fn changed(
    e: impl SqliteExecutor<'_>,
    git: &Git,
    ticket_id: &str,
) -> Result<Vec<TicketRepo>, StoreError> {
    let rows = of_ticket(e, ticket_id).await?;
    let mut out = Vec::new();
    for row in &rows {
        if row_changed(git, row, &nested_in(row, &rows)).await {
            out.push(row.clone());
        }
    }
    Ok(out)
}

/// The other rows' worktrees inside `row`'s, as paths relative to it: a home's worktree holds the room's other repos
/// (tuq 121), which are never the home's own changes.
pub(crate) fn nested_in(row: &TicketRepo, rows: &[TicketRepo]) -> Vec<String> {
    let Some(at) = row.worktree_path.as_deref().map(Path::new) else {
        return Vec::new();
    };
    rows.iter()
        .filter(|other| other.repo_id != row.repo_id)
        .filter_map(|other| other.worktree_path.as_deref())
        .filter_map(|w| Path::new(w).strip_prefix(at).ok())
        .filter(|rel| !rel.as_os_str().is_empty())
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .collect()
}

/// Whether one repo of a ticket changed: commits beyond its base, or uncommitted files outside `nested` (the other
/// repos' worktrees inside this one, [`nested_in`]). Git that can't be read reads as unchanged; [`row_changed_read`]
/// tells it apart.
pub(crate) async fn row_changed(git: &Git, row: &TicketRepo, nested: &[String]) -> bool {
    row_changed_read(git, row, nested).await.unwrap_or(false)
}

/// [`row_changed`], with git's error when it couldn't say: what the merge and its dialog read
/// ([`crate::board::Board::landing`]), so neither guesses.
pub(crate) async fn row_changed_read(
    git: &Git,
    row: &TicketRepo,
    nested: &[String],
) -> Result<bool, crate::git::GitError> {
    let Some(base) = row.base_sha.as_deref() else {
        return Ok(false);
    };
    if let Some(worktree) = row.worktree_path.as_deref().map(Path::new)
        && worktree.is_dir()
    {
        let ahead = git
            .run(worktree, &["rev-list", "--count", &format!("{base}..HEAD")])
            .await
            .map(|n| n.trim() != "0");
        let excluded: Vec<String> = nested.iter().map(|n| format!(":(exclude){n}")).collect();
        let mut args = vec!["status", "--porcelain"];
        if !excluded.is_empty() {
            args.push("--");
            args.push(".");
            args.extend(excluded.iter().map(String::as_str));
        }
        let dirty = git.run(worktree, &args).await.map(|s| !s.trim().is_empty());
        // Either one changed is enough; git's error only when neither could say yes.
        return match (ahead, dirty) {
            (Ok(true), _) | (_, Ok(true)) => Ok(true),
            (Err(e), _) | (_, Err(e)) => Err(e),
            _ => Ok(false),
        };
    }
    let Some(branch) = row.branch_name.as_deref() else {
        return Ok(false);
    };
    Ok(git
        .run(
            Path::new(&row.path),
            &[
                "rev-list",
                "--count",
                &format!("{base}..refs/heads/{branch}"),
            ],
        )
        .await?
        .trim()
        != "0")
}
