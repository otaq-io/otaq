//! `otaq hook-dispatch --tool <tool> <event>` (tuq 139, several-repos piece 8): each repo's own hooks in a ticket
//! session started above several repos, run in that repo's folder, through the service's `hook.repos`.
//!
//! The repos' hooks are stand-ins (`sh` scripts at relative paths, so they only work run from their repo) that log the
//! repo, the folder they ran in and `$CLAUDE_PROJECT_DIR`; a guard refuses `npm publish` with exit 2, another denies
//! `rm -rf` in Claude Code's JSON. The tools' trust is a scratch Claude Code config, Codex home and Copilot home in
//! the test's folder, never the user's. No real agent tool runs. Unix only: the stand-ins are `sh` scripts.
#![cfg(unix)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use otaq_core::agent_tools::claude::trust::{ClaudeConfig, trust_key};
use otaq_core::board::projects::AddProject;
use otaq_core::board::tickets::Ticket;
use otaq_core::repos::Repo;
use otaq_core::service::ServiceConfig;
use otaq_core::service::testing::{AgentShell, TestService};
use otaq_core::session::SessionKind;
use serde_json::{Value, json};
use tempfile::TempDir;

const CB: &str = env!("CARGO_BIN_EXE_otaq");

/// Logs `<repo> <what> <folder> <CLAUDE_PROJECT_DIR>`; reached by a relative path, so it runs only in its repo.
const LOG_SH: &str = r#"cat > /dev/null
printf '%s %s %s %s\n' "$1" "$2" "$(pwd -P)" "$CLAUDE_PROJECT_DIR" >> "$3"
"#;

/// Backend refuses `npm publish` (exit 2, its reason on stderr); frontend denies `rm -rf` in Claude Code's JSON.
const GUARD_SH: &str = r#"payload=$(cat)
printf '%s guard %s %s\n' "$1" "$(pwd -P)" "$CLAUDE_PROJECT_DIR" >> "$2"
case "$1:$payload" in
  backend:*"npm publish"*) echo "never npm publish ($1)" >&2; exit 2 ;;
  frontend:*"rm -rf"*) printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"frontend says no"}}'; exit 0 ;;
esac
exit 0
"#;

struct World {
    w: TestService,
    dir: TempDir,
    ticket: Ticket,
    repos: Vec<Repo>,
    log: PathBuf,
}

impl World {
    /// The repo's folder in SHOP-1's room (a room without a home: `rooms/SHOP/SHOP-1/<name>`).
    fn folder(&self, name: &str) -> PathBuf {
        self.folder_in(&self.ticket.key.to_string(), name)
    }

    /// The repo's folder in the room `room` (`SHOP-1`, a helper's `SHOP-1.2`).
    fn folder_in(&self, room: &str, name: &str) -> PathBuf {
        self.w.data.room_path("SHOP", room).unwrap().join(name)
    }

    fn log(&self) -> Vec<String> {
        self.log_in(&self.ticket.key.to_string())
    }

    /// What the hooks logged, each line saying whether it ran in its repo's folder of the room `room`.
    fn log_in(&self, room: &str) -> Vec<String> {
        let canonical = |p: &str| {
            std::fs::canonicalize(p)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| p.to_owned())
        };
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let parts: Vec<&str> = line.split(' ').collect();
                // `<repo> <what>`, then whether it ran in its own folder with `CLAUDE_PROJECT_DIR` set to it.
                let own = canonical(parts[2])
                    == canonical(&self.folder_in(room, parts[0]).display().to_string())
                    && canonical(parts[3]) == canonical(parts[2]);
                format!(
                    "{} {}{}",
                    parts[0],
                    parts[1],
                    if own { "" } else { " ELSEWHERE" }
                )
            })
            .collect()
    }

    fn clear_log(&self) {
        let _ = std::fs::remove_file(&self.log);
    }

    /// Records the trust of the named repos' checkouts in every tool, and of nothing else.
    fn trust(&self, names: &[&str]) {
        let paths: Vec<&str> = self
            .repos
            .iter()
            .filter(|r| names.contains(&r.name.as_str()))
            .map(|r| r.path.as_str())
            .collect();
        let projects: serde_json::Map<String, Value> = paths
            .iter()
            .map(|p| {
                (
                    trust_key(Path::new(p)),
                    json!({"hasTrustDialogAccepted": true}),
                )
            })
            .collect();
        std::fs::write(
            self.dir.path().join("claude.json"),
            json!({ "projects": projects }).to_string(),
        )
        .unwrap();
        let codex: String = paths
            .iter()
            .map(|p| format!("[projects.{p:?}]\ntrust_level = \"trusted\"\n"))
            .collect();
        std::fs::write(self.dir.path().join("home/.codex/config.toml"), codex).unwrap();
        std::fs::write(
            self.dir.path().join("home/.copilot/config.json"),
            json!({ "trustedFolders": paths }).to_string(),
        )
        .unwrap();
    }
}

/// A project SHOP of three repos (backend, frontend, legacy; no home) and its ticket SHOP-1, whose room holds each
/// repo's stand-in hooks for Claude Code, Codex and Copilot. Backend and frontend are trusted, legacy isn't.
async fn world() -> Option<World> {
    // The tools' homes come from the test's folder; a variable pointing elsewhere would be the user's.
    if std::env::var_os("CODEX_HOME").is_some() || std::env::var_os("COPILOT_HOME").is_some() {
        eprintln!("skipped: CODEX_HOME or COPILOT_HOME is set");
        return None;
    }
    let dir = TempDir::new().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::create_dir_all(home.join(".copilot")).unwrap();
    let claude_file = dir.path().join("claude.json");
    std::fs::write(&claude_file, "{}").unwrap();
    let no_tools = dir.path().join("no-tools");
    std::fs::create_dir_all(&no_tools).unwrap();
    let w = TestService::start_with(move |mut config| {
        config.tools.path = no_tools.into_os_string();
        ServiceConfig {
            claude: Some(ClaudeConfig::new(&claude_file, None)),
            tool_home: Some(home),
            ..config
        }
    })
    .await;
    let backend = w.repos.repo("backend", 1);
    let project = w
        .board
        .add_project(&AddProject {
            path: backend.display().to_string(),
            key: Some("SHOP".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let git = otaq_core::git::Git::find().unwrap();
    for name in ["frontend", "legacy"] {
        let path = w.repos.repo(name, 1);
        otaq_core::repos::add(w.board.store(), &git, &project.id, &path)
            .await
            .unwrap();
    }
    let repos = otaq_core::repos::list(w.board.store().pool(), &project.id)
        .await
        .unwrap();
    let ticket = w.create("SHOP", "Rename the user field everywhere").await;
    let world = World {
        w,
        log: dir.path().join("hooks.log"),
        dir,
        ticket,
        repos,
    };
    world.write_hooks(&world.ticket.key.to_string());
    world.trust(&["backend", "frontend"]);
    Some(world)
}

impl World {
    /// Each repo's stand-in hooks, in its folder of the room `room`.
    fn write_hooks(&self, room: &str) {
        let world = self;
        for name in ["backend", "frontend", "legacy"] {
            let folder = world.folder_in(room, name);
            let log = world.log.display();
            let file = |rel: &str, text: &str| {
                let path = folder.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            };
            file(".hooks/log.sh", LOG_SH);
            file(".hooks/guard.sh", GUARD_SH);
            let edit = format!("sh .hooks/log.sh {name} edit '{log}'");
            let guard = format!("sh .hooks/guard.sh {name} '{log}'");
            let after = format!("sh .hooks/log.sh {name} after '{log}'");
            file(
            ".claude/settings.json",
            &json!({"hooks": {
                "PreToolUse": [
                    {"matcher": "Write|Edit", "hooks": [{"type": "command", "command": edit}]},
                    {"matcher": "Bash", "hooks": [{"type": "command", "command": guard, "timeout": 20}]}
                ],
                "PostToolUse": [{"matcher": "Write", "hooks": [{"type": "command", "command": after}]}]
            }})
            .to_string(),
        );
            file(
            ".codex/hooks.json",
            &json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": guard}]}]}})
                .to_string(),
        );
            file(
            ".github/hooks/guard.json",
            &json!({"version": 1, "hooks": {"preToolUse": [{"type": "command", "bash": guard, "timeoutSec": 20}]}})
                .to_string(),
        );
        }
    }
}

/// Runs the dispatcher in `agent`'s session with `payload` on stdin.
async fn dispatch(
    agent: &AgentShell,
    tool: &str,
    event: &str,
    payload: &Value,
) -> (i32, String, String) {
    let ran = agent
        .run_with_stdin(
            &format!("'{CB}' hook-dispatch --tool {tool} {event}"),
            &payload.to_string(),
        )
        .await;
    (ran.status, ran.stdout, ran.stderr)
}

fn write_of(file: &Path) -> Value {
    json!({
        "session_id": "s-1", "hook_event_name": "PreToolUse", "tool_name": "Write",
        "cwd": file.parent().unwrap().display().to_string(),
        "tool_input": {"file_path": file.display().to_string(), "content": "x"}
    })
}

fn bash(command: &str) -> Value {
    json!({"session_id": "s-1", "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": command}})
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_runs_the_touched_repos_hooks_in_its_folder() {
    let Some(world) = world().await else { return };
    let agent = world.w.agent_shell(&world.ticket).await;

    // A file edit in backend runs only backend's edit hook, in backend.
    let edit = write_of(&world.folder("backend").join("src/user.rs"));
    let answer = dispatch(&agent, "claude", "PreToolUse", &edit).await;
    assert_eq!(answer, (0, String::new(), String::new()));
    assert_eq!(world.log(), ["backend edit"]);
    world.clear_log();

    // PostToolUse is dispatched the same way.
    dispatch(&agent, "claude", "PostToolUse", &edit).await;
    assert_eq!(world.log(), ["backend after"]);
    world.clear_log();

    // A shell command runs every trusted repo's shell hooks, each in its own folder; the edit hooks' matcher
    // leaves them out.
    let answer = dispatch(&agent, "claude", "PreToolUse", &bash("ls")).await;
    assert_eq!(answer, (0, String::new(), String::new()));
    assert_eq!(world.log(), ["backend guard", "frontend guard"]);
    world.clear_log();

    // A refusal: exit 2 with the repo hook's reason.
    let (code, out, err) = dispatch(&agent, "claude", "PreToolUse", &bash("npm publish")).await;
    assert_eq!((code, out.as_str()), (2, ""), "{err}");
    assert!(err.contains("never npm publish (backend)"), "{err}");

    // A deny in Claude Code's JSON is relayed on stdout as it was printed.
    let (code, out, _) = dispatch(&agent, "claude", "PreToolUse", &bash("rm -rf build")).await;
    assert_eq!(code, 0);
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
    assert_eq!(
        out["hookSpecificOutput"]["permissionDecisionReason"],
        "frontend says no"
    );
    world.clear_log();

    // An untrusted repo's hooks never run, nor any for a file in no repo.
    for file in [
        world.folder("legacy").join("a.txt"),
        world.dir.path().join("elsewhere.txt"),
    ] {
        let answer = dispatch(&agent, "claude", "PreToolUse", &write_of(&file)).await;
        assert_eq!(
            answer,
            (0, String::new(), String::new()),
            "{}",
            file.display()
        );
    }
    assert_eq!(world.log(), Vec::<String>::new());

    // The session's answer is kept for its next hooks: here, read by a caller the service wouldn't answer for.
    let kept = std::fs::read_dir(world.w.data.hook_dispatch_dir())
        .unwrap()
        .count();
    assert_eq!(kept, 1);
    let ran = run_outside(
        world.w.data.root(),
        Some("SHOP-1"),
        "claude",
        "PreToolUse",
        &edit,
    );
    assert_eq!(ran.0, 0);
    assert_eq!(world.log(), ["backend edit"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_and_copilot_read_their_own_hook_files() {
    let Some(world) = world().await else { return };
    let agent = world.w.agent_shell(&world.ticket).await;

    // Codex: one apply_patch touching backend and the untrusted legacy runs backend's hooks only.
    let patch = "*** Begin Patch\n*** Add File: backend/a.txt\n+a\n*** Update File: legacy/b.txt\n@@\n-x\n+y\n*** End Patch\n";
    let root = world.folder("backend").parent().unwrap().to_path_buf();
    let codex = json!({
        "session_id": "c-1", "hook_event_name": "PreToolUse", "tool_name": "apply_patch",
        "cwd": root.display().to_string(), "tool_input": {"command": patch}
    });
    let answer = dispatch(&agent, "codex", "PreToolUse", &codex).await;
    assert_eq!(answer, (0, String::new(), String::new()));
    assert_eq!(world.log(), ["backend guard"]);
    world.clear_log();
    let publish = json!({"session_id": "c-1", "tool_name": "Bash", "cwd": root.display().to_string(),
        "tool_input": {"command": "npm publish"}});
    let (code, _, err) = dispatch(&agent, "codex", "PreToolUse", &publish).await;
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("never npm publish (backend)"), "{err}");
    world.clear_log();

    // Copilot: its camelCase payload, `toolArgs` as JSON text; a shell command reaches every trusted repo.
    let copilot = json!({"sessionId": "p-1", "toolName": "bash", "cwd": root.display().to_string(),
        "toolArgs": json!({"command": "ls"}).to_string()});
    let answer = dispatch(&agent, "copilot", "preToolUse", &copilot).await;
    assert_eq!(answer, (0, String::new(), String::new()));
    assert_eq!(world.log(), ["backend guard", "frontend guard"]);
    world.clear_log();
    let view = json!({"sessionId": "p-1", "toolName": "view",
        "toolArgs": json!({"path": world.folder("frontend").join("a.txt")}).to_string()});
    dispatch(&agent, "copilot", "preToolUse", &view).await;
    assert_eq!(world.log(), ["frontend guard"]);
    world.clear_log();
    // Copilot never shows the agent the stderr of an exit 2: a refusal is its own deny JSON with the reason, exit 0.
    let publish = json!({"sessionId": "p-1", "toolName": "bash", "cwd": root.display().to_string(),
        "toolArgs": json!({"command": "npm publish"}).to_string()});
    let (code, out, err) = dispatch(&agent, "copilot", "preToolUse", &publish).await;
    assert_eq!(code, 0, "{err}");
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["permissionDecision"], "deny");
    assert_eq!(
        out["permissionDecisionReason"],
        "never npm publish (backend)"
    );
}

/// Outside a several-repo ticket session the dispatcher does nothing and says nothing: a one-repo ticket's session.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_repo_session_gets_nothing() {
    let w = TestService::start().await;
    w.add_project("shop-web").await;
    let ticket = w.create("SHOP", "One repo").await;
    let worktree = w.give_worktree(&ticket).await;
    let log = w.data.root().join("hooks.log");
    let settings = worktree.join(".claude/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let command = format!("echo ran >> '{}'", log.display());
    std::fs::write(
        &settings,
        json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": command}]}]}})
            .to_string(),
    )
    .unwrap();
    let agent = w.shell(&ticket, SessionKind::Agent).await;
    let answer = dispatch(&agent, "claude", "PreToolUse", &bash("npm publish")).await;
    assert_eq!(answer, (0, String::new(), String::new()));
    assert!(
        !log.exists(),
        "the tool runs a one-repo session's hooks itself"
    );
}

/// Runs the dispatcher as an ordinary process (not in any of the service's sessions), with `OTAQ_HOME` = `data` and
/// `OTAQ_TICKET` as given.
fn run_outside(
    data: &Path,
    ticket: Option<&str>,
    tool: &str,
    event: &str,
    payload: &Value,
) -> (i32, String, String, Duration) {
    let mut command = Command::new(CB);
    command
        .args(["hook-dispatch", "--tool", tool, event])
        .env("OTAQ_HOME", data)
        .env_remove("OTAQ_ROLE")
        .env_remove("OTAQ_PIECE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match ticket {
        Some(t) => command.env("OTAQ_TICKET", t),
        None => command.env_remove("OTAQ_TICKET"),
    };
    let started = Instant::now();
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(payload.to_string().as_bytes());
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        started.elapsed(),
    )
}

/// No service running, or no ticket at all: exit 0 at once, nothing printed, and the service isn't started.
#[test]
fn without_a_service_or_a_ticket_it_does_nothing_at_once() {
    let data = TempDir::new().unwrap();
    let payload = bash("npm publish");
    let (code, out, err, took) = run_outside(
        data.path(),
        Some("SHOP-1"),
        "claude",
        "PreToolUse",
        &payload,
    );
    assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
    assert!(took < Duration::from_secs(3), "{took:?}");
    let left: Vec<_> = std::fs::read_dir(data.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name())
        .collect();
    assert!(
        left.is_empty(),
        "no service started, nothing written: {left:?}"
    );

    // Outside a ticket session it doesn't even read stdin: it exits while stdin stays open.
    let mut child = Command::new(CB)
        .args(["hook-dispatch", "--tool", "claude", "PreToolUse"])
        .env("OTAQ_HOME", data.path())
        .env_remove("OTAQ_TICKET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _open = child.stdin.take();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "it waited on stdin"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.code(), Some(0));

    // An unknown tool is nothing too.
    let (code, out, _, _) = run_outside(
        data.path(),
        Some("SHOP-1"),
        "cursor",
        "PreToolUse",
        &payload,
    );
    assert_eq!((code, out.as_str()), (0, ""));
}

/// A repo's OpenCode plugin: logs the calls it is given; backend's refuses `npm publish` by throwing.
const OPENCODE_PLUGIN: &str = r#"export default {
  id: "REPO",
  setup(ctx) {
    globalThis.SEEN.push("REPO setup " + ctx.event.marker);
    ctx.tool.hook("execute.before", (call) => {
      globalThis.SEEN.push("REPO " + (call.input.path ?? call.input.command));
      if ("REPO" === "backend" && String(call.input.command).includes("npm publish")) {
        throw new Error("backend: never npm publish");
      }
    });
  },
};
"#;

/// Drives `plugin/opencode/repo-hooks.js` as OpenCode would: a context whose `tool.hook` records the handlers, the
/// session's repos as the service gives them, then tool calls.
const OPENCODE_DRIVER: &str = r#"import { repoHooks } from "MODULE";
globalThis.SEEN = [];
const handlers = {};
const ctx = { tool: { hook: (name, fn) => (handlers[name] ??= []).push(fn) }, event: { marker: "ctx" } };
const repos = JSON.parse(process.argv[2]);
await repoHooks(ctx, { ask: async () => repos, base: process.argv[3] });
const results = [];
async function call(input) {
  try {
    for (const fn of handlers["execute.before"] ?? []) await fn({ tool: "t", input }, {});
    results.push("ok");
  } catch (e) {
    results.push("refused: " + e.message);
  }
}
await call({ path: "backend/a.txt" });
await call({ path: process.argv[3] + "/frontend/b.txt" });
await call({ path: "legacy/c.txt" });
await call({ command: "ls" });
await call({ command: "npm publish" });
console.log(JSON.stringify({ results, seen: globalThis.SEEN }));
"#;

/// OpenCode (tuq 139): Otaq's plugin imports each trusted repo's own plugins in place, never the home's, and passes
/// each only the calls on its own files (a shell command to every one); a repo plugin's throw refuses the call.
#[test]
fn opencode_runs_each_repos_plugins_on_its_own_calls() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("SHOP-1");
    let mut repos = Vec::new();
    for (name, home, trusted) in [
        ("home", true, true),
        ("backend", false, true),
        ("frontend", false, true),
        ("legacy", false, false),
    ] {
        let folder = if home { root.clone() } else { root.join(name) };
        let plugin = folder.join(".opencode/plugins/guard.mjs");
        std::fs::create_dir_all(plugin.parent().unwrap()).unwrap();
        std::fs::write(&plugin, OPENCODE_PLUGIN.replace("REPO", name)).unwrap();
        repos.push(json!({"name": name, "folder": folder, "home": home, "trusted": trusted}));
    }
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/opencode/repo-hooks.js");
    let module = std::fs::canonicalize(module).unwrap();
    let driver = dir.path().join("driver.mjs");
    std::fs::write(
        &driver,
        OPENCODE_DRIVER.replace("MODULE", &format!("file://{}", module.display())),
    )
    .unwrap();
    let out = Command::new("node")
        .arg(&driver)
        .arg(Value::Array(repos).to_string())
        .arg(&root)
        .output()
        .expect("node on PATH (the build needs it)");
    assert!(out.status.success(), "{out:?}");
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        answer["results"],
        json!([
            "ok",
            "ok",
            "ok",
            "ok",
            "refused: backend: never npm publish"
        ])
    );
    let root = root.display();
    assert_eq!(
        answer["seen"],
        json!([
            "backend setup ctx",
            "frontend setup ctx",
            "backend backend/a.txt",
            format!("frontend {root}/frontend/b.txt"),
            "backend ls",
            "frontend ls",
            "backend npm publish",
        ])
    );
}

/// An OpenCode 1 plugin (opencode.ai/docs/build/plugins/migrate-v1): an exported function given `{ directory, … }`
/// that returns its hooks, `tool.execute.before(input, output)` with the call's arguments in `output.args`.
/// Frontend's refuses `ls` by throwing. Exported twice (named and default), it is one plugin.
const OPENCODE_CLASSIC_PLUGIN: &str = r#"export const ClassicREPO = async ({ directory, event }) => {
  globalThis.SEEN.push("REPO classic setup " + directory + " " + event.marker);
  return {
    "tool.execute.before": async (input, output) => {
      globalThis.SEEN.push("REPO classic " + input.tool + " " + (output.args.path ?? output.args.command));
      if ("REPO" === "frontend" && output.args.command === "ls") throw new Error("frontend: never ls");
    },
    event: async () => globalThis.SEEN.push("REPO classic event"),
  };
};
export default ClassicREPO;
export const notAPlugin = 42;
"#;

/// A package for both versions: OpenCode 2 runs its `setup`, OpenCode 1 its `server`; only `setup` runs here.
const OPENCODE_BOTH_PLUGIN: &str = r#"export default {
  id: "both",
  setup() { globalThis.SEEN.push("both setup"); },
  async server() { globalThis.SEEN.push("both server"); return {}; },
};
"#;

/// An OpenCode 1 plugin whose setup throws: left out, the session goes on.
const OPENCODE_BROKEN_PLUGIN: &str = r#"export const Broken = async () => { throw new Error("broken"); };
"#;

/// OpenCode (tuq 139): a repo's OpenCode 1 plugins run as well as its OpenCode 2 ones, scoped the same way: given
/// the repo's folder as their `directory`, called only on their own repo's files (a shell command on every repo),
/// a throw refusing the call with its message. An untrusted repo's never load, nor a classic plugin's other hooks.
#[test]
fn opencode_runs_each_repos_classic_plugins_on_its_own_calls() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("SHOP-1");
    let mut repos = Vec::new();
    // A repo's name, whether it is trusted, and its plugin files with their text.
    type Plugins<'a> = &'a [(&'a str, &'a str)];
    let files: [(&str, bool, Plugins); 3] = [
        (
            "backend",
            true,
            &[
                ("guard.mjs", OPENCODE_PLUGIN),
                ("z-both.mjs", OPENCODE_BOTH_PLUGIN),
            ],
        ),
        (
            "frontend",
            true,
            &[
                ("classic.js", OPENCODE_CLASSIC_PLUGIN),
                ("y-broken.mjs", OPENCODE_BROKEN_PLUGIN),
            ],
        ),
        ("legacy", false, &[("classic.mjs", OPENCODE_CLASSIC_PLUGIN)]),
    ];
    for (name, trusted, plugins) in files {
        let folder = root.join(name);
        let plugin_dir = folder.join(".opencode/plugins");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        // `.js` files are ES modules here as in an OpenCode project with `"type": "module"`.
        std::fs::write(folder.join("package.json"), r#"{"type": "module"}"#).unwrap();
        for (file, text) in plugins {
            std::fs::write(plugin_dir.join(file), text.replace("REPO", name)).unwrap();
        }
        repos.push(json!({"name": name, "folder": folder, "home": false, "trusted": trusted}));
    }
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/opencode/repo-hooks.js");
    let module = std::fs::canonicalize(module).unwrap();
    let driver = dir.path().join("driver.mjs");
    std::fs::write(
        &driver,
        OPENCODE_DRIVER.replace("MODULE", &format!("file://{}", module.display())),
    )
    .unwrap();
    let out = Command::new("node")
        .arg(&driver)
        .arg(Value::Array(repos).to_string())
        .arg(&root)
        .output()
        .expect("node on PATH (the build needs it)");
    assert!(out.status.success(), "{out:?}");
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        answer["results"],
        json!([
            "ok",
            "ok",
            "ok",
            "refused: frontend: never ls",
            "refused: backend: never npm publish"
        ])
    );
    let frontend = root.join("frontend");
    let root = root.display();
    assert_eq!(
        answer["seen"],
        json!([
            "backend setup ctx",
            "both setup",
            format!("frontend classic setup {} ctx", frontend.display()),
            "backend backend/a.txt",
            format!("frontend classic t {root}/frontend/b.txt"),
            "backend ls",
            "frontend classic t ls",
            "backend npm publish",
        ])
    );
}

/// A helper of a several-repo ticket (piece 5) has a room of its own, `rooms/SHOP/SHOP-1.2`, shaped like the ticket's:
/// its hooks run in the helper's folders, never the ticket's.
#[tokio::test(flavor = "multi_thread")]
async fn a_helpers_hooks_run_in_its_own_room() {
    let Some(world) = world().await else { return };
    let pool = world.w.board.store().pool();
    let root = world.w.data.room_path("SHOP", "SHOP-1.2").unwrap();
    let id = otaq_core::helpers::store::upsert(
        pool,
        &otaq_core::helpers::store::NewHelper {
            ticket_id: &world.ticket.id,
            piece: 2,
            title: "Backend part",
            branch: "otaq/SHOP-1.2",
            worktree: &root.display().to_string(),
            port: None,
        },
    )
    .await
    .unwrap();
    world.write_hooks("SHOP-1.2");
    let helper = world.w.shell(&world.ticket, SessionKind::Helper).await;
    otaq_core::helpers::store::set_session(pool, &id, Some(&helper.session))
        .await
        .unwrap();

    let edit = write_of(&world.folder_in("SHOP-1.2", "backend").join("a.rs"));
    let answer = dispatch(&helper, "claude", "PreToolUse", &edit).await;
    assert_eq!(answer, (0, String::new(), String::new()));
    assert_eq!(world.log_in("SHOP-1.2"), ["backend edit"]);
    world.clear_log();
    let (code, _, err) = dispatch(&helper, "claude", "PreToolUse", &bash("npm publish")).await;
    assert_eq!(code, 2, "{err}");
    assert_eq!(
        world.log_in("SHOP-1.2"),
        ["backend guard", "frontend guard"]
    );
    world.clear_log();
    // A file in the ticket's own room is no repo of the helper's.
    let theirs = write_of(&world.folder("backend").join("a.rs"));
    dispatch(&helper, "claude", "PreToolUse", &theirs).await;
    assert_eq!(world.log(), Vec::<String>::new());
}
