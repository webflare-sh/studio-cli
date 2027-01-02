use std::fmt;
use std::io::{self, Write};

use serde::{Deserialize, Serialize};
use serde_json::json;

const SCHEMA_VERSION: u8 = 1;
const NOT_IMPLEMENTED: &str = "not-implemented";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ExitCode {
    Success = 0,
    Internal = 1,
    Usage = 2,
    Validation = 3,
    Configuration = 4,
    Remote = 5,
    NotImplemented = 6,
}

impl From<ExitCode> for std::process::ExitCode {
    fn from(code: ExitCode) -> Self {
        Self::from(code as u8)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Cli,
    Config,
    Auth,
    Manifest,
    Bundle,
    Liquid,
    Render,
    Css,
    Settings,
    Network,
    Internal,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Diagnostic {
    pub family: Family,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
}

impl Diagnostic {
    pub fn new(family: Family, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            family,
            code: code.into(),
            message: message.into(),
            hint: None,
            file: None,
            line: None,
            column: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<Box<str>>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn exit_code(&self) -> ExitCode {
        match self.family {
            Family::Cli if self.code == NOT_IMPLEMENTED => ExitCode::NotImplemented,
            Family::Cli => ExitCode::Usage,
            Family::Config | Family::Auth => ExitCode::Configuration,
            Family::Manifest
            | Family::Bundle
            | Family::Liquid
            | Family::Render
            | Family::Css
            | Family::Settings => ExitCode::Validation,
            Family::Network => ExitCode::Remote,
            Family::Internal => ExitCode::Internal,
        }
    }

    pub(crate) fn report(&self, json: bool) -> ExitCode {
        let mut stderr = io::stderr().lock();
        if json {
            let response = json!({"schemaVersion": SCHEMA_VERSION, "ok": false, "error": self});
            let _ = writeln!(stderr, "{response}");
        } else {
            let _ = writeln!(stderr, "{self}");
        }
        self.exit_code()
    }
}

// Escape only controls and line separators, leaving printable Unicode intact.
fn terminal_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
            output.extend(ch.escape_debug());
        } else {
            output.push(ch);
        }
    }
    output
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut message = self.message.as_str();
        if let Some(file) = &self.file {
            let location = match (self.line, self.column) {
                (Some(line), Some(column)) => format!("{file}:{line}:{column}"),
                (Some(line), None) => format!("{file}:{line}"),
                (None, _) => file.to_string(),
            };
            write!(f, "{}: ", terminal_text(&location))?;
            if let Some(rest) = message.strip_prefix(&location) {
                if let Some(detail) = rest.strip_prefix(':') {
                    message = detail.trim_start();
                } else if let Some(detail) = rest.strip_prefix(" — ") {
                    message = detail;
                } else if rest.starts_with(char::is_whitespace) {
                    message = rest.trim_start();
                }
            }
        }
        // Clap supplies its own multiline usage text for CLI errors.
        if self.family == Family::Cli {
            write!(f, "error: {message}")?;
        } else {
            write!(f, "error: {}", terminal_text(message))?;
        }
        if self.exit_code() == ExitCode::Validation {
            let family = format!("{:?}", self.family).to_ascii_lowercase();
            write!(f, " [{family}/{}]", terminal_text(&self.code))?;
        }
        if let Some(hint) = &self.hint {
            write!(f, "\nhint: {hint}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Diagnostic {}

pub(crate) fn success(
    field: &str,
    data: impl Serialize + fmt::Display,
    json: bool,
) -> Result<(), Diagnostic> {
    if json {
        write_stdout(success_json(field, data))
    } else {
        write_stdout(data)
    }
}

pub(crate) fn success_json(field: &str, data: impl Serialize) -> serde_json::Value {
    json!({"schemaVersion": SCHEMA_VERSION, "ok": true, (field): data})
}

pub(crate) fn write_stdout(data: impl fmt::Display) -> Result<(), Diagnostic> {
    writeln!(io::stdout().lock(), "{data}")
        .map_err(|error| Diagnostic::new(Family::Internal, "write-output", error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_match_the_cli_contract() {
        assert_eq!(ExitCode::Success as u8, 0);
        for (family, expected) in [
            (Family::Internal, 1),
            (Family::Cli, 2),
            (Family::Manifest, 3),
            (Family::Bundle, 3),
            (Family::Liquid, 3),
            (Family::Render, 3),
            (Family::Css, 3),
            (Family::Settings, 3),
            (Family::Config, 4),
            (Family::Auth, 4),
            (Family::Network, 5),
        ] {
            let diagnostic = Diagnostic::new(family, "test", "test");
            assert_eq!(diagnostic.exit_code() as u8, expected, "{family:?}");
        }
        assert_eq!(
            Diagnostic::new(Family::Cli, NOT_IMPLEMENTED, "test").exit_code() as u8,
            6
        );
    }

    #[test]
    fn display_removes_only_an_exact_location_prefix_and_preserves_json() {
        for (message, detail) in [
            ("header.liquid:1:17 Unknown filter", "Unknown filter"),
            ("header.liquid:1:17: Unknown filter", "Unknown filter"),
            ("header.liquid:1:17\tUnknown filter", "Unknown filter"),
            (
                "header.liquid:1:170 Unknown filter",
                "header.liquid:1:170 Unknown filter",
            ),
        ] {
            let mut diagnostic = Diagnostic::new(Family::Liquid, "unknown-filter", message);
            diagnostic.file = Some("header.liquid".into());
            diagnostic.line = Some(1);
            diagnostic.column = Some(17);
            assert_eq!(
                diagnostic.to_string(),
                format!("header.liquid:1:17: error: {detail} [liquid/unknown-filter]")
            );
            assert_eq!(json!(diagnostic)["message"], message);
        }
    }

    #[test]
    fn locations_are_optional() {
        let mut diagnostic = Diagnostic::new(Family::Liquid, "syntax", "Unexpected tag");
        assert_eq!(
            json!(diagnostic),
            json!({
                "family": "liquid", "code": "syntax", "message": "Unexpected tag"
            })
        );
        diagnostic.file = Some("theme.liquid".into());
        diagnostic.line = Some(2);
        diagnostic.column = Some(5);
        assert_eq!(
            json!(diagnostic),
            json!({
                "family": "liquid", "code": "syntax", "message": "Unexpected tag",
                "file": "theme.liquid", "line": 2, "column": 5
            })
        );
    }
}
