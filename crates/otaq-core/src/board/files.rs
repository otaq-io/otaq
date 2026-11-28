//! A ticket's **Files** tab (FTB-01…FTB-04; d0017 as refined 2026-10-23, d0087, d0010, d0059): the
//! tree of what the ticket works on, its files by name, one file as it is, one file's diff and all its changes.
//!
//! **What is shown** ([`FilesFrom`]):
//! - A ticket whose worktree is on disk: **the worktree**, uncommitted edits and untracked files included (and
//!   marked), against where the ticket left its base (`base_sha`, as the Files tab measured it).
//! - A ticket that started but whose worktree is gone (Done): its **branch**, from git objects.
//! - A ticket that never started (Backlog, waiting to begin): its **base branch**, flagged, with no changes.
//!
//! A file's [`PieceTag`]s name the pieces of the ticket's plan that changed it (d0133); none until helpers exist.
//!
//! **Read-only, and never the user's checkout** (d0087): files on disk are read only inside a ticket's worktree;
//! everything else comes from git objects of the project's repository (`ls-tree`, `cat-file`, `diff` between
//! commits). Paths are confined: relative, no `.`/`..`/`.git` parts, and a file on disk must resolve inside the
//! worktree (a symlink out is refused). Diffs and reads keep the Files tab's limits ([`MAX_FILE_LINES`],
//! [`MAX_READ_BYTES`], binary files by size).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

use super::diff::short_sha;
use super::project_files::is_running;
use super::tickets::Ticket;
use super::{Board, BoardError, Refusal};
use crate::domain::{Status, TicketKey};
use crate::git::diff::{
    ChangedFile, DIFF_CONTEXT, DiffSpec, FileDiff, FileStatus, MAX_FILE_LINES, MAX_READ_BYTES,
    looks_binary, new_file_diff,
};
use crate::git::{Git, GitError};

/// The most matches `files.search` returns; [`FilesSearch::total`] counts them all.
pub const SEARCH_LIMIT: usize = 50;

/// Where the Files tab reads from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesFrom {
    /// The ticket's worktree on disk: "SHOP-22's worktree", uncommitted edits included.
    Worktree,
    /// The ticket's branch, from git (its worktree is gone).
    Branch,
    /// The ticket never started: its base branch, labelled so (FTB-01).
    Base,
}

/// What a Files reply shows: "SHOP-22's worktree · otaq/SHOP-22 · from main".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesSource {
    pub key: TicketKey,
    pub from: FilesFrom,
    /// The branch shown: `otaq/SHOP-22`, or the base branch itself for [`FilesFrom::Base`].
    pub branch: String,
    /// What the changes are against: `main`.
    pub base_branch: String,
    /// Where the ticket left its base; `None` before it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_short: Option<String>,
}

/// How a file changed, for its mark in the tree and the search: "M +4 −1".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub status: FileStatus,
    pub added: u32,
    pub removed: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    /// Some of the change isn't committed yet (edited on disk, staged, or untracked).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncommitted: bool,
}

/// How a piece touched the ticket's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagKind {
    /// Its helper's work was merged into the ticket's branch and changed the file ("40.1").
    Merged,
    /// Its helper is working and has changed the file in its own worktree ("40.2 ✎").
    Writing,
}

/// A file's tag: the piece of the ticket's plan that changed it (d0133). Empty until helpers exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PieceTag {
    /// The piece's number within its plan: 1 for "40.1".
    pub piece: u32,
    pub kind: TagKind,
}

/// What a tree entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Folder,
    File,
    /// A symbolic link (git stores its target as the content).
    Link,
    /// A submodule: shown, never opened.
    Submodule,
}

/// One folder's entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    /// `middleware.ts`.
    pub name: String,
    /// `src/middleware.ts`: what `files.read`, `files.diff` and a folder's `files.tree` take.
    pub path: String,
    pub kind: EntryKind,
    /// Files: how it changed; `None` when it didn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<FileChange>,
    /// Folders: how many changed files are inside, at any depth.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub changed_below: u32,
    /// The pieces that changed the file, merged ones first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<PieceTag>,
}

/// `files.tree`: one folder's entries, folders first, then by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesTree {
    pub source: FilesSource,
    /// The folder: empty for the top.
    pub path: String,
    pub entries: Vec<TreeEntry>,
    /// The changed files in the whole tree: "Changed · 3".
    pub changed: u32,
}

/// One search match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMatch {
    pub path: String,
    /// `login.spec.ts`.
    pub name: String,
    /// `e2e`: the folder it is in, empty at the top.
    pub folder: String,
    /// The matched characters in `path`, as `[start, end)` character offsets.
    pub hit: [u32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<FileChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<PieceTag>,
}

/// `files.search`: file names across the whole tree, best first (FTB-02).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesSearch {
    pub source: FilesSource,
    pub query: String,
    /// At most [`SEARCH_LIMIT`].
    pub matches: Vec<FileMatch>,
    /// Every match, before the cut.
    pub total: u32,
}

/// One changed file of All changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedEntry {
    pub file: ChangedFile,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncommitted: bool,
    /// The pieces that changed it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<PieceTag>,
}

/// `files.changes`: every changed file, by path, without hunks; each file's diff comes from `files.diff`
/// (FTB-04: "3 files · +13 −5 against main").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesChanges {
    pub source: FilesSource,
    pub files: Vec<ChangedEntry>,
    /// The sums over the ticket's files.
    pub added: u32,
    pub removed: u32,
}

/// One repo the ticket changed (tuq 123), with its changes: a row of the ticket's Repos section and a group of its
/// Changes (tuq 122, frames D1-A and CH-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoChanges {
    /// The repo's id (`Ticket.repos`, `ProjectInfo.repos`): what a files request's `repo` takes.
    pub repo: String,
    pub name: String,
    /// The project's home (tuq 121).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
    /// Its changed files, as `files.changes` with this `repo` answers; the source names its branch and base.
    pub changes: FilesChanges,
}

/// `files.repos`: the repos the ticket changed so far (commits beyond the base, or uncommitted files; asked of git
/// each time, never stored), in the project's order. A repo it only read isn't among them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketRepoChanges {
    pub key: TicketKey,
    pub repos: Vec<RepoChanges>,
    /// Without a home, the files left in the room's root outside every repo (141, [`Board::left_outside`]); left
    /// out when there are none.
    #[serde(
        default,
        skip_serializing_if = "crate::repos::room::OutsideFiles::is_empty"
    )]
    pub outside: crate::repos::room::OutsideFiles,
}

/// `files.read`: one file as it is (FTB-03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContent {
    pub source: FilesSource,
    pub path: String,
    /// The whole file's size in bytes.
    pub size: u64,
    /// Binary files carry no text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    /// The text, cut after [`MAX_FILE_LINES`] lines or [`MAX_READ_BYTES`] bytes.
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// "+4 −1 against main"; `None`: "not changed".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<FileChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<PieceTag>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Where a ticket's files come from (the project Files view reads its owners' the same way).
pub(super) struct Source {
    pub(super) info: FilesSource,
    /// Where git runs: the worktree for [`FilesFrom::Worktree`], else the project's repository (objects only).
    pub(super) cwd: PathBuf,
    /// The revision whose tree is listed: `HEAD` in the worktree, `refs/heads/<branch>` otherwise.
    pub(super) rev: String,
    /// The worktree on disk.
    pub(super) worktree: Option<PathBuf>,
    /// Worktrees: the commit the changes count from (where the ticket left `base_sha`).
    pub(super) from: Option<String>,
    /// The slot of [`TicketChangesCache`] its changes are kept in: the ticket's, or the ticket's in one repo.
    pub(super) cache_key: String,
    /// The room's other repos inside this one's worktree (a home's, tuq 121), relative to it; never its changes.
    pub(super) nested: Vec<String>,
    /// Where the repo sits in the ticket's room, for the pieces' tags.
    pub(super) room_folder: RoomFolder,
}

/// Where the repo a [`Source`] reads sits in its ticket's room: the pieces' tags name files from the room's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RoomFolder {
    /// A one-repo ticket: its room is the repo's worktree.
    OneRepo,
    /// At this folder from the room's root (`backend`; empty for the home, the root).
    At(String),
    /// A several-repo ticket whose room isn't on disk any more: no tags.
    Unknown,
}

/// Every change of a source, by path, with the pieces' tags.
#[derive(Debug)]
pub(super) struct Changes {
    pub(super) entries: Vec<ChangedEntry>,
    by_path: BTreeMap<String, (Option<FileChange>, Vec<PieceTag>)>,
    /// A worktree's untracked files (listed once here: the walk is slow in a big worktree); empty otherwise.
    untracked: HashSet<String>,
}

impl Changes {
    fn new(
        mut entries: Vec<ChangedEntry>,
        mut tags: HashMap<String, Vec<PieceTag>>,
        untracked: Vec<String>,
    ) -> Self {
        let mut by_path: BTreeMap<String, (Option<FileChange>, Vec<PieceTag>)> = BTreeMap::new();
        for entry in &mut entries {
            if let Some(tags) = tags.get(&entry.file.path) {
                entry.tags = tags.clone();
            }
        }
        for entry in &entries {
            by_path.entry(entry.file.path.clone()).or_default().0 = Some(file_change(entry));
        }
        for (path, tags) in tags.drain() {
            by_path.entry(path).or_default().1 = tags;
        }
        Self {
            entries,
            by_path,
            untracked: untracked.into_iter().collect(),
        }
    }

    fn change(&self, path: &str) -> (Option<FileChange>, Vec<PieceTag>) {
        self.by_path.get(path).cloned().unwrap_or_default()
    }

    /// The changed files (a path tagged but not changed in the end doesn't count).
    fn changed_paths(&self) -> impl Iterator<Item = &String> {
        self.by_path
            .iter()
            .filter(|(_, (change, _))| change.is_some())
            .map(|(path, _)| path)
    }
}

/// How long a ticket's changes are reused while its agent works: under a second look, so a working agent's
/// uncommitted edits show soon.
const WORKING_FRESH: Duration = super::project_files::WORKING_FRESH;

/// How long a ticket's changes are reused while no agent works in it (nothing moves its worktree but the user).
const IDLE_FRESH: Duration = Duration::from_secs(60);

/// Each ticket's changes as last read, for its Files tab and its sheet's count. Opening the tab asks for the tree,
/// All changes, the open file and the count at once, and every folder and file opened after it needs the changes
/// again: one read from git serves them all while the ticket's stamp holds. Cheap to clone; lives in memory.
#[derive(Debug, Clone, Default)]
pub struct TicketChangesCache {
    /// By ticket id. Each ticket's slot is held while its changes are read, so requests that arrive together read
    /// git once.
    tickets: Arc<Mutex<HashMap<String, Slot>>>,
}

/// One ticket's cached changes, held while they are read.
type Slot = Arc<tokio::sync::Mutex<Option<CachedChanges>>>;

#[derive(Debug)]
struct CachedChanges {
    stamp: ChangesStamp,
    at: Instant,
    changes: Arc<Changes>,
}

/// What must stay the same for a ticket's cached changes to stay right.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChangesStamp {
    status: Status,
    updated_at: i64,
    from: FilesFrom,
    cwd: PathBuf,
    rev: String,
    /// Worktrees: the commit the changes count from.
    since: Option<String>,
    /// The listed revision's commit.
    head: String,
    /// The index's (staging moves it).
    index_mtime: Option<SystemTime>,
}

impl TicketChangesCache {
    fn slot(&self, ticket: &str) -> Slot {
        self.tickets
            .lock()
            .expect("ticket changes")
            .entry(ticket.to_owned())
            .or_default()
            .clone()
    }
}

pub(super) fn file_change(entry: &ChangedEntry) -> FileChange {
    FileChange {
        status: entry.file.status,
        added: entry.file.added,
        removed: entry.file.removed,
        binary: entry.file.binary,
        uncommitted: entry.uncommitted,
    }
}

impl Board {
    /// `files.tree`: the entries of `folder` (empty: the top).
    pub async fn files_tree(&self, key: &str, folder: &str) -> Result<FilesTree, BoardError> {
        self.files_tree_in(key, folder, None).await
    }

    /// [`Self::files_tree`] in one of the ticket's repos (`None`: its one repo).
    pub async fn files_tree_in(
        &self,
        key: &str,
        folder: &str,
        repo: Option<&str>,
    ) -> Result<FilesTree, BoardError> {
        let folder = clean_path(folder, true)?;
        let ticket = self.ticket(key).await?;
        let source = self.files_source_in(&ticket, repo).await?;
        let changes = self.ticket_changes(&ticket, &source).await?;
        let git = self.git()?;

        let mut entries = match list_folder(git, &source.cwd, &source.rev, &folder).await {
            Ok(entries) => entries,
            // A worktree with no commit of its own yet has a HEAD all the same; an unborn one lists nothing.
            Err(GitError::Failed { .. }) if source.info.from == FilesFrom::Worktree => {
                BTreeMap::new()
            }
            Err(e) => return Err(e.into()),
        };
        // Files git doesn't list at this revision: untracked or staged ones, deleted ones.
        let mut extra: Vec<&String> = changes.by_path.keys().collect();
        extra.extend(changes.untracked.iter());
        for path in extra {
            let Some(rest) = under(path, &folder) else {
                continue;
            };
            match rest.split_once('/') {
                Some((name, _)) => {
                    entries
                        .entry(join_path(&folder, name))
                        .or_insert(EntryKind::Folder);
                }
                None => {
                    entries.entry(path.clone()).or_insert(EntryKind::File);
                }
            }
        }
        if entries.is_empty() && !folder.is_empty() {
            return Err(BoardError::NotFound(format!(
                "{folder} isn't a folder in {}",
                ticket.key
            )));
        }

        let mut list: Vec<TreeEntry> = entries
            .into_iter()
            .map(|(path, kind)| {
                let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
                let (change, tags, changed_below) = if kind == EntryKind::Folder {
                    let inside = changes
                        .changed_paths()
                        .filter(|p| under(p, &path).is_some())
                        .count();
                    (None, Vec::new(), u32::try_from(inside).unwrap_or(u32::MAX))
                } else {
                    let (change, tags) = changes.change(&path);
                    (change, tags, 0)
                };
                TreeEntry {
                    name,
                    path,
                    kind,
                    change,
                    changed_below,
                    tags,
                }
            })
            .collect();
        list.sort_by(|a, b| entry_order((a.kind, &a.name), (b.kind, &b.name)));
        Ok(FilesTree {
            changed: u32::try_from(changes.changed_paths().count()).unwrap_or(u32::MAX),
            source: source.info,
            path: folder,
            entries: list,
        })
    }

    /// `files.search`: file names matching `query` (ignoring case) across the whole tree, best first: the name
    /// starts with it, then a folder of the path does, then the name contains it, then the path does; changed
    /// files before unchanged ones, shorter paths first.
    pub async fn files_search(&self, key: &str, query: &str) -> Result<FilesSearch, BoardError> {
        self.files_search_in(key, query, None).await
    }

    /// [`Self::files_search`] in one of the ticket's repos.
    pub async fn files_search_in(
        &self,
        key: &str,
        query: &str,
        repo: Option<&str>,
    ) -> Result<FilesSearch, BoardError> {
        let ticket = self.ticket(key).await?;
        let source = self.files_source_in(&ticket, repo).await?;
        let query = query.trim().to_owned();
        if query.is_empty() {
            return Ok(FilesSearch {
                source: source.info,
                query,
                matches: Vec::new(),
                total: 0,
            });
        }
        let changes = self.ticket_changes(&ticket, &source).await?;
        let git = self.git()?;
        let mut paths: HashSet<String> = HashSet::new();
        match (&source.worktree, source.info.from) {
            (Some(wt), FilesFrom::Worktree) => {
                let tracked = git
                    .run(wt, &["--no-optional-locks", "ls-files", "-z"])
                    .await?;
                paths.extend(nul_paths(&tracked));
                paths.extend(changes.untracked.iter().cloned());
            }
            _ => {
                let all = git
                    .run(
                        &source.cwd,
                        &["ls-tree", "-r", "--name-only", "-z", &source.rev],
                    )
                    .await?;
                paths.extend(nul_paths(&all));
            }
        }
        paths.extend(changes.by_path.keys().cloned());

        let needle = query.to_lowercase();
        let mut ranked: Vec<(u8, bool, usize, String, [u32; 2])> = paths
            .into_iter()
            .filter_map(|path| {
                let (rank, hit) = rank(&path, &needle)?;
                let unchanged = changes.change(&path).0.is_none();
                Some((rank, unchanged, path.chars().count(), path, hit))
            })
            .collect();
        ranked.sort();
        let total = u32::try_from(ranked.len()).unwrap_or(u32::MAX);
        let matches = ranked
            .into_iter()
            .take(SEARCH_LIMIT)
            .map(|(_, _, _, path, hit)| {
                let (folder, name) = match path.rsplit_once('/') {
                    Some((folder, name)) => (folder.to_owned(), name.to_owned()),
                    None => (String::new(), path.clone()),
                };
                let (change, tags) = changes.change(&path);
                FileMatch {
                    path,
                    name,
                    folder,
                    hit,
                    change,
                    tags,
                }
            })
            .collect();
        Ok(FilesSearch {
            source: source.info,
            query,
            matches,
            total,
        })
    }

    /// `files.changes`: every changed file against the base, uncommitted ones included; no hunks.
    pub async fn files_changes(&self, key: &str) -> Result<FilesChanges, BoardError> {
        self.files_changes_in(key, None).await
    }

    /// [`Self::files_changes`] in one of the ticket's repos.
    pub async fn files_changes_in(
        &self,
        key: &str,
        repo: Option<&str>,
    ) -> Result<FilesChanges, BoardError> {
        let ticket = self.ticket(key).await?;
        self.ticket_files_changes(&ticket, repo).await
    }

    /// `files.repos`: the repos the ticket changed (123, [`crate::repos::tickets::changed`]), each with its changes.
    pub async fn files_repos(&self, key: &str) -> Result<TicketRepoChanges, BoardError> {
        let ticket = self.ticket(key).await?;
        let project = self.project(ticket.key.project.as_str()).await?;
        let changed =
            crate::repos::tickets::changed(self.store().pool(), self.git()?, &ticket.id).await?;
        let mut repos = Vec::with_capacity(changed.len());
        for row in changed {
            let changes = self
                .ticket_files_changes(&ticket, Some(&row.repo_id))
                .await?;
            repos.push(RepoChanges {
                home: project.repos.iter().any(|r| r.id == row.repo_id && r.home),
                repo: row.repo_id,
                name: row.name,
                changes,
            });
        }
        // Unread, the repos still answer: the list is only a reminder.
        let outside = self.left_outside(&ticket).await.unwrap_or_else(|e| {
            tracing::warn!(key = %ticket.key, error = %e, "can't list the files outside the repos");
            Default::default()
        });
        Ok(TicketRepoChanges {
            key: ticket.key,
            repos,
            outside,
        })
    }

    async fn ticket_files_changes(
        &self,
        ticket: &Ticket,
        repo: Option<&str>,
    ) -> Result<FilesChanges, BoardError> {
        let source = self.files_source_in(ticket, repo).await?;
        let changes = self.ticket_changes(ticket, &source).await?;
        let (added, removed) = changes.entries.iter().fold((0u32, 0u32), |(a, r), e| {
            (
                a.saturating_add(e.file.added),
                r.saturating_add(e.file.removed),
            )
        });
        Ok(FilesChanges {
            source: source.info,
            files: changes.entries.clone(),
            added,
            removed,
        })
    }

    /// `files.diff`: one file's hunks against the base, uncommitted edits included.
    pub async fn files_diff(&self, key: &str, path: &str) -> Result<FileDiff, BoardError> {
        self.files_diff_in(key, path, None).await
    }

    /// [`Self::files_diff`] in one of the ticket's repos.
    pub async fn files_diff_in(
        &self,
        key: &str,
        path: &str,
        repo: Option<&str>,
    ) -> Result<FileDiff, BoardError> {
        let path = clean_path(path, false)?;
        let ticket = self.ticket(key).await?;
        let not_changed =
            || BoardError::NotFound(format!("{path} isn't changed in {}", ticket.key));
        self.ticket_file_diff_in(&ticket, &path, DIFF_CONTEXT, repo)
            .await?
            .ok_or_else(not_changed)
    }

    /// The ticket's own change of `path` (already clean) in one of its repos (`None`: its one repo) against where it
    /// left its base, uncommitted edits included, with `context` unchanged lines around each change; `None` when it
    /// didn't change it.
    pub(crate) async fn ticket_file_diff_in(
        &self,
        ticket: &Ticket,
        path: &str,
        context: u32,
        repo: Option<&str>,
    ) -> Result<Option<FileDiff>, BoardError> {
        let source = self.files_source_in(ticket, repo).await?;
        let git = self.git()?;
        Ok(match (source.info.from, &source.worktree, &source.from) {
            (FilesFrom::Worktree, Some(wt), Some(from)) => {
                let untracked = self
                    .ticket_changes(ticket, &source)
                    .await?
                    .untracked
                    .contains(path);
                self.worktree_file_diff(wt, from, path, context, untracked)
                    .await?
            }
            (FilesFrom::Branch, _, _) => {
                let base_sha = source.info.base_sha.as_deref().unwrap_or_default();
                let spec = DiffSpec::since(base_sha, &source.rev);
                git.file_diff_with(&source.cwd, &spec, path, context)
                    .await?
            }
            _ => None,
        })
    }

    /// `files.read`: the file as it is: on disk in a worktree, else from git.
    pub async fn files_read(&self, key: &str, path: &str) -> Result<FileContent, BoardError> {
        self.files_read_in(key, path, None).await
    }

    /// [`Self::files_read`] in one of the ticket's repos.
    pub async fn files_read_in(
        &self,
        key: &str,
        path: &str,
        repo: Option<&str>,
    ) -> Result<FileContent, BoardError> {
        let path = clean_path(path, false)?;
        let ticket = self.ticket(key).await?;
        let source = self.files_source_in(&ticket, repo).await?;
        let missing = || BoardError::NotFound(format!("{path} isn't a file in {}", ticket.key));
        let git = self.git()?;

        let changes = self.ticket_changes(&ticket, &source).await?;
        let (change, tags) = changes.change(&path);
        let on_disk = match (&source.worktree, source.info.from) {
            (Some(wt), FilesFrom::Worktree) => Some(wt.clone()),
            _ => None,
        };

        let (bytes, size) = match &on_disk {
            Some(wt) => read_confined(wt, &path).await?.ok_or_else(missing)?,
            None => {
                let object = format!("{}:{path}", source.rev);
                let kind = git.run(&source.cwd, &["cat-file", "-t", &object]).await;
                if !matches!(kind.as_deref().map(str::trim), Ok("blob")) {
                    return Err(missing());
                }
                git.read_blob(&source.cwd, &source.rev, &path)
                    .await?
                    .ok_or_else(missing)?
            }
        };
        let (binary, text, truncated) = text_of(&bytes, size);
        Ok(FileContent {
            source: source.info,
            path,
            size,
            binary,
            text,
            truncated,
            change,
            tags,
        })
    }

    /// Where a ticket's files come from in one of its repos (`None`: its one repo): that repo's worktree, branch or
    /// base, from its own checkout.
    pub(super) async fn files_source_in(
        &self,
        ticket: &Ticket,
        repo_id: Option<&str>,
    ) -> Result<Source, BoardError> {
        let picked = self.picked_repo(ticket, repo_id).await?;
        let repo = picked.checkout.clone();
        let git = self.git()?;
        let work = picked.info.clone();
        let base_branch = work.base.branch().to_owned();
        let base_sha = match repo_id {
            None => self.current_base_sha(ticket).await?,
            Some(_) => {
                self.current_base_sha_in(ticket, &work, &repo.to_string_lossy())
                    .await?
            }
        };
        // The cache keeps each repo's changes apart; a one-repo request keeps the ticket's own slot.
        let cache_key = match repo_id {
            None => ticket.id.clone(),
            Some(id) => format!("{}/{id}", ticket.id),
        };
        let nested = picked.nested;
        let room_folder = if ticket.repos.len() < 2 {
            RoomFolder::OneRepo
        } else {
            match (ticket.room_root(), work.worktree.as_deref()) {
                (Some(root), Some(wt)) => match Path::new(wt).strip_prefix(&root) {
                    Ok(rel) => RoomFolder::At(rel.to_string_lossy().replace('\\', "/")),
                    Err(_) => RoomFolder::Unknown,
                },
                _ => RoomFolder::Unknown,
            }
        };

        if let (Some(branch), Some(base_sha)) = (work.branch, base_sha) {
            let info = FilesSource {
                key: ticket.key.clone(),
                from: FilesFrom::Branch,
                branch: branch.clone(),
                base_branch: base_branch.clone(),
                base_short: Some(short_sha(&base_sha)),
                base_sha: Some(base_sha.clone()),
            };
            let worktree = work.worktree.map(PathBuf::from).filter(|wt| wt.is_dir());
            if let Some(wt) = worktree {
                let from = match git.run(&wt, &["merge-base", &base_sha, "HEAD"]).await {
                    Ok(out) => out.trim().to_owned(),
                    Err(_) => base_sha,
                };
                return Ok(Source {
                    info: FilesSource {
                        from: FilesFrom::Worktree,
                        ..info
                    },
                    cwd: wt.clone(),
                    rev: "HEAD".to_owned(),
                    worktree: Some(wt),
                    from: Some(from),
                    cache_key,
                    nested,
                    room_folder,
                });
            }
            let rev = format!("refs/heads/{branch}");
            if branch_exists(git, &repo, &branch).await {
                return Ok(Source {
                    info,
                    cwd: repo,
                    rev,
                    worktree: None,
                    from: None,
                    cache_key,
                    nested,
                    room_folder,
                });
            }
        }
        Ok(Source {
            info: FilesSource {
                key: ticket.key.clone(),
                from: FilesFrom::Base,
                branch: base_branch.clone(),
                base_branch: base_branch.clone(),
                base_sha: None,
                base_short: None,
            },
            rev: format!("refs/heads/{base_branch}"),
            cwd: repo,
            worktree: None,
            from: None,
            cache_key,
            nested,
            room_folder,
        })
    }

    /// Every change of `ticket` read from `source` (its [`Self::files_source_in`]), from the cache while it holds
    /// ([`TicketChangesCache`]), else read from git once for every request waiting on it.
    pub(super) async fn ticket_changes(
        &self,
        ticket: &Ticket,
        source: &Source,
    ) -> Result<Arc<Changes>, BoardError> {
        if source.info.from == FilesFrom::Base {
            return Ok(Arc::new(self.files_changes_of(source).await?));
        }
        let slot = self.ticket_changes_cache.slot(&source.cache_key);
        let mut cached = slot.lock().await;
        let stamp = changes_stamp(self.git()?, ticket, source).await;
        let fresh = if is_running(ticket.status) {
            WORKING_FRESH
        } else {
            IDLE_FRESH
        };
        if let Some(c) = cached
            .as_ref()
            .filter(|c| c.stamp == stamp && c.at.elapsed() < fresh)
        {
            return Ok(c.changes.clone());
        }
        let changes = Arc::new(self.files_changes_of(source).await?);
        *cached = Some(CachedChanges {
            stamp,
            at: Instant::now(),
            changes: changes.clone(),
        });
        Ok(changes)
    }

    /// Every change of `source`, read from git.
    pub(super) async fn files_changes_of(&self, source: &Source) -> Result<Changes, BoardError> {
        let git = self.git()?;
        let (entries, untracked) = match (source.info.from, &source.worktree, &source.from) {
            (FilesFrom::Worktree, Some(wt), Some(from)) => {
                let (mut entries, mut untracked) = self.worktree_changes(wt, from).await?;
                // A home's worktree holds the room's other repos: their files are theirs, not the home's.
                if !source.nested.is_empty() {
                    let outside = |path: &str| {
                        !source
                            .nested
                            .iter()
                            .any(|n| path == n || under(path, n).is_some())
                    };
                    entries.retain(|e| outside(e.file.path.trim_end_matches('/')));
                    untracked.retain(|p| outside(p.trim_end_matches('/')));
                }
                (entries, untracked)
            }
            (FilesFrom::Branch, _, _) => {
                let base_sha = source.info.base_sha.as_deref().unwrap_or_default();
                let entries = git
                    .changed_files(&source.cwd, &DiffSpec::since(base_sha, &source.rev))
                    .await?
                    .into_iter()
                    .map(|file| ChangedEntry {
                        file,
                        uncommitted: false,
                        tags: Vec::new(),
                    })
                    .collect();
                (entries, Vec::new())
            }
            _ => (Vec::new(), Vec::new()),
        };
        let tags = match source.info.from {
            FilesFrom::Base => HashMap::new(),
            _ => self.piece_tags(&source.info.key, source).await?,
        };
        Ok(Changes::new(entries, tags, untracked))
    }

    /// The pieces that changed each path (d0133): a merged helper's recorded files ("40.1"), then a working helper's
    /// changes in its own worktree since it left the ticket's branch, uncommitted ones too ("40.2 ✎"). In a
    /// several-repo ticket, the repo `source` shows: a helper's recorded files are named from its room's root (piece
    /// 5), so only those inside this repo's folder count, by their path in the repo; and a working helper's changes are
    /// read in its own worktree of this repo, at the same folder of its room (as `Helpers::room_of` finds it).
    async fn piece_tags(
        &self,
        key: &TicketKey,
        source: &Source,
    ) -> Result<HashMap<String, Vec<PieceTag>>, BoardError> {
        let ticket = self.ticket(&key.to_string()).await?;
        let helpers = crate::helpers::store::of_ticket(self.store().pool(), &ticket.id).await?;
        let mut tags: HashMap<String, Vec<PieceTag>> = HashMap::new();
        let mut add = |path: String, piece: u32, kind: TagKind| {
            let list = tags.entry(path).or_default();
            if !list.iter().any(|t| t.piece == piece && t.kind == kind) {
                list.push(PieceTag { piece, kind });
            }
        };
        // Where this repo sits in a several-repo room (`backend`; empty for the home), and the other repos inside it.
        let (folder, nested) = match &source.room_folder {
            RoomFolder::OneRepo => (None, Vec::new()),
            RoomFolder::At(folder) => (Some(folder.as_str()), source.nested.clone()),
            RoomFolder::Unknown => return Ok(tags),
        };
        // A path named from the room's root, as this repo's: `backend/api.rs` is backend's `api.rs`; the home's are
        // the paths outside every other repo.
        let in_repo = |path: &str| -> Option<String> {
            match folder {
                None => Some(path.to_owned()),
                Some("") => (!nested.iter().any(|n| path == n || under(path, n).is_some()))
                    .then(|| path.to_owned()),
                Some(folder) => under(path, folder).map(str::to_owned),
            }
        };
        for helper in helpers
            .iter()
            .filter(|h| h.status == crate::helpers::HelperStatus::Merged)
        {
            for path in helper.files.iter().filter_map(|p| in_repo(p)) {
                add(path, helper.piece, TagKind::Merged);
            }
        }
        let branch = match folder {
            None => ticket.branch().map(str::to_owned),
            Some(_) => Some(source.info.branch.clone()),
        };
        let git = self.git()?;
        for helper in helpers.iter().filter(|h| {
            !matches!(
                h.status,
                crate::helpers::HelperStatus::Merged | crate::helpers::HelperStatus::Dropped
            )
        }) {
            let worktree = match folder {
                None | Some("") => PathBuf::from(&helper.worktree),
                Some(folder) => Path::new(&helper.worktree).join(folder),
            };
            let Some(branch) = branch.as_deref().filter(|_| worktree.is_dir()) else {
                continue;
            };
            let committed = git
                .run(
                    &worktree,
                    &[
                        "diff",
                        "--name-only",
                        "--no-renames",
                        &format!("{branch}...HEAD"),
                    ],
                )
                .await
                .unwrap_or_default();
            let uncommitted = crate::helpers::room::uncommitted(git, &worktree, &nested)
                .await
                .unwrap_or_default();
            for path in committed
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .chain(uncommitted)
            {
                add(path, helper.piece, TagKind::Writing);
            }
        }
        Ok(tags)
    }

    /// A worktree's changes since `from`: its commits, its uncommitted edits and its untracked files; and the
    /// untracked files' paths.
    async fn worktree_changes(
        &self,
        worktree: &Path,
        from: &str,
    ) -> Result<(Vec<ChangedEntry>, Vec<String>), BoardError> {
        let git = self.git()?;
        // Side by side: each walks the worktree, a slow walk in a big one.
        let spec = DiffSpec::working_tree(from);
        let (files, untracked, tracked) = tokio::join!(
            git.changed_files(worktree, &spec),
            git.untracked_files(worktree),
            git.uncommitted_tracked(worktree),
        );
        let (mut files, untracked) = (files?, untracked?);
        for path in &untracked {
            if let Some((bytes, size)) = read_entry(worktree, path).await {
                files.push(new_file_diff(path, &bytes, size).file);
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let uncommitted: HashSet<String> = tracked?
            .into_iter()
            .chain(untracked.iter().cloned())
            .collect();
        let entries = files
            .into_iter()
            .map(|file| ChangedEntry {
                uncommitted: uncommitted.contains(&file.path)
                    || file
                        .old_path
                        .as_ref()
                        .is_some_and(|p| uncommitted.contains(p)),
                file,
                tags: Vec::new(),
            })
            .collect();
        Ok((entries, untracked))
    }

    /// One file's diff in a worktree since `from`, with `context` lines around each change; `None` when it
    /// didn't change. An `untracked` file is new as a whole.
    async fn worktree_file_diff(
        &self,
        worktree: &Path,
        from: &str,
        path: &str,
        context: u32,
        untracked: bool,
    ) -> Result<Option<FileDiff>, BoardError> {
        let git = self.git()?;
        if untracked {
            return Ok(read_entry(worktree, path)
                .await
                .map(|(bytes, size)| new_file_diff(path, &bytes, size)));
        }
        Ok(git
            .file_diff_with(worktree, &DiffSpec::working_tree(from), path, context)
            .await?)
    }
}

/// A request's path, checked: relative, `/`-separated, no empty, `.`, `..` or `.git` part, no NUL or `\`.
/// A trailing `/` is dropped. Empty only where `top` allows it (the top folder).
pub fn clean_path(path: &str, top: bool) -> Result<String, BoardError> {
    let trimmed = path.trim_end_matches('/');
    let bad = |why: &str| {
        Err(BoardError::refused(
            Refusal::BadPath,
            format!("“{path}” can't be read: {why}"),
        ))
    };
    if trimmed.is_empty() {
        return if top {
            Ok(String::new())
        } else {
            bad("no path")
        };
    }
    if trimmed.starts_with('/') || Path::new(trimmed).is_absolute() {
        return bad("only paths inside the ticket's files");
    }
    if trimmed.contains('\0') || trimmed.contains('\\') {
        return bad("it has a character paths can't have");
    }
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return bad("only paths inside the ticket's files");
        }
        if part.eq_ignore_ascii_case(".git") {
            return bad("git's own files aren't shown");
        }
    }
    Ok(trimmed.to_owned())
}

/// The file at `path` in `worktree`, refusing anything that resolves outside it (a symlink out, a symlinked
/// folder out). `None` when there is no such file. At most [`MAX_READ_BYTES`], and the whole size.
async fn read_confined(worktree: &Path, path: &str) -> Result<Option<(Vec<u8>, u64)>, BoardError> {
    let io_error = |e: std::io::Error| BoardError::NotFound(format!("{path} can't be read: {e}"));
    let root = tokio::fs::canonicalize(worktree).await.map_err(io_error)?;
    let full = match tokio::fs::canonicalize(worktree.join(path)).await {
        Ok(full) => full,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(e)),
    };
    let inside = full.starts_with(&root)
        && full
            .strip_prefix(&root)
            .is_ok_and(|rest| rest.components().all(|c| matches!(c, Component::Normal(_))));
    if !inside {
        return Err(BoardError::refused(
            Refusal::BadPath,
            format!("“{path}” points outside the ticket's worktree"),
        ));
    }
    let meta = tokio::fs::metadata(&full).await.map_err(io_error)?;
    if !meta.is_file() {
        return Ok(None);
    }
    let file = tokio::fs::File::open(&full).await.map_err(io_error)?;
    let mut bytes = Vec::new();
    file.take(MAX_READ_BYTES)
        .read_to_end(&mut bytes)
        .await
        .map_err(io_error)?;
    Ok(Some((bytes, meta.len())))
}

/// An untracked entry as git would store it, never following a link: a file's first [`MAX_READ_BYTES`] and
/// size, or a symlink's target.
async fn read_entry(worktree: &Path, path: &str) -> Option<(Vec<u8>, u64)> {
    let full = worktree.join(path);
    let meta = tokio::fs::symlink_metadata(&full).await.ok()?;
    if meta.file_type().is_symlink() {
        let target = tokio::fs::read_link(&full).await.ok()?;
        let bytes = target.to_string_lossy().into_owned().into_bytes();
        let size = bytes.len() as u64;
        return Some((bytes, size));
    }
    if !meta.is_file() {
        return None;
    }
    let file = tokio::fs::File::open(&full).await.ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_READ_BYTES)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    Some((bytes, meta.len()))
}

/// The stamp of `ticket`'s changes read from `source`: its fields, and the listed revision's commit with the index's
/// time (one `git` call; a failed one reads as empty).
async fn changes_stamp(git: &Git, ticket: &Ticket, source: &Source) -> ChangesStamp {
    let out = git
        .run(
            &source.cwd,
            &["rev-parse", &source.rev, "--git-path", "index"],
        )
        .await
        .unwrap_or_default();
    let mut lines = out.lines();
    let head = lines.next().unwrap_or_default().to_owned();
    let index_mtime = match lines.next() {
        Some(index) => tokio::fs::metadata(source.cwd.join(index))
            .await
            .and_then(|m| m.modified())
            .ok(),
        None => None,
    };
    ChangesStamp {
        status: ticket.status,
        updated_at: ticket.updated_at,
        from: source.info.from,
        cwd: source.cwd.clone(),
        rev: source.rev.clone(),
        since: source.from.clone(),
        head,
        index_mtime,
    }
}

/// One folder's entries at `rev` (`folder` empty: the top), by path: `git ls-tree` of that folder only, never the
/// whole tree.
pub(super) async fn list_folder(
    git: &Git,
    cwd: &Path,
    rev: &str,
    folder: &str,
) -> Result<BTreeMap<String, EntryKind>, GitError> {
    let mut args = vec!["--literal-pathspecs", "ls-tree", "-z", rev];
    let spec = format!("{folder}/");
    if !folder.is_empty() {
        args.extend(["--", spec.as_str()]);
    }
    let listed = git.run(cwd, &args).await?;
    let mut entries: BTreeMap<String, EntryKind> = BTreeMap::new();
    for record in listed.split('\0').filter(|r| !r.is_empty()) {
        let Some((meta, path)) = record.split_once('\t') else {
            continue;
        };
        let mut meta = meta.split(' ');
        let (mode, kind) = (meta.next().unwrap_or(""), meta.next().unwrap_or(""));
        let kind = match (kind, mode) {
            ("tree", _) => EntryKind::Folder,
            ("commit", _) => EntryKind::Submodule,
            (_, "120000") => EntryKind::Link,
            _ => EntryKind::File,
        };
        entries.insert(path.to_owned(), kind);
    }
    Ok(entries)
}

/// A tree's order: folders first, then by name ignoring case.
pub(super) fn entry_order(a: (EntryKind, &str), b: (EntryKind, &str)) -> std::cmp::Ordering {
    (a.0 != EntryKind::Folder)
        .cmp(&(b.0 != EntryKind::Folder))
        .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
        .then_with(|| a.1.cmp(b.1))
}

/// A file's bytes as the File view shows them: binary or not, the text cut after [`MAX_FILE_LINES`] lines, and
/// whether it was cut (`size` is the whole file's).
pub(super) fn text_of(bytes: &[u8], size: u64) -> (bool, String, bool) {
    if looks_binary(bytes) {
        return (true, String::new(), false);
    }
    let text = String::from_utf8_lossy(bytes);
    let cut = text
        .match_indices('\n')
        .nth(MAX_FILE_LINES - 1)
        .map(|(at, _)| at + 1);
    let (text, truncated) = match cut {
        Some(at) if at < text.len() => (text[..at].to_owned(), true),
        _ => (text.into_owned(), (bytes.len() as u64) < size),
    };
    (false, text, truncated)
}

pub(super) async fn branch_exists(git: &Git, repo: &Path, branch: &str) -> bool {
    let spec = format!("refs/heads/{branch}^{{commit}}");
    git.run(repo, &["rev-parse", "--verify", "--quiet", &spec])
        .await
        .is_ok()
}

pub(super) fn nul_paths(out: &str) -> impl Iterator<Item = String> + '_ {
    out.split('\0').filter(|p| !p.is_empty()).map(str::to_owned)
}

/// `path` relative to `folder` when it is inside it (any depth); the top folder holds everything.
pub(super) fn under<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    if folder.is_empty() {
        return Some(path);
    }
    path.strip_prefix(folder)?.strip_prefix('/')
}

pub(super) fn join_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// How well `path` matches `needle` (lowercase), lower is better, and the matched characters.
pub(super) fn rank(path: &str, needle: &str) -> Option<(u8, [u32; 2])> {
    let lower = path.to_lowercase();
    // Lowercasing can change lengths outside ASCII: count the hit in characters of the lowercased path, which
    // is the same as the path's for every name a repository usually has.
    let hit = |byte: usize| {
        let start = lower[..byte].chars().count() as u32;
        [start, start + needle.chars().count() as u32]
    };
    let name_at = lower.rfind('/').map_or(0, |i| i + 1);
    if lower[name_at..].starts_with(needle) {
        return Some((0, hit(name_at)));
    }
    let mut at = 0;
    for part in lower[..name_at].split('/') {
        if !part.is_empty() && part.starts_with(needle) {
            return Some((1, hit(at)));
        }
        at += part.len() + 1;
    }
    if let Some(i) = lower[name_at..].find(needle) {
        return Some((2, hit(name_at + i)));
    }
    lower.find(needle).map(|i| (3, hit(i)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside() {
        assert_eq!(clean_path("src/lib/", false).unwrap(), "src/lib");
        assert_eq!(clean_path("", true).unwrap(), "");
        for bad in [
            "",
            "../etc/passwd",
            "src/../../x",
            "/etc/passwd",
            "./a",
            "a//b",
            ".git/config",
            "sub/.GIT/HEAD",
            "a\\b",
        ] {
            let err = clean_path(bad, false).unwrap_err();
            assert_eq!(err.refusal(), Some(Refusal::BadPath), "{bad}");
        }
    }

    #[test]
    fn names_rank_before_folders_and_contains() {
        let needle = "log";
        assert_eq!(rank("e2e/login.spec.ts", needle), Some((0, [4, 7])));
        assert_eq!(rank("src/app/login/page.tsx", needle), Some((1, [8, 11])));
        assert_eq!(rank("src/lib/catalog.ts", needle), Some((2, [12, 15])));
        assert_eq!(rank("src/LoginForm.tsx", needle), Some((0, [4, 7])));
        assert_eq!(rank("README.md", needle), None);
    }

    #[test]
    fn under_reads_any_depth() {
        assert_eq!(under("src/a/b.ts", "src"), Some("a/b.ts"));
        assert_eq!(under("srcx/b.ts", "src"), None);
        assert_eq!(under("b.ts", ""), Some("b.ts"));
    }
}
