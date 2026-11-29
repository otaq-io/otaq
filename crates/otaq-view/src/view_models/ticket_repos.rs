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
//! | Approve & merge preparing every repo (piece 10, E4-A) | `backend · 5 files · preparing…`, then `landing…` |
//! | Landed, all at once | `backend · 5 files · merged into main` |
//! | Rare: some landed, not all (136) | `frontend · 3 files · not landed` with **Retry** |
//! | PRs open (piece 11, PR-1, PR-2) | "Pull requests": `backend · 5 files · PR #12 open` with **Mark closed** and **Mark merged**, `backend · PR #12 merged`, `shop · home · merged locally: no remote`; the header's **Mark all merged** |
//! | Done · partly merged (136, E3-A) | "Pull requests · frontend didn't land": `frontend · PR #31 closed unmerged` with **Follow up on frontend**, then `· followed up in SHOP-47` |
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
use otaq_core::board::project_files::{
    ChangeGroup, FileOwner, ProjectChanges, ProjectCounts, ProjectEntry, ProjectFile, ProjectMatch,
};
use otaq_core::board::tickets::{Ticket, TicketRepoInfo};
use otaq_core::repos::RepoInfo;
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
    /// Approve & merge prepares every changed repo before any lands (tuq 136), then lands them all.
    Preparing,
    /// Merged: every changed repo landed at once; or, rare, some did and the others wait for Retry (136).
    Delivered,
    /// Delivered by PRs (tuq 136): a PR per repo, open until marked, and how each ended once the ticket did. A home
    /// without a remote reads merged locally (134).
    Prs,
}

/// Whether the ticket's PRs are per repo (tuq 136): a several-repo ticket with a PR in any repo. Its Pull requests rows
/// then carry every PR's marks, and the one-repo PR box and the bar's per-PR actions are left out.
pub fn prs_per_repo(ticket: &Ticket) -> bool {
    several(ticket) && ticket.repos.iter().any(|r| r.pr_url.is_some())
}

pub fn phase(ticket: &Ticket) -> Phase {
    use otaq_core::domain::Status;
    if prs_per_repo(ticket)
        && matches!(
            ticket.status,
            Status::PrOpen | Status::Merged | Status::ClosedNotMerged
        )
    {
        Phase::Prs
    } else if crate::view_models::git_progress::repos_words(ticket).is_some() {
        Phase::Preparing
    } else if crate::view_models::card::not_landed(ticket).is_some()
        || (ticket.status == otaq_core::domain::Status::Merged
            && ticket.repos.iter().any(|r| r.landed))
    {
        Phase::Delivered
    } else if files_tab::waits_for_you(ticket) {
        Phase::Review
    } else {
        Phase::Working
    }
}

/// Retry on a repo a partly landed merge left (E4-A5): Approve & merge again, which lands only what is left.
pub const RETRY: &str = "Retry";
pub const PREPARING: &str = "preparing\u{2026}";
pub const LANDING: &str = "landing\u{2026}";
/// A repo whose merge check runs on its prepared commit while the others wait (tuq 137).
pub const MERGE_CHECKING: &str = "merge checking\u{2026}";
/// A repo prepared (and checked), waiting for the others before any lands.
pub const READY: &str = "ready";
pub const NOT_LANDED: &str = "not landed";
/// The PR section's heading once the ticket delivers by PRs (PR-1).
pub const PULL_REQUESTS: &str = "Pull requests";
pub const MARK_MERGED: &str = "Mark merged";
pub const MARK_CLOSED: &str = "Mark closed";
/// The PR section's header button (PR-1): every PR not marked yet, merged.
pub const MARK_ALL_MERGED: &str = "Mark all merged";
/// On a partly merged ticket's repo that didn't land (tuq 136, E3-A1): "Follow up on frontend".
pub const FOLLOW_UP_ON: &str = "Follow up on";
/// That repo once followed up: "PR #31 closed unmerged · followed up in SHOP-47".
pub const FOLLOWED_UP_IN: &str = "followed up in";
/// A home without a remote in a PR delivery (134, DESIGN-AGENT-FOLLOWUP-3 §5).
pub const MERGED_LOCALLY: &str = "merged locally: no remote";
/// Under the PR rows while any is open (PR-1).
pub fn never_watches() -> String {
    format!(
        "{} never watches pull requests. Mark each one when it merges or closes; the ticket ends when every PR is \
         marked.",
        otaq_core::naming::PRODUCT_NAME
    )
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
    /// "Mark all merged" in the PR section's header while a PR is open (tuq 136, PR-1).
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark_all: Option<String>,
    /// "Open all on GitHub ↗" in the PR section's header while a PR is open (PR-1, PR-2): opens every open PR.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_all: Option<OpenAll>,
    /// The line under the PR rows while one is open: Otaq never watches PRs, and a home without a remote merged
    /// locally ("shop has no remote, so it merged locally on Approve.").
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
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
    /// The one plain status: "+158 −3" while it works, "into main" in Review, "merged into main" once landed.
    pub status: String,
    /// "Retry" on a repo a partly landed merge left (tuq 136, E4-A5): the sheet's Retry, which lands what is left.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry: Option<String>,
    /// "Mark merged" and "Mark closed" on a repo whose PR is open (tuq 136, PR-1): that PR only.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark_merged: Option<String>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark_closed: Option<String>,
    /// "Follow up on frontend" on a partly merged ticket's repo whose PR closed (tuq 136, E3-A1), until it is followed
    /// up: files a ticket that starts from that PR's branch.
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow_up: Option<String>,
}

/// The section, or `None`: a one-repo ticket (today's Overview), or one that changed no repo yet.
pub fn section(ticket: &Ticket, facts: &Facts<'_>) -> Option<ReposSection> {
    let changed = &facts.changed.repos;
    let phase = phase(ticket);
    if phase == Phase::Prs {
        return Some(pr_section(ticket, changed));
    }
    // Once landed, the rows stay though the branches went with the Done cleanup (D1-A4).
    let landed_gone: Vec<&TicketRepoInfo> = match phase {
        Phase::Delivered => ticket
            .repos
            .iter()
            .filter(|r| r.landed && !changed.iter().any(|c| c.repo == r.repo))
            .collect(),
        _ => Vec::new(),
    };
    if !several(ticket) || (changed.is_empty() && landed_gone.is_empty()) {
        return None;
    }
    let noun = if changed.len() + landed_gone.len() == 1 {
        REPO
    } else {
        REPOS
    };
    let (heading, hint) = match phase {
        Phase::Working => (
            format!("{noun} \u{b7} {CHANGED_SO_FAR}"),
            Some(ONLY_READ.to_owned()),
        ),
        Phase::Review | Phase::Preparing | Phase::Delivered | Phase::Prs => (noun.to_owned(), None),
    };
    let mut rows: Vec<RepoRow> = changed.iter().map(|r| row(ticket, r, phase)).collect();
    rows.extend(landed_gone.into_iter().map(|r| RepoRow {
        repo: r.repo.clone(),
        name: r.name.clone(),
        home: None,
        files: String::new(),
        status: merged_into(r.base.branch()),
        retry: None,
        mark_merged: None,
        mark_closed: None,
        follow_up: None,
    }));
    Some(ReposSection {
        heading,
        hint,
        rows,
        mark_all: None,
        open_all: None,
        note: None,
    })
}

/// The repos that didn't land once a several-repo ticket's PRs ended mixed (tuq 136): those whose PR was marked
/// closed. Empty for any other ticket.
pub fn not_landed_prs(ticket: &Ticket) -> Vec<&str> {
    if !ticket.flags.partly_merged {
        return Vec::new();
    }
    ticket
        .repos
        .iter()
        .filter(|r| !r.landed && r.pr_state.as_deref() == Some("closed"))
        .map(|r| r.name.as_str())
        .collect()
}

/// "frontend didn't land" (E3-A): the card's note and the PR section's heading end on a partly merged ticket.
pub fn did_not_land(ticket: &Ticket) -> Option<String> {
    let left = not_landed_prs(ticket);
    (!left.is_empty()).then(|| format!("{} didn\u{2019}t land", left.join(", ")))
}

/// The PR section (tuq 136, frames PR-1, PR-2, E3-A): a row per repo delivered, its PR and how it stands, with Mark
/// merged and Mark closed on each open one and Mark all merged in the header; a home without a remote reads merged
/// locally (134). Once the ticket ended mixed, the heading names the repos that didn't land.
fn pr_section(ticket: &Ticket, changed: &[RepoChanges]) -> ReposSection {
    let open = ticket.status == otaq_core::domain::Status::PrOpen;
    let rows: Vec<RepoRow> = ticket
        .repos
        .iter()
        .filter(|r| r.pr_url.is_some() || r.landed || changed.iter().any(|c| c.repo == r.repo))
        .map(|r| {
            let files = changed.iter().find(|c| c.repo == r.repo);
            let pr = |state: &str| match r.pr_number {
                Some(n) => format!("PR #{n} {state}"),
                None => format!("PR {state}"),
            };
            let is_open =
                r.pr_url.is_some() && !r.landed && r.pr_state.as_deref() != Some("closed");
            let status = match () {
                _ if r.landed && r.pr_url.is_none() => MERGED_LOCALLY.to_owned(),
                _ if r.landed => pr("merged"),
                _ if r.pr_state.as_deref() == Some("closed") => match &r.followed_up_in {
                    Some(key) => format!("{} \u{b7} {FOLLOWED_UP_IN} {key}", pr("closed unmerged")),
                    None => pr("closed unmerged"),
                },
                _ if r.pr_url.is_some() => pr("open"),
                _ => format!("into {}", r.base.branch()),
            };
            RepoRow {
                repo: r.repo.clone(),
                name: r.name.clone(),
                home: files.filter(|c| c.home).map(|_| HOME.to_owned()),
                files: files.map_or_else(String::new, |c| files_label(c.changes.files.len())),
                status,
                retry: None,
                mark_merged: (open && is_open).then(|| MARK_MERGED.to_owned()),
                mark_closed: (open && is_open).then(|| MARK_CLOSED.to_owned()),
                follow_up: (not_landed_prs(ticket).contains(&r.name.as_str())
                    && r.followed_up_in.is_none())
                .then(|| format!("{FOLLOW_UP_ON} {}", r.name)),
            }
        })
        .collect();
    let heading = match did_not_land(ticket) {
        Some(left) => format!("{PULL_REQUESTS} \u{b7} {left}"),
        None => PULL_REQUESTS.to_owned(),
    };
    let any_open = rows.iter().any(|r| r.mark_merged.is_some());
    let locally: Vec<&str> = rows
        .iter()
        .filter(|r| r.status == MERGED_LOCALLY)
        .map(|r| r.name.as_str())
        .collect();
    let note = any_open.then(|| match locally.as_slice() {
        [] => never_watches(),
        names => format!(
            "{} {} {} no remote, so {} merged locally on Approve.",
            never_watches(),
            names.join(", "),
            if names.len() == 1 { "has" } else { "have" },
            if names.len() == 1 { "it" } else { "they" },
        ),
    });
    ReposSection {
        heading,
        hint: None,
        rows,
        mark_all: any_open.then(|| MARK_ALL_MERGED.to_owned()),
        open_all: open_all(ticket),
        note,
    }
}

/// The PR section's header button (PR-1, PR-2): every open PR at once in the browser, "Open all on GitHub ↗".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "TicketReposOpenAll")]
pub struct OpenAll {
    pub label: String,
    /// Every open PR's link, in the rows' order.
    pub urls: Vec<String>,
}

/// [`OpenAll`] while any PR is open (reported, not marked); its label names the host when every PR is on one
/// ("Open all on GitHub ↗"), else "Open all PRs ↗".
pub fn open_all(ticket: &Ticket) -> Option<OpenAll> {
    let urls: Vec<String> = ticket
        .repos
        .iter()
        .filter(|r| !r.landed && r.pr_state.as_deref() != Some("closed"))
        .filter_map(|r| r.pr_url.clone())
        .collect();
    if urls.is_empty() {
        return None;
    }
    let mut hosts = urls.iter().map(|u| host_name(u));
    let first = hosts.next().flatten();
    let one_host = first.filter(|h| hosts.all(|other| other == Some(h)));
    let label = match one_host {
        Some(host) => format!("{OPEN_ALL_ON} {host} \u{2197}"),
        None => format!("{OPEN_ALL_PRS} \u{2197}"),
    };
    Some(OpenAll { label, urls })
}

pub const OPEN_ALL_ON: &str = "Open all on";
pub const OPEN_ALL_PRS: &str = "Open all PRs";

/// The PR host a link is on, by name: GitHub, Azure DevOps, GitLab, Bitbucket; `None` for any other.
fn host_name(url: &str) -> Option<&'static str> {
    let host = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split(['/', ':'])
        .next()?
        .rsplit('@')
        .next()?
        .to_ascii_lowercase();
    let on = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    if on("github.com") {
        Some("GitHub")
    } else if on("dev.azure.com") || on("visualstudio.com") {
        Some("Azure DevOps")
    } else if on("gitlab.com") {
        Some("GitLab")
    } else if on("bitbucket.org") {
        Some("Bitbucket")
    } else {
        None
    }
}

fn row(ticket: &Ticket, repo: &RepoChanges, phase: Phase) -> RepoRow {
    let info = ticket.repos.iter().find(|r| r.repo == repo.repo);
    let landed = info.is_some_and(|r| r.landed);
    let base = &repo.changes.source.base_branch;
    let (status, retry) = match phase {
        // Each repo says its own step (tuq 136, E4-A): no order, no count.
        Phase::Preparing if let Some(step) = info.and_then(|r| r.merge_step) => {
            use otaq_core::domain::RepoMergeStep as Step;
            let words = match step {
                Step::Preparing => PREPARING.to_owned(),
                Step::Checking => MERGE_CHECKING.to_owned(),
                Step::Ready => READY.to_owned(),
                Step::Landing => LANDING.to_owned(),
                Step::Landed => merged_into(base),
            };
            (words, None)
        }
        Phase::Preparing | Phase::Delivered if landed => (merged_into(base), None),
        // Retry only while the merge waits for it; while preparing, a repo not landed just isn't being prepared.
        Phase::Delivered => (NOT_LANDED.to_owned(), Some(RETRY.to_owned())),
        Phase::Preparing => (NOT_LANDED.to_owned(), None),
        Phase::Working | Phase::Review | Phase::Prs => (status(repo, phase), None),
    };
    RepoRow {
        repo: repo.repo.clone(),
        name: repo.name.clone(),
        home: repo.home.then(|| HOME.to_owned()),
        files: files_label(repo.changes.files.len()),
        status,
        retry,
        mark_merged: None,
        mark_closed: None,
        follow_up: None,
    }
}

/// "merged into main".
fn merged_into(base: &str) -> String {
    format!("merged into {base}")
}

/// A row's status in `phase`.
pub fn status(repo: &RepoChanges, phase: Phase) -> String {
    match phase {
        Phase::Working => counts(repo.changes.added, repo.changes.removed).unwrap_or_default(),
        Phase::Review | Phase::Preparing => format!("into {}", repo.changes.source.base_branch),
        Phase::Delivered => merged_into(&repo.changes.source.base_branch),
        Phase::Prs => format!("into {}", repo.changes.source.base_branch),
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

/// What each stage run committed in every repo of a several-repo ticket (`files.stages` per repo, tuq 122), as one list:
/// a run's files from every repo it committed in, each named from the room's root (`backend/docs/spec.md`), runs in
/// the order they started. `each` is each repo's name and its stage files.
pub fn stage_files_across(
    each: Vec<(String, otaq_core::board::stage_files::StageFiles)>,
) -> otaq_core::board::stage_files::StageFiles {
    let mut runs: Vec<otaq_core::board::stage_files::RunFiles> = Vec::new();
    for (name, files) in each {
        for run in files.runs {
            let named = run
                .files
                .into_iter()
                .map(|f| otaq_core::board::stage_files::StageFile {
                    path: in_repo(&name, &f.path),
                    ..f
                });
            match runs
                .iter_mut()
                .find(|r| r.stage == run.stage && r.started_at == run.started_at)
            {
                Some(same) => same.files.extend(named),
                None => runs.push(otaq_core::board::stage_files::RunFiles {
                    files: named.collect(),
                    ..run
                }),
            }
        }
    }
    runs.sort_by_key(|r| r.started_at);
    otaq_core::board::stage_files::StageFiles { runs }
}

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

/// The Files tab's source line with several repos shown: "otaq/SHOP-40 · from main" while every repo is on one base;
/// with different bases (main, develop) the "from …" is left out, since each repo's row names its own base (D6-3).
pub fn source_view(
    ticket: &Ticket,
    source: &otaq_core::board::files::FilesSource,
) -> files_tab::SourceView {
    let mut view = files_tab::source_view(source);
    let one_base = ticket
        .repos
        .iter()
        .all(|r| r.base.branch() == source.base_branch);
    match source.from {
        _ if one_base => {}
        // Not started, the repos on different bases: no one repo's base stands for them all.
        otaq_core::board::files::FilesFrom::Base => view.title = BASE_BRANCHES.to_owned(),
        _ => view.subtitle = source.branch.clone(),
    }
    view
}

/// The source of a several-repo ticket not started yet whose repos have different bases.
pub const BASE_BRANCHES: &str = "Each repo\u{2019}s base branch";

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
        // One repo shown: against its own base, as a one-repo ticket's line says it.
        1 => format!(
            " in {} against {}",
            changed.repos[0].name, changed.repos[0].changes.source.base_branch
        ),
        n => format!(" in {n} repos"),
    });
    out
}

// ---- The project Files view ----
//
// A several-repo project's Files view names a file the same way: `backend/src/users.ts`. Its tree opens on the
// project's repos (home first, each with its base, D6-3), each repo opening on its own base with the tickets' changes
// in it; the desktop splits the repo off a path ([`project_split`]) to ask the service with the repo's id.

/// Whether the project has several repos.
pub fn several_in_project(repos: &[RepoInfo]) -> bool {
    repos.len() > 1
}

/// The repos at the top of the project's tree: the home first, then the project's order, each with its base.
pub fn project_top_rows(repos: &[RepoInfo]) -> Vec<TreeRow> {
    let mut sorted: Vec<&RepoInfo> = repos.iter().collect();
    sorted.sort_by_key(|r| !r.home);
    sorted
        .into_iter()
        .map(|r| repo_row(&r.name, r.home, &r.base_branch))
        .collect()
}

fn repo_row(name: &str, home: bool, base: &str) -> TreeRow {
    TreeRow {
        name: name.to_owned(),
        path: name.to_owned(),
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
            home: home.then(|| HOME.to_owned()),
            base: base.to_owned(),
        }),
    }
}

/// The project's repo a path names, and the path inside it.
pub fn project_split<'a>(repos: &'a [RepoInfo], path: &'a str) -> Option<(&'a RepoInfo, &'a str)> {
    let (name, rest) = path.split_once('/').unwrap_or((path, ""));
    let repo = repos.iter().find(|r| r.name == name)?;
    Some((repo, rest))
}

/// The top folders of rows built from paths named across repos (the Changed filters): each repo's, marked as its
/// repo (badge and base), the home's first.
pub fn mark_repo_rows(repos: &[RepoInfo], rows: Vec<TreeRow>) -> Vec<TreeRow> {
    rows.into_iter()
        .map(|mut row| {
            if row.depth == 0
                && row.kind == EntryKindView::Folder
                && let Some(repo) = repos.iter().find(|r| r.name == row.path)
            {
                row.repo = Some(RepoNode {
                    home: repo.home.then(|| HOME.to_owned()),
                    base: repo.base_branch.clone(),
                });
            }
            row
        })
        .collect()
}

fn owner_in(name: &str, owner: &FileOwner) -> FileOwner {
    let mut owner = owner.clone();
    owner.file.path = in_repo(name, &owner.file.path);
    owner.file.old_path = owner.file.old_path.as_deref().map(|p| in_repo(name, p));
    owner
}

/// A folder's entries of repo `name` in the project view, named across repos.
pub fn project_entries_in(name: &str, entries: &[ProjectEntry]) -> Vec<ProjectEntry> {
    entries
        .iter()
        .map(|e| ProjectEntry {
            path: in_repo(name, &e.path),
            owners: e.owners.iter().map(|o| owner_in(name, o)).collect(),
            ..e.clone()
        })
        .collect()
}

/// Search matches of repo `name` in the project view, named across repos: the repo leads the folder.
pub fn project_matches_in(name: &str, matches: &[ProjectMatch]) -> Vec<ProjectMatch> {
    let offset = u32::try_from(name.chars().count() + 1).unwrap_or(0);
    matches
        .iter()
        .map(|m| ProjectMatch {
            path: in_repo(name, &m.path),
            folder: in_repo(name, &m.folder),
            hit: [m.hit[0] + offset, m.hit[1] + offset],
            owners: m.owners.iter().map(|o| owner_in(name, o)).collect(),
            ..m.clone()
        })
        .collect()
}

/// A file of repo `name` as the project view reads it, named across repos (its diff too).
pub fn project_file_in(name: &str, mut file: ProjectFile) -> ProjectFile {
    file.path = in_repo(name, &file.path);
    file.owners = file.owners.iter().map(|o| owner_in(name, o)).collect();
    if let Some(diff) = &mut file.diff {
        diff.file.path = in_repo(name, &diff.file.path);
    }
    file
}

/// Every repo's changes in one, grouped by ticket: a ticket changing two repos is one group with both repos' files,
/// named across repos; the counts add up. `None` without any repo.
pub fn project_changes(mut per_repo: Vec<(String, ProjectChanges)>) -> Option<ProjectChanges> {
    if per_repo.is_empty() {
        return None;
    }
    let source = per_repo[0].1.source.clone();
    let mut groups: Vec<ChangeGroup> = Vec::new();
    let mut counts = ProjectCounts::default();
    for (name, changes) in per_repo.drain(..) {
        let c = changes.counts;
        counts.changed += c.changed;
        counts.needs_you += c.needs_you;
        counts.same_file += c.same_file;
        for group in changes.groups {
            let files: Vec<ChangedEntry> = group.files.iter().map(|e| entry_in(&name, e)).collect();
            match groups.iter_mut().find(|g| g.ticket.key == group.ticket.key) {
                Some(found) => {
                    found.ticket.files += group.ticket.files;
                    found.ticket.added += group.ticket.added;
                    found.ticket.removed += group.ticket.removed;
                    found.files.extend(files);
                }
                None => groups.push(ChangeGroup {
                    ticket: group.ticket,
                    files,
                }),
            }
        }
    }
    counts.tickets = u32::try_from(groups.len()).unwrap_or(u32::MAX);
    counts.needs_you_tickets =
        u32::try_from(groups.iter().filter(|g| g.ticket.needs_you).count()).unwrap_or(u32::MAX);
    Some(ProjectChanges {
        source,
        groups,
        counts,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Where a ticket's work goes, and its branches, across repos whose bases or branch names may differ

/// The repos a ticket delivers: those it changed, as the board read them from git; else those that landed (a merged
/// ticket); else every repo (unread, or nothing changed yet).
fn delivered(ticket: &Ticket) -> Vec<&TicketRepoInfo> {
    let changed: Vec<&TicketRepoInfo> = ticket.repos.iter().filter(|r| r.changed).collect();
    if !changed.is_empty() {
        return changed;
    }
    let landed: Vec<&TicketRepoInfo> = ticket.repos.iter().filter(|r| r.landed).collect();
    if !landed.is_empty() {
        return landed;
    }
    ticket.repos.iter().collect()
}

/// Each base the repos merge into, once, in the repos' order, with the repos merging into it.
fn by_base<'a>(
    repos: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<(&'a str, Vec<&'a str>)> {
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    for (name, base) in repos {
        match out.iter_mut().find(|(b, _)| *b == base) {
            Some((_, names)) => names.push(name),
            None => out.push((base, vec![name])),
        }
    }
    out
}

/// The branch the ticket's repos all merge into, when they share one (always for one repo).
pub fn one_target(ticket: &Ticket) -> Option<&str> {
    match by_base(
        delivered(ticket)
            .iter()
            .map(|r| (r.name.as_str(), r.base.branch())),
    )
    .as_slice()
    {
        [] => Some(""),
        [(base, _)] => Some(base),
        _ => None,
    }
}

/// The base every repo of the ticket shares, changed or not (always for one repo): what it starts from.
pub fn one_target_of_all(ticket: &Ticket) -> Option<&str> {
    match by_base(
        ticket
            .repos
            .iter()
            .map(|r| (r.name.as_str(), r.base.branch())),
    )
    .as_slice()
    {
        [] => Some(""),
        [(base, _)] => Some(base),
        _ => None,
    }
}

/// Where the ticket's work goes, short, for a card or a queue line: the one base ("main"), else each base once ("main
/// and develop").
pub fn targets_short(ticket: &Ticket) -> String {
    match one_target(ticket) {
        Some(base) => base.to_owned(),
        None => {
            let bases = by_base(
                delivered(ticket)
                    .iter()
                    .map(|r| (r.name.as_str(), r.base.branch())),
            );
            crate::view_models::agent_tools_page::and_list(
                &bases.iter().map(|(b, _)| *b).collect::<Vec<_>>(),
            )
        }
    }
}

/// "into main", or with repos on different bases "into main and develop": [`targets_short`] after "into".
pub fn into_short(ticket: &Ticket) -> String {
    format!("into {}", targets_short(ticket))
}

/// Where the ticket's work goes, in full, for the sheet and dialogs: "into main" while every repo shares its base;
/// else each base with its repos, as the merge's own targets line words them ([`otaq_core::board::merge::targets_line`]):
/// "into main in backend, develop in frontend", "into main in backend and api, develop in frontend".
pub fn into_each(ticket: &Ticket) -> String {
    if let Some(base) = one_target(ticket) {
        return format!("into {base}");
    }
    repos_into(
        delivered(ticket)
            .iter()
            .map(|r| (r.name.as_str(), r.base.branch())),
    )
}

/// "into main in backend and api, develop in frontend": `(repo, base)` pairs grouped by base, in the merge's own words
/// ([`otaq_core::board::merge::targets_line`]), so a label and the merge never word one target two ways.
pub fn repos_into<'a>(repos: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let pairs: Vec<(&str, &str)> = repos.into_iter().collect();
    format!("into {}", otaq_core::board::merge::targets_line(&pairs))
}

/// Repos by name, grouped by base, with `word` before each base: "backend and api on main, frontend on develop".
pub fn repos_by_base<'a>(
    repos: impl IntoIterator<Item = (&'a str, &'a str)>,
    word: &str,
) -> String {
    by_base(repos)
        .iter()
        .map(|(base, names)| {
            format!(
                "{} {word} {base}",
                crate::view_models::agent_tools_page::and_list(names)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where a project's work goes: "into main" while its repos share a base, else each base with its repos ("into
/// main in backend, develop in frontend").
pub fn project_into(repos: &[RepoInfo]) -> String {
    match by_base(
        repos
            .iter()
            .map(|r| (r.name.as_str(), r.base_branch.as_str())),
    )
    .as_slice()
    {
        [] => String::new(),
        [(base, _)] => format!("into {base}"),
        _ => repos_into(
            repos
                .iter()
                .map(|r| (r.name.as_str(), r.base_branch.as_str())),
        ),
    }
}

/// A project's base branches, short, for a chip or a line: the one its repos share ("main"), else each once ("main and
/// develop").
pub fn project_bases_short(repos: &[RepoInfo]) -> String {
    let bases = by_base(
        repos
            .iter()
            .map(|r| (r.name.as_str(), r.base_branch.as_str())),
    );
    crate::view_models::agent_tools_page::and_list(
        &bases.iter().map(|(b, _)| *b).collect::<Vec<_>>(),
    )
}

/// Each repo's own base in a several-repo project, by repo id (137): what the cards compare each ticket repo's base
/// with ([`crate::view_models::card::CardExtras::project_bases`]). Empty for one repo.
pub fn repo_bases(repos: &[RepoInfo]) -> Vec<(String, String)> {
    match repos.len() {
        0 | 1 => Vec::new(),
        _ => repos
            .iter()
            .map(|r| (r.id.clone(), r.base_branch.clone()))
            .collect(),
    }
}

/// The base a project's repos share, if they do (always for one repo).
pub fn project_one_base(repos: &[RepoInfo]) -> Option<&str> {
    match by_base(
        repos
            .iter()
            .map(|r| (r.name.as_str(), r.base_branch.as_str())),
    )
    .as_slice()
    {
        [(base, _)] => Some(base),
        _ => None,
    }
}

/// The ticket's branch: the one name every repo uses ("otaq/SHOP-18"), else each repo's own, grouped ("backend
/// otaq/SHOP-18, frontend otaq/SHOP-18-2", when a repo already had that name). `None` before it has one.
pub fn branches_line(ticket: &Ticket) -> Option<String> {
    let named: Vec<(&str, &str)> = ticket
        .repos
        .iter()
        .filter_map(|r| Some((r.name.as_str(), r.branch.as_deref()?)))
        .collect();
    match by_base(named.iter().copied()).as_slice() {
        [] => None,
        [(branch, _)] => Some((*branch).to_owned()),
        several => Some(
            several
                .iter()
                .map(|(branch, names)| {
                    format!(
                        "{} {branch}",
                        crate::view_models::agent_tools_page::and_list(names)
                    )
                })
                .collect::<Vec<_>>()
                .join(", "),
        ),
    }
}

/// The ticket's branch with where it goes, for a PR or a line under a heading: "otaq/SHOP-18 → main"; with repos
/// apart, each repo's: "backend otaq/SHOP-18 → main, frontend otaq/SHOP-18-2 → develop".
pub fn branch_arrows(ticket: &Ticket, branch: &str) -> String {
    let same_branch = branches_line(ticket).is_none_or(|b| b == branch);
    match one_target(ticket) {
        Some(base) if same_branch => format!("{branch} \u{2192} {base}"),
        _ => delivered(ticket)
            .iter()
            .map(|r| {
                format!(
                    "{} {} \u{2192} {}",
                    r.name,
                    r.branch.as_deref().unwrap_or(branch),
                    r.base.branch()
                )
            })
            .collect::<Vec<_>>()
            .join(", "),
    }
}

#[cfg(test)]
mod tests {
    use otaq_core::board::files::{FilesFrom, FilesSource};
    use otaq_core::board::tickets::Base;
    use otaq_core::domain::{Status, TicketKey};
    use otaq_core::git::diff::{ChangedFile, FileStatus};
    use otaq_core::naming;

    use super::*;
    use crate::view_models::card_fixtures::ticket;

    /// tuq 122: a planning check reads what each stage committed in every repo, named from the room's root, one run
    /// once however many repos it committed in.
    #[test]
    fn stage_files_of_every_repo_make_one_list() {
        use otaq_core::board::stage_files::{RunFiles, StageFile, StageFiles};
        let run = |stage: &str, at: i64, paths: &[&str]| RunFiles {
            stage: stage.into(),
            started_at: at,
            files: paths
                .iter()
                .map(|p| StageFile {
                    path: (*p).into(),
                    status: FileStatus::Added,
                })
                .collect(),
        };
        let all = stage_files_across(vec![
            (
                "backend".into(),
                StageFiles {
                    runs: vec![
                        run("spec", 10, &["docs/spec.md"]),
                        run("dev", 30, &["api.rs"]),
                    ],
                },
            ),
            (
                "frontend".into(),
                StageFiles {
                    runs: vec![run("spec", 10, &["docs/ui.md"])],
                },
            ),
        ]);
        let shown: Vec<(&str, Vec<&str>)> = all
            .runs
            .iter()
            .map(|r| {
                (
                    r.stage.as_str(),
                    r.files.iter().map(|f| f.path.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("spec", vec!["backend/docs/spec.md", "frontend/docs/ui.md"]),
                ("dev", vec!["backend/api.rs"]),
            ]
        );
    }

    fn info(id: &str, name: &str, base: &str, worktree: &str) -> TicketRepoInfo {
        TicketRepoInfo {
            repo: id.into(),
            name: name.into(),
            base: Base::Branch(base.into()),
            branch: Some(naming::branch("SHOP-40")),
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
                    branch: naming::branch("SHOP-40"),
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
            outside: Default::default(),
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

    /// Approve & merge across repos (tuq 136, E4-A): every changed repo reads "preparing…", then "landing…", and once
    /// Done "merged into …" on every row at once, still after the Done cleanup took the branches.
    #[test]
    fn approve_and_merge_prepares_every_repo_then_all_read_merged() {
        use otaq_core::domain::{GitOperation, GitProgress};
        use otaq_core::git::GitStep;
        let mut t = three_repos(Status::WaitingForYou);
        t.repos[0].merge_step = Some(otaq_core::domain::RepoMergeStep::Preparing);
        t.repos[1].merge_step = Some(otaq_core::domain::RepoMergeStep::Preparing);
        t.flags.git = Some(GitProgress {
            operation: GitOperation::Merge,
            target: "main".into(),
            step: Some(GitStep::Squash),
            earlier: Vec::new(),
            hook: None,
        });
        let changed = backend_and_frontend();
        let statuses = |t: &Ticket, changed: &TicketRepoChanges| -> Vec<(String, String)> {
            section(t, &Facts { changed })
                .unwrap()
                .rows
                .into_iter()
                .map(|r| (r.name, r.status))
                .collect()
        };
        assert_eq!(phase(&t), Phase::Preparing);
        assert_eq!(
            statuses(&t, &changed),
            [
                ("backend".into(), PREPARING.into()),
                ("frontend".into(), PREPARING.into())
            ]
        );
        t.flags.git.as_mut().unwrap().step = Some(GitStep::MoveTarget);
        t.repos[0].merge_step = Some(otaq_core::domain::RepoMergeStep::Landing);
        assert_eq!(statuses(&t, &changed)[0].1, LANDING);

        // Done: every repo landed at once.
        let mut done = three_repos(Status::Merged);
        done.repos[0].landed = true;
        done.repos[1].landed = true;
        assert_eq!(
            statuses(&done, &changed),
            [
                ("backend".into(), "merged into main".into()),
                ("frontend".into(), "merged into develop".into())
            ]
        );
        // The branches are gone with the Done cleanup: the landed repos still read so.
        let gone = TicketRepoChanges {
            key: "SHOP-40".parse::<TicketKey>().unwrap(),
            repos: Vec::new(),
            outside: Default::default(),
        };
        let rows = section(&done, &Facts { changed: &gone }).unwrap().rows;
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.files.as_str(), r.status.as_str()))
                .collect::<Vec<_>>(),
            [
                ("backend", "", "merged into main"),
                ("frontend", "", "merged into develop")
            ]
        );
        assert!(rows.iter().all(|r| r.retry.is_none()));
    }

    /// Rare (E4-A5): backend landed, frontend didn't. frontend's row reads "not landed" with Retry; no order, no count.
    #[test]
    fn a_partly_landed_merge_offers_retry_on_the_repo_left() {
        let mut t = three_repos(Status::WaitingForYou);
        t.repos[0].landed = true;
        t.auto_merge_stop = Some(otaq_core::domain::AutoMergeStop::PartlyLanded);
        t.signal = Some(otaq_core::board::tickets::AgentSignal {
            text: Some(
                "frontend didn\u{2019}t land: develop moved between preparing and landing. Retry lands what\u{2019}s \
                 left."
                    .into(),
            ),
            ..Default::default()
        });
        let changed = backend_and_frontend();
        assert_eq!(phase(&t), Phase::Delivered);
        let rows = section(&t, &Facts { changed: &changed }).unwrap().rows;
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.status.as_str(), r.retry.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("backend", "merged into main", None),
                ("frontend", NOT_LANDED, Some(RETRY))
            ]
        );
        assert_eq!(
            crate::view_models::card::partly_landed_line(&t).as_deref(),
            Some("Needs you \u{b7} frontend didn\u{2019}t land")
        );
        assert_eq!(
            crate::view_models::sheet_actions::all_buttons(&t)
                .first()
                .map(|(a, _)| *a),
            Some(crate::view_models::sheet_actions::Action::RetryLanding)
        );
    }

    /// SHOP-40 delivered by PRs (tuq 136, 134): backend's and frontend's PRs open, the home shop merged locally.
    fn with_prs(status: Status) -> (Ticket, TicketRepoChanges) {
        let mut t = three_repos(status);
        t.repos[2] = info("r0", "shop", "main", "/rooms/SHOP/SHOP-40");
        t.repos.rotate_right(1);
        for (i, n) in [(1, 12), (2, 31)] {
            let r = &mut t.repos[i];
            r.pr_url = Some(format!("https://github.com/shop/{}/pull/{n}", r.name));
            r.pr_number = Some(n);
            r.pr_state = Some("open".into());
        }
        t.repos[0].landed = true;
        t.flags.pr_number = Some(12);
        let mut changed = backend_and_frontend();
        let mut home = changes("r0", "shop", "main", vec![file("docs/api.md", 12, 0)]);
        home.home = true;
        changed.repos.insert(0, home);
        (t, changed)
    }

    fn pr_rows(section: &ReposSection) -> Vec<(&str, &str, &str, bool)> {
        section
            .rows
            .iter()
            .map(|r| {
                let marks = r.mark_merged.as_deref() == Some(MARK_MERGED)
                    && r.mark_closed.as_deref() == Some(MARK_CLOSED);
                (r.name.as_str(), r.files.as_str(), r.status.as_str(), marks)
            })
            .collect()
    }

    /// PR-1, PR-2: "Pull requests", each open PR with Mark closed and Mark merged, the home merged locally with no
    /// marks, Mark all merged in the header and the note under the rows; the card counts the PRs open, never "1 of 2".
    #[test]
    fn each_open_pr_row_has_its_marks_and_the_home_merged_locally() {
        let (mut t, changed) = with_prs(Status::PrOpen);
        assert_eq!(phase(&t), Phase::Prs);
        let s = section(&t, &Facts { changed: &changed }).unwrap();
        assert_eq!(s.heading, PULL_REQUESTS);
        assert_eq!(
            pr_rows(&s),
            [
                ("shop", "1 file", MERGED_LOCALLY, false),
                ("backend", "2 files", "PR #12 open", true),
                ("frontend", "1 file", "PR #31 open", true),
            ]
        );
        assert_eq!(s.rows[0].home.as_deref(), Some(HOME));
        assert_eq!(s.mark_all.as_deref(), Some(MARK_ALL_MERGED));
        assert_eq!(
            s.note,
            Some(format!(
                "{} never watches pull requests. Mark each one when it merges or closes; the ticket ends when every \
                 PR is marked. shop has no remote, so it merged locally on Approve.",
                naming::PRODUCT_NAME
            ))
        );
        let card = |t: &Ticket| {
            crate::view_models::card_line::words(t, t.status, &Default::default(), false)
                .unwrap()
                .line
                .text
        };
        assert_eq!(card(&t), "2 PRs open");
        assert_eq!(
            crate::view_models::card_line::action(t.status, &t, None).map(|a| a.label.into_owned()),
            Some(MARK_ALL_MERGED.to_owned())
        );

        // backend marked merged (PR-2): its row keeps no marks; the card names the PR left.
        t.repos[1].landed = true;
        t.repos[1].pr_state = Some("merged".into());
        let s = section(&t, &Facts { changed: &changed }).unwrap();
        assert_eq!(
            pr_rows(&s)[1],
            ("backend", "2 files", "PR #12 merged", false)
        );
        assert!(pr_rows(&s)[2].3);
        assert_eq!(card(&t), "PR #31 open");
        assert!(!card(&t).contains(" of "));
    }

    /// E3-A: once the last PR is marked closed the ticket is Done · partly merged, amber on its card and its pill, the
    /// card's note and the section's heading naming the repo that didn't land, no marks left.
    #[test]
    fn a_partly_merged_ticket_says_which_repo_did_not_land() {
        let (mut t, changed) = with_prs(Status::Merged);
        t.repos[1].landed = true;
        t.repos[1].pr_state = Some("merged".into());
        t.repos[2].pr_state = Some("closed".into());
        t.flags.partly_merged = true;
        let s = section(&t, &Facts { changed: &changed }).unwrap();
        assert_eq!(
            s.heading,
            "Pull requests \u{b7} frontend didn\u{2019}t land"
        );
        assert_eq!(
            pr_rows(&s),
            [
                ("shop", "1 file", MERGED_LOCALLY, false),
                ("backend", "2 files", "PR #12 merged", false),
                ("frontend", "1 file", "PR #31 closed unmerged", false),
            ]
        );
        assert_eq!(s.mark_all, None);
        assert_eq!(s.note, None);
        // The rows stay once the Done cleanup took the worktrees.
        let gone = TicketRepoChanges {
            repos: Vec::new(),
            ..changed.clone()
        };
        assert_eq!(
            section(&t, &Facts { changed: &gone }).unwrap().rows.len(),
            3
        );

        let words =
            crate::view_models::card_line::words(&t, t.status, &Default::default(), false).unwrap();
        assert_eq!(words.line.text, "Done \u{b7} partly merged");
        assert_eq!(words.line.tone, crate::view_models::card::Tone::Warning);
        assert_eq!(
            crate::view_models::card_line::note(&t, &Default::default()).map(|n| n.text),
            Some("frontend didn\u{2019}t land".to_owned())
        );
        let pill = crate::view_models::status::PillView::of_ticket(&t);
        assert_eq!(pill.label, "Done \u{b7} partly merged");
        assert_eq!(pill.palette, crate::theme::Palette::Paused);
    }

    /// E3-A1 (tuq 136): Follow up on frontend shows only on the partly merged ticket's repo that didn't land, until it
    /// is followed up; a ticket whose PRs all closed, or one still open, has none.
    #[test]
    fn follow_up_shows_only_on_a_partly_merged_tickets_closed_repo() {
        let (mut t, changed) = with_prs(Status::Merged);
        t.repos[1].landed = true;
        t.repos[1].pr_state = Some("merged".into());
        t.repos[2].pr_state = Some("closed".into());
        let follow_ups = |t: &Ticket| {
            section(t, &Facts { changed: &changed })
                .unwrap()
                .rows
                .into_iter()
                .filter_map(|r| r.follow_up.map(|f| (r.name, f)))
                .collect::<Vec<_>>()
        };
        // Not partly merged: no button.
        assert!(follow_ups(&t).is_empty());
        t.flags.partly_merged = true;
        assert_eq!(
            follow_ups(&t),
            [("frontend".to_owned(), "Follow up on frontend".to_owned())]
        );
        // Followed up: the row names the ticket, the button is gone.
        t.repos[2].followed_up_in = Some("SHOP-47".into());
        assert!(follow_ups(&t).is_empty());
        let s = section(&t, &Facts { changed: &changed }).unwrap();
        assert_eq!(
            s.rows[2].status,
            "PR #31 closed unmerged \u{b7} followed up in SHOP-47"
        );
        // Still open: none either.
        let (open, changed) = with_prs(Status::PrOpen);
        let s = section(&open, &Facts { changed: &changed }).unwrap();
        assert!(s.rows.iter().all(|r| r.follow_up.is_none()));
    }

    #[test]
    fn no_section_before_a_repo_changed_nor_for_one_repo() {
        let t = three_repos(Status::Working);
        let nothing = TicketRepoChanges {
            key: "SHOP-40".parse::<TicketKey>().unwrap(),
            repos: Vec::new(),
            outside: Default::default(),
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

    #[test]
    fn the_source_line_drops_its_base_when_the_repos_have_different_ones() {
        let mut t = three_repos(Status::Working);
        let source = backend_and_frontend().repos[0].changes.source.clone();
        assert_eq!(
            source_view(&t, &source).subtitle,
            naming::branch("SHOP-40"),
            "main and develop"
        );
        for r in &mut t.repos {
            r.base = Base::Branch("main".into());
        }
        assert_eq!(
            source_view(&t, &source).subtitle,
            format!("{} \u{b7} from main", naming::branch("SHOP-40")),
            "one base for every repo"
        );
    }

    fn repo_info(id: &str, name: &str, base: &str, home: bool) -> RepoInfo {
        RepoInfo {
            id: id.into(),
            name: name.into(),
            path: format!("/code/{name}"),
            base_branch: base.into(),
            home,
            ..Default::default()
        }
    }

    fn project_changes_of(key: &str, files: &[&str]) -> ProjectChanges {
        use otaq_core::board::project_files::{OwnerTicket, ProjectSource};
        ProjectChanges {
            source: ProjectSource {
                project: "SHOP".into(),
                base_branch: "main".into(),
                base_sha: "a1b2c3d".into(),
                base_short: "a1b2c3d".into(),
                worktree: None,
                main_folder: false,
            },
            groups: vec![ChangeGroup {
                ticket: OwnerTicket {
                    key: key.parse().unwrap(),
                    title: "Avatar".into(),
                    status: Status::Working,
                    stage: None,
                    from: FilesFrom::Worktree,
                    branch: naming::branch(key),
                    base_branch: "main".into(),
                    other_base: false,
                    needs_you: false,
                    files: u32::try_from(files.len()).unwrap(),
                    added: 1,
                    removed: 0,
                },
                files: files.iter().map(|p| file(p, 1, 0)).collect(),
            }],
            counts: ProjectCounts {
                tickets: 1,
                changed: u32::try_from(files.len()).unwrap(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn the_project_view_opens_on_its_repos_and_names_files_by_repo() {
        let repos = vec![
            repo_info("r1", "backend", "main", false),
            repo_info("r2", "frontend", "develop", false),
            repo_info("r0", "shop", "main", true),
        ];
        assert!(several_in_project(&repos));
        assert!(!several_in_project(&repos[..1]));
        let top: Vec<(String, Option<String>, String)> = project_top_rows(&repos)
            .into_iter()
            .map(|r| {
                let node = r.repo.unwrap();
                (r.name, node.home, node.base)
            })
            .collect();
        assert_eq!(
            top,
            [
                (
                    "shop".to_owned(),
                    Some("home".to_owned()),
                    "main".to_owned()
                ),
                ("backend".to_owned(), None, "main".to_owned()),
                ("frontend".to_owned(), None, "develop".to_owned()),
            ]
        );
        let (repo, rest) = project_split(&repos, "frontend/src/Header.tsx").unwrap();
        assert_eq!((repo.id.as_str(), rest), ("r2", "src/Header.tsx"));
        assert!(project_split(&repos, "admin/x").is_none());

        // SHOP-40 changes backend and frontend: one group with both repos' files, the counts added up.
        let merged = project_changes(vec![
            (
                "backend".into(),
                project_changes_of("SHOP-40", &["src/avatar.ts"]),
            ),
            (
                "frontend".into(),
                project_changes_of("SHOP-40", &["src/Header.tsx"]),
            ),
            (
                "shop".into(),
                ProjectChanges {
                    groups: Vec::new(),
                    counts: ProjectCounts::default(),
                    ..project_changes_of("SHOP-40", &[])
                },
            ),
        ])
        .unwrap();
        assert_eq!(merged.groups.len(), 1);
        let paths: Vec<&str> = merged.groups[0]
            .files
            .iter()
            .map(|e| e.file.path.as_str())
            .collect();
        assert_eq!(paths, ["backend/src/avatar.ts", "frontend/src/Header.tsx"]);
        assert_eq!(merged.groups[0].ticket.files, 2);
        assert_eq!((merged.counts.tickets, merged.counts.changed), (1, 2));

        // The Changed filter's tree: each repo a folder at the top, marked as its repo.
        let rows = mark_repo_rows(
            &repos,
            crate::view_models::files_view::changed_rows(
                &merged,
                crate::view_models::files_view::Filter::Changed,
            ),
        );
        let top: Vec<&str> = rows
            .iter()
            .filter(|r| r.depth == 0)
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(top, ["backend", "frontend"]);
        assert!(
            rows.iter()
                .filter(|r| r.depth == 0)
                .all(|r| r.repo.is_some())
        );
        assert!(
            rows.iter()
                .filter(|r| r.depth > 0)
                .all(|r| r.repo.is_none())
        );
    }

    /// Several repos' PRs (tuq 136): no one-repo PR box, no per-PR actions in the bar (Send back with PR comments
    /// stays), and the card's flag counts the PRs open as its line does, then names the one left. A one-repo PR keeps
    /// today's box, bar and flag.
    #[test]
    fn several_prs_have_no_one_repo_pr_box_or_bar_actions() {
        use crate::view_models::sheet_actions::{Action, Look, all_buttons};
        let flag = |t: &Ticket| {
            crate::view_models::card::CardViewModel::from(t, &Default::default(), 0)
                .flag
                .map(|f| f.label)
        };
        let (mut t, _) = with_prs(Status::PrOpen);
        assert!(prs_per_repo(&t));
        assert_eq!(crate::view_models::pr_page::open_box(&t, 0), None);
        assert_eq!(all_buttons(&t), [(Action::SendBackPr, Look::Secondary)]);
        assert_eq!(flag(&t).as_deref(), Some("2 PRs open"));
        t.repos[1].landed = true;
        t.repos[1].pr_state = Some("merged".into());
        assert_eq!(flag(&t).as_deref(), Some("PR #31 open"));

        let mut one = ticket("SHOP-26", "Add sitemap", Status::PrOpen);
        one.flags.pr_number = Some(481);
        one.repos[0].pr_url = Some("https://github.com/acme/shop-web/pull/481".into());
        assert!(!prs_per_repo(&one));
        assert!(crate::view_models::pr_page::open_box(&one, 0).is_some());
        assert_eq!(all_buttons(&one).len(), 4);
        assert_eq!(flag(&one).as_deref(), Some("PR #481 open"));
    }

    /// Each repo's row says its own step of Approve & merge (tuq 136, E4-A): preparing, merge checking, ready,
    /// landing, then merged into its own base; still no order and no count.
    #[test]
    fn each_repo_row_says_its_own_merge_step() {
        use otaq_core::domain::RepoMergeStep as Step;
        use otaq_core::domain::{GitOperation, GitProgress};
        let mut t = three_repos(Status::WaitingForYou);
        t.flags.git = Some(GitProgress {
            operation: GitOperation::Merge,
            target: "main in backend, develop in frontend".into(),
            step: Some(otaq_core::git::GitStep::MergeCheck),
            earlier: Vec::new(),
            hook: None,
        });
        let changed = backend_and_frontend();
        let statuses = |t: &Ticket| -> Vec<String> {
            section(t, &Facts { changed: &changed })
                .unwrap()
                .rows
                .into_iter()
                .map(|r| r.status)
                .collect()
        };
        for (back, front, words) in [
            (Step::Preparing, Step::Preparing, [PREPARING, PREPARING]),
            (Step::Ready, Step::Preparing, [READY, PREPARING]),
            (Step::Ready, Step::Checking, [READY, MERGE_CHECKING]),
            (Step::Landing, Step::Ready, [LANDING, READY]),
        ] {
            t.repos[0].merge_step = Some(back);
            t.repos[1].merge_step = Some(front);
            assert_eq!(phase(&t), Phase::Preparing);
            assert_eq!(statuses(&t), words.map(str::to_owned));
        }
        t.repos[0].merge_step = Some(Step::Landed);
        t.repos[1].merge_step = Some(Step::Landed);
        assert_eq!(statuses(&t), ["merged into main", "merged into develop"]);
        let all = statuses(&t).join(" ");
        assert!(!all.contains(" of "), "no count: {all}");
    }

    /// PR-1, PR-2: "Open all on GitHub ↗" in the PR section's header opens every PR still open; none once every PR is
    /// marked; another host is named, a mix of hosts isn't.
    #[test]
    fn open_all_opens_every_open_pr() {
        let (mut t, changed) = with_prs(Status::PrOpen);
        let s = section(&t, &Facts { changed: &changed }).unwrap();
        let open = s.open_all.expect("open all");
        assert_eq!(open.label, "Open all on GitHub \u{2197}");
        assert_eq!(
            open.urls,
            [
                "https://github.com/shop/backend/pull/12",
                "https://github.com/shop/frontend/pull/31"
            ]
        );
        // One marked merged: only the other is open.
        t.repos[1].landed = true;
        let s = section(&t, &Facts { changed: &changed }).unwrap();
        assert_eq!(
            s.open_all.unwrap().urls,
            ["https://github.com/shop/frontend/pull/31"]
        );
        t.repos[2].pr_url = Some("https://dev.azure.com/shop/_git/frontend/pullrequest/31".into());
        assert_eq!(
            open_all(&t).unwrap().label,
            "Open all on Azure DevOps \u{2197}"
        );
        t.repos[1].landed = false;
        assert_eq!(open_all(&t).unwrap().label, "Open all PRs \u{2197}");
        t.repos[2].pr_state = Some("closed".into());
        t.repos[1].landed = true;
        assert!(open_all(&t).is_none());
    }

    /// One repo changed in a several-repo ticket: its line names that repo's own base; not started with the repos on
    /// different bases, no one repo's base stands for them all.
    #[test]
    fn one_repo_shown_names_its_own_base() {
        let mut changed = backend_and_frontend();
        changed.repos.remove(0);
        let all = all_changes(&changed).unwrap();
        assert_eq!(
            summary(&changed, &all),
            "1 file \u{b7} +70 \u{2212}4 in frontend against develop"
        );
        let t = three_repos(Status::Backlog);
        let mut source = changed.repos[0].changes.source.clone();
        source.from = otaq_core::board::files::FilesFrom::Base;
        source.branch = "develop".into();
        assert_eq!(source_view(&t, &source).title, BASE_BRANCHES);
        // The tab's source for the one changed repo: its branch, from its own base.
        let one = crate::view_models::files_tab::source_view(&changed.repos[0].changes.source);
        assert!(one.subtitle.ends_with("from develop"), "{}", one.subtitle);
    }

    /// One repo, or repos sharing a base: today's "into main". Bases apart: each base once on a card, each repo by
    /// name in full, grouped by base, in the merge's own targets line; a changed repo alone names only its own.
    #[test]
    fn the_targets_name_each_base_only_when_they_differ() {
        let one = ticket("SHOP-40", "Profile", Status::WaitingForYou);
        assert_eq!(into_short(&one), "into main");
        assert_eq!(into_each(&one), "into main");
        let mut two = crate::view_models::card_fixtures::in_two_repos(one.clone());
        assert_eq!(into_short(&two), "into main and develop");
        assert_eq!(into_each(&two), "into main in backend, develop in frontend");
        assert_eq!(one_target(&two), None);
        // A third repo on main is grouped with backend.
        let mut api = two.repos[0].clone();
        api.repo = "r3".into();
        api.name = "api".into();
        two.repos.push(api);
        assert_eq!(
            into_each(&two),
            "into main in backend and api, develop in frontend"
        );
        // Only frontend changed: it alone is delivered.
        two.repos[1].changed = true;
        assert_eq!(into_each(&two), "into develop");
        // Every repo on main: today's text.
        let mut same = crate::view_models::card_fixtures::in_two_repos(one);
        same.repos[1].base = Base::Branch("main".into());
        assert_eq!(into_short(&same), "into main");
        assert_eq!(into_each(&same), "into main");
    }

    /// Two repos on different bases, one of them on `-2`: the sheet's header, Park, Start from scratch, the open PR's box,
    /// the started callout and the fixing pill name each repo's branch and base where a one-repo ticket names its one.
    #[test]
    fn the_places_naming_a_branch_or_base_name_each_repos() {
        let b = naming::branch("SHOP-40");
        let mut t = ticket("SHOP-40", "Profile", Status::Working);
        t.repos[0].branch = Some(b.clone());
        t.repos[0].base_sha = Some("3b7d0e1aaaa".into());
        let mut two = crate::view_models::card_fixtures::in_two_repos(t.clone());
        two.repos[1].branch = Some(format!("{b}-2"));
        for r in &mut two.repos {
            r.base_sha = Some("3b7d0e1aaaa".into());
        }
        let both = format!("backend {b}, frontend {b}-2");
        assert_eq!(
            crate::view_models::sheet::branch_name(&two),
            Some(both.clone())
        );
        assert_eq!(crate::view_models::sheet::branch_name(&t), Some(b.clone()));
        let flow = otaq_core::flow::Flow::default();
        assert!(
            crate::view_models::close::park_text(&two, &flow)
                .kept
                .iter()
                .any(|(_, k)| k == &both)
        );
        assert!(
            crate::view_models::recovery::scratch_confirm(&two)
                .kept
                .contains(&format!("Branch {both} and its commits"))
        );
        // The started callout: each base once, no one repo's commit.
        t.depends_on = vec!["SHOP-1".parse().unwrap()];
        two.depends_on = t.depends_on.clone();
        assert_eq!(
            crate::view_models::queue::started_line(&t).as_deref(),
            Some("from main @ 3b7d0e1 · all dependencies merged")
        );
        assert_eq!(
            crate::view_models::queue::started_line(&two).as_deref(),
            Some("from main and develop · all dependencies merged")
        );
        // Fixing a conflict, no conflict named: both bases.
        two.status = Status::MergeConflictFixing;
        assert_eq!(
            crate::view_models::validation_texts::pill_label(&two, false).as_deref(),
            Some("Conflicts with main and develop \u{b7} fixing")
        );
        // The open PR box.
        two.status = Status::PrOpen;
        two.flags.pr_number = Some(12);
        let open = crate::view_models::pr_page::open_box(&two, 0).unwrap();
        assert_eq!(
            open.branch,
            format!("backend {b} \u{2192} main, frontend {b}-2 \u{2192} develop")
        );
    }

    /// The branch: one name when every repo has it, each repo's when one got `-2`.
    #[test]
    fn the_branch_line_names_each_repos_branch_only_when_they_differ() {
        let mut t = ticket("SHOP-40", "Profile", Status::Working);
        t.repos[0].branch = Some(naming::branch("SHOP-40"));
        let mut two = crate::view_models::card_fixtures::in_two_repos(t.clone());
        assert_eq!(branches_line(&t), Some(naming::branch("SHOP-40")));
        assert_eq!(branches_line(&two), Some(naming::branch("SHOP-40")));
        two.repos[1].branch = Some(format!("{}-2", naming::branch("SHOP-40")));
        let b = naming::branch("SHOP-40");
        assert_eq!(
            branches_line(&two),
            Some(format!("backend {b}, frontend {b}-2"))
        );
        assert_eq!(
            branch_arrows(&two, &b),
            format!("backend {b} \u{2192} main, frontend {b}-2 \u{2192} develop")
        );
        assert_eq!(branch_arrows(&t, &b), format!("{b} \u{2192} main"));
    }
}
