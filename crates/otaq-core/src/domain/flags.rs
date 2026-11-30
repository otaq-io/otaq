//! Flags: facts about a ticket that are independent of its status (SDD §7.2). A card shows them next to the
//! status; which one wins the card's pill slot is the card's concern (T-0031).

use serde::{Deserialize, Serialize};

use super::{TicketKey, stored_enum};
use crate::git::GitStep;

/// "Sent back · 3 comments · round 2" (d0034); "Sent back · 1 decision changed · round 2" (DEC-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentBack {
    pub comments: u32,
    pub round: u32,
    /// The recorded decisions Change… sent back in this round (DEC-06, d0084).
    #[serde(default)]
    pub decisions: u32,
}

/// Where a ticket's Merge check is (d0120): what the card and the sheet say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeCheckState {
    /// Local merge runs it now, before the target moves; the user can stop it.
    Running,
    /// It failed: nothing was merged and the ticket's agent fixes it.
    Failed,
}

impl MergeCheckState {
    /// "Merging · running the merge check", "Merge check failed · fixing".
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => super::validation::MERGE_CHECK_RUNNING,
            Self::Failed => super::validation::MERGE_CHECK_FAILED_FIXING,
        }
    }
}

/// Which of Otaq's own git operations runs on a ticket ([`GitProgress`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitOperation {
    /// Approve & merge, or an automatic Delivery's Local merge.
    Merge,
    /// A start: the base brought up to date, the worktree made, a reopened ticket's update from its base.
    Start,
}

/// Where one repo of a several-repo ticket's Approve & merge is now (tuq 136, E4-A): each repo's row says its own step,
/// with no order and no count. Kept in memory while the merge runs ([`crate::board::git_steps`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoMergeStep {
    /// Its refusals, the update of its ticket branch and its squash commit: `preparing…`.
    Preparing,
    /// Its merge check runs on the prepared commit: `merge checking…`.
    Checking,
    /// Prepared (and checked, when its check was due), waiting for every other repo: `ready`.
    Ready,
    /// Its target moves to the prepared commit: `landing…`.
    Landing,
    /// Its target moved: `merged into main`.
    Landed,
}

/// One of Otaq's own git operations running on the ticket now: the step git is really on and the user's hook that
/// runs, if one does ("running your pre-commit hook · 40 s"). Kept in memory while it runs
/// ([`crate::board::git_steps`]); a restart shows none. Not a flag of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitProgress {
    pub operation: GitOperation,
    /// The branch it merges into, or the base a start brings up to date: `main`.
    pub target: String,
    /// The step it is on, once it has said one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<GitStep>,
    /// The steps it was on before, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<GitStep>,
    /// The user's hook that runs right now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<GitHookRunning>,
}

/// The user's hook that runs right now, in a [`GitProgress`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHookRunning {
    /// `pre-commit`.
    pub name: String,
    /// Where git runs it, the home shortened (`~/code/shop-web`): the user's own folder when the target branch moves
    /// there.
    pub folder: String,
    /// When it started, in Unix milliseconds.
    pub since_ms: i64,
}

/// What a helper of the ticket waits for the user with (d0133 audit 3): its question, once the agent in charge passed
/// it on, or its tool's permission prompt, which goes straight to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PieceWaitKind {
    /// "SHOP-40 · 40.2 asks": the question the agent in charge passed on.
    Asks,
    /// "SHOP-40 · 40.3 needs you": its permission prompt, answered in its own terminal (d0011, d0016).
    NeedsYou,
}

/// The helper of the ticket that waits for the user (d0133 audit 3): the card's line, the chip and the Needs you item
/// name its piece, and ⌘J and the chip open its terminal. Not a flag of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PieceWait {
    pub piece: u32,
    /// How the piece is shown: "40.3".
    pub label: String,
    pub kind: PieceWaitKind,
    /// The helper's session: the terminal ⌘J and the chip open. `None` once it ended (a restart).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// "SHOP-40 · 40.2 asks", "SHOP-40 · 40.3 needs you".
    pub chip: String,
    /// "40.2 asks: Can guests save items?", "40.3 needs you: Allow `rm -rf .next`?".
    pub line: String,
    /// Asks: the agent in charge's note, "passed this to you: it's a product question the plan doesn't answer".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Every flag of SDD §7.2. Absent flags are `None`, `false` or zero.
/// One app whose Run is up (agents run the app): its name, its port and the stage of the agent that started it ("Dev"; `None`
/// when you did).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningApp {
    pub app: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
}

/// The turn of a ticket's session whose permission prompt reads Needs you while the ticket keeps its status
/// ([`SessionPrompt`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptTurn {
    /// The Open PR skill, once the user confirmed the PR, or an automatic PR's.
    OpenPr,
    /// The Push skill: Push to PR, its Retry, or an automatic PR's push to an open PR.
    PushToPr,
    /// A finished ticket's agent started again to answer `asking`'s question (an answer session). Unlike the delivery
    /// turns, only the finished card's line ("Needs you · answering SHOP-36"), the Needs you item, its notification
    /// and the sheet's prompt read it: the card stays in Done with its status, and neither floats nor reads live.
    Answering { asking: TicketKey },
}

impl PromptTurn {
    /// "Open PR", "Push to PR", "Answering".
    pub fn label(&self) -> &'static str {
        match self {
            Self::OpenPr => "Open PR",
            Self::PushToPr => "Push to PR",
            Self::Answering { .. } => "Answering",
        }
    }

    /// The ticket whose question an answer session's prompt holds up; `None` for a delivery turn.
    pub fn asking(&self) -> Option<&TicketKey> {
        match self {
            Self::Answering { asking } => Some(asking),
            Self::OpenPr | Self::PushToPr => None,
        }
    }
}

/// A ticket's session prompt, shown without changing its status: the permission prompt on the screen of one of the
/// ticket's own sessions while the ticket waits where it is (in Review, To deliver), or while a finished ticket answers
/// another's question ([`PromptTurn::Answering`]). The card, the pill, the strip and
/// the notifications read Needs you naming it, as for any prompt, but the ticket keeps its column and its status, so
/// every action on it stays as it was; once the prompt is answered it reads as before. Kept in memory
/// ([`crate::board::session_prompts`]); a restart shows none. Not a flag of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionPrompt {
    /// The session whose terminal answers it.
    pub session: String,
    /// The tool's prompt as its hook said it ("Run command: git push origin otaq/SHOP-18").
    pub prompt: String,
    /// When it was drawn, in Unix milliseconds: the Needs you item's age.
    pub since: i64,
    /// The turn it came in.
    pub turn: PromptTurn,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flags {
    /// When the ticket was pinned, in Unix milliseconds (d0047). Pinned is not a status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<i64>,
    /// Sent back · N comments · round K (d0034).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_back: Option<SentBack>,
    /// Conflicts with `<base>`: the base branch it conflicts with (d0038).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflicts_with: Option<String>,
    /// The conflict came from the test merge after another ticket merged, while this one waited in Review (d0127):
    /// while its agent fixes it the card says "Conflicts with main · fixing". Not a flag of its own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub conflict_in_review: bool,
    /// Changed since you reviewed it (d0043).
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_since_review: bool,
    /// N messages waiting to be typed into the ticket's live agent session (d0048); a check's own don't count.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub messages_waiting: u32,
    /// A hand-off typed into the live session that its agent hasn't picked up yet: "Sent back · waiting for the agent
    /// to pick it up" (d0118). Cleared by the session's next hook or `otaq` command; never stored (a restart drops it).
    /// Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand_off: Option<super::HandOffKind>,
    /// The apps whose Run is up, in the project's order: `▶ :4020` for one app (d0035), `▶ web :4020 · api :4021`
    /// for several (agents run the app). Empty: nothing runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub run_apps: Vec<RunningApp>,
    /// Updated by agent (d0019).
    #[serde(default, skip_serializing_if = "is_false")]
    pub updated_by_agent: bool,
    /// Answering another ticket's question: "answering SHOP-42" (d0030).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answering: Option<TicketKey>,
    /// Asked another ticket and waits for the answer: "asked SHOP-41 · waiting" (d0030). The oldest open
    /// question; it lasts until the answer was typed into this ticket's session (MSG-06).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<TicketKey>,
    /// The oldest open question's text ("Waiting for an answer: …").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_question: Option<String>,
    /// More open questions besides the oldest: "asked SHOP-41 +1 · waiting".
    #[serde(default, skip_serializing_if = "is_zero")]
    pub asked_more: u32,
    /// When the agent last signalled, in Unix milliseconds (d0027).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_signal_at: Option<i64>,
    /// Tokens used so far (d0020).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// The ticket ran a conversation whose token count couldn't be read (Claude Code's file is missing or
    /// changed format): shown as "—" (USG-01). Not a flag of its own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tokens_unknown: bool,
    /// PR #N (d0015, d0017).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u32>,
    /// Back from Approved for PR rework and not submitted again: "Back for rework · Send back to start the agent"
    /// (d0041). Once resubmitted, Approve offers Push to PR.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pr_rework: bool,
    /// An automatic PR delivery waits To deliver because no PR provider matches the remote: its card says so, with
    /// Set up…; the user's click (Approve & open PR) still works with their own Open PR skill.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pr_provider_not_detected: bool,
    /// In Review because the user submitted it (d0052): the note, possibly empty ("Submitted by you · “…”").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitted_by_you: Option<String>,
    /// A parked ticket back in Dev, about to continue its conversation: "Resuming conversation…" (d0052).
    #[serde(default, skip_serializing_if = "is_false")]
    pub resuming_conversation: bool,
    /// How it reached Review (d0063): "Validated · round 2", "Submitted by you"…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_entry: Option<super::ReviewEntryFlag>,
    /// A working card whose last validation round failed and went back to the agent: "Validation failed ·
    /// round 1 of 3".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_round: Option<super::ValidationRound>,
    /// Validating… or Needs you · validator: the round the validator checks, "validator · round 1 of 3" (d0063).
    /// Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validating_round: Option<super::ValidationRound>,
    /// The agent check the round markers count for, by name ("Security"): the check the card is in, else the one
    /// that counted last, the one that sent it back (FLW-13, each check counts its own). Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    /// The checks the user moved it past in this walk ("Failed Security 3 times · moved by you", "Skipped Security ·
    /// by you"; FLW-13), said on its card at a click Delivery. Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_past_check: Option<String>,
    /// How it came to wait in a human check or at its Delivery ("Passed Security · round 2", "Skipped Security · by
    /// you", "Moved back by you"; FLW-14, [`crate::board::human_check::Arrival`]). Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrival: Option<crate::board::human_check::Arrival>,
    /// The last failed round's verdict, while the agent fixes it or after the last round failed: the first line of
    /// the comment its checker posted in that round ("Fail: the 10,000 row limit isn't enforced; …"), which the card
    /// shows with "· see comment" (CMT-10, d0109). Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    /// The files the recorded conflict touches: "Merge conflict · fixing · lib/wishlist.ts" (d0064). Not a flag
    /// of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflict_files: Vec<String>,
    /// Merged by an automatic local Delivery: "Merged automatically" (d0064, d0108).
    #[serde(default, skip_serializing_if = "is_false")]
    pub merged_automatically: bool,
    /// Done through an automatic Delivery with a check before it that didn't pass (skipped, moved past) or no check
    /// at all: "Delivered without all checks" (amber).
    #[serde(default, skip_serializing_if = "is_false")]
    pub delivered_without_checks: bool,
    /// An automatic Delivery is under way (FLW-15): its agent opens or pushes the PR with no dialog. The card waits
    /// for nobody, so it isn't in Needs you's group 3. Not a flag of its own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub delivering_automatically: bool,
    /// Finished without a merge, from the Approve menu or an agent's `otaq stage done`
    /// ([`crate::domain::Outcome::DoneWithoutMerge`]): Merged, so
    /// tickets waiting on it start, with no merge commit and its branch kept. "Done · nothing to merge" with
    /// [`Self::nothing_to_merge`]. Not a flag of its own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub done_without_merge: bool,
    /// Several repos delivered by PRs ended mixed ([`crate::domain::Outcome::PartlyMerged`], tuq 136): Merged, so
    /// tickets waiting on it start, and "Done · partly merged" in amber. Not a flag of its own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub partly_merged: bool,
    /// The branch had nothing beyond its base when the ticket finished: on a ticket [`Self::done_without_merge`],
    /// "Done · nothing to merge", with the agent's `otaq stage done` reason (AGM-10) or empty (the Approve menu's
    /// Done, or no reason given). On a ticket closed by `stage done` before it finished as Done: "Closed · nothing to
    /// merge". Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nothing_to_merge: Option<String>,
    /// The Merge check (d0120): "Merging · running the merge check" while Local merge runs it, "Merge check failed ·
    /// fixing" while the agent fixes what it found. Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_check: Option<MergeCheckState>,
    /// Approve & merge or a start running its git steps now: the step and the hook that runs ("Merging · running
    /// your pre-commit hook · 40 s"). Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitProgress>,
    /// A Backlog ticket whose dependencies are all merged: the quiet "Ready to start" hint. It never
    /// starts by itself (d0066, SCH-02).
    #[serde(default, skip_serializing_if = "is_false")]
    pub ready_to_start: bool,
    /// Waits for a free agent: its place among every project's tickets waiting for one, in the start order the agent
    /// limit takes them (1 is next): "Waits for a free agent · 2nd in line". Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_line: Option<u32>,
    /// A needs-you status while the user's terminal for the waiting session has focus (ATT-03, d0042; per session,
    /// so the validator's prompt calms only with the validator's terminal, d0063): its alerts are held back (no Needs
    /// you item in the strip, no notification, no sound), but the card, the sheet's pill and the session still read
    /// the real state, Needs you included; the hint under the terminal says "you're here, so no alert".
    #[serde(default, skip_serializing_if = "is_false")]
    pub your_turn: bool,
    /// "1 decision": the open recorded decisions of a ticket in Ready for Review
    /// (DEC-03, d0084). Zero in every other column and once approved. Not a flag of its own: a neutral count in the
    /// card's meta row.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub open_decisions: u32,
    /// A helper waits for the user (d0133 audit 3): its passed-on question (Asks you) or its permission prompt (Needs
    /// you). Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piece_wait: Option<PieceWait>,
    /// Interrupted or Parked: the helpers Resume (or un-park) brings back, those that were working or sent back
    /// ("40.2", "40.3"; d0133 audit 5): "Interrupted · 2 helpers were working". Not a flag of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helpers_to_resume: Vec<String>,
    /// Merged into another ticket's branch, waiting for it to land: the card's "Merged into SHOP-18". Set only while
    /// the ticket is [`super::Status::MergedInto`]. Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_into: Option<TicketKey>,
    /// A stage held because its tool doesn't have the skill it names (a stage runs only on a tool that has its
    /// skill): the ticket waits in Needs you, "Codex doesn't have the skill `$team-validate`". Set while the held
    /// stage still waits; not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_skill: Option<MissingSkill>,
    /// A project's git hook refused one of Otaq's own git steps on the ticket: which hook, its whole output and the
    /// operation it refused, for the card's Needs you flag and the sheet. Not a flag of its own: the stop it put the
    /// ticket in shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_refusal: Option<crate::git::RefusedHook>,
    /// A ticket's session prompt, shown without changing its status (the Push skill waits at a permission prompt
    /// while the ticket stays in Review): see [`SessionPrompt`]. Not a flag of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_prompt: Option<SessionPrompt>,
    /// The ticket's own sessions with a permission prompt on screen now, whatever the ticket shows: each one's header
    /// reads "Waiting for you". Not a flag of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompts_drawn_in: Vec<String>,
}

/// The tool a held stage would have run on and the skill that tool doesn't have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingSkill {
    pub tool: crate::agent_tools::Tool,
    pub skill: String,
}

impl MissingSkill {
    /// "Codex doesn't have the skill `$team-validate`".
    pub fn text(&self) -> String {
        crate::flow::proposal::missing_skill_text(self.tool, &self.skill)
    }
}

fn is_false(b: &bool) -> bool {
    !b
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

stored_enum! {
    /// The name of each flag, for code that ranks or lists them.
    pub enum Flag ("flag") {
        Pinned = "pinned",
        SentBack = "sent_back",
        ConflictsWithBase = "conflicts_with_base",
        ChangedSinceReview = "changed_since_review",
        MessagesWaiting = "messages_waiting",
        RunRunning = "run_running",
        UpdatedByAgent = "updated_by_agent",
        Answering = "answering",
        Asked = "asked",
        LastSignal = "last_signal",
        Tokens = "tokens",
        PrNumber = "pr_number",
        PrRework = "pr_rework",
        PrProviderNotDetected = "pr_provider_not_detected",
        SubmittedByYou = "submitted_by_you",
        ResumingConversation = "resuming_conversation",
        ReviewEntry = "review_entry",
        ValidationRound = "validation_round",
        MergedAutomatically = "merged_automatically",
        DeliveredWithoutChecks = "delivered_without_checks",
        YourTurn = "your_turn",
    }
}

impl Flags {
    pub fn is_pinned(&self) -> bool {
        self.pinned_at.is_some()
    }

    /// The flags that are set, in declaration order.
    pub fn set(&self) -> Vec<Flag> {
        let present = [
            (Flag::Pinned, self.pinned_at.is_some()),
            (Flag::SentBack, self.sent_back.is_some()),
            (Flag::ConflictsWithBase, self.conflicts_with.is_some()),
            (Flag::ChangedSinceReview, self.changed_since_review),
            (Flag::MessagesWaiting, self.messages_waiting > 0),
            (Flag::RunRunning, !self.run_apps.is_empty()),
            (Flag::UpdatedByAgent, self.updated_by_agent),
            (Flag::Answering, self.answering.is_some()),
            (Flag::Asked, self.asked.is_some()),
            (Flag::LastSignal, self.last_signal_at.is_some()),
            (Flag::Tokens, self.tokens.is_some()),
            (Flag::PrNumber, self.pr_number.is_some()),
            (Flag::PrRework, self.pr_rework),
            (Flag::PrProviderNotDetected, self.pr_provider_not_detected),
            (Flag::SubmittedByYou, self.submitted_by_you.is_some()),
            (Flag::ResumingConversation, self.resuming_conversation),
            (Flag::ReviewEntry, self.review_entry.is_some()),
            (Flag::ValidationRound, self.validation_round.is_some()),
            (Flag::MergedAutomatically, self.merged_automatically),
            (Flag::DeliveredWithoutChecks, self.delivered_without_checks),
            (Flag::YourTurn, self.your_turn),
        ];
        present
            .into_iter()
            .filter_map(|(flag, on)| on.then_some(flag))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_set() -> Flags {
        Flags {
            pinned_at: Some(1),
            sent_back: Some(SentBack {
                comments: 3,
                round: 2,
                decisions: 0,
            }),
            conflicts_with: Some("main".into()),
            conflict_in_review: true,
            changed_since_review: true,
            messages_waiting: 2,
            hand_off: None,
            run_apps: vec![RunningApp {
                app: "app".into(),
                port: 4020,
                started_by: None,
            }],
            updated_by_agent: true,
            answering: Some("SHOP-42".parse().unwrap()),
            asked: Some("SHOP-41".parse().unwrap()),
            asked_question: Some("Which endpoint?".into()),
            asked_more: 1,
            last_signal_at: Some(5),
            tokens: Some(18_400),
            tokens_unknown: false,
            pr_number: Some(482),
            pr_rework: true,
            pr_provider_not_detected: true,
            submitted_by_you: Some("Paging works".into()),
            resuming_conversation: true,
            review_entry: Some(crate::domain::ReviewEntryFlag {
                entry: crate::domain::ReviewEntry::Validated,
                round: 2,
            }),
            validation_round: Some(crate::domain::ValidationRound { round: 1, of: 3 }),
            validating_round: Some(crate::domain::ValidationRound { round: 2, of: 3 }),
            check: Some("Security".into()),
            moved_past_check: Some("Skipped Security · by you".into()),
            arrival: Some(crate::board::human_check::Arrival::Passed {
                stage: "Security".into(),
                round: Some(2),
            }),
            verdict: Some("Fail: the total ignores the coupon".into()),
            conflict_files: vec!["lib/wishlist.ts".into()],
            merged_automatically: true,
            delivered_without_checks: true,
            delivering_automatically: true,
            done_without_merge: true,
            partly_merged: true,
            nothing_to_merge: Some("Already fixed in SHOP-31.".into()),
            merge_check: Some(MergeCheckState::Failed),
            git: Some(GitProgress {
                operation: GitOperation::Merge,
                target: "main".into(),
                step: Some(GitStep::Commit),
                earlier: vec![GitStep::UpdateTarget, GitStep::UpdateBranch],
                hook: Some(GitHookRunning {
                    name: "pre-commit".into(),
                    folder: "~/code/shop-web".into(),
                    since_ms: 7,
                }),
            }),
            ready_to_start: true,
            in_line: Some(2),
            your_turn: true,
            open_decisions: 1,
            piece_wait: Some(PieceWait {
                piece: 3,
                label: "40.3".into(),
                kind: PieceWaitKind::NeedsYou,
                session: Some("s3".into()),
                chip: "SHOP-40 \u{b7} 40.3 needs you".into(),
                line: "40.3 needs you: Allow `rm -rf .next`?".into(),
                note: None,
            }),
            helpers_to_resume: vec!["40.2".into()],
            merged_into: Some("SHOP-18".parse().unwrap()),
            missing_skill: Some(MissingSkill {
                tool: crate::agent_tools::Tool::Codex,
                skill: "team-validate".into(),
            }),
            hook_refusal: Some(crate::git::RefusedHook {
                name: "commit-msg".into(),
                step: Some(crate::git::GitStep::Commit),
                what: "the merge".into(),
                output: "subject must start with feat:".into(),
                message: None,
            }),
            session_prompt: Some(SessionPrompt {
                session: "s1".into(),
                prompt: "Run command: git push origin main".into(),
                since: 9,
                turn: PromptTurn::PushToPr,
            }),
            prompts_drawn_in: vec!["s1".into()],
        }
    }

    #[test]
    fn every_flag_is_reported_once() {
        assert_eq!(all_set().set(), Flag::ALL);
        assert!(Flags::default().set().is_empty());
    }

    #[test]
    fn round_trips_and_stays_small_when_empty() {
        let flags = all_set();
        let json = serde_json::to_string(&flags).unwrap();
        assert_eq!(serde_json::from_str::<Flags>(&json).unwrap(), flags);
        assert_eq!(serde_json::to_string(&Flags::default()).unwrap(), "{}");
        for flag in Flag::ALL {
            assert_eq!(flag.as_str().parse::<Flag>().unwrap(), *flag);
        }
    }
}
