//! `files.*`: the ticket sheet's Files tab (FTB-01…FTB-05, SHT-06; d0017, d0043, d0087, d0109; `s25-07`…`s25-09`).
//! The tree folder by folder, the search by name, a file as it is and its diff, All changes (uncommitted edits
//! included), the line comments with the comment box, Unified / Split (kept in [`App`] while the app runs), the
//! review notes above All changes (how it reached Review, the final validation report, the agent's summary; VAL-12)
//! and the review bar under every tab while the check is yours. Everything is read from the ticket's worktree or
//! git through the service (`board/files.rs`), never from the user's checkout.

use otaq_core::board::comments::NewComment;
use otaq_core::board::files::FilesFrom;
use otaq_core::board::stage_files::StageFiles;
use otaq_core::board::stage_runs::StageRun;
use otaq_core::flow::{Flow, Stage};
use otaq_core::board::tickets::{EventKind, Ticket};
use otaq_core::domain::{Actor, Status};
use otaq_core::protocol::{
    CommentIdParams, CommentTextParams, CommentsParams, DiffFileParams, FilesPathParams,
    FilesSearchParams, KeyParams, Reply, Request,
};
use otaq_view::keymap::KeyAction;
use otaq_view::view_models::diff_page::{self as page, DiffSide};
use otaq_view::view_models::files_tab as vm;
use otaq_view::view_models::planning;
use otaq_view::view_models::ticket_repos as repos_vm;
use otaq_view::view_models::validation_report::{self, Review};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use super::{RequestError, reply, unknown};
use crate::App;

pub async fn request(app: &App, method: &str, params: Value) -> Result<Value, RequestError> {
    match method {
        "files.view" => reply(&view(app, parse(params)?).await?),
        "files.tree" => reply(&tree(app, parse(params)?).await?),
        "files.search" => reply(&search(app, parse(params)?).await?),
        "files.changes" => reply(&changes(app, parse(params)?).await?),
        "files.read" => reply(&read(app, parse(params)?).await?),
        "files.diff" => reply(&diff(app, parse(params)?).await?),
        "files.review" => reply(&review(app, parse(params)?).await?),
        "files.comments" => reply(&comments(app, parse(params)?).await?),
        "files.bar" => reply(&bar(app, parse(params)?).await?),
        "files.mode" => reply(&mode(app, parse(params)?)),
        "files.comment_add" => reply(&comment_add(app, parse(params)?).await?),
        "files.comment_reply" => reply(&comment_text(app, parse(params)?, true).await?),
        "files.comment_edit" => reply(&comment_text(app, parse(params)?, false).await?),
        "files.comment_delete" => reply(&comment_delete(app, parse(params)?).await?),
        _ => Err(unknown(method)),
    }
}

fn parse<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, RequestError> {
    serde_json::from_value(params).map_err(|e| RequestError::plain(e.to_string()))
}

fn unexpected(what: &str, other: &Reply) -> RequestError {
    RequestError::plain(format!("unexpected answer to {what}: {other:?}"))
}

async fn ticket(app: &App, key: &str) -> Result<Ticket, RequestError> {
    match app
        .service
        .send(Request::TicketGet(KeyParams {
            key: key.to_owned(),
        }))
        .await?
    {
        Reply::Ticket(t) => Ok(*t),
        other => Err(unexpected("ticket.get", &other)),
    }
}

/// The repos a several-repo ticket changed, each with its files (`files.repos`, tuq 123); `None` for a one-repo
/// ticket, whose tab reads its one repo as before.
pub(super) async fn changed_repos(
    app: &App,
    ticket: &Ticket,
) -> Result<Option<otaq_core::board::files::TicketRepoChanges>, RequestError> {
    if !repos_vm::several(ticket) {
        return Ok(None);
    }
    match app
        .service
        .send(Request::FilesRepos(KeyParams {
            key: ticket.key.to_string(),
        }))
        .await?
    {
        Reply::FilesRepos(changed) => Ok(Some(*changed)),
        other => Err(unexpected("files.repos", &other)),
    }
}

/// A several-repo ticket's path (`backend/src/users.ts`, [`repos_vm::in_repo`]) as the service takes it: the repo's
/// id and the path inside it. A one-repo ticket's path is its repo's own (`None`).
fn in_ticket_repo(ticket: &Ticket, path: &str) -> Result<(Option<String>, String), RequestError> {
    if !repos_vm::several(ticket) {
        return Ok((None, path.to_owned()));
    }
    let (repo, rest) = repos_vm::split(ticket, path).ok_or_else(|| {
        RequestError::plain(format!("{path} isn't in any of {}'s repos", ticket.key))
    })?;
    Ok((Some(repo.repo.clone()), rest.to_owned()))
}

/// The repo a several-repo ticket's path is in, by name (for naming the reply's paths across repos).
fn repo_name(ticket: &Ticket, path: &str) -> Option<String> {
    repos_vm::several(ticket)
        .then(|| repos_vm::split(ticket, path).map(|(r, _)| r.name.clone()))
        .flatten()
}

/// The stage Send back returns `ticket` to ("Product spec"), from its project's flow and its skips (d0131), and
/// whether that flow isn't the default's shape (Approve is then the human check's Pass, FLW-14).
async fn back_to(app: &App, ticket: &Ticket) -> (String, bool) {
    let project = ticket.key.project.to_string();
    let (flow, agents) = tokio::join!(
        super::board::flow(app, &project),
        super::editor::agent_facts(app, super::editor::of_ticket(&ticket.key.to_string())),
    );
    let to = super::review::send_back_stage(ticket, &flow, agents.as_ref()).unwrap_or_else(|| "Dev".to_owned());
    (to, !otaq_view::view_models::flow_columns::keeps_default_look(&flow))
}

/// The human check that reviews planning `ticket` waits in (d0129, `s30-02`), with its project's flow.
pub(super) async fn planning_check(app: &App, ticket: &Ticket) -> Option<(Flow, Stage)> {
    if !vm::waits_for_you(ticket) {
        return None;
    }
    let flow = super::board::flow(app, ticket.key.project.as_str()).await;
    let check = planning::planning_check(ticket, &flow)?.clone();
    Some((flow, check))
}

/// What a check of planning reviews: the flow, the check, the ticket's stage runs and what each committed.
pub(super) struct Planning {
    pub flow: Flow,
    pub check: Stage,
    pub runs: Vec<StageRun>,
    pub files: StageFiles,
}

/// [`Planning`] when `ticket` waits in a check of planning; unread runs or commits read as none.
pub(super) async fn planning_facts(app: &App, ticket: &Ticket) -> Option<Planning> {
    let (flow, check) = planning_check(app, ticket).await?;
    let key = ticket.key.to_string();
    let (agents, files) = tokio::join!(
        super::editor::agent_facts(app, super::editor::of_ticket(&key)),
        stage_files(app, ticket),
    );
    Some(Planning {
        flow,
        check,
        runs: agents.map(|a| a.runs).unwrap_or_default(),
        files,
    })
}

/// What each stage run committed (`files.stages`): the one repo's; with several repos (tuq 122) every repo's, named
/// from the room's root ([`repos_vm::stage_files_across`]). Unread, none.
async fn stage_files(app: &App, ticket: &Ticket) -> StageFiles {
    let key = ticket.key.to_string();
    let ask = |repo: Option<String>| {
        app.service
            .send(Request::FilesStages(otaq_core::protocol::KeyRepoParams {
                repo,
                key: key.clone(),
            }))
    };
    if !repos_vm::several(ticket) {
        return match ask(None).await {
            Ok(Reply::StageFiles(files)) => *files,
            _ => StageFiles::default(),
        };
    }
    let mut each = Vec::new();
    for repo in &ticket.repos {
        if let Ok(Reply::StageFiles(files)) = ask(Some(repo.repo.clone())).await {
            each.push((repo.name.clone(), *files));
        }
    }
    repos_vm::stage_files_across(each)
}

/// The open ticket.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesParams")]
pub struct Params {
    pub key: String,
}

/// What `files.view` answers: the tab, or why there are no files to show.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "FilesLoad")]
pub struct Load {
    pub view: Option<vm::TabView>,
    pub problem: Option<String>,
}

/// The tab's frame with the top of the tree.
pub async fn view(app: &App, params: Params) -> Result<Load, RequestError> {
    let (ticket, top, keys) = tokio::join!(
        ticket(app, &params.key),
        app.service.send(Request::FilesTree(FilesPathParams {
            key: params.key.clone(),
            path: String::new(),
            repo: None,
        })),
        super::keymap::labels(app),
    );
    let ticket = ticket?;
    // Several repos: the repos at the top (D6-3), each opening on its own tree.
    if repos_vm::several(&ticket) {
        return several_view(app, &ticket, keys.label(KeyAction::GoToFile)).await;
    }
    Ok(match top {
        Ok(Reply::FilesTree(tree)) => {
            let mut view = vm::tab_view(
                &ticket,
                &tree.source,
                &tree.entries,
                tree.changed,
                keys.label(KeyAction::GoToFile),
            );
            // A check of planning: what each stage committed on the branch (`s30-02`).
            if let Some(p) = planning_facts(app, &ticket).await {
                let stages = planning::source_stages(&p.flow, &p.check, &p.runs, &p.files);
                view.source = vm::with_planning(view.source, &tree.source.branch, stages);
            }
            Load {
                view: Some(view),
                problem: None,
            }
        }
        Ok(other) => return Err(unexpected("files.tree", &other)),
        Err(e) => Load {
            view: None,
            problem: Some(e.message),
        },
    })
}

/// A several-repo ticket's tab: the repos at the top of the tree, "Changed · N" over every repo it changed; the first
/// repo's source stands for where the files come from.
async fn several_view(
    app: &App,
    ticket: &Ticket,
    search_keys: Option<String>,
) -> Result<Load, RequestError> {
    let first = ticket.repos.first().map(|r| r.repo.clone());
    let (top, changed) = tokio::join!(
        app.service.send(Request::FilesTree(FilesPathParams {
            key: ticket.key.to_string(),
            path: String::new(),
            repo: first,
        })),
        changed_repos(app, ticket),
    );
    let tree = match top {
        Ok(Reply::FilesTree(tree)) => tree,
        Ok(other) => return Err(unexpected("files.tree", &other)),
        Err(e) => {
            return Ok(Load {
                view: None,
                problem: Some(e.message),
            });
        }
    };
    let changed = changed?;
    let count = changed.as_ref().map_or(0, |c| {
        c.repos
            .iter()
            .map(|r| u32::try_from(r.changes.files.len()).unwrap_or(u32::MAX))
            .sum()
    });
    // One repo changed: its own source (its branch and base) is where the files come from.
    let one = match changed.as_ref().map(|c| c.repos.as_slice()) {
        Some([one]) => Some(one.changes.source.clone()),
        _ => None,
    };
    let source = one.clone().unwrap_or_else(|| tree.source.clone());
    let mut view = vm::tab_view(ticket, &source, &[], count, search_keys);
    view.rows = repos_vm::top_rows(ticket);
    view.source = match one {
        // "otaq/SHOP-40 · from develop": that repo's branch and base.
        Some(_) => vm::source_view(&source),
        None => repos_vm::source_view(ticket, &source),
    };
    Ok(Load {
        view: Some(view),
        problem: None,
    })
}

/// A folder of the tree, opened at `depth`.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesTreeParams")]
pub struct TreeParams {
    pub key: String,
    pub path: String,
    pub depth: u32,
}

pub async fn tree(app: &App, params: TreeParams) -> Result<Vec<vm::TreeRow>, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    // Several repos: `backend/src` is backend's `src`, its rows named across repos again.
    let (repo, path) = in_ticket_repo(&ticket, &params.path)?;
    let name = repo_name(&ticket, &params.path);
    match app
        .service
        .send(Request::FilesTree(FilesPathParams {
            key: params.key,
            path,
            repo,
        }))
        .await?
    {
        Reply::FilesTree(tree) => Ok(match name {
            Some(name) => vm::tree_rows(
                &tree.source.key,
                &repos_vm::entries_in(&name, &tree.entries),
                params.depth,
            ),
            None => vm::tree_rows(&tree.source.key, &tree.entries, params.depth),
        }),
        other => Err(unexpected("files.tree", &other)),
    }
}

/// What is typed in the search box.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesSearchParams")]
pub struct SearchParams {
    pub key: String,
    pub query: String,
}

pub async fn search(app: &App, params: SearchParams) -> Result<vm::SearchView, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    if repos_vm::several(&ticket) {
        return several_search(app, &ticket, &params.query).await;
    }
    match app
        .service
        .send(Request::FilesSearch(FilesSearchParams {
            key: params.key,
            query: params.query.clone(),
            repo: None,
        }))
        .await?
    {
        Reply::FilesSearch(found) => Ok(vm::search_view(
            &found.source.key,
            &params.query,
            &found.matches,
            found.total,
        )),
        other => Err(unexpected("files.search", &other)),
    }
}

/// A several-repo ticket's search: every repo's matches, each named across repos, in the repos' order.
async fn several_search(
    app: &App,
    ticket: &Ticket,
    query: &str,
) -> Result<vm::SearchView, RequestError> {
    let mut matches = Vec::new();
    let mut total = 0u32;
    for repo in &ticket.repos {
        match app
            .service
            .send(Request::FilesSearch(FilesSearchParams {
                key: ticket.key.to_string(),
                query: query.to_owned(),
                repo: Some(repo.repo.clone()),
            }))
            .await?
        {
            Reply::FilesSearch(found) => {
                total = total.saturating_add(found.total);
                matches.extend(repos_vm::matches_in(&repo.name, &found.matches));
            }
            other => return Err(unexpected("files.search", &other)),
        }
    }
    matches.truncate(otaq_core::board::files::SEARCH_LIMIT);
    Ok(vm::search_view(&ticket.key, query, &matches, total))
}

/// All changes: the changed files without their lines (each comes from `files.diff` as it scrolls into view). A
/// several-repo ticket's are every changed repo's, grouped by repo (CH-1).
pub async fn changes(app: &App, params: Params) -> Result<vm::ChangesView, RequestError> {
    let (ticket, changes) = tokio::join!(
        ticket(app, &params.key),
        app.service.send(Request::FilesChanges(otaq_core::protocol::KeyRepoParams { repo: None,
            key: params.key.clone(),
        })),
    );
    let ticket = ticket?;
    let changed = changed_repos(app, &ticket).await?;
    match changes? {
        Reply::FilesChanges(changes) => {
            let memory = app.review.lock().unwrap_or_else(|e| e.into_inner());
            Ok(match &changed {
                Some(changed) => repos_vm::changes_view(&ticket, changed, &changes, &memory),
                None => vm::changes_view(&ticket, &changes, &memory),
            })
        }
        other => Err(unexpected("files.changes", &other)),
    }
}

/// A file of the tree.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesFileParams")]
pub struct FileParams {
    pub key: String,
    pub path: String,
    /// `files.diff` only: the commit the review saw, to show only what changed after it (REV-06).
    #[ts(optional)]
    pub since: Option<String>,
    /// `files.diff` with `since` only: up to this commit instead of the branch's head (what a hook changed in the
    /// commit that landed, from the commit that was squashed).
    #[ts(optional)]
    pub until: Option<String>,
}

/// A file as it is, highlighted off the runtime's threads (a long file takes a while); a deleted one says so.
pub async fn read(app: &App, params: FileParams) -> Result<vm::FilePage, RequestError> {
    let ticket = ticket(app, &params.key).await;
    // Several repos: `backend/src/users.ts` is read from backend, and keeps that name on the page.
    let (repo, path) = match &ticket {
        Ok(t) => in_ticket_repo(t, &params.path)?,
        Err(_) => (None, params.path.clone()),
    };
    let request = Request::FilesRead(FilesPathParams {
        key: params.key.clone(),
        path,
        repo: repo.clone(),
    });
    match app.service.send(request).await {
        Ok(Reply::FileContent(mut content)) => {
            let memory = app.review.lock().unwrap_or_else(|e| e.into_inner()).clone();
            // A file planning committed: which stage, and that it isn't on the base yet (`s30-02`).
            let tag = match &ticket {
                Ok(t) => match planning_facts(app, t).await {
                    Some(p) => planning::file_tag(
                        t,
                        &p.flow,
                        &p.check,
                        &p.runs,
                        &p.files,
                        &params.path,
                        &content.source.base_branch,
                    ),
                    None => None,
                },
                Err(_) => None,
            };
            if repo.is_some() {
                content.path = params.path.clone();
            }
            let mut page = tokio::task::spawn_blocking(move || vm::file_page(&content, &memory))
                .await
                .map_err(|e| RequestError::plain(e.to_string()))?;
            if let Some(tag) = tag {
                page.subtitle = tag;
            }
            Ok(page)
        }
        Ok(other) => Err(unexpected("files.read", &other)),
        // Deleted: not on disk, but its diff shows what it was.
        Err(e) if e.not_found => {
            let source = match app
                .service
                .send(Request::FilesTree(FilesPathParams {
                    key: params.key,
                    path: String::new(),
                    repo,
                }))
                .await?
            {
                Reply::FilesTree(tree) => tree.source,
                other => return Err(unexpected("files.tree", &other)),
            };
            if source.from == FilesFrom::Base {
                return Err(e);
            }
            let memory = app.review.lock().unwrap_or_else(|e| e.into_inner()).clone();
            Ok(vm::deleted_page(&source, &params.path, None, &memory))
        }
        Err(e) => Err(e),
    }
}

/// A file's hunks against the base (uncommitted edits included), or since the reviewed commit (up to `until` when
/// given), highlighted. A several-repo ticket's path names its repo first.
pub async fn diff(app: &App, params: FileParams) -> Result<page::FileView, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let (repo, path) = in_ticket_repo(&ticket, &params.path)?;
    let named = repo.is_some();
    let request = match params.since {
        Some(since) => Request::DiffFile(DiffFileParams {
            key: params.key,
            path,
            since: Some(since),
            until: params.until,
            repo,
        }),
        None => Request::FilesDiff(FilesPathParams {
            key: params.key,
            path,
            repo,
        }),
    };
    let mut diff = match app.service.send(request).await? {
        Reply::FileDiff(diff) => diff,
        other => return Err(unexpected("files.diff", &other)),
    };
    if named {
        diff.file.path = params.path.clone();
    }
    tokio::task::spawn_blocking(move || page::file_view(&diff))
        .await
        .map_err(|e| RequestError::plain(e.to_string()))
}

/// What sits above All changes when the ticket reached Review: the Review entry ("Validated · round 2") with the
/// final report or the last findings (VAL-12), and the agent's summary.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(rename = "FilesReviewNotes")]
pub struct ReviewNotes {
    pub review: Option<Review>,
    pub summary: Option<vm::AgentSummary>,
}

pub async fn review(app: &App, params: Params) -> Result<ReviewNotes, RequestError> {
    let ticket = match ticket(app, &params.key).await {
        Ok(t) => t,
        Err(e) if e.not_found => {
            return Ok(ReviewNotes {
                review: None,
                summary: None,
            });
        }
        Err(e) => return Err(e),
    };
    let events = match app
        .service
        .send(Request::TicketHistory(KeyParams {
            key: params.key.clone(),
        }))
        .await
    {
        Ok(Reply::History(events)) => events,
        _ => Vec::new(),
    };
    // The agent's last word when its stage last finished (`prime`'s review summary). History is newest first, so
    // after a send back or a conflict fix this is the latest round's handoff, never the first one's.
    let summary = events
        .iter()
        .find(|e| matches!(e.kind, EventKind::ReviewSubmitted | EventKind::StageFinished))
        .and_then(|e| e.payload.get("summary")?.as_str().map(str::to_owned));
    let review = match ticket.flags.review_entry {
        Some(flag) => {
            let records = super::sections::validations(app, &params.key).await;
            let rounds = super::sheet::check_rounds(app, &ticket).await;
            // When the user moved it to Review (for "Moved by you at 11:12").
            let moved_at = events
                .iter()
                .filter(|e| e.kind == EventKind::Moved && matches!(e.actor, Actor::User(_)))
                .filter(|e| {
                    e.payload
                        .get("to")
                        .and_then(|v| v.as_str())
                        .and_then(|s| s.parse::<Status>().ok())
                        == Some(Status::WaitingForYou)
                })
                .map(|e| e.at)
                .max();
            validation_report::review(Some(flag), &records, rounds, moved_at)
        }
        None => None,
    };
    Ok(ReviewNotes {
        review,
        summary: vm::agent_summary(summary.as_deref()),
    })
}

/// The ticket's line comments; they can be added only while it waits in your check.
pub async fn comments(app: &App, params: Params) -> Result<vm::CommentsView, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let (list, (to, _)) = tokio::join!(
        app.service.send(Request::ReviewComments(CommentsParams {
            key: params.key.clone(),
            round: None,
        })),
        back_to(app, &ticket),
    );
    let list = match list? {
        Reply::ReviewComments(list) => list,
        other => return Err(unexpected("review.comments", &other)),
    };
    Ok(vm::comments_view(
        &params.key,
        &list.comments,
        vm::can_comment(&ticket),
        &to,
    ))
}

/// The review bar's question: is a new comment being written in the tab now.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesBarParams")]
pub struct BarParams {
    pub key: String,
    #[serde(default)]
    pub writing: bool,
    /// The sheet tab the bar sits under (`overview`, `files`, …): where its words point at a check of planning.
    #[serde(default)]
    #[ts(optional)]
    pub tab: Option<String>,
}

/// The review bar (SHT-06), or `null` when the ticket doesn't wait in your check.
pub async fn bar(app: &App, params: BarParams) -> Result<Option<vm::ReviewBar>, RequestError> {
    let ticket = match ticket(app, &params.key).await {
        Ok(t) => t,
        Err(e) if e.not_found => return Ok(None),
        Err(e) => return Err(e),
    };
    if !vm::waits_for_you(&ticket) {
        return Ok(None);
    }
    let (list, (to, custom), keys) = tokio::join!(
        app.service.send(Request::ReviewComments(CommentsParams {
            key: params.key.clone(),
            round: None,
        })),
        back_to(app, &ticket),
        super::keymap::labels(app),
    );
    let pending = match list? {
        Reply::ReviewComments(list) => list.pending,
        other => return Err(unexpected("review.comments", &other)),
    };
    let bar = vm::review_bar(
        &ticket,
        pending,
        params.writing && vm::can_comment(&ticket),
        &to,
        keys.label(KeyAction::Approve),
        custom,
    );
    // The review that ends the flow names Approve by what it does, with the other ways to finish in its menu.
    let bar = match (bar, custom) {
        (Some(bar), false) => Some(with_delivery(app, &ticket, bar, &to).await),
        (bar, _) => bar,
    };
    // A check of planning (d0129, `s30-02`): "Your check · Spec review · the decisions on Files and the plan here".
    if let Some(bar) = &bar
        && let Some((_, check)) = planning_check(app, &ticket).await
    {
        let tab = match params.tab.as_deref() {
            Some("overview") => planning::BarTab::Overview,
            Some("files") => planning::BarTab::Files,
            _ => planning::BarTab::Other,
        };
        return Ok(Some(vm::planning_bar(
            bar.clone(),
            planning::bar_title(&check),
            planning::bar_line(&ticket, tab),
        )));
    }
    // A ticket that split its work (d0133, `s30-04`): "· the whole ticket · 9 files, +312 −1 · Validate passed".
    let split = super::board::helpers(app, ticket.key.project.as_str())
        .await
        .iter()
        .any(|h| h.ticket == ticket.key);
    if let (Some(bar), true) = (&bar, split)
        && let Some((files, added, removed)) = totals(app, &ticket).await
    {
        return Ok(Some(vm::whole_ticket_bar(bar.clone(), files, added, removed)));
    }
    Ok(bar)
}

/// The bar with Approve named by its action and its menu, and the change's size beside it ([`vm::with_approve`]).
async fn with_delivery(app: &App, ticket: &Ticket, bar: vm::ReviewBar, back_to: &str) -> vm::ReviewBar {
    let (menu, files) = tokio::join!(
        super::review::approve_menu_of(app, ticket),
        totals(app, ticket),
    );
    let Some(menu) = menu else {
        return bar;
    };
    vm::with_approve(bar, &menu, back_to, files)
}

/// The ticket's changed files and lines, every changed repo's for a several-repo ticket; `None` when unread.
async fn totals(app: &App, ticket: &Ticket) -> Option<(usize, u32, u32)> {
    if repos_vm::several(ticket) {
        let changed = changed_repos(app, ticket).await.ok()??;
        return Some(changed.repos.iter().fold((0, 0, 0), |(f, a, r), repo| {
            (
                f + repo.changes.files.len(),
                a + repo.changes.added,
                r + repo.changes.removed,
            )
        }));
    }
    match app
        .service
        .send(Request::FilesChanges(otaq_core::protocol::KeyRepoParams {
            key: ticket.key.to_string(),
            repo: None,
        }))
        .await
    {
        Ok(Reply::FilesChanges(c)) => Some((c.files.len(), c.added, c.removed)),
        _ => None,
    }
}

/// Unified or Split, for every ticket.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesModeParams")]
pub struct ModeParams {
    pub side_by_side: bool,
}

pub fn mode(app: &App, params: ModeParams) {
    app.review
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .side_by_side = params.side_by_side;
}

/// A new comment on a line.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesCommentAdd")]
pub struct AddParams {
    pub key: String,
    pub file: String,
    pub line: u32,
    pub side: DiffSide,
    pub body: String,
}

fn body_of(text: &str) -> Result<String, RequestError> {
    let body = text.trim();
    if body.is_empty() {
        return Err(RequestError::plain("Write the comment first."));
    }
    Ok(body.to_owned())
}

/// Adds a comment; the list comes back through the ticket's change event.
pub async fn comment_add(app: &App, params: AddParams) -> Result<(), RequestError> {
    let body = body_of(&params.body)?;
    match app
        .service
        .send(Request::ReviewCommentAdd(NewComment {
            key: params.key,
            file: params.file,
            line: params.line,
            side: params.side.into(),
            body,
        }))
        .await?
    {
        Reply::ReviewComment(_) => Ok(()),
        other => Err(unexpected("review.comment_add", &other)),
    }
}

/// A reply to, or the new text of, a comment.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesCommentText")]
pub struct TextParams {
    pub id: String,
    pub body: String,
}

pub async fn comment_text(app: &App, params: TextParams, reply: bool) -> Result<(), RequestError> {
    let p = CommentTextParams {
        id: params.id,
        body: body_of(&params.body)?,
    };
    let request = if reply {
        Request::ReviewCommentReply(p)
    } else {
        Request::ReviewCommentEdit(p)
    };
    match app.service.send(request).await? {
        Reply::ReviewComment(_) => Ok(()),
        other => Err(unexpected("review.comment", &other)),
    }
}

#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "FilesCommentId")]
pub struct IdParams {
    pub id: String,
}

/// Deletes a pending comment.
pub async fn comment_delete(app: &App, params: IdParams) -> Result<(), RequestError> {
    app.service
        .send(Request::ReviewCommentDelete(CommentIdParams { id: params.id }))
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use otaq_core::board::projects::AddProject;
    use otaq_core::board::tickets::NewTicketInput;
    use otaq_core::git::testing::TempRepos;
    use serde_json::json;

    use crate::api::request as table;
    use crate::service::testing::{Harness, connected};

    use super::*;

    /// A Backlog ticket shows its base branch, labelled so; it takes no comments and has no bar; Split is kept.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_ticket_that_never_started_shows_its_base_branch() {
        let h = Harness::new(None);
        h.wait_for("connected", connected).await;
        let repos = TempRepos::new();
        let path = repos.repo("shop-web", 1);
        let Reply::ProjectAdded { project, .. } = h
            .app
            .service
            .send(Request::ProjectAdd(AddProject {
                path: path.display().to_string(),
                key: None,
                base_branch: None,
            }))
            .await
            .unwrap()
        else {
            panic!("no project");
        };
        let Reply::Ticket(created) = h
            .app
            .service
            .send(Request::TicketCreate(NewTicketInput {
                project: project.key.clone(),
                title: "Checkout API".into(),
                body: String::new(),
                plan: String::new(),
                priority: None,
                base_branch: None,
                first_comment: None,
            }))
            .await
            .unwrap()
        else {
            panic!("no ticket");
        };
        let key = created.key.to_string();

        let load = table(&h.app, "files.view", json!({ "key": key })).await.unwrap();
        assert_eq!(load["problem"], Value::Null, "{load}");
        let view = &load["view"];
        assert_eq!(view["source"]["kind"], "base");
        assert_eq!(view["filters"][1], "Changed \u{b7} 0");
        assert_eq!(view["opens_on"], "all");
        assert!(view["rows"].as_array().is_some_and(|r| !r.is_empty()), "{view}");

        let changes = table(&h.app, "files.changes", json!({ "key": key }))
            .await
            .unwrap();
        assert_eq!(changes["files"], json!([]));
        assert!(changes["empty"]["text"].as_str().unwrap().contains("hasn\u{2019}t started"));

        let bar = table(&h.app, "files.bar", json!({ "key": key })).await.unwrap();
        assert_eq!(bar, Value::Null, "not in your check");
        let notes = table(&h.app, "files.review", json!({ "key": key })).await.unwrap();
        assert_eq!(notes, json!({ "review": null, "summary": null }));

        let comments = table(&h.app, "files.comments", json!({ "key": key }))
            .await
            .unwrap();
        assert_eq!(comments["can_comment"], false, "a Backlog ticket takes no comments");
        let refused = table(
            &h.app,
            "files.comment_add",
            json!({ "key": key, "file": "a.ts", "line": 1, "side": "new", "body": "x" }),
        )
        .await
        .unwrap_err();
        assert!(!refused.message.is_empty());
        let empty = table(
            &h.app,
            "files.comment_add",
            json!({ "key": key, "file": "a.ts", "line": 1, "side": "new", "body": "  " }),
        )
        .await
        .unwrap_err();
        assert_eq!(empty.message, "Write the comment first.");

        table(&h.app, "files.mode", json!({ "side_by_side": true }))
            .await
            .unwrap();
        assert!(h.app.review.lock().unwrap().side_by_side);
        let changes = table(&h.app, "files.changes", json!({ "key": key }))
            .await
            .unwrap();
        assert_eq!(changes["side_by_side"], true);
        h.service.stop_all().await;
    }

    /// Windows repro (several-repos, TWO-5): the first clicks on Approve & open PR did nothing until the Changes tab
    /// had loaded. The app's shared connection is answered one request at a time, and the Changes tab's reads of git
    /// went on it, so the Approve dialog's requests waited behind them. The Files reads now have a connection of their
    /// own: while a diff is held in git, Approve still answers at once.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn approve_answers_while_the_changes_tab_reads_git() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::Duration;

        use otaq_core::domain::Status;
        use otaq_core::git::testing::commit;
        use otaq_core::service::testing::TestService;

        use crate::service::testing::app_on;

        // A `git` first on PATH that holds every command naming `card.ts` while `hold` exists.
        let marks = tempfile::tempdir().unwrap();
        let bin = marks.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let real = otaq_core::git::Git::find().unwrap().program().to_path_buf();
        let (started, hold) = (marks.path().join("started"), marks.path().join("hold"));
        let wrapper = bin.join("git");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in *card.ts) if [ -e '{hold}' ]; then \
                 touch '{started}'; while [ -e '{hold}' ]; do sleep 0.05; done; fi;; esac; done\n\
                 exec '{real}' \"$@\"\n",
                hold = hold.display(),
                started = started.display(),
                real = real.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths(
            std::iter::once(bin.clone())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
        )
        .unwrap();
        // SAFETY: set before the service starts; each test runs in its own process.
        unsafe { std::env::set_var("PATH", &path) };

        let w = TestService::start().await;
        w.add_project("shop-web").await;
        let t = w.create("SHOP", "Card").await;
        let wt = w.start_worktree(&t).await;
        commit(&wt, "card.ts", "card\n");
        w.force_status(&t, Status::WaitingForYou).await;
        let app = app_on(w.data.clone());
        tokio::time::timeout(Duration::from_secs(10), async {
            while !connected(&app.service.connection()) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the app connects");

        std::fs::write(&hold, "").unwrap();
        let diff = table(&app, "files.diff", json!({ "key": "SHOP-1", "path": "card.ts" }));
        let approve = async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !started.exists() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the diff reached git");
            let approve = tokio::time::timeout(
                Duration::from_secs(5),
                table(&app, "review.approve", json!({ "key": "SHOP-1" })),
            )
            .await
            .expect("Approve waited behind the Changes tab's git")
            .unwrap();
            assert!(hold.exists(), "the diff is still held");
            std::fs::remove_file(&hold).unwrap();
            approve
        };
        let (diff, approve) = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::join!(diff, approve)
        })
        .await
        .expect("the diff ends once released");
        assert!(approve["confirm"].is_object(), "{approve}");
        assert!(diff.is_ok(), "{diff:?}");
        w.stop().await;
    }
}
