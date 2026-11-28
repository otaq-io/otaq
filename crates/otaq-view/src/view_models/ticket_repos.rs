//! A ticket's work per repo (tuq 122, 123; several-repos piece 9): the **Repos** section on Overview, in Review too
//! (frames D1-A, D3-A, as `ideas/home-folders/DESIGN-AGENT-FOLLOWUP-1.md` and `-2.md` fixed them), the Changes tab's
//! files **grouped by repo** (CH-1) and its tree with **the repos at the top** (D6-3), and the card's count (D2-C).
//! A one-repo ticket gets none of it: its views are today's.
//!
//! **Only the repos the ticket changed** appear (123): `files.repos` asks git which (commits beyond the base, or
//! uncommitted files) and nothing stores it. Before any repo changed there is no section and no empty list; one
//! changed repo is one row, headed "Repo", so it still says which repo.
//!
//! **A row is the repo, what it changed, and one plain status** (FOLLOWUP-1 §1): no per-repo step track, no check
//! verdict (check results stay in CHECKER, §2). The status is quiet until delivery:
//!
//! | When ([`Phase`]) | The row reads |
//! | --- | --- |
//! | Working, in any stage | `backend · 5 files · +158 −3` |
//! | Review | `backend · 5 files · into main` |
//!
//! **Extending the rows** (pieces 10–13): a later phase is a new [`Phase`] variant, picked in [`phase`] from the
//! ticket, with its status words in [`status`] ("ready", "merged into main", "PR #12 merged"); per-row facts that
//! git doesn't give (a PR, landed) come in through [`Facts`]; a row's line under it or its buttons are new
//! `Option`/`Vec` fields on [`RepoRow`], `None`/empty in today's phases. [`section`] stays the one place that decides
//! whether the section shows.
//!
//! **Paths across repos.** The Changes tab of a several-repo ticket names a file by its repo's name and its path in
//! the repo (`backend/src/users.ts`, [`in_repo`]), so its tree, open folders, open file and line comments keep one
//! key per file; the desktop splits the name off again ([`split`]) to ask the service with the repo's id.

use otaq_core::board::files::{
    ChangedEntry, FileMatch, FilesChanges, RepoChanges, TicketRepoChanges, TreeEntry,
};
use otaq_core::board::tickets::{Ticket, TicketRepoInfo};
use serde::Serialize;
use ts_rs::TS;

use crate::view_models::files_tab::{
    self, ChangeRow, EntryKindView, PieceGroup, TreeRow, counts, files_label,
};

pub const REPOS: &str = "Repos";
pub const REPO: &str = "Repo";
/// The heading's end while the ticket works: "Repos · changed so far".
pub const CHANGED_SO_FAR: &str = "changed so far";
/// The hint beside it (D1-A1).
pub const ONLY_READ: &str = "a repo it only read isn\u{2019}t listed";
/// The home's badge (121).
pub const HOME: &str = "home";
pub const BY_REPO: &str = "By repo";
pub const ALL_FILES: &str = "All files";

/// Whether the ticket's project has several repos: the ticket has a row in each (a one-repo ticket has one).
pub fn several(ticket: &Ticket) -> bool {
    ticket.repos.len() > 1
}

/// Where the ticket stands, for its rows' words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// In any stage before your review: what each repo changed so far.
    Working,
    /// Waiting in your check: where each repo will merge.
    Review,
}

pub fn phase(ticket: &Ticket) -> Phase {
    if files_tab::waits_for_you(ticket) {
        Phase::Review
    } else {
        Phase::Working
    }
}

/// What the rows are built from: the repos the ticket changed (`files.repos`). Later pieces add what git doesn't say
/// (PRs, landed) here.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    pub changed: &'a TicketRepoChanges,
}

/// The Repos section (D1-A): "Repos · changed so far" and a row per changed repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "TicketReposSection")]
pub struct ReposSection {
    /// "Repos · changed so far", "Repos", "Repo" (the page sets it in capitals).
    pub heading: String,
    /// "a repo it only read isn’t listed" while it works.
    pub hint: Option<String>,
    pub rows: Vec<RepoRow>,
}

/// One changed repo: `backend · 5 files · +158 −3`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "TicketRepoRow")]
pub struct RepoRow {
    /// The repo's id: what a files request (and a later row action) sends.
    pub repo: String,
    pub name: String,
    /// "home" on the project's home.
    pub home: Option<String>,
    /// "5 files", "1 file".
    pub files: String,
    /// The one plain status: "+158 −3" while it works, "into main" in Review.
    pub status: String,
}

/// The section, or `None`: a one-repo ticket (today's Overview), or one that changed no repo yet.
pub fn section(ticket: &Ticket, facts: &Facts<'_>) -> Option<ReposSection> {
    let changed = &facts.changed.repos;
    if !several(ticket) || changed.is_empty() {
        return None;
    }
    let phase = phase(ticket);
    let noun = if changed.len() == 1 { REPO } else { REPOS };
    let (heading, hint) = match phase {
        Phase::Working => (
            format!("{noun} \u{b7} {CHANGED_SO_FAR}"),
            Some(ONLY_READ.to_owned()),
        ),
        Phase::Review => (noun.to_owned(), None),
    };
    Some(ReposSection {
        heading,
        hint,
        rows: changed.iter().map(|r| row(r, phase)).collect(),
    })
}

fn row(repo: &RepoChanges, phase: Phase) -> RepoRow {
    RepoRow {
        repo: repo.repo.clone(),
        name: repo.name.clone(),
        home: repo.home.then(|| HOME.to_owned()),
        files: files_label(repo.changes.files.len()),
        status: status(repo, phase),
    }
}

/// A row's status in `phase`.
pub fn status(repo: &RepoChanges, phase: Phase) -> String {
    match phase {
        Phase::Working => counts(repo.changes.added, repo.changes.removed).unwrap_or_default(),
        Phase::Review => format!("into {}", repo.changes.source.base_branch),
    }
}

/// How many repos the ticket changed, for the card (D2-C: "Ready for you · 3 repos"); `None` for a one-repo ticket
/// or when fewer than two changed (the card reads as today).
pub fn card_count(ticket: &Ticket) -> Option<String> {
    if !several(ticket) {
        return None;
    }
    let n = ticket.repos.iter().filter(|r| r.changed).count();
    (n > 1).then(|| format!("{n} repos"))
}

// ---- Paths across repos ----

/// `backend/src/users.ts`: a file of repo `name` as a several-repo ticket's Changes tab names it; `backend` for the
/// repo's top.
pub fn in_repo(name: &str, path: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{name}/{path}")
    }
}

/// The repo a Changes-tab path names, and the path inside it (empty for the repo's top); `None` when the first part
/// names none of the ticket's repos.
pub fn split<'a>(ticket: &'a Ticket, path: &'a str) -> Option<(&'a TicketRepoInfo, &'a str)> {
    let (name, rest) = path.split_once('/').unwrap_or((path, ""));
    let repo = ticket.repos.iter().find(|r| r.name == name)?;
    Some((repo, rest))
}

/// The repos at the top of the tree (D6-3): the home first, then the project's order, each with its base.
pub fn top_rows(ticket: &Ticket) -> Vec<TreeRow> {
    let mut repos: Vec<&TicketRepoInfo> = ticket.repos.iter().collect();
    repos.sort_by_key(|r| !is_home(ticket, r));
    repos
        .into_iter()
        .map(|r| TreeRow {
            name: r.name.clone(),
            path: r.name.clone(),
            kind: EntryKindView::Folder,
            depth: 0,
            mark: None,
            quiet: false,
            opens: true,
            tags: Vec::new(),
            child: None,
            chips: Vec::new(),
            changed_below: None,
            branch: None,
            struck: false,
            repo: Some(RepoNode {
                home: is_home(ticket, r).then(|| HOME.to_owned()),
                base: r.base.branch().to_owned(),
            }),
        })
        .collect()
}

/// The home is the repo whose worktree holds the others' (the room's root, tuq 121).
fn is_home(ticket: &Ticket, repo: &TicketRepoInfo) -> bool {
    let Some(at) = repo.worktree.as_deref().map(std::path::Path::new) else {
        return false;
    };
    ticket.repos.iter().any(|other| {
        other.repo != repo.repo
            && other
                .worktree
                .as_deref()
                .is_some_and(|w| std::path::Path::new(w).starts_with(at))
    })
}

/// A repo at the top of a several-repo ticket's tree: its home badge and base (`shop · home · main`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "FilesRepoNode")]
pub struct RepoNode {
    pub home: Option<String>,
    /// The branch its changes are against: `main`, `develop`.
    pub base: String,
}

/// A folder's entries of repo `name`, their paths named across repos ([`in_repo`]).
pub fn entries_in(name: &str, entries: &[TreeEntry]) -> Vec<TreeEntry> {
    entries
        .iter()
        .map(|e| TreeEntry {
            path: in_repo(name, &e.path),
            ..e.clone()
        })
        .collect()
}

/// Search matches of repo `name`, named across repos: the repo leads the folder.
pub fn matches_in(name: &str, matches: &[FileMatch]) -> Vec<FileMatch> {
    let offset = u32::try_from(name.chars().count() + 1).unwrap_or(0);
    matches
        .iter()
        .map(|m| FileMatch {
            path: in_repo(name, &m.path),
            folder: in_repo(name, &m.folder),
            hit: [m.hit[0] + offset, m.hit[1] + offset],
            ..m.clone()
        })
        .collect()
}

fn entry_in(name: &str, entry: &ChangedEntry) -> ChangedEntry {
    let mut entry = entry.clone();
    entry.file.path = in_repo(name, &entry.file.path);
    entry.file.old_path = entry.file.old_path.as_deref().map(|p| in_repo(name, p));
    entry
}

/// Every changed repo's files as one list for All changes, named across repos and summed; the first repo's source
/// stands for the whole (`None` when no repo changed: the caller shows the one repo's empty list).
pub fn all_changes(changed: &TicketRepoChanges) -> Option<FilesChanges> {
    let first = changed.repos.first()?;
    let mut files = Vec::new();
    let (mut added, mut removed) = (0u32, 0u32);
    for repo in &changed.repos {
        files.extend(repo.changes.files.iter().map(|e| entry_in(&repo.name, e)));
        added = added.saturating_add(repo.changes.added);
        removed = removed.saturating_add(repo.changes.removed);
    }
    Some(FilesChanges {
        source: first.changes.source.clone(),
        files,
        added,
        removed,
    })
}

/// All changes grouped by repo (CH-1): By repo · All files, and each changed repo's rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "FilesRepoGroups")]
pub struct RepoGroups {
    pub by_repo: &'static str,
    pub all_files: &'static str,
    /// "backend · 5", "shop · home · 1", each with its rows' ids.
    pub groups: Vec<PieceGroup>,
}

/// The groups of All changes, in the repos' order; `None` for a one-repo ticket.
pub fn groups(
    ticket: &Ticket,
    changed: &TicketRepoChanges,
    rows: &[ChangeRow],
) -> Option<RepoGroups> {
    if !several(ticket) || changed.repos.is_empty() {
        return None;
    }
    let groups = changed
        .repos
        .iter()
        .map(|repo| {
            let prefix = format!("{}/", repo.name);
            let files: Vec<String> = rows
                .iter()
                .filter(|r| r.path.starts_with(&prefix))
                .map(|r| r.id.clone())
                .collect();
            let mut label = repo.name.clone();
            if repo.home {
                label.push_str(&format!(" \u{b7} {HOME}"));
            }
            label.push_str(&format!(" \u{b7} {}", files.len()));
            PieceGroup {
                name: repo.name.clone(),
                label,
                files,
            }
        })
        .collect();
    Some(RepoGroups {
        by_repo: BY_REPO,
        all_files: ALL_FILES,
        groups,
    })
}

/// All changes of a several-repo ticket (CH-1): every changed repo's files, named across repos and grouped By repo;
/// `one` is the one repo's list, shown as today's empty list when no repo changed yet.
pub fn changes_view(
    ticket: &Ticket,
    changed: &TicketRepoChanges,
    one: &FilesChanges,
    memory: &crate::view_models::diff::ReviewMemory,
) -> files_tab::ChangesView {
    let Some(all) = all_changes(changed) else {
        return files_tab::changes_view(ticket, one, memory);
    };
    let mut view = files_tab::changes_view(ticket, &all, memory);
    view.summary = summary(changed, &all);
    // A base moving in any repo changes the list too.
    for repo in &changed.repos {
        if let Some(sha) = &repo.changes.source.base_sha {
            view.revision
                .push_str(&sha.chars().take(7).collect::<String>());
        }
    }
    view.repos = groups(ticket, changed, &view.files);
    view
}

/// All changes' line for several repos: "9 files · +158 −7 in 3 repos".
pub fn summary(changed: &TicketRepoChanges, all: &FilesChanges) -> String {
    let mut out = files_label(all.files.len());
    if let Some(c) = counts(all.added, all.removed) {
        out.push_str(&format!(" \u{b7} {c}"));
    }
    let n = changed.repos.len();
    out.push_str(&match n {
        1 => format!(" in {}", changed.repos[0].name),
        n => format!(" in {n} repos"),
    });
    out
}

#[cfg(test)]
mod tests {
    use otaq_core::board::files::{FilesFrom, FilesSource};
    use otaq_core::board::tickets::Base;
    use otaq_core::domain::{Status, TicketKey};
    use otaq_core::git::diff::{ChangedFile, FileStatus};

    use super::*;
    use crate::view_models::card_fixtures::ticket;

    fn info(id: &str, name: &str, base: &str, worktree: &str) -> TicketRepoInfo {
        TicketRepoInfo {
            repo: id.into(),
            name: name.into(),
            base: Base::Branch(base.into()),
            branch: Some("otaq/SHOP-40".into()),
            worktree: Some(worktree.into()),
            base_sha: Some("a1b2c3d".into()),
            ..Default::default()
        }
    }

    /// SHOP-40 in a project of three repos: backend, frontend and admin.
    fn three_repos(status: Status) -> Ticket {
        let mut t = ticket("SHOP-40", "Show the user’s avatar", status);
        t.repos = vec![
            info("r1", "backend", "main", "/rooms/SHOP/SHOP-40/backend"),
            info("r2", "frontend", "develop", "/rooms/SHOP/SHOP-40/frontend"),
            info("r3", "admin", "main", "/rooms/SHOP/SHOP-40/admin"),
        ];
        t
    }

    fn file(path: &str, added: u32, removed: u32) -> ChangedEntry {
        ChangedEntry {
            file: ChangedFile {
                path: path.into(),
                old_path: None,
                status: FileStatus::Modified,
                added,
                removed,
                binary: false,
                size: None,
                old_size: None,
                similarity: None,
            },
            uncommitted: false,
            tags: Vec::new(),
        }
    }

    fn changes(id: &str, name: &str, base: &str, files: Vec<ChangedEntry>) -> RepoChanges {
        let (added, removed) = files
            .iter()
            .fold((0, 0), |(a, r), e| (a + e.file.added, r + e.file.removed));
        RepoChanges {
            repo: id.into(),
            name: name.into(),
            home: false,
            changes: FilesChanges {
                source: FilesSource {
                    key: "SHOP-40".parse::<TicketKey>().unwrap(),
                    from: FilesFrom::Worktree,
                    branch: "otaq/SHOP-40".into(),
                    base_branch: base.into(),
                    base_sha: Some("a1b2c3d".into()),
                    base_short: Some("a1b2c3d".into()),
                },
                files,
                added,
                removed,
            },
        }
    }

    /// backend and frontend changed; admin was only read.
    fn backend_and_frontend() -> TicketRepoChanges {
        TicketRepoChanges {
            key: "SHOP-40".parse::<TicketKey>().unwrap(),
            repos: vec![
                changes(
                    "r1",
                    "backend",
                    "main",
                    vec![
                        file("src/routes/users.ts", 42, 3),
                        file("src/avatars.ts", 116, 0),
                    ],
                ),
                changes(
                    "r2",
                    "frontend",
                    "develop",
                    vec![file("src/Header.tsx", 70, 4)],
                ),
            ],
        }
    }

    #[test]
    fn while_it_works_the_section_lists_only_the_changed_repos_with_their_lines() {
        let t = three_repos(Status::Working);
        let changed = backend_and_frontend();
        let section = section(&t, &Facts { changed: &changed }).expect("a section");
        assert_eq!(section.heading, "Repos \u{b7} changed so far");
        assert_eq!(section.hint.as_deref(), Some(ONLY_READ));
        let rows: Vec<(&str, &str, &str)> = section
            .rows
            .iter()
            .map(|r| (r.name.as_str(), r.files.as_str(), r.status.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("backend", "2 files", "+158 \u{2212}3"),
                ("frontend", "1 file", "+70 \u{2212}4")
            ],
            "admin, only read, isn't listed"
        );
        assert_eq!(section.rows[0].repo, "r1");
        assert!(section.rows.iter().all(|r| r.home.is_none()));
    }

    #[test]
    fn in_review_each_row_says_where_it_merges() {
        let t = three_repos(Status::WaitingForYou);
        let mut changed = backend_and_frontend();
        changed.repos[1].home = true;
        let section = section(&t, &Facts { changed: &changed }).expect("a section");
        assert_eq!(section.heading, "Repos");
        assert_eq!(section.hint, None);
        let statuses: Vec<&str> = section.rows.iter().map(|r| r.status.as_str()).collect();
        assert_eq!(statuses, ["into main", "into develop"]);
        assert_eq!(section.rows[1].home.as_deref(), Some("home"));

        // One changed repo is one row, headed "Repo".
        changed.repos.remove(0);
        let one = super::section(&t, &Facts { changed: &changed }).unwrap();
        assert_eq!(one.heading, "Repo");
        assert_eq!(one.rows.len(), 1);
    }

    #[test]
    fn no_section_before_a_repo_changed_nor_for_one_repo() {
        let t = three_repos(Status::Working);
        let nothing = TicketRepoChanges {
            key: "SHOP-40".parse::<TicketKey>().unwrap(),
            repos: Vec::new(),
        };
        assert_eq!(section(&t, &Facts { changed: &nothing }), None);

        let one = ticket("SHOP-40", "Show the user’s avatar", Status::Working);
        let mut changed = backend_and_frontend();
        changed.repos.truncate(1);
        assert_eq!(section(&one, &Facts { changed: &changed }), None);
        assert_eq!(card_count(&one), None);
    }

    #[test]
    fn the_card_counts_the_changed_repos_from_two() {
        let mut t = three_repos(Status::WaitingForYou);
        assert_eq!(card_count(&t), None);
        t.repos[0].changed = true;
        assert_eq!(card_count(&t), None, "one changed repo: today's card");
        t.repos[1].changed = true;
        assert_eq!(card_count(&t).as_deref(), Some("2 repos"));
    }

    #[test]
    fn changes_name_files_by_repo_and_group_them() {
        let t = three_repos(Status::Working);
        let changed = backend_and_frontend();
        let all = all_changes(&changed).expect("changes");
        let paths: Vec<&str> = all.files.iter().map(|e| e.file.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "backend/src/routes/users.ts",
                "backend/src/avatars.ts",
                "frontend/src/Header.tsx"
            ]
        );
        assert_eq!((all.added, all.removed), (228, 7));
        assert_eq!(
            summary(&changed, &all),
            "3 files \u{b7} +228 \u{2212}7 in 2 repos"
        );
        let rows: Vec<ChangeRow> = all
            .files
            .iter()
            .map(|e| files_tab::change_row(&all.source.key, e))
            .collect();
        let groups = groups(&t, &changed, &rows).expect("groups");
        let shown: Vec<(&str, usize)> = groups
            .groups
            .iter()
            .map(|g| (g.label.as_str(), g.files.len()))
            .collect();
        assert_eq!(shown, [("backend \u{b7} 2", 2), ("frontend \u{b7} 1", 1)]);

        let (repo, rest) = split(&t, "frontend/src/Header.tsx").unwrap();
        assert_eq!((repo.repo.as_str(), rest), ("r2", "src/Header.tsx"));
        assert_eq!(
            split(&t, "backend").map(|(r, p)| (r.name.as_str(), p)),
            Some(("backend", ""))
        );
        assert!(split(&t, "docs/api.md").is_none());
    }

    #[test]
    fn the_tree_opens_on_the_repos_home_first() {
        let mut t = three_repos(Status::Working);
        t.repos[2].worktree = Some("/rooms/SHOP/SHOP-40".into());
        t.repos[2].name = "shop".into();
        t.repos[0].worktree = Some("/rooms/SHOP/SHOP-40/backend".into());
        let rows = top_rows(&t);
        let shown: Vec<(&str, Option<&str>, &str)> = rows
            .iter()
            .map(|r| {
                let node = r.repo.as_ref().unwrap();
                (r.name.as_str(), node.home.as_deref(), node.base.as_str())
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("shop", Some("home"), "main"),
                ("backend", None, "main"),
                ("frontend", None, "develop")
            ]
        );
        assert!(
            rows.iter()
                .all(|r| r.kind == EntryKindView::Folder && r.depth == 0)
        );
    }
}
