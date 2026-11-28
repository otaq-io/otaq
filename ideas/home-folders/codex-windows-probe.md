# Codex in a non-git home folder, Windows VM (2026-11-27)

Codex CLI 0.166.0, Windows 11 ARM64 (VMPal VM "Windows"), clean `CODEX_HOME=%USERPROFILE%\codex-probe-home` (ChatGPT
sign-in only, no Otaq plugin or hooks). Script: `codex-home-probe3.ps1` on the VM's desktop; outputs in
`%USERPROFILE%\home-probe-results`.

Layout, `%USERPROFILE%\home-probe` (not a git repo, marked trusted in config.toml):

```
home-probe/AGENTS.md        Marker: HOME-7731 (names api/, web/, docs/contract.md)
home-probe/.otaq-home       empty marker file
home-probe/docs/contract.md
home-probe/api/  git repo,  AGENTS.md Marker: API-4412
home-probe/web/  git repo,  AGENTS.md Marker: WEB-9058
```

The account hit the ChatGPT free plan's Codex usage limit, so the model never answered. Which instruction files
Codex loaded was read from each session's rollout file (`sessions/**/rollout-*.jsonl`), which records the
instructions sent to the model.

| Run | Started in | Flags | Result |
| --- | --- | --- | --- |
| A | home (non-git, trusted in config) | none | **Refused:** "Not inside a trusted directory and --skip-git-repo-check was not specified." Same with the path lower-cased. |
| B | home | `--skip-git-repo-check` | Runs. Loads **HOME** only. |
| C | `api/` (git) | none | Runs. Loads **API** only: the home's AGENTS.md above the git root is not loaded. |
| D | `api/` | `-c project_root_markers=['.otaq-home']` | Loads **HOME + API**: the marker makes the home the project root. |
| D2 | `api/` | the same plus `--skip-git-repo-check` | HOME + API. |
| E | home | `--skip-git-repo-check --sandbox workspace-write`, asked to write in api/ and web/ | Not answered (usage limit). The session recorded `sandbox_policy: read-only` although workspace-write was asked: unexplained, retest. |

**Why E was read-only:** Codex's Windows sandbox defaults to "elevated", which isn't set up in the VM, so every
`exec` run fell back to `read-only` (even `--sandbox workspace-write` in the trusted git repo `api/`). With
`-c windows.sandbox="unelevated"` the session records `workspace-write` (roots: the working folder, `/tmp`,
`$TMPDIR`). Otaq's interactive launches pass no sandbox flag (d0011), so on Windows they get the same fallback and
ask approval for writes.

**W · one session writes to two repos (passed, 02:45, ChatGPT Plus).** `codex-write-test.ps1`: started in the non-git
home with `--skip-git-repo-check --sandbox workspace-write -c windows.sandbox="unelevated"`, asked to read both
repos' AGENTS.md, create `hello.txt` in each, and commit it on a new `home-probe` branch in each with `git -C`.
- It read `api/AGENTS.md` (API-4412) and `web/AGENTS.md` (WEB-9058) with commands, because they weren't loaded
  at start.
- One pwsh command ran `git -C api switch -c home-probe`, wrote the file, committed (`4393719`), then the same in
  `web` (`07e13a5`). No approval prompt; the sandbox let it write inside both repos, `.git` included.
- Checked by the script afterwards: both files exist, both repos are on `home-probe` with the commit on top of
  `init`, both working trees clean. 4,165 tokens.

## What it shows

- Codex works in a folder that isn't a git repo, but `codex exec` needs `--skip-git-repo-check` there. Marking the
  folder trusted in config.toml didn't remove the check in this run.
- Started in the home, Codex reads the home's AGENTS.md and none of the child repos' (it walks from the project
  root down to the working folder only). The agent must be told to read `api/AGENTS.md` before working in `api/`,
  or the home's AGENTS.md must route it there.
- Started inside a child repo, Codex reads the home's AGENTS.md only when `project_root_markers` names a file at the
  home. That is a documented, working setting in 0.166.0. It is not just in the fork's commit.
- One Codex session started in the home can read and change both repos and commit in each on its own branch (W).
  On Windows that needs a sandbox that allows writes (here the unelevated one); otherwise every write asks.

## Interactive Codex in a ticket folder of worktrees (02:53–02:56)

Layout, as a home ticket might be (`wt-setup.ps1`): `%USERPROFILE%\home-probe-wt\TRY-1\` is a plain folder holding
copies of the home's `AGENTS.md`, `.otaq-home` and `docs\`, plus `api\` and `web\`, which are `git worktree add`
checkouts of `home-probe\api` and `home-probe\web` on a new branch `ticket/TRY-1`. Each worktree's `.git` is a file
pointing into its main repo: `home-probe/api/.git/worktrees/api`, outside the ticket folder.

Launched like Otaq launches Codex (`codex --no-daemon -c check_for_update_on_startup=false "<prompt>"`, no sandbox or
approval flag; `codex-interactive.cmd` via an interactive scheduled task), with the prompt: read both AGENTS.md,
create `hello2.txt` in each worktree, commit it there with `git -C`, report the commit ids.

1. **No git-repo refusal:** the TUI starts in the non-git folder without `--skip-git-repo-check`.
2. **First start asks for the Windows sandbox:** "1. Set up default sandbox (requires Administrator permissions)
   · 2. Use non-admin sandbox (higher risk if prompt injected) · 3. Quit". The first prompt ran while that screen
   was open, read-only, and got nothing done. Choosing 2 writes `[windows] sandbox = "unelevated"` to config.toml.
3. **Untrusted folder → everything rejected, nothing asked:** with the ticket folder not in `[projects]`, the
   session's approval policy was `granular` with `sandbox_approval: false`. Every shell command was rejected (even
   reading `api/AGENTS.md`), and the edit tool refused `api/hello2.txt` as "outside the project". No prompt was
   shown.
4. **Trusted folder → files written, commits blocked by the worktrees' git data:** after adding
   `[projects.'…\home-probe-wt\TRY-1'] trust_level = "trusted"` and relaunching:
   - It read both markers and wrote both `hello2.txt` files.
   - `git commit` failed: `fatal: Unable to create 'C:/Users/nevzattopcu/home-probe/web/.git/worktrees/web/index.lock':
     Permission denied`.
   - Codex then asked "Would you like to run the following command? … Reason: Allow Git to update the external
     worktree metadata and commit only hello2.txt in api and web?"
5. **Approved once → done:** `api` `8cce9c6`, `web` `4fa504f`, each on `ticket/TRY-1` in its main repo
   (`git branch -v` in `home-probe\api` and `\web` shows them). Both worktrees clean. 38 s.

### What it shows

- Interactive Codex works in a non-git ticket folder and can change two repos' worktrees in one session.
- The folder must be trusted in Codex's config, or the agent can do nothing and isn't even asked.
- **Worktrees are the catch:** their git data lives in each main repo, outside the folder Codex may write, so every
  commit (any git command that writes: add, commit, switch) needs approval, or an extra writable root per repo.
  Today's single-repo tickets have the same layout (worktree under Otaq's data folder, git data in the user's repo),
  so they probably meet the same prompt on Windows. Not checked.
- On first use in a new Codex home, the sandbox choice screen appears before any work: an Otaq session would sit
  there until the user picks.
