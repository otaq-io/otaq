# 142 · A Claude Code session at its folder-trust prompt asks the user to trust the folder there

- **Date:** 2026-11-29
- **Status:** Accepted
- **Related:** 118, 121

## Summary

When a Claude Code agent's session stops at Claude Code's own "trust this folder" prompt, the ticket goes to Needs you
with "Claude Code needs you to trust this folder"; the user answers in that terminal and the agent goes on.

## Decision

- Otaq recognises Claude Code's folder-trust prompt in the session and reads it as Needs you, not Working.
- The ticket's card and Needs you say "Claude Code needs you to trust this folder"; opening it shows the session's
  terminal.
- The session is kept: once the user answers there, the agent carries on where it was.
- It says nothing about signing in: Settings → Agents still says Claude Code is signed in.

## Why

Found in the several-repos real-app test: a room whose trust Claude Code didn't find sat at its trust prompt while the
card said Working, with no Needs you. Otaq records trust before a session starts, so the prompt should be rare, but
when it shows, the user is the only one who can answer it.
