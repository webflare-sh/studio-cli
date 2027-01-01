use std::{env, fmt};

use serde::Serialize;

use super::ThemePackage;
use crate::api::{self, Upload};
use crate::cli::PushArgs;
use crate::config::RemoteConfig;
use crate::diagnostics::{self, Diagnostic, Family};

fn tenant_id(tenant: Option<String>) -> Result<String, Diagnostic> {
    let id = tenant
        .or_else(|| env::var("WEBFLARE_TENANT_ID").ok())
        .unwrap_or_default();
    // An ID must be a single URL path component.
    if matches!(id.as_str(), "" | "." | "..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
    {
        return Err(Diagnostic::new(
            Family::Config,
            "invalid-tenant",
            "A valid tenant ID is required.",
        )
        .with_hint("Set --tenant or WEBFLARE_TENANT_ID, or use --system for a system release."));
    }
    Ok(id)
}

pub(crate) fn run(
    args: PushArgs,
    config: Option<impl FnOnce() -> Result<RemoteConfig, Diagnostic>>,
    json: bool,
) -> Result<(), Diagnostic> {
    if args.promote {
        return Err(Diagnostic::new(
            Family::Cli,
            "not-implemented",
            "The --promote option is not implemented yet. Promotion lands in K8.",
        )
        .with_hint("Use --draft to upload an immutable draft release."));
    }
    let package = ThemePackage::build(&args.path)?;
    if args.dry_run {
        return diagnostics::success("data", package, json);
    }

    let config = config.expect("uploads are remote commands")()?;
    let tenant = if args.system {
        None
    } else {
        Some(tenant_id(args.tenant)?)
    };
    let key = args
        .idempotency_key
        .unwrap_or_else(|| package.idempotency_key());
    let (status, upload) = api::upload(&config, tenant.as_deref(), &key, &package)?;
    diagnostics::success(
        "data",
        PushReport {
            status,
            digest: package.digest,
            upload,
        },
        json,
    )
}

#[derive(Serialize)]
struct PushReport {
    status: &'static str,
    digest: String,
    #[serde(flatten)]
    upload: Upload,
}

impl fmt::Display for PushReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let release = &self.upload.release;
        writeln!(
            f,
            "Draft release {} {} for {} {}",
            release.id, self.status, release.key, release.version
        )?;
        writeln!(f, "Digest {}", self.digest)?;
        let blocks = &self.upload.fallback_blocks;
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
