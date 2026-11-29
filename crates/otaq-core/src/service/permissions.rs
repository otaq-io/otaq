//! Maps every request to the [`Action`] the permission policy judges (CLI-02, CLI-03, CLI-07). The match is
//! exhaustive, so a new request can't be added without saying what it does.

use crate::board::batch::{BatchTicket, Ref};
use crate::board::stage_choices::Chooser;
use crate::board::tickets::{Ticket, is_never_started};
use crate::board::{Board, BoardError};
use crate::caller::Caller;
use crate::policy::{Action, Names, TicketFacts, authorize_in_stage};
use crate::protocol::Request;

/// Checks `request` for `caller` before it runs, and returns the action it was judged as. The user passes
/// without any lookup (`None`); every other caller (an agent, a validator, a Project agent) is judged
/// by the policy.
pub(super) async fn check(
    caller: &Caller,
    request: &Request,
    board: &Board,
) -> Result<Option<Action>, BoardError> {
    if *caller == Caller::User {
        return Ok(None);
    }
    let action = action_for(caller, request, board).await?;
    let caller_name = match caller {
        // Only the terminal rule names a Project agent and its project (CLI-09).
        Caller::ProjectAgent { agent, .. } if matches!(action, Action::ReadTerminal { .. }) => {
            Some(project_agent_name(board, agent).await)
        }
        _ => None,
    };
    let project_name = match caller {
        Caller::ProjectAgent { project, .. } if matches!(action, Action::ReadTerminal { .. }) => {
            board.project(project).await.ok().map(|p| p.name)
        }
        _ => None,
    };
    let names = Names {
        caller: caller_name.as_deref(),
        project: project_name.as_deref(),
    };
    let stage = stage_name(caller, board).await;
    authorize_in_stage(caller, names, stage.as_deref(), &action)?;
    Ok(Some(action))
}

/// What an agent's request says about the agent (d0119, d0042, d0027).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentActivity {
    /// A hook, or the status line's bookkeeping (`usage.record_limits`): never the agent running a command.
    Bookkeeping,
    /// A read-only `otaq` command the agent ran (`prime`, `diff files`, `ping`): it changes no status and moves no
    /// last signal.
    Reads,
    /// A command that acts (writes): the agent is at it again. It clears Needs you and Idle and moves the last
    /// signal; it never clears an open question.
    Acts,
}

/// Which requests count as the agent acting (d0119): only those that act. `action` is what the policy judged
/// `request` as ([`check`]).
pub(crate) fn agent_activity(request: &Request, action: &Action) -> AgentActivity {
    match request {
        Request::Hook(_) | Request::HookRepos(_) | Request::UsageRecordLimits(_) => {
            AgentActivity::Bookkeeping
        }
        // A Project agent naming itself and asking (the handler refuses everyone else): judged as reads, they act.
        Request::AgentName(_) | Request::AgentAsk(_) | Request::AgentAskHuman(_) => {
            AgentActivity::Acts
        }
        _ => match action {
            Action::Read | Action::ReadTerminal { .. } => AgentActivity::Reads,
            _ => AgentActivity::Acts,
        },
    }
}

/// The name of the stage a ticket session's stage run is in, for its refusals (STG-10), on every flow (Q269, AGM-10):
/// "NOTE-1's Validate check can only give its verdict". None for a session with no stage run.
pub(super) async fn stage_name(caller: &Caller, board: &Board) -> Option<String> {
    let (Caller::Agent {
        ticket, session, ..
    }
    | Caller::Validator {
        ticket, session, ..
    }) = caller
    else {
        return None;
    };
    let run = crate::caller::SessionStage::of(board.store().pool(), session)
        .await
        .ok()??;
    let flow = board.effective_flow(ticket.project.as_str()).await.ok();
    Some(
        flow.as_ref()
            .and_then(|f| f.stage(&run.stage))
            .map_or(run.stage.clone(), |s| s.name.clone()),
    )
}

/// Who sets stage choices in a request (AGM-08, AGM-11): the user, the Project agent by its name, or a ticket's agent
/// by the agent its session runs ("Spec writer").
pub(super) async fn chooser(caller: &Caller, board: &Board) -> Chooser {
    match caller {
        Caller::User => Chooser::User,
        Caller::ProjectAgent { agent, .. } => Chooser::ProjectAgent {
            name: project_agent_name(board, agent).await,
        },
        Caller::Agent {
            ticket, session, ..
        }
        | Caller::Validator {
            ticket, session, ..
        }
        | Caller::Helper {
            ticket, session, ..
        } => {
            let name: Option<Option<String>> =
                sqlx::query_scalar("SELECT agent_name FROM sessions WHERE id = ?")
                    .bind(session)
                    .fetch_optional(board.store().pool())
                    .await
                    .ok()
                    .flatten();
            Chooser::TicketAgent {
                name: name
                    .flatten()
                    .unwrap_or_else(|| format!("{ticket}'s agent")),
            }
        }
    }
}

/// A Project agent's name ("New conversation" until named, PAG-04).
async fn project_agent_name(board: &Board, agent: &str) -> String {
    let name: Option<(Option<String>,)> =
        sqlx::query_as("SELECT name FROM project_agents WHERE id = ?")
            .bind(agent)
            .fetch_optional(board.store().pool())
            .await
            .ok()
            .flatten();
    name.and_then(|(name,)| name)
        .unwrap_or_else(|| crate::project_agents::NEW_AGENT.to_owned())
}

async fn facts(board: &Board, key: &str) -> Result<TicketFacts, BoardError> {
    let ticket = board.ticket(key).await?;
    Ok(facts_of(ticket))
}

fn facts_of(ticket: Ticket) -> TicketFacts {
    TicketFacts {
        backlog: ticket.place.is_backlog() && !ticket.has_started(),
        never_started: is_never_started(&ticket),
        id: ticket.id,
        label: ticket.key.to_string(),
        created_by: ticket.created_by,
    }
}

/// A batch creates tickets (always allowed) and links them: each link is judged with the new tickets created
/// by the caller. A Plan on any of its tickets is judged too.
async fn batch_action(
    caller: &Caller,
    tickets: &[BatchTicket],
    board: &Board,
) -> Result<Action, BoardError> {
    let new = |n: usize| TicketFacts {
        id: format!("batch:{n}"),
        label: format!("the new ticket \"{}\"", tickets[n].title),
        created_by: caller.actor(None),
        backlog: true,
        never_started: true,
    };
    let mut actions: Vec<Action> = tickets.iter().map(|_| Action::CreateTicket).collect();
    // A Plan on any ticket refuses the whole batch for Noyan, before anything is created (T11).
    if tickets.iter().any(|t| !t.plan.trim().is_empty()) {
        actions.insert(0, Action::WritePlan);
    }
    // Choices first: a ticket agent may set them on the tickets it creates (d0129), Noyan on Backlog ones.
    for (n, ticket) in tickets.iter().enumerate() {
        if !ticket.choices.is_empty() {
            actions.insert(0, Action::SetChoices(new(n)));
        }
    }
    for (n, ticket) in tickets.iter().enumerate() {
        for dep in &ticket.depends_on {
            let parent = match board.batch_ref(tickets, dep).await? {
                Ref::Batch(m) => new(m),
                Ref::Existing(t) => facts_of(*t),
            };
            actions.push(Action::Dependency {
                child: new(n),
                parent,
            });
        }
    }
    Ok(Action::All(actions))
}

async fn action_for(
    caller: &Caller,
    request: &Request,
    board: &Board,
) -> Result<Action, BoardError> {
    use Request as R;
    Ok(match request {
        R::Ping
        | R::ServiceStatus
        | R::StartupReport
        | R::Subscribe(_)
        | R::ToolsCheck
        | R::GitToolsCheck
        | R::GitMissingIdentity(_)
        | R::OnboardingState
        | R::NotificationsState
        | R::AgentsPauseCounts(_)
        | R::ProjectList
        | R::ProjectProbe(_)
        | R::ProjectReposInside(_)
        | R::ProjectSharedDocs(_)
        | R::ProjectBranches(_)
        | R::SkillsList(_)
        | R::ProjectPrProvider(_)
        | R::ProjectRepoPrProvider(_)
        | R::TicketPrFlow(_)
        | R::TicketPrProvider(_)
        | R::TicketQuestions(_)
        | R::TicketMessages(_)
        | R::TicketHumanAnswers(_)
        | R::TicketPrBranchCheck(_)
        | R::BoardSnapshot(_)
        | R::TicketGet(_)
        | R::TicketList(_)
        | R::DepReadiness(_)
        | R::SchedulerStatus
        | R::UsageSummary(_)
        | R::UsageSessions(_)
        | R::UsageActivity
        | R::TicketAgentEdits(_)
        | R::TicketDeletePreview(_)
        | R::TicketHistory(_)
        | R::DiffFiles(_)
        | R::DiffFile(_)
        | R::FilesTree(_)
        | R::FilesSearch(_)
        | R::FilesRead(_)
        | R::FilesDiff(_)
        | R::FilesChanges(_)
        | R::FilesRepos(_)
        | R::FilesStages(_)
        | R::FilesProjectTree(_)
        | R::FilesProjectSearch(_)
        | R::FilesProjectRead(_)
        | R::FilesProjectDiff(_)
        | R::FilesProjectChanges(_)
        | R::FilesProjectRepoChanges(_)
        | R::FilesProjectSources(_)
        | R::ReviewComments(_)
        | R::ReviewFeedback(_)
        | R::TicketMergeProposal(_)
        | R::TicketMergeIntoHosts(_)
        | R::TicketApproveCheck(_)
        | R::TicketConflict(_)
        | R::TicketPrime(_)
        | R::DecisionList(_)
        | R::TicketPrimeValidate(_)
        | R::TicketValidations(_)
        | R::DepTree(_)
        | R::DepCycles(_)
        | R::SettingsGet
        | R::ProjectSettingsGet(_)
        | R::FlowCurrent(_)
        | R::FlowVersions(_)
        | R::FlowProposal(_)
        | R::FlowDraft(_)
        | R::FlowModelMarks(_)
        | R::FlowWaiting(_)
        | R::SessionList(_)
        | R::SessionBeforeRestart(_)
        | R::NeedsYouList
        | R::NeedsYouCounts
        | R::CleanupScan
        | R::WarmList
        | R::SessionAttach(_)
        | R::SessionDetach(_)
        | R::SessionUnsent(_)
        | R::RunStatus(_)
        | R::RunApps(_)
        | R::RunList
        | R::ProjectTerminalCreated(_)
        | R::ProjectTerminalList(_)
        | R::ProjectAgentList(_)
        | R::ProjectAgentPrime(_)
        | R::ProjectAgentCreated(_) => Action::Read,
        // Only a Project agent names itself and asks with these (the handler refuses everyone else).
        R::AgentName(_) | R::AgentAsk(_) | R::AgentAskHuman(_) => Action::Read,
        R::ProjectAgentAnswer(_) => Action::UserOnly("answer Noyan"),
        R::ProjectAgentSend(_) => Action::UserOnly("message Noyan"),
        // A hook only ever signals the caller's own session.
        R::Hook(_) => Action::Read,
        // The dispatcher reads only its own session's repos.
        R::HookRepos(_) => Action::Read,
        // Bookkeeping from the agent's own status line: the plan windows Claude Code reported.
        R::UsageRecordLimits(_) => Action::Read,
        R::AgentsModels(_) => Action::Read,
        R::TicketAgents(_) => Action::Read,
        R::BoardAgents(_) => Action::Read,
        R::BoardHelpers(_) => Action::Read,
        // Starts the tool: only the user's Settings → Agents asks for it.
        R::AgentsModelsRefresh(_) => Action::UserOnly("read the model lists again"),
        R::AgentsModelsRetry(_) => Action::UserOnly("read the model lists again"),

        R::TicketUpdate(p) => {
            let target = facts(board, &p.key).await?;
            let fields = crate::board::tickets::TicketUpdate {
                choices: Vec::new(),
                by_user: false,
                ..p.update.clone()
            };
            let edit = match (p.update.choices.is_empty(), fields == Default::default()) {
                (true, _) => Action::EditTicket(target),
                // Choices only: the choice rule alone.
                (false, true) => Action::SetChoices(target),
                (false, false) => Action::All(vec![
                    Action::SetChoices(target.clone()),
                    Action::EditTicket(target),
                ]),
            };
            // Writing a Plan, or clearing one, is judged first: Noyan is intake only (T11).
            match p.update.plan {
                Some(_) => Action::All(vec![Action::WritePlan, edit]),
                None => edit,
            }
        }
        R::TicketSetChoice(p) => Action::SetChoices(facts(board, &p.key).await?),
        R::TicketChoices(_) => Action::Read,
        // A helper asks the agent in charge (d0133 audit 3): its own ticket only.
        R::TicketAskHuman(p) if matches!(caller, Caller::Helper { .. }) => {
            Action::AskInCharge(facts(board, &p.key).await?)
        }
        // Asking to send it back to an earlier stage: its work agent or its checker.
        R::TicketAskHuman(p) if p.send_back.is_some() => {
            Action::AskSendBack(facts(board, &p.key).await?)
        }
        R::TicketAskHuman(p) => Action::ChangeTicket(facts(board, &p.key).await?),
        R::DecisionRecord(p) => Action::ChangeTicket(facts(board, &p.key).await?),
        R::DecisionChange(_) => Action::UserOnly("change recorded decisions"),
        // Ending a stage changes the agent's own ticket (CLI-02, AGM-10); a check session may only give its verdict.
        R::TicketStageNext(p) | R::TicketStageDone(p) => {
            Action::ChangeTicket(facts(board, &p.key).await?)
        }
        R::ValidationVerdict(p) => Action::Verdict(facts(board, &p.key).await?),
        // The ticket's own agent runs its helpers; the handler checks it is the agent in charge (d0133).
        R::HelperStart(crate::protocol::HelperStartParams { key, .. })
        | R::HelperList(crate::protocol::KeyParams { key })
        | R::HelperDiff(crate::protocol::HelperPieceParams { key, .. })
        | R::HelperMerge(crate::protocol::HelperPieceParams { key, .. }) => {
            Action::Helpers(facts(board, key).await?)
        }
        R::HelperBack(p) | R::HelperAnswer(p) | R::HelperDrop(p) => {
            Action::Helpers(facts(board, &p.key).await?)
        }
        R::HelperPassOn(p) => Action::Helpers(facts(board, &p.key).await?),
        // A helper hands its own piece back and reads its prime; the handler finds its piece by its session.
        R::HelperDone(p) => Action::HandBack(facts(board, &p.key).await?),
        R::HelperPrime(_) => Action::Read,
        R::TicketValidationAction(_) => Action::UserOnly("act on a validation"),
        R::TicketCreateFromNote(_) => Action::UserOnly("create tickets from validation notes"),
        R::TicketPrPropose(p) => Action::ChangeTicket(facts(board, &p.key).await?),
        R::TicketPrOpened(p) => Action::ChangeTicket(facts(board, &p.key).await?),
        R::TicketDeliveryMessage(p) => Action::ChangeTicket(facts(board, &p.key).await?),
        R::TicketBranchRename(p) => Action::ChangeTicket(facts(board, &p.key).await?),
        // Asking changes the asker's own ticket; answering, the ticket that was asked (CLI-02).
        R::TicketAsk(p) => Action::ChangeTicket(facts(board, &p.key).await?),
        R::MessageAnswer(p) => {
            let message = board.message(&p.id).await?;
            let asker = match &message.from {
                Some(from) => Some(facts(board, &from.to_string()).await?),
                None => None,
            };
            Action::Answer {
                asker,
                asked: facts(board, &message.to.to_string()).await?,
            }
        }
        // Its own narrower rule, not "read anything" (CLI-09, d0087).
        R::TicketTerminal(p) => {
            let target = board.ticket(&p.key).await?;
            Action::ReadTerminal {
                project: target.key.project.to_string(),
                target: facts_of(target),
            }
        }
        // A first comment at creation is the user's (RPT-03): the New ticket form's report.
        R::TicketCreate(input) if input.first_comment.is_some() => {
            Action::UserOnly("post a new ticket's first comment")
        }
        // A Plan at creation is judged first: Noyan is intake only (T11).
        R::TicketCreate(input) if !input.plan.trim().is_empty() => {
            Action::All(vec![Action::WritePlan, Action::CreateTicket])
        }
        R::TicketCreate(_) => Action::CreateTicket,
        R::TicketCreateBatch(p) => batch_action(caller, &p.tickets, board).await?,
        R::DepAdd(p) | R::DepRemove(p) => Action::Dependency {
            child: facts(board, &p.child).await?,
            parent: facts(board, &p.parent).await?,
        },

        // The flow editor's buttons are the user's (FLW-04, FLW-06); proposing is a Project agent's too (FLW-03).
        R::FlowApply(_)
        | R::FlowCancelProposal(_)
        | R::FlowCancelWaiting(_)
        | R::FlowApplyNowPlan(_)
        | R::FlowApplyNow(_)
        | R::FlowProposeFrom(_)
        | R::FlowAskForChanges(_)
        | R::FlowDraftUpdate(_) => Action::UserOnly("change flows"),
        R::FlowShow(_) => Action::Read,
        R::FlowPropose(p) => Action::ProposeFlow {
            project: board.project(&p.project).await?.key,
        },
        // Writing a stage's skill is part of changing the flow (FED-06): the user, or a Project agent of the project,
        // in the folder Otaq gives it.
        R::FlowWriteSkill(p) => Action::ProposeFlow {
            project: board.project(&p.project).await?.key,
        },
        R::ServiceStop => Action::UserOnly("stop the background service"),
        R::ServiceStopAgents => Action::UserOnly("stop every agent and the background service"),
        R::DismissTrustNote => Action::UserOnly("dismiss notices"),
        R::ServiceSummaryShown => Action::UserOnly("report the after-restart dialog"),
        R::NotificationsAskAnswered => Action::UserOnly("answer the notifications ask"),
        R::NotificationsDismissBlocked => Action::UserOnly("dismiss notices"),
        // A pause never lifts on its own, and no agent stops or starts the others (PAU-01, d0112).
        R::AgentsPause(_) | R::AgentsResume(_) => Action::UserOnly("pause or resume agents"),
        R::ProjectAdd(_)
        | R::ProjectUpdate(_)
        | R::ProjectRepoBase(_)
        | R::ProjectRemove(_)
        | R::ProjectRepoAdd(_)
        | R::ProjectRepoRemove(_)
        | R::ProjectRepoHome(_)
        | R::ProjectHomeMake(_)
        | R::ProjectNoHome(_) => Action::UserOnly("change projects"),
        R::TicketMove(_) | R::TicketDrag(_) => Action::UserOnly("move tickets"),
        R::TicketPin(_) | R::TicketUnpin(_) => Action::UserOnly("pin tickets"),
        R::TicketAgentEditsSeen(_) => Action::UserOnly("mark agent edits as seen"),
        R::TicketDelete(p) => Action::DeleteTicket(facts(board, &p.key).await?),
        R::TicketRetryStart(_) => Action::UserOnly("retry starts"),
        R::TicketCheckAgain(_) => Action::UserOnly("check again"),
        R::TicketClose(_) => Action::UserOnly("close tickets"),
        R::TicketReopen(_) => Action::UserOnly("reopen tickets"),
        R::TicketPark(_) => Action::UserOnly("park tickets"),
        R::TicketResume(_) | R::TicketRetryResume(_) | R::TicketsResumeAll(_) => {
            Action::UserOnly("resume agents")
        }
        R::TicketStartFromScratch(_) => Action::UserOnly("start agents from scratch"),
        R::NeedsYouAnswer(_) => Action::UserOnly("answer agents"),
        R::UsageMarkLimit(_) => Action::UserOnly("mark agents as stopped by the usage limit"),
        R::CleanupDelete(_) => Action::UserOnly("delete leftovers"),
        R::UninstallScan | R::UninstallRemove(_) => Action::UserOnly("run the uninstall"),
        R::WarmClear(_) => Action::UserOnly("clear warm builds"),
        // The ticket's own agent and check start, stop and read its Run (agents run the app); the user's Run is guarded by Runs.
        R::RunStart(p) | R::RunStop(p) | R::RunRestart(p) => {
            Action::Run(facts(board, &p.key).await?)
        }
        R::RunLog(p) => Action::Run(facts(board, &p.key).await?),
        R::RunSet(p) => Action::Run(facts(board, &p.key).await?),
        R::RunCommandUndo(_) => Action::UserOnly("undo a run command"),
        R::RunSuggest(_) | R::RunSuggestCancel(_) => {
            Action::UserOnly("ask the agent for a run command")
        }
        R::ShellOpen(_) | R::ProjectTerminalOpen(_) | R::ToolTerminalOpen(_) => {
            Action::UserOnly("open shells")
        }
        R::GitSetIdentity(_) => Action::UserOnly("change your git settings"),
        R::ProjectTerminalClose(_) => Action::UserOnly("close terminals"),
        R::ProjectAgentOpen(_) | R::ProjectAgentResume(_) => {
            Action::UserOnly("open conversations with Noyan")
        }
        R::ProjectAgentClose(_) | R::ProjectAgentCloseEnded(_) => {
            Action::UserOnly("close conversations with Noyan")
        }
        R::ProjectAgentRename(_) => Action::UserOnly("rename conversations with Noyan"),
        R::ProjectAgentUndone(_) => Action::UserOnly("undo Noyan's changes"),
        R::ProjectTerminalDismiss(_) => Action::UserOnly("dismiss the Project terminal's summary"),
        R::TicketSubmitByUser(_) => Action::UserOnly("submit for review in the user's name"),
        R::SettingsSet(_)
        | R::SettingsOsDark(_)
        | R::ProjectSettingsSet(_)
        | R::ProjectRepoSettingsSet(_)
        | R::ProjectRepoMcpServerSet(_) => Action::UserOnly("change settings"),
        R::ProjectViewSet(_) => Action::UserOnly("change the board's view"),
        // Noyan's model is the user's (UX-70).
        R::NoyanStartsOn => Action::Read,
        R::NoyanSetStartsOn(_) => Action::UserOnly("change the model Noyan starts on"),
        // Agent tools and limits per tool are the user's (d0086).
        R::AgentToolsList
        | R::AgentToolsRecheck(_)
        | R::AgentToolsSetHidden(_)
        | R::AgentToolsSignIn(_)
        | R::AgentToolsInstall(_)
        | R::AgentToolsDisconnect(_) => Action::UserOnly("manage agent tools"),
        R::LimitsResumeTool(_) => Action::UserOnly("resume a tool's agents"),
        R::RecentItems(_) => Action::UserOnly("use the command palette"),
        // Settings → About's tuq line: nothing secret, read by anyone.
        R::TuqVersions => Action::Read,
        R::ReviewCommentAdd(_)
        | R::ReviewCommentReply(_)
        | R::ReviewCommentEdit(_)
        | R::ReviewCommentDelete(_) => Action::UserOnly("write review comments"),
        // Ticket comments (CMT-04): read by anyone; written by the policy's rules, edits judged by their author.
        R::TicketComments(_) | R::TicketReport(_) => Action::Read,
        // Manual checks (d0125): read by anyone, ticked only by the user.
        R::TicketManualChecks(_) => Action::Read,
        R::TicketManualCheckTick(_) => Action::UserOnly("tick manual checks"),
        R::TicketCommentPost(p) => Action::Comment {
            target: facts(board, &p.key).await?,
            own: None,
        },
        R::TicketCommentEdit(crate::protocol::TicketCommentEditParams { key, n, .. })
        | R::TicketCommentDelete(crate::protocol::TicketCommentParams { key, n }) => {
            Action::Comment {
                target: facts(board, key).await?,
                own: Some(board.is_own_comment(caller, key, *n).await?),
            }
        }
        R::TicketFail(_) => Action::UserOnly("send tickets back"),
        R::TicketPass(_) => Action::UserOnly("pass human checks"),
        R::TicketLocalMerge(_)
        | R::TicketDone(_)
        | R::TicketDoneNotMerged(_)
        | R::TicketMergeCheckStop(_)
        | R::TicketMergeInto(_) => Action::UserOnly("merge tickets"),
        R::TicketGitStop(_) => Action::UserOnly("stop git steps"),
        R::TicketMarkMerged(_) | R::TicketMarkClosed(_) | R::TicketMarkPr(_) => {
            Action::UserOnly("mark pull requests")
        }
        R::TicketFollowUp(_) => Action::UserOnly("follow up on closed pull requests"),
        R::TicketKeepMessage(_) => Action::UserOnly("edit merge and pull request messages"),
        R::MessageResume(_) => Action::UserOnly("resume finished tickets to answer"),
        R::TicketOpenPr(_) | R::TicketPrConfirm(_) | R::TicketPrCancel(_) | R::TicketPrRetry(_) => {
            Action::UserOnly("open or push pull requests")
        }
        R::TicketSendBackPr(_) => Action::UserOnly("send tickets back"),
        R::SessionResize(_)
        | R::SessionInput(_)
        | R::SessionDeliverNow(_)
        | R::SessionSendAgain(_)
        | R::SessionFocus(_) => Action::UserOnly("type into sessions"),
        R::AppFocus(_) => Action::UserOnly("report the app's window focus"),
        R::AppFirstHide | R::AppFirstHidePending | R::AppFirstHideShown => {
            Action::UserOnly("report the app's window hiding")
        }
        R::UpdatePrefs | R::UpdateSetPrefs(_) => Action::UserOnly("change the update settings"),
        R::HintsSeen | R::HintDismiss(_) => Action::UserOnly("dismiss hints"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_tools::Tool;
    use crate::protocol::{AgentAskHumanParams, HookParams, KeyParams, RecordLimitsParams};

    /// T-0489 (d0119): only requests that act count as the agent acting; reads and the status line don't.
    #[test]
    fn which_requests_count_as_the_agent_acting() {
        let key = || KeyParams {
            key: "SHOP-1".into(),
        };
        let limits = Request::UsageRecordLimits(RecordLimitsParams {
            tool: Tool::Claude,
            windows: Vec::new(),
        });
        assert_eq!(
            agent_activity(&limits, &Action::Read),
            AgentActivity::Bookkeeping
        );
        let hook = Request::Hook(HookParams {
            tool: Tool::Claude,
            event: "Stop".into(),
            payload: serde_json::Value::Null,
            role: None,
        });
        assert_eq!(
            agent_activity(&hook, &Action::Read),
            AgentActivity::Bookkeeping
        );
        for read in [
            Request::Ping,
            Request::TicketPrime(key()),
            Request::DiffFiles(crate::protocol::KeyRepoParams {
                key: key().key,
                repo: None,
            }),
        ] {
            assert_eq!(
                agent_activity(&read, &Action::Read),
                AgentActivity::Reads,
                "{read:?}"
            );
        }
        let ask = Request::AgentAskHuman(AgentAskHumanParams {
            question: "Import closed issues too?".into(),
            options: Vec::new(),
            notes: Vec::new(),
            recommended: Vec::new(),
            multiple: false,
        });
        assert_eq!(agent_activity(&ask, &Action::Read), AgentActivity::Acts);
    }
}
