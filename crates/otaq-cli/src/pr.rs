//! The Open PR and Push skills' commands (REV-10, GIT-07; d0050): `otaq pr propose --stdin` (the proposal as
//! one JSON object on stdin, documented in the open-pr skill), `otaq pr message --stdin` (the delivery's message its
//! agent writes while the ticket waits in Review), `otaq pr opened <url>` (`--repo <name>` for each repo of a ticket
//! that changed several, tuq 136) and `otaq branch rename <name>`. All work on `$OTAQ_TICKET`; the service refuses an agent acting on another ticket.
//!
//! # `--json` shapes
//!
//! Each prints the ticket afterwards (`Ticket`); after `pr opened` its `flags.pr_number` and `work.pr_url` are set,
//! after `branch rename` its `work.branch`.

use otaq_core::data_dir::DataDir;
use otaq_core::naming;
use otaq_core::protocol::{
    BranchRenameParams, DeliveryMessageParams, ErrorBody, ErrorKind, PrOpenedParams,
    PrProposeParams, Reply, Request,
};

use crate::cli::{BranchCommand, GlobalArgs, PrCommand};
use crate::output::Output;
use crate::read::unexpected;
use crate::service::{self, client_error, internal};
use crate::target;

pub fn pr(command: PrCommand, global: &GlobalArgs, out: &Output) -> Result<(), ErrorBody> {
    let cmd = naming::COMMAND_NAME;
    match command {
        PrCommand::Propose { stdin, .. } => {
            if !stdin {
                return Err(ErrorBody::new(
                    ErrorKind::Usage,
                    format!("give the proposal on stdin: `{cmd} pr propose --stdin`"),
                ));
            }
            let proposal = crate::input::read()?;
            if proposal.trim().is_empty() {
                return Err(ErrorBody::new(
                    ErrorKind::Usage,
                    "the proposal on stdin is empty",
                ));
            }
            send(
                global,
                out,
                |t| match t.flags.delivering_automatically {
                    // An automatic Delivery (FLW-15): Otaq confirmed the proposal itself, no dialog.
                    true => format!(
                        "{}'s proposal is confirmed: this flow opens the PR with no dialog. End your turn: you'll be told to push.",
                        t.key
                    ),
                    false => format!(
                        "{}'s proposal is with the user. End your turn: nothing is pushed until they confirm.",
                        t.key
                    ),
                },
                move |key| Request::TicketPrPropose(PrProposeParams { key, proposal }),
            )
        }
        PrCommand::Message { stdin, .. } => {
            if !stdin {
                return Err(ErrorBody::new(
                    ErrorKind::Usage,
                    format!("give the message on stdin: `{cmd} pr message --stdin`"),
                ));
            }
            let message = crate::input::read()?;
            if message.trim().is_empty() {
                return Err(ErrorBody::new(
                    ErrorKind::Usage,
                    "the message on stdin is empty",
                ));
            }
            send(
                global,
                out,
                |t| otaq_core::pr::message::stored_text(&t.key.to_string()),
                move |key| Request::TicketDeliveryMessage(DeliveryMessageParams { key, message }),
            )
        }
        PrCommand::Opened { url, repo } => {
            let reported = url.trim().to_owned();
            send(
                global,
                out,
                move |t| opened_line(t, &reported),
                move |key| Request::TicketPrOpened(PrOpenedParams { key, url, repo }),
            )
        }
    }
}

pub fn branch(command: BranchCommand, global: &GlobalArgs, out: &Output) -> Result<(), ErrorBody> {
    let BranchCommand::Rename { name } = command;
    send(
        global,
        out,
        |t| format!("{}'s branch is now {}.", t.key, t.branch().unwrap_or("?")),
        move |key| Request::TicketBranchRename(BranchRenameParams { key, name }),
    )
}

/// What `pr opened` prints: "SHOP-1 has PR #7."; with several repos, the repo the PR is in ("SHOP-40 has PR #12 in
/// backend."), and the repos whose PR is still to report.
fn opened_line(t: &otaq_core::board::tickets::Ticket, url: &str) -> String {
    let one = || match t.flags.pr_number {
        Some(n) => format!("{} has PR #{n}.", t.key),
        None => format!("{} has a PR.", t.key),
    };
    if t.repos.len() < 2 {
        return one();
    }
    let Some(repo) = t.repos.iter().find(|r| r.pr_url.as_deref() == Some(url)) else {
        return one();
    };
    let mut line = match repo.pr_number {
        Some(n) => format!("{} has PR #{n} in {}.", t.key, repo.name),
        None => format!("{} has a PR in {}.", t.key, repo.name),
    };
    if t.status != otaq_core::domain::Status::PrOpen && t.stopped_in_place().is_none() {
        line.push_str(" Report each changed repo's PR the same way.");
    }
    line
}

/// Sends a request about the current ticket and prints the ticket it answers with.
fn send(
    global: &GlobalArgs,
    out: &Output,
    done: impl Fn(&otaq_core::board::tickets::Ticket) -> String,
    request: impl FnOnce(String) -> Request,
) -> Result<(), ErrorBody> {
    let data = DataDir::from_env().map_err(|e| internal(e.to_string()))?;
    service::runtime()?.block_on(async {
        let client = service::connect(&data, global).await?;
        let key = target::resolve_key(&client, &data, None, global).await?;
        let ticket = match client
            .request(request(key.to_string()))
            .await
            .map_err(client_error)?
        {
            Reply::Ticket(t) => *t,
            other => return Err(unexpected(&other)),
        };
        out.print(&done(&ticket), &ticket, Some(&ticket.key.to_string()));
        Ok(())
    })
}
