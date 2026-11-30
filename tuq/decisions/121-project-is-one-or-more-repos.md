# 121 · A project is one or more git repos, one of them optionally a home

- **Date:** 2026-11-27
- **Status:** Partly superseded by 135, 139, 140, 144
- **Related:** 047, 135, 139, 140

## Summary

A project is no longer one repository. It is one or more git repositories, picked when the project is added and
placed anywhere on disk, and one of them may be a "home" holding the shared docs. One board covers them all, a
ticket's agent sees every repo, and every git feature works per repo.

## Decision

- **A project is one or more git repositories,** chosen by the user when the project is added. They can sit
  anywhere on disk. A project with one repository is today's project, unchanged.
- **One of them may be a home:** a repository whose own files are the shared ones (`AGENTS.md`/`CLAUDE.md`, the
  index of the repos, product docs, decision logs, notes). When the user picks a home, the repos inside its folder
  are found and offered as the project's repos.
- **Without a home**, the project is simply its repos (for example a frontend and a backend kept in separate
  folders).
- **One board per project,** whatever number of repos it has. The repos get no board of their own.
- **A ticket's agent starts above all the project's repos.** With a home, the folder looks like the home, with the
  repos where they sit in it. Without one, the repos sit side by side. Either way the agent is told which repos the
  project has and sees all of them, as it would when the user starts an agent in their own home folder.
- **The starting folder's agent config loads as the tool loads it.** Instructions, skills, hooks, MCP servers and
  settings load from the home's copy (or, without a home, only the user's own config and the project's Notes apply).
  - **Each repo's own instructions are read when the agent works in it.** Otaq's prompt names every repo's
    instruction file ("backend: read backend/AGENTS.md before changing it"), so every tool reads it.
  - **Each repo's own skills, hooks and MCP servers apply too,** brought in by Otaq: skills in 135, hooks in 139,
    MCP servers in 140. Config shared by every repo belongs in the home (134).
- **Every git feature works per repo:** each repo the ticket changes (the home too) gets the ticket's own copy,
  branch, Changes, base branch, merge or PR, as a one-repo project does today.
- **A home's own files change like code.** A ticket can update the shared docs, decisions and logs as part of its
  work, reviewed and delivered through the home repository, never written straight into the user's folder.
- **Every repo is a git repository.** A folder that isn't one can't be part of a project.
- **Products that never change together stay separate projects.** Repos that do change together belong in one
  project, so separate projects aren't linked to each other.

## Why

People split one product across several repos, and keep them in one of two ways:
- with a home folder that an agent starts in, so it sees the big picture and the API contract doesn't drift;
- as separate folders with nothing above them.

Both groups need one board and agents that see every repo, so one concept serves them both: a project is a set of
repos, one of which may be a home.

Alternatives turned down:
- **Requiring a home:** users without one would have to build it first.
- **A home project plus linking separate projects** (the linked-projects brief's LP-2): two mechanisms for one need,
  with waits across boards and a Home above projects to follow work.
- **A home that isn't in git:** read-only shared files would stop tickets updating the docs, and copying files to each
  ticket and back would make two tickets changing one doc conflict with no git to merge them.

Where agents start follows what the tools do (`ideas/home-folders/nested-config-probe.md`):
- **Started above the repos,** Claude Code, Copilot and OpenCode load a repo's instructions when they work in it.
  Codex never does, so Otaq's prompt names each repo's instruction file: the home repo pattern's router line.
- **No tool applies a subfolder's skills, hooks or MCP servers.** They apply only when an agent starts in that repo.
- **Starting in one repo with the others added** (`--add-dir`) was turned down. Added folders bring no instructions
  by default, and the start repo's hooks and MCP servers would apply to every repo's files.
- **Merging every repo's config into the session** was turned down too (superseded by 135, 139, 140, which bring each
  repo's skills, hooks and MCP servers in without copying, each run in its own repo's folder): hooks use paths relative to their repo, repos'
  rules can clash, and Otaq loads users' config in place rather than copying it.

## Changelog

- 2026-11-27: refined: only the starting folder's agent config applies; Otaq's prompt names each repo's instruction
  file; repos' own skills, hooks and MCP servers don't apply, and Project settings says so (per-tool probe).
- 2026-11-28: partly superseded by 135, 139, 140: each repo's own skills, hooks and MCP servers do apply in a session
  started above the repos; the starting folder's config still loads as the tool loads it.
