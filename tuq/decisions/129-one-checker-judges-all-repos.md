# 129 · One checker judges all the ticket's repos together

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 116, 122, 123

## Summary

A check stage on a ticket that changed several repos is still one agent. It sees every changed repo at once, runs
each repo's own tests, and judges whether they work together, for example the frontend against the new API.

## Decision

- **One checker per check stage,** as agreed on 2026-11-06, whatever number of repos the ticket changed. There is no
  check per repo.
- **The checker starts above all the project's repos,** like the ticket's agent (121), and judges the changes in
  every repo the ticket changed.
- **It runs each changed repo's own tests,** and checks that the repos work together where one calls another.
- **What it judges is still only what changed since the user's last approval** (116), in every repo.
- **Checkers get no Otaq helpers.** On a big ticket, the checker skill may tell the checker to use its tool's own
  subagents, for example one per repo, and then judge the results together. To Otaq that is still one agent.

## Why

The breaks users report most across repos are contract breaks: each repo's tests pass while the frontend calls an API
that changed. Only a check that sees both sides catches them. A check per repo was turned down because it misses
exactly that. Otaq helpers for checkers were turned down too: a helper builds code that is merged back into the
ticket, while a checker gives a verdict, and the tool's own subagents already cover splitting a big review.
