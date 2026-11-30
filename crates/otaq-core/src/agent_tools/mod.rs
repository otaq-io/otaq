//! Agent tools (ADP-01, ADP-02, ADP-06; d0086, d0088): one adapter per agent CLI behind one interface,
//! [`AgentTool`]. The scheduler, board, cards, limits and UI talk only to the interface and never branch on the
//! tool; nothing outside `agent_tools/<tool>/` names a tool's flags, files, payload fields or syntax.
//!
//! Each adapter answers d0088's seven questions, one group of methods each: detect; launch and resume; one-time
//! setup; signals; usage; input quirks; skills. The doc comment of every method says how each tool of version 1
//! fills it, from `reports/Hands-on check of Codex, Copilot and OpenCode (2026-10-17).md` (Codex 0.157.1,
//! Copilot 1.0.98, OpenCode 2.0.17) and the Copilot real-account check of the same day. Each tool has its own
//! folder: [`claude`], [`codex`], [`copilot`], [`opencode`] (M23 builds the last three's groups file by file).
//!
//! The interface is a plain object-safe trait used as `&dyn AgentTool` through the registry, [`Adapters`]. The
//! two steps that run programs and take a while (detect, the tool-wide setup) return a boxed future, so no
//! async-trait crate is needed. OpenCode's step before launch is not a future but a [`PrepareStep`] the service
//! runs: it is a plain command, so launch tests can check it exactly without running the tool (d0088 testing).

pub mod catalog;
pub mod claude;
pub mod codex;
pub mod connected;
pub mod copilot;
pub mod events;
pub mod follow;
pub mod models;
pub mod opencode;
pub mod setup;

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::board::settings::{Theme, ThemeKind};
use crate::domain::{TicketKey, stored_enum};
pub use crate::recovery::TranscriptEntry;
pub use crate::tools::Os;
use crate::usage::Tokens;
use crate::usage::limit::LimitKind;
pub use events::{Credits, LimitWindow, ToolEvent};
pub use models::{ModelKind, ModelList, ModelListError};
pub use setup::SetupOutcome;

stored_enum! {
    /// An agent CLI Otaq can run, as stored on sessions and named agents, in d0086's order (Claude Code, Codex,
    /// Copilot, OpenCode). Only [`Adapters::get`] and the names below match on it.
    pub enum Tool ("agent tool") {
        /// Claude Code, the `claude` CLI.
        Claude = "claude",
        /// Codex, the `codex` CLI (ADP-07).
        Codex = "codex",
        /// GitHub Copilot, the `copilot` CLI (ADP-08).
        Copilot = "copilot",
        /// OpenCode, the `opencode` CLI (ADP-09).
        OpenCode = "opencode",
    }
}

/// The names a view shows for a tool's sessions, without the registry (the view models have none). Each is the
/// same as the adapter's own method.
/// Which skills folders each tool reads (S6), as its adapter knows them: the skill finder asks these to say which
/// tools have a skill ([`crate::skills::found`]).
impl Tool {
    /// The personal skills folders the tool reads under `home`, each tool's variables read with `var`.
    pub fn personal_skill_folders(self, home: &Path, var: EnvVar<'_>) -> Vec<PathBuf> {
        match self {
            Self::Claude => claude::personal_skill_folders(home, var),
            Self::Codex => codex::personal_skill_folders(home, var),
            Self::Copilot => copilot::personal_skill_folders(home, var),
            Self::OpenCode => opencode::personal_skill_folders(home, var),
        }
    }

    /// The project's skills folders the tool reads in the ticket's worktree, each as its parts (`.agents`, `skills`).
    pub fn project_skill_folders(self) -> &'static [&'static [&'static str]] {
        match self {
            Self::Claude => claude::PROJECT_SKILL_FOLDERS,
            Self::Codex => codex::PROJECT_SKILL_FOLDERS,
            Self::Copilot => copilot::PROJECT_SKILL_FOLDERS,
            Self::OpenCode => opencode::PROJECT_SKILL_FOLDERS,
        }
    }

    /// Whether the tool loads a `SKILL.md` that starts with a UTF-8 byte order mark (Windows PowerShell 5 writes
    /// one): Codex doesn't, so such a skill isn't Codex's.
    pub fn reads_skill_with_bom(self) -> bool {
        match self {
            Self::Claude => claude::READS_SKILL_WITH_BOM,
            Self::Codex => codex::READS_SKILL_WITH_BOM,
            Self::Copilot => copilot::READS_SKILL_WITH_BOM,
            Self::OpenCode => opencode::READS_SKILL_WITH_BOM,
        }
    }

    /// Whether tuq's install for the tool names each skill `tuq-<name>` (tuq decision 105): Copilot and OpenCode.
    pub fn tuq_prefixed(self) -> bool {
        match self {
            Self::Claude => claude::TUQ_PREFIXED,
            Self::Codex => codex::TUQ_PREFIXED,
            Self::Copilot => copilot::TUQ_PREFIXED,
            Self::OpenCode => opencode::TUQ_PREFIXED,
        }
    }

    /// Whether tuq is installed in the tool as a plugin named `tuq` (decision 100); OpenCode's is stamped folders in
    /// its personal skills folder.
    pub fn tuq_as_plugin(self) -> bool {
        match self {
            Self::Claude => claude::TUQ_AS_PLUGIN,
            Self::Codex => codex::TUQ_AS_PLUGIN,
            Self::Copilot => copilot::TUQ_AS_PLUGIN,
            Self::OpenCode => opencode::TUQ_AS_PLUGIN,
        }
    }

    /// The tool's built-in commands a flow could take for skills (`review`, `init`), without their `/`.
    pub fn built_in_commands(self) -> &'static [&'static str] {
        match self {
            Self::Claude => claude::BUILT_IN_COMMANDS,
            Self::Codex => codex::BUILT_IN_COMMANDS,
            Self::Copilot => copilot::BUILT_IN_COMMANDS,
            Self::OpenCode => opencode::BUILT_IN_COMMANDS,
        }
    }

    /// The tools that have `name` (with or without its `/`) as a built-in command, in [`Tool::ALL`]'s order.
    pub fn with_built_in_command(name: &str) -> Vec<Tool> {
        let name = name.trim().trim_start_matches('/');
        Tool::ALL
            .iter()
            .copied()
            .filter(|tool| tool.built_in_commands().contains(&name))
            .collect()
    }

    /// Where a repo keeps its MCP servers for the tool, inside the repo, `/`-separated (tuq 140): `.mcp.json` (Claude
    /// Code, Copilot), `.codex/config.toml` (Codex), `opencode.json` (OpenCode). Project settings lists each server
    /// with the files that have it.
    pub fn repo_mcp_file(self) -> &'static str {
        match self {
            Self::Claude => claude::repo_config::REPO_MCP_FILE,
            Self::Codex => codex::repo_config::REPO_MCP_FILE,
            Self::Copilot => copilot::repo_config::REPO_MCP_FILE,
            Self::OpenCode => opencode::repo_config::REPO_MCP_FILE,
        }
    }

    /// The MCP servers the tool would read from the repo at `repo` ([`Self::repo_mcp_file`]), by name, each entry
    /// as the file has it (Codex's TOML read as JSON): the common shape [`crate::repos::config`] adds to a launch. A
    /// missing or unreadable file has none.
    pub fn repo_mcp_servers(self, repo: &Path) -> Vec<(String, serde_json::Map<String, Value>)> {
        match self {
            Self::Claude => claude::repo_config::repo_mcp_servers(repo),
            Self::Codex => codex::repo_config::repo_mcp_servers(repo),
            Self::Copilot => copilot::repo_config::repo_mcp_servers(repo),
            Self::OpenCode => opencode::repo_config::repo_mcp_servers(repo),
        }
    }

    /// The repo's own hooks of `event` as the tool reads them from the repo's files, in file order, for
    /// `otaq hook-dispatch` (tuq 139, [`crate::repos::hooks`]); the dispatcher has no registry, so this asks the
    /// adapter's module. OpenCode's hooks are its plugins, which Otaq's own OpenCode plugin imports: none.
    pub fn repo_hooks(self, repo: &Path, event: &str) -> Vec<crate::repos::hooks::RepoHook> {
        match self {
            Self::Claude => claude::repo_config::repo_hooks(repo, event),
            Self::Codex => codex::repo_config::repo_hooks(repo, event),
            Self::Copilot => copilot::repo_config::repo_hooks(repo, event),
            Self::OpenCode => Vec::new(),
        }
    }

    /// What `otaq hook-dispatch` prints, with exit 0, when a repo's `event` hook refused (exit 2) with `reason` (the
    /// hooks' stderr) and `printed` (their strongest stdout), for a tool that doesn't show the agent the stderr of an
    /// exit 2: Copilot's `preToolUse` deny JSON. `None`: the tool shows the reason on exit 2 (Claude Code, Codex),
    /// which is relayed as it is.
    pub fn repo_hook_refusal(self, event: &str, reason: &str, printed: &[u8]) -> Option<Vec<u8>> {
        match self {
            Self::Copilot => copilot::repo_config::refusal_answer(event, reason, printed),
            Self::Claude | Self::Codex | Self::OpenCode => None,
        }
    }

    /// The project's skills folders the tool also reads in the main checkout from a worktree, committed or not:
    /// Claude Code's `.claude/skills`; none for the others.
    pub fn checkout_skill_folders(self) -> &'static [&'static [&'static str]] {
        match self {
            Self::Claude => claude::CHECKOUT_SKILL_FOLDERS,
            Self::Codex | Self::Copilot | Self::OpenCode => &[],
        }
    }
}

impl Tool {
    /// [`AgentTool::skill_reference`]: a skill as the tool calls it, `/team-validate` (Claude Code, Copilot),
    /// `$team-validate` (Codex), `team-validate` (OpenCode), Otaq's `otaq:validate` as `/otaq:validate`,
    /// `$otaq:validate`, `/otaq:otaq-validate`, `otaq-validate`; the form every message about a stage names its skill
    /// in.
    pub fn skill_reference(self, skill: &str) -> String {
        match self {
            Self::Claude => claude::skill_reference(skill),
            Self::Codex => codex::skill_reference(skill),
            Self::Copilot => copilot::skill_reference(skill),
            Self::OpenCode => opencode::skill_reference(skill),
        }
    }

    /// [`AgentTool::display_name`]: "Claude Code", "GitHub Copilot".
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Claude => claude::DISPLAY_NAME,
            Self::Codex => codex::DISPLAY_NAME,
            Self::Copilot => copilot::DISPLAY_NAME,
            Self::OpenCode => opencode::DISPLAY_NAME,
        }
    }

    /// [`AgentTool::short_name`]: "Claude", "Copilot".
    pub fn short_name(self) -> &'static str {
        match self {
            Self::Claude => claude::SHORT_NAME,
            Self::Codex => codex::SHORT_NAME,
            Self::Copilot => copilot::SHORT_NAME,
            Self::OpenCode => opencode::SHORT_NAME,
        }
    }

    /// [`AgentTool::command_name`]: `claude`, `codex`, `copilot`, `opencode`.
    pub fn command_name(self) -> &'static str {
        match self {
            Self::Claude => claude::command_name(),
            Self::Codex => codex::COMMAND_NAME,
            Self::Copilot => copilot::COMMAND_NAME,
            Self::OpenCode => opencode::COMMAND_NAME,
        }
    }

    /// [`AgentTool::resume_hint`]: "claude --resume 3be94c10".
    pub fn resume_hint(self, tool_id: &str) -> String {
        match self {
            Self::Claude => claude::resume_hint(tool_id),
            Self::Codex => codex::launch::resume_hint(tool_id),
            Self::Copilot => copilot::launch::resume_hint(tool_id),
            Self::OpenCode => opencode::launch::resume_hint(tool_id),
        }
    }

    /// [`AgentTool::effort_levels`]: the tool's own effort / reasoning levels (AGM-01), empty for a tool without a
    /// documented one; an agent's page shows Effort only where there are some.
    pub fn effort_levels(self) -> &'static [&'static str] {
        match self {
            Self::Claude => claude::EFFORT_LEVELS,
            Self::Codex => codex::EFFORT_LEVELS,
            Self::Copilot => copilot::EFFORT_LEVELS,
            Self::OpenCode => opencode::EFFORT_LEVELS,
        }
    }

    /// [`AgentTool::swaps_refused_model`]: the tool runs another model quietly when it can't run the one asked for
    /// (the sheet's "asked for gpt-5.5, ran on auto").
    pub fn swaps_refused_model(self) -> bool {
        match self {
            Self::Claude | Self::Codex => false,
            Self::Copilot | Self::OpenCode => true,
        }
    }
}

/// A boxed future, so the trait stays object-safe.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What [`AgentTool::detect`] found (ADP-10).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detection {
    /// Found on PATH (and, for the M23 tools, its version read).
    pub installed: bool,
    /// Signed in, as the tool's own sign-in answer says (`claude auth status`, `codex login status`, …); `None`
    /// when that answer couldn't be read (the command failed, took too long or printed something else). A found
    /// tool is never taken as signed in without its answer, nor guessed from its config files.
    pub signed_in: Option<bool>,
    /// The version as the tool prints it.
    pub version: Option<String>,
    /// Found, but older than Otaq can run: "Found · update needed" (Copilot before 1.0.98, Q-G). Never launched.
    pub update_needed: bool,
    /// How the tool is signed in, where it says ("signed in with ChatGPT"), for the Connected line.
    pub account: Option<String>,
    /// **Sign in…** is offered although the tool counts as Connected: it runs, but signing in gives it more
    /// (OpenCode with only its free models, Q-K).
    pub sign_in_offered: bool,
    /// Found, but this Otaq won't use it, and why, as a sentence for Settings ("this Otaq has its own data folder:
    /// set CODEX_HOME to use Codex with this Otaq", [`codex::CodexContext::held_back`]). Nothing was run to find out
    /// more: no version, no sign-in.
    pub not_usable: Option<String>,
}

/// The skill an Agent stage without a skill of its own starts with.
pub const WORK_TICKET_SKILL: &str = crate::own_skill!("work-ticket");

/// The skill a check stage whose skill isn't Otaq's starts with (decision 113): it gets the context, keeps the checker
/// read-only and ends with a verdict; the stage's task skill (the user's `team-validate`) is typed after its first turn.
pub const CHECK_TICKET_SKILL: &str = crate::own_skill!("check-ticket");

/// The skill every Project agent starts with (d0068).
pub const PROJECT_AGENT_SKILL: &str = crate::own_skill!("noyan");

/// Where things are on this machine, for every launch: what all adapters share, and each adapter's own part.
/// [`LaunchContext::from_process`] finds them for the running service; tests replace each tool's program with an
/// ordinary command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchContext {
    /// The folder of the `otaq` command, put first on the agent's PATH: the build's runtime copy (UPD-02,
    /// [`crate::runtime`]) once the service has made it.
    pub bin_dir: PathBuf,
    /// Otaq's plugin folder: its shipped skills (`skills/`, AGM-07) and each tool's hooks plugin (`claude/`,
    /// `codex/`, `copilot/`, `opencode/`); the runtime copy's, like [`Self::bin_dir`]. Codex alone is given a fixed
    /// copy of its plugin ([`crate::data_dir::DataDir::codex_plugin_dir`]).
    pub plugin_dir: PathBuf,
    /// The PATH the agent extends (the service's).
    pub path: OsString,
    /// The Claude Code adapter's part: its program and the user's Claude Code folder.
    pub claude: claude::ClaudeLaunch,
}

/// Otaq's plugin folder for the `otaq` in `bin_dir` (installed beside it, or the repository's in a dev build), the
/// source of a runtime copy (UPD-02).
pub fn plugin_dir_next_to(bin_dir: &Path) -> Option<PathBuf> {
    claude::find_plugin_dir(bin_dir)
}

/// The tools' plugins (folders inside Otaq's plugin folder) that carry Otaq's own skills as their own `skills/`,
/// filled when the plugin is copied ([`crate::runtime::fill_skills`]): Claude Code's. Codex's fixed folder gets them
/// in [`refresh_fixed_plugins`].
pub const PLUGINS_WITH_SKILLS: [&str; 1] = [claude::PLUGIN_FOLDER];

/// The tools' plugins that carry the prefixed copy of Otaq's skills (`otaq-validate`,
/// [`crate::skills::prefixed`], decision 092) as their own `skills/`, filled when the plugin is copied: Copilot's.
/// OpenCode's launch config names the prefixed copy ([`crate::runtime::prefixed_skills`]) itself.
pub const PLUGINS_WITH_PREFIXED_SKILLS: [&str; 1] = [copilot::launch::PLUGIN_FOLDER];

/// Copies the tools' plugins that live in a fixed folder over it, at every service start (UPD-02): Codex's
/// (gap review R4), whose marketplace is registered machine-wide with a folder path. A failure is logged; Codex's
/// setup then says its plugin wasn't found.
pub fn refresh_fixed_plugins(data: &crate::data_dir::DataDir, plugin_dir: &Path) {
    if let Err(e) = codex::setup::refresh_plugin(data, plugin_dir) {
        tracing::warn!(error = %e, "can't refresh Codex's plugin folder");
    }
}

/// The variables a running session of an agent tool puts on every program it starts, which tell a session
/// started from one of them that it runs inside that session. A service started from inside an agent's session
/// (a terminal of Claude Code, an install script an agent ran) inherits them and would pass them to every
/// agent and terminal it starts: Claude Code then stops saving the conversation, so it can't be resumed. The
/// service drops them from its own environment when it starts. Each tool's list is in its folder.
pub fn parent_session_vars() -> impl Iterator<Item = &'static str> {
    [
        claude::PARENT_SESSION_VARS,
        codex::PARENT_SESSION_VARS,
        copilot::PARENT_SESSION_VARS,
        opencode::PARENT_SESSION_VARS,
    ]
    .into_iter()
    .flatten()
    .copied()
}

impl LaunchContext {
    /// The installed app's shipped skills: `<plugin>/skills` (AGM-07; [`crate::runtime::shipped_skills`]).
    pub fn shipped_skills(&self) -> PathBuf {
        crate::runtime::shipped_skills(&self.plugin_dir)
    }

    /// The running binary's folder, the plugin next to it (or the repository's in a dev build), and each
    /// tool's program from PATH. `None` when no plugin folder is found.
    pub fn from_process() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let bin_dir = exe.parent()?.to_path_buf();
        Some(Self {
            plugin_dir: claude::find_plugin_dir(&bin_dir)?,
            bin_dir,
            path: std::env::var_os("PATH").unwrap_or_default(),
            claude: claude::ClaudeLaunch::from_process(),
        })
    }
}

/// Where Codex's, Copilot's and OpenCode's adapters find things on this machine: what launches share, the PATH
/// detect searches, and the user's home folder, under which each tool keeps its own config (each adapter finds its
/// folder there, or from its own variable such as `CODEX_HOME`). With `home` `None` (tests, parts of the service
/// built on their own) an adapter reads and writes none of its tool's files.
#[derive(Debug, Clone)]
pub struct ToolContext {
    /// Otaq's folders and PATH for launches; `None` when Otaq's plugin wasn't found.
    pub launch: Option<LaunchContext>,
    /// The PATH searched for the tool's program by detect.
    pub path: OsString,
    /// The user's home folder; `None` reads no tool config.
    pub home: Option<PathBuf>,
    /// Otaq's data folder.
    pub data: crate::data_dir::DataDir,
    /// The data folder isn't the default one ([`crate::data_dir::DataDir::is_default`]): a second Otaq, such as a
    /// dev build with its own `OTAQ_HOME`. It leaves a home the tool shares machine-wide alone unless the tool's own
    /// variable names one for it (Codex: `CODEX_HOME`, [`codex::CodexContext::held_back`]). `false` for the default
    /// data folder, and in tests unless they ask.
    pub own_data: bool,
}

/// How long a tool's `--version` may take (as the Tools checklist).
const VERSION_TIMEOUT: Duration = Duration::from_secs(15);

/// The part of detect every tool shares (ADP-10): `command` found on `path`, and what its `--version` printed on
/// stdout (`None` when it failed or took longer than [`VERSION_TIMEOUT`]). `None` when it isn't on `path`.
pub(crate) async fn version_output(command: &str, path: &OsStr) -> Option<Option<String>> {
    let program = crate::tools::find_on_path(command, path)?;
    let mut run = tokio::process::Command::new(&program);
    run.arg("--version")
        .env("PATH", path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(VERSION_TIMEOUT, run.output()).await;
    Some(match output {
        Ok(Ok(output)) if output.status.success() => {
            Some(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        _ => None,
    })
}

/// What an agent session is for. Every kind of agent can run on any tool (d0086).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LaunchRole {
    /// A ticket's agent, in its worktree (SES-03).
    TicketAgent,
    /// A ticket's validator, in its worktree, with no dev-server port (VAL-01).
    Validator,
    /// A Project agent, in the project's own folder, for no ticket (PAG-01).
    ProjectAgent,
    /// A finished ticket's conversation resumed to answer another agent (M10).
    Answer,
    /// A Delivery's own session that runs Open PR or Push, when its agent isn't the ticket's (d0108).
    Delivery,
}

/// How an adapter reads one of the environment's variables: [`process_var`] in the service, a fixed map in tests.
pub type EnvVar<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// This process's `name` variable.
pub fn process_var(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// Each tool's personal skills folder, read only by the skill finder ([`crate::skills::found`], S6). Each adapter
/// finds it as its tool does, its own variable followed (an empty one is unset).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalSkillFolders {
    /// `$CLAUDE_CONFIG_DIR/skills`, else `~/.claude/skills`.
    pub claude: PathBuf,
    /// `$CODEX_HOME/skills`, else `~/.codex/skills`.
    pub codex: PathBuf,
    /// `$COPILOT_HOME/skills`, else `~/.copilot/skills`.
    pub copilot: PathBuf,
    /// `$XDG_CONFIG_HOME/opencode/skills`, else `~/.config/opencode/skills`.
    pub opencode: PathBuf,
    /// Claude Code's own folder (`$CLAUDE_CONFIG_DIR`, else `~/.claude`), where its installed plugins are listed.
    pub claude_config: PathBuf,
    /// Codex's home (`$CODEX_HOME`, else `~/.codex`), where its installed plugins are.
    pub codex_home: PathBuf,
    /// Copilot's home (`$COPILOT_HOME`, else `~/.copilot`), where its installed plugins are.
    pub copilot_home: PathBuf,
}

impl PersonalSkillFolders {
    /// `tool`'s own personal skills folder.
    pub fn of(&self, tool: Tool) -> &Path {
        match tool {
            Tool::Claude => &self.claude,
            Tool::Codex => &self.codex,
            Tool::Copilot => &self.copilot,
            Tool::OpenCode => &self.opencode,
        }
    }
}

/// The tools' personal skills folders under the user's `home`, the variables read with `var`.
pub fn personal_skill_folders(home: &Path, var: EnvVar<'_>) -> PersonalSkillFolders {
    PersonalSkillFolders {
        claude: claude::skills_folder(home, var),
        codex: codex::skills_folder(home, var),
        copilot: copilot::skills_folder(home, var),
        opencode: opencode::skills_folder(home, var),
        claude_config: claude::config_folder(home, var),
        codex_home: codex::codex_home(home, var),
        copilot_home: copilot::copilot_home(home, var),
    }
}

/// The skills folder of one plugin installed in a tool, read only by the skill finder (S6): the tool runs its skills
/// as `<plugin>:<skill>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSkills {
    /// The plugin's name: `tuq` for `tuq@team-marketplace`.
    pub plugin: String,
    /// Its `skills/` folder.
    pub folder: PathBuf,
}

/// The skills folders of the plugins each tool has installed (Claude Code, Codex, Copilot; OpenCode has no plugin
/// skills), each read as its adapter knows its tool keeps them. `checkout` is the project's checkout: a Claude Code
/// plugin installed for one project counts only there. Otaq's own plugin isn't among them: its skills are Otaq's.
pub fn plugin_skill_folders(
    folders: &PersonalSkillFolders,
    checkout: Option<&Path>,
) -> Vec<(Tool, PluginSkills)> {
    let own = |p: &PluginSkills| p.plugin != crate::naming::PLUGIN_NAMESPACE;
    let mut found = Vec::new();
    for (tool, plugins) in [
        (
            Tool::Claude,
            claude::plugin_skills(&folders.claude_config, checkout),
        ),
        (Tool::Codex, codex::plugin_skills(&folders.codex_home)),
        (Tool::Copilot, copilot::plugin_skills(&folders.copilot_home)),
    ] {
        found.extend(plugins.into_iter().filter(own).map(|p| (tool, p)));
    }
    found
}

/// The name in a plugin's manifest, the first of `manifests` (paths under `root`) that reads and has one.
pub(crate) fn plugin_manifest_name(root: &Path, manifests: &[&[&str]]) -> Option<String> {
    manifests.iter().find_map(|parts| {
        let file = parts
            .iter()
            .fold(root.to_path_buf(), |p, part| p.join(part));
        let text = std::fs::read_to_string(file).ok()?;
        let manifest: Value = serde_json::from_str(&text).ok()?;
        manifest["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
    })
}

/// Whether `skill` names one of Otaq's own workflow skills, in its namespace: `otaq:validate`
/// ([`crate::skills::own_folder`]), which every tool has. A `tuq:` skill is the user's tuq's ([`crate::tuq`]); any
/// other name, a bare `validate` included, is the user's (decision 063).
pub fn is_own_skill(skill: &str) -> bool {
    crate::skills::is_own(skill)
}

/// `skill` behind `sigil` (`/`, `$`) for Claude Code and Codex: one of Otaq's own skills ([`is_own_skill`]) from
/// Otaq's plugin, in its namespace (`/otaq:commit`); any other name as it is (`/team-validate`, the user's tuq's
/// `/tuq:product-spec`, decision 105).
pub(crate) fn namespaced_reference(sigil: &str, skill: &str) -> String {
    match crate::skills::own_folder(skill) {
        Some(folder) => format!("{sigil}{}:{folder}", crate::naming::PLUGIN_NAMESPACE),
        None => format!("{sigil}{skill}"),
    }
}

/// The first prompt of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstPrompt {
    /// A skill by its own name (`work-ticket`, `address-review`, the user's `team-validate`…), named in the tool's
    /// syntax by the adapter ([`AgentTool::skill_prompt`]), optionally followed by a message (the Project agent's
    /// first request).
    Skill {
        name: String,
        message: Option<String>,
    },
    /// Text passed as it is (the PR resume's "push now").
    Text(String),
}

impl FirstPrompt {
    /// The prompt as typed for `tool` ([`AgentTool::skill_prompt`]): `/otaq:noyan <message>`, or the text.
    pub fn text(&self, tool: &dyn AgentTool) -> String {
        match self {
            Self::Skill { name, message } => {
                let skill = tool.skill_prompt(name);
                match message.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                    Some(message) => format!("{skill} {message}"),
                    None => skill,
                }
            }
            Self::Text(text) => text.clone(),
        }
    }
}

/// One launch: everything a tool needs to start or resume an agent. Nothing in it is tool-specific.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub role: LaunchRole,
    /// The working folder: the ticket's worktree, or the project's folder.
    pub cwd: PathBuf,
    /// The project's key.
    pub project: String,
    /// The ticket (`OTAQ_TICKET`). `None` for Project agents.
    pub ticket: Option<TicketKey>,
    /// The ticket's dev-server port (`PORT`); 0 where the role has none (answer, delivery), as today.
    pub port: u16,
    /// The first prompt; a resume may have none.
    pub first_prompt: Option<FirstPrompt>,
    /// The tool id to resume (Resume, Park, Send back, answers); `None` starts a new conversation.
    pub resume: Option<String>,
    /// The model, passed to the tool unchanged (d0088); `None` uses the tool's default. A new session's comes from
    /// its agent, a resume's from the session it continues ([`crate::agents::RunsOn`]).
    pub model: Option<String>,
    /// The tool's own effort level (AGM-01), only for a tool with one ([`AgentTool::effort_levels`]); `None` passes
    /// none. Comes the same way as the model.
    pub effort: Option<String>,
    /// The ticket's own title ("Add coupon codes"), for a tool that names its conversations (OpenCode's
    /// session list: "Otaq · SHOP-18 · Add coupon codes"); `None` for a Project agent.
    pub title: Option<String>,
    /// Otaq's theme when the agent starts (d0117 point 4), read once per start: its kind goes to a tool with a
    /// light/dark setting, set for this session only, and the session gets the same theme ([`Launched::theme`]). A
    /// running agent keeps what it was told.
    pub theme: Theme,
}

/// What [`AgentTool::launch`] answers: the program to start in the session's terminal, and how the tool id is
/// known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub tool_id: ToolIdMode,
}

/// How a session's tool id becomes known (d0088 "Session ids").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolIdMode {
    /// The adapter chose it and it is on the command line: a fresh id for a new conversation (Claude Code and
    /// Copilot `--session-id <uuid>`), or the resumed id.
    ChosenUpFront(String),
    /// The adapter chose it, and `step` creates the conversation before the program starts (OpenCode: `opencode
    /// api --standalone POST /api/session` with the `ses_…` id, a title and the model, run in the worktree; the
    /// program then gets `--session <id>`).
    CreatedBeforeLaunch { id: String, step: PrepareStep },
    /// The tool makes its own id after start; the session's id stays empty until a
    /// [`ToolEvent::ToolIdKnown`] (Codex: its `SessionStart` hook, or `CODEX_THREAD_ID`).
    CapturedAfterStart,
}

/// A one-off read-only question ([`AgentTool::one_off`]): `prompt`, asked in `cwd`, on `model` (passed to the tool
/// unchanged; `None` passes no model option, d0088).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneOffRequest {
    pub cwd: PathBuf,
    pub prompt: String,
    pub model: Option<String>,
}

/// What a one-off question runs to completion: the program and its arguments, in `cwd`, with `env` added to the
/// service's environment (OpenCode's read-only rules). Its progress and answer come on stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneOffCommand {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

/// One line of a one-off question's output as its tool's adapter reads it ([`AgentTool::one_off_line`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OneOffLine {
    /// Tools the agent used, in order: progress.
    Tools(Vec<OneOffTool>),
    /// The final answer, or the tool's error instead of one.
    Answer { text: String, is_error: bool },
}

/// A tool a one-off question used: its name as the tool says it (`Read`, `shell`) and what it looked at (a path,
/// a pattern, a command), when it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneOffTool {
    pub name: String,
    pub target: Option<String>,
}

/// A command the service runs to completion before it starts the program, with a time limit. A non-zero exit
/// fails the start with the command's own error output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepareStep {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

/// Why a launch couldn't be built. The text is shown as the failed start's reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchError(pub String);

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LaunchError {}

/// A hook an adapter doesn't map (yet): [`ToolEvent::Unrecognised`], with the payload logged raw at debug level
/// (ADP-11).
pub(crate) fn unrecognised(tool: Tool, event: &str, payload: &Value) -> Vec<ToolEvent> {
    tracing::debug!(%tool, event, payload = %payload, "a hook the adapter doesn't recognise");
    vec![ToolEvent::Unrecognised {
        event: event.to_owned(),
    }]
}

/// A launch that can't be built refuses the click as "not available yet", with the adapter's reason.
impl From<LaunchError> for crate::board::BoardError {
    fn from(e: LaunchError) -> Self {
        Self::refused(crate::board::Refusal::NotAvailableYet, e.0)
    }
}

/// What the adapter may need besides the event itself: the session it came from, so it can read the tool's own
/// files (Copilot's `errorOccurred` is only a trigger to read the latest `session.error` in that session's
/// `events.jsonl`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SignalContext<'a> {
    /// The session's tool id, when known.
    pub tool_id: Option<&'a str>,
    /// The session's working folder.
    pub cwd: Option<&'a Path>,
}

/// Where a conversation's tokens come from (USG-09).
pub enum TokenSource {
    /// The adapter reads the tool's own files; the usage tick keeps the reader per tool id and calls it again
    /// (Claude Code's transcript and helper-agent files, Codex's session file, Copilot's `events.jsonl`).
    Reader(Box<dyn TokenReader>),
    /// Tokens arrive as [`ToolEvent::Tokens`] (OpenCode's plugin events).
    Events,
    /// The tool doesn't report them: "tokens: not reported" (d0086).
    NotReported,
}

/// Reads one conversation's token counts from the tool's files, a little more on every call. Files only grow,
/// so a reader remembers how far it has read.
pub trait TokenReader: Send {
    /// Reads what was added since the last call. Returns whether any counts changed, or why the conversation's
    /// tokens are unknown.
    fn read(&mut self) -> Result<bool, TokensUnknown>;

    /// Every step counted so far: one per model response (Claude Code, per response id), `token_count` event
    /// (Codex) or `session.usage_record` (Copilot). A repeated step id replaces its earlier counts.
    fn steps(&self) -> Vec<TokenStep>;

    /// The tool's usage windows, when the same files carry them (Copilot's `quotaSnapshots`, one window per
    /// entry). `None` for Claude Code (its status line), Codex (its watched session file) and OpenCode (none).
    fn windows(&self) -> Option<Vec<LimitWindow>> {
        None
    }
}

/// One step's counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenStep {
    /// Unique within the conversation.
    pub id: String,
    /// When it was written, in Unix milliseconds.
    pub at: Option<i64>,
    /// The model that actually answered, where the tool says (Copilot's Auto picks one, ADP-08).
    pub model: Option<String>,
    pub tokens: Tokens,
}

/// Why a conversation's tokens are unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokensUnknown {
    /// No file for the tool id (yet).
    Missing,
    /// The file couldn't be read.
    Unreadable(String),
    /// The file holds nothing the tool would write.
    Unrecognised,
}

/// Where a tool's usage windows come from (USG-09).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowsSource {
    /// A report Otaq receives and hands to [`AgentTool::windows_from_report`]: Claude Code's status-line JSON,
    /// sent by `otaq statusline`.
    Report,
    /// The tool's own files, read anyway: Codex's watched session file ([`ToolEvent::LimitWindows`]),
    /// Copilot's `events.jsonl` ([`TokenReader::windows`]).
    ToolFiles,
    /// Not reported: "Limits not reported" (OpenCode).
    NotReported,
}

/// One thing an adapter's one-time setup wrote into its tool's own config (d0085, d0086), for the Agent tools
/// page ("Otaq added: trust for your projects, its hooks…").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupEntry {
    /// A plain phrase: "trust for your projects".
    pub text: String,
    /// Removed when the tool is disconnected: Otaq-only entries (hook trust, rules, plugins, skills). Folder
    /// trust stays on every tool (d0086).
    pub removed_on_disconnect: bool,
}

/// What a setup or removal did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupReport {
    /// The entries written (setup) or removed (removal).
    pub done: Vec<SetupEntry>,
    /// The entries that failed, each with a short reason shown as it is.
    pub failed: Vec<(SetupEntry, String)>,
}

/// How text is typed into the tool's input line (ADP-06, d0048). Enter is always `\r`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputQuirks {
    /// The bytes that clear the input line before Otaq types. Never Ctrl+C: it quits Codex and OpenCode on an
    /// empty line and arms exit in Copilot.
    pub clear_line: &'static [u8],
    /// Bytes typed right after the text, in the same write, or none: what the tool needs after a line Otaq typed
    /// so that its one Enter sends it (Codex: a space, which closes the skill popup a bare `$name` leaves open).
    pub after_text: &'static [u8],
    /// The pause between the text and Enter.
    pub enter_delay: Duration,
    /// Keys sent after the text and before Enter's pause, or none: a key the tool takes as the end of what was
    /// typed, so Enter sends the message instead of joining it (Codex on Windows).
    pub before_enter: &'static [u8],
    /// Whether [`Self::clear_line`] clears a multi-line draft. When not, SES-07 asks the user instead.
    pub multi_line_clearable: bool,
    /// A one-line text longer than this many bytes is typed as a bracketed paste too, or none: only a text with line
    /// breaks is. Claude Code needs it: the terminal hands a long write to the program in reads of about 1 KB, Claude
    /// Code takes a read over 800 characters as a paste and a shorter read right after it as typing that replaces
    /// the line, so only the last read of the text was left. A bracketed paste it joins whatever the reads are.
    pub paste_line_over: Option<usize>,
    /// Whether a pasted text that starts with `/name ` (a skill, `/otaq:address-review SHOP-18 …`) is typed as the
    /// name, a space, then the rest as the paste. Claude Code: a paste over 800 characters becomes a paste block in
    /// the message, so a whole pasted skill line was sent as a plain message and the skill never ran; with its name
    /// typed it runs, the pasted rest as its arguments (checked against the real Claude Code 2.1.322).
    pub command_before_paste: bool,
}

/// One agent CLI (d0088). Each group of methods answers one of d0088's seven questions.
/// A tool's permission dialog as its session's screen shows it ([`AgentTool::prompt_screen`]).
pub trait PromptScreen: Send + Sync {
    /// The permission dialog drawn on `screen` (the session's visible screen as text), from its title to the screen's
    /// end, if one is drawn.
    fn dialog<'s>(&self, screen: &'s str) -> Option<&'s str>;

    /// Whether `dialog` asks for `prompt` (the line the tool's hook gave, "Run command: git diff").
    fn shows(&self, dialog: &str, prompt: &str) -> bool;

    /// Whether a dialog can be told to ask for `prompt` (a command's). One that can't (an edit's) is taken as the one
    /// drawn when the dialog names none of the session's open prompts.
    fn recognises(&self, prompt: &str) -> bool;
}

pub trait AgentTool: Send + Sync {
    /// Which tool this adapter is.
    fn tool(&self) -> Tool;

    // Names.

    /// The name shown to people: "Claude Code", "Codex", "GitHub Copilot", "OpenCode".
    fn display_name(&self) -> &'static str;

    /// The short name used in sentences: "Claude" ("Claude's saved conversation"), "Codex", "Copilot",
    /// "OpenCode".
    fn short_name(&self) -> &'static str;

    /// The command name: `claude` (History's "claude 3be94c10…"), `codex`, `copilot`, `opencode`.
    fn command_name(&self) -> &'static str;

    // 1. Detect.

    /// Installed, signed in and version (ADP-10), signed in always from the tool's own answer ([`Detection`]).
    /// Claude Code: `claude --version`; `claude auth status`. Codex: `codex --version`; `codex login status`.
    /// Copilot: `copilot --version`; its `--acp` `session/new` (no model call). OpenCode: `opencode --version`;
    /// `opencode auth list`.
    fn detect(&self) -> BoxFuture<'_, Detection>;

    /// What **Sign in…** runs in a terminal for a found tool that isn't signed in (d0086); `None` when the tool has
    /// no sign-in command of its own. Claude Code: `claude auth login`. Codex: `codex login`. Copilot: its lane verifies it (T-0353). OpenCode: `opencode auth login --standalone`.
    fn login_command(&self) -> Option<Vec<String>> {
        None
    }

    /// **How to install**: the copyable command for `os` (SET-02, d0086), which **Install** runs on the user's click.
    fn install_command(&self, os: Os) -> &'static str;

    /// The permission warning for this tool (SET-02, d0011): `Some(the warning's title)` when the user's own
    /// settings make new sessions stop on permission prompts, `None` otherwise or when it can't be told. Claude
    /// Code: its `permissions.defaultMode`, as the Tools checklist evaluated it. Reads the tool's settings
    /// read-only.
    fn permission_warning(&self) -> Option<String> {
        None
    }

    // 2. Launch and resume.

    /// The program, arguments and environment for `request`, and how the tool id is known. The model goes to the
    /// tool unchanged. Never a permission or bypass flag (d0011); the only pre-approval is Otaq's own `otaq`
    /// commands.
    /// - Claude Code: `claude --plugin-dir <plugin> --allowedTools "Bash(otaq:*)" --settings <status line>
    ///   [--model <m>] (--session-id <new uuid> | --resume <id>) ["<prompt>"]`; tool id chosen up front.
    ///   Writes its status-line settings file (USG-04).
    /// - Codex: `codex --no-daemon -c check_for_update_on_startup=false [-m <m>] "<prompt>"`, resume `codex
    ///   --no-daemon resume <id> …`; tool id captured after start (ADP-07).
    /// - Copilot: `copilot --session-id <uuid> [--model <m>] --plugin-dir <plugin> --allow-tool
    ///   'shell(otaq:*)' -i "<prompt>"`, resume `--resume <id>`; tool id chosen up front (ADP-08).
    /// - OpenCode: `opencode --standalone --session <id> --prompt "<prompt>"` with `OPENCODE_CONFIG_CONTENT`
    ///   (plugin, skills, the `otaq *` shell rule, the model); never `--auto` or `OPENCODE_CONFIG_DIR`; tool id
    ///   created before launch by a [`PrepareStep`] (ADP-09).
    ///
    /// The environment carries Otaq's own variables (`OTAQ_TICKET`, the role, `PORT`, PATH with the
    /// `otaq` folder first) for every tool.
    fn launch(&self, request: &LaunchRequest) -> Result<LaunchPlan, LaunchError>;

    /// Why no launch can be built on this machine at all, so a caller can refuse before work that only makes
    /// sense for a launch (recreating a worktree); `None` when launches can be built. Claude Code: Otaq's plugin
    /// wasn't found (the same reason [`Self::launch`] gives).
    fn unavailable(&self) -> Option<LaunchError>;

    /// Whether the conversation `tool_id` that ran in `cwd` is still there to resume (answer sessions). Claude
    /// Code: its saved conversation file. Codex: its session file in its home folder. Copilot:
    /// `session-state/<id>/`. OpenCode: the session in its database (`opencode session list`). May read files.
    fn can_resume(&self, tool_id: &str, cwd: &Path) -> bool;

    /// Whether a new conversation whose tool exited on its own is asked [`Self::can_resume`] for having come to
    /// exist at all, so an exit before it did is Start failed (F-E2-1): only where the id is chosen up front and the
    /// answer is a quick file check (Claude Code, Copilot). Codex reports its id after start (an end before it is
    /// Start failed already); OpenCode makes its conversation before launch, and its check runs `opencode`.
    fn checks_new_conversation(&self) -> bool {
        false
    }

    /// Whether a resumed session's terminal output says the tool couldn't find the conversation (REC-03: Resume
    /// failed, never a fallback). Claude Code: `claude --resume <id>` prints "No conversation found with session
    /// ID: …".
    fn conversation_not_found(&self, output: &[u8]) -> bool;

    /// A History note for a resume on `model` (the model the conversation ran on) that runs on another one because
    /// the tool no longer runs it; `None` for a resume as it ran. Copilot: a conversation on Auto · efficiency,
    /// removed in Copilot 1.0.112, resumes on Auto · balance (decision 117). The others: never.
    fn resume_note(&self, _model: Option<&str>) -> Option<String> {
        None
    }

    /// How the user resumes the conversation by hand, for the recovery texts: "claude --resume 3be94c10",
    /// "codex resume …", "copilot --resume …", "opencode --session …". `tool_id` may be shortened.
    fn resume_hint(&self, tool_id: &str) -> String;

    /// Takes out of a model list stored by an earlier Otaq the entries the tool no longer runs, so the check before a
    /// launch holds them before the next read (offline too). Copilot: Auto · efficiency (decision 117). The others:
    /// nothing.
    fn drop_retired_models(&self, _list: &mut ModelList) {}

    /// The models the tool says it can run, read from the tool itself (AGT-02, d0086): the picker offers only
    /// these. Started only by the service ([`models::ModelLists`]), never by a test; makes no model call.
    /// - Claude Code: the SDK `initialize` control request (`claude -p --input-format stream-json
    ///   --output-format stream-json --verbose`, the request on stdin), its `models[]`: `default` (the tool
    ///   default), its aliases `opus`, `sonnet`, `haiku`, `fable`, each with what it resolves to today; 10 s at
    ///   most.
    fn list_models(&self) -> BoxFuture<'_, Result<ModelList, ModelListError>>;

    /// The command of a one-off read-only question, not shown in the agent panel and kept for no Resume ("Ask the agent"
    /// for the run command, RUN-02, d0086): only the tool's reading tools; the answer is the final result. Run by
    /// [`crate::terminals::suggest`], which reads its output.
    /// - Claude Code: `claude -p --output-format stream-json --verbose --tools Read,Glob,Grep [--model <m>]
    ///   <prompt>`; refused without a launch context.
    /// - OpenCode: `opencode run --standalone --format json [-m <m>] <prompt>` with rules that allow only reading
    ///   in `OPENCODE_CONFIG_CONTENT`.
    fn one_off(&self, request: &OneOffRequest) -> Result<OneOffCommand, LaunchError>;

    /// One line of [`Self::one_off`]'s output: the tools it used, its answer, or `None` for anything else.
    /// - Claude Code: stream-json `assistant` `tool_use` blocks, then the `result` (`is_error`).
    /// - Codex: `codex exec --json` `item.started` `command_execution`, the last `item.completed`
    ///   `agent_message`, `turn.failed`.
    /// - OpenCode: `opencode run --format json` `tool_use` parts, the last `text` part, an `error` line.
    fn one_off_line(&self, _line: &str) -> Option<OneOffLine> {
        None
    }

    // 3. One-time setup (d0085, d0086).

    /// Records what the tool needs for one added project: folder trust (Claude Code `projects` in its config
    /// file; Codex `[projects."<root>"]` in `config.toml`; Copilot `trustedFolders` in `config.json`). `None` when
    /// the tool keeps no folder trust (OpenCode) or its config can't be located. Synchronous and short; may write
    /// the tool's config. Called for every tool by the service's [`setup::Trust`].
    fn record_project(&self, repo: &Path) -> Option<SetupOutcome>;

    /// Whether the tool trusts a project repo's checkout, read only (tuq 139: `otaq hook-dispatch` runs a repo's
    /// hooks only then; a worktree is trusted through its repo). `None` when the tool keeps no folder trust
    /// (OpenCode), so nothing gates its repos' hooks; a config that can't be located or read is `Some(false)`.
    /// Synchronous and short.
    fn trusts_folder(&self, _repo: &Path) -> Option<bool> {
        None
    }

    /// Adds a several-repo room's MCP servers (tuq 140, [`crate::repos::config`]) to `plan`, a launch this adapter
    /// built: each under its name in the session (`backend-db`), started in its repo's folder, the tool's own servers
    /// and the home's left to load as they do. Called only with servers; a one-repo launch never comes here. The
    /// default adds nothing.
    fn add_repo_servers(
        &self,
        _plan: &mut LaunchPlan,
        _servers: &[crate::repos::config::RepoServer],
    ) {
    }

    /// Lets a several-repo room's session write the git folders its repos' worktrees commit through
    /// ([`crate::repos::room::git_write_folders`]: each worktree's own git folder and its checkout's objects, refs and
    /// logs, all outside the room). Codex's sandbox writes only inside the folder the session starts in, so a `git -C
    /// backend commit` there failed on `index.lock` and asked for approval at every git write; Codex also turns off
    /// git's automatic maintenance in the session's environment, which writes the checkout's `packed-refs` outside
    /// those folders. Called only with folders; a one-repo launch never comes here. The default adds nothing: the
    /// other tools' sandboxes don't stop git there.
    fn add_repo_git_folders(&self, _plan: &mut LaunchPlan, _folders: &[PathBuf]) {}

    /// The tool-wide setup when the tool is connected: Codex records hook trust before the first launch (the
    /// hash from its app-server's `hooks/list`), writes `rules/otaq.rules` and installs Otaq's local plugin.
    /// Claude Code, Copilot and OpenCode need nothing (an empty report): their hooks, pre-approval and skills
    /// come with every launch.
    fn set_up_tool(&self) -> BoxFuture<'_, SetupReport>;

    /// What Otaq's setup has written into the tool's config, for the Agent tools page. Claude Code: trust for
    /// your projects. Codex: trust for your projects, its hooks, `otaq` pre-approved, its skills. Copilot: trust
    /// for your projects. OpenCode: nothing.
    fn setup_entries(&self) -> Vec<SetupEntry>;

    /// Removes the Otaq-only entries when the tool is disconnected (hook trust, rules, plugins, skills); folder
    /// trust stays on every tool (d0086). Claude Code and Copilot have no Otaq-only entries (an empty report).
    fn remove_setup(&self) -> SetupReport;

    /// Whether a Connected tool's one-time setup is missing from its config (cheap: file reads, no process), so the
    /// next check runs [`Self::set_up_tool`] again. Codex: Otaq's plugin isn't installed from this plugin folder,
    /// one of its hooks has no recorded trust, or Codex's installed copy of the plugin has other skills than this
    /// build's. The others: never.
    fn setup_needed(&self) -> bool {
        false
    }

    // 4. Signals (ADP-02, ADP-03).

    /// Turns one hook (`otaq hook --tool <tool> <event>`, the event name as text, the JSON from stdin) into
    /// Otaq's events: none, one or several. An unknown name or shape gives [`ToolEvent::Unrecognised`] and is
    /// logged raw at debug level (ADP-11). May read the session's own files through `context`.
    /// - Claude Code: `Notification`, `Stop`, `StopFailure`, `UserPromptSubmit`, `SessionStart` (SDD §11.4), and
    ///   `Status`, the status line's model sent by `otaq statusline`.
    /// - Codex: `SessionStart` (→ tool id known), `PermissionRequest`, `Stop`, `Interrupt`, `UserPromptSubmit`.
    /// - Copilot: its camelCase names and fields where they differ (`sessionId`); `errorOccurred` triggers a
    ///   read of the latest `session.error` in the session's `events.jsonl`; `permissionRequest` is ignored.
    /// - OpenCode: dotted plugin event names (`permission.asked`, `form.created`,
    ///   `session.execution.succeeded`, `session.retry.scheduled`, `session.usage.updated`…), de-duplicated by
    ///   their `id`.
    fn map_hook(&self, event: &str, payload: &Value, context: SignalContext<'_>) -> Vec<ToolEvent>;

    /// A file the service watches while the agent runs, from its tool id: Codex's session file (failed turns,
    /// limits, tokens and windows that no hook reports). `None` for Claude Code, Copilot and OpenCode, whose
    /// signals all come through hooks.
    fn watched_file(&self, tool_id: &str, cwd: &Path) -> Option<PathBuf>;

    /// Turns lines newly added to [`Self::watched_file`] (whole lines only) into Otaq's events. Codex: a
    /// `task_complete` error → failed, or limit reached for `usage_limit_reached` / `usage_limit_exceeded`;
    /// `token_count` → limit windows (`rate_limits`). Nothing for the other tools.
    fn map_watched_lines(&self, lines: &str, context: SignalContext<'_>) -> Vec<ToolEvent>;

    // 5. Usage (USG-09, REC-02).

    /// Where the tokens of conversation `tool_id` in `cwd` come from. Claude Code: its transcript and helper
    /// agents' files. Codex: its session file (`token_count`; cached input is part of its input, so the reader
    /// subtracts it). Copilot: `session-state/<id>/events.jsonl` (`session.usage_record`). OpenCode: its
    /// plugin events ([`TokenSource::Events`]).
    fn token_source(&self, tool_id: &str, cwd: &Path) -> TokenSource;

    /// The last `limit` messages and actions of conversation `tool_id` ("Before the restart", REC-02); `None`
    /// when it can't be read. Claude Code: its transcript. Codex: its session file. Copilot: its
    /// `events.jsonl`. OpenCode: `opencode session export <id>`. May read files.
    fn last_entries(&self, tool_id: &str, cwd: &Path, limit: usize)
    -> Option<Vec<TranscriptEntry>>;

    /// Where the tool's usage windows come from. Claude Code: its status line ([`WindowsSource::Report`]).
    /// Codex and Copilot: their own files. OpenCode: not reported.
    fn windows_source(&self) -> WindowsSource;

    /// The windows in a report (see [`WindowsSource::Report`]); `None` when it has none (a Claude Code API-key
    /// user, or before the first response). Claude Code: `rate_limits.five_hour` (300 minutes) and
    /// `seven_day` (10,080 minutes). Codex could use it for its app-server's `account/rateLimits/read`.
    fn windows_from_report(&self, report: &Value) -> Option<Vec<LimitWindow>>;

    /// The key of the window a limit of `kind` belongs to, for the reset time (USG-04). Claude Code: session →
    /// `five_hour`, weekly → `seven_day`. Codex: `session` / `weekly` (its windows keyed by length). Copilot:
    /// `chat`.
    fn limit_window_key(&self, kind: LimitKind) -> Option<&'static str>;

    /// When a limit message says the limit resets, after `now` (Unix milliseconds): the reset time's fallback
    /// when no window gives it (USG-04). Claude Code: "You've hit your session limit · resets 3:45pm" → the next
    /// local 3:45 pm. Tools whose limit signal carries the reset itself ([`ToolEvent::LimitReached`]'s
    /// `resets_at`: Copilot's `resetDate`, a Codex limit error) answer `None`.
    fn limit_reset_from_text(&self, text: &str, now: i64) -> Option<i64>;

    // 6. Input quirks (ADP-06).

    /// How Otaq types into the tool. Claude Code and Copilot: Ctrl+E Ctrl+U, Enter at once, a multi-line draft
    /// clears. Codex: Ctrl+E Ctrl+U, Enter about 0.1 s after the text (its paste detection), only the current
    /// line of a multi-line draft clears. OpenCode: Ctrl+E Ctrl+U, Enter at once, only the current line clears.
    fn input(&self) -> InputQuirks;

    /// Whether a typed key while the tool shows a prompt of its own answers that prompt (Copilot: Esc at its
    /// permission prompt ends the turn without a hook, d0086), so Otaq checks the turn after it. Only Copilot.
    fn typed_key_answers_prompt(&self) -> bool {
        false
    }

    /// Whether a single key at the tool's permission prompt approves it, with no Enter and no signal after it until
    /// the turn goes on to its end or its next prompt (Codex's "y"), so the key itself makes the card Working. Only
    /// Codex.
    fn key_alone_approves_prompt(&self) -> bool {
        false
    }

    /// How to read the tool's permission dialog off its session's screen, for a tool that may ask several permissions
    /// at once and draw them one at a time (Codex): the screen says which of a session's open prompts is the one drawn
    /// ([`crate::signals::asks`]). `None`: the newest open prompt is taken as the one on screen.
    fn prompt_screen(&self) -> Option<&dyn PromptScreen> {
        None
    }

    /// Whether the tool may stop at a sign-in screen of its own when a session starts, before it sends any hook, though
    /// its status command says it is signed in (Codex's onboarding menu with an expired ChatGPT sign-in, decision
    /// 118): Otaq then reads such a session's screen until its first hook ([`crate::signals::sign_in_screen`]). Only
    /// Codex.
    fn has_sign_in_screen(&self) -> bool {
        false
    }

    /// Whether `screen` (a session's screen as text, [`crate::session::Sessions::visible_screen`]) is the tool's own
    /// sign-in screen ([`Self::has_sign_in_screen`]).
    fn shows_sign_in_screen(&self, _screen: &str) -> bool {
        false
    }

    /// Whether the tool may stop at a folder-trust prompt of its own when a session starts, before it sends any hook,
    /// though Otaq recorded the folder's trust (Claude Code's "Quick safety check", decision 142): Otaq then reads such
    /// a session's screen until its first hook ([`crate::signals::sign_in_screen`]). Only Claude Code.
    fn has_trust_prompt(&self) -> bool {
        false
    }

    /// Whether `screen` (a session's screen as text, [`crate::session::Sessions::visible_screen`]) is the tool's own
    /// folder-trust prompt ([`Self::has_trust_prompt`]).
    fn shows_trust_prompt(&self, _screen: &str) -> bool {
        false
    }

    // Turn ends and models (ADP-12, AGT-05).

    /// Whether the tool's sessions pass long text to `otaq` through a file (`--stdin-file`) instead of stdin: Codex
    /// sandboxes a command its `otaq` prefix rule doesn't match (a heredoc, a pipe, a redirect), and a sandboxed
    /// command can't reach the service (fixes-before-0-3, piece 1). Its prime then names the file. Only Codex.
    fn long_text_through_file(&self) -> bool {
        false
    }

    /// Whether the tool's sessions in a several-repo room run git in a sandbox that writes only the room and each
    /// worktree's own git folders ([`Self::add_repo_git_folders`]), never a checkout's `.git` folder: every commit
    /// there prints git's harmless `packed-refs.lock` error, which their prime then explains
    /// ([`crate::prime::SANDBOXED_GIT_NOTE`]). Only Codex.
    fn sandboxed_room_git(&self) -> bool {
        false
    }

    /// Whether the tool's turn end says what the turn left running (Claude Code's `background_tasks`). When not
    /// (Codex, Copilot, OpenCode), Otaq checks the agent's process tree (ADP-12).
    fn turn_end_reports_background(&self) -> bool {
        true
    }

    /// The programs the tool starts for itself while it runs, by file name without `.exe` (Codex's
    /// `codex-code-mode-host`, started during its first turn): never work its turn left running, whenever they start.
    /// Helpers already running when a turn starts are recognised without this; a helper the tool first starts
    /// mid-turn would otherwise keep the card Working in background while the tool sits idle at its prompt.
    fn own_helper_programs(&self) -> &'static [&'static str] {
        &[]
    }

    /// Whether the tool quietly runs another model when it refuses the one asked for (AGT-05: Copilot, OpenCode),
    /// so "asked for X, ran on Y" is read from the model that ran. Claude Code and Codex refuse instead.
    fn swaps_refused_model(&self) -> bool {
        false
    }

    /// The tool's own documented effort / reasoning levels (AGM-01, d0108: "the word effort is left to the tools'
    /// own setting"), passed by [`Self::launch`] with [`LaunchRequest::effort`]; empty for a tool without one, which
    /// gets no Effort field. Each adapter names the flag or config key and where it is documented.
    fn effort_levels(&self) -> &'static [&'static str] {
        &[]
    }

    // 7. Skills (ADP-05).

    /// A skill as the agent's tool names it in typed text. Otaq's own skill, named `otaq:commit` ([`is_own_skill`]),
    /// comes from Otaq's plugin, under its namespace: `/otaq:commit` (Claude Code), `$otaq:commit` (Codex); Copilot
    /// and OpenCode run the prefixed copy ([`crate::skills::prefixed`], decisions 072, 092), `/otaq:otaq-commit` and
    /// `otaq-commit`. A bare name is always the user's own skill is one the tool finds itself, by its own name:
    /// `/team-validate`, `$team-validate`, `team-validate`. Otaq never copies or renames a skill ([`crate::skills`]).
    fn skill_reference(&self, skill: &str) -> String;

    /// A skill as typed into a session to run it: the start of a first prompt or a hand-off line, with the usual text
    /// after it. The [`Self::skill_reference`] itself, except on OpenCode, which has no typed command for a skill: its
    /// model loads one with its skill tool when it decides to, and a bare name was mostly ignored (hands-on check,
    /// 2026-11-06), so OpenCode's is an instruction naming the skill. Prime, the flow editor and the warnings name a
    /// skill by [`Self::skill_reference`].
    fn skill_prompt(&self, skill: &str) -> String {
        self.skill_reference(skill)
    }

    // Model families (AGT-02, d0086).

    /// Where the tool's "newest in a family" choices take their families and release dates from
    /// ([`catalog`]); `None` when the tool has none: Claude Code (its aliases already follow), Copilot (Auto).
    /// - Codex: [`catalog::FamilySource::ModelsDev`] `openai` (its ids are models.dev's `openai` ids exactly).
    /// - OpenCode: [`catalog::FamilySource::ListCarriesFamily`] with the models.dev fallback.
    fn family_source(&self) -> Option<catalog::FamilySource> {
        None
    }
}

/// Every adapter, built once at service start. Cheap to clone.
#[derive(Clone)]
pub struct Adapters {
    /// The installed app's shipped skills (`<plugin>/skills`); `None` when Otaq's plugin wasn't found.
    shipped_skills: Option<PathBuf>,
    claude: Arc<claude::ClaudeCode>,
    codex: Arc<codex::Codex>,
    copilot: Arc<copilot::Copilot>,
    opencode: Arc<opencode::OpenCode>,
}

impl Adapters {
    /// Claude Code's adapter, and the other three tools' on `tools`.
    pub fn new(claude: claude::ClaudeCode, tools: ToolContext) -> Self {
        Self {
            shipped_skills: tools.launch.as_ref().map(LaunchContext::shipped_skills),
            claude: Arc::new(claude),
            codex: Arc::new(codex::Codex::new(tools.clone())),
            copilot: Arc::new(copilot::Copilot::new(tools.clone())),
            opencode: Arc::new(opencode::OpenCode::new(tools)),
        }
    }

    /// Adapters that launch with `launch` and read none of the tools' own files (no PATH, no config folders),
    /// for parts of the service built on their own (tests).
    pub fn launching_only(launch: Option<LaunchContext>, data: crate::data_dir::DataDir) -> Self {
        let tools = ToolContext {
            launch: launch.clone(),
            path: OsString::new(),
            home: None,
            data: data.clone(),
            own_data: false,
        };
        Self::new(
            claude::ClaudeCode::new(claude::ClaudeContext {
                launch,
                check: crate::tools::CheckEnv {
                    path: OsString::new(),
                    claude_config_dir: None,
                    managed_settings_dir: PathBuf::new(),
                },
                data,
                trust: None,
            }),
            tools,
        )
    }

    /// Adapters with each tool's own home given, none read from the environment (tests in scratch homes).
    #[cfg(test)]
    pub(crate) fn of(
        claude: claude::ClaudeCode,
        codex: codex::Codex,
        copilot: copilot::Copilot,
        opencode: opencode::OpenCode,
    ) -> Self {
        Self {
            shipped_skills: None,
            claude: Arc::new(claude),
            codex: Arc::new(codex),
            copilot: Arc::new(copilot),
            opencode: Arc::new(opencode),
        }
    }

    /// Where the shipped skills are read from to show what an agent reads: the installed app's bundle.
    pub fn shipped_skills(&self) -> Option<&Path> {
        self.shipped_skills.as_deref()
    }

    /// The adapter of `tool`.
    pub fn get(&self, tool: Tool) -> &dyn AgentTool {
        match tool {
            Tool::Claude => self.claude.as_ref(),
            Tool::Codex => self.codex.as_ref(),
            Tool::Copilot => self.copilot.as_ref(),
            Tool::OpenCode => self.opencode.as_ref(),
        }
    }

    /// The adapter a new session runs on when no named agent names a tool (none exist yet; M22's sessions without
    /// a tool in tests): Claude Code. New sessions always launch on their resolved agent's tool.
    pub fn for_new_session(&self) -> &dyn AgentTool {
        self.claude.as_ref()
    }

    /// The adapter of a session's `tool`; a session with none (a stand-in in tests) types as a new session's
    /// tool would.
    pub fn of_session(&self, tool: Option<Tool>) -> &dyn AgentTool {
        tool.map_or_else(|| self.for_new_session(), |tool| self.get(tool))
    }

    /// Why a launch on `tool` (`None`: a new session's tool) can't be built at all ([`AgentTool::unavailable`]).
    pub fn unavailable(&self, tool: Option<Tool>) -> Result<(), LaunchError> {
        let adapter = tool.map_or_else(|| self.for_new_session(), |tool| self.get(tool));
        adapter.unavailable().map_or(Ok(()), Err)
    }

    /// Builds the launch of `request` on `tool` (a resume: the tool the conversation ran on), or on
    /// [`Self::for_new_session`] for a new conversation.
    pub fn launch(
        &self,
        tool: Option<Tool>,
        request: &LaunchRequest,
    ) -> Result<Launched, LaunchError> {
        let adapter = tool.map_or_else(|| self.for_new_session(), |tool| self.get(tool));
        let plan = adapter.launch(request)?;
        let (tool_session_id, prepare) = match &plan.tool_id {
            ToolIdMode::ChosenUpFront(id) => (Some(id.clone()), None),
            // The session runs the step before the program (OpenCode creates its conversation this way).
            ToolIdMode::CreatedBeforeLaunch { id, step } => (Some(id.clone()), Some(step.clone())),
            // Stored once the tool reports it.
            ToolIdMode::CapturedAfterStart => (None, None),
        };
        Ok(Launched {
            tool: adapter.tool(),
            tool_session_id,
            model: request.model.clone(),
            prepare,
            plan,
            theme: request.theme,
        })
    }

    /// Adds a several-repo room's MCP servers to `launched` on its own tool ([`AgentTool::add_repo_servers`]); no
    /// servers leave it as it was.
    pub fn add_repo_servers(
        &self,
        launched: &mut Launched,
        servers: &[crate::repos::config::RepoServer],
    ) {
        if !servers.is_empty() {
            self.get(launched.tool)
                .add_repo_servers(&mut launched.plan, servers);
        }
    }

    /// Lets a several-repo room's session write its repos' git folders on its own tool
    /// ([`AgentTool::add_repo_git_folders`]); no folders leave it as it was.
    pub fn add_repo_git_folders(&self, launched: &mut Launched, folders: &[PathBuf]) {
        if !folders.is_empty() {
            self.get(launched.tool)
                .add_repo_git_folders(&mut launched.plan, folders);
        }
    }
}

/// A launch ready to spawn, with what the session stores (ADP-04): the tool, its id (empty until a tool that
/// reports it after start does) and the model as launched, and the step the session runs before the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launched {
    pub tool: Tool,
    pub tool_session_id: Option<String>,
    pub model: Option<String>,
    /// [`ToolIdMode::CreatedBeforeLaunch`]'s step, for [`crate::session::Sessions::prepared`].
    pub prepare: Option<PrepareStep>,
    pub plan: LaunchPlan,
    /// The launch's theme, for the session ([`crate::session::SpawnSpec::theme`]): what the tool was told and
    /// what its terminal tells it agree.
    pub theme: Theme,
}

/// What the adapters' tests share: a tool context on a test PATH, and a stand-in program on it that prints what a
/// tool's `--version` would (never the tool itself).
#[cfg(test)]
mod test_support {
    use std::path::Path;

    use super::ToolContext;
    use crate::repos::room::{Room, RoomRepo};

    /// A room without a home in `dir` (`room/backend`, `room/frontend`), each repo with a `db` server in every tool's
    /// own file; backend also has `stripe`, switched off in its settings, frontend `docs`, reached at a URL (tuq 140).
    pub fn two_repo_room(dir: &Path) -> Room {
        let root = dir.join("room");
        let write = |path: std::path::PathBuf, text: String| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let repos = ["backend", "frontend"]
            .into_iter()
            .map(|name| {
                let folder = root.join(name);
                let extra = if name == "backend" {
                    (
                        r#""stripe": {"command": "stripe", "args": ["mcp"]}"#,
                        "[mcp_servers.stripe]\ncommand = \"stripe\"\n",
                        r#""stripe": {"type": "local", "command": ["stripe", "mcp"]}"#,
                    )
                } else {
                    (
                        r#""docs": {"type": "http", "url": "https://docs.example/mcp"}"#,
                        "[mcp_servers.docs]\nurl = \"https://docs.example/mcp\"\n",
                        r#""docs": {"type": "remote", "url": "https://docs.example/mcp"}"#,
                    )
                };
                write(
                    folder.join(".mcp.json"),
                    format!(
                        r#"{{"mcpServers": {{"db": {{"command": "node", "args": ["tools/db-server.js", "{name}"], "env": {{"DB": "{name}"}}}}, {}}}}}"#,
                        extra.0
                    ),
                );
                write(
                    folder.join(".codex").join("config.toml"),
                    format!(
                        "[mcp_servers.db]\ncommand = \"node\"\nargs = [\"tools/db-server.js\", \"{name}\"]\n{}",
                        extra.1
                    ),
                );
                write(
                    folder.join("opencode.json"),
                    format!(
                        r#"{{"mcp": {{"db": {{"type": "local", "command": ["node", "tools/db-server.js", "{name}"]}}, {}}}}}"#,
                        extra.2
                    ),
                );
                let mut repo = crate::repos::Repo::unsaved("p", folder.display().to_string(), "main");
                repo.id = format!("r-{name}");
                repo.name = name.to_owned();
                if name == "backend" {
                    repo.mcp_off_json = r#"["stripe"]"#.to_owned();
                }
                RoomRepo {
                    repo,
                    worktree: folder,
                    row: None,
                }
            })
            .collect();
        Room { root, repos }
    }

    /// [`two_repo_room`] with backend alone: a one-repo room, whose root is the repo.
    pub fn one_repo_room(dir: &Path) -> Room {
        let mut room = two_repo_room(dir);
        room.repos.truncate(1);
        room.root = room.repos[0].worktree.clone();
        room
    }

    /// The servers `tool` gets in `room`, every repo trusted.
    pub fn servers(tool: super::Tool, room: &Room) -> Vec<crate::repos::config::RepoServer> {
        crate::repos::config::room_servers(tool, room, |_| true)
    }

    /// A context whose PATH is `bin` only, with `home` as the home folder.
    pub fn context(bin: &Path, home: Option<&Path>) -> ToolContext {
        ToolContext {
            launch: None,
            path: bin.as_os_str().to_owned(),
            home: home.map(Path::to_path_buf),
            data: crate::data_dir::DataDir::new(bin.join("data")),
            own_data: false,
        }
    }

    /// An executable `name` in `bin` that prints `stdout` and exits 0. Unix only: an `sh` script, which Windows
    /// can't start by name (Q598).
    #[cfg(unix)]
    pub fn stand_in(bin: &Path, name: &str, stdout: &str) {
        use std::os::unix::fs::PermissionsExt;
        let file = bin.join(name);
        std::fs::write(&file, format!("#!/bin/sh\nprintf '%s' '{stdout}'\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Two launches of the same request but its first prompt: they differ only in the prompt (the last argument)
    /// and in an id chosen up front (`--session-id <id>`, `--session <id>`), never in a flag or the environment
    /// (d0011).
    pub fn only_the_prompt_differs(a: &super::LaunchPlan, b: &super::LaunchPlan) {
        assert_eq!(a.program, b.program);
        assert_eq!(a.env, b.env);
        assert_eq!(a.args.len(), b.args.len(), "{:?} / {:?}", a.args, b.args);
        let last = a.args.len() - 1;
        for (n, (x, y)) in a.args.iter().zip(&b.args).enumerate() {
            let chosen_id = n > 0 && matches!(a.args[n - 1].as_str(), "--session-id" | "--session");
            assert!(
                x == y || n == last || chosen_id,
                "{x} / {y} in {:?}",
                b.args
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The four tools, stored by their command names, in d0086's order.
    #[test]
    fn tools_store_and_parse_by_name() {
        assert_eq!(
            Tool::ALL,
            &[Tool::Claude, Tool::Codex, Tool::Copilot, Tool::OpenCode]
        );
        for (tool, name) in Tool::ALL
            .iter()
            .zip(["claude", "codex", "copilot", "opencode"])
        {
            assert_eq!(tool.as_str(), name);
            assert_eq!(name.parse::<Tool>().unwrap(), *tool);
            assert_eq!(serde_json::to_string(tool).unwrap(), format!("\"{name}\""));
            assert_eq!(tool.command_name(), name);
        }
        assert!("cursor".parse::<Tool>().is_err());
        assert!("OpenCode".parse::<Tool>().is_err());
    }

    /// Every adapter is the registry's for its tool, says the same names as [`Tool`], and never clears a line with
    /// Ctrl+C (ADP-06).
    #[test]
    fn the_registry_has_every_tool_and_no_tool_types_ctrl_c() {
        let home = tempfile::tempdir().unwrap();
        let adapters = Adapters::launching_only(None, crate::data_dir::DataDir::new(home.path()));
        for &tool in Tool::ALL {
            let adapter = adapters.get(tool);
            assert_eq!(adapter.tool(), tool);
            assert_eq!(adapter.display_name(), tool.display_name());
            assert_eq!(adapter.short_name(), tool.short_name());
            assert_eq!(adapter.command_name(), tool.command_name());
            assert_eq!(
                adapter.resume_hint("3be94c10"),
                tool.resume_hint("3be94c10")
            );
            assert_eq!(adapter.swaps_refused_model(), tool.swaps_refused_model());
            assert_eq!(adapter.effort_levels(), tool.effort_levels());
            let quirks = adapter.input();
            assert!(!quirks.clear_line.contains(&0x03), "{tool} types Ctrl+C");
            assert_eq!(quirks.clear_line, b"\x05\x15", "{tool}");
        }
    }

    /// OpenCode's launch (T-0354) needs Otaq's plugin folder; its one-off question doesn't (T-0355).
    #[test]
    fn opencode_launches_need_the_plugin_folder() {
        let home = tempfile::tempdir().unwrap();
        let adapters = Adapters::launching_only(None, crate::data_dir::DataDir::new(home.path()));
        let question = OneOffRequest {
            cwd: "/r".into(),
            prompt: "Suggest".into(),
            model: None,
        };
        assert!(adapters.unavailable(Some(Tool::OpenCode)).is_err());
        assert!(adapters.get(Tool::OpenCode).one_off(&question).is_ok());
    }

    /// A tool whose conversation is made before launch (OpenCode): the session stores the id like a chosen one
    /// and gets the step to run first; a tool without a step launches as before (ADP-04).
    #[test]
    fn a_step_before_launch_goes_with_the_launch() {
        let home = tempfile::tempdir().unwrap();
        let data = crate::data_dir::DataDir::new(home.path());
        let launch = LaunchContext {
            bin_dir: "/opt/cb/bin".into(),
            plugin_dir: "/opt/cb/plugin".into(),
            path: OsString::new(),
            claude: claude::ClaudeLaunch {
                program: vec![Tool::Claude.command_name().into()],
                config_dir: None,
            },
        };
        let adapters = Adapters::launching_only(Some(launch), data);
        let request = LaunchRequest {
            role: LaunchRole::TicketAgent,
            cwd: "/wt/SHOP-50".into(),
            project: "SHOP".into(),
            ticket: Some("SHOP-50".parse().unwrap()),
            port: 4012,
            first_prompt: Some(FirstPrompt::Skill {
                name: WORK_TICKET_SKILL.into(),
                message: None,
            }),
            resume: None,
            model: None,
            title: None,
            effort: None,
            theme: crate::board::settings::Theme::OtaqDark,
        };
        let launched = adapters.launch(Some(Tool::OpenCode), &request).unwrap();
        let ToolIdMode::CreatedBeforeLaunch { id, step } = &launched.plan.tool_id else {
            panic!("{:?}", launched.plan.tool_id)
        };
        assert_eq!(launched.tool_session_id.as_ref(), Some(id));
        assert_eq!(launched.prepare.as_ref(), Some(step));
        let claude = adapters.launch(Some(Tool::Claude), &request).unwrap();
        assert_eq!(claude.prepare, None);
        assert!(claude.tool_session_id.is_some());
    }

    /// d0117 point 4: each tool with a light/dark setting is told the theme's kind for this session only (Claude
    /// Code: `theme` in Otaq's settings file in the data folder; OpenCode: its theme mode in the launch's
    /// environment); Codex and Copilot have none, so their launches don't change. No launch names the user's own
    /// tool config folders.
    #[test]
    fn each_tool_is_told_the_themes_kind_for_this_session_only() {
        let home = tempfile::tempdir().unwrap();
        let data = crate::data_dir::DataDir::new(home.path().join("data"));
        // Copilot's launch needs its plugin's manifest in place.
        let plugin = home.path().join("plugin");
        let manifest = plugin.join("copilot").join(".claude-plugin");
        std::fs::create_dir_all(&manifest).unwrap();
        std::fs::write(manifest.join("plugin.json"), "{}").unwrap();
        let launch = LaunchContext {
            bin_dir: "/opt/cb/bin".into(),
            plugin_dir: plugin,
            path: OsString::new(),
            claude: claude::ClaudeLaunch {
                program: vec![Tool::Claude.command_name().into()],
                config_dir: None,
            },
        };
        let adapters = Adapters::launching_only(Some(launch), data);
        let plan = |tool: Tool, theme: Theme| {
            let request = LaunchRequest {
                role: LaunchRole::TicketAgent,
                cwd: "/wt/SHOP-18".into(),
                project: "SHOP".into(),
                ticket: Some("SHOP-18".parse().unwrap()),
                port: 4012,
                first_prompt: None,
                resume: Some("ses_c1".into()),
                model: None,
                title: None,
                effort: None,
                theme,
            };
            adapters.launch(Some(tool), &request).unwrap().plan
        };
        let env = |plan: &LaunchPlan, name: &str| {
            plan.env
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
        };
        for (theme, word) in [(Theme::OtaqLight, "light"), (Theme::RosePine, "dark")] {
            let claude = plan(Tool::Claude, theme);
            let at = claude.args.iter().position(|a| a == "--settings").unwrap();
            let file = Path::new(&claude.args[at + 1]);
            assert!(
                file.starts_with(home.path().join("data")),
                "{}",
                file.display()
            );
            assert!(
                file.ends_with(format!("SHOP-18.{word}.settings.json")),
                "{}",
                file.display()
            );
            let written: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            assert_eq!(written["theme"], word);

            let opencode = plan(Tool::OpenCode, theme);
            let cli: Value =
                serde_json::from_str(&env(&opencode, "OPENCODE_CLI_CONFIG_CONTENT").unwrap())
                    .unwrap();
            assert_eq!(cli, serde_json::json!({ "theme": { "mode": word } }));
            assert!(env(&opencode, "OPENCODE_CONFIG_DIR").is_none());

            for tool in Tool::ALL {
                let plan = plan(*tool, theme);
                for value in plan.args.iter().chain(plan.env.iter().map(|(_, v)| v)) {
                    for user in ["/.claude", "/.codex", "/.copilot", "/.config/opencode"] {
                        assert!(!value.contains(user), "{tool:?}: {value}");
                    }
                }
            }
        }
        for tool in [Tool::Codex, Tool::Copilot] {
            assert_eq!(
                plan(tool, Theme::OtaqLight),
                plan(tool, Theme::OtaqDark),
                "{tool:?}: no setting; covered by COLORFGBG and the colour answers"
            );
        }
    }

    /// A new session runs on Claude Code; what the launch returns is what the session stores (ADP-04).
    #[test]
    fn the_registry_launches_and_says_what_to_store() {
        let home = tempfile::tempdir().unwrap();
        let data = crate::data_dir::DataDir::new(home.path());
        let request = LaunchRequest {
            role: LaunchRole::TicketAgent,
            cwd: "/wt/SHOP-18".into(),
            project: "SHOP".into(),
            ticket: Some("SHOP-18".parse().unwrap()),
            port: 4012,
            first_prompt: Some(FirstPrompt::Skill {
                name: WORK_TICKET_SKILL.into(),
                message: None,
            }),
            resume: Some("c-1".into()),
            model: Some("opus".into()),
            title: None,
            effort: None,
            theme: crate::board::settings::Theme::OtaqDark,
        };

        let none = Adapters::launching_only(None, data.clone());
        assert!(none.unavailable(None).is_err());
        assert!(none.launch(None, &request).is_err());

        let launch = LaunchContext {
            bin_dir: "/opt/cb/bin".into(),
            plugin_dir: "/opt/cb/plugin".into(),
            path: OsString::new(),
            claude: claude::ClaudeLaunch {
                program: vec![Tool::Claude.command_name().into()],
                config_dir: None,
            },
        };
        let adapters = Adapters::launching_only(Some(launch), data);
        assert_eq!(adapters.unavailable(Some(Tool::Claude)), Ok(()));
        assert_eq!(adapters.for_new_session().tool(), Tool::Claude);
        assert_eq!(adapters.of_session(None).tool(), Tool::Claude);
        let launched = adapters.launch(Some(Tool::Claude), &request).unwrap();
        assert_eq!(launched.tool, Tool::Claude);
        assert_eq!(launched.tool_session_id.as_deref(), Some("c-1"));
        assert_eq!(launched.model.as_deref(), Some("opus"));
        assert_eq!(
            launched.plan.tool_id,
            ToolIdMode::ChosenUpFront("c-1".into())
        );
    }

    #[test]
    fn tool_names_without_the_registry() {
        assert_eq!(Tool::Claude.short_name(), "Claude");
        assert_eq!(Tool::Claude.display_name(), "Claude Code");
        assert_eq!(Tool::Claude.command_name(), "claude");
        assert_eq!(Tool::Copilot.display_name(), "GitHub Copilot");
        assert_eq!(Tool::Copilot.short_name(), "Copilot");
        assert_eq!(Tool::Codex.resume_hint("019a"), "codex resume 019a");
        assert_eq!(Tool::Copilot.resume_hint("5f1c"), "copilot --resume 5f1c");
        assert_eq!(
            Tool::OpenCode.resume_hint("ses_1"),
            "opencode --session ses_1"
        );
        assert_eq!(
            Tool::Claude.resume_hint("3be94c10"),
            "claude --resume 3be94c10"
        );
    }
}
