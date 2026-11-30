# 138 · A repo can be in several projects

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 121, 133, 137

## Summary

The same repo can belong to more than one project: for example frontend in the multi-repo project SHOP and in its
own one-repo project FE, each with its own board. Each project stays independent, and Project settings says where
else the repo is.

## Decision

- **Adding a repo that is already in a project is allowed.** Today's refusal ("frontend is already added as FE")
  goes.
- **Each project is independent:**
  - its own settings for the repo (137);
  - its own tickets;
  - its own warm builds;
  - removing the repo from one project (133) checks only that project's open tickets.
- **Project settings says where else the repo is** ("frontend is also in SHOP"). It is a note: nothing is linked or
  shared between the projects.
- **Two projects' tickets on one repo behave like two tickets on one repo:** their own branches and worktrees, local
  merge's Retry when the target moved meanwhile, and conflicts caught at merge.

## Why

Teams split work that way: a frontend team wants a board for frontend-only work, while the product board holds the
work that crosses repos. 121's "repos that change together belong in one project" doesn't forbid a repo also
having a project of its own.

## Notes for the build

Checked in the code on 2026-11-27:
- **Branches are safe.** They are `otaq/<ticket key>` (`naming::branch`), keys carry the project key, project keys
  are unique (`KeyTaken`), and an existing name gets `-2` (`start/worktree.rs`).
- **Worktrees and resource folders are safe.** They are `wt/<repo folder name>/<KEY>` and `res/<repo folder
  name>/<KEY>`, so keys keep them apart. Database names are `otaq_<project>_<ticket>`.
- **Must change: branch cleanup.** It checks a repo's `otaq/` branches only against its own project's tickets
  (`recovery/cleanup.rs`), so it would list the other project's live branches as "no ticket names" and offer to
  delete them. It must count the tickets of every project that has the repo.
- **Must change: warm builds.** These are keyed by the repo folder's name only (`warm/<repo-name>`,
  `warm::store::repo_name`), so two projects on one repo would share one build stock made with different setup
  commands. They must be keyed per project and repo. The same key already clashes today for two different repos
  whose folders share a name.
- **Multi-repo tickets:** `wt/<repo folder name>/<KEY>` clashes when one project has two repos with the same folder
  name. The ticket folder layout (topic 8) replaces it.
