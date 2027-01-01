use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use ureq::Agent;
use ureq::tls::{Certificate, TlsConfig};

use crate::config::RemoteConfig;
use crate::diagnostics::{Diagnostic, Family};
use crate::theme::ThemePackage;

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum ReleaseId {
    Number(u64),
    Text(String),
}

impl fmt::Display for ReleaseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(id) => id.fmt(f),
            Self::Text(id) => f.write_str(id),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Release {
    pub id: ReleaseId,
    pub key: String,
    pub version: String,
    #[serde(default, deserialize_with = "present_digest", skip_serializing)]
    digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema_version: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deprecated: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Upload {
    pub release: Release,
    pub fallback_blocks: Vec<String>,
    #[serde(default, deserialize_with = "present_digest", skip_serializing)]
    digest: Option<String>,
}

// A digest may be omitted. If supplied, it must be a string, even on a replay.
fn present_digest<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

fn verified_upload(
    config: &RemoteConfig,
    package: &ThemePackage,
    body: &[u8],
) -> Result<Upload, Diagnostic> {
    let invalid = || {
        Diagnostic::new(
            Family::Network,
            "invalid-response",
            "Invalid Studio release response.",
        )
    };
    let mut result: Upload = serde_json::from_slice(body).map_err(|_| invalid())?;
    let release = &mut result.release;
    if release.key != package.key
        || release.version != package.version
        || release
            .digest
            .as_ref()
            .is_some_and(|d| d != &package.digest)
        || result.digest.as_ref().is_some_and(|d| d != &package.digest)
    {
        return Err(invalid());
    }

    // Compare the original values before redacting any echoed credentials.
    if let ReleaseId::Text(id) = &mut release.id {
        *id = config.redact(id);
    }
    release.key = config.redact(&release.key);
    release.version = config.redact(&release.version);
    for block in &mut result.fallback_blocks {
        *block = config.redact(block);
    }
    Ok(result)
}

#[derive(Deserialize)]
struct ValidationErrors {
    errors: Vec<ValidationError>,
}

#[derive(Deserialize)]
struct ValidationError {
    code: String,
    message: String,
    file: Option<String>,
    line: Option<usize>,
    column: Option<usize>,
}

fn validation_error(config: &RemoteConfig, status: u16, body: &[u8]) -> Diagnostic {
    // Match the single diagnostic returned by local validation.
    let first = serde_json::from_slice::<ValidationErrors>(body)
        .ok()
        .and_then(|response| response.errors.into_iter().next());
    let Some(error) = first else {
        return Diagnostic::new(
            Family::Bundle,
            "upload-validation",
            format!("Studio rejected the theme bundle (HTTP {status})."),
        );
    };
    let mut diagnostic = Diagnostic::new(
        Family::Bundle,
        config.redact(&error.code),
        config.redact(&error.message),
    );
    diagnostic.file = error.file.map(|file| config.redact(&file).into());
    diagnostic.line = error.line;
    diagnostic.column = error.column;
    diagnostic
}

fn network_error(_: ureq::Error) -> Diagnostic {
    // Transport errors may contain request details. Never log the request or URL.
    Diagnostic::new(
        Family::Network,
        "upload-failed",
        "Could not complete the Studio upload.",
    )
    .with_hint("Check the API URL and connection, then retry with the same idempotency key.")
}

fn upload_agent(url: &str) -> Agent {
    // An authenticated POST must never be forwarded to a redirect target.
    let builder = Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)));
    if url
        .split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http"))
    {
        // Only loopback URLs pass configuration checks. Keep them off remote proxies.
        return builder.proxy(None).build().into();
    }

    let roots = rustls_native_certs::load_native_certs().certs;
    let certs = roots
        .iter()
        .map(|der| Certificate::from_der(der).to_owned());
    let tls = TlsConfig::builder().root_certs(certs.into()).build();
    builder.https_only(true).tls_config(tls).build().into()
}

pub(crate) fn upload(
    config: &RemoteConfig,
    tenant: Option<&str>,
    idempotency_key: &str,
    package: &ThemePackage,
) -> Result<(&'static str, Upload), Diagnostic> {
    let scope = match tenant {
        Some(id) => format!("tenants/{id}"),
        None => "system".to_owned(),
    };
    let url = format!(
        "{}/api/extensions/{scope}/themes/releases",
        config.api_url()
    );
    let payload = package.upload_json()?;
    let agent = upload_agent(&url);
    let mut response = agent
        .post(url)
        .header("Authorization", config.authorization()?)
        .header("Content-Type", "application/json")
        .header("Idempotency-Key", idempotency_key)
        .send(&payload)
        .map_err(network_error)?;

    let status = response.status().as_u16();
    let mut read_body = || {
        response
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_vec()
    };
    match status {
        200 | 201 => {
            let result = verified_upload(config, package, &read_body().map_err(network_error)?)?;
            Ok((if status == 201 { "created" } else { "replayed" }, result))
        }
        401 | 403 => Err(Diagnostic::new(
            Family::Auth,
            "upload-denied",
            format!("Studio denied the theme upload (HTTP {status})."),
        ).with_hint("Check the API token, publishing permissions and plan.")),
        409 => Err(Diagnostic::new(
            Family::Network,
            "upload-conflict",
            "The theme version or idempotency key is already bound to another upload.",
        ).with_hint("Bump the version in theme.json for changed files, or use a new --idempotency-key for a different upload.")),
        400 | 413 | 422 => Err(validation_error(config, status, &read_body().unwrap_or_default())),
        _ => Err(Diagnostic::new(
            Family::Network,
            "upload-failed",
            format!("Studio returned HTTP {status} during the theme upload."),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::tls::RootCerts;

    #[test]
    fn https_uploads_verify_certificates_with_explicit_roots() {
        let agent = upload_agent("https://example.com");
        let tls = agent.config().tls_config();
        assert!(agent.config().https_only());
        assert!(!tls.disable_verification());
        assert!(matches!(tls.root_certs(), RootCerts::Specific(_)));
    }
}
