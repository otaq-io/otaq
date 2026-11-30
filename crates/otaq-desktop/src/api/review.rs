//! `review.*`: Send back, Approve ▾ and Local merge (REV-04, REV-06, REV-08, GIT-03, GIT-04, GIT-05, UI-02; d0015,
//! d0017, d0034, d0038, d0043, d0050; *07 · Diff, review, approve & send back*). The dialogs' views come from
//! `otaq-view`'s `review_page.rs`; the requests behind their buttons land here, so their toasts and refusals stay
//! in Rust. Open PR and Push to PR are T-0227's dialog.

use otaq_core::board::review::ApproveCheck;
use otaq_core::board::tickets::Ticket;
use otaq_core::decisions::Decision;
use otaq_core::domain::{Status, TicketKey};
use otaq_core::decisions::outcome::ChangeOutcome;
use otaq_core::pr::message::MessageEdit;
use otaq_core::protocol::{
    CommentsParams, DecisionChangeParams, KeepMessageParams, KeyParams, LocalMergeParams,
    ProjectParams, Reply, Request,
};
use otaq_core::review::ReturnOutcome;
use otaq_view::view_models::approve::{self, DoneNotMergedView, MergeIntoPicker};
use otaq_view::view_models::board_page;
use otaq_view::view_models::check_dialogs::{self, SendBackPrView};
use otaq_view::view_models::decision_change::{self as dc, ChangeView};
use otaq_view::view_models::decision_item::{self as di, DecisionsSection};
use otaq_view::view_models::review_page::{self as page, ApproveFacts};
use otaq_view::view_models::send_back as sb;
use otaq_view::view_models::terminal_strip::{Click, UnsentPrompt};
use otaq_view::view_models::toasts::{NewToast, ToastLevel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use super::sheet::{Sent, Unsent};
use super::{RequestError, reply, unknown};
use crate::App;

pub async fn request(app: &App, method: &str, params: Value) -> Result<Value, RequestError> {
    match method {
        "review.available" => reply(&available(app, parse(params)?).await?),
        "review.approve" => reply(&approve(app, parse(params)?).await?),
        "review.local_merge" => reply(&local_merge(app, parse(params)?).await?),
        "review.keep_message" => reply(&keep_message(app, parse(params)?).await?),
        "review.merge_into_view" => reply(&merge_into_view(app, parse(params)?).await?),
        "review.merge_into" => reply(&merge_into(app, parse(params)?).await?),
        "review.done" => reply(&done(app, parse(params)?).await?),
        "review.done_not_merged_view" => reply(&done_not_merged_view(app, parse(params)?).await?),
        "review.done_not_merged" => reply(&done_not_merged(app, parse(params)?).await?),
        "review.send_back_view" => reply(&send_back_view(app, parse(params)?).await?),
        "review.send_back" => reply(&send_back(app, parse(params)?).await?),
        "review.pass" => reply(&pass(app, parse(params)?).await?),
        "review.send_back_pr_view" => reply(&send_back_pr_view(app, parse(params)?).await?),
        "review.send_back_pr" => reply(&send_back_pr(app, parse(params)?).await?),
        "review.decisions" => reply(&decisions(app, parse(params)?).await?),
        "review.ticket_decisions" => reply(&ticket_decisions(app, parse(params)?).await?),
        "review.change_view" => reply(&change_view(app, parse(params)?).await?),
        "review.change" => reply(&change(app, parse(params)?).await?),
        _ => Err(unknown(method)),
    }
}

fn parse<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, RequestError> {
    serde_json::from_value(params).map_err(|e| RequestError::plain(e.to_string()))
}

fn unexpected(what: &str, other: &Reply) -> RequestError {
    RequestError::plain(format!("unexpected answer to {what}: {other:?}"))
}

fn key_of(text: &str) -> Result<TicketKey, RequestError> {
    text.parse()
        .map_err(|_| RequestError::plain(format!("not a ticket key: {text}")))
}

fn toast(app: &App, level: ToastLevel, title: String, text: Option<String>) {
    app.notices.toast(NewToast::new(level, title, text));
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

async fn tickets(app: &App, project: &str) -> Result<Vec<Ticket>, RequestError> {
    match app
        .service
        .send(Request::TicketList(ProjectParams {
            project: project.to_owned(),
        }))
        .await?
    {
        Reply::Tickets(list) => Ok(list),
        other => Err(unexpected("ticket.list", &other)),
    }
}

/// The open ticket.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "ReviewParams")]
pub struct Params {
    pub key: String,
}

/// Which review dialogs the ticket takes now (⌘↵ / ⌘⌫ open them only then).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "ReviewAvailable")]
pub struct Available {
    pub approve: bool,
    /// Approve is the human check's Pass (`review.pass`): its flow isn't the default's shape (FLW-14, d0093).
    pub pass: bool,
    pub send_back: bool,
}

pub async fn available(app: &App, params: Params) -> Result<Available, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let approve = ticket.status == Status::WaitingForYou;
    let pass = approve
        && !otaq_view::view_models::flow_columns::keeps_default_look(
            &super::board::flow(app, ticket.key.project.as_str()).await,
        );
    Ok(Available {
        approve,
        pass,
        send_back: sb::available(&ticket),
    })
}

/// The Approve dialogs for one ticket: the choice, the confirmation with the proposed message, the running steps,
/// and the commits since the review (REV-06), gathered at once.
pub async fn approve(app: &App, params: Params) -> Result<page::ApproveView, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let project = ticket.key.project.to_string();
    let k = || KeyParams {
        key: params.key.clone(),
    };
    let (all, proposal, check, provider, projects, settings, manual) = tokio::join!(
        tickets(app, &project),
        app.service.send(Request::TicketMergeProposal(k())),
        app.service.send(Request::TicketApproveCheck(k())),
        app.service.send(Request::TicketPrProvider(k())),
        app.service.send(Request::ProjectList),
        app.service.send(Request::ProjectSettingsGet(ProjectParams {
            project: project.clone(),
        })),
        app.service.send(Request::TicketManualChecks(k())),
    );
    let all = all?;
    let proposal = match proposal? {
        Reply::MergeProposal(p) => p,
        other => return Err(unexpected("ticket.merge_proposal", &other)),
    };
    let check = match check {
        Ok(Reply::ApproveCheck(c)) => c,
        _ => ApproveCheck::Unchanged,
    };
    let provider = match provider {
        Ok(Reply::PrProvider(p)) => Some(p),
        _ => None,
    };
    let info = match projects {
        Ok(Reply::Projects(list)) => list.into_iter().find(|p| p.key == project),
        _ => None,
    };
    // One repo's folder and base; several repos' shared base, if they share one (the lead names each repo's).
    let (repo, project_base) = info.map_or_else(Default::default, |p| match p.repos.as_slice() {
        [only] => (only.path.clone(), only.base_branch.clone()),
        several => (
            String::new(),
            otaq_view::view_models::ticket_repos::project_one_base(several)
                .unwrap_or_default()
                .to_owned(),
        ),
    });
    // The Merge check the merge would run (d0120); unread, the dialog says there is none. With several repos each
    // repo's own (137), beside its base in the project, which the lock compares the ticket's base there with.
    let (merge_check, repo_checks) = match settings {
        Ok(Reply::ProjectSettings(reply)) => (
            reply.settings.merge_check().map(str::to_owned),
            reply
                .repos
                .iter()
                .map(|r| {
                    (
                        r.repo.clone(),
                        r.settings.merge_check().map(str::to_owned),
                    )
                })
                .collect::<Vec<_>>(),
        ),
        _ => (None, Vec::new()),
    };
    let repos: Vec<page::ApproveRepo> = repo_checks
        .iter()
        .map(|(repo, check)| page::ApproveRepo {
            id: &repo.id,
            name: &repo.name,
            base: &repo.base_branch,
            merge_check: check.as_deref(),
        })
        .collect();
    Ok(page::approve_view(ApproveFacts {
        ticket: &ticket,
        tickets: &all,
        target: &proposal.target,
        message: &proposal.message,
        edited: proposal.edited.as_deref(),
        repo: &repo,
        project_base: &project_base,
        repos: &repos,
        // Each repo marked whether the merge lands it, read from git by the service as the merge reads it.
        landing: &proposal.repos,
        check: &check,
        menu: board_page::approve_menu(
            &ticket,
            &approve::menu_target(&proposal.target, &proposal.repos),
            &all,
            provider.as_ref(),
            Some(approve::menu_commits(proposal.commits, &proposal.repos)),
            &super::board::flow(app, &project).await,
        ),
        merge_check: merge_check.as_deref(),
        // Unread, the dialog says nothing about them (d0125: they never block).
        manual_unticked: match manual {
            Ok(Reply::ManualChecks(c)) => c.unticked,
            _ => 0,
        },
        prepared_by: proposal.prepared_by.as_deref(),
        writing: proposal.writing.as_deref(),
        now_ms: otaq_core::store::now_ms(),
        asks_in: proposal.asks_in.as_deref(),
    }))
}

/// The Approve menu of a ticket waiting for the user's Approve, for the review bar's Approve and its menu; `None`
/// when what it needs can't be read (the bar then keeps its plain Approve).
pub(super) async fn approve_menu_of(app: &App, ticket: &Ticket) -> Option<board_page::ApproveMenu> {
    let project = ticket.key.project.to_string();
    let k = KeyParams {
        key: ticket.key.to_string(),
    };
    let (all, proposal, provider, flow) = tokio::join!(
        tickets(app, &project),
        app.service.send(Request::TicketMergeProposal(k.clone())),
        app.service.send(Request::TicketPrProvider(k)),
        super::board::flow(app, &project),
    );
    let Ok(Reply::MergeProposal(proposal)) = proposal else {
        return None;
    };
    let provider = match provider {
        Ok(Reply::PrProvider(p)) => Some(p),
        _ => None,
    };
    Some(board_page::approve_menu(
        ticket,
        &approve::menu_target(&proposal.target, &proposal.repos),
        &all.unwrap_or_default(),
        provider.as_ref(),
        Some(approve::menu_commits(proposal.commits, &proposal.repos)),
        &flow,
    ))
}

/// Squash & merge (and Retry): the Local merge with the confirmed message; `approve_anyway` after "changed since you
/// reviewed it". A merge that went through shows its toasts here.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "LocalMergeParams")]
pub struct MergeParams {
    pub key: String,
    pub message: String,
    #[serde(default)]
    pub approve_anyway: bool,
}

/// The merge message as the user left it in Approve & merge: kept on the ticket until it lands, so the dialog opens on
/// it again after a refusal, a close or a restart. The proposal itself (Use the proposed message) keeps nothing.
#[derive(Debug, Clone, Deserialize)]
pub struct KeepParams {
    pub key: String,
    pub message: String,
}

pub async fn keep_message(app: &App, params: KeepParams) -> Result<(), RequestError> {
    let proposal = match app
        .service
        .send(Request::TicketMergeProposal(KeyParams {
            key: params.key.clone(),
        }))
        .await?
    {
        Reply::MergeProposal(p) => p,
        other => return Err(unexpected("ticket.merge_proposal", &other)),
    };
    match app
        .service
        .send(Request::TicketKeepMessage(KeepMessageParams {
            key: params.key,
            edit: MessageEdit::Merge {
                message: approve::kept_edit(&proposal.message, &params.message),
            },
        }))
        .await?
    {
        Reply::Ok => Ok(()),
        other => Err(unexpected("ticket.keep_message", &other)),
    }
}

pub async fn local_merge(app: &App, params: MergeParams) -> Result<page::MergeResult, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let key = ticket.key.clone();
    // The message merged is kept first: if a hook refuses the merge, Approve & merge opens on it again.
    if let Err(e) = keep_message(
        app,
        KeepParams {
            key: params.key.clone(),
            message: params.message.clone(),
        },
    )
    .await
    {
        eprintln!("can't keep {key}'s edited merge message: {}", e.message);
    }
    // On a connection of its own: while it runs the Merge check (minutes, d0120) the board keeps its answers and
    // Stop reaches the service.
    let outcome = match app
        .service
        .send_alone(Request::TicketLocalMerge(LocalMergeParams {
            key: params.key,
            message: params.message,
            approve_anyway: params.approve_anyway,
        }))
        .await
    {
        Ok(Reply::LocalMerge(outcome)) => outcome,
        Ok(other) => return Err(unexpected("ticket.local_merge", &other)),
        Err(e) => {
            toast(
                app,
                ToastLevel::Error,
                format!("Approve & merge for {key} didn\u{2019}t go through"),
                Some(page::merge_failed_text(&e.message)),
            );
            return Err(e);
        }
    };
    let target = match &outcome {
        // Several repos: every landed repo's (tuq 136).
        otaq_core::review::LocalMergeOutcome::Merged { target, repos, .. } => {
            approve::landed_into(target, repos)
        }
        otaq_core::review::LocalMergeOutcome::Conflict { target, .. } => target.clone(),
        _ => match app
            .service
            .send(Request::TicketMergeProposal(KeyParams {
                key: key.to_string(),
            }))
            .await
        {
            Ok(Reply::MergeProposal(p)) => p.target,
            _ => String::new(),
        },
    };
    let all = tickets(app, &key.project.to_string())
        .await
        .unwrap_or_default();
    let result = page::merge_result(&ticket, &target, &outcome, &all);
    match &result {
        page::MergeResult::Merged { toasts } => {
            // The merged toast, the first, has Show changes when a hook changed what landed.
            let mut link = page::merged_toast_link(&key, &outcome);
            for t in toasts {
                app.notices.toast(NewToast {
                    link: link.take(),
                    ..NewToast::new(ToastLevel::Success, t.title.clone(), t.text.clone())
                });
            }
        }
        // A hook refused it: the refusal is on the ticket; the toast only points there, and a click on it opens it.
        page::MergeResult::OnTicket { toast: t } => {
            app.notices.toast(NewToast {
                ticket: Some(key.to_string()),
                ..NewToast::new(ToastLevel::Error, t.title.clone(), t.text.clone())
            });
        }
        _ => {}
    }
    Ok(result)
}

/// "Done, nothing to merge": the ticket finishes at once, counting as merged, with nothing merged. Its toasts show
/// here; a refusal (the branch has commits after all) is a toast too.
pub async fn done(app: &App, params: Params) -> Result<(), RequestError> {
    finish(app, params, false).await
}

/// The confirmation "Done, don't merge" opens: what won't land ("SHOP-18’s 3 commits won’t be merged; its branch is
/// kept"), counted now.
pub async fn done_not_merged_view(
    app: &App,
    params: Params,
) -> Result<DoneNotMergedView, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let proposal = match app
        .service
        .send(Request::TicketMergeProposal(KeyParams {
            key: params.key.clone(),
        }))
        .await?
    {
        Reply::MergeProposal(p) => p,
        other => return Err(unexpected("ticket.merge_proposal", &other)),
    };
    let mut view = approve::done_not_merged_view(&ticket, &proposal.target, proposal.commits);
    // Several repos: the commits of each repo that has some (tuq 136).
    if !proposal.repos.is_empty() {
        view.message = approve::not_merged_in_repos(&ticket.key, &proposal.repos);
    }
    Ok(view)
}

/// "Done, don't merge", confirmed: the ticket finishes as Done does, counting as merged, with its commits left on
/// the kept branch. Its toasts show here; a refusal is a toast too.
pub async fn done_not_merged(app: &App, params: Params) -> Result<(), RequestError> {
    finish(app, params, true).await
}

/// Done (`not_merged`: false) or Done, don't merge (true), and the toasts that say how it ended.
async fn finish(app: &App, params: Params, not_merged: bool) -> Result<(), RequestError> {
    let key = key_of(&params.key)?;
    let k = KeyParams { key: params.key };
    let (request, what) = if not_merged {
        (Request::TicketDoneNotMerged(k), "ticket.done_not_merged")
    } else {
        (Request::TicketDone(k), "ticket.done")
    };
    match app.service.send(request).await {
        Ok(Reply::Done(outcome)) => {
            let toasts = if not_merged {
                page::done_not_merged_toasts(&key, &outcome.started)
            } else {
                page::done_toasts(&key, &outcome.started)
            };
            for t in toasts {
                toast(app, ToastLevel::Success, t.title, t.text);
            }
            Ok(())
        }
        Ok(other) => Err(unexpected(what, &other)),
        Err(e) => {
            toast(
                app,
                ToastLevel::Error,
                format!("{key} couldn\u{2019}t be finished"),
                Some(e.message.clone()),
            );
            Err(e)
        }
    }
}

/// The picker "Merge into another ticket…" opens: the tickets whose branch can take this one's.
pub async fn merge_into_view(app: &App, params: Params) -> Result<MergeIntoPicker, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let hosts = match app
        .service
        .send(Request::TicketMergeIntoHosts(KeyParams {
            key: params.key.clone(),
        }))
        .await?
    {
        Reply::Tickets(list) => list,
        other => return Err(unexpected("ticket.merge_into_hosts", &other)),
    };
    Ok(approve::merge_into_picker(&ticket, &hosts))
}

/// A pick in the picker: merge `key` into `into`'s branch.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "MergeIntoParams")]
pub struct MergeIntoParams {
    pub key: String,
    pub into: String,
}

/// Merges the ticket into the picked one. Merged or not, the toast says what happened.
pub async fn merge_into(
    app: &App,
    params: MergeIntoParams,
) -> Result<approve::MergeIntoView, RequestError> {
    let key = key_of(&params.key)?;
    let outcome = match app
        .service
        .send(Request::TicketMergeInto(otaq_core::protocol::MergeIntoParams {
            key: params.key.clone(),
            into: params.into.clone(),
        }))
        .await
    {
        Ok(Reply::MergedInto(outcome)) => outcome,
        Ok(other) => return Err(unexpected("ticket.merge_into", &other)),
        Err(e) => {
            toast(
                app,
                ToastLevel::Error,
                format!("Merging {key} into {} failed", params.into),
                Some(e.message.clone()),
            );
            return Err(e);
        }
    };
    let view = approve::merge_into_view(&key, &outcome);
    match &view {
        approve::MergeIntoView::Merged { title, text } => {
            toast(app, ToastLevel::Success, title.clone(), Some(text.clone()));
        }
        approve::MergeIntoView::Refused { message } => toast(
            app,
            ToastLevel::Error,
            format!("Nothing was merged into {}", params.into),
            Some(message.clone()),
        ),
    }
    Ok(view)
}

/// The Send back dialog: every pending comment, the note field, who keeps waiting.
pub async fn send_back_view(app: &App, params: Params) -> Result<page::SendBackView, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let project = ticket.key.project.to_string();
    let (all, comments) = tokio::join!(
        tickets(app, &project),
        app.service.send(Request::ReviewComments(CommentsParams {
            key: params.key.clone(),
            round: None,
        })),
    );
    let comments = match comments? {
        Reply::ReviewComments(list) => list.comments,
        other => return Err(unexpected("review.comments", &other)),
    };
    let (flow, agents) = tokio::join!(
        super::board::flow(app, &project),
        super::editor::agent_facts(app, super::editor::of_ticket(&params.key)),
    );
    let skips = sb::skips(agents.as_ref());
    let back = sb::back_stage(&ticket, &flow, &skips);
    let to = back.map_or("Dev", |s| s.name.as_str());
    let footnote = back.and_then(|to| sb::runs_again(&ticket, &flow, to, &skips));
    Ok(page::send_back_view(&ticket, &comments, &all?, to, footnote))
}

/// The name of the stage a human check's Send back returns `ticket` to (d0131): its check's fails-go-to stage, the
/// ticket's skips (from `agents`, `ticket.agents`) included.
pub(super) fn send_back_stage(
    ticket: &Ticket,
    flow: &otaq_core::flow::Flow,
    agents: Option<&otaq_core::agents::facts::TicketAgents>,
) -> Option<String> {
    sb::back_stage(ticket, flow, &sb::skips(agents)).map(|s| s.name.clone())
}

/// Send back: the pending comments and the note go to the agent; `clear` is "Clear it and send" (d0048).
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "SendBackParams")]
pub struct SendBackParams {
    pub key: String,
    #[serde(default)]
    pub note: String,
    /// What the comment box holds: its files (CMT-13; tuq 001, 003; pasted text stays in the comment, tuq 112).
    #[serde(default)]
    pub attachments: Vec<super::attachments::Sent>,
    #[serde(default)]
    pub clear: bool,
    /// How many comments it sends, for the unsent-text question's wording.
    #[serde(default)]
    pub comments: u32,
}

pub async fn send_back(app: &App, params: SendBackParams) -> Result<Sent, RequestError> {
    let key = key_of(&params.key)?;
    match app
        .service
        .send(sb::request(
            &key,
            &params.note,
            super::attachments::sources(&params.attachments),
            params.clear,
        ))
        .await
    {
        Ok(Reply::Returned(ReturnOutcome::NeedsConfirmation {
            unclearable_by,
            prompt,
            ..
        })) => {
            Ok(Sent::Ask(Unsent::of(
                &UnsentPrompt::for_click(
                    key,
                    None,
                    sb::sending(params.comments as usize),
                    Click::SendBack { note: params.note },
                )
                .unclearable_by(unclearable_by)
                .over_prompt(prompt),
            )))
        }
        Ok(_) => {
            super::attachments::release(app, &params.attachments);
            Ok(Sent::Done)
        }
        Err(e) => {
            toast(
                app,
                ToastLevel::Error,
                format!("{key} wasn\u{2019}t sent back"),
                Some(e.message.clone()),
            );
            Err(e)
        }
    }
}

/// What a Pass did (FLW-14): the card moved on, or a click Delivery comes next and the page opens its choices
/// (today's Approve: the Local merge confirmation, the Open PR dialog, or the choice between them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ReviewPassed")]
pub enum Passed {
    Moved,
    LocalMerge,
    OpenPr,
    Either,
}

/// Pass on a human check (`ticket.pass`); a refusal is a toast.
pub async fn pass(app: &App, params: Params) -> Result<Passed, RequestError> {
    use otaq_core::flow::model::Delivers;
    use otaq_core::review::PassOutcome;
    let key = params.key;
    match app
        .service
        .send(Request::TicketPass(KeyParams { key: key.clone() }))
        .await
    {
        Ok(Reply::Passed(PassOutcome::Choose { delivers })) => Ok(match delivers {
            Delivers::Local => Passed::LocalMerge,
            Delivers::Pr => Passed::OpenPr,
            Delivers::Either => Passed::Either,
        }),
        Ok(Reply::Passed(PassOutcome::Moved { .. })) => Ok(Passed::Moved),
        Ok(other) => Err(unexpected("ticket.pass", &other)),
        Err(e) => {
            toast(
                app,
                ToastLevel::Error,
                format!("{key} didn\u{2019}t pass"),
                Some(e.message.clone()),
            );
            Err(e)
        }
    }
}

/// The Send back with PR comments dialog (FLW-16, `s03-50`).
pub async fn send_back_pr_view(app: &App, params: Params) -> Result<SendBackPrView, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let flow = super::board::flow(app, ticket.key.project.as_str()).await;
    check_dialogs::send_back_pr_view(&ticket, &flow).ok_or_else(|| {
        RequestError::plain(format!("{} has no PR to send back", ticket.key))
    })
}

/// Send back with PR comments (`ticket.send_back_pr`): the note goes with the PR's unresolved comments; `clear` is
/// "Clear it and send" (d0048).
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "SendBackPrParams")]
pub struct SendBackPrParams {
    pub key: String,
    #[serde(default)]
    pub note: String,
    /// What the comment box holds: its files (CMT-13; tuq 001, 003; pasted text stays in the comment, tuq 112).
    #[serde(default)]
    pub attachments: Vec<super::attachments::Sent>,
    #[serde(default)]
    pub clear: bool,
}

pub async fn send_back_pr(app: &App, params: SendBackPrParams) -> Result<Sent, RequestError> {
    let key = key_of(&params.key)?;
    let request = Request::TicketSendBackPr(otaq_core::protocol::FailParams {
        key: key.to_string(),
        note: params.note.trim().to_owned(),
        clear_first: params.clear,
        attachments: super::attachments::sources(&params.attachments),
    });
    match app.service.send(request).await {
        Ok(Reply::Returned(ReturnOutcome::NeedsConfirmation {
            unclearable_by,
            prompt,
            ..
        })) => {
            Ok(Sent::Ask(Unsent::of(
                &UnsentPrompt::for_click(
                    key,
                    None,
                    PR_COMMENTS_SENDING.to_owned(),
                    Click::SendBack { note: params.note },
                )
                .unclearable_by(unclearable_by)
                .over_prompt(prompt),
            )))
        }
        Ok(_) => {
            super::attachments::release(app, &params.attachments);
            Ok(Sent::Done)
        }
        Err(e) => {
            toast(
                app,
                ToastLevel::Error,
                format!("{key} wasn\u{2019}t sent back"),
                Some(e.message.clone()),
            );
            Err(e)
        }
    }
}

/// Exports the check dialogs' types (`generated.rs`' one line for T-0424).
#[cfg(test)]
pub fn export_check_types(cfg: &ts_rs::Config) -> Result<(), ts_rs::ExportError> {
    SendBackPrView::export_all(cfg)?;
    Passed::export_all(cfg)?;
    SendBackPrParams::export_all(cfg)?;
    Ok(())
}

/// What the unsent-text question says Send back with PR comments would type.
const PR_COMMENTS_SENDING: &str = "The PR\u{2019}s unresolved comments (the review feedback skill)";

async fn decision_list(app: &App, key: &str) -> Result<Vec<Decision>, RequestError> {
    match app
        .service
        .send(Request::DecisionList(KeyParams {
            key: key.to_owned(),
        }))
        .await?
    {
        Reply::Decisions(list) => Ok(list),
        other => Err(unexpected("decision.list", &other)),
    }
}

/// The recorded decisions the review lists (DEC-04): the ticket's own.
pub async fn decisions_of(app: &App, ticket: &Ticket) -> Result<Vec<Decision>, RequestError> {
    decision_list(app, &ticket.key.to_string()).await
}

/// How many open decisions Approve keeps now: "Approve · keeps N decisions" (DEC-05); 0 outside Ready for Review.
pub async fn open_decisions(app: &App, ticket: &Ticket) -> u32 {
    if !di::in_review(ticket) {
        return 0;
    }
    decisions_of(app, ticket)
        .await
        .map_or(0, |own| di::open_count(&own))
}

/// The Decisions section on the Files tab, under the agent summary; `null` when there is nothing to list.
pub async fn decisions(app: &App, params: Params) -> Result<Option<DecisionsSection>, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let own = decisions_of(app, &ticket).await?;
    Ok(di::section(&ticket, &own))
}

/// The read-only Decisions section in the Ticket tab, under "What and why" (DEC-03); `null` without decisions.
pub async fn ticket_decisions(
    app: &App,
    params: Params,
) -> Result<Option<DecisionsSection>, RequestError> {
    let ticket = ticket(app, &params.key).await?;
    let own = decisions_of(app, &ticket).await?;
    Ok(di::ticket_tab(&ticket, &own))
}

/// The decision Change… was pressed on: `SHOP-23#1`.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "DecisionChangeViewParams")]
pub struct ChangeViewParams {
    pub id: String,
}

async fn decision_by_id(app: &App, id: &str) -> Result<(Decision, Ticket), RequestError> {
    let parsed: otaq_core::decisions::DecisionId = id
        .parse()
        .map_err(|_| RequestError::plain(format!("not a decision: {id}")))?;
    let ticket = ticket(app, &parsed.ticket.to_string()).await?;
    let decision = decision_list(app, &ticket.key.to_string())
        .await?
        .into_iter()
        .find(|d| d.id == parsed)
        .ok_or_else(|| RequestError::plain(format!("no decision {id}")))?;
    Ok((decision, ticket))
}

/// The dialog Change… opens (DEC-06): "Change this decision" (Send back).
pub async fn change_view(app: &App, params: ChangeViewParams) -> Result<ChangeView, RequestError> {
    let (decision, ticket) = decision_by_id(app, &params.id).await?;
    let comments = match app
        .service
        .send(Request::ReviewComments(CommentsParams {
            key: ticket.key.to_string(),
            round: None,
        }))
        .await
    {
        Ok(Reply::ReviewComments(list)) => list.comments.len() as u32,
        _ => 0,
    };
    Ok(dc::view(&decision, &ticket, comments))
}

/// Send back to the agent (`text`); `clear` is "Clear it and send"
/// (d0048), `comments` the pending line comments for that question's wording.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(rename = "DecisionChangeParams")]
pub struct ChangeParams {
    pub id: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub clear: bool,
    #[serde(default)]
    pub comments: u32,
}

pub async fn change(app: &App, params: ChangeParams) -> Result<Sent, RequestError> {
    let ticket_key = params
        .id
        .split_once('#')
        .map_or(params.id.as_str(), |(k, _)| k)
        .to_owned();
    match app
        .service
        .send(Request::DecisionChange(DecisionChangeParams {
            id: params.id.clone(),
            text: params.text.clone(),
            clear_first: params.clear,
        }))
        .await
    {
        Ok(Reply::DecisionChanged(ChangeOutcome::NeedsConfirmation {
            ticket,
            unclearable_by,
            prompt,
        })) => Ok(Sent::Ask(Unsent::of(
            &UnsentPrompt::for_click(
                ticket,
                None,
                sb::sending(params.comments as usize),
                Click::SendBack {
                    note: params.text.unwrap_or_default(),
                },
            )
            .unclearable_by(unclearable_by)
            .over_prompt(prompt),
        ))),
        Ok(Reply::DecisionChanged(_)) => Ok(Sent::Done),
        Ok(other) => Err(unexpected("decision.change", &other)),
        Err(e) => {
            let title = format!("{ticket_key} wasn\u{2019}t sent back");
            toast(app, ToastLevel::Error, title, Some(e.message.clone()));
            Err(e)
        }
    }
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

    #[tokio::test(flavor = "multi_thread")]
    async fn review_dialogs_refuse_a_ticket_not_in_review() {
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

        let available = table(&h.app, "review.available", json!({ "key": key }))
            .await
            .unwrap();
        assert_eq!(available, json!({ "approve": false, "pass": false, "send_back": false }));

        let view = table(&h.app, "review.send_back_view", json!({ "key": key }))
            .await
            .unwrap();
        // Not in a human check, so no fails-go-to stage: the dialog falls back to Dev (it refuses to send anyway).
        assert_eq!(view["title"], "Send back to Dev");
        assert_eq!(view["comments"], json!([]));

        let refused = table(
            &h.app,
            "review.send_back",
            json!({ "key": key, "note": "again" }),
        )
        .await
        .unwrap_err();
        assert!(!refused.message.is_empty());
        let merge = table(
            &h.app,
            "review.local_merge",
            json!({ "key": key, "message": "x" }),
        )
        .await;
        assert!(merge.is_err(), "{merge:?}");

        // A recorded decision is read back, but a ticket that hasn't reached its review lists none (DEC-04).
        let recorded = h
            .app
            .service
            .send(Request::DecisionRecord(
                otaq_core::protocol::DecisionRecordParams {
                    key: key.clone(),
                    decision: otaq_core::decisions::NewDecision {
                        question: "Split fullName everywhere, or only in the profile form?".into(),
                        built: "only in the profile form".into(),
                        other_options: vec!["everywhere".into()],
                        why: "the description only mentions the profile form".into(),
                    },
                },
            ))
            .await;
        assert!(matches!(recorded, Ok(Reply::Decision(_))), "{recorded:?}");
        let own = decisions_of(&h.app, &created).await.unwrap();
        assert_eq!(own.len(), 1);
        assert_eq!(open_decisions(&h.app, &created).await, 0, "not in review");
        let section = table(&h.app, "review.decisions", json!({ "key": key }))
            .await
            .unwrap();
        assert_eq!(section, Value::Null);

        // The Ticket tab lists it read-only while the ticket isn't approved (DEC-03).
        let tab = table(&h.app, "review.ticket_decisions", json!({ "key": key }))
            .await
            .unwrap();
        assert_eq!(tab["count"], 1);
        assert_eq!(
            tab["hint"],
            "recorded by the agent \u{b7} you keep or change them in review"
        );
        assert_eq!(tab["groups"][0]["items"][0]["change"], false);

        // Change… opens "Change this decision", prefilled; the service refuses it outside Ready for Review.
        let id = format!("{key}#1");
        let view = table(&h.app, "review.change_view", json!({ "id": id }))
            .await
            .unwrap();
        assert_eq!(view["kind"], "send_back");
        assert_eq!(view["title"], "Change this decision");
        assert_eq!(view["text"], "everywhere");
        let refused = table(
            &h.app,
            "review.change",
            json!({ "id": id, "text": "Split fullName everywhere" }),
        )
        .await
        .unwrap_err();
        assert!(!refused.message.is_empty());
        h.service.stop_all().await;
    }
}

#[cfg(test)]
mod git_steps_tests;
#[cfg(test)]
mod hand_over_tests;
#[cfg(test)]
mod merge_check_tests;
#[cfg(test)]
mod manual_check_tests;
#[cfg(test)]
mod second_round_tests;
