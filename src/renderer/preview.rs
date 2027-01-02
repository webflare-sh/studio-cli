use std::collections::BTreeMap;
use std::sync::Arc;

use super::artifact::{BLOCK_SCHEMA, BLOCK_TOKENS, PAGES};
use rquickjs::{Ctx, Function, Object, Persistent};
use serde::Deserialize;
use serde_json::Value;

use super::{
    BundleData, BundleEntry, Renderer, bundle_files, fixtures, json_error, manifest_source,
};
use crate::{CliError, diagnostics::Family};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewRequest {
    pub scenario: String,
    /// Leave unset to follow the selected scenario's initial locale.
    pub locale: Option<String>,
    pub preset: Option<String>,
    /// Leave unset to use the theme's color mode or the fixture's branding.
    pub mode: Option<String>,
}

impl Default for PreviewRequest {
    fn default() -> Self {
        Self {
            scenario: "default".into(),
            locale: None,
            preset: None,
            mode: None,
        }
    }
}

impl PreviewRequest {
    pub(crate) fn check(&self) -> Result<&str, CliError> {
        let invalid = |message| CliError::new(Family::Cli, "invalid-arguments", message);
        let scenario = fixtures::catalog()?
            .scenarios
            .iter()
            .find(|scenario| scenario.id == self.scenario)
            .ok_or_else(|| {
                invalid("Unknown preview scenario")
                    .with_hint("Run theme dev --list-scenarios to see the available IDs.")
            })?;
        let locale = self.locale.as_deref().unwrap_or(scenario.locale);
        if !matches!(locale, "en" | "de" | "ar") {
            return Err(invalid("Expected locale en, de or ar"));
        }
        if !matches!(self.mode.as_deref(), None | Some("light" | "dark")) {
            return Err(invalid("Expected mode light or dark"));
        }
        if let Some(key) = &self.preset {
            if key.is_empty()
                || key.len() > 64
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            {
                return Err(invalid("Expected a preset key"));
            }
        }
        Ok(locale)
    }
}

#[derive(Debug, Deserialize)]
pub struct PreviewBundle {
    pub html: String,
    pub token_css: String,
    pub theme_css: String,
    pub locale: String,
    pub direction: String,
    pub mode: String,
    pub theme_key: String,
    pub theme_name: String,
    pub theme_version: String,
    #[serde(skip)]
    pub assets: Arc<BTreeMap<String, Vec<u8>>>,
}

/// The borrowed renderer keeps the QuickJS context alive for the lifetime of
/// the prepared function. All variants share the same validated asset bytes.
pub(crate) struct PreparedPreview<'a> {
    renderer: &'a Renderer,
    render: Persistent<Function<'static>>,
    pub block_tenant: Option<u32>,
    pub block_paths: Option<(String, String)>,
    pub assets: Arc<BTreeMap<String, Vec<u8>>>,
}

fn block_error(mut error: CliError) -> CliError {
    if error.family == Family::Manifest {
        error.file = Some("block.json".into());
        error.message = error.message.replacen("theme.json", "block.json", 1);
    }
    error
}

fn block_report<'js>(
    ctx: &Ctx<'js>,
    entries: &[BundleEntry],
    tenant: Option<u32>,
) -> rquickjs::Result<Object<'js>> {
    let validate: Function = ctx.eval(include_str!("block.js"))?;
    validate.call((
        bundle_files(ctx, entries)?,
        ctx.json_parse(BLOCK_SCHEMA)?,
        tenant,
    ))
}

fn block_text(entries: &[BundleEntry]) -> Option<&str> {
    let manifest = entries.iter().find(|e| e.path == "block.json")?;
    std::str::from_utf8(manifest.data.as_bytes()).ok()
}

impl Renderer {
    pub(crate) fn bind_block_styles(
        &self,
        entries: &[BundleEntry],
        tenant: u32,
    ) -> Result<Option<(String, String)>, CliError> {
        self.engine
            .execute_with_manifest(block_text(entries), |ctx| {
                let report = block_report(ctx, entries, None)?;
                let manifest: Object = report.get("manifest")?;
                let path: Option<String> = manifest.get("styles")?;
                let bind: Function = report.get("bindStyles")?;
                let css: Option<String> = bind.call((tenant,))?;
                Ok(path.zip(css))
            })
            .map_err(block_error)
    }

    pub(crate) fn validate_block(
        &self,
        entries: &[BundleEntry],
        tenant: Option<u32>,
    ) -> Result<Value, CliError> {
        let json = self
            .engine
            .execute_with_manifest(block_text(entries), |ctx| {
                let report = block_report(ctx, entries, tenant)?;
                report.remove("templates")?;
                report.remove("css")?;
                ctx.json_stringify(report)?.unwrap().to_string()
            })
            .map_err(block_error)?;
        serde_json::from_str(&json).map_err(json_error)
    }

    pub(crate) fn prepare_block(
        &self,
        entries: &[BundleEntry],
        slot: &str,
    ) -> Result<PreparedPreview<'_>, CliError> {
        // The watcher appends the local mock after the sorted upload entries.
        let (sources, mock) = match entries.split_last() {
            Some((entry, sources)) if entry.path == "preview.json" => {
                (sources, entry.data.as_bytes())
            }
            _ => (entries, b"{}".as_slice()),
        };
        let props: Value = serde_json::from_slice(mock).map_err(|error| {
            let mut diagnostic = CliError::new(Family::Manifest, "invalid-json", error.to_string());
            diagnostic.file = Some("preview.json".into());
            diagnostic.line = Some(error.line());
            diagnostic.column = Some(error.column());
            diagnostic
        })?;
        if !props.is_object() {
            let mut error = CliError::new(
                Family::Manifest,
                "invalid-manifest",
                "Expected a mock props object.",
            );
            error.file = Some("preview.json".into());
            return Err(error);
        }
        let (render, tenant, prefix, directory) = self
            .engine
            .execute_with_manifest(block_text(sources), |ctx| {
                let report = block_report(ctx, sources, None)?;
                let tenant: u32 = report.get("tenant")?;
                let manifest: Object = report.get("manifest")?;
                let key: String = manifest.get("key")?;
                let path: Option<String> = manifest.get("styles")?;
                let directory = path
                    .as_deref()
                    .and_then(|s| s.rsplit_once('/'))
                    .map(|(dir, _)| format!("{dir}/"))
                    .unwrap_or_default();
                let prepare: Function = ctx.eval(include_str!("block-preview.js"))?;
                let render: Function = prepare.call((
                    report,
                    ctx.json_parse(props.to_string())?,
                    slot,
                    ctx.json_parse(PAGES)?,
                ))?;
                Ok((
                    Persistent::save(ctx, render),
                    tenant,
                    format!("/blocks/{key}/1/"),
                    directory,
                ))
            })
            .map_err(block_error)?;
        let mut prepared = self.prepared(sources, render);
        prepared.block_tenant = Some(tenant);
        prepared.block_paths = Some((prefix, directory));
        Ok(prepared)
    }

    pub(crate) fn prepare_preview(
        &self,
        entries: &[BundleEntry],
    ) -> Result<PreparedPreview<'_>, CliError> {
        let catalog = fixtures::catalog()?;
        let render = self
            .engine
            .execute_with_manifest(manifest_source(entries), |ctx| {
                let api: Object = ctx.globals().get("Webflare")?;
                let validate: Function = api.get("validateThemeBundle")?;
                let report: Object = validate.call((bundle_files(ctx, entries)?,))?;

                // Validation accepts text or bytes, but compileCss and the Liquid
                // source map both require strings. Decode only after validation.
                let sources = Object::new(ctx.clone())?;
                for entry in entries {
                    if entry.path.ends_with(".liquid") || entry.path.ends_with(".css") {
                        let source = match &entry.data {
                            BundleData::Text(text) => text.as_str(),
                            BundleData::Bytes(bytes) => std::str::from_utf8(bytes)?,
                        };
                        sources.set(entry.path.as_str(), source)?;
                    }
                }
                let scenarios = Object::new(ctx.clone())?;
                for scenario in &catalog.scenarios {
                    scenarios.set(scenario.id, ctx.json_parse(scenario.source)?)?;
                }
                let prepare: Function = ctx.eval(include_str!("preview.js"))?;
                let render: Function = prepare.call((report, sources, scenarios))?;
                Ok(Persistent::save(ctx, render))
            })?;
        Ok(self.prepared(entries, render))
    }

    fn prepared(
        &self,
        entries: &[BundleEntry],
        render: Persistent<Function<'static>>,
    ) -> PreparedPreview<'_> {
        let assets = entries
            .iter()
            .filter_map(|entry| {
                let BundleData::Bytes(bytes) = &entry.data else {
                    return None;
                };
                match entry.path.rsplit_once('.')?.1 {
                    "png" | "jpg" | "jpeg" | "webp" | "woff2" => {
                        Some((entry.path.clone(), bytes.clone()))
                    }
                    _ => None,
                }
            })
            .collect();
        PreparedPreview {
            block_tenant: None,
            block_paths: None,
            renderer: self,
            render,
            assets: Arc::new(assets),
        }
    }
}

impl PreparedPreview<'_> {
    pub fn render(&self, request: &PreviewRequest) -> Result<PreviewBundle, CliError> {
        let locale = request.check()?;
        let json: Option<String> = self.renderer.engine.execute(|ctx| {
            let render = self.render.clone().restore(ctx)?;
            render.call((
                request.scenario.as_str(),
                locale,
                request.preset.as_deref(),
                request.mode.as_deref(),
            ))
        })?;
        let Some(json) = json else {
            let mut error = CliError::new(
                Family::Settings,
                "unknown-preset",
                format!(
                    "Unknown preset '{}'",
                    request.preset.as_deref().unwrap_or_default()
                ),
            );
            error.file = Some("theme.json".into());
            return Err(error);
        };
        let mut bundle: PreviewBundle = serde_json::from_str(&json).map_err(json_error)?;
        if self.block_paths.is_some() {
            // Keep the verified theme token sheets outside the JavaScript VM.
            let (_, css) = BLOCK_TOKENS
                .iter()
                .find(|(lang, _)| *lang == locale)
                .expect("validated preview locale");
            bundle.token_css = (*css).into();
        }
        bundle.assets = Arc::clone(&self.assets);
        Ok(bundle)
    }
}
