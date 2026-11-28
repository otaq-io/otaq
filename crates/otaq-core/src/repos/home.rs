//! The home Otaq makes, and where a project's shared docs live (tuq 134, refined 2026-11-28; 132, 137; tech spec
//! several-repos, "The home and the guide" and decision 10).
//!
//! - **Where the shared docs live** is one of three equal answers: a home Otaq makes, the user's own home (a repo marked
//!   as the home, [`super::set_home`]), or no home. "No home" is remembered ([`set_no_home`]) so Project settings can
//!   tell it from a question not answered yet ([`SharedDocs`]).
//! - **Otaq makes a home only from the folder the repos already share** ([`offer`]): the deepest folder holding every
//!   repo of the project, when it isn't a git repo, isn't the user's home folder (or above it), holds no git repo
//!   outside the project, and has no `AGENTS.md` or `CLAUDE.md` of its own. Repos in separate folders get no such offer.
//! - **Making it** ([`make`]) writes three files into that folder and nothing else: `AGENTS.md` with Otaq's marked index
//!   block, `CLAUDE.md` holding `@AGENTS.md`, and a `.gitignore` keeping the repos out (also a marked block); then
//!   `git init` and one commit of those files. The folder then joins the project as a repo and is marked its home,
//!   through [`super::add`] and [`super::set_home`]: this file never writes the repo tables.
//! - **The index block has one writer** ([`refresh`]): it is rewritten whenever the project's repos change, in a home
//!   whose `AGENTS.md` holds the block (a home the user brought without one is never written to). Text outside the
//!   markers is the user's and the skills', and is kept as it is.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{AddRepo, Repo, RepoSettings};
use crate::git::Git;
use crate::store::{Store, StoreError};

/// Where Otaq's index block starts and ends in the home's `AGENTS.md`.
pub const BLOCK_START: &str = "<!-- otaq:repos -->";
pub const BLOCK_END: &str = "<!-- /otaq:repos -->";
/// The same markers in the home's `.gitignore`.
pub const IGNORE_START: &str = "# otaq:repos";
pub const IGNORE_END: &str = "# /otaq:repos";
/// What `CLAUDE.md` holds, so Claude Code reads the one `AGENTS.md` every other tool reads.
pub const CLAUDE_MD: &str = "@AGENTS.md\n";
/// The files Otaq writes in a home it makes.
pub const AGENTS_FILE: &str = "AGENTS.md";
pub const CLAUDE_FILE: &str = "CLAUDE.md";
pub const IGNORE_FILE: &str = ".gitignore";

/// The global setting that remembers a project's "No home: my docs live elsewhere", by project id.
const NO_HOME_PREFIX: &str = "repos.no_home.";

/// Whether Otaq can make the project's home, and from which folder; else why not. The guide says the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HomeOffer {
    /// `folder` holds every repo and only them: it can become the home.
    Offered { folder: String },
    /// Fewer than two repos outside the home: there is nothing to share a folder.
    OneRepo,
    /// The repos share no folder of their own (`~/code/backend`, `~/work/frontend`), or only the user's home folder or
    /// one above it.
    SeparateFolders,
    /// The folder they share is a git repo already: the user can bring it as their own home.
    FolderIsRepo { folder: String },
    /// The folder they share is the project's home already.
    AlreadyTheHome { folder: String },
    /// The folder holds git repos that aren't the project's: a home there would reach them too (Claude Code reads every
    /// parent folder's CLAUDE.md). Their folder names.
    OtherRepos { folder: String, others: Vec<String> },
    /// The folder has an `AGENTS.md` or `CLAUDE.md` of its own, which Otaq never overwrites.
    FilesInTheWay { folder: String, files: Vec<String> },
}

impl HomeOffer {
    pub fn folder(&self) -> Option<&str> {
        match self {
            Self::Offered { folder }
            | Self::FolderIsRepo { folder }
            | Self::AlreadyTheHome { folder }
            | Self::OtherRepos { folder, .. }
            | Self::FilesInTheWay { folder, .. } => Some(folder),
            Self::OneRepo | Self::SeparateFolders => None,
        }
    }
}

/// The answer to "where do the shared docs live?" so far.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SharedDocsAnswer {
    /// Not answered yet: the guide was closed, or never shown.
    Undecided,
    /// "No home: my docs live elsewhere."
    NoHome,
    /// A repo is the home. `made_by_otaq`: its `AGENTS.md` holds Otaq's index block. `remote`: it has a git remote.
    Home {
        repo: String,
        name: String,
        made_by_otaq: bool,
        remote: bool,
    },
}

/// What making the home would write, for the guide to show before the user picks it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeFiles {
    /// The index block in `AGENTS.md`, markers included, one line per repo.
    pub agents_block: Vec<String>,
    /// `CLAUDE.md`'s line.
    pub claude: String,
    /// The `.gitignore` lines between its markers.
    pub ignore: Vec<String>,
}

/// A repo setting still empty after the second repo arrived (137): the guide names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmptySetting {
    SetupCommand,
    App,
}

/// A repo whose settings are still empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StillEmpty {
    pub repo: String,
    pub name: String,
    pub empty: Vec<EmptySetting>,
}

/// Everything the guide and Project settings' Shared docs say (`project.shared_docs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedDocs {
    pub answer: SharedDocsAnswer,
    pub offer: HomeOffer,
    /// What making the home writes; only while it is offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writes: Option<HomeFiles>,
    /// The repos (not the home) whose setup command or apps are empty, in the project's order.
    pub still_empty: Vec<StillEmpty>,
}

/// What [`make`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MakeHome {
    /// The folder is a git repo with the three files, and the project's home.
    Made(Box<Repo>),
    /// Otaq can't make the home here: why.
    NotOffered(HomeOffer),
    /// Writing the files or git failed; nothing Otaq made is left behind. The reason, for the user.
    Failed(String),
}

/// The settings a repo has left empty (137): its setup command, and its apps.
pub fn empty_settings(settings: &RepoSettings) -> Vec<EmptySetting> {
    let mut empty = Vec::new();
    if settings.setup_command.trim().is_empty() {
        empty.push(EmptySetting::SetupCommand);
    }
    if settings.apps.iter().all(|a| a.command.trim().is_empty()) {
        empty.push(EmptySetting::App);
    }
    empty
}

/// Whether the project's "No home" answer is stored.
pub async fn no_home(store: &Store, project_id: &str) -> Result<bool, StoreError> {
    Ok(store
        .setting(&format!("{NO_HOME_PREFIX}{project_id}"))
        .await?
        .is_some_and(|v| v == "true"))
}

/// Stores "No home: my docs live elsewhere" for a project, or forgets it (a home was chosen, or the project removed).
pub async fn set_no_home(store: &Store, project_id: &str, on: bool) -> Result<(), StoreError> {
    let key = format!("{NO_HOME_PREFIX}{project_id}");
    if on {
        store.set_setting(&key, "true").await
    } else {
        store.remove_setting(&key).await
    }
}

/// The project's shared docs as they stand: the answer so far, whether Otaq can make the home, what it would write,
/// and which repos' settings are still empty.
pub async fn shared_docs(
    store: &Store,
    git: &Git,
    project_id: &str,
) -> Result<SharedDocs, StoreError> {
    let repos = super::list(store.pool(), project_id).await?;
    let answer = match repos.iter().find(|r| r.home) {
        Some(home) => SharedDocsAnswer::Home {
            repo: home.id.clone(),
            name: home.name.clone(),
            made_by_otaq: read(&Path::new(&home.path).join(AGENTS_FILE))
                .is_some_and(|text| has_block(&text, BLOCK_START, BLOCK_END)),
            remote: git
                .run(Path::new(&home.path), &["remote"])
                .await
                .is_ok_and(|out| !out.trim().is_empty()),
        },
        None if no_home(store, project_id).await? => SharedDocsAnswer::NoHome,
        None => SharedDocsAnswer::Undecided,
    };
    let offer = offer(git, &repos).await;
    let writes = match &offer {
        HomeOffer::Offered { folder } => Some(files_for(Path::new(folder), &repos)),
        _ => None,
    };
    let mut still_empty = Vec::new();
    for repo in repos.iter().filter(|r| !r.home) {
        let empty = empty_settings(&super::settings(store.pool(), &repo.id).await?);
        if !empty.is_empty() {
            still_empty.push(StillEmpty {
                repo: repo.id.clone(),
                name: repo.name.clone(),
                empty,
            });
        }
    }
    Ok(SharedDocs {
        answer,
        offer,
        writes,
        still_empty,
    })
}

/// Whether Otaq can make a home for `repos` (a project's repos), and where (134, refined 2026-11-28). It is offered
/// only when:
/// - at least two repos aren't the home;
/// - their deepest shared folder exists, holds each of them (none is the folder itself), and is neither a filesystem
///   root nor the user's home folder or a folder above it;
/// - that folder isn't inside a git repo (and isn't the project's home already);
/// - every git repo inside it (as [`super::inside::repos_inside`] finds them, 3 levels deep) is one of the project's;
/// - it has no `AGENTS.md` without Otaq's block and no `CLAUDE.md` other than `@AGENTS.md`.
pub async fn offer(git: &Git, repos: &[Repo]) -> HomeOffer {
    let others: Vec<&Repo> = repos.iter().filter(|r| !r.home).collect();
    if others.len() < 2 {
        return HomeOffer::OneRepo;
    }
    let paths: Vec<PathBuf> = others.iter().map(|r| canonical(&r.path)).collect();
    let Some(folder) = shared_folder(&paths) else {
        return HomeOffer::SeparateFolders;
    };
    let shown = folder.display().to_string();
    if repos.iter().any(|r| r.home && canonical(&r.path) == folder) {
        return HomeOffer::AlreadyTheHome { folder: shown };
    }
    if git.is_repo(&folder).await {
        return HomeOffer::FolderIsRepo { folder: shown };
    }
    let inside = {
        let folder = folder.clone();
        tokio::task::spawn_blocking(move || super::inside::repos_inside(&folder))
            .await
            .unwrap_or_default()
    };
    let mut strangers: Vec<String> = inside
        .iter()
        .filter(|found| !paths.iter().any(|p| p == &canonical_path(found)))
        .map(|found| relative(&folder, found).unwrap_or_else(|| found.display().to_string()))
        .collect();
    strangers.sort();
    if !strangers.is_empty() {
        return HomeOffer::OtherRepos {
            folder: shown,
            others: strangers,
        };
    }
    let in_the_way = files_in_the_way(&folder);
    if !in_the_way.is_empty() {
        return HomeOffer::FilesInTheWay {
            folder: shown,
            files: in_the_way,
        };
    }
    HomeOffer::Offered { folder: shown }
}

/// Makes the project's home from the folder its repos share ([`offer`]): writes `AGENTS.md` (Otaq's index block),
/// `CLAUDE.md` (`@AGENTS.md`) and `.gitignore` (the repos kept out), runs `git init` and commits those three files, then
/// adds the folder to the project and marks it as the home. A `.gitignore` already there keeps its lines, with Otaq's
/// block added. Nothing is overwritten: a folder that is a git repo already, or has an `AGENTS.md` or `CLAUDE.md` of
/// its own, is refused ([`MakeHome::NotOffered`]). When a step fails, what Otaq wrote is taken back.
pub async fn make(store: &Store, git: &Git, project_id: &str) -> Result<MakeHome, StoreError> {
    let repos = super::list(store.pool(), project_id).await?;
    let folder = match offer(git, &repos).await {
        HomeOffer::Offered { folder } => PathBuf::from(folder),
        other => return Ok(MakeHome::NotOffered(other)),
    };
    let written = match write_files(&folder, &repos) {
        Ok(written) => written,
        Err(e) => {
            return Ok(MakeHome::Failed(format!(
                "Couldn\u{2019}t write in {}: {e}",
                folder.display()
            )));
        }
    };
    if let Err(e) = first_commit(git, &folder).await {
        undo(&folder, &written, true);
        return Ok(MakeHome::Failed(format!(
            "git couldn\u{2019}t make {} a repo: {e}",
            folder.display()
        )));
    }
    let repo = match super::add(store, git, project_id, &folder).await? {
        AddRepo::Added(repo) => repo,
        other => {
            undo(&folder, &written, true);
            return Ok(MakeHome::Failed(format!(
                "{} couldn\u{2019}t join the project: {other:?}",
                folder.display()
            )));
        }
    };
    super::set_home(store, &repo.id, true).await?;
    set_no_home(store, project_id, false).await?;
    let made = super::repo(store.pool(), &repo.id)
        .await?
        .map_or(repo, Box::new);
    Ok(MakeHome::Made(made))
}

/// Rewrites Otaq's index block (and the `.gitignore` block) in the project's home after its repos changed: added,
/// removed or renamed (tech spec decision 10). Only a home whose `AGENTS.md` holds the block is written to. When the
/// home's checkout is on its base branch, the two files are committed (only those paths); otherwise they are left
/// changed for the user. Never fails the change that caused it: a problem is logged.
pub async fn refresh(store: &Store, git: &Git, project_id: &str) -> Result<(), StoreError> {
    let repos = super::list(store.pool(), project_id).await?;
    let Some(home) = repos.iter().find(|r| r.home) else {
        return Ok(());
    };
    let folder = PathBuf::from(&home.path);
    let agents_path = folder.join(AGENTS_FILE);
    let Some(agents) = read(&agents_path) else {
        return Ok(());
    };
    if !has_block(&agents, BLOCK_START, BLOCK_END) {
        return Ok(());
    }
    let mut files = files_for(&folder, &repos);
    files.ignore = still_ignored(&folder, files.ignore).await;
    let mut changed = Vec::new();
    let new_agents = with_block(&agents, BLOCK_START, BLOCK_END, &files.agents_block);
    if new_agents != agents {
        if let Err(e) = std::fs::write(&agents_path, &new_agents) {
            tracing::warn!(error = %e, home = %folder.display(), "can't rewrite the home's index");
            return Ok(());
        }
        changed.push(AGENTS_FILE);
    }
    let ignore_path = folder.join(IGNORE_FILE);
    let ignore = read(&ignore_path).unwrap_or_default();
    let new_ignore = with_block(
        &ignore,
        IGNORE_START,
        IGNORE_END,
        &ignore_lines(&files.ignore),
    );
    if new_ignore != ignore {
        if let Err(e) = std::fs::write(&ignore_path, &new_ignore) {
            tracing::warn!(error = %e, home = %folder.display(), "can't rewrite the home's .gitignore");
        } else {
            changed.push(IGNORE_FILE);
        }
    }
    if changed.is_empty() {
        return Ok(());
    }
    let on_base = git
        .current_branch(&folder)
        .await
        .ok()
        .flatten()
        .is_some_and(|b| b == home.base_branch);
    if on_base {
        let mut args = vec![
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            "Otaq: the index of the project\u{2019}s repos",
            "--",
        ];
        args.extend(changed.iter().copied());
        if let Err(e) = commit(git, &folder, &args).await {
            tracing::warn!(error = %e, home = %folder.display(), "the home's index is rewritten but not committed");
        }
    }
    Ok(())
}

/// What the home in `folder` holds for `repos`: the index block (every repo but the home, by its path in the folder,
/// or by its name when it sits elsewhere, as a ticket's room places it) and the `.gitignore` lines (only the repos that
/// really sit inside the folder, so nothing else in it is hidden).
pub fn files_for(folder: &Path, repos: &[Repo]) -> HomeFiles {
    let mut block = vec![BLOCK_START.to_owned()];
    let mut ignore = Vec::new();
    for repo in repos.iter().filter(|r| !r.home) {
        let path = Path::new(&repo.path);
        let inside = relative(folder, path).or_else(|| relative(folder, &canonical_path(path)));
        let at = inside.clone().unwrap_or_else(|| repo.name.clone());
        block.push(index_line(&at, path));
        if let Some(rel) = inside {
            ignore.push(format!("/{rel}/"));
        }
    }
    block.push(BLOCK_END.to_owned());
    HomeFiles {
        agents_block: block,
        claude: CLAUDE_MD.trim_end().to_owned(),
        ignore,
    }
}

/// One repo's line: "- `backend/` · The shop's API. Read backend/AGENTS.md before changing it." The description is
/// [`describe`]'s; the file named is the repo's `AGENTS.md`, else its `CLAUDE.md`; with neither, the line has no Read.
pub fn index_line(at: &str, repo: &Path) -> String {
    let mut line = format!("- `{at}/`");
    let description = describe(repo);
    let file = [AGENTS_FILE, CLAUDE_FILE]
        .into_iter()
        .find(|f| repo.join(f).is_file());
    if description.is_some() || file.is_some() {
        line.push_str(" \u{b7}");
    }
    if let Some(description) = description {
        line.push(' ');
        line.push_str(&description);
    }
    if let Some(file) = file {
        line.push_str(&format!(" Read {at}/{file} before changing it."));
    }
    line
}

/// A repo's description for the index, without asking an agent: the first sentence of the first line of prose in its
/// README (`README.md`, `README`, `readme.md`, `README.markdown`, `README.txt`), skipping front matter, headings,
/// badges, images, HTML, code fences, tables and quotes; at most 120 characters, ending with a full stop. `None` when
/// it has no README or no such line.
pub fn describe(repo: &Path) -> Option<String> {
    let readme = [
        "README.md",
        "README",
        "readme.md",
        "Readme.md",
        "README.markdown",
        "README.txt",
    ]
    .iter()
    .map(|name| repo.join(name))
    .find(|p| p.is_file())?;
    let text = std::fs::read_to_string(readme).ok()?;
    first_prose(&text).map(|line| sentence(&line))
}

/// The first line of prose in a README's text.
fn first_prose(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim).peekable();
    // Front matter.
    if lines.peek() == Some(&"---") {
        lines.next();
        for line in lines.by_ref() {
            if line == "---" {
                break;
            }
        }
    }
    let mut fenced = false;
    for line in lines {
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced || line.is_empty() {
            continue;
        }
        let skip = [
            "#", "<", "!", "[!", "[![", "|", ">", "===", "---", "***", "- [", "* [",
        ];
        if skip.iter().any(|s| line.starts_with(s)) || line.chars().all(|c| c == '=' || c == '-') {
            continue;
        }
        return Some(line.to_owned());
    }
    None
}

/// A line's first sentence, at most 120 characters (cut at a word, with "…"), ending with a full stop.
fn sentence(line: &str) -> String {
    let first = match line.find(". ") {
        Some(at) => &line[..=at],
        None => line,
    };
    let mut out: String = first.trim().to_owned();
    const MAX: usize = 120;
    if out.chars().count() > MAX {
        let cut: String = out.chars().take(MAX).collect();
        let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
        out = format!("{}\u{2026}", cut.trim_end_matches([',', ';', ':', ' ']));
        return out;
    }
    if !out.ends_with(['.', '!', '?', '\u{2026}']) {
        out.push('.');
    }
    out
}

/// The deepest folder holding every path, when each is strictly inside it and it is neither a filesystem root nor the
/// user's home folder or a folder above it.
pub fn shared_folder(paths: &[PathBuf]) -> Option<PathBuf> {
    let first = paths.first()?;
    let mut shared: Vec<Component> = first.components().collect();
    for path in &paths[1..] {
        let parts: Vec<Component> = path.components().collect();
        let same = shared
            .iter()
            .zip(&parts)
            .take_while(|(a, b)| a == b)
            .count();
        shared.truncate(same);
    }
    let folder: PathBuf = shared.iter().collect();
    if folder.as_os_str().is_empty() || folder.parent().is_none() {
        return None;
    }
    if paths.iter().any(|p| p == &folder) {
        return None;
    }
    if !shared.iter().any(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    if let Some(home) = std::env::home_dir().map(|h| canonical_path(&h))
        && home.starts_with(&folder)
    {
        return None;
    }
    Some(folder)
}

/// The `.gitignore` lines for the project's repos, plus every git repo still inside the folder: a repo removed from the
/// project still sits there in the user's checkout, and stays out of the home's git.
async fn still_ignored(folder: &Path, mut lines: Vec<String>) -> Vec<String> {
    let found = {
        let folder = folder.to_path_buf();
        tokio::task::spawn_blocking(move || super::inside::repos_inside(&folder))
            .await
            .unwrap_or_default()
    };
    let mut more: Vec<String> = found
        .iter()
        .filter_map(|p| relative(folder, p).or_else(|| relative(folder, &canonical_path(p))))
        .map(|rel| format!("/{rel}/"))
        .filter(|line| !lines.contains(line))
        .collect();
    more.sort();
    lines.extend(more);
    lines
}

/// `AGENTS.md` without Otaq's block and `CLAUDE.md` other than `@AGENTS.md`, in `folder`.
fn files_in_the_way(folder: &Path) -> Vec<String> {
    let mut files = Vec::new();
    if let Some(text) = read(&folder.join(AGENTS_FILE))
        && !has_block(&text, BLOCK_START, BLOCK_END)
    {
        files.push(AGENTS_FILE.to_owned());
    }
    if let Some(text) = read(&folder.join(CLAUDE_FILE))
        && text.trim() != CLAUDE_MD.trim()
    {
        files.push(CLAUDE_FILE.to_owned());
    }
    files
}

/// A file Otaq wrote while making the home: what was there before (`None`: nothing), to take it back.
type Written = Vec<(PathBuf, Option<String>)>;

fn write_files(folder: &Path, repos: &[Repo]) -> std::io::Result<Written> {
    let files = files_for(folder, repos);
    let mut written: Written = Vec::new();
    let mut put = |name: &str, text: String, before: Option<String>| -> std::io::Result<()> {
        let path = folder.join(name);
        std::fs::write(&path, text)?;
        written.push((path, before));
        Ok(())
    };
    let result = (|| {
        let agents = read(&folder.join(AGENTS_FILE));
        let text = with_block(
            agents.as_deref().unwrap_or(""),
            BLOCK_START,
            BLOCK_END,
            &files.agents_block,
        );
        put(AGENTS_FILE, text, agents)?;
        let claude = read(&folder.join(CLAUDE_FILE));
        if claude.is_none() {
            put(CLAUDE_FILE, CLAUDE_MD.to_owned(), None)?;
        }
        let ignore = read(&folder.join(IGNORE_FILE));
        let text = with_block(
            ignore.as_deref().unwrap_or(""),
            IGNORE_START,
            IGNORE_END,
            &ignore_lines(&files.ignore),
        );
        put(IGNORE_FILE, text, ignore)?;
        Ok(())
    })();
    match result {
        Ok(()) => Ok(written),
        Err(e) => {
            undo(folder, &written, false);
            Err(e)
        }
    }
}

/// Takes back what [`write_files`] wrote, and the `.git` folder `git init` made.
fn undo(folder: &Path, written: &Written, git_made: bool) {
    for (path, before) in written {
        let result = match before {
            Some(text) => std::fs::write(path, text),
            None => std::fs::remove_file(path),
        };
        if let Err(e) = result {
            tracing::warn!(error = %e, path = %path.display(), "can't take back a home file");
        }
    }
    if git_made && let Err(e) = std::fs::remove_dir_all(folder.join(".git")) {
        tracing::warn!(error = %e, home = %folder.display(), "can't remove the home's .git");
    }
}

async fn first_commit(git: &Git, folder: &Path) -> Result<(), crate::git::GitError> {
    git.run(folder, &["init", "--quiet"]).await?;
    git.run(
        folder,
        &["add", "--", AGENTS_FILE, CLAUDE_FILE, IGNORE_FILE],
    )
    .await?;
    commit(
        git,
        folder,
        &[
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            "Otaq: the home of the project\u{2019}s repos",
        ],
    )
    .await
}

/// `git <args>` for Otaq's own commit in a home: signed by the user's git identity, else by Otaq.
async fn commit(git: &Git, folder: &Path, args: &[&str]) -> Result<(), crate::git::GitError> {
    let mut all: Vec<&str> = Vec::new();
    if git.missing_identity(folder).await.ok().flatten().is_some() {
        all.extend(["-c", "user.name=Otaq", "-c", "user.email=otaq@localhost"]);
    }
    all.extend(args);
    git.run(folder, &all).await.map(|_| ())
}

/// The `.gitignore` block's lines, markers included.
fn ignore_lines(lines: &[String]) -> Vec<String> {
    let mut out = vec![IGNORE_START.to_owned()];
    out.extend(lines.iter().cloned());
    out.push(IGNORE_END.to_owned());
    out
}

/// Whether `text` holds a block between `start` and `end`.
pub fn has_block(text: &str, start: &str, end: &str) -> bool {
    text.lines().any(|l| l.trim() == start) && text.lines().any(|l| l.trim() == end)
}

/// `text` with its block between `start` and `end` replaced by `block` (markers included), or `block` added at the end
/// when it has none. Every other line is kept.
pub fn with_block(text: &str, start: &str, end: &str, block: &[String]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.iter().position(|l| l.trim() == start);
    let to = from.and_then(|f| {
        lines[f..]
            .iter()
            .position(|l| l.trim() == end)
            .map(|p| f + p)
    });
    let mut out: Vec<String> = Vec::new();
    match (from, to) {
        (Some(from), Some(to)) => {
            out.extend(lines[..from].iter().map(|l| (*l).to_owned()));
            out.extend(block.iter().cloned());
            out.extend(lines[to + 1..].iter().map(|l| (*l).to_owned()));
        }
        _ => {
            out.extend(lines.iter().map(|l| (*l).to_owned()));
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.extend(block.iter().cloned());
        }
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn canonical(path: &str) -> PathBuf {
    canonical_path(Path::new(path))
}

fn canonical_path(path: &Path) -> PathBuf {
    crate::paths::canonical(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `path` relative to `folder` with `/` between parts (`services/api`), when it is strictly inside it.
fn relative(folder: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(folder).ok()?;
    let ok =
        !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, Component::Normal(_)));
    ok.then(|| rel.to_string_lossy().replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_is_replaced_and_the_rest_kept() {
        let block = vec![
            BLOCK_START.to_owned(),
            "- `a/`".to_owned(),
            BLOCK_END.to_owned(),
        ];
        let text = format!(
            "# Shop\n\nOur notes.\n\n{BLOCK_START}\n- `old/`\n{BLOCK_END}\n\nMore by a skill.\n"
        );
        assert_eq!(
            with_block(&text, BLOCK_START, BLOCK_END, &block),
            format!(
                "# Shop\n\nOur notes.\n\n{BLOCK_START}\n- `a/`\n{BLOCK_END}\n\nMore by a skill.\n"
            )
        );
        // None yet: added at the end, after a blank line.
        assert_eq!(
            with_block(
                "node_modules/\n",
                IGNORE_START,
                IGNORE_END,
                &ignore_lines(&["/a/".to_owned()])
            ),
            format!("node_modules/\n\n{IGNORE_START}\n/a/\n{IGNORE_END}\n")
        );
        assert_eq!(
            with_block("", BLOCK_START, BLOCK_END, &block),
            format!("{BLOCK_START}\n- `a/`\n{BLOCK_END}\n")
        );
    }

    #[test]
    fn a_readme_gives_its_first_sentence() {
        let cases = [
            (
                "# Shop API\n\nThe shop's API. Built with Rust.\n",
                Some("The shop's API."),
            ),
            (
                "---\ntitle: x\n---\n# Web\n[![ci](b.svg)](x)\n<p>logo</p>\n\nThe web app\n",
                Some("The web app."),
            ),
            ("# Only a title\n\n```sh\nmake\n```\n", None),
            ("Shop\n====\n\nWhat is it?\n", Some("Shop.")),
        ];
        for (text, want) in cases {
            assert_eq!(
                first_prose(text).map(|l| sentence(&l)).as_deref(),
                want,
                "{text:?}"
            );
        }
        let long = "word ".repeat(40);
        let cut = sentence(long.trim());
        assert!(
            cut.ends_with('\u{2026}') && cut.chars().count() <= 121,
            "{cut}"
        );
    }

    /// `~/code/backend` and `~/work/frontend` share only the user's home folder: no home Otaq makes (134, refined
    /// 2026-11-28). Nothing on disk is read but git's answer for paths that don't exist.
    #[tokio::test]
    async fn repos_in_separate_folders_are_not_offered_a_home() {
        let Some(home) = std::env::home_dir() else {
            return;
        };
        let git = Git::find().unwrap();
        let repo = |path: PathBuf| Repo::unsaved("p", path.display().to_string(), "main");
        let separate = [
            repo(home.join("code/backend-otaq-test-none")),
            repo(home.join("work/frontend-otaq-test-none")),
        ];
        assert_eq!(offer(&git, &separate).await, HomeOffer::SeparateFolders);
        assert_eq!(offer(&git, &separate[..1]).await, HomeOffer::OneRepo);
    }

    #[test]
    fn the_shared_folder_holds_every_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical_path(tmp.path());
        let shop = root.join("code/shop");
        assert_eq!(
            shared_folder(&[shop.join("backend"), shop.join("frontend")]),
            Some(shop.clone())
        );
        assert_eq!(
            shared_folder(&[shop.join("backend"), shop.join("services/api")]),
            Some(shop.clone())
        );
        // One repo is the shared folder itself.
        assert_eq!(shared_folder(&[shop.clone(), shop.join("backend")]), None);
        // Only the filesystem's root is shared.
        assert_eq!(
            shared_folder(&[PathBuf::from("/a/backend"), PathBuf::from("/b/frontend")]),
            None
        );
        // The user's home folder is never a home Otaq makes.
        if let Some(home) = std::env::home_dir().map(|h| canonical_path(&h)) {
            assert_eq!(
                shared_folder(&[home.join("code/backend"), home.join("work/frontend")]),
                None
            );
            assert_eq!(
                shared_folder(&[
                    home.join("code/shop/backend"),
                    home.join("code/shop/frontend")
                ]),
                Some(home.join("code/shop"))
            );
        }
    }
}
