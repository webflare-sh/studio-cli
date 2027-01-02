//! Offline execution of Studio's verified LiquidJS renderer.

pub mod artifact;
pub mod fixtures;
mod preview;
mod runtime;

use std::collections::BTreeMap;

use rquickjs::{Array, Ctx, Function, Object, TypedArray, Value};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value as Json;

use crate::{CliError, diagnostics::Family};
pub use artifact::verify_conformance_dir;
pub(crate) use preview::PreparedPreview;
pub use preview::{PreviewBundle, PreviewRequest};
use runtime::Engine;
pub use runtime::RuntimeLimits;

pub const CONFORMANCE_INPUTS: [&str; 7] = [
    "fixtures/content-v4/bundles.json",
    "fixtures/content-v4/custom.json",
    "fixtures/content-v4/pages.json",
    "fixtures/content-v4/settings.json",
    "fixtures/content-v4/errors.json",
    "fixtures/security/rejected-css.json",
    "fixtures/security/rejected-svg.json",
];

#[derive(Debug, Deserialize)]
pub struct ConformanceOutput {
    pub reports: BTreeMap<String, Json>,
    pub errors: Vec<String>,
    /// Original UTF-8 output keyed by artifact-relative golden path.
    pub output: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct BundleEntry {
    pub path: String,
    pub data: BundleData,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum BundleData {
    Text(String),
    Bytes(Vec<u8>),
}

impl BundleData {
    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }
}

fn manifest_source(entries: &[BundleEntry]) -> Option<&str> {
    let manifest = entries.iter().find(|entry| entry.path == "theme.json")?;
    std::str::from_utf8(manifest.data.as_bytes()).ok()
}

pub(crate) struct BundleLimits {
    pub files: usize,
    pub bytes: u64,
    pub manifest_bytes: u64,
    pub liquid_bytes: u64,
    pub css_bytes: u64,
    pub raster_bytes: u64,
    pub font_bytes: u64,
}

/// One verified Webflare script in an isolated QuickJS context.
pub struct Renderer {
    engine: Engine,
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("version", &artifact::RENDERER_VERSION)
            .finish_non_exhaustive()
    }
}

/// Minimum QuickJS heap required to compile the embedded renderer script safely.
/// QuickJS's bytecode compiler can abort on debug assertions if OOM occurs mid-parse.
const MIN_STARTUP_MEMORY_BYTES: usize = 16 * 1024 * 1024;

impl Renderer {
    pub fn new(limits: RuntimeLimits) -> Result<Self, CliError> {
        let (script, categories) = artifact::verified_artifact()?;
        if limits.memory_limit_bytes < MIN_STARTUP_MEMORY_BYTES {
            return Err(CliError::new(
                Family::Internal,
                "renderer-memory-limit",
                format!(
                    "QuickJS memory limit ({} bytes) is below the minimum startup requirement ({MIN_STARTUP_MEMORY_BYTES} bytes)",
                    limits.memory_limit_bytes
                ),
            ));
        }
        let engine = Engine::new(limits, categories)?;
        let version = engine.execute(|ctx| {
            ctx.eval::<(), _>(script)?;
            let api: Object = ctx.globals().get("Webflare")?;
            Ok(api.get::<_, Value>("rendererVersion")?.as_number())
        })?;
        if version != Some(artifact::RENDERER_VERSION.into()) {
            return Err(CliError::new(
                Family::Internal,
                "renderer-version",
                "Unsupported Webflare renderer version",
            ));
        }
        Ok(Self { engine })
    }

    /// Render a synthetic v4 page against the supplied local bundle.
    pub fn render_preview(
        &self,
        entries: &[BundleEntry],
        request: &PreviewRequest,
    ) -> Result<PreviewBundle, CliError> {
        self.prepare_preview(entries)?.render(request)
    }

    pub fn run_conformance(
        &self,
        inputs: &BTreeMap<String, String>,
    ) -> Result<ConformanceOutput, CliError> {
        if inputs.len() != CONFORMANCE_INPUTS.len()
            || !CONFORMANCE_INPUTS
                .iter()
                .all(|key| inputs.contains_key(*key))
        {
            return Err(CliError::new(
                Family::Internal,
                "conformance-inputs",
                "Expected exactly the seven conformance input files",
            ));
        }
        self.call("runConformance", None, |_, run| run.call((inputs,)))
    }

    pub(crate) fn bundle_limits(&self) -> Result<BundleLimits, CliError> {
        self.engine.execute(|ctx| {
            let api: Object = ctx.globals().get("Webflare")?;
            let limits: Object = api.get("themeLimits")?;
            let bundle: Object = limits.get("bundle")?;
            Ok(BundleLimits {
                files: bundle.get("files")?,
                bytes: bundle.get("bytes")?,
                manifest_bytes: bundle.get("manifestBytes")?,
                liquid_bytes: bundle.get("liquidBytes")?,
                css_bytes: bundle.get("cssBytes")?,
                raster_bytes: bundle.get("rasterBytes")?,
                font_bytes: bundle.get("fontBytes")?,
            })
        })
    }

    /// Validate original manifest text, including duplicate JSON keys.
    pub fn parse_theme_manifest(&self, json: &str) -> Result<Json, CliError> {
        serde_json::from_str(&self.parse_theme_manifest_raw(json)?).map_err(json_error)
    }

    // Keep validated manifests in QuickJS's JSON representation for compatibility
    // checks. Rounding a range bound or step in Rust can change the accepted values.
    pub(crate) fn parse_theme_manifest_raw(&self, json: &str) -> Result<String, CliError> {
        self.call_raw("parseThemeManifest", Some(json), |_, parse| {
            parse.call((json,))
        })
    }

    pub(crate) fn validated_bundle_manifest(
        &self,
        entries: &[BundleEntry],
    ) -> Result<String, CliError> {
        self.call_raw(
            "validateThemeBundle",
            manifest_source(entries),
            |ctx, validate| {
                let report: Object = validate.call((bundle_files(ctx, entries)?,))?;
                report.get("manifest")
            },
        )
    }

    /// Keep the original entry order, duplicate paths, source text and binary bytes.
    pub fn validate_theme_bundle(
        &self,
        entries: &[BundleEntry],
        previous: Option<&Json>,
    ) -> Result<Json, CliError> {
        let previous = previous
            .map(serde_json::to_string)
            .transpose()
            .map_err(json_error)?;
        self.validate_with_previous(entries, previous.as_deref())
    }

    pub(crate) fn validate_with_previous<T: DeserializeOwned>(
        &self,
        entries: &[BundleEntry],
        previous: Option<&str>,
    ) -> Result<T, CliError> {
        self.call(
            "validateThemeBundle",
            manifest_source(entries),
            |ctx, validate| {
                let files = bundle_files(ctx, entries)?;
                let options = Object::new(ctx.clone())?;
                if let Some(previous) = previous {
                    options.set("previous", ctx.json_parse(previous)?)?;
                }
                validate.call((files, options))
            },
        )
    }

    fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        manifest: Option<&str>,
        invoke: impl for<'js> FnOnce(&Ctx<'js>, Function<'js>) -> rquickjs::Result<Value<'js>>,
    ) -> Result<T, CliError> {
        let json = self.call_raw(method, manifest, invoke)?;
        serde_json::from_str(&json).map_err(json_error)
    }

    fn call_raw(
        &self,
        method: &str,
        manifest: Option<&str>,
        invoke: impl for<'js> FnOnce(&Ctx<'js>, Function<'js>) -> rquickjs::Result<Value<'js>>,
    ) -> Result<String, CliError> {
        self.engine.execute_with_manifest(manifest, |ctx| {
            let api: Object = ctx.globals().get("Webflare")?;
            let result = invoke(ctx, api.get(method)?)?;
            ctx.json_stringify(result)?
                .ok_or_else(|| rquickjs::Error::new_from_js("undefined", "JSON"))?
                .to_string()
        })
    }
}

fn bundle_files<'js>(ctx: &Ctx<'js>, entries: &[BundleEntry]) -> rquickjs::Result<Array<'js>> {
    let files = Array::new(ctx.clone())?;
    for (index, entry) in entries.iter().enumerate() {
        let pair = Array::new(ctx.clone())?;
        pair.set(0, entry.path.as_str())?;
        match &entry.data {
            BundleData::Text(text) => pair.set(1, text.as_str())?,
            BundleData::Bytes(bytes) => {
                pair.set(1, TypedArray::<u8>::new_copy(ctx.clone(), bytes)?)?
            }
        }
        files.set(index, pair)?;
    }
    Ok(files)
}

fn json_error(error: serde_json::Error) -> CliError {
    CliError::new(Family::Internal, "renderer-json", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn startup_obeys_limits() {
        for (limits, expected) in [
            (
                RuntimeLimits {
                    memory_limit_bytes: 1024 * 1024,
                    ..RuntimeLimits::default()
                },
                "renderer-memory-limit",
            ),
            (
                RuntimeLimits {
                    max_stack_size_bytes: 4096,
                    ..RuntimeLimits::default()
                },
                "renderer-stack-limit",
            ),
            (
                RuntimeLimits {
                    timeout: Duration::ZERO,
                    ..RuntimeLimits::default()
                },
                "renderer-timeout",
            ),
        ] {
            let error = Renderer::new(limits).unwrap_err();
            assert_eq!(error.code, expected, "{error:?}");
        }
    }
}
