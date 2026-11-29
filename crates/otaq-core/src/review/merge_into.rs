//! **Merge into another ticket** (the Approve menu's "Merge into another ticket…"): the user squashes this ticket's
//! branch into another open ticket's branch (its host), so the two land together, in one PR if the host opens one.
//! The git steps are a helper's merge into its ticket's branch ([`crate::helpers::merge`]):
//!
//! 1. Refused while either worktree has uncommitted files ("SHOP-20 has 2 uncommitted files"): nothing is
//!    checkpointed or stashed.
//! 2. **The host's branch is merged into this ticket's**, in this ticket's worktree, never a rebase; the merge commit runs
//!    the user's hooks. A conflict or a refusal puts everything back and merges nothing; the ticket stays where it was.
//! 3. **Squash-merge** into the host's branch in the host's worktree: one commit named after this ticket, the user's
//!    hooks running as for any commit; a hook that refuses it leaves the host's worktree as it was.
//! 4. This ticket waits as Merged into the host. It isn't Done, so tickets waiting on it keep waiting; its worktree is
//!    removed and its branch kept (the Done cleanup's steps). The host goes back to the human check before its
//!    Delivery with the combined diff; with a PR open, Push to PR then carries the new commit. Which tickets went into
//!    which is the `merged_into` table ([`crate::store::merged_into`]).
//!
//! With several repos (tuq 122, 133, 136) the same steps run in each repo this ticket changed, all or nothing: a
//! repo it changed that the host doesn't have refuses first ("SHOP-41 changed admin, which SHOP-40 doesn't have"), a
//! conflict in any repo puts every repo back and names each repo's files, and the squashes land only once every repo
//! merged cleanly (`Review::merge_into_repos`).
//!
//! When the host is closed without landing (Close ticket, Mark closed), every ticket merged into it goes back to the
//! human check before its Delivery on its own kept branch ([`Review::host_closed`]): its worktree is added again from
//! that branch, and the host's commits that Otaq's merge brought into it come off again, so it can land alone or
//! be merged into another ticket. The host's worktree and branch are never touched.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Review;
use crate::board::merge_into::can_be_merged_in;
use crate::board::tickets::Ticket;
use crate::board::{BoardError, Refusal};
use crate::domain::{Actor, Status, TicketKey};
use crate::git::merge::uncommitted_files_message;
use crate::repos::heads::nested_within;
use crate::repos::{Heads, RepoHead};
use crate::session::SessionKind;

/// The answer to Merge into another ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MergeIntoOutcome {
    /// Squashed into the host's branch as `commit`: `ticket` waits as Merged into `into`, which is back in review.
    Merged {
        ticket: Box<Ticket>,
        into: Box<Ticket>,
        commit: String,
    },
    /// "SHOP-20 has 2 uncommitted files" (this ticket's or the host's): nothing was merged.
    RefusedUncommitted { files: Vec<String>, message: String },
    /// Merging the host's branch into this one conflicted on these files: everything was put back and nothing merged.
    Conflict { into: TicketKey, files: Vec<String> },
    /// With several repos (tuq 122): squashed into the host's branch in each repo this ticket changed, as `commits`.
    MergedInRepos {
        ticket: Box<Ticket>,
        into: Box<Ticket>,
        commits: Vec<RepoSquash>,
    },
    /// With several repos: merging the host's branch into this one conflicted in these repos. Every repo was put back
    /// and nothing merged in any (tuq 136).
    ConflictInRepos {
        into: TicketKey,
        repos: Vec<RepoConflict>,
    },
}

/// The squash commit on the host's branch in one repo ([`MergeIntoOutcome::MergedInRepos`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoSquash {
    /// The repo's id (`ProjectInfo.repos`).
    pub repo: String,
    pub name: String,
    pub commit: String,
}

/// One repo's conflicting files ([`MergeIntoOutcome::ConflictInRepos`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoConflict {
    /// The repo's name.
    pub repo: String,
    pub files: Vec<String>,
}

/// What the conflict says: "SHOP-20 conflicts with SHOP-18 in lib.ts: nothing was merged. SHOP-20 stays where it
/// was."
pub fn conflict_message(key: &TicketKey, into: &TicketKey, files: &[String]) -> String {
    format!(
        "{key} conflicts with {into} in {}: nothing was merged. {key} stays where it was.",
        files.join(", ")
    )
}

/// [`conflict_message`] with several repos, each conflict naming its repo: "SHOP-41 conflicts with SHOP-40 in backend
/// (lib.ts) and frontend (Header.tsx): nothing was merged. SHOP-41 stays where it was."
pub fn conflict_message_in(key: &TicketKey, into: &TicketKey, repos: &[RepoConflict]) -> String {
    let named: Vec<String> = repos
        .iter()
        .map(|r| format!("{} ({})", r.repo, r.files.join(", ")))
        .collect();
    format!(
        "{key} conflicts with {into} in {}: nothing was merged. {key} stays where it was.",
        and_list(&named)
    )
}

/// "SHOP-41 changed admin, which SHOP-40 doesn't have": a ticket that started keeps the repos it started with (tuq
/// 133), so the host can't take this ticket's work in a repo it lacks.
pub fn missing_repos_message(key: &TicketKey, into: &TicketKey, repos: &[String]) -> String {
    format!(
        "{key} changed {}, which {into} doesn't have",
        and_list(repos)
    )
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl Review {
    /// **Merge into another ticket**: squashes `key`'s branch into `into`'s (see the module).
    pub async fn merge_into(
        &self,
        key: &str,
        into: &str,
        actor: &Actor,
    ) -> Result<MergeIntoOutcome, BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        // One merge at a time: a Local merge of the host must not run while its branch takes this one.
        let _one_at_a_time = inner.merging.lock().await;
        let ticket = board.ticket(key).await?;
        let host = board.ticket(into).await?;
        let flow = board.effective_flow(ticket.key.project.as_str()).await?;
        if !can_be_merged_in(&ticket, &flow) {
            let why = match ticket.flags.pr_number {
                Some(n) => format!("{} has PR #{n} open; push to it instead", ticket.key),
                None => format!(
                    "{} is {}; Merge into another ticket works on a ticket in the review before its Delivery",
                    ticket.key,
                    ticket.status.label()
                ),
            };
            return Err(BoardError::refused(Refusal::MoveRefused, why));
        }
        let hosts = board.merge_into_hosts(key).await?;
        if !hosts.iter().any(|h| h.id == host.id) {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} can't take {}: it must be a ticket of the same project and base that waits in the review \
                     before its Delivery, at its Delivery or with a PR open, with a branch",
                    host.key, ticket.key
                ),
            ));
        }
        for t in [&ticket, &host] {
            if inner
                .sessions
                .running_of(&t.id, SessionKind::Delivery)
                .is_some()
            {
                return Err(BoardError::refused(
                    Refusal::AlreadyRunning,
                    format!("{}'s Delivery is running", t.key),
                ));
            }
        }
        // Two one-repo tickets in one repo merge as always; several repos, or one-repo tickets in different repos of a
        // several-repo project (one started before a repo was added or removed), go repo by repo.
        let one_repo = match (ticket.repos.as_slice(), host.repos.as_slice()) {
            ([mine], [theirs]) if mine.repo == theirs.repo => Some(mine.repo.clone()),
            _ => None,
        };
        let Some(repo_id) = one_repo else {
            return self.merge_into_repos(&ticket, &host, actor).await;
        };
        let branch = branch_of(&ticket)?;
        let host_branch = branch_of(&host)?;
        let ticket_wt = worktree_of(&ticket)?;
        let host_wt = worktree_of(&host)?;
        let project = board.project(ticket.key.project.as_str()).await?;
        let repo = PathBuf::from(&checkout_of(board, &ticket, &repo_id).await?);
        // With the project's variables: the merge commit and the squash commit run the user's hooks (ENV-02).
        let git = board.project_git(&project.key).await?;

        // 1. Both worktrees clean.
        for (t, folder) in [(&ticket, &ticket_wt), (&host, &host_wt)] {
            let files = git.uncommitted_files(folder).await?;
            if !files.is_empty() {
                return Ok(MergeIntoOutcome::RefusedUncommitted {
                    message: uncommitted_files_message(&t.key.to_string(), files.len()),
                    files,
                });
            }
        }

        // 2. The host's branch merged into this ticket's, in this ticket's worktree (clean, by step 1), never a rebase:
        // by its name, so the message is git's plain "Merge branch …"; the merge commit runs the user's hooks.
        let branch_ref = format!("refs/heads/{branch}");
        let before = git.resolve(&repo, &branch_ref).await?;
        let onto = git
            .resolve(&repo, &format!("refs/heads/{host_branch}"))
            .await?
            .ok_or_else(|| {
                BoardError::refused(
                    Refusal::NoBranch,
                    format!("{}'s branch {host_branch} is gone", host.key),
                )
            })?;
        if let Some(files) = git.merge_in(&ticket_wt, host_branch).await? {
            return Ok(MergeIntoOutcome::Conflict {
                into: host.key,
                files,
            });
        }
        // Otaq's own update isn't a change to review (GIT-05), whatever happens next.
        if let (Some(before), Some(after)) = (before, git.resolve(&repo, &branch_ref).await?) {
            board
                .record_otaq_update(&ticket.id, &before, &after)
                .await?;
        }
        let range = format!("{onto}..{branch}");
        let subjects = git
            .run(
                &repo,
                &["log", "--reverse", "--no-merges", "--format=%s", &range],
            )
            .await?;
        if subjects.trim().is_empty() {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} has nothing to merge into {}: its branch has no commits of its own",
                    ticket.key, host.key
                ),
            ));
        }

        // 3. The squash, in the host's worktree: one commit named after this ticket.
        let mut message = format!("{}: {}\n\n", ticket.key, ticket.title);
        for subject in subjects.lines().filter(|s| !s.trim().is_empty()) {
            message.push_str(&format!("- {subject}\n"));
        }
        crate::helpers::merge::squash(&git, &host_wt, branch, &message).await?;
        let commit = git
            .run(&host_wt, &["rev-parse", "HEAD"])
            .await?
            .trim()
            .to_owned();

        // 4. Merged into the host, which is back in review; this ticket's worktree goes, its branch stays.
        let commits = Heads::one(repo_id, &commit);
        let (merged, host) = board
            .record_merged_into(&ticket, &host, &commits, actor)
            .await?;
        if let Err(e) = self.finish(&merged).await {
            tracing::warn!(ticket = %merged.key, error = %e, "cleanup after merging into another ticket failed");
        }
        // The host's branch changed: the early conflict flag of the tickets in Review that merge into the same base.
        if let Err(e) = self
            .flag_conflicts(
                &ticket.key.project.to_string(),
                &repo,
                ticket.base().branch(),
            )
            .await
        {
            tracing::warn!(error = %e, "can't test-merge the tickets in Review");
        }
        Ok(MergeIntoOutcome::Merged {
            ticket: Box::new(board.ticket_by_id(&merged.id).await?),
            into: Box::new(board.ticket_by_id(&host.id).await?),
            commit,
        })
    }
}

/// One repo `ticket` changed, as merging it into its host prepares it: its rows in both tickets and their branches.
struct InRepo {
    name: String,
    repo_id: String,
    /// The user's checkout, where both tickets' branches are.
    checkout: PathBuf,
    branch: String,
    worktree: PathBuf,
    host_branch: String,
    host_worktree: PathBuf,
    /// The ticket's branch before the host's was merged into it.
    before: Option<String>,
    /// The host's branch before the squash.
    onto: String,
}

impl Review {
    /// [`Self::merge_into`] when either ticket has several repos (tuq 122, 133, 136): in each repo `ticket` changed,
    /// its branch into `host`'s there, all or nothing. Every repo is prepared before any host branch moves:
    ///
    /// 1. A repo `ticket` changed that `host` doesn't have (it started without it, 133) refuses: "SHOP-41 changed
    ///    admin, which SHOP-40 doesn't have". So do uncommitted files in any of `ticket`'s worktrees, or in `host`'s
    ///    in a repo it takes ("SHOP-40 has 2 uncommitted files in backend").
    /// 2. The host's branch is merged into this ticket's in every repo it changed. A conflict in any puts every repo
    ///    back and merges nothing; the outcome names each repo's files.
    /// 3. The squash into the host's branch in each repo with commits of this ticket's own; a refused one puts back
    ///    the repos squashed before it.
    async fn merge_into_repos(
        &self,
        ticket: &Ticket,
        host: &Ticket,
        actor: &Actor,
    ) -> Result<MergeIntoOutcome, BoardError> {
        let board = &self.inner.board;
        let pool = board.store().pool();
        let project = board.project(ticket.key.project.as_str()).await?;
        // With the project's variables: the merge commits and the squash commits run the user's hooks (ENV-02).
        let git = board.project_git(&project.key).await?;
        let mine = crate::repos::tickets::of_ticket(pool, &ticket.id).await?;
        let theirs = crate::repos::tickets::of_ticket(pool, &host.id).await?;
        let changed = crate::repos::tickets::changed(pool, &git, &ticket.id).await?;
        let nothing = || {
            BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} has nothing to merge into {}: its branch has no commits of its own",
                    ticket.key, host.key
                ),
            )
        };
        if changed.is_empty() {
            return Err(nothing());
        }
        // A started ticket keeps the repos it started with (133): the host can't take a repo it lacks.
        let missing: Vec<String> = changed
            .iter()
            .filter(|row| !theirs.iter().any(|h| h.repo_id == row.repo_id))
            .map(|row| row.name.clone())
            .collect();
        if !missing.is_empty() {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                missing_repos_message(&ticket.key, &host.key, &missing),
            ));
        }
        let mut repos: Vec<InRepo> = Vec::new();
        for row in &changed {
            let Some(theirs) = theirs.iter().find(|h| h.repo_id == row.repo_id) else {
                continue;
            };
            let in_repo = |text: String| format!("{text} in {}", row.name);
            let branch = row.branch_name.clone().ok_or_else(|| {
                BoardError::refused(
                    Refusal::NoBranch,
                    in_repo(format!("{} has no branch", ticket.key)),
                )
            })?;
            let host_branch = theirs.branch_name.clone().ok_or_else(|| {
                BoardError::refused(
                    Refusal::NoBranch,
                    in_repo(format!("{} has no branch", host.key)),
                )
            })?;
            let worktree = |t: &Ticket, w: &Option<String>| {
                w.as_deref()
                    .map(PathBuf::from)
                    .filter(|w| w.is_dir())
                    .ok_or_else(|| {
                        BoardError::refused(
                            Refusal::NoWorktree,
                            in_repo(format!("{} has no worktree", t.key)),
                        )
                    })
            };
            let checkout = PathBuf::from(&row.path);
            let onto = git
                .resolve(&checkout, &format!("refs/heads/{host_branch}"))
                .await?
                .ok_or_else(|| {
                    BoardError::refused(
                        Refusal::NoBranch,
                        in_repo(format!("{}'s branch {host_branch} is gone", host.key)),
                    )
                })?;
            repos.push(InRepo {
                name: row.name.clone(),
                repo_id: row.repo_id.clone(),
                worktree: worktree(ticket, &row.worktree_path)?,
                host_worktree: worktree(host, &theirs.worktree_path)?,
                before: git
                    .resolve(&checkout, &format!("refs/heads/{branch}"))
                    .await?,
                checkout,
                branch,
                host_branch,
                onto,
            });
        }

        // 1. Clean: every worktree of this ticket (they go once it's merged), and the host's in the repos it takes.
        let worktrees_of = |rows: &[crate::repos::TicketRepo]| -> Vec<(String, PathBuf)> {
            rows.iter()
                .filter_map(|r| Some((r.name.clone(), PathBuf::from(r.worktree_path.as_ref()?))))
                .filter(|(_, w)| w.is_dir())
                .collect()
        };
        let my_worktrees = worktrees_of(&mine);
        let their_worktrees: Vec<(String, PathBuf)> = worktrees_of(&theirs)
            .into_iter()
            .filter(|(name, _)| repos.iter().any(|r| &r.name == name))
            .collect();
        let all_theirs = worktrees_of(&theirs);
        for (t, folders, all) in [
            (ticket, &my_worktrees, &my_worktrees),
            (host, &their_worktrees, &all_theirs),
        ] {
            for (name, folder) in folders {
                let nested = nested_within(folder, all.iter().map(|(_, w)| w.as_path()));
                let files = crate::helpers::room::uncommitted(&git, folder, &nested).await?;
                if !files.is_empty() {
                    return Ok(MergeIntoOutcome::RefusedUncommitted {
                        message: format!(
                            "{} in {name}",
                            uncommitted_files_message(&t.key.to_string(), files.len())
                        ),
                        files: files.iter().map(|f| format!("{name}/{f}")).collect(),
                    });
                }
            }
        }

        // 2. The host's branch merged into this ticket's in every repo (each clean, by step 1), never a rebase; a
        // conflict anywhere puts every repo back.
        let mut conflicts: Vec<RepoConflict> = Vec::new();
        let mut merged: Vec<&InRepo> = Vec::new();
        for r in &repos {
            match git.merge_in(&r.worktree, &r.host_branch).await? {
                Some(files) => conflicts.push(RepoConflict {
                    repo: r.name.clone(),
                    files,
                }),
                None => merged.push(r),
            }
        }
        let put_back = async |merged: &[&InRepo]| {
            for r in merged {
                let Some(before) = &r.before else { continue };
                if let Err(e) = git
                    .run(&r.worktree, &["reset", "--quiet", "--hard", before])
                    .await
                {
                    tracing::warn!(repo = r.name, error = %e, "can't put a merged repo back");
                }
            }
        };
        if !conflicts.is_empty() {
            put_back(&merged).await;
            return Ok(MergeIntoOutcome::ConflictInRepos {
                into: host.key.clone(),
                repos: conflicts,
            });
        }
        // The commits of its own in each repo: a repo whose work the host already has squashes nothing.
        let mut subjects: Vec<(&InRepo, String)> = Vec::new();
        for r in &repos {
            let range = format!("{}..{}", r.onto, r.branch);
            let own = git
                .run(
                    &r.checkout,
                    &["log", "--reverse", "--no-merges", "--format=%s", &range],
                )
                .await?;
            if !own.trim().is_empty() {
                subjects.push((r, own));
            }
        }
        if subjects.is_empty() {
            put_back(&merged).await;
            return Err(nothing());
        }
        // Otaq's own update isn't a change to review (GIT-05), whatever happens next.
        for r in &repos {
            let after = git
                .resolve(&r.checkout, &format!("refs/heads/{}", r.branch))
                .await?;
            if let (Some(before), Some(after)) = (&r.before, after) {
                board
                    .record_otaq_update_in(&ticket.id, &r.repo_id, before, &after)
                    .await?;
            }
        }

        // 3. The squash in the host's worktree of each repo: one commit named after this ticket. A refused one puts
        // back the repos squashed before it.
        let mut squashed: Vec<RepoSquash> = Vec::new();
        for (r, own) in &subjects {
            let mut message = format!("{}: {}\n\n", ticket.key, ticket.title);
            for subject in own.lines().filter(|s| !s.trim().is_empty()) {
                message.push_str(&format!("- {subject}\n"));
            }
            if let Err(e) =
                crate::helpers::merge::squash(&git, &r.host_worktree, &r.branch, &message).await
            {
                for done in &squashed {
                    let Some((back, _)) = subjects.iter().find(|(s, _)| s.repo_id == done.repo)
                    else {
                        continue;
                    };
                    if let Err(e) = git
                        .run(
                            &back.host_worktree,
                            &["reset", "--quiet", "--hard", &back.onto],
                        )
                        .await
                    {
                        tracing::warn!(repo = back.name, error = %e, "can't put a squashed repo back");
                    }
                }
                return Err(e);
            }
            let commit = git
                .run(&r.host_worktree, &["rev-parse", "HEAD"])
                .await?
                .trim()
                .to_owned();
            squashed.push(RepoSquash {
                repo: r.repo_id.clone(),
                name: r.name.clone(),
                commit,
            });
        }

        // 4. Merged into the host, which is back in review; this ticket's room goes, its branches stay.
        let commits = Heads::new(
            squashed
                .iter()
                .map(|s| RepoHead {
                    repo: s.repo.clone(),
                    sha: s.commit.clone(),
                })
                .collect(),
        );
        let (merged, host) = board
            .record_merged_into(ticket, host, &commits, actor)
            .await?;
        if let Err(e) = self.finish(&merged).await {
            tracing::warn!(ticket = %merged.key, error = %e, "cleanup after merging into another ticket failed");
        }
        Ok(MergeIntoOutcome::MergedInRepos {
            ticket: Box::new(board.ticket_by_id(&merged.id).await?),
            into: Box::new(board.ticket_by_id(&host.id).await?),
            commits: squashed,
        })
    }
}

impl Review {
    /// `host` was closed without landing: every ticket merged into it goes back to review on its own branch (see the
    /// module). A ticket whose worktree can't be added again still goes back; the failure is logged. The tickets that
    /// went back.
    pub(crate) async fn host_closed(&self, host: &Ticket, actor: &Actor) -> Vec<Ticket> {
        let board = &self.inner.board;
        let merged_in = match board.merged_in(&host.key.to_string()).await {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(host = %host.key, error = %e, "can't list the tickets merged into the closed ticket");
                return Vec::new();
            }
        };
        let mut back = Vec::new();
        for row in merged_in {
            let ticket = match board.ticket_by_id(&row.ticket_id).await {
                Ok(t) if t.status == Status::MergedInto => t,
                // Rows stay after the host landed, as the record: only a ticket still waiting for it goes back.
                Ok(_) => continue,
                Err(e) => {
                    tracing::warn!(ticket = %row.key, error = %e, "can't read a ticket merged into the closed one");
                    continue;
                }
            };
            let again = match ticket.repos.len() > 1 {
                true => self.own_room_again(&ticket, &row.commits).await,
                false => self.own_worktree_again(&ticket, &row.commit).await,
            };
            if let Err(e) = again {
                tracing::warn!(ticket = %ticket.key, error = %e, "can't add the worktree again on its own branch");
            }
            match board.record_host_closed(&ticket, host, actor).await {
                Ok(t) => back.push(t),
                Err(e) => {
                    tracing::warn!(ticket = %ticket.key, error = %e, "can't send it back to review");
                }
            }
        }
        // The early conflict flag reads one repo (a several-repo ticket's work is tested when it's delivered): the one
        // repo of the first ticket back.
        if let Some(first) = back.first().filter(|t| t.repos.len() <= 1)
            && let Some(repo) = first.one_repo()
            && let Ok(checkout) = checkout_of(board, first, &repo.repo).await
            && let Err(e) = self
                .flag_conflicts(
                    &first.key.project.to_string(),
                    &PathBuf::from(checkout),
                    first.base().branch(),
                )
                .await
        {
            tracing::warn!(error = %e, "can't test-merge the tickets in Review");
        }
        back
    }

    /// Adds `ticket`'s worktree again on its own kept branch, as a reopened ticket's start does, then takes the host's
    /// commits off it: Otaq had merged the host's branch into it, at the parent of `squash` (the squash commit on the
    /// host's branch), and the branch goes back to the commit before that merge. Anything else on the branch since
    /// leaves it as it was.
    async fn own_worktree_again(&self, ticket: &Ticket, squash: &str) -> Result<(), BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let branch = branch_of(ticket)?.to_owned();
        let project = board.project(ticket.key.project.as_str()).await?;
        // Its one repo, whichever of the project's it is.
        let repo_id = ticket
            .one_repo()
            .map(|r| r.repo.clone())
            .ok_or_else(|| BoardError::NotFound(ticket.key.to_string()))?;
        let repo = PathBuf::from(&checkout_of(board, ticket, &repo_id).await?);
        // With the project's variables: `worktree add` runs the user's hooks (ENV-02).
        let git = board.project_git(&project.key).await?;
        let repo_name = repo
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| project.name.clone());
        let path = inner
            .data
            .worktree_path(&repo_name, &ticket.key.to_string())
            .map_err(|e| BoardError::refused(Refusal::NoWorktree, e.to_string()))?;
        crate::start::worktree::add_worktree(&git, &repo, &path, &branch)
            .await
            .map_err(|e| BoardError::refused(Refusal::NoWorktree, e.to_string()))?;
        let mut tx = board.store().begin_write().await?;
        sqlx::query("UPDATE tickets SET worktree_kept = FALSE WHERE id = ?")
            .bind(&ticket.id)
            .execute(&mut *tx)
            .await?;
        crate::repos::tickets::set(
            &mut *tx,
            &ticket.id,
            &repo_id,
            crate::repos::tickets::Field::Worktree,
            Some(&path.display().to_string()),
        )
        .await?;
        tx.commit().await?;
        if let Some((before, after)) =
            host_commits_off(board, &git, ticket, &repo_id, &repo, &path, &branch, squash).await?
        {
            // Otaq's own update isn't a change to review (GIT-05).
            board
                .record_otaq_update(&ticket.id, &before, &after)
                .await?;
        }
        Ok(())
    }

    /// [`Self::own_worktree_again`] for a ticket with several repos (tuq 122): its whole room again on its kept
    /// branches, as a reopened ticket's start makes it, then the host's commits off each repo it was merged in
    /// (`squashes`, the squash commit on the host's branch in each).
    async fn own_room_again(&self, ticket: &Ticket, squashes: &Heads) -> Result<(), BoardError> {
        let inner = &self.inner;
        let board = &inner.board;
        let prepared =
            crate::start::worktree::prepare_room(board, &inner.data, &ticket.key.to_string())
                .await
                .map_err(|e| BoardError::refused(Refusal::NoWorktree, e.to_string()))?;
        sqlx::query("UPDATE tickets SET worktree_kept = FALSE WHERE id = ?")
            .bind(&ticket.id)
            .execute(board.store().pool())
            .await?;
        let project = board.project(ticket.key.project.as_str()).await?;
        let git = board.project_git(&project.key).await?;
        let rows = crate::repos::tickets::of_ticket(board.store().pool(), &ticket.id).await?;
        for squash in squashes.iter() {
            let (Some(row), Some(worktree)) = (
                rows.iter().find(|r| r.repo_id == squash.repo),
                prepared.worktrees.iter().find(|w| w.repo_id == squash.repo),
            ) else {
                continue;
            };
            let repo = PathBuf::from(&row.path);
            if let Some((before, after)) = host_commits_off(
                board,
                &git,
                ticket,
                &row.repo_id,
                &repo,
                &worktree.path,
                &worktree.branch,
                &squash.sha,
            )
            .await?
            {
                board
                    .record_otaq_update_in(&ticket.id, &row.repo_id, &before, &after)
                    .await?;
            }
        }
        Ok(())
    }
}

/// Takes the host's commits off `ticket`'s `branch` in one repo (`repo`, its worktree at `path`): Otaq had merged the
/// host's branch into it, at the parent of `squash` (the squash commit on the host's branch), and the branch goes back
/// to the commit before that merge; only when the branch still stands on the host's there. Anything else on the
/// branch since leaves it as it was. Where the branch moved from and to, when it did.
#[allow(clippy::too_many_arguments)]
async fn host_commits_off(
    board: &crate::board::Board,
    git: &crate::git::Git,
    ticket: &Ticket,
    repo_id: &str,
    repo: &Path,
    path: &Path,
    branch: &str,
    squash: &str,
) -> Result<Option<(String, String)>, BoardError> {
    let Some(base) = crate::repos::tickets::row(board.store().pool(), &ticket.id, repo_id)
        .await?
        .and_then(|row| row.base_sha)
    else {
        return Ok(None);
    };
    let branch_ref = format!("refs/heads/{branch}");
    let Some(before) = git.resolve(repo, &branch_ref).await? else {
        return Ok(None);
    };
    let Ok(onto) = git.run(repo, &["rev-parse", &format!("{squash}^")]).await else {
        return Ok(None);
    };
    let onto = onto.trim();
    let is_ancestor = async |a: &str, b: &str| {
        git.run(repo, &["merge-base", "--is-ancestor", a, b])
            .await
            .is_ok()
    };
    if onto == base || !is_ancestor(onto, &before).await || is_ancestor(onto, &base).await {
        return Ok(None);
    }
    if !git.uncommitted_files(path).await?.is_empty() {
        return Ok(None);
    }
    // Otaq's merge of the host's branch is the branch's head (its second parent the host's tip then): the branch goes
    // back to its first parent. A fast-forward onto the host's tip goes back to the base.
    let parents = git
        .run(repo, &["rev-list", "--parents", "-n", "1", &before])
        .await?;
    let parents: Vec<&str> = parents.split_whitespace().skip(1).collect();
    let back_to = match parents.as_slice() {
        [own, host] if *host == onto => own.to_string(),
        _ if before == onto => base.clone(),
        _ => return Ok(None),
    };
    if let Err(e) = git
        .run(path, &["reset", "--quiet", "--hard", &back_to])
        .await
    {
        tracing::warn!(ticket = %ticket.key, error = %e, "the host's commits don't come off its branch; left as it was");
        return Ok(None);
    }
    Ok(git
        .resolve(repo, &branch_ref)
        .await?
        .map(|after| (before, after)))
}

/// The user's checkout of `ticket`'s repo `repo_id`, from its row there.
async fn checkout_of(
    board: &crate::board::Board,
    ticket: &Ticket,
    repo_id: &str,
) -> Result<String, BoardError> {
    crate::repos::tickets::row(board.store().pool(), &ticket.id, repo_id)
        .await?
        .map(|row| row.path)
        .ok_or_else(|| BoardError::NotFound(format!("{} has no repo {repo_id}", ticket.key)))
}

fn branch_of(ticket: &Ticket) -> Result<&str, BoardError> {
    ticket.branch().ok_or_else(|| {
        BoardError::refused(Refusal::NoBranch, format!("{} has no branch", ticket.key))
    })
}

fn worktree_of(ticket: &Ticket) -> Result<PathBuf, BoardError> {
    ticket
        .worktree()
        .map(PathBuf::from)
        .filter(|w| Path::new(w).is_dir())
        .ok_or_else(|| {
            BoardError::refused(
                Refusal::NoWorktree,
                format!("{} has no worktree", ticket.key),
            )
        })
}
