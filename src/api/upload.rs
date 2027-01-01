use std::fmt;
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use super::{
    Operation, Releases, checked_response, decode, invalid_response, present_digest, read_body,
};
use crate::config::RemoteConfig;
use crate::diagnostics::{Diagnostic, Family};
use crate::theme::ThemePackage;

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum ReleaseId {
    Number(u64),
    Text(String),
}

impl ReleaseId {
    // Never use an opaque server-supplied string as a URL component.
    pub fn number(&self) -> Result<NonZeroU64, Diagnostic> {
        match self {
            Self::Number(id) => NonZeroU64::new(*id),
            Self::Text(id) if id.bytes().all(|b| b.is_ascii_digit()) => id.parse().ok(),
            Self::Text(_) => None,
        }
        .ok_or_else(invalid_response)
    }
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

fn verified_upload(
    config: &RemoteConfig,
    package: &ThemePackage,
    body: &[u8],
) -> Result<Upload, Diagnostic> {
    let mut result: Upload = decode(body)?;
    let release = &mut result.release;
    if !package.matches_release(&release.key, &release.version, release.digest.as_deref())
        || result.digest.as_ref().is_some_and(|d| d != &package.digest)
    {
        return Err(invalid_response());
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
    checked_response(config, result)
}

impl Releases<'_> {
    pub fn upload(
        &self,
        idempotency_key: &str,
        package: &ThemePackage,
    ) -> Result<(&'static str, Upload), Diagnostic> {
        let payload = package.upload_json()?;
        let mut response = self
            .agent
            .post(&self.url)
            .header("Authorization", self.config.authorization()?)
            .header("Content-Type", "application/json")
            .header("Idempotency-Key", idempotency_key)
            .send(&payload)
            .map_err(|_| upload_failed())?;

        let status = match response.status().as_u16() {
            201 => "created",
            200 => "replayed",
            _ => return Err(self.http_error(response, Operation::Upload)),
        };
        let body = read_body(&mut response).map_err(|_| upload_failed())?;
        Ok((status, verified_upload(self.config, package, &body)?))
    }
}

fn upload_failed() -> Diagnostic {
    Diagnostic::new(
        Family::Network,
        "upload-failed",
        "Could not complete the Studio upload.",
    )
    .with_hint("Check the API URL and connection, then retry with the same idempotency key.")
}
