# For the design agent · several repos, round 3

2026-11-28. Since round 2 (`DESIGN-AGENT-FOLLOWUP-1.md`), decisions **134–141** were settled in `tuq/decisions/`, and
**121** and **134** were refined on 2026-11-28. Read them first: each one says what was agreed and why. Decision 136
supersedes 125, 126 and 131, and parts of 124 and 128, so several frames from rounds 1 and 2 change. This brief says
what to redraw (section 1), what is new to draw (section 2), and what is open (section 3: **give two or three
alternatives for each, with their trade-offs, and recommend one**).

Keep working on the page "Several repos in one project" on the "Otaq — New UX" canvas, with the Otaq design system.
Section 0 of `DESIGN-AGENT-BRIEF.md` still holds: no goals, linked projects, spikes, several flows or hotfixes.
Round 2's picks (D1-A … D6-A) and its rules still hold: no per-repo step track, check results stay in the CHECKER
section, Mark merged / Mark closed on each PR row, and no Repos section until a repo has changed.

## The example, updated

- The home is now **`shop`**: the folder `~/code/shop`, which holds `backend/` and `frontend/` and is itself a git
  repo tracking only `AGENTS.md`, `docs/` and `decisions/`. Rename `shop-home` to `shop` on every frame.
- For the guide's "separate folders" case, use `~/code/backend` and `~/work/frontend`, with no folder of their own.
- The second project, **FE**, has one repo: `frontend`, the same repo as in shop (138).
- SHOP-40 · Show the user's avatar still changes backend, frontend and `shop/docs/api.md`.

## 1 · Redraw: delivery has no order and lands all or nothing (136)

**Take out everywhere:**
- the delivery order: numbered rows, drag handles, "backend → frontend → shop", and round 2's automatic-delivery frame
  ("Delivered in the agent's order…");
- repos landing one after the other, and the statuses `next`, `after frontend`, "1 of 3 landed";
- "Approve & merge 2 repos left", and D4-A5's "backend has landed and stays";
- a test merge before PRs open;
- the mixed end's Needs you with **Send back to the agent** and **Finish anyway** (PR-3).

**Local merge, redrawn (D4-A):**
- On Approve, every changed repo's merge is prepared and its merge check runs. Then all the targets move at once.
- **Any repo refuses → nothing lands.** A conflict or a failed merge check goes back to the agent, as today. A
  diverged base, a refusing hook or uncommitted changes in the user's checkout stop with Needs you and Retry, as today.
- **Rare:** a target moved between preparing and landing, so one repo fails after the others landed. Needs you with
  Retry, which lands what is left. It gets no screen of its own: one frame of the Repos rows with Retry is enough.
- Automatic delivery (UX-25) looks the same, without the Approve.

**PRs, redrawn (PR-1…PR-3):**
- On Approve, one PR per changed repo opens, as today, each linking the others. When the order matters, the agent
  writes it in the PR text ("merge after backend #12"); Otaq shows no order of its own.
- Each PR row has **Mark merged** and **Mark closed**. The Repos section has **Mark all merged**.
- The ticket ends once every PR is marked:
  - all merged → Done;
  - all closed → "Done · not merged", as today;
  - some merged, some closed → **"Done · partly merged"**, with the Repos rows showing which repos didn't land.
- A partly merged ticket offers **Follow up on frontend**: it files a new ticket that starts from frontend's branch and
  carries the closed PR's link and comments. Draw where this sits on the finished ticket, and the new ticket it files.

**Repos rows, updated from round 2's table:**

| When | The row reads |
| --- | --- |
| Working, in any stage | `backend · 5 files · +158 −3` |
| Review | `backend · 5 files · into main`, no number, no drag handle |
| Preparing | `backend · ready`, `frontend · merge checking…`, `shop · ready` |
| Landed | `backend · merged into main`, and the same for every repo at once |
| A problem | `frontend · conflicts with develop`, the reason on the line under it |
| PRs | `backend · PR #12 merged`, `frontend · PR #31 open`, each with Mark merged / Mark closed |
| Done · partly merged | `frontend · PR #31 closed unmerged`, with Follow up on frontend |

Keep "Approve & merge 3 repos" and "Approve & open 3 PRs".

## 2 · New: draw these

**The multi-repo setup guide (134).**
- It appears when a project gets its second repo: added with several, or a second added later. A one-repo project
  never sees it.
- It asks where the product's shared docs live, with three equal answers and no recommendation:
  - **Otaq makes the home** — offered only when the repos share a folder of their own (`~/code/shop`). The guide says
    the folder should hold only this product (Claude Code reads every parent folder's CLAUDE.md), and shows what Otaq
    writes: the index block in `AGENTS.md` ("`backend/` · The shop's API. Read backend/AGENTS.md before changing it"),
    `CLAUDE.md` holding `@AGENTS.md`, and the `.gitignore` that keeps the repos out.
  - **Use my own home** — pick a repo the user already keeps as one.
  - **No home: my docs live elsewhere** (Confluence, Notion, a wiki…), or there are none. A normal choice, not a skip.
- With repos in separate folders, only the last two answers show. Draw both versions.
- The guide also names what's empty after a second repo arrives: "frontend has no setup command yet" (137).

**Project settings with several repos (133, 134, 137, 138, 140).**
- **Repos:** the list, which one is the home, add, remove, change the home. Removal refusal as in round 1 ("backend has
  changes in SHOP-40 and SHOP-42"). A note on a repo that's in another project: "frontend is also in FE" (138).
- **Per-repo settings:** setup command, env files, apps (run command, Open URL), merge check and warm builds belong to
  their repo. **Project-wide:** Notes for every agent, env vars, Let finished tickets answer, board view, and ticket
  resources.
- **Ticket resources** with several repos get "Runs in: backend" (first repo by default).
- **Apps:** names are unique across the project; saving a duplicate is refused ("frontend already has an app called
  web"); two default `app`s are named after their repos.
- **MCP servers (140):** each repo's servers, listed by repo ("backend · db, from backend/.mcp.json"), on by default,
  with a switch to turn one off for the project's tickets. They show in a session as `backend-db`, `frontend-db`.
- **Skills and hooks (135, 139):** nothing to switch. Each repo's skills and hooks apply on their own. 121 used to say
  "a repo's own skills, hooks and MCP servers don't apply"; that note is gone, so don't draw it.
- **Without a home:** "MCP servers and hooks for every agent go in a home", with a link that opens the guide.

**The Run tab (137):** apps grouped by repo.

**Review additions (134, 141):**
- **"Not delivered: outside any repo"**: files the agent left in the ticket's starting folder, outside every repo.
  Hidden when empty. The user can send the ticket back with a comment to move them. Doesn't apply with a home: there,
  those files are the home's changes.
- A home with no remote, in a PR flow: its row reads "shop has no remote: merged locally".

**The merge check that ran because another repo moved (137):** a changed repo's merge check also runs when any of the
project's repos got new commits since the ticket started, against the other repos' latest. Show why it ran on the
row or in the check's result ("frontend checked against backend's latest main: SHOP-38 landed there").

**One repo in two projects (138):** FE's board and shop's board each have their own tickets on frontend. Nothing links
them beyond the settings note. One frame of FE's Project settings with "frontend is also in shop" is enough.

## 3 · Open: give alternatives

- **E1 · Where the guide lives.** A step in adding a project, a sheet when the second repo is added, or a section of
  Project settings that stays until answered. It must not slow the one-repo path.
- **E2 · Per-repo settings layout.** A tab per repo, a repo picker at the top of each section, or repos as groups
  inside each section (Setup: backend, frontend). It has to read well with two repos and five.
- **E3 · Done · partly merged.** How the finished ticket and its card read, and where Follow up on frontend sits.
- **E4 · Preparing every repo.** How Approve's "preparing, then all land" reads in the Repos section and the header,
  and the rare Retry after a partial landing.

## Not decided yet: don't draw

- A ticket that needs a repo the project doesn't have.
- Noyan with several repos.
- Hotfixes, and a ticket that starts from another branch.
- Anything in section 0 of `DESIGN-AGENT-BRIEF.md`.
