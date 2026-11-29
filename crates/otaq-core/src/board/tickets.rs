//! Tickets: create, edit, key allocation, fields, actor and the event log (TKT-01, TKT-03; d0019, d0029, d0032,
//! d0051, d0059, d0133).
//!
//! New tickets land in Backlog. Numbers increase per project and are never handed out again, even after a deletion
//! (d0029). Every ticket stores its base branch ("Start from and merge into"), the project's at creation unless
//! overridden (d0051). Every change records its actor and appends an `events` row.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, Sqlite, Transaction};

use super::{Board, BoardError, Refusal};
use crate::domain::plan::PlanBy;
use crate::domain::{
    Actor, BuildState, Flags, MergeCheckState, Place, Priority, ProjectKey, RemoteWarning,
    ResourceState, SchemaOverlap, StartStep, Status, StatusSet, TicketKey, stored_enum,
};
use crate::flow::{Flow, Stage};
use crate::store::projects::Project;
use crate::store::tickets::TicketRow;
use crate::store::{new_id, now_ms};

/// The branch a ticket starts from and merges into (d0051, d0059).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Base {
    /// A branch of the repository.
    Branch(String),
}

impl Default for Base {
    fn default() -> Self {
        Self::Branch(String::new())
    }
}

impl Base {
    /// The branch's name: `main`.
    pub fn branch(&self) -> &str {
        let Self::Branch(branch) = self;
        branch
    }

    /// How the base reads in messages: `main`.
    pub fn describe(&self) -> String {
        format!("`{}`", self.branch())
    }
}

/// A ticket as the board, the editor and the CLI see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub id: String,
    pub key: TicketKey,
    pub title: String,
    /// "What and why" (Markdown).
    pub body: String,
    /// The Plan section (Markdown, d0133): empty when the ticket has none; its pieces are
    /// [`crate::domain::plan::pieces`].
    #[serde(default)]
    pub plan: String,
    /// Who wrote the Plan last and when.
    #[serde(default)]
    pub plan_by: Option<PlanBy>,
    #[serde(default)]
    pub plan_at: Option<i64>,
    /// TKT-09, d0065.
    #[serde(default)]
    pub priority: Priority,
    /// Where it is: Backlog, waiting before an Agent stage, a stage of its flow, or Done (STG-04). In JSON
    /// `"place"` and, in or before a stage, `"stage"` (the stage's id).
    #[serde(flatten)]
    pub place: Place,
    pub status: Status,
    /// Its state in each repo of its project, in the project's order (tuq 121, 123): the base, branch, worktree
    /// and PR. A one-repo project's ticket has one.
    pub repos: Vec<TicketRepoInfo>,
    /// The base can't change any more (the ticket has been to Dev).
    pub base_locked: bool,
    /// Direct parents, in key order.
    pub depends_on: Vec<TicketKey>,
    pub flags: Flags,
    pub created_by: Actor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<Actor>,
    /// When the ticket first went to Dev; `None` for a ticket that never did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    /// When the ticket entered its current status (the age of a needs-you item).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_since: Option<i64>,
    /// When the user's drag last put the ticket waiting to begin (Queued).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_at: Option<i64>,
    /// When the queued ticket became ready to start: the start order's last key, "ready the longest" (SCH-01).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_since: Option<i64>,
    /// How the waiting ticket came to wait (tuq decisions 119, 120): Begin outside the waiting statuses.
    #[serde(default, skip_serializing_if = "super::wait::WaitKind::is_begin")]
    pub wait_kind: super::wait::WaitKind,
    /// The round of the agent check its markers count for ([`Flags::check`], FLW-13): that check's fails in a row,
    /// or the round it last passed in ("Validated · round 2"). Each check counts its own (`check_counters`, d0063).
    #[serde(default)]
    pub validation_round: u32,
    /// The Delivery's conflicts in a row, in either mode (FLW-17, d0064); a merge resets them.
    #[serde(default)]
    pub auto_merge_conflicts: u32,
    /// The Delivery stopped: why (FLW-17, d0064).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_stop: Option<crate::domain::AutoMergeStop>,
    /// Where the ticket works once started: branch, worktree, ports (T-0046, T-0048).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<Work>,
    /// Why a Queued ticket is held or its start stopped halfway (SES-01, SES-02).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_problem: Option<StartProblem>,
    /// Interrupted only: the needs-you status it had when its session ended (REC-01, d0045). The label, its text
    /// (`signal`) and the question stay with the ticket, so answering from Needs you resumes and delivers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted_from: Option<Status>,
    /// What the agent waits for or runs in the background (needs-you family and Working in background, d0042).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<AgentSignal>,
    /// Asks you: the open question with its answer options (d0061). Also while the ticket waits in a check of the
    /// user's, where it reads Asks you without changing its status ([`Self::question_in_place`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<super::questions::HumanQuestion>,
    /// After a push: the PR branch's content differs from what was reviewed (REV-06, T-0145).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pushed_differs: Option<crate::pr::verify::PushedDiff>,
}

/// The detail of a turquoise or background status: SHOP-23's question, SHOP-22's prompt, the agent's last line,
/// or "background: test run, 1 helper agent".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSignal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// When this status began (the card's "· 6 min").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    /// Working in background with a scheduled wakeup: when it fires ("wakes up at 4:10pm").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wakeup_at: Option<i64>,
}

/// A ticket's state in one repo (tech spec several-repos, decision 9): the branch it starts from and merges into, and
/// once started its branch, worktree, base commit and PR.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketRepoInfo {
    /// The repo's id (`ProjectInfo.repos`).
    pub repo: String,
    pub name: String,
    pub base: Base,
    /// `otaq/SHOP-18` (the real name is chosen at the first push, M10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    /// Where the ticket left its base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    /// The pull request the skill reported (`otaq pr opened`), for Open PR in browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// That PR's number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u32>,
    /// That PR's state as the user marked it: `open`, `merged` or `closed` ([`crate::pr::repos`]); `None` without a PR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_state: Option<String>,
    /// The ticket changed this repo (123), asked of git when the board is read ([`crate::board::snapshot`]): only
    /// for the cards that show a count of repos (a several-repo project's tickets in its human check); `false`
    /// everywhere else, where `files.repos` says which repos changed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    /// Its work reached its target (`ticket_repos.landed`): merged, or its PR marked merged. With several repos a
    /// Local merge lands all of them at once, so it shows apart only after the rare partial landing (tuq 136).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub landed: bool,
    /// Approve & merge is merging this repo now, with the ticket's other changed repos, before any lands (tuq 136):
    /// the step it is on, which its row says (`preparing…`, `merge checking…`, `ready`, `landing…`), and the Merging
    /// dialog's and the card's "preparing backend, frontend". `None` while no merge runs or it doesn't hold this repo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_step: Option<crate::domain::RepoMergeStep>,
    /// The branch its branch here starts from in place of its base: on a follow-up ticket, the closed PR's branch it
    /// picks up from (tuq 136).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_from: Option<String>,
    /// On a partly merged ticket's repo that didn't land: the ticket its Follow up filed (`SHOP-47`, tuq 136).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followed_up_in: Option<String>,
}

impl TicketRepoInfo {
    pub fn of(row: &crate::repos::TicketRepo) -> Self {
        Self {
            changed: false,
            landed: row.landed,
            merge_step: None,
            repo: row.repo_id.clone(),
            name: row.name.clone(),
            base: Base::Branch(row.base_branch.clone().unwrap_or_default()),
            branch: row.branch_name.clone(),
            worktree: row.worktree_path.clone(),
            base_sha: row.base_sha.clone(),
            pr_url: row.pr_url.clone(),
            pr_number: row.pr_number.and_then(|n| u32::try_from(n).ok()),
            pr_state: row.pr_state.clone(),
            start_from: row.start_from.clone(),
            followed_up_in: None,
        }
    }
}

/// One app's Run port in a ticket (agents run the app).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPort {
    pub app: String,
    pub port: u16,
}

impl Work {
    /// The Run port of app `app`.
    pub fn app_port(&self, app: &str) -> Option<u16> {
        self.app_ports.iter().find(|p| p.app == app).map(|p| p.port)
    }
}

/// A started ticket's ports, build and resource; its branch and worktree are per repo ([`Ticket::repos`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    /// `$PORT` in the agent's session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_port: Option<u16>,
    /// Each app's Run port (agents run the app): `$PORT` in that app's Run, `OTAQ_PORT_<NAME>` in every Run and the Shell;
    /// lowest first. A project with one app (or none yet) has one, for app `app`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub app_ports: Vec<AppPort>,
    /// The branch was pushed: its name can't change any more (GIT-07).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub branch_locked: bool,
    /// Where the build output is: in the worktree, freed into the warm stock at Review entry, or being brought
    /// back (M19-c; d0085, d0086).
    #[serde(default, skip_serializing_if = "BuildState::is_present")]
    pub build_state: BuildState,
    /// Why the last Free failed (Cleanup "could not free").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_problem: Option<String>,
    /// The ticket resource Otaq created (`OTAQ_RESOURCE_NAME`, M19-d; d0087).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,
    #[serde(default, skip_serializing_if = "ResourceState::is_none")]
    pub resource_state: ResourceState,
    /// Other Review tickets that add files under the same schema path (M19-e).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schema_overlap: Vec<SchemaOverlap>,
    /// The fetch before its start or Local merge failed and it went on from the local base branch (d0121). With
    /// several repos, the first repo's of [`Self::remote_warnings`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_warning: Option<RemoteWarning>,
    /// A several-repo ticket's: every repo whose fetch failed, each named (tuq 136); empty for one repo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_warnings: Vec<crate::domain::RepoRemoteWarning>,
}

/// A ticket's stored remote warning: one repo's (an object), or a several-repo ticket's every repo's (a list of
/// [`crate::domain::RepoRemoteWarning`]), the first then standing for them.
fn remote_warnings_of(
    stored: &str,
) -> Option<(Option<RemoteWarning>, Vec<crate::domain::RepoRemoteWarning>)> {
    if let Ok(one) = serde_json::from_str::<RemoteWarning>(stored) {
        return Some((Some(one), Vec::new()));
    }
    let all: Vec<crate::domain::RepoRemoteWarning> = serde_json::from_str(stored).ok()?;
    Some((all.first().map(|w| w.warning.clone()), all))
}

/// Kept in a ticket's `start_problem_step` while it waits To deliver because its automatic PR delivery found no PR
/// provider for the remote: its card says so, with Set up… ([`crate::domain::Flags::pr_provider_not_detected`]).
pub(crate) const NO_PR_PROVIDER_MARK: &str = "no_pr_provider";

/// The step a start stopped at, and why: "setup command failed" + the command's last lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartProblem {
    pub step: StartStep,
    pub message: String,
    /// The user's hook that refused the start, with its whole output; `None` for any other problem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<crate::git::RefusedHook>,
}

impl Ticket {
    /// The ticket's state in its repo while its project has one (every project until a second repo can be added):
    /// what callers that work on one repo read. Work across repos goes over [`Self::repos`].
    pub fn one_repo(&self) -> Option<&TicketRepoInfo> {
        self.repos.first()
    }

    /// The branch the ticket starts from and merges into, in its one repo ([`Self::one_repo`]).
    pub fn base(&self) -> Base {
        self.one_repo()
            .map_or_else(|| Base::Branch(String::new()), |r| r.base.clone())
    }

    /// Whether `other` starts from and merges into the same branches (d0051): a one-repo ticket's base, else the base
    /// of every repo both tickets have (a ticket started before a repo was added has no row there).
    pub fn same_bases(&self, other: &Self) -> bool {
        self.base_apart(other).is_none()
    }

    /// The first repo where `other`'s base differs from this ticket's: that repo of this ticket (`None` between
    /// one-repo tickets), this ticket's base there and `other`'s.
    pub fn base_apart(&self, other: &Self) -> Option<(Option<&TicketRepoInfo>, Base, Base)> {
        if self.repos.len() <= 1 && other.repos.len() <= 1 {
            let (a, b) = (self.base(), other.base());
            return (a != b).then_some((None, a, b));
        }
        self.repos.iter().find_map(|mine| {
            let theirs = other.repos.iter().find(|r| r.repo == mine.repo)?;
            (mine.base != theirs.base).then(|| (Some(mine), mine.base.clone(), theirs.base.clone()))
        })
    }

    /// The branches the ticket starts from, each once, for a line: its base ("main"), or with repos on different bases
    /// "main and develop".
    pub fn base_names(&self) -> String {
        let mut names: Vec<&str> = Vec::new();
        for repo in &self.repos {
            if !names.contains(&repo.base.branch()) {
                names.push(repo.base.branch());
            }
        }
        match names.split_last() {
            Some((last, [])) => (*last).to_owned(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            None => String::new(),
        }
    }

    /// Each repo's base, by repo id, in the project's order.
    pub fn bases(&self) -> Vec<(&str, &Base)> {
        self.repos
            .iter()
            .map(|r| (r.repo.as_str(), &r.base))
            .collect()
    }

    /// The ticket's branch in its one repo ([`Self::one_repo`]).
    pub fn branch(&self) -> Option<&str> {
        self.one_repo().and_then(|r| r.branch.as_deref())
    }

    /// The ticket's worktree in its one repo ([`Self::one_repo`]).
    pub fn worktree(&self) -> Option<&str> {
        self.one_repo().and_then(|r| r.worktree.as_deref())
    }

    /// Where the ticket's sessions start: its room's root ([`crate::repos::room`]), once every repo has its worktree.
    /// A one-repo ticket's is its worktree ([`Self::worktree`]); a several-repo ticket's is `rooms/<PROJECT>/<KEY>`.
    pub fn room_root(&self) -> Option<std::path::PathBuf> {
        let worktrees: Option<Vec<&std::path::Path>> = self
            .repos
            .iter()
            .map(|r| r.worktree.as_deref().map(std::path::Path::new))
            .collect();
        crate::repos::room::root_of(&worktrees?)
    }

    /// Every worktree of the ticket's room, the home's (the root) first when it has one: what removing the room
    /// removes, inside ones first ([`crate::repos::room::Room::removal_order`]).
    pub fn worktrees(&self) -> Vec<(&TicketRepoInfo, &str)> {
        self.repos
            .iter()
            .filter_map(|r| Some((r, r.worktree.as_deref()?)))
            .collect()
    }

    /// Where the ticket left its base in its one repo ([`Self::one_repo`]).
    pub fn base_sha(&self) -> Option<&str> {
        self.one_repo().and_then(|r| r.base_sha.as_deref())
    }

    /// The PR the skill reported in its one repo ([`Self::one_repo`]).
    pub fn pr_url(&self) -> Option<&str> {
        self.one_repo().and_then(|r| r.pr_url.as_deref())
    }

    /// The ticket's status in words, with how a finished ticket ended: "Done · nothing to merge" or "Done · not
    /// merged" for one done without a merge (stored as Merged so its dependants start; filters and the Done column
    /// still go by that status), else its status's label ("Merged" once a merge landed). A ticket landed with its host
    /// carries the host's outcome, so it reads as the host does.
    pub fn status_words(&self) -> &'static str {
        use crate::domain::outcome::{DONE_NOT_MERGED, DONE_NOTHING_TO_MERGE};
        match self.status {
            Status::Merged if self.flags.partly_merged => {
                crate::domain::outcome::DONE_PARTLY_MERGED
            }
            Status::Merged if self.flags.done_without_merge => match self.flags.nothing_to_merge {
                Some(_) => DONE_NOTHING_TO_MERGE,
                None => DONE_NOT_MERGED,
            },
            status => status.label(),
        }
    }

    /// The group of the board the ticket shows in ([`StatusSet::BOARD`]), from its status: the default flow's
    /// columns, until the board's columns come from the flow (STG-08).
    pub fn board_group(&self) -> StatusSet {
        self.status.set().board_group()
    }

    /// The Delivery stop the ticket waits with where the Delivery started, in the user's check or To deliver: a
    /// hook refused its merge or a PR's commit message, or its push didn't land
    /// ([`crate::domain::AutoMergeStop::keeps_place`]). The card shows Needs you, the sheet the stop and its retry,
    /// as for any Delivery stop. `None` once the ticket moved on.
    pub fn stopped_in_place(&self) -> Option<crate::domain::AutoMergeStop> {
        self.auto_merge_stop.filter(|stop| {
            stop.keeps_place() && matches!(self.status, Status::WaitingForYou | Status::ToDeliver)
        })
    }

    /// A ticket's session prompt, shown without changing its status: the permission prompt one of its sessions waits
    /// at while the ticket stays where it is ([`crate::domain::SessionPrompt`]). Read like a Delivery stop that kept
    /// its place: Needs you on the card, the pill, the strip and in notifications; its status and actions as they are.
    pub fn session_prompt(&self) -> Option<&crate::domain::SessionPrompt> {
        self.flags.session_prompt.as_ref()
    }

    /// A session prompt that reads as the ticket's own Needs you where it waits (Review, To deliver): its card, pill
    /// and place in its column read Needs you. Not an answer session's: a finished card answering another ticket's
    /// question only says so on its line ([`Self::answering_prompt`]).
    pub fn prompt_in_place(&self) -> Option<&crate::domain::SessionPrompt> {
        self.session_prompt().filter(|p| p.turn.asking().is_none())
    }

    /// The prompt an answer session of this finished ticket waits at, with the ticket whose question it holds up
    /// ("Needs you · answering SHOP-36"). The card stays in Done with its status, never floats and never reads live;
    /// the prompt gets its own Needs you item, notification and sheet prompt.
    pub fn answering_prompt(
        &self,
    ) -> Option<(&crate::domain::SessionPrompt, &crate::domain::TicketKey)> {
        let prompt = self.session_prompt()?;
        Some((prompt, prompt.turn.asking()?))
    }

    /// The ticket as Needs you shows it while a session prompt is shown without changing its status: Needs you, with
    /// the prompt as its signal since it was drawn. `None` without one. For what the user reads (the card of a ticket
    /// waiting in place, the Overview's prompt, the Needs you item), never for what the ticket can do.
    pub fn as_needs_you(&self) -> Option<Ticket> {
        let prompt = self.session_prompt()?;
        Some(Ticket {
            status: Status::NeedsYou,
            signal: Some(AgentSignal {
                text: Some(prompt.prompt.clone()),
                since: Some(prompt.since),
                wakeup_at: None,
            }),
            status_since: Some(prompt.since),
            ..self.clone()
        })
    }

    /// The agent's open question while the ticket waits in a check of the user's (Review, Code review, Spec review):
    /// read like a Delivery stop that kept its place, Asks you on the card, the pill, the strip and in notifications,
    /// with its box on the Overview, while the ticket keeps its column, its status and its actions (Approve, Send back,
    /// Move, dragging). Once the question is answered or closed it reads as before ("Ready for you"). `None` anywhere
    /// else: at work, the question is the ticket's own Asks you.
    pub fn question_in_place(&self) -> Option<&super::questions::HumanQuestion> {
        self.question
            .as_ref()
            .filter(|_| self.status.set() == StatusSet::HumanCheck)
    }

    /// The ticket as the user reads it while its question shows without changing its status
    /// ([`Self::question_in_place`]): Asks you, with the question as its signal since it was asked. `None` without
    /// one. For what the user reads, never for what the ticket can do.
    pub fn as_asks_you(&self) -> Option<Ticket> {
        let question = self.question_in_place()?;
        Some(Ticket {
            status: Status::AsksYou,
            signal: Some(AgentSignal {
                text: Some(question.text.clone()),
                since: Some(question.asked_at),
                wakeup_at: None,
            }),
            status_since: Some(question.asked_at),
            ..self.clone()
        })
    }

    /// The ticket as the user reads it while it waits for them where it is, without changing its status: a session's
    /// prompt in place reads Needs you ([`Self::prompt_in_place`]), shown on top of a question in place as a prompt is
    /// on top of a question at work; else the question reads Asks you ([`Self::as_asks_you`]). `None` otherwise.
    pub fn waiting_in_place(&self) -> Option<Ticket> {
        match self.prompt_in_place() {
            Some(_) => self.as_needs_you(),
            None => self.as_asks_you(),
        }
    }

    /// Has this ticket ever been to Dev? Never-started tickets can be deleted (d0060).
    pub fn has_started(&self) -> bool {
        self.started_at.is_some()
    }

    /// Turquoise as the user sees it: the agent waits. Also while its terminal has focus: being there holds back
    /// only the alert ([`crate::domain::Flags::your_turn`]), never the card's state. A finished ticket answering
    /// another's question at a prompt isn't: its card stays where Done keeps it.
    pub fn shows_needs_you(&self) -> bool {
        self.status.is_needs_you_family()
            || self.stopped_in_place().is_some()
            || self.prompt_in_place().is_some()
            || self.question_in_place().is_some()
    }

    /// Whether the ticket waits for the user where they can see it: turquoise or Needs you's second group. Such cards
    /// float to the top of Dev, focused terminal or not. A finished card's answer session prompt doesn't float it.
    pub fn needs_user(&self) -> bool {
        super::order::needs_user(self.status)
            || self.stopped_in_place().is_some()
            || self.prompt_in_place().is_some()
            || self.question_in_place().is_some()
    }

    /// The stage of `flow` the board shows the ticket in: the one it is in or waits before (a started ticket waiting
    /// to begin, the first Agent stage). A stage the flow no longer has shows the ticket where its status belongs:
    /// the user's check in the last check by you, a ticket being delivered in the last stage, else the first Agent
    /// stage. `None` in Backlog and Done.
    pub fn shown_stage<'f>(&self, flow: &'f Flow) -> Option<&'f Stage> {
        let id = match &self.place {
            Place::Backlog | Place::Done => return None,
            Place::Waiting(None) => return flow.first_agent_stage(),
            Place::Waiting(Some(id)) | Place::InStage(id) => id,
        };
        if let Some(stage) = flow.stage(id) {
            return Some(stage);
        }
        match self.status.set() {
            StatusSet::HumanCheck => crate::flow::engine::human_check_before_delivery(flow),
            StatusSet::Delivery => flow.last_stage(),
            _ => flow.first_agent_stage(),
        }
    }

    /// Where the board shows the ticket on `flow`, by the name of its column: "Backlog", the stage's name ("Dev",
    /// "Review"), "Done". A ticket being delivered is in the last stage's ("Review").
    pub fn place_name(&self, flow: &Flow) -> String {
        match &self.place {
            Place::Done => "Done".to_owned(),
            Place::Backlog => "Backlog".to_owned(),
            Place::Waiting(_) | Place::InStage(_) => self
                .shown_stage(flow)
                .map_or_else(|| "Backlog".to_owned(), |s| s.name.clone()),
        }
    }
}

/// Has this ticket been to Dev (any stage of its flow)? Pure: from its place, its status and its work (branch or
/// worktree). A queued ticket that never reached its first stage has **not** (unlike [`Ticket::has_started`], which
/// a queue sets). One waiting before a later Agent stage ran an earlier one. A Closed ticket counts if it was ever
/// queued and kept that mark, or has work.
pub fn been_to_dev(ticket: &Ticket) -> bool {
    let worked = ticket
        .repos
        .iter()
        .any(|r| r.branch.is_some() || r.worktree.is_some());
    match &ticket.place {
        Place::InStage(_) | Place::Waiting(Some(_)) => true,
        Place::Backlog => ticket.status == Status::Parked || worked,
        Place::Waiting(None) => worked,
        Place::Done => ticket.status == Status::Merged || worked || ticket.has_started(),
    }
}

/// A never-started ticket: in Backlog or waiting to begin, and it has never been to Dev ([`been_to_dev`]).
pub fn is_never_started(ticket: &Ticket) -> bool {
    (ticket.place.is_backlog() || ticket.place.is_waiting()) && !been_to_dev(ticket)
}

/// One repo's "Start from and merge into" (d0051) on a ticket of a project with several repos: the repo's id
/// (`ProjectInfo.repos`) and its branch. The ticket's other repos keep theirs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoBase {
    pub repo: String,
    pub base_branch: String,
}

/// Creates a ticket in Backlog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewTicketInput {
    /// The project key.
    pub project: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// The Plan section (d0133); empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plan: String,
    /// Default: Normal (d0065).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    /// Overrides the project's base branch, in every repo. Without it each repo starts on its own base branch; one
    /// repo's own pick is a `ticket.update` with [`TicketUpdate::repo_bases`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// The user's first comment, with the report the New ticket form took (RPT-03): posted with the ticket, as the
    /// user's, marked "at creation". Only the user sends one (the policy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_comment: Option<super::ticket_comments::FirstComment>,
}

/// Changes to a ticket's fields. Absent fields stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// The Plan section (d0133); an empty string removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Sets the ticket's priority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    /// The base branch of every repo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// One repo's base branch each (several repos), the ticket's other repos left as they are; after `base_branch`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repo_bases: Vec<RepoBase>,
    /// Stage choices (`--stage Dev=Quick developer`, AGM-11), checked before any field changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<super::stage_choices::ChoicePick>,
    /// An agent's choices are the user's (`--by-user`, d0087).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_user: bool,
}

stored_enum! {
    /// A field whose changes are recorded.
    pub enum Field ("field") {
        Title = "title",
        Body = "body",
        /// The Plan section (d0133): History keeps every version, as the description's (0109).
        Plan = "plan",
        Priority = "priority",
        BaseBranch = "base_branch",
    }
}

/// One recorded change: the before/after view of agent edits reads these (TKT-05).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChange {
    pub field: Field,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

stored_enum! {
    /// Kinds of rows in the `events` log.
    pub enum EventKind ("event kind") {
        Created = "created",
        Updated = "updated",
        Moved = "moved",
        Pinned = "pinned",
        Unpinned = "unpinned",
        DependencyAdded = "dependency_added",
        DependencyRemoved = "dependency_removed",
        Closed = "closed",
        AgentEditsSeen = "agent_edits_seen",
        /// Undo on one of Noyan's CHANGED rows took that change back (the edit itself is recorded as its own event):
        /// payload `agent` (the conversation's id) and `change` (what Noyan had changed). Not in History.
        NoyanChangeUndone = "noyan_change_undone",
        /// The start sequence finished: the agent is working (SES-01).
        Started = "started",
        /// The start stopped at a step (SES-02).
        StartInterrupted = "start_interrupted",
        /// Held in Queued: the base diverged (d0059).
        Held = "held",
        /// The user clicked Retry start.
        StartRetried = "start_retried",
        /// Something worth knowing about a start that didn't stop it (a dirty checkout left the base behind).
        StartNote = "start_note",
        /// `otaq stage next` (or `review submit`, or the user's Move to next stage) into a human check: the payload
        /// has the summary (T-0072; Q263).
        ReviewSubmitted = "review_submitted",
        /// An Agent stage ended with `otaq stage next` into anything but a human check (an agent check, the wait
        /// before another Agent stage; Q263, AGM-10): the payload has the stage's name (`stage`), its id
        /// (`stage_id`) and the summary.
        StageFinished = "stage_finished",
        /// Send back: the comments and note went to the agent; the payload has the round (T-0086).
        SentBack = "sent_back",
        /// Local merge: Done · Merged; the payload has the target and the squash commit (T-0089).
        Merged = "merged",
        /// The user's post-merge hook ran in their own folder as a Local merge moved the target there, passed or
        /// failed; it changes nothing about the merge. Payload `target` and `hook` (as
        /// [`crate::git::merge::PostMergeHook`]). History reads "Your post-merge hook ran in ~/shop-web" · the last
        /// line it printed, opening its whole output.
        PostMergeHook = "post_merge_hook",
        /// In a PR delivery of a ticket with several repos, a home without a remote landed by a local merge (tuq 134):
        /// the ticket stays with its PRs. Payload `repo`, `target`, `commit`, `hook_changed` when a hook changed what
        /// landed, and `again` when it landed new commits of a home that had landed before (a rework after Push to
        /// PR). History reads "shop merged locally into main" · "no remote" (or "its new commits · no remote").
        MergedLocally = "merged_locally",
        /// The ticket finished without a merge (the Approve menu's "Done, nothing to merge", or an agent's `stage
        /// done`): Done, counting as merged ([`crate::domain::Outcome::DoneWithoutMerge`]). Payload `from`, and
        /// `nothing_to_merge` (with `stage done`'s `reason`) when the branch had nothing beyond its base. History
        /// reads "Done · nothing to merge".
        DoneWithoutMerge = "done_without_merge",
        /// A Delivery's conflict went to the nearest earlier Agent stage with `restack`, no click (FLW-17): payload
        /// `target`, `to`.
        SentToFix = "sent_to_fix",
        /// Send back with PR comments (FLW-16): payload `pr` (its number), `note`, `to`. History reads "Sent back
        /// with PR comments".
        SentBackWithPrComments = "sent_back_with_pr_comments",
        /// Reopen: Done · Closed → Backlog (T-0101).
        Reopened = "reopened",
        /// Park: Dev → Backlog with the work kept (T-0104); payload `from`, `to` and `stage_id`, the stage it left.
        Parked = "parked",
        /// A reopened ticket's branch brought up to date with the current base on its way to Dev (GIT-06): the base is
        /// merged into it (payload `how: "merge"`); events from before that say a rebase. Stored as `rebased`.
        UpdatedFromBase = "rebased",
        /// The agent's session ended while it was at work: Interrupted (REC-01). The payload has the reason
        /// (`restart` or the session's end) and the status before.
        Interrupted = "interrupted",
        /// A Ready for Review or Approved ticket's session ended with a restart; not Interrupted (REC-01, d0045).
        SessionEnded = "session_ended",
        /// The user clicked Resume, Resume all or Retry (REC-01, REC-03).
        Resumed = "resumed",
        /// The agent tool couldn't find the conversation to resume (REC-03); the payload has the tool session id.
        ResumeFailed = "resume_failed",
        /// Start from scratch after a failed resume: a new conversation in the same worktree; the payload has the
        /// old tool session id (REC-03).
        StartedFromScratch = "started_from_scratch",
        /// "This is the usage limit" (USG-07): the user folded an Idle agent into the usage-limit banner.
        LimitMarked = "limit_marked",
        /// `otaq branch rename` (GIT-07): the payload has `from` and `to`.
        BranchRenamed = "branch_renamed",
        /// The Open PR / Push skill proposed the PR (REV-10): the payload has the branch and the title.
        PrProposed = "pr_proposed",
        /// The skill reported the PR (`otaq pr opened <url>`): the payload has `url` and `number`.
        PrOpened = "pr_opened",
        /// One repo's PR marked merged or closed, on a ticket whose PRs are in several repos (tuq 136): the payload has
        /// `repo`, `number` and `state` (`merged` or `closed`).
        PrMarked = "pr_marked",
        /// The user confirmed the PR in the dialog; Otaq applied the edits (REV-10). Payload: kind, branch,
        /// title.
        PrConfirmed = "pr_confirmed",
        /// The user cancelled the Open PR / Push to PR flow before anything was pushed.
        PrCancelled = "pr_cancelled",
        /// An agent asked a linked ticket (MSG-01); logged on both: payload `id`, `to` or `from`, `question`.
        QuestionAsked = "question_asked",
        /// The question was answered; logged on both: payload `id`, `with`, `answer`.
        QuestionAnswered = "question_answered",
        /// A validation round ended (d0063): payload `round`, `outcome`, `counted`; its report is in `validations`.
        ValidationEnded = "validation_ended",
        /// An automatic local Delivery merged the ticket (FLW-15, AMG-02): payload `target`, `without_checks`.
        MergedAutomatically = "merged_automatically",
        /// The Delivery stopped (FLW-17; AMG-03, AMG-04): payload `stop`, `message`.
        AutoMergeStopped = "auto_merge_stopped",
        /// A project's git hook refused a step of Approve & merge (the click or the automatic delivery): payload
        /// `hook`, a [`crate::git::RefusedHook`] (`name`, `step`, `what`, `output`), and the stop's `stop` and
        /// `message`. History reads "Merge didn't go through" · "pre-commit hook refused the merge" and opens the
        /// hook's output, as a refused start's row does.
        HookRefused = "hook_refused",
        /// `otaq decision record` (DEC-02, d0084): payload `ordinal`, `question`, `built`, `other_options`, `why`.
        /// History reads "Recorded a decision: <question>" · "Built: … · Other option: …".
        DecisionRecorded = "decision_recorded",
        /// Approve kept the ticket's open decisions (DEC-05): payload `count`, `decisions` (`ordinal`, `question`,
        /// `built`). History reads "Kept by you · 1 decision" · "Split fullName … → only in the profile form".
        DecisionsKept = "decisions_kept",
        /// Change… on a decision (DEC-06): payload `ordinal`, `question`, `to` (`sent_back`), `text` and `round`.
        /// History reads "Changed by you → sent back".
        DecisionChanged = "decision_changed",
        /// The project's Template refresh command failed at this ticket's Done (M19-d, d0087): payload `message`.
        /// Done went on. History reads "Template refresh failed" · its first line.
        TemplateRefreshFailed = "template_refresh_failed",
        /// Another Review ticket adds files under the same schema path (M19-e): payload `other`, `path` (the
        /// schema-path glob) and `files` (what `other` adds under it). Recorded once per new overlap; files are never
        /// touched. History reads "Schema path shared with SHOP-21" · "db/migrations/**".
        SchemaOverlap = "schema_overlap",
        /// The fetch before a start or a Local merge failed and the ticket went on from the local base branch
        /// (d0121): payload `went_on` (`started` / `merged`), `branch`, `remote`, `reason` (git's). History reads
        /// "Couldn't update main from origin · started from your local main" · the reason.
        RemoteUnreachable = "remote_unreachable",
        /// A ticket's agent row changed (AGT-04, d0086; rows went with M32, AGM-02, and History still reads the ones
        /// recorded before): payload `role`, `agent` (the name now; null = emptied), `from` (the name before) and
        /// `set_by` (`user` / `agent` with `picked_by` and `reason`). History reads "Developer: Strong (set by
        /// you)".
        AgentRowSet = "agent_row_set",
        /// Old only (Otaq no longer moves work to another tool; History keeps these lines): a held session started
        /// on another tool by the user's click: payload `role` (the session role), `tool` and `model` (where it ran),
        /// `from_tool` and `reason` (`tool_limit`, `tool_unavailable`, `model_unavailable`). History reads "Started
        /// on Codex · Claude Code limit".
        StartedOnAnotherTool = "fallback_used",
        /// A ticket's stage choice changed (AGM-08): payload `stage` (its name), `stage_id`, `choice` ("Quick
        /// developer", "skip", "required"), `from` (before; null = nobody had chosen), `set_by` (`user`,
        /// `project_agent`, `agent`), `by` ("you", "Noyan", "Spec writer") and `reason` (an agent's). History reads
        /// "Dev: Quick developer (set by Noyan)" · "typo fix".
        StageChoiceSet = "stage_choice_set",
        /// A stage choice an agent stored, cleared once because the service now refuses it (T8, migration 0072): the
        /// stage goes back to its own agent. Payload `stage` (its name), `stage_id`, `choice` ("skip" or the agent's
        /// name), `set_by` (`project_agent`, `agent`) and `by` ("Noyan", "Spec writer"). History reads "Product spec:
        /// Noyan's skip cleared" · "only the user skips stages now".
        StageChoiceCleared = "stage_choice_cleared",
        /// The user's Pass on a human check that moved the card on (FLW-14, d0108): payload `stage` (its name),
        /// `stage_id`. History reads "You approved it at QA" (d0093). A Pass that offered the delivery choices logs the
        /// delivery's own event instead.
        Passed = "passed",
        /// A stage started without the agent the ticket chose for it, which the flow no longer offers (FLW-05):
        /// payload `stage` (its name), `stage_id`, `chose` and `runs` (the stage's own agent). History reads "Quick
        /// developer is no longer an option for Dev · runs Rust developer".
        ChoiceDropped = "choice_dropped",
        /// The user dragged the card to another stage (FLW-18): payload `stage` (where it went, by name),
        /// `stage_id`, `from` (the stage it left, by name), `back` (true for a drag back), `skipped` (the names of
        /// the stages a forward drag walked over), `run_by_you` (a drag back into a stage the ticket skips by its
        /// choice: it runs once) and `note` (the instructions or the check's note). History reads "Moved back to
        /// Dev" · "Product spec · run by you" (or the note, or "by you"), "Moved to Review" · "Skipped Validate · by
        /// you".
        Dragged = "dragged",
        /// One of the ticket's helpers changed (d0133): payload `piece`, `label` ("40.3"), `title`, `what` (`started`,
        /// `held`, `sent_back`, `handed_back`, `merged`) and `note` (the first line of a note or a hand-back). History
        /// reads "40.3 Wishlist page · merged".
        Helper = "helper",
        /// A ticket comment was posted (CMT-14, d0109): payload `n`, `excerpt` (the start of its text), `report`
        /// (`bytes`, `lines`, or null) and `author` (as [`super::ticket_comments::CommentAuthor`]).
        CommentPosted = "comment_posted",
        /// A ticket comment's text changed: payload `n`, `before`, `after` and `author` (the comment's).
        CommentEdited = "comment_edited",
        /// A ticket comment was deleted: payload `n`, `body` (what it said), `report` and `author`; its report stays.
        CommentDeleted = "comment_deleted",
        /// The ticket's agent created another ticket with `otaq create` (#47): logged on the creator, payload
        /// `child` (its key), `title`, `to` (the column it landed in). History reads "Created DEMO-12 Fix the
        /// build" · "by DEMO-7's agent · in Backlog".
        CreatedTicket = "created_ticket",
        /// The user ticked or unticked a manual check (d0125): payload `n`, `text` and `ticked`. History reads
        /// "Ticked a manual check" (or "Unticked a manual check") · the item, quoted.
        ManualCheckTicked = "manual_check_ticked",
        /// The ticket's agent changed or deleted a never-started ticket it created (d0129): logged on the creator,
        /// payload `ticket` (its key) and `change` (as [`super::fixes::Fix`]). History reads "Edited SHOP-42" ·
        /// "title, priority" or "Deleted SHOP-43" · "merged into SHOP-42".
        FixedCreatedTicket = "fixed_created_ticket",
        /// The user merged the ticket into another ticket's branch: logged on the ticket merged in, payload `into` (the
        /// host's key), `commit` (the squash commit on the host's branch) and `from` (its status before). History
        /// reads "Merged into SHOP-18" · "waits for it to land".
        MergedInto = "merged_into",
        /// Another ticket was merged into this one's branch: logged on the host, payload `ticket` (the key merged in),
        /// `title`, `commit` and `from` (the host's status before). History reads "SHOP-20 merged in" · "back to
        /// review with the combined diff".
        MergedIn = "merged_in",
        /// The ticket this one was merged into was closed without landing: logged on the ticket merged in, back in
        /// review on its own branch. Payload `host` (the closed ticket's key) and `from` (its status before).
        /// History reads "SHOP-18 was closed; back to review".
        HostClosed = "host_closed",
        /// The host this ticket was merged into landed, and this ticket with it: Done, with the host's outcome and
        /// merge commit. Payload `with` (the host's key), `from`, `commit` (the host's merge commit, when it has one)
        /// and `not_merged` when the host finished without a merge. History reads "Landed with SHOP-18".
        Landed = "landed",
    }
}

/// One entry of a ticket's history (the `events` log): what happened, who did it, when (History tab).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEvent {
    pub kind: EventKind,
    pub actor: Actor,
    pub at: i64,
    /// The event's details (moves: from/to; starts: session and tool session id; …).
    #[serde(default)]
    pub payload: Value,
}

/// A `tickets` row with its project's key.
#[derive(Debug, Clone, FromRow)]
pub(crate) struct TicketRecord {
    #[sqlx(flatten)]
    pub row: TicketRow,
    pub project_key: String,
}

/// Who writes a new ticket's first comment (RPT-03): always the user, by `actor`'s name.
fn first_comment_author(actor: &Actor) -> super::ticket_comments::CommentAuthor {
    super::ticket_comments::CommentAuthor::User {
        name: actor.to_string(),
    }
}

pub(crate) const SELECT_TICKETS: &str =
    "SELECT t.*, p.key AS project_key FROM tickets t JOIN projects p ON p.id = t.project_id";

impl Board {
    /// Creates a ticket in Backlog.
    pub async fn create_ticket(
        &self,
        input: &NewTicketInput,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        self.create_ticket_with(input, actor, None).await
    }

    /// [`Self::create_ticket`], filed by Follow up on a partly merged ticket's repo (tuq 136): in the same
    /// transaction, that repo's row starts from the closed PR's branch and the old ticket's row names the new one.
    pub(crate) async fn create_ticket_with(
        &self,
        input: &NewTicketInput,
        actor: &Actor,
        follow_up: Option<&super::follow_up::FollowUpOf>,
    ) -> Result<Ticket, BoardError> {
        let project = self.project(&input.project).await?;
        let title = required_title(&input.title)?;
        // The ticket's pick, else each repo's base branch.
        let base_branch = match &input.base_branch {
            Some(b) if !b.trim().is_empty() => Some(b.trim().to_owned()),
            _ => None,
        };
        let plan_by = if input.plan.trim().is_empty() {
            None
        } else {
            Some(self.plan_writer(actor, None).await)
        };
        // The first comment is checked before anything is created (text, or at least one attachment); its attachments
        // are copied once the key is known. It is the user's, so it has no character limit (tuq 112).
        let first_comment = match &input.first_comment {
            Some(c) => {
                let sources = c.attachments.clone();
                Some((
                    super::ticket_comments::check_comment(
                        &c.body,
                        &first_comment_author(actor),
                        sources.len(),
                    )?,
                    sources,
                ))
            }
            None => None,
        };
        let now = now_ms();
        let id = new_id();
        let mut tx = self.store.begin_write().await?;
        let number = allocate_number(&mut tx, &project.id).await?;
        sqlx::query(
            "INSERT INTO tickets (id, project_id, number, title, body, plan, plan_by, plan_at, priority, stage_id,
                                  state, created_by, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&project.id)
        .bind(number)
        .bind(&title)
        .bind(&input.body)
        .bind(if plan_by.is_some() { input.plan.as_str() } else { "" })
        .bind(plan_by.as_ref().map(ToString::to_string))
        .bind(plan_by.as_ref().map(|_| now))
        // New tickets are Normal (d0065).
        .bind(i64::from(input.priority.unwrap_or_default().number()))
        // Backlog: no stage yet.
        .bind(None::<&str>)
        .bind(Status::Backlog.as_str())
        .bind(actor.to_string())
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        crate::repos::tickets::insert_for_ticket_in(
            &mut tx,
            &id,
            &project.id,
            base_branch.as_deref(),
        )
        .await?;
        // A ticket filed with a Plan names its writer, as a Plan edit does.
        let mut created = match &plan_by {
            Some(by) => json!({"title": title, "plan_by": by.to_string()}),
            None => json!({"title": title}),
        };
        if let Some(follow_up) = follow_up {
            let key = key_from_parts(&project.key, number)
                .ok_or_else(|| BoardError::NotFound(format!("no key for ticket {id}")))?;
            follow_up
                .record_in(&mut tx, &id, &key.to_string(), &title, actor)
                .await?;
            created["follow_up_of"] = json!(follow_up.key);
            created["repo"] = json!(follow_up.repo_name);
        }
        record_event(&mut tx, &id, EventKind::Created, actor, created).await?;
        let stored = match first_comment {
            Some((body, sources)) => {
                let key = key_from_parts(&project.key, number)
                    .ok_or_else(|| BoardError::NotFound(format!("no key for ticket {id}")))?;
                Some(
                    self.post_first_comment(&mut tx, &project, &id, &key, &body, sources, actor)
                        .await?,
                )
            }
            None => None,
        };
        if let Err(e) = tx.commit().await {
            if let Some(Some(stored)) = &stored {
                stored.discard();
            }
            return Err(e.into());
        }
        let ticket = self.ticket_by_id(&id).await?;
        tracing::info!(key = %ticket.key, actor = %actor, "ticket created");
        Ok(ticket)
    }

    /// Posts a new ticket's first comment inside its creation's transaction (RPT-03): the user's, "at creation", with
    /// its attachments copied first. Returns them as stored, which the caller discards when the transaction fails.
    #[allow(clippy::too_many_arguments)]
    async fn post_first_comment(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        project: &Project,
        ticket_id: &str,
        key: &TicketKey,
        body: &str,
        sources: Vec<super::reports::ReportSource>,
        actor: &Actor,
    ) -> Result<Option<super::reports::StoredAttachments>, BoardError> {
        let repo = crate::warm::store::repo_name(project);
        let stored = self.prepare_attachments_in(&repo, key, sources).await?;
        let author = first_comment_author(actor);
        let posted = super::ticket_comments::post_comment_in(
            tx,
            ticket_id,
            &author,
            body,
            stored.as_ref(),
            true,
            actor,
        )
        .await;
        if let Err(e) = posted {
            if let Some(stored) = &stored {
                stored.discard();
            }
            return Err(e);
        }
        Ok(stored)
    }

    /// Changes a ticket's fields and records each change with its actor.
    pub async fn update_ticket(
        &self,
        key: &str,
        update: &TicketUpdate,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        self.update_ticket_by(key, update, actor, None).await
    }

    /// [`Self::update_ticket`] naming who made the change in History (CMT-14): an agent's edit records its comment
    /// author ("Spec writer · Product spec edited the description"); the user's needs none.
    pub async fn update_ticket_by(
        &self,
        key: &str,
        update: &TicketUpdate,
        actor: &Actor,
        author: Option<&super::ticket_comments::CommentAuthor>,
    ) -> Result<Ticket, BoardError> {
        let ticket = self.ticket(key).await?;
        let mut changes = Vec::new();

        let mut title = ticket.title.clone();
        if let Some(new) = &update.title {
            let new = required_title(new)?;
            if new != title {
                changes.push(change(Field::Title, Some(&title), Some(&new)));
                title = new;
            }
        }
        let mut body = ticket.body.clone();
        if let Some(new) = &update.body
            && *new != body
        {
            changes.push(change(Field::Body, Some(&body), Some(new)));
            body = new.clone();
        }
        let mut plan = ticket.plan.clone();
        if let Some(new) = &update.plan {
            let new = if new.trim().is_empty() { "" } else { new };
            if new != plan {
                changes.push(change(Field::Plan, Some(&plan), Some(new)));
                plan = new.to_owned();
            }
        }

        // Pinning never changes the priority.
        let mut priority = ticket.priority;
        if let Some(new) = update.priority
            && priority != new
        {
            changes.push(change(
                Field::Priority,
                Some(&ticket.priority.to_string()),
                Some(&new.to_string()),
            ));
            priority = new;
        }

        // The ticket with its new bases: `base_branch` in every repo, then `repo_bases` one repo each.
        let mut moved = ticket.clone();
        if let Some(new) = &update.base_branch {
            let new = non_empty_base(new)?;
            for repo in &mut moved.repos {
                repo.base = Base::Branch(new.to_owned());
            }
        }
        for pick in &update.repo_bases {
            let new = non_empty_base(&pick.base_branch)?;
            let Some(repo) = moved.repos.iter_mut().find(|r| r.repo == pick.repo) else {
                return Err(BoardError::NotFound(format!(
                    "{} has no repo {}",
                    ticket.key, pick.repo
                )));
            };
            repo.base = Base::Branch(new.to_owned());
        }
        let moved_repos: Vec<(String, String)> = moved
            .repos
            .iter()
            .zip(&ticket.repos)
            .filter(|(new, old)| new.base != old.base)
            .map(|(new, _)| (new.repo.clone(), new.base.branch().to_owned()))
            .collect();
        if !moved_repos.is_empty() {
            if ticket.base_locked {
                return Err(BoardError::refused(
                    Refusal::BaseLocked,
                    format!(
                        "{} has started; its base branch can't change any more",
                        ticket.key
                    ),
                ));
            }
            self.check_bases_change(&ticket, &moved).await?;
            changes.push(base_change(&ticket, &moved));
        }

        if changes.is_empty() {
            return Ok(ticket);
        }
        let now = now_ms();
        let (plan_by, plan_at) = if plan == ticket.plan {
            (ticket.plan_by.clone(), ticket.plan_at)
        } else if plan.is_empty() {
            (None, None)
        } else {
            (Some(self.plan_writer(actor, author).await), Some(now))
        };
        let mut tx = self.store.begin_write().await?;
        sqlx::query(
            "UPDATE tickets SET title = ?, body = ?, plan = ?, plan_by = ?, plan_at = ?, priority = ?,
                                updated_by = ?, updated_at = ?
             WHERE id = ?",
        )
        .bind(&title)
        .bind(&body)
        .bind(&plan)
        .bind(plan_by.as_ref().map(ToString::to_string))
        .bind(plan_at)
        .bind(i64::from(priority.number()))
        .bind(actor.to_string())
        .bind(now)
        .bind(&ticket.id)
        .execute(&mut *tx)
        .await?;
        // Each repo whose base moved (a one-repo project's ticket has one); the others keep theirs.
        for (repo, base) in &moved_repos {
            crate::repos::tickets::set(
                &mut *tx,
                &ticket.id,
                repo,
                crate::repos::tickets::Field::BaseBranch,
                Some(base),
            )
            .await?;
        }
        let mut payload = match author {
            Some(author) => json!({ "changes": changes, "author": author }),
            None => json!({ "changes": changes }),
        };
        // Who wrote the new Plan, as `plan_by` names it ("stage:Milestone plan"): the sheet's "Written by Milestone
        // plan · edited by you" reads the writers back from History (d0133).
        if plan != ticket.plan
            && let Some(by) = &plan_by
        {
            payload["plan_by"] = json!(by.to_string());
        }
        record_event(&mut tx, &ticket.id, EventKind::Updated, actor, payload).await?;
        tx.commit().await?;
        self.ticket_by_id(&ticket.id).await
    }

    /// Who writes the Plan (`plan_by`, d0133): the user, Noyan, or a ticket's agent by the name of the stage it writes
    /// from ("Milestone plan"): its comment author's stage, else the stage its ticket is in.
    async fn plan_writer(
        &self,
        actor: &Actor,
        author: Option<&super::ticket_comments::CommentAuthor>,
    ) -> PlanBy {
        let Actor::Agent(key) = actor else {
            return PlanBy::of(actor, None);
        };
        let from_author = match author {
            Some(super::ticket_comments::CommentAuthor::Agent {
                stage: Some(stage), ..
            }) => Some(stage.clone()),
            _ => None,
        };
        let stage = match from_author {
            Some(stage) => Some(stage),
            None => self
                .ticket(&key.to_string())
                .await
                .ok()
                .and_then(|t| t.place.stage_id().map(str::to_owned)),
        };
        let name = match &stage {
            Some(id) => self
                .effective_flow(key.project.as_str())
                .await
                .ok()
                .and_then(|flow| flow.stage(id).map(|s| s.name.clone()))
                .or_else(|| Some(id.clone())),
            None => None,
        };
        PlanBy::of(actor, name.as_deref())
    }

    /// A ticket by key (`SHOP-18`).
    pub async fn ticket(&self, key: &str) -> Result<Ticket, BoardError> {
        let id = self.ticket_id(key).await?;
        self.ticket_by_id(&id).await
    }

    /// The id of the ticket a key names.
    pub async fn ticket_id(&self, key: &str) -> Result<String, BoardError> {
        let parsed: TicketKey = key
            .parse()
            .map_err(|e: crate::domain::KeyError| BoardError::NotFound(e.to_string()))?;
        sqlx::query_scalar(
            "SELECT t.id FROM tickets t JOIN projects p ON p.id = t.project_id
             WHERE p.key = ? AND t.number = ?",
        )
        .bind(parsed.project.as_str())
        .bind(i64::from(parsed.number))
        .fetch_optional(self.store.pool())
        .await?
        .ok_or_else(|| BoardError::NotFound(format!("unknown ticket {key}")))
    }

    /// The ticket's history, newest first (History tab, d0045).
    pub async fn history(&self, key: &str) -> Result<Vec<HistoryEvent>, BoardError> {
        let id = self.ticket_id(key).await?;
        let rows: Vec<(String, String, i64, String)> = sqlx::query_as(
            "SELECT kind, actor, at, payload_json FROM events WHERE ticket_id = ? ORDER BY at DESC, id DESC",
        )
        .bind(id)
        .fetch_all(self.store.pool())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|(kind, actor, at, payload)| {
                Some(HistoryEvent {
                    kind: kind.parse().ok()?,
                    actor: actor.parse().expect("infallible"),
                    at,
                    payload: serde_json::from_str(&payload).unwrap_or(Value::Null),
                })
            })
            .collect())
    }

    pub async fn ticket_by_id(&self, id: &str) -> Result<Ticket, BoardError> {
        let sql = format!("{SELECT_TICKETS} WHERE t.id = ?");
        let record: TicketRecord = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .fetch_optional(self.store.pool())
            .await?
            .ok_or_else(|| BoardError::NotFound(format!("unknown ticket id {id}")))?;
        let project_id = record.row.project_id.clone();
        // Boxed: assembling is a large future, and nearly every request awaits it (keeps callers' frames small).
        let mut tickets = Box::pin(self.assemble(vec![record], &project_id)).await?;
        let mut ticket = tickets.remove(0);
        if ticket.status == Status::WaitingForSlot {
            ticket.flags.in_line = self.slot_line().await?.get(&ticket.id).copied();
        }
        Ok(ticket)
    }

    /// Every ticket of a project, by key.
    pub async fn tickets(&self, project_key: &str) -> Result<Vec<Ticket>, BoardError> {
        let project = self.project(project_key).await?;
        let sql = format!("{SELECT_TICKETS} WHERE t.project_id = ? ORDER BY t.number");
        let records: Vec<TicketRecord> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(&project.id)
            .fetch_all(self.store.pool())
            .await?;
        let mut tickets = Box::pin(self.assemble(records, &project.id)).await?;
        // Derived from the whole project: the "Ready to start" hint of Backlog tickets (d0066).
        let ready: Vec<bool> = tickets
            .iter()
            .map(|t| super::readiness::ready_to_start(t, &tickets))
            .collect();
        for (ticket, ready) in tickets.iter_mut().zip(ready) {
            ticket.flags.ready_to_start = ready;
        }
        // A ticket waiting for a free agent is in line with every project's (the agent limit counts across them).
        if tickets.iter().any(|t| t.status == Status::WaitingForSlot) {
            let line = self.slot_line().await?;
            for ticket in &mut tickets {
                ticket.flags.in_line = line.get(&ticket.id).copied();
            }
        }
        Ok(tickets)
    }

    /// Turns rows of one project into tickets, with their dependencies.
    async fn assemble(
        &self,
        records: Vec<TicketRecord>,
        project_id: &str,
    ) -> Result<Vec<Ticket>, BoardError> {
        let pool = self.store.pool();
        // Every ticket of the project by id, for dependency keys (links stay within a project).
        let keys: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT t.id, p.key, t.number
             FROM tickets t JOIN projects p ON p.id = t.project_id WHERE t.project_id = ?",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?;
        let deps: Vec<(String, String)> = sqlx::query_as(
            "SELECT d.ticket_id, d.depends_on_id FROM ticket_deps d
             JOIN tickets t ON t.id = d.ticket_id WHERE t.project_id = ?",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?;
        // "1 message waiting · Deliver now": only what waits for the ticket's live agent session (its newest running
        // one), the one its header shows and its Deliver now types into; never a check's or an ended session's.
        let waiting: std::collections::HashMap<String, i64> = sqlx::query_as(
            "SELECT s.ticket_id, COUNT(*) FROM pending_deliveries d JOIN sessions s ON s.id = d.session_id
             WHERE s.project_id = ? AND s.ticket_id IS NOT NULL
               AND s.id = (SELECT a.id FROM sessions a
                           WHERE a.ticket_id = s.ticket_id AND a.kind = 'agent' AND a.state = 'running'
                           ORDER BY a.started_at DESC, a.id DESC LIMIT 1)
             GROUP BY s.ticket_id",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        // An automatic Delivery under way (FLW-15): its PR flow runs with no dialog, so the card waits for nobody.
        let delivering: std::collections::HashSet<String> = sqlx::query_scalar(
            "SELECT f.ticket_id FROM pr_flows f JOIN tickets t ON t.id = f.ticket_id
             WHERE t.project_id = ? AND f.automatic",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        // The PR flows under way, read only while a ticket's session shows a prompt: which turn the prompt came in.
        let flows: std::collections::HashMap<String, super::session_prompts::FlowUnderWay> =
            if self.session_prompts().is_empty() {
                std::collections::HashMap::new()
            } else {
                let rows: Vec<(String, String, String, bool)> = sqlx::query_as(
                    "SELECT f.ticket_id, f.kind, f.state, f.automatic FROM pr_flows f
                     JOIN tickets t ON t.id = f.ticket_id WHERE t.project_id = ?",
                )
                .bind(project_id)
                .fetch_all(pool)
                .await?;
                rows.into_iter()
                    .filter_map(|(id, kind, state, automatic)| {
                        Some((
                            id,
                            super::session_prompts::FlowUnderWay {
                                kind: kind.parse().ok()?,
                                state: state.parse().ok()?,
                                automatic,
                            },
                        ))
                    })
                    .collect()
            };
        // "answering SHOP-42" (MSG-03): the asker of the question a running answer session serves.
        let answering: std::collections::HashMap<String, String> = sqlx::query_as(
            "SELECT m.to_ticket_id, m.from_ticket_id FROM messages m
             JOIN tickets t ON t.id = m.to_ticket_id
             WHERE t.project_id = ? AND m.delivery = 'resumed' AND m.answer IS NULL
               AND EXISTS (SELECT 1 FROM sessions s WHERE s.ticket_id = m.to_ticket_id AND s.kind = 'answer'
                                                     AND s.state = 'running')
             ORDER BY m.asked_at DESC, m.id DESC",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        // "asked SHOP-41 · waiting" (MSG-06): open questions from each ticket, oldest first, until the answer was
        // typed into the asker's session.
        let mut asked: std::collections::HashMap<String, (String, String, u32)> =
            std::collections::HashMap::new();
        let open: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT m.from_ticket_id, m.to_ticket_id, m.question FROM messages m
             JOIN tickets t ON t.id = m.from_ticket_id
             WHERE t.project_id = ? AND m.answer_delivered_at IS NULL ORDER BY m.asked_at, m.id",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?;
        for (from, to, question) in open {
            asked
                .entry(from)
                .and_modify(|(_, _, more)| *more += 1)
                .or_insert((to, question, 0));
        }
        // Sent comments per ticket and round, for "Sent back · 3 comments · round 2".
        let sent_comments: std::collections::HashMap<(String, i64), i64> = sqlx::query_as(
            "SELECT c.ticket_id, c.round, COUNT(*) FROM review_comments c JOIN tickets t ON t.id = c.ticket_id
             WHERE t.project_id = ? AND c.sent_at IS NOT NULL GROUP BY c.ticket_id, c.round",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|(id, round, n): (String, i64, i64)| ((id, round), n))
        .collect();
        // Decisions Change… sent back in the latest round, for "Sent back · 1 decision changed" (DEC-06).
        let changed_decisions: std::collections::HashMap<String, i64> = sqlx::query_as(
            "SELECT d.ticket_id, COUNT(*) FROM decisions d JOIN tickets t ON t.id = d.ticket_id
             WHERE t.project_id = ? AND d.outcome = 'changed_sent_back' AND d.outcome_at = t.sent_back_at
             GROUP BY d.ticket_id",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        // Open recorded decisions per ticket, for the card's "N decisions" in Ready for Review (DEC-03).
        let open_decisions: std::collections::HashMap<String, i64> = sqlx::query_as(
            "SELECT t.id, COUNT(*) FROM decisions d JOIN tickets t ON t.id = d.ticket_id
             WHERE t.project_id = ? AND d.outcome = 'open' GROUP BY t.id",
        )
        .bind(project_id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        // The latest stage end of each ticket (into a human check or not), for "Submitted by you" (d0052).
        let submits: std::collections::HashMap<String, (String, String)> = sqlx::query_as(
            "SELECT e.ticket_id, e.actor, e.payload_json FROM events e JOIN tickets t ON t.id = e.ticket_id
             WHERE t.project_id = ? AND e.kind IN (?, ?) ORDER BY e.at, e.id",
        )
        .bind(project_id)
        .bind(EventKind::ReviewSubmitted.as_str())
        .bind(EventKind::StageFinished.as_str())
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|(id, actor, payload): (String, String, String)| (id, (actor, payload)))
        .collect();
        // The last failed round's report of each ticket, for "· 2 findings" and the first finding (d0063).
        // Each ticket's last failed check round and its verdict: the newest comment its checker posted in that round
        // (an agent comment from the check's stage, with the round's number; CMT-05, CMT-10). A later failed round
        // without one shows none, never an older round's.
        let verdicts: std::collections::HashMap<String, Option<String>> = sqlx::query_as(
            "SELECT v.ticket_id,
                    (SELECT c.body FROM ticket_comments c JOIN stage_runs r ON r.validation_id = v.id
                     WHERE c.ticket_id = v.ticket_id AND c.author_kind = 'agent' AND c.stage_id = r.stage_id
                       AND c.round = v.round AND c.deleted_at IS NULL
                     ORDER BY c.n DESC LIMIT 1)
             FROM validations v JOIN tickets t ON t.id = v.ticket_id
             WHERE t.project_id = ? AND v.outcome = ?
             ORDER BY v.started_at, v.id",
        )
        .bind(project_id)
        .bind(crate::domain::ValidationOutcome::Fail.as_str())
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
        let mut questions: std::collections::HashMap<String, super::questions::OpenQuestion> =
            std::collections::HashMap::new();
        for open in self.open_questions(project_id).await? {
            questions.entry(open.ticket_id.clone()).or_insert(open);
        }
        // The tickets' helpers (d0133): which one waits for the user, and which ones Resume brings back.
        let mut helpers: std::collections::HashMap<TicketKey, Vec<crate::helpers::Helper>> =
            std::collections::HashMap::new();
        for helper in crate::helpers::store::of_project(pool, project_id).await? {
            helpers
                .entry(helper.ticket.clone())
                .or_default()
                .push(helper);
        }
        let agent_edited: std::collections::HashSet<String> = self
            .tickets_updated_by_agent(project_id)
            .await?
            .into_iter()
            .collect();
        let key_of: std::collections::HashMap<&str, TicketKey> = keys
            .iter()
            .filter_map(|(id, project, number)| {
                Some((id.as_str(), key_from_parts(project, *number)?))
            })
            .collect();
        // "round 1 of 3": the rounds of the agent check each ticket counts, from the project's flow (d0063).
        let project_key: Option<String> =
            sqlx::query_scalar("SELECT key FROM projects WHERE id = ?")
                .bind(project_id)
                .fetch_optional(pool)
                .await?;
        let flow = match project_key {
            Some(key) => self.effective_flow(&key).await?,
            None => crate::flow::default_flow(),
        };
        // Each agent check's own counter (FLW-13).
        let check_counts = super::validation::project_check_counts(pool, project_id).await?;
        // How cards came to wait in a human check or at their Delivery (FLW-14).
        let mut arrivals = self.project_arrivals(project_id, &flow).await?;
        // Each ticket's app ports (agents run the app).
        let mut app_ports = project_app_ports(pool, project_id).await?;
        // The host each ticket merged into another ticket's branch waits for: "Merged into SHOP-18".
        let merged_into: std::collections::HashMap<String, TicketKey> =
            crate::store::merged_into::of_project(pool, project_id)
                .await?
                .into_iter()
                .map(|m| (m.ticket_id, m.into))
                .collect();
        // A stage held because its tool doesn't have its skill: the ticket waits in Needs you.
        // Each ticket's state in its repos, in the project's order, and the PR number its card shows.
        let mut ticket_repos: std::collections::HashMap<String, Vec<crate::repos::TicketRepo>> =
            std::collections::HashMap::new();
        for row in crate::repos::tickets::of_project(pool, project_id).await? {
            ticket_repos
                .entry(row.ticket_id.clone())
                .or_default()
                .push(row);
        }
        let mut ticket_pr_numbers: std::collections::HashMap<String, i64> = ticket_repos
            .iter()
            .filter_map(|(id, rows)| Some((id.clone(), rows.iter().find_map(|r| r.pr_number)?)))
            .collect();
        let mut missing_skills =
            super::missing_skill::project_missing_skills(pool, project_id).await?;

        records
            .into_iter()
            .map(|record| {
                let row = record.row;
                let key = key_from_parts(&record.project_key, row.number)
                    .ok_or_else(|| BoardError::NotFound(format!("bad key in ticket {}", row.id)))?;
                let steps = self.git_steps().repo_steps(&row.id);
                let own_repos: Vec<TicketRepoInfo> = ticket_repos
                    .remove(&row.id)
                    .unwrap_or_default()
                    .iter()
                    .map(|r| TicketRepoInfo {
                        merge_step: steps
                            .iter()
                            .find(|(id, _)| *id == r.repo_id)
                            .map(|(_, step)| *step),
                        followed_up_in: r
                            .follow_up_number
                            .and_then(|n| key_from_parts(&record.project_key, n))
                            .map(|k| k.to_string()),
                        ..TicketRepoInfo::of(r)
                    })
                    .collect();
                let pr_number = ticket_pr_numbers.remove(&row.id);
                let mut depends_on: Vec<TicketKey> = deps
                    .iter()
                    .filter(|(child, _)| *child == row.id)
                    .filter_map(|(_, parent)| key_of.get(parent.as_str()).cloned())
                    .collect();
                depends_on.sort();
                let status: Status =
                    row.state
                        .parse()
                        .map_err(|e: crate::domain::UnknownValue| {
                            BoardError::NotFound(e.to_string())
                        })?;
                let sent_back = row.sent_back_at.map(|_| crate::domain::SentBack {
                    comments: sent_comments
                        .get(&(row.id.clone(), row.sent_back_round))
                        .and_then(|n| u32::try_from(*n).ok())
                        .unwrap_or(0),
                    round: u32::try_from(row.sent_back_round).unwrap_or(0),
                    decisions: changed_decisions
                        .get(&row.id)
                        .and_then(|n| u32::try_from(*n).ok())
                        .unwrap_or(0),
                });
                let submitted_by_you = submits
                    .get(&row.id)
                    .filter(|_| row.state == Status::WaitingForYou.as_str())
                    .filter(|(actor, _)| actor.parse::<Actor>().is_ok_and(|a| !a.is_agent()))
                    // The user's note is their comment now (CMT-05): the card says only that they submitted it.
                    .map(|_| String::new());
                let place = Place::of(
                    status,
                    row.stage_id.as_deref(),
                    row.interrupted_from.as_deref().and_then(|s| s.parse().ok()),
                );
                let counts = check_counts.get(&row.id).cloned().unwrap_or_default();
                let counted = CountedCheck::of(&flow, &place, &counts);
                let merge_check_failed = row.conflicts_with.is_some()
                    && row.conflict_reason.as_deref()
                        == Some(super::conflicts::ConflictReason::MergeCheck.as_str());
                let run_apps = self.run_ports().get(&row.id);
                let mut flags = Flags {
                    your_turn: status.is_needs_you_family() && self.focus.covers(&row.id, status),
                    run_apps,
                    resuming_conversation: (row.parked
                        || row.return_mode.as_deref() == Some(crate::recovery::RETURN_RESUME))
                        && (status.is_queued() || status.at_work()),
                    submitted_by_you,
                    // A failed Merge check isn't a conflict: the card says "Merge check failed · fixing".
                    conflicts_with: row.conflicts_with.clone().filter(|_| !merge_check_failed),
                    conflict_in_review: row.conflicts_with.is_some()
                        && row.conflict_reason.as_deref()
                            == Some(super::conflicts::ConflictReason::TestMerge.as_str()),
                    merge_check: if self.merge_checks().is_running(&row.id) {
                        Some(MergeCheckState::Running)
                    } else if merge_check_failed {
                        Some(MergeCheckState::Failed)
                    } else {
                        None
                    },
                    git: self.git_steps().progress(&row.id),
                    sent_back,
                    pinned_at: row.pinned_at,
                    pr_number: pr_number.and_then(|n| u32::try_from(n).ok()),
                    pr_rework: row.pr_rework && status == Status::WaitingForYou,
                    updated_by_agent: agent_edited.contains(&row.id),
                    last_signal_at: row.last_signal_at,
                    answering: answering
                        .get(&row.id)
                        .and_then(|from| key_of.get(from.as_str()).cloned()),
                    asked: asked
                        .get(&row.id)
                        .and_then(|(to, _, _)| key_of.get(to.as_str()).cloned()),
                    asked_question: asked.get(&row.id).map(|(_, q, _)| q.clone()),
                    asked_more: asked.get(&row.id).map_or(0, |(_, _, more)| *more),
                    messages_waiting: waiting
                        .get(&row.id)
                        .and_then(|n| u32::try_from(*n).ok())
                        .unwrap_or(0),
                    // Only while its agent is at it: a ticket that moved on has nothing to pick up.
                    hand_off: self.hand_offs().kind_of(&row.id).filter(|_| {
                        crate::signals::LIVE.contains(&status)
                            || status == Status::MergeConflictFixing
                    }),
                    review_entry: review_entry_flag(&row, status, &counted),
                    validation_round: failed_round_marker(&row, status, &counted),
                    validating_round: validating_round(status, &counted),
                    check: counted.name.clone(),
                    moved_past_check: counts.moved_past_reason(&flow),
                    arrival: arrivals.remove(&row.id),
                    conflict_files: row
                        .conflict_files
                        .as_deref()
                        .and_then(|f| serde_json::from_str(f).ok())
                        .unwrap_or_default(),
                    merged_automatically: row.merged_automatically && status == Status::Merged,
                    hook_refusal: row
                        .hook_refusal
                        .as_deref()
                        .and_then(|j| serde_json::from_str(j).ok()),
                    delivered_without_checks: row.delivered_without_checks
                        && status == Status::Merged,
                    delivering_automatically: delivering.contains(&row.id),
                    pr_provider_not_detected: status == Status::ToDeliver
                        && !delivering.contains(&row.id)
                        && row.start_problem_step.as_deref() == Some(NO_PR_PROVIDER_MARK),
                    done_without_merge: done_without_merge(&row, status),
                    partly_merged: status == Status::Merged
                        && row.outcome.as_deref()
                            == Some(crate::domain::Outcome::PartlyMerged.as_str()),
                    nothing_to_merge: row.nothing_to_merge.clone().filter(|_| {
                        status == Status::ClosedNotMerged || done_without_merge(&row, status)
                    }),
                    open_decisions: open_decisions
                        .get(&row.id)
                        .filter(|_| status == Status::WaitingForYou)
                        .and_then(|n| u32::try_from(*n).ok())
                        .unwrap_or(0),
                    ..Flags::default()
                };
                // The checker's verdict, while the agent fixes it or after the last round failed.
                if flags.validation_round.is_some() || status == Status::CheckFailed {
                    flags.verdict = verdicts
                        .get(&row.id)
                        .and_then(|body| first_line(body.as_deref()?));
                }
                let own_helpers = helpers.get(&key).map(Vec::as_slice).unwrap_or_default();
                flags.piece_wait = crate::helpers::restart::piece_wait(
                    own_helpers,
                    status,
                    row.interrupted_from.as_deref().and_then(|s| s.parse().ok()),
                    row.signal_text.as_deref(),
                    questions.get(&row.id).map(|open| {
                        (
                            open.helper_id.as_deref(),
                            open.question.text.as_str(),
                            open.pass_on_note.as_deref(),
                        )
                    }),
                );
                flags.helpers_to_resume = crate::helpers::restart::to_resume(own_helpers, status);
                flags.merged_into = merged_into
                    .get(&row.id)
                    .filter(|_| status == Status::MergedInto)
                    .cloned();
                flags.missing_skill = missing_skills.remove(&row.id);
                // Its sessions' prompts on screen; one in a delivery skill turn reads Needs you while the ticket keeps
                // its status, and so does one in a finished ticket's answer session ("answering SHOP-36"). Being in
                // that terminal holds back only its alert, as for any prompt.
                let drawn = self.session_prompts().of_ticket(&row.id);
                flags.prompts_drawn_in = drawn.iter().map(|p| p.session.clone()).collect();
                flags.session_prompt = drawn.into_iter().find_map(|p| {
                    let turn = super::session_prompts::shown_without_status(
                        status,
                        p.kind,
                        flows.get(&row.id).copied(),
                        flags.answering.as_ref(),
                    )?;
                    Some(crate::domain::SessionPrompt {
                        session: p.session,
                        prompt: p.prompt,
                        since: p.since,
                        turn,
                    })
                });
                if flags.session_prompt.is_some() {
                    flags.your_turn = self.focus.covers(&row.id, Status::NeedsYou);
                }
                let port = |p: Option<i64>| p.and_then(|p| u16::try_from(p).ok());
                let work = Work {
                    agent_port: port(row.agent_port),
                    app_ports: app_ports.remove(&row.id).unwrap_or_default(),
                    branch_locked: row.branch_pushed,
                    build_state: row.build_state.parse().unwrap_or_default(),
                    build_problem: row.build_problem,
                    resource_name: row.resource_name,
                    resource_state: row.resource_state.parse().unwrap_or_default(),
                    schema_overlap: row
                        .schema_overlap
                        .as_deref()
                        .and_then(|j| serde_json::from_str(j).ok())
                        .unwrap_or_default(),
                    remote_warning: row
                        .remote_warning
                        .as_deref()
                        .and_then(remote_warnings_of)
                        .and_then(|(one, _)| one),
                    remote_warnings: row
                        .remote_warning
                        .as_deref()
                        .and_then(remote_warnings_of)
                        .map(|(_, all)| all)
                        .unwrap_or_default(),
                };
                // While a start runs, its current step is marked here too (no message yet); that isn't a problem.
                let start_problem = row
                    .start_problem_step
                    .as_deref()
                    .filter(|_| matches!(status, Status::Held | Status::StartInterrupted))
                    .and_then(|s| s.parse().ok())
                    .map(|step| StartProblem {
                        step,
                        message: row.start_problem_message.unwrap_or_default(),
                        hook: row
                            .start_problem_hook
                            .as_deref()
                            .filter(|_| status == Status::StartInterrupted)
                            .and_then(|j| serde_json::from_str(j).ok()),
                    });
                let interrupted_from = row
                    .interrupted_from
                    .as_deref()
                    .filter(|_| status == Status::Interrupted)
                    .and_then(|s| s.parse::<Status>().ok())
                    .filter(|s| s.is_needs_you_family() || *s == Status::Checking);
                // A Delivery stop that kept the ticket where it was has its text there too.
                let auto_merge_stop: Option<crate::domain::AutoMergeStop> =
                    row.auto_merge_stop.as_deref().and_then(|s| s.parse().ok());
                let stopped_in_place = auto_merge_stop.is_some_and(|s| s.keeps_place())
                    && matches!(status, Status::WaitingForYou | Status::ToDeliver);
                let signal = (status.is_needs_you_family()
                    || status == Status::WorkingInBackground
                    || interrupted_from.is_some()
                    || stopped_in_place)
                    .then_some(AgentSignal {
                        text: row.signal_text,
                        since: row.signal_since,
                        wakeup_at: row.wakeup_at,
                    });
                // In a check of the user's an open question shows without changing the status
                // ([`Ticket::question_in_place`]).
                let question = (status == Status::AsksYou
                    || interrupted_from == Some(Status::AsksYou)
                    || status.set() == StatusSet::HumanCheck)
                    .then(|| questions.get(&row.id).map(|open| open.question.clone()))
                    .flatten();
                let pushed_differs: Option<crate::pr::verify::PushedDiff> = row
                    .pushed_differs
                    .as_deref()
                    .and_then(|j| serde_json::from_str(j).ok());
                if pushed_differs.is_some() {
                    flags.changed_since_review = true;
                }
                Ok(Ticket {
                    pushed_differs,
                    interrupted_from,
                    question,
                    signal,
                    // Started work reads as it did when the branch and worktree were part of it.
                    work: (work != Work::default()
                        || own_repos.iter().any(|r| {
                            r.branch.is_some()
                                || r.worktree.is_some()
                                || r.base_sha.is_some()
                                || r.pr_url.is_some()
                        }))
                    .then_some(work),
                    start_problem,
                    key,
                    title: row.title,
                    body: row.body,
                    plan: row.plan,
                    plan_by: row.plan_by.map(|by| by.parse().expect("infallible")),
                    plan_at: row.plan_at,
                    priority: Priority::from_number(row.priority).unwrap_or_default(),
                    place,
                    status,
                    repos: own_repos,
                    base_locked: row.branch_locked,
                    depends_on,
                    flags,
                    created_by: row.created_by.parse().expect("infallible"),
                    updated_by: row.updated_by.map(|a| a.parse().expect("infallible")),
                    started_at: row.started_at,
                    created_at: row.created_at,
                    updated_at: row.updated_at,
                    status_since: row.state_since,
                    queued_at: row.queued_at,
                    ready_since: row.ready_since,
                    wait_kind: super::wait::WaitKind::stored(row.wait_kind.as_deref()),
                    validation_round: counted.count.shown_round(),
                    auto_merge_conflicts: u32::try_from(row.auto_merge_conflicts).unwrap_or(0),
                    auto_merge_stop,
                    id: row.id,
                })
            })
            .collect()
    }
}

/// `SHOP` + 40 → `SHOP-40`.
pub(crate) fn key_from_parts(project: &str, number: i64) -> Option<TicketKey> {
    let project = ProjectKey::new(project).ok()?;
    Some(TicketKey::new(project, u32::try_from(number).ok()?))
}

/// The agent check a ticket's round markers count for (FLW-13): its name, its counter and its rounds (the stage's,
/// with the extra ones the user allowed).
struct CountedCheck {
    name: Option<String>,
    count: super::validation::CheckCount,
    rounds: u32,
}

impl CountedCheck {
    fn of(
        flow: &crate::flow::Flow,
        place: &Place,
        counts: &super::validation::CheckCounts,
    ) -> Self {
        let check = counts.counting(flow, place);
        let count = check.map(|c| counts.of(&c.id)).unwrap_or_default();
        let in_it = check.is_some_and(|c| place.stage() == Some(c.id.as_str()));
        Self {
            name: check
                .filter(|_| in_it || count.fails > 0 || count.passed_round.is_some())
                .map(|c| c.name.clone()),
            rounds: flow.check_rounds(check.map(|c| c.id.as_str()), count.extra),
            count,
        }
    }
}

/// Done without a merge ([`crate::domain::Outcome::DoneWithoutMerge`]): Merged, with no merge commit.
fn done_without_merge(row: &TicketRow, status: Status) -> bool {
    status == Status::Merged
        && row.outcome.as_deref() == Some(crate::domain::Outcome::DoneWithoutMerge.as_str())
}

/// "Validated · round 2" and the like: how the ticket reached Review (d0063). Shown in Review, Approved and Done.
fn review_entry_flag(
    row: &TicketRow,
    status: Status,
    counted: &CountedCheck,
) -> Option<crate::domain::ReviewEntryFlag> {
    let entry: crate::domain::ReviewEntry = row.review_entry.as_deref()?.parse().ok()?;
    matches!(
        status.set(),
        StatusSet::HumanCheck | StatusSet::Delivery | StatusSet::Done
    )
    .then(|| crate::domain::ReviewEntryFlag {
        entry,
        round: counted.count.shown_round(),
    })
}

/// "Validation failed · round 1 of 3": the agent works again after a failed round (VAL-04), counted on the check
/// that failed it. The rounds are that check's; "Give it another round" adds to them.
fn failed_round_marker(
    row: &TicketRow,
    status: Status,
    counted: &CountedCheck,
) -> Option<crate::domain::ValidationRound> {
    let round = Some(counted.count.fails).filter(|r| *r > 0)?;
    let working = matches!(
        status,
        Status::Working
            | Status::WorkingInBackground
            | Status::AsksYou
            | Status::NeedsYou
            | Status::Idle
            | Status::WaitingForLimitReset
    );
    (working && row.review_entry.is_none()).then_some(crate::domain::ValidationRound {
        round,
        of: counted.rounds,
    })
}

/// "validator · round 1 of 3": the round the validator is checking (Validating…, Needs you · validator; d0063).
fn validating_round(
    status: Status,
    counted: &CountedCheck,
) -> Option<crate::domain::ValidationRound> {
    matches!(status, Status::Checking | Status::CheckerNeedsYou).then(|| {
        crate::domain::ValidationRound {
            round: counted.count.fails + 1,
            of: counted.rounds,
        }
    })
}

/// The project's tickets' app ports (agents run the app), by ticket id, lowest port first.
async fn project_app_ports(
    pool: &sqlx::SqlitePool,
    project_id: &str,
) -> Result<std::collections::HashMap<String, Vec<AppPort>>, BoardError> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT a.ticket_id, a.app, a.port FROM app_ports a JOIN tickets t ON t.id = a.ticket_id
         WHERE t.project_id = ? ORDER BY a.port",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let mut all: std::collections::HashMap<String, Vec<AppPort>> = std::collections::HashMap::new();
    for (ticket, app, port) in rows {
        if let Ok(port) = u16::try_from(port) {
            all.entry(ticket).or_default().push(AppPort { app, port });
        }
    }
    Ok(all)
}

/// A comment's first line with text, trimmed: what a card shows of a verdict.
fn first_line(body: &str) -> Option<String> {
    body.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// Takes the project's next ticket number. Numbers are never handed out twice (d0029).
async fn allocate_number(
    tx: &mut Transaction<'_, Sqlite>,
    project_id: &str,
) -> Result<i64, BoardError> {
    Ok(sqlx::query_scalar(
        "UPDATE projects SET next_ticket_number = next_ticket_number + 1 WHERE id = ?
         RETURNING next_ticket_number - 1",
    )
    .bind(project_id)
    .fetch_one(&mut **tx)
    .await?)
}

/// Appends a row to the `events` log.
pub(crate) async fn record_event(
    tx: &mut Transaction<'_, Sqlite>,
    ticket_id: &str,
    kind: EventKind,
    actor: &Actor,
    payload: Value,
) -> Result<(), BoardError> {
    sqlx::query(
        "INSERT INTO events (id, ticket_id, kind, actor, payload_json, at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(ticket_id)
    .bind(kind.as_str())
    .bind(actor.to_string())
    .bind(payload.to_string())
    .bind(now_ms())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn change(field: Field, before: Option<&str>, after: Option<&str>) -> FieldChange {
    FieldChange {
        field,
        before: before.map(str::to_owned),
        after: after.map(str::to_owned),
    }
}

/// A base branch as the user typed it, trimmed; an empty one is refused.
fn non_empty_base(base: &str) -> Result<&str, BoardError> {
    let base = base.trim();
    if base.is_empty() {
        return Err(BoardError::refused(
            Refusal::NoBaseBranch,
            "The base branch can't be empty",
        ));
    }
    Ok(base)
}

/// The recorded change of a ticket's base: the branch before and after for a one-repo ticket, as always; with several
/// repos, each repo that moved by name ("frontend: develop" → "frontend: release/2.3").
fn base_change(before: &Ticket, after: &Ticket) -> FieldChange {
    if before.repos.len() <= 1 {
        return change(
            Field::BaseBranch,
            Some(before.base().branch()),
            Some(after.base().branch()),
        );
    }
    let mut was = Vec::new();
    let mut now = Vec::new();
    for (old, new) in before.repos.iter().zip(&after.repos) {
        if old.base != new.base {
            was.push(format!("{}: {}", old.name, old.base.branch()));
            now.push(format!("{}: {}", new.name, new.base.branch()));
        }
    }
    change(
        Field::BaseBranch,
        Some(&was.join(", ")),
        Some(&now.join(", ")),
    )
}

fn required_title(title: &str) -> Result<String, BoardError> {
    let title = title.trim();
    if title.is_empty() {
        Err(BoardError::refused(
            Refusal::EmptyField,
            "A ticket needs a title",
        ))
    } else {
        Ok(title.to_owned())
    }
}
