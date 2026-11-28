# 125 · The agent proposes the delivery order; the user can change it in Review

- **Date:** 2026-11-27
- **Status:** Superseded by 136
- **Related:** 124

## Summary

The ticket's agent sets the order its changed repos are delivered in, because it knows what calls what. Review shows
that order, and the user can change it before Approve.

## Decision

- **The agent in charge proposes the order** of the repos it changed, for example the backend before the frontend
  that calls it.
- **Review shows the order** next to Approve, and the user can reorder the repos before approving.
- **Approve delivers in the order shown** (124).
- **A flow that delivers automatically** (UX-25: no Approve) delivers in the agent's order: there is no Review step
  in which to change it.
- The project has no fixed repo order in its settings.

## Why

The right order depends on the change: usually the API first, but not always. The agent has just made the change and
knows which side depends on which. Letting the user reorder catches the case where the user knows better. Two
alternatives were turned down:
- an order the agent alone decides, which the user couldn't correct;
- one fixed order per project, which would be wrong for a ticket that needs another.
