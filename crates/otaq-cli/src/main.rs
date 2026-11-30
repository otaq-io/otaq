//! The `otaq` command: launches the app and provides the `daemon`, `attach`, `hook` and agent-facing
//! subcommands (d0002, d0031).

mod agent;
mod attach;
mod cli;
mod comment;
mod daemon;
mod decision;
mod delete;
mod deps;
mod flow;
mod helper;
mod hook;
mod hook_dispatch;
mod input;
mod launch;
mod notify_check;
mod output;
mod pr;
mod prime;
mod read;
mod restore;
mod run;
mod run_in;
mod service;
#[cfg(test)]
mod skill_commands;
mod statusline;
mod target;
mod uninstall;
mod write;

use std::process::ExitCode;

use clap::error::ErrorKind as ClapErrorKind;
use otaq_core::protocol::{ErrorBody, ErrorKind};

use cli::Command;
use output::{EXIT_ERROR, EXIT_USAGE, Mode, Output};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    let (mut cli, matches) = match cli::parse_from(&args) {
        Ok(parsed) => parsed,
        Err(e) => return usage_error(e, cli::wants_json(&args)),
    };
    // `--stdin-file <PATH>`: the command runs as with `--stdin`, its text read from the file.
    if let Some(file) = cli.command.as_mut().and_then(Command::take_stdin_file) {
        input::use_file(file);
    }
    let out = Output::new(cli.global.mode());
    let result = match cli.command {
        None => launch::launch_app(),
        Some(Command::Daemon(command)) => daemon::run(command, &out),
        Some(Command::Uninstall { keep_data }) => {
            return uninstall::run(keep_data, &cli.global, &out);
        }
        Some(Command::RestoreDatabase { yes }) => restore::run(yes, &cli.global, &out),
        Some(Command::Attach { key, stage, agent }) => {
            cli::agent_ignored(agent.as_deref());
            attach::run(key, stage, &cli.global)
        }
        Some(Command::Prime {
            key: None,
            validate: false,
            ..
        }) if cli.global.bare_project() => prime::project(&cli.global, &out),
        Some(Command::Prime { key, validate }) => prime::run(key, validate, &cli.global, &out),
        Some(Command::Show {
            key,
            terminal: true,
            stage,
            agent,
            ..
        }) => {
            cli::agent_ignored(agent.as_deref());
            read::terminal(key, stage, &cli.global, &out)
        }
        Some(Command::Show {
            key,
            piece: Some(piece),
            ..
        }) => read::show_piece(key, piece, &cli.global, &out),
        Some(Command::Show { key, long, .. }) => {
            read::show(read::ShowArgs { key, long }, &cli.global, &out)
        }
        Some(Command::List { status, priority }) => {
            read::list(read::ListArgs { status, priority }, &cli.global, &out)
        }
        Some(Command::Ready) => read::readiness(false, &cli.global, &out),
        Some(Command::Blocked) => read::readiness(true, &cli.global, &out),
        Some(Command::Create {
            title,
            description,
            priority,
            deps,
            stdin,
            stdin_file: _,
            plan,
            file,
            choices,
        }) => write::create(
            write::CreateArgs {
                title,
                description,
                priority,
                deps,
                stdin,
                plan,
                file,
                choices,
            },
            &cli.global,
            &out,
        ),
        Some(Command::Update {
            key,
            title,
            description,
            priority,
            stdin,
            stdin_file: _,
            plan,
            plan_stdin,
            choices,
        }) => write::update(
            write::UpdateArgs {
                key,
                title,
                description,
                priority,
                stdin,
                plan,
                plan_stdin,
                choices,
            },
            &cli.global,
            &out,
        ),
        Some(Command::Delete { key, reason }) => delete::run(key, reason, &cli.global, &out),
        Some(Command::Ask {
            target,
            stdin,
            stdin_file: _,
            options,
            notes: _,
            recommended,
            multiple,
            send_back,
        }) => agent::ask(
            agent::AskArgs {
                target,
                stdin,
                options,
                notes: cli::option_notes(&matches),
                recommended,
                multiple,
                send_back,
            },
            &cli.global,
            &out,
        ),
        Some(Command::Review(cli::ReviewCommand::Submit {
            key,
            stdin,
            stdin_file: _,
            report_file,
            manual_check,
        }))
        | Some(Command::Stage(cli::StageCommand::Next {
            key,
            stdin,
            stdin_file: _,
            report_file,
            manual_check,
        })) => agent::stage_next(
            key,
            agent::StageEnd {
                stdin,
                report_file,
                manual_checks: manual_check,
            },
            &cli.global,
            &out,
        ),
        Some(Command::Stage(cli::StageCommand::Done {
            key,
            stdin,
            stdin_file: _,
            report_file,
            manual_check,
        })) => agent::stage_done(
            key,
            agent::StageEnd {
                stdin,
                report_file,
                manual_checks: manual_check,
            },
            &cli.global,
            &out,
        ),
        Some(Command::Decision(command)) => decision::run(command, &cli.global, &out),
        Some(Command::Check(command)) => agent::check(command, &cli.global, &out),
        Some(Command::Agent(cli::AgentCommand::Name { name, rename })) => {
            agent::name(&name, rename, &cli.global, &out)
        }
        Some(Command::Review(cli::ReviewCommand::Feedback { key })) => {
            agent::feedback(key, &cli.global, &out)
        }
        Some(Command::Pr(command)) => pr::pr(command, &cli.global, &out),
        Some(Command::Branch(command)) => pr::branch(command, &cli.global, &out),
        Some(Command::Answer { id, stdin, .. }) => agent::answer(id, stdin, &cli.global, &out),
        Some(Command::Questions { key }) => agent::questions(key, &cli.global, &out),
        Some(Command::Comment(args)) => comment::comment(args, &cli.global, &out),
        Some(Command::Comments { key }) => comment::list(key, &cli.global, &out),
        Some(Command::Report {
            args,
            attachment,
            path,
        }) => comment::report(args, attachment, path, &cli.global, &out),
        Some(Command::Helper(command)) => helper::run(command, &cli.global, &out),
        Some(Command::Run(command)) => run::run(command, &cli.global, &out),
        Some(Command::Dep(command)) => deps::run(command, &cli.global, &out),
        Some(Command::Project(command)) => read::project(command, &cli.global, &out),
        Some(Command::Flow(command)) => flow::run(command, &cli.global, &out),
        Some(Command::Hook { tool, event }) => {
            hook::run(&tool, &event);
            Ok(())
        }
        Some(Command::HookDispatch { tool, repos, event }) => {
            // Its own failure never refuses the agent's tool use: a panic is exit 0.
            let code =
                std::panic::catch_unwind(|| hook_dispatch::run(&tool, event.as_deref(), repos));
            std::process::exit(code.unwrap_or(0))
        }
        Some(Command::RunIn { dir, command }) => std::process::exit(run_in::run(&dir, &command)),
        Some(Command::Statusline) => std::process::exit(statusline::run()),
        Some(Command::NotifyCheck) => notify_check::run(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => out.error(&error, EXIT_ERROR),
    }
}

/// Help and version go to stdout as usual. Other parse errors follow the output mode: with `--json` they are
/// `{"error": {"kind": "usage", ...}}`.
fn usage_error(error: clap::Error, json: bool) -> ExitCode {
    if matches!(
        error.kind(),
        ClapErrorKind::DisplayHelp | ClapErrorKind::DisplayVersion
    ) || !json
    {
        error.exit();
    }
    let rendered = error.render().to_string();
    let first_line = rendered.lines().next().unwrap_or_default();
    let message = first_line.strip_prefix("error: ").unwrap_or(first_line);
    Output::new(Mode::Json).error(&ErrorBody::new(ErrorKind::Usage, message), EXIT_USAGE)
}

#[cfg(test)]
mod tests {
    #[test]
    fn binary_is_named_after_the_command() {
        assert_eq!(env!("CARGO_BIN_NAME"), otaq_core::naming::COMMAND_NAME);
    }
}
