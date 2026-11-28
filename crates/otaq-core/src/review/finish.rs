//! Done cleanup (REC-05; d0018, d0035, d0026): when a ticket reaches Done (Local merge, Close ticket, later Mark
//! merged), pure bookkeeping follows without asking, because the user's click finished it: its agent session
//! and a delivery session (the message writer's) end, its **ports return to the pool**, its worktree is **removed when clean** (the branch is kept), and a
//! worktree with uncommitted changes is **kept** and flagged for the Cleanup view. A clean one's gitignored files
//! are first kept as the project's warm build (WRM-03, `warm::keep`), unless they were freed at Review already
//! (M19-c, [`TicketEnv::release`](crate::ticket_env::TicketEnv::release)). Then the ticket's resources are
//! removed, and after a merge the project's template is refreshed (M19-d,
//! [`TicketEnv::release_resources`](crate::ticket_env::TicketEnv::release_resources)). Run and Shell (M9) stop
//! through the [`on_ticket_finished`](super::Review::on_ticket_finished) hook.
//!
//! **Only on Merged or Closed** (STG-11, d0108): a ticket stays in its Delivery stage until it is delivered, and
//! keeps its worktree there (To deliver, PR open: a Send back with PR comments works in it again). Entering a human
//! check or the Delivery only frees the build ([`crate::ticket_env::free`]).
//!
//! **Tickets merged into it land with it**: when the finished ticket counts as merged (Done · Merged, or Done without a
//! merge), every ticket still waiting as Merged into it becomes Done the same way, with a History line "Landed with
//! SHOP-18", and gets its own cleanup here, which lands the tickets merged into *it* in turn. Every way to Merged (Local
//! merge, the automatic Delivery, Mark merged, Done) runs this cleanup, so none of them repeats it. The callers then
//! start the waiting tickets ([`crate::scheduler::Scheduler::on_parent_merged`]), which also counts the tickets that
//! landed with the parent.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use super::Review;
use crate::board::tickets::Ticket;
use crate::board::{BoardError, Refusal};
use crate::domain::{Actor, Status, TicketKey};
use crate::session::SessionKind;

/// A finished ticket, for the hooks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedTicket {
    pub id: String,
    pub key: TicketKey,
    /// The status it finished in (Merged, Closed · not merged).
    pub status: Status,
}

/// Called for every finished ticket (Run stops with a toast and the Shell closes, M9). The cleanup waits for the
/// returned future before it frees the ports and removes the worktree, so nothing still runs in them.
pub type FinishedHook =
    Arc<dyn Fn(&FinishedTicket) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// What the cleanup did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cleanup {
    pub session_stopped: bool,
    pub worktree_removed: bool,
    /// The worktree was kept: these files aren't committed.
    pub kept_dirty: Vec<String>,
}

impl Review {
    /// Registers a hook run for every ticket that reaches Done.
    pub fn on_ticket_finished(&self, hook: FinishedHook) {
        self.inner
            .finished_hooks
            .lock()
            .expect("finished hooks")
            .push(hook);
    }

    /// The cleanup after Done (REC-05); also used by Close ticket. A ticket that counts as merged then lands the
    /// tickets merged into it (see the module), even when its own cleanup failed.
    pub async fn finish(&self, ticket: &Ticket) -> Result<Cleanup, BoardError> {
        if ticket.status == Status::Merged {
            // The first ticket approved into Done closes a new user's first run: the box for new work shows from now. (Approve
            // & open PR counts too, at its confirm.)
            if let Err(e) = self.inner.board.store().reach_first_approve().await {
                tracing::warn!(error = %e, "couldn't remember the first approve");
            }
        }
        let cleanup = self.cleanup(ticket).await;
        if ticket.status == Status::Merged {
            Box::pin(self.land_merged_in(ticket)).await;
        }
        cleanup
    }

    /// Lands every ticket still waiting as Merged into `host`, which just counted as merged, and runs its cleanup
    /// (its worktree is already gone and its branch stays). A ticket that can't land is logged and stays Merged into.
    async fn land_merged_in(&self, host: &Ticket) {
        let board = &self.inner.board;
        let waiting = match board.waiting_in(host).await {
            Ok(waiting) => waiting,
            Err(e) => {
                tracing::warn!(host = %host.key, error = %e, "can't list the tickets merged into it");
                return;
            }
        };
        for ticket in waiting {
            // The user landed the host (the automatic Delivery runs as the user too).
            let actor = Actor::current_user();
            match board.record_landed_with(&ticket, host, &actor).await {
                Ok(landed) => {
                    if let Err(e) = self.finish(&landed).await {
                        tracing::warn!(ticket = %landed.key, error = %e, "Done cleanup failed");
                    }
                }
                Err(e) => {
                    tracing::warn!(ticket = %ticket.key, host = %host.key, error = %e, "can't land it with its host");
                }
            }
        }
    }

    async fn cleanup(&self, ticket: &Ticket) -> Result<Cleanup, BoardError> {
        let inner = &self.inner;
        let mut cleanup = Cleanup::default();
        // The agent's session, and a delivery session (the message writer's): nothing keeps running for a finished
        // ticket, nor holds its worktree while it is removed.
        for kind in [SessionKind::Agent, SessionKind::Delivery] {
            if let Some(session) = inner.sessions.running_of(&ticket.id, kind) {
                inner
                    .sessions
                    .stop(&session.id)
                    .await
                    .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
                cleanup.session_stopped = true;
            }
        }
        let finished = FinishedTicket {
            id: ticket.id.clone(),
            key: ticket.key.clone(),
            status: ticket.status,
        };
        let hooks = inner.finished_hooks.lock().expect("finished hooks").clone();
        for hook in hooks {
            hook(&finished).await;
        }
        inner
            .ports
            .free(&ticket.id)
            .await
            .map_err(|e| BoardError::refused(Refusal::SessionEnded, e.to_string()))?;
        let has_room = ticket
            .worktrees()
            .iter()
            .any(|(_, w)| PathBuf::from(w).is_dir());
        // The room's result waits until the resources are released: a room that couldn't be handled (a git error) is
        // no reason to leave the ticket's resources behind unlisted.
        let worktree_done = async {
            if !has_room {
                return Ok(());
            }
            let board = &inner.board;
            let git = board.git()?;
            let project = board.project(ticket.key.project.as_str()).await?;
            let room = crate::repos::room::ticket_room(
                board.store().pool(),
                inner.ticket_env.data(),
                &project,
                &ticket.id,
                &ticket.key.to_string(),
            )
            .await?;
            // Every repo's worktree, or none: a room with uncommitted files in any repo is kept whole.
            let dirty = room_uncommitted(git, &room).await?;
            if dirty.is_empty() {
                // Each repo's build goes to its stock first unless it was freed at Review (WRM-03, M19-c); never a
                // reason for Done to fail. Then the room goes and the build state is reset.
                inner.ticket_env.release(ticket, &project, &room).await?;
                cleanup.worktree_removed = true;
            } else {
                sqlx::query("UPDATE tickets SET worktree_kept = TRUE WHERE id = ?")
                    .bind(&ticket.id)
                    .execute(board.store().pool())
                    .await?;
                tracing::info!(ticket = %ticket.key, files = dirty.len(), "worktree kept: uncommitted changes");
                cleanup.kept_dirty = dirty;
            }
            Ok::<_, BoardError>(())
        }
        .await;
        // Then its resources (d0087), worktree removed or kept: Remove, and after a merge the Template refresh.
        let released = inner.ticket_env.release_resources(ticket).await;
        worktree_done?;
        released?;
        Ok(cleanup)
    }
}

/// The uncommitted files in a ticket's room, every repo's: a one-repo room's as git lists them, a several-repo
/// room's under each repo's name (`backend/src/a.rs`). Inside a home, the other repos' worktrees are left out
/// ([`crate::repos::room::Room::nested_in`]), so each file is listed once, under its own repo.
pub(crate) async fn room_uncommitted(
    git: &crate::git::Git,
    room: &crate::repos::room::Room,
) -> Result<Vec<String>, BoardError> {
    let mut dirty = Vec::new();
    for in_room in &room.repos {
        if !in_room.worktree.is_dir() {
            continue;
        }
        let nested = room.nested_in(in_room);
        let files: Vec<String> = git
            .uncommitted_files(&in_room.worktree)
            .await?
            .into_iter()
            .filter(|f| {
                let f = f.trim_end_matches('/');
                !nested
                    .iter()
                    .any(|n| n == f || f.starts_with(&format!("{n}/")))
            })
            .collect();
        match room.is_one_repo() {
            true => dirty.extend(files),
            false => dirty.extend(
                files
                    .into_iter()
                    .map(|f| format!("{}/{f}", in_room.repo.name)),
            ),
        }
    }
    Ok(dirty)
}

/// Removes every worktree of a ticket's room, inside ones first ([`remove_worktree`] each, through its repo), then a
/// several-repo room's folder ([`crate::repos::room::remove_room_folder`]); then, in a several-repo room, deletes the
/// ticket's branch in each repo it never committed on ([`drop_unchanged_branches`]). The branches with work stay.
pub(crate) async fn remove_room(
    git: &crate::git::Git,
    board: &crate::board::Board,
    data: &crate::data_dir::DataDir,
    ticket_id: &str,
    room: &crate::repos::room::Room,
) -> Result<(), BoardError> {
    for in_room in room.removal_order() {
        if in_room.worktree.is_dir() {
            remove_worktree(git, Path::new(&in_room.repo.path), &in_room.worktree).await?;
        }
    }
    crate::repos::room::remove_room_folder(data, room);
    prune_room(git, room).await;
    drop_unchanged_branches(git, board, ticket_id, room).await;
    Ok(())
}

/// In a several-repo room, `git worktree prune` in each repo once the room is gone: a worktree whose folder went
/// before its repo removed it (a crash, a folder deleted by hand) leaves no prunable record, and its branch no longer
/// shows as checked out. A one-repo room is removed as today. Never fails: a prune that fails is logged.
async fn prune_room(git: &crate::git::Git, room: &crate::repos::room::Room) {
    if room.is_one_repo() {
        return;
    }
    for in_room in &room.repos {
        if let Err(e) = git
            .run(Path::new(&in_room.repo.path), &["worktree", "prune"])
            .await
        {
            tracing::warn!(repo = %in_room.repo.name, error = %e, "can't prune the room's worktree records");
        }
    }
}

/// In a several-repo room, deletes the ticket's branch in each repo it never committed on (still at the ticket's
/// base commit), so unchanged repos leave nothing behind (tech spec decision 2), and forgets it on the ticket. A
/// one-repo ticket's branch always stays, as today. Never fails: what can't be deleted is logged.
pub(crate) async fn drop_unchanged_branches(
    git: &crate::git::Git,
    board: &crate::board::Board,
    ticket_id: &str,
    room: &crate::repos::room::Room,
) {
    if room.is_one_repo() {
        return;
    }
    for in_room in &room.repos {
        let (Some(branch), Some(base)) = (in_room.branch(), in_room.base_sha()) else {
            continue;
        };
        let repo = Path::new(&in_room.repo.path);
        let branch_ref = format!("refs/heads/{branch}");
        match git.resolve(repo, &branch_ref).await {
            Ok(Some(at)) if at == base => {}
            _ => continue,
        }
        // With the old value: a branch something committed on meanwhile is kept.
        if let Err(e) = git
            .run(repo, &["update-ref", "-d", &branch_ref, base])
            .await
        {
            tracing::warn!(%branch, error = %e, "can't delete an unchanged repo's branch");
            continue;
        }
        if let Err(e) = crate::repos::tickets::set(
            board.store().pool(),
            ticket_id,
            &in_room.repo.id,
            crate::repos::tickets::Field::Branch,
            None,
        )
        .await
        {
            tracing::warn!(%branch, error = %e, "can't forget an unchanged repo's branch");
        }
    }
}

/// `git worktree remove` (it refuses a worktree with changes by itself, a second guard); the branch stays. `git`
/// is the project's ([`crate::board::Board::project_git`]), so its variables reach the user's hooks (ENV-02).
pub(crate) async fn remove_worktree(
    git: &crate::git::Git,
    repo: &Path,
    worktree: &Path,
) -> Result<(), BoardError> {
    let path = worktree.display().to_string();
    git.run(repo, &["worktree", "remove", &path]).await?;
    Ok(())
}
