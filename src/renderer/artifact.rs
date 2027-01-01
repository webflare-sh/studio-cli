//! Authentication of the public Studio conformance export.

use std::collections::{BTreeMap, HashMap};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::{fmt, fs};

use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::{CliError, diagnostics::Family};

pub const CONFORMANCE_DIGEST: &str =
    "560db452fff47074bcf96734d596f35c5fa7e6f550194b27d5628826f1b61448";
pub const RENDERER_VERSION: u8 = 1;
pub(crate) const MANIFEST_VERSION: u8 = 1;
pub(crate) const THEME_API_VERSION: u8 = 1;
pub(crate) const LIQUID_CONTRACT_VERSION: u8 = 1;
pub(crate) const CONTENT_API_VERSION: u8 = 4;

const MANIFEST: &[u8] = include_bytes!("../../embedded/conformance/manifest.json");
const RENDERER: &[u8] = include_bytes!("../../embedded/conformance/renderer.js");
const CATEGORIES: &str = include_str!("../../embedded/conformance/error-categories.json");
pub(super) const PAGES: &str =
    include_str!("../../embedded/conformance/fixtures/content-v4/pages.json");
const SCHEMA: &[u8] = include_bytes!("../../embedded/conformance/schemas/theme-manifest-v1.json");

pub(super) type Categories = HashMap<Family, Vec<&'static str>>;
type Files = BTreeMap<String, String>;

fn invalid(reason: impl fmt::Display) -> CliError {
    CliError::new(Family::Internal, "invalid-conformance", reason.to_string())
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// Format 1 contains only objects, strings and unsigned integers. Check decoded
// keys as we parse each object, before serde_json can overwrite a duplicate.
struct ManifestValue(Value);

impl<'de> Deserialize<'de> for ManifestValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Field;
        impl<'de> Visitor<'de> for Field {
            type Value = ManifestValue;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a manifest object, string or version number")
            }

            fn visit_u64<E>(self, n: u64) -> Result<ManifestValue, E> {
                Ok(ManifestValue(n.into()))
            }

            fn visit_str<E>(self, s: &str) -> Result<ManifestValue, E> {
                Ok(ManifestValue(s.into()))
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut entries: A,
            ) -> Result<ManifestValue, A::Error> {
                let mut object = Map::new();
                while let Some(key) = entries.next_key::<String>()? {
                    if object.contains_key(&key) {
                        return Err(de::Error::custom(format!("duplicate manifest key {key}")));
                    }
                    object.insert(key, entries.next_value::<ManifestValue>()?.0);
                }
                Ok(ManifestValue(Value::Object(object)))
            }
        }
        deserializer.deserialize_any(Field)
    }
}

fn verify_manifest(
    bytes: &[u8],
    expected_digest: Option<&str>,
) -> Result<(Files, String), CliError> {
    let ManifestValue(mut manifest) = serde_json::from_slice(bytes).map_err(invalid)?;
    let fields = manifest
        .as_object_mut()
        .ok_or_else(|| invalid("Expected a manifest object"))?;
    for (field, version) in [
        ("formatVersion", 1),
        ("rendererVersion", RENDERER_VERSION),
        ("manifestVersion", MANIFEST_VERSION),
        ("themeApiVersion", THEME_API_VERSION),
        ("liquidContractVersion", LIQUID_CONTRACT_VERSION),
        ("contentApiVersion", CONTENT_API_VERSION),
    ] {
        if fields.get(field).and_then(Value::as_u64) != Some(version.into()) {
            return Err(invalid(format!("Unsupported conformance {field}")));
        }
    }

    let digest = fields
        .remove("digest")
        .ok_or_else(|| invalid("Missing conformance digest"))?;
    manifest.sort_all_objects();
    let mut canonical = serde_json::to_vec(&manifest).map_err(invalid)?;
    canonical.push(b'\n');
    let computed = sha256(&canonical);
    if digest != computed || expected_digest.is_some_and(|expected| computed != expected) {
        return Err(invalid("Conformance manifest digest mismatch"));
    }

    let files: Files = serde_json::from_value(manifest["files"].take()).map_err(invalid)?;
    for (path, hash) in &files {
        if path == "manifest.json" || !safe_path(path) {
            return Err(invalid(format!("Unsafe conformance path {path}")));
        }
        if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(invalid(format!("Invalid SHA-256 for {path}")));
        }
    }
    Ok((files, computed))
}

fn safe_path(path: &str) -> bool {
    path.split('/').all(|part| {
        // Windows also treats device names with extensions as devices.
        let stem = part.split_once('.').map_or(part, |(stem, _)| stem);
        let reserved = matches!(
            stem.to_ascii_uppercase().as_bytes(),
            b"CON"
                | b"PRN"
                | b"AUX"
                | b"NUL"
                | [b'C', b'O', b'M', b'1'..=b'9']
                | [b'L', b'P', b'T', b'1'..=b'9']
        );
        !reserved
            && !part.is_empty()
            && !part.ends_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    })
}

fn check_file(files: &mut Files, path: &str, data: &[u8]) -> Result<(), CliError> {
    let expected = files
        .remove(path)
        .ok_or_else(|| invalid(format!("Unlisted file {path}")))?;
    if sha256(data) != expected {
        return Err(invalid(format!("SHA-256 mismatch for {path}")));
    }
    Ok(())
}

pub(crate) fn verified_artifact() -> Result<(&'static [u8], Categories), CliError> {
    let (mut files, _) = verify_manifest(MANIFEST, Some(CONFORMANCE_DIGEST))?;
    check_file(&mut files, "renderer.js", RENDERER)?;
    check_file(&mut files, "error-categories.json", CATEGORIES.as_bytes())?;
    check_file(&mut files, "schemas/theme-manifest-v1.json", SCHEMA)?;
    check_file(
        &mut files,
        "fixtures/content-v4/pages.json",
        PAGES.as_bytes(),
    )?;
    Ok((RENDERER, serde_json::from_str(CATEGORIES).map_err(invalid)?))
}

/// Return the embedded manifest schema after checking its pinned SHA-256.
pub fn verified_schema() -> Result<&'static str, CliError> {
    verified_artifact()?;
    std::str::from_utf8(SCHEMA).map_err(invalid)
}

fn check_regular_file(path: &str, metadata: &fs::Metadata) -> Result<(), CliError> {
    if !metadata.is_file() {
        return Err(invalid(format!(
            "Link or special file in conformance export {path}"
        )));
    }
    #[cfg(unix)]
    if metadata.nlink() > 1 {
        return Err(invalid(format!("Hardlinked conformance file {path}")));
    }
    Ok(())
}

/// Verify the complete export and return its computed canonical digest.
/// Pass the trusted digest when available, or `None` to check internal consistency.
/// Only traverse actual directory entries, never paths supplied by the manifest.
pub fn verify_conformance_dir<'a>(
    dir: &Path,
    expected_digest: impl Into<Option<&'a str>>,
) -> Result<String, CliError> {
    // A trailing separator can make the OS follow a link at the root.
    let dir = dir.components().as_path();
    let manifest = dir.join("manifest.json");
    if !fs::symlink_metadata(dir).map_err(invalid)?.is_dir() {
        return Err(invalid("Expected a conformance directory"));
    }
    check_regular_file(
        "manifest.json",
        &fs::symlink_metadata(&manifest).map_err(invalid)?,
    )?;
    let (mut files, digest) = verify_manifest(
        &fs::read(manifest).map_err(invalid)?,
        expected_digest.into(),
    )?;
    check_directory(dir, "", &mut files)?;
    if let Some(path) = files.keys().next() {
        return Err(invalid(format!("Missing conformance file {path}")));
    }
    Ok(digest)
}

fn check_directory(dir: &Path, prefix: &str, files: &mut Files) -> Result<(), CliError> {
    for entry in fs::read_dir(dir).map_err(invalid)? {
        let entry = entry.map_err(invalid)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| invalid("Non-UTF-8 path"))?;
        let path = format!("{prefix}{name}");
        let metadata = entry.metadata().map_err(invalid)?;
        if metadata.is_dir() {
            let child = format!("{path}/");
            if !files.keys().any(|key| key.starts_with(&child)) {
                return Err(invalid(format!("Unexpected conformance directory {path}")));
            }
            check_directory(&entry.path(), &child, files)?;
        } else if path != "manifest.json" {
            check_regular_file(&path, &metadata)?;
            if !files.contains_key(&path) {
                return Err(invalid(format!("Unexpected conformance file {path}")));
            }
            check_file(files, &path, &fs::read(entry.path()).map_err(invalid)?)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn rejects_duplicate_keys_even_if_the_last_value_is_correct() {
        let original = std::str::from_utf8(MANIFEST).unwrap();
        for duplicate in [
            original.replacen('{', r#"{"formatVersion":2,"#, 1),
            original.replacen(r#""files":{"#, r#""files":{"rend\u0065rer.js":"bad","#, 1),
        ] {
            let error =
                verify_manifest(duplicate.as_bytes(), Some(CONFORMANCE_DIGEST)).unwrap_err();
            assert!(error.message.contains("duplicate manifest key"), "{error}");
        }
    }

    #[test]
    fn manifest_authenticates_canonical_content_and_checks_versions() {
        let original: Value = serde_json::from_slice(MANIFEST).unwrap();
        let pretty = serde_json::to_string_pretty(&original).unwrap();
        verify_manifest(pretty.as_bytes(), Some(CONFORMANCE_DIGEST)).unwrap();
        assert!(verify_manifest(MANIFEST, Some(&"0".repeat(64))).is_err());

        let mut tampered = original.clone();
        tampered["files"]["renderer.js"] = "0".repeat(64).into();
        assert!(verify_manifest(&serde_json::to_vec(&tampered).unwrap(), None).is_err());

        let mut wrong_digest = original.clone();
        wrong_digest["digest"] = "0".repeat(64).into();
        assert!(verify_manifest(&serde_json::to_vec(&wrong_digest).unwrap(), None).is_err());

        // An intentional re-pin still cannot enable an unknown contract.
        for key in original
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| k.ends_with("Version"))
        {
            let mut changed = original.clone();
            changed[key] = 99.into();
            changed.as_object_mut().unwrap().remove("digest");
            let hash = sha256(format!("{changed}\n").as_bytes());
            changed["digest"] = hash.clone().into();
            let error =
                verify_manifest(&serde_json::to_vec(&changed).unwrap(), Some(&hash)).unwrap_err();
            assert!(error.message.contains(key));
        }
    }

    #[test]
    fn only_safe_relative_file_paths_are_allowed() {
        for path in [
            "", "/", "/x", "./x", "x/.", "..", "a/../x", "a//b", "x/", "a\\b", "C:/x", "x\0y",
            "con.txt", "a/Lpt1",
        ] {
            assert!(!safe_path(path), "{path:?}");
        }
    }

    struct Export(PathBuf);

    impl Export {
        fn copy(label: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("studio-conformance-{}-{label}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let export = Self(dir);
            let (files, _) = verify_manifest(MANIFEST, Some(CONFORMANCE_DIGEST)).unwrap();
            fs::write(export.0.join("manifest.json"), MANIFEST).unwrap();
            for file in files.keys() {
                let target = export.0.join(file);
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                fs::copy(Path::new("embedded/conformance").join(file), target).unwrap();
            }
            export
        }
    }

    impl Drop for Export {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn new_export_can_be_verified_before_updating_the_pin() {
        let export = Export::copy("new-release");
        let mut manifest: Value = serde_json::from_slice(MANIFEST).unwrap();
        let new_file = b"New release notes\n";
        fs::write(export.0.join("notes.txt"), new_file).unwrap();
        manifest["files"]["notes.txt"] = sha256(new_file).into();
        manifest.as_object_mut().unwrap().remove("digest");
        let digest = sha256(format!("{manifest}\n").as_bytes());
        manifest["digest"] = digest.clone().into();
        fs::write(
            export.0.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();

        assert!(verify_conformance_dir(&export.0, CONFORMANCE_DIGEST).is_err());
        assert_eq!(verify_conformance_dir(&export.0, None).unwrap(), digest);
        assert_eq!(
            verify_conformance_dir(&export.0, digest.as_str()).unwrap(),
            digest
        );
    }

    #[test]
    fn directory_rejects_modified_missing_extra_and_linked_files() {
        let export = Export::copy("inventory");
        let verify = || verify_conformance_dir(&export.0, CONFORMANCE_DIGEST);
        assert_eq!(verify().unwrap(), CONFORMANCE_DIGEST);
        assert_eq!(
            verify_conformance_dir(&export.0, None).unwrap(),
            CONFORMANCE_DIGEST
        );

        let renderer = export.0.join("renderer.js");
        let mut modified = RENDERER.to_vec();
        modified[0] ^= 1;
        fs::write(&renderer, modified).unwrap();
        assert!(verify().unwrap_err().message.contains("SHA-256 mismatch"));
        fs::write(&renderer, RENDERER).unwrap();

        let extra = export.0.join("extra.txt");
        fs::write(&extra, "extra").unwrap();
        assert!(verify().is_err());
        fs::remove_file(extra).unwrap();

        fs::remove_file(&renderer).unwrap();
        assert!(verify().is_err());
        #[cfg(unix)]
        {
            let original = fs::canonicalize("embedded/conformance/renderer.js").unwrap();
            std::os::unix::fs::symlink(original, &renderer).unwrap();
            assert!(verify().is_err());
        }
    }

    #[cfg(unix)]
    fn reject_hardlink(file: &str) {
        let export = Export::copy(file);
        // Keep the other link outside the inventory so there are no extra files.
        let alias = export.0.with_extension("link");
        fs::hard_link(export.0.join(file), &alias).unwrap();
        let result = verify_conformance_dir(&export.0, CONFORMANCE_DIGEST);
        fs::remove_file(alias).unwrap();
        let error = result.unwrap_err();
        assert_eq!(error.message, format!("Hardlinked conformance file {file}"));
    }

    #[cfg(unix)]
    #[test]
    fn directory_rejects_hardlinked_manifest() {
        reject_hardlink("manifest.json");
    }

    #[cfg(unix)]
    #[test]
    fn directory_rejects_hardlinked_renderer() {
        reject_hardlink("renderer.js");
    }
}
