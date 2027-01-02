mod types;

use crate::{
    CliError,
    cli::BlockFiles,
    diagnostics::{self, Family},
    renderer::{BundleData, BundleEntry, Renderer, RuntimeLimits},
    theme,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

pub(crate) fn parse_key(key: &str) -> Result<String, &'static str> {
    if !key.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        || key.len() > 64
        || key.split('-').any(|part| {
            part.is_empty()
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return Err("expected a lowercase block key of up to 64 characters starting with a letter");
    }
    let schema: Value = serde_json::from_str(crate::renderer::artifact::BLOCK_SCHEMA)
        .map_err(|_| "invalid bundled block schema")?;
    if schema["properties"]["key"]["not"]["enum"]
        .as_array()
        .ok_or("invalid bundled block schema")?
        .iter()
        .any(|k| k == key)
    {
        return Err("reserved block key");
    }
    Ok(key.into())
}

pub(crate) fn init(
    key: Option<String>,
    name: Option<String>,
    dir: Option<PathBuf>,
    no_input: bool,
    json: bool,
) -> Result<(), CliError> {
    let key = if let Some(key) = key {
        key
    } else if !no_input
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal()
    {
        let mut line = String::new();
        let mut prompt = io::stderr().lock();
        write!(prompt, "Block key [my-block]: ")
            .and_then(|_| prompt.flush())
            .and_then(|_| io::stdin().read_line(&mut line))
            .map_err(|e| CliError::new(Family::Cli, "read-key", e.to_string()))?;
        if line.trim().is_empty() {
            "my-block".into()
        } else {
            line.trim().into()
        }
    } else {
        "my-block".into()
    };
    let key = parse_key(&key).map_err(|msg| CliError::new(Family::Cli, "invalid-key", msg))?;
    let name = name.as_deref().unwrap_or(&key).trim();
    if name.is_empty()
        || name.chars().count() > 80
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(CliError::new(
            Family::Cli,
            "invalid-name",
            "Use a single line of 1 to 80 characters for the block name.",
        ));
    }
    let dir = dir.unwrap_or_else(|| Path::new(".").join(&key));
    let manifest = json!({
        "manifestVersion":1,"themeApiVersion":1,"liquidContractVersion":1,"contentApiVersion":4,
        "runtime":"liquid","schemaVersion":1,"releaseVersion":"1.0.0","key":key,
        "labels":{"en":name,"de":name},"template":"block.liquid","styles":"styles.css",
        "slots":["section","columns"],
        "fields":[{"name":"title","type":"text","localized":true,"required":true,"label":{"en":"Title","de":"Titel"}}]
    });
    let props = json!({"title":{"en":name,"de":name}});
    let files = BTreeMap::from([
        ("block.json", format!("{manifest:#}\n")),
        (
            "block.liquid",
            "<article class=\"card\">\n  <h2>{{ props.title }}</h2>\n</article>\n".into(),
        ),
        (
            "styles.css",
            format!(
                r#"[data-wf-block="1-{key}"] .card {{
  padding: var(--wf-space-lg);
  border-radius: var(--wf-radius-md);
  background-color: var(--wf-panel);
  color: var(--wf-text);
}}
"#
            ),
        ),
        ("preview.json", format!("{props:#}\n")),
    ]);
    theme::write_project(&dir, &files, false).map_err(|mut error| {
        if error.code == "destination-not-empty" {
            error.hint = Some("Choose an empty directory with --dir.".into());
        }
        error
    })?;
    let eligibility = "Deploying custom blocks requires a Growth or Enterprise plan.";
    if json {
        diagnostics::write_stdout(diagnostics::success_json(
            "init",
            json!({"key":key,"name":name,"dir":dir,"version":"1.0.0","filesCount":files.len(),"eligibility":eligibility}),
        ))
    } else {
        diagnostics::write_stdout(format!(
            "Initialized {name} ({key}) 1.0.0 in {} (4 files)\n{eligibility}",
            dir.display()
        ))
    }
}

pub(crate) struct Package {
    pub report: Value,
    pub entries: Vec<BundleEntry>,
}

impl Package {
    pub fn build(files: BlockFiles, tenant: Option<u32>) -> Result<Self, CliError> {
        let renderer = Renderer::new(RuntimeLimits::default())?;
        let mut entries = theme::read_block(&files.dir, &renderer.bundle_limits()?, false)?;
        // Bind the scaffold scope in memory, then validate the exact upload
        // bytes against the target tenant and bundle limits before hashing.
        if let Some(id) = tenant {
            if let Some((path, css)) = renderer.bind_block_styles(&entries, id)? {
                let sheet = entries.iter_mut().find(|e| e.path == path).unwrap();
                sheet.data = BundleData::Text(css);
            }
        }
        let mut report = renderer.validate_block(&entries, tenant)?;
        report["files"] = json!({"count":entries.len(),"totalBytes":report["bytes"]});
        if let Some(path) = files.types {
            types::write(&path, &report["manifest"])?;
        }
        Ok(Self { report, entries })
    }

    pub fn show(&self, json: bool) -> Result<(), CliError> {
        let report = &self.report;
        let manifest = &report["manifest"];
        if json {
            diagnostics::write_stdout(diagnostics::success_json("validation", report))
        } else {
            diagnostics::write_stdout(format!(
                "Validated {} ({}) {}\n{} files ({} bytes), {} bytes of compiled CSS",
                manifest["labels"]["en"].as_str().unwrap(),
                manifest["key"].as_str().unwrap(),
                manifest["releaseVersion"].as_str().unwrap(),
                self.entries.len(),
                report["bytes"],
                report["stylesheetBytes"]
            ))
        }
    }
}
