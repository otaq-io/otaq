# For the design agent · several repos, round 4

2026-11-28. Feedback on round 3 (`DESIGN-AGENT-FOLLOWUP-2.md`) on the "Several repos in one project" page
(rp-00…rp-10). The maintainer keeps your recommended picks: **E1-B, E2-A, E3-A, E4-A**, with rounds 1–2's picks
(D1-A … D6-A) unchanged. Leave the other alternatives (B, C) where they are. Fix the frames below and leave the rest as
drawn. Section 0 of `DESIGN-AGENT-BRIEF.md` still holds.

Your assumptions in rp-10 stand: closing the guide leaves the choice in Settings → Repos (Shared docs), SHOP-47 lands
in Backlog as "Follow up on SHOP-40 in frontend", amber for partly merged, "1 empty" in the list, the MCP name
preview, Mark all merged in the PR section's header, and today's card look.

## 1 · Without a home, separate folders: no "Make one" (E2-A5)

Decision 134 (refined 2026-11-28) lets Otaq make a home only from a folder the repos already share. In E2-A5 the repos
are `~/code/backend` and `~/work/frontend`, so Otaq can't make one there.
- Change "Make one" to **"Choose a home…"**. It opens the guide, which shows the two answers it shows for separate
  folders (E1-B2).
- Add a second small frame for a project whose repos do share a folder and chose No home: there the link reads
  "Make one or choose a home…", and the guide shows all three answers.

## 2 · No `REPOS.md` in the home (D6-3)

Otaq writes only the index block in `AGENTS.md`, `CLAUDE.md` (`@AGENTS.md`) and the `.gitignore` (134). Take
`REPOS.md` out of the Files tree; keep `AGENTS.md`, `CLAUDE.md`, `docs/` and `decisions/`.

## 3 · The guide's states add up (E1-B1, E1-B3)

- **E1-B1:** before the home is made, `~/code/shop` isn't a repo, so the project has 2 repos. The sheet reads "shop
  has 2 repos now", and the title bar's chip "2 repos". Only after Make the home does it become 3, with `shop` as the
  home.
- **E1-B3** (a second repo added later): the Settings page behind the sheet shows the project as it is before
  answering: backend and frontend, Shared docs "not decided", no `shop` row and no "made by Otaq".

## 4 · A home already marked while adding skips the question (D5-A3)

When the user marks `shop` as the home while adding the project, where the shared docs live is already answered.
The guide that follows skips that question and shows only **Still empty** ("frontend has no setup command yet…"),
with a Done button. Draw that sheet. The full question still appears when the project was added with several repos
and no home marked.

## 5 · The home in the PR frames has no remote (PR-1, PR-2, E3)

R-3 and Settings say `shop` has no remote, so in a PR flow it merges locally (134). The PR frames show it as PR #7.
Redraw PR-1, PR-2, E3-A1, E3-B, E3-C and the E3 cards with **2 PRs**:
- backend PR #12 and frontend PR #31, each linking the other;
- shop's row: `shop · home · 1 file · merged locally: no remote`, with no Mark merged / Mark closed;
- "Approve & open 2 PRs", "1 of 2 PRs merged", "Done · partly merged · 1 of 2 PRs merged".

## 6 · The closed PR's reason comes from its comments (E3-A1)

Otaq never watches PRs, so it can't know by itself why one closed. On frontend's row, drop "Closed on GitHub: …".
Keep Follow up on frontend. The review comments on the follow-up ticket (E3-A2) stay: they're read from the PR when
the follow-up is filed, as Send back with PR comments reads them today.

## 7 · Wording

- A repo page's **Setup command** help: "Runs in backend's folder when a ticket starts." (not "in every repo"). Use
  the same line on every repo page.
- **"Still empty" and "1 empty" agree:** in E1-B1/B3 list what frontend really lacks in S-1 and E2-A3 (its setup
  command), or make S-1 say "3 empty". One count across the page.

## Not decided yet: don't draw

- A ticket that needs a repo the project doesn't have.
- Noyan with several repos.
- Hotfixes, and a ticket that starts from another branch.
