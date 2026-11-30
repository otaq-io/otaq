//! A helper's room (tuq 122, 047; several-repos piece 5): shaped like its ticket's ([`crate::repos::room::helper_room`]),
//! every repo of the ticket's room checked out on the helper's branch `otaq/<KEY>.<n>` from the ticket's branch in that
//! repo, so the helper reads the code its piece calls and may change one repo or several. A one-repo ticket's helper
//! room is today's `wt/<repo>/<KEY>.<n>` worktree; the helper's row keeps the room's root as its worktree.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{HelperStatus, Helpers, folder_name};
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

/// The first wait before a helper's room that couldn't be removed is tried again ([`Helpers::remove_whole_room`]); each
/// wait after doubles, up to [`RETRY_AT_MOST`], and the tries stop after [`RETRY_FOR`].
const RETRY_FIRST: Duration = Duration::from_millis(250);
const RETRY_AT_MOST: Duration = Duration::from_secs(60);
const RETRY_FOR: Duration = Duration::from_secs(60 * 60);

/// What goes with a merged or dropped helper's room ([`Helpers::remove_whole_room`]).
pub(crate) struct RoomRemoval<'a> {
    /// The helper whose room it is: the tries later stop once its row is gone, no longer merged or dropped, or keeps
    /// another room.
    pub helper: &'a str,
    /// Its branch, deleted in each repo once the room is gone (a drop, the ticket's Done); `None` keeps it (a merge).
    pub branch: Option<&'a str>,
    /// A one-repo helper's worktree goes with `git worktree remove --force` (a drop, the ticket's Done) or without it
    /// (a merge), as before (tuq 121). A several-repo room's always goes with it.
    pub force: bool,
}

/// The rooms tried again in the background (0.4 regression issue 8): one loop per room folder, holding the branches to
/// delete once the room is gone.
#[derive(Default)]
pub(crate) struct RoomRetries(std::sync::Mutex<HashMap<PathBuf, Vec<(PathBuf, String)>>>);

impl RoomRetries {
    /// Whether a new loop for `root` starts: `false` while one runs, which then deletes `branches` too.
    fn claim(&self, root: &Path, branches: Vec<(PathBuf, String)>) -> bool {
        let mut rooms = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(waiting) = rooms.get_mut(root) {
            waiting.extend(branches);
            return false;
        }
        rooms.insert(root.to_path_buf(), branches);
        true
    }

    /// The loop for `root` ends: the branches it was to delete.
    fn end(&self, root: &Path) -> Vec<(PathBuf, String)> {
        let mut rooms = self.0.lock().unwrap_or_else(|e| e.into_inner());
        rooms.remove(root).unwrap_or_default()
    }
}

impl Helpers {
    /// Removes a merged or dropped helper's whole room (122; 0.4 regression issue 8): every repo's worktree, inside
    /// ones first, whatever it holds; then the room's folder with anything a repo left inside it, a worktree record git
    /// kept for one of its folders, and the helper's branch when it goes. Windows refuses to delete a folder a process
    /// still holds (the helper's session that just stopped, a scanner reading what it wrote), and git then drops a
    /// worktree's record but leaves its folder: what can't go yet is tried again in the background, one loop per room,
    /// waiting longer each time, while the helper is still merged or dropped with this room, for at most
    /// [`RETRY_FOR`]; a room left after that goes at the ticket's Done and Cleanup lists it. A one-repo helper's
    /// worktree that git refuses to remove stays, as before (121). Never fails.
    pub(crate) async fn remove_whole_room(&self, git: &Git, room: &Room, how: RoomRemoval<'_>) {
        let data = &self.inner.data;
        let mut refused = false;
        for in_room in room.removal_order() {
            let worktree = in_room.worktree.display().to_string();
            if !in_room.worktree.is_dir() {
                continue;
            }
            let repo = Path::new(&in_room.repo.path);
            let args: &[&str] = if room.is_one_repo() && !how.force {
                &["worktree", "remove", &worktree]
            } else {
                &["worktree", "remove", "--force", &worktree]
            };
            if let Err(e) = git.run(repo, args).await {
                if room.is_one_repo()
                    && in_room.worktree.join(".git").exists()
                    && record_of(git, repo, &in_room.worktree).await.is_some()
                {
                    tracing::warn!(helper = how.helper, error = %e, "can't remove a helper's worktree");
                    refused = true;
                } else {
                    tracing::debug!(worktree, error = %e, "git couldn't remove a helper's worktree; its folder goes below");
                }
            }
        }
        let branches: Vec<(PathBuf, String)> = how
            .branch
            .map(|branch| {
                room.repos
                    .iter()
                    .map(|r| (PathBuf::from(&r.repo.path), branch.to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        if refused {
            delete_branches(git, branches).await;
            return;
        }
        let Err(e) = try_remove_room(git, data, room).await else {
            delete_branches(git, branches).await;
            return;
        };
        tracing::warn!(path = %room.root.display(), error = %e, "can't remove a helper's room yet; tried again later");
        // A branch a worktree record still holds is deleted once the room is gone.
        let left = delete_branches(git, branches).await;
        if !self.inner.room_retries.claim(&room.root, left) {
            return;
        }
        let (helpers, git, room, helper) = (
            self.clone(),
            git.clone(),
            room.clone(),
            how.helper.to_owned(),
        );
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            let mut wait = RETRY_FIRST;
            loop {
                tokio::time::sleep(wait).await;
                if !helpers.still_removing(&helper, &room.root).await {
                    tracing::debug!(path = %room.root.display(), "a helper's room isn't tried again: its helper moved on");
                    helpers.inner.room_retries.end(&room.root);
                    return;
                }
                if started.elapsed() >= RETRY_FOR {
                    tracing::warn!(
                        path = %room.root.display(),
                        "a helper's room couldn't be removed; it goes at the ticket's Done and Cleanup lists it"
                    );
                    helpers.inner.room_retries.end(&room.root);
                    return;
                }
                match try_remove_room(&git, &helpers.inner.data, &room).await {
                    Ok(()) => {
                        tracing::info!(path = %room.root.display(), "a helper's room removed on a later try");
                        let branches = helpers.inner.room_retries.end(&room.root);
                        for (repo, branch) in delete_branches(&git, branches).await {
                            tracing::warn!(repo = %repo.display(), branch, "can't delete a helper's branch");
                        }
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

    /// Whether the helper `id` is still merged or dropped with its room at `root`: what the background tries check
    /// before each one.
    async fn still_removing(&self, id: &str, root: &Path) -> bool {
        match super::store::by_id(self.inner.board.store().pool(), id).await {
            Ok(Some(helper)) => {
                matches!(helper.status, HelperStatus::Merged | HelperStatus::Dropped)
                    && Path::new(&helper.worktree) == root
            }
            _ => false,
        }
    }
}

/// The room's folder, then any worktree record git still keeps for one of its folders. Gone already is done.
async fn try_remove_room(git: &Git, data: &DataDir, room: &Room) -> std::io::Result<()> {
    remove_room_folder(data, room)?;
    for in_room in &room.repos {
        forget_record(git, Path::new(&in_room.repo.path), &in_room.worktree).await;
    }
    Ok(())
}

/// `git branch -D` of each, in its repo: the ones that couldn't be deleted (a worktree record still holding the
/// branch).
async fn delete_branches(git: &Git, branches: Vec<(PathBuf, String)>) -> Vec<(PathBuf, String)> {
    let mut left = Vec::new();
    for (repo, branch) in branches {
        if let Err(e) = git.run(&repo, &["branch", "--quiet", "-D", &branch]).await {
            tracing::debug!(branch, error = %e, "a helper's branch wasn't deleted");
            left.push((repo, branch));
        }
    }
    left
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

/// The record `git worktree list` keeps in `repo` for the worktree at `path`, as git writes its path.
async fn record_of(git: &Git, repo: &Path, path: &Path) -> Option<String> {
    let list = git
        .run(repo, &["worktree", "list", "--porcelain"])
        .await
        .ok()?;
    let wanted = resolved(path);
    list.lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .find(|listed| resolved(Path::new(listed)) == wanted)
        .map(str::to_owned)
}

/// A worktree's record git kept although its folder went (the folder deleted before git, or git dropping the folder
/// but not the record): only that record goes, never another worktree's of the user's repo, so no `git worktree
/// prune`. Nothing to do when git lists none.
async fn forget_record(git: &Git, repo: &Path, worktree: &Path) {
    if worktree.exists() {
        return;
    }
    let Some(listed) = record_of(git, repo, worktree).await else {
        return;
    };
    // `-f -f`: a locked worktree's record goes too, its folder being gone.
    if let Err(e) = git
        .run(repo, &["worktree", "remove", "-f", "-f", &listed])
        .await
    {
        tracing::warn!(worktree = listed, error = %e, "can't remove a helper room's worktree record");
    }
}

/// `path` with its nearest existing folder resolved (`/tmp` → `/private/tmp`, `C:/x` → `C:\x`): a gone worktree's path
/// compares with git's record of it.
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = crate::paths::canonical(at) {
            return rest.iter().rev().fold(real, |p, name| p.join(name));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One loop per room (0.4 regression issue 8): a second call while it runs adds its branches to the loop's.
    #[test]
    fn one_loop_per_room() {
        let retries = RoomRetries::default();
        let root = Path::new("/rooms/SHOP/SHOP-1.1");
        let branch = |repo: &str| (PathBuf::from(repo), crate::naming::branch("SHOP-1.1"));
        assert!(retries.claim(root, Vec::new()));
        assert!(!retries.claim(root, vec![branch("/backend")]));
        assert!(retries.claim(Path::new("/rooms/SHOP/SHOP-1.2"), Vec::new()));
        assert_eq!(retries.end(root), [branch("/backend")]);
        assert!(retries.claim(root, Vec::new()));
    }

    #[test]
    fn a_gone_path_resolves_through_its_nearest_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let real = crate::paths::canonical(tmp.path()).unwrap();
        assert_eq!(resolved(&tmp.path().join("a/b")), real.join("a/b"));
        assert_eq!(resolved(tmp.path()), real);
    }
}
