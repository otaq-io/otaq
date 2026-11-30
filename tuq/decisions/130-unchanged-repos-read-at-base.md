# 130 · Repos a ticket hasn't changed are read as committed on their base branch

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 121, 123

## Summary

Every repo of the project is in the ticket's view from the start. A repo the ticket hasn't changed shows as committed
on its base branch when the ticket started, never the user's folder as it is on disk.

## Decision

- **Every repo the project has is there for the ticket's agent, its helpers and its checker,** whether the ticket
  changes it or not.
- **A repo the ticket hasn't changed** is seen as committed on its base branch when the ticket started, the same
  starting point as a repo it changes.
- **The user's own checkouts are never what a ticket reads:** uncommitted or unpushed local work there isn't seen.
- **Once the ticket changes a repo,** that repo is the ticket's own copy, as for any changed repo (121).
- **Not decided:** a ticket that starts from another branch, such as a hotfix on `release/2.4`, and which base its
  unchanged repos are read at then. Logged as an idea in `ideas/hotfixes/README.md`.

## Why

A stable, committed starting point is what every changed repo already starts from. All repos at the same point means
the agent reasons about one consistent product, the same for every ticket. Reading the user's folder as it is on disk
was turned down: it changes under the agent while it works, and it may not match what lands.
