//! The GitHub Copilot adapter (ADP-08; d0086, d0088). Each group of the interface lives in its own file, so the
//! lane tickets never edit the same lines:
//! - [`detect`]: found on PATH, the version and "update needed" before 1.0.98 (T-0347), signed in and Sign in…
//!   (T-0353);
//! - [`launch`]: launch and resume, the resume check, the conversation-not-found text (T-0352); [`hooks`]: its
//!   hooks file's events (T-0352); [`events_file`]: its `events.jsonl` (errors, the model that ran, "Before the
//!   restart"; T-0352); [`usage`]: tokens and the monthly window (T-0352);
//! - [`models`]: its model list and Auto tiers (T-0353); [`trust`]: folder trust, its only setup (T-0353);
//!   [`oneoff`]: "Ask the agent" (T-0353); [`permissions`]: the permission warning (T-0353).
//!
//! The names, the input quirks and the skills are here (T-0347).

pub mod detect;
pub mod events_file;
pub mod hooks;
pub mod launch;
pub mod models;
pub mod oneoff;
pub mod permissions;
mod plugins;
pub mod repo_config;
pub mod trust;
pub mod usage;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::{
    AgentTool, BoxFuture, Detection, InputQuirks, LaunchError, LaunchPlan, LaunchRequest,
    ModelList, ModelListError, OneOffCommand, OneOffLine, OneOffRequest, Os, SetupEntry,
    SetupOutcome, SetupReport, SignalContext, TokenSource, Tool, ToolContext, ToolEvent,
    TranscriptEntry, WindowsSource,
};
use crate::agent_tools::events::LimitWindow;

use crate::usage::limit::LimitKind;
pub use plugins::plugin_skills;

/// A skill as the tool calls it ([`launch::skill_reference`]).
pub(super) fn skill_reference(skill: &str) -> String {
    launch::skill_reference(skill)
}

/// The name shown to people.
pub(super) const DISPLAY_NAME: &str = "GitHub Copilot";

/// Copilot's reasoning effort levels (AGM-01): its `--reasoning-effort <level>` flag, "Set the reasoning effort level
/// [possible values: none, minimal, low, medium, high, xhigh, max]" (`copilot --help`, GitHub Copilot CLI 1.0.98,
/// read with a throwaway HOME).
pub(super) const EFFORT_LEVELS: &[&str] =
    &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The short name used in sentences ("Copilot's saved conversation").
pub(super) const SHORT_NAME: &str = "Copilot";

/// The command name.
pub(super) const COMMAND_NAME: &str = "copilot";

/// On every Copilot command Otaq runs, `--version` included: Copilot never updates itself under Otaq (it was seen
/// going from 1.0.109 to 1.0.112 during sessions). Without it Copilot's launcher downloads a newer package into its
/// `pkg` cache and runs the newest one there; with it, it runs the version bundled in the executable launched. It
/// goes before a subcommand (`copilot --no-auto-update login`; after one, 1.0.112 says "unexpected argument", as it
/// does for any flag it doesn't know). Every version Otaq runs ([`detect::OLDEST`], 1.0.98) takes it: its help
/// describes it since 1.0.85 (Copilot's changelog) and 1.0.98's launcher reads it; checked by hand with 1.0.109 and
/// 1.0.112. Detect asks `copilot --no-auto-update --version` too, so the version it checks is the one launched.
pub(super) const NO_AUTO_UPDATE: &str = "--no-auto-update";

/// Ctrl+E (end of line) then Ctrl+U (delete to the start of the line); it clears a multi-line draft too. Never
/// Ctrl+C: it arms Copilot's exit (ADP-06).
const CLEAR_LINE: &[u8] = b"\x05\x15";

/// How Copilot is installed (the same npm package on every OS; Homebrew's is older than Otaq can run).
const INSTALL: &str = "npm install -g @github/copilot";

/// Where Copilot finds things on this machine.
#[derive(Debug, Clone)]
pub struct CopilotContext {
    pub tool: ToolContext,
    /// Copilot's home folder: `$COPILOT_HOME`, else `~/.copilot`; `None` without a home folder (tests).
    pub copilot_home: Option<PathBuf>,
}

impl CopilotContext {
    pub fn new(tool: ToolContext) -> Self {
        let copilot_home = tool
            .home
            .as_deref()
            .map(|home| copilot_home(home, &super::process_var));
        Self { tool, copilot_home }
    }
}

/// Copilot's home folder under `home`: `$COPILOT_HOME` (read with `var`; empty is unset), else `~/.copilot`.
pub fn copilot_home(home: &Path, var: super::EnvVar<'_>) -> PathBuf {
    var("COPILOT_HOME")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| home.join(".copilot"), PathBuf::from)
}

/// Copilot's personal skills folder: `skills` in its home ([`copilot_home`]).
pub fn skills_folder(home: &Path, var: super::EnvVar<'_>) -> PathBuf {
    copilot_home(home, var).join("skills")
}

/// The personal skills folders Copilot reads (S6): its home's ([`skills_folder`]) and the shared
/// `~/.agents/skills`; not `~/.claude/skills`.
pub fn personal_skill_folders(home: &Path, var: super::EnvVar<'_>) -> Vec<PathBuf> {
    vec![
        skills_folder(home, var),
        home.join(".agents").join("skills"),
    ]
}

/// Whether tuq's install names its skills with the prefix in their own name, `tuq-product-spec` (tuq decision
/// 105), and whether it is a plugin (else stamped folders in the tool's personal skills folder, decision 100):
/// tuq's Copilot plugin names each skill `tuq-<name>` (`/tuq:tuq-product-spec`), so a repository's own `product-spec` can't hide it.
pub const TUQ_PREFIXED: bool = true;
/// See [`TUQ_PREFIXED`].
pub const TUQ_AS_PLUGIN: bool = true;

/// Whether Copilot loads a `SKILL.md` that starts with a UTF-8 byte order mark. Not checked
/// yet, so counted as loaded.
pub const READS_SKILL_WITH_BOM: bool = true;

/// GitHub Copilot's built-in commands that do work a stage could want, so a flow could take them for skills: `/review`,
/// `/init` and `/plan`, from its CLI command reference (docs.github.com/en/copilot/reference/cli-command-reference). A
/// stage can't name one as its skill (it isn't a skill file the tool loads). This is what GitHub Copilot had when the
/// list was written (2026-11); its other commands (model, clear, …) do no work a stage would want.
pub const BUILT_IN_COMMANDS: &[&str] = &["review", "init", "plan"];

/// The project's skills folders Copilot reads in its worktree: `.claude/skills`, `.agents/skills`, `.github/skills`.
pub const PROJECT_SKILL_FOLDERS: &[&[&str]] = &[
    &[".claude", "skills"],
    &[".agents", "skills"],
    &[".github", "skills"],
];

/// What a running GitHub Copilot session sets on the commands it runs (1.0.105), dropped by the service at start
/// ([`crate::agent_tools::parent_session_vars`]): `COPILOT_AGENT_SESSION_ID` scopes MCP sign-ins to that session,
/// and a detached helper's `COPILOT_DETACHED_*` skip the end-of-session memory step and link a new session to its
/// parent. A new session still saves and resumes with them (checked by hand). The user's own `COPILOT_HOME` and
/// `COPILOT_MODEL` stay.
pub(super) const PARENT_SESSION_VARS: &[&str] = &[
    "COPILOT_CLI",
    "COPILOT_AGENT_SESSION_ID",
    "COPILOT_DETACHED_SESSION",
    "COPILOT_DETACHED_PARENT_SESSION_ID",
    "COPILOT_DETACHED_PARENT_ENGAGEMENT_ID",
    "COPILOT_RUN_APP",
];

/// The GitHub Copilot adapter.
#[derive(Debug, Clone)]
pub struct Copilot {
    context: CopilotContext,
}

impl Copilot {
    pub fn new(tool: ToolContext) -> Self {
        Self {
            context: CopilotContext::new(tool),
        }
    }

    pub fn with_context(context: CopilotContext) -> Self {
        Self { context }
    }

    pub fn context(&self) -> &CopilotContext {
        &self.context
    }
}

impl AgentTool for Copilot {
    fn tool(&self) -> Tool {
        Tool::Copilot
    }

    fn display_name(&self) -> &'static str {
        DISPLAY_NAME
    }

    fn short_name(&self) -> &'static str {
        SHORT_NAME
    }

    fn command_name(&self) -> &'static str {
        COMMAND_NAME
    }

    fn detect(&self) -> BoxFuture<'_, Detection> {
        Box::pin(detect::detect(&self.context))
    }

    fn login_command(&self) -> Option<Vec<String>> {
        detect::login_command(&self.context)
    }

    fn install_command(&self, _os: Os) -> &'static str {
        INSTALL
    }

    fn permission_warning(&self) -> Option<String> {
        permissions::warning(&self.context)
    }

    fn launch(&self, request: &LaunchRequest) -> Result<LaunchPlan, LaunchError> {
        launch::launch(&self.context, request)
    }

    fn add_repo_servers(
        &self,
        plan: &mut LaunchPlan,
        servers: &[crate::repos::config::RepoServer],
    ) {
        launch::add_repo_servers(&mut plan.args, servers);
    }

    fn unavailable(&self) -> Option<LaunchError> {
        launch::unavailable(&self.context)
    }

    fn can_resume(&self, tool_id: &str, cwd: &Path) -> bool {
        launch::can_resume(&self.context, tool_id, cwd)
    }

    /// Copilot refuses a bad argument before it makes `session-state/<id>/` (F-E2-1).
    fn checks_new_conversation(&self) -> bool {
        true
    }

    fn conversation_not_found(&self, output: &[u8]) -> bool {
        launch::conversation_not_found(output)
    }

    fn resume_note(&self, model: Option<&str>) -> Option<String> {
        launch::resume_note(model)
    }

    fn resume_hint(&self, tool_id: &str) -> String {
        launch::resume_hint(tool_id)
    }

    fn drop_retired_models(&self, list: &mut ModelList) {
        models::drop_retired(list);
    }

    fn list_models(&self) -> BoxFuture<'_, Result<ModelList, ModelListError>> {
        Box::pin(models::read_list(&self.context))
    }

    fn one_off(&self, request: &OneOffRequest) -> Result<OneOffCommand, LaunchError> {
        oneoff::command(&self.context, request)
    }

    fn one_off_line(&self, line: &str) -> Option<OneOffLine> {
        oneoff::read_line(line)
    }

    fn record_project(&self, repo: &Path) -> Option<SetupOutcome> {
        trust::record_project(&self.context, repo)
    }

    fn trusts_folder(&self, repo: &Path) -> Option<bool> {
        Some(trust::trusts_folder(&self.context, repo))
    }

    fn set_up_tool(&self) -> BoxFuture<'_, SetupReport> {
        Box::pin(std::future::ready(trust::set_up_tool()))
    }

    fn setup_entries(&self) -> Vec<SetupEntry> {
        trust::setup_entries()
    }

    fn remove_setup(&self) -> SetupReport {
        trust::remove_setup()
    }

    fn map_hook(&self, event: &str, payload: &Value, context: SignalContext<'_>) -> Vec<ToolEvent> {
        hooks::map_hook(&self.context, event, payload, context)
    }

    fn watched_file(&self, tool_id: &str, cwd: &Path) -> Option<PathBuf> {
        hooks::watched_file(tool_id, cwd)
    }

    fn map_watched_lines(&self, lines: &str, context: SignalContext<'_>) -> Vec<ToolEvent> {
        hooks::map_watched_lines(lines, context)
    }

    fn token_source(&self, tool_id: &str, cwd: &Path) -> TokenSource {
        usage::token_source(&self.context, tool_id, cwd)
    }

    fn last_entries(
        &self,
        tool_id: &str,
        cwd: &Path,
        limit: usize,
    ) -> Option<Vec<TranscriptEntry>> {
        events_file::last_entries(&self.context, tool_id, cwd, limit)
    }

    fn windows_source(&self) -> WindowsSource {
        usage::windows_source()
    }

    fn windows_from_report(&self, report: &Value) -> Option<Vec<LimitWindow>> {
        usage::windows_from_report(report)
    }

    fn limit_window_key(&self, kind: LimitKind) -> Option<&'static str> {
        usage::limit_window_key(kind)
    }

    fn limit_reset_from_text(&self, text: &str, now: i64) -> Option<i64> {
        usage::limit_reset_from_text(text, now)
    }

    fn input(&self) -> InputQuirks {
        InputQuirks {
            clear_line: CLEAR_LINE,
            after_text: b"",
            enter_delay: Duration::ZERO,
            before_enter: b"",
            multi_line_clearable: true,
            paste_line_over: None,
            command_before_paste: false,
        }
    }

    /// Esc at Copilot's permission prompt ends the turn without a hook (d0086).
    fn typed_key_answers_prompt(&self) -> bool {
        true
    }

    fn turn_end_reports_background(&self) -> bool {
        false
    }

    /// An unavailable `--model` starts on Auto instead (ADP-08).
    fn swaps_refused_model(&self) -> bool {
        true
    }

    fn effort_levels(&self) -> &'static [&'static str] {
        EFFORT_LEVELS
    }

    /// `/otaq:otaq-commit`, `/team-validate` ([`launch::skill_reference`]).
    fn skill_reference(&self, skill: &str) -> String {
        skill_reference(skill)
    }
}

#[cfg(test)]
mod tests;
