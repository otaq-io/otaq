# 137 · A project's run and workspace settings belong to the repo they run in

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 121, 133

## Summary

With several repos, each setting that runs in a repo's folder or names its files belongs to that repo. Only what
applies to every agent or to the board stays project-wide.

## Decision

- **Per repo,** run in that repo's folder or relative to it:
  - setup command;
  - env files;
  - apps (run command, Open URL);
  - merge check;
  - warm builds.
- **Project-wide:**
  - Notes for every agent: the project's guidance above the repos. Each repo's own guidance stays in its
    CLAUDE.md/AGENTS.md (121).
  - Env vars: set in everything Otaq starts, as today. A repo's own values go in its env files.
  - Let finished tickets answer.
  - Board view.
  - **Ticket resources:** one per ticket, shared by every repo, as today. With several repos the user picks the repo
    its commands run in ("Runs in: backend", first repo by default): Create, Remove and Template refresh run there,
    and its schema paths are that repo's. `OTAQ_DB_NAME`, `OTAQ_DB_TEMPLATE` and `OTAQ_RESOURCE_DIR` are set in everything Otaq
    starts, in every repo. A one-repo project sees no change.
- **A second repo arriving rewrites nothing:**
  - the project's existing settings become the first repo's, unchanged, and run in the same folder;
  - the new repo starts with empty settings, as a new project does;
  - the setup guide (134) names what is empty ("frontend has no setup command yet");
  - the user, or an agent as with run commands today ("Set by Dev on SHOP-27"), fills it in.
- **Every repo is set up when a ticket starts,** changed or not: its setup command, env files and warm build. The
  ticket's folder is complete, so the agent and the checker can run any repo (129). Setting a repo up only when it
  is first used was turned down for now: harder to explain, and Otaq would have to notice first use in every tool.
- **Apps across repos:**
  - each repo has its own apps, run in its folder;
  - app names are unique across the project, so `OTAQ_PORT_<NAME>` still reaches another repo's app (frontend
    reads `OTAQ_PORT_API`);
  - two default apps with the same name (`app`) are named after their repos (`backend`, `frontend`), and the user
    can rename them;
  - saving a duplicate name is refused ("frontend already has an app called web");
  - the Run tab lists the apps grouped by repo.
- **The merge check is per repo, but sees every repo's latest:**
  - a changed repo's merge check runs when any repo of the project brought in new commits since the ticket started,
    not only its own;
  - it runs in a scratch folder where changed repos are at their merged result and unchanged repos at their target's
    latest, so frontend's check runs against the backend another ticket has just landed;
  - there is no project-wide merge check setting.
- **Back to one repo:** the remaining repo keeps its settings, and a removed repo's settings go with it (133).

## Why

One rule says where a setting lives: the folder it runs in or the files it names. Env vars stay project-wide
because one agent works across every repo; a per-repo var would apply only to that repo's commands, and its env
files already hold its own values.

The merge check's wider trigger closes cross-repo contract drift. A ticket that changed only frontend would otherwise
land calling a backend field that another ticket changed while it worked: frontend's merge brings no new commits,
and its check would test against the ticket's old copy of backend. A separate project-wide merge check was turned
down as one more setting that overlaps the per-repo ones.

Ticket resources stay one per ticket because a product's repos share one database. Per-repo resources would give a
ticket several, all wanting the same `OTAQ_DB_NAME`.
