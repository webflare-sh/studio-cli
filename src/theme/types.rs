use std::collections::BTreeSet;
use std::fmt::Write;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

use serde::Deserialize;
use tempfile::NamedTempFile;

use super::{supplied_metadata, validate::validated_manifest};
use crate::CliError;
use crate::diagnostics::{self, Family};
use crate::renderer::{Renderer, RuntimeLimits};

// Keep in sync with the renderer's built-in font catalog.
const BUILTIN_FONTS: [&str; 5] = ["system-ui", "sans-serif", "serif", "monospace", "Inter"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsManifest {
    #[serde(default)]
    settings_schema: Vec<Field>,
    #[serde(default)]
    presets: Vec<Preset>,
    #[serde(default)]
    fonts: Vec<Font>,
}

#[derive(Deserialize)]
struct Font {
    family: String,
}

#[derive(Deserialize)]
struct Preset {
    key: String,
}

#[derive(Deserialize)]
struct Field {
    id: String,
    #[serde(flatten)]
    setting: Setting,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Setting {
    Color,
    Text,
    Range,
    Toggle,
    Image,
    Link,
    Font { options: Option<Vec<String>> },
    Select { options: Vec<Choice> },
    Group { fields: Vec<Field> },
}

#[derive(Deserialize)]
struct Choice {
    value: String,
}

fn union<'a>(values: impl Iterator<Item = &'a str>) -> String {
    // JSON string literals also quote punctuation and escapes in TS unions.
    let literals: Vec<_> = values
        .map(|s| serde_json::Value::from(s).to_string())
        .collect();
    if literals.is_empty() {
        "never".into()
    } else {
        literals.join(" | ")
    }
}

fn generate(manifest: &SettingsManifest) -> String {
    let mut output = String::from("export interface ThemeSettings {\n");
    let mut picture = false;
    let mut link = false;
    // Multiple weights and styles of the same family contribute just one choice.
    let fonts: BTreeSet<_> = BUILTIN_FONTS
        .into_iter()
        .chain(manifest.fonts.iter().map(|font| font.family.as_str()))
        .collect();
    // Groups affect the editor layout only. Resolved values use flat IDs.
    let fields = manifest
        .settings_schema
        .iter()
        .flat_map(|field| match &field.setting {
            Setting::Group { fields } => fields.as_slice(),
            _ => std::slice::from_ref(field),
        });
    for field in fields {
        let ty = match &field.setting {
            Setting::Color | Setting::Text => "string | null".into(),
            Setting::Range => "number".into(),
            Setting::Toggle => "boolean".into(),
            Setting::Image => {
                picture = true;
                "PublicPicture | null".into()
            }
            Setting::Link => {
                link = true;
                "PublicLink | null".into()
            }
            Setting::Font { options: None } => union(fonts.iter().copied()),
            Setting::Font {
                options: Some(options),
            } => union(options.iter().map(String::as_str)),
            Setting::Select { options } => union(options.iter().map(|o| o.value.as_str())),
            Setting::Group { .. } => unreachable!("validated groups cannot nest"),
        };
        writeln!(output, "  {}: {ty};", field.id).unwrap();
    }
    output.push_str("}\n\n");
    let presets = union(manifest.presets.iter().map(|p| p.key.as_str()));
    writeln!(output, "export type ThemePresetKey = {presets};").unwrap();
    if picture {
        output.push_str(
            r#"
export interface PublicPicture {
  src: string;
  srcSet: string | null;
  width: number | null;
  height: number | null;
  alt: string | null;
}
"#,
        );
    }
    if link {
        output.push_str(
            r#"
export interface PublicLink {
  kind: "https" | "mailto" | "tel" | "anchor" | "page";
  href: string;
}
"#,
        );
    }
    output
}

fn write_declarations(manifest: &Path, out: &Path, declarations: &str) -> Result<(), CliError> {
    let invalid = || {
        CliError::new(
            Family::Cli,
            "invalid-output",
            "Choose a regular file outside the theme directory for --out.",
        )
    };
    let write_error = |error: io::Error| {
        CliError::new(
            Family::Internal,
            "write-output",
            format!("Cannot write {} ({error})", out.display()),
        )
    };

    // Resolve the parent even for a new file. Never follow a final symlink or
    // replace a source file through an alias of the theme directory.
    let name = out.file_name().ok_or_else(invalid)?;
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent.canonicalize().map_err(write_error)?;
    let source = manifest.canonicalize().map_err(write_error)?;
    let target = parent.join(name);
    if parent.starts_with(source.parent().ok_or_else(invalid)?)
        || !out
            .as_os_str()
            .as_encoded_bytes()
            .ends_with(name.as_encoded_bytes())
    {
        return Err(invalid());
    }
    match fs::symlink_metadata(&target) {
        Ok(metadata) if !metadata.is_file() => return Err(invalid()),
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(write_error(error)),
        _ => {}
    }

    // persist renames within the same directory and cleans up on failure.
    let mut temp = NamedTempFile::new_in(parent).map_err(write_error)?;
    temp.write_all(declarations.as_bytes())
        .map_err(write_error)?;
    temp.as_file().sync_all().map_err(write_error)?;
    temp.persist(target)
        .map_err(|error| write_error(error.error))?;
    Ok(())
}

pub(crate) fn run(path: &Path, out: Option<&Path>, json: bool) -> Result<(), CliError> {
    let renderer = Renderer::new(RuntimeLimits::default())?;
    let manifest = if supplied_metadata(path)?.is_dir() {
        path.join("theme.json")
    } else {
        path.to_owned()
    };
    let raw = validated_manifest(&renderer, &manifest, &renderer.bundle_limits()?)?;
    let settings = serde_json::from_str(&raw)
        .map_err(|error| CliError::new(Family::Internal, "renderer-json", error.to_string()))?;
    let declarations = generate(&settings);
    if let Some(file) = out {
        write_declarations(&manifest, file, &declarations)?;
        if !json {
            return diagnostics::write_stdout(format!("Wrote {}", file.display()));
        }
    }
    if json {
        diagnostics::success("data", declarations, true)
    } else {
        diagnostics::write_stdout(declarations.trim_end())
    }
}
