use std::fmt;
use std::num::NonZeroU64;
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
    /// Develop and publish tenant custom blocks
    Blocks {
        #[command(subcommand)]
        command: BlockCommand,
    },
    /// Develop and publish Studio themes
    Theme {
        #[command(subcommand)]
        command: ThemeCommand,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ThemeCommand {
    /// Create a theme offline from the embedded Starter
    Init {
        /// Display name used to derive the theme key [default: Starter]
        #[arg(value_name = "NAME", conflicts_with = "name")]
        positional_name: Option<String>,
        /// Exact destination directory [default: ./<derived-key>]
        #[arg(long, value_name = "PATH")]
        dir: Option<PathBuf>,
        /// Alternative to the positional name
        #[arg(long)]
        name: Option<String>,
        /// Embedded theme template
        #[arg(long, default_value = "starter", value_parser = ["starter"])]
        template: String,
        /// Use defaults for missing options without prompting
        #[arg(long)]
        no_input: bool,
        /// Overwrite matching files in a non-empty directory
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
    /// Generate TypeScript declarations from a local theme manifest
    Types {
        /// Theme directory or theme.json
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Write declarations to a file outside the theme directory
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Print the verified JSON Schema for theme.json
    Schema,
    /// Preview a theme offline with live reload
    Dev(crate::theme::dev::DevOptions),
    /// Upload an immutable release, optionally promoting it, or inspect its package offline
    Push(PushArgs),
    /// List one page of theme releases in Studio
    Versions(VersionsArgs),
    /// Get a single-use preview URL for a draft on a staging tenant
    Preview(PreviewArgs),
    /// Promote a draft release
    Promote(ReleaseArgs),
    /// Roll back to any published, non-deprecated release
    Rollback(ReleaseArgs),
    /// Deprecate a release
    Deprecate(ReleaseArgs),
}

#[derive(Debug, Args)]
pub(crate) struct ScopeArgs {
    /// Positive tenant ID (WEBFLARE_TENANT_ID)
    #[arg(long, value_name = "ID", conflicts_with = "system")]
    pub tenant: Option<NonZeroU64>,
    /// Use system releases as a system publisher
    #[arg(long)]
    pub system: bool,
}

#[derive(Debug, Args)]
pub(crate) struct PushArgs {
    /// Theme directory
    #[arg(default_value = ".")]
    pub path: PathBuf,
    #[command(flatten)]
    pub scope: ScopeArgs,
    /// Upload as an immutable draft (default)
    #[arg(long)]
    pub draft: bool,
    /// Promote the release after a successful upload
    #[arg(long, conflicts_with = "draft")]
    pub promote: bool,
    /// Override the deterministic upload key
    #[arg(long, value_name = "KEY", value_parser = parse_idempotency_key)]
    pub idempotency_key: Option<String>,
    /// Validate and print the package inventory offline
    #[arg(long)]
    pub dry_run: bool,
}

fn parse_idempotency_key(value: &str) -> Result<String, &'static str> {
    if value.is_empty() || value.trim() != value || value.chars().any(char::is_control) {
        return Err(
            "expected a non-empty key without surrounding whitespace or control characters",
        );
    }
    Ok(value.to_owned())
}

#[derive(Debug, Args)]
pub(crate) struct VersionsArgs {
    #[command(flatten)]
    pub scope: ScopeArgs,
    /// Filter by theme key
    #[arg(long, value_name = "KEY")]
    pub theme: Option<String>,
    /// Maximum releases per page (1 to 100)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100))]
    pub limit: Option<u8>,
    /// Continue from the previous page's nextCursor
    #[arg(long, value_name = "ID")]
    pub cursor: Option<NonZeroU64>,
}

#[derive(Debug, Args)]
pub(crate) struct PreviewArgs {
    /// Studio draft release ID
    #[arg(long, value_name = "ID")]
    pub release: NonZeroU64,
    /// Positive staging tenant ID, required even for a system release
    #[arg(long, value_name = "ID")]
    pub tenant: NonZeroU64,
    /// Preview a system release on the target tenant
    #[arg(long)]
    pub system: bool,
}

#[derive(Debug, Args)]
pub(crate) struct ReleaseArgs {
    #[command(flatten)]
    pub scope: ScopeArgs,
    /// Studio release ID
    #[arg(long, value_name = "ID")]
    pub release: NonZeroU64,
}

fn serial(value: &str) -> Result<u32, &'static str> {
    value
        .parse()
        .ok()
        .filter(|n| {
            (1..=2147483647).contains(n)
                && value.bytes().all(|c| c.is_ascii_digit())
                && !value.starts_with('0')
        })
        .ok_or("expected an ID from 1 to 2147483647")
}

#[derive(Debug, Args)]
pub(crate) struct BlockFiles {
    #[arg(long, default_value = ".", value_name = "PATH")]
    pub dir: PathBuf,
    /// Write TypeScript prop declarations
    #[arg(long, value_name = "FILE")]
    pub types: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub(crate) struct BlockPage {
    #[arg(long, value_parser = serial)]
    pub tenant: u32,
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100))]
    pub limit: Option<u8>,
    #[arg(long, value_parser = serial)]
    pub cursor: Option<u32>,
}

#[derive(Debug, Args, Clone, Copy)]
pub(crate) struct BlockRelease {
    #[arg(long, value_parser = serial)]
    pub tenant: u32,
    #[arg(long, value_parser = serial)]
    pub release: u32,
}

#[derive(Debug, Subcommand)]
pub(crate) enum BlockCommand {
    /// Create a standalone Liquid block offline
    Init {
        #[arg(value_name = "KEY", conflicts_with = "key")]
        positional_key: Option<String>,
        #[arg(long)]
        key: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, value_name = "PATH")]
        dir: Option<PathBuf>,
        #[arg(long)]
        no_input: bool,
    },
    /// Validate the manifest and bundle offline
    Validate(BlockFiles),
    /// Render mock props locally with live reload
    Dev {
        #[arg(long, default_value = ".", value_name = "PATH")]
        dir: PathBuf,
        #[arg(long, default_value_t = 4173)]
        port: u16,
        #[arg(long, default_value = "section", value_parser = ["section", "columns"])]
        slot: String,
        #[arg(long, default_value = "en", value_parser = ["en", "de", "ar"])]
        locale: String,
    },
    /// List one page of registered blocks
    List(BlockPage),
    /// List one page of releases for a block
    Versions {
        #[command(flatten)]
        page: BlockPage,
        #[arg(long, value_parser = crate::blocks::parse_key)]
        key: String,
    },
    /// Upload an immutable draft or publish it immediately
    Push {
        #[command(flatten)]
        files: BlockFiles,
        #[arg(long, value_parser = serial)]
        tenant: u32,
        #[arg(long, conflicts_with = "promote")]
        draft: bool,
        #[arg(long)]
        promote: bool,
    },
    /// Request a single-use draft preview for the expected staging host
    Preview {
        #[command(flatten)]
        target: BlockRelease,
        #[arg(long)]
        host: String,
    },
    /// Activate a draft
    Promote(BlockRelease),
    /// Restore a published release
    Rollback(BlockRelease),
    /// Deprecate an inactive release
    Deprecate(BlockRelease),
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
