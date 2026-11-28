# 131 · A PR closed unmerged while others merged puts the ticket on Needs you

- **Date:** 2026-11-27
- **Status:** Superseded by 136
- **Related:** 128

## Summary

When some of a ticket's PRs merge and another is closed unmerged, the ticket doesn't finish on its own. It stays in
Review with Needs you and says which PR closed, and the user sends it back to the agent or finishes it anyway.

## Decision

- **Mixed end:** at least one PR merged and at least one closed unmerged. The ticket stays in Review with Needs you,
  saying which repo's PR closed unmerged ("frontend PR #31 closed unmerged").
- **The user picks:**
  - **Send back to the agent:** the closed repo's work goes back to the ticket's agent and is delivered again.
  - **Finish anyway:** the ticket is Done, and its per-repo view keeps which repos landed and which didn't.
- **Every PR closed unmerged** ends the ticket as "Done · not merged", as one PR closed unmerged does today.

## Why

A product half-shipped by a closed PR must not slip by as Done. Finishing as "Done · partly merged" on its own was
turned down for that reason. Asking once costs one click and catches the case.
