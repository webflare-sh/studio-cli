use std::collections::BTreeMap;
use std::sync::Arc;

use rquickjs::{Function, Object, Persistent};
use serde::Deserialize;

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
    pub assets: Arc<BTreeMap<String, Vec<u8>>>,
}

impl Renderer {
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
        Ok(PreparedPreview {
            renderer: self,
            render,
            assets: Arc::new(assets),
        })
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
        bundle.assets = Arc::clone(&self.assets);
        Ok(bundle)
    }
}
