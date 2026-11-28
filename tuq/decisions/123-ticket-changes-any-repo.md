# 123 · A ticket can change any of its project's repos, as the work needs

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 121, 122

## Summary

A ticket isn't limited to repos named up front: its agent (and its helpers) may change any repo of the project as
the work turns out to need it. The ticket shows the repos it actually changed.

## Decision

- **No repos are chosen for a ticket before it starts.** Noyan and the user don't name the repos a ticket may
  change.
- **The agent changes whichever repos the work needs,** the home's files included, and so do its helpers.
- **The ticket lists the repos it has changed so far.** Its per-repo view (122) shows only those, so a repo the
  agent only read doesn't appear as one it worked on.
- **A change in an unexpected repo is seen in Review,** like any other change. Nothing stops the agent to ask first.

## Why

The agent often learns which repos need changing only while it works: the avatar turns out to need the admin too.
Naming repos up front would either stop the agent to ask or leave the work half done. Two alternatives were turned
down:
- only repos named on the ticket, with the rest read-only;
- named repos that the agent may add to.

Seeing every changed repo on the ticket and in Review keeps the user in control without a gate.
