pub(crate) mod blocks;
mod lifecycle;
mod upload;

use std::fmt;
use std::num::NonZeroU64;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use ureq::http::Response;
use ureq::tls::{Certificate, TlsConfig};
use ureq::{Agent, Body};

use crate::config::RemoteConfig;
use crate::diagnostics::{Diagnostic, Family};

pub(crate) use lifecycle::{Action, PostError, Preview, Transition, Versions};
pub(crate) use upload::Release as UploadedRelease;

// Draft uploads preserve the wire format. Lifecycle IDs and cursors must be numeric.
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
            Self::Text(id) if !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit()) => {
                id.parse().ok()
            }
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

enum Operation {
    Upload,
    Lifecycle,
}

pub(crate) struct Releases<'a> {
    config: &'a RemoteConfig,
    agent: Agent,
    block: bool,
    url: String,
}

impl<'a> Releases<'a> {
    pub fn new(config: &'a RemoteConfig, tenant: Option<NonZeroU64>) -> Self {
        let scope = match tenant {
            Some(id) => format!("tenants/{id}"),
            None => "system".to_owned(),
        };
        Self {
            config,
            agent: api_agent(config.api_url()),
            block: false,
            url: format!(
                "{}/api/extensions/{scope}/themes/releases",
                config.api_url()
            ),
        }
    }

    fn http_error(&self, mut response: Response<Body>, operation: Operation) -> Diagnostic {
        let status = response.status().as_u16();
        if self.config.contains_token(&status.to_string()) {
            return invalid_response();
        }
        let mut diagnostic = self.status_error(status, &operation);
        // A credential can also match a word in the built-in hint. Redact it
        // before checking the response so the hint cannot change the exit code.
        if let Some(hint) = &mut diagnostic.hint {
            *hint = self.config.redact(hint).into();
        }
        if !response.status().is_client_error() {
            return diagnostic;
        }
        let Some(error) = studio_error(&mut response) else {
            return diagnostic;
        };
        diagnostic.message = self.config.redact(&error.message);
        // Only validation responses can supply a diagnostic code and location.
        if diagnostic.family == Family::Bundle {
            let block_upload = self.block && matches!(operation, Operation::Upload);
            error.apply_validation_details(self.config, &mut diagnostic, block_upload);
        }
        checked_response(self.config, diagnostic).unwrap_or_else(|error| error)
    }

    fn status_error(&self, status: u16, operation: &Operation) -> Diagnostic {
        use Operation::{Lifecycle, Upload};
        if self.block {
            match (status, operation) {
                (401 | 403, _) => {
                    let code = match operation {
                        Upload => "upload-denied",
                        Lifecycle if status == 401 => "unauthorized",
                        Lifecycle => "forbidden",
                    };
                    return Diagnostic::new(
                        Family::Auth,
                        code,
                        format!("Studio denied the block request (HTTP {status})."),
                    )
                        .with_hint("Check the tenant token and block permissions. Custom blocks require Growth or Enterprise.");
                }
                (409, Upload) => {
                    return Diagnostic::new(
                        Family::Network,
                        "upload-conflict",
                        "This block version is already reserved or published (HTTP 409).",
                    )
                    .with_hint(
                        "Bump releaseVersion in block.json before uploading changed files.",
                    );
                }
                (409, Lifecycle) => {
                    return Diagnostic::new(
                        Family::Network,
                        "conflict",
                        "Studio rejected the block transition (HTTP 409).",
                    )
                    .with_hint("Check blocks versions. An active release cannot be deprecated.");
                }
                (400 | 413 | 422, Upload) => {
                    return Diagnostic::new(
                        Family::Bundle,
                        "upload-validation",
                        format!("Studio rejected the block release (HTTP {status})."),
                    )
                    .with_hint("Check the block with webflare-studio blocks validate.");
                }
                (_, Upload) => {
                    return Diagnostic::new(
                        Family::Network,
                        "upload-failed",
                        format!("Studio returned HTTP {status} during the block upload."),
                    );
                }
                _ => {}
            }
        }
        match (status, operation) {
            (200..=299, Lifecycle) => invalid_response(),
            (401 | 403, Upload) => Diagnostic::new(
                Family::Auth,
                "upload-denied",
                format!("Studio denied the theme upload (HTTP {status})."),
            )
            .with_hint("Check the API token, publishing permissions and plan."),
            (401, Lifecycle) => Diagnostic::new(
                Family::Auth,
                "unauthorized",
                "Studio rejected the API credentials (HTTP 401).",
            )
            .with_hint("Check WEBFLARE_API_TOKEN or the system publisher secret."),
            (403, Lifecycle) => Diagnostic::new(
                Family::Auth,
                "forbidden",
                "Studio denied the release request (HTTP 403).",
            )
            .with_hint(
                "Custom tenant themes require a Growth or Enterprise plan. \
                 For system releases, check system publisher authorization.",
            ),
            (404, Lifecycle) => Diagnostic::new(
                Family::Network,
                "not-found",
                "Studio could not find the requested release or preview (HTTP 404).",
            )
            .with_hint(
                "Check the release ID and scope. For previews, check the draft state and staging \
                 host availability, then request a new grant if the previous one expired.",
            ),
            (409, Upload) => Diagnostic::new(
                Family::Network,
                "upload-conflict",
                "The theme version or idempotency key is already bound to another upload (HTTP 409).",
            )
            .with_hint(
                "Bump the version in theme.json for changed files, or use a new --idempotency-key \
                 for a different upload.",
            ),
            (409, Lifecycle) => Diagnostic::new(
                Family::Network,
                "conflict",
                "Studio rejected the release transition (HTTP 409).",
            )
            .with_hint(
                "Check the release state with webflare-studio theme versions. \
                 The transition may be invalid or the release deprecated.",
            ),
            (422, _) | (400 | 413, Upload) => {
                let fallback = match operation {
                    Upload => "upload-validation",
                    Lifecycle => "release-validation",
                };
                Diagnostic::new(
                    Family::Bundle,
                    fallback,
                    format!("Studio rejected the theme release (HTTP {status})."),
                )
                .with_hint(
                    "Check settings compatibility with webflare-studio theme validate \
                     --previous <PATH>. Fix validation errors and upload a new version \
                     for changed files.",
                )
            }
            (_, Upload) => Diagnostic::new(
                Family::Network,
                "upload-failed",
                format!("Studio returned HTTP {status} during the theme upload."),
            )
            .with_hint("Check the API URL and retry with the same idempotency key."),
            _ => Diagnostic::new(
                Family::Network,
                "request-failed",
                format!("Studio returned HTTP {status} for the release request."),
            )
            .with_hint("Check the API URL and release state, then retry when Studio is available."),
        }
    }
}

pub(crate) fn invalid_response() -> Diagnostic {
    Diagnostic::new(
        Family::Network,
        "invalid-response",
        "Invalid Studio release response.",
    )
}

fn read_body(response: &mut Response<Body>) -> Result<Vec<u8>, ureq::Error> {
    response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
}

fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, Diagnostic> {
    serde_json::from_slice(body).map_err(|_| invalid_response())
}

// Check the redacted data before it can feed either output format or a later request.
// Numbers (including IDs, cursors and diagnostic locations) cannot be redacted in place.
fn checked_response<T: Serialize>(config: &RemoteConfig, data: T) -> Result<T, Diagnostic> {
    let serialized = serde_json::to_string(&data).map_err(|_| invalid_response())?;
    if config.contains_token(&serialized) {
        return Err(invalid_response());
    }
    Ok(data)
}

// A digest may be omitted. If supplied, it must be a string, even on a replay.
fn present_digest<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

#[derive(Deserialize)]
struct StudioErrors {
    errors: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct StudioError {
    family: Option<String>,
    code: Option<String>,
    message: String,
    file: Option<String>,
    line: Option<usize>,
    column: Option<usize>,
}

fn studio_error(response: &mut Response<Body>) -> Option<StudioError> {
    let body = read_body(response).ok()?;
    let StudioErrors { errors } = serde_json::from_slice(&body).ok()?;
    // A malformed entry should not discard a usable sibling.
    errors
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<StudioError>(entry).ok())
        .find(|error| !error.message.trim().is_empty())
}

impl StudioError {
    fn apply_validation_details(
        self,
        config: &RemoteConfig,
        diagnostic: &mut Diagnostic,
        block_upload: bool,
    ) {
        let Some(code) = self.code else {
            return;
        };
        diagnostic.code = config.redact(&code);
        diagnostic.file = self.file.map(|file| config.redact(&file).into());
        diagnostic.line = self.line;
        diagnostic.column = self.column;
        // An unknown family must not change the validation exit status or lose the code.
        diagnostic.family = match self.family.as_deref() {
            Some("manifest") => Family::Manifest,
            Some("liquid") => Family::Liquid,
            Some("render") => Family::Render,
            Some("css") => Family::Css,
            Some("settings") => Family::Settings,
            None if code == "incompatible-settings" => Family::Manifest,
            // Studio's block validator can return just a code and a file.
            _ if block_upload => blocks::validation_family(diagnostic),
            _ => Family::Bundle,
        };
    }
}

fn api_agent(url: &str) -> Agent {
    // An authenticated request must never be forwarded to a redirect target.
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

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::tls::RootCerts;

    #[test]
    fn https_requests_verify_certificates_with_explicit_roots() {
        let agent = api_agent("https://example.com");
        let tls = agent.config().tls_config();
        assert!(agent.config().https_only());
        assert!(!tls.disable_verification());
        assert!(matches!(tls.root_certs(), RootCerts::Specific(_)));
    }
}
