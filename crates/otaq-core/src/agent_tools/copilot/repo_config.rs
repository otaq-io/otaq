//! A repo's own MCP servers and hooks as Copilot CLI keeps them, read in place for a session started above the repos
//! (tuq 139, 140; [`crate::repos::config`], [`crate::repos::hooks`]).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::repos::hooks::{RepoHook, entries, read_json};

/// The repo's MCP servers file, inside the repo (the same as Claude Code's).
pub const REPO_MCP_FILE: &str = ".mcp.json";

/// The key of its servers object.
const REPO_MCP_KEY: &str = "mcpServers";

/// The repo's servers in `.mcp.json`'s `mcpServers`.
pub fn repo_mcp_servers(repo: &Path) -> Vec<(String, Map<String, Value>)> {
    crate::repos::config::json_servers(repo, REPO_MCP_FILE, REPO_MCP_KEY)
}

/// The repo's hooks of `event`: every `.github/hooks/*.json` in name order (`{version: 1, hooks: {preToolUse:
/// [{type: command, bash, powershell, cwd, env, timeoutSec}]}}`); an entry in Claude Code's shape is read too, and the
/// event's name is matched whatever the case of its first letter.
pub fn repo_hooks(repo: &Path, event: &str) -> Vec<RepoHook> {
    let dir = repo.join(".github").join("hooks");
    let Ok(listing) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = listing
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|file| Some((file, read_json(file)?)))
        .flat_map(|(file, v)| entries(v.get("hooks"), event, true, file))
        .collect()
}

/// The event whose refusal Copilot reads only from the hook's stdout.
const PRE_TOOL_USE: &str = "preToolUse";

/// What Otaq's dispatcher prints for Copilot when a repo's `event` hook refused (exit 2) with `reason` (the hooks'
/// stderr), `printed` being the strongest answer the hooks printed. On `preToolUse` Copilot denies on exit 2 but shows
/// the agent only "hook exited with code 2", never stderr, so the refusal goes in Copilot's own answer, with exit 0:
/// `{"permissionDecision":"deny","permissionDecisionReason":…}`, one object on one line, alone on stdout (Copilot
/// parses all of stdout as one JSON value). A hook that already printed Copilot's deny is passed on as it is. `None`
/// for any other event: exit 2 is relayed as it is.
pub fn refusal_answer(event: &str, reason: &str, printed: &[u8]) -> Option<Vec<u8>> {
    let mut chars = event.chars();
    let event = chars
        .next()
        .map(|c| c.to_lowercase().chain(chars).collect::<String>())
        .unwrap_or_default();
    if event != PRE_TOOL_USE {
        return None;
    }
    let printed_json = serde_json::from_slice::<Value>(printed).ok();
    if let Some(v) = &printed_json
        && v.get("permissionDecision")
            .and_then(Value::as_str)
            .is_some_and(|d| d.eq_ignore_ascii_case("deny"))
    {
        return Some(printed.to_vec());
    }
    // The reason: the hooks' stderr, else a reason the hook printed in another shape (Claude Code's), else a plain one.
    let printed_reason = printed_json.as_ref().and_then(|v| {
        v.get("hookSpecificOutput")
            .and_then(|h| h.get("permissionDecisionReason"))
            .or_else(|| v.get("permissionDecisionReason"))
            .or_else(|| v.get("reason"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_owned)
    });
    let reason = Some(reason.trim())
        .filter(|r| !r.is_empty())
        .map(str::to_owned)
        .or(printed_reason)
        .unwrap_or_else(|| "A repo's preToolUse hook refused this tool use.".to_owned());
    let answer =
        serde_json::json!({"permissionDecision": "deny", "permissionDecisionReason": reason});
    Some(answer.to_string().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(out: &[u8]) -> Value {
        serde_json::from_slice(out).unwrap()
    }

    #[test]
    fn a_pre_tool_use_refusal_becomes_copilots_deny_with_the_reason() {
        let out = refusal_answer(
            "preToolUse",
            "never npm publish (backend)\nno force push\n",
            b"",
        )
        .unwrap();
        assert_eq!(
            read(&out),
            json!({"permissionDecision": "deny",
                "permissionDecisionReason": "never npm publish (backend)\nno force push"})
        );
        // One line, nothing else on stdout.
        assert!(!out.contains(&b'\n'));
        // The event's first letter in either case, as Copilot's files have it.
        assert!(refusal_answer("PreToolUse", "x", b"").is_some());
        // An allow printed beside the refusal doesn't win.
        let out = refusal_answer("preToolUse", "no", br#"{"permissionDecision":"allow"}"#).unwrap();
        assert_eq!(read(&out)["permissionDecision"], "deny");
        assert_eq!(read(&out)["permissionDecisionReason"], "no");
    }

    #[test]
    fn copilots_own_deny_passes_unchanged_and_a_silent_refusal_still_has_a_reason() {
        let own = br#"{"permissionDecision":"deny","permissionDecisionReason":"mine"}"#;
        assert_eq!(refusal_answer("preToolUse", "stderr", own).unwrap(), own);
        let claude_shape = br#"{"hookSpecificOutput":{"permissionDecision":"deny","permissionDecisionReason":"frontend says no"}}"#;
        let out = refusal_answer("preToolUse", "  ", claude_shape).unwrap();
        assert_eq!(read(&out)["permissionDecisionReason"], "frontend says no");
        let out = refusal_answer("preToolUse", "", b"").unwrap();
        assert!(
            !read(&out)["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn other_events_relay_exit_2_as_it_is() {
        assert_eq!(refusal_answer("postToolUse", "x", b""), None);
        assert_eq!(refusal_answer("sessionStart", "x", b""), None);
    }
}
