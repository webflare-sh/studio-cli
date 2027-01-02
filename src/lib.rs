mod api;
mod blocks;
mod boundary;
mod cli;
mod commands;
mod config;
pub mod diagnostics;
pub mod renderer;
mod scaffold;
mod snapshot;
pub mod theme;

pub use diagnostics::Diagnostic as CliError;

use std::env;
use std::ffi::OsString;

use clap::Parser;
use clap::error::{ContextKind, ContextValue};

use boundary::CommandBoundary;
use cli::{Cli, Command};
use config::RemoteConfig;
use diagnostics::{Diagnostic, ExitCode, Family};

/// Run the CLI with the process arguments, returning its exit status.
pub fn run() -> ExitCode {
    let mut args: Vec<_> = env::args_os().collect();
    // Clap returns no parsed flags on error or an early exit for help/version.
    let json_index = args
        .iter()
        .enumerate()
        .skip(1)
        .take_while(|(_, arg)| *arg != "--")
        .find_map(|(i, arg)| (arg == "--json").then_some(i));
    let json = json_index.is_some();
    let mut parsed = Cli::try_parse_from(&args);
    // Clap treats everything after its built-in help subcommand as a command
    // path. Move --json only when clap actually mistook it for a subcommand.
    if let (Err(error), Some(index)) = (&parsed, json_index) {
        if matches!(error.get(ContextKind::InvalidSubcommand), Some(ContextValue::String(name)) if name == "--json")
        {
            args[1..=index].rotate_right(1);
            parsed = Cli::try_parse_from(&args);
        }
    }

    let result = match parsed {
        Ok(cli) => dispatch(cli),
        Err(error) if error.use_stderr() => Err(usage_error(error, &args)),
        Err(help) => diagnostics::success("data", help.to_string().trim_end(), json),
    };
    match result {
        Ok(()) => ExitCode::Success,
        Err(error) => error.report(json),
    }
}

fn usage_error(error: clap::Error, args: &[OsString]) -> Diagnostic {
    // Misplaced credentials can appear verbatim in clap's suggested corrections.
    // In that case use the argument-independent description of the error.
    if args.iter().skip(1).any(|arg| {
        let name = arg.as_encoded_bytes().split(|&b| b == b'=').next();
        matches!(name, Some(b"--token" | b"--api-url"))
    }) {
        let message = error.kind().as_str().unwrap_or("Invalid arguments");
        return Diagnostic::new(Family::Cli, "invalid-arguments", message)
            .with_hint("Run the command with --help to check its arguments.");
    }
    let message = error.to_string();
    Diagnostic::new(
        Family::Cli,
        "invalid-arguments",
        message.trim_end().trim_start_matches("error: "),
    )
}

fn dispatch(cli: Cli) -> Result<(), Diagnostic> {
    let config = match cli.command.boundary() {
        CommandBoundary::Offline => None,
        CommandBoundary::Remote => Some(|| RemoteConfig::resolve(cli.api_url, cli.token)),
    };

    match cli.command {
        Command::Info => commands::info::run(cli.json),
        Command::Blocks { command } => commands::blocks::run(command, config, cli.json),
        Command::Theme { command } => commands::theme::run(command, config, cli.json),
    }
}
