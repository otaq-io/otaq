# 122 · One ticket and one agent across a project's repos, helpers included

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 047, 121

## Summary

A scope that needs changes in several of a project's repos is one ticket, worked by one agent that sees and changes
all of them. Its plan can split the work into pieces for helpers, and each piece may change one repo or several. The
ticket itself shows the work per repo, the way the design canvas drew a goal.

## Decision

- **One scope is one ticket, however many repos it touches.** "Show the user's avatar", needing a backend endpoint
  and a frontend header, is one ticket, never a ticket per repo. Decision 047 holds unchanged across repos.
- **One agent in charge** works across every repo the ticket needs, so the two sides of a contract (an API and its
  caller) are changed by the same agent.
- **Helpers work as in 047.** The ticket's planning stage may split the work into pieces. Each helper also starts
  above all the project's repos, so it can read the code its piece calls. A piece may change one repo or several,
  for example one piece that changes both sides of a contract. The agent in charge brings the pieces together in each
  repo and checks them together.
- **The ticket shows its work per repo.** The goal pipeline drawn on the design canvas moves onto the ticket: a lane
  per repo it changes, how far each one is, the order they deliver in, and at the end what each delivered. Where and
  how that shows is for the design.
- **No goals.** A group of tickets followed across repos or projects isn't needed: the work spanning repos is one
  ticket. So the canvas's goal, Goals list, trail and Home above projects aren't built.
- **Work that must come first is another ticket with an ordinary wait,** as today. Spikes are settled in their own
  spec.

## Why

The most reported failure when agents work across repos is API contract drift: separate sessions on each repo invent
different names for the same field, every test passes, and the product breaks once deployed. Every multi-repo tool
has settled on one agent session across all the repos. One ticket per scope (047) already keeps the work under one
agent in charge, so it extends to several repos without a new concept.

A goal with a ticket per repo (the linked-projects brief's LP-1 and LP-9) was turned down. It puts each repo under a
different agent, and it adds a Goal, a Goals list and a trail to follow what one ticket can show.
