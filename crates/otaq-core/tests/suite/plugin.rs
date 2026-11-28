//! Otaq's plugin folder `plugin/` (T-0073, PLG-01…PLG-05, GIT-08; AGM-07): Claude Code's hooks plugin in `plugin/claude/`
//! is valid JSON, every hook calls a
//! `otaq hook --tool claude <event>` the Claude Code adapter knows, and the skills exist with the steps the decisions require. Real
//! `claude` behaviour is checked by hand.

use std::path::{Path, PathBuf};

use otaq_core::agent_tools::Tool;
use otaq_core::agent_tools::WORK_TICKET_SKILL;
use otaq_core::agent_tools::claude::find_plugin_dir;
use otaq_core::agent_tools::claude::hooks::HookEvent;
use otaq_core::board::settings::WorkflowStep;
use otaq_core::naming;
use serde_json::Value;

/// How the skills name the commit skill: as Otaq's `commit`, which every session has from Otaq's plugin, never in one
/// tool's syntax and never by a copy's name (ADP-05, T4).
const COMMIT_STEP: &str = "with Otaq's `commit` skill";

fn plugin() -> PathBuf {
    find_plugin_dir(Path::new("/nonexistent")).expect("the repository's plugin folder")
}

fn json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A shipped skill's folder in the plugin: `work-ticket` for Otaq's `otaq:work-ticket`, a folder's name as it is.
fn folder(name: &str) -> &str {
    otaq_core::skills::own_folder(name).unwrap_or(name)
}

/// The front matter's `name:` and the body of a SKILL.md.
fn skill(name: &str) -> (String, String) {
    let path = otaq_core::runtime::shipped_skills(&plugin())
        .join(folder(name))
        .join("SKILL.md");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let rest = text.strip_prefix("---\n").expect("front matter");
    let (front, body) = rest.split_once("\n---\n").expect("front matter end");
    let field = |key: &str| {
        front
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{key}: ")))
            .unwrap_or_else(|| panic!("{name}: no {key}"))
            .to_owned()
    };
    assert!(!field("description").is_empty());
    (field("name"), body.to_owned())
}

/// The front matter of a SKILL.md, as `key: value` lines.
fn front_matter(name: &str) -> Vec<(String, String)> {
    let path = otaq_core::runtime::shipped_skills(&plugin())
        .join(folder(name))
        .join("SKILL.md");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let rest = text.strip_prefix("---\n").expect("front matter");
    let (front, _) = rest.split_once("\n---\n").expect("front matter end");
    front
        .lines()
        .filter_map(|l| l.split_once(": "))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

/// Every skill folder in the plugin.
fn skill_names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(otaq_core::runtime::shipped_skills(&plugin()))
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Claude Code's plugin folder holds its manifest and hooks in git; the shipped skills live once, beside it in
/// `plugin/skills/` (the `otaq-skills` submodule, its skills in its `skills/`), and the runtime copy fills the
/// plugin's own `skills/` from there (`crate::runtime`).
#[test]
fn the_manifest_names_the_plugin_namespace() {
    let claude = plugin().join("claude");
    let manifest = json(&claude.join(".claude-plugin").join("plugin.json"));
    assert_eq!(manifest["name"], naming::PLUGIN_NAMESPACE);
    assert_eq!(manifest["license"], "FSL-1.1-MIT");
    assert!(manifest.get("skills").is_none());
    let mut entries: Vec<String> = std::fs::read_dir(&claude)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(entries, [".claude-plugin", "hooks"]);
    assert!(
        otaq_core::runtime::shipped_skills(&plugin())
            .join(folder(WORK_TICKET_SKILL))
            .is_dir()
    );
}

#[test]
fn every_hook_runs_an_accepted_otaq_hook_event() {
    let hooks = json(&plugin().join("claude").join("hooks").join("hooks.json"));
    let events = hooks["hooks"].as_object().expect("hooks object");
    let mut wired: Vec<HookEvent> = Vec::new();
    for (event, groups) in events {
        // The dispatcher's events (tuq 139) are checked by `the_dispatcher_runs_on_tool_use_events`.
        if DISPATCH_EVENTS.contains(&event.as_str()) {
            continue;
        }
        let parsed: HookEvent = event
            .parse()
            .unwrap_or_else(|_| panic!("{event} isn't an event `hook` accepts"));
        wired.push(parsed);
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                assert_eq!(hook["type"], "command");
                let command = hook["command"].as_str().unwrap();
                let call = format!(
                    "{} hook --tool {} {event}",
                    naming::COMMAND_NAME,
                    Tool::Claude.as_str()
                );
                assert!(command.ends_with(&call), "{command}");
                // Without the command installed, the hook is a no-op rather than an error.
                assert!(
                    command.starts_with(&format!("command -v {} ", naming::COMMAND_NAME)),
                    "{command}"
                );
                assert!(hook["timeout"].as_u64().unwrap() <= 10);
            }
        }
    }
    wired.sort();
    assert_eq!(
        wired,
        HookEvent::ALL,
        "Notification, Stop, StopFailure, UserPromptSubmit, SessionStart"
    );
}

/// Claude Code's events the dispatcher runs on (tuq 139).
const DISPATCH_EVENTS: [&str; 2] = ["PreToolUse", "PostToolUse"];

/// Each plugin's hook file names the dispatcher (tuq 139, several-repos piece 8): `otaq hook-dispatch --tool <tool>
/// <event>` on the tool-use events, beside the observing `otaq hook`, a no-op without the command installed, with a
/// limit long enough for the repos' own hooks behind it.
#[test]
fn the_dispatcher_runs_on_tool_use_events() {
    let claude = json(&plugin().join("claude").join("hooks").join("hooks.json"));
    let copilot = json(&plugin().join("copilot").join("hooks").join("hooks.json"));
    let codex = json(
        &plugin()
            .join("codex")
            .join(".codex-plugin")
            .join("plugin.json"),
    );
    let cases = [
        (Tool::Claude, &claude["hooks"], &DISPATCH_EVENTS[..]),
        (
            Tool::Copilot,
            &copilot["hooks"],
            &["preToolUse", "postToolUse"][..],
        ),
        (Tool::Codex, &codex["hooks"]["hooks"], &["PreToolUse"][..]),
    ];
    for (tool, hooks, events) in cases {
        let mut dispatching: Vec<&str> = hooks
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, groups)| groups.to_string().contains(" hook-dispatch "))
            .map(|(event, _)| event.as_str())
            .collect();
        dispatching.sort_unstable();
        let mut expected = events.to_vec();
        expected.sort_unstable();
        assert_eq!(dispatching, expected, "{tool}");
        for event in events {
            let groups = hooks[event].as_array().unwrap();
            assert_eq!(groups.len(), 1, "{tool} {event}");
            let hook = &groups[0]["hooks"][0];
            assert_eq!(hook["type"], "command");
            assert_eq!(
                hook["command"],
                format!(
                    "command -v {c} >/dev/null 2>&1 || exit 0; {c} hook-dispatch --tool {} {event}",
                    tool.as_str(),
                    c = naming::COMMAND_NAME
                ),
                "{tool} {event}"
            );
            if let Some(key) = windows_key(tool) {
                assert_eq!(
                    hook[key],
                    windows_command(&format!("hook-dispatch --tool {} {event}", tool.as_str())),
                    "{tool} {event}"
                );
            }
            assert!(hook["timeout"].as_u64().unwrap() >= 60, "{tool} {event}");
            assert!(
                groups[0].get("matcher").is_none(),
                "every tool use, {tool} {event}"
            );
        }
    }
    let opencode =
        std::fs::read_to_string(plugin().join("opencode").join("repo-hooks.js")).unwrap();
    assert!(
        opencode.contains(r#"["hook-dispatch", "--tool", "opencode", "--repos"]"#),
        "{opencode}"
    );
}

/// The key of the line a tool runs on Windows instead of `command`: Copilot's `powershell` (run in pwsh) and Codex's
/// `commandWindows` (run in the session's PowerShell). Claude Code runs `command` in Git Bash on Windows, which runs
/// the sh guard, so it has none.
fn windows_key(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Copilot => Some("powershell"),
        Tool::Codex => Some("commandWindows"),
        _ => None,
    }
}

/// The Windows line of a hook that runs `otaq <call>`: PowerShell can't run the sh guard (`command -v` and `|| exit
/// 0` are errors there) and turns a failing native exit into 1, so it looks for the command with Get-Command and exits
/// with the command's own code (a refusal's 2, whose reason on stderr the tool shows).
fn windows_command(call: &str) -> String {
    format!(
        "if (Get-Command {c} -CommandType Application -ErrorAction SilentlyContinue) {{ {c} {call}; exit $LASTEXITCODE }}",
        c = naming::COMMAND_NAME
    )
}

/// Every hook of the three plugins' files: its tool, its event and its entry.
fn every_plugin_hook() -> Vec<(Tool, String, Value)> {
    let files = [
        (
            Tool::Claude,
            json(&plugin().join("claude").join("hooks").join("hooks.json"))["hooks"].clone(),
        ),
        (
            Tool::Copilot,
            json(&plugin().join("copilot").join("hooks").join("hooks.json"))["hooks"].clone(),
        ),
        (
            Tool::Codex,
            json(
                &plugin()
                    .join("codex")
                    .join(".codex-plugin")
                    .join("plugin.json"),
            )["hooks"]["hooks"]
                .clone(),
        ),
    ];
    let mut out = Vec::new();
    for (tool, hooks) in files {
        for (event, groups) in hooks.as_object().unwrap() {
            for group in groups.as_array().unwrap() {
                for hook in group["hooks"].as_array().unwrap() {
                    out.push((tool, event.clone(), hook.clone()));
                }
            }
        }
    }
    out
}

/// The `otaq …` call of a hook's sh line, after its guard.
fn call_of(command: &str) -> &str {
    let guard = format!(
        "command -v {c} >/dev/null 2>&1 || exit 0; {c} ",
        c = naming::COMMAND_NAME
    );
    command
        .strip_prefix(&guard)
        .unwrap_or_else(|| panic!("{command}"))
}

/// Every Otaq hook Copilot and Codex run on Windows has its PowerShell line, the same call as its sh line: the
/// observing hooks too, which otherwise print PowerShell's errors at every event. Claude Code's have none.
#[test]
fn every_hook_has_its_windows_line() {
    let hooks = every_plugin_hook();
    assert_eq!(hooks.len(), 7 + 7 + 6);
    for (tool, event, hook) in hooks {
        let call = call_of(hook["command"].as_str().unwrap()).to_owned();
        match windows_key(tool) {
            Some(key) => assert_eq!(hook[key], windows_command(&call), "{tool} {event}"),
            None => {
                for key in ["powershell", "commandWindows", "bash"] {
                    assert!(hook.get(key).is_none(), "{tool} {event} {key}");
                }
            }
        }
    }
}

/// Where `program` is on PATH, if it is.
#[cfg(unix)]
fn on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|p| p.is_file())
}

/// Each hook line, run as the tool runs it, passes a refusal on: `otaq`'s exit 2 and its stderr; without `otaq` on
/// PATH it is a no-op (exit 0, nothing on stderr). The sh lines through `sh -c`; the Windows lines through `pwsh -nop
/// -nol -c` (Copilot's own call) only where pwsh is installed, which isn't the case on every Mac.
#[cfg(unix)]
#[test]
fn the_hook_lines_pass_on_a_refusal() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let stub = bin.join(naming::COMMAND_NAME);
    std::fs::write(&stub, "#!/bin/sh\necho \"refused: $*\" >&2\nexit 2\n").unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let system = "/usr/bin:/bin";
    let with = format!("{}:{system}", bin.display());
    let run = |shell: &[&str], line: &str, path: &str| {
        let out = Command::new(shell[0])
            .args(&shell[1..])
            .arg(line)
            .env_clear()
            .env("PATH", path)
            .env("HOME", dir.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let pwsh = on_path("pwsh").map(|p| p.display().to_string());
    if pwsh.is_none() {
        eprintln!("pwsh isn't installed: the Windows lines are checked by their text only");
    }
    for (tool, event, hook) in every_plugin_hook() {
        let command = hook["command"].as_str().unwrap();
        let refused = Some(2);
        let reason = format!("refused: {}\n", call_of(command));
        assert_eq!(
            run(&["sh", "-c"], command, &with),
            (refused, reason.clone()),
            "{tool} {event}"
        );
        assert_eq!(
            run(&["sh", "-c"], command, system),
            (Some(0), String::new()),
            "{tool} {event}"
        );
        if let (Some(pwsh), Some(key)) = (&pwsh, windows_key(tool)) {
            let line = hook[key].as_str().unwrap();
            let shell = [pwsh.as_str(), "-nop", "-nol", "-c"];
            assert_eq!(
                run(&shell, line, &with),
                (refused, reason),
                "{tool} {event}"
            );
            assert_eq!(
                run(&shell, line, system),
                (Some(0), String::new()),
                "{tool} {event}"
            );
        }
    }
}

#[test]
fn work_ticket_teaches_the_whole_path_to_the_next_stage() {
    let (name, body) = skill(WORK_TICKET_SKILL);
    assert_eq!(name, folder(WORK_TICKET_SKILL));
    let cmd = naming::COMMAND_NAME;
    let prime = body.find(&format!("`{cmd} prime`")).expect("prime first");
    let commit = body.find(COMMIT_STEP).expect("the Commit skill");
    let submit = body
        .find(&format!("{cmd} stage next --stdin"))
        .expect("stage next with stdin");
    let done = body
        .find(&format!("{cmd} stage done --stdin"))
        .expect("stage done when there is nothing to deliver");
    assert!(
        prime < commit && commit < submit && submit < done,
        "prime → commit → stage next, then when stage done fits"
    );
    for needle in [
        "Follow the Agent instructions",
        "never remove",
        "you committed nothing",
        "It is refused once the branch has commits",
        &format!("{cmd} ask human --stdin"),
        "Don't push unless the user asks",
        "Long text always goes through stdin",
    ] {
        assert!(body.contains(needle), "work-ticket must say {needle:?}");
    }
}

#[test]
fn the_commit_skill_commits_everything_and_pushes_only_when_asked() {
    let (name, body) = skill("commit");
    assert_eq!(name, "commit");
    for needle in [
        "git add -A",
        "SHOP-19: ",
        "Don't push unless the user asks",
        "never use\n   `--no-verify`",
    ] {
        assert!(body.contains(needle), "commit must say {needle:?}");
    }
}

/// The Commit skill follows the Agent instructions on how commits are written, as `push` does, and reads them from
/// `prime` itself when nothing ran it in this session; they never decide whether everything is committed or pushed.
#[test]
fn the_commit_skill_follows_the_agent_instructions_on_how_commits_are_written() {
    let (_, body) = skill("commit");
    let text = flat(&body);
    let cmd = naming::COMMAND_NAME;
    for needle in [
        format!("**Follow the Agent instructions** that `{cmd} prime` prints"),
        format!("If you haven't read `{cmd} prime` in this session, run it now"),
        "the message format (for example Conventional Commits) and how the work is split into commits".to_owned(),
        "They never decide whether to commit everything".to_owned(),
        "never make you push".to_owned(),
        "Unless the instructions say otherwise".to_owned(),
    ] {
        assert!(text.contains(&needle), "commit must say {needle:?}");
    }
    let follow = body.find("**Follow the Agent instructions**").unwrap();
    let add = body.find("git add -A").unwrap();
    assert!(follow < add, "the instructions are read before committing");
}

/// A skill's body with each command continued on the next line (a `\` line end) joined into one line.
fn joined(body: &str) -> String {
    let mut out = String::new();
    let mut continued = false;
    for line in body.lines() {
        let line = if continued { line.trim_start() } else { line };
        match line.strip_suffix('\\') {
            Some(part) => out.push_str(part),
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
        continued = line.ends_with('\\');
    }
    out
}

/// Every `ask human` command in a skill keeps the question on stdin (PLG-05), also when it continues over lines.
fn assert_every_ask_human_reads_stdin(body: &str) {
    let cmd = naming::COMMAND_NAME;
    for line in joined(body).lines().filter(|l| l.contains("ask human")) {
        assert!(
            !line.contains(&format!("{cmd} ask human")) || line.contains("--stdin"),
            "{line}"
        );
    }
}

/// T-0164, T-0087 (PLG-06, d0061), T-0376 (ATT-17): a skill teaches both forms of a question to the user, with the
/// rules for options and a pros-and-cons note on each, and keeps the question text on stdin (PLG-05).
fn assert_teaches_answer_options(skill_name: &str, options_example: &str, open_example: &str) {
    let (_, body) = skill(skill_name);
    let cmd = naming::COMMAND_NAME;
    let with_options = format!("{cmd} ask human {options_example} --stdin");
    assert!(
        joined(&body).contains(&with_options),
        "{skill_name}: the options example"
    );
    assert!(
        body.contains(&format!(
            "{cmd} ask human --stdin <<'QUESTION'\n{open_example}"
        )),
        "{skill_name}: the open-question example"
    );
    for needle in [
        "**2–4 options**",
        "short label",
        "recommend one when there is a sensible default",
        "Never invent options for an open question",
        "The question text always goes through stdin",
        "Agent instructions take precedence",
        "each option's pros and\n  cons in its `--note`, right after its `--option`",
        "Give every option one",
        "at most about 200 characters",
        "only the short labels and notes are arguments",
    ] {
        assert!(body.contains(needle), "{skill_name} must say {needle:?}");
    }
    assert_every_ask_human_reads_stdin(&body);
}

#[test]
fn work_ticket_teaches_answer_options() {
    assert_teaches_answer_options(
        WORK_TICKET_SKILL,
        "--option \"Postmark\" --note \"Already sends password resets: no new account or keys. Costs more per email.\" \
         --option \"SES\" --note \"Cheapest at volume, but needs AWS setup and domain checks first.\" \
         --option \"Resend\" --note \"Simple API, but a new account and a new vendor to manage.\" --recommended 1",
        "What should",
    );
}

/// T-0376 (DEC-07, d0084): work-ticket checks the ticket for gaps before any code, asks what changes what gets
/// built one question at a time with a note on every option, and asks nothing about a clear ticket.
#[test]
fn work_ticket_checks_the_ticket_before_any_code() {
    let (_, body) = skill(WORK_TICKET_SKILL);
    let text = flat(&body);
    let order = [
        "3. **Check the ticket before you build**",
        "4. **Plan, then implement**",
        "## Check the ticket first",
        "**It changes what gets built**",
        "**It only changes how you build it**",
        "**Most tickets are clear: then ask nothing and go straight on.**",
        "**One question at a time, most important first.**",
        "\"Question 1 of 3\"",
        "**Offer options, each with its pros and cons**",
        "**Write no code while a gap-check question is open.**",
        "Question 1 of 2: SHOP-31 says",
        "## Product questions while you work: record, or ask only if you can't go on",
    ];
    let mut at = 0;
    for step in order {
        let found = text[at..]
            .find(step)
            .unwrap_or_else(|| panic!("work-ticket must say {step:?} after the step before"));
        at += found;
    }
}

/// work-ticket proves what it builds: its gap check lists the criteria (inferred ones marked), each is proven by the
/// ladder (the project's tests, its own browser tooling, then a manual check with exact steps, never a new tool), a
/// bug is reproduced before any code and again after, and a finding that comes back has its idea tested first.
#[test]
fn work_ticket_proves_each_criterion_and_reproduces_bugs() {
    let (_, body) = skill(WORK_TICKET_SKILL);
    let text = flat(&body);
    let order = [
        "4. **Plan, then implement**",
        "**prove each criterion**",
        "**one line per criterion**",
        "**If a finding repeats one from an earlier round**",
        "## Prove it works",
        "never install a tool to climb higher",
        "**The project's own tests**",
        "**Browser tooling the project already has**",
        "**The running app**",
        "**A manual check**",
        "### Run the app",
        "### Write down what you drove",
        "**Reproduce it before you change any code**",
        "**Fix it where it starts**",
        "**Run the same repro again**",
        "in the same commit",
        "## When a finding comes back",
        "**Write the idea down**",
        "**Test it directly**",
        "A finding that is new in this round is a new bug",
        "## Check the ticket first",
        "**What will prove it's done?**",
        "marked `(inferred)`",
    ];
    let mut at = 0;
    for step in order {
        let found = text[at..]
            .find(step)
            .unwrap_or_else(|| panic!("work-ticket must say {step:?} after the step before"));
        at += found;
    }
}

/// Agents run the app, verification guide (T3): work-ticket proves a criterion in the running app before a manual check: it starts the
/// Run with `run start --wait` (adding a missing run command with `run set`; with several apps, T4, it names each and
/// starts the ones the criterion needs), uses the ticket's database, drives the
/// app as the verification guide at `docs/verify/` says, keeps the evidence in the resource folder, stops what it
/// started before `stage next` and never the user's Run. Then it writes down what it drove: the guide's README when
/// there is none, a file per feature it lacks, an update when the way to a feature changed; a follow-up ticket and a
/// manual check when that is too big. Helpers get no Run.
#[test]
fn work_ticket_proves_in_the_running_app_and_grows_the_guide() {
    let (_, body) = skill(WORK_TICKET_SKILL);
    let text = flat(&body);
    let cmd = naming::COMMAND_NAME;
    let order = [
        "**The running app**".to_owned(),
        "**A manual check**".to_owned(),
        "### Run the app".to_owned(),
        format!("**Start it** with `{cmd} run start --wait`"),
        format!("`{cmd} run set --command \"<cmd>\"`"),
        "If the user already started the app for this ticket, you use theirs.".to_owned(),
        "**It runs code from before your change?**".to_owned(),
        format!("Restart it with `{cmd} run restart --wait`: same command and port, and it stays theirs"),
        "Never start a copy of the app yourself on a port you pick".to_owned(),
        "**Several apps**".to_owned(),
        "start the apps the criterion needs".to_owned(),
        format!("`{cmd} run start api --wait`"),
        format!("`{cmd} run start web --wait`"),
        "finds the others at `$OTAQ_PORT_<NAME>`".to_owned(),
        format!("`{cmd} run set worker --command \"<cmd>\"`"),
        "**Use this ticket's data.**".to_owned(),
        format!("`${}`", naming::db_name_env_var()),
        "**Drive it as the verification guide says**: `docs/verify/` in the repository, or where the project's notes \
         say the guide lives"
            .to_owned(),
        "**Keep the evidence**".to_owned(),
        format!(
            "`{cmd} run log > \"${}/run.txt\"`",
            naming::resource_dir_env_var()
        ),
        format!("**Stop what you started** with `{cmd} run stop` before `{cmd} stage next`"),
        "Never stop a Run the user started".to_owned(),
        "never write in your comment that the app was \"left running\"".to_owned(),
        "### Write down what you drove".to_owned(),
        "**No `docs/verify/README.md` yet**".to_owned(),
        "the seed data an empty database needs".to_owned(),
        "**A feature the guide lacks**: add its file".to_owned(),
        "how to reach it, how to drive it, what proves it works".to_owned(),
        "**You changed how a feature is reached**".to_owned(),
        format!("file a follow-up with `{cmd} create \"Title\" --stdin`"),
        "with a manual check this time".to_owned(),
        "## Rules".to_owned(),
        format!("**Stop the Run you started** (`{cmd} run stop`)"),
        "Helpers get no Run".to_owned(),
    ];
    let mut at = 0;
    for step in &order {
        let found = text[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("work-ticket must say {step:?} after the step before"));
        at += found;
    }
}

/// Agents run the app, verification guide (T3): Validate proves findings in the running app the same way, stays read-only (starting the
/// app writes no tracked file; it never adds a run command), stops what it started before the verdict, and never
/// counts edits under `docs/verify/` as out of scope.
#[test]
fn validate_proves_in_the_running_app_and_keeps_the_guide_in_scope() {
    let (_, body) = skill("validate");
    let text = flat(&body);
    let cmd = naming::COMMAND_NAME;
    let order = [
        "leftovers and out-of-scope edits".to_owned(),
        "Edits under `docs/verify/` (the verification guide, see \"Run the app\") are never out of scope".to_owned(),
        "Prove each finding before it fails the ticket".to_owned(),
        "a request to the running app (see \"Run the app\")".to_owned(),
        "## Run the app".to_owned(),
        format!("**Start it** with `{cmd} run start --wait`"),
        format!("restart it with `{cmd} run restart --wait` (it stays theirs), never a copy on a port you pick"),
        "Starting the app is not a change: it writes no tracked file".to_owned(),
        format!("don't add one (`{cmd} run set` saves a setting): make it a manual check"),
        "start the ones the finding needs, each by name".to_owned(),
        format!("`{cmd} run start api --wait`"),
        "**Drive it as the verification guide says**: `docs/verify/`".to_owned(),
        format!("`${}`", naming::db_name_env_var()),
        "**Keep the evidence**".to_owned(),
        format!(
            "`{cmd} run log > \"${}/run.txt\"`",
            naming::resource_dir_env_var()
        ),
        format!("**Stop what you started** with `{cmd} run stop` before your verdict"),
        "Never stop a Run the user started".to_owned(),
        "## Long output".to_owned(),
        "## Rules".to_owned(),
        format!("Starting the app with `{cmd} run start` is not a change"),
    ];
    let mut at = 0;
    for step in &order {
        let found = text[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("validate must say {step:?} after the step before"));
        at += found;
    }
}

/// T-0087 (REV-05, PLG-02, PLG-03; AGM-12): address-review reads the feedback after prime, then commits and ends its
/// stage with `stage next`.
#[test]
fn address_review_reads_the_feedback_fixes_commits_and_submits() {
    let (name, body) = skill("address-review");
    assert_eq!(name, "address-review");
    let cmd = naming::COMMAND_NAME;
    let order = [
        format!("`{cmd} prime`"),
        "Follow the Agent instructions".to_owned(),
        format!("`{cmd} review feedback`"),
        "Fix every comment".to_owned(),
        COMMIT_STEP.to_owned(),
        format!("{cmd} stage next --stdin"),
    ];
    let mut at = 0;
    for step in &order {
        let found = body[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("address-review must say {step:?} after the step before"));
        at += found;
    }
    assert!(body.contains("Don't push unless the user asks"));
    assert_teaches_answer_options(
        "address-review",
        "--option \"Add a setting\" --note \"Users can pick their page size; a new Settings row and a migration.\" \
         --option \"Keep 20\" --note \"No new setting to maintain, but the review comment stays unaddressed.\" \
         --recommended 1",
        "What should",
    );
}

/// T-0090 (GIT-03, d0038; AGM-12): restack merges the target prime names into the branch (never a rebase), resolves,
/// commits and ends its stage with `stage next`.
#[test]
fn restack_merges_the_target_in_resolves_commits_and_submits() {
    let (name, body) = skill("restack");
    assert_eq!(name, "restack");
    let cmd = naming::COMMAND_NAME;
    let order = [
        format!("`{cmd} prime`"),
        "Follow the Agent instructions".to_owned(),
        "Merge the target into your branch".to_owned(),
        "git merge main".to_owned(),
        "Resolve every conflict".to_owned(),
        COMMIT_STEP.to_owned(),
        format!("{cmd} stage next --stdin"),
    ];
    let mut at = 0;
    for step in &order {
        let found = body[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("restack must say {step:?} after the step before"));
        at += found;
    }
    for needle in [
        "Don't push unless the user asks",
        "never stash",
        "never rebase",
        "never `--no-verify`",
        "Long text always goes through stdin",
    ] {
        assert!(body.contains(needle), "restack must say {needle:?}");
    }
    assert!(!body.contains("git rebase"), "restack never rebases");
}

/// T-0140 (REV-10, PLG-05, d0050; T-0415 FLW-21): open-pr proposes after prime, waits for the confirmation (the
/// user's in click mode, Otaq's at once in automatic mode), and only then pushes and reports the PR; provider
/// detection follows the remote URL.
#[test]
fn open_pr_proposes_first_and_pushes_only_after_the_confirmation() {
    let (name, body) = skill("open-pr");
    assert_eq!(name, "open-pr");
    let cmd = naming::COMMAND_NAME;
    let order = [
        format!("`{cmd} prime`"),
        "Follow the Agent instructions".to_owned(),
        "github.com".to_owned(),
        "dev.azure.com".to_owned(),
        "your own Open PR skill".to_owned(),
        format!("{cmd} pr propose --stdin"),
        "End your turn".to_owned(),
        "The user confirmed".to_owned(),
        "git push".to_owned(),
        "gh pr create".to_owned(),
        "az repos pr create".to_owned(),
        format!("{cmd} pr opened"),
    ];
    let mut at = 0;
    for step in &order {
        let found = body[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("open-pr must say {step:?} after the step before"));
        at += found;
    }
    for needle in [
        "Never push before Otaq tells you the proposal is confirmed",
        "visualstudio.com",
        &format!("{}/SHOP-18-", naming::PLUGIN_NAMESPACE),
        "Never store, print or ask for a token",
        "Long text always goes through stdin",
    ] {
        assert!(body.contains(needle), "open-pr must say {needle:?}");
    }
}

/// T-0140 (REV-14, d0041, d0050): push proposes the new commits' messages, then pushes after the confirmation.
#[test]
fn push_proposes_the_new_commits_and_pushes_after_the_confirmation() {
    let (name, body) = skill("push");
    assert_eq!(name, "push");
    let cmd = naming::COMMAND_NAME;
    let order = [
        format!("`{cmd} prime`"),
        "Follow the Agent instructions".to_owned(),
        format!("{cmd} pr propose --stdin"),
        "End your turn".to_owned(),
        "The user confirmed".to_owned(),
        "git push origin".to_owned(),
        format!("{cmd} pr opened"),
    ];
    let mut at = 0;
    for step in &order {
        let found = body[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("push must say {step:?} after the step before"));
        at += found;
    }
    assert!(body.contains("never with `--force`"));
}

/// Decision 033 (issue 03): a skill that commits doesn't push unless the user asks, with no "override" words, and
/// says how to push: wait for the push however long the pre-push hook takes, report what it really said, never bypass
/// a refusal with `--no-verify`, and ask the user how to go on. "Never open a PR, never merge" stays.
#[test]
fn committing_skills_push_only_when_the_user_asks_and_wait_for_the_pre_push_hook() {
    let cmd = naming::COMMAND_NAME;
    for name in [WORK_TICKET_SKILL, "commit", "address-review", "restack"] {
        let (_, body) = skill(name);
        let text = flat(&body);
        assert!(
            !text.contains("Never push"),
            "{name} must not say \"Never push\" any more"
        );
        for needle in [
            "Don't push unless the user asks",
            "a plain request is enough",
            "wait for `git push` to finish, however long the project's pre-push hook takes",
            "report what it really said",
            "`git ls-remote origin <branch>`",
            "`--no-verify`",
            &format!("ask how to go on with `{cmd} ask human --stdin`"),
        ] {
            assert!(text.contains(needle), "{name} must say {needle:?}");
        }
        if name != "commit" {
            assert!(
                text.contains("**Never open a PR, never merge"),
                "{name} still never opens a PR or merges"
            );
        }
    }
}

/// Decisions 033 and 034 (issue 03): the delivery skills push only after Otaq's go-ahead, wait for the pre-push hook
/// however long it takes, report the real result, and never bypass a refusal.
#[test]
fn delivery_skills_wait_for_the_pre_push_hook_and_never_bypass_it() {
    let cmd = naming::COMMAND_NAME;
    for name in ["push", "open-pr"] {
        let (_, body) = skill(name);
        let text = flat(&body);
        for needle in [
            "**Wait for the push to finish**",
            "however long the project's pre-push hook takes",
            "report only what git really said",
            "`git ls-remote origin <branch>`",
            "never bypass it with `--no-verify`",
            &format!("`{cmd} ask human --stdin`, ask how to go on"),
            "never with `--force` or `--no-verify`",
        ] {
            assert!(text.contains(needle), "{name} must say {needle:?}");
        }
    }
}

/// A hook that asks in the terminal can't pass in an agent's session either: the skills that commit and push name it
/// to the user in the words the ticket's refusal uses, and don't retry it.
#[test]
fn skills_name_a_hook_that_asks_in_the_terminal() {
    let product = naming::PRODUCT_NAME;
    for (name, hook) in [
        ("commit", "pre-commit"),
        ("commit", "pre-push"),
        ("push", "pre-push"),
        ("open-pr", "pre-push"),
    ] {
        let (_, body) = skill(name);
        let text = flat(&body);
        for needle in [
            format!("Your {hook} hook asks a question in the"),
            format!(
                "{product} can't answer it. Make the hook skip its question when there's no terminal, or do"
            ),
            "/dev/tty: No such device or address".to_owned(),
            "Device not configured".to_owned(),
            "don't retry".to_owned(),
        ] {
            assert!(text.contains(&needle), "{name} must say {needle:?}");
        }
    }
}

/// T-0140 (MSG-03, d0030): answer-question answers only and replies with `answer <ID> --stdin`.
#[test]
fn answer_question_changes_nothing_and_ends_with_answer() {
    let (name, body) = skill("answer-question");
    assert_eq!(name, "answer-question");
    let cmd = naming::COMMAND_NAME;
    let prime = body.find(&format!("`{cmd} prime`")).expect("prime first");
    let answer = body
        .find(&format!("{cmd} answer "))
        .expect("answer with the ID");
    assert!(prime < answer);
    for needle in [
        "Follow the Agent instructions",
        "You change nothing",
        &format!("don't run `{cmd} stage next`"),
        "don't commit",
        "don't push",
        "--stdin <<'ANSWER'",
    ] {
        assert!(body.contains(needle), "answer-question must say {needle:?}");
    }
}

/// T-0191 (PLG-08, d0063): the validate skill is the default Validate skill, user-invoked only, a read-only judge
/// that reads `prime --validate`, checks the description, the checks and leftovers, writes notes for gaps another
/// ticket covers or this one doesn't ask for, and ends with `check pass|fail --stdin`.
#[test]
fn validate_is_a_read_only_judge_that_ends_with_a_verdict() {
    let (name, body) = skill("validate");
    assert_eq!(name, "validate");
    assert_eq!(
        WorkflowStep::Validate.own_skill(),
        otaq_core::skills::own_name(&name)
    );
    assert!(
        front_matter("validate")
            .contains(&("disable-model-invocation".to_owned(), "true".to_owned()))
    );
    let cmd = naming::COMMAND_NAME;
    let order = [
        "read-only judge".to_owned(),
        format!("`{cmd} prime --validate`"),
        "Follow the Agent instructions".to_owned(),
        "against the description".to_owned(),
        "infer reasonable ones".to_owned(),
        "**each review comment**".to_owned(),
        "the diff already holds every merged piece".to_owned(),
        "Decide which checks to run".to_owned(),
        "obvious ones".to_owned(),
        "Look beyond the diff when it touches something shared".to_owned(),
        "the one fact the\n   change is safe because of".to_owned(),
        "leftovers and out-of-scope edits".to_owned(),
        "Prove each finding before it fails the ticket".to_owned(),
        "it is a **note**, never a failure".to_owned(),
        "Never add the test yourself".to_owned(),
        "one line per finding, with its file and line".to_owned(),
        "**covered by a linked ticket** is a **note**, never a failure".to_owned(),
        "Note: UI for adding items: covered by SHOP-41".to_owned(),
        "**not asked for by this ticket**".to_owned(),
        "Note: Not covered by any ticket: removing items".to_owned(),
        format!("{cmd} check fail --stdin"),
        format!("{cmd} check pass --stdin"),
    ];
    let mut at = 0;
    for step in &order {
        let found = body[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("validate must say {step:?} after the step before"));
        at += found;
    }
    for needle in [
        "Never edit, create or delete files, never commit, and never fix anything",
        "Long text always goes through stdin",
        &format!("don't run `{cmd} stage next`"),
    ] {
        assert!(body.contains(needle), "validate must say {needle:?}");
    }
    // The example notes are what the service reads as notes (the rest are findings).
    let notes: Vec<&str> = body
        .lines()
        .filter_map(otaq_core::board::validation::note_of)
        .collect();
    assert!(
        notes.contains(&"Not covered by any ticket: removing items"),
        "{notes:?}"
    );
    assert!(
        notes.contains(
            &"Suspected, not proven: an empty cart shows NaN (tried: `shop total --items none`, printed 0)"
        ),
        "{notes:?}"
    );
    assert!(
        body.contains("a **proven** breakage this change\n     causes fail it"),
        "validate: a proven breakage fails the ticket"
    );
}

/// T-0191 (PLG-07, d0067; AGM-12): no skill mentions "Done when"; the agent's skills say to end the turn after
/// `stage next` and to fix and run it again after a failed validation. T-0445 (CMT-08, CMT-09; d0109): the failed
/// check's message says only "Run `otaq prime`": the findings are the checker's comment, its run the report.
#[test]
fn no_skill_mentions_done_when_and_the_agent_waits_for_validation() {
    let names = skill_names();
    assert!(names.contains(&"validate".to_owned()), "{names:?}");
    for name in &names {
        let (_, body) = skill(name);
        assert!(
            !body.to_lowercase().contains("done when"),
            "{name} mentions Done when"
        );
    }
    let cmd = naming::COMMAND_NAME;
    for name in [WORK_TICKET_SKILL, "address-review"] {
        let (_, body) = skill(name);
        let submit = body
            .find(&format!("{cmd} stage next --stdin"))
            .expect("stage next");
        let rest = flat(&body[submit..]);
        for needle in [
            "**end your turn** and wait",
            "arrives in this session as a message",
            "If validation failed",
            &format!("run `{cmd} prime`, read the checker's comment"),
            "search the log it names when you need the details",
            &format!("fix them, commit everything and run `{cmd} stage next` again"),
        ] {
            assert!(
                rest.contains(needle),
                "{name} must say {needle:?} after submitting"
            );
        }
    }
    let (_, work) = skill(WORK_TICKET_SKILL);
    assert!(work.contains("until the ticket is done, as its description describes"));
}

/// T-0445 (CMT-09, CMT-08; d0109): the shipped skills keep the hand-over short and long output out of comments. Each
/// says to send long command output to a file in `$OTAQ_RESOURCE_DIR`, never the worktree, to search it and never
/// print it in full or retype it, and how to read a report (`report <KEY> <N> --path`). The skills that end a stage
/// keep `prime` first and say Otaq refuses the stage end without it. T-0559 (CMT-09; d0136): no skill attaches a run,
/// a log or a diff with `--report-file`; the stage-ending skills say command output is never attached and only a
/// document you wrote is; the Developer's skills end with one "`<command>` at `<commit>`: … log: …" line per check,
/// run after the last commit. T-0561 (CMT-09; d0136): the planning skills show one document they wrote, a `.md` in
/// `$OTAQ_RESOURCE_DIR` attached with `--report-file`, and attach nothing else; they say what a document is and that
/// it goes into the repo only when the project's notes say so. No skill pipes anything into an `otaq` command: stdin
/// carries only the short text, from a heredoc.
#[test]
fn the_skills_hand_over_short_comments_and_keep_long_output_in_reports() {
    let cmd = naming::COMMAND_NAME;
    let resource = format!("`${}`", naming::resource_dir_env_var());
    let ends_stage = [WORK_TICKET_SKILL, "validate", "address-review", "restack"];
    for name in ends_stage.iter().chain(&["answer-question", "commit"]) {
        let (_, body) = skill(name);
        let text = flat(&body);
        assert!(
            text.contains("never print it in full or retype it"),
            "{name}: the long-output rule"
        );
        assert!(text.contains(&resource), "{name}: {resource}");
        if *name != "commit" {
            assert!(
                text.contains(&format!("$({cmd} report ")) && text.contains(" --path)\""),
                "{name}: reading a report by its path"
            );
        }
    }
    for name in ends_stage {
        let (_, body) = skill(name);
        let text = flat(&body);
        let prime = text.find(&format!("`{cmd} prime")).expect("prime");
        let gate = text
            .find(&format!("Run `{cmd} prime` first: SHOP-"))
            .unwrap_or_else(|| panic!("{name}: the read gate's refusal"));
        assert!(prime < gate, "{name}: prime is step 1");
        assert!(
            text.contains("Otaq refuses"),
            "{name}: Otaq refuses the stage end"
        );
        assert!(
            text.to_lowercase().contains("never in the worktree"),
            "{name}: never the worktree"
        );
        // T-0562 (d0136): one voice, the same words in every stage-ending skill.
        for needle in [
            "never attach command output, such as a run, a diff or a log",
            "**Attach only a document you wrote**",
        ] {
            assert!(text.contains(needle), "{name} must say {needle:?}");
        }
    }
    // No skill attaches a run, a log or a diff.
    for name in skill_names() {
        let (_, body) = skill(&name);
        let body = joined(&body);
        for (at, flag) in body.match_indices("--report-file ") {
            let file = body[at + flag.len()..]
                .split_whitespace()
                .next()
                .unwrap_or_default();
            for run in ["test-run", ".log", "-diff"] {
                assert!(!file.contains(run), "{name} attaches output: {file}");
            }
        }
    }
    // The Developer's skills say what they ran, at which commit, and where the log is: a check run after the last
    // commit, one line in the comment, and no `--report-file` on `stage next`.
    for name in [WORK_TICKET_SKILL, "address-review", "restack"] {
        let (_, body) = skill(name);
        let text = flat(&body);
        for needle in ["**after your last commit**", "`git rev-parse --short HEAD`"] {
            assert!(text.contains(needle), "{name} must say {needle:?}");
        }
        assert!(
            text.contains("Report a failing or partial run as it is"),
            "{name}: a failing run is reported as it is"
        );
        let submit = joined(&body);
        let submit = &submit[submit
            .find(&format!("{cmd} stage next --stdin"))
            .expect("stage next")..];
        let command = &submit[..submit.find("<<'COMMENT'").expect("the comment")];
        assert!(
            !command.contains("--report-file"),
            "{name}: stage next attaches nothing"
        );
        let comment = heredoc(&body, &format!("{cmd} stage next --stdin"), "COMMENT");
        assert!(
            comment
                .lines()
                .any(|l| l.starts_with("`npm test` at a1b2c3d: ")
                    && l.ends_with("; log: `$OTAQ_RESOURCE_DIR/test-run.txt`")),
            "{name}: the \"<command> at <commit>: … log: …\" line in\n{comment}"
        );
    }
    // The planning skills (tuq's, decision 102) are checked in tuq's own repository.
    // T-0560 (CMT-09, VAL-03; d0136, d0063): the validator starts from the agent's comment, may rely on a passing
    // run at HEAD, lists when to run a check itself, and its verdicts attach nothing and say what was relied on and
    // run. Nothing forces or forbids a repeat.
    let (_, validate_body) = skill("validate");
    let validate = flat(&validate_body);
    for needle in [
        "starting from the agent's comment: what it ran, at which commit, with what result",
        "**You may rely on** a passing run at the current HEAD that covers what the diff touches",
        "**Run a check yourself** when no run is reported, it was at an older commit, it failed or was partial, it \
         misses what the diff touches, the Agent instructions say to run it, or something makes you doubt it",
        "the choice is yours",
        "Tests: relied on the agent's `npm test` at a1b2c3d (HEAD).",
        "`npm test` at a1b2c3d: 1 failed, src/cart.test.ts:10; log: `$OTAQ_RESOURCE_DIR/cart-tests.log`",
    ] {
        assert!(validate.contains(needle), "validate must say {needle:?}");
    }
    for forced in ["must re-run", "always re-run", "never re-run", "always run"] {
        assert!(
            !validate.to_lowercase().contains(forced),
            "validate says {forced:?}"
        );
    }
    let validate_joined = joined(&validate_body);
    for verdict in ["fail", "pass"] {
        let at = validate_joined
            .find(&format!("{cmd} check {verdict} --stdin"))
            .unwrap_or_else(|| panic!("validate: check {verdict}"));
        let rest = &validate_joined[at..];
        let command = &rest[..rest.find("<<'VERDICT'").expect("the verdict")];
        assert!(
            !command.contains("--report-file"),
            "validate: check {verdict} attaches nothing"
        );
    }
    for needle in [
        "The one place you may write is `$OTAQ_RESOURCE_DIR`",
        "one or two lines",
        "is the one exception",
    ] {
        assert!(validate.contains(needle), "validate must say {needle:?}");
    }
    let (_, review) = skill("address-review");
    let review = flat(&review);
    for needle in [
        "the user's comment from the Send back is the latest one",
        &format!("Run `{cmd} prime`, then `{cmd} review feedback`."),
        "prints the line comments of the latest round",
        "the user's comment in `prime` is all the feedback",
    ] {
        assert!(
            review.contains(needle),
            "address-review must say {needle:?}"
        );
    }
    for gone in ["the user's note", "general note"] {
        assert!(!review.contains(gone), "address-review still says {gone:?}");
    }
    // Stdin carries only short text from a heredoc: nothing is piped into an `otaq` command.
    for name in skill_names() {
        let (_, body) = skill(&name);
        for line in joined(&body).lines() {
            assert!(
                !line.contains(&format!("| {cmd} ")),
                "{name} pipes into {cmd}: {line}"
            );
        }
    }
}

/// T-0202 (PLG-09, PLG-01, PLG-02, PLG-05; d0068, d0040): the noyan skill is user-invoked only (the session
/// starts with it), reads `prime --project` first, follows Noyan’s instructions, names this conversation after
/// the first request, investigates without editing or committing, files Backlog tickets with the CLI (long text on
/// stdin, batches with `create -f`), uses the user's skills for imports, asks with `ask <KEY>` and `ask human`, and
/// tells the user what it would need when the CLI refuses.
#[test]
fn project_agent_investigates_and_files_backlog_tickets() {
    let (name, body) = skill(otaq_core::agent_tools::PROJECT_AGENT_SKILL);
    assert_eq!(name, "noyan");
    assert!(
        front_matter("noyan").contains(&("disable-model-invocation".to_owned(), "true".to_owned()))
    );
    let cmd = naming::COMMAND_NAME;
    let order = [
        format!("`{cmd} prime --project`"),
        "Follow Noyan’s instructions".to_owned(),
        "Imports from trackers use the user's own\n   skills**".to_owned(),
        "the text after\n   this skill's invocation".to_owned(),
        "without waiting for another prompt".to_owned(),
        "Right after you\n   read the first request".to_owned(),
        format!("{cmd} agent name \"Checkout slowness\""),
        "Rename it only when the user asks".to_owned(),
        "ticket worktrees".to_owned(),
        "**Never edit files and never commit**".to_owned(),
        format!("{cmd} create \"Slow checkout query\" -p 2 --deps SHOP-19 --stdin"),
        format!("`{cmd} create -f tickets.md`"),
        "**still in Backlog**".to_owned(),
        format!("`{cmd} dep add SHOP-35 SHOP-19`"),
        format!("`{cmd} ask SHOP-18 --stdin`"),
        format!("`{cmd} ask human --stdin`"),
    ];
    let mut at = 0;
    for step in &order {
        let found = body[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("noyan must say {step:?} after the step before"));
        at += found;
    }
    for needle in [
        "**Never edit files, never commit, never push.**",
        "You can't move, start, approve, merge, close or delete tickets",
        "tell the user what you would need",
        otaq_core::policy::BACKLOG_ONLY,
        "**Long text always goes through stdin**",
        "**2–4 options**",
        "Never invent options for an open question",
        "The question text always goes through stdin",
    ] {
        assert!(body.contains(needle), "noyan must say {needle:?}");
    }
    assert_every_ask_human_reads_stdin(&body);
    // Noyan is intake only (T2): it opens as this project's coordinator, takes a light look, hands on notes with
    // open questions left unanswered, asks the user only about the request, and files one ticket per scope, several
    // only for several scopes (decision 047).
    let text = flat(&body);
    for needle in [
        "# Work as Noyan, an Otaq project's coordinator",
        "You are Noyan, this project's coordinator. You turn the user's requests into tickets, look into how tickets are doing, and change the board's flow when asked. The flow's stages plan and build the work.",
        "**Take a light look at the code**",
        "read enough to write a useful ticket, no more",
        "One scope is one ticket, however big",
        "## What a ticket carries",
        "**Where the code lives:**",
        "**What you saw:** what the code does now, with `file:line` where you can",
        "**Open questions:** what you noticed is still open, left unanswered",
        "Ask the user only about the **request**",
        "never about design or architecture",
        "Open questions: - Should the prices come from the same batched query?",
        "**One ticket for one scope:**",
        "Never split a scope into several tickets yourself",
        "**Several tickets only for several scopes:**",
        "propose one ticket and ask",
        "**The user asks for several tickets for one scope?** Ask once",
        "When no stage in the flow says it splits the work into pieces, don't recommend either",
    ] {
        assert!(text.contains(needle), "noyan must say {needle:?}");
    }
    let description = front_matter("noyan")
        .into_iter()
        .find(|(k, _)| k == "description")
        .map(|(_, v)| v)
        .expect("a description");
    assert!(description.contains("coordinator"), "{description}");
    for gone in [
        "planning agent",
        "project agent",
        "Plan of pieces",
        "one agent, about a day",
        "Investigate by reading",
        "Decide the shape",
        "with a Plan",
    ] {
        assert!(
            !text.contains(gone) && !description.contains(gone),
            "noyan still says {gone:?}"
        );
    }
}

/// The text of the first `<<'TAG'` heredoc after `from` in a skill, with each line's indent removed.
fn heredoc(body: &str, from: &str, tag: &str) -> String {
    let start = body.find(from).unwrap_or_else(|| panic!("no {from:?}"));
    let open = format!("<<'{tag}'\n");
    let rest = &body[start..];
    let rest = &rest[rest.find(&open).expect("heredoc") + open.len()..];
    rest.lines()
        .map(str::trim)
        .take_while(|l| *l != tag)
        .collect::<Vec<_>>()
        .join("\n")
}

/// T-0286 (DEC-01; d0084, d0040): work-ticket records a product question it can go on without (the example parses
/// as a complete decision), asks only when it can't go on, lets the Agent instructions add to the rule, and ends its
/// submit summary with notes for later tickets. T-0534 (d0133): there are no lead notes to read.
#[test]
fn work_ticket_records_product_choices() {
    let (_, body) = skill(WORK_TICKET_SKILL);
    let cmd = naming::COMMAND_NAME;
    let order = [
        format!("`{cmd} prime`"),
        COMMIT_STEP.to_owned(),
        format!("{cmd} stage next --stdin"),
        "Notes for later tickets:".to_owned(),
        "If you can't go on without the answer".to_owned(),
        "Otherwise decide and record it".to_owned(),
        format!("{cmd} decision record --stdin <<'DECISION'"),
        "Agent instructions may add to this rule".to_owned(),
        format!("{cmd} ask human --stdin"),
    ];
    let mut at = 0;
    for step in &order {
        let found = body[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("work-ticket must say {step:?} after the step before"));
        at += found;
    }
    let example = heredoc(&body, &format!("{cmd} decision record"), "DECISION");
    let decision = otaq_core::decisions::NewDecision::parse(&example).expect("the example parses");
    assert!(decision.missing().is_empty(), "{example}");
    assert_eq!(decision.built, "only in the profile form");
}

/// T-0539 (d0133): with a Plan's pieces, work-ticket's agent in charge starts helpers in the plan's order, reads each
/// hand-back's diff, runs the project's tests in the helper's worktree, merges or sends back, answers or passes on a
/// helper's question (recording a product choice it settled, d0084), follows a Plan change and ends its stage once
/// every piece is merged; with `OTAQ_PIECE` set, a helper builds its piece, commits, asks through `ask human` and hands
/// back with `helper done`. T5: with no pieces, the agent decides the split up front by the size measure and may write a
/// Plan on its own ticket; it re-splits when the work grows; a helper whose piece is too big hands back early with a
/// suggested split in whole numbers, and only the agent in charge adds the new pieces to the Plan. T10: a piece taken
/// out of the Plan is dropped with `helper drop` first.
#[test]
fn work_ticket_runs_helpers_as_the_agent_in_charge() {
    let (_, body) = skill(WORK_TICKET_SKILL);
    let cmd = naming::COMMAND_NAME;
    let order = [
        "**Is `$OTAQ_PIECE` set**".to_owned(),
        "**When `prime` shows a Plan with pieces**".to_owned(),
        "**With no pieces, decide the split up front**".to_owned(),
        "## Decide the split".to_owned(),
        "> **A piece fits one agent when** it changes one behaviour, in one area or layer (for example the API, or the page,\n> not both), and the agent needs to read only a handful of files to do it. **Split it** when it crosses layers,\n> bundles several behaviours, or needs a lot of unfamiliar code read first. **When unsure, split.**".to_owned(),
        "Don't ask the user about size".to_owned(),
        format!("{cmd} update --plan-stdin <<'PLAN'"),
        "1. Wishlist API — waits for nothing".to_owned(),
        "Proves:".to_owned(),
        "## When the work grows".to_owned(),
        "**Stop coding**, and stop any Run you started".to_owned(),
        "$OTAQ_RESOURCE_DIR".to_owned(),
        "**Commit what you have**".to_owned(),
        "**Write a Plan for the remaining work**".to_owned(),
        "see \"When a finding\ncomes back\"".to_owned(),
        "## With a Plan: work as the agent in charge".to_owned(),
        "commit nothing yourself but the merges".to_owned(),
        "A piece can start once every piece it waits for is merged".to_owned(),
        format!("{cmd} helper start 1 --title \"Wishlist API\""),
        format!("{cmd} helper diff 3"),
        "Run the project's tests in the helper's worktree".to_owned(),
        format!("{cmd} helper merge 3"),
        format!("{cmd} helper back 3 --stdin"),
        format!("{cmd} helper answer 3 --stdin"),
        format!("{cmd} decision record"),
        format!("{cmd} helper pass-on"),
        "**The Plan changed**".to_owned(),
        format!("drop it with `{cmd} helper drop <n> --stdin`"),
        "**A helper hands back a piece too big**".to_owned(),
        "**You alone change the Plan**".to_owned(),
        "**Check and merge the finished part**".to_owned(),
        "**Add the new pieces to the Plan**".to_owned(),
        format!("{cmd} update --plan-stdin <<'PLAN'"),
        "4. Export API — waits for 1".to_owned(),
        "**New pieces get the next free whole numbers**".to_owned(),
        "**Never renumber a piece or reuse a number.**".to_owned(),
        "**Don't remove a piece whose helper still works**".to_owned(),
        format!("{cmd} helper drop 3 --stdin <<'WHY'"),
        "**Changing the Plan tells no one.**".to_owned(),
        format!("{cmd} helper start 4 --title \"Export API\""),
        "once every piece is merged".to_owned(),
        "apart from those you\n   dropped".to_owned(),
        format!("{cmd} stage next"),
        format!("{cmd} helper start 5 --title \"Fixing the Validate failure\""),
        "**You never set a stage choice: only the user skips a stage.**".to_owned(),
        "A stage's model and effort are set in the flow,\n  only in Edit flow".to_owned(),
        "\"Only the user chooses for a stage: leave it as the flow says".to_owned(),
        "## As a helper".to_owned(),
        "**Build only your piece**".to_owned(),
        "Otaq's `commit` skill".to_owned(),
        format!("{cmd} ask human --stdin"),
        format!("{cmd} helper done --stdin"),
        "**Sent back?**".to_owned(),
        "**Piece too big?**".to_owned(),
        "**Commit what you built.**".to_owned(),
        "**Hand back early**".to_owned(),
        format!("{cmd} helper done --stdin <<'SUMMARY'"),
        "Suggest: 4 export API, 5 export button.".to_owned(),
        "**Never start helpers yourself, and never change the Plan**".to_owned(),
    ];
    let mut at = 0;
    for step in &order {
        let found = body[at..]
            .find(step.as_str())
            .unwrap_or_else(|| panic!("work-ticket must say {step:?} after the step before"));
        at += found;
    }
}

/// T-0534 (d0133): the Commit skill starts with `git status`; there are no lead notes to read first.
#[test]
fn the_commit_skill_starts_with_git_status() {
    let (_, body) = skill("commit");
    let cmd = naming::COMMAND_NAME;
    let status = body.find("`git status`").expect("status");
    let add = body.find("git add -A").expect("add");
    assert!(status < add, "status → add");
    assert!(!body.contains(&format!("{cmd} notes")), "no lead notes");
}

/// A skill's body with every run of whitespace as one space, so a phrase reads the same wherever the text wraps.
fn flat(body: &str) -> String {
    body.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// T-0339 (PAG-03; d0087): the noyan skill proposes two or more tickets with a table (# · Title · Description ·
/// Choices; the short table above about 10), creates one explicit ticket at once, and leaves the Choices column out
/// when the user named no choice. The real flags only. T-0534 (d0133): no epic. T2: Noyan sets no
/// stage choices of its own: the Choices column shows only the user's, each passed with `--by-user`, and a refusal
/// means the choice wasn't the user's.
#[test]
fn project_agent_proposes_with_a_table_and_passes_on_the_users_choices() {
    let (_, body) = skill(otaq_core::agent_tools::PROJECT_AGENT_SKILL);
    let text = flat(&body);
    let cmd = naming::COMMAND_NAME;
    for needle in [
        "**Two or more tickets:** propose first, then wait for the user's go-ahead",
        "One ticket the user asked for explicitly**",
        &format!(
            "{cmd} create \"Fix README typo\" --stage \"Product spec=skip\" --by-user --stdin"
        ),
        "\"Created SHOP-41 · Product spec: skip\"",
        "\"I'm proposing 2 tickets\"",
        "**# · Title · Description · Choices**",
        "1 Orders API paging cursor paging, 20 per page —",
        "2 Order detail page items, totals, reorder Product spec: skip",
        "change any row by its number",
        "(\"2 needs a review\", \"drop 2\")",
        "The **Choices** cell shows only the choices **the user named**",
        "joined with \" · \" (\"Product spec: skip · Tech spec: skip\"). It reads \"—\" otherwise",
        // UX-65, UX-72: skipping is a ticket's only choice; a stage's model is set in Edit flow.
        "Skipping is the only choice a ticket has",
        "a stage's model is set for every ticket in **Edit flow**",
        "**Above about 10 tickets**",
        "**without the Description column** (**# · Title · Choices**)",
        "**first 10 rows**",
        "\"…50 more (say 'show all' to list them)\"",
        "When the user says \"show all\", list every row",
        "Every choice comes from the user, so pass it with `--by-user`",
        &format!(
            "{cmd} create \"Order detail page\" --deps SHOP-42 --stage \"Tech spec=skip\" --by-user --stdin"
        ),
        &format!("`{cmd} create -f tickets.md --by-user`"),
        "- **Stage:** Product spec=skip The returns page",
        &format!(
            "If the CLI refuses a choice with \"{}\", the choice wasn't the user's: leave it out",
            otaq_core::board::stage_choices::NOYAN_USER_CHOICES_ONLY
        ),
        "a choice the user set is never changed back by an agent",
        "**Never set a stage choice the user didn't name.**",
        "When the user named no stage choice for any of the tickets, there is nothing to pass on: **leave the Choices column out** (**# · Title · Description**), and pass no `--stage` flags",
        "Otaq shows no dialog for it",
    ] {
        assert!(text.contains(needle), "noyan must say {needle:?}");
    }
    assert!(
        !text.contains("--agent ") && !text.contains("--why "),
        "old flags"
    );
    // Noyan writes no Plan and makes no choices of its own.
    for gone in [
        "--reason",
        "--plan-file",
        "--plan-stdin",
        "Writing a Plan",
        "Plan \u{b7} 3 pieces",
        "ordinary work",
        "skips planning",
        "runs planning",
        "cheaper agent",
        "Quick developer",
        "stage's own agent",
        "Setting stage choices",
        "Planning stages",
        "A plain approval of your own suggestion",
    ] {
        assert!(!text.contains(gone), "noyan still says {gone:?}");
    }
    for gone in ["epic", "--parent", "--type", "lead"] {
        assert!(!text.contains(gone), "noyan still says {gone:?}");
    }
    for gone in [
        "Agent column",
        "\"Use for\"",
        "Light: 34",
        "Project default",
    ] {
        assert!(!text.contains(gone), "noyan still says {gone:?}");
    }
}
