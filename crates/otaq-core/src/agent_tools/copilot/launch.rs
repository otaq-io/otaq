//! Launch and resume (ADP-08, SES-03; T-0352). A new conversation:
//!
//! ```text
//! OTAQ_TICKET=SHOP-29  PATH=<otaq bin dir>:<~/.tuq/bin>:$PATH  [PORT, OTAQ_ROLE as for every tool]
//! copilot --session-id <uuid> [--model <model> | --model auto --auto-tier <tier>]
//!         --no-auto-update --plugin-dir <otaq plugin>/copilot --allow-tool 'shell(otaq:*)'
//!         --allow-tool 'shell(tuq:*)' --allow-tool 'shell(tuq-plan:*)' -i "/otaq:otaq-work-ticket"
//! ```
//!
//! and a resume `copilot --resume <id> [--model …] --no-auto-update --plugin-dir … --allow-tool … [-i "<prompt>"]`
//! (`--no-auto-update`: Copilot never updates itself during a session, [`super::NO_AUTO_UPDATE`]; the model is
//! passed again: whether a resume keeps it isn't verified, the models report, row 6). **No permission flag**
//! (d0011): never `--allow-all`, `--yolo`, `--allow-all-tools` or `COPILOT_ALLOW_ALL`; the only pre-approvals are
//! Otaq's own `otaq` commands and tuq's `tuq` and `tuq-plan` (tuq decision 077). Otaq doesn't touch the user's
//! Copilot settings or status line (d0088).
//!
//! **Copilot's plugin folder** (ADP-03): `copilot/` inside Otaq's plugin folder (found where
//! [`crate::agent_tools::claude::find_plugin_dir`] looks, `Otaq.app/Contents/Resources` among them), holds a manifest,
//! a `hooks/hooks.json` whose commands pass `--tool copilot`, and the prefixed copy of Otaq's shipped skills in its
//! `skills/` folder (`otaq-validate/`, [`crate::skills::prefixed`], decision 092): Copilot lists a plugin's skills by
//! their own names, so a repository's own `.github/skills/validate` would hide a plugin's `validate` ("Unknown
//! command"). They reach every session from its start and run as `/otaq:otaq-<name>` ([`skill_reference`]); the
//! user's skills are Copilot's to find, by their own names (`/<name>`). Otaq writes no skill into the working folder
//! (T2).

use std::path::{Path, PathBuf};

use super::{COMMAND_NAME, Copilot, CopilotContext, NO_AUTO_UPDATE};
use crate::agent_tools::follow::{CopilotTier, FollowChoice};
use crate::agent_tools::{
    FirstPrompt, LaunchContext, LaunchError, LaunchPlan, LaunchRequest, LaunchRole, ToolIdMode,
};
use crate::naming;

/// Copilot's plugin folder inside Otaq's plugin folder.
pub(crate) const PLUGIN_FOLDER: &str = "copilot";

/// What `copilot --resume <id>` prints for an id it doesn't have ("Error: No session, task, or name matched
/// '<id>'."), compared without case. Captured from 1.0.98 on 2026-10-18.
const CONVERSATION_NOT_FOUND: &str = "no session, task, or name matched";

/// Copilot's plugin folder for `launch`: `copilot/` in its `plugin_dir`, when it has its manifest.
pub fn find_plugin_dir(launch: &LaunchContext) -> Option<PathBuf> {
    let dir = launch.plugin_dir.join(PLUGIN_FOLDER);
    dir.join(".claude-plugin")
        .join("plugin.json")
        .is_file()
        .then_some(dir)
}

/// Why no launch can be built: Otaq's plugin, or Copilot's folder beside it, wasn't found.
fn plugin_missing() -> LaunchError {
    LaunchError(format!(
        "{}'s Copilot plugin wasn't found next to the {} command",
        naming::PRODUCT_NAME,
        naming::COMMAND_NAME
    ))
}

/// The launch context and Copilot's plugin folder.
fn launch_parts(context: &CopilotContext) -> Result<(&LaunchContext, PathBuf), LaunchError> {
    let launch = context.tool.launch.as_ref().ok_or_else(plugin_missing)?;
    let plugin = find_plugin_dir(launch).ok_or_else(plugin_missing)?;
    Ok((launch, plugin))
}

pub(super) fn launch(
    context: &CopilotContext,
    request: &LaunchRequest,
) -> Result<LaunchPlan, LaunchError> {
    let (launch, plugin) = launch_parts(context)?;
    let adapter = Copilot::with_context(context.clone());
    let prompt = request
        .first_prompt
        .as_ref()
        .map(|p| prompt_text(&adapter, p));
    let (mut args, tool_id) = match &request.resume {
        Some(id) => (vec!["--resume".to_owned(), id.clone()], id.clone()),
        None => {
            if prompt.is_none() {
                return Err(LaunchError(
                    "a new conversation needs a first prompt".to_owned(),
                ));
            }
            let id = uuid::Uuid::now_v7().to_string();
            (vec!["--session-id".to_owned(), id.clone()], id)
        }
    };
    args.extend(model_flags(
        request.model.as_deref(),
        request.resume.is_some(),
    ));
    if let Some(effort) = &request.effort {
        args.extend(["--reasoning-effort".to_owned(), effort.clone()]);
    }
    args.extend([
        NO_AUTO_UPDATE.to_owned(),
        "--plugin-dir".to_owned(),
        plugin.display().to_string(),
        "--allow-tool".to_owned(),
        format!("shell({}:*)", naming::COMMAND_NAME),
    ]);
    // tuq's commands, as `otaq` (decision 077).
    for command in crate::tuq::COMMANDS {
        args.extend(["--allow-tool".to_owned(), format!("shell({command}:*)")]);
    }
    if let Some(prompt) = prompt {
        args.extend(["-i".to_owned(), prompt]);
    }
    Ok(LaunchPlan {
        program: COMMAND_NAME.to_owned(),
        args,
        cwd: request.cwd.clone(),
        env: environment(launch, request)?,
        tool_id: ToolIdMode::ChosenUpFront(tool_id),
    })
}

/// A several-repo room's MCP servers (tuq 140, [`crate::repos::config`]) added to a launch's `args`, before
/// `--no-auto-update` (so never after the prompt): `--additional-mcp-config '{"mcpServers": {"backend-db": …}}'`, each
/// entry as the repo's `.mcp.json` has it, with `cwd` its repo's folder for one Copilot starts (Copilot honours it, the
/// probe, M1), `type` `local` when it names none, and every tool (`tools: ["*"]`) when it names none. The user's and
/// the home's own servers load as they do.
pub(super) fn add_repo_servers(
    args: &mut Vec<String>,
    servers: &[crate::repos::config::RepoServer],
) {
    use serde_json::Value;
    if servers.is_empty() {
        return;
    }
    let entries: serde_json::Map<String, Value> = servers
        .iter()
        .map(|server| {
            let mut entry = server.entry.clone();
            if server.local {
                entry.insert("cwd".to_owned(), server.folder.display().to_string().into());
                entry.entry("type").or_insert_with(|| Value::from("local"));
            }
            entry
                .entry("tools")
                .or_insert_with(|| serde_json::json!(["*"]));
            (server.name.clone(), Value::Object(entry))
        })
        .collect();
    let config = serde_json::json!({ "mcpServers": entries }).to_string();
    let at = args
        .iter()
        .position(|a| a == NO_AUTO_UPDATE)
        .unwrap_or(args.len());
    args.splice(at..at, [MCP_CONFIG_FLAG.to_owned(), config]);
}

/// Copilot's flag for servers added at launch (a JSON string, or `@<file>`).
pub(super) const MCP_CONFIG_FLAG: &str = "--additional-mcp-config";

/// The model as Copilot takes it (d0088: unchanged): an exact id → `--model <id>`; Auto with a tier →
/// `--model auto --auto-tier <tier>` (a tier without `--model auto` stops the launch, the models report, row 3);
/// none → nothing, Copilot's own default. One exception, for a `resume` only (decision 117): a conversation that ran
/// on Auto · efficiency, which Copilot 1.0.112 refuses, resumes on balance ([`resumed_tier`]); a new start on it
/// is held before it gets here (its copy of the list no longer has it).
pub(super) fn model_flags(model: Option<&str>, resume: bool) -> Vec<String> {
    let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) else {
        return Vec::new();
    };
    match FollowChoice::parse(model) {
        Some(FollowChoice::Auto { tier }) => vec![
            "--model".to_owned(),
            super::events_file::AUTO.to_owned(),
            "--auto-tier".to_owned(),
            if resume { resumed_tier(tier) } else { tier }.to_string(),
        ],
        _ => vec!["--model".to_owned(), model.to_owned()],
    }
}

/// The tier a resumed conversation on `tier` runs on: balance for efficiency, which Copilot no longer runs
/// (decision 117: the conversation keeps its history rather than stopping); any other tier as it is.
fn resumed_tier(tier: CopilotTier) -> CopilotTier {
    if crate::agent_tools::copilot::models::OFFERED_TIERS.contains(&tier) {
        tier
    } else {
        CopilotTier::Balance
    }
}

/// The History note of a resume whose stored `model` Copilot no longer runs ([`model_flags`]), or `None`.
pub(super) fn resume_note(model: Option<&str>) -> Option<String> {
    let model = model.map(str::trim)?;
    let Some(FollowChoice::Auto { tier }) = FollowChoice::parse(model) else {
        return None;
    };
    let resumed = resumed_tier(tier);
    (resumed != tier).then(|| {
        format!(
            "{} no longer runs {}: the conversation resumed on {}",
            super::DISPLAY_NAME,
            tier.label(),
            resumed.label()
        )
    })
}

/// The first prompt as typed: `/otaq:otaq-noyan <message>`, or the text.
fn prompt_text(adapter: &Copilot, prompt: &FirstPrompt) -> String {
    prompt.text(adapter)
}

/// A skill as Copilot runs it: Otaq's own from the prefixed copy in its plugin as `/otaq:otaq-work-ticket`, the
/// user's as `/team-validate`. A typed slash command names a plugin's skill under the plugin's name: in the hands-on
/// check (Copilot CLI 1.0.109, Windows, interactive, 2026-11-14) `/otaq:otaq-validate`, typed or passed with `-i`,
/// ran the plugin's skill in a repository with its own `.github/skills/validate`, while `/otaq-validate` answered
/// "Unknown command: /otaq-validate".
///
/// tuq's skills the same way (decision 105): tuq's Copilot plugin, named `tuq`, names each skill `tuq-<name>`, so
/// `tuq:product-spec` is `/tuq:tuq-product-spec`.
pub(super) fn skill_reference(skill: &str) -> String {
    if let Some(name) = crate::skills::prefixed::own_name(skill) {
        return format!("/{}:{name}", crate::naming::PLUGIN_NAMESPACE);
    }
    match crate::tuq::skill_of(skill) {
        Some(name) => format!(
            "/{}:{}",
            crate::tuq::NAMESPACE,
            crate::tuq::installed_name(crate::agent_tools::Tool::Copilot, name)
        ),
        None => format!("/{skill}"),
    }
}

/// Otaq's variables for the role, as for every tool: the ticket and `PORT` for a ticket's agent (an answer, a
/// delivery), the ticket and the validator role without `PORT` for a validator, the role for a Project agent; PATH
/// with the `otaq` folder first.
fn environment(
    launch: &LaunchContext,
    request: &LaunchRequest,
) -> Result<Vec<(String, String)>, LaunchError> {
    let path = crate::tuq::launch_path(&launch.bin_dir, &launch.path)
        .to_string_lossy()
        .into_owned();
    let ticket = || {
        request
            .ticket
            .as_ref()
            .map(ToString::to_string)
            .ok_or_else(|| LaunchError(format!("{:?} needs a ticket", request.role)))
    };
    let role = |role: &str| (naming::role_env_var(), role.to_owned());
    Ok(match request.role {
        LaunchRole::TicketAgent | LaunchRole::Answer | LaunchRole::Delivery => vec![
            (naming::ticket_env_var(), ticket()?),
            ("PORT".to_owned(), request.port.to_string()),
            ("PATH".to_owned(), path),
        ],
        LaunchRole::Validator => vec![
            (naming::ticket_env_var(), ticket()?),
            ("PATH".to_owned(), path),
            role(naming::ROLE_VALIDATOR),
        ],
        LaunchRole::ProjectAgent => {
            vec![("PATH".to_owned(), path), role(naming::ROLE_PROJECT_AGENT)]
        }
    })
}

pub(super) fn unavailable(context: &CopilotContext) -> Option<LaunchError> {
    launch_parts(context).err()
}

/// Its folder `session-state/<id>/` is still in Copilot's home; without a home folder (tests) the id is enough.
pub(super) fn can_resume(context: &CopilotContext, tool_id: &str, _cwd: &Path) -> bool {
    if context.copilot_home.is_none() {
        return true;
    }
    super::events_file::session_dir(context, tool_id).is_some_and(|dir| dir.is_dir())
}

/// Copilot's text for an unknown id.
pub(super) fn conversation_not_found(output: &[u8]) -> bool {
    String::from_utf8_lossy(output)
        .to_lowercase()
        .contains(CONVERSATION_NOT_FOUND)
}

/// "copilot --resume <id>".
pub(crate) fn resume_hint(tool_id: &str) -> String {
    format!("{COMMAND_NAME} --resume {tool_id}")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;
    use crate::agent_tools::test_support;
    use crate::agent_tools::{Adapters, WORK_TICKET_SKILL};

    /// Otaq's plugin folder with Copilot's inside it in a temporary install, and a context that launches with them.
    struct Install {
        dir: tempfile::TempDir,
        copilot: CopilotContext,
    }

    impl Install {
        fn plugin(&self) -> String {
            self.dir
                .path()
                .join("plugin")
                .join(PLUGIN_FOLDER)
                .display()
                .to_string()
        }
    }

    fn install() -> Install {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir
            .path()
            .join("plugin")
            .join(PLUGIN_FOLDER)
            .join(".claude-plugin");
        std::fs::create_dir_all(&manifest).unwrap();
        std::fs::write(manifest.join("plugin.json"), "{}").unwrap();
        let mut tool = test_support::context(dir.path(), Some(dir.path()));
        tool.launch = Some(LaunchContext {
            bin_dir: "/opt/cb/bin".into(),
            plugin_dir: dir.path().join("plugin"),
            path: std::env::join_paths(["/usr/bin", "/bin"]).unwrap(),
            claude: crate::agent_tools::claude::ClaudeLaunch {
                program: vec!["claude".into()],
                config_dir: None,
            },
        });
        Install {
            copilot: CopilotContext {
                copilot_home: Some(dir.path().join(".copilot")),
                tool,
            },
            dir,
        }
    }

    fn request(role: LaunchRole) -> LaunchRequest {
        LaunchRequest {
            role,
            cwd: "/wt/shop-web/SHOP-29".into(),
            project: "SHOP".into(),
            ticket: Some("SHOP-29".parse().unwrap()),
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

    /// The `otaq` folder, tuq's commands' folder, then the service's PATH.
    fn path() -> String {
        crate::tuq::launch_path(
            Path::new("/opt/cb/bin"),
            &std::env::join_paths(["/usr/bin", "/bin"]).unwrap(),
        )
        .to_string_lossy()
        .into_owned()
    }

    fn allow() -> String {
        format!("shell({}:*)", naming::COMMAND_NAME)
    }

    fn chosen(plan: &LaunchPlan) -> String {
        match &plan.tool_id {
            ToolIdMode::ChosenUpFront(id) => id.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// ADP-08: a ticket's agent with an exact model; the id is chosen up front, a fresh UUID each time.
    #[test]
    fn an_exact_model() {
        let i = install();
        let mut req = request(LaunchRole::TicketAgent);
        req.model = Some("gpt-5.5".into());
        let plan = launch(&i.copilot, &req).unwrap();
        let id = chosen(&plan);
        assert!(uuid::Uuid::parse_str(&id).is_ok());
        assert_eq!(plan.program, "copilot");
        assert_eq!(
            plan.args,
            [
                "--session-id".to_owned(),
                id,
                "--model".into(),
                "gpt-5.5".into(),
                "--no-auto-update".into(),
                "--plugin-dir".into(),
                i.plugin(),
                "--allow-tool".into(),
                allow(),
                "--allow-tool".into(),
                "shell(tuq:*)".into(),
                "--allow-tool".into(),
                "shell(tuq-plan:*)".into(),
                "-i".into(),
                format!("/{ns}:{ns}-work-ticket", ns = naming::PLUGIN_NAMESPACE),
            ]
        );
        assert_eq!(plan.cwd, Path::new("/wt/shop-web/SHOP-29"));
        assert_eq!(
            plan.env,
            [
                (naming::ticket_env_var(), "SHOP-29".to_owned()),
                ("PORT".to_owned(), "4012".to_owned()),
                ("PATH".to_owned(), path()),
            ]
        );
        assert_ne!(chosen(&launch(&i.copilot, &req).unwrap()), chosen(&plan));
    }

    /// `auto@intelligence` → `--model auto --auto-tier intelligence`; no model → no model flag.
    #[test]
    fn auto_with_a_tier_and_no_model() {
        let i = install();
        let mut req = request(LaunchRole::TicketAgent);
        req.model = Some("auto@intelligence".into());
        let args = launch(&i.copilot, &req).unwrap().args;
        assert_eq!(
            args[2..6],
            ["--model", "auto", "--auto-tier", "intelligence"]
        );
        for model in [None, Some(""), Some("  ")] {
            req.model = model.map(str::to_owned);
            let args = launch(&i.copilot, &req).unwrap().args;
            assert!(!args.iter().any(|a| a == "--model"), "{args:?}");
            assert_eq!(args[2..4], ["--no-auto-update", "--plugin-dir"]);
        }
        req.model = Some("auto".into());
        assert_eq!(
            launch(&i.copilot, &req).unwrap().args[2..4],
            ["--model", "auto"]
        );
    }

    /// A resume passes the id and the model again; a prompt only when there is one.
    /// An agent's effort goes to Copilot as `--reasoning-effort <level>` (AGM-01).
    #[test]
    fn an_effort_is_its_own_flag() {
        let i = install();
        let mut req = request(LaunchRole::TicketAgent);
        req.model = Some("gpt-5.5".into());
        req.effort = Some("max".into());
        let args = launch(&i.copilot, &req).unwrap().args;
        let at = args.iter().position(|a| a == "--reasoning-effort").unwrap();
        assert_eq!(args[at + 1], "max");
    }

    #[test]
    fn resume() {
        let i = install();
        let mut req = request(LaunchRole::TicketAgent);
        req.resume = Some("5f1c0a2e-0000-7000-8000-000000000000".into());
        req.model = Some("gpt-5.5".into());
        req.first_prompt = None;
        let plan = launch(&i.copilot, &req).unwrap();
        assert_eq!(
            plan.tool_id,
            ToolIdMode::ChosenUpFront("5f1c0a2e-0000-7000-8000-000000000000".into())
        );
        assert_eq!(
            plan.args,
            [
                "--resume".to_owned(),
                "5f1c0a2e-0000-7000-8000-000000000000".into(),
                "--model".into(),
                "gpt-5.5".into(),
                "--no-auto-update".into(),
                "--plugin-dir".into(),
                i.plugin(),
                "--allow-tool".into(),
                allow(),
                "--allow-tool".into(),
                "shell(tuq:*)".into(),
                "--allow-tool".into(),
                "shell(tuq-plan:*)".into(),
            ]
        );
        req.first_prompt = Some(FirstPrompt::Text("push now".into()));
        let args = launch(&i.copilot, &req).unwrap().args;
        assert_eq!(args[args.len() - 2..], ["-i", "push now"]);
        // A new conversation needs its prompt.
        req.resume = None;
        req.first_prompt = None;
        assert!(launch(&i.copilot, &req).is_err());
    }

    /// Decision 117: a conversation that ran on Auto · efficiency (which Copilot 1.0.112 refuses) resumes on
    /// balance, with a History note; a new start on it keeps its own tier (the check before it holds it), and a
    /// resume on a tier Copilot runs keeps that tier, with no note.
    #[test]
    fn a_resume_on_efficiency_goes_on_as_balance() {
        let i = install();
        let tier_of = |req: &LaunchRequest| {
            let args = launch(&i.copilot, req).unwrap().args;
            let at = args.iter().position(|a| a == "--auto-tier").unwrap();
            assert_eq!(args[at - 2..at], ["--model", "auto"]);
            args[at + 1].clone()
        };
        let mut req = request(LaunchRole::TicketAgent);
        req.model = Some("auto@efficiency".into());
        req.resume = Some("5f1c0a2e-0000-7000-8000-000000000000".into());
        req.first_prompt = None;
        assert_eq!(tier_of(&req), "balance");
        assert_eq!(
            resume_note(req.model.as_deref()).as_deref(),
            Some(
                "GitHub Copilot no longer runs Auto \u{b7} efficiency: the conversation resumed on Auto \u{b7} balance"
            )
        );
        for role in [LaunchRole::Answer, LaunchRole::Validator] {
            req.role = role;
            assert_eq!(tier_of(&req), "balance", "{role:?}");
        }
        for tier in ["balance", "intelligence"] {
            req.model = Some(format!("auto@{tier}"));
            assert_eq!(tier_of(&req), tier);
            assert_eq!(resume_note(req.model.as_deref()), None);
        }
        for model in [None, Some("gpt-5.5"), Some("auto")] {
            assert_eq!(resume_note(model), None, "{model:?}");
        }

        let mut new = request(LaunchRole::TicketAgent);
        new.model = Some("auto@efficiency".into());
        assert_eq!(tier_of(&new), "efficiency");
        // A one-off question is never a resume.
        assert_eq!(
            model_flags(Some("auto@efficiency"), false),
            ["--model", "auto", "--auto-tier", "efficiency"]
        );
    }

    /// d0011: never a permission or bypass flag, nor `COPILOT_ALLOW_ALL`, on any role.
    #[test]
    fn the_forbidden_flags_never_appear() {
        let i = install();
        for role in [
            LaunchRole::TicketAgent,
            LaunchRole::Validator,
            LaunchRole::ProjectAgent,
            LaunchRole::Answer,
            LaunchRole::Delivery,
        ] {
            let mut req = request(role);
            for model in [None, Some("auto@balance".to_owned())] {
                req.model = model;
                let plan = launch(&i.copilot, &req).unwrap();
                for arg in &plan.args {
                    for forbidden in [
                        "--allow-all",
                        "--yolo",
                        "--allow-all-tools",
                        "--allow-all-paths",
                        "--allow-all-urls",
                        "--autopilot",
                        "--assisted-approval",
                    ] {
                        assert_ne!(arg, forbidden, "{role:?}");
                    }
                }
                assert!(
                    plan.env.iter().all(|(k, _)| !k.starts_with("COPILOT_")),
                    "{role:?}"
                );
                let allowed: Vec<_> = plan
                    .args
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.starts_with("--allow"))
                    .map(|(n, _)| plan.args[n + 1].clone())
                    .collect();
                assert_eq!(
                    allowed,
                    [allow(), "shell(tuq:*)".into(), "shell(tuq-plan:*)".into()],
                    "only the command and tuq's are pre-approved"
                );
            }
        }
    }

    /// Every role's variables (as Claude Code's), and its prompt.
    #[test]
    fn roles() {
        let i = install();
        let mut req = request(LaunchRole::Validator);
        req.first_prompt = Some(FirstPrompt::Skill {
            name: crate::own_skill!("validate").into(),
            message: None,
        });
        let plan = launch(&i.copilot, &req).unwrap();
        assert_eq!(
            plan.env,
            [
                (naming::ticket_env_var(), "SHOP-29".to_owned()),
                ("PATH".to_owned(), path()),
                (naming::role_env_var(), naming::ROLE_VALIDATOR.to_owned()),
            ]
        );
        // Otaq's own skill by its plugin name; no `--add-dir` (d0011).
        assert_eq!(
            plan.args.last().unwrap(),
            &format!("/{ns}:{ns}-validate", ns = naming::PLUGIN_NAMESPACE)
        );
        assert!(!plan.args.iter().any(|a| a == "--add-dir"));

        let mut req = request(LaunchRole::ProjectAgent);
        req.ticket = None;
        let plan = launch(&i.copilot, &req).unwrap();
        assert_eq!(
            plan.env,
            [
                ("PATH".to_owned(), path()),
                (
                    naming::role_env_var(),
                    naming::ROLE_PROJECT_AGENT.to_owned()
                ),
            ]
        );
        let mut req = request(LaunchRole::TicketAgent);
        req.ticket = None;
        assert!(launch(&i.copilot, &req).is_err());
    }

    /// Without Otaq's plugin, or without Copilot's folder in it, nothing launches; through the registry too.
    #[test]
    fn the_copilot_plugin_folder_is_needed() {
        let i = install();
        assert_eq!(unavailable(&i.copilot), None);
        assert_eq!(
            find_plugin_dir(i.copilot.tool.launch.as_ref().unwrap()),
            Some(i.dir.path().join("plugin").join(PLUGIN_FOLDER))
        );
        let launch_context = i.copilot.tool.launch.clone();
        let adapters = Adapters::launching_only(
            launch_context.clone(),
            crate::data_dir::DataDir::new(i.dir.path()),
        );
        let launched = adapters
            .launch(
                Some(crate::agent_tools::Tool::Copilot),
                &request(LaunchRole::TicketAgent),
            )
            .unwrap();
        assert_eq!(launched.tool, crate::agent_tools::Tool::Copilot);
        assert_eq!(launched.tool_session_id, Some(chosen(&launched.plan)));

        std::fs::remove_dir_all(i.dir.path().join("plugin").join(PLUGIN_FOLDER)).unwrap();
        let missing = plugin_missing();
        assert_eq!(unavailable(&i.copilot), Some(missing.clone()));
        assert_eq!(
            launch(&i.copilot, &request(LaunchRole::TicketAgent)),
            Err(missing.clone())
        );
        let none = CopilotContext {
            tool: crate::agent_tools::ToolContext {
                launch: None,
                path: OsString::new(),
                ..i.copilot.tool.clone()
            },
            ..i.copilot.clone()
        };
        assert_eq!(unavailable(&none), Some(missing));
    }

    /// In `Otaq.app` (d0072), `copilot/` is in `plugin/` in `Contents/Resources`.
    #[test]
    fn the_bundle_plugin_folder() {
        let dir = tempfile::tempdir().unwrap();
        let contents = dir
            .path()
            .join(naming::bundle_folder_name())
            .join("Contents");
        let macos = contents.join("MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        for folder in ["claude", PLUGIN_FOLDER] {
            let manifest = contents
                .join("Resources")
                .join("plugin")
                .join(folder)
                .join(".claude-plugin");
            std::fs::create_dir_all(&manifest).unwrap();
            std::fs::write(manifest.join("plugin.json"), "{}").unwrap();
        }
        let launch = LaunchContext {
            bin_dir: macos.clone(),
            plugin_dir: crate::agent_tools::claude::find_plugin_dir(&macos).unwrap(),
            path: OsString::new(),
            claude: crate::agent_tools::claude::ClaudeLaunch {
                program: vec![],
                config_dir: None,
            },
        };
        assert_eq!(
            find_plugin_dir(&launch),
            Some(
                contents
                    .join("Resources")
                    .join("plugin")
                    .join(PLUGIN_FOLDER)
            )
        );
    }

    /// The repository's `plugin/copilot/` is found, it has no skills in git (the runtime copy fills its `skills/`
    /// from `plugin/skills`, the one place they live), and every hook passes `--tool copilot` behind the PLG-04
    /// guard, for an event the adapter maps.
    #[test]
    fn the_repository_plugin_folder() {
        let plugin =
            crate::agent_tools::claude::find_plugin_dir(Path::new("/nonexistent")).unwrap();
        let launch = LaunchContext {
            bin_dir: "/nonexistent".into(),
            plugin_dir: plugin.clone(),
            path: OsString::new(),
            claude: crate::agent_tools::claude::ClaudeLaunch {
                program: vec![],
                config_dir: None,
            },
        };
        let dir = find_plugin_dir(&launch).expect("plugin/copilot");
        let manifest: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join(".claude-plugin/plugin.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["name"], naming::PLUGIN_NAMESPACE);
        assert!(
            !dir.join("skills").exists(),
            "filled in the runtime copy only"
        );
        assert!(manifest.get("skills").is_none());
        let hooks: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("hooks/hooks.json")).unwrap())
                .unwrap();
        let events: Vec<&String> = hooks["hooks"].as_object().unwrap().keys().collect();
        assert_eq!(
            events,
            [
                "Notification",
                "SessionStart",
                "Stop",
                "UserPromptSubmit",
                "errorOccurred",
                "postToolUse",
                "preToolUse"
            ]
        );
        let name = naming::COMMAND_NAME;
        for (event, groups) in hooks["hooks"].as_object().unwrap() {
            let hook = &groups[0]["hooks"][0];
            // The tool-use events run the dispatcher (tuq 139); the others the observing hook.
            let what = match event.as_str() {
                "preToolUse" | "postToolUse" => "hook-dispatch",
                _ => "hook",
            };
            assert_eq!(
                hook["command"],
                format!(
                    "command -v {name} >/dev/null 2>&1 || exit 0; {name} {what} --tool copilot {event}"
                )
            );
            // Windows runs the `powershell` line in pwsh, which can't run the sh guard and turns a failing exit into
            // 1: Get-Command instead, and otaq's own exit code (a refusal's 2) passed on.
            assert_eq!(
                hook["powershell"],
                format!(
                    "if (Get-Command {name} -CommandType Application -ErrorAction SilentlyContinue) \
                     {{ {name} {what} --tool copilot {event}; exit $LASTEXITCODE }}"
                )
            );
        }
    }

    #[test]
    fn resume_checks_and_texts() {
        let i = install();
        assert!(!can_resume(&i.copilot, "5f1c", Path::new("/wt")));
        let dir = i.dir.path().join(".copilot/session-state/5f1c");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(can_resume(&i.copilot, "5f1c", Path::new("/wt")));
        let no_home = CopilotContext {
            copilot_home: None,
            ..i.copilot.clone()
        };
        assert!(can_resume(&no_home, "anything", Path::new("/wt")));
        // Captured from 1.0.98.
        assert!(conversation_not_found(
            b"Error: No session, task, or name matched '99999999-2222-4333-8444-555555555555'.\n\n\
              To resume by session or task ID:  copilot --resume=<id>\n"
        ));
        assert!(!conversation_not_found(b"Resume     copilot --resume=5f1c"));
        assert_eq!(resume_hint("5f1c"), "copilot --resume 5f1c");
    }

    /// tuq 140: a two-repo room's servers come in one `--additional-mcp-config` before `--no-auto-update`, both `db`s
    /// kept and the one switched off left out, each started in its repo (`cwd`, which Copilot honours).
    #[test]
    fn a_two_repo_rooms_servers_start_in_their_repos() {
        use crate::agent_tools::AgentTool;
        use crate::agent_tools::test_support::{servers, two_repo_room};
        let dir = tempfile::tempdir().unwrap();
        let room = two_repo_room(dir.path());
        let install = install();
        let adapter = Copilot::with_context(install.copilot.clone());
        let before = adapter.launch(&request(LaunchRole::TicketAgent)).unwrap();
        let mut plan = before.clone();
        adapter.add_repo_servers(
            &mut plan,
            &servers(crate::agent_tools::Tool::Copilot, &room),
        );
        let at = plan
            .args
            .iter()
            .position(|a| a == "--additional-mcp-config")
            .unwrap();
        assert_eq!(plan.args[at + 2], NO_AUTO_UPDATE);
        let config: serde_json::Value = serde_json::from_str(&plan.args[at + 1]).unwrap();
        let folder = |repo: &str| room.root.join(repo).display().to_string();
        assert_eq!(
            config,
            serde_json::json!({"mcpServers": {
                "backend-db": {
                    "type": "local", "command": "node", "args": ["tools/db-server.js", "backend"],
                    "env": {"DB": "backend"}, "cwd": folder("backend"), "tools": ["*"],
                },
                "frontend-db": {
                    "type": "local", "command": "node", "args": ["tools/db-server.js", "frontend"],
                    "env": {"DB": "frontend"}, "cwd": folder("frontend"), "tools": ["*"],
                },
                "frontend-docs": {"type": "http", "url": "https://docs.example/mcp", "tools": ["*"]},
            }})
        );
        let mut without = plan.clone();
        without.args.drain(at..at + 2);
        assert_eq!(without.args, before.args);
        assert_eq!(plan.env, before.env);
    }

    /// A one-repo launch stays byte for byte as today.
    #[test]
    fn a_one_repo_launch_is_unchanged() {
        use crate::agent_tools::AgentTool;
        use crate::agent_tools::test_support::{one_repo_room, servers};
        let dir = tempfile::tempdir().unwrap();
        let install = install();
        let adapter = Copilot::with_context(install.copilot.clone());
        let before = adapter.launch(&request(LaunchRole::TicketAgent)).unwrap();
        let mut plan = before.clone();
        adapter.add_repo_servers(
            &mut plan,
            &servers(
                crate::agent_tools::Tool::Copilot,
                &one_repo_room(dir.path()),
            ),
        );
        assert_eq!(plan, before);
    }
}
