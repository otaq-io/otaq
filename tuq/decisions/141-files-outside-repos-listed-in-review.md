# 141 · Without a home, documents go in a repo, and Review lists anything left outside one

- **Date:** 2026-11-28
- **Status:** Accepted
- **Related:** 121, 134

## Summary

In a project without a home, the folder a ticket's agent starts in belongs to no repo, so nothing written there is
kept. The agent is told so and puts documents inside a repo it picks. Anything still left outside every repo is
listed in Review, so it never disappears unnoticed.

## Decision

- **The agent is told the starting folder isn't kept:** Otaq's prompt says "anything that should be delivered goes
  inside a repo".
- **The agent, following its skill, picks the repo,** for example tuq's spec in `backend/tuq/decisions/`. The
  document is then in that repo's Changes and is delivered with the ticket.
- **Review lists files left outside every repo** under "Not delivered: outside any repo". The user can send the
  ticket back with a comment to move them. The list is hidden when it is empty.
- **Writing there isn't refused:** an agent's own scratch notes may sit there.
- **With a home,** documents written in the starting folder are the home's changes, as in 121.

## Why

It respects both "No home" (134) and "skills decide where their documents go". Two alternatives were turned down:
- **refusing writes outside the repos:** it would also refuse the agent's own scratch files;
- **asking the user to make a home before a stage that writes documents:** it pushes a home on a user who chose
  not to have one.

tuq's skills need a small update: in a project without a home, they write `tuq/` into a repo.
