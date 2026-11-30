//! A helper's room (tuq 122, 047; several-repos piece 5): shaped like its ticket's ([`crate::repos::room::helper_room`]),
//! every repo of the ticket's room checked out on the helper's branch `otaq/<KEY>.<n>` from the ticket's branch in that
//! repo, so the helper reads the code its piece calls and may change one repo or several. A one-repo ticket's helper
//! room is today's `wt/<repo>/<KEY>.<n>` worktree; the helper's row keeps the room's root as its worktree.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{Helpers, folder_name};
use crate::board::tickets::Ticket;
use crate::board::{BoardError, Refusal};
use crate::data_dir::DataDir;
use crate::git::Git;
use crate::repos::Repo;
use crate::repos::room::{self, Room};

/// One repo of a helper's room, beside the ticket's state in it.
#[derive(Debug, Clone)]
pub(crate) struct InRepo {
    pub repo: Repo,
    /// The ticket's branch in this repo: where the helper's starts from and merges into.
    pub ticket_branch: String,
    /// The ticket's worktree of this repo.
    pub ticket_worktree: PathBuf,
    /// The helper's worktree of this repo.
    pub worktree: PathBuf,
    /// The other repos' worktrees inside the ticket's worktree of this one (a home's), relative to it.
    pub ticket_nested: Vec<String>,
    /// The other repos' worktrees inside the helper's worktree of this one, relative to it.
    pub nested: Vec<String>,
    /// Where this repo sits in the room, from its root (`backend`, `services/api`); empty for the root's own repo.
    pub folder: String,
}

/// A helper's room with the ticket's state per repo, home first ([`Room`]'s order).
#[derive(Debug, Clone)]
pub(crate) struct HelperRoom {
    /// The helper's own room: its root (the helper row's worktree) and a worktree per repo.
    pub room: Room,
    pub repos: Vec<InRepo>,
}

impl HelperRoom {
    /// Several repos: what the helper is told and what it reports name the repo.
    pub fn several(&self) -> bool {
        self.repos.len() > 1
    }

    /// The root its session starts in.
    pub fn root(&self) -> &Path {
        &self.room.root
    }

    /// Refused while the ticket has no branch in one of its repos ("SHOP-40 has no branch yet"): a helper starts from,
    /// and merges into, the ticket's branch of every repo.
    pub fn need_branches(&self, ticket: &Ticket) -> Result<(), BoardError> {
        if self.repos.iter().any(|r| r.ticket_branch.is_empty()) {
            return Err(BoardError::refused(
                Refusal::NoBranch,
                format!("{} has no branch yet", ticket.key),
            ));
        }
        Ok(())
    }

    /// A path of `repo` as seen from the room's root: `backend/api.rs`, or `api.rs` in the root's own repo.
    pub fn in_room(repo: &InRepo, path: &str) -> String {
        if repo.folder.is_empty() {
            path.to_owned()
        } else {
            format!("{}/{path}", repo.folder)
        }
    }
}

impl Helpers {
    /// The room of `ticket`'s helper for `piece`: every repo of the ticket's room. Refused while the ticket has no repo
    /// row; [`HelperRoom::need_branches`] refuses one without a branch yet.
    pub(crate) async fn helper_room(
        &self,
        ticket: &Ticket,
        piece: u32,
    ) -> Result<HelperRoom, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let project = board.project(ticket.key.project.as_str()).await?;
        let ticket_room = room::ticket_room(
            board.store().pool(),
            &inner.data,
            &project,
            &ticket.id,
            &ticket.key.to_string(),
        )
        .await?;
        if ticket_room.repos.is_empty() {
            return Err(BoardError::refused(
                Refusal::NoBranch,
                format!("{} has no branch yet", ticket.key),
            ));
        }
        let name = folder_name(&ticket.key, piece);
        let own = room::helper_room(&inner.data, &project, &ticket_room, &name)
            .map_err(|e| BoardError::refused(Refusal::BadPath, e.to_string()))?;
        let repos = ticket_room
            .repos
            .iter()
            .zip(&own.repos)
            .map(|(in_ticket, mine)| InRepo {
                repo: in_ticket.repo.clone(),
                ticket_branch: in_ticket.branch().unwrap_or_default().to_owned(),
                ticket_worktree: in_ticket.worktree.clone(),
                worktree: mine.worktree.clone(),
                ticket_nested: ticket_room.nested_in(in_ticket),
                nested: own.nested_in(mine),
                folder: mine
                    .worktree
                    .strip_prefix(&own.root)
                    .map(|rel| rel.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default(),
            })
            .collect();
        Ok(HelperRoom { room: own, repos })
    }

    /// The room `helper` has: [`Self::helper_room`] at the root its row recorded (where its start made it), so a
    /// helper started before a change of layout is still found where it is.
    pub(crate) async fn room_of(
        &self,
        ticket: &Ticket,
        helper: &super::Helper,
    ) -> Result<HelperRoom, BoardError> {
        let mut room = self.helper_room(ticket, helper.piece).await?;
        let recorded = PathBuf::from(&helper.worktree);
        if helper.worktree.is_empty() || recorded == room.room.root {
            return Ok(room);
        }
        room.room.root = recorded.clone();
        for (in_repo, mine) in room.repos.iter_mut().zip(room.room.repos.iter_mut()) {
            let at = if in_repo.folder.is_empty() {
                recorded.clone()
            } else {
                recorded.join(&in_repo.folder)
            };
            in_repo.worktree = at.clone();
            mine.worktree = at;
        }
        Ok(room)
    }
}

/// The uncommitted files of `worktree`, leaving out the other repos' worktrees inside it (`nested`): what
/// [`Git::uncommitted_files`] lists, for a home's worktree too.
pub(crate) async fn uncommitted(
    git: &Git,
    worktree: &Path,
    nested: &[String],
) -> Result<Vec<String>, BoardError> {
    if nested.is_empty() {
        return Ok(git.uncommitted_files(worktree).await?);
    }
    let excluded: Vec<String> = nested.iter().map(|n| format!(":(exclude){n}")).collect();
    let mut args = vec!["status", "--porcelain", "--untracked-files=all", "--", "."];
    args.extend(excluded.iter().map(String::as_str));
    Ok(git
        .run(worktree, &args)
        .await?
        .lines()
        .filter(|l| l.len() > 3)
        .map(|l| l[3..].to_owned())
        .collect())
}

/// The first wait before a helper's room that couldn't be removed is tried again ([`remove_whole_room`]); each wait
/// after doubles, up to [`RETRY_AT_MOST`].
const RETRY_FIRST: Duration = Duration::from_millis(250);
const RETRY_AT_MOST: Duration = Duration::from_secs(60);

/// Removes a merged or dropped helper's whole room (122; 0.4 regression issue 8): every repo's worktree, inside ones
/// first, whatever it holds; then the room's folder with anything a repo left inside it, and each repo's worktree
/// records. Windows refuses to delete a folder a process still holds (the helper's session that just stopped, a
/// scanner reading what it wrote), and git then drops a worktree's record but leaves its folder: what can't go yet is
/// tried again in the background, waiting longer each time, until it is gone. Never fails.
pub(crate) async fn remove_whole_room(git: &Git, data: &DataDir, room: &Room) {
    for in_room in room.removal_order() {
        let worktree = in_room.worktree.display().to_string();
        if in_room.worktree.is_dir()
            && let Err(e) = git
                .run(
                    Path::new(&in_room.repo.path),
                    &["worktree", "remove", "--force", &worktree],
                )
                .await
        {
            tracing::debug!(worktree, error = %e, "git couldn't remove a helper's worktree; its folder goes below");
        }
    }
    let Err(e) = remove_room_folder(data, room) else {
        prune(git, room).await;
        return;
    };
    tracing::warn!(path = %room.root.display(), error = %e, "can't remove a helper's room yet; tried again later");
    let (git, data, room) = (git.clone(), data.clone(), room.clone());
    tokio::spawn(async move {
        let mut wait = RETRY_FIRST;
        loop {
            tokio::time::sleep(wait).await;
            match remove_room_folder(&data, &room) {
                Ok(()) => {
                    prune(&git, &room).await;
                    tracing::info!(path = %room.root.display(), "a helper's room removed on a later try");
                    return;
                }
                Err(e) => {
                    tracing::debug!(path = %room.root.display(), error = %e, "a helper's room can't go yet");
                }
            }
            wait = (wait * 2).min(RETRY_AT_MOST);
        }
    });
}

/// The helper's room's folder under Otaq's data folder: a several-repo room's `rooms/<PROJECT>/<KEY>.<n>/`
/// ([`room::try_remove_room_folder`]), a one-repo helper's worktree `wt/<repo>/<KEY>.<n>`. Gone already is done.
fn remove_room_folder(data: &DataDir, room: &Room) -> std::io::Result<()> {
    if !room.is_one_repo() {
        return room::try_remove_room_folder(data, room);
    }
    if !room.root.starts_with(data.worktrees_dir()) || !room.root.exists() {
        return Ok(());
    }
    match std::fs::remove_dir_all(&room.root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `git worktree prune` in each repo of the room once its folder is gone: a worktree whose folder went before git
/// removed it leaves no record, and its branch no longer shows as checked out.
async fn prune(git: &Git, room: &Room) {
    for in_room in &room.repos {
        if let Err(e) = git
            .run(Path::new(&in_room.repo.path), &["worktree", "prune"])
            .await
        {
            tracing::warn!(repo = %in_room.repo.name, error = %e, "can't prune a helper room's worktree records");
        }
    }
}
