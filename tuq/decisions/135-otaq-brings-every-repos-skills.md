# 135 · Otaq brings every repo's skills into the session, listed by repo

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 121, 134

## Summary

A session started above a project's repos still gets each repo's own skills. Otaq's prompt lists every repo's
skills by repo, name, description and file path, and the agent reads a skill's file where it is when the work calls
for it. Nothing is copied or renamed, and two repos' skills with the same name stay apart.

## Decision

- **Otaq lists each repo's skills in the session's prompt:** the repo, the skill's name, its description and where
  its file is ("backend · run-tests: runs the API's tests. Read backend/.claude/skills/run-tests/SKILL.md and follow
  it when relevant").
- **The agent reads the skill where it is,** in the ticket's copy of that repo. Otaq copies, imports and renames
  nothing (the 2026-11-05 agreement holds).
- **Every tool works the same way,** Claude Code, Codex, Copilot and OpenCode alike.
- **Same-named skills in two repos stay apart:** each line names its repo and points at its own file.
- **A flow stage can name a repo's skill as `<repo>:<skill>`** (`backend:run-tests`). Otaq gives that stage the
  skill's file to follow.
  Edit flow's Pick a skill… lists each repo's skills in a group per repo, after the user's own skills and before
  Otaq's, with their descriptions; picking one writes `backend:run-tests`, and same-named skills of two repos are two
  entries. A one-repo project's picker is unchanged.
- **The skills of the folder the agent starts in** (the home, 121) load as the tool loads them today.
- **A skill typed by hand** in a ticket's session (`/run-tests`) is the tool's own business: it finds only the
  skills the tool loads itself.

## Why

Started above the repos, no tool loads a subfolder repo's skills (`ideas/home-folders/nested-config-probe.md`), and
every multi-repo tool on the market has this hole. Run in all four tools, a prompt line naming the skill's file made
each agent read the right repo's skill and follow it (`ideas/home-folders/repo-config-orchestration-probe.md`).

Two alternatives were turned down:
- **Each tool's own skill loading pointed at the repos.** Codex can load skills only by copying them. Claude Code and
  Copilot drop one of two same-named skills unless Otaq makes a link per repo, and OpenCode needs a plugin. That
  would mean four mechanisms with different gaps. It can still be added later where a tool supports it cleanly.
- **Copying skills into the ticket folder:** it goes against the 2026-11-05 agreement.

## Changelog

- 2026-11-30: refined (0.4 regression issue 6): Pick a skill… lists each repo's skills, grouped by repo.
