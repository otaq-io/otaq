# For the design agent · several repos in one project

2026-11-27. The product decisions are in `tuq/decisions/` **121–133**, settled with the maintainer in a product-spec
session. Read them first: each one says what was agreed and why. This brief says what to draw from them. Section 2
is open: **give two or three alternatives for each, with their trade-offs, and recommend one.**

Draw on the "Otaq — New UX" canvas, on a new page, "Several repos in one project". Use the Otaq design system already
installed there.

## 0 · Ignore what isn't being built

The canvas holds ideas that are **not being built**. Don't draw them, don't build on them, and leave them out of
your example screens:
- **Goals:** the goal's page or pipeline, the trail on cards ("Avatar 1/5"), the Goals list, "Open goal",
  "Add to the goal", Start all. Pages "Goals · trail + pipeline", "Follow across projects · options" and the goal
  frames of "Goals + a lane per flow · combined".
- **Linked projects:** linking two projects, waits across projects ("Waits for API-14 · shop-api"), filing tickets in
  another project, the Home above all projects. Page "Linked projects & spikes · idea".
- **Spikes:** the Spike flow and lane, Finish spike, the answer on Overview. They get their own spec later.
- **Several flows in one project** and a lane per flow. Page "Several flows in one project · options". Draw the
  board with **one flow**, as it is today.
- **Hotfixes** (starting from a release branch): only an idea for now (`ideas/hotfixes/README.md`).

Where an existing frame you reuse shows any of these (a Goals tab in the rail, a trail chip, a Spike lane), take it
out.

## The example on every frame

One project, **shop**, with three repos:
- `shop-home`, the home: `AGENTS.md`, the repo index, `docs/`, `decisions/`;
- `backend` and `frontend`, inside the home's folder.

The ticket is **SHOP-40 · Show the user's avatar**. It changes backend (a new `GET /users/:id/avatar`) and frontend
(the avatar in the header). It also updates `docs/api.md` in the home. Use a second project with **one repo** where
you need to show that nothing changes for it.

## 1 · Decided: draw these

**A project is one or more repos (121, 132, 133).**
- **Adding a project** (the onboarding frame "Project · add a git repository", and adding one later): the user picks
  one or more git repos, anywhere on disk, and may mark one as the home. Picking a home finds the repos inside its
  folder and offers them, already ticked. A folder that isn't a git repo can't be picked. No home is suggested or
  created (132).
- **Project settings** list the project's repos, with which one is the home, if any. The user can add a repo, remove
  one, or change the home at any time (133).
- **Removing a repo that an open ticket changed is refused,** and the refusal names those tickets: "backend has
  changes in SHOP-40 and SHOP-42". A repo no open ticket changed is removed at once.
- **A one-repo project looks exactly as today.** Nothing about repos shows until a project has two or more. This is
  the redesign's aim: a new user isn't overwhelmed (`ideas/ux-rethink/`).

**One ticket works across the repos (122, 123, 129, 130).**
- One board per project. A card belongs to the project, not to a repo.
- The agent, its helpers and its checker see every repo. A ticket changes whichever repos the work needs: none are
  chosen before it starts (123).
- **The ticket lists the repos it has changed so far** (home included), and only those. A repo it only read doesn't
  appear.
- **The ticket's per-repo view.** The goal pipeline's idea moves onto the ticket: a lane per changed repo, how far
  each one is (changed, checked, landed, PR open or merged), the order they deliver in, and at the end what each
  delivered ("backend · Merged into main · `GET /users/:id/avatar` · 4 files"). Where it lives is D1.
- **Changes** groups the ticket's diff by repo. **Files** can show each repo.
- **One checker** judges every changed repo together (129). Its result may name a repo ("frontend calls the old
  field"), and there is still one result per check.

**One Approve delivers each repo in order (124–128, 131).**
- **Review shows the delivery order** the agent proposed ("backend → frontend → shop-home"). The user can reorder it
  before Approve (125).
- **One Approve for the ticket** (124), with no Approve per repo. The flow's delivery setting covers every repo: all
  local merge or all PR, and "either" is one choice for the whole ticket (127).
- **Before anything lands, every repo is test-merged and merge-checked** (126). Show this step, and then the repos
  landing one after the other. The ticket is Done once every repo has landed.
- **Delivery problems:**
  - one repo fails the test before anything has landed: nothing lands, and the ticket goes back to its agent as today;
  - a repo fails after others have landed: the landed ones stay, the rest go back to the agent, and a new Approve
    delivers what's left;
  - a problem that isn't the agent's to fix (a hook refused, a push didn't land): delivery stops at that repo with
    Needs you and Retry.
- **PRs (128):** one PR per changed repo, all opened together, each linking the others and saying the order ("merge
  after backend #12"). The ticket stays in Review until every PR has merged. Its card and per-repo view show each
  PR's state.
- **A mixed end (131):** a PR closed unmerged while others merged. The ticket stays in Review with Needs you
  ("frontend PR #31 closed unmerged"), with **Send back to the agent** and **Finish anyway**.

**A repo added while a ticket runs (133):** the running ticket keeps the repos it started with. Nothing shows on it.
Only tickets started afterwards see the new repo. Don't draw anything for this beyond Project settings.

## 2 · Open: give alternatives

- **D1 · Where the per-repo view lives.** A section of Overview, its own tab, or inside Review and delivery only. It
  has to read well with one changed repo, three, and the home. Show it while the ticket works, in Review, while
  delivering, and when finished.
- **D2 · The card.** How a card shows per-repo progress without noise ("backend merged · frontend in Review", "2 of 3
  PRs merged"), and how it reads when only one repo changed.
- **D3 · Review and the order.** How the proposed order shows next to Approve, how the user reorders it, and how
  the Approve button reads ("Approve & merge 3 repos", "Approve & open 3 PRs").
- **D4 · Delivering, step by step.** The "test every repo first" step, then each repo landing in turn. Draw the
  problems from section 1: nothing landed yet, some landed, a stop at one repo.
- **D5 · Adding a project and Project settings.** Picking several repos, marking the home, the repos found inside a
  home, and the removal refusal. Keep the one-repo path as short as it is today.
- **D6 · The title bar and Files.** Today the title bar shows the project name and **its** base branch (UX-19), and
  Files has a Showing picker (UX-30). With several repos, each with its own base branch, what do they show?

## 3 · Not decided yet: don't draw

- Hotfixes, and a ticket that starts from another branch.
- What a ticket's agent does when the work needs a repo the project doesn't have.
- Anything in section 0.
