# 126 · Every changed repo is test-merged and merge-checked before any of them lands

- **Date:** 2026-11-27
- **Status:** Superseded by 136
- **Related:** 124, 125

## Summary

On Approve, every repo the ticket changed is first test-merged into its target and, where the project has one, run
through its merge check. Only when all of them pass does the first repo land. A problem found then lands nothing and
is handled as a delivery problem is today.

## Decision

- **Before anything lands, every changed repo is tested:** a test merge into its target branch, then its merge check
  when one is set.
- **All pass:** the repos land one after the other in the order shown (124, 125).
- **One fails:** nothing lands. The ticket goes back to its agent on its own, as a conflict or a failed merge check
  does today: it is fixed, the later stages run again, and the ticket returns to Review for a new Approve. The same
  "three in a row" stop applies.
- **A repo still fails after others have landed** (its target moved in between): the landed repos stay landed. The
  failing repo goes back to the agent as today, and its new Approve delivers only the repos still to land. The
  ticket's per-repo view shows which have landed.
- **Problems that aren't the agent's to fix** (a base that diverged, the user's checkout has uncommitted changes, a
  hook refused, a push that didn't land) stop delivery at that repo with Needs you and a retry, as today. Repos that
  already landed stay landed.

## Why

A product half-shipped (the API merged, its frontend not) is the state users fear most. Testing every repo before the
first one lands makes it rare, and it extends checks Otaq already runs (the early test merge, the merge check)
instead of adding new ones. Two alternatives were turned down:
- today's behaviour repo by repo, with no test up front, which half-ships at every conflict;
- delivering a fixed repo without a new Approve, which would land a change the user didn't review again.
