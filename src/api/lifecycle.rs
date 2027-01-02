use std::num::NonZeroU64;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::{
    Operation, ReleaseId, Releases, checked_response, decode, invalid_response, present_digest,
    read_body,
};
use crate::config::RemoteConfig;
use crate::diagnostics::{Diagnostic, Family};
use crate::theme::ThemePackage;

fn release_id<'de, D: Deserializer<'de>>(value: D) -> Result<NonZeroU64, D::Error> {
    ReleaseId::deserialize(value)?
        .number()
        .map_err(serde::de::Error::custom)
}

fn next_cursor<'de, D: Deserializer<'de>>(value: D) -> Result<Option<NonZeroU64>, D::Error> {
    Option::<ReleaseId>::deserialize(value)?
        .map(|id| id.number())
        .transpose()
        .map_err(serde::de::Error::custom)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Versions {
    pub releases: Vec<Version>,
    #[serde(deserialize_with = "next_cursor")]
    pub next_cursor: Option<NonZeroU64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Version {
    #[serde(flatten)]
    pub release: Release,
    #[serde(deserialize_with = "Option::deserialize")]
    pub active_version: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Release {
    #[serde(deserialize_with = "release_id")]
    pub id: NonZeroU64,
    pub key: String,
    pub version: String,
    pub deprecated: bool,
    schema_version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_digest",
        skip_serializing_if = "Option::is_none"
    )]
    digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fallbacks: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    created_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    published_at: Option<String>,
}

impl Release {
    fn redact(&mut self, config: &RemoteConfig) {
        self.key = config.redact(&self.key);
        self.version = config.redact(&self.version);
        for value in [
            &mut self.status,
            &mut self.name,
            &mut self.digest,
            &mut self.created_at,
            &mut self.published_at,
        ]
        .into_iter()
        .flatten()
        {
            *value = config.redact(value);
        }
        if let Some(value) = &mut self.fallbacks {
            redact_fallbacks(config, value);
        }
    }
}

fn redact_fallbacks(config: &RemoteConfig, value: &mut Value) {
    match value {
        Value::String(s) => *s = config.redact(s),
        Value::Array(values) => {
            for item in values {
                redact_fallbacks(config, item);
            }
        }
        Value::Object(map) => {
            for (key, mut item) in std::mem::take(map) {
                redact_fallbacks(config, &mut item);
                map.insert(config.redact(&key), item);
            }
        }
        _ => {}
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Preview {
    pub url: String,
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Promote,
    Rollback,
    Deprecate,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Transition {
    pub release: Release,
    #[serde(deserialize_with = "Option::deserialize")]
    pub active_version: Option<String>,
}

// A lost response and an HTTP rejection can have the same diagnostic code.
pub(crate) enum PostError {
    Rejected(Diagnostic),
    Unconfirmed(Diagnostic),
}

impl From<PostError> for Diagnostic {
    fn from(error: PostError) -> Self {
        match error {
            PostError::Rejected(cause) | PostError::Unconfirmed(cause) => cause,
        }
    }
}

impl Releases<'_> {
    pub fn versions(
        &self,
        key: Option<&str>,
        limit: Option<u8>,
        cursor: Option<NonZeroU64>,
    ) -> Result<Versions, Diagnostic> {
        let body = self.get_page(&self.url, key, limit, cursor)?;
        let mut page: Versions = decode(&body)?;
        for version in &mut page.releases {
            version.release.redact(self.config);
            version.active_version = version
                .active_version
                .take()
                .map(|s| self.config.redact(&s));
        }
        checked_response(self.config, page)
    }

    pub(super) fn get_page(
        &self,
        url: &str,
        key: Option<&str>,
        limit: Option<u8>,
        cursor: Option<NonZeroU64>,
    ) -> Result<Vec<u8>, Diagnostic> {
        let auth = self.config.authorization()?;
        let get = || {
            let mut request = self.agent.get(url).header("Authorization", auth.clone());
            if let Some(key) = key {
                request = request.query("key", key);
            }
            if let Some(limit) = limit {
                request = request.query("limit", limit.to_string());
            }
            if let Some(cursor) = cursor {
                request = request.query("cursor", cursor.to_string());
            }
            request.call()
        };

        // Only the read-only list operation is safe to repeat automatically.
        let mut delays = [50, 100].into_iter();
        loop {
            let delay = delays.next();
            let result = match (get(), delay) {
                (Ok(mut response), _) if response.status() == 200 => read_body(&mut response),
                (Ok(response), Some(ms)) if response.status() == 503 => {
                    drop(response);
                    thread::sleep(Duration::from_millis(ms));
                    continue;
                }
                (Ok(response), _) => return Err(self.http_error(response, Operation::Lifecycle)),
                (Err(error), _) => Err(error),
            };
            match result {
                Ok(body) => return Ok(body),
                Err(
                    ureq::Error::Io(_) | ureq::Error::ConnectionFailed | ureq::Error::Timeout(_),
                ) => {
                    thread::sleep(Duration::from_millis(delay.ok_or_else(network_error)?));
                }
                Err(_) => return Err(network_error()),
            }
        }
    }

    pub fn preview(
        &self,
        id: NonZeroU64,
        system_target: Option<NonZeroU64>,
    ) -> Result<Preview, Diagnostic> {
        let url = match system_target {
            Some(tenant) => format!("{}/{id}/preview/{tenant}", self.url),
            None => format!("{}/{id}/preview", self.url),
        };
        let grant: Preview = decode(&self.post_empty(url, 201)?)?;
        if !self.config.valid_preview_url(&grant.url) {
            return Err(invalid_response());
        }
        Ok(grant)
    }

    pub fn transition(
        &self,
        id: NonZeroU64,
        action: Action,
        uploaded: Option<&ThemePackage>,
    ) -> Result<Transition, PostError> {
        let verb = match action {
            Action::Promote => "promote",
            Action::Rollback => "rollback",
            Action::Deprecate => "deprecate",
        };
        let url = format!("{}/{id}/{verb}", self.url);
        let mut result: Transition =
            decode(&self.post_empty(url, 200)?).map_err(PostError::Unconfirmed)?;
        let release = &result.release;
        if release.id != id
            || uploaded.is_some_and(|package| {
                !package.matches_release(&release.key, &release.version, release.digest.as_deref())
            })
        {
            return Err(PostError::Unconfirmed(invalid_response()));
        }
        result.release.redact(self.config);
        result.active_version = result.active_version.map(|s| self.config.redact(&s));
        checked_response(self.config, result).map_err(PostError::Unconfirmed)
    }

    pub(super) fn post_empty(&self, url: String, expected: u16) -> Result<Vec<u8>, PostError> {
        let auth = self.config.authorization().map_err(PostError::Rejected)?;
        let mut response = self
            .agent
            .post(url)
            .header("Authorization", auth)
            .send_empty()
            .map_err(|_| PostError::Unconfirmed(network_error()))?;
        let status = response.status();
        if status != expected {
            let error = self.http_error(response, Operation::Lifecycle);
            return Err(if status.is_client_error() && status != 408 {
                PostError::Rejected(error)
            } else {
                PostError::Unconfirmed(error)
            });
        }
        read_body(&mut response).map_err(|_| PostError::Unconfirmed(network_error()))
    }
}

pub(super) fn network_error() -> Diagnostic {
    // Transport errors can include the request. Never echo them or the URL.
    Diagnostic::new(
        Family::Network,
        "request-failed",
        "Could not complete the Studio release request.",
    )
    .with_hint("Check the API URL, connection and release state before retrying.")
}
