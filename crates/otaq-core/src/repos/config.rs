//! Each repo's own MCP servers in a session started above the repos (tuq 140; tech spec several-repos, decision 4).
//!
//! Started at a several-repo room's root, no tool starts a repo's MCP servers (`ideas/home-folders/nested-config-probe.md`).
//! Otaq reads each repo's servers in place, from that repo's own file for the session's tool (its adapter's, [`Tool::repo_mcp_file`]; nothing is
//! copied, 135), names each after its repo (`backend-db`, [`launch_name`]) so two repos' `db` both stay, leaves out the
//! ones switched off in the repo's settings (`project_repos.mcp_off_json`, [`off`]), and adds the rest to the launch,
//! each started in its repo's folder: the adapter's [`crate::agent_tools::AgentTool::add_repo_servers`] (Claude Code
//! `--mcp-config` through `otaq run-in <dir>`, which ignores `cwd`; Codex `-c mcp_servers.<n>.*` with `cwd`; Copilot
//! `--additional-mcp-config` with `cwd`; OpenCode `mcp.<n>.cwd` in its config content), as
//! `ideas/home-folders/repo-config-orchestration-probe.md` found works in all four.
//!
//! What gets them: a ticket's agent (also when resumed for a PR step), its checker and its helpers, each in its own room
//! ([`add_to_launch`]); a delivery session (the message writer's, Open PR's, Push's) only the room's git folders
//! ([`add_git_to_launch`]), and an answer session, whose skill changes nothing, neither; never a one-repo room (its
//! session starts in the repo, whose servers the tool loads itself, tech spec decision 3), and never the folder the
//! session starts in, the home (121): the tool loads its servers as it always does. A repo's servers are
//! added only when the tool trusts that repo's checkout, as its hooks are run ([`super::hooks`]): a tool that trusts
//! a folder before reading its project config (Copilot, Codex) would not have started them either.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::Repo;
use super::room::{Room, RoomRepo};
use crate::agent_tools::{Adapters, Launched, Tool};
use crate::board::Board;
use crate::store::StoreError;
use crate::store::projects::Project;

/// One repo server added to a session's launch.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoServer {
    /// The repo's name (`backend`).
    pub repo: String,
    /// The server's own name in the repo's file (`db`).
    pub server: String,
    /// Its name in the session (`backend-db`, [`launch_name`]).
    pub name: String,
    /// The folder it starts in: the repo's folder in the room, or its own `cwd` inside it.
    pub folder: PathBuf,
    /// Its entry as the repo's file has it, without `cwd` (Codex's TOML read as JSON): the tool's own shape.
    pub entry: Map<String, Value>,
    /// Started as a program (a `command`), not reached at a URL: only these start in a folder.
    pub local: bool,
}

/// A repo's server as Project settings lists it (140): its own name, its name in a session, the repo's files that
/// have it, and whether it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedServer {
    pub server: String,
    pub name: String,
    /// `backend/.mcp.json`, in [`Tool::ALL`]'s order, each once.
    pub sources: Vec<String>,
    pub on: bool,
}

/// The servers `tool` would read from the repo at `folder`, by name, as their file has them: its adapter's
/// [`Tool::repo_mcp_servers`]. A missing or unreadable file has none.
pub fn read_servers(tool: Tool, folder: &Path) -> Vec<(String, Map<String, Value>)> {
    tool.repo_mcp_servers(folder)
}

/// `file` (`/`-separated, as [`Tool::repo_mcp_file`] names it) inside `folder`.
pub(crate) fn in_folder(folder: &Path, file: &str) -> PathBuf {
    file.split('/').fold(folder.to_path_buf(), |p, s| p.join(s))
}

/// The servers under `key` in the JSON file `file` inside `folder`, for an adapter whose repo file is JSON. A missing
/// or unreadable file has none.
pub(crate) fn json_servers(
    folder: &Path,
    file: &str,
    key: &str,
) -> Vec<(String, Map<String, Value>)> {
    let Ok(text) = std::fs::read_to_string(in_folder(folder, file)) else {
        return Vec::new();
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(v) => servers_in(v.get(key).cloned().unwrap_or(Value::Null)),
        Err(_) => Vec::new(),
    }
}

/// The servers in a repo file's servers object, the common shape every adapter reads its file into (Codex's TOML as
/// JSON): each named entry that is an object. Anything else has none.
pub(crate) fn servers_in(document: Value) -> Vec<(String, Map<String, Value>)> {
    let Value::Object(servers) = document else {
        return Vec::new();
    };
    servers
        .into_iter()
        .filter_map(|(name, entry)| match entry {
            Value::Object(entry) if !name.trim().is_empty() => Some((name, entry)),
            _ => None,
        })
        .collect()
}

/// A server's name in a session: `<repo>-<server>`, each character other than a letter, a digit, `_` or `-` as `-`
/// (Codex names a server inside a dotted `-c` key).
pub fn launch_name(repo: &str, server: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect()
    };
    format!("{}-{}", clean(repo), clean(server))
}

/// The names of a repo's servers switched off (140). A bad value reads as none.
pub fn off(repo: &Repo) -> Vec<String> {
    serde_json::from_str(&repo.mcp_off_json).unwrap_or_default()
}

/// Switches a repo's server `server` on or off for the project's tickets (140): `mcp_off_json` lists the ones off.
pub async fn set_on(
    e: impl sqlx::SqliteExecutor<'_> + Copy,
    repo_id: &str,
    server: &str,
    on: bool,
) -> Result<(), StoreError> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT mcp_off_json FROM project_repos WHERE id = ?")
            .bind(repo_id)
            .fetch_optional(e)
            .await?;
    let mut names: Vec<String> = stored
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    names.retain(|n| n != server);
    if !on {
        names.push(server.to_owned());
        names.sort();
    }
    sqlx::query("UPDATE project_repos SET mcp_off_json = ? WHERE id = ?")
        .bind(serde_json::to_string(&names).expect("names serialize"))
        .bind(repo_id)
        .execute(e)
        .await?;
    Ok(())
}

/// A repo's servers for Project settings (140), read from the user's checkout in every tool's file: each name once,
/// with the files that have it, in name order.
pub fn listed(repo: &Repo) -> Vec<ListedServer> {
    let folder = Path::new(&repo.path);
    let off = off(repo);
    let mut out: Vec<ListedServer> = Vec::new();
    for &tool in Tool::ALL {
        let source = format!("{}/{}", repo.name, tool.repo_mcp_file());
        for (server, _) in read_servers(tool, folder) {
            match out.iter_mut().find(|l| l.server == server) {
                Some(l) if l.sources.contains(&source) => {}
                Some(l) => l.sources.push(source.clone()),
                None => out.push(ListedServer {
                    name: launch_name(&repo.name, &server),
                    on: !off.contains(&server),
                    sources: vec![source.clone()],
                    server,
                }),
            }
        }
    }
    out.sort_by(|a, b| a.server.cmp(&b.server));
    out
}

/// The servers a session on `tool` at `room`'s root gets from its repos: every repo but the one the session starts in
/// (the home), for which `trusted` holds, each server not switched off, named after its repo and started in the repo's
/// folder in the room. None for a one-repo room.
pub fn room_servers(
    tool: Tool,
    room: &Room,
    trusted: impl Fn(&RoomRepo) -> bool,
) -> Vec<RepoServer> {
    if room.is_one_repo() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for repo in &room.repos {
        if repo.worktree == room.root || !trusted(repo) {
            continue;
        }
        let off = off(&repo.repo);
        for (server, mut entry) in read_servers(tool, &repo.worktree) {
            if off.contains(&server) {
                continue;
            }
            let local = entry.get("command").is_some()
                || entry.get("type").and_then(Value::as_str) == Some("local");
            let own_cwd = entry
                .remove("cwd")
                .and_then(|v| v.as_str().map(str::to_owned))
                .filter(|c| !c.trim().is_empty());
            let folder = match own_cwd {
                Some(cwd) => repo.worktree.join(cwd),
                None => repo.worktree.clone(),
            };
            out.push(RepoServer {
                repo: repo.repo.name.clone(),
                name: launch_name(&repo.repo.name, &server),
                server,
                folder,
                entry,
                local,
            });
        }
    }
    out
}

/// Adds the repos' servers to a ticket session's `launched` (its agent, its checker, a helper, and the agent resumed
/// for a PR step; tuq 140): the ticket's room, at `root` when the session's room is elsewhere (a helper's own), each
/// repo's servers for the session's tool as [`room_servers`] picks them, trusted as
/// [`crate::agent_tools::setup::Trust::trusts`] says, and the git folders its worktrees commit through
/// ([`add_git_to_launch`]'s). A one-repo room leaves the launch as it was; so does a room that can't be read, with a
/// warning.
pub async fn add_to_launch(
    board: &Board,
    adapters: &Adapters,
    launched: &mut Launched,
    project: &Project,
    ticket_id: &str,
    key: &str,
    root: &Path,
) {
    let Some(room) = several_repo_room(board, project, ticket_id, key, root).await else {
        return;
    };
    // Every repo's git folders, trusted or not and the home's too: the session commits in each worktree.
    adapters.add_repo_git_folders(launched, &git_folders(&room));
    let tool = launched.tool;
    let mut trusted = Vec::new();
    for repo in &room.repos {
        if board.trust().trusts(tool, Path::new(&repo.repo.path)).await {
            trusted.push(repo.repo.id.clone());
        }
    }
    let servers = room_servers(tool, &room, |r| trusted.contains(&r.repo.id));
    adapters.add_repo_servers(launched, &servers);
}

/// Only the git part of [`add_to_launch`], for a ticket's delivery session (the message writer's, Open PR's, Push's),
/// which commits and pushes in every repo but gets no repo's MCP servers (piece 7): every repo's git folders, trusted
/// or not and the home's too, through the adapter's [`crate::agent_tools::AgentTool::add_repo_git_folders`] (Codex:
/// `--add-dir` for each and git's automatic maintenance off in its environment). A one-repo room leaves the launch as
/// it was; so does a room that can't be read, with a warning.
pub async fn add_git_to_launch(
    board: &Board,
    adapters: &Adapters,
    launched: &mut Launched,
    project: &Project,
    ticket_id: &str,
    key: &str,
    root: &Path,
) {
    if let Some(room) = several_repo_room(board, project, ticket_id, key, root).await {
        adapters.add_repo_git_folders(launched, &git_folders(&room));
    }
}

/// The ticket's room, at `root` ([`rebased`]), when the project and the room have several repos; `None` for one repo,
/// and for a room that can't be read (logged as a warning: the session starts without the room's additions).
async fn several_repo_room(
    board: &Board,
    project: &Project,
    ticket_id: &str,
    key: &str,
    root: &Path,
) -> Option<Room> {
    if project.repos.len() < 2 {
        return None;
    }
    let room = match super::room::ticket_room(
        board.store().pool(),
        board.data(),
        project,
        ticket_id,
        key,
    )
    .await
    {
        Ok(room) => room,
        Err(e) => {
            tracing::warn!(
                ticket = key,
                error = %e,
                "can't read the ticket's room: its session starts without the repos' MCP servers and git folders"
            );
            return None;
        }
    };
    (!room.is_one_repo()).then(|| rebased(room, root))
}

/// The git folders outside a several-repo room that its worktrees commit through
/// ([`super::room::git_write_folders`]), each once, in the room's repo order; none for a one-repo room.
pub fn git_folders(room: &Room) -> Vec<PathBuf> {
    if room.is_one_repo() {
        return Vec::new();
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for repo in &room.repos {
        for folder in super::room::git_write_folders(&repo.worktree) {
            if !folder.starts_with(&room.root) && !out.contains(&folder) {
                out.push(folder);
            }
        }
    }
    out
}

/// `room` with its root at `root`, each repo at the same place inside it (a helper's room, at the root its session
/// starts in).
fn rebased(mut room: Room, root: &Path) -> Room {
    if room.root == root {
        return room;
    }
    for repo in &mut room.repos {
        if let Ok(rel) = repo.worktree.strip_prefix(&room.root) {
            repo.worktree = if rel.as_os_str().is_empty() {
                root.to_path_buf()
            } else {
                root.join(rel)
            };
        }
    }
    room.root = root.to_path_buf();
    room
}

/// A JSON value as a TOML value, for Codex's `-c <key>=<value>`: strings as basic strings, arrays, objects as inline
/// tables with quoted keys. `None` for a null (left out).
pub fn toml_value(value: &Value) -> Option<String> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        // JSON's escapes are TOML's basic-string escapes.
        Value::String(s) => serde_json::to_string(s).expect("a string serializes"),
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .filter_map(toml_value)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .filter_map(|(k, v)| Some(format!(
                    "{} = {}",
                    serde_json::to_string(k).expect("a key serializes"),
                    toml_value(v)?
                )))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn repo(name: &str, path: &Path, off: &[&str]) -> Repo {
        let mut repo = Repo::unsaved("p", path.display().to_string(), "main");
        repo.id = format!("r-{name}");
        repo.name = name.to_owned();
        repo.mcp_off_json = serde_json::to_string(off).unwrap();
        repo
    }

    /// A room without a home: `backend` and `frontend` side by side, each with a `db`; backend's `stripe` switched off.
    fn room(dir: &Path) -> Room {
        let root = dir.join("room");
        let repos = [("backend", &["stripe"][..]), ("frontend", &[][..])]
            .into_iter()
            .map(|(name, off)| RoomRepo {
                repo: repo(name, &dir.join(name), off),
                worktree: root.join(name),
                row: None,
            })
            .collect();
        Room { root, repos }
    }

    #[test]
    fn each_tool_reads_its_own_file() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(
            &r.join(".mcp.json"),
            r#"{"mcpServers": {"db": {"command": "node", "args": ["db.js"]}, "web": {"type": "http", "url": "https://x"}}}"#,
        );
        write(
            &r.join(".codex/config.toml"),
            "model = \"x\"\n[mcp_servers.db]\ncommand = \"node\"\nargs = [\"db.js\"]\n[mcp_servers.db.env]\nA = \"1\"\n",
        );
        write(
            &r.join("opencode.json"),
            r#"{"mcp": {"db": {"type": "local", "command": ["node", "db.js"]}}}"#,
        );
        let names = |tool| {
            read_servers(tool, r)
                .into_iter()
                .map(|(n, _)| n)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Tool::Claude), ["db", "web"]);
        assert_eq!(names(Tool::Copilot), ["db", "web"]);
        assert_eq!(names(Tool::Codex), ["db"]);
        assert_eq!(names(Tool::OpenCode), ["db"]);
        assert_eq!(
            Value::Object(read_servers(Tool::Codex, r).remove(0).1),
            json!({"command": "node", "args": ["db.js"], "env": {"A": "1"}})
        );
        // A broken file has none.
        write(&r.join(".mcp.json"), "{");
        assert!(read_servers(Tool::Claude, r).is_empty());
    }

    #[test]
    fn servers_are_named_after_their_repo_and_switched_off_ones_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let room = room(dir.path());
        write(
            &room.root.join("backend/.mcp.json"),
            r#"{"mcpServers": {"db": {"command": "node", "args": ["db.js"], "cwd": "tools"}, "stripe": {"command": "stripe"}}}"#,
        );
        write(
            &room.root.join("frontend/.mcp.json"),
            r#"{"mcpServers": {"db": {"command": "node", "args": ["db.js"]}, "docs": {"type": "http", "url": "https://d"}}}"#,
        );
        let servers = room_servers(Tool::Claude, &room, |_| true);
        let names: Vec<_> = servers.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["backend-db", "frontend-db", "frontend-docs"]);
        // Its own `cwd` is inside its repo, and taken out of the entry.
        assert_eq!(servers[0].folder, room.root.join("backend").join("tools"));
        assert!(!servers[0].entry.contains_key("cwd"));
        assert_eq!(servers[1].folder, room.root.join("frontend"));
        assert!(servers[1].local && !servers[2].local);
        // An untrusted repo adds none.
        let only_frontend = room_servers(Tool::Claude, &room, |r| r.repo.name == "frontend");
        assert_eq!(only_frontend.len(), 2);
    }

    #[test]
    fn a_one_repo_room_and_the_home_add_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut room = room(dir.path());
        write(
            &room.root.join("backend/.mcp.json"),
            r#"{"mcpServers": {"db": {"command": "node"}}}"#,
        );
        write(
            &room.root.join("frontend/.mcp.json"),
            r#"{"mcpServers": {"db": {"command": "node"}}}"#,
        );
        // backend as the home: the session starts in it, so the tool loads its servers itself.
        room.root = room.root.join("backend");
        room.repos[0].worktree = room.root.clone();
        room.repos[1].worktree = room.root.join("frontend");
        write(
            &room.root.join("frontend/.mcp.json"),
            r#"{"mcpServers": {"db": {"command": "node"}}}"#,
        );
        let names: Vec<_> = room_servers(Tool::Claude, &room, |_| true)
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["frontend-db"]);
        room.repos.truncate(1);
        assert!(room_servers(Tool::Claude, &room, |_| true).is_empty());
    }

    #[test]
    fn a_name_keeps_letters_digits_dashes_and_underscores() {
        assert_eq!(launch_name("backend", "db"), "backend-db");
        assert_eq!(launch_name("shop.web", "my db"), "shop-web-my-db");
    }

    #[test]
    fn settings_list_each_server_once_with_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path().join("backend");
        write(
            &r.join(".mcp.json"),
            r#"{"mcpServers": {"stripe": {"command": "s"}, "db": {"command": "node"}}}"#,
        );
        write(
            &r.join(".codex/config.toml"),
            "[mcp_servers.db]\ncommand = \"node\"\n",
        );
        let listed = listed(&repo("backend", &r, &["stripe"]));
        assert_eq!(
            listed,
            [
                ListedServer {
                    server: "db".into(),
                    name: "backend-db".into(),
                    sources: vec![
                        "backend/.mcp.json".into(),
                        "backend/.codex/config.toml".into()
                    ],
                    on: true,
                },
                ListedServer {
                    server: "stripe".into(),
                    name: "backend-stripe".into(),
                    sources: vec!["backend/.mcp.json".into()],
                    on: false,
                },
            ]
        );
    }

    #[test]
    fn json_values_become_toml_values() {
        assert_eq!(
            toml_value(&json!("C:\\x \"y\"")).unwrap(),
            r#""C:\\x \"y\"""#
        );
        assert_eq!(
            toml_value(&json!(["a", 1, true])).unwrap(),
            r#"["a", 1, true]"#
        );
        assert_eq!(toml_value(&json!({"A": "1"})).unwrap(), r#"{"A" = "1"}"#);
        assert_eq!(toml_value(&Value::Null), None);
        // What Codex reads back is the same value.
        let doc: toml_edit::DocumentMut = format!(
            "x = {}",
            toml_value(&json!({"env": {"K": "a\\b"}, "args": ["--p=1"]})).unwrap()
        )
        .parse()
        .unwrap();
        assert_eq!(
            super::super::hooks::toml_item_to_json(&doc["x"]),
            json!({"env": {"K": "a\\b"}, "args": ["--p=1"]})
        );
    }
}
