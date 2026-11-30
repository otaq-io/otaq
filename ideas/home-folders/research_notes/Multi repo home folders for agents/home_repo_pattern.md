# The home repo / meta-repo / umbrella-folder pattern for multi-repo agent work

Research date: 2026-11-27. Most sources are practitioner blog posts from 2025-2026. Where a post gives no year (some dev.to posts show only month and day), that is noted. "Ships" means documented behaviour of a tool. "Practice" means advice from individuals.

## Names, origins and who popularized it

### Takeaway
The community has no single name. "Home repo" (Matt Pocock / AI Hero, Nov 2026) is the newest and most widely shared label, and it openly absorbs the older "meta-repo" and "agent repo". Other names in use are "repo-of-repos", "Spine", "team-meta" and "workspace root". The earliest record I found is a July 2025 Hacker News comment describing a parent folder of role-named repos with linked Claude files. The pattern was written up repeatedly from January 2026 onward.

### Cited Findings
- **Earliest record I found (July 21, 2025).** A Hacker News comment by csomar on the Conductor "Show HN" says to "Place all your repos inside a parent directory and name them accordingly (frontend, backend, devops, etc.)", give each repo its own Claude file, and give the parent a Claude file that links them. A reply (jerezzprime) says this works with plain Claude Code but not with multiplexing tools such as Codex, Cursor Background Agents and Conductor. Another reply (rfoo) says "The problem is worktrees in this case." — [HN](https://news.ycombinator.com/item?id=44631694)
- **"Spine pattern" (Titus Soporan, Jan 26, 2026).** He calls it "a lightweight meta-repository that sits above your actual codebases". It is operator-level tooling, and the code repos don't know it exists. — [tsoporan.com](https://tsoporan.com/blog/spine-pattern-multi-repo-ai-development/)
- **"Agents meta-repo" (blog.rubbad.uk / seylox, Mar 5, 2026).** It uses one meta-repo per product line. A root AGENTS.md at the workspace root "acts as a router: it points agents to the correct product-line meta-repo based on the task at hand." — [blog.rubbad.uk](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html); router wording quoted via [search snippet of the same post](https://seylox.github.io/2026/03/05/blog-agents-meta-repo-pattern.html)
- **"Repo-of-Repos" (Rafferty Uy, May 2, 2026).** The workspace is named "Tony", and there is a GitHub template. — [raffertyuy.com](https://raffertyuy.com/raztype/repo-of-repos-pattern/), [GitHub template](https://github.com/raffertyuy/repo-of-repos)
- **"The Meta Repo: The AI Map of Your Codebase" (Brian Sokol, June 1, 2026).** He calls it "a dedicated repository that acts as the AI context layer for your entire project". — [Substack](https://bsokol.substack.com/p/the-meta-repo-the-ai-map-of-your)
- **"team-meta", a sibling meta-repo (binith, dev.to, Oct 31; year not shown).** — [dev.to](https://dev.to/binith_70ad15e12e961ea7d4/how-to-use-ai-coding-agents-across-multiple-repositories-without-a-monorepo-migration-3g8l)
- **"Workspace root" (Ahsan Ali, dev.to, Oct 5; year not shown).** A small git repo holds seven product repos. — [dev.to](https://dev.to/ahsanalidotme/running-a-multi-repo-product-with-parallel-ai-agents-claude-code-2ab4)
- **"Home Repo" (AI Hero / Matt Pocock, page updated 2026-11-12).** Definition: "one git repository that holds your skills, AGENTS.md, and shared docs. You run your agent in it, and its AGENTS.md points to your other repos." Scale guidance: about 20 repos is fine; around 400 repos, use "progressive disclosure: one file per business area"; at thousands of repos, use a skills marketplace. Team use: the Home Repo is the shared artifact. In a "software factory", the Home Repo goes into the sandbox and clones other repos as needed. — [aihero.dev/the-home-repo-pattern](https://aihero.dev/the-home-repo-pattern)
- **Naming.** The AI Hero glossary lists "agent repo" and "meta-repo" as older names to avoid, according to a search snippet. The glossary URL returned 404 when I fetched it. — [aihero glossary (search snippet)](https://www.aihero.dev/ai-coding-dictionary/home-repo)
- **Related release.** Pocock published `mattpocock/skills` around Nov 8, 2026. This comes from a secondary aggregator only. — [aitoolly](https://aitoolly.com/ai-news/article/2026-11-10-matt-pocock-releases-open-source-skills-repository-for-ai-agents-directly-from-personal-configuratio)
- **"How I Work with AI Agents Across Multiple Repos" (Andrea Bizzotto, Nov 12, 2026).** It uses the "home repo" term for the same pattern. — [codewithandrea.com](https://codewithandrea.com/articles/ai-agents-multiple-repos/)
- **Other terms seen.** "View Directory" (Gabriel Menezes / ivar, a vendor post) — [dev.to](https://dev.to/mnzs/the-context-problem-nobody-solved-ai-agents-across-multiple-repos-4533). "AI workspace" — [MichaelYochpaz/ai-workspace-template](https://github.com/MichaelYochpaz/ai-workspace-template). "Multi-repo AI agent workspace" — [Gotop1711](https://github.com/Gotop1711/multi-repos-ai-agent-workspace).

### Inferences
- "Home repo" is now the most likely label to stick, because of Pocock's reach and the Nov 2026 timing of his and Bizzotto's posts. "Meta-repo" is the most common term in the 2026 posts before that.
- "Router repo" appears only as a description of the root AGENTS.md (the rubbad post), not as the name of the pattern. "Context repo" and "docs hub" did not show up as established names.

### Gaps
- I could not confirm who first used "meta-repo" for agent context, or the first published date of Pocock's post (the page shows only updatedAt 2026-11-12).
- I did not find primary Reddit or X threads (searches returned none). The HN comment is the only discussion-forum evidence.

## Concrete layouts and routing files

### Takeaway
There are three layouts. The dominant one is (a): the parent is a thin git repo with an allowlist `.gitignore` that tracks only the index, docs and agent config, while the child repos are plain clones, often recreated by a `clone-repos.sh`/`setup.sh` script and sometimes described in a `repos.yaml` manifest. The others are (b) a meta-repo kept as a sibling of the code repos rather than as their parent, and (c) git submodules, which most authors reject. The routing file is a short list of repos, each with a path, a purpose, a clone URL and a "read its AGENTS.md first" rule. Claude-specific setups add `@path` imports.

### Cited Findings
**Thin git parent with an allowlist .gitignore**
- Bizzotto's home folder `~/work/codewithandrea` is itself a git repo. Its `.gitignore` is:
  ```
  /*
  !CLAUDE.md
  !AGENTS.md
  !.gitignore
  ```
  A `clone-repos.sh` script with one line per repo rebuilds the folder on a new machine. `ln -s AGENTS.md CLAUDE.md` makes both agents read one index. Each index entry gives a path, a nickname and a rule, for example "Create meta skills here, never in the ACT repo." — [codewithandrea](https://codewithandrea.com/articles/ai-agents-multiple-repos/)
- Ahsan Ali's workspace root tracks only `CLAUDE.md`, `contracts/`, `.claude/` (agents, hooks, settings) and `clone-all.sh`. He uses an allowlist `.gitignore` "so a product repo can't be committed by accident" and explicitly avoids submodules. Each repo's CLAUDE.md ends with "Shared rules live in the workspace root ../CLAUDE.md." — [dev.to](https://dev.to/ahsanalidotme/running-a-multi-repo-product-with-parallel-ai-agents-claude-code-2ab4)
- Sokol's layout:
  ```
  my-meta-repo/
  ├── CLAUDE.md          # references all repo context files
  ├── setup.sh           # clones all repos into repos/
  ├── repos/             # gitignored: frontend/ backend/ contracts/ infra/
  └── specs/feature-name/{requirements,design,tasks}.md + repos/ (feature worktrees, gitignored)
  ```
  The root CLAUDE.md lists each repo with `@repos/<name>/CLAUDE.md`. — [Substack](https://bsokol.substack.com/p/the-meta-repo-the-ai-map-of-your)
- Soporan's Spine: `spine/CLAUDE.md`, `_docs/`, `_tasks/{active,backlog,completed}/`, and `project-a/`, `project-b/` as separate git repos inside it. — [tsoporan](https://tsoporan.com/blog/spine-pattern-multi-repo-ai-development/)
- Rafferty Uy's repo-of-repos: workspace `CLAUDE.md`, `.claude/` and `.github/` agents and skills, `_plans/`, `docs/`, MCP config, and `repos/` with `repos.yaml` (manifest) and `repos.md` (auto-generated descriptions). Each inner folder is a separate clone with its own origin. — [raffertyuy.com](https://raffertyuy.com/raztype/repo-of-repos-pattern/). In the template, CLAUDE.md is a "One-line pointer: @AGENTS.md" and the manifest lives at `.agents/repos.yaml`. — [GitHub](https://github.com/raffertyuy/repo-of-repos)
- The rubbad meta-repo: `AGENTS.md`, `repos.yaml` (path, languages, build system, build and test commands, version files, CI project, submodules), `structure/` (dependency graph), `conventions/` (commits, branching, release notes), `workflows/` (cross-repo changes, releases, CI analysis), `scripts/`, `active-work/` (EPIC-001.md) and `archive/`. — [blog.rubbad.uk](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html)
- Gotop1711 template: child repos are "gitignored clones under projects/", with a "fleet manifest with per-repo access" and a "signature gate before any child is written", plus a `workspace.sh`. — [GitHub (search snippet)](https://github.com/Gotop1711/multi-repos-ai-agent-workspace)

**Sibling meta-repo (not a parent)**
- binith's layout `payments-squad/{team-meta/, web-checkout/, billing-service/}`. `team-meta/` holds `AGENTS.md`, `repos.yaml`, `decisions/` (cross-repo ADRs) and `planning/epics/`. In a single service repo the agent attaches it with `/add-dir ../team-meta`. — [dev.to](https://dev.to/binith_70ad15e12e961ea7d4/how-to-use-ai-coding-agents-across-multiple-repositories-without-a-monorepo-migration-3g8l)

**Submodules**
- MichaelYochpaz/ai-workspace-template: repos "live as git submodules in one workspace" (`git submodule add <url> repositories/<name>`). It contains `agent-docs/`, `skills/`, `commands/`, and per-tool dirs (`.claude .codex .cursor .gemini .opencode`). Skills are distributed to each tool through `ai-workspace.toml`. The repo was archived Sep 23, 2026. — [GitHub](https://github.com/MichaelYochpaz/ai-workspace-template)
- Against submodules: "detached HEAD" and branch misalignment — [mnzs](https://dev.to/mnzs/the-context-problem-nobody-solved-ai-agents-across-multiple-repos-4533), [binith](https://dev.to/binith_70ad15e12e961ea7d4/how-to-use-ai-coding-agents-across-multiple-repositories-without-a-monorepo-migration-3g8l)

**Routing-file snippets**
- AI Hero pointer format: "<name> (<what it is>): <local path>. Clone from <remote> if missing." Example: "Payments API: ~/repos/acme/payments-api. Read its AGENTS.md before changing it." — [aihero](https://aihero.dev/the-home-repo-pattern)
- The rubbad AGENTS.md contains a repository map (path, purpose, languages, build system), quick-reference conventions, links to deeper docs, and a "living document" contract ("Verify, Update, Suggest"). — [blog.rubbad.uk](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html)

**What the tools ship (loading behaviour)**
- **Claude Code** loads CLAUDE.md from the working directory and every parent directory at launch, and loads subdirectory files on demand. That is why a parent-folder CLAUDE.md works whether you start in the parent or in a child. — [Claude Code docs: large codebases](https://code.claude.com/docs/en/large-codebases)
- **Claude Code `--add-dir`/`/add-dir`** gives edit access to another checkout. It loads that directory's skills, but loads its CLAUDE.md and rules only with `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1`. The `additionalDirectories` setting never loads either. Project `.claude/settings.json` is not inherited from parent directories. — [Claude Code docs](https://code.claude.com/docs/en/large-codebases). Boris Cherny (Claude Code lead) recommends `--add-dir` / `additionalDirectories` for multi-repo work. — [Threads](https://www.threads.com/@boris_cherny/post/DWfjvGZFH8b/use-add-dir-to-give-claude-access-to-more-folders-when-working-across-multiple)
- **Claude Code on the web** clones several repos side by side under `/home/user`. That environment presets `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1`, so every repo's CLAUDE.md loads. Skills with the same name in two repos collapse into one entry, and which one runs is unpredictable (Classmethod test, Sep 28, 2026). — [classmethod](https://dev.classmethod.jp/en/articles/claude-code-web-multiple-repositories/)
- **Claude Code reading AGENTS.md** is reported to happen only as a fallback when there is no CLAUDE.md, with a `/config` "Project instructions" option to read both. This comes from blog posts, so verify it. — [dev.to (gabrielanhaia)](https://dev.to/gabrielanhaia/one-repo-two-rulebooks-nested-agentsmd-for-codex-subfolder-claudemd-for-claude-code-505k), [dev.to (valyuai)](https://dev.to/valyuai/claude-code-now-supports-agentsmd-natively-heres-how-it-actually-works-5nl)
- **Codex** walks from the project root ("typically the Git root") down to the cwd. It reads at most one file per directory (`AGENTS.override.md` > `AGENTS.md` > fallbacks), with a combined cap of 32 KiB (`project_doc_max_bytes`). It does not read a parent folder above the git root, so Bizzotto tells Codex "Read ../AGENTS.md". — [OpenAI Codex docs](https://developers.openai.com/codex/guides/agents-md), [codewithandrea](https://codewithandrea.com/articles/ai-agents-multiple-repos/)
- **agents.md spec:** nested files, "the closest one takes precedence"; "explicit user chat prompts override everything". The OpenAI main repo had 88 AGENTS.md files. The spec says nothing about multiple repos. — [agents.md](https://agents.md/)

### Inferences
- With Claude Code, starting in the parent folder works with no configuration. With Codex, the parent folder must itself be the git root (the thin-git-parent layout) or the agent must be told to read it. This is a strong practical reason the thin-git-parent layout wins.

### Gaps
- I found no Cursor- or Copilot-specific guidance for the umbrella folder (for example, VS Code multi-root workspaces), and did not search for it in depth.

## What goes in the shared docs

### Takeaway
Shared docs hold cross-repo knowledge only: a repo map or manifest, dependency graph, cross-repo conventions (commits, branching, releases), cross-repo ADRs (with rejected alternatives), feature specs and plans, contracts or change requests between repo owners, playbooks (workflows), glossary and coding standards. Several authors explicitly say not to copy API schemas or per-repo build details into the hub. Each repo stays the source of truth for its own API and commands.

### Cited Findings
- **AI Hero:** cross-repo skills, AGENTS.md pointers, steering files, coding standards, glossary, ADRs, and optionally a small Markdown wiki. Per-repo AGENTS.md, build and test commands, and docs stay in each repo. — [aihero](https://aihero.dev/the-home-repo-pattern)
- **binith:** "Do not copy code or API schemas into `team-meta`." Each service owns its API. Story specs say what changes and which repo goes first. ADRs carry a "Rejected Alternatives" section as negative constraints. A CI hook requires service PRs that change an API contract to cite an active story or ADR. — [dev.to](https://dev.to/binith_70ad15e12e961ea7d4/how-to-use-ai-coding-agents-across-multiple-repositories-without-a-monorepo-migration-3g8l)
- **Ahsan Ali:** `contracts/` holds small spec files with owner, consumers, and status (proposed / agreed / implemented). An agent never edits another repo. It writes the need into a contract, and the owning agent implements it. — [dev.to](https://dev.to/ahsanalidotme/running-a-multi-repo-product-with-parallel-ai-agents-claude-code-2ab4)
- **Sokol:** a `contracts/` repo is one of the children, `specs/<feature>/{requirements,design,tasks}.md` live in the hub, and per-repo detail stays in each repo's CLAUDE.md. — [Substack](https://bsokol.substack.com/p/the-meta-repo-the-ai-map-of-your)
- **rubbad:** `repos.yaml` (including which files hold version numbers), `structure/` dependency graph, `conventions/` ("one source instead of repeating rules that drift"), `workflows/cross-repo-changes.md` with order and checklist, and `active-work/` epics. — [blog.rubbad.uk](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html)
- **Spine:** `_docs/` for "anything that spans multiple codebases", and `_tasks/` files prefixed by scope (`be-1-…`, `fe-2-…`, `x-3-…` for cross-cutting). — [tsoporan](https://tsoporan.com/blog/spine-pattern-multi-repo-ai-development/)
- **Single-repo analogue (OpenAI harness engineering, Feb 11, 2026):** `docs/` as "system of record" with `design-docs/`, `exec-plans/{active,completed}` plus a tech-debt tracker, `generated/` (DB schema), `product-specs/`, `references/` (LLM-readable tool docs), and DESIGN.md, FRONTEND.md, SECURITY.md, RELIABILITY.md and ARCHITECTURE.md. — [OpenAI](https://openai.com/index/harness-engineering/)

### Inferences
- OpenAPI, protobuf and GraphQL schemas were not named as hub contents in any source I read. The consensus is to link to the owning repo's schema rather than copy it, and to keep human- and agent-readable contract notes or specs in the hub.

### Gaps
- I found no source with a concrete example of generated cross-repo API docs in a hub, such as an aggregated OpenAPI bundle.

## Keeping shared docs current, and how agents are told to read them

### Takeaway
Agents are mostly told to keep docs current themselves, through standing "verify/update" rules or a skill run after changes. A few setups add mechanical checks: CI linters, doc-gardening agents, pre-commit generation of AGENTS.md, and Stop hooks that propose CLAUDE.md edits. Reading follows progressive disclosure: a short index, then the repo's own file, then source.

### Cited Findings
- **Repo-of-repos:** a `/update-all-md-docs` skill scans the diff and updates each affected repo's markdown, and the author runs it "after meaningful changes". `repos.md` is auto-generated from the manifest. — [raffertyuy](https://raffertyuy.com/raztype/repo-of-repos-pattern/)
- **rubbad:** agents follow Verify/Update/Suggest ("Verify paths, commands, and conventions against actual repository state before relying on them"), and humans must review the suggestions. A CI drift-detection job is listed as future work. Documentation drift "appeared regularly". — [blog.rubbad.uk](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html)
- **MichaelYochpaz template:** AGENTS.md, doc listings and config are "merged from templates on every commit", likely via pre-commit (not confirmed). At session start, hooks report each repo's branch, dirty state, and how far it is behind the remote. — [GitHub](https://github.com/MichaelYochpaz/ai-workspace-template)
- **Sokol:** because agents read the files constantly, "they become genuinely useful, not ceremonially maintained". No staleness check. — [Substack](https://bsokol.substack.com/p/the-meta-repo-the-ai-map-of-your)
- **OpenAI (ships internally; practice for others):** linters and CI check that the knowledge base is "up to date, cross-linked, and structured correctly". A recurring doc-gardening agent "scans for stale or obsolete documentation" and opens fix-up PRs. AGENTS.md is "the table of contents", not "the encyclopedia" (about 100 lines). — [OpenAI](https://openai.com/index/harness-engineering/)
- **Anthropic docs (shipped mechanisms):** review CLAUDE.md in PRs, revisit after model releases, and add a Stop hook that reads the transcript and proposes CLAUDE.md updates. Move reference material into on-demand skills, plugins or MCP, and use a SessionStart hook to recommend a plugin per directory. — [Claude Code docs](https://code.claude.com/docs/en/large-codebases)
- **Progressive disclosure in practice.** Sokol: "Context loads in layers, on demand, rather than all at once", from hub descriptions to repo CLAUDE.md to source — [Substack](https://bsokol.substack.com/p/the-meta-repo-the-ai-map-of-your). AI Hero: one file per business area at around 400 repos — [aihero](https://aihero.dev/the-home-repo-pattern). Bizzotto: every line of the index loads in every session, so keep only lines that are useful in any repo — [codewithandrea](https://codewithandrea.com/articles/ai-agents-multiple-repos/).

### Gaps
- I found no published CI check designed for a multi-repo hub (for example, one that verifies the paths in `repos.yaml` exist). It is mentioned only as future work.

## Planning and executing a cross-repo change in one session; branches, commits and PRs per repo

### Takeaway
The common flow:
1. Plan in the hub and write a spec or task file there.
2. Create one worktree per affected repo, under the spec or a `_wt/` folder.
3. Implement in dependency order (contract or API first, then consumers), optionally with parallel subagents scoped one per repo.
4. Commit and open one PR per repo, cross-linked.

The hub itself rarely gets a code PR.

### Cited Findings
- **Sokol:**
  1. Write a spec in `specs/<feature>/`.
  2. Create worktrees per affected repo under the spec's `repos/`, so the pristine clones stay untouched.
  3. The agent follows the spec in dependency order.
  4. After merge, archive the spec and remove the worktrees.

  "The AI is not guessing at your intent; it is following a plan that you approved." — [Substack](https://bsokol.substack.com/p/the-meta-repo-the-ai-map-of-your)
- **Repo-of-repos:** `/commit-all-repos` writes a message per repo from its diff and pushes to each origin. `/pr-all-repos` opens a PR in each inner repo and cross-links them. Each repo keeps its own CI and branch protection. Separate explorer, worker and reviewer agents reduce wrong-directory edits. — [raffertyuy](https://raffertyuy.com/raztype/repo-of-repos-pattern/)
- **Ahsan Ali:** a main session plans and starts one agent per task per repo, each defined in `.claude/agents/` and working in a worktree under `_wt/`, with one PR per repo per task to `develop`. A read-only `test-auditor` agent reviews the work. A PreToolUse "repo-guard" hook denies edits outside the agent's worktree, `contracts/` and its notes file, because "Rules written in `CLAUDE.md` are suggestions." He runs in waves of about four parallel copies. — [dev.to](https://dev.to/ahsanalidotme/running-a-multi-repo-product-with-parallel-ai-agents-claude-code-2ab4)
- **rubbad:** research, then plan (files, order, rationale), then human review, then execute. Merges go in dependency order: shared resources, then native SDKs in parallel, then wrappers. A wrong order builds against stale artifacts. Agents open MRs and assign reviewers, and the authors reject autonomous pushes to main. — [blog.rubbad.uk](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html)
- **Spine:** plan in conversation, write decisions and a phased checklist to a task file, then start a fresh session that loads the task file and spawns parallel agents, one per phase. — [tsoporan](https://tsoporan.com/blog/spine-pattern-multi-repo-ai-development/)
- **binith:** follow the story's change order (billing API before checkout UI), and run cross-repo contract checks across sibling checkouts before opening PRs. — [dev.to](https://dev.to/binith_70ad15e12e961ea7d4/how-to-use-ai-coding-agents-across-multiple-repositories-without-a-monorepo-migration-3g8l)
- **AI Hero:** each repo is cloned once, and each feature gets a worktree inside that clone so several agents can work at once. — [aihero](https://aihero.dev/the-home-repo-pattern)
- **Bizzotto:** before a cross-repo change, ask the agent to confirm each repo is clean and up to date. — [codewithandrea](https://codewithandrea.com/articles/ai-agents-multiple-repos/)
- **Anthropic (shipped guidance):** give Claude the whole cross-package change in one session so decisions stay consistent, and plan first in plan mode. The plan file is re-injected after compaction. `worktree.sparsePaths` limits worktree checkouts. — [Claude Code docs](https://code.claude.com/docs/en/large-codebases)
- **mnzs / ivar (vendor):** a "View Directory" symlinks "promoted" repos on the same feature branch (writable) and reference repos on their default branch, made read-only with `chmod`, so the kernel blocks writes. — [dev.to](https://dev.to/mnzs/the-context-problem-nobody-solved-ai-agents-across-multiple-repos-4533)

### Inferences
- A "change set" spanning repos (one feature branch name across N repos, N cross-linked PRs, merged in dependency order) is handled entirely by user-written skills, scripts and conventions. No source showed a tool that ships it.

### Gaps
- I found no account of how failed or partial merges across repos are rolled back.

## Reported benefits and failure modes

### Takeaway
The benefits are no cold start, consistent cross-repo decisions, monorepo-like ergonomics without migration, and context that survives across sessions. The failures fall into four groups: doc drift and context bloat; tool-boundary problems (Codex git-root walk, settings not inherited, `--add-dir` not loading CLAUDE.md, worktree-centric tools that assume one repo); agents crossing repo boundaries or inventing paths; and git mechanics (submodules, hooks, stale clones).

### Cited Findings
- **Benefits.**
  - No exploration phase. A five-session, three-week epic kept the same context quality in session five as in session one. — [rubbad](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html)
  - No re-explaining the layout. Nicknames work like talking to a colleague. — [codewithandrea](https://codewithandrea.com/articles/ai-agents-multiple-repos/)
  - Cross-repo questions answered in one pass, and one set of rules. — [raffertyuy](https://raffertyuy.com/raztype/repo-of-repos-pattern/)
  - Light to adopt and abandon ("markdown files + coding agents is incredibly light"). — [tsoporan](https://tsoporan.com/blog/spine-pattern-multi-repo-ai-development/)
- **Drift and bloat.**
  - Stale paths and commands appeared regularly. The first version was too large, and agents spent thousands of tokens on details they didn't need. — [rubbad](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html)
  - The index loads every session, and "shows where a repo is, not how current its checkout is". — [codewithandrea](https://codewithandrea.com/articles/ai-agents-multiple-repos/)
- **Blast radius.** One session reaches every repo, so a bad instruction or prompt injection isn't limited to one project. — [codewithandrea](https://codewithandrea.com/articles/ai-agents-multiple-repos/)
- **Boundary breaking.**
  - Prompt-only routing is non-deterministic. Models break path boundaries or invent paths like `../../backend-api`. The parent "mega" folder isn't a git repo, so `git status` fails there. — [mnzs](https://dev.to/mnzs/the-context-problem-nobody-solved-ai-agents-across-multiple-repos-4533)
  - Enforcement therefore moves to hooks. — [Ahsan Ali](https://dev.to/ahsanalidotme/running-a-multi-repo-product-with-parallel-ai-agents-claude-code-2ab4)
- **Tooling gotchas (Ahsan Ali).**
  - Settings load only from the folder where the session starts.
  - Hooks were silently disabled by a bad `core.hooksPath`.
  - The PostToolUse formatter misses shell edits.
  - Follow-up commits were pushed to already-merged PRs.
  - Symlinked `node_modules` broke Next.js/Turbopack.
  - Absolute machine paths in shared docs break for teammates.

  — [dev.to](https://dev.to/ahsanalidotme/running-a-multi-repo-product-with-parallel-ai-agents-claude-code-2ab4)
- **Multiplexers and worktrees.** Parallel-agent tools built around one repo (Conductor, Codex, Cursor background agents) don't fit the parent-folder layout. — [HN](https://news.ycombinator.com/item?id=44631694)
- **Cloud agents.** The pattern is less useful there because it relies on local clones. — [Sokol](https://bsokol.substack.com/p/the-meta-repo-the-ai-map-of-your). The counterexample is Claude Code on the web, which clones several repos side by side. — [classmethod](https://dev.classmethod.jp/en/articles/claude-code-web-multiple-repositories/)
- **Where it doesn't fit.** Single repos or true monorepos, repos across orgs with different identity providers, and codebases too large for the context window. — [raffertyuy](https://raffertyuy.com/raztype/repo-of-repos-pattern/)
- **Other failures.**
  - Without shared contracts, agents in separate silos invent conflicting fields (`refund.partialAmount` vs `amount_cents`), all tests pass, and staging fails. — [binith](https://dev.to/binith_70ad15e12e961ea7d4/how-to-use-ai-coding-agents-across-multiple-repositories-without-a-monorepo-migration-3g8l)
  - MCP tools were unreliable, so shell scripts were preferred. The archive of completed epics is rarely read. — [rubbad](http://blog.rubbad.uk/2026/03/05/blog-agents-meta-repo-pattern.html)

### Inferences
- The pattern's weakest point is enforcement and freshness, not layout. The mature setups (Ahsan Ali, OpenAI) add hooks or CI because instructions alone are "suggestions".

### Gaps
- There are no quantitative studies. All benefit claims are single-team anecdotes, and some are from vendors (ivar).
