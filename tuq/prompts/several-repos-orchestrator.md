# Orchestrator · several-repos

- **Ticket:** none
- **Date:** 2026-11-28
- **Plan:** tuq/plans/several-repos.md
- **Tech spec:** tuq/tech-specs/several-repos.md
- **Decisions:** 121, 122, 123, 124, 127, 128, 129, 130, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141

several-repos lets a project be one or more git repos, one optionally a home, with one ticket and one agent working
across them and delivery landing every repo or none. Build on a new branch `several-repos` from the branch the
maintainer names (ask once if they haven't); every piece's worktree needs `git submodule update --init`
(`plugin/skills` is the otaq-skills submodule). You are the agent in charge of building several-repos. You don't
build the pieces: you start one agent per piece, check what it hands back and merge it. Read the plan first; each
piece's details there are its brief. Every piece also reads the decisions it names in `tuq/decisions/`, the tech
spec, and, for screens, the canvas frames its details name.

## Run order

<!-- tuq:order:start -->

Start a piece as soon as every piece it waits for is merged:

- First: 1 Projects and tickets hold a list of repos; a one-repo project behaves as today
- After 1: 2 The user adds and removes a project's repos and marks one as the home, 3 A ticket starts in a room with every repo checked out at its base and set up (side by side)
- After 2, 3: 4 Each repo has its own run and workspace settings, 5 Helpers work in a room of their own and their work is merged back per repo, 6 The agent is told the project's repos, their instructions and their skills, 8 Each repo's hooks run, in its folder, through Otaq's dispatcher, 9 A ticket shows its work per repo, 14 Otaq guides a multi-repo setup and can make the home, 15 A repo can be in several projects (side by side)
- After 3, 4, 9: 7 Each repo's MCP servers start in a session above the repos, 10 Local merge lands every changed repo or none, 13 Review lists files left outside every repo (side by side)
- After 10: 11 PR delivery opens a PR per changed repo and ends when every PR is marked
- After 11: 12 Follow up on a closed repo files a ticket from its branch

<!-- tuq:order:end -->

## Running a piece

- Start one Agent call per piece with isolation "worktree". Its prompt: the piece's details from the plan, its note
  below, and "commit on your branch; don't merge".
- Check its diff and the project's tests in its worktree.
- Merge its branch into the current branch with `git merge`, one piece at a time, then start the pieces that waited
  for it.

## Notes per piece (only pieces that need one)

Every piece: run only the tests of what it changes (nextest filters, vitest for touched UI files), `cargo fmt
--check` and clippy `-D warnings` on changed crates, and the ts-rs freshness / protocol snapshot tests when it touches
view models or protocol types; never the full `scripts/check.sh` (you run it after merging). Unset `PORT` and every
`OTAQ_*` variable for tests. Scratch tool homes only: never the maintainer's real `~/.claude`, `~/.codex`,
`~/.copilot`, `~/.config/opencode`, `~/.tuq` or the installed Otaq's data. Each piece's report lists what it
deliberately left as it was and any decision it had to interpret. Pieces after 1 share `repos/`, `repos/room.rs`,
`project_settings.rs` and the generated types: merge one at a time and regenerate the ts-rs types and the protocol
snapshot after each merge instead of merging generated files by hand.

### Piece 1

The largest piece by far (~140 files read `repo_path`). Tell it to drop the field first and let the compiler list
the callers, and that no screen changes: a one-repo project must look and run as today. If it can't land green in
one go, let it split itself into commits on its branch, but merge only when the whole piece is done. Before merging,
read its migration and its migration tests yourself, and check that no "first repo" field was added to
`ProjectInfo` or `Ticket`.

### Piece 3

Noyan (the project agent) has no ticket room and the decisions don't say where it starts with several repos: tell
the piece to keep a one-repo project's Noyan where it starts today, start it in the home's folder when the project
has one, and otherwise report the choice it made rather than invent a folder.

### Pieces 6, 8 and 11

They change shipped skills or plugin files: skill text (`work-ticket`, `check-ticket`, `validate`, `commit`,
`open-pr`) goes on a branch in the otaq-skills submodule (`plugin/skills`); commit there, then commit the submodule
pointer here. Don't push the submodule; the maintainer pushes both. Before merging, fetch the piece's submodule
branch into the main `plugin/skills` (`git -C plugin/skills fetch <worktree>/plugin/skills <branch>:<branch>`) and
run `git submodule update` after the merge; never remove the worktree before that fetch. Pieces 6 and 11 may both
touch the submodule: merge them one at a time.

### Pieces 7 and 8

The probe (`ideas/home-folders/repo-config-orchestration-probe.md`) is the evidence for each tool's flags and hook
inputs; tell them to read it before writing a launch flag, and to report any tool whose behaviour they couldn't
confirm with a stand-in. The dispatcher (8) is on every tool use's path: check its report says it never starts the
service and reads only what it needs.

### Piece 10

Before merging, read the `prepare`/`land` split yourself: everything that can refuse must be in `prepare`, and
`land` only moves refs. Every existing one-repo delivery and merge-check test must pass unchanged.

## Bringing it together

After the last merge: run the project's full tests, try each piece's Check: line on the merged branch, and
`scripts/check.sh` (Node 24 on the PATH). Then, in a scratch `OTAQ_HOME` copied from a store made with today's
release (a one-repo project with a running ticket, a ticket in Review and a PR ticket), open the branch's build and
check that the one-repo project looks and runs exactly as before. Then build a `~/code/shop`-like temp folder with
backend and frontend repos (each with its own `AGENTS.md`, a skill named `run-tests`, an MCP server and a file-edit
hook): add both to a project, let the guide make the home, and run one ticket "show the user's avatar" through the
default flow on Claude Code and one on Codex. Each must start at the home's root with both repos at base, list both
repos' skills apart, reach each repo's MCP server from its own folder, run only backend's hook on a backend edit,
show both repos in its Repos section, and land both repos together on Approve & merge; a conflict planted in
frontend must land neither. Then a PR flow: two PRs open linking each other, the home without a remote merges
locally, marking one merged and one closed ends "Done · partly merged", and Follow up on frontend files a ticket
from its branch. Repeat the real-tool case (MCP server answers from its folder, a file edit runs only its repo's
hook, a listed skill is read) for Copilot and OpenCode, and in the Windows VM when Windows evidence is needed (see
the maintainer's VM notes). Not in this plan: the tuq skills' update for 141 (writing `tuq/` into a repo in a
project without a home) lives in the tuq plugin's own repository; tell the maintainer it is still to do.
