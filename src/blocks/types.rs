use crate::{CliError, diagnostics::Family};
use serde_json::Value;
use std::{fmt::Write, fs, io::Write as _, path::Path};
use tempfile::NamedTempFile;

fn properties(fields: &Value, depth: usize, resolved: bool) -> String {
    let indent = "  ".repeat(depth);
    let mut output = String::new();
    for field in fields.as_array().unwrap() {
        let name = field["name"].as_str().unwrap();
        let mut ty = match field["type"].as_str().unwrap() {
            "text" | "textarea" => "string".into(),
            "number" => "number".into(),
            "checkbox" => "boolean".into(),
            "select" => field["options"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| o["value"].to_string())
                .collect::<Vec<_>>()
                .join(" | "),
            "media" => "PublicPicture".into(),
            "link" => "PublicLink".into(),
            "array" => format!(
                "Array<{{\n{}{indent}}}>",
                properties(&field["fields"], depth + 1, resolved)
            ),
            _ => unreachable!("validated block field"),
        };
        let localized = field["localized"] == true;
        if localized && !resolved {
            ty = format!("Localized<{ty}>");
        }
        let optional = field["required"] != true;
        let marker = if optional && !resolved { "?" } else { "" };
        if optional
            || (resolved && (localized || matches!(field["type"].as_str(), Some("link" | "media"))))
        {
            ty.push_str(" | null");
        }
        writeln!(output, "{indent}{name}{marker}: {ty};").unwrap();
    }
    output
}

pub(super) fn write(path: &Path, manifest: &Value) -> Result<(), CliError> {
    if !path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".d.ts"))
        || fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_file())
    {
        return Err(CliError::new(
            Family::Cli,
            "invalid-output",
            "Choose a regular .d.ts file for --types.",
        ));
    }
    let fields = &manifest["fields"];
    let mut text = String::from(
        r#"export type Localized<T> = Partial<Record<string, T | null>>;

export interface PublicPicture {
  src: string;
  srcSet: string | null;
  width: number | null;
  height: number | null;
  alt: string | null;
}

export interface PublicLink {
  kind: "https" | "mailto" | "tel" | "anchor" | "page";
  href: string;
}
"#,
    );
    for (name, resolved) in [("BlockProps", false), ("ResolvedBlockProps", true)] {
        writeln!(
            text,
            "\nexport interface {name} {{\n{}}}",
            properties(fields, 1, resolved)
        )
        .unwrap();
    }
    let failure = |error: std::io::Error| {
        CliError::new(
            Family::Internal,
            "write-output",
            format!("Cannot write {} ({error})", path.display()),
        )
    };
    let mut temp = NamedTempFile::new_in(path.parent().unwrap()).map_err(failure)?;
    temp.write_all(text.as_bytes()).map_err(failure)?;
    temp.persist(path).map_err(|e| failure(e.error))?;
    Ok(())
}
