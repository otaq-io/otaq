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
