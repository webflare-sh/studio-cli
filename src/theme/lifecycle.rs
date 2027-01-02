use std::num::NonZeroU64;
use std::{env, fmt};

use serde::Serialize;

use crate::api::{Action, Preview, Releases, Transition, Versions, invalid_response};
use crate::cli::{PreviewArgs, ReleaseArgs, ScopeArgs, VersionsArgs};
use crate::config::RemoteConfig;
use crate::diagnostics::{self, Diagnostic, Family};

impl ScopeArgs {
    pub fn tenant_id(self) -> Result<Option<NonZeroU64>, Diagnostic> {
        if self.system {
            return Ok(None);
        }
        let id = self
            .tenant
            .or_else(|| env::var("WEBFLARE_TENANT_ID").ok()?.parse().ok())
            .ok_or_else(|| {
                Diagnostic::new(
                    Family::Config,
                    "invalid-tenant",
                    "A positive integer tenant ID is required.",
                )
                .with_hint(
                    "Set --tenant or WEBFLARE_TENANT_ID, or use --system for a system release.",
                )
            })?;
        Ok(Some(id))
    }
}

// Check the complete report, including locally added fields, before writing any bytes.
pub(crate) fn report(
    config: &RemoteConfig,
    data: impl Serialize + fmt::Display,
    json: bool,
) -> Result<(), Diagnostic> {
    let output = if json {
        diagnostics::success_json("data", data).to_string()
    } else {
        data.to_string()
    };
    if config.contains_token(&output) {
        return Err(invalid_response());
    }
    diagnostics::write_stdout(output)
}

pub(crate) fn versions(
    args: VersionsArgs,
    config: RemoteConfig,
    json: bool,
) -> Result<(), Diagnostic> {
    let releases = Releases::new(&config, args.scope.tenant_id()?);
    let page = releases.versions(args.theme.as_deref(), args.limit, args.cursor)?;
    report(&config, page, json)
}

impl fmt::Display for Versions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.releases.is_empty() {
            write!(f, "No releases found.")?;
        } else {
            write!(f, "ID\tTheme\tVersion\tStatus\tDeprecated\tActive version")?;
            for row in &self.releases {
                let release = &row.release;
                write!(
                    f,
                    "\n{}\t{}\t{}\t{}\t{}\t{}",
                    release.id,
                    release.key,
                    release.version,
                    release.status.as_deref().unwrap_or("-"),
                    release.deprecated,
                    row.active_version.as_deref().unwrap_or("-")
                )?;
            }
        }
        if let Some(cursor) = self.next_cursor {
            write!(f, "\nNext page with --cursor {cursor}")?;
        }
        Ok(())
    }
}

pub(crate) fn preview(
    args: PreviewArgs,
    config: RemoteConfig,
    json: bool,
) -> Result<(), Diagnostic> {
    let releases = Releases::new(&config, (!args.system).then_some(args.tenant));
    let grant = releases.preview(args.release, args.system.then_some(args.tenant))?;
    report(&config, grant, json)
}

impl fmt::Display for Preview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}\nOpen this URL within 60 seconds. The single-use code starts a 15-minute preview session.",
            self.url
        )
    }
}

pub(crate) fn transition(
    args: ReleaseArgs,
    action: Action,
    config: RemoteConfig,
    json: bool,
) -> Result<(), Diagnostic> {
    let releases = Releases::new(&config, args.scope.tenant_id()?);
    let result = releases.transition(args.release, action, None)?;
    report(&config, TransitionReport { action, result }, json)
}

#[derive(Serialize)]
struct TransitionReport {
    #[serde(skip)]
    action: Action,
    #[serde(flatten)]
    result: Transition,
}

impl fmt::Display for TransitionReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verb = match self.action {
            Action::Promote => "Promoted",
            Action::Rollback => "Rolled back to",
            Action::Deprecate => "Deprecated",
        };
        let release = &self.result.release;
        write!(
            f,
            "{verb} release {} for {} {}\nActive version  {}",
            release.id,
            release.key,
            release.version,
            self.result.active_version.as_deref().unwrap_or("none")
        )
    }
}
