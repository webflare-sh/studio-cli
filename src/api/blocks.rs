use super::{
    Action, Operation, Preview, ReleaseId, Releases, api_agent, checked_response, decode,
    invalid_response, lifecycle::network_error, read_body,
};
use crate::{
    blocks::Package,
    cli::BlockPage,
    config::RemoteConfig,
    diagnostics::{Diagnostic, Family},
    renderer::artifact::sha256,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::num::NonZeroU64;

pub(super) fn validation_family(error: &Diagnostic) -> Family {
    let Ok((_, categories)) = crate::renderer::artifact::verified_artifact() else {
        return Family::Bundle;
    };
    let css = error
        .file
        .as_deref()
        .is_some_and(|path| path.ends_with(".css"));
    [
        Family::Manifest,
        Family::Bundle,
        Family::Liquid,
        Family::Render,
        Family::Css,
    ]
    .into_iter()
    .find(|family| {
        !(*family == Family::Liquid && css)
            && categories
                .get(family)
                .is_some_and(|codes| codes.contains(&error.code.as_str()))
    })
    .unwrap_or(Family::Bundle)
}

pub(crate) struct Blocks<'a>(Releases<'a>);

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    id: ReleaseId,
    key: String,
    version: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    block: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    labels: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema_version: Option<u64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    id: u32,
    key: String,
    labels: Value,
    group: Option<Value>,
    active_version: Option<String>,
    active_schema_version: Option<u64>,
    active_release: Option<Release>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    #[serde(flatten)]
    release: Release,
    active_version: Option<String>,
    created_at: Option<String>,
    published_at: Option<String>,
    deprecated_at: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Rows {
    Blocks { blocks: Vec<Registration> },
    Versions { releases: Vec<Version> },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page {
    #[serde(flatten)]
    rows: Rows,
    next_cursor: Option<u32>,
}

impl fmt::Display for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.rows {
            Rows::Blocks { blocks } if blocks.is_empty() => write!(f, "No blocks found.")?,
            Rows::Blocks { blocks } => {
                write!(f, "ID\tBlock\tActive version")?;
                for b in blocks {
                    write!(
                        f,
                        "\n{}\t{}\t{}",
                        b.id,
                        b.key,
                        b.active_version.as_deref().unwrap_or("-")
                    )?;
                }
            }
            Rows::Versions { releases } if releases.is_empty() => write!(f, "No releases found.")?,
            Rows::Versions { releases } => {
                write!(f, "ID\tBlock\tVersion\tStatus\tActive version")?;
                for row in releases {
                    let r = &row.release;
                    write!(
                        f,
                        "\n{}\t{}\t{}\t{}\t{}",
                        r.id,
                        r.key,
                        r.version,
                        r.status,
                        row.active_version.as_deref().unwrap_or("-")
                    )?;
                }
            }
        }
        if let Some(cursor) = self.next_cursor {
            write!(f, "\nNext page with --cursor {cursor}")?;
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResultReport {
    release: Release,
    #[serde(skip_serializing_if = "Option::is_none")]
    validation: Option<Value>,
    #[serde(
        default,
        deserialize_with = "active_version",
        skip_serializing_if = "Option::is_none"
    )]
    active_version: Option<Option<String>>,
}

// Upload responses omit activeVersion. Deprecating a draft can return null.
fn active_version<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

impl fmt::Display for ResultReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = &self.release;
        write!(
            f,
            "Block {} {} — release {} ({})",
            r.key, r.version, r.id, r.status
        )?;
        if let Some(active) = &self.active_version {
            write!(
                f,
                "\nActive version  {}",
                active.as_deref().unwrap_or("none")
            )?;
        }
        Ok(())
    }
}

impl<'a> Blocks<'a> {
    pub fn new(config: &'a RemoteConfig, tenant: u32) -> Self {
        Self(Releases {
            config,
            agent: api_agent(config.api_url()),
            block: true,
            url: format!(
                "{}/api/extensions/tenants/{tenant}/blocks",
                config.api_url()
            ),
        })
    }

    pub fn list(&self, page: BlockPage, key: Option<&str>) -> Result<Page, Diagnostic> {
        let client = &self.0;
        let url = match key {
            Some(key) => format!("{}/{key}/releases", client.url),
            None => client.url.clone(),
        };
        let body = client.get_page(
            &url,
            None,
            page.limit,
            page.cursor.and_then(|n| NonZeroU64::new(n.into())),
        )?;
        let result: Page = decode(&body)?;
        match (&result.rows, key) {
            (Rows::Blocks { .. }, None) => {}
            (Rows::Versions { releases }, Some(key))
                if releases.iter().all(|v| v.release.key == key) => {}
            _ => return Err(invalid_response()),
        }
        checked_response(client.config, result)
    }

    pub fn push(&self, package: Package, promote: bool) -> Result<ResultReport, Diagnostic> {
        let client = &self.0;
        let index: Vec<_> = package
            .entries
            .iter()
            .map(|e| (&e.path, sha256(e.data.as_bytes())))
            .collect();
        let digest = sha256(&serde_json::to_vec(&index).map_err(|_| invalid_response())?);
        let files: Vec<_> = package
            .entries
            .iter()
            .map(|e| (&e.path, STANDARD.encode(e.data.as_bytes())))
            .collect();
        let payload = json!({"digest":digest,"files":files,"promote":promote}).to_string();
        let mut response = client
            .agent
            .post(&client.url)
            .header("Authorization", client.config.authorization()?)
            .header("Content-Type", "application/json")
            .send(payload.as_bytes())
            .map_err(|_| network_error())?;
        if response.status() != 201 {
            return Err(client.http_error(response, Operation::Upload));
        }
        let result: ResultReport = decode(&read_body(&mut response).map_err(|_| network_error())?)?;
        let r = &result.release;
        let manifest = &package.report["manifest"];
        r.id.number()?;
        if r.key != manifest["key"]
            || r.version != manifest["releaseVersion"]
            || r.digest.as_ref().is_some_and(|d| d != &digest)
            || r.status != if promote { "published" } else { "draft" }
        {
            return Err(invalid_response());
        }
        checked_response(client.config, result)
    }

    pub fn preview(&self, id: u32, host: &str) -> Result<Preview, Diagnostic> {
        let client = &self.0;
        if host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return Err(Diagnostic::new(
                Family::Cli,
                "invalid-arguments",
                "Expected a staging hostname without scheme or path.",
            ));
        }
        let url = format!("{}/releases/{id}/preview", client.url);
        let grant: Preview = decode(&client.post_empty(url, 201)?)?;
        let authority = grant
            .url
            .strip_prefix("https://")
            .and_then(|s| s.split_once('/'))
            .map(|(h, _)| h);
        if !client.config.valid_preview_url(&grant.url)
            || !authority.is_some_and(|h| h.eq_ignore_ascii_case(host))
        {
            return Err(invalid_response()
                .with_hint("Check the expected staging host and request a new grant."));
        }
        Ok(grant)
    }

    pub fn transition(&self, id: u32, action: Action) -> Result<ResultReport, Diagnostic> {
        let client = &self.0;
        let verb = match action {
            Action::Promote => "promote",
            Action::Rollback => "rollback",
            Action::Deprecate => "deprecate",
        };
        let url = format!("{}/releases/{id}/{verb}", client.url);
        let result: ResultReport = decode(&client.post_empty(url, 200)?)?;
        if result.release.id.number()?.get() != u64::from(id) {
            return Err(invalid_response());
        }
        checked_response(client.config, result)
    }
}
