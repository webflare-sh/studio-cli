use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use webflare_studio::diagnostics::Family;
use webflare_studio::renderer::artifact::{CONFORMANCE_DIGEST, verify_conformance_dir};
use webflare_studio::renderer::{
    BundleData, BundleEntry, CONFORMANCE_INPUTS, Renderer, RuntimeLimits,
};

const ROOT: &str = "embedded/conformance";
const GOLDEN: &str = "fixtures/content-v4/golden/";

#[cfg(unix)]
#[test]
fn sync_verifies_before_replacing_the_export() {
    let result = std::process::Command::new("sh")
        .args(["tests/sync-conformance.sh", CONFORMANCE_DIGEST])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

#[derive(Deserialize)]
struct Case {
    family: Family,
    code: String,
    files: Vec<BundleEntry>,
    previous: Option<Value>,
}

#[derive(Deserialize)]
struct SettingsCase {
    diagnostics: Vec<SettingsDiagnostic>,
}

#[derive(Deserialize)]
struct SettingsDiagnostic {
    code: String,
}

fn cases() -> Vec<Case> {
    serde_json::from_str(include_str!(
        "../embedded/conformance/fixtures/content-v4/errors.json"
    ))
    .unwrap()
}

#[test]
fn studio_c5_matches_every_golden_and_diagnostic() {
    let dir = Path::new(ROOT);
    verify_conformance_dir(dir, CONFORMANCE_DIGEST).unwrap();
    let inputs = CONFORMANCE_INPUTS
        .into_iter()
        .map(|path| (path.to_owned(), fs::read_to_string(dir.join(path)).unwrap()))
        .collect();
    // A single call runs the whole corpus, including the expanded budget probes.
    let renderer = Renderer::new(RuntimeLimits {
        timeout: Duration::from_secs(60),
        ..RuntimeLimits::default()
    })
    .unwrap();
    let result = renderer.run_conformance(&inputs).unwrap();
    let golden = fs::read_dir(dir.join(GOLDEN)).unwrap();
    assert_eq!(result.output.len(), 13);
    for entry in golden {
        let path = entry.unwrap().path();
        let key = format!("{GOLDEN}{}", path.file_name().unwrap().to_str().unwrap());
        assert!(
            result.output[&key].as_bytes() == fs::read(&path).unwrap(),
            "Byte mismatch in {key}"
        );
    }

    let bundles: BTreeMap<String, BTreeMap<String, BundleData>> =
        serde_json::from_str(&inputs["fixtures/content-v4/bundles.json"]).unwrap();
    assert_eq!(result.reports.len(), bundles.len());
    for (name, files) in bundles {
        let entries: Vec<_> = files
            .into_iter()
            .map(|(path, data)| BundleEntry { path, data })
            .collect();
        let report = renderer.validate_theme_bundle(&entries, None).unwrap();
        assert_eq!(report, result.reports[&name]);
    }

    let catalog: HashMap<Family, Vec<String>> = serde_json::from_str(include_str!(
        "../embedded/conformance/error-categories.json"
    ))
    .unwrap();
    let check =
        |family, code: &String| assert!(catalog[&family].contains(code), "{family:?} {code}");
    let cases = cases();
    assert_eq!(result.errors.len(), cases.len());
    for (case, actual) in cases.iter().zip(&result.errors) {
        assert_eq!(&case.code, actual);
        check(case.family, actual);
    }

    let settings: BTreeMap<String, SettingsCase> =
        serde_json::from_str(&result.output[&format!("{GOLDEN}settings.json")]).unwrap();
    for case in settings.values() {
        for diagnostic in &case.diagnostics {
            check(Family::Settings, &diagnostic.code);
        }
    }

    let security: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(&result.output[&format!("{GOLDEN}security.json")]).unwrap();
    for (section, probes) in security {
        for (name, code) in probes {
            let family = match (section.as_str(), name.as_str()) {
                ("checks", "page") | ("svg", _) => Family::Render,
                ("checks", "settings") => Family::Manifest,
                ("checks", "liquid" | "insertion") => Family::Liquid,
                ("css", _) => Family::Css,
                _ => panic!("Unknown security probe {section}/{name}"),
            };
            check(family, &code);
        }
    }
}

#[test]
fn validation_maps_studio_exceptions() {
    let mut limits = RuntimeLimits::default();
    // On macOS CI, expanded Render budget probes can exceed the default timeout
    // when the full corpus runs alongside this test in debug builds.
    if cfg!(debug_assertions) {
        limits.timeout = Duration::from_secs(60);
    }
    let renderer = Renderer::new(limits).unwrap();
    for case in cases() {
        let error = renderer
            .validate_theme_bundle(&case.files, case.previous.as_ref())
            .unwrap_err();
        assert_eq!(error.family, case.family, "{error:?}");
        assert_eq!(error.code, case.code, "{error:?}");
        assert!(!error.message.is_empty());
        assert!(error.file.is_some(), "{error:?}");
        let expected = match (case.family, error.code.as_str()) {
            (Family::Manifest, "invalid-json") => ("theme.json", Some(1), Some(2)),
            (Family::Manifest, "duplicate-key") => ("theme.json", Some(1), Some(12)),
            (Family::Manifest, _) => ("theme.json", None, None),
            (Family::Bundle, "duplicate-path") => ("header.liquid", None, None),
            (Family::Css, "unsafe-declaration") => ("demo.css", Some(1), Some(25)),
            (Family::Render, "invalid-structure") => ("shell.liquid", Some(1), Some(16)),
            (Family::Liquid, "unknown-filter") => {
                assert_eq!(
                    error.message,
                    r#"header.liquid:1:17 Filter "raw" is not allowed"#
                );
                ("header.liquid", Some(1), Some(17))
            }
            _ => continue,
        };
        assert_eq!(
            (error.file.as_deref().unwrap(), error.line, error.column),
            expected,
            "{error:?}"
        );
    }
}
