# Plan · several-repos

- **Ticket:** none
- **Date:** 2026-11-28
- **Decisions:** 121, 122, 123, 124, 127, 128, 129, 130, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141
- **Tech spec:** tuq/tech-specs/several-repos.md
- **Orchestrator prompt:** tuq/prompts/several-repos-orchestrator.md

<!-- tuq:plan:start -->

A project becomes one or more git repos, one of them optionally a home (121), and one ticket and one agent work
across them (122, 123). The decisions are tuq 121–141 (125, 126 and 131 are superseded by 136; read 136 wherever
124 or 128 talk about an order); the build is `tuq/tech-specs/several-repos.md`; the screens are the canvas "Otaq —
New UX" (https://claude.ai/artifact/7tYuWTkYKLrq5gnUHSZWP1, read it with the Artifact tool), page "Several repos in
one project", frames rp-00…rp-10, with the picks D1-A…D6-A, E1-B, E2-A, E3-A, E4-A and the fixes in
`ideas/home-folders/DESIGN-AGENT-FOLLOWUP-{1,2,3}.md`. Where a frame and a decision differ, the decision wins.

Piece 1 comes first and alone: it is the switch from one repo to a list of repos in the store, the core and the
protocol (tech spec decisions 1 and 9), with every caller cut over so the compiler lists them. After it every
project is a one-repo project that behaves exactly as today. Splitting it would leave two writers of a ticket's git
state. Then two pieces start side by side: the Repos list in Project settings (2), which lets a project have a second
repo, and the ticket's room (3), where every repo is checked out and set up. Everything a session sees or runs across
repos (4–9, 13) builds on those two. Delivery is a chain: all-or-nothing local merge (10) reworks the merge that PR
delivery (11) and its follow-up (12) build on. The home and the guide (14) and a repo in several projects (15) need
only the Repos list. The agent in charge follows tuq/prompts/several-repos-orchestrator.md.

Rules every piece keeps:
- **A one-repo project sees and runs exactly what it does today** (121, tech spec decision 3): its room is today's
  `wt/<repo>/<KEY>` worktree, its agents start there, no Repos section, no repo config added at launch, today's
  screens. Every existing one-repo test passes unchanged.
- **Repos are rows owned by `otaq-core/src/repos/`** (piece 1); nothing else reads or writes `project_repos` or
  `ticket_repos`. "Changed" is derived from git (commits beyond the base, or uncommitted files), never stored (123).
- **Otaq copies, imports and renames nothing** of a repo's config (the 2026-11-05 agreement, 135): skills are listed,
  MCP servers and hooks are read in place.
- **No delivery order anywhere** (136): no numbered repos, drag handles, "1 of 3 landed" or "Approve & merge 2 repos
  left".
- **Codex in a room gets `--add-dir` for each repo worktree's git folders** (its `.git/worktrees/<name>` and the
  checkout's objects, refs and logs; never config or hooks), so `git -C <repo> commit` doesn't ask for approval. A
  refinement of d0011 the maintainer agreed on 2026-11-29: one-repo launches add no folder, as before.

## Pieces

1. Projects and tickets hold a list of repos; a one-repo project behaves as today — waits for nothing
   The switch (tech spec "Repos become rows", decisions 1 and 9), in otaq-core with every caller cut over
   (otaq-view, otaq-desktop, otaq-cli, UI), on purpose one piece: the workspace builds and its tests pass at the end,
   and nothing a user sees changes.
   - **Migration** `crates/otaq-core/migrations/0129_project_repos.sql` (0128 is the latest), plus a Rust step at
     store open in `store/mod.rs` for what SQL can't do, after the existing backup (`otaq.db.before-<ver>`):
     `project_repos` (project, name, path, base branch, home flag, the repo's own settings, MCP servers switched off)
     and `ticket_repos` (ticket, repo, branch, worktree, base branch and base commit, review/approved heads, merge
     commit, PR url/number/state, landed). Every project moves into one row (name = its folder name), every ticket
     into one row; the single git columns on `projects` (`repo_path`, `UNIQUE`, `store/projects.rs`) and `tickets`
     (`branch_name`, `worktree_path`, `base_sha`, `pr_url`, … `store/tickets.rs`) are dropped. Settings split (137):
     setup command, env files, apps, merge check and warm builds move to the repo's row; Notes, env vars, Let
     finished tickets answer, board view and ticket resources stay on the project; resources gain "runs in" (the
     first repo). Running tickets' worktree paths keep working.
   - **`repos` module** `crates/otaq-core/src/repos/` (new): add, remove, list, a repo's settings, a ticket's repo
     rows, `changed()` per ticket. Only list and per-repo settings need to be used by this piece; add/remove can
     land here as functions with tests, the screens are piece 2's.
   - **Callers** (`grep -rl repo_path crates --include='*.rs'` lists ~140 files; removing the field makes the
     compiler list the rest): every reader of `project.repo_path` and the ticket's single git fields goes through
     `repos` and, for a one-repo project, its only row. No "first repo" mirror field anywhere (tech spec decision 1).
     Git is already repo-parameterised (`Git` takes a `cwd`).
   - **Protocol** (`otaq-core/src/protocol.rs`, version bump): `ProjectInfo.repos` and `Ticket.repos` replace the
     single path and branch fields; diff and files requests (`board/diff.rs`, `files.rs`, `project_files.rs`) take a
     repo id. View models (`otaq-view/src/view_models/*`), `otaq-desktop/src/api/*` and the UI read the list and show
     today's views for one repo. Regenerate the ts-rs types (`cargo test -p otaq-desktop regenerate_types --
     --ignored`) and `protocol.snapshot.json`.
   Check: a store built at migration 0128 with two projects, a running ticket, a ticket in Review with an approved
   head, a PR ticket and a Done ticket opens with one repo row and one ticket row each, every value carried over, the
   running ticket's worktree still used (a per-rule test in `tests/suite/migrations.rs`, in its per-migration style);
   the workspace and UI tests pass unchanged.
2. The user adds and removes a project's repos and marks one as the home — waits for 1
   One behaviour across the core and Project settings, on purpose (133, 121): Project settings → Repos lists the
   project's repos and which is the home; Add repo (a folder picker; `NotAGitRepo` and `AlreadyInThisProject` refused
   with their messages; another project having it is fine, 138), Remove (refused while an open ticket changed it:
   "backend has changes in SHOP-40 and SHOP-42", via `repos::changed`; allowed at once otherwise; nothing in the
   repo's folder is touched; a project keeps at least one repo), Mark as home / unmark. Picking a home in Add project
   (`board/projects.rs`, `view_models/add_project.rs`) finds the git repos inside its folder and offers them as the
   project's repos (121). A repo added later is in the view of tickets started after it; a started ticket keeps the
   repos it started with (133). The repo list and the per-repo pages follow frame E2-A (a tab per repo,
   `ProjectSection::Repo(id)`); this piece builds the list and an empty page per repo, piece 4 fills the pages.
   Files: `repos/`, `board/projects.rs`, `service/` requests, `otaq-view` `project_settings.rs`,
   `ui/src/screens/project_settings/`.
   Check: in a scratch `OTAQ_HOME`, add a second repo to a project, see both listed; removing one that an open
   ticket changed is refused naming the ticket, removing the other works; a non-git folder is refused
   (`tests/suite/` and a `*.page.test.ts` for the page).
3. A ticket starts in a room with every repo checked out at its base and set up — waits for 1
   Tech spec "A ticket gets a room" and decisions 2 and 3; product decisions 121, 130, 137, 129.
   - **Room** `repos/room.rs` (new): `ticket_room(&ticket)` → root + a worktree per repo on `otaq/<KEY>` from that
     repo's base (an existing name gets `-2`, as `start/worktree.rs` does). Root: one repo → today's
     `wt/<repo>/<KEY>` worktree (nothing moves); several with a home → the home's worktree, every other repo's
     worktree at its path inside it (the home's git ignores them); several without a home →
     `<data>/rooms/<PROJECT>/<KEY>/` with a worktree per repo by name. Unchanged repos stay at base (130); the
     user's own checkouts are never read.
   - **Start** (`start/sequence.rs`, `start/worktree.rs`, `start/setup.rs`, `ticket_env/`): worktree, env files, warm
     build seeding and setup command per repo in its worktree, every repo, changed or not (137); ticket resources
     once, in the repo the project picked, `OTAQ_DB_NAME`, `OTAQ_DB_TEMPLATE`, `OTAQ_RESOURCE_DIR` set everywhere.
     A failed start leaves nothing half-made in any repo (tuq 035). Apps run in their repo's worktree; ports stay
     keyed by app name.
   - **Warm builds** (`warm/store.rs` `repo_name`, `warm/`): stock keyed by project and repo
     (`warm/<PROJECT>/<repo>`), which also fixes today's clash of two repos sharing a folder name (138's note).
   - **Sessions** of every ticket role (agent, checker, delivery, message writer, answer sessions) start at the
     room's root: `LaunchRequest.cwd` in `Adapters::launch`. Codex at a root that isn't a git repo gets
     `--skip-git-repo-check` (`agent_tools/codex/launch.rs`; see `ideas/home-folders/codex-windows-probe.md`).
   - **Changed repos**: `room.changed()` (commits beyond base or uncommitted files) feeds `repos::changed`.
   - **Cleanup and recovery** (`recovery/cleanup.rs`, `reconcile.rs`, `review/done.rs`): Done or deleted removes
     every worktree of the room and the room folder, and deletes branches a repo never committed on.
   Check: a `tests/suite/` test with `TempRepos` (two repos, with and without a home) starts a ticket: every repo has
   a worktree on `otaq/<KEY>` at base, each repo's setup ran in its folder, the stand-in tool
   (`common/stand_in.rs`) started at the root; a one-repo ticket starts exactly where it does today; Done removes it
   all.
4. Each repo has its own run and workspace settings — waits for 2
   One behaviour across the core and Project settings, on purpose (137; frame E2-A, a tab per repo): each repo's
   page holds its setup command, env files, apps (run command, Open URL), merge check and warm builds; the project's
   pages keep Notes, env vars, Let finished tickets answer, board view and ticket resources, which with several repos
   gets "Runs in: backend" (first repo by default). App names are unique across the project: two default `app`s are
   named after their repos (`backend`, `frontend`), saving a duplicate is refused ("frontend already has an app
   called web"); the Run tab lists apps grouped by repo. A second repo arriving rewrites nothing: the existing
   settings are the first repo's, the new one starts empty. An agent setting a run command ("Set by Dev on SHOP-27")
   sets it on the repo it ran in. Files: `repos/` settings, `board/settings.rs`, `otaq-view` `project_settings.rs`,
   `run.rs`, `run_page.rs`, `warm_build.rs`, `ui/src/screens/project_settings/`, `ui/src/screens/` Run tab.
   Check: with two repos, each repo's page saves its own setup command and apps; a duplicate app name is refused with
   the message; the Run tab groups apps by repo; a one-repo project's settings pages look as today (view-model unit
   tests and `*.page.test.ts`).
5. Helpers work in a room of their own and their work is merged back per repo — waits for 3
   122 and 047: a helper's room (`<KEY>.<n>`) is shaped like the ticket's, every repo on the helper's branch from the
   ticket's branch in that repo, so it can read the code its piece calls; a piece may change one repo or several.
   Bringing a piece back (`helpers/merge.rs`) merges each repo the helper changed into the ticket's branch of that
   repo, and reports per repo; a conflict names its repo. Helper cleanup removes the whole room (`helpers/drop.rs`).
   Files: `helpers/start.rs`, `helpers/merge.rs`, `helpers/drop.rs`, `repos/room.rs`.
   Check: in `tests/suite/helpers.rs` style, a helper changing two repos merges back into both of the ticket's
   branches; one changing one repo leaves the other branch untouched; a one-repo helper behaves as today.
6. The agent is told the project's repos, their instructions and their skills — waits for 3
   135, 121 and 141's prompt line. `otaq prime` (`otaq-cli/src/prime.rs`, `otaq-core/src/prime.rs`,
   `helpers/prime.rs`, `project_agents/prime.rs`) gets a Repos section beside Instructions, in every renderer (ticket,
   validator, helper, project agent): each repo, its folder in the room, "read <repo>/AGENTS.md (or CLAUDE.md) before
   changing it", "run git inside a repo", and its skills from the skill finder (`skills/found.rs` `read_folder` on
   that repo's worktree) as "backend · run-tests: <description>. Read backend/.claude/skills/run-tests/SKILL.md and
   follow it when relevant". Same-named skills in two repos stay apart. Without a home it says the starting folder
   isn't kept: "anything that should be delivered goes inside a repo" (141). A flow stage's skill may be
   `<repo>:<skill>` (`backend:run-tests`): the flow check (`flow/check.rs`) accepts it, and the stage is given that
   file to follow, in all four tools. The shipped skills in `plugin/skills/skills/` (the otaq-skills submodule:
   `work-ticket`, `check-ticket`, `validate`, `commit`) say how to work across repos: commit in each repo changed;
   the checker runs each changed repo's own tests and checks where one calls another (129). A one-repo project's
   prime is unchanged.
   Check: prime output tests for a two-repo room list both repos, their instruction files and skills (two
   `run-tests` apart), with and without a home; a flow naming `backend:run-tests` passes the check and its stage's
   prime points at that file; one-repo prime snapshots are unchanged.
7. Each repo's MCP servers start in a session above the repos — waits for 3, 4
   140, tech spec decision 4 and `ideas/home-folders/repo-config-orchestration-probe.md`. `repos/config.rs` (new)
   reads each repo's servers in place for the session's tool (`.mcp.json` for Claude Code and Copilot,
   `.codex/config.toml` for Codex, `opencode.json` for OpenCode), names them `<repo>-<name>`, leaves out those
   switched off, and builds launch additions that start each in its repo's folder: Claude Code `--mcp-config` with
   each server wrapped in `otaq run-in <dir>` (it ignores `cwd`; `otaq run-in` is new in otaq-cli), Codex
   `-c mcp_servers.<n>.cwd` plus `default_tools_approval_mode='approve'`, Copilot `--additional-mcp-config` with
   `cwd`, OpenCode `mcp.<n>.cwd` in the config content it already passes (`agent_tools/*/launch.rs`). The home's own
   servers load as the tool loads them. Each repo's settings page (piece 4) lists its servers ("db, from
   backend/.mcp.json", the name preview `backend-db`), on by default, with a switch per server. Only projects with
   several repos get any of this.
   Check: adapter unit tests for each tool's flags for a two-repo room (same-named servers both kept, a switched-off
   one left out); a stand-in MCP server started through `otaq run-in` reports its cwd as its repo; the settings page
   lists and switches servers (`*.page.test.ts`).
8. Each repo's hooks run, in its folder, through Otaq's dispatcher — waits for 3
   139 and tech spec decision 4. One dispatcher hook in Otaq's own plugin per tool (`plugin/claude/hooks`,
   `plugin/codex`, `plugin/copilot`, `plugin/opencode/index.js`; Codex already trusts Otaq's plugin) calls a new
   `otaq hook-dispatch --tool <tool> <event>` (`otaq-cli/src/hook_dispatch.rs`, separate from the observe-only
   `otaq hook`, which must never block): it reads the payload, asks the service for the session's repo map (a new
   request; cached per session, never starts the service), finds the repo of each touched file (a shell command:
   every repo), runs that repo's own hooks for the event from its own file for that tool, with cwd and
   `CLAUDE_PROJECT_DIR` set to the repo, and relays their output and exit code (a refusal reaches the agent with its
   reason). A repo's hooks run only when that repo's folder is trusted in that tool (Otaq records trust for project
   repos today, `agent_tools/*/trust.rs`). OpenCode: the plugin's `tool.execute.before` does the same and imports
   repo plugins with scoped hooks. The home's hooks run as the tool runs them. A one-repo session adds nothing.
   Check: `hook-dispatch` tests with stand-in repo hooks: a file edit in backend runs only backend's hook in
   backend/, a shell command runs every repo's shell hooks, exit codes and output relayed, an untrusted repo's hooks
   don't run; each plugin's hook file names the dispatcher.
9. A ticket shows its work per repo — waits for 3
   122, 123 and frames D1-A, D2-C, D3-A (with `DESIGN-AGENT-FOLLOWUP-1.md`: no per-repo step track; check results
   stay in CHECKER; the Repos section is hidden until the ticket changed a repo; one changed repo is one row). One
   behaviour across `board/{diff,files,project_files,snapshot}.rs`, `otaq-view` (`overview.rs`, `review_page.rs`,
   `diff_page.rs`, `files_tab.rs`, `files_view.rs`, `card.rs`) and `ui/src/screens/` (overview, review, files, board),
   on purpose: the Repos section on Overview and Review (a row per changed repo: name, branch, changed files), Changes
   grouped by repo, the Files tree with the repos at the top, a repos chip on the card in a multi-repo project. Only
   repos the ticket changed appear (123). One-repo views unchanged.
   Check: view-model unit tests and `*.page.test.ts` for a ticket that changed backend and frontend of three repos
   (only two listed, Changes grouped), one that changed nothing (no section), and a one-repo ticket (today's view).
10. Local merge lands every changed repo or none — waits for 9
   136, 137's merge check, 124's one Approve, tech spec decisions 6 and 7, frame E4-A. `Git::local_merge`
   (`git/merge.rs` ~l.231) splits at its last step into `prepare` (refusals, update the ticket branch, squash in
   scratch, hooks, merge check → a prepared commit) and `land` (fast-forward in the user's checkout, else
   `update-ref` with the old value). Approve & merge (`review/mod.rs`, `review/delivery.rs`, `board/merge.rs`)
   prepares every changed repo, and only when all are ready lands each. Scratch becomes a room
   (`<data>/scratch/<PROJECT>/`): changed repos at their prepared commit, unchanged at their target's latest; a
   changed repo's merge check (`review/merge_check.rs`) runs there and is due when any repo's target moved since the
   ticket started. Refusals map onto today's paths: conflict or failed check → the agent (with the repo named);
   diverged base, dirty checkout, refusing hook (tuq 026) → Needs you + Retry; nothing landed. A `land` failing after
   others landed records the landed repos (`ticket_repos.landed`) and stops with Needs you; Retry prepares and lands
   only what's left (no screen of its own: the Repos rows with Retry). The flow's delivery covers every repo, "Either"
   is one choice for the ticket (127). The Merging dialog and header read "preparing backend, frontend", then all
   land (E4-A). One-repo merge behaves as today.
   Check: `tests/suite/delivery.rs`-style tests: two repos all land; a conflict in the second lands nothing and goes
   to the agent; frontend's merge check sees a backend commit another ticket landed; an injected target move between
   prepare and land gives Needs you, and Retry lands the rest; every one-repo delivery test passes unchanged.
11. PR delivery opens a PR per changed repo and ends when every PR is marked — waits for 10
   136 (with 128's linking), 127, 134's home without a remote, tech spec decision 8, frames PR-1, PR-2, E3-A (2 PRs;
   `DESIGN-AGENT-FOLLOWUP-3.md` §5). Approve & open PR has the delivery session's `open-pr` skill
   (`plugin/skills/skills/open-pr`) told the changed repos; it opens one PR per repo, each linking the others, the
   merge order written in the PR text only when it matters, and reports each with
   `otaq pr opened <url> --repo <name>` (`otaq-cli/src/pr.rs`, `pr/commands.rs`); Otaq checks each push landed
   (tuq 034). The provider is detected per repo from its own `origin` (`pr/provider.rs`). A changed home without a
   remote is merged locally in the same Approve through piece 10's path, and Review says "shop has no remote: merged
   locally". PR state per repo (`review/pr_state.rs`, `pr/service.rs`); each PR row has Mark merged and Mark closed,
   the PR section's header Mark all merged. The ticket ends when every PR is marked: all merged → Done; all closed →
   "Done · not merged"; mixed → new outcome `PartlyMerged` (`domain/outcome.rs`), "Done · partly merged" in amber
   on the card and ticket, its Repos rows showing which didn't land. Push to PR and Send back with PR comments work
   per repo with whichever PRs have comments. Approve's other endings (Done without merging, merging into another
   ticket) stay whole-ticket.
   Check: tests: `otaq pr opened --repo` for two repos records both; marking one merged and one closed ends the ticket
   `PartlyMerged`; all merged → Done; a home without a remote lands locally while the other repo opens a PR;
   view-model and page tests for the PR rows and the partly merged card.
12. Follow up on a closed repo files a ticket from its branch — waits for 11
   136 and frame E3-A2: a partly merged ticket offers **Follow up on frontend** per repo that didn't land. It files a
   ticket in Backlog titled "Follow up on SHOP-40 in frontend" whose frontend starts from the closed PR's branch
   (base per repo, `ticket_repos` base branch) and the other repos at base, carrying the closed PR's link and its
   comments read through `pr/comments.rs` (`pr_feedback`); the reason shown comes from those comments
   (`DESIGN-AGENT-FOLLOWUP-3.md` §6). A ticket never delivers part of itself a second time. Files: `board/created.rs`
   or a new `board/follow_up.rs`, `repos/room.rs` (a repo's base branch), the sheet's actions in `otaq-view` and UI.
   Check: a test follows up a `PartlyMerged` ticket: the new ticket's frontend worktree starts at the PR branch's
   head, the comments and link are on it; the button shows only on a partly merged ticket.
13. Review lists files left outside every repo — waits for 9
   141: in a project without a home, files in the room's root outside every repo are listed in Review under "Not
   delivered: outside any repo" (hidden when empty); writing there isn't refused, and the user can send the ticket
   back with a comment. With a home those files are the home's changes. Files: `repos/room.rs` (list the root's files
   not inside a repo worktree), `board/review.rs`, `otaq-view` `review_page.rs`, `ui/src/screens/review/`.
   Check: a two-repo room without a home with `notes.md` at its root shows it under the heading; with no such file
   the heading is gone; with a home it shows in the home's Changes.
14. Otaq guides a multi-repo setup and can make the home — waits for 2
   134 (refined 2026-11-28: only from a folder the repos already share), 132, frame E1-B (a sheet when the second
   repo is added or a project is added with several) with `DESIGN-AGENT-FOLLOWUP-3.md` §1–4 and 7. The guide asks
   where the product's shared docs live, recommending none: **Otaq makes the home** (offered only when every repo
   sits in one folder of their own that holds just this product; the sheet says why), **Use my own home** (pick a
   repo, as piece 2's Mark as home), **No home: my docs live elsewhere**. A home already marked while adding skips
   the question. It names each repo's empty settings ("frontend has no setup command yet", 137). Closing it leaves
   the choice in Settings → Repos (Shared docs). `repos/home.rs` (new) makes that folder a git repo with `AGENTS.md`
   holding Otaq's marked index block (one line per repo: "`backend/` · <description>. Read backend/AGENTS.md before
   changing it"), `CLAUDE.md` holding `@AGENTS.md`, and a `.gitignore` keeping the repos out; no other files. It is
   the only writer of that block and rewrites it when repos are added, removed or renamed (tech spec decision 10).
   Without a home, Project settings says "MCP servers and hooks for every agent go in a home", with Make one only
   where a shared folder exists (E2-A5). A one-repo project sees nothing new.
   Check: core tests make a home over two repos in `~/code/shop`-like temp folders (git repo, the index block, the
   ignore), rewrite the block when a third repo is added and when one is removed, and refuse to offer it for repos
   in separate folders; page tests for the guide's three answers.
15. A repo can be in several projects — waits for 2
   138: adding a repo already in another project is allowed (today's "frontend is already added as FE" refusal goes);
   each project keeps its own settings, tickets and warm builds for it (warm keyed by project in piece 3); removing it
   from one checks only that project's open tickets; Project settings notes "frontend is also in SHOP". Branch
   cleanup (`recovery/cleanup.rs`) counts the tickets of every project that has the repo, so it never offers to
   delete another project's live `otaq/` branches. Files: `repos/`, `board/projects.rs`, `recovery/cleanup.rs`,
   `otaq-view` `project_settings.rs`, `cleanup.rs`.
   Check: a test adds one repo to two projects, starts a ticket in each, and cleanup lists neither branch; the
   settings page shows the note.

<!-- tuq:plan:end -->
