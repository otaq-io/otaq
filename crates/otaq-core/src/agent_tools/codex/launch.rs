//! Launch and resume (ADP-07, SES-03, ADP-04; d0086, d0088), the real interactive `codex` in the session's folder:
//!
//! ```text
//! OTAQ_TICKET=SHOP-18  PORT=<agent port>  PATH=<otaq bin dir>:<~/.tuq/bin>:$PATH
//! codex --no-daemon -c check_for_update_on_startup=false [-m <model>] "$otaq:work-ticket"
//! codex --no-daemon -c check_for_update_on_startup=false resume <id> [-m <model>] ["<prompt>"]
//! ```
//!
//! `--no-daemon` keeps the agent's commands under the session's own process (no shared background server, which
//! could own them, or be left behind); the `-c` override skips the update screen that would block the start. **No
//! approval, sandbox or bypass flag** (d0011): the user's own Codex settings apply; the pre-approvals of `otaq` and
//! tuq's commands and the hooks come from the one-time setup (T-0351). Otaq's own skills come from that same
//! installed plugin and the user's own (their tuq's too) are the ones Codex finds itself; Otaq never writes skills
//! into a worktree, so the first prompt only names one (`$otaq:work-ticket`). A several-repo room adds its repos' MCP
//! servers ([`add_repo_servers`]) and, as `--add-dir`, the git folders its worktrees commit through
//! ([`add_writable_folders`]), with git's automatic maintenance off in its environment ([`ROOM_GIT_CONFIG`]); a
//! one-repo launch has none of these.
//!
//! Codex can't take a chosen id: a new conversation's id is captured after start (its `SessionStart` hook, T-0350)
//! and the session's id stays empty until then; a resume names the stored id.

use std::path::{Path, PathBuf};

use super::{COMMAND_NAME, Codex, CodexContext};
use crate::agent_tools::{
    FirstPrompt, LaunchError, LaunchPlan, LaunchRequest, LaunchRole, ToolIdMode,
};
use crate::naming;

/// The flags of every launch, new or resumed: no background server, no update screen.
pub(super) const COMMON_FLAGS: [&str; 3] =
    ["--no-daemon", "-c", "check_for_update_on_startup=false"];

/// The subcommand that continues a conversation.
const RESUME: &str = "resume";

/// The model option.
const MODEL_FLAG: &str = "-m";

/// What Codex prints when `resume` names an id it has no session file for (`codex exec resume <id>`, 0.157.1:
/// "thread/resume failed: no rollout found for thread id <id>"). The TUI's text is checked by hand (T-0349).
const CONVERSATION_NOT_FOUND: &str = "no rollout found for thread id";

pub(super) fn launch(codex: &Codex, request: &LaunchRequest) -> Result<LaunchPlan, LaunchError> {
    let context = codex.context();
    let Some(launch) = &context.tool.launch else {
        return Err(launch_missing());
    };
    let prompt = request
        .first_prompt
        .as_ref()
        .map(|prompt| prompt_text(codex, prompt));
    let mut args: Vec<String> = COMMON_FLAGS.map(str::to_owned).to_vec();
    let tool_id = match &request.resume {
        Some(id) => {
            args.extend([RESUME.to_owned(), id.clone()]);
            ToolIdMode::ChosenUpFront(id.clone())
        }
        None => ToolIdMode::CapturedAfterStart,
    };
    if let Some(model) = &request.model {
        args.extend([MODEL_FLAG.to_owned(), model.clone()]);
    }
    if let Some(effort) = &request.effort {
        args.extend([
            "-c".to_owned(),
            format!("model_reasoning_effort=\"{effort}\""),
        ]);
    }
    match prompt {
        Some(prompt) => args.push(prompt),
        None if request.resume.is_none() => {
            return Err(LaunchError(
                "a new conversation needs a first prompt".to_owned(),
            ));
        }
        None => {}
    }
    let path = crate::tuq::launch_path(&launch.bin_dir, &launch.path)
        .to_string_lossy()
        .into_owned();
    Ok(LaunchPlan {
        program: COMMAND_NAME.to_owned(),
        args,
        cwd: request.cwd.clone(),
        env: environment(request, path)?,
        tool_id,
    })
}

/// A several-repo room's MCP servers (tuq 140, [`crate::repos::config`]) added to a launch's `args`, after the common
/// flags: `-c mcp_servers.<name>.<key>=<value>` for each key of the repo's own entry (as TOML values), then `-c
/// mcp_servers.<name>.cwd=<its repo's folder>` for one Codex starts, and `-c
/// mcp_servers.<name>.default_tools_approval_mode="approve"` unless the entry sets its own: without it Codex refused
/// the servers' tool calls ("requires approval, but approval policy is never", the probe, M1).
pub(super) fn add_repo_servers(
    args: &mut Vec<String>,
    servers: &[crate::repos::config::RepoServer],
) {
    use crate::repos::config::toml_value;
    if servers.is_empty() {
        return;
    }
    let bare = |k: &str| {
        !k.is_empty()
            && k.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    let mut overrides = Vec::new();
    for server in servers {
        let mut set = |key: &str, value: String| {
            overrides.extend([
                "-c".to_owned(),
                format!("mcp_servers.{}.{key}={value}", server.name),
            ]);
        };
        for (key, value) in &server.entry {
            if let Some(value) = toml_value(value).filter(|_| bare(key)) {
                set(key, value);
            }
        }
        if server.local {
            set(
                "cwd",
                toml_value(&server.folder.display().to_string().into()).expect("a string"),
            );
        }
        if !server.entry.contains_key(APPROVAL_MODE) {
            set(APPROVAL_MODE, "\"approve\"".to_owned());
        }
    }
    let at = if args.starts_with(&COMMON_FLAGS.map(str::to_owned)) {
        COMMON_FLAGS.len()
    } else {
        0
    };
    args.splice(at..at, overrides);
}

/// The option that adds a folder Codex's sandbox may write, beside the one the session starts in.
const ADD_DIR: &str = "--add-dir";

/// A several-repo room's git folders ([`crate::repos::room::git_write_folders`]) added to a launch's `args` as
/// `--add-dir <folder>` each, after the common flags (before `resume`, which keeps the top-level options). Codex's
/// sandbox writes only in the folder the session starts in (and the temporary ones), and a room's worktrees commit
/// through git folders in the user's checkouts: without these a `git -C backend commit` failed on `index.lock` and
/// asked for approval at every git write (Windows, 2026-11-28; `ideas/home-folders/codex-windows-probe.md`). A
/// one-repo worktree's commits run outside the sandbox through the setup's `git add` / `git commit` rules, which a
/// room's `git -C <repo> …` doesn't match, so a one-repo launch never gets these. Approval and sandbox settings stay
/// the user's (d0011): with a sandbox that writes nowhere, the added folders change nothing.
pub(super) fn add_writable_folders(args: &mut Vec<String>, folders: &[PathBuf]) {
    if folders.is_empty() {
        return;
    }
    let added: Vec<String> = folders
        .iter()
        .flat_map(|folder| [ADD_DIR.to_owned(), folder.display().to_string()])
        .collect();
    let at = if args.starts_with(&COMMON_FLAGS.map(str::to_owned)) {
        COMMON_FLAGS.len()
    } else {
        0
    };
    args.splice(at..at, added);
}

/// The git config a several-repo room's session runs its git commands with: no automatic maintenance. git 2.56's
/// `commit` (and `fetch`, `merge`, `rebase`) runs `git maintenance run --auto`, which once its thresholds are passed
/// (gc's 6700 loose objects, 50 packs) packs refs into the checkout's `.git/packed-refs` and writes `gc.pid` and
/// `gc.log` beside it, outside the folders [`add_writable_folders`] lets Codex write (adding the `.git` folder itself
/// would let the session write the checkout's config and hooks): in a large repo it would fail, and run again, at
/// every commit. `gc.auto=0` stops the older `gc --auto`, which does the same. These don't stop the one
/// `packed-refs.lock` line every commit prints there: that is the commit deleting its `AUTO_MERGE` ref
/// (`sequencer_post_commit_cleanup`, unconditional), and no setting skips it; the prime says it is harmless
/// ([`crate::prime::SANDBOXED_GIT_NOTE`]). Given as environment ([`crate::session::env::git_config_env`]), after any
/// `GIT_CONFIG_*` entries already there: the user's git config files stay as they are, and the user's own git, and
/// Otaq's, keep their maintenance.
pub(super) const ROOM_GIT_CONFIG: [(&str, &str); 2] =
    [("maintenance.auto", "false"), ("gc.auto", "0")];

/// Adds [`ROOM_GIT_CONFIG`] to a several-repo room's launch `env`.
pub(super) fn add_room_git_config(env: &mut Vec<(String, String)>) {
    env.extend(crate::session::env::git_config_env(&ROOM_GIT_CONFIG));
}

/// A server's approval mode for its tools (`auto`, `prompt`, `writes`, `approve`; the probe, M1).
const APPROVAL_MODE: &str = "default_tools_approval_mode";

/// The first prompt as typed: `$otaq:noyan <message>`, or the text.
fn prompt_text(codex: &Codex, prompt: &FirstPrompt) -> String {
    prompt.text(codex)
}

/// Otaq's variables for the role, as every tool gets them: a ticket's agent (and an answer or delivery session)
/// `OTAQ_TICKET`, `PORT` and PATH; a validator the ticket, PATH and its role, no `PORT`; a Project agent PATH and its
/// role.
fn environment(
    request: &LaunchRequest,
    path: String,
) -> Result<Vec<(String, String)>, LaunchError> {
    let ticket = || {
        request
            .ticket
            .as_ref()
            .map(ToString::to_string)
            .ok_or_else(|| LaunchError(format!("{:?} needs a ticket", request.role)))
    };
    Ok(match request.role {
        LaunchRole::TicketAgent | LaunchRole::Answer | LaunchRole::Delivery => vec![
            (naming::ticket_env_var(), ticket()?),
            ("PORT".to_owned(), request.port.to_string()),
            ("PATH".to_owned(), path),
        ],
        LaunchRole::Validator => vec![
            (naming::ticket_env_var(), ticket()?),
            ("PATH".to_owned(), path),
            (naming::role_env_var(), naming::ROLE_VALIDATOR.to_owned()),
        ],
        LaunchRole::ProjectAgent => vec![
            ("PATH".to_owned(), path),
            (
                naming::role_env_var(),
                naming::ROLE_PROJECT_AGENT.to_owned(),
            ),
        ],
    })
}

/// Why no launch can be built: Otaq's own folders (the `otaq` command for the agent's PATH, its plugin) weren't
/// found.
fn launch_missing() -> LaunchError {
    LaunchError(format!(
        "{}'s plugin wasn't found next to the {} command",
        naming::PRODUCT_NAME,
        naming::COMMAND_NAME
    ))
}

/// Otaq's folders not found, or its one-time setup not (or no longer) in Codex's home
/// ([`super::setup::launch_refusal`]: Codex would stop at "Hooks need review").
pub(super) fn unavailable(context: &CodexContext) -> Option<LaunchError> {
    if context.tool.launch.is_none() {
        return Some(launch_missing());
    }
    super::setup::launch_refusal(context)
}

/// Its session file is still in Codex's home folder (`sessions/YYYY/MM/DD/rollout-…-<id>.jsonl`), looked up
/// read-only; without a home folder (tests) the id is enough.
pub(super) fn can_resume(context: &CodexContext, tool_id: &str, _cwd: &Path) -> bool {
    context
        .codex_home
        .as_deref()
        .is_none_or(|home| session_file(home, tool_id).is_some())
}

/// The session file of conversation `tool_id` under `home`: the newest day folder first. `None` when there is
/// none (or the id can't be part of a file name).
pub(crate) fn session_file(home: &Path, tool_id: &str) -> Option<PathBuf> {
    if tool_id.is_empty() || tool_id.contains(['/', '\\']) {
        return None;
    }
    let suffix = format!("-{tool_id}.jsonl");
    let sorted = |dir: &Path| -> Vec<PathBuf> {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        entries.reverse();
        entries
    };
    let sessions = home.join("sessions");
    for year in sorted(&sessions).iter().filter(|p| p.is_dir()) {
        for month in sorted(year).iter().filter(|p| p.is_dir()) {
            for day in sorted(month).iter().filter(|p| p.is_dir()) {
                let found = sorted(day).into_iter().find(|file| {
                    file.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&suffix))
                });
                if found.is_some() {
                    return found;
                }
            }
        }
    }
    None
}

pub(super) fn conversation_not_found(output: &[u8]) -> bool {
    String::from_utf8_lossy(output)
        .to_lowercase()
        .contains(CONVERSATION_NOT_FOUND)
}

/// "codex resume <id>".
pub(crate) fn resume_hint(tool_id: &str) -> String {
    format!("{COMMAND_NAME} {RESUME} {tool_id}")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;
    use crate::agent_tools::AgentTool;
    use crate::agent_tools::claude::ClaudeLaunch;
    use crate::agent_tools::test_support::only_the_prompt_differs;
    use crate::agent_tools::{
        Adapters, LaunchContext, OneOffRequest, Tool, ToolContext, WORK_TICKET_SKILL,
    };

    /// What Codex is never given (d0011, ADP-07): an approval mode, a sandbox, a bypass of either or of hook trust.
    const FORBIDDEN: &[&str] = &[
        "--dangerously-bypass-approvals-and-sandbox",
        "--dangerously-bypass-hook-trust",
        "--full-auto",
        "--yolo",
        "--approve-for-me",
        "-a",
        "--ask-for-approval",
        "-s",
        "--sandbox",
    ];

    fn platform_path(dirs: &[&str]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    fn launch_context() -> LaunchContext {
        LaunchContext {
            bin_dir: "/opt/cb/bin".into(),
            plugin_dir: "/opt/cb/plugin".into(),
            path: platform_path(&["/usr/bin", "/bin"]),
            claude: ClaudeLaunch {
                program: vec!["claude".into()],
                config_dir: None,
            },
        }
    }

    fn codex_with(launch: Option<LaunchContext>, codex_home: Option<&Path>) -> Codex {
        let tool = ToolContext {
            launch,
            path: OsString::new(),
            home: None,
            data: crate::data_dir::DataDir::new("/nonexistent/data"),
            own_data: false,
        };
        Codex::with_context(CodexContext {
            tool,
            codex_home: codex_home.map(Path::to_path_buf),
            held_back: false,
        })
    }

    fn codex() -> Codex {
        codex_with(Some(launch_context()), None)
    }

    fn request(role: LaunchRole) -> LaunchRequest {
        LaunchRequest {
            role,
            cwd: "/wt/shop-web/SHOP-18".into(),
            project: "SHOP".into(),
            ticket: Some("SHOP-18".parse().unwrap()),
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
        }
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    /// The `otaq` folder, tuq's commands' folder, then the service's PATH.
    fn path_value() -> String {
        crate::tuq::launch_path(
            Path::new("/opt/cb/bin"),
            &platform_path(&["/usr/bin", "/bin"]),
        )
        .to_string_lossy()
        .into_owned()
    }

    fn assert_no_forbidden_flag(args: &[String]) {
        for flag in FORBIDDEN {
            assert!(!args.iter().any(|a| a == flag), "{flag} in {args:?}");
        }
        assert!(
            !args.iter().any(|a| a.starts_with("--dangerously")),
            "{args:?}"
        );
    }

    /// A several-repo room without a home is no git repo, and the interactive `codex` starts there as it is
    /// (`ideas/home-folders/codex-windows-probe.md`: only `codex exec` refuses a folder outside git, and Otaq's one
    /// `exec`, Ask the agent, runs in the project's folder with `--skip-git-repo-check` already). New or resumed, the
    /// launch is the same as in a worktree: no git-check flag.
    #[test]
    fn a_room_outside_git_launches_as_a_worktree_does() {
        let tmp = tempfile::tempdir().unwrap();
        let room = tmp.path().join("rooms/SHOP/SHOP-18");
        std::fs::create_dir_all(room.join("backend")).unwrap();
        std::fs::write(room.join("backend/.git"), "gitdir: /x").unwrap();
        let in_worktree = codex().launch(&request(LaunchRole::TicketAgent)).unwrap();
        let mut new = request(LaunchRole::TicketAgent);
        new.cwd = room.clone();
        let plan = codex().launch(&new).unwrap();
        assert_eq!(plan.args, in_worktree.args);
        assert_eq!(plan.cwd, room);
        new.resume = Some("019a".into());
        let plan = codex().launch(&new).unwrap();
        assert!(
            !plan.args.iter().any(|a| a == "--skip-git-repo-check"),
            "{:?}",
            plan.args
        );
        assert_eq!(&plan.args[3..5], &args(&["resume", "019a"]));
    }

    /// SDD ADP-07: `codex --no-daemon -c check_for_update_on_startup=false [-m <model>] "$otaq:work-ticket"` in the
    /// worktree, Otaq's environment, the id captured after start.
    #[test]
    fn a_new_session_with_an_exact_model_and_with_none() {
        let skill = format!("${}:work-ticket", naming::PLUGIN_NAMESPACE);
        let mut with_model = request(LaunchRole::TicketAgent);
        with_model.model = Some("gpt-6-sol".into());
        let plan = codex().launch(&with_model).unwrap();
        assert_eq!(plan.program, "codex");
        assert_eq!(
            plan.args,
            args(&[
                "--no-daemon",
                "-c",
                "check_for_update_on_startup=false",
                "-m",
                "gpt-6-sol",
                &skill,
            ])
        );
        assert_eq!(plan.cwd, Path::new("/wt/shop-web/SHOP-18"));
        assert_eq!(plan.tool_id, ToolIdMode::CapturedAfterStart);
        assert_eq!(
            plan.env,
            [
                (naming::ticket_env_var(), "SHOP-18".to_owned()),
                ("PORT".to_owned(), "4012".to_owned()),
                ("PATH".to_owned(), path_value()),
            ]
        );
        assert_no_forbidden_flag(&plan.args);

        let plain = codex().launch(&request(LaunchRole::TicketAgent)).unwrap();
        assert_eq!(
            plain.args,
            args(&[
                "--no-daemon",
                "-c",
                "check_for_update_on_startup=false",
                &skill
            ]),
            "the tool default passes no model option"
        );
        assert_no_forbidden_flag(&plain.args);
    }

    /// Resume: `codex --no-daemon -c … resume <id> [-m <model>] ["<prompt>"]`, the stored id known up front.
    /// An agent's effort goes to Codex as `-c model_reasoning_effort="<level>"` after the model (AGM-01).
    #[test]
    fn an_effort_is_a_config_override() {
        let mut req = request(LaunchRole::TicketAgent);
        req.model = Some("gpt-6-sol".into());
        req.effort = Some("xhigh".into());
        let plan = codex().launch(&req).unwrap();
        assert_eq!(
            plan.args[3..8],
            args(&[
                "-m",
                "gpt-6-sol",
                "-c",
                "model_reasoning_effort=\"xhigh\"",
                &format!("${}:work-ticket", naming::PLUGIN_NAMESPACE),
            ])
        );
        assert!(codex().effort_levels().contains(&"minimal"));
    }

    #[test]
    fn a_resume_with_and_without_a_prompt() {
        let mut resume = request(LaunchRole::TicketAgent);
        resume.resume = Some("01a147a1-dd63-7c03-b96e-8f7557586707".into());
        resume.model = Some("gpt-6-sol".into());
        resume.first_prompt = Some(FirstPrompt::Skill {
            name: crate::own_skill!("address-review").into(),
            message: None,
        });
        let plan = codex().launch(&resume).unwrap();
        assert_eq!(
            plan.args,
            args(&[
                "--no-daemon",
                "-c",
                "check_for_update_on_startup=false",
                "resume",
                "01a147a1-dd63-7c03-b96e-8f7557586707",
                "-m",
                "gpt-6-sol",
                &format!("${}:address-review", naming::PLUGIN_NAMESPACE),
            ])
        );
        assert_eq!(
            plan.tool_id,
            ToolIdMode::ChosenUpFront("01a147a1-dd63-7c03-b96e-8f7557586707".into())
        );
        assert_no_forbidden_flag(&plan.args);

        resume.first_prompt = None;
        resume.model = None;
        let plan = codex().launch(&resume).unwrap();
        assert_eq!(
            plan.args,
            args(&[
                "--no-daemon",
                "-c",
                "check_for_update_on_startup=false",
                "resume",
                "01a147a1-dd63-7c03-b96e-8f7557586707",
            ])
        );
    }

    /// Each role gets Otaq's variables as on every tool; the Project agent's first message follows its skill.
    #[test]
    fn the_environment_of_each_role() {
        let path = path_value();
        let validator = codex().launch(&request(LaunchRole::Validator)).unwrap();
        assert_eq!(
            validator.env,
            [
                (naming::ticket_env_var(), "SHOP-18".to_owned()),
                ("PATH".to_owned(), path.clone()),
                (naming::role_env_var(), naming::ROLE_VALIDATOR.to_owned()),
            ],
            "no PORT"
        );

        let mut project = request(LaunchRole::ProjectAgent);
        project.ticket = None;
        project.cwd = "/r/shop-web".into();
        let plan = codex().launch(&project).unwrap();
        assert_eq!(plan.cwd, Path::new("/r/shop-web"));
        assert_eq!(
            plan.env,
            [
                ("PATH".to_owned(), path.clone()),
                (
                    naming::role_env_var(),
                    naming::ROLE_PROJECT_AGENT.to_owned()
                ),
            ]
        );

        let mut first = project.clone();
        first.first_prompt = Some(FirstPrompt::Skill {
            name: crate::own_skill!("noyan").into(),
            message: Some("  Start with the cart  ".into()),
        });
        let plan = codex().launch(&first).unwrap();
        assert_eq!(
            plan.args.last().unwrap(),
            &format!("${}:noyan Start with the cart", naming::PLUGIN_NAMESPACE)
        );
        let mut no_ticket = request(LaunchRole::TicketAgent);
        no_ticket.ticket = None;
        assert!(codex().launch(&no_ticket).is_err());
        let mut no_prompt = request(LaunchRole::TicketAgent);
        no_prompt.first_prompt = None;
        assert_eq!(
            codex().launch(&no_prompt),
            Err(LaunchError(
                "a new conversation needs a first prompt".to_owned()
            ))
        );
    }

    /// Without Otaq's own folders no launch can be built, with the same reason as the launch's.
    #[test]
    fn without_the_launch_context_codex_is_unavailable() {
        let adapter = codex_with(None, None);
        let reason = LaunchError(format!(
            "{}'s plugin wasn't found next to the {} command",
            naming::PRODUCT_NAME,
            naming::COMMAND_NAME
        ));
        assert_eq!(adapter.unavailable(), Some(reason.clone()));
        assert_eq!(
            adapter.launch(&request(LaunchRole::TicketAgent)),
            Err(reason)
        );
        assert_eq!(codex().unavailable(), None);
    }

    /// Through the registry, a new Codex session stores no tool id yet and the model as launched (ADP-04).
    #[test]
    fn the_registry_stores_no_id_until_it_is_captured() {
        let home = tempfile::tempdir().unwrap();
        let adapters = Adapters::launching_only(
            Some(launch_context()),
            crate::data_dir::DataDir::new(home.path()),
        );
        assert_eq!(adapters.unavailable(Some(Tool::Codex)), Ok(()));
        let mut new = request(LaunchRole::TicketAgent);
        new.model = Some("gpt-6-sol".into());
        let launched = adapters.launch(Some(Tool::Codex), &new).unwrap();
        assert_eq!(launched.tool, Tool::Codex);
        assert_eq!(launched.tool_session_id, None);
        assert_eq!(launched.model.as_deref(), Some("gpt-6-sol"));
        new.resume = Some("01a147a1".into());
        let resumed = adapters.launch(Some(Tool::Codex), &new).unwrap();
        assert_eq!(resumed.tool_session_id.as_deref(), Some("01a147a1"));
        let question = OneOffRequest {
            cwd: "/r".into(),
            prompt: "Suggest".into(),
            model: None,
        };
        assert!(adapters.get(Tool::Codex).one_off(&question).is_ok());
    }

    /// The resume check looks for `sessions/YYYY/MM/DD/rollout-…-<id>.jsonl` in Codex's home folder.
    #[test]
    fn can_resume_with_and_without_the_session_file() {
        let home = tempfile::tempdir().unwrap();
        let id = "01a14bae-dd63-7c03-b96e-8f7557586707";
        let adapter = codex_with(Some(launch_context()), Some(home.path()));
        let cwd = Path::new("/wt/shop-web/SHOP-18");
        assert!(!adapter.can_resume(id, cwd));
        let day = home.path().join("sessions/2026/10/18");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join("rollout-2026-10-18T00-05-13-other.jsonl"), "").unwrap();
        assert!(!adapter.can_resume(id, cwd), "another conversation");
        let file = day.join(format!("rollout-2026-10-18T00-05-13-{id}.jsonl"));
        std::fs::write(&file, "{}\n").unwrap();
        assert!(adapter.can_resume(id, cwd));
        assert_eq!(session_file(home.path(), id), Some(file));
        assert!(!adapter.can_resume("", cwd));
        assert!(!adapter.can_resume("../x", cwd));
        assert!(
            codex().can_resume(id, cwd),
            "no home folder: the id is enough"
        );
    }

    /// Written from `codex exec resume <made-up id>` with `CODEX_HOME` in a temporary folder (0.157.1); the TUI's
    /// text is the hand check's (T-0369 replaces it with a capture).
    #[test]
    fn a_missing_conversation_is_read_from_the_resume_output() {
        let output = b"Error: thread/resume: thread/resume failed: no rollout found for thread id \
                       01a147a1-0000-7000-8000-000000000000 (code -32600)\n";
        assert!(codex().conversation_not_found(output));
        assert!(!codex().conversation_not_found(b"Working (12s)"));
    }

    /// A stage's skill as a first prompt: Otaq's own one and the user's one alike by their own names in
    /// Codex's syntax; the launch is otherwise the same, with no flag of [`FORBIDDEN`] and no added folder (d0011).
    #[test]
    fn a_skill_first_prompt() {
        let mut req = request(LaunchRole::Validator);
        req.first_prompt = Some(FirstPrompt::Skill {
            name: crate::own_skill!("validate").into(),
            message: None,
        });
        let shipped = codex().launch(&req).unwrap();
        assert_eq!(
            shipped.args.last().unwrap(),
            &format!("${}:validate", naming::PLUGIN_NAMESPACE)
        );
        req.first_prompt = Some(FirstPrompt::Skill {
            name: "team-validate".into(),
            message: None,
        });
        let imported = codex().launch(&req).unwrap();
        assert_eq!(imported.args.last().unwrap(), &"$team-validate".to_owned());
        only_the_prompt_differs(&shipped, &imported);
        for flag in FORBIDDEN.iter().chain(&["--add-dir"]) {
            assert!(!imported.args.iter().any(|a| a == flag), "{flag}");
        }
    }

    /// tuq 140: a two-repo room's servers come as `-c mcp_servers.<repo>-<name>.*` after the common flags, both `db`s
    /// kept and the one switched off left out, each started in its repo (`cwd`) with its tools approved (Codex refused
    /// them otherwise). The prompt is still last.
    #[test]
    fn a_two_repo_rooms_servers_start_in_their_repos() {
        use crate::agent_tools::test_support::{servers, two_repo_room};
        let dir = tempfile::tempdir().unwrap();
        let room = two_repo_room(dir.path());
        let adapter = codex();
        let before = adapter.launch(&request(LaunchRole::TicketAgent)).unwrap();
        let mut plan = before.clone();
        adapter.add_repo_servers(&mut plan, &servers(Tool::Codex, &room));
        let folder = |repo: &str| {
            crate::repos::config::toml_value(&room.root.join(repo).display().to_string().into())
                .unwrap()
        };
        let mut expected: Vec<String> = COMMON_FLAGS.map(str::to_owned).to_vec();
        for (name, value) in [
            (
                "backend-db.args",
                r#"["tools/db-server.js", "backend"]"#.to_owned(),
            ),
            ("backend-db.command", r#""node""#.to_owned()),
            ("backend-db.cwd", folder("backend")),
            (
                "backend-db.default_tools_approval_mode",
                r#""approve""#.to_owned(),
            ),
            (
                "frontend-db.args",
                r#"["tools/db-server.js", "frontend"]"#.to_owned(),
            ),
            ("frontend-db.command", r#""node""#.to_owned()),
            ("frontend-db.cwd", folder("frontend")),
            (
                "frontend-db.default_tools_approval_mode",
                r#""approve""#.to_owned(),
            ),
            (
                "frontend-docs.url",
                r#""https://docs.example/mcp""#.to_owned(),
            ),
            (
                "frontend-docs.default_tools_approval_mode",
                r#""approve""#.to_owned(),
            ),
        ] {
            expected.extend(["-c".to_owned(), format!("mcp_servers.{name}={value}")]);
        }
        expected.extend(before.args[COMMON_FLAGS.len()..].iter().cloned());
        assert_eq!(plan.args, expected);
        assert_eq!(plan.env, before.env);
        assert!(!plan.args.iter().any(|a| a.contains("stripe")));
        for flag in FORBIDDEN {
            assert!(!plan.args.iter().any(|a| a == flag), "{flag}");
        }
    }

    /// Adapters on Otaq's test launch folders, reading none of the tools' own files.
    fn adapters(dir: &Path) -> Adapters {
        Adapters::launching_only(
            Some(launch_context()),
            crate::data_dir::DataDir::new(dir.join("data")),
        )
    }

    /// A one-repo launch stays byte for byte as today: no servers and no git folders, though its worktree's git data
    /// is in the user's checkout too (its commits run outside the sandbox through the setup's `git add` / `git commit`
    /// rules).
    #[test]
    fn a_one_repo_launch_is_unchanged() {
        use crate::agent_tools::test_support::{one_repo_room, servers};
        let dir = tempfile::tempdir().unwrap();
        let adapter = codex();
        let before = adapter.launch(&request(LaunchRole::TicketAgent)).unwrap();
        let mut plan = before.clone();
        let room = one_repo_room(dir.path());
        linked_worktrees(dir.path(), &room);
        adapter.add_repo_servers(&mut plan, &servers(Tool::Codex, &room));
        assert_eq!(plan, before);
        let folders = crate::repos::config::git_folders(&room);
        assert_eq!(folders, Vec::<PathBuf>::new(), "a one-repo room adds none");
        let adapters = adapters(dir.path());
        let mut launched = adapters
            .launch(Some(Tool::Codex), &request(LaunchRole::TicketAgent))
            .unwrap();
        let untouched = launched.clone();
        adapters.add_repo_git_folders(&mut launched, &folders);
        assert_eq!(launched, untouched);
        assert!(
            !launched
                .plan
                .env
                .iter()
                .any(|(k, _)| k.starts_with("GIT_CONFIG")),
            "no git config added to a one-repo launch"
        );
    }

    /// Makes each repo of `room` a linked worktree of a checkout in `dir/code/<name>`, as git lays it out: a `.git`
    /// file naming `<checkout>/.git/worktrees/<name>`, whose `commondir` is the checkout's `.git`. The checkouts' `.git`
    /// folders.
    fn linked_worktrees(dir: &Path, room: &crate::repos::room::Room) -> Vec<PathBuf> {
        let mut checkouts = Vec::new();
        for repo in &room.repos {
            let git = dir.join("code").join(&repo.repo.name).join(".git");
            let own = git.join("worktrees").join(&repo.repo.name);
            for sub in ["objects", "refs", "logs", "hooks"] {
                std::fs::create_dir_all(git.join(sub)).unwrap();
            }
            std::fs::create_dir_all(&own).unwrap();
            std::fs::write(own.join("commondir"), "../..\n").unwrap();
            std::fs::write(
                repo.worktree.join(".git"),
                format!("gitdir: {}\n", own.display()),
            )
            .unwrap();
            checkouts.push(git);
        }
        checkouts
    }

    /// A several-repo room's worktrees commit through git folders in the user's checkouts, outside the room, which
    /// Codex's sandbox doesn't let the session write: each comes as `--add-dir` right after the common flags (top-level
    /// options, which `resume` keeps), the worktree's own git folder then its checkout's objects, refs and logs; never
    /// the checkout's hooks or config. The rest of the launch, new or resumed, stays as it was, with no approval or
    /// sandbox flag.
    #[test]
    fn a_two_repo_room_may_write_its_worktrees_git_folders() {
        use crate::agent_tools::test_support::two_repo_room;
        let dir = tempfile::tempdir().unwrap();
        let room = two_repo_room(dir.path());
        let checkouts = linked_worktrees(dir.path(), &room);
        let folders = crate::repos::config::git_folders(&room);
        let mut expected_folders = Vec::new();
        for (git, name) in checkouts.iter().zip(["backend", "frontend"]) {
            expected_folders.extend([
                git.join("worktrees").join(name),
                git.join("objects"),
                git.join("refs"),
                git.join("logs"),
            ]);
        }
        assert_eq!(folders, expected_folders);
        let adapters = adapters(dir.path());
        for resume in [None, Some("019a".to_owned())] {
            let mut req = request(LaunchRole::TicketAgent);
            req.resume = resume;
            let before = adapters.launch(Some(Tool::Codex), &req).unwrap();
            let mut launched = before.clone();
            adapters.add_repo_git_folders(&mut launched, &folders);
            let mut expected: Vec<String> = COMMON_FLAGS.map(str::to_owned).to_vec();
            for folder in &folders {
                expected.extend(["--add-dir".to_owned(), folder.display().to_string()]);
            }
            expected.extend(before.plan.args[COMMON_FLAGS.len()..].iter().cloned());
            assert_eq!(launched.plan.args, expected);
            // Git's automatic maintenance off, as git config entries in the environment after the service's own.
            let mut env = before.plan.env.clone();
            env.extend(crate::session::env::git_config_env(&ROOM_GIT_CONFIG));
            assert_eq!(launched.plan.env, env);
            let added = &launched.plan.env[before.plan.env.len()..];
            let first = std::env::var("GIT_CONFIG_COUNT")
                .ok()
                .and_then(|c| c.parse::<usize>().ok())
                .unwrap_or(0);
            assert_eq!(
                added,
                [
                    ("GIT_CONFIG_COUNT".to_owned(), (first + 2).to_string()),
                    (
                        format!("GIT_CONFIG_KEY_{first}"),
                        "maintenance.auto".to_owned()
                    ),
                    (format!("GIT_CONFIG_VALUE_{first}"), "false".to_owned()),
                    (
                        format!("GIT_CONFIG_KEY_{}", first + 1),
                        "gc.auto".to_owned()
                    ),
                    (format!("GIT_CONFIG_VALUE_{}", first + 1), "0".to_owned()),
                ]
            );
            assert_eq!(launched.plan.cwd, before.plan.cwd);
            assert_no_forbidden_flag(&launched.plan.args);
            assert!(!launched.plan.args.iter().any(|a| a.ends_with("hooks")));
        }
        // Another tool's sandbox doesn't stop git there: its launch stays as it was.
        let before = adapters
            .launch(Some(Tool::Claude), &request(LaunchRole::TicketAgent))
            .unwrap();
        let mut launched = before.clone();
        adapters.add_repo_git_folders(&mut launched, &folders);
        assert_eq!(launched, before);
    }

    /// With the room's git config in its environment, a real `git commit` in a linked worktree starts no automatic
    /// maintenance (which would lock the checkout's `packed-refs`); without it, it does.
    #[test]
    fn a_rooms_commit_runs_no_automatic_maintenance() {
        let dir = tempfile::tempdir().unwrap();
        let checkout = dir.path().join("backend");
        let worktree = dir.path().join("room").join("backend");
        let git = |at: &Path, env: &[(String, String)], args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(at)
                .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", dir.path().join("no-gitconfig"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TRACE", "1")
                .envs(env.iter().map(|(k, v)| (k, v)))
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
            String::from_utf8_lossy(&out.stderr).into_owned()
        };
        std::fs::create_dir_all(&checkout).unwrap();
        git(&checkout, &[], &["init", "-q"]);
        git(
            &checkout,
            &[],
            &["commit", "-q", "--allow-empty", "-m", "one"],
        );
        let wt = worktree.display().to_string();
        git(&checkout, &[], &["worktree", "add", "-q", &wt, "-b", "t"]);
        let trace = git(
            &worktree,
            &[],
            &["commit", "-q", "--allow-empty", "-m", "two"],
        );
        // git 2.29+ (`maintenance`), older (`gc --auto`).
        assert!(
            trace.contains("maintenance run --auto") || trace.contains("gc --auto"),
            "{trace}"
        );
        let mut env = Vec::new();
        add_room_git_config(&mut env);
        let trace = git(
            &worktree,
            &env,
            &["commit", "-q", "--allow-empty", "-m", "three"],
        );
        assert!(!trace.contains("maintenance run"), "{trace}");
        assert!(!trace.contains("gc --auto"), "{trace}");
    }
}
