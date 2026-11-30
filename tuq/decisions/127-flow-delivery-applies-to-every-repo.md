# 127 · The flow's delivery setting applies to every repo the ticket changed

- **Date:** 2026-11-27
- **Status:** Partly superseded by 134
- **Related:** 124, 126

## Summary

A ticket's repos are all delivered the way its flow says: all by local merge, all by PR, or the user's pick of one
for all at Approve. No repo has a delivery setting of its own.

## Decision

- **The flow's delivery setting** (UX-25: local merge, PR or either, on Approve or automatic) covers every repo the
  ticket changed, the home included.
- **"Either"** means one choice at Approve for the whole ticket, not one per repo.
- **No per-repo delivery** in Project settings or in the flow file.

## Why

UX-25 and the 2026-11-06 rule say the flow file alone defines a ticket's behaviour, delivery included. A per-repo
override was considered, because a home's docs might merge locally while the team's repos go by PR. Two places for it
were turned down:
- in Project settings, where it would break that rule;
- in the flow file, where it would make the flow name its project's repos.

One setting for all keeps the flow simple.
