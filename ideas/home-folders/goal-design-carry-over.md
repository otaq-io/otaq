# The goal design, read against home-folder projects

> **2026-11-27 update:** the open points below are answered in `tuq/decisions/` 121–133.

2026-11-27. Source: the "Otaq — New UX" design canvas (https://claude.ai/artifact/7tYuWTkYKLrq5gnUHSZWP1), pages
"Goals + a lane per flow · combined" (C-1…C-25), "Goals · trail + pipeline", "Follow across projects · options" and
"Linked projects & spikes · idea". Decisions behind them: `ideas/linked-projects/DESIGN-AGENT-BRIEF.md` (LP-1…LP-11).
Market research: `reports/Multi repo home folders for agents.md`. Nothing here is decided yet.

## What the canvas draws

The running example: "Show the user's avatar" in two linked projects, shop-api and shop-web.

- **Noyan proposes a goal (C-4).** "Proposed · 1 goal · 5 tickets in 2 projects":
  - in shop-api, a spike "Where are avatars stored today?" and the build "Avatar endpoint";
  - in shop-web, a spike "Which avatar sizes does design need?" and two builds, the header and the profile page;
  - "after the spike" / "after the endpoint" waits.
  - Create goal files them into each project's lanes (C-5), with nothing started (C-6), then Start all 5.
- **The trail (C-7, C-8).** Each of the goal's cards carries a dot row ("Avatar 1/5"). Hovering lists the tickets
  by project, with Open goal and Highlight on this board.
- **The pipeline (C-10…C-13).** The goal's page:
  - a lane per project, a box per ticket with its own flow's steps as a small track;
  - a line per wait, solid once done; "1 of 5 done · 1 working · 1 needs you · 2 waiting";
  - a "Latest, across both projects" feed, Add ticket, and Open in Noyan;
  - when finished, "What it delivered": each spike's answer and each merge ("GET /users/:id/avatar · 4 files").
- **The Goals list (C-24).** Active, Needs you and Done goals, each with its tickets as status marks by project.
- **Still open on the canvas:** where Goals live (a view per project, or the Home above all projects), removing a
  ticket from a goal, deleting a goal, a ticket that fails inside a goal.

## What changes with a home-folder project

With the answer of 2026-11-27 (a home folder is one project with one board, and a ticket's agent works across every
repo in it), the avatar example becomes **one project** and, by 047, **one build ticket**: "Show the user's
avatar", touching shop-api and shop-web. It may wait for one or two spikes, but those waits are ordinary waits
inside one project.

So what the goal was for moves:

| Canvas idea | With a home-folder project |
| --- | --- |
| Goal = several tickets across projects | Mostly gone: one ticket spans the repos. |
| Lane per project in the pipeline | **Becomes a lane per repo inside one ticket**: each repo's branch, check and PR or merge. |
| Lines for waits between tickets | **Becomes merge order between repos** (API before web), the thing the research says no tool enforces. |
| "1 of 5 done · 1 needs you" | Fits the ticket's per-repo progress: "API merged · web in Review". |
| "What it delivered" | Fits a finished ticket: one row per repo, its merge or PR, plus the spikes' answers. |
| "Latest, across both projects" feed | Fits the ticket's History, split by repo. |
| Noyan's proposal card | Still useful: the repos it will touch, the spikes it wants first, the order. |
| Trail on cards, Goals list, Home above projects | Not needed for one home project; only if several homes or separate projects still need grouping. |
| Spikes (LP-3), several flows / a lane per flow (LP-4, LP-5, LP-7, LP-10) | Unchanged. |
| Linking projects (LP-2), waits across projects (LP-6) | Replaced by the home folder, unless the user still wants links between separate projects. |

## Open product points this raises

1. Does the home folder have to be a git repo itself, or can it be any folder? (The tools don't force it: Codex
   started in a non-git folder reads that folder's AGENTS.md, and Claude Code reads every parent's CLAUDE.md. A git
   home only helps share and version the shared docs.)
2. Is a ticket's set of repos fixed when it starts, or can it grow while the agent works?
3. Are repos the ticket doesn't change read-only for its agent?
4. How does a ticket end when it touches several repos: does each repo merge (or open a PR) in order, and is the
   ticket Done only once all of them have?
5. Does a check stage test the ticket's repos together?
6. Is "goal" still a word Otaq needs, or is the ticket's per-repo view the pipeline?
