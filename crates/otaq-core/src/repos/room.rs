//! A ticket's room (tuq 121, 130, 137; tech spec several-repos, "A ticket gets a room", decisions 2 and 3): the
//! folder its sessions start in, with a worktree of every repo of its project on the ticket's branch.
//!
//! - **One repo:** the room is today's worktree, `wt/<repo folder>/<KEY>`; its root is that worktree. Nothing moves.
//! - **Several repos with a home:** the room is `rooms/<PROJECT>/<KEY>/`, the home's worktree; every other repo's
//!   worktree sits at its path inside the home (`backend/`, `services/api/`; a repo outside the home's folder at its
//!   name). The home's git ignores them ([`ignore_in_home`]).
//! - **Several repos without a home:** `rooms/<PROJECT>/<KEY>/` is a plain folder holding a worktree per repo, by
//!   name.
//!
//! Every repo is checked out on the ticket's branch from that repo's base, changed or not (130): an unchanged repo
//! stays at its base, and the user's own checkouts are never read. Which repos the ticket changed is asked of git
//! ([`Room::changed`]), never stored (123).

use std::path::{Path, PathBuf};

use sqlx::SqliteExecutor;

use super::Repo;
use super::tickets::{self, TicketRepo};
use crate::data_dir::{DataDir, DataDirError};
use crate::git::Git;
use crate::store::StoreError;
use crate::store::projects::Project;

/// A ticket's room: its root and a worktree per repo, the home's first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    /// Where the ticket's sessions start: the one repo's worktree, else `rooms/<PROJECT>/<KEY>/`.
    pub root: PathBuf,
    pub repos: Vec<RoomRepo>,
}

/// One repo of a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRepo {
    pub repo: Repo,
    /// The repo's worktree in the room: the one stored once started, else where the start makes it.
    pub worktree: PathBuf,
    /// The ticket's state in this repo; `None` for a room laid out before the ticket has a row (a test's).
    pub row: Option<TicketRepo>,
}

impl RoomRepo {
    /// The ticket's branch in this repo, once the start chose it.
    pub fn branch(&self) -> Option<&str> {
        self.row.as_ref().and_then(|r| r.branch_name.as_deref())
    }

    /// Where the ticket left this repo's base, once started.
    pub fn base_sha(&self) -> Option<&str> {
        self.row.as_ref().and_then(|r| r.base_sha.as_deref())
    }
}

impl Room {
    /// A one-repo room: its root is the repo's worktree (tech spec decision 3).
    pub fn is_one_repo(&self) -> bool {
        self.repos.len() == 1
    }

    /// Whether the root is inside a git worktree: one repo, or a home. A room without a home's root is a plain folder.
    pub fn root_is_repo(&self) -> bool {
        self.is_one_repo() || self.repos.iter().any(|r| r.repo.home)
    }

    /// The repo of the room with this id.
    pub fn repo(&self, repo_id: &str) -> Option<&RoomRepo> {
        self.repos.iter().find(|r| r.repo.id == repo_id)
    }

    /// The repos the ticket changed so far (123): commits beyond the base, or uncommitted files ([`tickets::changed`]
    /// reads the same rows).
    pub async fn changed(&self, git: &Git) -> Vec<&RoomRepo> {
        let rows: Vec<TicketRepo> = self.repos.iter().filter_map(|r| r.row.clone()).collect();
        let mut out = Vec::new();
        for repo in &self.repos {
            if let Some(row) = &repo.row
                && tickets::row_changed(git, row, &tickets::nested_in(row, &rows)).await
            {
                out.push(repo);
            }
        }
        out
    }

    /// The other repos' worktrees inside `repo`'s, relative to it (`services/backend`): in a home's worktree, the
    /// room's other repos.
    pub fn nested_in(&self, repo: &RoomRepo) -> Vec<String> {
        self.repos
            .iter()
            .filter(|other| other.repo.id != repo.repo.id)
            .filter_map(|other| other.worktree.strip_prefix(&repo.worktree).ok())
            .filter(|rel| !rel.as_os_str().is_empty())
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    /// The repos' worktrees in the order they are removed: inside ones first, the home's (the root) last.
    pub fn removal_order(&self) -> Vec<&RoomRepo> {
        let mut order: Vec<&RoomRepo> = self.repos.iter().collect();
        order.reverse();
        order
    }
}

/// Where a project's own agent (Noyan) starts: it has no room. A one-repo project's repo, as today; with a home, the
/// user's checkout of the home, above the repos it holds (121); without one, the project's first repo, where it
/// started before the project had a second, so its conversations stay where they were. Otaq makes no folder for it.
pub fn project_agent_folder(project: &Project) -> PathBuf {
    let repo = project
        .repos
        .iter()
        .find(|r| r.home)
        .unwrap_or_else(|| project.one_repo());
    PathBuf::from(&repo.path)
}

/// The repo a project's ticket resources run in (137, "Runs in"): the one its settings name, else its first. Create
/// runs in the ticket's worktree of it, Remove and Template refresh in its checkout.
pub fn resources_repo<'p>(project: &'p Project, runs_in: Option<&str>) -> &'p Repo {
    runs_in
        .and_then(|id| project.repos.iter().find(|r| r.id == id))
        .unwrap_or_else(|| project.one_repo())
}

/// The folder name today's one-repo worktree goes under: the repo's folder (`wt/shop-web/SHOP-1`), else the project's
/// name. Never changes for a one-repo project.
pub fn one_repo_folder(project: &Project, repo: &Repo) -> String {
    Path::new(&repo.path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| project.name.clone())
}

/// Where a ticket's room goes: its root and each repo's worktree, the home's first, then the project's order. `repos`
/// are the ticket's repos (all the project's for a new ticket).
pub fn layout(
    data: &DataDir,
    project: &Project,
    repos: &[Repo],
    key: &str,
) -> Result<(PathBuf, Vec<(Repo, PathBuf)>), DataDirError> {
    if let [repo] = repos {
        let path = data.worktree_path(&one_repo_folder(project, repo), key)?;
        return Ok((path.clone(), vec![(repo.clone(), path)]));
    }
    let root = data.room_path(&project.key, key)?;
    let home = repos.iter().find(|r| r.home);
    let mut placed = Vec::new();
    if let Some(home) = home {
        placed.push((home.clone(), root.clone()));
    }
    for repo in repos.iter().filter(|r| !r.home) {
        let inside = home
            .and_then(|home| inside_home(home, repo))
            .unwrap_or_else(|| PathBuf::from(&repo.name));
        placed.push((repo.clone(), root.join(inside)));
    }
    Ok((root, placed))
}

/// Whether `repo` sits inside the home's folder in the user's checkout: only those are placed at their path in the
/// home's worktree and ignored by the home's git ([`ignore_in_home`]); a repo kept elsewhere is placed at its name
/// and never ignored, so nothing real in the user's checkout of the home is hidden.
pub fn sits_in_home(home: &Repo, repo: &Repo) -> bool {
    inside_home(home, repo).is_some()
}

/// A repo's path inside the home's folder (`backend`, `services/api`), when it sits there.
fn inside_home(home: &Repo, repo: &Repo) -> Option<PathBuf> {
    let relative = |home: &Path, repo: &Path| -> Option<PathBuf> {
        let rel = repo.strip_prefix(home).ok()?;
        let ok = !rel.as_os_str().is_empty()
            && rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
        ok.then(|| rel.to_path_buf())
    };
    let (home_path, repo_path) = (Path::new(&home.path), Path::new(&repo.path));
    relative(home_path, repo_path).or_else(|| {
        let home_path = crate::paths::canonical(home_path).ok()?;
        let repo_path = crate::paths::canonical(repo_path).ok()?;
        relative(&home_path, &repo_path)
    })
}

/// A ticket's room: its repos (the rows it has), each at its stored worktree once started, else where [`layout`]
/// puts it. A ticket without rows has an empty room at the project's layout root.
pub async fn ticket_room(
    e: impl SqliteExecutor<'_>,
    data: &DataDir,
    project: &Project,
    ticket_id: &str,
    key: &str,
) -> Result<Room, StoreError> {
    let rows = tickets::of_ticket(e, ticket_id).await?;
    // The ticket's rows decide: a repo removed from the project since the ticket started keeps its row, and its
    // worktree is still the room's (133).
    let repos: Vec<Repo> = rows
        .iter()
        .map(|row| {
            project
                .repos
                .iter()
                .find(|r| r.id == row.repo_id)
                .cloned()
                .unwrap_or_else(|| removed_repo(project, row))
        })
        .collect();
    let (root, placed) = layout(data, project, &repos, key)
        .map_err(|err| StoreError::Database(sqlx::Error::Protocol(err.to_string())))?;
    let repos: Vec<RoomRepo> = placed
        .into_iter()
        .map(|(repo, at)| {
            let row = rows.iter().find(|r| r.repo_id == repo.id).cloned();
            let worktree = row
                .as_ref()
                .and_then(|r| r.worktree_path.clone())
                .map_or(at, PathBuf::from);
            RoomRepo {
                repo,
                worktree,
                row,
            }
        })
        .collect();
    let worktrees: Vec<&Path> = repos.iter().map(|r| r.worktree.as_path()).collect();
    let root = match repos.iter().all(|r| {
        r.row
            .as_ref()
            .is_some_and(|row| row.worktree_path.is_some())
    }) {
        // Started: the root follows the worktrees it made, whatever the home is now.
        true => root_of(&worktrees).unwrap_or(root),
        false => root,
    };
    Ok(Room { root, repos })
}

/// A helper's room (122): shaped like its ticket's `ticket` room, at `name` (`SHOP-40.3`), every repo of the ticket's
/// room where it sits in the ticket's. One repo: today's `wt/<repo folder>/<KEY>.<n>`, its root the worktree; several:
/// `rooms/<PROJECT>/<KEY>.<n>/`, the home's worktree when the ticket's root is the home's, else a plain folder. Its
/// rows are `None`: a helper's state is its own (the `helpers` table), on the same branch in every repo.
pub fn helper_room(
    data: &DataDir,
    project: &Project,
    ticket: &Room,
    name: &str,
) -> Result<Room, DataDirError> {
    let repos: Vec<Repo> = ticket.repos.iter().map(|r| r.repo.clone()).collect();
    let (root, placed) = layout(data, project, &repos, name)?;
    let several = !ticket.is_one_repo();
    let repos = ticket
        .repos
        .iter()
        .map(|in_ticket| {
            let laid_out = placed
                .iter()
                .find(|(repo, _)| repo.id == in_ticket.repo.id)
                .map(|(_, at)| at.clone())
                .unwrap_or_else(|| root.join(&in_ticket.repo.name));
            // Where it sits in the ticket's room, so the helper's room reads the same (a home holding `backend/`).
            let worktree = match in_ticket.worktree.strip_prefix(&ticket.root) {
                Ok(rel) if several && rel.as_os_str().is_empty() => root.clone(),
                Ok(rel) if several => root.join(rel),
                _ => laid_out,
            };
            RoomRepo {
                repo: in_ticket.repo.clone(),
                worktree,
                row: None,
            }
        })
        .collect();
    Ok(Room { root, repos })
}

/// A repo the project no longer lists, as the ticket's row in it knows it: its name, checkout and base.
fn removed_repo(project: &Project, row: &TicketRepo) -> Repo {
    let mut repo = Repo::unsaved(
        &project.id,
        row.path.clone(),
        row.base_branch.clone().unwrap_or_default(),
    );
    repo.id = row.repo_id.clone();
    repo.name = row.name.clone();
    repo.removed_at = row.repo_removed_at.or(Some(0));
    repo.position = i64::MAX;
    repo
}

/// The root of a room from its worktrees: the one worktree; the one holding all the others (a home's); else the
/// folder holding them (a room without a home). `None` without worktrees.
pub fn root_of(worktrees: &[&Path]) -> Option<PathBuf> {
    match worktrees {
        [] => None,
        [one] => Some(one.to_path_buf()),
        all => {
            if let Some(home) = all
                .iter()
                .find(|w| all.iter().all(|other| other.starts_with(w)))
            {
                return Some(home.to_path_buf());
            }
            all[0].parent().map(Path::to_path_buf)
        }
    }
}

/// Makes the home's git ignore the other repos' worktrees inside its own (`/backend/` in its `info/exclude`, which
/// git keeps beside its refs and shares with the user's checkout of the home), unless it ignores them already: an
/// agent's `git add -A` in the home then never takes another repo in, and the home's status shows only its own
/// files. `inside` must be only repos that sit at that same path in the user's checkout of the home
/// ([`sits_in_home`]), so the lines ignore there exactly the repos' own folders, never the home's own content. A repo
/// placed at its name is left out of the home's changes by pathspec instead ([`Room::nested_in`]).
pub async fn ignore_in_home(
    git: &Git,
    home: &Path,
    inside: &[PathBuf],
) -> Result<(), crate::git::GitError> {
    let mut missing = Vec::new();
    for path in inside {
        let Ok(rel) = path.strip_prefix(home) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let probe = format!("{rel}/");
        let ignored = git.run(home, &["check-ignore", "-q", &probe]).await.is_ok();
        if !ignored {
            missing.push(format!("/{rel}/"));
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let common = git
        .run(
            home,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?;
    let exclude = Path::new(common.trim()).join("info").join("exclude");
    let mut text = std::fs::read_to_string(&exclude).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for line in missing {
        text.push_str(&line);
        text.push('\n');
    }
    if let Some(parent) = exclude.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        tracing::warn!(error = %e, "can't make the home's info folder");
    }
    if let Err(e) = std::fs::write(&exclude, text) {
        tracing::warn!(path = %exclude.display(), error = %e, "can't make the home ignore the other repos");
    }
    Ok(())
}

/// Removes a several-repo room's folder (`rooms/<PROJECT>/<KEY>/`) once its worktrees are gone, and its project's
/// folder when that is empty then. A one-repo room is its worktree: nothing more to remove. Never fails.
pub fn remove_room_folder(data: &DataDir, room: &Room) {
    if room.is_one_repo() || !room.root.starts_with(data.rooms_dir()) || !room.root.exists() {
        return;
    }
    if let Err(e) = std::fs::remove_dir_all(&room.root) {
        tracing::warn!(path = %room.root.display(), error = %e, "can't remove the ticket's room folder");
    }
    if let Some(project_dir) = room.root.parent()
        && std::fs::read_dir(project_dir).is_ok_and(|mut d| d.next().is_none())
    {
        let _ = std::fs::remove_dir(project_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(id: &str, path: &str, home: bool) -> Repo {
        let mut repo = Repo::unsaved("p", path, "main");
        repo.id = id.to_owned();
        repo.home = home;
        repo
    }

    fn project(repos: Vec<Repo>) -> Project {
        Project {
            id: "p".into(),
            key: "SHOP".into(),
            name: "Shop".into(),
            next_ticket_number: 1,
            settings_json: "{}".into(),
            created_at: 0,
            paused_since: None,
            paused_by: None,
            repos,
        }
    }

    #[test]
    fn a_one_repo_room_is_todays_worktree() {
        let data = DataDir::new("/d");
        let r = repo("a", "/code/shop-web", false);
        let (root, placed) = layout(&data, &project(vec![r.clone()]), &[r], "SHOP-1").unwrap();
        assert_eq!(root, PathBuf::from("/d/wt/shop-web/SHOP-1"));
        assert_eq!(placed[0].1, root);
    }

    #[test]
    fn several_repos_sit_in_the_room_by_name_or_in_the_home() {
        let data = DataDir::new("/d");
        let (b, f) = (
            repo("b", "/code/backend", false),
            repo("f", "/elsewhere/frontend", false),
        );
        let p = project(vec![b.clone(), f.clone()]);
        let (root, placed) = layout(&data, &p, &[b.clone(), f.clone()], "SHOP-2").unwrap();
        assert_eq!(root, PathBuf::from("/d/rooms/SHOP/SHOP-2"));
        assert_eq!(placed[0].1, root.join("backend"));
        assert_eq!(placed[1].1, root.join("frontend"));

        let h = repo("h", "/code/shop", true);
        let api = repo("api", "/code/shop/services/api", false);
        let p = project(vec![api.clone(), h.clone(), f.clone()]);
        let (root, placed) = layout(&data, &p, &[api, h, f], "SHOP-3").unwrap();
        assert_eq!(placed[0].0.id, "h");
        assert_eq!(placed[0].1, root);
        assert_eq!(placed[1].1, root.join("services/api"));
        assert_eq!(placed[2].1, root.join("frontend"));
    }

    #[test]
    fn a_helpers_room_is_shaped_like_its_tickets() {
        let data = DataDir::new("/d");
        let one = repo("a", "/code/shop-web", false);
        let p = project(vec![one.clone()]);
        let (root, placed) = layout(&data, &p, std::slice::from_ref(&one), "SHOP-1").unwrap();
        let ticket = Room {
            root,
            repos: vec![RoomRepo {
                repo: one,
                worktree: placed[0].1.clone(),
                row: None,
            }],
        };
        let helper = helper_room(&data, &p, &ticket, "SHOP-1.3").unwrap();
        assert_eq!(helper.root, PathBuf::from("/d/wt/shop-web/SHOP-1.3"));
        assert_eq!(helper.repos[0].worktree, helper.root);

        let (h, api) = (
            repo("h", "/code/shop", true),
            repo("api", "/code/shop/services/api", false),
        );
        let p = project(vec![h.clone(), api.clone()]);
        let root = PathBuf::from("/d/rooms/SHOP/SHOP-2");
        let ticket = Room {
            root: root.clone(),
            repos: vec![
                RoomRepo {
                    repo: h,
                    worktree: root.clone(),
                    row: None,
                },
                RoomRepo {
                    repo: api,
                    worktree: root.join("services/api"),
                    row: None,
                },
            ],
        };
        let helper = helper_room(&data, &p, &ticket, "SHOP-2.1").unwrap();
        let at = PathBuf::from("/d/rooms/SHOP/SHOP-2.1");
        assert_eq!(helper.root, at);
        assert_eq!(helper.repos[0].worktree, at);
        assert_eq!(helper.repos[1].worktree, at.join("services/api"));
    }

    #[test]
    fn the_root_follows_the_worktrees() {
        let one = Path::new("/d/wt/shop/SHOP-1");
        assert_eq!(root_of(&[one]), Some(one.to_path_buf()));
        let (home, api) = (Path::new("/d/rooms/S/S-1"), Path::new("/d/rooms/S/S-1/api"));
        assert_eq!(root_of(&[api, home]), Some(home.to_path_buf()));
        let (b, f) = (
            Path::new("/d/rooms/S/S-2/backend"),
            Path::new("/d/rooms/S/S-2/frontend"),
        );
        assert_eq!(root_of(&[b, f]), Some(PathBuf::from("/d/rooms/S/S-2")));
        assert_eq!(root_of(&[]), None);
    }
}
