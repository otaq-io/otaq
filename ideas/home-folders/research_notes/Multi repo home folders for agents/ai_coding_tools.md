# Multi-repository support in AI coding agents and assistants (as of late November 2026)

Research date: 2026-11-27. "Shipped" means a vendor doc or changelog says so. Forum posts, third-party tests and feature requests are labelled.

## Can one task/session read several repos? Change several repos? Default or extra flag?

### Takeaway
By late 2026 most cloud agents let one session clone several repos side by side: Claude Code on the web, Cursor cloud agents and automations, Copilot cloud-sandbox sessions, the current Codex cloud environments and Devin machine snapshots. Local CLIs and IDE agents work in one primary root, and other folders come in through a flag or a multi-root workspace (`--add-dir`, `--include-directories`, VS Code multi-root). Jules, Aider, Factory remote workspaces and Copilot's GitHub Actions sessions stay one repo per task. Multi-repo is always something you opt into.

### Cited Findings

**Claude Code (CLI, local)**
- The `--add-dir` flag "gives Claude access to additional directories outside your main working directory". This is an extra flag, not the default — [Claude Code memory docs](https://code.claude.com/docs/en/memory)
- A March 2026 feature request (#35362) asked for `claude --workspace /path/to/repo-a /path/to/repo-b` with "coordinated changes across multiple repositories". Its listed workarounds were separate sessions, worktrees (same repo only) and agent teams. A bot marked it as a duplicate of #23627 "[FEATURE] Multi-repository support for remote/web sessions", and it was closed on 2026-03-18 — [GitHub issue #35362](https://github.com/anthropics/claude-code/issues/35362)
- `claude --cloud` "works with a single repository at a time" — [Claude Code cloud docs](https://code.claude.com/docs/en/claude-code-on-the-web)

**Claude Code on the web / cloud sessions (research preview → GA plans)**
- "You can add multiple repositories to work across them in one session." Pre-fill URLs take `repositories`, a "Comma-separated list of `owner/repo` slugs to preselect". "Claude clones the repositories, runs your setup script if configured, and starts working. Each task gets its own session and its own branch" — [Claude Code web quickstart](https://code.claude.com/docs/en/web-quickstart)
- Third-party test (2026-09-28, Claude Code 2.1.278): repos are cloned side by side under `/home/user` (`/home/user/<repo-a>`, `/home/user/<repo-b>`) — [Classmethod: Connecting multiple repositories](https://dev.classmethod.jp/en/articles/claude-code-web-multiple-repositories/)
- Third-party test of 12 repos connected at once (title only seen; not read) — [Classmethod: 12 repositories](https://dev.classmethod.jp/en/articles/claude-code-web-twelve-repositories/)

**Claude Code Projects (public beta on Pro/Max/Ultra; not on Team/Enterprise yet)**
- A project is "one ongoing conversation where Claude coordinates a stream of related work". It starts a thread (usually a cloud session) for each task. Example use: "One goal across many repositories … Claude can run a thread per repository, each with its own pull request" — [Claude Code Projects docs](https://code.claude.com/docs/en/claude-projects)
- Repos added to the project are cloned by every thread. "A cloud thread whose task needs a repository the project doesn't have can add it to itself … The clone happens partway through the task, so that repository's `CLAUDE.md` wasn't there when the thread started." A thread can add repos only "from a GitHub owner the project already uses". Advice for many-repo work: "add the one or two repositories nearly every task touches and name the others in project instructions" — [Claude Code Projects docs](https://code.claude.com/docs/en/claude-projects)

**Cursor**
- Cursor 3.2 (changelog 2026-04-24): "A single agent session can now target a reusable workspace made of multiple folders" (multi-root workspaces in the Agents window) — [Cursor 3.2 changelog](https://www.cursor.com/changelog/04-24-26)
- 2026-05-13: "Cloud agents and automations now support multi-repo environments", building on multi-root workspaces. "You can configure a single environment with all the repositories an agent needs for its work, with re-use across sessions" — [Cursor blog: cloud agent development environments](https://cursor.com/blog/cloud-agent-development-environments); [Cursor changelog 05-13-26](https://cursor.com/changelog/05-13-26)
- Cursor staff (2026-09-29): on multi-repo runs "both checkouts live side by side under /agent/repos". There is no per-automation repo setting; the environment's repo list decides — [Cursor forum #173327](https://forum.cursor.com/t/automation-runs-ignore-the-secondary-repo-of-a-multi-repo-cloud-environment/173327)

**GitHub Copilot coding agent / cloud agent**
- GitHub Actions-based sessions: "Copilot can only make changes in the repository specified when you start a task" and "cannot make changes across multiple repositories in one run." Cloud sandbox sessions: "sessions that run in a cloud sandbox can work across multiple repositories" — [GitHub Docs: About coding agent](https://docs.github.com/en/copilot/concepts/agents/coding-agent/about-coding-agent)
- Cloud and local sandboxes entered public preview in June 2026. A search snippet of GitHub's docs says that when a session covers one or more repos, Copilot clones each into the sandbox — [GitHub changelog 2026-06-23](https://github.blog/changelog/2026-06-23-cloud-and-local-sandboxes-for-github-copilot-now-in-public-preview/); [About cloud sandboxes](https://docs.github.com/en/copilot/concepts/security-governance-and-network-settings/about-cloud-sandboxes)
- 2026-10-28 connected cloud experience: "Ask a question across multiple repositories in an organization". For a code change you "pick a repository". Chat sessions are "scoped to a single organization or your personal repositories by default". Repos can be attached as context via (+) or `@` — [GitHub changelog 2026-10-28](https://github.blog/changelog/2026-10-28-work-from-anywhere-with-a-new-connected-copilot-cloud-experience/)
- The GitHub Copilot app (desktop, 2026-06-02) directs agent sessions "across local repositories, git worktrees, and cloud sandboxes" (from a search snippet) — [GitHub blog: Copilot app](https://github.blog/2026-06-02-github-copilot-app-the-agent-native-desktop-experience/)
- Older community thread: Copilot coding agents are "sandboxed to a single repository" (likely from before cloud sandboxes) — [GitHub community #190627](https://github.com/orgs/community/discussions/190627)

**OpenAI Codex**
- CLI: `--add-dir` grants additional directories write access alongside the main workspace and can be repeated. The config equivalent is `writable_roots` under `sandbox_workspace_write` (needs `sandbox_mode = "workspace-write"`). This comes from a search summary of the official reference, not a full read — [Codex CLI reference](https://developers.openai.com/codex/cli/reference); [Codex config reference](https://developers.openai.com/codex/config-reference)
- Current cloud: environment setup lets you "Select repositories so Codex can work out what to install" (the mockup shows "4 repositories"). Tasks can start "without choosing a repository", and you can "ask Codex to check out any repository available to Codex through your connected GitHub or GitLab account" — [Codex cloud docs (learn.chatgpt.com)](https://learn.chatgpt.com/docs/cloud)
- Legacy Codex Cloud page assumes one repo: Codex "creates a container and checks out your repo at the selected branch or commit SHA" — [Codex legacy cloud environment](https://learn.chatgpt.com/docs/environments/cloud-environment)
- Forum request "[Codex] Connect Multiple Repo's To One Environment" was still unresolved in September 2025. Users pointed to Copilot as already having it — [OpenAI community thread](https://community.openai.com/t/codex-connect-multiple-repos-to-one-environment/1272748)

**Devin (Cognition)**
- Repos sit on the same machine snapshot under `~/repos/`. Adding or updating a repo updates the snapshot that sessions start from — [Cognition KB: multiple repos on same machine](https://knowledge.cognition.ai/articles/5095130098-projects-that-require-multiple-repos-to-be-on-the-same-machine)
- Repo setup supports bulk-cloning several repos — [Devin docs: new repo setup](https://docs.devin.ai/onboard-devin/new-repo-setup)
- Marketing lists "large scale, multi-repo migrations". The docs suggest launching many sessions in parallel for repetitive work ("each session runs independently on its own machine") — [Devin coding agent page](https://devin.ai/lp/coding-agent-v2); [Devin advanced capabilities](https://docs.devin.ai/work-with-devin/advanced-capabilities.md)

**Gemini CLI**
- `--include-directories` takes a comma-separated list at startup. `/directory add|show` (alias `/dir`) manages workspace directories mid-session, but `/directory add` is disabled under restrictive sandbox profiles — [Gemini CLI commands](https://geminicli.com/docs/reference/commands)
- The design (issue #1118) is a "virtual workspace" across locations, not a merged file system — [gemini-cli issue #1118](https://github.com/google-gemini/gemini-cli/issues/1118)

**Google Jules**
- One repo per task, chosen from a dropdown. Parallel tasks each run in their own VM — [Jules docs: tasks and repos](https://jules.google/docs/tasks-repos)
- Jules Tools CLI: `jules remote new --repo …`, one repo per session — [Google Developers Blog: Jules Tools](https://developers.googleblog.com/en/meet-jules-tools-a-command-line-companion-for-googles-async-coding-agent/)

**Aider**
- "Currently aider can only work with one repo at a time." Workarounds: `/read` files from repo-B as read-only, share `--show-repo-map` output, docs files or demo scripts between repos — [Aider FAQ](https://aider.chat/docs/faq.html)

**Cline**
- Works in VS Code multi-root workspaces: "can read files, write code, and run commands across all of them". Files can be referenced with `@workspace:path` (for example `@frontend:src/App.tsx`) — [Cline docs: multi-root workspace](https://docs.cline.bot/features/multiroot-workspace)
- A third-party guide says native multi-root arrived in July 2026 (not checked against an official source) — [Fast.io guide](https://fast.io/resources/cline-vs-code-multi-root-workspace-guide/)

**Augment Code**
- The VS Code context manager has "Add more..." under Source Folders to add other folders or repos to the workspace context. The docs describe indexing and sync state only; they don't say whether added folders can be edited — [Augment docs: workspace context](https://docs.augmentcode.com/setup-augment/workspace-context-vscode)

**Factory (Droids)**
- Remote workspaces are created per repository ("Create Workspace, then entering the repository"). Droid Computers are persistent machines used as session targets. The desktop app runs Droids "across multiple projects at once". The homepage claims help with "cross-repository changes" — [Factory remote workspaces](https://docs.factory.ai/user-guides/remote-workspaces/installation-and-usage); [Droid Computers](https://docs.factory.ai/cli/features/droid-computers.md); [Factory desktop](https://factory.ai/product/desktop); [factory.ai](https://factory.ai/)

**Windsurf**
- Multiple folders can be open in one workspace, and rules are discovered across them (see the next section) — [Windsurf Cascade memories/rules docs](https://docs.windsurf.com/windsurf/cascade/memories.md)

### Inferences
- The common cloud pattern is "environment = list of repos, cloned as sibling folders under one parent": `/home/user/<repo>` in Claude web, `/agent/repos/<repo>` in Cursor, `~/repos/<repo>` in Devin. This is effectively a "home folder" holding several repos, with the agent's working root above them.
- Local CLIs (Claude Code, Codex, Gemini) model it as one primary root plus extra roots. The primary root decides config and settings.
- Claude Code Projects is the only product found that pulls in repos lazily (a thread adds a repo to itself partway through). Its docs note the cost: instructions from a late-added repo are missing.

### Gaps
- OpenCode: no official doc found on extra directories or multi-repo sessions (only AGENTS.md rules).
- Roo Code: no official doc found on multi-root behaviour.
- Windsurf: no explicit doc found saying Cascade can edit across repos in a multi-folder workspace, beyond rules discovery.
- Amp (ampcode.com): no doc found on multi-repo sessions. Only AGENTS.md loading and thread search were found.
- Factory: no doc found confirming one Droid session spanning several repos in a remote workspace.
- Copilot Workspace (the 2024 technical preview): not researched. Its status (believed sunset in 2025) is unverified here.
- Copilot cloud sandbox: no exact repo limit per session found. The "within one organization" scope is a model paraphrase of the page, not a verbatim quote.
- Codex cloud: the docs show multi-repo environments but don't say how a task handles branches across them.

## How are memory/instruction files merged across repos (AGENTS.md, CLAUDE.md, rules)?

### Takeaway
There is no standard. Claude Code CLI skips CLAUDE.md in `--add-dir` folders unless an env var is set, but Claude web sets that var and Projects load every repo's CLAUDE.md. Cline reads rules only from the first workspace folder. Windsurf collects rules from every open folder. Gemini scans include directories. Codex's handling of added roots is unclear. Path-scoped rules and same-named skills are where tools disagree most.

### Cited Findings
- Claude Code CLI: "By default, CLAUDE.md files from these directories are not loaded." With `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1` it loads the added directory's `CLAUDE.md`, `.claude/CLAUDE.md`, `CLAUDE.local.md` and `.claude/rules/*.md`, "except rules that set a `paths` field" — [Claude Code memory docs](https://code.claude.com/docs/en/memory)
- Claude Code CLI: CLAUDE.md files above the working directory load at launch. Subdirectory CLAUDE.md files load "once Claude reads, writes, or edits another file in that subdirectory" — [Claude Code memory docs](https://code.claude.com/docs/en/memory)
- Claude Code reads `AGENTS.md` only when no `CLAUDE.md`/`CLAUDE.local.md` is in or above the working directory (needs v2.1.277+). Setting `claude-md-and-agents-md` loads both per directory — [Claude Code memory docs](https://code.claude.com/docs/en/memory)
- Claude web (third-party test, 2026-09-28): the root and `.claude/CLAUDE.md` of both repos loaded on the first response in either selection order, because the cloud environment sets `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1`. Skills from each repo's `.claude/skills/` were usable. For two same-named skills, the slash menu showed one entry and "the skill from the first-selected repository ran" — [Classmethod](https://dev.classmethod.jp/en/articles/claude-code-web-multiple-repositories/)
- Claude Code Projects: `CLAUDE.md`, `.claude/CLAUDE.md` and `.claude/rules/` at each repo root are "Loaded from every repository when the thread starts". Path-specific rules don't load at start. Skills, agents and commands load from every repo, but not the repos' `.mcp.json` servers or `.claude/settings.json` hooks, permission rules and `env`. Project-level instructions and project memory sit above the repos: "put instructions about a repository in its `CLAUDE.md` and notes about the project in project memory" — [Claude Code Projects docs](https://code.claude.com/docs/en/claude-projects)
- Claude cloud sessions: `.claude/settings.json` from the repo is used "In a session with one repository". Several-repo sessions have a separate settings resolution — [Claude Code cloud docs](https://code.claude.com/docs/en/claude-code-on-the-web)
- Cline: "Rules in other workspace folders are ignored". Cline rules, skills and `@git` mentions use only the primary (first) folder. Workaround: put rules in the primary folder or use global rules — [Cline docs: multi-root](https://docs.cline.bot/features/multiroot-workspace)
- Windsurf: current docs say `.windsurf/rules` are discovered throughout the workspace and subdirectories up to the git root, and that with multiple folders open rules are "deduplicated and displayed with the shortest relative path" — [Windsurf memories docs](https://docs.windsurf.com/windsurf/cascade/memories.md). The Wave 8 blog said "the union of all corresponding sets of Rules will be available" — [Devin/Windsurf Wave 8 blog](https://devin.ai/blog/windsurf-wave-8-cascade-customization-features). These are consistent (union, deduped), but the wording differs.
- Windsurf legacy: `.windsurfrules` from each workspace applied. Over 12,000 chars, global rules took priority over workspace rules — per search summary of [Windsurf docs](https://docs.windsurf.com/windsurf/memories)
- Gemini CLI: GEMINI.md loads from `~/.gemini/`, the project and its ancestors, and subdirectories. `context.includeDirectories` / include-directories are scanned when the setting is on. `/memory show` shows the combined context and `/memory refresh` reloads it — from search summaries of [geminicli.com docs](https://geminicli.com/docs/cli/commands) and a [Mintlify mirror](https://www.mintlify.com/google-gemini/gemini-cli/reference/gemini-md) (mirror, verify)
- Codex CLI: official docs say Codex walks up from the working directory to the project root for AGENTS.md — [Codex docs](https://developers.openai.com/codex/config-advanced.md). Third-party guides disagree. One says `--add-dir` roots load their own AGENTS.md — [D. Vaughan, May 2026](https://codex.danielvaughan.com/2026/05/10/codex-cli-multi-directory-workflows-add-dir-writable-roots-cross-repo-coordination/). Another says only the primary folder's config loads and discovery does not cascade across added roots — [D. Vaughan, Jul 2026](https://codex.danielvaughan.com/2026/07/24/codex-multi-folder-projects-primary-folder-writable-roots-cross-repo-workspace-configuration/). There is also an unverified 32 KiB cap on combined AGENTS.md.
- Amp: AGENTS.md in the working directory and parents up to `$HOME` always load. Subtree AGENTS.md loads "when the agent reads a file in the subtree". CLAUDE.md is used when there is no AGENTS.md. A workspace-admin "Global AGENTS.md" loads before personal and repo guidance — [Amp AGENTS.md docs](https://ampcode.com/docs/customize/agents-md)
- OpenCode: global file plus every AGENTS.md from the workspace directory up toward home. The first match wins per category (AGENTS.md over CLAUDE.md). An `instructions` glob array in `opencode.json` pulls in more files — [OpenCode rules docs](https://opencode.ai/docs/rules/)

### Inferences
- A "home folder above several repos" fits the ancestor-walk model in Claude Code, Amp and OpenCode: a CLAUDE.md/AGENTS.md in the parent folder loads for every repo below. Repos below load their own files lazily (Claude, Amp) or only at start.
- The weak points across tools are same-name collisions (skills, rules) and repo-local settings (permissions, hooks, MCP), which multi-repo sessions often drop.

### Gaps
- No tool documents how conflicting instructions from two repos are resolved, beyond Claude's "Claude may pick one arbitrarily" for contradictions in general.
- Cursor: no doc found on how `.cursor/rules` / AGENTS.md from secondary repos in a multi-root or multi-repo environment are merged.
- Devin knowledge: repo-scoped knowledge vs org knowledge in multi-repo sessions not researched in depth.

## Branches/worktrees/PRs: one PR per repo? Linked PRs? Tracked together?

### Takeaway
Everywhere it was checked, a multi-repo change produces independent PRs, one per repo, with no native cross-repo link. Copilot caps a task at one branch and one PR, even in multi-repo sandboxes. The only "tracked together" view found is Claude Code Projects' Overview pane, which lists each thread's PR by state.

### Cited Findings
- Claude web (third-party test, 2026-09-30, two repos): each repo got its own commit, push, Draft PR and Issue. The "PRs were independent, one per repository", with no combined PR and no cross-repo links — [Classmethod: multi-repo issues and PRs](https://dev.classmethod.jp/en/articles/claude-code-web-multi-repo-issues-prs/)
- Claude cloud: "Each task gets its own session and its own branch". You create a PR from the Changes card. Auto-fix watches a PR for CI failures and review comments (needs the Claude GitHub App) — [web quickstart](https://code.claude.com/docs/en/web-quickstart); [cloud docs](https://code.claude.com/docs/en/claude-code-on-the-web)
- Claude Projects: "A cloud thread works on its own branch and opens a pull request when the work calls for one". The Overview pane groups threads as Ready for review, Landing (approved or queued to merge) and Resolved. Thread PRs get auto-fix on — [Claude Code Projects docs](https://code.claude.com/docs/en/claude-projects)
- Claude local: subagents can be isolated in worktrees under `.claude/worktrees/` — [memory docs](https://code.claude.com/docs/en/memory)
- Copilot: "Copilot can only work on one branch at a time and can open one pull request per task", for both Actions and cloud-sandbox sessions — [GitHub Docs: About coding agent](https://docs.github.com/en/copilot/concepts/agents/coding-agent/about-coding-agent)
- Cursor 3.2: background tasks run on separate branches and can be moved "into your local foreground with one click". Neither the changelog nor the 2026-05 blog describes PR handling per repo — [Cursor 3.2 changelog](https://www.cursor.com/changelog/04-24-26); [Cursor blog](https://cursor.com/blog/cloud-agent-development-environments)
- Cursor forum request: worktrees for multi-project setups — [Cursor forum: Worktrees for multi projects?](https://forum.cursor.com/t/worktrees-for-multi-projects/160168.md)
- Devin: stacked PRs (an ordered series) are supported on GitHub.com only. Admins choose whether PRs open as Devin or as the user, and can let session participants have PRs opened as them — [Devin stacked PRs](https://docs.devin.ai/work-with-devin/stacked-prs.md); [Devin GitHub integration](https://docs.devin.ai/integrations/gh)
- Cline: VCS is detected per folder and "Cline tracks them independently". Checkpoints (a shadow git repo) are disabled in multi-root mode — [Cline docs](https://docs.cline.bot/features/multiroot-workspace)
- Warp "Factories" (a different product from Factory.ai) documents one PR per repo with a human-controlled merge order — [Warp docs: multi-repository factory](https://docs.warp.dev/factories/guides/multi-repository-factory/)
- Codex CLI forum request: review changes from multiple git repos/worktrees per project in the Review pane (not shipped as of that post) — [OpenAI community](https://community.openai.com/t/reviewing-changes-from-multiple-git-repos-worktrees-per-project/1384405)

### Inferences
- No product found ships a "linked PR set" (atomic or ordered merge across repos). Coordination is left to a parent conversation (Claude Projects) or to humans.
- Because Copilot allows one PR per task, a Copilot multi-repo sandbox is effectively "read many, PR one".

### Gaps
- Cursor and Codex multi-repo PR behaviour (one PR per repo? automatic?) is not documented in what was found.
- Devin: no doc confirming whether one session opens PRs in several repos.

## Cross-repo code search / indexing / org-wide context

### Takeaway
Org-wide context is mostly a separate index or "ask" product rather than the editing agent's workspace: Sourcegraph Deep Search/Cody, Devin DeepWiki/Ask Devin, the Augment Context Engine and Copilot's multi-repo Q&A. These are often exposed to other agents over MCP.

### Cited Findings
- Sourcegraph Cody Enterprise: multi-repo context, "search up to 10 repositories simultaneously" via @ → Remote Repositories. Cody Free and Pro were discontinued in July 2025, leaving Cody Enterprise-only, and individuals were pointed to Amp — [Cody Enterprise features](https://sourcegraph.com/docs/cody/enterprise/features); [a note from Dan](https://sourcegraph.com/blog/a-note-from-dan)
- Sourcegraph Deep Search is agentic code search with "Set scope" to a search context. It is exposed as an MCP endpoint `/.api/mcp/deepsearch` for agents like Amp, Claude Code and Cursor. The experimental API was deprecated in Sourcegraph 7.0 — [Deep Search docs](https://sourcegraph.com/docs/deep-search.md); [Deep Search API](https://sourcegraph.com/docs/deep-search/api)
- Amp spun out as Amp Inc. (Quinn Slack, Beyang Liu), separate from Sourcegraph — [a note from Dan](https://sourcegraph.com/blog/a-note-from-dan)
- Amp threads: the agent searches "your threads and your workspace members' shared threads", and threads can be referenced by URL or ID — [Amp threads docs](https://ampcode.com/docs/threads)
- Devin: DeepWiki is autogenerated when you connect repos, and Ask Devin uses it. `.devin/wiki.json` steers generation. The Devin MCP `ask_question` tool accepts questions about up to 10 repositories — [DeepWiki docs](https://docs.devin.ai/work-with-devin/deepwiki); [Ask Devin](https://docs.devin.ai/work-with-devin/ask-devin); [Devin MCP](https://docs.devin.ai/work-with-devin/devin-mcp.md)
- Augment: the Context Engine is exposed over MCP. "Remote mode" (hosted index across a team's repos) is recommended for cross-repo context; local mode indexes the working directory. Code Review has "Cross Repo Context" to declare external repos. Vendor claims of 400k+ files are unverified — [Augment Context Engine MCP blog](https://augmentcode.com/blog/context-engine-mcp-now-live); [Augment cross-repo context](https://docs.augmentcode.com/codereview/cross-repo-context); [Context engine](https://augmentcode.com/context-engine)
- Copilot: ask across multiple repos in an org (2026-10-28) — [GitHub changelog](https://github.blog/changelog/2026-10-28-work-from-anywhere-with-a-new-connected-copilot-cloud-experience/)
- Factory: "org- and user-level memory" that keeps context "without cloning your entire codebase" (GA announcement). Autowiki product page exists — [Factory GA](https://www.factory.ai/news/ga); [Factory Autowiki](https://factory.ai/product/autowiki)
- Windsurf: a global `~/.codeium/.codeiumignore` enforces ignore rules across all repos (enterprise) — per search summary of [Windsurf docs](https://docs.windsurf.com/windsurf/memories)

### Inferences
- The industry splits "knowing about many repos" (indexes, wikis, MCP search) from "editing many repos" (workspace clones). A tool can offer org-wide reading without multi-repo writing (Copilot chat, Cody, Devin MCP).

### Gaps
- Cursor: no org-wide cross-repo index found beyond the multi-repo environments.
- Limits on index size and freshness for DeepWiki/Augment were not verified independently.

## Known limitations users report

### Takeaway
Reported pain points: multi-repo support that works on one surface but not another (Cursor Linear/Slack triggers vs the API), single-repo CLI handoffs (`claude --cloud`), instruction and rule loading only from the primary root, lost features in multi-root mode (Cline checkpoints), skill-name collisions, and missing settings and permissions from secondary repos.

### Cited Findings
- Cursor: a Slack-triggered automation on a multi-repo environment got only the primary repo; the GitHub token lacked access to the secondary repo. It was later fixed by recreating the automation (2026-09-29 to 10-01) — [Cursor forum #173327](https://forum.cursor.com/t/automation-runs-ignore-the-secondary-repo-of-a-multi-repo-cloud-environment/173327)
- Cursor: the Linear integration creates a new single-repo environment instead of using the prepared multi-repo one. Assigning an issue to @Cursor runs against one repo — [Cursor forum #171012](https://forum.cursor.com/t/linear-integration-creates-new-single-repo-environment-instead-of-using-prepared-multi-repo-environment/171012.md); [Cursor forum #163446](https://forum.cursor.com/t/use-multirepo-workspace-when-triggered-from-linear/163446)
- Cursor: "Can't setup a multi-repo Cloud Agent environment"; requests to add multiple repos to a new agent in the IDE; a multi-repo diff UI broken in v3; git in multi-root repos not recognised — [#160755](https://forum.cursor.com/t/cant-setup-a-multi-repo-cloud-agent-environment/160755); [#159403](https://forum.cursor.com/t/allow-adding-multiple-repos-to-a-new-agent/159403); [#156886](https://forum.cursor.com/t/multi-repo-diff-ui-broken-in-v3/156886.md); [#163104](https://forum.cursor.com/t/git-in-multi-root-repos-are-not-recognising/163104/5.md)
- Cursor: automations asked to support "Home" and multi-repo workspaces at parity with the Agent window — [Cursor forum #160404](https://forum.cursor.com/t/cursor-automations-support-home-and-multi-repo-workspaces-parity-with-the-agent-window/160404)
- Claude Code: the CLI `--cloud` is single-repo. The CLI doesn't load add-dir CLAUDE.md by default. Projects threads need the Claude GitHub App on each repo and can't self-add repos from a new GitHub owner. Late-added repos miss their CLAUDE.md — [cloud docs](https://code.claude.com/docs/en/claude-code-on-the-web); [memory docs](https://code.claude.com/docs/en/memory); [Projects docs](https://code.claude.com/docs/en/claude-projects)
- Claude web: same-named skills across repos collapse to one (first-selected wins, tested once) — [Classmethod](https://dev.classmethod.jp/en/articles/claude-code-web-multiple-repositories/)
- Cline: checkpoints are disabled, and rules, skills and `@git` work only from the primary folder — [Cline docs](https://docs.cline.bot/features/multiroot-workspace)
- Gemini CLI: `/directory add` is disabled in restrictive sandbox profiles — [Gemini CLI commands](https://geminicli.com/docs/reference/commands)
- Codex: `.git` and `.codex` stay read-only even under writable roots (third-party claim) — [D. Vaughan](https://codex.danielvaughan.com/2026/06/01/codex-cli-context-scoping-codexignore-file-references-permission-profiles-workspace-control/)
- Copilot: org owners must enable the Cloud Sandbox policy, and billing for sandbox usage starts November 2026 from the Actions entitlement (search summary) — [GitHub changelog 2026-06-23](https://github.blog/changelog/2026-06-23-cloud-and-local-sandboxes-for-github-copilot-now-in-public-preview/)

### Inferences
- Multi-repo support usually lands first in one surface (an interactive cloud session or the Agent window) and reaches triggers, integrations and CLI handoffs months later.
- Tools treat the first or primary repo as special for config. A neutral parent "home" folder avoids that asymmetry, and Claude Projects' project-level instructions and memory are an explicit version of it.

### Gaps
- No reliable user reports found for Devin, Factory, Jules, OpenCode or Amp multi-repo limitations specifically.
- Hacker News and Reddit discussions were not searched.
