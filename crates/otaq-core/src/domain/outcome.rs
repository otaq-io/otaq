//! How a ticket in Done ended (`tickets.outcome`): merged, closed, or finished without a merge.

use super::stored_enum;

stored_enum! {
    /// How a ticket in Done ended, the stored `tickets.outcome`. Its status says whether it counts as merged:
    /// [`Outcome::Merged`] and [`Outcome::DoneWithoutMerge`] are [`super::Status::Merged`], so tickets waiting on
    /// them start ([`Outcome::PartlyMerged`] too); [`Outcome::Closed`] is Closed · not merged.
    pub enum Outcome ("outcome") {
        /// Local merge, an automatic Delivery or Mark merged: a merge commit landed (or the PR was merged).
        Merged = "merged",
        /// Close ticket or Mark closed (and, before it finished as Done, an agent's `stage done`): abandoned, never
        /// counts as merged.
        Closed = "closed",
        /// Finished without a merge, from the Approve menu ("Done, nothing to merge") or by an agent's `stage done`
        /// with nothing on the branch: no merge commit, the branch is kept, and it counts as merged. The card reads
        /// "Done · nothing to merge" when the branch had nothing beyond its base (`nothing_to_merge` is set), else
        /// "Done · not merged".
        DoneWithoutMerge = "done_without_merge",
        /// Several repos delivered by PRs (tuq 136): once every PR was marked, some repos landed (a PR marked
        /// merged, or a home without a remote merged locally) and others' PRs were marked closed. Done, and counts as
        /// merged; its Repos rows say which repos didn't land. "Done · partly merged".
        PartlyMerged = "partly_merged",
    }
}

/// A ticket finished without a merge ([`Outcome::DoneWithoutMerge`]) whose branch had nothing beyond its base, in the
/// app's words: its card, its sheet's pill and line, History and `otaq list` all say it.
pub const DONE_NOTHING_TO_MERGE: &str = "Done \u{b7} nothing to merge";
/// A ticket finished without a merge whose branch had commits: they didn't land, the branch keeps them.
pub const DONE_NOT_MERGED: &str = "Done \u{b7} not merged";
/// A several-repo ticket whose PRs ended mixed ([`Outcome::PartlyMerged`]): amber on its card and its sheet.
pub const DONE_PARTLY_MERGED: &str = "Done \u{b7} partly merged";
