# 136 · A multi-repo ticket lands every repo or none; PRs open as today and end in one go

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 124, 125, 126, 127, 128, 131

## Summary

Local merge of a ticket that changed several repos lands all of them or none: Otaq prepares every repo's merge first
and moves the targets only when all are ready, so there is no delivery order and no partly delivered ticket. With PR
delivery, the PRs open on Approve as today, link each other, and the ticket ends once every PR is marked; a PR
closed while others merged ends it as "Done · partly merged", with a follow-up ticket for the rest.

## Decision

- **One Approve, Done once every changed repo has landed** (124, unchanged).
- **Local merge lands every repo or none:**
  - On Approve, Otaq prepares each changed repo's merge in a scratch worktree and runs its merge check there, as it
    does for one repo today.
  - **Any repo refuses → nothing lands.** A conflict or a failed merge check goes back to the agent, as today. A
    diverged base, a refusing hook, or uncommitted changes in the user's checkout stop with Needs you and Retry, as
    today.
  - **All ready → the targets move.**
  - **Rare:** a target moves between preparing and landing, so one repo fails after others landed. The ticket shows
    Needs you with Retry, which lands what is left. It has no screen of its own.
- **No delivery order:** the agent proposes none, and Review has no order to change. "1 of 3 landed" and "Approve &
  merge 2 repos left" are gone.
- **PR delivery opens the PRs on Approve, as today,** with no test merge first. Each PR links the ticket's other PRs.
  When the merge order matters, the agent writes it in the PR text ("merge after backend #12"). It is advice only.
- **Each PR row has Mark merged and Mark closed,** and the Repos section has **Mark all merged**.
- **The ticket ends when every PR is marked:**
  - all merged → Done;
  - all closed → "Done · not merged", as one closed PR ends a ticket today;
  - some merged, some closed → **"Done · partly merged"**, and its Repos rows show which repos didn't land.
- **Follow up on a closed repo:** a partly merged ticket offers **Follow up on frontend**. It files a new ticket that
  starts from that repo's branch and carries the closed PR's link and comments. A ticket never delivers part of itself
  a second time.
- **Approve's other endings apply to the whole ticket,** never per repo: Done without merging, or merging into
  another ticket.

## Why

Preparing every merge before moving any target finds every refusal up front, so a local merge can't half-ship and an
order has nothing left to protect. With PRs, the team merges on the PR host and Otaq can't stop a half-ship; it can
only make it visible and make the next step easy. The user has just marked the PR closed themselves, so a question
would repeat their own action. The "partly merged" label keeps it from passing for a clean Done.

Turned down:
- **A delivery order the agent proposes and the user can drag in Review (125):** with all-or-nothing local merge it
  protects nothing, and for PRs a line in the PR text does the same.
- **Testing every repo before opening PRs (126, 128):** a hidden rule that today's PR delivery doesn't have.
- **Needs you after a mixed PR end, or a question at Mark closed, with Send back to the agent (131):** sending one
  repo back needs a second, partial Review and delivery path. A follow-up ticket gets the work done through the
  normal path. The cost is a new agent session, which starts from the branch and the review comments.
