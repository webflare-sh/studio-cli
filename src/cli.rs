use std::fmt;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::config::Token;

#[derive(Parser)]
#[command(name = "webflare-studio", bin_name = "webflare-studio", version, about)]
pub(crate) struct Cli {
    /// Emit machine-readable JSON
    #[arg(long, global = true)]
    pub json: bool,

    // Resolve environment defaults only after selecting a remote command.
    /// Studio API base URL (WEBFLARE_API_URL)
    #[arg(long, global = true, value_name = "URL")]
    pub api_url: Option<String>,

    /// Studio API token (WEBFLARE_API_TOKEN)
    #[arg(long, global = true)]
    pub token: Option<Token>,

    #[command(subcommand)]
    pub command: Command,
}

impl fmt::Debug for Cli {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cli")
            .field("json", &self.json)
            .field("api_url", &self.api_url.as_ref().map(|_| "[REDACTED]"))
            .field("token", &self.token)
            .field("command", &self.command)
            .finish()
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show the CLI version and supported contract versions
    Info,
    /// Develop and publish Studio themes
    Theme {
        #[command(subcommand)]
        command: ThemeCommand,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ThemeCommand {
    /// Create a theme locally
    Init {
        /// Destination directory
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Theme name
        #[arg(long)]
        name: Option<String>,
        /// Starter template
        #[arg(long)]
        template: Option<String>,
        /// Skip interactive prompts
        #[arg(long)]
        no_input: bool,
        /// Allow overwriting existing files
        #[arg(long)]
        force: bool,
    },
    /// Validate a local theme offline
    Validate {
        /// Theme directory
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Check compatibility with a previous theme.json or theme directory
        #[arg(long, value_name = "PATH")]
        previous: Option<PathBuf>,
    },
    /// Print the verified JSON Schema for theme.json
    Schema,
    /// Start a local theme preview
    Dev {
        path: Option<PathBuf>,
        /// Port to listen on
        #[arg(long)]
        port: Option<u16>,
        /// Host to bind to
        #[arg(long)]
        host: Option<String>,
    },
    /// Upload a theme to Studio
    Push {
        path: Option<PathBuf>,
        /// Upload as a draft
        #[arg(long)]
        draft: bool,
        /// Promote after uploading
        #[arg(long)]
        promote: bool,
    },
    /// List theme versions in Studio
    Versions {
        /// Filter by theme key
        #[arg(long, value_name = "KEY")]
        theme: Option<String>,
    },
    /// Preview a release in Studio
    Preview(ReleaseArgs),
    /// Promote a release
    Promote(ReleaseArgs),
    /// Roll back to a release
    Rollback(ReleaseArgs),
    /// Deprecate a release
    Deprecate(ReleaseArgs),
}

#[derive(Debug, Args)]
pub(crate) struct ReleaseArgs {
    /// Studio release ID
    #[arg(long, value_name = "ID", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    release: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn command_tree_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn help_uses_the_canonical_name_even_with_a_windows_executable() {
        for args in [
            &["webflare-studio.exe", "--help"][..],
            &["webflare-studio.exe", "theme", "push", "--help"],
        ] {
            let help = Cli::try_parse_from(args).unwrap_err();
            assert_eq!(help.kind(), clap::error::ErrorKind::DisplayHelp);
            assert!(help.to_string().contains("Usage: webflare-studio "));
        }
    }

    #[test]
    fn parsed_arguments_redact_url_and_token() {
        let cli = Cli::try_parse_from([
            "webflare-studio",
            "--api-url=https://user:secret@example.com?key=query-value",
            "--token",
            "test-value",
            "info",
        ])
        .unwrap();
        let debug = format!("{cli:?}");
        for sensitive in ["user:secret", "example.com", "query-value", "test-value"] {
            assert!(!debug.contains(sensitive));
        }
    }
}
