//! The pinned, offline Starter distribution. Only the compiled-in paths are written.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::snapshot::Manifest;
use crate::{CliError, diagnostics::Family};

pub(crate) const STARTER_DIGEST: &str =
    "e89313b1d6d29177e28359985d918dc33ed3d5084494daca513fca3622b0f239";
const MANIFEST: &[u8] = include_bytes!("../../embedded/starter/manifest.json");

macro_rules! starter_files {
    ($($path:literal),+ $(,)?) => {
        &[$(($path, include_str!(concat!("../../embedded/starter/", $path)))),+]
    };
}

const FILES: &[(&str, &str)] = starter_files![
    "CHANGELOG.md",
    "COMPATIBILITY.md",
    "LICENSE",
    "README.md",
    "blocks/columns.liquid",
    "blocks/cta.liquid",
    "blocks/faq.liquid",
    "blocks/features.liquid",
    "blocks/form.liquid",
    "blocks/hero.liquid",
    "blocks/image.liquid",
    "blocks/logo-cloud.liquid",
    "blocks/page-cards.liquid",
    "blocks/rich-text.liquid",
    "blocks/stats.liquid",
    "blocks/steps.liquid",
    "blocks/testimonials.liquid",
    "footer.liquid",
    "header.liquid",
    "partials/heading.liquid",
    "partials/language-switcher.liquid",
    "shell.liquid",
    "theme.css",
    "theme.json",
];

fn invalid(reason: impl fmt::Display) -> CliError {
    CliError::new(Family::Internal, "invalid-starter", reason.to_string())
}

fn verify(bytes: &[u8], files: &[(&str, &str)]) -> Result<(), CliError> {
    let mut manifest = Manifest::verify(bytes, Some(STARTER_DIGEST), "Starter").map_err(invalid)?;
    if manifest.fields.get("template").and_then(Value::as_str) != Some("starter") {
        return Err(invalid("Expected the Starter template"));
    }
    for &(path, data) in files {
        manifest
            .check_file(path, data.as_bytes())
            .map_err(invalid)?;
    }
    if let Some(path) = manifest.files.keys().next() {
        return Err(invalid(format!("Missing Starter file {path}")));
    }
    Ok(())
}

pub(crate) struct Starter {
    pub files: BTreeMap<&'static str, String>,
    pub version: String,
}

pub(crate) fn starter(key: &str, name: &str) -> Result<Starter, CliError> {
    verify(MANIFEST, FILES)?;
    let mut files: BTreeMap<_, _> = FILES
        .iter()
        .map(|&(path, data)| (path, data.to_owned()))
        .collect();

    // Keep the Starter's formatting and field order. Encode the user-supplied
    // name as a JSON string and check the resulting top-level fields.
    let theme = files["theme.json"]
        .replacen(r#""key": "starter""#, &format!(r#""key": "{key}""#), 1)
        .replacen(
            r#""name": "Starter""#,
            &format!(r#""name": {}"#, json!(name)),
            1,
        );
    #[derive(Deserialize)]
    struct Identity {
        key: String,
        name: String,
        version: String,
    }
    let identity: Identity = serde_json::from_str(&theme).map_err(invalid)?;
    if identity.key != key || identity.name != name {
        return Err(invalid("Cannot set the Starter theme key and name"));
    }
    files.insert("theme.json", theme);
    let scope = r#"[data-theme="starter"]"#;
    let css = &files["theme.css"];
    if !css.contains(scope) {
        return Err(invalid("Missing Starter CSS scope"));
    }
    files.insert(
        "theme.css",
        css.replace(scope, &format!(r#"[data-theme="{key}"]"#)),
    );
    // Substitute the key first so a name containing `starter` stays literal.
    let readme = files["README.md"]
        .replace("`starter`", &format!("`{key}`"))
        .replace("Starter", &markdown_name(name));
    files.insert("README.md", readme);
    Ok(Starter {
        files,
        version: identity.version,
    })
}

fn markdown_name(name: &str) -> String {
    let mut text = String::new();
    for ch in name.chars() {
        if r"\`*_[]<>&#".contains(ch) {
            text.push('\\');
        }
        text.push(ch);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::sha256;

    #[test]
    fn starter_rejects_modified_missing_or_unlisted_files() {
        verify(MANIFEST, FILES).unwrap();
        let mut files = FILES.to_vec();
        files.last_mut().unwrap().1 = "tampered";
        assert!(
            verify(MANIFEST, &files)
                .unwrap_err()
                .message
                .contains("SHA-256 mismatch")
        );
        files.pop();
        assert!(
            verify(MANIFEST, &files)
                .unwrap_err()
                .message
                .contains("Missing Starter file")
        );
        files.push(("extra", "text"));
        assert!(
            verify(MANIFEST, &files)
                .unwrap_err()
                .message
                .contains("Unlisted file")
        );
    }

    #[test]
    fn starter_rejects_manifest_tampering_even_with_a_recomputed_digest() {
        let mut manifest: Value = serde_json::from_slice(MANIFEST).unwrap();
        manifest["sourceCommit"] = "changed".into();
        assert!(verify(&serde_json::to_vec(&manifest).unwrap(), FILES).is_err());
        manifest.as_object_mut().unwrap().remove("digest");
        manifest["digest"] = sha256(format!("{manifest}\n").as_bytes()).into();
        assert!(verify(&serde_json::to_vec(&manifest).unwrap(), FILES).is_err());
    }
}
