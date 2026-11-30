# 134 · Otaq guides the setup of a project with several repos, and can make its home

- **Date:** 2026-11-27
- **Status:** Partly superseded by 144
- **Related:** 121, 132, 133

## Summary

When a project has more than one repo, Otaq guides the user through setting it up and offers to make the project's
home from the folder its repos already share. The user can instead pick a home they already have, or keep the repos as they are with no home.

## Decision

- **The guide appears when a project has more than one repo:** when it is added with several, or when a second repo
  is added later (133). A one-repo project sees nothing new.
- **Add project takes the repos' shared folder:** picking a folder that isn't a git repo but holds git repos
  (`~/code/shop` with `backend/` and `frontend/`) lists those repos as the project's and opens the guide, with Otaq
  makes the home offered. Only a folder with no git repo in it or inside it is refused as not a git repository.
- **The guide asks where the product's shared docs live,** and doesn't recommend an answer. The three answers are
  equal:
  - **Otaq makes the home,** offered only when the project's repos already share a folder of their own
    (`~/code/shop/backend`, `~/code/shop/frontend`): that folder becomes the home. Otaq writes the index of the
    project's repos ("backend: read its AGENTS.md before changing it") and keeps it in step with the project's repos.
  - **Use my own home:** the user picks a repo they already keep as one, as in 121.
  - **No home: my docs live elsewhere** (Confluence, Notion, a wiki…), or there are none. The repos stay as they
    are, the traditional way (121's "without a home"). This is a normal choice, not a skipped step.
- **The home Otaq makes is the repos' own folder,** turned into a git repo that tracks only the index and docs and
  ignores everything else (the market's "thin parent"). Its index (`backend/`) works in the user's own sessions too,
  because the repos already sit where the index says. It is an ordinary git repo the user can open, edit, push and
  share; once made, it is the project's home like one the user brought.
  - It fits only a folder that holds just this product: Claude Code reads every parent folder's CLAUDE.md, so
    unrelated repos inside it would get the home's too. The guide says so before making it.
  - **Repos kept in separate folders** (`~/code/backend`, `~/work/frontend`) aren't offered a home Otaq makes: the
    user brings their own home or has none. A new home repo with a link per repo (symlinks, or folder junctions on
    Windows) was turned down: links made per machine and repaired when a repo moves cost more than they give.
  - A home hidden in Otaq's data folder was turned down too: the team's shared docs would be locked inside Otaq.
- **What Otaq writes in the home it makes is only what makes it a home:**
  - **the index of the repos,** in `AGENTS.md` (`CLAUDE.md` holds `@AGENTS.md`, so every tool reads one file), as a
    marked block with one line per repo: "`backend/` · The shop's API. Read backend/AGENTS.md before changing it".
    Otaq rewrites that block when a repo is added, removed or renamed (133);
  - **the `.gitignore`** that keeps the repos out of the home's git.
- **Everything else in the home is up to the skills,** and Otaq sets no limit or layout on it. Docs, specs, decisions
  and plans go where the skills that write them say (tuq's `tuq/decisions/`, for example), and skills may add to
  `AGENTS.md` outside Otaq's block. Otaq doesn't create empty folders, templates or sample docs.
- **The home Otaq makes starts local and is merged locally until it has a remote:**
  - the guide doesn't ask about sharing;
  - while the home has no remote, a ticket's changes to it are merged locally, even in a PR flow, and Review says so
    ("shop has no remote: merged locally");
  - once the user adds a remote in Project settings, the flow's delivery applies to it like any repo (127).
- **Agent config for the whole project lives in the home,** with no second place for it in Otaq:
  - shared with the team: the home's own config (an MCP server for docs kept elsewhere, a hook for every repo);
  - just for the user: their tool's own user-level config;
  - instructions: the project's Notes, as today.
  - In a project without a home, Project settings says so: "MCP servers and hooks for every agent go in a home:
    Make one". Project-level MCP servers, hooks and skills kept in Otaq were turned down: they would live only on
    one machine, outside git, and duplicate what a home is for.
- **The choice can change later** in Project settings: a project without a home can get one, made by Otaq or brought.
- **Otaq still never guesses** that separate projects are one product (132).

## Why

Expecting users to bring a home made the folder layout their problem: where the home sits, where the repos sit,
and whether the paths in its index fit a ticket's folder. A home Otaq makes always has a layout and an index that
match. It also gives the shared docs (tuq's decisions and plans, for example) a repo to be delivered through. Users
with their own home or with no home keep working as they do.

132 turned down an "Add a home" offer as one more thing to explain, and automatic homes as a repo the user didn't
ask for. A guided choice when the second repo arrives is the moment the question matters, and nothing is made
unless the user picks it.

## Changelog

- 2026-11-27: refined: the guide asks where the shared docs live and recommends no answer; "No home" covers docs kept
  elsewhere and is a normal choice.
- 2026-11-28: refined: Otaq makes a home only from a folder the repos already share; the new home repo with a link per
  repo, and the default folder next to the first repo, are gone. Separate repos bring their own home or have none.
- 2026-11-30: refined (0.4 regression issue 2): Add project takes a non-git folder holding git repos, lists them and
  opens the guide; "Not a git repository" only for a folder with no git repo in or inside it.
