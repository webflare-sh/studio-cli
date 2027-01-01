//! Verified, offline Content API v4 preview scenarios.

use std::fmt;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::artifact::CONTENT_API_VERSION;
use crate::snapshot::Manifest;
use crate::{CliError, diagnostics::Family};

pub const FIXTURES_DIGEST: &str =
    "0a28f0f88ed8faf896bd25c49ca065502a550b91f5a5efab1c89cb011afa3305";
const MANIFEST: &[u8] = include_bytes!("../../embedded/fixtures/manifest.json");

macro_rules! fixtures {
    ($($path:literal),+ $(,)?) => {
        &[$(($path, include_bytes!(concat!("../../embedded/fixtures/", $path)))),+]
    };
}

const FILES: &[(&str, &[u8])] = fixtures![
    "default.json",
    "multilingual-de.json",
    "rtl-ar.json",
    "legacy-intro.json",
    "section-modes.json",
    "settings-all.json",
    "forms-and-consent.json",
];

fn invalid(reason: impl fmt::Display) -> CliError {
    CliError::new(Family::Internal, "invalid-fixtures", reason.to_string())
}

/// Verify an entire preview inventory against the same pin used by the CLI.
pub fn verify_fixtures(bytes: &[u8], files: &[(&str, &[u8])]) -> Result<(), CliError> {
    let mut manifest =
        Manifest::verify(bytes, Some(FIXTURES_DIGEST), "Preview").map_err(invalid)?;
    for (field, version) in [
        ("formatVersion", 1),
        ("contentApiVersion", CONTENT_API_VERSION),
    ] {
        if manifest.fields.get(field).and_then(Value::as_u64) != Some(version.into()) {
            return Err(invalid(format!("Unsupported preview {field}")));
        }
    }
    for &(path, data) in files {
        manifest.check_file(path, data).map_err(invalid)?;
    }
    if let Some(path) = manifest.files.keys().next() {
        return Err(invalid(format!("Missing preview file {path}")));
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Scenario<'a> {
    #[serde(skip_deserializing)]
    pub id: &'a str,
    pub locale: &'a str,
    description: &'a str,
    #[serde(skip)]
    pub(super) source: &'a [u8],
}

#[derive(Serialize)]
pub(crate) struct Catalog {
    pub scenarios: Vec<Scenario<'static>>,
}

impl fmt::Display for Catalog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Preview scenarios")?;
        for scenario in &self.scenarios {
            write!(
                f,
                "\n  {:<18} {}  {}",
                scenario.id, scenario.locale, scenario.description
            )?;
        }
        Ok(())
    }
}

impl Catalog {
    fn load() -> Result<Self, CliError> {
        verify_fixtures(MANIFEST, FILES)?;
        let mut scenarios = Vec::new();
        for &(path, source) in FILES {
            let mut scenario: Scenario = serde_json::from_slice(source).map_err(invalid)?;
            scenario.id = path.strip_suffix(".json").ok_or_else(|| invalid(path))?;
            scenario.source = source;
            scenarios.push(scenario);
        }
        Ok(Self { scenarios })
    }
}

// These bytes cannot change between requests or on a theme reload.
pub(crate) fn catalog() -> Result<&'static Catalog, CliError> {
    static CATALOG: OnceLock<Result<Catalog, CliError>> = OnceLock::new();
    CATALOG
        .get_or_init(Catalog::load)
        .as_ref()
        .map_err(Clone::clone)
}
