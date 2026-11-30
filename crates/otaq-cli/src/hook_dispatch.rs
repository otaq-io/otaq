//! `otaq hook-dispatch --tool <tool> <event>`: runs each repo's own hooks in a session started above the repos (tuq
//! 139; tech spec several-repos, decision 4). Otaq's plugin registers it for the tool-use events of Claude Code,
//! Codex and Copilot, beside the observe-only `otaq hook`; OpenCode's plugin asks it for the repos only
//! (`--repos`) and runs the repos' plugins itself (`plugin/opencode/repo-hooks.js`).
//!
//! It reads the hook's payload, gets the session's repos ([`HookRepoMap`]: from its file for this session, else from
//! the service once, `hook.repos`), picks the repos the tool use touches and runs those repos' own hooks for the
//! event from their own file for this tool ([`otaq_core::repos::hooks::repo_hooks`]), each in its repo's folder with
//! `CLAUDE_PROJECT_DIR` set to it and the payload's `cwd` made the repo's, then relays their output and exit code:
//! - **a file edit** (any path in the payload, a patch's `*** Add/Update/Delete File:` lines): the hooks of the repo
//!   each file is in, no other repo's. A file in the home or in no repo runs nothing here;
//! - **a shell command**, or any tool use that names no file: every repo's hooks. The repo's own `matcher` still
//!   filters by the tool's name, as the tool does;
//! - only repos the tool trusts (the service says, from the user's checkout of each repo) and never the home, whose
//!   hooks the tool runs itself because the session starts there.
//!
//! **Relaying.** Exit 2 from any hook (a refusal) is the answer's exit code, with every hook's stderr, so the reason
//! reaches the agent; else the first other non-zero code. The stdout is the strongest decision any hook printed (a
//! deny or block, then an ask, then the first other output), so one tool reads one answer. A tool that never shows
//! the agent the stderr of an exit 2 gets the refusal in its own form instead ([`in_tools_form`]: Copilot's
//! `preToolUse` deny JSON with the reason, exit 0). A hook line run in PowerShell keeps its own exit code
//! ([`powershell_args`]), so a Windows refusal is still a 2.
//!
//! **It is on the path of every tool use, so it gets out of the way.** Outside a ticket session (`$OTAQ_TICKET`
//! unset: the user's own sessions, Noyan) it exits 0 at once without reading stdin; it never starts the service;
//! with no service, an older service, an unknown session or a one-repo room it exits 0 with no output; a payload it
//! can't read, a hook file that isn't there or a hook that can't start never blocks the agent (a note on stderr at
//! most). It reads the payload, its session's small answer file and only the hook files of the repos it routes to.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use otaq_core::agent_tools::Tool;
use otaq_core::client::request_once;
use otaq_core::data_dir::DataDir;
use otaq_core::protocol::{HookRepo, HookRepoMap, HookReposParams, Reply, Request};
use otaq_core::repos::hooks::{HookShell, RepoHook, matches, repo_hooks};
use serde_json::Value;

use crate::service::ticket_env;

/// The longest the service may take to answer, connection included.
const SERVICE_TIMEOUT: Duration = Duration::from_secs(2);
/// A repo hook's limit when its file gives none (Claude Code's default).
const DEFAULT_HOOK_TIMEOUT: Duration = Duration::from_secs(60);
/// More stdin than this isn't a hook payload; the rest is ignored.
const MAX_PAYLOAD: u64 = 4 * 1024 * 1024;
/// Answer files older than this are removed when a new one is written.
const ANSWER_FILE_AGE: Duration = Duration::from_secs(3 * 24 * 60 * 60);

/// The exit code a hook refuses with (Claude Code's and Codex's "blocking error").
const REFUSED: i32 = 2;

/// Runs the command; the process's exit code.
pub fn run(tool: &str, event: Option<&str>, repos: bool) -> i32 {
    let Ok(tool) = tool.parse::<Tool>() else {
        return 0;
    };
    // Not a ticket's session: nothing to dispatch, and stdin isn't even read.
    if ticket_env().is_none() {
        return 0;
    }
    let Ok(data) = DataDir::from_env() else {
        return 0;
    };
    if repos {
        // OpenCode's plugin: the map, once per session (it keeps it in memory).
        if let Some(map) = ask_service(&data, tool)
            && let Ok(text) = serde_json::to_string(&map)
        {
            println!("{text}");
        }
        return 0;
    }
    let Some(event) = event else {
        return 0;
    };
    let mut raw = Vec::new();
    let _ = std::io::stdin().take(MAX_PAYLOAD).read_to_end(&mut raw);
    let Ok(payload) = serde_json::from_slice::<Value>(&raw) else {
        return 0;
    };
    let Some(map) = session_map(&data, tool, &payload) else {
        return 0;
    };
    let answer = dispatch(tool, event, &payload, &map);
    let _ = std::io::stdout().write_all(&answer.stdout);
    let _ = std::io::stderr().write_all(&answer.stderr);
    answer.code
}

/// The session's repos: its answer file, else the service's answer (written to the file). `None` when there is
/// nothing to dispatch to (no service, an older one, a one-repo room).
fn session_map(data: &DataDir, tool: Tool, payload: &Value) -> Option<HookRepoMap> {
    let file = answer_file(data, tool, payload);
    if let Some(file) = &file
        && let Ok(bytes) = std::fs::read(file)
        && let Ok(map) = serde_json::from_slice::<HookRepoMap>(&bytes)
    {
        return dispatches(&map).then_some(map);
    }
    let map = ask_service(data, tool)?;
    if let Some(file) = &file {
        write_answer(file, &map);
    }
    dispatches(&map).then_some(map)
}

/// Whether any repo's hooks could run: a repo that isn't the home and is trusted.
fn dispatches(map: &HookRepoMap) -> bool {
    map.repos.iter().any(|r| !r.home && r.trusted)
}

/// `hook.repos` from the running service; `None` when it isn't running, doesn't answer in time or doesn't know the
/// request. Never starts it.
fn ask_service(data: &DataDir, tool: Tool) -> Option<HookRepoMap> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let request = Request::HookRepos(HookReposParams { tool });
    let reply = runtime.block_on(async {
        tokio::time::timeout(SERVICE_TIMEOUT, request_once(&data.socket_path(), request)).await
    });
    match reply {
        Ok(Ok(Reply::HookRepos(map))) => Some(map),
        _ => None,
    }
}

/// The session's answer file, by the tool's own session id in the payload (`session_id`, Copilot's `sessionId`) and
/// the ticket, piece and role: `None` without a session id (the service is then asked every time).
fn answer_file(data: &DataDir, tool: Tool, payload: &Value) -> Option<PathBuf> {
    let session = ["session_id", "sessionId"]
        .iter()
        .find_map(|k| payload.get(k).and_then(Value::as_str))
        .filter(|s| !s.trim().is_empty())?;
    let var = |name: String| std::env::var(name).unwrap_or_default();
    let key = format!(
        "{tool}-{}-{}-{}-{session}",
        var(otaq_core::naming::ticket_env_var()),
        var(otaq_core::helpers::piece_env_var()),
        var(otaq_core::naming::role_env_var()),
    );
    let name: String = key
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' => c,
            _ => '_',
        })
        .take(200)
        .collect();
    Some(data.hook_dispatch_dir().join(format!("{name}.json")))
}

fn write_answer(file: &Path, map: &HookRepoMap) {
    let Some(dir) = file.parent() else {
        return;
    };
    if DataDir::ensure_dir(dir).is_err() {
        return;
    }
    prune(dir);
    let Ok(text) = serde_json::to_vec(map) else {
        return;
    };
    // Through a temporary file, so a hook running at the same time never reads half of it.
    let tmp = file.with_extension(format!("tmp.{}", std::process::id()));
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Removes the answer files of sessions long over.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.filter_map(Result::ok) {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| now.duration_since(at).unwrap_or_default() > ANSWER_FILE_AGE);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// What the dispatcher prints and exits with.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs the hooks of `event` of the repos the payload's tool use touches and relays them.
fn dispatch(tool: Tool, event: &str, payload: &Value, map: &HookRepoMap) -> Answer {
    let base = payload
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let tool_name = tool_name(payload);
    let mut ran = Vec::new();
    for repo in targets(map, &touched(payload), &base) {
        let folder = Path::new(&repo.folder);
        let hooks: Vec<RepoHook> = repo_hooks(tool, folder, event)
            .into_iter()
            .filter(|h| matches(h.matcher.as_deref(), &tool_name))
            .collect();
        if hooks.is_empty() {
            continue;
        }
        let stdin = payload_for(payload, folder);
        for hook in &hooks {
            ran.push(run_hook(hook, repo, &stdin));
        }
    }
    in_tools_form(tool, event, relay(&ran))
}

/// The relayed answer as `tool` reads a refusal: a tool that never shows the agent the stderr of an exit 2 (Copilot's
/// `preToolUse`) gets its own refusal JSON with the hooks' stderr as the reason, and exit 0
/// ([`Tool::repo_hook_refusal`]); the stderr is still written, for the tool's log. Any other answer is as relayed.
pub fn in_tools_form(tool: Tool, event: &str, answer: Answer) -> Answer {
    if answer.code != REFUSED {
        return answer;
    }
    let reason = String::from_utf8_lossy(&answer.stderr);
    match tool.repo_hook_refusal(event, &reason, &answer.stdout) {
        Some(stdout) => Answer {
            code: 0,
            stdout,
            stderr: answer.stderr,
        },
        None => answer,
    }
}

/// What a tool use touches: the files it names, or no file (a shell command, a search, a web fetch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Touch {
    Files(Vec<PathBuf>),
    NoFile,
}

/// The tool's name in the payload: `tool_name` (Claude Code, Codex, Copilot in Claude Code's shape) or `toolName`.
fn tool_name(payload: &Value) -> String {
    ["tool_name", "toolName"]
        .iter()
        .find_map(|k| payload.get(k).and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

/// The files a tool use names: a path field of its input (`file_path`, `path`, `notebook_path`, `filePath`), or the
/// files of a patch (Codex's and Copilot's `apply_patch`, whose patch is the input's `command`, `patch` or the
/// input itself).
pub fn touched(payload: &Value) -> Touch {
    let input = ["tool_input", "toolInput", "toolArgs", "input"]
        .iter()
        .find_map(|k| payload.get(k))
        .cloned()
        .unwrap_or(Value::Null);
    // Copilot passes `toolArgs` as JSON text, or as the patch itself.
    let input = match input {
        Value::String(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(Value::is_object)
            .unwrap_or(Value::String(text)),
        other => other,
    };
    let mut files = Vec::new();
    let mut texts: Vec<&str> = Vec::new();
    match &input {
        Value::String(text) => texts.push(text),
        Value::Object(fields) => {
            for key in ["file_path", "filePath", "path", "notebook_path"] {
                if let Some(path) = fields
                    .get(key)
                    .and_then(Value::as_str)
                    .filter(|p| !p.trim().is_empty())
                {
                    files.push(PathBuf::from(path));
                }
            }
            for key in ["command", "patch", "input", "patchText"] {
                if let Some(text) = fields.get(key).and_then(Value::as_str) {
                    texts.push(text);
                }
            }
        }
        _ => {}
    }
    for text in texts {
        files.extend(patch_files(text));
    }
    if files.is_empty() {
        Touch::NoFile
    } else {
        Touch::Files(files)
    }
}

/// The files of an `apply_patch` patch (`*** Begin Patch`): its `Add`, `Update` and `Delete File` lines and their
/// `Move to` targets. Nothing for any other text, a shell command too.
fn patch_files(text: &str) -> Vec<PathBuf> {
    if !text.contains("*** Begin Patch") {
        return Vec::new();
    }
    text.lines()
        .filter_map(|line| {
            let line = line.trim_end_matches('\r');
            [
                "*** Add File: ",
                "*** Update File: ",
                "*** Delete File: ",
                "*** Move to: ",
            ]
            .iter()
            .find_map(|p| line.strip_prefix(p))
        })
        .map(|p| PathBuf::from(p.trim()))
        .filter(|p| !p.as_os_str().is_empty())
        .collect()
}

/// The repos whose hooks run, in the map's order: each touched file's repo (the deepest folder holding it), or every
/// repo for a tool use that names no file; never the home, never an untrusted repo.
pub fn targets<'m>(map: &'m HookRepoMap, touch: &Touch, base: &Path) -> Vec<&'m HookRepo> {
    let picked: Vec<&HookRepo> = match touch {
        Touch::NoFile => map.repos.iter().collect(),
        Touch::Files(files) => {
            let mut found: Vec<&HookRepo> = Vec::new();
            for file in files {
                if let Some(repo) = repo_of(map, &base.join(file))
                    && !found.iter().any(|r| std::ptr::eq(*r, repo))
                {
                    found.push(repo);
                }
            }
            map.repos
                .iter()
                .filter(|r| found.iter().any(|f| std::ptr::eq(*f, *r)))
                .collect()
        }
    };
    picked
        .into_iter()
        .filter(|r| !r.home && r.trusted)
        .collect()
}

/// The repo holding `file`: the deepest repo folder it is in (a home holds the others), compared as written, then
/// with links resolved (`/tmp` and `/private/tmp` on macOS).
fn repo_of<'m>(map: &'m HookRepoMap, file: &Path) -> Option<&'m HookRepo> {
    let deepest = |file: &Path, folder_of: &dyn Fn(&HookRepo) -> Option<PathBuf>| {
        map.repos
            .iter()
            .filter_map(|r| Some((r, folder_of(r)?)))
            .filter(|(_, folder)| comparable(file).starts_with(comparable(folder)))
            .max_by_key(|(_, folder)| folder.components().count())
            .map(|(r, _)| r)
    };
    let file = lexical(file);
    deepest(&file, &|r| Some(lexical(Path::new(&r.folder)))).or_else(|| {
        let file = resolved(&file)?;
        deepest(&file, &|r| std::fs::canonicalize(&r.folder).ok())
    })
}

/// `path` without `.` and `..` (as far as they go), no file system read.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// `path` with its deepest existing folder's links resolved (the file itself may not exist yet).
fn resolved(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut at = path.to_path_buf();
    loop {
        if let Ok(real) = std::fs::canonicalize(&at) {
            return Some(rest.iter().rev().fold(real, |p, part| p.join(part)));
        }
        rest.push(at.file_name()?.to_owned());
        at = at.parent()?.to_path_buf();
    }
}

/// Windows paths compare whatever their case and separators.
fn comparable(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().replace('/', "\\").to_lowercase())
    } else {
        path.to_path_buf()
    }
}

/// The payload a repo's hook reads: the tool's own, its `cwd` made the repo's folder, as if the session had started
/// there.
fn payload_for(payload: &Value, folder: &Path) -> Vec<u8> {
    let mut payload = payload.clone();
    if let Some(cwd) = payload.get_mut("cwd").filter(|c| c.is_string()) {
        *cwd = Value::String(folder.to_string_lossy().into_owned());
    }
    serde_json::to_vec(&payload).unwrap_or_default()
}

/// One repo hook's result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ran {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs one hook in its repo's folder with the payload on stdin, up to its limit. One that can't start or runs out of
/// time is a note on stderr and exit 0: Otaq's own trouble never blocks the agent.
fn run_hook(hook: &RepoHook, repo: &HookRepo, stdin: &[u8]) -> Ran {
    let folder = PathBuf::from(&repo.folder);
    let cwd = hook
        .cwd
        .as_deref()
        .map_or(folder.clone(), |c| folder.join(c));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let (program, args, env) = match hook.shell {
        HookShell::Posix => {
            let c = otaq_core::shell::status_line(&hook.command, &path);
            (c.program, c.args, c.env)
        }
        HookShell::PowerShell => {
            let program = otaq_core::tools::find_on_path("pwsh", &path)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "powershell.exe".to_owned());
            (program, powershell_args(&hook.command), Vec::new())
        }
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(&cwd)
        .env("CLAUDE_PROJECT_DIR", &folder)
        .envs(env)
        .envs(hook.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group, so a hook that runs out of time is stopped with everything it started.
        command.process_group(0);
    }
    let note = |what: String| Ran {
        code: 0,
        stdout: Vec::new(),
        stderr: format!("{}: {what}\n", repo.name).into_bytes(),
    };
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            return note(format!(
                "its hook `{}` ({}) couldn't start: {e}",
                hook.command,
                hook.source.display()
            ));
        }
    };
    if let Some(mut input) = child.stdin.take() {
        let stdin = stdin.to_vec();
        std::thread::spawn(move || {
            let _ = input.write_all(&stdin);
        });
    }
    let collect = |pipe: Option<Box<dyn Read + Send>>| {
        let out = Arc::new(Mutex::new(Vec::new()));
        if let Some(mut pipe) = pipe {
            let out = out.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    out.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .extend_from_slice(&buf[..n]);
                }
            })
        } else {
            std::thread::spawn(|| {})
        };
        out
    };
    let stdout = collect(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = collect(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let limit = hook.timeout.unwrap_or(DEFAULT_HOOK_TIMEOUT);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(5)),
            _ => break None,
        }
    };
    let Some(status) = status else {
        stop(&mut child);
        return note(format!(
            "its hook `{}` ran out of time ({}s)",
            hook.command,
            limit.as_secs()
        ));
    };
    // The pipes close when the hook and what it started are done; something left running in the background keeps
    // them open, so they are read for a moment at most.
    let until = Instant::now() + Duration::from_millis(200);
    while Instant::now() < until
        && (Arc::strong_count(&stdout) > 1 || Arc::strong_count(&stderr) > 1)
    {
        std::thread::sleep(Duration::from_millis(2));
    }
    let take = |out: &Arc<Mutex<Vec<u8>>>| out.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ran {
        code: status.code().unwrap_or(1),
        stdout: take(&stdout),
        stderr: take(&stderr),
    }
}

/// The arguments of `pwsh` (or Windows PowerShell) for a repo hook's PowerShell line (Copilot's `powershell`, Codex's
/// `commandWindows`). `-Command` exits 1 when its last command failed, whatever that command's own code, so a native
/// hook's refusal (`node guard.js`, exit 2) would arrive as 1. The line runs as written and then, if its last command
/// failed, exits with that command's own code (1 when it wasn't a program: a cmdlet's error), as Otaq's own hook lines
/// do with `exit $LASTEXITCODE`. On a line of its own, so a comment at the end of the hook's line can't swallow it;
/// a line that exits itself exits before it.
pub fn powershell_args(command: &str) -> Vec<String> {
    let line = format!(
        "{command}\nif (-not $?) {{ if ($LASTEXITCODE) {{ exit $LASTEXITCODE }} else {{ exit 1 }} }}"
    );
    ["-NoProfile", "-NonInteractive", "-Command", &line]
        .map(str::to_owned)
        .to_vec()
}

fn stop(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let pid = rustix::process::Pid::from_child(child);
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// One answer from every hook that ran (module comment, "Relaying").
pub fn relay(ran: &[Ran]) -> Answer {
    let code = if ran.iter().any(|r| r.code == REFUSED) {
        REFUSED
    } else {
        ran.iter().map(|r| r.code).find(|c| *c != 0).unwrap_or(0)
    };
    let mut stderr = Vec::new();
    for r in ran.iter().filter(|r| !r.stderr.is_empty()) {
        stderr.extend_from_slice(&r.stderr);
        if !r.stderr.ends_with(b"\n") {
            stderr.push(b'\n');
        }
    }
    // The first of the strongest answers.
    let printed: Vec<(u8, &Vec<u8>)> = ran
        .iter()
        .filter(|r| !r.stdout.iter().all(u8::is_ascii_whitespace))
        .map(|r| (decision_rank(&r.stdout), &r.stdout))
        .collect();
    let strongest = printed.iter().map(|(rank, _)| *rank).max();
    let stdout = printed
        .iter()
        .find(|(rank, _)| Some(*rank) == strongest)
        .map(|(_, out)| (*out).clone())
        .unwrap_or_default();
    Answer {
        code,
        stdout,
        stderr,
    }
}

/// How strong a hook's printed answer is: 3 refuses (`decision: block`, a `deny` permission decision, `continue:
/// false`), 2 asks, 1 anything else.
fn decision_rank(stdout: &[u8]) -> u8 {
    let Ok(v) = serde_json::from_slice::<Value>(stdout) else {
        return 1;
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_ascii_lowercase);
    let permission = text(
        v.get("hookSpecificOutput")
            .and_then(|h| h.get("permissionDecision")),
    )
    .or_else(|| text(v.get("permissionDecision")));
    let decision = text(v.get("decision"));
    if decision.as_deref() == Some("block")
        || decision.as_deref() == Some("deny")
        || permission.as_deref() == Some("deny")
        || v.get("continue").and_then(Value::as_bool) == Some(false)
    {
        3
    } else if permission.as_deref() == Some("ask") {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map() -> HookRepoMap {
        let repo = |name: &str, folder: &str, home: bool, trusted: bool| HookRepo {
            name: name.into(),
            folder: folder.into(),
            home,
            trusted,
        };
        HookRepoMap {
            repos: vec![
                repo("home", "/r/SHOP-1", true, false),
                repo("backend", "/r/SHOP-1/backend", false, true),
                repo("frontend", "/r/SHOP-1/frontend", false, true),
                repo("legacy", "/r/SHOP-1/legacy", false, false),
            ],
        }
    }

    fn names(repos: &[&HookRepo]) -> Vec<String> {
        repos.iter().map(|r| r.name.clone()).collect()
    }

    #[test]
    fn a_file_edit_routes_to_its_repo_only() {
        let map = map();
        let base = Path::new("/r/SHOP-1");
        let edit = json!({"tool_name": "Write", "tool_input": {"file_path": "/r/SHOP-1/backend/src/a.rs"}});
        assert_eq!(names(&targets(&map, &touched(&edit), base)), ["backend"]);
        // Relative, through `..`, in the home, outside every repo, in an untrusted repo.
        let relative = json!({"tool_input": {"path": "frontend/../backend/b.txt"}});
        assert_eq!(
            names(&targets(&map, &touched(&relative), base)),
            ["backend"]
        );
        for file in ["/r/SHOP-1/README.md", "/elsewhere/x", "/r/SHOP-1/legacy/x"] {
            let edit = json!({"tool_input": {"file_path": file}});
            assert!(targets(&map, &touched(&edit), base).is_empty(), "{file}");
        }
    }

    #[test]
    fn a_patch_routes_to_every_repo_it_touches() {
        let map = map();
        let patch = "*** Begin Patch\n*** Add File: backend/a.txt\n+a\n*** Update File: frontend/b.txt\n@@\n-x\n+y\n*** End Patch\n";
        let codex = json!({"tool_name": "apply_patch", "cwd": "/r/SHOP-1", "tool_input": {"command": patch}});
        assert_eq!(
            names(&targets(&map, &touched(&codex), Path::new("/r/SHOP-1"))),
            ["backend", "frontend"]
        );
        // Copilot: the patch as `toolArgs` itself, or JSON text naming a path.
        let copilot = json!({"toolName": "apply_patch", "toolArgs": "*** Begin Patch\n*** Update File: frontend/b.txt\n*** End Patch"});
        assert_eq!(
            names(&targets(&map, &touched(&copilot), Path::new("/r/SHOP-1"))),
            ["frontend"]
        );
        let view =
            json!({"toolName": "view", "toolArgs": "{\"path\":\"/r/SHOP-1/backend/a.txt\"}"});
        assert_eq!(
            names(&targets(&map, &touched(&view), Path::new("/r/SHOP-1"))),
            ["backend"]
        );
    }

    #[test]
    fn a_shell_command_routes_to_every_trusted_repo() {
        let map = map();
        for payload in [
            json!({"tool_name": "Bash", "tool_input": {"command": "cat backend/a.txt"}}),
            json!({"toolName": "bash", "toolArgs": {"command": "npm publish"}}),
            json!({"tool_name": "WebFetch", "tool_input": {"url": "https://x"}}),
        ] {
            assert_eq!(touched(&payload), Touch::NoFile);
            assert_eq!(
                names(&targets(&map, &Touch::NoFile, Path::new("/r/SHOP-1"))),
                ["backend", "frontend"]
            );
        }
    }

    #[test]
    fn a_refusal_wins_and_every_reason_is_kept() {
        let ran = |code, out: &str, err: &str| Ran {
            code,
            stdout: out.as_bytes().to_vec(),
            stderr: err.as_bytes().to_vec(),
        };
        assert_eq!(relay(&[]), Answer::default());
        let answer = relay(&[
            ran(0, "ok\n", ""),
            ran(2, "", "never npm publish"),
            ran(1, "", "lint warning\n"),
        ]);
        assert_eq!(answer.code, 2);
        assert_eq!(answer.stderr, b"never npm publish\nlint warning\n");
        assert_eq!(answer.stdout, b"ok\n");
        assert_eq!(relay(&[ran(0, "", ""), ran(1, "", "x")]).code, 1);

        let allow = r#"{"hookSpecificOutput":{"permissionDecision":"allow"}}"#;
        let deny = r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"no"}}"#;
        let ask = r#"{"permissionDecision":"ask"}"#;
        let answer = relay(&[
            ran(0, allow, ""),
            ran(0, ask, ""),
            ran(0, deny, ""),
            ran(0, "plain", ""),
        ]);
        assert_eq!(answer.stdout, deny.as_bytes());
        assert_eq!(answer.code, 0);
        let answer = relay(&[ran(0, allow, ""), ran(0, ask, "")]);
        assert_eq!(answer.stdout, ask.as_bytes());
        let answer = relay(&[ran(0, "first", ""), ran(0, "second", "")]);
        assert_eq!(answer.stdout, b"first");
    }

    #[test]
    fn a_copilot_refusal_is_its_deny_json_with_the_reason_and_exit_0() {
        let ran = |code, out: &str, err: &str| Ran {
            code,
            stdout: out.as_bytes().to_vec(),
            stderr: err.as_bytes().to_vec(),
        };
        let refused = || {
            relay(&[
                ran(0, "", ""),
                ran(2, "", "never npm publish (backend)"),
                ran(2, "", "frontend: no publishing\n"),
            ])
        };
        let answer = in_tools_form(Tool::Copilot, "preToolUse", refused());
        assert_eq!(answer.code, 0);
        let out: Value = serde_json::from_slice(&answer.stdout).unwrap();
        assert_eq!(
            out,
            json!({"permissionDecision": "deny",
                "permissionDecisionReason": "never npm publish (backend)\nfrontend: no publishing"})
        );
        // A pass prints nothing; Copilot's own deny from a hook is passed on unchanged.
        let pass = in_tools_form(Tool::Copilot, "preToolUse", relay(&[ran(0, "", "")]));
        assert_eq!(pass, Answer::default());
        let own = r#"{"permissionDecision":"deny","permissionDecisionReason":"mine"}"#;
        let answer = in_tools_form(Tool::Copilot, "preToolUse", relay(&[ran(2, own, "x")]));
        assert_eq!((answer.code, answer.stdout.as_slice()), (0, own.as_bytes()));
        let answer = in_tools_form(Tool::Copilot, "preToolUse", relay(&[ran(0, own, "")]));
        assert_eq!((answer.code, answer.stdout.as_slice()), (0, own.as_bytes()));
        // Claude Code and Codex show the reason on exit 2: relayed as it is, and so is Copilot's postToolUse.
        for (tool, event) in [
            (Tool::Claude, "PreToolUse"),
            (Tool::Codex, "PreToolUse"),
            (Tool::Copilot, "postToolUse"),
        ] {
            assert_eq!(in_tools_form(tool, event, refused()), refused(), "{tool}");
        }
    }

    #[test]
    fn a_powershell_hook_line_keeps_its_own_exit_code() {
        let args = powershell_args("node .hooks/log.js backend copilot # logs");
        assert_eq!(args[..3], ["-NoProfile", "-NonInteractive", "-Command"]);
        assert_eq!(
            args[3],
            "node .hooks/log.js backend copilot # logs\n\
             if (-not $?) { if ($LASTEXITCODE) { exit $LASTEXITCODE } else { exit 1 } }"
        );
        assert_eq!(args.len(), 4);
    }

    #[test]
    fn the_payload_cwd_becomes_the_repos() {
        let payload = json!({"cwd": "/r/SHOP-1", "tool_name": "Bash"});
        let out: Value =
            serde_json::from_slice(&payload_for(&payload, Path::new("/r/SHOP-1/backend"))).unwrap();
        assert_eq!(out["cwd"], "/r/SHOP-1/backend");
        let none = json!({"toolName": "bash"});
        let out: Value = serde_json::from_slice(&payload_for(&none, Path::new("/x"))).unwrap();
        assert_eq!(out, none);
    }
}
