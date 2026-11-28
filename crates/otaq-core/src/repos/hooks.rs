//! Each repo's own hooks in a session started above the repos (tuq 139; tech spec several-repos, decision 4).
//!
//! Started at a several-repo room's root, no tool runs a repo's hooks (`ideas/home-folders/nested-config-probe.md`).
//! Otaq's plugin adds one dispatcher hook per tool, `otaq hook-dispatch`, which asks the service for the session's
//! repos ([`session_map`], the `hook.repos` request) and runs the right repo's own hooks, read here in place from that
//! repo's own file for that tool by its adapter ([`repo_hooks`]); nothing is copied (135):
//! - **Claude Code:** `.claude/settings.json`, then `.claude/settings.local.json` (`hooks.<Event>[] { matcher, hooks[]
//!   { type: command, command, timeout } }`); a file with `disableAllHooks: true` switches the repo's hooks off.
//! - **Codex:** `.codex/hooks.json` (the same shape), then `[hooks]` in `.codex/config.toml`.
//! - **Copilot CLI:** every `.github/hooks/*.json` (`{version: 1, hooks: {preToolUse: [{type: command, bash,
//!   powershell, cwd, env, timeoutSec}]}}`); an entry in Claude Code's shape (with `matcher` and `hooks`) is read too,
//!   and the event's name is matched whatever the case of its first letter (`preToolUse`, `PreToolUse`).
//! - **OpenCode:** a repo's hooks are its plugins (`.opencode/plugins/`), which Otaq's own OpenCode plugin imports;
//!   nothing is read here.
//!
//! A repo's hooks run only when the tool trusts that repo's checkout (a worktree is trusted through its repo), and the
//! home's hooks are never dispatched: the session starts in the home, so the tool runs them itself.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::agent_tools::Tool;
use crate::board::Board;
use crate::caller::Caller;
use crate::protocol::{HookRepo, HookRepoMap};

/// The session's repos for `hook.repos`: a several-repo room's repos (the ticket's for its agent and checker, the
/// helper's own room for a helper), each with its folder there, whether it is the home and whether `tool` trusts its
/// checkout. Empty for a one-repo room, a Project agent's session, the user, and anything that can't be read: the
/// dispatcher then does nothing.
pub async fn session_map(board: &Board, who: &Caller, tool: Tool) -> HookRepoMap {
    let (ticket, ticket_id, helper_session) = match who {
        Caller::Agent {
            ticket, ticket_id, ..
        }
        | Caller::Validator {
            ticket, ticket_id, ..
        } => (ticket, ticket_id, None),
        Caller::Helper {
            ticket,
            ticket_id,
            session,
        } => (ticket, ticket_id, Some(session)),
        // A Project agent and the user are in no room.
        Caller::ProjectAgent { .. } | Caller::User => return HookRepoMap::default(),
    };
    let Ok(project) = board.project(ticket.project.as_str()).await else {
        return HookRepoMap::default();
    };
    let room = match super::room::ticket_room(
        board.store().pool(),
        board.data(),
        &project,
        ticket_id,
        &ticket.to_string(),
    )
    .await
    {
        Ok(room) => room,
        Err(e) => {
            tracing::warn!(%ticket, error = %e, "can't read the ticket's room for its hooks");
            return HookRepoMap::default();
        }
    };
    if room.repos.len() < 2 {
        return HookRepoMap::default();
    }
    let room = match helper_session {
        None => room,
        Some(session) => match helper_room(board, &project, &room, session).await {
            Some(room) => room,
            None => return HookRepoMap::default(),
        },
    };
    let mut repos = Vec::with_capacity(room.repos.len());
    for repo in &room.repos {
        let trusted =
            !repo.repo.home && board.trust().trusts(tool, Path::new(&repo.repo.path)).await;
        repos.push(HookRepo {
            name: repo.repo.name.clone(),
            folder: repo.worktree.to_string_lossy().into_owned(),
            home: repo.repo.home,
            trusted,
        });
    }
    HookRepoMap { repos }
}

/// A helper's own room (piece 5, [`super::room::helper_room`]) from its session: shaped like its ticket's, at the root
/// its row recorded (`rooms/<PROJECT>/<KEY>.<n>`), each repo at the same folder inside it as in the ticket's.
async fn helper_room(
    board: &Board,
    project: &crate::store::projects::Project,
    ticket_room: &super::room::Room,
    session: &str,
) -> Option<super::room::Room> {
    let helper = crate::helpers::store::of_session(board.store().pool(), session)
        .await
        .ok()??;
    let name = crate::helpers::folder_name(&helper.ticket, helper.piece);
    let mut room = super::room::helper_room(board.data(), project, ticket_room, &name).ok()?;
    let recorded = PathBuf::from(&helper.worktree);
    if !helper.worktree.is_empty() && recorded != room.root {
        for repo in &mut room.repos {
            let rel = repo.worktree.strip_prefix(&room.root).ok()?.to_path_buf();
            repo.worktree = if rel.as_os_str().is_empty() {
                recorded.clone()
            } else {
                recorded.join(rel)
            };
        }
        room.root = recorded;
    }
    Some(room)
}

/// How a repo hook's command line runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookShell {
    /// As the tool runs a `command`: `sh -c` on macOS and Linux, Git Bash (else `cmd`) on Windows.
    Posix,
    /// Copilot's `powershell` line or Codex's `commandWindows`, on Windows: `pwsh` (else Windows PowerShell), as the
    /// tool runs it.
    PowerShell,
}

/// One of a repo's own hooks for one event, as its file has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoHook {
    pub command: String,
    pub shell: HookShell,
    /// The tool names it is for (Claude Code's and Codex's `matcher`, a regex); `None` is every tool.
    pub matcher: Option<String>,
    /// Its own limit (`timeout`, Copilot's `timeoutSec`), else the dispatcher's default.
    pub timeout: Option<Duration>,
    /// Copilot's `cwd`, relative to the repo.
    pub cwd: Option<String>,
    /// Copilot's `env`.
    pub env: Vec<(String, String)>,
    /// The file it came from, for messages.
    pub source: PathBuf,
}

/// `repo`'s own hooks for `tool`'s `event`, read in place from that tool's files by its adapter
/// ([`Tool::repo_hooks`], module comment), in file order. Missing or unreadable files give none. OpenCode's are its
/// plugins, which its own plugin imports: none here.
pub fn repo_hooks(tool: Tool, repo: &Path, event: &str) -> Vec<RepoHook> {
    tool.repo_hooks(repo, event)
}

/// The command hooks of `event` in a `hooks` object, read by an adapter from its repo file: Claude Code's shape
/// (`[{matcher, hooks: [...]}]`) or, with `copilot`, Copilot's too (`[{type: command, bash, powershell, …}]`).
pub(crate) fn entries(
    hooks: Option<&Value>,
    event: &str,
    copilot: bool,
    file: &Path,
) -> Vec<RepoHook> {
    entries_in(hooks, event, copilot, None, file)
}

/// [`entries`] in Claude Code's shape for a tool whose hooks have a line of their own for Windows, run in PowerShell
/// there (Codex's `commandWindows`): on Windows that line, when a hook has one, else its `command`.
pub(crate) fn entries_with_windows_line(
    hooks: Option<&Value>,
    event: &str,
    windows_key: &str,
    file: &Path,
) -> Vec<RepoHook> {
    entries_in(hooks, event, false, Some(windows_key), file)
}

fn entries_in(
    hooks: Option<&Value>,
    event: &str,
    copilot: bool,
    windows_key: Option<&str>,
    file: &Path,
) -> Vec<RepoHook> {
    let Some(hooks) = hooks.and_then(Value::as_object) else {
        return Vec::new();
    };
    let list = hooks.get(event).or_else(|| {
        copilot
            .then(|| {
                hooks
                    .iter()
                    .find(|(k, _)| same_event(k, event))
                    .map(|(_, v)| v)
            })
            .flatten()
    });
    let mut out = Vec::new();
    for entry in list.and_then(Value::as_array).into_iter().flatten() {
        match entry.get("hooks").and_then(Value::as_array) {
            Some(inner) => {
                let matcher = entry
                    .get("matcher")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                out.extend(
                    inner.iter().filter_map(|h| {
                        command_hook(h, matcher.clone(), copilot, windows_key, file)
                    }),
                );
            }
            None => out.extend(command_hook(entry, None, copilot, windows_key, file)),
        }
    }
    out
}

/// `preToolUse` and `PreToolUse` are the same event in Copilot's files.
fn same_event(a: &str, b: &str) -> bool {
    let lower = |s: &str| {
        let mut c = s.chars();
        c.next()
            .map(|f| f.to_lowercase().chain(c).collect::<String>())
            .unwrap_or_default()
    };
    lower(a) == lower(b)
}

fn command_hook(
    hook: &Value,
    matcher: Option<String>,
    copilot: bool,
    windows_key: Option<&str>,
    file: &Path,
) -> Option<RepoHook> {
    if hook
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("command")
        != "command"
    {
        return None;
    }
    let text = |key: &str| {
        hook.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    };
    let (command, shell) = if copilot && cfg!(windows) {
        text("powershell")
            .map(|c| (c, HookShell::PowerShell))
            .or_else(|| text("command").map(|c| (c, HookShell::Posix)))?
    } else if copilot {
        (text("bash").or_else(|| text("command"))?, HookShell::Posix)
    } else if let Some(line) = windows_key.filter(|_| cfg!(windows)).and_then(text) {
        (line, HookShell::PowerShell)
    } else {
        (text("command")?, HookShell::Posix)
    };
    let seconds = hook
        .get("timeout")
        .or_else(|| hook.get("timeoutSec"))
        .and_then(Value::as_f64)
        .filter(|s| *s > 0.0);
    let env = hook
        .get("env")
        .and_then(Value::as_object)
        .map(|env| {
            env.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Some(RepoHook {
        command,
        shell,
        matcher: matcher.filter(|m| !m.is_empty() && m != "*"),
        timeout: seconds.map(Duration::from_secs_f64),
        cwd: copilot.then(|| text("cwd")).flatten(),
        env,
        source: file.to_path_buf(),
    })
}

/// Whether a hook's `matcher` takes `tool_name`: the whole name matches the regex (Claude Code's and Codex's rule); a
/// matcher that isn't a valid regex must equal the name. No matcher, `""` or `*` is every tool.
pub fn matches(matcher: Option<&str>, tool_name: &str) -> bool {
    match matcher.filter(|m| !m.is_empty() && *m != "*") {
        None => true,
        Some(m) => match regex::Regex::new(&format!("^(?:{m})$")) {
            Ok(re) => re.is_match(tool_name),
            Err(_) => m == tool_name,
        },
    }
}

/// A JSON file, `None` when missing or unreadable.
pub(crate) fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

pub(crate) fn toml_item_to_json(item: &toml_edit::Item) -> Value {
    match item {
        toml_edit::Item::None => Value::Null,
        toml_edit::Item::Value(v) => toml_value_to_json(v),
        toml_edit::Item::Table(t) => Value::Object(
            t.iter()
                .map(|(k, v)| (k.to_owned(), toml_item_to_json(v)))
                .collect::<Map<_, _>>(),
        ),
        toml_edit::Item::ArrayOfTables(a) => Value::Array(
            a.iter()
                .map(|t| {
                    Value::Object(
                        t.iter()
                            .map(|(k, v)| (k.to_owned(), toml_item_to_json(v)))
                            .collect(),
                    )
                })
                .collect(),
        ),
    }
}

fn toml_value_to_json(value: &toml_edit::Value) -> Value {
    use toml_edit::Value as T;
    match value {
        T::String(s) => Value::String(s.value().clone()),
        T::Integer(i) => Value::from(*i.value()),
        T::Float(f) => Value::from(*f.value()),
        T::Boolean(b) => Value::Bool(*b.value()),
        T::Datetime(d) => Value::String(d.value().to_string()),
        T::Array(a) => Value::Array(a.iter().map(toml_value_to_json).collect()),
        T::InlineTable(t) => Value::Object(
            t.iter()
                .map(|(k, v)| (k.to_owned(), toml_value_to_json(v)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn claude_code_hooks_come_from_both_settings_files_with_their_matchers() {
        let repo = tempfile::tempdir().unwrap();
        write(
            &repo.path().join(".claude/settings.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Write|Edit","hooks":[{"type":"command","command":"fmt","timeout":5}]}],
                "Stop":[{"hooks":[{"type":"command","command":"stop"}]}]}}"#,
        );
        write(
            &repo.path().join(".claude/settings.local.json"),
            r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"guard"},{"type":"prompt","prompt":"x"}]}]}}"#,
        );
        let hooks = repo_hooks(Tool::Claude, repo.path(), "PreToolUse");
        let shown: Vec<_> = hooks
            .iter()
            .map(|h| (h.command.as_str(), h.matcher.as_deref(), h.timeout))
            .collect();
        assert_eq!(
            shown,
            [
                ("fmt", Some("Write|Edit"), Some(Duration::from_secs(5))),
                ("guard", None, None)
            ]
        );
        assert!(repo_hooks(Tool::Claude, repo.path(), "PostToolUse").is_empty());

        write(
            &repo.path().join(".claude/settings.local.json"),
            r#"{"disableAllHooks":true}"#,
        );
        assert!(repo_hooks(Tool::Claude, repo.path(), "PreToolUse").is_empty());
    }

    #[test]
    fn codex_hooks_come_from_hooks_json_and_config_toml() {
        let repo = tempfile::tempdir().unwrap();
        write(
            &repo.path().join(".codex/hooks.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"a"}]}]}}"#,
        );
        write(
            &repo.path().join(".codex/config.toml"),
            "model = \"x\"\n[[hooks.PreToolUse]]\n[[hooks.PreToolUse.hooks]]\ntype = \"command\"\ncommand = \"b\"\ntimeout = 30\n",
        );
        let hooks = repo_hooks(Tool::Codex, repo.path(), "PreToolUse");
        let shown: Vec<_> = hooks
            .iter()
            .map(|h| (h.command.as_str(), h.matcher.as_deref()))
            .collect();
        assert_eq!(shown, [("a", Some("Bash")), ("b", None)]);
        assert_eq!(hooks[1].timeout, Some(Duration::from_secs(30)));
    }

    #[test]
    fn copilot_hooks_come_from_every_file_in_github_hooks() {
        let repo = tempfile::tempdir().unwrap();
        write(
            &repo.path().join(".github/hooks/guard.json"),
            r#"{"version":1,"hooks":{"preToolUse":[{"type":"command","bash":"./guard.sh","powershell":"./guard.ps1","cwd":"scripts","timeoutSec":7,"env":{"A":"1"}}]}}"#,
        );
        write(
            &repo.path().join(".github/hooks/other.json"),
            r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"x"}]}]}}"#,
        );
        write(&repo.path().join(".github/hooks/notes.txt"), "{}");
        let hooks = repo_hooks(Tool::Copilot, repo.path(), "preToolUse");
        assert_eq!(hooks.len(), 2);
        let guard = &hooks[0];
        if cfg!(windows) {
            assert_eq!(
                (guard.command.as_str(), guard.shell),
                ("./guard.ps1", HookShell::PowerShell)
            );
        } else {
            assert_eq!(
                (guard.command.as_str(), guard.shell),
                ("./guard.sh", HookShell::Posix)
            );
        }
        assert_eq!(guard.cwd.as_deref(), Some("scripts"));
        assert_eq!(guard.env, [("A".to_owned(), "1".to_owned())]);
        assert_eq!(guard.timeout, Some(Duration::from_secs(7)));
        assert_eq!(hooks[1].command, "x");
        assert!(repo_hooks(Tool::OpenCode, repo.path(), "preToolUse").is_empty());
    }

    /// Codex runs a hook's `commandWindows` in PowerShell on Windows; Claude Code has no such line.
    #[test]
    fn a_codex_hooks_windows_line_runs_in_powershell_on_windows() {
        let repo = tempfile::tempdir().unwrap();
        let hooks = r#"{"hooks":{"PreToolUse":[{"hooks":[
            {"type":"command","command":"sh guard.sh","commandWindows":"node guard.js"},
            {"type":"command","command":"sh only.sh"}]}]}}"#;
        write(&repo.path().join(".codex/hooks.json"), hooks);
        write(&repo.path().join(".claude/settings.json"), hooks);
        let shown = |tool| {
            repo_hooks(tool, repo.path(), "PreToolUse")
                .into_iter()
                .map(|h| (h.command, h.shell))
                .collect::<Vec<_>>()
        };
        let posix = |c: &str| (c.to_owned(), HookShell::Posix);
        let first = if cfg!(windows) {
            ("node guard.js".to_owned(), HookShell::PowerShell)
        } else {
            posix("sh guard.sh")
        };
        assert_eq!(shown(Tool::Codex), [first, posix("sh only.sh")]);
        assert_eq!(
            shown(Tool::Claude),
            [posix("sh guard.sh"), posix("sh only.sh")]
        );
    }

    #[test]
    fn a_matcher_is_a_whole_name_regex() {
        assert!(matches(None, "Write"));
        assert!(matches(Some("*"), "Bash"));
        assert!(matches(Some(""), "Bash"));
        assert!(matches(Some("Write|Edit"), "Edit"));
        assert!(!matches(Some("Write|Edit"), "MultiEditX"));
        assert!(matches(Some("mcp__.*"), "mcp__db__query"));
        assert!(!matches(Some("Bash"), "Bash2"));
        assert!(matches(Some("(bad"), "(bad"));
    }
}
