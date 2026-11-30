# 132 · Otaq doesn't suggest or make a home; the user brings one

- **Date:** 2026-11-27
- **Status:** Partly superseded by 134, 144
- **Related:** 121

## Summary

A project with several repos and no home works as it is. Otaq never suggests a home and never creates one. A user who
wants shared docs makes a repo themselves and adds it to the project as its home.

## Decision

- **No offer and no automatic home:** Otaq doesn't suggest adding a home, and never creates a repo for one.
- **A user can add a home later,** like any repo, and mark it as the project's home. From then on it is the home
  described in 121.
- **Otaq never guesses that separate projects are one product.** Only the repos the user put in one project are
  treated as changing together.

## Why

Otaq knows that repos belong together only because the user put them in one project, and people without a home have
chosen to work that way. Two alternatives were turned down:
- an "Add a home" offer, which is one more thing in settings to explain;
- creating a home whenever a second repo is added, which makes a repo the user didn't ask for.
