//! Verification shared by the embedded Starter and conformance snapshots.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

#[derive(Debug)]
pub(crate) struct Manifest {
    pub fields: Map<String, Value>,
    pub files: BTreeMap<String, String>,
    pub digest: String,
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// The manifests contain only objects, strings and unsigned integers. Check decoded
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

impl Manifest {
    pub(crate) fn verify(
        bytes: &[u8],
        expected_digest: Option<&str>,
        label: &str,
    ) -> Result<Self, String> {
        let ManifestValue(mut manifest) =
            serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let digest = manifest
            .as_object_mut()
            .and_then(|fields| fields.remove("digest"));
        manifest.sort_all_objects();
        let Value::Object(mut fields) = manifest else {
            return Err("Expected a manifest object".into());
        };
        let digest = digest.ok_or_else(|| format!("Missing {label} digest"))?;
        let mut canonical = serde_json::to_vec(&fields).map_err(|e| e.to_string())?;
        canonical.push(b'\n');
        let computed = sha256(&canonical);
        if digest != computed || expected_digest.is_some_and(|expected| computed != expected) {
            return Err(format!("{label} manifest digest mismatch"));
        }

        let files = fields
            .remove("files")
            .ok_or_else(|| format!("Missing {label} files"))?;
        let files: BTreeMap<String, String> =
            serde_json::from_value(files).map_err(|e| e.to_string())?;
        for (path, hash) in &files {
            if path == "manifest.json" || !safe_path(path) {
                return Err(format!("Unsafe {label} path {path}"));
            }
            if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Err(format!("Invalid SHA-256 for {path}"));
            }
        }
        Ok(Self {
            fields,
            files,
            digest: computed,
        })
    }

    pub(crate) fn check_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        let expected = self
            .files
            .remove(path)
            .ok_or_else(|| format!("Unlisted file {path}"))?;
        if sha256(data) != expected {
            return Err(format!("SHA-256 mismatch for {path}"));
        }
        Ok(())
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_relative_file_paths_are_allowed() {
        for path in [
            "", "/", "/x", "./x", "x/.", "..", "a/../x", "a//b", "x/", "a\\b", "C:/x", "x\0y",
            "con.txt", "a/Lpt1",
        ] {
            assert!(!safe_path(path), "{path:?}");
        }
    }
}
