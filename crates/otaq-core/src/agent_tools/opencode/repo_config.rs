//! A repo's own MCP servers as OpenCode keeps them, read in place for a session started above the repos (tuq 140;
//! [`crate::repos::config`]). A repo's hooks are its plugins (`.opencode/plugins/`), which Otaq's own OpenCode plugin
//! imports: none are read for the dispatcher (tuq 139).

use std::path::Path;

use serde_json::{Map, Value};

/// The repo's MCP servers file, inside the repo.
pub const REPO_MCP_FILE: &str = "opencode.json";

/// The key of its servers object.
const REPO_MCP_KEY: &str = "mcp";

/// The repo's servers in `opencode.json`'s `mcp`.
pub fn repo_mcp_servers(repo: &Path) -> Vec<(String, Map<String, Value>)> {
    crate::repos::config::json_servers(repo, REPO_MCP_FILE, REPO_MCP_KEY)
}
