//! **Follow up on a closed repo** (tuq 136; several-repos piece 12, frames E3-A1, E3-A2): a ticket whose PRs ended
//! mixed ("Done · partly merged") offers **Follow up on frontend** on each repo whose PR was marked closed. It files a
//! new ticket in Backlog, "Follow up on SHOP-40 in frontend", that picks the work up where the closed PR left it:
//!
//! - **frontend starts from the closed PR's branch.** The new ticket's row there gets `start_from` (the branch the
//!   PR was on, `ticket_repos.branch_name`) and the old row's base branch; its start makes `otaq/SHOP-47` at that
//!   branch's head (the user's checkout's branch, or its remote's when that is newer or the only one) and records
//!   where it left the base, so frontend counts as changed and delivers the whole of its work
//!   ([`crate::start::worktree`]). The other repos start at their base, as any new ticket's.
//! - **It carries the closed PR's link and its review comments**, read once now through the PR's own provider, as
//!   Send back with PR comments reads them ([`Board::feedback_of`]). Otaq never watches PRs, so it doesn't know why
//!   the PR closed: the reason the ticket gives is those comments (`DESIGN-AGENT-FOLLOWUP-3.md` §6). They go in its
//!   description, which its agent reads.
//! - **A ticket never delivers part of itself a second time:** the old ticket stays as it ended; only the new one
//!   delivers frontend. Its row in the repo names the follow-up (`followed_up_by`), so the repo is followed up once;
//!   deleting the follow-up offers it again.
//!
//! A one-repo ticket, or one fully merged or fully closed, has nothing to follow up.

use std::ffi::OsString;
use std::path::Path;

use serde_json::json;
use sqlx::{Sqlite, Transaction};

use super::tickets::{EventKind, NewTicketInput, Ticket, record_event};
use super::{Board, BoardError, Refusal};
use crate::domain::{Actor, Status};
use crate::pr::comments::{PrComment, PrFeedback};

/// What a follow-up ticket's creation records with it, in its transaction.
#[derive(Debug, Clone)]
pub(crate) struct FollowUpOf {
    /// The partly merged ticket: its id and key (`SHOP-40`).
    pub ticket_id: String,
    pub key: String,
    /// The repo that didn't land: its id and name (`frontend`).
    pub repo_id: String,
    pub repo_name: String,
    /// The closed PR's branch, where the new ticket starts in that repo.
    pub branch: String,
    /// The branch the closed PR went into: the new ticket merges there too.
    pub base_branch: Option<String>,
}

impl FollowUpOf {
    /// Inside the new ticket's creation: its row in the repo starts from the PR's branch; the old ticket's row names it,
    /// unless another Follow up got there first; the old ticket's History says it filed it.
    pub(crate) async fn record_in(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        new_id: &str,
        new_key: &str,
        title: &str,
        actor: &Actor,
    ) -> Result<(), BoardError> {
        let set = sqlx::query(
            "UPDATE ticket_repos SET start_from = ?, base_branch = COALESCE(?, base_branch)
             WHERE ticket_id = ? AND repo_id = ?",
        )
        .bind(&self.branch)
        .bind(self.base_branch.as_deref().filter(|b| !b.is_empty()))
        .bind(new_id)
        .bind(&self.repo_id)
        .execute(&mut **tx)
        .await?;
        if set.rows_affected() == 0 {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!(
                    "{} is no longer one of the project's repos, so it can't be followed up",
                    self.repo_name
                ),
            ));
        }
        let named = sqlx::query(
            "UPDATE ticket_repos SET followed_up_by = ?
             WHERE ticket_id = ? AND repo_id = ? AND followed_up_by IS NULL",
        )
        .bind(new_id)
        .bind(&self.ticket_id)
        .bind(&self.repo_id)
        .execute(&mut **tx)
        .await?;
        if named.rows_affected() == 0 {
            return Err(BoardError::refused(
                Refusal::MoveRefused,
                format!("{} in {} is followed up already", self.key, self.repo_name),
            ));
        }
        record_event(
            tx,
            &self.ticket_id,
            EventKind::CreatedTicket,
            actor,
            json!({"child": new_key, "title": title, "to": Status::Backlog}),
        )
        .await
    }
}

/// The follow-up's title: "Follow up on SHOP-40 in frontend" (E3-A2).
pub fn title(key: &str, repo: &str) -> String {
    format!("Follow up on {key} in {repo}")
}

/// The follow-up's description (E3-A2): what to finish, where it starts, the closed PR's link, and the PR's review
/// comments, which are the only reason Otaq has for its closing.
pub fn body(
    key: &str,
    repo: &str,
    branch: &str,
    pr_url: Option<&str>,
    feedback: Option<&PrFeedback>,
) -> String {
    body_read_at(key, repo, branch, pr_url, feedback, None)
}

/// [`body`], saying when the comments were read (`read_at`, "29 Nov 2026 at 3:05 pm"): they are a snapshot taken when
/// Follow up was pressed, and comments made on the PR later aren't in it.
pub fn body_read_at(
    key: &str,
    repo: &str,
    branch: &str,
    pr_url: Option<&str>,
    feedback: Option<&PrFeedback>,
    read_at: Option<&str>,
) -> String {
    let pr = match feedback {
        Some(f) => format!("PR #{}", f.number),
        None => "Its PR".to_owned(),
    };
    let comments = feedback.map_or(&[][..], |f| f.comments.as_slice());
    let mut out = format!(
        "Finish {key}\u{2019}s {repo} part: {pr} was closed unmerged. Pick up from its branch{}.\n\n",
        if comments.is_empty() {
            ""
        } else {
            " and address the review comments"
        }
    );
    out.push_str(&format!(
        "- **Starts from:** {repo}\u{2019}s branch `{branch}` from {key}\n"
    ));
    match pr_url {
        Some(url) => out.push_str(&format!("- **{pr} \u{b7} closed unmerged:** {url}\n")),
        None => out.push_str(&format!("- **{pr} \u{b7} closed unmerged**\n")),
    }
    let Some(feedback) = feedback else {
        return out;
    };
    out.push_str(&format!(
        "\n## Review comments from PR #{} \u{b7} {}\n\n",
        feedback.number,
        comments.len()
    ));
    if let Some(at) = read_at {
        out.push_str(&read_line(at));
    }
    if let Some(note) = &feedback.note {
        out.push_str(note);
        out.push('\n');
    } else if comments.is_empty() {
        out.push_str("The PR had no open review comments.\n");
    }
    for comment in comments {
        out.push_str(&comment_line(feedback.number, comment));
    }
    out
}

/// "Read from the PR on 29 Nov 2026 at 3:05 pm; comments made there later aren't here.", its own paragraph.
pub fn read_line(at: &str) -> String {
    format!("Read from the PR on {at}; comments made there later aren\u{2019}t here.\n\n")
}

/// "29 Nov 2026 at 3:05 pm", local time: when a follow-up read its PR's comments.
pub fn read_at(at_ms: i64) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let t = crate::local_time::local(at_ms)?;
    let month = MONTHS.get(usize::try_from(t.month).ok()?.checked_sub(1)?)?;
    let clock = super::ticket_comments::clock(at_ms)?;
    Some(format!("{} {month} {} at {clock}", t.day, t.year))
}

/// `- **aylin** on `src/Header.tsx:42`: Use the design system's Avatar.`, the text's further lines indented under it.
fn comment_line(number: u32, comment: &PrComment) -> String {
    let at = match (&comment.file, comment.line) {
        (Some(file), Some(line)) => format!("`{file}:{line}`"),
        (Some(file), None) => format!("`{file}`"),
        (None, _) => format!("PR #{number}"),
    };
    let text = comment.text.lines().collect::<Vec<_>>().join("\n  ");
    format!("- **{}** on {at}: {text}\n", comment.author)
}

impl Board {
    /// **Follow up on `repo`** (tuq 136): files a ticket in Backlog that picks up a partly merged ticket's work in a
    /// repo whose PR was marked closed, starting from that PR's branch, with the PR's link and review comments (read
    /// now, with the provider CLIs found on `path`). Refused for any other ticket or repo, and for a repo followed up
    /// already. The old ticket stays as it ended.
    pub async fn follow_up(
        &self,
        key: &str,
        repo: &str,
        path: &OsString,
        actor: &Actor,
    ) -> Result<Ticket, BoardError> {
        let ticket = self.ticket(key).await?;
        let refused = |message: String| Err(BoardError::refused(Refusal::MoveRefused, message));
        if !ticket.flags.partly_merged {
            return refused(format!(
                "{} isn\u{2019}t partly merged: only a repo whose PR closed while others merged is followed up",
                ticket.key
            ));
        }
        let Some(row) = crate::repos::tickets::row(self.store().pool(), &ticket.id, repo).await?
        else {
            return Err(BoardError::NotFound(format!(
                "{} has no repo {repo}",
                ticket.key
            )));
        };
        if row.landed || row.pr_state.as_deref() != Some(crate::pr::repos::CLOSED) {
            return refused(format!(
                "{} landed in {}: only a repo whose PR was marked closed is followed up",
                ticket.key, row.name
            ));
        }
        if let Some(n) = row.follow_up_number {
            return refused(format!(
                "{} in {} is followed up already, in {}-{n}",
                ticket.key, row.name, ticket.key.project
            ));
        }
        let Some(branch) = row.branch_name.clone() else {
            return refused(format!(
                "{} has no branch in {} to follow up from",
                ticket.key, row.name
            ));
        };
        let feedback = match row.pr_number.and_then(|n| u32::try_from(n).ok()) {
            Some(number) => Some(self.feedback_of(Path::new(&row.path), number, path).await?),
            None => None,
        };
        // Read once, now: the ticket says when, since later comments on the PR aren't in it.
        let read = read_at(crate::store::now_ms());
        let key = ticket.key.to_string();
        let input = NewTicketInput {
            project: ticket.key.project.to_string(),
            title: title(&key, &row.name),
            body: body_read_at(
                &key,
                &row.name,
                &branch,
                row.pr_url.as_deref(),
                feedback.as_ref(),
                read.as_deref(),
            ),
            plan: String::new(),
            priority: None,
            base_branch: None,
            first_comment: None,
        };
        let of = FollowUpOf {
            ticket_id: ticket.id.clone(),
            key,
            repo_id: row.repo_id.clone(),
            repo_name: row.name.clone(),
            branch,
            base_branch: row.base_branch.clone(),
        };
        self.create_ticket_with(&input, actor, Some(&of)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// E3-A2: the reason is the PR's comments; a comment on a file names it, one on the whole PR names the PR.
    #[test]
    fn the_body_carries_the_branch_the_link_and_the_comments() {
        let feedback = PrFeedback {
            number: 31,
            comments: vec![
                PrComment {
                    file: None,
                    line: None,
                    author: "aylin".into(),
                    text: "Use the design system\u{2019}s Avatar.".into(),
                },
                PrComment {
                    file: Some("src/Header.tsx".into()),
                    line: Some(42),
                    author: "aylin".into(),
                    text: "Initials need the brand colours.\nSee the tokens.".into(),
                },
            ],
            note: None,
        };
        let text = body(
            "SHOP-40",
            "frontend",
            "feature/SHOP-40-avatar",
            Some("https://github.com/shop/frontend/pull/31"),
            Some(&feedback),
        );
        assert_eq!(
            text,
            "Finish SHOP-40\u{2019}s frontend part: PR #31 was closed unmerged. Pick up from its branch and address \
             the review comments.\n\n\
             - **Starts from:** frontend\u{2019}s branch `feature/SHOP-40-avatar` from SHOP-40\n\
             - **PR #31 \u{b7} closed unmerged:** https://github.com/shop/frontend/pull/31\n\
             \n## Review comments from PR #31 \u{b7} 2\n\n\
             - **aylin** on PR #31: Use the design system\u{2019}s Avatar.\n\
             - **aylin** on `src/Header.tsx:42`: Initials need the brand colours.\n  See the tokens.\n"
        );
        assert_eq!(
            title("SHOP-40", "frontend"),
            "Follow up on SHOP-40 in frontend"
        );
    }

    /// The comments are read once, when Follow up is pressed: the ticket says when, under their heading.
    #[test]
    fn the_body_says_when_the_comments_were_read() {
        let feedback = PrFeedback {
            number: 31,
            comments: vec![PrComment {
                file: None,
                line: None,
                author: "aylin".into(),
                text: "Use the Avatar.".into(),
            }],
            note: None,
        };
        let text = body_read_at(
            "SHOP-40",
            "frontend",
            "b",
            None,
            Some(&feedback),
            Some("29 Nov 2026 at 3:05 pm"),
        );
        assert!(
            text.contains(
                "## Review comments from PR #31 \u{b7} 1\n\nRead from the PR on 29 Nov 2026 at 3:05 pm; comments \
                 made there later aren\u{2019}t here.\n\n- **aylin** on PR #31: Use the Avatar.\n"
            ),
            "{text}"
        );
        let at = read_at(crate::store::now_ms()).unwrap();
        assert!(at.contains(" at ") && at.ends_with('m'), "{at}");
    }

    /// Comments that couldn't be read say why; none left open says so, and the ticket asks only to pick up.
    #[test]
    fn no_comments_say_why() {
        let none = PrFeedback {
            number: 31,
            comments: Vec::new(),
            note: None,
        };
        let text = body("SHOP-40", "frontend", "b", None, Some(&none));
        assert!(text.starts_with(
            "Finish SHOP-40\u{2019}s frontend part: PR #31 was closed unmerged. Pick up from its branch.\n"
        ));
        assert!(
            text.ends_with("The PR had no open review comments.\n"),
            "{text}"
        );
        let failed = PrFeedback {
            note: Some("PR #31 comments weren't fetched: `gh` isn't installed".into()),
            ..none
        };
        let text = body("SHOP-40", "frontend", "b", None, Some(&failed));
        assert!(
            text.ends_with("PR #31 comments weren't fetched: `gh` isn't installed\n"),
            "{text}"
        );
    }
}
