# Making each repo's skills, hooks and MCP servers work in a session started above the repos (2026-11-27)

Follows `nested-config-probe.md`. That probe found that a session started in `home` applies none of a sub-repo's
skills, hooks or MCP servers. This probe tests what Otaq can add at launch so they do apply. Otaq never copies or
renames the user's files.

Layout: `home/` (git, AGENTS.md) holding git repos `backend/` and `frontend/`. Each repo has, in every tool's own
project format:
- a skill only it has (`backend-marker` / `frontend-marker`);
- a skill with the same name in both repos (`run-tests`, whose body says `BACKEND-TESTS` / `FRONTEND-TESTS`);
- a pre-tool-use hook, `node .probe/hook.js <repo>`. It logs `<repo> cwd file`, and its path is relative, so it only
  works when run from inside its repo;
- an MCP server named `db` in both repos, `node tools/db-server.js <repo>`. It logs its cwd, its `query` answers
  `<REPO>-DB cwd=…`, and its path is also relative.

The agent always starts in `home`. All four tools ran in the VMPal "Windows" VM on the cheapest models: Claude Code
2.1.332 (haiku), Codex 0.166.0 (gpt-5.6-luna, low), Copilot CLI 1.0.112 (auto), OpenCode 2.2.5
(gemini-3.5-flash-lite, then gemini-3-flash-preview after the quota ran out). Scripts are in
`%USERPROFILE%\repo-config-probe\scripts\`: `setup.ps1`, then `run-<tool>.ps1 -Case <case>`. Raw results are in
`results\<tool>-<case>\`.

Otaq-side pieces (all in Otaq's own folder `repo-config-probe\otaq\`):
- `dispatch.js <tool> <event> <home>`: the hook dispatcher. It reads the payload, finds the repo of each touched file,
  and runs that repo's own hooks for the event. It reads those hooks in place, from the repo's own file in that tool's
  format, and runs them with cwd = the repo and `CLAUDE_PROJECT_DIR` = the repo.
- `incwd.js <dir> <cmd…>`: starts a command in a given folder.
- `oc-probe/`, `oc-skills/`: OpenCode plugins.

## Results

✔ works · ✘ doesn't · partial = works with a caveat.

| Tool | S1 tool's own skill path | S2 prompt lists SKILL.md paths | H1 hook added at launch | H2 dispatcher, per repo | M1 servers added, cwd = repo |
| --- | --- | --- | --- | --- | --- |
| Claude Code | partial: see the Claude Code table | ✔ | ✔ `--settings <json>` | ✔ | partial: `cwd` key ignored; wrapper ✔ |
| Codex | ✘ | ✔ | partial: `-c hooks…` runs only with `--dangerously-bypass-hook-trust` | ✔ (with bypass) | ✔ `-c mcp_servers.<n>.cwd` |
| Copilot CLI | partial: see the Copilot table | ✔ | ✔ `--plugin-dir <otaq plugin>` | ✔ | ✔ `cwd` key |
| OpenCode | ✔ `skills` paths; ✔ named per repo via an Otaq plugin | ✔ | ✔ `plugins` in `OPENCODE_CONFIG_CONTENT` | ✔ command hooks; ✔ repo plugins scoped (cwd stays `home`) | ✔ `mcp.<n>.cwd` |

### Claude Code

| Case | Flags | Result |
| --- | --- | --- |
| S1 bare repo `.claude` | `--plugin-dir home\backend\.claude --plugin-dir home\frontend\.claude` | Loads without a manifest, but both plugins are named `.claude`. Init shows `.claude:backend-marker`, `.claude:run-tests` (backend's) and `.claude:frontend-marker`. **frontend's run-tests is dropped silently.** |
| S1 skills folder | `--plugin-dir …\.claude\skills` | ✘ nothing loads |
| S1 Otaq manifest pointing out | `plugin.json` `"skills": ["../../home/backend/.claude/skills/"]` or an absolute path | ✘ "load error". `claude plugin validate`: *must start with "./"*, *Path contains ".." which could be a path traversal attempt*. |
| S1 link named per repo | `otaq\links\backend` → junction to `home\backend\.claude`; `--plugin-dir otaq\links\backend …` | ✔ `backend:run-tests` and `frontend:run-tests`; invoking them gives BACKEND-TESTS and FRONTEND-TESTS |
| S1 add-dir | `--add-dir home\backend --add-dir home\frontend` (prompt before `--add-dir`) | ✔ `run-tests` (backend's, the first) plus `frontend:run-tests`. The later clash is renamed with its folder name. |
| Repo hooks via add-dir or bare plugin dir | same flags, Write two files | ✘ no repo hook fired (`.claude/settings.json` isn't read) |
| H2 | `--settings otaq\claude-dispatch.json`, one `PreToolUse` `matcher:"*"` → `node dispatch.js claude PreToolUse <home>` | ✔ Write `backend/a.txt` → backend's hook ran (cwd `home\backend`). Write and Edit `frontend/b.txt` → frontend's. Read is filtered out by the repo matcher. |
| M1 cwd key | `--mcp-config` with `"cwd": "<repo>"` | ✘ `backend-db:failed`, `frontend-db:failed`; the servers didn't start (no log line) |
| M1 wrapper | `"command":"node","args":["<otaq>\\incwd.js","<repo>","node","tools/db-server.js","backend"]` | ✔ connected; `mcp__backend-db__query` → `BACKEND-DB cwd=…\home\backend`, frontend the same |
| S2 | prompt only (below) | ✔ Read `backend\.agents\skills\run-tests\SKILL.md`, wrote `backend\tests-ran.txt` = BACKEND-TESTS |
| All together | junction plugins + `--settings` dispatcher + wrapped `--mcp-config` | ✔ all five steps; `backend:run-tests` chosen; hooks per repo; both MCP servers answered from their repos |

### Codex

| Case | Flags | Result |
| --- | --- | --- |
| S1 `skills.config` | `-c skills.config=[{path='<repo>\.agents\skills\run-tests\SKILL.md',enabled=true},…]` (files or folders) | ✘ no repo skill in the session's skill list (rollout). This key only switches existing skills on or off. |
| S1 add-dir | `--add-dir <repo>` | ✘ |
| S1 local plugin | local marketplace in Otaq's folder; `codex plugin add` | ✘ in place. `"skills": "<abs repo path>"` in the manifest is ignored. A `skills/` junction isn't followed: Codex's cache copy (`plugins\cache\…\0.0.1\`) has no skills. A control plugin with a real `skills/` folder showed `control:control-marker`, so plugins only work by copying, which Otaq doesn't do. |
| H2 | `-c "hooks.PreToolUse=[{hooks=[{type='command',command='node <otaq>/dispatch.js codex PreToolUse <home>',timeout=30}]}]" --dangerously-bypass-hook-trust` | ✔ An apply_patch that adds `backend/a.txt` and `frontend/b.txt` ran both repos' hooks, each in its repo. Update `frontend/b.txt` ran frontend's only. |
| H2 without bypass | same `-c`, no bypass flag | ✘ no hook ran: hooks added with `-c` need trust like repo hooks do |
| M1 | `-c mcp_servers.backend-db.command='node' -c "mcp_servers.backend-db.args=['tools/db-server.js','backend']" -c "mcp_servers.backend-db.cwd='<repo>'"` | ✔ both started in their repos. In `exec`, calls failed with *MCP tool call requires approval, but approval policy is never* until `-c mcp_servers.<n>.default_tools_approval_mode='approve'` was added (values `auto`, `prompt`, `writes`, `approve`). Then `BACKEND-DB cwd=…\backend` and the same for frontend. The wrapper works too. |
| S2 | prompt only | ✔ `Get-Content -Raw .agents/skills/run-tests/SKILL.md` (workdir backend), then wrote `backend\tests-ran.txt` = BACKEND-TESTS. Without being asked, it said it was using "the backend repo's run-tests skill". |
| All together | S2 prompt + `-c` dispatcher + `-c` MCP with cwd | ✔ all steps; read backend's SKILL.md and followed it; hooks per repo; MCP from each repo |

PowerShell 5.1 note for scripts: put single-quoted TOML values in `-c`, and parenthesise `"…" + …` inside `@(…)`.

### Copilot CLI

| Case | Flags | Result |
| --- | --- | --- |
| S1 add-dir | `--add-dir <backend> --add-dir <frontend>` | ✔ for unique names. The clash is lost: *Skipped duplicate skill name 'run-tests' from 'frontend\.github\skills\…'*. It also loads the added repos' hooks: **both** repos' `preToolUse` ran (cwd = each repo) on one `skill` call. |
| S1 bare folder | `--plugin-dir <repo>\.github` or `\.agents` | ✘ *[plugin-dir] no plugin.json or SKILL.md found* |
| S1 one skill folder each | `--plugin-dir <repo>\.github\skills\run-tests` … | ✔ for unique names. The clash is lost: *skipping …frontend…\run-tests: plugin name "run-tests" already loaded* |
| S1 Otaq manifest pointing out | `plugin.json` `"skills"` = an absolute path (array or string) or `../..` | ✘ the plugin loads with no skills |
| S1 Otaq manifest + skills junction | `otaq\cp-j-backend\plugin.json` (`name: backend`) + `skills` → junction to `<repo>\.github\skills` | ✔ `backend:run-tests` and `frontend:run-tests` (BACKEND-TESTS / FRONTEND-TESTS). Unique names stay unqualified (`backend-marker`). |
| H2 | `--plugin-dir otaq\copilot-dispatch` (`plugin.json` + `hooks.json` `{version:1,hooks:{preToolUse:[{type:command,powershell:"node dispatch.js copilot preToolUse <home>",bash:…}]}}`) | ✔ An apply_patch adding both files ran both repos' hooks, one patch on frontend ran frontend's only, and `view backend\a.txt` ran backend's. |
| M1 cwd key | `--additional-mcp-config @otaq\copilot-mcp-cwd.json` (`type: local`, `cwd: <repo>`) | ✔ `backend-db-query` → `BACKEND-DB cwd=…\backend`, frontend the same. The wrapper works too. |
| S2 | prompt only | ✔ `view …\backend\.agents\skills\run-tests\SKILL.md`, then apply_patch `backend\tests-ran.txt` |
| All together | junction plugins + dispatcher plugin + MCP with cwd | ✔ all steps (`skill backend:run-tests`) |

### OpenCode (all through `OPENCODE_CONFIG_CONTENT`)

| Case | Config | Result |
| --- | --- | --- |
| S1 | `"skills": ["<backend>\\.agents\\skills", "<frontend>\\.agents\\skills"]` | ✔ both markers. Only **one** `run-tests`: frontend's, the later path. Backend's is dropped silently. |
| S1 named per repo | Otaq plugin `oc-skills`: `ctx.skill.transform(t => t.add({id, name: "<repo>:<name>", description, path: <SKILL.md in place>, content}))` | ✔ `backend:run-tests` and `frontend:run-tests`; the skill tool loaded each (BACKEND-TESTS / FRONTEND-TESTS). Leave the `skills` paths out, or the plain `run-tests` stays too. |
| H1 Otaq plugin | `"plugins": ["<otaq>\\oc-probe"]` (folder with `package.json`) | ✔. The 2.2 plugin context has a blocking `ctx.tool.hook("execute.before" / "execute.after", fn)`, and `shell.hook`, `permission.hook`, `session.hook` too. The payload is `{tool, input:{path,…}}`. |
| Repo plugins listed directly | `"plugins": ["<repo>\\.opencode\\plugins\\probe.js"]` or the folder | ✘ *configured plugin path must be a directory*. The folder (no `package.json`) loads nothing. |
| H2 command hooks | `oc-probe` `tool.hook("execute.before")` → the repo's `node .probe/hook.js` in the repo's folder | ✔ write `backend/a.txt` → backend (cwd backend); write and edit `frontend/b.txt` → frontend |
| H2 repo plugins in place | `oc-probe` imports `<repo>/.opencode/plugins/*.js` and calls `setup` with a `ctx` whose `tool.hook` only passes calls on that repo's files | ✔ each repo's plugin saw only its own files. Its `process.cwd()` is `home` (one process), not the repo. |
| M1 | `"mcp": {"backend-db": {"type":"local","command":["node","tools/db-server.js","backend"],"cwd":"<repo>"}}` | ✔ both started and answered from their repos. The wrapper works too. |
| S2 | prompt only (gemini-3-flash-preview) | ✔ `read backend/.agents/skills/run-tests/SKILL.md`, then `write backend/tests-ran.txt` |
| All together | skills + scoped repo plugins + MCP with cwd | partial: MCP and hooks per repo ✔, then the model quota ran out |

### What the hook payloads give (H2)

| Tool | File edits | Shell commands |
| --- | --- | --- |
| Claude Code | `tool_input.file_path`, absolute (Write, Edit, Read) | `tool_input.command` only; `cwd` = session folder |
| Codex | `apply_patch`: `tool_input.command` = the patch; `*** Add/Update File: <path>` lines; one patch can touch several repos | `tool_input.command`; payload `cwd` = the command's workdir (it was `home\backend` when the agent ran there) |
| Copilot CLI | `apply_patch`: `toolArgs` = the patch (relative paths); `view`: `toolArgs.path` | `toolArgs.command`; `cwd` = session folder |
| OpenCode | `input.path` (write, edit) | `input.command` only |

A shell command has no file path in any tool. The dispatcher could only guess the repo from names in the command
(`backend\c.txt`). Codex's `cwd` is the only real clue.

## Same-name collisions

| Mechanism | Two `run-tests` |
| --- | --- |
| Claude `--add-dir` | both: `run-tests` (first) and `frontend:run-tests` |
| Claude `--plugin-dir <repo>\.claude` | one, backend's. Both plugins are named `.claude`. |
| Claude / Copilot plugin named per repo (junction) | both, `backend:run-tests` and `frontend:run-tests` |
| Copilot `--add-dir`, per-skill `--plugin-dir` | one, backend's (the first); logged as skipped |
| OpenCode `skills` paths | one, frontend's (the last); silent |
| OpenCode `skill.transform` add | both, named per repo |
| S2 prompt (all four) | no clash: the prompt names each by repo and path, and every agent read the backend file |
| MCP | named `backend-db` / `frontend-db` by Otaq, so no clash. Tools appear as `mcp__backend-db__query` (Claude), `mcp__backend_db__query` (Codex), `backend-db-query` (Copilot). |

## Not possible, and why

- **Codex skills in place**: no launch option, config key or plugin path brings a skill from a folder Otaq
  names. A plugin gets its skills only from files copied into Codex's cache, and junctions aren't followed. Only S2
  works.
- **Claude Code and Copilot plugin manifests can't point outside the plugin folder.** Naming per repo needs a
  folder named for the repo that is, or holds, a link to the repo's skills. It's a link, not a copy, but it is a
  file Otaq makes, and on Windows it's a junction.
- **Claude Code MCP `cwd`**: not honoured. Otaq has to start the server through a cwd wrapper (e.g. `otaq` itself).
- **Codex hooks added at launch** need hook trust, just like repo hooks. Without `--dangerously-bypass-hook-trust`
  none ran. Otaq already records trust for its own plugin's hooks (`codex/setup.rs`), so a dispatcher in that
  plugin would be trusted the same way (not run here).
- **OpenCode repo plugins** can't be listed by file path. An Otaq plugin has to import them. They then run in
  OpenCode's process, so cwd stays `home`.
- **Shell commands** give no file path: per-repo hooks for shell commands are a guess.

## Best combination per tool

- **Claude Code**: skills via `--add-dir <repo>` (simplest, both kept; the later clash gets `<folder>:`) or a junction
  named per repo with `--plugin-dir` (all named per repo). Hooks: `--settings` with one dispatcher. MCP:
  `--mcp-config` with `<repo>-<name>`, each started through a cwd wrapper.
- **Codex**: skills via the S2 prompt. Hooks: a dispatcher hook in Otaq's own plugin (trusted at setup), or with `-c`
  plus trust. MCP: `-c mcp_servers.<repo>-<name>.*` with `cwd` (and an approval mode for `exec`).
- **Copilot CLI**: skills via an Otaq plugin folder per repo, `plugin.json` plus a junction `skills` → the repo's
  `.github/skills` (names kept), or `--add-dir` (clashes lost, and every added repo's hooks fire on every tool use).
  Hooks: dispatcher in Otaq's `--plugin-dir`. MCP: `--additional-mcp-config` with `cwd`.
- **OpenCode**: skills via an Otaq plugin `skill.transform` (in place, named per repo). Hooks: the same plugin's
  `tool.hook("execute.before")` runs repo command hooks in the repo, and imports repo plugins with scoped hooks.
  MCP: config content `mcp` with `cwd`.
- **All four**: the S2 prompt is the fallback that needs no tool support.

## What it shows

- MCP is the easy part. Every tool can be given each repo's servers at launch under repo names, started in the repo.
  Copilot, Codex and OpenCode take a `cwd`; Claude Code needs a wrapper.
- Hooks work in every tool through one Otaq dispatcher that reads each repo's own hook file in place. File edits route
  exactly. Shell commands don't, in any tool.
- Skills split the tools. OpenCode can do it in place with names per repo; Claude Code and Copilot only with a link
  named per repo; Codex not at all. Listing the skills in the prompt worked in all four and avoids clashes, but the
  agent has to choose to read the file.
- The tools' own ways (`--add-dir`, extra `skills` paths) drop one of two same-name skills, often silently. Any
  mechanism without per-repo names hides clashes.
- Side finding for Otaq: on Windows, a multi-line prompt passed through an npm `.cmd` shim (`opencode.cmd`) was cut at
  its first line. The agent saw "your prompt was cut off". Calling the `.exe` fixed it.
- Left in the VM: Copilot `trustedFolders` now has `repo-config-probe\home` (backup at
  `config.json.repo-config-probe-backup`); `codex-probe-home\config.toml` has project trust for the three folders.
  The probe marketplace and plugins were removed again.
