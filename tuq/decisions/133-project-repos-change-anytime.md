# 133 · A project's repos can be added or removed anytime; removal waits for open tickets

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 121, 123, 132

## Summary

The user can add repos to a project, or remove them, at any time in Project settings. Removing a repo that an open
ticket has changed is refused, naming those tickets, until they are finished.

## Decision

- **Project settings list the project's repos,** with which one is the home, if any. The user can add a repo, remove
  one, or mark one as the home at any time.
- **An added repo** is in the view of every ticket that starts after it was added.
- **A ticket that has already started keeps the repos it started with.** Otaq doesn't add the new repo to it, doesn't
  tell its agent, and offers nothing for it. If the new repo needs changes because of that ticket, the user asks Noyan
  separately, which files a new ticket.
- **Removing a repo** that an open ticket (not yet Done) has changed is refused. The refusal names those tickets
  ("backend has changes in SHOP-40 and SHOP-42"). Once they are finished, the repo can be removed.
- **Removing a repo no open ticket changed** is allowed at once. Nothing in the repo's own folder is touched.
- **A project keeps at least one repo.**

## Why

Projects grow: a second repo appears, or one is retired. Two alternatives were turned down:
- repos fixed once the project is added, which would mean making a new project, and losing its board, to add a repo;
- dropping an open ticket's changes when its repo is removed, which could lose half a ticket's work.

Refusing until those tickets finish loses nothing.

Giving a running ticket a repo added after it started was considered and turned down. Otaq takes no part in it: the
running ticket stays as it began. Anything the new repo needs is a new request to Noyan, which keeps the rule simple
and keeps Otaq from guessing what the added repo means for work already under way.
