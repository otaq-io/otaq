# What each agent tool loads from repos below or beside its start folder (2026-11-27)

Layout: `top/` (git repo, AGENTS.md "TOP-1111") holding git repos `api/` (AGENTS.md "API-4412", a skill
`api-marker`, a project hook, a project MCP server) and `web/` (AGENTS.md "WEB-9058").

Runs: **R4** start in `api` (control) · **R1** start in `top` · **R2** start in `top`, then read/write a file in `api`
· **R3** start in `web` with `api` as an added folder.

Codex, Copilot and OpenCode: Windows VM (VMPal "Windows"), scripts and raw results in
`%USERPROFILE%\nested-probe\` (`scripts\run.ps1 -Tool codex|copilot|opencode -Run 1..4`). Claude Code: macOS.

## Instructions (AGENTS.md / CLAUDE.md) of `api`

| Tool | R1 above | R2 above + touched api (lazy) | R3 beside, added folder |
| --- | --- | --- | --- |
| Claude Code 2.1.332 | ✘ | ✔ (documented; the maintainer's daily use — this probe's machine loaded no project CLAUDE.md at all) | ✘ unless `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1` (docs) |
| Codex 0.166.0 | ✘ | **✘** | ✘ (`--add-dir` only makes it writable) |
| Copilot CLI 1.0.112 | ✘ | ✔ "Discovered instruction: api/AGENTS.md" on `view api\notes.txt` | ✘ |
| OpenCode 2.2.5 | ✘ | ✔ synthetic "Loaded api\AGENTS.md" message | n.a. (no add-dir option) |

OpenCode also walks up past the git root to the user's home folder at start (R4 loaded TOP + API).

## Skills, hooks, MCP servers of `api`

| Tool | Skills: above / beside | Hooks: above / beside | MCP: above / beside |
| --- | --- | --- | --- |
| Claude Code | ✘ / ✔ | ✘ / ✘ | ✘ / ✘ |
| Codex | ✘ / ✘ | ✘ / ✘ (and repo hooks need trust: none ran without `--dangerously-bypass-hook-trust`) | ✘ / ✘ |
| Copilot | ✘ / ✔ | ✘ / ✔ (hook cwd = api; fires on every tool use) | ✘ / ✘ |
| OpenCode | ✘ / n.a. | ✘ (plugin) / n.a. | ✘ / n.a. |

All four load all of these when started inside `api` (R4). No tool loads a subfolder's skills, hooks or MCP servers
lazily.

## What it shows

- Started above the repos, three of four tools pick up a repo's instructions when they work in it. Codex never does:
  it has to be told to read `api/AGENTS.md` (the home repo pattern's router line does exactly that).
- An added folder (`--add-dir`) brings skills in Claude Code and Copilot, and hooks in Copilot, but instructions in
  none by default. It makes the start repo special: its hooks and MCP servers apply to every repo's files.
- A repo's own skills, hooks and MCP servers apply only when the agent starts in that repo. Shared agent config has to
  live in the start folder.
- Trust gates: Copilot skipped `.mcp.json` until the folder was trusted; Codex runs no repo hooks until trusted.
