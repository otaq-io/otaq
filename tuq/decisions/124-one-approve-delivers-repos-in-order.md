# 124 · One Approve delivers each changed repo in order

- **Date:** 2026-11-27
- **Status:** Partly superseded by 136
- **Related:** 122, 123

## Summary

A ticket that changed several repos is approved once. Each changed repo is then delivered (merged or its PR opened)
one after the other, in order, for example the backend before the frontend that calls it. The ticket is Done once
every repo has landed.

## Decision

- **One Approve per ticket,** whatever number of repos it changed. Review has no Approve per repo.
- **The repos are delivered in order,** one after the other: a repo is delivered once the one before it has landed.
  The home's changes are delivered like any other repo's.
- **The ticket is Done only when every changed repo has landed.** Until then its per-repo view (122) shows which
  repos have landed and which are still to come.
- A ticket that changed one repo ends as it does today.

## Why

A frontend that lands before the API it calls breaks the product. No multi-repo tool enforces merge order today: users
are told to merge "backend first" by hand. One Approve keeps a single decision for the user, and the order is kept for
them. Two alternatives were turned down:
- an Approve per repo: more clicks, and the frontend could still ship first;
- delivering every repo at once: no order at all.
