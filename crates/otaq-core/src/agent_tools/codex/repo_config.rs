//! A repo's own MCP servers and hooks as Codex keeps them, read in place for a session started above the repos
//! (tuq 139, 140; [`crate::repos::config`], [`crate::repos::hooks`]).

use std::path::Path;

use serde_json::{Map, Value};

use crate::repos::hooks::{RepoHook, entries, read_json, toml_item_to_json};

/// The repo's MCP servers file, inside the repo.
pub const REPO_MCP_FILE: &str = ".codex/config.toml";

/// The key of its servers table.
const REPO_MCP_KEY: &str = "mcp_servers";

/// The repo's servers in `.codex/config.toml`'s `[mcp_servers]`, read as JSON.
pub fn repo_mcp_servers(repo: &Path) -> Vec<(String, Map<String, Value>)> {
    let path = crate::repos::config::in_folder(repo, REPO_MCP_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    match text.parse::<toml_edit::DocumentMut>() {
        Ok(doc) => crate::repos::config::servers_in(
            doc.get(REPO_MCP_KEY)
                .map(toml_item_to_json)
                .unwrap_or(Value::Null),
        ),
        Err(_) => Vec::new(),
    }
}

/// The repo's hooks of `event`: `.codex/hooks.json` (Claude Code's shape), then `[hooks]` in `.codex/config.toml`.
pub fn repo_hooks(repo: &Path, event: &str) -> Vec<RepoHook> {
    let mut out = Vec::new();
    let json = repo.join(".codex").join("hooks.json");
    if let Some(v) = read_json(&json) {
        out.extend(entries(v.get("hooks"), event, false, &json));
    }
    let toml = crate::repos::config::in_folder(repo, REPO_MCP_FILE);
    if let Some(hooks) = std::fs::read_to_string(&toml)
        .ok()
        .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok())
        .and_then(|doc| doc.get("hooks").map(toml_item_to_json))
    {
        out.extend(entries(Some(&hooks), event, false, &toml));
    }
    out
}
