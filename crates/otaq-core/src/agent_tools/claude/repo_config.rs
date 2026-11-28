//! A repo's own MCP servers and hooks as Claude Code keeps them, read in place for a session started above the repos
//! (tuq 139, 140; [`crate::repos::config`], [`crate::repos::hooks`]).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::repos::hooks::{RepoHook, entries, read_json};

/// The repo's MCP servers file, inside the repo.
pub const REPO_MCP_FILE: &str = ".mcp.json";

/// The key of its servers object.
const REPO_MCP_KEY: &str = "mcpServers";

/// The repo's servers in `.mcp.json`'s `mcpServers`.
pub fn repo_mcp_servers(repo: &Path) -> Vec<(String, Map<String, Value>)> {
    crate::repos::config::json_servers(repo, REPO_MCP_FILE, REPO_MCP_KEY)
}

/// The repo's hooks of `event`: `.claude/settings.json`, then `.claude/settings.local.json` (`hooks.<Event>[] {
/// matcher, hooks[] { type: command, command, timeout } }`); a file with `disableAllHooks: true` switches them off.
pub fn repo_hooks(repo: &Path, event: &str) -> Vec<RepoHook> {
    let files = [
        repo.join(".claude").join("settings.json"),
        repo.join(".claude").join("settings.local.json"),
    ];
    let read: Vec<(PathBuf, Value)> = files
        .into_iter()
        .filter_map(|file| Some((file.clone(), read_json(&file)?)))
        .collect();
    if read
        .iter()
        .any(|(_, v)| v.get("disableAllHooks").and_then(Value::as_bool) == Some(true))
    {
        return Vec::new();
    }
    read.iter()
        .flat_map(|(file, v)| entries(v.get("hooks"), event, false, file))
        .collect()
}
