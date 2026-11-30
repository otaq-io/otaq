# 140 · Otaq adds each repo's MCP servers to a session started above the repos

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 121, 135, 139

## Summary

A session started above a project's repos gets each repo's own MCP servers, started in that repo's folder and named
after it (`backend-db`, `frontend-db`). They are on by default; Project settings lists them, and a switch turns one
off.

## Decision

- **Otaq adds every repo's MCP servers at launch,** each started in its own repo's folder, as if the agent had
  started there.
- **Names carry the repo:** `backend-db` and `frontend-db`, so two repos' servers with the same name both stay.
- **A repo's servers apply for the tool they are written for** (backend's `.mcp.json` for Claude Code and Copilot,
  its `.codex/config.toml` for Codex, its `opencode.json` for OpenCode).
- **On by default.** Project settings lists each repo's servers ("backend · db, from backend/.mcp.json"), and a
  switch turns one off for the project's tickets.
- **The servers of the folder the agent starts in** (the home, 121) load as the tool loads them today.

## Why

Started above the repos, no tool starts a subfolder repo's MCP servers (`ideas/home-folders/nested-config-probe.md`):
frontend's Playwright server, for example, would be missing from an accessibility check. In all four tools, servers
added at launch started in their repo and answered (`ideas/home-folders/repo-config-orchestration-probe.md`).

Claude Code asks before starting a repo's servers, because a cloned repo could run any command that way. Servers
added at launch skip that question. Adding a repo to a project already trusts it: Otaq runs its setup command and
its hooks (139). Servers off until the user turns them on were turned down: one more step, and a server added to a
repo later would stay off until someone noticed.

## Notes for the build

- Claude Code ignores a server's `cwd` key; a wrapper that starts the server in its repo worked.
- Codex in `exec` refused MCP tool calls until `default_tools_approval_mode='approve'`.
