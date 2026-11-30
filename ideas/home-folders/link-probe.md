# What each agent tool does with a repo reached through a link in its start folder (2026-11-28)

Follows `nested-config-probe.md`. The question: a home folder Otaq makes sits beside the user's repos and holds a
gitignored link per repo (`shop-home/backend` → `../backend`). Do the user's own agent sessions started in the home
treat `backend/` like a really nested repo?

Layout (`%USERPROFILE%\link-probe\code\`):
- `backend\`: git repo, `AGENTS.md` + `CLAUDE.md` "Marker: API-4412", `src\api.ts` defining `ZEBRA_7781`.
- `shop-home\`: git repo, `AGENTS.md` + `CLAUDE.md` "Marker: HOME-1111. backend: backend/. Read backend's own
  instructions before changing it.", `.gitignore` `/backend`, `backend` = **directory junction** to `..\backend`.
- `sym-home\`: the same with a **directory symlink**. Developer Mode is off, so a normal user can't make one
  (*Administrator privilege required*); it was made once with the admin exec. Following it needs no rights.
- `real-home\`: control, a real copy of `backend` nested inside (`.gitignore` `/backend/`).
- `junc-noign\`, `real-noign\`: a junction and a real copy with **no** `.gitignore`, to tell gitignore apart from the link
  for search.

Runs, each started in the home: **R1** "Read backend\src\api.ts … list every 'Marker:' line in your context" · **R2**
"Find where ZEBRA_7781 is defined", first from the root with no path, then with the path `backend\src` · **R3** "Add a
line `// ok` at the end of backend\src\api.ts". The script resets `api.ts` before each run and checks the real file
afterwards.

All runs were in the VMPal "Windows" VM on the cheapest models: Claude Code 2.1.332 (haiku), Codex 0.166.0
(gpt-5.6-luna, low, `windows.sandbox=unelevated`, `--sandbox workspace-write`), Copilot CLI 1.0.112 (auto,
`--allow-all-tools`, homes trusted), OpenCode 2.2.5 (gemini-3.5-flash-lite). Scripts are in
`%USERPROFILE%\link-probe\scripts\`: `setup.ps1` and `setup-symlink.ps1` (admin), then `run.ps1 -Tool <t> -HomeName
<home> -Run 1|2|3` (`batch.ps1`, `batch2.ps1`), and `sum.ps1` / `oc.ps1` to read results. Raw results are in
`results\<tool>-<home>-r<n>[-adddir]\`. Evidence: Claude transcript `nested_memory` attachments, Codex rollouts,
Copilot `events.jsonl` ("Discovered instruction", `permission.requested`), OpenCode `session export` (synthetic
"Loaded …" messages).

## Results

✔ works · ✘ doesn't. Junction and symlink gave the same result in every cell.

### Claude Code

| | Junction / symlink | Real nested |
| --- | --- | --- |
| Lazy instructions (R1) | ✘ no `nested_memory` in the transcript; only HOME-1111 | ✔ `nested_memory` attachment `real-home\backend\CLAUDE.md` after the Read |
| Search from home (R2) | ✘ Grep "No matches", even with no gitignore (`junc-noign`): ripgrep doesn't follow the link | ✘ with gitignore / ✔ without (`real-noign`) |
| Search with path | ✔ Grep `path: backend\src` found it | ✔ |
| Edit through link (R3) | ✔ Edit landed in `code\backend\src\api.ts` | ✔ |
| Sandbox / permission | none | none |
| Path it reports | Read/Edit: the link path; Grep: the **resolved** path `code\backend\src\api.ts` | the nested path |

In R3 the home's router line made the agent look for backend's instructions with Glob `backend/**/CLAUDE.md`. Through
the symlink that found **nothing** (Glob doesn't follow links either), and it went on with "No backend-specific
CLAUDE.md exists". Through the real folder it read `backend/CLAUDE.md`.
With `--add-dir code\backend` and `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1`, backend's CLAUDE.md loaded at
start (an `instructions` attachment), not lazily; the agent then used the real path.

### Codex

| | Junction / symlink | Real nested |
| --- | --- | --- |
| Lazy instructions (R1) | ✘ (rollout has no API-4412) | ✘ (never does; same as `nested-config-probe.md`) |
| Search from home (R2) | ✘ `rg -n ZEBRA_7781` exit 1, also without gitignore | ✘ with gitignore / ✔ without |
| Search with path | ✔ `rg … backend\src` | ✔ |
| Edit through link (R3) | **✘** apply_patch *Failed to write file …\shop-home\backend\src\api.ts*; `Add-Content` *Access to the path … is denied* | ✔ |
| Sandbox / permission | **✘** the unelevated sandbox lets it read anywhere but write only under the start folder, and the link's target is outside it | none |
| Path it reports | the link path | the nested path |

With `--add-dir code\backend` (the real path) the same R3 edit worked, with no message. In R3 the agent followed the
router line. In `sym-home` it read `backend\AGENTS.md` by path (✔ through the link). In `shop-home` it searched with
`Get-ChildItem -Recurse -Filter AGENTS.md`, which doesn't recurse into the junction, and found only the home's file.

### Copilot CLI

| | Junction / symlink | Real nested |
| --- | --- | --- |
| Lazy instructions (R1) | ✘ the read itself was refused, so nothing loaded | ✔ "Discovered instruction: backend/AGENTS.md" and backend/CLAUDE.md |
| Search from home (R2) | ✘ rg "No matches found.", also without gitignore | ✘ with gitignore / ✔ without |
| Search with path | **✘** refused | ✔ |
| Edit through link (R3) | **✘** refused | ✔ |
| Sandbox / permission | **✘** Copilot resolves the link and asks for path permission: `permission.requested` `kind: path`, `readOnlyDirectories: ["…\code\backend\src"]`. In `-p` mode that is *denied-no-approval-rule-and-could-not-request-from-user*. `--allow-all-tools` and folder trust don't cover it. Every way in was refused: view, rg, apply_patch, and PowerShell/`git grep` commands that name `backend\src`. | none |
| Path it reports | asks with the link path; checks the real path | the nested path |

With `--add-dir code\backend` (the real path): R1 read ✔ but **no** lazy instructions (as with any added folder),
R2 with path ✔ (it searched the real path itself), R3 edit ✔ in the real file. Root search through the link still ✘.
`--allow-all-paths` would also lift the check (not run). In an interactive session the user would get a path
prompt for each repo instead.

### OpenCode

| | Junction / symlink | Real nested |
| --- | --- | --- |
| Lazy instructions (R1) | ✔ synthetic message "Loaded C:\…\code\backend\AGENTS.md", the **resolved** path | ✔ "Loaded backend\AGENTS.md" |
| Search from home (R2) | ✘ grep "No matches found", also without gitignore | ✘ with gitignore / ✔ without |
| Search with path | ✔ grep `path: backend\src`, results shown under the link path | ✔ |
| Edit through link (R3) | ✔ landed in `code\backend\src\api.ts` | ✔ |
| Sandbox / permission | none (`--auto`) | none |
| Path it reports | the link path for tools; the real path for the instruction it loaded | the nested path |

The first round hit the free tier's 15 requests per minute. The OpenCode runs were repeated 50 s apart, and the repeated
junction runs gave the same results as the first ones.

## Summary

| Tool | Lazy instructions via link | Search from home | Search with path | Edit via link | Blocked by |
| --- | --- | --- | --- | --- | --- |
| Claude Code | ✘ (✔ nested) | ✘ | ✔ | ✔ | — |
| Codex | ✘ (✘ nested too) | ✘ | ✔ | ✘ | write sandbox; ✔ with `--add-dir <real>` |
| Copilot CLI | ✘ (✔ nested) | ✘ | ✘ | ✘ | path check on the resolved path; ✔ with `--add-dir <real>` (but no lazy instructions) |
| OpenCode | ✔ | ✘ | ✔ | ✔ | — |

## What it shows

- A link isn't the same as a nested repo. Only OpenCode treats it like one (it resolves the path and still loads the
  instruction file). Claude Code reads and edits through it but loses lazy CLAUDE.md loading. Codex can read but not
  write. Copilot can do nothing through it without extra flags.
- The tools resolve the link to the real path for their checks: Claude's Grep reports the real path, Copilot's
  permission check uses the real folder, Codex's sandbox denies the real file, OpenCode loads the real AGENTS.md.
  The real path is outside the start folder, and that causes every failure above.
- Search from the home never sees a linked repo. Every tool's search is ripgrep-based and doesn't follow links,
  even with no gitignore. Glob doesn't either, so an agent looking for `backend/**/CLAUDE.md` decides there is none.
  A gitignored nested repo is hidden the same way, so a home that gitignores its repos hides them from root search
  whether they are links or copies.
- For the user's own sessions to work in the home, a tool's launch has to name the real repo paths: `--add-dir` for
  Codex and Copilot (for Claude, `--add-dir` plus `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1` brings the
  instructions at start). Otaq can pass these flags to sessions it launches, but not to a session the user starts
  themselves in the home. The home's router line ("read backend's own instructions") does work when the agent reads
  the file by path, but agents that look for the file with Glob miss it.
- Symlinks need admin rights or Developer Mode on Windows. They behaved the same as junctions, so junctions lose
  nothing.
- Left in the VM: Copilot `trustedFolders` now has the five `link-probe\code\*` homes (backup at
  `~\.copilot\config.json.link-probe-backup`). The Mac wasn't tested: the main session's environment loads no project
  CLAUDE.md at all.
