mod common;

use std::fs;

use common::{Theme, cli, run, sources};
use serde_json::{Value, json};

const GOLDEN: &str = r#"export interface ThemeSettings {
  ink: string | null;
  gap: number;
  showName: boolean;
  caption: string | null;
  note: string | null;
  more: PublicLink | null;
  logo: PublicPicture | null;
  layout: "plain" | "a \"quote\" and \\slash";
  bodyFont: "Garden Sans" | "Garden Serif" | "Inter" | "monospace" | "sans-serif" | "serif" | "system-ui";
  headingFont: "Inter" | "Garden Serif";
}

export type ThemePresetKey = "wide" | "small-gap";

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
"#;

fn settings_theme() -> Theme {
    let theme = Theme::fixture("fallback");
    let mut manifest = theme.manifest();
    manifest["fonts"] = json!([
        {"family":"Garden Serif", "path":"serif.woff2"},
        {"family":"Garden Sans", "path":"sans.woff2"},
        {"family":"Garden Serif", "path":"italic.woff2", "style":"italic"}
    ]);
    manifest["settingsSchema"].as_array_mut().unwrap().extend([
        json!({
            "type":"select", "id":"layout", "label":{"en":"Layout"}, "default":"plain",
            "options":[
                {"label":{"en":"Plain"}, "value":"plain"},
                {"label":{"en":"Escaped"}, "value":r#"a "quote" and \slash"#}
            ]
        }),
        json!({
            "type":"font", "id":"bodyFont", "label":{"en":"Body"}, "default":"system-ui"
        }),
        json!({
            "type":"font", "id":"headingFont", "label":{"en":"Headings"},
            "options":["Inter","Garden Serif"], "default":"Garden Serif"
        }),
    ]);
    manifest["presets"] = json!([
        {"key":"wide", "label":{"en":"Wide"}, "values":{"gap":4}},
        {"key":"small-gap", "label":{"en":"Small gap"}, "values":{"gap":0.5}}
    ]);
    theme.write("theme.json", manifest.to_string());
    theme
}

#[test]
fn declarations_match_the_golden_for_directory_file_and_json() {
    let theme = settings_theme();
    let before = sources(&theme);
    let mut command = cli("types");
    command
        .current_dir(&theme.0)
        .env("WEBFLARE_CONFIG", "missing.json");
    for _ in 0..2 {
        assert_eq!(run(&mut command, 0), GOLDEN);
    }
    assert_eq!(run(cli("types").arg(theme.0.join("theme.json")), 0), GOLDEN);
    let output = run(command.arg("--json"), 0);
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap(),
        json!({"schemaVersion":1, "ok":true, "data":GOLDEN})
    );
    assert_eq!(sources(&theme), before);
}

#[test]
fn no_presets_or_references_and_only_builtin_fonts() {
    let theme = Theme::fixture("fallback");
    let mut manifest = theme.manifest();
    manifest["settingsSchema"] = json!([
        {"type":"font", "id":"body", "label":{"en":"Body"}, "default":"Inter"}
    ]);
    theme.write("theme.json", manifest.to_string());
    assert_eq!(
        run(cli("types").arg(&theme.0), 0),
        r#"export interface ThemeSettings {
  body: "Inter" | "monospace" | "sans-serif" | "serif" | "system-ui";
}

export type ThemePresetKey = never;
"#
    );
}

#[test]
fn out_creates_and_atomically_replaces_a_file_without_modifying_sources() {
    let theme = settings_theme();
    let before = sources(&theme);
    let dir = Theme::empty();
    let out = dir.0.join("types.d.ts");
    let mut command = cli("types");
    command
        .current_dir(&dir.0)
        .arg(&theme.0)
        .args(["--out", "types.d.ts"]);
    assert_eq!(run(&mut command, 0), "Wrote types.d.ts\n");
    assert_eq!(fs::read_to_string(&out).unwrap(), GOLDEN);

    // In-place truncation would change the old file through both names.
    fs::write(&out, "old declarations").unwrap();
    let old = dir.0.join("old.d.ts");
    fs::hard_link(&out, &old).unwrap();
    let output = run(command.arg("--json"), 0);
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap(),
        json!({"schemaVersion":1, "ok":true, "data":GOLDEN})
    );
    assert_eq!(fs::read_to_string(old).unwrap(), "old declarations");
    assert_eq!(fs::read_to_string(out).unwrap(), GOLDEN);
    assert_eq!(sources(&dir).len(), 2);
    assert_eq!(sources(&theme), before);
}

#[test]
fn out_rejects_the_manifest_and_other_paths_in_the_theme() {
    let theme = Theme::fixture("fallback");
    let before = sources(&theme);
    for (input, out) in [
        (".", "theme.json"),
        ("theme.json", "./theme.json"),
        ("theme.json", "shell.liquid"),
        (".", "new.d.ts"),
    ] {
        let output = run(
            cli("types")
                .current_dir(&theme.0)
                .args([input, "--out", out, "--json"]),
            2,
        );
        let error = &serde_json::from_str::<Value>(&output).unwrap()["error"];
        assert_eq!(error["family"], "cli");
        assert_eq!(error["code"], "invalid-output");
    }
    assert_eq!(sources(&theme), before);
    fs::create_dir(theme.0.join("nested")).unwrap();
    for out in ["nested/../theme.json", "nested/new.d.ts"] {
        run(cli("types").current_dir(&theme.0).args(["--out", out]), 2);
    }
    assert_eq!(fs::read_dir(theme.0.join("nested")).unwrap().count(), 0);
    run(&mut theme.validate(), 0);
}

#[cfg(unix)]
#[test]
fn out_rejects_symlink_aliases_of_the_manifest_and_its_directory() {
    use std::os::unix::fs::symlink;

    let theme = Theme::fixture("fallback");
    let before = sources(&theme);
    let dir = Theme::empty();
    symlink(theme.0.join("theme.json"), dir.0.join("alias")).unwrap();
    symlink(&theme.0, dir.0.join("bundle")).unwrap();
    for out in ["alias", "bundle/theme.json", "bundle/new.d.ts"] {
        run(
            cli("types").arg(&theme.0).arg("--out").arg(dir.0.join(out)),
            2,
        );
    }
    assert!(dir.0.join("alias").is_symlink());
    assert_eq!(sources(&theme), before);
}

#[test]
fn a_manifest_error_leaves_existing_output_intact() {
    let theme = Theme::fixture("fallback");
    let dir = Theme::empty();
    theme.write("theme.json", "{");
    dir.write("types.d.ts", "previous");
    let before = sources(&dir);
    run(
        cli("types")
            .arg(&theme.0)
            .arg("--out")
            .arg(dir.0.join("types.d.ts")),
        3,
    );
    assert_eq!(sources(&dir), before);
}
