use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, fs};

use serde::Deserialize;
use serde_json::{Value, json};
use webflare_studio::renderer::{BundleData, BundleEntry, Renderer, RuntimeLimits, artifact};

struct Theme(PathBuf);

impl Theme {
    fn empty() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = env::temp_dir();
        // The system temp directory itself can have a symlinked ancestor (e.g. /var).
        #[cfg(unix)]
        let temp = temp.canonicalize().unwrap();
        let path = temp.join(format!(
            "studio-validate-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn fixture(name: &str) -> Self {
        let themes: BTreeMap<String, BTreeMap<String, String>> = serde_json::from_str(
            include_str!("../embedded/conformance/fixtures/content-v4/bundles.json"),
        )
        .unwrap();
        let theme = Self::empty();
        for (path, text) in &themes[name] {
            theme.write(path, text);
        }
        theme
    }

    fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }

    fn sized_file(&self, path: &str, bytes: u64) {
        fs::File::create(self.0.join(path))
            .unwrap()
            .set_len(bytes)
            .unwrap();
    }

    fn manifest(&self) -> Value {
        serde_json::from_slice(&fs::read(self.0.join("theme.json")).unwrap()).unwrap()
    }

    fn validate(&self) -> Command {
        let mut command = cli("validate");
        command.arg(&self.0);
        command
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn cli(subcommand: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_webflare-studio"));
    command.env_clear().args(["theme", subcommand]);
    command
}

#[track_caller]
fn run(command: &mut Command, status: i32) -> String {
    let output = command.output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        output.status.code(),
        Some(status),
        "{command:?} {stdout}{stderr}"
    );
    if status == 0 {
        assert!(stderr.is_empty(), "{stderr}");
        stdout
    } else {
        assert!(stdout.is_empty(), "{stdout}");
        stderr
    }
}

#[track_caller]
fn response(command: &mut Command, status: i32) -> Value {
    let output = run(command.arg("--json"), status);
    let mut value: Value = serde_json::from_str(&output).unwrap();
    let field = if status == 0 { "validation" } else { "error" };
    assert_eq!(
        value,
        json!({"schemaVersion": 1, "ok": status == 0, (field): value[field]})
    );
    value[field].take()
}

#[test]
fn fallback_and_custom_templates_report_sorted_blocks_and_fixture_peaks_offline() {
    // The mixed fixture supplies four custom templates and uses nine platform fallbacks.
    for (name, version, files, bytes, templates, fallbacks, output, nodes) in [
        (
            "fallback",
            "1.0.0",
            5,
            1636,
            vec![],
            vec![
                "columns",
                "cta",
                "faq",
                "features",
                "form",
                "hero",
                "image",
                "logoCloud",
                "pageCards",
                "richText",
                "stats",
                "steps",
                "testimonials",
            ],
            9222,
            198,
        ),
        (
            "mixed",
            "1.1.0",
            9,
            1979,
            vec!["columns", "form", "hero", "richText"],
            vec![
                "cta",
                "faq",
                "features",
                "image",
                "logoCloud",
                "pageCards",
                "stats",
                "steps",
                "testimonials",
            ],
            8726,
            195,
        ),
    ] {
        let theme = Theme::fixture(name);
        let contents = || {
            fs::read_dir(&theme.0)
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    (entry.file_name(), fs::read(entry.path()).unwrap())
                })
                .collect::<BTreeMap<_, _>>()
        };
        let before = contents();
        let report = response(cli("validate").current_dir(&theme.0), 0);
        assert_eq!(
            report,
            json!({
                "manifest": {
                    "key": "garden", "name": "Garden", "version": version, "schemaVersion": 2,
                    "manifestVersion": 1, "themeApiVersion": 1, "liquidContractVersion": 1,
                    "contentApiVersion": 4
                },
                "files": {"count": files, "totalBytes": bytes},
                "stylesheetBytes": 451,
                "templateBlocks": templates,
                "fallbackBlocks": fallbacks,
                "fixtures": {
                    "count": 4, "maxCssBytes": 3962, "maxOutputBytes": output, "maxNodes": nodes,
                    "maxSvg": 1, "maxIterations": 4
                }
            })
        );
        let provided = if templates.is_empty() {
            "none".into()
        } else {
            templates.join(", ")
        };
        let human = run(&mut theme.validate(), 0);
        for expected in [
            format!("Validated Garden (garden) {version}"),
            "Schema v2, Manifest v1, Theme API v1, Liquid contract v1, Content API v4".into(),
            format!("{files} files ({bytes} bytes), 451 bytes of compiled CSS"),
            format!("Provided block templates  {provided}"),
            format!("Platform fallbacks        {}", fallbacks.join(", ")),
            format!(
                "Peaks across 4 fixtures  3962 CSS bytes, {output} output bytes, {nodes} nodes, SVG count 1, 4 iterations"
            ),
        ] {
            assert!(human.contains(&expected), "{human}");
        }
        assert_eq!(contents(), before);
    }
}

#[test]
fn only_explicit_top_level_metadata_is_excluded() {
    let theme = Theme::fixture("fallback");
    for path in [
        ".git/objects/test",
        ".github/workflows/test.yml",
        ".gitignore",
        ".gitattributes",
        ".DS_Store",
        "LICENSE",
        "README.md",
        "CHANGELOG.md",
        "COMPATIBILITY.md",
        "THIRD_PARTY_LICENSES.md",
    ] {
        theme.write(path, "metadata");
    }
    assert_eq!(
        response(&mut theme.validate(), 0)["files"],
        json!({"count":5, "totalBytes":1636})
    );

    for (path, code) in [
        ("extra.js", "invalid-path"),
        (".env", "invalid-path"),
        ("blocks/README.md", "invalid-path"),
        ("blocks/.git/stray.liquid", "invalid-path"),
        ("extra.liquid", "undeclared-file"),
        ("blocks/stray.liquid", "undeclared-file"),
    ] {
        theme.write(path, "stray");
        let error = response(&mut theme.validate(), 3);
        assert_eq!(error["family"], "bundle");
        assert_eq!(error["code"], code, "{error}");
        assert_eq!(error["file"], path);
        fs::remove_file(theme.0.join(path)).unwrap();
    }
    // Sort complete POSIX paths, even when directory traversal visits a different file first.
    theme.write("z.liquid", "");
    theme.write("blocks/a.liquid", "");
    theme.write("blocks-1.liquid", "");
    assert_eq!(
        response(&mut theme.validate(), 3)["file"],
        "blocks-1.liquid"
    );
}

#[test]
fn worktree_git_file_is_excluded_only_at_the_root() {
    let theme = Theme::fixture("fallback");
    theme.write(".git", "gitdir: /example");
    assert_eq!(
        response(&mut theme.validate(), 0)["files"],
        json!({"count":5, "totalBytes":1636})
    );
    theme.write("blocks/.git", "gitdir: /example");
    let error = response(&mut theme.validate(), 3);
    assert_eq!(error["code"], "invalid-path");
    assert_eq!(error["file"], "blocks/.git");
}

#[test]
fn oversized_manifest_has_the_same_diagnostic_for_every_input() {
    let theme = Theme::fixture("fallback");
    let candidate = Theme::fixture("mixed");
    let mut manifest = fs::read(theme.0.join("theme.json")).unwrap();
    manifest.resize(256 * 1024, b' ');
    theme.write("theme.json", manifest);
    run(&mut theme.validate(), 0);
    run(
        candidate
            .validate()
            .arg("--previous")
            .arg(theme.0.join("theme.json")),
        0,
    );

    let expected = json!({
        "family":"manifest", "code":"manifest-limit", "file":"theme.json",
        "message":"theme.json — Manifest exceeds the UTF-8 byte limit"
    });
    for size in [256 * 1024 + 1, 80 * 1024 * 1024] {
        theme.sized_file("theme.json", size);
        assert_eq!(response(&mut theme.validate(), 3), expected);
        for path in [theme.0.join("theme.json"), theme.0.clone()] {
            assert_eq!(
                response(candidate.validate().arg("--previous").arg(path), 3),
                expected
            );
        }
    }
}

fn bundle_limit(path: &str, detail: &str) -> Value {
    json!({
        "family":"bundle", "code":"bundle-limit", "file":path,
        "message":format!("{path} — {detail}")
    })
}

#[test]
fn individual_files_obey_their_kind_limits_before_entering_quickjs() {
    for (path, limit) in [
        ("template.liquid", 512 * 1024),
        ("theme.css", 128 * 1024),
        ("font.woff2", 1024 * 1024),
        ("asset.png", 2 * 1024 * 1024),
        ("asset.jpg", 2 * 1024 * 1024),
        ("asset.jpeg", 2 * 1024 * 1024),
        ("asset.webp", 2 * 1024 * 1024),
    ] {
        let theme = Theme::empty();
        theme.sized_file(path, limit + 1);
        assert_eq!(
            response(&mut theme.validate(), 3),
            bundle_limit(path, &format!("File exceeds {limit} bytes"))
        );
    }
    let theme = Theme::empty();
    theme.sized_file("large.png", 80 * 1024 * 1024);
    assert_eq!(
        response(&mut theme.validate(), 3),
        bundle_limit("large.png", "File exceeds 2097152 bytes")
    );
}

#[test]
fn combined_limits_use_the_first_overflow_in_sorted_path_order() {
    for (ext, limit, kind) in [("css", 128 * 1024, "CSS"), ("liquid", 512 * 1024, "Liquid")] {
        let theme = Theme::empty();
        let last = format!("z.{ext}");
        theme.sized_file(&last, 1);
        theme.sized_file(&format!("a.{ext}"), limit);
        assert_eq!(
            response(&mut theme.validate(), 3),
            bundle_limit(&last, &format!("Combined {kind} source is too large"))
        );
    }
    let theme = Theme::empty();
    for path in ["d.png", "c.png", "b.png", "a.png"] {
        theme.sized_file(path, 2 * 1024 * 1024);
    }
    theme.sized_file("e.png", 1);
    theme.sized_file("f.png", 80 * 1024 * 1024);
    assert_eq!(
        response(&mut theme.validate(), 3),
        bundle_limit("e.png", "Bundle exceeds the total byte limit")
    );
}

#[test]
fn file_count_limit_names_the_129th_sorted_file_without_loading_it() {
    let theme = Theme::empty();
    theme.write("zz.png", "");
    theme.sized_file("z.png", 80 * 1024 * 1024);
    for i in (0..128).rev() {
        theme.write(&format!("files/{i}.liquid"), "");
    }
    theme.write(".git", "gitdir: /example");
    assert_eq!(
        response(&mut theme.validate(), 3),
        bundle_limit("z.png", "Too many bundle files")
    );
}

#[test]
fn previous_file_and_directory_preserve_exact_range_bounds_and_steps() {
    let before = Theme::fixture("fallback");
    let after = Theme::fixture("mixed");
    for (max, step) in [(0.9999999999999999, 0.1), (8.0, 0.9999999999999999)] {
        for theme in [&before, &after] {
            let mut manifest = theme.manifest();
            let gap = &mut manifest["settingsSchema"][0]["fields"][1];
            gap["max"] = json!(max);
            gap["step"] = json!(step);
            gap["default"] = json!(0);
            theme.write("theme.json", manifest.to_string());
        }
        for path in [before.0.join("theme.json"), before.0.clone()] {
            run(after.validate().arg("--previous").arg(path), 0);
        }
    }
}

#[test]
fn previous_directory_suffix_requires_a_directory() {
    let before = Theme::fixture("fallback");
    let after = Theme::fixture("mixed");
    for suffix in ["", "."] {
        let file = before.0.join("theme.json").join(suffix);
        assert_unsafe_path(after.validate().arg("--previous").arg(file));
        run(
            after
                .validate()
                .arg("--previous")
                .arg(before.0.join(suffix)),
            0,
        );
    }
}

#[test]
fn previous_file_and_directory_check_validated_setting_types() {
    let before = Theme::fixture("fallback");
    let after = Theme::fixture("mixed");
    let previous = [before.0.join("theme.json"), before.0.clone()];
    for path in &previous {
        let report = response(after.validate().arg("--previous").arg(path), 0);
        assert_eq!(report["manifest"]["version"], "1.1.0");
    }

    let mut manifest = after.manifest();
    manifest["settingsSchema"][3] = json!({
        "type":"toggle", "id":"more", "label":{"en":"More"}, "default":false
    });
    after.write("theme.json", manifest.to_string());
    run(&mut after.validate(), 0);
    for path in &previous {
        let error = response(after.validate().arg("--previous").arg(path), 3);
        assert_eq!(
            error,
            json!({
                "family":"manifest", "code":"incompatible-settings", "file":"theme.json",
                "message":"theme.json.settingsSchema.3.type — more — Changed setting type"
            })
        );
    }
}

#[test]
fn previous_directory_checks_all_files_and_previous_manifest_preserves_original_text() {
    let before = Theme::fixture("fallback");
    let after = Theme::fixture("mixed");
    let path = before.0.join("theme.json");
    let with_previous = || {
        let mut command = after.validate();
        command.arg("--previous");
        command
    };
    before.write("theme.css", "body { color: red }");
    let error = response(with_previous().arg(&before.0), 3);
    assert_eq!(error["family"], "css");
    assert_eq!(error["code"], "unsafe-selector");
    run(with_previous().arg(&path), 0);

    let duplicate = before
        .manifest()
        .to_string()
        .replacen('{', r#"{"key":"garden","#, 1);
    before.write("theme.json", duplicate);
    let error = response(with_previous().arg(&path), 3);
    assert_eq!(error["family"], "manifest");
    assert_eq!(error["code"], "duplicate-key");
    before.write("theme.json", [0xff]);
    assert_eq!(
        response(with_previous().arg(&path), 3)["code"],
        "invalid-source"
    );
}

#[test]
fn cli_preserves_renderer_errors_across_validation_families() {
    #[derive(Deserialize)]
    struct Case {
        family: String,
        code: String,
        files: Vec<BundleEntry>,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../embedded/conformance/fixtures/content-v4/errors.json"
    ))
    .unwrap();
    let renderer = Renderer::new(RuntimeLimits::default()).unwrap();
    for code in [
        "unknown-field",
        "missing-file",
        "invalid-raster",
        "invalid-font",
        "unknown-filter",
        "loop-limit",
        "invalid-structure",
        "unsafe-selector",
        "css-limit",
    ] {
        let case = cases.iter().find(|case| case.code == code).unwrap();
        let theme = Theme::empty();
        for entry in &case.files {
            let bytes = match &entry.data {
                BundleData::Text(text) => text.as_bytes(),
                BundleData::Bytes(bytes) => bytes.as_slice(),
            };
            theme.write(&entry.path, bytes);
        }
        let expected = renderer
            .validate_theme_bundle(&case.files, None)
            .unwrap_err();
        let error = response(&mut theme.validate(), 3);
        assert_eq!(error["family"], case.family);
        assert_eq!(error["code"], code);
        assert_eq!(error, json!(expected));
        if code == "unknown-filter" {
            let human = run(&mut theme.validate(), 3);
            assert_eq!(
                human.trim(),
                r#"header.liquid:1:17: error: Filter "raw" is not allowed [liquid/unknown-filter]"#
            );
        }
    }
}

#[test]
fn malformed_utf8_in_each_source_type_reaches_the_bundle_validator() {
    for file in ["theme.json", "header.liquid", "theme.css"] {
        let theme = Theme::fixture("fallback");
        theme.write(file, [0xff]);
        assert_eq!(
            response(&mut theme.validate(), 3),
            json!({
                "family": "bundle", "code": "invalid-source", "file": file,
                "message": format!("{file} — Invalid UTF-8")
            })
        );
    }
}

#[test]
fn presets_expand_the_fixtures_and_required_slots_are_checked() {
    let theme = Theme::fixture("mixed");
    let mut manifest = theme.manifest();
    manifest["presets"] = json!([{"key":"soft","label":{"en":"Soft"},"values":{"gap":2}}]);
    theme.write("theme.json", manifest.to_string());
    let report = response(&mut theme.validate(), 0);
    assert_eq!(report["fixtures"]["count"], 8);

    theme.write("hero.liquid", "<div>{{ block.heading }}</div>");
    let error = response(&mut theme.validate(), 3);
    assert_eq!(error["family"], "render");
    assert_eq!(error["code"], "invalid-structure");
    assert_eq!(error["file"], "hero.liquid");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("Missing wf_slot")
    );

    manifest["presets"][0]["values"]["gap"] = json!("invalid");
    theme.write("theme.json", manifest.to_string());
    let error = response(&mut theme.validate(), 3);
    assert_eq!(error["family"], "manifest");
    assert_eq!(error["code"], "invalid-manifest");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("presets.0.values.gap")
    );
}

#[track_caller]
fn assert_unsafe_path(command: &mut Command) {
    let error = response(command, 3);
    assert_eq!(error["family"], "bundle", "{error}");
    assert_eq!(error["code"], "unsafe-path", "{error}");
}

#[cfg(unix)]
#[test]
fn intermediate_symlinks_are_rejected_for_all_supplied_paths() {
    use std::os::unix::fs::symlink;

    let parent = Theme::empty();
    let before = Theme::fixture("fallback");
    let after = Theme::fixture("mixed");
    let link = parent.0.join("link");
    symlink(before.0.parent().unwrap(), &link).unwrap();
    let dir = link.join(before.0.file_name().unwrap());
    assert_unsafe_path(cli("validate").arg(&dir));
    assert_unsafe_path(after.validate().arg("--previous").arg(&dir));
    assert_unsafe_path(
        after
            .validate()
            .arg("--previous")
            .arg(dir.join("theme.json")),
    );
}

#[cfg(unix)]
#[test]
fn previous_manifest_rejects_hardlinks_and_sockets_directly_and_in_a_directory() {
    use std::os::unix::net::UnixListener;

    let before = Theme::fixture("fallback");
    let after = Theme::fixture("mixed");
    let other = Theme::empty();
    let file = before.0.join("theme.json");
    let check = || {
        for path in [&file, &before.0] {
            assert_unsafe_path(after.validate().arg("--previous").arg(path));
        }
    };
    fs::hard_link(&file, other.0.join("alias")).unwrap();
    check();
    fs::remove_file(&file).unwrap();
    let _socket = UnixListener::bind(&file).unwrap();
    check();
}

#[cfg(unix)]
#[test]
fn links_and_special_files_fail_closed_including_at_the_root() {
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    let other = Theme::fixture("fallback");
    let theme = Theme::fixture("mixed");
    let link = theme.0.join("linked");
    symlink(&other.0, &link).unwrap();
    assert_unsafe_path(&mut theme.validate());
    assert_unsafe_path(cli("validate").arg(link.join("")));
    assert_unsafe_path(other.validate().arg("--previous").arg(&link));
    fs::remove_file(link).unwrap();

    let file = theme.0.join("README.md");
    symlink(other.0.join("theme.json"), &file).unwrap();
    assert_unsafe_path(&mut theme.validate());
    assert_unsafe_path(other.validate().arg("--previous").arg(&file));
    fs::remove_file(file).unwrap();

    let alias = other.0.join("copy.liquid");
    fs::hard_link(theme.0.join("header.liquid"), &alias).unwrap();
    assert_unsafe_path(&mut theme.validate());
    fs::remove_file(alias).unwrap();

    let git = theme.0.join(".git");
    symlink(&other.0, &git).unwrap();
    assert_unsafe_path(&mut theme.validate());
    fs::remove_file(&git).unwrap();
    fs::hard_link(other.0.join("theme.json"), &git).unwrap();
    assert_unsafe_path(&mut theme.validate());
    fs::remove_file(&git).unwrap();
    let _socket = UnixListener::bind(git).unwrap();
    assert_unsafe_path(&mut theme.validate());
}

#[test]
fn schema_is_the_verified_embedded_document_in_both_modes() {
    let schema = include_str!("../embedded/conformance/schemas/theme-manifest-v1.json");
    assert_eq!(artifact::verified_schema().unwrap(), schema);
    let expected: Value = serde_json::from_str(schema).unwrap();
    assert_eq!(
        expected["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    for json in [false, true] {
        let mut command = cli("schema");
        if json {
            command.arg("--json");
        }
        let actual: Value = serde_json::from_str(&run(&mut command, 0)).unwrap();
        assert_eq!(actual, expected);
    }
}
