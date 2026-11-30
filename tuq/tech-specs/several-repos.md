# Tech spec · several-repos

- **Date:** 2026-11-28
- **Decisions:** 121, 122, 123, 124, 127, 128, 129, 130, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141

## How it is used

```rust
// A project is a list of repos; a one-repo project is a list of one (121)
let repos = board.repos(project_id)?;            // [Repo { id, name: "backend", path, base_branch, home: false, settings }]
let shop  = board.add_repo(project_id, path)?;   // AlreadyInThisProject | NotAGitRepo | Added(Repo) — another project is fine (138)
board.remove_repo(repo_id)?;                     // ChangedBy(["SHOP-40", "SHOP-42"]) | Removed (133)

// A ticket's folder holds a worktree per repo; the agent starts at its root (121, 130)
let room = ticket_room(&ticket)?;                // Room { root, repos: [RoomRepo { repo, worktree, branch, base_sha }] }
room.changed()?;                                 // repos with commits beyond base or uncommitted files (123)

// Delivery: prepare every changed repo, then move every target, or none (136)
match review.deliver(ticket_id).await? {
    Delivery::Landed { repos } => …,             // all at once
    Delivery::Refused { repo, why } => …,        // nothing landed: conflict / failed check → agent; else Needs you
    Delivery::PartlyLanded { left } => …,        // rare: a target moved between prepare and land → Retry
}
```

```sh
# What a session runs that Otaq added (one hook, every repo's own hooks behind it; 139)
otaq hook-dispatch --tool claude PreToolUse      # reads the payload, runs backend/.claude/settings.json's hooks in backend/
# How a delivery agent reports each repo's PR (128, 136)
otaq pr opened https://github.com/shop/backend/pull/12 --repo backend
```

## How it is built

**Repos become rows.** Today a project is one repo by schema (`projects.repo_path UNIQUE`, `store/projects.rs`) and a
ticket's git state is single columns (`branch_name`, `worktree_path`, `base_sha`, `pr_url`… on `tickets`). A migration
adds `project_repos` (project, name, path, base branch, home flag, the repo's own settings) and `ticket_repos`
(ticket, repo, branch, worktree, base branch and base commit, review/approved heads, merge commit, PR url/number/state,
landed), moves every existing project and ticket into one row each, and drops the old columns. A new `repos` module in
otaq-core owns both tables; nothing else reads or writes them. Git is already repo-parameterised (`Git` takes a `cwd`
on every call), so the change is in the callers that today read `project.repo_path`: about 40 files, listed by the
`repo_path` field going away, so the compiler finds them.

**A ticket gets a room.** `start/worktree.rs` already makes one worktree from `(git, repo, …)`; the start makes one per
repo, every repo, on the ticket's branch `otaq/<KEY>` from that repo's base (130). The room's root is
`<data>/rooms/<PROJECT>/<KEY>/`: with a home, the home's worktree is the root and each repo's worktree sits at its path
inside it (the home ignores them); without one, a plain folder with a worktree per repo by name. A one-repo project
keeps today's `wt/<repo>/<KEY>` worktree as its root, so its agents start exactly where they do now. Env files, warm
build seeding and setup run per repo in its worktree (137); resources run once, in the repo the project picked. Helpers
get a room of their own (`<KEY>.<n>`) shaped the same (122). Apps run in their repo's worktree; ports stay keyed by app
name, which is unique across the project. The ticket lists the repos it changed by asking `repos` (123); nothing stores
"changed".

**Sessions start at the room's root, and Otaq adds each repo's config.** Every role already goes through
`Adapters::launch`, so the room's root becomes `LaunchRequest.cwd`, and a new `repo_config` part turns the room into
per-tool launch additions, the way the probe (`ideas/home-folders/repo-config-orchestration-probe.md`) found works:
- **MCP servers (140):** read in place from each repo's file for that tool (`.mcp.json`, `.codex/config.toml`,
  `opencode.json`), renamed `<repo>-<name>`, started in the repo: Claude Code `--mcp-config` through `otaq run-in
  <dir>` (it ignores `cwd`), Codex `-c mcp_servers.<n>.cwd` plus an approval mode, Copilot `--additional-mcp-config`
  with `cwd`, OpenCode `mcp.<n>.cwd` in the config content it already passes. Servers switched off in a repo's
  settings are left out.
- **Hooks (139):** one dispatcher hook in Otaq's own plugin, already installed and (for Codex) trusted. It calls a new
  `otaq hook-dispatch`, which asks the service for the ticket's repo map, finds the repo of each touched file (shell
  commands: every repo), runs that repo's own hooks for the event from its own file, with cwd and
  `CLAUDE_PROJECT_DIR` set to the repo, and passes their output and exit code back. For OpenCode the plugin's
  `tool.hook("execute.before")` does the same and imports repo plugins with scoped hooks.
- **Skills and instructions (135, 121):** `otaq prime` gets a Repos section beside its Instructions, in all
  renderers (ticket, validator, project agent, helper): each repo, its folder, "read <repo>/AGENTS.md before changing
  it", and its skills from the skill finder (`skills/found.rs` `read_folder` per project folder) with name,
  description and path. A flow stage's `<repo>:<skill>` resolves to that file.
The home's own config loads as the tool loads it, because the root is the home. A one-repo project adds none of this.

**Delivery prepares every repo, then moves every target.** `Git::local_merge` (`git/merge.rs`) is split in two at its
last step: `prepare` (refusals, update the ticket branch, squash in scratch, hooks, merge check) returns a prepared
commit, and `land` moves the target (fast-forward in the user's checkout, else `update-ref` with the old value). The
review runs `prepare` for every changed repo, and only when all are ready runs `land` for each. Scratch becomes a room
too (`<data>/scratch/<PROJECT>/`): changed repos at their prepared commit, unchanged repos at their target's latest,
so each repo's merge check sees every repo's latest (137); it is due when any repo's target moved since the ticket
started. A refusal maps onto today's paths: conflict or failed check → the agent; diverged base, dirty checkout,
refusing hook → Needs you + Retry. A `land` that fails after others landed records the landed repos and stops with
Needs you; Retry runs prepare and land for what's left. PRs: the delivery agent's skill opens one PR per changed repo
and reports each with `--repo`; a home without a remote takes the local path (134). Mark merged / closed are per
repo; the ticket ends when all are marked, with a new outcome `PartlyMerged`. Follow up files a ticket whose one repo
starts from the closed PR's branch (base per repo), carrying the PR link and comments read through `pr_feedback`.

**The home and the guide (134).** A `home` part checks whether the repos share a folder of their own, makes that
folder a git repo with Otaq's index block in `AGENTS.md`, `CLAUDE.md` (`@AGENTS.md`) and the `.gitignore`, and rewrites
the block when repos are added, removed or renamed. It is the only writer of that block.

**Views.** `ProjectInfo` and `Ticket` carry `repos` lists in place of the single path/branch fields (protocol version
bump, since the desktop app and CLI ship with the service). Diff and Files requests take a repo. The desktop's view
models build the Repos section, grouped Changes, the Files tree with repos at the top, the repos chip, the per-repo
settings pages (`ProjectSection::Repo(id)`), the guide sheet and the PR rows; a project with one repo gets today's
views.

## What changes

```text
store migration [new] --> project_repos, ticket_repos [new]; projects/tickets single git columns [dropped]
repos [new] --> store
start/sequence [changed] --> room [new] --> start/worktree, warm, ticket_env (per repo) [changed]
helpers/start [changed] --> room
adapters.launch [changed] --> repo_config [new] --> per-tool launch (claude, codex, copilot, opencode) [changed]
otaq hook-dispatch [new, otaq-cli] --> service repo map [new request] ; plugin hooks.json / index.js [changed]
otaq prime [changed] --> repos, skills/found.rs
review deliver [changed] --> git/merge prepare + land [changed] --> scratch room [changed], merge_check [changed]
pr/commands, review/pr_state [changed] --> repos (per-repo PR state) ; follow-up [new] --> pr/comments
home [new] --> repos ; board/projects add/remove [changed] --> repos, home
diff, files, project_files [changed] --> repos
protocol [changed] --> otaq-desktop api + otaq-view view models [changed] --> ui screens [changed]
```

| Part | Where | New / changed | What it does |
| --- | --- | --- | --- |
| migration | `otaq-core/migrations/0129_project_repos.sql` + Rust step in `store/mod.rs` | new | creates the two tables, moves every project and ticket into one row each, drops the old columns, splits settings |
| repos | `otaq-core/src/repos/` | new | owns `project_repos` and `ticket_repos`: add, remove (refusal), list, per-repo settings, changed repos |
| room | `otaq-core/src/repos/room.rs` | new | the ticket's (and helper's, and scratch's) folder layout and its worktrees |
| start | `start/sequence.rs`, `start/worktree.rs`, `start/setup.rs` | changed | worktree, env files, seeding, setup per repo |
| warm | `warm/` | changed | stock keyed by project and repo (`warm/<PROJECT>/<repo>`) |
| repo_config | `otaq-core/src/repos/config.rs` | new | reads each repo's MCP servers and hooks per tool, in place; builds launch additions |
| adapters | `agent_tools/{claude,codex,copilot,opencode}/launch.rs` | changed | root cwd, MCP flags/config, dispatcher hook |
| plugin | `plugin/*/hooks*`, `plugin/opencode/index.js` | changed | the dispatcher hook per tool |
| hook-dispatch | `otaq-cli/src/hook_dispatch.rs` | new | runs a repo's hooks for one event and relays their result |
| prime | `otaq-cli/src/prime.rs`, `helpers/prime.rs`, `project_agents/prime.rs` | changed | Repos section; the starting-folder line (141) |
| delivery | `git/merge.rs`, `review/mod.rs`, `review/delivery.rs`, `review/merge_check.rs` | changed | prepare/land across repos, scratch room, wider merge check trigger |
| PRs | `pr/commands.rs`, `pr/service.rs`, `review/pr_state.rs`, `domain/outcome.rs` | changed | PR per repo, marks per repo, `PartlyMerged`, follow-up |
| home | `otaq-core/src/repos/home.rs` | new | shared-folder check, makes the home, keeps the index block |
| views | `board/{diff,files,project_files,snapshot}.rs`, `protocol.rs`, `otaq-desktop/src/api/*`, `otaq-view/src/view_models/*`, `ui/src/screens/*` | changed | per-repo data and the frames of `ideas/home-folders/DESIGN-AGENT-FOLLOWUP-*` |

## Architecture decisions

### 1. Repos in their own tables, owned by one module

`project_repos` and `ticket_repos`, with every existing project and ticket migrated to one row, and the old single
columns dropped. One-repo projects run the same code as several-repo ones. Considered: a list in `settings_json` plus
keeping `tickets.branch_name` etc. for the first repo (Superset's draft mirrors its primary repo into the old
columns). Lost: two writers of one state, and every caller left on the old columns would silently ignore the other
repos; dropping the columns makes the compiler list them.

### 2. One room per ticket, every repo checked out on the ticket's branch

At start, every repo gets a worktree on `otaq/<KEY>` from its base, so the agent sees every repo at base (130) and can
commit anywhere (123). "Changed" is derived from git (commits beyond the base, or uncommitted files), never stored.
Considered: detached worktrees promoted to a branch on first change (the research report's lazy idea). Lost: agents
committing on a detached HEAD is untested and each tool would need watching for it; a branch per repo is one ref and
cheap, and unused ones are deleted at cleanup.

### 3. A one-repo project's room is today's worktree

So its agents start in the repo, its tools load the repo's config natively, and none of the additions in 4–5 apply.
Considered: always a room folder above the worktrees. Lost: every existing user's sessions would move a folder up and
lose their repo's hooks, skills and MCP servers unless the dispatcher works perfectly on day one.

### 4. Each repo's MCP servers and hooks are added at launch, read in place

`repo_config` reads the repos' own files at launch (MCP) and at each hook event (hooks), per tool, as the probe found
works in all four tools; Otaq copies nothing (the 2026-11-05 agreement). Hooks go through one dispatcher in Otaq's
plugin, so Codex's trust covers it as it covers Otaq's other hooks. Considered: `--add-dir` per repo. Lost: it brings
no instructions, loses same-named skills, and in Copilot fires every repo's hooks on every tool use. Considered for
hooks: extending the observe-only `otaq hook`. Lost: that command must never block a session; the dispatcher must
block and relay, so it is a separate command.

### 5. Skills are listed in the prompt, not loaded

`otaq prime` lists each repo's skills by repo, name, description and path, in every renderer, for all four tools
(135). Considered: per-repo plugin folders with links (Claude Code, Copilot) and OpenCode's `skill.transform`. Lost:
Codex can't do it at all, and links are files Otaq makes per machine (the reason 134 dropped them).

### 6. Delivery is prepare-all, then land-all

`local_merge` splits into `prepare` and `land`; `land` runs only when every changed repo prepared. Everything that can
refuse runs in `prepare`, so a partial landing needs a target to move in the seconds between (136's "rare"). The
ticket-branch update inside `prepare` stays as today: it moves only the ticket's own branch. Considered: the
research report's journal with rollback of landed repos. Lost: 136 keeps landed repos landed, and rolling back a ref
the user may already have pulled is worse than finishing with Retry.

### 7. Scratch is a room, and the merge check sees every repo's latest

The merge check of a changed repo runs in its scratch worktree inside a scratch room where the other changed repos
are at their prepared commits and unchanged repos at their target's latest, due when any repo's target moved since the
ticket started (137). Considered: a separate project-wide check. Turned down in 137.

### 8. The delivery agent opens the PRs, one per repo

As today, Otaq doesn't open PRs: the `open-pr` skill is told the changed repos and reports each PR with `otaq pr
opened <url> --repo <name>`. The provider is detected per repo from its own `origin`. A home without a remote is
landed by the local path in the same Approve (134).

### 9. The protocol carries repo lists, with a version bump

`ProjectInfo.repos` and `Ticket.repos` replace the single path and branch fields; requests that read one repo's files
take a repo id. Considered: new optional fields beside the old ones (no bump). Lost: the old fields would become the
"first repo" mirror of decision 1.

### 10. The home's index block has one writer

`repos/home.rs` makes the home and rewrites the marked block on every repo change; nothing else edits `AGENTS.md`.

## Testing

- **Core integration (`tests/suite/`):** `TempRepos` with several repos per project: migration of a one-repo database
  (every row moves, nothing else changes), start makes a room with every repo, changed repos, removal refusal, a repo
  in two projects, the home and its index block, files outside every repo.
- **Delivery:** all land; a conflict in the second repo lands nothing; a failed merge check sees another repo's latest;
  a target moved between prepare and land (injected) gives PartlyLanded and Retry lands the rest; PRs per repo, marks,
  PartlyMerged, follow-up ticket.
- **Launch:** each adapter's flags for a room (unit, as the adapters' tests do today); `hook-dispatch` with stand-in
  repo hooks (exit codes, output, the repo chosen per file, every repo for shell); the stand-in tools in
  `common/stand_in.rs` started at a room's root.
- **Real tools:** the probe's cases as a scripted check in the Windows VM and on macOS for each tool: a repo's MCP
  server answers from its folder, a file edit runs only its repo's hook, a listed skill is read.
- **Views:** view-model unit tests and `*.page.test.ts` for the frames; the existing one-repo tests must pass
  unchanged.

## Risks

- **The migration** rebuilds `tickets` and `projects`; it runs after the existing backup (`otaq.db.before-<ver>`) and
  must keep every running ticket's worktree path working.
- **Hooks Otaq runs:** the dispatcher runs repo hooks that a tool would run only for a trusted folder (Codex, Copilot).
  It runs a repo's hooks only when that repo's folder is trusted in that tool (Otaq records trust for project repos
  today).
- **Hook latency:** every tool use waits for the dispatcher; it must not start the service or read files it doesn't
  need (repo map cached per session).
- **Disk and time:** every repo is checked out and set up for every ticket (137); warm builds per repo carry most of
  the cost.
- **Wrong-folder git:** an agent at a room's root without a home is in no repo; the Repos section tells it to run git
  inside a repo.
- **Codex at a non-git root** needs `--skip-git-repo-check` (codex-windows-probe); with a home the root is a repo.

## Open product points

- A ticket that starts from another branch (hotfixes, 130): the base is per repo, so the design allows it; not built.
