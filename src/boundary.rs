use crate::cli::{Command, ThemeCommand};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CommandBoundary {
    Offline,
    Remote,
}

impl Command {
    pub fn boundary(&self) -> CommandBoundary {
        match self {
            Self::Info => CommandBoundary::Offline,
            Self::Theme { command } => match command {
                ThemeCommand::Init { .. }
                | ThemeCommand::Validate { .. }
                | ThemeCommand::Types { .. }
                | ThemeCommand::Schema
                | ThemeCommand::Dev(_) => CommandBoundary::Offline,
                ThemeCommand::Push(args) if args.dry_run => CommandBoundary::Offline,
                ThemeCommand::Push(_)
                | ThemeCommand::Versions(_)
                | ThemeCommand::Preview(_)
                | ThemeCommand::Promote(_)
                | ThemeCommand::Rollback(_)
                | ThemeCommand::Deprecate(_) => CommandBoundary::Remote,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::CommandBoundary::{Offline, Remote};
    use crate::cli::Cli;

    #[test]
    fn every_command_has_the_expected_boundary() {
        for (args, expected) in [
            ("info", Offline),
            ("theme init", Offline),
            ("theme validate", Offline),
            ("theme schema", Offline),
            ("theme types", Offline),
            ("theme push --dry-run", Offline),
            ("theme push --promote --dry-run", Offline),
            ("theme push --promote", Remote),
            ("theme dev", Offline),
            ("theme push", Remote),
            ("theme versions", Remote),
            ("theme preview --release 1 --tenant 42", Remote),
            ("theme promote --release 1", Remote),
            ("theme rollback --release 1", Remote),
            ("theme deprecate --release 1", Remote),
        ] {
            let cli = Cli::try_parse_from(
                ["webflare-studio"]
                    .into_iter()
                    .chain(args.split_whitespace()),
            )
            .unwrap();
            assert_eq!(cli.command.boundary(), expected, "{args}");
        }
    }
}
