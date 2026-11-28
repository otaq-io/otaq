# For the design agent · several repos, round 2

2026-11-27. Feedback on the "Several repos in one project" page (rp-00…rp-10). The maintainer keeps your recommended
picks: **D1-A, D2-C, D3-A, D4-A, D5-A, D6-A**. Change the frames as below, and leave the other alternatives (B, C)
where they are. Section 0 of `DESIGN-AGENT-BRIEF.md` still holds: no goals, linked projects, spikes, several flows or
hotfixes.

## 1 · Drop the per-repo step track everywhere

The Changed · Checked · Tested · Landed track (and PR · Merged) goes from every Repos row:
- the Overview section (D1-A1…A5, frame 0);
- Review (D3-A);
- delivery (D4-A1…A6);
- PRs (PR-1…PR-3);
- CH-2.

**Why:** stages belong to the ticket, not to a repo. The whole ticket moves through its flow together, and one
checker judges every repo at once (decision 129), so a repo has no stage progress of its own.
- **A "Checked" tick can't stand for one check.** A flow can have 5–10 stages and several checks (Validate, Code
  review, Security check), and a single tick hides which one it means.
- **Copying the flow's stages into each row** repeats the same track for every repo.
- **The flow's progress already shows** in the board column and the ticket header ("In Validate", "Back in Dev from
  Validate").

**Instead:** each row is the repo, what it changed, and **one plain status**. The status is quiet until delivery,
like the card (D2-C):

| When | The row reads |
| --- | --- |
| Working, in any stage | `backend · 5 files · +158 −3` |
| Review | `1 · backend · 5 files · into main`, numbered and draggable (D3-A) |
| Testing before anything lands | `backend · tested`, `frontend · test merging into develop…`, `shop-home · next` |
| Landing | `backend · merged into main`, `frontend · merging into develop…`, `shop-home · after frontend` |
| A problem | `frontend · conflicts with develop`, the reason on the line under it (as D4-A3 does today) |
| PRs | `backend · PR #12 merged`, `frontend · PR #31 open`, `shop-home · PR #7 closed unmerged` |
| Done | `backend · GET /users/:id/avatar · merged into main` (as D1-A4 does today) |

Draw the Review frame once with the default flow (Dev → Validate → Review). Draw it again with a long flow, for
example Product spec → Spec review → Milestone plan → Dev → Validate → Code review → Security check → Review, to show
that the Repos section reads the same.

## 2 · Check results stay in the CHECKER section

CH-2's per-repo marks ("fine", "calls the old field") go. A check has one result (129). Its text may name a repo, as
CH-2's report already does: "frontend calls the old field: Header.tsx reads user.avatarUrl…". With several checks in
the flow, each check keeps its own result in the CHECKER section. No row ever carries a check verdict.

## 3 · Mark merged and Mark closed on each PR row

Otaq never watches PRs: no polling, no webhooks. The user marks a PR merged or closed (Mark merged / Mark closed,
today's REV-13). With several repos, each PR row has its own Mark merged and Mark closed. The mixed end (decision 131,
PR-3) appears once the user marks one PR closed while another is marked merged. Redraw PR-1…PR-3 with these actions.
"Open all on GitHub ↗" stays.

## 4 · Hide the Repos section until it has something

- **Before the ticket has changed any repo** (it hasn't started, it's in Backlog, or it's in an early stage such as
  Product spec or Spec review with no code yet), there is no Repos section. Show no empty list.
- **One changed repo in a multi-repo project:** one row, as D1-A5.
- **A one-repo project:** no section, as today.

## 5 · Automatic delivery

A flow can deliver automatically, with no Approve (UX-25). Decision 125 now says the repos are then delivered in the
agent's order, because there is no Review step to change it in. Draw one frame of D4-A for automatic delivery: no
drag handles, with the line "Delivered in the agent's order: frontend calls the new endpoint."

## 6 · Wording

- D4-A5: "backend is fixed in place" → "backend has landed and stays".
- Keep "Approve & merge 3 repos", "Approve & open 3 PRs" and "Approve & merge 2 repos left" as drawn.

## Not decided yet: don't draw

- What a ticket's agent does when the work needs a repo the project doesn't have.
- Noyan with several repos.
- Hotfixes.
