//! The warm build store (WRM-02, WRM-05…WRM-07, d0082, d0085): a project's build stock for each of its repos at
//! `<app-data>/warm/<KEY>/<repo-name>/<n>/` (tuq 138), each entry's record, the lock that lets a Clear wait for a
//! running copy, replace (forward only), the trash, and Clear.
//!
//! - **The stock** is `warm/<KEY>/<repo-name>/` ([`stock_key`]: the project's key and its repo's name), so two
//!   projects on one repo, and two repos whose folders share a name, never share one. The API takes a [`Project`]:
//!   the stock of a project is the stock of its [`one_repo`](Project::one_repo); another repo's is that of the
//!   project's view [`for_repo`](Project::for_repo). Each stock is marked by its marker file ([`stock_marker_name`]).
//!   Each numbered child `<n>/` is one **entry**: a worktree's gitignored files as laid out there, plus the record file
//!   ([`record_file_name`]): built at, base, from, kept at, and the project it was kept for; and the times file
//!   ([`times_file_name`], [`TrackedTimes`]): the tracked files' modified times in the kept worktree (Q71). Seeding
//!   skips both. They move with the entry. Entry numbers only grow ([`WarmBuilds::next_entry`]). On a disk that can
//!   clone the stock holds one entry (M19-a: behaviour as before).
//! - **Warm builds on** for a project's repo ([`WarmBuilds::enabled`]): that repo's switch is on ([`repo_settings`]).
//!   The data folder's disk decides only how a build is handed over ([`WarmBuilds::mode`]): cloned where it can clone,
//!   renamed where it can't (M19-b).
//! - **The lock**, one per stock: a seed holds a **reader** slot, named by its ticket, while it clones the newest
//!   entry ([`WarmBuilds::read`]). Replace and Clear take the **writer** slot and wait for the readers; while a writer
//!   waits, no new reader starts, so a Clear never waits for more than the copies already running.
//!   [`WarmBuilds::status`] says who is copying, for "Clearing… (waiting for SHOP-21's copy)".
//! - **Claims** ([`WarmBuilds::claim`]): a ticket that takes an entry claims it first, so two tickets never share one.
//!   A Clear waits for the claims too. Once its build is renamed into the worktree, the rest of the entry goes to the
//!   trash ([`WarmBuilds::taken`]).
//! - **Replace** ([`WarmBuilds::replace`]): the caller moves the new files into `<KEY>/<repo-name>.incoming/`
//!   ([`WarmBuilds::incoming`], one keep at a time per stock), then, under the writer slot, an older build is dropped
//!   and a newer one is renamed in as the next entry; the entries before it go to the trash.
//! - **Add and evict** ([`WarmBuilds::add_entry`], [`WarmBuilds::evict`]): where builds are renamed, not cloned, a
//!   build is always added as the next entry, and the stock ([`crate::ticket_env::stock`]) moves the entries over its
//!   limit that no ticket has claimed to the trash.
//! - **The trash** is `<KEY>/<repo-name>.trash/`: entries are renamed into it ([`WarmBuilds::to_trash`]) and deleted in
//!   the background, one pass at a time per stock.
//! - **Clear** ([`WarmBuilds::clear`]) renames the whole stock into the trash under the writer slot. It never turns the
//!   switch off.
//! - At service start, first [`carry_over`]: a stock of today's format kept in the layout before tuq 138
//!   (`warm/<repo-name>/`) moves to `warm/<KEY>/<repo-name>/` of the project whose repo it is, with its ledger. Then
//!   [`remove_interrupted`]: warm builds kept before today's stock format (an older marker, no marker, a `.mig`
//!   folder) and old-layout stocks no project claimed are thrown away once (056); children of a stock that aren't
//!   entries, and `.incoming` and `.old` folders left by a crash, are deleted; the trash is emptied in the
//!   background.
//! - Each change (kept, replaced, cleared, a Clear starting to wait) publishes one [`Event::WarmBuildChanged`].
//!
//! Nothing here knows any build tool: every gitignored file is treated the same.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, Notify, OwnedMutexGuard, oneshot};

use super::clone::{CloneProbe, CloneSupport, remove_tree};
use super::usage::ReadProbe;
use crate::board::settings::ProjectSettings;
use crate::board::{Board, BoardError};
use crate::data_dir::{DataDir, DataDirError, warm_sibling};
use crate::domain::key::ProjectKey;
use crate::naming;
use crate::protocol::Event;
use crate::service::EventBus;
use crate::store::now_ms;
use crate::store::projects::Project;
use crate::ticket_env::handoff::HandoffMode;
use crate::ticket_env::stock::{self, Added};

/// The record file inside a warm build: `.otaq-warm.json`. Its leading dot and Otaq's name keep it clear of a
/// project's own files; seeding skips it.
pub fn record_file_name() -> String {
    format!(".{}-warm.json", naming::COMMAND_NAME)
}

/// What a warm build remembers about where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarmRecord {
    /// The worktree's `HEAD` when it was kept (the seed's commit for the timestamp trick).
    pub built_at: String,
    /// `git merge-base HEAD <base branch>` at that moment, for "forward only".
    pub base: String,
    /// The ticket it was kept from: `SHOP-21`.
    pub from: String,
    /// When it was kept, in milliseconds since the epoch.
    pub kept_at: i64,
    /// The id of the project it was kept for (what [`carry_over`] goes by for a stock of the layout before tuq 138).
    #[serde(default)]
    pub project: String,
}

impl WarmRecord {
    /// Reads the record of the warm build at `folder`; `None` when there is none or it can't be read.
    pub fn read(folder: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(folder.join(record_file_name())).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Writes the record into `folder`.
    pub fn write(&self, folder: &Path) -> io::Result<()> {
        let json = serde_json::to_string_pretty(self).expect("the record serializes");
        std::fs::write(folder.join(record_file_name()), json)
    }
}

/// The times file inside a warm build: `.otaq-warm-times`, next to the record. Seeding skips it too.
pub fn times_file_name() -> String {
    format!(".{}-warm-times", naming::COMMAND_NAME)
}

/// The first entry of a times file: its format.
const TIMES_FORMAT: &str = "times 1";

/// The modified times of a worktree's tracked files where a build was made (Q71): recorded at Done into the warm
/// build's times file, or read from the user's checkout. A seeded worktree gives its unchanged tracked files these
/// times, so a file committed after the last build still looks newer than the build's output.
///
/// The file is compact for tens of thousands of files: NUL-separated entries, the first [`TIMES_FORMAT`], then one
/// `<seconds> <nanoseconds> <path>` per file (times since the epoch; paths as `git ls-files -z` gives them).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackedTimes(HashMap<String, std::time::SystemTime>);

impl TrackedTimes {
    /// The modified times of `files` (relative to `root`) on disk. A symlink's own time, not followed; a file that
    /// isn't there is left out.
    pub fn measure(root: &Path, files: &[String]) -> Self {
        Self(
            files
                .iter()
                .filter_map(|file| {
                    let time = std::fs::symlink_metadata(root.join(file))
                        .and_then(|m| m.modified())
                        .ok()?;
                    Some((file.clone(), time))
                })
                .collect(),
        )
    }

    /// The recorded time of `file`.
    pub fn get(&self, file: &str) -> Option<std::time::SystemTime> {
        self.0.get(file).copied()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Reads the times file of the warm build at `folder`; `None` when there is none (a warm build kept before the
    /// times were recorded) or it can't be read.
    pub fn read(folder: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(folder.join(times_file_name())).ok()?;
        let mut entries = text.split('\0');
        if entries.next() != Some(TIMES_FORMAT) {
            return None;
        }
        let mut times = HashMap::new();
        for entry in entries.filter(|e| !e.is_empty()) {
            let mut parts = entry.splitn(3, ' ');
            let (Some(secs), Some(nanos), Some(path)) = (parts.next(), parts.next(), parts.next())
            else {
                return None;
            };
            let since = std::time::Duration::new(secs.parse().ok()?, nanos.parse().ok()?);
            times.insert(path.to_owned(), std::time::SystemTime::UNIX_EPOCH + since);
        }
        Some(Self(times))
    }

    /// Writes the times file into `folder`.
    pub fn write(&self, folder: &Path) -> io::Result<()> {
        use std::io::Write;
        let file = std::fs::File::create(folder.join(times_file_name()))?;
        let mut out = io::BufWriter::new(file);
        out.write_all(TIMES_FORMAT.as_bytes())?;
        for (path, time) in &self.0 {
            // A time before the epoch doesn't happen on a build machine; it reads as the epoch.
            let since = time
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .unwrap_or_default();
            write!(out, "\0{} {} {path}", since.as_secs(), since.subsec_nanos())?;
        }
        out.flush()
    }
}

/// The folder name a project's worktrees go under: its repository folder's name, as in `wt/`, `res/` and
/// `reports/`. (Its warm builds go by [`stock_key`].)
pub fn repo_name(project: &Project) -> String {
    folder_name(&project.one_repo().path).unwrap_or_else(|| project.name.clone())
}

/// The last component of `path`: a repo folder's name.
fn folder_name(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

/// The stock of the project's repo ([`Project::one_repo`]; another repo's through [`Project::for_repo`]):
/// `"<KEY>/<repo name>"`, `SHOP/shop-web`. Its folder is `warm/<KEY>/<repo name>/` ([`DataDir::warm_path`]); the
/// store keys its lock, claims and events by it.
pub fn stock_key(project: &Project) -> String {
    format!("{}/{}", project.key, project.one_repo().name)
}

/// The settings of the project's repo ([`Project::one_repo`]) as warm builds read them: its switch, env files and
/// setup command (137). For a one-repo project they are its settings.
pub async fn repo_settings(
    board: &Board,
    project: &Project,
) -> Result<ProjectSettings, BoardError> {
    board
        .settings_in_repo(&project.key, &project.one_repo().id)
        .await
}

/// The marker file of a stock: `warm/<KEY>/<repo-name>/.otaq-stock`. A folder in `warm/` without it is a warm build
/// from before the stock, thrown away at start (056).
pub fn stock_marker_name() -> String {
    format!(".{}-stock", naming::COMMAND_NAME)
}

/// What the marker file holds: the stock's format. `stock 2` (056): builds trimmed to what recent tickets used; a
/// stock of any other format is thrown away once at start ([`remove_interrupted`]).
const STOCK_FORMAT: &str = "stock 2";

/// `<repo-name>.incoming`, `<repo-name>.old` or `<repo-name>.usage`, next to the stock in `warm/<KEY>/`.
fn sibling(data: &DataDir, stock: &str, suffix: &str) -> Result<PathBuf, DataDirError> {
    Ok(warm_sibling(&data.warm_path(stock)?, suffix))
}

/// Whether a folder in `warm/` is one of the store's own temporary folders, or the probe's, never a stock.
fn is_temporary(name: &str) -> bool {
    name.starts_with('.')
        || crate::data_dir::WARM_SIBLING_SUFFIXES
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

/// The entry number of a child of a stock: `0`, `12`; `None` for anything else (`012`, `+1`, the marker).
fn entry_number(name: &str) -> Option<u64> {
    let n: u64 = name.parse().ok()?;
    (n.to_string() == name).then_some(n)
}

/// One entry of a stock, `warm/<KEY>/<repo-name>/<n>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub n: u64,
    pub path: PathBuf,
    /// `None` for an entry without a record (no seed commit, so no timestamp trick).
    pub record: Option<WarmRecord>,
}

/// The entries of the stock at `parent`, by number. Blocking.
fn entries_in(parent: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = entry_number(&e.file_name().to_string_lossy())?;
            let path = e.path();
            path.is_dir().then(|| Entry {
                n,
                record: WarmRecord::read(&path),
                path,
            })
        })
        .collect();
    entries.sort_by_key(|e| e.n);
    entries
}

/// The entries of `warm/<repo>`, by number. Blocking.
fn entries_blocking(data: &DataDir, repo: &str) -> Vec<Entry> {
    data.warm_path(repo)
        .map(|parent| entries_in(&parent))
        .unwrap_or_default()
}

/// The newest entry of the stock at `parent` (the highest number). Blocking.
fn newest_in(parent: &Path) -> Option<Entry> {
    entries_in(parent).pop()
}

/// Makes `parent` a stock: the folder and its marker.
fn make_stock(parent: &Path) -> io::Result<()> {
    DataDir::ensure_dir(parent)?;
    let marker = parent.join(stock_marker_name());
    if !marker.is_file() {
        std::fs::write(marker, STOCK_FORMAT)?;
    }
    Ok(())
}

/// What [`remove_interrupted`] found at service start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Interrupted {
    /// Folders (and a half-written ledger, or an old-layout stock's ledger) a crash or an older Otaq left, deleted.
    pub removed: usize,
    /// Warm builds kept before this format (056): stocks of an older format, builds from before the stock,
    /// `<repo>.mig` folders and stocks of the layout before tuq 138 no project claimed, renamed into their trash.
    pub thrown_away: usize,
    /// The stocks whose trash still holds something ([`stock_key`]s; a bare repo name for the trash of the layout
    /// before tuq 138): [`WarmBuilds::empty_trash_later`] empties them in the background.
    pub trash: Vec<String>,
}

/// Whether the stock at `parent` is of today's format: its marker holds [`STOCK_FORMAT`].
fn is_current_stock(parent: &Path) -> bool {
    std::fs::read_to_string(parent.join(stock_marker_name()))
        .is_ok_and(|format| format.trim() == STOCK_FORMAT)
}

/// Whether `path`, the folder `name` in `warm/`, is a project's folder holding its stocks (`warm/SHOP/`, tuq 138):
/// named like a project key, and not itself a stock (a stock of the layout before, kept for a repo folder named like
/// a key, has its marker).
fn is_project_folder(path: &Path, name: &str) -> bool {
    ProjectKey::new(name).is_ok() && path.is_dir() && !path.join(stock_marker_name()).exists()
}

/// The names in `dir`, sorted; none when it can't be read.
fn sorted_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Renames `folder` into the trash of `stock` at start (056). False when it couldn't (left as it is, logged).
fn throw_away(data: &DataDir, stock: &str, folder: &Path) -> bool {
    let renamed = data
        .warm_trash_path(stock)
        .map_err(io::Error::other)
        .and_then(|trash| {
            DataDir::ensure_dir(&trash)?;
            std::fs::rename(folder, trash.join(format!("{}-start", now_ms())))
        });
    match renamed {
        Ok(()) => {
            tracing::info!(warm_build = %stock, folder = %folder.display(), "an old warm build thrown away");
            true
        }
        Err(e) => {
            tracing::warn!(warm_build = %stock, error = %e, "can't throw an old warm build away; left as it is");
            false
        }
    }
}

/// Moves the stocks kept in the layout before tuq 138 (`warm/<repo folder name>/`, of today's format) to
/// `warm/<KEY>/<repo name>/`, the stock of the project whose repo it is, once at service start before
/// [`remove_interrupted`]: the project its newest entry's record names ([`WarmRecord::project`]) when that project
/// has a repo of that folder name, else the only project that has one. Its usage ledger `<name>.usage` moves with
/// it. A stock no project claims, or whose new place is taken already, is left for [`remove_interrupted`] to throw
/// away. A move that fails is logged and left the same way. Returns how many moved. Blocking.
pub fn carry_over(data: &DataDir, projects: &[Project]) -> usize {
    let warm = data.warm_dir();
    let mut moved = 0;
    for name in sorted_names(&warm) {
        let from = warm.join(&name);
        if is_temporary(&name) || !from.is_dir() || !is_current_stock(&from) {
            continue;
        }
        let claiming: Vec<(&Project, &crate::repos::Repo)> = projects
            .iter()
            .flat_map(|p| p.repos.iter().map(move |r| (p, r)))
            .filter(|(_, r)| folder_name(&r.path).as_deref() == Some(name.as_str()))
            .collect();
        let named = entries_in(&from)
            .iter()
            .rev()
            .filter_map(|e| e.record.as_ref())
            .find_map(|record| claiming.iter().find(|(p, _)| p.id == record.project));
        let only = match claiming.as_slice() {
            [only] => Some(only),
            _ => None,
        };
        let Some((project, repo)) = named.or(only) else {
            continue;
        };
        let stock = format!("{}/{}", project.key, repo.name);
        let Ok(to) = data.warm_path(&stock) else {
            continue;
        };
        if to.exists() {
            continue;
        }
        match move_stock(&warm, &name, &to) {
            Ok(()) => {
                moved += 1;
                tracing::info!(warm_build = %stock, from = %from.display(), "a warm build stock moved to its project's folder");
                let (ledger, new_ledger) = (
                    warm.join(format!("{name}.usage")),
                    warm_sibling(&to, "usage"),
                );
                if ledger.is_file()
                    && !new_ledger.exists()
                    && let Err(e) = std::fs::rename(&ledger, &new_ledger)
                {
                    tracing::warn!(warm_build = %stock, error = %e, "can't move the stock's usage ledger; it starts again");
                }
            }
            Err(e) => {
                tracing::warn!(warm_build = %stock, error = %e, "can't move a warm build stock to its project's folder");
            }
        }
    }
    moved
}

/// Renames the stock `warm/<name>` to `to`, `warm/<KEY>/<repo name>`; through `warm/.carry-<name>` when `<name>` is
/// the key, so the project's folder can take its place (a crash in between leaves a temporary folder, deleted at
/// start).
fn move_stock(warm: &Path, name: &str, to: &Path) -> io::Result<()> {
    let project_dir = to.parent().expect("a stock is in its project's folder");
    let mut from = warm.join(name);
    if project_dir == from {
        let hop = warm.join(format!(".carry-{name}"));
        std::fs::rename(&from, &hop)?;
        from = hop;
    }
    DataDir::ensure_dir(project_dir)?;
    std::fs::rename(&from, to)
}

/// [`carry_over`] with the board's projects, off the async threads: what the service runs at start before
/// [`remove_interrupted`].
pub async fn carry_over_old_stocks(data: &DataDir, board: &Board) {
    let projects = match board.projects().await {
        Ok(projects) => projects,
        Err(e) => {
            tracing::warn!(error = %e, "can't read the projects; old warm build stocks aren't carried over");
            return;
        }
    };
    let data = data.clone();
    let moved = tokio::task::spawn_blocking(move || carry_over(&data, &projects))
        .await
        .unwrap_or(0);
    if moved > 0 {
        tracing::info!(moved, "warm build stocks moved to their projects' folders");
    }
}

/// Puts `warm/` in order before anything uses the store, once at service start (after [`carry_over`]). In each
/// project's folder `warm/<KEY>/` (tuq 138):
///
/// 1. Warm builds kept before this format are thrown away, once (056): a stock whose marker isn't [`STOCK_FORMAT`],
///    a warm build from before the stock (no marker) and a `<repo>.mig` folder an older start left are renamed into
///    `<repo>.trash/`. A stock made after that is of today's format and never thrown away again, so no "done" flag
///    is needed. A rename that fails leaves the folder as it is (logged). Worktrees aren't touched.
/// 2. Children of a stock that are neither entries nor the marker (half-made entries) are deleted.
/// 3. The `<repo>.incoming/` and `<repo>.old/` folders a crash left are deleted. They are Otaq's own temporary
///    folders, not leftovers to confirm. The usage ledger `<repo>.usage` stays; a half-written `<repo>.usage.tmp` is
///    deleted.
/// 4. The trash is **not** emptied here (it may be large): its stocks are returned, to empty in the background.
///
/// Directly in `warm/`, the layout before tuq 138: every warm build (a stock [`carry_over`] didn't move, of any
/// format) is thrown away into `warm/<repo>.trash/`, a ledger left there is deleted, and the temporary folders (and
/// the probe's) are deleted as above.
pub fn remove_interrupted(data: &DataDir) -> Interrupted {
    let mut found = Interrupted::default();
    let warm = data.warm_dir();
    for name in sorted_names(&warm) {
        let path = warm.join(&name);
        if is_project_folder(&path, &name) {
            for child in sorted_names(&path) {
                tidy(data, Some(&name), &path.join(&child), &child, &mut found);
            }
        } else {
            tidy(data, None, &path, &name, &mut found);
        }
    }
    found.trash.sort();
    found.trash.dedup();
    found
}

/// [`remove_interrupted`] for `name` at `path`, in the project folder `warm/<key>/`, or (`None`) directly in `warm/`.
fn tidy(data: &DataDir, key: Option<&str>, path: &Path, name: &str, found: &mut Interrupted) {
    let stock_of = |repo: &str| match key {
        Some(key) => format!("{key}/{repo}"),
        None => repo.to_owned(),
    };
    let own = !name.starts_with('.');
    if own && name.ends_with(".usage.tmp") {
        if path.is_file() && std::fs::remove_file(path).is_ok() {
            found.removed += 1;
        }
        return;
    }
    if is_temporary(name) {
        if own && name.ends_with(".usage") {
            // The usage ledger: a file beside the stock, kept; one left directly in `warm/` lost its stock.
            if key.is_none() && path.is_file() && std::fs::remove_file(path).is_ok() {
                found.removed += 1;
            }
        } else if let Some(repo) = name.strip_suffix(".trash").filter(|_| own) {
            if std::fs::read_dir(path).is_ok_and(|mut d| d.next().is_some()) {
                found.trash.push(stock_of(repo));
            } else if key.is_none() {
                // An emptied trash of the layout before tuq 138: nothing comes into it any more.
                let _ = std::fs::remove_dir(path);
            }
        } else if let Some(repo) = name.strip_suffix(".mig").filter(|_| own) {
            let stock = stock_of(repo);
            if throw_away(data, &stock, path) {
                found.thrown_away += 1;
                found.trash.push(stock);
            }
        } else {
            remove_tree(path);
            found.removed += 1;
        }
        return;
    }
    if !path.is_dir() {
        return;
    }
    if key.is_none() || !is_current_stock(path) {
        let stock = stock_of(name);
        if throw_away(data, &stock, path) {
            found.thrown_away += 1;
            found.trash.push(stock);
        }
        return;
    }
    let marker = stock_marker_name();
    for child in std::fs::read_dir(path).into_iter().flatten().flatten() {
        let child_name = child.file_name().to_string_lossy().into_owned();
        let entry = entry_number(&child_name).is_some() && child.path().is_dir();
        if !entry && child_name != marker {
            remove_tree(&child.path());
            found.removed += 1;
        }
    }
}

#[derive(Debug)]
pub enum WarmError {
    /// The project's folder name can't be a folder name.
    Path(DataDirError),
    Io {
        path: PathBuf,
        error: io::Error,
    },
    Board(BoardError),
}

impl fmt::Display for WarmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(e) => write!(f, "{e}"),
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
            Self::Board(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for WarmError {}

impl From<DataDirError> for WarmError {
    fn from(e: DataDirError) -> Self {
        Self::Path(e)
    }
}

impl From<BoardError> for WarmError {
    fn from(e: BoardError) -> Self {
        Self::Board(e)
    }
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> WarmError + '_ {
    move |error| WarmError::Io {
        path: path.to_owned(),
        error,
    }
}

/// Who is copying from a stock, and whether a Clear waits for them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarmStatus {
    /// The tickets whose new worktrees are being seeded from it now, or that have claimed one of its entries:
    /// `["SHOP-21"]`.
    pub copying: Vec<String>,
    /// A Clear (or the switch turned off) waits for those copies, then clears.
    pub clearing: bool,
}

/// One entry of a stock, for Settings and Cleanup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarmEntryInfo {
    /// Its number: `0`.
    pub entry: u64,
    pub path: String,
    pub size_bytes: u64,
    /// The short SHA it was built at; `None` without a record (as are `from` and `kept_at`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_at: Option<i64>,
    /// The ticket that has claimed it, while it takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_by: Option<String>,
}

/// One stock in `warm/`, for Settings and Cleanup (`warm.list`). The size is the sum of its entries; the record
/// fields are its newest entry's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarmBuildInfo {
    /// The stock ([`stock_key`]): `SHOP/shop-web`, its folder `warm/SHOP/shop-web`. It names it in `warm.clear`.
    pub repo: String,
    pub path: String,
    /// The key of the project it belongs to; `None` for a folder no project owns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The sum of its entries' file sizes (apparent size, as Cleanup shows for worktrees).
    pub size_bytes: u64,
    /// The short SHA its newest entry was built at; `None` without a record (as are `from` and `kept_at`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_at: Option<i64>,
    #[serde(flatten)]
    pub status: WarmStatus,
    /// Every entry, by number.
    #[serde(default)]
    pub entries: Vec<WarmEntryInfo>,
    /// How many entries the stock keeps; `None` until it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// The `warm.list` reply: whether warm builds are available at all (the switch's reason when not), how builds are
/// handed over on this disk, and every stock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarmList {
    pub support: CloneSupport,
    #[serde(default)]
    pub mode: HandoffMode,
    pub builds: Vec<WarmBuildInfo>,
}

/// What `warm.clear` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ClearOutcome {
    /// There was no warm build to clear.
    Nothing,
    /// Cleared (its folder is deleted in the background).
    Cleared,
    /// Waiting for these tickets' copies and claims; it clears when they end, and publishes
    /// [`Event::WarmBuildChanged`].
    Waiting { copying: Vec<String> },
}

/// The lock, the claims and the cached sizes of one stock.
#[derive(Default)]
struct Slots {
    /// The reader slots: an id and the ticket being seeded.
    readers: Vec<(u64, String)>,
    writer: bool,
    writers_waiting: u32,
    clearing: bool,
    /// The claimed entries and the ticket each is claimed by.
    claimed: HashMap<u64, String>,
    /// The entries a replace is moving to the trash now: never claimed.
    trashing: HashSet<u64>,
    /// The next entry number not handed out yet (at least the highest on disk plus one).
    next: Option<u64>,
    /// Bumped on every change of the folder, so cached sizes are known stale.
    generation: u64,
    /// `(generation, [(entry, size)])`.
    size: Option<(u64, Vec<(u64, u64)>)>,
    /// Held from moving the files into `.incoming` until replace is done with it: one keep at a time.
    incoming: Arc<AsyncMutex<()>>,
    /// A pass emptying the trash runs; `trash_again`: something came in meanwhile, so it goes once more.
    trash_busy: bool,
    trash_again: bool,
    /// A pass applying the stock limit runs; `limit_again`: asked for meanwhile, so it goes once more.
    limit_busy: bool,
    limit_again: bool,
}

impl Slots {
    /// Claims entry `n` for `ticket`: false when it is claimed already, is going to the trash, or a Clear waits.
    fn claim(&mut self, n: u64, ticket: &str) -> bool {
        if self.clearing || self.claimed.contains_key(&n) || self.trashing.contains(&n) {
            return false;
        }
        self.claimed.insert(n, ticket.to_owned());
        true
    }
}

struct Inner {
    data: DataDir,
    probe: Arc<CloneProbe>,
    /// Whether the data folder's disk records reads (OTAQ-5, [`super::usage`]).
    reads: Arc<ReadProbe>,
    board: Board,
    events: EventBus,
    slots: Mutex<HashMap<String, Slots>>,
    /// Woken on every release of a slot.
    changed: Notify,
    next_reader: AtomicU64,
    /// Keeps two trash names made in the same millisecond apart.
    next_trash: AtomicU64,
}

/// The warm builds of every project. Cheap to clone.
#[derive(Clone)]
pub struct WarmBuilds {
    inner: Arc<Inner>,
}

impl fmt::Debug for WarmBuilds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WarmBuilds")
            .field("dir", &self.inner.data.warm_dir())
            .finish_non_exhaustive()
    }
}

impl WarmBuilds {
    pub fn new(data: DataDir, probe: Arc<CloneProbe>, board: Board, events: EventBus) -> Self {
        Self::with_probes(data, probe, Arc::new(ReadProbe::new()), board, events)
    }

    /// [`new`](Self::new) with the read probe given too: the service's, or a test's
    /// [`forced`](ReadProbe::forced) one.
    pub fn with_probes(
        data: DataDir,
        probe: Arc<CloneProbe>,
        reads: Arc<ReadProbe>,
        board: Board,
        events: EventBus,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                data,
                probe,
                reads,
                board,
                events,
                slots: Mutex::new(HashMap::new()),
                changed: Notify::new(),
                next_reader: AtomicU64::new(1),
                next_trash: AtomicU64::new(1),
            }),
        }
    }

    /// Whether the data folder's disk can clone (probed once, at service start).
    pub fn support(&self) -> &CloneSupport {
        self.inner.probe.support(&self.inner.data)
    }

    /// Whether the data folder's disk records reads (probed once, at service start): where it doesn't, builds are
    /// handed on whole ([`super::usage`]). Blocking the first time.
    pub fn reads_recorded(&self) -> bool {
        self.inner.reads.recorded(&self.inner.data)
    }

    /// The usage ledger of the project's stock, `warm/<KEY>/<repo-name>.usage`, beside it
    /// ([`super::usage::Ledger`]).
    pub fn usage_path(&self, project: &Project) -> Result<PathBuf, DataDirError> {
        sibling(&self.inner.data, &stock_key(project), "usage")
    }

    /// How builds are handed over on the data folder's disk.
    pub fn mode(&self) -> HandoffMode {
        HandoffMode::of(self.support())
    }

    /// Warm builds on for the project's repo ([`Project::one_repo`]): that repo's switch is on ([`repo_settings`]),
    /// whatever the disk (M19-b). Off means no seeding, no keeping, and Done deletes as before. How a build is handed
    /// over is [`mode`](Self::mode).
    pub async fn enabled(&self, project: &Project) -> Result<bool, BoardError> {
        Ok(repo_settings(&self.inner.board, project).await?.warm_builds)
    }

    /// The project's stock folder, `warm/<KEY>/<repo-name>` (it may not exist). Its entries are numbered folders in
    /// it.
    pub fn path(&self, project: &Project) -> Result<PathBuf, DataDirError> {
        self.inner.data.warm_path(&stock_key(project))
    }

    /// The record of the project's newest entry, when it has one.
    pub async fn record(&self, project: &Project) -> Option<WarmRecord> {
        let folder = self.path(project).ok()?;
        newest_in(&folder)?.record
    }

    /// The entries of the project's stock, by number.
    pub async fn entries(&self, project: &Project) -> Vec<Entry> {
        self.all_entries(&stock_key(project)).await
    }

    /// Claims entry `n` of `warm/<KEY>/<repo>` for `ticket`, so no other ticket takes it. False when it is claimed
    /// already, or a Clear waits. [`unclaim`](Self::unclaim) releases it.
    pub fn claim(&self, repo: &str, n: u64, ticket: &str) -> bool {
        self.with(repo, |s| s.claim(n, ticket))
    }

    /// Releases the claim on entry `n` of `warm/<KEY>/<repo>`.
    pub fn unclaim(&self, repo: &str, n: u64) {
        self.release(repo, |s| {
            s.claimed.remove(&n);
        });
    }

    /// [`claim`](Self::claim) for `entry`, held until the [`Claim`] is dropped. `None` when it is claimed already,
    /// or is gone (a replace or a Clear moved it to the trash after `entry` was read).
    pub fn claim_entry(&self, repo: &str, entry: Entry, ticket: &str) -> Option<Claim> {
        if !self.claim(repo, entry.n, ticket) {
            return None;
        }
        let claim = Claim {
            repo: repo.to_owned(),
            n: entry.n,
            path: entry.path,
            record: entry.record,
            warm: self.clone(),
        };
        // Checked after claiming: from here on nothing moves it, so it is either still there or already gone.
        claim.path.is_dir().then_some(claim)
    }

    /// The project's entry under `claim` was taken (its build renamed into a worktree, M19-b): what is left of it
    /// (its record, its times, the env files left out) goes to the trash, then the claim is let go.
    pub(crate) fn taken(&self, claim: Claim, project: &Project) {
        let repo = claim.repo.clone();
        if let Err(e) = self.to_trash(&repo, &claim.path) {
            tracing::warn!(warm_build = %repo, entry = claim.n, error = %e, "can't move what is left of a taken build to the trash");
        }
        self.changed_folder(&repo);
        drop(claim);
        self.measure_later(&repo);
        self.publish(&repo, Some(project));
    }

    /// The next entry number of `warm/<KEY>/<repo>`: higher than every one on disk and every one handed out before.
    pub fn next_entry(&self, repo: &str) -> u64 {
        let on_disk = entries_blocking(&self.inner.data, repo)
            .last()
            .map_or(0, |e| e.n + 1);
        self.with(repo, |s| {
            let n = s.next.unwrap_or(0).max(on_disk);
            s.next = Some(n + 1);
            n
        })
    }

    /// Renames `folder` (an entry, or a whole stock) into `warm/<KEY>/<repo>.trash/` and empties the trash in the
    /// background.
    pub fn to_trash(&self, repo: &str, folder: &Path) -> Result<(), WarmError> {
        self.trash_as(repo, folder, "")
    }

    fn trash_as(&self, repo: &str, folder: &Path, label: &str) -> Result<(), WarmError> {
        let trash = self.inner.data.warm_trash_path(repo)?;
        DataDir::ensure_dir(&trash).map_err(io_at(&trash))?;
        let seq = self.inner.next_trash.fetch_add(1, Ordering::Relaxed);
        let to = trash.join(format!("{}-{seq}{label}", now_ms()));
        std::fs::rename(folder, &to).map_err(io_at(folder))?;
        self.empty_trash_later(repo);
        Ok(())
    }

    /// Empties `warm/<KEY>/<repo>.trash/` off the async threads: one pass at a time per stock; something trashed during
    /// a pass makes it go once more. Outside a runtime it empties it here.
    pub fn empty_trash_later(&self, repo: &str) {
        let Ok(trash) = self.inner.data.warm_trash_path(repo) else {
            return;
        };
        let start = self.with(repo, |s| {
            if s.trash_busy {
                s.trash_again = true;
                false
            } else {
                s.trash_busy = true;
                true
            }
        });
        if !start {
            return;
        }
        let (store, repo) = (self.clone(), repo.to_owned());
        let pass = move || {
            loop {
                for child in std::fs::read_dir(&trash).into_iter().flatten().flatten() {
                    remove_tree(&child.path());
                }
                let again = store.with(&repo, |s| {
                    let again = std::mem::take(&mut s.trash_again);
                    s.trash_busy = again;
                    again
                });
                if !again {
                    break;
                }
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn_blocking(pass);
            }
            Err(_) => pass(),
        }
    }

    /// Who is copying from (or has claimed an entry of) the stock in `warm/<KEY>/<repo>`, and whether a Clear waits.
    pub fn status(&self, repo: &str) -> WarmStatus {
        self.with(repo, |s| {
            let mut claimed: Vec<(&u64, &String)> = s.claimed.iter().collect();
            claimed.sort();
            WarmStatus {
                copying: s
                    .readers
                    .iter()
                    .map(|(_, t)| t)
                    .chain(claimed.into_iter().map(|(_, t)| t))
                    .cloned()
                    .collect(),
                clearing: s.clearing,
            }
        })
    }

    /// A reader slot on the project's newest entry, named by the ticket being seeded (T-0298), held while it clones.
    /// Waits while a replace or Clear holds or waits for the writer slot. `None` when, by then, the project has no
    /// warm build; the slot is released then.
    pub async fn read(&self, project: &Project, ticket: &str) -> Option<ReadSlot> {
        let repo = stock_key(project);
        let parent = self.inner.data.warm_path(&repo).ok()?;
        let id = self.inner.next_reader.fetch_add(1, Ordering::Relaxed);
        self.wait_until(&repo, |s| {
            let free = !s.writer && s.writers_waiting == 0;
            if free {
                s.readers.push((id, ticket.to_owned()));
            }
            free
        })
        .await;
        let mut slot = ReadSlot {
            store: self.clone(),
            repo,
            id,
            entry: 0,
            path: parent.clone(),
            record: None,
        };
        let newest = newest_in(&parent)?;
        (slot.entry, slot.path, slot.record) = (newest.n, newest.path, newest.record);
        Some(slot)
    }

    /// The project's `<KEY>/<repo-name>.incoming/` folder for a keep (T-0297), held until [`replace`](Self::replace)
    /// takes it or it is dropped (then deleted in the background). Waits for another keep of the same warm build. The
    /// folder is empty: anything a crash left there is removed first.
    pub async fn incoming(&self, project: &Project) -> Result<Incoming, WarmError> {
        let repo = stock_key(project);
        let path = sibling(&self.inner.data, &repo, "incoming")?;
        let lock = self.with(&repo, |s| s.incoming.clone());
        let guard = lock.lock_owned().await;
        let ready = {
            let path = path.clone();
            tokio::task::spawn_blocking(move || {
                remove_tree(&path);
                DataDir::ensure_dir(&path)
            })
            .await
            .expect("the incoming folder is made")
        };
        ready.map_err(io_at(&path))?;
        Ok(Incoming {
            path,
            guard: Some(guard),
        })
    }

    /// Makes the files in `incoming` the project's warm build, **forward only**: when a warm build exists and its
    /// base isn't an ancestor of (or equal to) `record.base`, the new one is dropped, since an older build never
    /// replaces a newer one. Also dropped when warm builds were turned off meanwhile. Waits for the copies running from
    /// the old one. A kept build is renamed in as the next entry, and the entries before it that no ticket has claimed
    /// go to the trash; a dropped one is deleted in the background.
    pub async fn replace(
        &self,
        project: &Project,
        mut incoming: Incoming,
        record: WarmRecord,
    ) -> Result<Added, WarmError> {
        let repo = stock_key(project);
        let parent = self.inner.data.warm_path(&repo)?;
        let record = WarmRecord {
            project: project.id.clone(),
            ..record
        };
        record
            .write(&incoming.path)
            .map_err(io_at(&incoming.path))?;
        let writer = self.write(&repo, false).await;
        let before = entries_in(&parent);
        let keep =
            self.enabled(project).await? && self.is_newer(project, before.last(), &record).await?;
        if !keep {
            drop(writer);
            tracing::info!(project = %project.key, from = %record.from, "an older warm build isn't kept");
            return Ok(Added::Dropped);
        }
        let n = self.next_entry(&repo);
        let folder = self.inner.data.warm_entry_path(&repo, n)?;
        make_stock(&parent).map_err(io_at(&parent))?;
        // Should this fail, the old entries are still in place.
        std::fs::rename(&incoming.path, &folder).map_err(io_at(&folder))?;
        // Taken: nothing is left to delete.
        incoming.guard.take();
        // The unclaimed ones are marked in the same lock as the check, so no claim slips in before the rename.
        let unclaimed: Vec<Entry> = self.with(&repo, |s| {
            before
                .into_iter()
                .filter(|old| !s.claimed.contains_key(&old.n))
                .inspect(|old| {
                    s.trashing.insert(old.n);
                })
                .collect()
        });
        for old in &unclaimed {
            if let Err(e) = self.to_trash(&repo, &old.path) {
                tracing::warn!(project = %project.key, entry = old.n, error = %e, "can't move an older warm build to the trash");
            }
        }
        self.with(&repo, |s| {
            for old in &unclaimed {
                s.trashing.remove(&old.n);
            }
        });
        self.changed_folder(&repo);
        drop(writer);
        self.measure_later(&repo);
        tracing::info!(project = %project.key, from = %record.from, entry = n, "warm build kept");
        self.publish(&repo, Some(project));
        Ok(Added::Kept { entry: n })
    }

    /// Renames the files in `incoming` in as the next entry of the project's stock, whatever is there already (where
    /// builds are renamed, the stock holds several; [`Stock::add`](crate::ticket_env::stock::Stock::add) applies the
    /// limit after). Returns the entry's number.
    pub(crate) async fn add_entry(
        &self,
        project: &Project,
        mut incoming: Incoming,
        record: WarmRecord,
    ) -> Result<u64, WarmError> {
        let repo = stock_key(project);
        let parent = self.inner.data.warm_path(&repo)?;
        let record = WarmRecord {
            project: project.id.clone(),
            ..record
        };
        record
            .write(&incoming.path)
            .map_err(io_at(&incoming.path))?;
        let writer = self.write(&repo, false).await;
        let n = self.next_entry(&repo);
        let folder = self.inner.data.warm_entry_path(&repo, n)?;
        make_stock(&parent).map_err(io_at(&parent))?;
        std::fs::rename(&incoming.path, &folder).map_err(io_at(&folder))?;
        // Taken: nothing is left to delete.
        incoming.guard.take();
        self.changed_folder(&repo);
        drop(writer);
        self.measure_later(&repo);
        tracing::info!(project = %project.key, from = %record.from, entry = n, "build added to the stock");
        self.publish(&repo, Some(project));
        Ok(n)
    }

    /// Every entry of `warm/<KEY>/<repo>`, whichever project it was kept for, by number.
    pub(crate) async fn all_entries(&self, repo: &str) -> Vec<Entry> {
        let (data, repo) = (self.inner.data.clone(), repo.to_owned());
        tokio::task::spawn_blocking(move || entries_blocking(&data, &repo))
            .await
            .unwrap_or_default()
    }

    /// Moves to the trash the entries of `warm/<KEY>/<repo>` that `pick` chooses among the ones no ticket has claimed
    /// (and none is moving to the trash), under the writer slot. `pick` runs under the slots' lock, so no claim slips
    /// in between choosing and moving. Returns the entries moved; one that can't move is logged and left.
    pub(crate) async fn evict(
        &self,
        repo: &str,
        pick: impl FnOnce(&[Entry]) -> Vec<u64>,
    ) -> Result<Vec<u64>, WarmError> {
        let writer = self.write(repo, false).await;
        let entries = entries_blocking(&self.inner.data, repo);
        let picked: Vec<Entry> = self.with(repo, |s| {
            let free: Vec<Entry> = entries
                .into_iter()
                .filter(|e| !s.claimed.contains_key(&e.n) && !s.trashing.contains(&e.n))
                .collect();
            let chosen = pick(&free);
            free.into_iter()
                .filter(|e| chosen.contains(&e.n))
                .inspect(|e| {
                    s.trashing.insert(e.n);
                })
                .collect()
        });
        let mut evicted = Vec::with_capacity(picked.len());
        for entry in &picked {
            match self.to_trash(repo, &entry.path) {
                Ok(()) => evicted.push(entry.n),
                Err(e) => {
                    tracing::warn!(warm_build = %repo, entry = entry.n, error = %e, "can't move a build over the stock limit to the trash");
                }
            }
        }
        self.with(repo, |s| {
            for entry in &picked {
                s.trashing.remove(&entry.n);
            }
        });
        if !evicted.is_empty() {
            self.changed_folder(repo);
            tracing::info!(warm_build = %repo, entries = ?evicted, "builds over the stock limit moved to the trash");
        }
        drop(writer);
        if !evicted.is_empty() {
            self.measure_later(repo);
            self.publish(repo, None);
        }
        Ok(evicted)
    }

    /// Starts a pass applying the stock limit of `warm/<KEY>/<repo>`: false when one runs already (it then goes once
    /// more).
    pub(crate) fn begin_limit_pass(&self, repo: &str) -> bool {
        self.with(repo, |s| {
            if s.limit_busy {
                s.limit_again = true;
                false
            } else {
                s.limit_busy = true;
                true
            }
        })
    }

    /// Ends a pass [`begin_limit_pass`](Self::begin_limit_pass) started: true when it was asked for meanwhile, so
    /// the caller runs once more (still holding the pass).
    pub(crate) fn end_limit_pass(&self, repo: &str) -> bool {
        self.with(repo, |s| {
            let again = std::mem::take(&mut s.limit_again);
            s.limit_busy = again;
            again
        })
    }

    /// Lets go of a pass [`begin_limit_pass`](Self::begin_limit_pass) started that can't end itself (its caller was
    /// cancelled): no pass runs then, and the next one asked for starts.
    pub(crate) fn abort_limit_pass(&self, repo: &str) {
        self.with(repo, |s| {
            s.limit_busy = false;
            s.limit_again = false;
        });
    }

    /// Clears the project's stock (WRM-06): waits for the copies running from it and the claims on it, renames it
    /// into the trash and empties that in the background. Returns once it is cleared. The switch stays as it is.
    pub async fn clear(&self, project: &Project) -> Result<ClearOutcome, WarmError> {
        self.clear_repo(&stock_key(project), Some(project), None)
            .await
    }

    /// [`clear`](Self::clear) for a request: answers at once, either done or "waiting for SHOP-21's copy" (the Clear
    /// then goes on in the background and publishes [`Event::WarmBuildChanged`] when done), so the app's other
    /// requests on the same connection don't wait behind it. `repo` is the stock ([`stock_key`]; `project`'s, when
    /// given, which only names it in the event).
    pub async fn start_clear(&self, project: Option<&Project>, repo: &str) -> ClearOutcome {
        let (tx, rx) = oneshot::channel();
        let store = self.clone();
        let (project, repo) = (project.cloned(), repo.to_owned());
        tokio::spawn(async move {
            let what = project
                .as_ref()
                .map(|p| p.key.clone())
                .unwrap_or(repo.clone());
            if let Err(e) = store.clear_repo(&repo, project.as_ref(), Some(tx)).await {
                tracing::warn!(warm_build = %what, error = %e, "can't clear the warm build");
            }
        });
        rx.await.unwrap_or(ClearOutcome::Nothing)
    }

    async fn clear_repo(
        &self,
        repo: &str,
        project: Option<&Project>,
        mut progress: Option<oneshot::Sender<ClearOutcome>>,
    ) -> Result<ClearOutcome, WarmError> {
        let mut answer = |outcome: &ClearOutcome| {
            if let Some(tx) = progress.take() {
                let _ = tx.send(outcome.clone());
            }
        };
        let folder = self.inner.data.warm_path(repo)?;
        // A second Clear while one waits joins it.
        let already = self.with(repo, |s| std::mem::replace(&mut s.clearing, true));
        if !folder.is_dir() || already {
            if !already {
                self.with(repo, |s| s.clearing = false);
            }
            let outcome = if already {
                ClearOutcome::Waiting {
                    copying: self.status(repo).copying,
                }
            } else {
                ClearOutcome::Nothing
            };
            answer(&outcome);
            return Ok(outcome);
        }
        let copying = self.status(repo).copying;
        if !copying.is_empty() {
            answer(&ClearOutcome::Waiting { copying });
            self.publish(repo, project);
        }
        let writer = self.write(repo, true).await;
        let result = if folder.is_dir() {
            self.trash_as(repo, &folder, "-all")
        } else {
            Ok(())
        };
        self.with(repo, |s| s.clearing = false);
        if let Err(e) = result {
            drop(writer);
            self.publish(repo, project);
            return Err(e);
        }
        self.changed_folder(repo);
        drop(writer);
        tracing::info!(warm_build = %repo, "warm build cleared");
        self.publish(repo, project);
        answer(&ClearOutcome::Cleared);
        Ok(ClearOutcome::Cleared)
    }

    /// Every stock in `warm/<KEY>/` (WRM-07), by [`stock_key`], with its entries. The store's temporary folders, and
    /// a folder without entries, aren't listed; an entry without a record lists with its size only.
    pub async fn list(&self) -> Result<WarmList, BoardError> {
        let data = self.inner.data.clone();
        let stocks = tokio::task::spawn_blocking(move || {
            stock_keys_blocking(&data)
                .into_iter()
                .filter_map(|stock| {
                    let path = data.warm_path(&stock).ok()?;
                    let entries = entries_in(&path);
                    (!entries.is_empty()).then_some((stock, path, entries))
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let projects = self.projects().await.unwrap_or_default();
        let mut builds = Vec::with_capacity(stocks.len());
        for (repo, path, entries) in stocks {
            let newest = entries.last().and_then(|e| e.record.clone());
            let project = owner_of(&projects, &repo).map(|p| p.key);
            let sizes = self.sizes(&repo, &entries).await;
            let claimed = self.with(&repo, |s| s.claimed.clone());
            let limit = stock::limit_of(&self.inner.board, self.mode(), &repo)
                .await
                .ok();
            let entries: Vec<WarmEntryInfo> = entries
                .into_iter()
                .zip(sizes)
                .map(|(e, size_bytes)| WarmEntryInfo {
                    entry: e.n,
                    path: e.path.display().to_string(),
                    size_bytes,
                    built_at: e.record.as_ref().map(|r| short_sha(&r.built_at)),
                    from: e.record.as_ref().map(|r| r.from.clone()),
                    kept_at: e.record.as_ref().map(|r| r.kept_at),
                    taken_by: claimed.get(&e.n).cloned(),
                })
                .collect();
            builds.push(WarmBuildInfo {
                size_bytes: entries.iter().map(|e| e.size_bytes).sum(),
                built_at: newest.as_ref().map(|r| short_sha(&r.built_at)),
                from: newest.as_ref().map(|r| r.from.clone()),
                kept_at: newest.as_ref().map(|r| r.kept_at),
                status: self.status(&repo),
                path: path.display().to_string(),
                project,
                repo,
                entries,
                limit,
            });
        }
        Ok(WarmList {
            support: self.support().clone(),
            mode: self.mode(),
            builds,
        })
    }

    async fn projects(&self) -> Option<Vec<Project>> {
        let mut projects = self.inner.board.projects().await.ok()?;
        projects.sort_by(|a, b| a.key.cmp(&b.key));
        Some(projects)
    }

    /// Whether `record` may replace `current`, the stock's newest entry: there is none, or it has a base that is an
    /// ancestor of (or equal to) the new base. A base git can't resolve (history rewritten) can't be compared, so the
    /// new build wins.
    async fn is_newer(
        &self,
        project: &Project,
        current: Option<&Entry>,
        record: &WarmRecord,
    ) -> Result<bool, WarmError> {
        let Some(current) = current else {
            return Ok(true);
        };
        let Some(old) = current.record.as_ref() else {
            return Ok(true);
        };
        let git = self.inner.board.project_git(&project.key).await?;
        let (code, _) = git
            .run_with_code(
                Path::new(&project.one_repo().path),
                &["merge-base", "--is-ancestor", &old.base, &record.base],
            )
            .await
            .map_err(BoardError::Git)?;
        Ok(code != 1)
    }

    /// The apparent size of each of `entries` of `warm/<KEY>/<repo>`, measured off the async threads in one pass and
    /// cached until the stock changes.
    async fn sizes(&self, repo: &str, entries: &[Entry]) -> Vec<u64> {
        let wanted: Vec<u64> = entries.iter().map(|e| e.n).collect();
        let (generation, cached) = self.with(repo, |s| (s.generation, s.size.clone()));
        if let Some((at, sizes)) = cached
            && at == generation
            && sizes.iter().map(|(n, _)| *n).eq(wanted.iter().copied())
        {
            return sizes.into_iter().map(|(_, size)| size).collect();
        }
        let measured: Vec<(u64, u64)> = {
            let paths: Vec<(u64, PathBuf)> =
                entries.iter().map(|e| (e.n, e.path.clone())).collect();
            tokio::task::spawn_blocking(move || {
                paths
                    .into_iter()
                    .map(|(n, path)| (n, apparent_size(&path)))
                    .collect()
            })
            .await
            .unwrap_or_else(|_| wanted.iter().map(|n| (*n, 0)).collect())
        };
        self.with(repo, |s| {
            if s.generation == generation {
                s.size = Some((generation, measured.clone()));
            }
        });
        measured.into_iter().map(|(_, size)| size).collect()
    }

    /// Measures a changed stock in the background, so the next `warm.list` finds it cached.
    fn measure_later(&self, repo: &str) {
        let (store, repo) = (self.clone(), repo.to_owned());
        tokio::spawn(async move {
            let entries = {
                let (data, repo) = (store.inner.data.clone(), repo.clone());
                tokio::task::spawn_blocking(move || entries_blocking(&data, &repo))
                    .await
                    .unwrap_or_default()
            };
            store.sizes(&repo, &entries).await;
        });
    }

    fn changed_folder(&self, repo: &str) {
        self.with(repo, |s| {
            s.generation += 1;
            s.size = None;
        });
    }

    fn publish(&self, repo: &str, project: Option<&Project>) {
        self.inner.events.publish(Event::WarmBuildChanged {
            repo: repo.to_owned(),
            project: project.map(|p| p.key.clone()),
        });
    }

    /// Takes the writer slot, waiting for every reader (and, with `claims`, every claim). While it waits, new
    /// readers wait too.
    async fn write(&self, repo: &str, claims: bool) -> WriteSlot {
        let _waiting = WaitingWriter::new(self, repo);
        self.wait_until(repo, |s| {
            let free = !s.writer && s.readers.is_empty() && (!claims || s.claimed.is_empty());
            if free {
                s.writer = true;
            }
            free
        })
        .await;
        WriteSlot {
            store: self.clone(),
            repo: repo.to_owned(),
        }
    }

    /// Waits until `take` (run under the lock) succeeds.
    async fn wait_until(&self, repo: &str, mut take: impl FnMut(&mut Slots) -> bool) {
        loop {
            let notified = self.inner.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.with(repo, &mut take) {
                return;
            }
            notified.await;
        }
    }

    fn with<T>(&self, repo: &str, f: impl FnOnce(&mut Slots) -> T) -> T {
        let mut slots = self.inner.slots.lock().expect("warm build slots");
        f(slots.entry(repo.to_owned()).or_default())
    }

    fn release(&self, repo: &str, f: impl FnOnce(&mut Slots)) {
        self.with(repo, f);
        self.inner.changed.notify_waiters();
    }
}

/// The project whose stock `stock` (`"<KEY>/<repo name>"`, [`stock_key`]) is, as seen from that repo
/// ([`Project::for_repo`]): the project with that key, when it has a repo of that name. `None` for a stock no project
/// owns (its project or repo was removed).
pub(crate) fn owner_of(projects: &[Project], stock: &str) -> Option<Project> {
    let (key, name) = stock.split_once('/')?;
    let project = projects.iter().find(|p| p.key == key)?;
    let repo = project.repos.iter().find(|r| r.name == name)?;
    project.for_repo(&repo.id)
}

/// Every stock folder in `warm/`, as [`stock_key`]s, sorted: the folders in each project's folder `warm/<KEY>/` that
/// aren't the store's temporary ones. Blocking.
pub(crate) fn stock_keys_blocking(data: &DataDir) -> Vec<String> {
    let warm = data.warm_dir();
    let mut stocks = Vec::new();
    for key in sorted_names(&warm) {
        let folder = warm.join(&key);
        if !is_project_folder(&folder, &key) {
            continue;
        }
        for name in sorted_names(&folder) {
            if !is_temporary(&name) && folder.join(&name).is_dir() {
                stocks.push(format!("{key}/{name}"));
            }
        }
    }
    stocks
}

/// A claim on one stock entry ([`WarmBuilds::claim_entry`]), so no other ticket takes it. Released when dropped.
pub struct Claim {
    repo: String,
    n: u64,
    path: PathBuf,
    record: Option<WarmRecord>,
    warm: WarmBuilds,
}

impl Claim {
    /// The entry's number.
    pub fn entry(&self) -> u64 {
        self.n
    }

    /// The entry's folder.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Its record; `None` for an entry without one.
    pub fn record(&self) -> Option<&WarmRecord> {
        self.record.as_ref()
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.warm.unclaim(&self.repo, self.n);
    }
}

impl fmt::Debug for Claim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Claim")
            .field("entry", &self.n)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// A reader slot on a stock entry (T-0298 clones from [`path`](Self::path) while holding it). Released when dropped.
pub struct ReadSlot {
    store: WarmBuilds,
    repo: String,
    id: u64,
    entry: u64,
    path: PathBuf,
    record: Option<WarmRecord>,
}

impl ReadSlot {
    /// The entry's folder.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The entry's number.
    pub fn entry(&self) -> u64 {
        self.entry
    }

    /// Its record; `None` for a folder without one (no seed commit, so no timestamp trick).
    pub fn record(&self) -> Option<&WarmRecord> {
        self.record.as_ref()
    }
}

impl Drop for ReadSlot {
    fn drop(&mut self) {
        let id = self.id;
        self.store
            .release(&self.repo, |s| s.readers.retain(|(r, _)| *r != id));
    }
}

impl fmt::Debug for ReadSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadSlot")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

struct WriteSlot {
    store: WarmBuilds,
    repo: String,
}

impl Drop for WriteSlot {
    fn drop(&mut self) {
        self.store.release(&self.repo, |s| s.writer = false);
    }
}

/// Counts a writer waiting for its slot (so new readers wait), also when the wait is given up.
struct WaitingWriter {
    store: WarmBuilds,
    repo: String,
}

impl WaitingWriter {
    fn new(store: &WarmBuilds, repo: &str) -> Self {
        store.with(repo, |s| s.writers_waiting += 1);
        Self {
            store: store.clone(),
            repo: repo.to_owned(),
        }
    }
}

impl Drop for WaitingWriter {
    fn drop(&mut self) {
        self.store.release(&self.repo, |s| s.writers_waiting -= 1);
    }
}

/// `<repo-name>.incoming/`, filled by a keep (T-0297 moves the gitignored files into [`path`](Self::path)) and handed
/// to [`WarmBuilds::replace`]. Dropped without that, it is deleted in the background.
pub struct Incoming {
    path: PathBuf,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Incoming {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        if let Some(guard) = self.guard.take() {
            delete_in_background(self.path.clone(), guard);
        }
    }
}

impl fmt::Debug for Incoming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Incoming")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Deletes `path` off the async threads, holding `guard` until it is gone.
fn delete_in_background(path: PathBuf, guard: OwnedMutexGuard<()>) {
    let delete = move || {
        remove_tree(&path);
        drop(guard);
    };
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => {
            runtime.spawn_blocking(delete);
        }
        Err(_) => delete(),
    }
}

fn short_sha(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// The sum of the sizes of everything in `folder` (symlinks not followed).
fn apparent_size(folder: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![folder.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.path().symlink_metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_round_trips_and_keeps_clear_of_project_files() {
        let tmp = tempfile::tempdir().unwrap();
        let record = WarmRecord {
            built_at: "3e1f9a2c0d".into(),
            base: "9c41e7b".into(),
            from: "SHOP-21".into(),
            kept_at: 1_760_000_000_000,
            project: "p1".into(),
        };
        assert_eq!(WarmRecord::read(tmp.path()), None);
        record.write(tmp.path()).unwrap();
        assert_eq!(WarmRecord::read(tmp.path()), Some(record));
        let name = record_file_name();
        assert!(name.starts_with('.') && name.ends_with("-warm.json"));
        assert!(name.contains(naming::COMMAND_NAME));
        // An unreadable record is no record.
        std::fs::write(tmp.path().join(&name), "{").unwrap();
        assert_eq!(WarmRecord::read(tmp.path()), None);
    }

    #[test]
    fn the_times_round_trip_to_the_nanosecond() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("wt");
        std::fs::create_dir_all(root.join("src dir")).unwrap();
        std::fs::write(root.join("src dir/a b.txt"), "a").unwrap();
        std::fs::write(root.join("c.txt"), "c").unwrap();
        let files = ["src dir/a b.txt", "c.txt", "gone.txt"].map(String::from);
        let times = TrackedTimes::measure(&root, &files);
        assert_eq!(times.len(), 2, "a file that isn't there is left out");
        assert_eq!(TrackedTimes::read(tmp.path()), None);
        times.write(tmp.path()).unwrap();
        let read = TrackedTimes::read(tmp.path()).unwrap();
        assert_eq!(read, times);
        let a = std::fs::metadata(root.join("src dir/a b.txt"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(read.get("src dir/a b.txt"), Some(a));
        let name = times_file_name();
        assert!(name.starts_with('.') && name.contains(naming::COMMAND_NAME));
        // Another format, or a broken entry, is no times file.
        std::fs::write(tmp.path().join(&name), "times 9\0").unwrap();
        assert_eq!(TrackedTimes::read(tmp.path()), None);
        std::fs::write(tmp.path().join(&name), "times 1\0x 1 a").unwrap();
        assert_eq!(TrackedTimes::read(tmp.path()), None);
    }

    #[test]
    fn temporary_folders_are_told_apart_from_warm_builds() {
        let data = DataDir::new("/data");
        assert_eq!(
            sibling(&data, "SHOP/shop-web", "incoming").unwrap(),
            Path::new("/data/warm/SHOP/shop-web.incoming")
        );
        assert!(sibling(&data, "../x", "old").is_err());
        for temporary in [
            "shop-web.incoming",
            "shop-web.old",
            "shop-web.trash",
            "shop-web.mig",
            "shop-web.usage",
            "shop-web.usage.tmp",
            ".probe",
        ] {
            assert!(is_temporary(temporary), "{temporary}");
        }
        for build in ["shop-web", "shop.web", "old-app", "trash"] {
            assert!(!is_temporary(build), "{build}");
        }
    }

    #[test]
    fn entries_are_numbered_folders_and_the_marker_names_the_stock() {
        for (name, n) in [
            ("0", Some(0)),
            ("12", Some(12)),
            ("012", None),
            ("+1", None),
            ("x", None),
        ] {
            assert_eq!(entry_number(name), n, "{name}");
        }
        assert_eq!(entry_number(&stock_marker_name()), None);
        let marker = stock_marker_name();
        assert!(marker.starts_with('.') && marker.ends_with("-stock"));
        assert!(marker.contains(naming::COMMAND_NAME));

        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("shop-web");
        assert!(entries_in(&parent).is_empty());
        make_stock(&parent).unwrap();
        assert!(is_current_stock(&parent));
        assert_eq!(
            std::fs::read_to_string(parent.join(&marker)).unwrap(),
            STOCK_FORMAT
        );
        for dir in ["10", "2", "junk"] {
            std::fs::create_dir_all(parent.join(dir)).unwrap();
        }
        std::fs::write(parent.join("7"), "a file, not an entry").unwrap();
        let numbers: Vec<u64> = entries_in(&parent).iter().map(|e| e.n).collect();
        assert_eq!(numbers, [2, 10]);
        assert_eq!(newest_in(&parent).unwrap().n, 10);
    }

    /// The names in `dir`, sorted.
    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn interrupted_folders_are_removed_and_builds_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::new(tmp.path());
        assert_eq!(remove_interrupted(&data), Interrupted::default());
        let warm = data.warm_dir();
        let shop = warm.join("SHOP");
        make_stock(&shop.join("shop-web")).unwrap();
        for folder in [
            "SHOP/shop-web/0/deep",
            "SHOP/shop-web/1.part",
            "SHOP/shop-web.incoming/deep",
            "SHOP/shop-web.old",
            ".probe",
        ] {
            std::fs::create_dir_all(warm.join(folder)).unwrap();
        }
        let found = remove_interrupted(&data);
        assert_eq!((found.removed, found.thrown_away), (4, 0));
        assert!(found.trash.is_empty());
        assert_eq!(names_in(&warm), ["SHOP"]);
        assert_eq!(names_in(&shop), ["shop-web"]);
        assert!(
            data.warm_entry_path("SHOP/shop-web", 0)
                .unwrap()
                .join("deep")
                .is_dir()
        );
        // A second start leaves today's stock as it is.
        assert_eq!(remove_interrupted(&data), Interrupted::default());
    }

    #[test]
    fn old_warm_builds_are_thrown_away_once_and_the_ledger_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::new(tmp.path());
        let shop = data.warm_dir().join("SHOP");
        // A stock of the first format.
        let old = shop.join("old-app");
        std::fs::create_dir_all(old.join("0").join("out")).unwrap();
        std::fs::write(old.join(stock_marker_name()), "stock 1").unwrap();
        // A warm build from before the stock, and a migration an older start left.
        std::fs::create_dir_all(shop.join("legacy").join("out")).unwrap();
        std::fs::create_dir_all(shop.join("half.mig").join("out")).unwrap();
        // Today's stock, its ledger and a half-written ledger.
        make_stock(&shop.join("shop-web")).unwrap();
        std::fs::create_dir_all(shop.join("shop-web").join("3").join("out")).unwrap();
        std::fs::write(shop.join("shop-web.usage"), "usage 1\0").unwrap();
        std::fs::write(shop.join("shop-web.usage.tmp"), "usage 1\0half").unwrap();

        let found = remove_interrupted(&data);
        assert_eq!((found.removed, found.thrown_away), (1, 3));
        assert_eq!(found.trash, ["SHOP/half", "SHOP/legacy", "SHOP/old-app"]);
        assert_eq!(
            names_in(&shop),
            [
                "half.trash",
                "legacy.trash",
                "old-app.trash",
                "shop-web",
                "shop-web.usage"
            ]
        );
        for (repo, inside) in [("half", "out"), ("legacy", "out"), ("old-app", "0/out")] {
            let [thrown] =
                <[String; 1]>::try_from(names_in(&shop.join(format!("{repo}.trash")))).unwrap();
            assert!(
                shop.join(format!("{repo}.trash"))
                    .join(thrown)
                    .join(inside)
                    .is_dir(),
                "{repo}"
            );
        }
        assert!(
            data.warm_entry_path("SHOP/shop-web", 3)
                .unwrap()
                .join("out")
                .is_dir()
        );
        assert_eq!(
            std::fs::read(shop.join("shop-web.usage")).unwrap(),
            b"usage 1\0"
        );

        // Once: the next start only finds the trash to empty.
        let again = remove_interrupted(&data);
        assert_eq!((again.removed, again.thrown_away), (0, 0));
        assert_eq!(again.trash, ["SHOP/half", "SHOP/legacy", "SHOP/old-app"]);
    }

    #[test]
    fn what_is_left_of_the_layout_before_projects_folders_is_thrown_away() {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::new(tmp.path());
        let warm = data.warm_dir();
        // A stock of today's format no project claimed, its ledger, a build from before the stock, an emptied
        // trash and one still full.
        make_stock(&warm.join("shop-web")).unwrap();
        std::fs::create_dir_all(warm.join("shop-web").join("0").join("out")).unwrap();
        std::fs::write(warm.join("shop-web.usage"), "usage 1\0").unwrap();
        std::fs::create_dir_all(warm.join("legacy").join("out")).unwrap();
        std::fs::create_dir_all(warm.join("gone.trash")).unwrap();
        std::fs::create_dir_all(warm.join("full.trash").join("1-1")).unwrap();
        // A stock of a repo folder named like a key: the marker says it is a stock, not a project's folder.
        make_stock(&warm.join("APP")).unwrap();

        let found = remove_interrupted(&data);
        assert_eq!((found.removed, found.thrown_away), (1, 3));
        assert_eq!(found.trash, ["APP", "full", "legacy", "shop-web"]);
        assert_eq!(
            names_in(&warm),
            ["APP.trash", "full.trash", "legacy.trash", "shop-web.trash"]
        );
    }

    fn project(id: &str, key: &str, paths: &[&str]) -> Project {
        Project {
            id: id.into(),
            key: key.into(),
            name: key.to_lowercase(),
            next_ticket_number: 1,
            settings_json: "{}".into(),
            created_at: 0,
            paused_since: None,
            paused_by: None,
            repos: paths
                .iter()
                .enumerate()
                .map(|(n, path)| crate::repos::Repo {
                    id: format!("{id}-repo{n}"),
                    ..crate::repos::Repo::unsaved(id, (*path).to_owned(), "main")
                })
                .collect(),
        }
    }

    /// A stock of today's format in the layout before tuq 138, `warm/<name>/0`, its entry kept for `project`.
    fn old_stock(data: &DataDir, name: &str, project: Option<&str>) -> PathBuf {
        let stock = data.warm_dir().join(name);
        make_stock(&stock).unwrap();
        std::fs::create_dir_all(stock.join("0").join("out")).unwrap();
        if let Some(project) = project {
            WarmRecord {
                built_at: "3e1f9a2".into(),
                base: "3e1f9a2".into(),
                from: "X-1".into(),
                kept_at: 1,
                project: project.into(),
            }
            .write(&stock.join("0"))
            .unwrap();
        }
        stock
    }

    #[test]
    fn stocks_are_keyed_by_project_and_repo() {
        let shop = project("p1", "SHOP", &["/a/shop-web", "/a/api"]);
        // Another project on the same repo, and one whose repo's folder shares the name.
        let pay = project("p2", "PAY", &["/a/shop-web"]);
        let bill = project("p3", "BILL", &["/b/shop-web"]);
        assert_eq!(stock_key(&shop), "SHOP/shop-web");
        assert_eq!(stock_key(&pay), "PAY/shop-web");
        assert_eq!(stock_key(&bill), "BILL/shop-web");
        let api = shop.for_repo(&shop.repos[1].id).unwrap();
        assert_eq!(stock_key(&api), "SHOP/api");
        let data = DataDir::new("/data");
        assert_eq!(
            data.warm_path(&stock_key(&api)).unwrap(),
            Path::new("/data/warm/SHOP/api")
        );
        // Each stock's owner is the project with that key, seen from that repo.
        let projects = [shop.clone(), pay, bill];
        assert_eq!(
            owner_of(&projects, "SHOP/api").unwrap().one_repo().name,
            "api"
        );
        assert_eq!(owner_of(&projects, "PAY/shop-web").unwrap().key, "PAY");
        assert_eq!(owner_of(&projects, "BILL/api"), None);
        assert_eq!(owner_of(&projects, "GONE/shop-web"), None);
        assert_eq!(owner_of(&projects, "shop-web"), None);
    }

    #[test]
    fn old_stocks_move_to_the_project_whose_repo_they_are() {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::new(tmp.path());
        let warm = data.warm_dir();
        let shop = project("p1", "SHOP", &["/a/shop-web"]);
        // Two projects with a repo folder named `app`: the record says whose it is.
        let pay = project("p2", "PAY", &["/a/app"]);
        let bill = project("p3", "BILL", &["/b/app"]);
        // A repo folder named like its project's key.
        let key_named = project("p4", "API", &["/c/API"]);
        let projects = [shop, pay, bill, key_named];
        old_stock(&data, "shop-web", None);
        std::fs::write(warm.join("shop-web.usage"), "usage 1\0").unwrap();
        old_stock(&data, "app", Some("p3"));
        old_stock(&data, "API", Some("p4"));
        // No record and two projects with that folder: nobody claims it. Nor anybody a folder no repo has.
        old_stock(&data, "web", None);
        let both = [
            project("p5", "WEBA", &["/a/web"]),
            project("p6", "WEBB", &["/b/web"]),
        ];
        old_stock(&data, "gone", Some("p9"));
        // A stock of an older format isn't carried over.
        let older = data.warm_dir().join("shop-old");
        std::fs::create_dir_all(older.join("0")).unwrap();
        std::fs::write(older.join(stock_marker_name()), "stock 1").unwrap();
        let all: Vec<Project> = projects.iter().chain(&both).cloned().collect();

        assert_eq!(carry_over(&data, &all), 3);
        for stock in ["SHOP/shop-web", "BILL/app", "API/API"] {
            assert!(
                data.warm_entry_path(stock, 0).unwrap().join("out").is_dir(),
                "{stock}"
            );
            assert!(is_current_stock(&data.warm_path(stock).unwrap()), "{stock}");
        }
        assert_eq!(
            std::fs::read(warm.join("SHOP").join("shop-web.usage")).unwrap(),
            b"usage 1\0"
        );
        assert!(!warm.join("PAY").exists());
        assert_eq!(names_in(&warm.join("API")), ["API"]);
        assert_eq!(
            names_in(&warm),
            ["API", "BILL", "SHOP", "gone", "shop-old", "web"]
        );
        // Once: nothing left to move; the start throws the rest away and keeps the moved stocks.
        assert_eq!(carry_over(&data, &all), 0);
        let found = remove_interrupted(&data);
        assert_eq!(found.thrown_away, 3);
        assert_eq!(found.trash, ["gone", "shop-old", "web"]);
        let stocks = stock_keys_blocking(&data);
        assert_eq!(stocks, ["API/API", "BILL/app", "SHOP/shop-web"]);
        for stock in &stocks {
            assert_eq!(
                entries_in(&data.warm_path(stock).unwrap()).len(),
                1,
                "{stock}"
            );
        }
    }

    #[test]
    fn an_old_stock_whose_place_is_taken_stays_where_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::new(tmp.path());
        let projects = [project("p1", "SHOP", &["/a/shop-web"])];
        old_stock(&data, "shop-web", Some("p1"));
        make_stock(&data.warm_path("SHOP/shop-web").unwrap()).unwrap();
        assert_eq!(carry_over(&data, &projects), 0);
        assert!(data.warm_entry_path("shop-web", 0).unwrap().is_dir());
        assert!(!data.warm_entry_path("SHOP/shop-web", 0).unwrap().exists());
    }

    #[test]
    fn sizes_add_up_the_files() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("a").join("b")).unwrap();
        std::fs::write(tmp.path().join("a").join("one"), "12").unwrap();
        std::fs::write(tmp.path().join("a").join("b").join("two"), "345").unwrap();
        assert_eq!(apparent_size(tmp.path()), 5);
        assert_eq!(short_sha("3e1f9a2c0d"), "3e1f9a2");
    }

    #[test]
    fn a_claimed_entry_is_not_claimed_twice_and_a_clear_refuses_claims() {
        let mut slots = Slots::default();
        assert!(slots.claim(0, "SHOP-21"));
        assert!(!slots.claim(0, "SHOP-22"), "one winner");
        assert!(slots.claim(1, "SHOP-22"));
        slots.claimed.remove(&0);
        assert!(slots.claim(0, "SHOP-23"));
        slots.clearing = true;
        assert!(!slots.claim(2, "SHOP-24"), "a Clear waits: no new claims");
        slots.clearing = false;
        slots.trashing.insert(3);
        assert!(
            !slots.claim(3, "SHOP-25"),
            "going to the trash: not claimed"
        );
    }
}
