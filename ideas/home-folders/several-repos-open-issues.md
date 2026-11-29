# several-repos · open issues for a follow-up agent

- **Date:** 2026-11-29
- **Branch:** `several-repos` (all 15 pieces, the real-app fixes, tuq 142 and 143, and the fixes for items 1 and 3 merged)
- **Found by:** the final Windows real-tool check (VMPal "Windows", ARM64, build 097522e2) and earlier passes
- **Background:** `tuq/plans/several-repos.md` (read "Rules every piece keeps" and the `--add-dir` rule),
  `tuq/tech-specs/several-repos.md`, `tuq/decisions/` 121–143. The several-repos decisions are numbered 121–141.

Each item below is self-contained: what happens, the evidence, where the code is, what a fix must do, and how to test
it. Items 1 (`git push -u` upstream) and 3 (`packed-refs.lock`) of the same check are fixed separately and are not
here.

## Setting up a worktree

- Start from `several-repos`. In a fresh git worktree `plugin/skills` (the otaq-skills submodule) is an empty folder,
  and its pinned commit is only in the maintainer's local submodule until it is pushed: `git submodule init`, then
  clone `<main checkout>/plugin/skills` into `plugin/skills` and check out the pinned commit. `git -C plugin/skills …`
  on an empty folder acts on your own repo, so check `git -C plugin/skills rev-parse HEAD` first.
- Build with `CARGO_INCREMENTAL=0`; unset `PORT` and every `OTAQ_*` variable for tests; use `cargo nextest` (plain
  `cargo test` runs this Mac out of pseudo-terminals); `npm ci` in `crates/otaq-desktop` for UI tests.
- Keep the guards green: `naming_literals::names_are_spelled_out_only_in_the_naming_module`,
  `adapter_boundary::each_tool_is_known_only_by_its_adapter`, `plugin_texts`, the protocol snapshot and ts-rs
  freshness (regenerate through their update paths). `PROTOCOL_VERSION` is 17.
- A one-repo project must behave and read exactly as today.

## 2. The PR delivery session gets no room launch additions

**What happens.** In a several-repo room the Dev, checker and helper sessions get the room's launch additions: Codex's
`--add-dir` for each repo worktree's git folders (its `.git/worktrees/<name>` and the checkout's `objects`, `refs`,
`logs`; never `config` or `hooks`) and the `GIT_CONFIG_COUNT` / `KEY_n` / `VALUE_n` entries. The Open PR delivery
session gets none of them.

**Evidence.** Windows check, ticket TWO-3 (project without a home, Codex gpt-6-luna): the delivery session was launched
as `codex.exe … -m gpt-6-luna "$otaq:open-pr …"` with no `--add-dir`. Its `git -C backend push origin <b>` printed
`error: update_ref failed for ref 'refs/remotes/origin/otaq/TWO-3': cannot lock ref … unable to create directory`,
so the tracking ref wasn't written; the same push from the Dev session (which has the folders) wrote it.

**Where.** The delivery launch is in `crates/otaq-core/src/pr/service.rs`, not `session/deliveries.rs` (which only types
messages): `start_delivery` (~l.872, a new `LaunchRole::Delivery` session) and `resume` (~l.1440, which resumes a
Delivery or the ticket's Agent conversation). Neither calls `repos::config::add_to_launch`
(`crates/otaq-core/src/repos/config.rs`), so even the Dev agent resumed for a PR step loses its servers and git
folders. The message writer goes through the same two functions (`ask_for_message`, ~l.1226). Answer sessions
(`messages/answering.rs` ~l.385) don't call it either, but their skill says "change nothing", so they need no git
folders. Codex's additions: `agent_tools/codex/launch.rs` (`add_repo_git_folders`, `ROOM_GIT_CONFIG`), folders from
`repos::room::git_write_folders`.

**A head start.** An earlier agent wrote a patch for this (and for 4 and 5) and took it back out: see
`ideas/home-folders/several-repos-items-2-4-5.patch` and its unfinished test
`ideas/home-folders/several-repos-item-2-delivery_launch.rs`. It built, but its tests were never run; read it, don't
apply it blindly. It splits `repos/config.rs` into `add_to_launch` and a git-only `add_git_to_launch` (sharing a
`several_repo_room` helper), gives a Delivery-kind launch the git parts only and an Agent-kind resume the full
additions.

**What a fix must do.**
- Give delivery sessions in several-repo rooms the git parts of the launch additions (folders and env).
- Keep piece 7's choice that delivery and answer sessions get no repos' MCP servers, unless there is a reason a
  delivery needs them: split `add_to_launch` so the git parts can be added without the servers.
- Check the answer sessions and the delivery-message writer for the same gap and decide per kind.
- A one-repo delivery launch stays byte for byte as today.

**Test.** A delivery launch in a two-repo room carries the git folders and the `GIT_CONFIG_*` env and no MCP config; a
one-repo delivery launch is unchanged. Windows confirmation: in the VM, a Codex Open PR delivery in a home-less room
writes `refs/remotes/origin/<b>` in each repo.

## 4. The merge dialog lists repos that won't land

**What happens.** In a project with four repos where a ticket changed only backend and frontend, the Approve & merge
dialog's body read "Squashed into one commit in each repo: backend into main, frontend into develop, sr-shop into
main, admin into main". Only backend and frontend landed; nothing landed in sr-shop (the home) or admin.

**Evidence.** Windows check, ticket SHOP-13: merged backend `main` a34da69 and frontend `develop` 53bf259; frontend
`main`, the home and admin untouched. The title and button were right ("Approve & merge into main and develop"); only
the body's lead listed every repo.

**Where (cause found).** `crates/otaq-desktop/src/api/review.rs` `approve` builds `ApproveFacts.tickets` from
`ticket.list` (`board.tickets()`), which never sets `TicketRepoInfo.changed`; only `board_snapshot` →
`mark_changed_repos` (`crates/otaq-core/src/board/snapshot.rs` ~l.133) does. So in the real app `review_page.rs`
`as_read`, `merged_repos` and `merge_lead` always fall back to "every repo not landed";
`the_merge_lead_names_each_repo_it_changed` only passes because it sets `changed` by hand. The service's target line
(`board/merge.rs` `merge_target` → `merge_targets`) also includes every repo with a branch, changed or not, which
feeds the dialog title and the Approve menu: fix that too. The earlier patch (see item 2) used the already-sent
`MergeProposal.repos` (`commits_per_repo`): repos with commits > 0 that haven't landed, which matches what
`review/several.rs` lands, with no protocol change.

**What a fix must do.** List only the repos that will land: changed and not yet landed. Use the same source as the
merge itself (`review/several.rs` picks changed, not-landed repos) so the dialog and the merge can't disagree. Don't
fall back to every repo; if the changed set can't be read, say so rather than guess.

**Test.** A three- or four-repo project where a ticket changed two: the dialog lead names exactly those two; a
one-repo dialog is unchanged.

## 5. The delivery-message writer's session stays alive after it finishes

**What happens.** After the Claude Code (haiku) session that writes the delivery (merge or PR) message finished, its
session stayed alive. It was counted in "running" and the ticket's card showed "Claude Code · 6m" and counting while
the ticket waited in Review.

**Evidence.** Windows check, ticket SHOP-12: the message writer finished at 09:24:54; minutes later the session was
still alive and the card still showed the running time.

**Not a regression: it's the same on `main`** (a one-repo ticket does it too). `Request::TicketDeliveryMessage`
(`crates/otaq-core/src/service/board_requests.rs` ~l.1120; ~l.1018 on `main`) only stores the message. A Delivery
session stops only when the ticket leaves Review (`recovery/mod.rs` `delivery_outlived`) or after `pr opened`
(`end_delivery`). tuq decision 010 says only "once the ticket is delivered, closed or sent back, its message session
stops", so a finished writer stays alive, counted as running, for as long as Review lasts.

**What a fix must do.** Once its message is written and nothing is pending, the writer's session must stop counting
as running and stop showing a running time on the card. The earlier patch (see item 2) did it on the turn-end path:
in `service/mod.rs` `after_signal`, when a turn ends and `deliver_if_ready` typed nothing, call a new
`Prs::delivery_turn_ended`, which stops a Delivery-kind session only when the ticket is WaitingForYou, no PR flow is
under way, the message is ready and nothing is pending; Approve & open PR then resumes that conversation through the
existing resume path. Check that reading against decision 010 (it may need a changelog refinement) before building
it.

**Test.** A message-writer session that has written its message is no longer counted as running and the card shows no
running time; covers one repo and several.

## Also still open (not for this agent unless asked)

- **tuq 115** (an OpenCode limit holds only agents on the same provider) was never built, on `main` or here; the
  maintainer chose to build it as its own piece after several-repos merges.
- **OpenCode wasn't rerun** in the final Windows check (its free models hit their daily limit); an earlier pass showed
  classic repo plugins routing and refusing correctly.
- **The tuq plugin's update for 141** (writing `tuq/` into a repo in a project without a home) lives in the tuq
  plugin's own repository.
- **The otaq-skills submodule branches** `several-repos-piece-6`, `several-repos-piece-11` and `several-repos-fixes`
  (the pinned one, 497d265) exist only in the maintainer's local `plugin/skills` until pushed.
