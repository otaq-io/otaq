# 144 · Otaq finds the home from the folders when one repo holds the others

- **Date:** 2026-11-30
- **Status:** Accepted
- **Supersedes:** 121, 132, 134
- **Related:** 133, 137

## Summary

When exactly one of a project's repos is a git repo whose folder holds all the project's other repos, Otaq makes it
the home without asking, and the setup guide says so with a way to change it. The user still decides when nothing in
the folders answers the question, and their choice always wins.

## Decision

- **Otaq finds the home** when the project has several repos and exactly one of them holds all the others inside
  its folder (`~/code/shop`, a git repo, holding `backend/` and `frontend/`). That repo becomes the project's home,
  exactly like a home the user marked (121).
  - A repo that is the user's home folder, or a folder above it (a dotfiles repo at `~`), is never found as the
    home, as with the home Otaq makes (134).
- **The guide doesn't ask where the shared docs live then.** It shows "Home: shop, found from the folders" with a
  Change link, and lists only the settings that are still empty (137). Change opens the same three choices as
  before: a home Otaq makes, the user's own home, or No home (134).
- **Otaq looks only while the question is undecided:** when a project is added, when a repo is added, and for
  existing projects whose docs question was never answered. Once the user has picked a home or "No home: my docs
  live elsewhere", Otaq never changes it, even if the repos change later.
- **Everything else stays as it was:**
  - repos kept in separate folders, or a home kept beside the repos (`~/code/shop-docs` next to `~/code/backend`),
    get the guide's question as in 134;
  - the user can mark another repo as the home, or none, at any time in Project settings (133);
  - Otaq still never creates a repo without the user's say (132): finding a home only marks a repo the user already
    added.

## Why

What the home does (agents start in it, the other repos sit inside it in a ticket's folder, its own config loads as
the tool loads it) already matches a repo that holds all the others. Asking the user to confirm the only sensible
answer was one more step to explain. When nothing in the folders gives the answer, the user still decides.

Two alternatives were turned down:
- asking with the home preselected: one more click for an answer that is almost always right;
- looking again every time the repos change: it could undo the user's own choice.

The rare repo that holds the others without being meant as a home (a monorepo with a nested checkout) is one Change
away.
