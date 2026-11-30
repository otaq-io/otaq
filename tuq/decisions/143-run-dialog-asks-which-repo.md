# 143 · In a project with several repos, the Run dialog asks which repo a new app belongs to

- **Date:** 2026-11-29
- **Status:** Accepted
- **Related:** 137

## Summary

When the user adds a new app's run command from the Run dialog in a project with several repos, the dialog asks which
repo the app belongs to; the command is tried and saved in that repo. A one-repo project's dialog is unchanged.

## Decision

- With several repos, the Run dialog's new-app form has a Repo choice listing the project's repos.
- No repo is picked for the user when the repos differ: the user chooses before Save.
- The command is tried in that repo's folder (its worktree in the ticket's room when run from a ticket) and saved in
  that repo's settings (137), under the project-wide unique app name.
- An app that already exists stays in its repo; editing it doesn't move it.
- An agent's `otaq run set` still saves to the repo it ran in.
- The new-app form is reached as in a one-repo project: a started ticket with no app still has Run, which opens
  the form with the Repo choice; a repo's settings page with no run command has Ask the agent and a way to set it
  yourself, with that repo already chosen. The dialog's title names the app ("What command runs backend?").

## Why

Found in the several-repos first-repo audit: the dialog had no repo to go by and saved a new app in the first repo,
which is often the wrong one. Turned down: saving in the "Runs in" repo (that setting is for ticket resources) and
adding apps only from each repo's settings page (the dialog is where users set a run command up).

## Changelog

- 2026-11-30: refined (0.4 regression issue 7): the form's ways in, as in a one-repo project; the title names the app.
