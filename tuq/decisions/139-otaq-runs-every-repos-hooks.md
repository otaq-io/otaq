# 139 · Otaq runs each repo's own hooks in a session started above the repos

- **Date:** 2026-11-27
- **Status:** Accepted
- **Related:** 121, 135

## Summary

A session started above a project's repos still runs each repo's own hooks. Otaq adds one hook of its own that
runs the right repo's hooks in that repo's folder: for a file edit, the hooks of the repo the file is in; for a
shell command, every repo's shell hooks.

## Decision

- **Otaq adds one hook of its own** to every session, through its own plugin, and it runs the repos' hooks. Nothing
  is copied into a repo or the ticket folder.
- **File edits:** the hooks of the repo the file is in run, in that repo's folder, and no other repo's do.
  Backend's formatter never runs on a frontend file.
- **Shell commands:** every repo's shell hooks run for every command, each in its own repo's folder. Shell hooks are
  mostly guard rails ("never `npm publish`"), and running them all errs on the side of safety. A refusal shows to
  the agent with its reason.
- **A repo's hooks apply for the tool they are written for:** backend's Claude Code hooks run when the agent is
  Claude Code, as if it had started in backend.
- **The hooks of the folder the agent starts in** (the home, 121) run as the tool runs them today.

## Why

Started above the repos, no tool runs a subfolder repo's hooks (`ideas/home-folders/nested-config-probe.md`), so a
repo's guard rails silently stop applying, the gap users report most after per-repo skills. In all four tools one
added hook could run the right repo's hook (`ideas/home-folders/repo-config-orchestration-probe.md`). A file edit
names its file in every tool's hook input; a shell command gives only its text.

For shell commands, two alternatives were turned down:
- **only the hooks of the repo Otaq can tell the command is for:** a guard rail would be skipped silently whenever
  Otaq can't tell;
- **only the hooks of the repo the agent touched last:** a guess.

## Notes for the build

Codex runs no added or repo hooks until they are trusted. The probe suggests putting the dispatcher in Otaq's own
Codex plugin, which Otaq trusts at setup, but that wasn't run.
