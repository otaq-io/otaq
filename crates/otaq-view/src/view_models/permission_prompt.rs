//! A permission prompt on the sheet's Overview: what the agent waits to be allowed to do, above Answer in terminal.
//! Otaq doesn't answer permission prompts itself (they are answered in the tool's terminal), so the Overview names
//! the agent that asks and shows the tool's own prompt: the command when it is one.

use otaq_core::board::tickets::Ticket;
use otaq_core::domain::Status;
use otaq_core::signals::HELPER_PROMPT_PREFIX;
use serde::Serialize;
use ts_rs::TS;

/// The tools' prefix for a shell command ("Run command: npm install").
const RUN_COMMAND: &str = "Run command: ";

/// What the Overview says under "Codex needs you to sign in".
pub const SIGN_IN_THERE: &str =
    "Its sign-in ran out. Sign in in its terminal; the agent then goes on with the ticket.";

/// What the Overview says under "Claude Code needs you to trust this folder" (decision 142).
pub const TRUST_THERE: &str = "It asks whether you trust this folder. Answer in its terminal; the agent then goes on with the ticket.";

/// "Developer wants to run a command" with `$ npm install` under it, or "Developer wants your permission" with the
/// tool's words ("Claude needs your permission to use Bash").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(rename = "SheetPermissionPrompt")]
pub struct PermissionPrompt {
    pub heading: String,
    /// The command, or the tool's prompt as it said it.
    pub text: String,
    /// `text` is a shell command: drawn as code after a `$`.
    pub command: bool,
}

/// The permission prompt of a ticket whose agent (or checker) waits at one, named by the asking session's `agent`
/// ("Developer", "Checker"); `None` for any other ticket, or when the tool gave no prompt text.
pub fn of(ticket: &Ticket, agent: Option<&str>) -> Option<PermissionPrompt> {
    if !matches!(ticket.status, Status::NeedsYou | Status::CheckerNeedsYou) {
        return None;
    }
    let raw = ticket.signal.as_ref()?.text.as_deref()?.trim();
    let (helper, prompt) = match raw.strip_prefix(HELPER_PROMPT_PREFIX) {
        Some(rest) => (true, rest.trim()),
        None => (false, raw),
    };
    if prompt.is_empty() {
        return None;
    }
    // Its tool stopped at its own sign-in screen (decision 118): no permission is asked; the sign-in is done in the
    // terminal, and the agent goes on after it.
    if !helper && otaq_core::signals::sign_in_screen::is_prompt(prompt) {
        return Some(PermissionPrompt {
            heading: prompt.to_owned(),
            text: SIGN_IN_THERE.to_owned(),
            command: false,
        });
    }
    // Its tool stopped at its own folder-trust prompt (decision 142): the answer is given in the terminal.
    if !helper && otaq_core::signals::sign_in_screen::is_trust_prompt(prompt) {
        return Some(PermissionPrompt {
            heading: prompt.to_owned(),
            text: TRUST_THERE.to_owned(),
            command: false,
        });
    }
    let (text, command) = match prompt.strip_prefix(RUN_COMMAND).map(str::trim) {
        Some(c) if !c.is_empty() => (c, true),
        _ => (prompt, false),
    };
    let agent = agent.map(str::trim).filter(|a| !a.is_empty());
    let who = match (agent, helper) {
        (Some(name), false) => name.to_owned(),
        (Some(name), true) => format!("{name}\u{2019}s helper agent"),
        (None, false) => "The agent".to_owned(),
        (None, true) => "A helper agent".to_owned(),
    };
    let wants = if command {
        "wants to run a command"
    } else {
        "wants your permission"
    };
    Some(PermissionPrompt {
        heading: format!("{who} {wants}"),
        text: text.to_owned(),
        command,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_models::card_fixtures::ticket;
    use otaq_core::board::tickets::AgentSignal;

    fn at_prompt(status: Status, text: Option<&str>) -> Ticket {
        let mut t = ticket("SHOP-7", "Check total for an empty list", status);
        t.signal = Some(AgentSignal {
            text: text.map(str::to_owned),
            ..AgentSignal::default()
        });
        t
    }

    #[test]
    fn a_command_shows_as_a_command_under_the_agents_name() {
        let t = at_prompt(Status::NeedsYou, Some("Run command: npm install"));
        assert_eq!(
            of(&t, Some("Developer")),
            Some(PermissionPrompt {
                heading: "Developer wants to run a command".into(),
                text: "npm install".into(),
                command: true,
            })
        );
    }

    /// Decision 118: Codex at its own sign-in screen asks for no permission; the Overview says to sign in there.
    #[test]
    fn a_sign_in_screen_says_to_sign_in_in_the_terminal() {
        let t = at_prompt(Status::NeedsYou, Some("Codex needs you to sign in"));
        assert_eq!(
            of(&t, Some("Developer")),
            Some(PermissionPrompt {
                heading: "Codex needs you to sign in".into(),
                text: SIGN_IN_THERE.into(),
                command: false,
            })
        );
    }

    /// Decision 142: Claude Code at its own folder-trust prompt asks for no permission; the Overview says to answer
    /// it there.
    #[test]
    fn a_trust_prompt_says_to_answer_it_in_the_terminal() {
        let t = at_prompt(
            Status::NeedsYou,
            Some("Claude Code needs you to trust this folder"),
        );
        assert_eq!(
            of(&t, Some("Developer")),
            Some(PermissionPrompt {
                heading: "Claude Code needs you to trust this folder".into(),
                text: TRUST_THERE.into(),
                command: false,
            })
        );
    }

    #[test]
    fn another_prompt_shows_the_tools_words() {
        let t = at_prompt(
            Status::NeedsYou,
            Some("Claude needs your permission to use Bash"),
        );
        let p = of(&t, Some("Strong")).unwrap();
        assert_eq!(p.heading, "Strong wants your permission");
        assert_eq!(p.text, "Claude needs your permission to use Bash");
        assert!(!p.command);
    }

    #[test]
    fn a_helpers_prompt_says_a_helper_asks() {
        let t = at_prompt(Status::NeedsYou, Some("helper agent asks: Run command: ls"));
        let p = of(&t, Some("Developer")).unwrap();
        assert_eq!(
            p.heading,
            "Developer\u{2019}s helper agent wants to run a command"
        );
        assert_eq!((p.text.as_str(), p.command), ("ls", true));
        assert_eq!(
            of(&t, None).unwrap().heading,
            "A helper agent wants to run a command"
        );
    }

    #[test]
    fn the_checkers_prompt_shows_too() {
        let t = at_prompt(Status::CheckerNeedsYou, Some("Run command: cargo test"));
        let p = of(&t, Some("Checker")).unwrap();
        assert_eq!(p.heading, "Checker wants to run a command");
        assert_eq!(p.text, "cargo test");
    }

    #[test]
    fn an_unnamed_agent_is_the_agent() {
        let t = at_prompt(Status::NeedsYou, Some("Use apply_patch"));
        assert_eq!(
            of(&t, None).unwrap().heading,
            "The agent wants your permission"
        );
        assert_eq!(
            of(&t, Some(" ")).unwrap().heading,
            "The agent wants your permission"
        );
    }

    #[test]
    fn nothing_without_a_prompt_or_outside_a_permission_wait() {
        assert_eq!(of(&at_prompt(Status::NeedsYou, None), None), None);
        assert_eq!(of(&at_prompt(Status::NeedsYou, Some("  ")), None), None);
        assert_eq!(
            of(&at_prompt(Status::AsksYou, Some("Run command: ls")), None),
            None
        );
        assert_eq!(
            of(&at_prompt(Status::Working, Some("Run command: ls")), None),
            None
        );
    }
}
