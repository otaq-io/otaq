//! The PR dialogs as the Tauri page draws them (T-0227; REV-10, REV-11, REV-12, REV-13, REV-14, CLS-02, UI-07;
//! d0041, d0050, d0051, d0059): [`pr_dialog`] turned into plain, serialized shapes. *07 → Open PR · skill is
//! preparing…, confirmation, pushing, success, invalid or taken branch name, not logged in, Approve · Push to PR #481,
//! Push to PR · confirmation*; *05 → SHOP-26 · Approved, PR open*.
//!
//! The page keeps only the fields as the user types them and the click; the dialog's state (the proposal filled once,
//! the debounced name check) stays in [`PrDialog`].

use otaq_core::board::tickets::Ticket;
use otaq_core::pr::flow::{FlowKind, PrFlowView};
use serde::Serialize;
use ts_rs::TS;

use crate::machine::this_machine;
use crate::view_models::card::{age_label, pr_provider_label};
use crate::view_models::pr_dialog::{self as pd, PrDialog, Stage};
use crate::view_models::review_page::ToastText;
use crate::view_models::toasts::{NewToast, ToastLevel, ToastLink};

/// One editable commit message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "PrCommitField")]
pub struct CommitView {
    pub sha: String,
    pub message: String,
    /// It still holds the message the project's commit-msg hook refused at the last confirm: the field is marked.
    pub refused: bool,
    /// The repo it was made in, when the ticket's PRs are in several repos (tuq 136): the field's label names it,
    /// "backend · a1b2c3d4". Absent for one repo.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub repo: Option<String>,
}

/// The line under the branch name: "Valid name · not taken on origin", or the problem in red.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "PrBranchHint")]
pub struct HintView {
    pub text: String,
    pub error: bool,
}

/// A pushing step's mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "PrStepState")]
pub enum StepState {
    Done,
    Running,
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "PrStep")]
pub struct StepView {
    pub text: String,
    pub state: StepState,
}

/// Where the dialog is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(rename = "PrStage")]
pub enum StageView {
    /// *Open PR · not logged in* (UI-07): the exact command; Otaq never logs in for you.
    NotLoggedIn {
        title: String,
        text: String,
        login: String,
        azure: &'static str,
        retry: &'static str,
    },
    /// *Open PR · skill is preparing…*: the fields wait, greyed.
    Preparing { line: String, detail: String },
    /// *Open PR · confirmation*: every field editable.
    Proposed,
    /// *Open PR · pushing*: live steps.
    Pushing { title: String, steps: Vec<StepView> },
    /// The skill reported a problem instead of a PR: its message, Retry.
    Reported {
        title: String,
        message: String,
        text: &'static str,
        retry: &'static str,
    },
}

/// "GitHub isn't set up on this Mac" on top of the PR dialog: what the project needs, and the button that opens app
/// Settings where the provider is set up. Push & open PR stays off meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "PrSetUp")]
pub struct SetUpView {
    pub title: String,
    pub text: String,
    /// "Set up GitHub…"
    pub button: String,
}

/// The set-up callout for `provider` ("GitHub"), on a project named `project`.
pub fn set_up_view(provider: &str, project: &str) -> SetUpView {
    SetUpView {
        title: format!("{provider} isn\u{2019}t set up on {}", this_machine()),
        text: format!(
            "{project} delivers pull requests through {provider}. Add the {provider} provider and sign in once; every \
             project can use it."
        ),
        button: format!("Set up {provider}\u{2026}"),
    }
}

/// What `pr.view` answers: the dialog for its stage, with every text worded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "PrDialogView")]
pub struct DialogView {
    pub key: String,
    /// Push to PR #N (only the new commits; no title or description).
    pub push: bool,
    pub heading: String,
    pub stage: StageView,
    /// "Proposed by /otaq:open-pr · edit anything"
    pub proposed_by: String,
    /// "GitHub · acme/shop-web"
    pub provider: Option<String>,
    /// "gh: logged in"
    pub login: Option<String>,
    /// "Branch", or with PRs in several repos "Branch in backend and frontend": one name for the branch in each.
    pub branch_label: String,
    pub branch: String,
    pub branch_locked: bool,
    pub branch_hint: HintView,
    /// The name check the page asks for after the debounce names this edit.
    pub check: u64,
    pub check_after_ms: u64,
    pub commits_label: String,
    pub commits: Vec<CommitView>,
    pub title_label: &'static str,
    pub title: String,
    pub description_label: &'static str,
    pub description: String,
    /// "Into main · SHOP-18’s base branch" / "PR #481 · into main · GitHub".
    pub target_line: String,
    pub confirm: String,
    pub can_confirm: bool,
    pub cancel: &'static str,
    /// "cancel" after the Esc key.
    pub hint: &'static str,
    /// "Prepared by Strong while SHOP-18 waited in Review." under the description.
    pub prepared: Option<String>,
    /// "Strong is still writing the title and description. …": the fields hold the plain text meanwhile.
    pub writing: Option<String>,
    /// The writer waits for permission: Answer in terminal opens its terminal, beside the plain text.
    pub asks: Option<super::review_page::WriterAsks>,
    /// While the skill prepares or pushes: its agent waits at a permission prompt, with Answer in terminal.
    pub waits: Option<SkillWaits>,
    /// The provider isn't set up on this machine.
    pub set_up: Option<SetUpView>,
    /// "Or merge into main instead", when the flow delivers either way.
    pub merge_instead: Option<String>,
    /// Grows each time the fields were filled for the user: the page takes them again.
    pub filled: u64,
    /// "Use the proposed message" while the title, description or a commit message differs from the proposal (the
    /// user's edit, kept on the ticket until the PR is opened or pushed with it).
    pub use_proposed: Option<&'static str>,
}

/// The PR's skill waits at a permission prompt while the dialog says Preparing or Pushing: what it waits for, and
/// Answer in terminal, which opens its session's terminal over the dialog. The ticket reads Needs you meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "PrSkillWaits")]
pub struct SkillWaits {
    /// "The agent is waiting for your permission to run a command"
    pub line: String,
    /// The command, or the tool's prompt as it said it.
    pub text: String,
    /// `text` is a shell command: drawn as code after a `$`.
    pub command: bool,
    pub asks: super::review_page::WriterAsks,
}

/// [`SkillWaits`] for the dialog's stage: only while it says Preparing or Pushing.
fn skill_waits(d: &PrDialog) -> Option<SkillWaits> {
    if !matches!(d.stage, Stage::Preparing | Stage::Pushing) {
        return None;
    }
    let waits = d.waits.as_ref()?;
    let line = otaq_core::signals::prompt_line(&waits.prompt);
    let (text, command) = match line.strip_prefix("Run command: ").map(str::trim) {
        Some(c) if !c.is_empty() => (c.to_owned(), true),
        _ => (line.clone(), false),
    };
    Some(SkillWaits {
        line: if command {
            "The agent is waiting for your permission to run a command".to_owned()
        } else {
            "The agent is waiting for your permission".to_owned()
        },
        text,
        command,
        asks: super::review_page::WriterAsks::in_session(
            &waits.session,
            format!("{} \u{b7} {}", d.key, waits.turn.label()),
        ),
    })
}

fn provider_name(d: &PrDialog) -> Option<&str> {
    d.provider
        .as_deref()
        .map(|p| p.split(" \u{b7} ").next().unwrap_or(p))
}

/// The steps with their marks: the ones before the push are done, the push runs, the PR waits for it.
pub fn steps(d: &PrDialog) -> Vec<StepView> {
    let all = d.pushing_steps();
    let count = all.len();
    all.into_iter()
        .enumerate()
        .map(|(i, text)| StepView {
            text,
            state: match (i + 2).cmp(&count) {
                std::cmp::Ordering::Less => StepState::Done,
                std::cmp::Ordering::Equal => StepState::Running,
                std::cmp::Ordering::Greater => StepState::Waiting,
            },
        })
        .collect()
}

pub fn dialog_view(d: &PrDialog) -> DialogView {
    let push = d.kind == FlowKind::Push;
    let stage = match &d.stage {
        Stage::NotLoggedIn { cli, login } => StageView::NotLoggedIn {
            title: format!("Can\u{2019}t open the PR \u{2014} {cli} is not signed in"),
            text: format!(
                "Run this in any terminal, then click Retry. {} never logs in for you.",
                otaq_core::naming::PRODUCT_NAME
            ),
            login: format!("$ {login}"),
            azure: "Azure DevOps: az login && az extension add --name azure-devops",
            retry: "Retry",
        },
        Stage::Preparing => StageView::Preparing {
            line: if push {
                "Push skill is preparing\u{2026}".to_owned()
            } else {
                "Open PR skill is preparing\u{2026}".to_owned()
            },
            detail: format!("{} \u{b7} reading the commits", d.skill),
        },
        Stage::Proposed => StageView::Proposed,
        Stage::Pushing => StageView::Pushing {
            title: format!("Pushing {}\u{2026}", d.key),
            steps: steps(d),
        },
        Stage::Reported { message } => StageView::Reported {
            title: format!("The skill stopped: {} wasn\u{2019}t pushed", d.key),
            message: message.clone(),
            text: "Fix it (for example sign in), then Retry. Cancel discards the PR.",
            retry: "Retry",
        },
    };
    let (hint, error) = d.branch_hint();
    let target_line = match (push, d.pr_number) {
        (true, Some(n)) => format!(
            "PR #{n} \u{b7} into {}{}",
            d.target,
            provider_name(d)
                .map(|p| format!(" \u{b7} {p}"))
                .unwrap_or_default()
        ),
        _ => match &d.provider {
            Some(p) => format!("{} \u{b7} on {p}", d.target),
            None => d.target.clone(),
        },
    };
    DialogView {
        key: d.key.clone(),
        push,
        heading: d.heading(),
        stage,
        proposed_by: match push {
            true => format!("Proposed by {} \u{b7} edit anything", d.skill),
            false => String::new(),
        },
        provider: d.provider.clone(),
        login: d.login.clone(),
        branch_label: d.branch_label(),
        branch: d.branch.clone(),
        branch_locked: d.branch_locked,
        branch_hint: HintView { text: hint, error },
        check: d.debounce.generation(),
        check_after_ms: pd::CHECK_AFTER_MS,
        commits_label: if push || d.stage == Stage::Proposed {
            d.commits_label()
        } else {
            "Commit messages".to_owned()
        },
        commits: d
            .commits
            .iter()
            .map(|c| CommitView {
                sha: c.sha.clone(),
                message: c.message.clone(),
                refused: d.is_refused(&c.message),
                repo: c.repo.clone(),
            })
            .collect(),
        title_label: "Title",
        title: d.title.clone(),
        description_label: "Description",
        description: d.description.clone(),
        target_line,
        confirm: d.confirm_label(),
        can_confirm: d.can_confirm(),
        cancel: "Cancel",
        hint: "cancel",
        prepared: d
            .prepared_by
            .as_deref()
            .filter(|_| d.writing.is_none())
            .map(|agent| format!("Prepared by {agent} while {} waited in Review.", d.key)),
        writing: d.writing.as_deref().map(|agent| match d.asks_in {
            Some(_) => format!(
                "{agent} wants to run a command to write the title and description. Push now with these, edit them, \
                 or wait: they fill in once you answer, unless you\u{2019}ve typed."
            ),
            None => format!(
                "{agent} is still writing the title and description. Push now with these, edit them, or wait: they \
                 fill in when ready unless you\u{2019}ve typed."
            ),
        }),
        asks: d
            .writing
            .as_deref()
            .zip(d.asks_in.as_deref())
            .map(|(agent, session)| super::review_page::WriterAsks::new(session, agent, &d.key)),
        waits: skill_waits(d),
        set_up: d
            .not_set_up
            .as_deref()
            .filter(|_| !push)
            .map(|provider| set_up_view(provider, &d.project)),
        merge_instead: d
            .merge_instead
            .as_deref()
            .filter(|_| !push)
            .map(|target| format!("Or merge into {target} instead")),
        filled: d.filled,
        use_proposed: (d.stage == Stage::Proposed && d.is_edited())
            .then_some(super::approve::USE_THE_PROPOSED_MESSAGE),
    }
}

/// *Approve · Push to PR #481* (REV-14, d0041): before the Push skill runs, what goes to the PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "PrPushIntro")]
pub struct PushIntro {
    pub title: String,
    /// "PR #481 · Add sitemap · GitHub"
    pub pr: String,
    pub branch: String,
    /// "2 new commits since the PR was opened"
    pub commits: String,
    pub note: String,
    pub confirm: String,
    pub cancel: &'static str,
}

pub fn push_intro(ticket: &Ticket, flow: &PrFlowView) -> Option<PushIntro> {
    let n = flow.pr_number.or(ticket.flags.pr_number)?;
    let provider = flow
        .pr_url
        .as_deref()
        .and_then(otaq_core::pr::provider::Provider::detect)
        .map(|p| format!(" \u{b7} {}", p.name()))
        .unwrap_or_default();
    let new = flow.commits.iter().filter(|c| !c.pushed).count();
    Some(PushIntro {
        title: format!("Push {} {} to PR #{n}", ticket.key, ticket.title),
        pr: format!("PR #{n} \u{b7} {}{provider}", ticket.title),
        branch: flow.branch.clone(),
        commits: match new {
            0 => "No new commits since the PR was opened".to_owned(),
            1 => "1 new commit since the PR was opened".to_owned(),
            n => format!("{n} new commits since the PR was opened"),
        },
        note: format!(
            "Pushes the branch to origin. {} doesn\u{2019}t watch the PR; use Mark merged or Mark closed once the PR is merged or closed.",
            otaq_core::naming::PRODUCT_NAME
        ),
        confirm: format!("Push to PR #{n}"),
        cancel: "Cancel",
    })
}

/// The toast after the skill reported the PR (*Open PR · success*): "PR #482 opened on GitHub", "SHOP-18 → main ·
/// github.com/acme/shop-web/pull/482".
pub fn success_toast(ticket: &Ticket, kind: FlowKind, target: &str) -> Option<ToastText> {
    let n = ticket.flags.pr_number?;
    let on = pr_provider_label(ticket)
        .map(|p| format!(" on {p}"))
        .unwrap_or_default();
    // PRs in several repos (tuq 136): each repo is named, not the first PR's number alone.
    let with_pr: Vec<&str> = ticket
        .repos
        .iter()
        .filter(|r| r.pr_url.is_some())
        .map(|r| r.name.as_str())
        .collect();
    if with_pr.len() > 1 {
        let repos = crate::view_models::agent_tools_page::and_list(&with_pr);
        return Some(ToastText {
            title: match kind {
                FlowKind::Open => format!("PRs opened{on} in {repos}"),
                FlowKind::Push => format!("Pushed to the PRs in {repos}"),
            },
            text: Some(format!("{} \u{2192} {target}", ticket.key)),
        });
    }
    let url = ticket
        .repos
        .iter()
        .find_map(|r| r.pr_url.clone())
        .or_else(|| ticket.pr_url().map(str::to_owned));
    let title = match kind {
        FlowKind::Open => format!("PR #{n} opened{on}"),
        FlowKind::Push => format!("Pushed to PR #{n}"),
    };
    let link = url
        .as_deref()
        .map(|u| u.split_once("://").map_or(u, |(_, rest)| rest).to_owned());
    Some(ToastText {
        title,
        text: Some(match link {
            Some(link) => format!("{} \u{2192} {target} \u{b7} {link}", ticket.key),
            None => format!("{} \u{2192} {target}", ticket.key),
        }),
    })
}

/// The toast when Open PR didn't go through: the refusal's text. A refusal because the built-in skill can't open a PR on
/// this remote ([`otaq_core::pr::service::asks_for_own_open_pr_skill`]) links to Edit flow's Done panel of `project`,
/// where the delivery's PR skill, the user's own Open PR skill, goes.
pub fn refused_toast(key: &str, message: String, project: Option<&str>) -> NewToast {
    let own_skill = otaq_core::pr::service::asks_for_own_open_pr_skill(&message);
    let mut toast = NewToast::new(
        ToastLevel::Error,
        format!("Open PR for {key} didn\u{2019}t go through"),
        Some(message),
    );
    toast.link = project
        .filter(|_| own_skill)
        .map(|project| ToastLink::StageSkill {
            label: OWN_SKILL_LINK.to_owned(),
            project: project.to_owned(),
            stage: None,
        });
    toast
}

/// The refused Open PR toast's link to Edit flow's Done panel, where the delivery's PR skill is.
pub const OWN_SKILL_LINK: &str = "Set the delivery\u{2019}s PR skill";

/// *05 → SHOP-26 · Approved, PR open*: the PR box under the tabs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "PrOpenBox")]
pub struct OpenBox {
    /// "acme/shop-web #481"
    pub label: String,
    pub url: Option<String>,
    /// "opened 2 h ago"
    pub opened: Option<String>,
    /// "feature/SHOP-26-add-sitemap → main"
    pub branch: String,
    pub note: String,
    /// The two marks, the user's: Otaq never watches the PR.
    pub mark_merged: &'static str,
    pub mark_closed: &'static str,
    /// Mark closed asks first: "Mark PR #481 as closed?" and what it does.
    pub close_title: String,
    pub close_body: &'static str,
}

/// The box while the ticket's PR is open (REV-13): Otaq doesn't watch it; Mark merged or Mark closed.
pub fn open_box(ticket: &Ticket, now_ms: i64) -> Option<OpenBox> {
    // A several-repo ticket's PRs are its Pull requests rows, each with its own marks (tuq 136).
    if ticket.status != otaq_core::domain::Status::PrOpen
        || crate::view_models::ticket_repos::prs_per_repo(ticket)
    {
        return None;
    }
    let n = ticket.flags.pr_number?;
    let url = ticket.pr_url().map(str::to_owned);
    let target = crate::view_models::ticket_repos::targets_short(ticket);
    let branch = ticket.branch().map(str::to_owned).unwrap_or_default();
    Some(OpenBox {
        label: url
            .as_deref()
            .map_or_else(|| format!("PR #{n}"), |u| pd::pr_label(u, n)),
        url,
        opened: ticket
            .status_since
            .map(|since| format!("opened {} ago", age_label(now_ms - since))),
        branch: crate::view_models::ticket_repos::branch_arrows(ticket, &branch),
        note: pd::pr_open_note(pr_provider_label(ticket).as_deref(), &target),
        mark_merged: "Mark merged",
        mark_closed: "Mark closed",
        close_title: pd::mark_closed_confirm(n).0,
        close_body: pd::mark_closed_confirm(n).1,
    })
}

#[cfg(test)]
mod tests {
    use otaq_core::board::tickets::Work;
    use otaq_core::domain::Status;
    use otaq_core::pr::flow::{FlowCommit, FlowState, PrFlow};
    use otaq_core::pr::proposal::{CommitMessage, Proposal};
    use otaq_core::pr::provider::{PrProvider, Provider};

    use super::*;
    use crate::view_models::card_fixtures::ticket;

    fn github(logged_in: bool) -> PrProvider {
        PrProvider {
            remote: Some("github.com/acme/shop-web".into()),
            provider: Some(Provider::GitHub),
            logged_in: Some(logged_in),
            cli_found: true,
            open_pr_skill: otaq_core::own_skill!("open-pr").to_owned(),
        }
    }

    fn shop18() -> Ticket {
        let mut t = ticket("SHOP-18", "Checkout API", Status::WaitingForYou);
        t.work = Some(Work {
            ..Default::default()
        });
        t.repos[0].branch = Some(otaq_core::naming::branch("SHOP-18"));
        t
    }

    fn flow(state: FlowState, pr: Option<u32>) -> PrFlowView {
        PrFlowView {
            key: "SHOP-18".parse().unwrap(),
            flow: Some(PrFlow {
                kind: if pr.is_some() {
                    FlowKind::Push
                } else {
                    FlowKind::Open
                },
                state,
                proposal: Some(Proposal {
                    branch: "feature/SHOP-18-checkout-api".into(),
                    commits: vec![
                        CommitMessage {
                            sha: "a1b2c3d4".into(),
                            message: "feat(checkout): add POST /checkout".into(),
                        },
                        CommitMessage {
                            sha: "e5f6a7b8".into(),
                            message: "test(checkout): cover declined cards".into(),
                        },
                    ],
                    title: "Checkout API (SHOP-18)".into(),
                    description: "Adds POST /api/checkout.".into(),
                }),
                confirmed: None,
                reported: None,
                started_at: 0,
                automatic: false,
            }),
            target: "main".into(),
            branch: otaq_core::naming::branch("SHOP-18"),
            branch_locked: pr.is_some(),
            branch_repos: Vec::new(),
            commits: vec![
                FlowCommit {
                    sha: "a1".into(),
                    message: "x".into(),
                    pushed: true,
                    ..Default::default()
                },
                FlowCommit {
                    sha: "b2".into(),
                    message: "y".into(),
                    pushed: false,
                    ..Default::default()
                },
                FlowCommit {
                    sha: "c3".into(),
                    message: "z".into(),
                    pushed: false,
                    ..Default::default()
                },
            ],
            pr_number: pr,
            pr_url: pr.map(|n| format!("https://github.com/acme/shop-web/pull/{n}")),
            skill: otaq_core::own_skill!("open-pr").to_owned(),
            message: None,
            asks_in: None,
            waits: None,
            edited: Default::default(),
        }
    }

    /// WSK-08, REV-11: the user's Open PR skill (the Delivery stage's) is shown by its name, and it handles a
    /// provider's login itself.
    #[test]
    fn the_users_open_pr_skill_is_shown_by_its_name() {
        let mut provider = github(false);
        provider.open_pr_skill = "my-pr".into();
        let mut d = PrDialog::opening(&shop18(), "my-pr", Some(&provider));
        let v = dialog_view(&d);
        assert_eq!(
            v.stage,
            StageView::Preparing {
                line: "Open PR skill is preparing\u{2026}".into(),
                detail: "my-pr \u{b7} reading the commits".into(),
            }
        );
        d.update(&PrFlowView {
            skill: "my-pr".into(),
            ..flow(FlowState::Proposed, None)
        });
        // The user's own skill decides about the login: no set-up callout.
        assert_eq!(
            {
                d.project = "shop-web".into();
                dialog_view(&d)
            }
            .set_up,
            None
        );
    }

    #[test]
    fn every_stage_reads_like_its_frame() {
        let skill = otaq_core::own_skill!("open-pr").to_owned();
        let mut d = PrDialog::opening(&shop18(), &skill, Some(&github(true)));
        let v = dialog_view(&d);
        assert_eq!(v.heading, "Open a pull request for SHOP-18");
        assert_eq!(
            v.stage,
            StageView::Preparing {
                line: "Open PR skill is preparing\u{2026}".into(),
                detail: format!("{skill} \u{b7} reading the commits"),
            }
        );
        assert_eq!(v.commits_label, "Commit messages");
        assert_eq!(v.confirm, "Push & open PR");
        assert!(!v.can_confirm && !v.push);

        d.update(&flow(FlowState::Proposed, None));
        let v = dialog_view(&d);
        assert_eq!(v.stage, StageView::Proposed);
        assert_eq!(v.proposed_by, "", "the delivery's agent wrote it, no skill");
        assert_eq!(v.provider.as_deref(), Some("GitHub \u{b7} acme/shop-web"));
        assert_eq!(v.login.as_deref(), Some("gh: signed in"));
        assert_eq!(v.branch, "feature/SHOP-18-checkout-api");
        assert_eq!(v.commits_label, "Commit messages (2 commits)");
        assert_eq!(v.target_line, "main \u{b7} on GitHub \u{b7} acme/shop-web");
        assert_eq!(v.branch_hint.text, "Checking\u{2026}");
        let generation = d.edit_branch("feature/checkout");
        assert_eq!(dialog_view(&d).check, generation);

        d.update(&flow(FlowState::Pushing, None));
        let StageView::Pushing { title, steps } = dialog_view(&d).stage else {
            panic!("not pushing");
        };
        assert_eq!(title, "Pushing SHOP-18\u{2026}");
        let marks: Vec<_> = steps.iter().map(|s| s.state).collect();
        assert_eq!(
            marks,
            [
                StepState::Done,
                StepState::Done,
                StepState::Running,
                StepState::Waiting
            ]
        );
        assert_eq!(steps[3].text, "Opening the PR on GitHub");

        // Signed out: the dialog says the provider isn't set up, with Set up GitHub…, and keeps the push off.
        let mut d = PrDialog::opening(&shop18(), &skill, Some(&github(false)));
        d.merge_instead = Some("main".into());
        d.update(&flow(FlowState::Proposed, None));
        let v = {
            d.project = "shop-web".into();
            dialog_view(&d)
        };
        let set_up = v.set_up.unwrap();
        assert_eq!(
            set_up.title,
            format!("GitHub isn\u{2019}t set up on {}", this_machine())
        );
        assert_eq!(set_up.button, "Set up GitHub\u{2026}");
        assert!(
            set_up
                .text
                .starts_with("shop-web delivers pull requests through GitHub.")
        );
        assert_eq!(
            v.merge_instead.as_deref(),
            Some("Or merge into main instead")
        );
        assert!(!v.can_confirm);
    }

    /// The writer of the title and description waits for permission: the line says so, Answer in terminal opens its
    /// session's terminal, and the plain text stays pushable; once its prompt closes the line says it still writes.
    #[test]
    fn a_writer_waiting_for_permission_offers_answer_in_terminal() {
        use otaq_core::pr::message::{DeliveryMessage, MessageState};
        let mut d = PrDialog::opening(
            &shop18(),
            otaq_core::own_skill!("open-pr"),
            Some(&github(true)),
        );
        let writing = PrFlowView {
            message: Some(DeliveryMessage {
                state: MessageState::Writing,
                agent: "Developer".into(),
                head: None,
                title: String::new(),
                description: String::new(),
                branch: None,
            }),
            asks_in: Some("s-writer".into()),
            ..flow(FlowState::Proposed, None)
        };
        d.update(&writing);
        let v = dialog_view(&d);
        assert_eq!(
            v.writing.as_deref(),
            Some(
                "Developer wants to run a command to write the title and description. Push now with these, edit \
                 them, or wait: they fill in once you answer, unless you\u{2019}ve typed."
            )
        );
        let asks = v.asks.expect("Answer in terminal");
        assert_eq!(
            (asks.answer, asks.session.as_str()),
            ("Answer in terminal", "s-writer")
        );

        d.update(&PrFlowView {
            asks_in: None,
            ..writing
        });
        let v = dialog_view(&d);
        assert!(v.writing.unwrap().starts_with("Developer is still writing"));
        assert_eq!(v.asks, None);
    }

    /// The PR's skill waits at a permission prompt: while the dialog says Preparing or Pushing it says so, with the
    /// command and Answer in terminal on the skill's session; not over the proposal.
    #[test]
    fn a_skill_waiting_for_permission_shows_while_preparing_or_pushing() {
        let mut d = PrDialog::opening(
            &shop18(),
            otaq_core::own_skill!("open-pr"),
            Some(&github(true)),
        );
        let waits = otaq_core::domain::SessionPrompt {
            session: "s-push".into(),
            prompt: "Run command: git push origin main".into(),
            since: 0,
            turn: otaq_core::domain::PromptTurn::PushToPr,
        };
        let preparing = PrFlowView {
            waits: Some(waits.clone()),
            ..flow(FlowState::Preparing, Some(481))
        };
        d.update(&preparing);
        let v = dialog_view(&d).waits.expect("said while preparing");
        assert_eq!(
            v.line,
            "The agent is waiting for your permission to run a command"
        );
        assert_eq!((v.text.as_str(), v.command), ("git push origin main", true));
        assert_eq!(
            (v.asks.answer, v.asks.session.as_str()),
            ("Answer in terminal", "s-push")
        );
        d.update(&PrFlowView {
            waits: Some(waits.clone()),
            ..flow(FlowState::Pushing, Some(481))
        });
        assert!(dialog_view(&d).waits.is_some(), "and while pushing");
        d.update(&PrFlowView {
            waits: None,
            ..flow(FlowState::Pushing, Some(481))
        });
        assert_eq!(dialog_view(&d).waits, None, "answered");
    }

    #[test]
    fn push_to_pr_has_its_intro_and_a_locked_branch() {
        let mut t = shop18();
        t.key = "SHOP-26".parse().unwrap();
        t.title = "Add sitemap".into();
        t.flags.pr_number = Some(481);
        let f = flow(FlowState::Proposed, Some(481));
        let intro = push_intro(&t, &f).unwrap();
        assert_eq!(intro.title, "Push SHOP-26 Add sitemap to PR #481");
        assert_eq!(intro.pr, "PR #481 \u{b7} Add sitemap \u{b7} GitHub");
        assert_eq!(intro.commits, "2 new commits since the PR was opened");
        assert_eq!(intro.confirm, "Push to PR #481");
        assert!(push_intro(&shop18(), &flow(FlowState::Proposed, None)).is_none());

        let mut d = PrDialog::opening(&t, "push", Some(&github(true)));
        d.update(&f);
        let v = dialog_view(&d);
        assert!(v.push && v.branch_locked);
        assert_eq!(
            v.branch_hint.text,
            "Locked: set at the first push (Open PR)"
        );
        assert_eq!(v.target_line, "PR #481 \u{b7} into main \u{b7} GitHub");
        assert_eq!(v.confirm, "Push to PR #481");
    }

    #[test]
    fn the_pr_open_box_and_the_success_toast() {
        let mut t = ticket("SHOP-26", "Add sitemap", Status::PrOpen);
        t.flags.pr_number = Some(481);
        t.status_since = Some(0);
        t.work = Some(Work {
            ..Default::default()
        });
        t.repos[0].branch = Some("feature/SHOP-26-add-sitemap".into());
        t.repos[0].pr_url = Some("https://github.com/acme/shop-web/pull/481".into());
        let b = open_box(&t, 2 * 3600 * 1000).unwrap();
        assert_eq!(b.label, "acme/shop-web #481");
        assert_eq!(
            (b.mark_closed, b.mark_merged),
            ("Mark closed", "Mark merged")
        );
        assert_eq!(b.close_title, "Mark PR #481 as closed?");
        assert_eq!(b.branch, "feature/SHOP-26-add-sitemap \u{2192} main");
        assert!(b.opened.unwrap().starts_with("opened "));
        assert!(
            b.note
                .contains("When it is merged on GitHub, click Mark merged")
        );
        let toast = success_toast(&t, FlowKind::Open, "main").unwrap();
        assert_eq!(toast.title, "PR #481 opened on GitHub");
        assert_eq!(
            toast.text.as_deref(),
            Some("SHOP-26 \u{2192} main \u{b7} github.com/acme/shop-web/pull/481")
        );
        assert_eq!(
            success_toast(&t, FlowKind::Push, "main").unwrap().title,
            "Pushed to PR #481"
        );
        t.status = Status::WaitingForYou;
        assert!(open_box(&t, 0).is_none(), "only while the PR is open");
    }
    /// On a GitLab remote the built-in Open PR is refused; the toast says to name your own skill as the delivery's
    /// skill and links to Edit flow's Done panel, where the PR skill is, never to the agent's skills.
    #[test]
    fn refused_open_pr_on_gitlab_links_to_the_delivery_stage_skill() {
        let gitlab = PrProvider {
            remote: Some("gitlab.com/acme/shop-web".into()),
            provider: None,
            logged_in: None,
            cli_found: false,
            open_pr_skill: otaq_core::own_skill!("open-pr").to_owned(),
        };
        let why = gitlab.open_pr_blocked().unwrap();
        let message = otaq_core::pr::service::own_open_pr_skill(why);
        let toast = refused_toast("SHOP-18", message, Some("SHOP"));
        assert_eq!(toast.title, "Open PR for SHOP-18 didn\u{2019}t go through");
        let text = toast.text.unwrap();
        assert!(
            text.contains("delivery\u{2019}s `skill:` in the flow file"),
            "{text}"
        );
        assert!(
            !text.contains("Settings") && !text.contains("agent\u{2019}s skills"),
            "{text}"
        );
        assert_eq!(
            toast.link,
            Some(ToastLink::StageSkill {
                label: "Set the delivery\u{2019}s PR skill".into(),
                project: "SHOP".into(),
                stage: None,
            })
        );
        // Any other refusal has no link.
        assert_eq!(
            refused_toast("SHOP-18", "Nope".into(), Some("SHOP")).link,
            None
        );
        assert_eq!(refused_toast("SHOP-18", text, None).link, None);
    }
}
