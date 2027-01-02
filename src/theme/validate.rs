use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{check_manifest_size, read_bundle, read_entry, supplied_metadata, unsafe_path};
use crate::CliError;
use crate::renderer::{BundleData, BundleEntry, BundleLimits, Renderer, RuntimeLimits};

pub(super) fn validated_manifest(
    renderer: &Renderer,
    path: &Path,
    limits: &BundleLimits,
) -> Result<String, CliError> {
    let metadata = supplied_metadata(path)?;
    let entries = if metadata.is_dir() {
        read_bundle(path, limits)?
    } else {
        check_manifest_size(metadata.len(), limits, "theme.json")?;
        let entry = read_entry(path, "theme.json".into(), metadata.len())?;
        if let BundleData::Text(text) = &entry.data {
            return renderer.parse_theme_manifest_raw(text);
        }
        // Let the bundle validator diagnose invalid UTF-8 from the original bytes.
        vec![entry]
    };
    renderer.validated_bundle_manifest(&entries)
}

pub(crate) fn validate(path: &Path, previous: Option<&Path>) -> Result<Validation, CliError> {
    let (report, _) = validate_theme(path, previous)?;
    Ok(report.summary())
}

// Keep the original bytes with the report. Packaging must never reopen files
// after QuickJS has validated them.
pub(super) fn validate_theme(
    path: &Path,
    previous: Option<&Path>,
) -> Result<(BundleReport, Vec<BundleEntry>), CliError> {
    let renderer = Renderer::new(RuntimeLimits::default())?;
    let limits = renderer.bundle_limits()?;
    let previous = previous
        .map(|path| validated_manifest(&renderer, path, &limits))
        .transpose()?;
    if !supplied_metadata(path)?.is_dir() {
        return Err(unsafe_path(path, "Expected a theme directory"));
    }
    let entries = read_bundle(path, &limits)?;
    let report = renderer.validate_with_previous(&entries, previous.as_deref())?;
    Ok((report, entries))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BundleReport {
    pub manifest: Manifest,
    pub files: Vec<ValidatedFile>,
    bytes: u64,
    stylesheet_bytes: u64,
    template_blocks: Vec<String>,
    fallback_blocks: Vec<String>,
    fixtures: Vec<Fixture>,
}

#[derive(Deserialize)]
pub(super) struct ValidatedFile {
    pub path: String,
    pub kind: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Manifest {
    pub key: String,
    name: String,
    pub version: String,
    schema_version: u64,
    manifest_version: u8,
    theme_api_version: u8,
    liquid_contract_version: u8,
    content_api_version: u8,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    css_bytes: u64,
    html_bytes: u64,
    nodes: u64,
    svg_count: u64,
    iterations: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Validation {
    manifest: Manifest,
    files: Files,
    stylesheet_bytes: u64,
    template_blocks: Vec<String>,
    fallback_blocks: Vec<String>,
    fixtures: Fixtures,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Files {
    count: usize,
    total_bytes: u64,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Fixtures {
    count: usize,
    max_css_bytes: u64,
    max_output_bytes: u64,
    max_nodes: u64,
    max_svg: u64,
    max_iterations: u64,
}

impl BundleReport {
    fn summary(mut self) -> Validation {
        self.template_blocks.sort_unstable();
        self.fallback_blocks.sort_unstable();
        let mut fixtures = Fixtures::default();
        for fixture in self.fixtures {
            fixtures.count += 1;
            fixtures.max_css_bytes = fixtures.max_css_bytes.max(fixture.css_bytes);
            fixtures.max_output_bytes = fixtures.max_output_bytes.max(fixture.html_bytes);
            fixtures.max_nodes = fixtures.max_nodes.max(fixture.nodes);
            fixtures.max_svg = fixtures.max_svg.max(fixture.svg_count);
            fixtures.max_iterations = fixtures.max_iterations.max(fixture.iterations);
        }
        Validation {
            manifest: self.manifest,
            files: Files {
                count: self.files.len(),
                total_bytes: self.bytes,
            },
            stylesheet_bytes: self.stylesheet_bytes,
            template_blocks: self.template_blocks,
            fallback_blocks: self.fallback_blocks,
            fixtures,
        }
    }
}

fn block_list(blocks: &[String]) -> String {
    if blocks.is_empty() {
        "none".into()
    } else {
        blocks.join(", ")
    }
}

impl fmt::Display for Validation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let manifest = &self.manifest;
        writeln!(
            f,
            "Validated {} ({}) {}",
            manifest.name, manifest.key, manifest.version
        )?;
        writeln!(
            f,
            "Schema v{}, Manifest v{}, Theme API v{}, Liquid contract v{}, Content API v{}",
            manifest.schema_version,
            manifest.manifest_version,
            manifest.theme_api_version,
            manifest.liquid_contract_version,
            manifest.content_api_version
        )?;
        writeln!(
            f,
            "{} files ({} bytes), {} bytes of compiled CSS",
            self.files.count, self.files.total_bytes, self.stylesheet_bytes
        )?;
        writeln!(
            f,
            "Provided block templates  {}",
            block_list(&self.template_blocks)
        )?;
        writeln!(
            f,
            "Platform fallbacks        {}",
            block_list(&self.fallback_blocks)
        )?;
        let peaks = &self.fixtures;
        write!(
            f,
            "Peaks across {} fixtures  {} CSS bytes, {} output bytes, {} nodes, SVG count {}, {} iterations",
            peaks.count,
            peaks.max_css_bytes,
            peaks.max_output_bytes,
            peaks.max_nodes,
            peaks.max_svg,
            peaks.max_iterations
        )
    }
}
