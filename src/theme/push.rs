use std::fmt;
use std::num::NonZeroU64;

use serde::Serialize;

use super::{ThemePackage, lifecycle};
use crate::api::{Action, PostError, Releases, Transition, UploadedRelease};
use crate::cli::PushArgs;
use crate::config::RemoteConfig;
use crate::diagnostics::{self, Diagnostic};

pub(crate) fn run(
    args: PushArgs,
    config: impl FnOnce() -> Result<RemoteConfig, Diagnostic>,
    json: bool,
) -> Result<(), Diagnostic> {
    let package = ThemePackage::build(&args.path)?;
    if args.dry_run {
        return diagnostics::success("data", package, json);
    }

    let config = config()?;
    let tenant = args.scope.tenant_id()?;
    let releases = Releases::new(&config, tenant);
    let key = args
        .idempotency_key
        .unwrap_or_else(|| package.idempotency_key());
    let (status, upload) = releases.upload(&key, &package)?;
    let result = if args.promote {
        let id = upload.release.id.number().map_err(|error| error.with_hint(
            "Studio accepted the upload but returned an invalid release ID. Inspect the draft with webflare-studio theme versions before promoting.",
        ))?;
        let promotion = releases
            .transition(id, Action::Promote, Some(&package))
            .map_err(|error| promotion_error(error, &config, id, tenant))?;
        PushResult::Promoted(promotion)
    } else {
        PushResult::Draft {
            release: upload.release,
        }
    };
    lifecycle::report(
        &config,
        PushReport {
            status,
            digest: package.digest,
            fallback_blocks: upload.fallback_blocks,
            result,
        },
        json,
    )
}

fn promotion_error(
    error: PostError,
    config: &RemoteConfig,
    id: NonZeroU64,
    tenant: Option<NonZeroU64>,
) -> Diagnostic {
    let scope = match tenant {
        Some(tenant) => format!("--tenant {}", config.redact(&tenant.to_string())),
        None => "--system".to_owned(),
    };
    match error {
        PostError::Unconfirmed(mut cause) => {
            cause.message = format!(
                "Draft release {id} was stored, but promotion status is unconfirmed. {}",
                cause.message
            );
            cause.with_hint(format!(
                "Inspect the release before retrying. Run webflare-studio theme versions {scope}"
            ))
        }
        PostError::Rejected(mut cause) => {
            cause.message = format!(
                "Draft release {id} was stored, but promotion failed. {}",
                cause.message
            );
            let hint = cause.hint.as_deref().unwrap_or("Check the release state.");
            let hint = format!(
                "{hint} To retry promotion, run webflare-studio theme promote --release {id} {scope}"
            );
            cause.with_hint(hint)
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PushReport {
    status: &'static str,
    digest: String,
    fallback_blocks: Vec<String>,
    #[serde(flatten)]
    result: PushResult,
}

#[derive(Serialize)]
#[serde(untagged)]
enum PushResult {
    Draft { release: UploadedRelease },
    Promoted(Transition),
}

impl fmt::Display for PushReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.result {
            PushResult::Draft { release } => writeln!(
                f,
                "Draft release {} {} for {} {}",
                release.id, self.status, release.key, release.version
            )?,
            PushResult::Promoted(result) => {
                let release = &result.release;
                writeln!(
                    f,
                    "Release {} {} and promoted for {} {}",
                    release.id, self.status, release.key, release.version
                )?;
                writeln!(
                    f,
                    "Active version  {}",
                    result.active_version.as_deref().unwrap_or("none")
                )?;
            }
        }
        writeln!(f, "Digest {}", self.digest)?;
        let blocks = &self.fallback_blocks;
        write!(
            f,
            "Fallback blocks  {}",
            if blocks.is_empty() {
                "none".into()
            } else {
                blocks.join(", ")
            }
        )
    }
}
