use std::fmt;
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Serialize;

use super::validate::validate_theme;
use crate::CliError;
use crate::diagnostics::Family;
use crate::renderer::{BundleData, artifact::sha256};

#[derive(Serialize, PartialEq, Eq)]
pub(super) struct PackagedFile {
    path: String,
    bytes: usize,
    sha256: String,
    kind: String,
    #[serde(skip)]
    data: Vec<u8>,
}

#[derive(Serialize)]
pub(crate) struct ThemePackage {
    pub key: String,
    pub version: String,
    pub digest: String,
    inventory: Vec<PackagedFile>,
}

impl ThemePackage {
    pub fn build(path: &Path) -> Result<Self, CliError> {
        let (report, entries) = validate_theme(path, None)?;
        // Both the directory reader and renderer order paths lexicographically.
        // Check the paths before pairing the validated kinds with source bytes.
        if !entries
            .iter()
            .map(|e| &e.path)
            .eq(report.files.iter().map(|f| &f.path))
        {
            return Err(CliError::new(
                Family::Internal,
                "inventory-mismatch",
                "The validated inventory differs from the source files.",
            ));
        }
        let inventory: Vec<_> = entries
            .into_iter()
            .zip(report.files)
            .map(|(entry, file)| {
                let data = match entry.data {
                    BundleData::Text(text) => text.into_bytes(),
                    BundleData::Bytes(bytes) => bytes,
                };
                PackagedFile {
                    path: entry.path,
                    bytes: data.len(),
                    sha256: sha256(&data),
                    kind: file.kind,
                    data,
                }
            })
            .collect();

        // Studio hashes compact JSON pairs, without a trailing newline.
        let pairs: Vec<_> = inventory
            .iter()
            .map(|file| (&file.path, &file.sha256))
            .collect();
        let digest = sha256(&compact_json(&pairs)?);
        Ok(Self {
            key: report.manifest.key,
            version: report.manifest.version,
            digest,
            inventory,
        })
    }

    pub fn matches_release(&self, key: &str, version: &str, digest: Option<&str>) -> bool {
        key == self.key && version == self.version && digest.is_none_or(|d| d == self.digest)
    }

    pub fn idempotency_key(&self) -> String {
        format!(
            "webflare-theme-{}-{}-{}",
            self.key,
            self.version,
            &self.digest[..16]
        )
    }

    pub fn upload_json(&self) -> Result<Vec<u8>, CliError> {
        #[derive(Serialize)]
        struct Upload<'a> {
            digest: &'a str,
            files: Vec<(&'a str, String)>,
        }
        let files = self
            .inventory
            .iter()
            .map(|file| (file.path.as_str(), STANDARD.encode(&file.data)))
            .collect();
        compact_json(&Upload {
            digest: &self.digest,
            files,
        })
    }
}

fn compact_json(value: &impl Serialize) -> Result<Vec<u8>, CliError> {
    serde_json::to_vec(value)
        .map_err(|error| CliError::new(Family::Internal, "package-json", error.to_string()))
}

impl fmt::Display for ThemePackage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "Dry run for {} {} ({} files)",
            self.key,
            self.version,
            self.inventory.len()
        )?;
        write!(f, "Digest {}", self.digest)?;
        for file in &self.inventory {
            write!(
                f,
                "\n{}  {}  {} bytes  {}",
                file.sha256, file.kind, file.bytes, file.path
            )?;
        }
        Ok(())
    }
}
