//! `otaq prime --project` (PAG-03, CLI-06; d0068): what a Project agent reads first. Every ticket of the
//! project with its status, priority and dependencies; for each started ticket its worktree and branch (it
//! may read and run code there); **the flow**: every stage with what it is for (its description); the **stage
//! choices** it may set on the tickets it creates (AGM-06, AGM-08; none on the default flow); the rules of what it may
//! change; and what it is told to follow: the agent the conversation runs on (else the agent Noyan uses): its
//! **instructions**, then the project's notes (AGM-06; d0068, d0108). Concise Markdown ([`render`]); `--json` prints
//! the [`ProjectPrime`] itself.

use serde::{Deserialize, Serialize};

use crate::board::tickets::Ticket;
use crate::board::{Board, BoardError};
use crate::domain::{Priority, Status, StatusSet, TicketKey};
use crate::naming;
use crate::policy::BACKLOG_ONLY;
use crate::prime::{
    FlowStage, Instructions, PrimeChoice, flow_stages, render_choices, render_flow,
};

/// Everything `prime --project` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectPrime {
    /// The project's key and name.
    pub project: String,
    pub name: String,
    /// The user's checkout, where the Project agent runs.
    pub repo_path: String,
    /// Every ticket, by key.
    pub tickets: Vec<PrimeTicket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<Instructions>,
    /// The project's repos in the user's checkouts, their instructions and skills, when it has several (tuq 121,
    /// 135); `None` for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repos: Option<crate::skills::in_repos::ReposSection>,
    /// Every stage of the project's flow, in order, with what it is for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flow: Vec<FlowStage>,
    /// The stage choices it may set on the tickets it creates (AGM-08); none on the default flow. Filled by the
    /// service.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<PrimeChoice>,
    /// Codex sessions only: the file to pass long text through with `--stdin-file` ([`crate::prime::long_text_file`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_text_file: Option<std::path::PathBuf>,
}

/// One ticket as `prime --project` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimeTicket {
    pub key: TicketKey,
    pub title: String,
    pub status: Status,
    pub priority: Priority,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<TicketKey>,
    /// In Backlog and never started: the Project agent may edit it.
    pub editable: bool,
    /// Started tickets: where their code is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// A ticket's branch: the name every repo has (`otaq/SHOP-18`); with a repo whose branch got another name, each
/// repo's (`backend otaq/SHOP-18, frontend otaq/SHOP-18-2`). `None` before it has one.
fn branches(t: &Ticket) -> Option<String> {
    let first = t.branch()?;
    if t.repos
        .iter()
        .all(|r| r.branch.as_deref().is_none_or(|b| b == first))
    {
        return Some(first.to_owned());
    }
    Some(
        t.repos
            .iter()
            .filter_map(|r| Some(format!("{} {}", r.name, r.branch.as_deref()?)))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

impl PrimeTicket {
    fn of(t: &Ticket) -> Self {
        let started = t.has_started();
        Self {
            key: t.key.clone(),
            title: t.title.clone(),
            status: t.status,
            priority: t.priority,
            depends_on: t.depends_on.clone(),
            editable: t.board_group() == StatusSet::Backlog && !t.has_started(),
            // Where its sessions start: its room's root (a one-repo ticket's worktree).
            worktree: t
                .room_root()
                .filter(|_| started)
                .map(|p| p.display().to_string()),
            // Its branch: the one every repo has; a repo whose branch got another name is listed with it.
            branch: started.then(|| branches(t)).flatten(),
        }
    }
}

impl Board {
    /// The prime context of a project's Noyan conversation `conversation` (its id; `None` for someone running
    /// `prime --project` by hand).
    pub async fn project_prime(
        &self,
        project: &str,
        conversation: Option<&str>,
    ) -> Result<ProjectPrime, BoardError> {
        let p = self.project(project).await?;
        let tickets = self.tickets(&p.key).await?;
        // The project's notes: Noyan has no instructions of its own, its behaviour comes from its skills (UX-74).
        let _ = conversation;
        let instructions = self.instructions(&p.key, None).await?;
        let flow = flow_stages(&self.effective_flow(&p.key).await?, None, &[]);
        // Where Noyan runs: the one repo's checkout, else the home's (or the first repo's).
        let repo_path = crate::repos::room::project_agent_folder(&p)
            .to_string_lossy()
            .into_owned();
        let repos = self.checkout_repos(&p).await;
        Ok(ProjectPrime {
            project: p.key,
            name: p.name,
            repo_path,
            tickets: tickets.iter().map(PrimeTicket::of).collect(),
            instructions,
            repos,
            flow,
            choices: Vec::new(),
            long_text_file: None,
        })
    }
}

/// What Noyan is told above the flow's stages: what a new ticket walks through, so it can say what each stage does.
const FLOW_LEAD: &str = "The stages every ticket walks, in order, and what each is for.";

/// The Markdown a Project agent reads.
pub fn render(ctx: &ProjectPrime) -> String {
    let cmd = naming::COMMAND_NAME;
    let mut out = format!("# Noyan · {} ({})\n\n", ctx.name, ctx.project);
    out.push_str(&format!(
        "You are Noyan, this project's coordinator. You turn the user's requests into tickets, look into how tickets \
         are doing, and change the board's flow when asked. The flow's stages plan and build the work. You run in {}, \
         the user's own checkout; agents build tickets later in their own worktrees.\n",
        ctx.repo_path
    ));

    out.push_str("\n## Tickets\n\n");
    if ctx.tickets.is_empty() {
        out.push_str("(no tickets yet)\n");
    }
    for t in &ctx.tickets {
        out.push_str(&format!(
            "- {} · {} ({} · {})",
            t.key,
            t.title,
            t.status.label(),
            t.priority
        ));
        if !t.depends_on.is_empty() {
            let deps: Vec<String> = t.depends_on.iter().map(ToString::to_string).collect();
            out.push_str(&format!(" · depends on {}", deps.join(", ")));
        }
        out.push('\n');
        if let Some(worktree) = &t.worktree {
            let branch = t.branch.as_deref().unwrap_or("?");
            out.push_str(&format!("  worktree {worktree} · branch `{branch}`\n"));
        }
    }

    if let Some(repos) = &ctx.repos {
        out.push_str(&crate::prime::render_repos(
            repos,
            crate::prime::ReposReader::ProjectAgent,
        ));
    }
    out.push_str(&render_flow(&ctx.flow, FLOW_LEAD));
    out.push_str(&render_choices(&ctx.choices));

    out.push_str(&format!("\n## {}'s rules\n\n", naming::PRODUCT_NAME));
    let rules = [
        "Follow Noyan’s instructions and the project's notes below. They add to these rules.".to_owned(),
        format!(
            "Right after you read the user's first request, name this conversation: \
             `{cmd} agent name \"<3–4 words>\"`. Rename it only when the user asks (`--rename`)."
        ),
        "Read and run code in this checkout and in the ticket worktrees above, but never edit files and never \
         commit: code changes go through tickets."
            .to_owned(),
        format!(
            "Create tickets with `{cmd} create \"Title\" --stdin` (long text on stdin), several at once with \
             `{cmd} create -f <file>`; priority with `-p`."
        ),
        format!(
            "Edit, link (`{cmd} dep add`) and prioritise only tickets still in Backlog; anything else is refused \
             (\"{BACKLOG_ONLY}\"). If the CLI refuses, tell the user what you would need."
        ),
        format!(
            "Ask a ticket's agent with `{cmd} ask <KEY> --stdin`; ask the user with `{cmd} ask human --stdin` \
             (with `--option` when there are clear alternatives), then end your turn."
        ),
        crate::prime::no_self_start_rule(),
    ];
    for (n, rule) in rules.iter().enumerate() {
        out.push_str(&format!("{}. {rule}\n", n + 1));
    }

    if let Some(instructions) = &ctx.instructions {
        out.push_str(&instructions.render("Noyan’s instructions"));
    }
    out.push_str(&crate::prime::render_long_text_file(
        ctx.long_text_file.as_deref(),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket(key: &str, title: &str, status: Status) -> PrimeTicket {
        PrimeTicket {
            key: key.parse().unwrap(),
            title: title.into(),
            status,
            priority: Priority::default(),
            depends_on: Vec::new(),
            editable: status == Status::Backlog,
            worktree: None,
            branch: None,
        }
    }

    /// The whole text for a small board (T-0200, the prime snapshot).
    #[test]
    fn snapshot() {
        let mut started = ticket("SHOP-19", "Price table", Status::Working);
        started.worktree = Some("/data/wt/shop-web/SHOP-19".into());
        started.branch = Some("feature/price-table".into());
        let wishlist = ticket("SHOP-40", "Wishlist", Status::Backlog);
        let mut api = ticket("SHOP-41", "Wishlist API", Status::Backlog);
        api.depends_on = vec!["SHOP-19".parse().unwrap()];
        let ctx = ProjectPrime {
            project: "SHOP".into(),
            name: "shop-web".into(),
            repo_path: "/src/shop-web".into(),
            tickets: vec![started, wishlist, api],
            instructions: Some(Instructions {
                agent: Some("Noyan".into()),
                own: "Use my /import-github skill.".into(),
                project: "shop-web".into(),
                notes: "Ask before touching the payment code.".into(),
            }),
            repos: None,
            flow: vec![
                FlowStage {
                    name: "Dev".into(),
                    description: Some("Builds what the ticket asks for.".into()),
                    yours: false,
                    skipped: false,
                },
                // A stage the flow file describes not at all is listed by its name alone.
                FlowStage {
                    name: "Review".into(),
                    description: None,
                    yours: false,
                    skipped: false,
                },
            ],
            choices: Vec::new(),
            long_text_file: None,
        };
        let cmd = naming::COMMAND_NAME;
        let product = naming::PRODUCT_NAME;
        let skills = crate::prime::no_self_start_rule();
        let expected = format!(
            "# Noyan · shop-web (SHOP)

You are Noyan, this project's coordinator. You turn the user's requests into tickets, look into how tickets are \
doing, and change the board's flow when asked. The flow's stages plan and build the work. You run in /src/shop-web, \
the user's own checkout; agents build tickets later in their own worktrees.

## Tickets

- SHOP-19 · Price table (Working · P3 · Normal)
  worktree /data/wt/shop-web/SHOP-19 · branch `feature/price-table`
- SHOP-40 · Wishlist (Backlog · P3 · Normal)
- SHOP-41 · Wishlist API (Backlog · P3 · Normal) · depends on SHOP-19

## The flow

The stages every ticket walks, in order, and what each is for.

- Dev: Builds what the ticket asks for.
- Review

## {product}'s rules

1. Follow Noyan’s instructions and the project's notes below. They add to these rules.
2. Right after you read the user's first request, name this conversation: `{cmd} agent name \"<3–4 words>\"`. \
Rename it only when the user asks (`--rename`).
3. Read and run code in this checkout and in the ticket worktrees above, but never edit files and never commit: \
code changes go through tickets.
4. Create tickets with `{cmd} create \"Title\" --stdin` (long text on stdin), several at once with `{cmd} create -f \
<file>`; priority with `-p`.
5. Edit, link (`{cmd} dep add`) and prioritise only tickets still in Backlog; anything else is refused (\"Noyan can \
only change Backlog tickets\"). If the CLI refuses, tell the user what you would need.
6. Ask a ticket's agent with `{cmd} ask <KEY> --stdin`; ask the user with `{cmd} ask human --stdin` (with \
`--option` when there are clear alternatives), then end your turn.
7. {skills}

## Noyan’s instructions (Noyan)

Use my /import-github skill.

## Notes every agent in shop-web gets

Ask before touching the payment code.
"
        );
        assert_eq!(render(&ctx), expected);
    }
}
