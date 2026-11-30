# 128 · A ticket's PRs open together, each linking the others and saying the order

- **Date:** 2026-11-27
- **Status:** Partly superseded by 136
- **Related:** 124, 125, 126, 127, 131

## Summary

With PR delivery, every repo the ticket changed gets its own PR, all opened at once. Each PR links the others and
says the order to merge in ("merge after backend #12"). The ticket is Done once every PR has merged.

## Decision

- **One PR per changed repo,** opened together on Approve, once every repo has passed its test merge and merge check
  (126).
- **Each PR links the ticket's other PRs** and says where it comes in the order (125), for example "merge after
  backend #12".
- **The order is advice, not enforced:** teammates merge on the PR host, and Otaq doesn't block a PR merged out of
  order.
- **The ticket stays in Review while any PR is open,** and its per-repo view shows each PR's state. It is Done when
  every PR has merged. Some PRs merged and others closed unmerged: see 131.
- **Send back with PR comments** works as today, with the comments of whichever PRs have them.

## Why

Reviewers need to see the whole change across repos at once, and every multi-repo tool links its PRs by text. Saying
the order in each PR gives reviewers the "backend first" rule without slowing them down. Two alternatives were turned
down:
- opening the next PR only after the previous one merges: the order would be enforced, but reviewers would never see
  the whole change together;
- PRs with no order at all.
