//! The data folder, `~/.otaq/` on every platform (d0055): the database, `wt/<repo-name>/<KEY>` worktrees,
//! `warm/<KEY>/<repo-name>` warm builds (d0082, tuq 138), `reports/<repo-name>/<KEY>` comment reports (d0109), `logs/`
//! and the service socket. Nothing is ever written into the user's repositories (d0023), except a skill the user asks
//! the Project agent to write ([`crate::flow::write_skill`]).
//!
//! `OTAQ_HOME` points the whole folder somewhere else. Tests always set it to a temporary directory, so
//! they never read or write the real `~/.otaq/`.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::domain::TicketKey;
use crate::naming;

/// Where Otaq keeps its data. Only builds paths; folders are created with [`DataDir::ensure_dir`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// A data folder at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `OTAQ_HOME` if it is set and not empty, otherwise `~/.otaq`.
    pub fn from_env() -> Result<Self, DataDirError> {
        Self::resolve(std::env::var_os(Self::env_var()), std::env::home_dir())
    }

    fn resolve(
        override_dir: Option<OsString>,
        user_home: Option<PathBuf>,
    ) -> Result<Self, DataDirError> {
        if let Some(dir) = override_dir.filter(|v| !v.is_empty()) {
            return Ok(Self::new(dir));
        }
        let user_home = user_home.ok_or(DataDirError::NoHomeFolder)?;
        Ok(Self::new(user_home.join(naming::data_dir_name())))
    }

    /// The variable that overrides the data folder: `OTAQ_HOME`.
    pub fn env_var() -> String {
        naming::env_var("HOME")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether this is the default data folder of the user whose home is `user_home`: `~/.otaq`, where Otaq keeps
    /// its data without `OTAQ_HOME` (or with it naming that same folder). A second Otaq (a dev build with its own
    /// `OTAQ_HOME`) has another one, and leaves the tools' shared homes alone unless told
    /// ([`crate::agent_tools::ToolContext::own_data`]).
    pub fn is_default(&self, user_home: &Path) -> bool {
        let default = user_home.join(naming::data_dir_name());
        if self.root == default {
            return true;
        }
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        matches!((real(&self.root), real(&default)), (Some(a), Some(b)) if a == b)
    }

    /// The SQLite database file. The file name is an implementation choice (SDD §26).
    pub fn database_path(&self) -> PathBuf {
        self.root.join(format!("{}.db", naming::COMMAND_NAME))
    }

    /// The folder holding every worktree, grouped by repository.
    pub fn worktrees_dir(&self) -> PathBuf {
        self.root.join("wt")
    }

    /// A ticket's worktree: `wt/<repo-name>/<KEY>`, for example `wt/shop-web/SHOP-41`.
    pub fn worktree_path(&self, repo_name: &str, key: &str) -> Result<PathBuf, DataDirError> {
        let repo = path_component(repo_name)?;
        let key = path_component(key)?;
        Ok(self.worktrees_dir().join(repo).join(key))
    }

    /// The folder holding the rooms of tickets in projects with several repos (tuq 121): `rooms/`.
    pub fn rooms_dir(&self) -> PathBuf {
        self.root.join("rooms")
    }

    /// A several-repo ticket's room (tech spec several-repos, "A ticket gets a room"): `rooms/<PROJECT>/<KEY>`, for
    /// example `rooms/SHOP/SHOP-41`. A one-repo ticket's room is its worktree ([`Self::worktree_path`]).
    pub fn room_path(&self, project_key: &str, key: &str) -> Result<PathBuf, DataDirError> {
        let project = path_component(project_key)?;
        let key = path_component(key)?;
        Ok(self.rooms_dir().join(project).join(key))
    }

    /// The folder holding every project's warm build (WRM-02), next to `wt/` so they share a disk.
    pub fn warm_dir(&self) -> PathBuf {
        self.root.join("warm")
    }

    /// A stock of warm builds: `warm/<KEY>/<repo-name>` for the stock `"<KEY>/<repo-name>"`
    /// ([`crate::warm::store::stock_key`]), for example `warm/SHOP/shop-web`: one per project and repo (tuq 138). A
    /// bare `"<repo-name>"` is a stock of the layout before that, `warm/<repo-name>` (only its trash is still emptied).
    pub fn warm_path(&self, stock: &str) -> Result<PathBuf, DataDirError> {
        let invalid = || DataDirError::InvalidPathPart(stock.to_owned());
        let mut path = self.warm_dir();
        match stock.split_once('/') {
            Some((key, repo)) => {
                crate::domain::key::ProjectKey::new(key).map_err(|_| invalid())?;
                path.push(key);
                path.push(warm_component(repo).map_err(|_| invalid())?);
            }
            None => path.push(warm_component(stock)?),
        }
        Ok(path)
    }

    /// One entry of a stock (M19-a, d0085): `warm/<KEY>/<repo-name>/<n>`, for example `warm/SHOP/shop-web/0`.
    pub fn warm_entry_path(&self, stock: &str, n: u64) -> Result<PathBuf, DataDirError> {
        Ok(self.warm_path(stock)?.join(n.to_string()))
    }

    /// Where a stock's entries go to be deleted in the background: `warm/<KEY>/<repo-name>.trash`, next to the
    /// stock so a rename into it never crosses a disk.
    pub fn warm_trash_path(&self, stock: &str) -> Result<PathBuf, DataDirError> {
        Ok(warm_sibling(&self.warm_path(stock)?, "trash"))
    }

    /// A ticket's own resource folder (d0087): `res/<repo-name>/<KEY>`, for example `res/shop-web/SHOP-18`, set as
    /// `OTAQ_RESOURCE_DIR` where the project has ticket resources. Otaq-owned, like `wt/`.
    pub fn resource_path(&self, repo_name: &str, key: &TicketKey) -> Result<PathBuf, DataDirError> {
        let repo = path_component(repo_name)?;
        let key = key.to_string();
        let key = path_component(&key)?;
        Ok(self
            .root
            .join(naming::resource_dir_name())
            .join(repo)
            .join(key))
    }

    /// Where the app keeps a downloaded update until it's installed (UPD-04, d0140): `updates/<version>/`.
    pub fn updates_dir(&self) -> PathBuf {
        self.root.join("updates")
    }

    /// Where the app keeps the files added to a comment box that have no path of their own (a pasted screenshot,
    /// files pasted from Finder; tuq 003) until the comment is posted, which copies them into its own folder:
    /// `staged-attachments/<id>/<name>`. The app empties it when it starts.
    pub fn staged_attachments_dir(&self) -> PathBuf {
        self.root.join("staged-attachments")
    }

    /// The folder holding every comment's report (CMT-03, d0109), grouped by repository and ticket.
    pub fn reports_dir(&self) -> PathBuf {
        self.root.join("reports")
    }

    /// The folder of one ticket comment's attachments (CMT-03; tuq 001): `reports/<repo-name>/<KEY>/<comment id>`.
    /// Each attachment sits in its own numbered folder there, keeping its file's name
    /// (`reports/shop-web/SHOP-34/0f3a…/1/test-run-login.md`, RPT-02), so two files of the same name never meet.
    /// Otaq's own copy, never in the repository (d0023). Comments posted before migration 0076 keep their older paths
    /// (`…/<comment id>/<name>`, or `…/<comment id>.txt` for pasted text): the store keeps each file's path as written.
    pub fn comment_attachments_dir(
        &self,
        repo_name: &str,
        key: &TicketKey,
        comment_id: &str,
    ) -> Result<PathBuf, DataDirError> {
        let repo = path_component(repo_name)?;
        let key = key.to_string();
        let key = path_component(&key)?;
        let id = path_component(comment_id)?;
        Ok(self.reports_dir().join(repo).join(key).join(id))
    }

    /// Attachment `n` (1, 2, 3…) of one ticket comment, named `file_name`: `<comment folder>/<n>/<file_name>`
    /// ([`Self::comment_attachments_dir`]).
    pub fn attachment_path(
        &self,
        repo_name: &str,
        key: &TicketKey,
        comment_id: &str,
        n: u32,
        file_name: &str,
    ) -> Result<PathBuf, DataDirError> {
        Ok(self
            .comment_attachments_dir(repo_name, key, comment_id)?
            .join(n.to_string())
            .join(path_component(file_name)?))
    }

    /// Otaq's own scratch worktree for a repository (`scratch/<repo-name>`), where Local merges happen,
    /// never in the user's folder (d0038).
    pub fn scratch_path(&self, repo_name: &str) -> Result<PathBuf, DataDirError> {
        let repo = path_component(repo_name)?;
        Ok(self.root.join("scratch").join(repo))
    }

    /// The scratch room of a project with several repos (tuq 136, 137; tech spec several-repos, decision 7):
    /// `scratch/rooms/<PROJECT>`, holding a scratch worktree of every repo laid out as the ticket's room is. Kept out
    /// of `scratch/<repo-name>`, so it never meets a one-repo scratch worktree (a repo folder `shop` beside the key
    /// `SHOP` on a disk that ignores case).
    pub fn scratch_room_path(&self, project_key: &str) -> Result<PathBuf, DataDirError> {
        let project = path_component(project_key)?;
        Ok(self.root.join("scratch").join("rooms").join(project))
    }

    /// The folders an older Otaq kept skills in: `skills/` (its copies of imported skills) and `skill-writes/` (where
    /// the Project agent wrote a stage's skill). Otaq keeps no skills any more; the service deletes both once at its
    /// start.
    pub fn old_skill_dirs(&self) -> [PathBuf; 2] {
        [self.root.join("skills"), self.root.join("skill-writes")]
    }

    /// The log folder; files rotate daily (see [`crate::logging`]).
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// A ticket's setup-command output (SES-01 step 5): `logs/setup/<KEY>.log`, replaced on every start.
    pub fn setup_log_path(&self, key: &str) -> Result<PathBuf, DataDirError> {
        let key = path_component(key)?;
        Ok(self.logs_dir().join("setup").join(format!("{key}.log")))
    }

    /// A ticket's last Merge check output (d0120): `logs/merge-check/<KEY>.log`, replaced by every check.
    pub fn merge_check_log_path(&self, key: &str) -> Result<PathBuf, DataDirError> {
        let key = path_component(key)?;
        Ok(self
            .logs_dir()
            .join("merge-check")
            .join(format!("{key}.log")))
    }

    /// The output of a project's ticket resource Remove and Template refresh commands (d0087):
    /// `logs/resources-<repo-name>.log`, appended to.
    pub fn resource_log_path(&self, repo_name: &str) -> Result<PathBuf, DataDirError> {
        let repo = path_component(repo_name)?;
        Ok(self.logs_dir().join(format!("resources-{repo}.log")))
    }

    /// The folder holding the `otaq` command for the user's own terminal (d0140, UPD-07): `bin/otaq`, kept by the
    /// app on every start, and the folder **Add to my shell's PATH** adds. Only `otaq` is in it.
    pub fn bin_dir(&self) -> PathBuf {
        self.root.join("bin")
    }

    /// The folder of the runtime copies (UPD-02, d0140): `runtime/<build>/`, one per build, holding the `otaq` command
    /// and the plugin folder agents and terminals use (see [`crate::runtime`]), and Codex's fixed plugin folder.
    pub fn runtime_dir(&self) -> PathBuf {
        self.root.join("runtime")
    }

    /// Otaq's Codex plugin as Codex's machine-wide marketplace knows it (d0140, gap review R4):
    /// `runtime/codex-plugin`, the same folder for every build, refreshed when a service starts.
    pub fn codex_plugin_dir(&self) -> PathBuf {
        self.runtime_dir().join("codex-plugin")
    }

    /// `otaq hook-dispatch`'s answers from the service, one small file per agent session (tuq 139), so a session's
    /// hooks ask the service once.
    pub fn hook_dispatch_dir(&self) -> PathBuf {
        self.root.join("hook-dispatch")
    }

    /// The service socket (a Unix domain socket on macOS and Linux).
    pub fn socket_path(&self) -> PathBuf {
        self.root.join(format!("{}.sock", naming::COMMAND_NAME))
    }

    /// The service's lock file: locked while a service runs (so only one can), holding its PID.
    pub fn service_lock_path(&self) -> PathBuf {
        self.root.join("service.lock")
    }

    /// The desktop app's lock file: locked while a copy of the app runs for this data folder, holding its PID (d0139
    /// "Only one copy of Otaq runs").
    pub fn app_lock_path(&self) -> PathBuf {
        self.root.join("app.lock")
    }

    /// Where the running app listens for a second start's hand-over (a Unix domain socket on macOS and Linux; on
    /// Windows it only names the pipe, as [`Self::socket_path`] does).
    pub fn app_socket_path(&self) -> PathBuf {
        self.root.join("app.sock")
    }

    /// Creates `path` and any missing parents. New folders are readable only by the current user.
    pub fn ensure_dir(path: &Path) -> io::Result<()> {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(path)
    }
}

/// A repository name or ticket key must be one plain path component, so a worktree path never escapes `wt/`.
fn path_component(part: &str) -> Result<&str, DataDirError> {
    let invalid = part.is_empty()
        || part == "."
        || part == ".."
        || part.contains(['/', '\\'])
        || part.contains('\0');
    if invalid {
        Err(DataDirError::InvalidPathPart(part.to_owned()))
    } else {
        Ok(part)
    }
}

/// The suffixes of the warm store's own folders and files next to a stock: `warm/<KEY>/<repo-name>.incoming`, `.old`,
/// `.trash`, the usage ledger `.usage` (and `.usage.tmp` while it is written), and `.mig` (an older Otaq's
/// migration, thrown away at start; kept here so no project's stock is named like one).
pub(crate) const WARM_SIBLING_SUFFIXES: [&str; 6] = [
    ".incoming",
    ".old",
    ".trash",
    ".usage",
    ".usage.tmp",
    ".mig",
];

/// `<name>.<suffix>` next to the stock folder `stock`: `warm/SHOP/shop-web.trash` for `warm/SHOP/shop-web`.
pub(crate) fn warm_sibling(stock: &Path, suffix: &str) -> PathBuf {
    let name = stock
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    stock.with_file_name(format!("{name}.{suffix}"))
}

/// A repository name for `warm/`: a [`path_component`] that doesn't end with one of [`WARM_SIBLING_SUFFIXES`] (any
/// case, as Windows and macOS compare names), so a stock never shares a folder with another project's trash or
/// ledger (`app.trash` is `app`'s trash). Such a project has no warm builds.
fn warm_component(part: &str) -> Result<&str, DataDirError> {
    let part = path_component(part)?;
    let lower = part.to_ascii_lowercase();
    if WARM_SIBLING_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        Err(DataDirError::InvalidPathPart(part.to_owned()))
    } else {
        Ok(part)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataDirError {
    /// No home folder could be found and the override variable isn't set.
    NoHomeFolder,
    /// A repository name or key that isn't a single path component.
    InvalidPathPart(String),
}

impl fmt::Display for DataDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHomeFolder => write!(
                f,
                "no home folder found; set {} to choose the data folder",
                DataDir::env_var()
            ),
            Self::InvalidPathPart(part) => write!(f, "{part:?} can't be used as a folder name"),
        }
    }
}

impl std::error::Error for DataDirError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_data_dir() -> (tempfile::TempDir, DataDir) {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::new(tmp.path().join("home"));
        (tmp, data)
    }

    #[test]
    fn paths_live_under_the_root() {
        let (tmp, data) = temp_data_dir();
        let root = tmp.path().join("home");
        assert_eq!(data.root(), root);
        let name = naming::COMMAND_NAME;
        assert_eq!(data.database_path(), root.join(format!("{name}.db")));
        assert_eq!(data.worktrees_dir(), root.join("wt"));
        assert_eq!(data.logs_dir(), root.join("logs"));
        assert_eq!(data.socket_path(), root.join(format!("{name}.sock")));
        assert_eq!(data.service_lock_path(), root.join("service.lock"));
        assert_eq!(data.app_lock_path(), root.join("app.lock"));
        assert_eq!(data.app_socket_path(), root.join("app.sock"));
        assert_eq!(data.runtime_dir(), root.join("runtime"));
        assert_eq!(
            data.codex_plugin_dir(),
            root.join("runtime").join("codex-plugin")
        );
    }

    /// `~/.otaq` is the default data folder, however it is reached; any other folder isn't.
    #[test]
    fn the_default_data_folder_is_the_one_in_the_home_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let unset = DataDir::resolve(None, Some(home.to_path_buf())).unwrap();
        assert!(unset.is_default(home));
        let empty = DataDir::resolve(Some(OsString::new()), Some(home.to_path_buf())).unwrap();
        assert!(empty.is_default(home));
        let name = crate::naming::data_dir_name();
        assert!(DataDir::new(home.join(format!("{name}/"))).is_default(home));
        std::fs::create_dir_all(home.join(&name)).unwrap();
        std::fs::create_dir_all(home.join("x")).unwrap();
        assert!(DataDir::new(home.join("x").join("..").join(&name)).is_default(home));
        let dev = DataDir::resolve(Some(home.join("dev-data").into()), Some(home.to_path_buf()));
        assert!(!dev.unwrap().is_default(home));
        assert!(!DataDir::new(home.join("other").join(&name)).is_default(home));
    }

    #[test]
    fn worktree_paths_use_repo_name_and_key() {
        let (tmp, data) = temp_data_dir();
        let wt = tmp.path().join("home").join("wt");
        assert_eq!(
            data.worktree_path("shop-web", "SHOP-18").unwrap(),
            wt.join("shop-web").join("SHOP-18")
        );
        assert_eq!(
            data.worktree_path("shop-web", "SHOP-41").unwrap(),
            wt.join("shop-web").join("SHOP-41")
        );
    }

    #[test]
    fn ticket_resources_have_a_folder_and_a_log() {
        let (tmp, data) = temp_data_dir();
        let root = tmp.path().join("home");
        let key: TicketKey = "SHOP-41".parse().unwrap();
        assert_eq!(
            data.resource_path("shop-web", &key).unwrap(),
            root.join(naming::resource_dir_name())
                .join("shop-web")
                .join("SHOP-41")
        );
        assert!(data.resource_path("a/b", &key).is_err());
        assert_eq!(
            data.resource_log_path("shop-web").unwrap(),
            root.join("logs").join("resources-shop-web.log")
        );
    }

    #[test]
    fn warm_builds_live_next_to_the_worktrees() {
        let (tmp, data) = temp_data_dir();
        let root = tmp.path().join("home");
        assert_eq!(data.warm_dir(), root.join("warm"));
        assert_eq!(data.warm_dir().parent(), data.worktrees_dir().parent());
        assert_eq!(
            data.warm_path("SHOP/shop-web").unwrap(),
            root.join("warm").join("SHOP").join("shop-web")
        );
        assert_eq!(
            data.warm_path("shop-web").unwrap(),
            root.join("warm").join("shop-web"),
            "a stock of the layout before tuq 138"
        );
        for bad in [
            "", ".", "..", "a/b", "a\\b", "x\0y", "SHOP/", "SHOP/..", "SHOP/a/b", "shop/web",
            "/web",
        ] {
            assert_eq!(
                data.warm_path(bad),
                Err(DataDirError::InvalidPathPart(bad.to_owned()))
            );
        }
    }

    #[test]
    fn stock_entries_and_trash_live_under_warm() {
        let (tmp, data) = temp_data_dir();
        let warm = tmp.path().join("home").join("warm");
        assert_eq!(
            data.warm_entry_path("SHOP/shop-web", 0).unwrap(),
            warm.join("SHOP").join("shop-web").join("0")
        );
        assert_eq!(
            data.warm_entry_path("SHOP/shop-web", 12).unwrap(),
            warm.join("SHOP").join("shop-web").join("12")
        );
        assert_eq!(
            data.warm_trash_path("SHOP/shop-web").unwrap(),
            warm.join("SHOP").join("shop-web.trash")
        );
        assert_eq!(
            data.warm_trash_path("shop-web").unwrap(),
            warm.join("shop-web.trash")
        );
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "x\0y",
            "app.trash",
            "App.Trash",
            "app.mig",
            "app.usage",
            "app.usage.tmp",
            "app.incoming",
            "app.old",
            "SHOP/app.trash",
            "SHOP/app.usage",
        ] {
            assert_eq!(
                data.warm_entry_path(bad, 0),
                Err(DataDirError::InvalidPathPart(bad.to_owned()))
            );
            assert_eq!(
                data.warm_trash_path(bad),
                Err(DataDirError::InvalidPathPart(bad.to_owned()))
            );
        }
    }

    #[test]
    fn worktree_paths_never_escape_the_folder() {
        let (_tmp, data) = temp_data_dir();
        for bad in ["", ".", "..", "a/b", "a\\b", "x\0y"] {
            assert_eq!(
                data.worktree_path(bad, "SHOP-1"),
                Err(DataDirError::InvalidPathPart(bad.to_owned()))
            );
            assert!(data.worktree_path("shop-web", bad).is_err());
        }
    }

    #[test]
    fn ensure_dir_creates_user_only_folders() {
        let (_tmp, data) = temp_data_dir();
        let wt = data.worktree_path("shop-web", "SHOP-18").unwrap();
        DataDir::ensure_dir(&wt).unwrap();
        assert!(wt.is_dir());
        // Creating it again is fine.
        DataDir::ensure_dir(&wt).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for dir in [data.root().to_path_buf(), data.worktrees_dir(), wt] {
                let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700, "{}", dir.display());
            }
        }
    }

    #[test]
    fn override_variable_name() {
        assert_eq!(DataDir::env_var(), naming::env_var("HOME"));
    }

    #[test]
    fn the_override_wins_over_the_home_folder() {
        let data = DataDir::resolve(Some("/tmp/cb".into()), Some("/Users/me".into())).unwrap();
        assert_eq!(data.root(), Path::new("/tmp/cb"));
    }

    #[test]
    fn default_is_the_hidden_folder_in_home() {
        let expected = Path::new("/Users/me").join(naming::data_dir_name());
        for empty in [None, Some(OsString::new())] {
            let data = DataDir::resolve(empty, Some("/Users/me".into())).unwrap();
            assert_eq!(data.root(), expected);
        }
        assert_eq!(
            DataDir::resolve(None, None),
            Err(DataDirError::NoHomeFolder)
        );
    }
}
