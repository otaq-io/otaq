//! `otaq run-in <dir> -- <command…>` (tuq 140, several-repos piece 7): a repo's MCP server in a session started above
//! the repos starts in its repo's folder, as Claude Code's launch names it (Claude Code ignores a server's `cwd`).
//!
//! The server is a stand-in: an `sh` script at a relative path (so it only starts from its repo) that answers each
//! JSON-RPC line on stdin with its repo and the folder it runs in, over stdout, as an MCP stdio server speaks. No agent
//! tool runs. Unix only: the stand-in is an `sh` script.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use otaq_core::agent_tools::claude::ClaudeLaunch;
use otaq_core::agent_tools::{
    Adapters, FirstPrompt, LaunchContext, LaunchRequest, LaunchRole, Tool,
};
use otaq_core::repos::Repo;
use otaq_core::repos::room::{Room, RoomRepo};
use serde_json::Value;

const CB: &str = env!("CARGO_BIN_EXE_otaq");

/// Answers each line with `{"id": <n>, "result": {"repo": <$1>, "cwd": <its folder>}}`; ends at EOF.
const SERVER_SH: &str = r#"n=0
while IFS= read -r line; do
  n=$((n+1))
  printf '{"jsonrpc":"2.0","id":%s,"result":{"repo":"%s","cwd":"%s"}}\n' "$n" "$1" "$(pwd -P)"
done
"#;

fn canonical(path: &Path) -> String {
    std::fs::canonicalize(path).unwrap().display().to_string()
}

/// A repo at `room/<name>` with the stand-in at `tools/db-server.sh` and a `db` in its `.mcp.json`.
fn repo(root: &Path, name: &str) -> RoomRepo {
    let folder = root.join(name);
    std::fs::create_dir_all(folder.join("tools")).unwrap();
    std::fs::write(folder.join("tools").join("db-server.sh"), SERVER_SH).unwrap();
    std::fs::write(
        folder.join(".mcp.json"),
        format!(
            r#"{{"mcpServers": {{"db": {{"command": "sh", "args": ["tools/db-server.sh", "{name}"]}}}}}}"#
        ),
    )
    .unwrap();
    let mut row = Repo::unsaved("p", folder.display().to_string(), "main");
    row.id = format!("r-{name}");
    row.name = name.to_owned();
    RoomRepo {
        repo: row,
        worktree: folder,
        row: None,
    }
}

/// Starts `command args…`, sends two lines and closes stdin; its answers and exit code.
fn talk(command: &str, args: &[String]) -> (Vec<Value>, i32) {
    let mut child = Command::new(command)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut answers = Vec::new();
    for request in [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"query"}}"#,
    ] {
        writeln!(stdin, "{request}").unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        answers.push(serde_json::from_str(&line).unwrap());
    }
    drop(stdin);
    let status = child.wait().unwrap();
    (answers, status.code().unwrap_or(-1))
}

/// A two-repo room's `db`s, as Claude Code's launch adds them, each answer from its own repo's folder, over the
/// server's own stdin and stdout.
#[test]
fn each_repos_server_answers_from_its_repo_through_claude_codes_launch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("room");
    let room = Room {
        repos: vec![repo(&root, "backend"), repo(&root, "frontend")],
        root: root.clone(),
    };
    let bin_dir = PathBuf::from(CB).parent().unwrap().to_path_buf();
    let adapters = Adapters::launching_only(
        Some(LaunchContext {
            bin_dir,
            plugin_dir: dir.path().join("plugin"),
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: ClaudeLaunch {
                program: vec!["claude".into()],
                config_dir: None,
            },
        }),
        otaq_core::data_dir::DataDir::new(dir.path().join("data")),
    );
    let mut launched = adapters
        .launch(
            Some(Tool::Claude),
            &LaunchRequest {
                role: LaunchRole::TicketAgent,
                cwd: root.clone(),
                project: "SHOP".into(),
                ticket: Some("SHOP-1".parse().unwrap()),
                port: 4000,
                first_prompt: Some(FirstPrompt::Text("go".into())),
                resume: None,
                model: None,
                effort: None,
                title: None,
                theme: otaq_core::board::settings::Theme::OtaqDark,
            },
        )
        .unwrap();
    let servers = otaq_core::repos::config::room_servers(Tool::Claude, &room, |_| true);
    adapters.add_repo_servers(&mut launched, &servers);
    let args = &launched.plan.args;
    let at = args.iter().position(|a| a == "--mcp-config").unwrap();
    let config: Value = serde_json::from_str(&args[at + 1]).unwrap();
    for name in ["backend", "frontend"] {
        let entry = &config["mcpServers"][format!("{name}-db")];
        let command = entry["command"].as_str().unwrap();
        assert_eq!(canonical(Path::new(command)), canonical(Path::new(CB)));
        let args: Vec<String> = entry["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap().to_owned())
            .collect();
        let (answers, code) = talk(command, &args);
        assert_eq!(code, 0);
        for (n, answer) in answers.iter().enumerate() {
            assert_eq!(answer["id"], n + 1);
            assert_eq!(answer["result"]["repo"], name);
            assert_eq!(answer["result"]["cwd"], canonical(&root.join(name)));
        }
    }
}

/// The command's exit code is `otaq run-in`'s; one that can't start is 127, with its reason on stderr.
#[test]
fn the_exit_code_is_the_commands() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(CB)
        .args(["run-in"])
        .arg(dir.path())
        .args(["--", "sh", "-c", "pwd -P; exit 3"])
        .output()
        .unwrap();
    assert_eq!(status.status.code(), Some(3));
    assert_eq!(
        String::from_utf8_lossy(&status.stdout).trim(),
        canonical(dir.path())
    );
    let missing = Command::new(CB)
        .args(["run-in"])
        .arg(dir.path())
        .args(["--", "no-such-program-here"])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no-such-program-here"));
    // A relative program with a folder in it is the folder's.
    std::fs::write(dir.path().join("here.sh"), "#!/bin/sh\necho here\n").unwrap();
    std::fs::set_permissions(
        dir.path().join("here.sh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let relative = Command::new(CB)
        .args(["run-in"])
        .arg(dir.path())
        .args(["--", "./here.sh"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&relative.stdout).trim(), "here");
}
