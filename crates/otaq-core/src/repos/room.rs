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

/// The scratch room a Local merge of a ticket with several repos prepares in (tuq 136, 137; tech spec decision 7):
/// `scratch/rooms/<PROJECT>/`, one scratch worktree per repo of the ticket's room, each where it sits in the ticket's
/// room (the home's at the root, holding the others), so a repo's Merge check finds the others where its agent did.
/// Shared by the project's tickets: merges run one at a time. The rows are the ticket's.
pub fn scratch_room(
    data: &DataDir,
    project: &Project,
    ticket: &Room,
) -> Result<Room, DataDirError> {
    let root = data.scratch_room_path(&project.key)?;
    let repos = ticket
        .repos
        .iter()
        .map(|in_ticket| {
            let worktree = match in_ticket.worktree.strip_prefix(&ticket.root) {
                Ok(rel) if rel.as_os_str().is_empty() => root.clone(),
                Ok(rel) => root.join(rel),
                Err(_) => root.join(&in_ticket.repo.name),
            };
            RoomRepo {
                repo: in_ticket.repo.clone(),
                worktree,
                row: in_ticket.row.clone(),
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

/// The folders git writes outside a linked worktree when it commits there, as its `.git` file and the git folder's
/// `commondir` name them: the worktree's own git folder (`<checkout>/.git/worktrees/<name>`: its index, HEAD, logs) and
/// the shared `objects`, `refs` and `logs` of the user's checkout (the new objects, the branch and its log). Nothing
/// else of the checkout's `.git` (its config, its hooks). Only folders that exist and sit outside `worktree`; none for
/// a folder whose `.git` is a folder (a repo of its own) or missing. Read from the files alone, without running git.
pub fn git_write_folders(worktree: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(worktree.join(".git")) else {
        return Vec::new();
    };
    let Some(gitdir) = text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("gitdir:"))
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
    else {
        return Vec::new();
    };
    let gitdir = lexical(&worktree.join(gitdir));
    let common = std::fs::read_to_string(gitdir.join("commondir"))
        .ok()
        .map(|dir| lexical(&gitdir.join(dir.trim())))
        .unwrap_or_else(|| gitdir.clone());
    let mut out: Vec<PathBuf> = Vec::new();
    for folder in [
        gitdir,
        common.join("objects"),
        common.join("refs"),
        common.join("logs"),
    ] {
        if folder.is_dir() && !folder.starts_with(worktree) && !out.contains(&folder) {
            out.push(folder);
        }
    }
    out
}

/// `path` with its `.` and `..` parts worked out by name (git's `commondir` is `../..`), without following links.
fn lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(part);
                }
            }
            other => out.push(other),
        }
    }
    out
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

/// The files a room without a home has at its root, outside every repo (141): "Not delivered: outside any repo" in
/// Review. Nothing there is delivered; writing there isn't refused (an agent's scratch notes may sit there), so it is
/// only listed. A room whose root is a repo (one repo, or a home) has none: there they are that repo's changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutsideFiles {
    /// The first [`OUTSIDE_SHOWN`] files by path, relative to the root (`notes/sizes.txt`).
    pub files: Vec<OutsideFile>,
    /// How many more there are past those (at least: the walk stops at [`OUTSIDE_WALK`] entries).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl OutsideFiles {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// One file left outside every repo.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutsideFile {
    /// Relative to the room's root, `/`-separated.
    pub path: String,
    /// Its lines, for a text file of at most [`OUTSIDE_READ_MAX`] bytes ("+64"); `None` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
}

/// How many files are listed by name; past it, "and 12 more files".
pub const OUTSIDE_SHOWN: usize = 20;
/// How many entries the walk reads at most, so a tool's cache never stalls Review.
pub const OUTSIDE_WALK: usize = 5_000;
/// The biggest file whose lines are counted.
pub const OUTSIDE_READ_MAX: u64 = 1 << 20;

/// Folders never listed, at any depth: dependency and build caches an agent's install or build leaves behind.
const CACHE_FOLDERS: &[&str] = &["node_modules", "target", "__pycache__"];
/// Files never listed at the root: an agent tool's own instructions or config (copies of `AGENTS.md`, `CLAUDE.md`),
/// read from the folder a session starts in, not work.
const TOOL_FILES: &[&str] = &[
    "AGENTS.md",
    "CLAUDE.md",
    "CLAUDE.local.md",
    "GEMINI.md",
    "opencode.json",
    "opencode.jsonc",
];

/// The files at a room's root outside every repo's worktree (141), when the root is no repo; else none. Left out:
/// anything hidden (`.claude/`, `.codex/`, `.DS_Store`) at any depth, [`CACHE_FOLDERS`], the root's [`TOOL_FILES`],
/// empty folders, and what a symlink points at (the link itself is listed). Never fails: an unreadable folder is
/// skipped.
pub fn outside_files(room: &Room) -> OutsideFiles {
    if room.root_is_repo() || !room.root.is_dir() {
        return OutsideFiles::default();
    }
    let canonical = |p: &Path| crate::paths::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    let root = canonical(&room.root);
    let worktrees: Vec<PathBuf> = room.repos.iter().map(|r| canonical(&r.worktree)).collect();
    let mut found: Vec<String> = Vec::new();
    let mut seen = 0usize;
    let mut stack = vec![root.clone()];
    'walk: while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > OUTSIDE_WALK {
                break 'walk;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !CACHE_FOLDERS.contains(&name.as_ref()) && !worktrees.contains(&path) {
                    stack.push(path);
                }
                continue;
            }
            if dir == root && TOOL_FILES.contains(&name.as_ref()) {
                continue;
            }
            if let Ok(rel) = path.strip_prefix(&root) {
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    let more = u32::try_from(found.len().saturating_sub(OUTSIDE_SHOWN)).unwrap_or(u32::MAX);
    found.truncate(OUTSIDE_SHOWN);
    let files = found
        .into_iter()
        .map(|path| OutsideFile {
            lines: text_lines(&root.join(&path)),
            path,
        })
        .collect();
    OutsideFiles { files, more }
}

/// A small text file's lines; `None` for a binary, big or unreadable one, or a symlink.
fn text_lines(path: &Path) -> Option<u32> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > OUTSIDE_READ_MAX {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let breaks = bytes.iter().filter(|b| **b == b'\n').count();
    let lines = breaks + usize::from(bytes.last().is_some_and(|b| *b != b'\n'));
    u32::try_from(lines).ok()
}

/// Removes a several-repo room's folder (`rooms/<PROJECT>/<KEY>/`) once its worktrees are gone, and its project's
/// folder when that is empty then. A one-repo room is its worktree: nothing more to remove. Never fails.
pub fn remove_room_folder(data: &DataDir, room: &Room) {
    if let Err(e) = try_remove_room_folder(data, room) {
        tracing::warn!(path = %room.root.display(), error = %e, "can't remove the ticket's room folder");
    }
}

/// [`remove_room_folder`], its error returned: a folder Windows can't delete yet because a process still holds it.
pub fn try_remove_room_folder(data: &DataDir, room: &Room) -> std::io::Result<()> {
    if room.is_one_repo() || !room.root.starts_with(data.rooms_dir()) || !room.root.exists() {
        return Ok(());
    }
    let removed = match std::fs::remove_dir_all(&room.root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    };
    if let Some(project_dir) = room.root.parent()
        && std::fs::read_dir(project_dir).is_ok_and(|mut d| d.next().is_none())
    {
        let _ = std::fs::remove_dir(project_dir);
    }
    removed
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

    fn room_at(root: &Path, repos: &[(&str, bool, PathBuf)]) -> Room {
        Room {
            root: root.to_path_buf(),
            repos: repos
                .iter()
                .map(|(id, home, at)| RoomRepo {
                    repo: repo(id, &format!("/code/{id}"), *home),
                    worktree: at.clone(),
                    row: None,
                })
                .collect(),
        }
    }

    #[test]
    fn a_room_without_a_home_lists_its_roots_files_outside_every_repo() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("SHOP-2");
        let (b, f) = (root.join("backend"), root.join("frontend"));
        for d in [&b, &f, &root.join("notes"), &root.join(".claude")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let room = room_at(&root, &[("b", false, b.clone()), ("f", false, f.clone())]);
        assert!(outside_files(&room).is_empty(), "nothing left outside");

        std::fs::write(b.join("users.ts"), "x\n").unwrap();
        std::fs::write(f.join("Header.tsx"), "x\n").unwrap();
        std::fs::write(root.join("notes.md"), "# Notes\nsizes\n").unwrap();
        std::fs::write(root.join("notes/sizes.txt"), "a\nb\nc").unwrap();
        std::fs::write(root.join("logo.png"), [0u8, 1, 2]).unwrap();
        // Left out: hidden things, a tool's own files at the root, caches, empty folders.
        std::fs::write(root.join(".claude/settings.local.json"), "{}").unwrap();
        std::fs::write(root.join(".DS_Store"), "").unwrap();
        std::fs::write(root.join("AGENTS.md"), "copy\n").unwrap();
        std::fs::create_dir_all(root.join("node_modules/left-pad")).unwrap();
        std::fs::write(root.join("node_modules/left-pad/index.js"), "").unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        // An AGENTS.md below the root is the agent's own work.
        std::fs::write(root.join("notes/AGENTS.md"), "mine\n").unwrap();

        let outside = outside_files(&room);
        let listed: Vec<(&str, Option<u32>)> = outside
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.lines))
            .collect();
        assert_eq!(
            listed,
            [
                ("logo.png", None),
                ("notes.md", Some(2)),
                ("notes/AGENTS.md", Some(1)),
                ("notes/sizes.txt", Some(3)),
            ]
        );
        assert_eq!(outside.more, 0);
    }

    #[test]
    fn past_the_cap_the_rest_is_counted() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("SHOP-3");
        let (b, f) = (root.join("backend"), root.join("frontend"));
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(&f).unwrap();
        for n in 0..OUTSIDE_SHOWN + 3 {
            std::fs::write(root.join(format!("scratch-{n:02}.txt")), "x\n").unwrap();
        }
        let outside = outside_files(&room_at(&root, &[("b", false, b), ("f", false, f)]));
        assert_eq!(outside.files.len(), OUTSIDE_SHOWN);
        assert_eq!(outside.files[0].path, "scratch-00.txt");
        assert_eq!(outside.more, 3);
    }

    #[test]
    fn a_room_whose_root_is_a_repo_has_nothing_outside() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("SHOP-4");
        std::fs::create_dir_all(root.join("backend")).unwrap();
        std::fs::write(root.join("notes.md"), "x\n").unwrap();
        let home = room_at(
            &root,
            &[
                ("h", true, root.clone()),
                ("b", false, root.join("backend")),
            ],
        );
        assert!(outside_files(&home).is_empty(), "the home's changes");
        let one = room_at(&root, &[("a", false, root.clone())]);
        assert!(outside_files(&one).is_empty(), "the one repo's changes");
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

    /// A linked worktree in a room: git commits there through its own git folder in the user's checkout and that
    /// checkout's `objects`, `refs` and `logs`, which are the folders named; the checkout's config and hooks aren't. A
    /// checkout of its own (`.git` a folder) and a plain folder name none.
    #[test]
    fn a_worktrees_git_folders_are_in_the_users_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let checkout = dir.path().join("code/backend");
        let worktree = dir.path().join("rooms/SHOP/SHOP-1/backend");
        std::fs::create_dir_all(&checkout).unwrap();
        let git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        git(&checkout, &["init", "-q", "-b", "main"]);
        git(&checkout, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let wt = worktree.display().to_string();
        git(
            &checkout,
            &["worktree", "add", "-q", "-b", "ticket/SHOP-1", &wt],
        );
        let checkout = std::fs::canonicalize(&checkout).unwrap();
        let common = checkout.join(".git");
        let folders = git_write_folders(&worktree);
        let canonical: Vec<PathBuf> = folders
            .iter()
            .map(|f| std::fs::canonicalize(f).unwrap())
            .collect();
        assert_eq!(
            canonical,
            [
                common.join("worktrees").join("backend"),
                common.join("objects"),
                common.join("refs"),
                common.join("logs"),
            ]
        );
        assert!(
            git_write_folders(&checkout).is_empty(),
            "a checkout of its own"
        );
        assert!(git_write_folders(dir.path()).is_empty(), "no git at all");

        // The `.git` file's own text, relative paths and all, without running git.
        let plain = dir.path().join("plain");
        let gitdir = dir.path().join("main/.git/worktrees/plain");
        std::fs::create_dir_all(&plain).unwrap();
        for sub in ["objects", "refs"] {
            std::fs::create_dir_all(dir.path().join("main/.git").join(sub)).unwrap();
        }
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        std::fs::write(plain.join(".git"), "gitdir: ../main/.git/worktrees/plain\n").unwrap();
        let main = dir.path().join("main/.git");
        assert_eq!(
            git_write_folders(&plain),
            [gitdir, main.join("objects"), main.join("refs")],
            "only the folders that exist"
        );
    }
}
