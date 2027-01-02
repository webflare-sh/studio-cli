use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use serde_json::{Value, json};

struct Workspace(PathBuf);

impl Workspace {
    fn new(label: &str) -> Self {
        let path = env::temp_dir().join(format!("studio-init-{}-{label}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    #[track_caller]
    fn run(&self, args: &[&str], status: i32) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_webflare-studio"))
            .env_clear()
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(
            output.status.code(),
            Some(status),
            "{args:?} {stdout}{stderr}"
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
    fn init(&self, args: &[&str], status: i32) -> Value {
        let args = [&["theme", "init"][..], args, &["--json"]].concat();
        let mut response: Value = serde_json::from_str(&self.run(&args, status)).unwrap();
        let field = if status == 0 { "init" } else { "error" };
        assert_eq!(
            response,
            json!({"schemaVersion": 1, "ok": status == 0, (field): response[field]})
        );
        if status != 0 {
            assert_eq!(response[field]["family"], "cli");
        }
        response[field].take()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Inventory {
    directories: BTreeSet<PathBuf>,
    links: BTreeMap<PathBuf, PathBuf>,
    files: BTreeMap<PathBuf, Vec<u8>>,
}

fn inventory(root: &Path) -> Inventory {
    let mut tree = Inventory::default();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                tree.directories.insert(relative);
                pending.push(path);
            } else if kind.is_symlink() {
                tree.links.insert(relative, fs::read_link(path).unwrap());
            } else {
                assert!(kind.is_file(), "{path:?}");
                tree.files.insert(relative, fs::read(path).unwrap());
            }
        }
    }
    tree
}

#[cfg(unix)]
#[test]
fn sync_starter_verifies_the_source_before_replacing_the_snapshot() {
    let output = Command::new("sh")
        .arg("tests/sync-starter.sh")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn acme_studio_validates_offline_with_every_standard_block() {
    let workspace = Workspace::new("acme");
    let init = workspace.init(
        &[
            "--dir",
            "themes/example",
            "--name",
            "Acme Studio",
            "--template",
            "starter",
            "--no-input",
        ],
        0,
    );
    let snapshot: Value =
        serde_json::from_str(include_str!("../embedded/starter/manifest.json")).unwrap();
    assert_eq!(
        snapshot["sourceCommit"],
        "5524148748298d9317c78eb6820c7d48df2a561e"
    );
    assert_eq!(
        init,
        json!({
            "dir": "themes/example", "template": "starter", "key": "acme-studio",
            "name": "Acme Studio", "version": "1.0.0", "filesCount": 24, "snapshotDigest": snapshot["digest"]
        })
    );
    let project = workspace.0.join("themes/example");
    let files = inventory(&project).files;
    assert_eq!(files.len(), init["filesCount"].as_u64().unwrap() as usize);
    assert!(!files.contains_key(Path::new("manifest.json")));
    assert_eq!(
        files[Path::new("LICENSE")],
        include_bytes!("../embedded/starter/LICENSE")
    );
    let css = include_str!("../embedded/starter/theme.css")
        .replace(r#"[data-theme="starter"]"#, r#"[data-theme="acme-studio"]"#);
    assert_eq!(files[Path::new("theme.css")], css.as_bytes());
    let readme = std::str::from_utf8(&files[Path::new("README.md")]).unwrap();
    assert!(readme.starts_with("# Webflare Studio Acme Studio\n"));
    assert!(readme.contains("Acme Studio is a neutral Liquid theme"));
    assert!(readme.contains("The theme key is `acme-studio`."));
    assert!(!readme.to_ascii_lowercase().contains("starter"));
    for (path, data) in files {
        assert!(data.ends_with(b"\n") && !data.contains(&b'\r'), "{path:?}");
    }

    let output = workspace.run(&["--json", "theme", "validate", "themes/example"], 0);
    let response: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(response["ok"], true);
    let validation = &response["validation"];
    assert_eq!(validation["manifest"]["name"], "Acme Studio");
    assert_eq!(validation["manifest"]["key"], "acme-studio");
    assert_eq!(
        validation["templateBlocks"],
        json!([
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
            "testimonials"
        ])
    );
    assert_eq!(validation["fallbackBlocks"], json!([]));
}

#[test]
fn noninteractive_defaults_reproduce_the_complete_starter() {
    let workspace = Workspace::new("defaults");
    let output = workspace.run(&["theme", "init"], 0);
    assert!(output.contains("Starter (starter) 1.0.0"), "{output}");
    let mut expected = inventory(Path::new("embedded/starter"));
    expected.files.remove(Path::new("manifest.json")).unwrap();
    assert_eq!(inventory(&workspace.0.join("starter")), expected);

    fs::create_dir(workspace.0.join("empty")).unwrap();
    let init = workspace.init(&["--dir", "empty", "--no-input"], 0);
    assert_eq!(init["name"], "Starter");
    assert_eq!(init["key"], "starter");
    assert_eq!(inventory(&workspace.0.join("empty")), expected);
}

#[test]
fn positional_name_creates_the_theme_in_its_key_directory() {
    let workspace = Workspace::new("positional");
    let output = workspace.run(&["theme", "init", "garden"], 0);
    assert!(output.contains("Initialized garden (garden)"), "{output}");
    assert!(workspace.0.join("garden/theme.json").is_file());
}

#[test]
fn positional_name_with_dir_reports_the_selected_destination_in_json() {
    let workspace = Workspace::new("positional-dir");
    let init = workspace.init(&["Rose Garden", "--dir", "custom"], 0);
    assert_eq!(init["dir"], "custom");
    assert_eq!(init["name"], "Rose Garden");
    assert_eq!(init["key"], "rose-garden");
    assert!(workspace.0.join("custom/theme.json").is_file());
    assert!(!workspace.0.join("rose-garden").exists());
}

#[test]
fn positional_name_conflicts_with_name_flag_before_writing() {
    let workspace = Workspace::new("name-conflict");
    let error = workspace.run(&["theme", "init", "garden", "--name", "Garden"], 2);
    assert!(error.contains("cannot be used with"), "{error}");
    assert!(error.contains("--name"), "{error}");
    let error = workspace.init(&["--name", "garden", "garden"], 2);
    assert_eq!(error["code"], "invalid-arguments");
    assert!(fs::read_dir(&workspace.0).unwrap().next().is_none());
}

#[test]
fn identical_names_produce_identical_files_and_safe_json_in_different_directories() {
    let workspace = Workspace::new("determinism");
    let name = r#"AcME_42 ... "Köln" \ Studio!"#;
    let key = "acme-42-k-ln-studio";
    let first = workspace.init(&[name], 0);
    assert_eq!(first["dir"], json!(Path::new(".").join(key)));
    assert_eq!(first["key"], key);
    workspace.init(&["--dir", "other", "--name", name, "--no-input"], 0);
    let project = inventory(&workspace.0.join(key));
    assert_eq!(project, inventory(&workspace.0.join("other")));
    let mut expected: Value =
        serde_json::from_str(include_str!("../embedded/starter/theme.json")).unwrap();
    expected["name"] = name.into();
    expected["key"] = key.into();
    let manifest: Value = serde_json::from_slice(&project.files[Path::new("theme.json")]).unwrap();
    assert_eq!(manifest, expected);
}

#[test]
fn readme_treats_the_name_as_literal_markdown_text() {
    let workspace = Workspace::new("markdown");
    workspace.init(&["--name", "My `starter` <Theme>", "--dir", "custom"], 0);
    let readme = fs::read_to_string(workspace.0.join("custom/README.md")).unwrap();
    assert!(readme.contains(r"My \`starter\` \<Theme\> is a neutral Liquid theme"));
    assert!(readme.contains("The theme key is `my-starter-theme`."));
}

#[test]
fn unresolved_parent_traversal_is_refused_without_creating_anything() {
    let workspace = Workspace::new("traversal");
    fs::create_dir(workspace.0.join("existing")).unwrap();
    fs::write(workspace.0.join("existing/LICENSE"), "keep").unwrap();
    let before = inventory(&workspace.0);
    for dir in [
        "existing/missing/..",
        "missing/nested/../../existing",
        "existing/missing/../new",
    ] {
        for args in [&["--dir", dir][..], &["--dir", dir, "--force"]] {
            assert_eq!(workspace.init(args, 2)["code"], "invalid-destination");
            assert_eq!(inventory(&workspace.0), before, "{args:?}");
        }
    }

    workspace.init(&["--dir", "existing/../new"], 0);
    assert!(workspace.0.join("new/theme.json").is_file());
}

#[cfg(unix)]
#[test]
fn failed_directory_creation_removes_only_new_empty_parents() {
    let workspace = Workspace::new("long-path");
    fs::create_dir(workspace.0.join("existing")).unwrap();
    let before = inventory(&workspace.0);
    let dir = format!("existing/new/nested/{}", "a".repeat(300));
    assert_eq!(
        workspace.init(&["--dir", &dir], 2)["code"],
        "invalid-destination"
    );
    assert_eq!(inventory(&workspace.0), before);
}

#[cfg(unix)]
#[test]
fn occupied_temporary_names_are_never_followed_or_removed() {
    use std::os::unix::fs::symlink;
    let workspace = Workspace::new("temp-links");
    let project = workspace.0.join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("LICENSE"), "replace").unwrap();
    let link = project.join(".webflare-init-0.tmp");
    symlink("../outside", &link).unwrap();
    let occupied = project.join(".webflare-init-1.tmp");
    fs::write(&occupied, "keep").unwrap();
    workspace.init(&["--dir", "project", "--force"], 0);
    assert_eq!(fs::read_link(link).unwrap(), Path::new("../outside"));
    assert!(!workspace.0.join("outside").exists());
    assert_eq!(fs::read(occupied).unwrap(), b"keep");
    assert_eq!(inventory(&project).files.len(), 25);
}

#[test]
fn nonempty_destinations_require_force_and_preserve_unrelated_files() {
    let workspace = Workspace::new("force");
    fs::write(workspace.0.join("theme.json"), "original").unwrap();
    fs::write(workspace.0.join(".gitignore"), "local").unwrap();
    let before = inventory(&workspace.0);
    let error = workspace.init(&["--dir", "."], 2);
    assert_eq!(error["code"], "destination-not-empty");
    assert_eq!(
        error["hint"],
        "Pass --force to overwrite an existing directory."
    );
    assert_eq!(inventory(&workspace.0), before);
    let init = workspace.init(&["--dir", ".", "--force"], 0);
    assert_eq!(init["dir"], ".");
    assert_eq!(
        fs::read(workspace.0.join("theme.json")).unwrap(),
        include_bytes!("../embedded/starter/theme.json")
    );
    assert_eq!(fs::read(workspace.0.join(".gitignore")).unwrap(), b"local");
    let before = inventory(&workspace.0);
    workspace.init(&["--dir", ".", "--force"], 0);
    assert_eq!(inventory(&workspace.0), before);
}

#[cfg(unix)]
#[test]
fn forced_replacement_does_not_change_other_links_to_the_original() {
    let workspace = Workspace::new("hardlink");
    let original = workspace.0.join("original");
    fs::write(&original, b"preserve").unwrap();
    fs::create_dir(workspace.0.join("project")).unwrap();
    let target = workspace.0.join("project/LICENSE");
    fs::hard_link(&original, &target).unwrap();
    workspace.init(&["--dir", "project", "--force"], 0);
    assert_eq!(fs::read(original).unwrap(), b"preserve");
    assert_eq!(
        fs::read(target).unwrap(),
        include_bytes!("../embedded/starter/LICENSE")
    );
}

#[test]
fn invalid_names_and_unknown_templates_fail_before_creating_a_directory() {
    let workspace = Workspace::new("arguments");
    let error = workspace.init(&["--template", "foo"], 2);
    assert!(error["message"].as_str().unwrap().contains("--template"));
    for name in [
        "",
        "A",
        "...",
        "東京",
        "42 Acme",
        "Two\nLines",
        &"a".repeat(49),
        &format!("Acme{}", "!".repeat(77)),
    ] {
        let error = workspace.init(&["--name", name, "--dir", "absent"], 2);
        assert_eq!(error["code"], "invalid-name", "{name:?}");
    }
    assert!(fs::read_dir(&workspace.0).unwrap().next().is_none());
    for name in ["Ab".to_owned(), "A".repeat(48)] {
        let init = workspace.init(&["--name", &name], 0);
        assert_eq!(init["key"], name.to_ascii_lowercase());
    }
}

#[test]
fn a_regular_file_is_never_a_destination() {
    let workspace = Workspace::new("file");
    let file = workspace.0.join("target");
    fs::write(&file, "original").unwrap();
    for args in [&["--dir", "target"][..], &["--dir", "target", "--force"]] {
        assert_eq!(workspace.init(args, 2)["code"], "invalid-destination");
        assert_eq!(fs::read(&file).unwrap(), b"original");
    }
}

#[cfg(unix)]
#[test]
fn force_rejects_linked_destinations_parents_and_targets_before_overwriting() {
    use std::os::unix::fs::symlink;
    let workspace = Workspace::new("links");
    let root = &workspace.0;
    fs::create_dir(root.join("outside")).unwrap();
    symlink("outside", root.join("link")).unwrap();
    symlink("missing", root.join("dangling")).unwrap();
    let before = inventory(root);
    for dir in [
        "link",
        "link/",
        "link/.",
        "link/new",
        "link/../new",
        "dangling",
    ] {
        assert_eq!(
            workspace.init(&["--dir", dir, "--force"], 2)["code"],
            "invalid-destination"
        );
        assert_eq!(inventory(root), before, "{dir}");
    }

    fs::create_dir(root.join("project")).unwrap();
    fs::write(root.join("project/LICENSE"), "original").unwrap();
    fs::write(root.join("outside/target"), "external").unwrap();
    for (link, target) in [
        ("blocks", "../outside"),
        ("theme.json", "../outside/target"),
        ("theme.css", "../outside/missing"),
    ] {
        let path = root.join("project").join(link);
        symlink(target, &path).unwrap();
        let before = inventory(root);
        assert_eq!(
            workspace.init(&["--dir", "project", "--force"], 2)["code"],
            "invalid-destination"
        );
        assert_eq!(inventory(root), before, "{link}");
        fs::remove_file(path).unwrap();
    }
}
