#[allow(dead_code)]
mod common;
#[allow(dead_code)]
#[path = "common/dev.rs"]
mod dev;
#[path = "common/http.rs"]
mod http;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use common::{TOKEN, Theme as Project, run};
use dev::{Process, css, html, line, request};
use http::{Mock, response};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::process::Command;

const ROOT: &str = "/api/extensions/tenants/42/blocks";
const EXAMPLE: &str = "examples/pricing-card";

fn cli(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_webflare-studio"));
    command.env_clear().arg("blocks").args(args);
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command
}

fn project() -> Project {
    let project = Project::empty();
    let message = run(
        cli(&[
            "init",
            "--key",
            "offer",
            "--name",
            "Offer",
            "--no-input",
            "--dir",
            ".",
        ])
        .current_dir(&project.0),
        0,
    );
    assert!(message.contains("Growth or Enterprise"));
    project
}

fn manifest(project: &Project) -> Value {
    serde_json::from_slice(&fs::read(project.0.join("block.json")).unwrap()).unwrap()
}

fn validate(project: &Project, exit: i32) -> Value {
    let output = run(
        cli(&["validate", "--json", "--dir"])
            .arg(&project.0)
            .env("WEBFLARE_CONFIG", &project.0),
        exit,
    );
    serde_json::from_str::<Value>(&output).unwrap()[if exit == 0 { "validation" } else { "error" }]
        .clone()
}

#[test]
fn init_and_validate_offline() {
    let project = project();
    assert_eq!(manifest(&project)["labels"]["en"], "Offer");
    assert_eq!(validate(&project, 0)["files"]["count"], 3);
    let parent = Project::empty();
    let init = run(
        cli(&["init", "weekly-offer", "--json"]).current_dir(&parent.0),
        0,
    );
    let result: Value = serde_json::from_str(&init).unwrap();
    assert_eq!(result["init"]["key"], "weekly-offer");
    for file in ["block.json", "block.liquid", "styles.css", "preview.json"] {
        assert!(parent.0.join("weekly-offer").join(file).is_file());
    }
    run(
        cli(&["validate", "--dir", "weekly-offer"]).current_dir(&parent.0),
        0,
    );
    run(cli(&["init", "weekly-offer"]).current_dir(&parent.0), 2);
    for args in [
        &["init", "offer", "--key", "other"][..],
        &["init", "hero"],
        &["init", "../offer"],
        &["dev", "--slot", "hero"],
        &["push", "--tenant", "42", "--draft", "--promote"],
        &["versions", "--tenant", "42", "--key", "a/b"],
    ] {
        run(&mut cli(args), 2);
    }
}

#[test]
fn rejects_bad_manifests_sources_and_assets() {
    let project = project();
    let valid = manifest(&project);
    for (field, bad) in [
        ("slots", json!(["hero"])),
        ("runtime", json!("js")),
        ("fields", json!([valid["fields"][0], valid["fields"][0]])),
    ] {
        let mut m = valid.clone();
        m[field] = bad;
        project.write("block.json", m.to_string());
        let error = validate(&project, 3);
        assert_eq!(error["family"], "manifest");
        assert_eq!(error["file"], "block.json");
        assert_eq!(error["code"], "invalid-manifest");
    }
    project.write("block.json", r#"{"key":"a","key":"b"}"#);
    assert_eq!(validate(&project, 3)["code"], "duplicate-key");
    project.write("block.json", "{");
    assert_eq!(validate(&project, 3)["code"], "invalid-json");
    project.write("block.json", valid.to_string());
    for (path, text, family, code) in [
        ("block.liquid", "{% include 'x' %}", "liquid", "unknown-tag"),
        (
            "block.liquid",
            "{% wf_form %}",
            "render",
            "invalid-structure",
        ),
        ("assets/icon.svg", "<svg/>", "bundle", "invalid-path"),
        ("assets/a.png", "abc", "bundle", "invalid-raster"),
        (
            "styles.css",
            "body { color: red }",
            "css",
            "unsafe-selector",
        ),
        (
            "styles.css",
            "[data-wf-block=\"1-other\"] .card {color:red}",
            "css",
            "unsafe-selector",
        ),
        ("extra.liquid", "<p>Text</p>", "bundle", "undeclared-file"),
    ] {
        let file = project.0.join(path);
        let before = fs::read(&file).ok();
        project.write(path, text);
        let error = validate(&project, 3);
        assert_eq!(error["family"], family, "{error}");
        assert_eq!(error["code"], code);
        assert_eq!(error["file"], path);
        if let Some(bytes) = before {
            project.write(path, bytes);
        } else {
            fs::remove_file(file).unwrap();
        }
    }
    let mut m = valid;
    m["partials"] = json!({"headline":"partials/title.liquid"});
    project.write("block.json", m.to_string());
    project.write(
        "block.liquid",
        r#"{% render "headline", title: props.title %}"#,
    );
    assert_eq!(validate(&project, 3)["code"], "missing-file");
    project.write("partials/title.liquid", "<h2>{{ title }}</h2>");
    validate(&project, 0);
    project.write("partials/title.liquid", vec![b'x'; 1024 * 1024]);
    assert_eq!(validate(&project, 3)["code"], "bundle-limit");
}

#[test]
fn declarations_cover_all_field_kinds_and_nested_translations() {
    let project = project();
    let mut m: Value =
        serde_json::from_str(include_str!("../examples/pricing-card/block.json")).unwrap();
    let fields = m["fields"].as_array_mut().unwrap();
    for (kind, name) in [("checkbox", "featured"), ("media", "art")] {
        fields.push(json!({"type":kind,"name":name,"label":{"en":name,"de":name}}));
    }
    fields[3]["fields"].as_array_mut().unwrap().push(json!({
        "name":"tags","type":"array","localized":true,"label":{"en":"Tags","de":"Tags"},
        "fields":[{"type":"text","name":"tag","label":{"en":"Tag","de":"Tag"}}]
    }));
    project.write("block.json", m.to_string());
    project.write(
        "styles.css",
        include_str!("../examples/pricing-card/styles.css"),
    );
    run(
        cli(&["validate", "--types", "props.d.ts"]).current_dir(&project.0),
        0,
    );
    let output = fs::read_to_string(project.0.join("props.d.ts")).unwrap();
    for expected in [
        "export interface BlockProps",
        "title: Localized<string>",
        "price: number",
        r#"billing?: "monthly" | "yearly""#,
        "action?: PublicLink",
        "benefits?: Array<{",
        "detail: Localized<string>",
        "tags?: Localized<Array<{",
        "featured?: boolean",
        "art?: PublicPicture",
        "export interface ResolvedBlockProps",
    ] {
        assert!(output.contains(expected), "{output}");
    }
    assert_eq!(validate(&project, 0)["files"]["count"], 3);
    run(
        cli(&["validate", "--types", "block.json"]).current_dir(&project.0),
        2,
    );
    assert_eq!(manifest(&project), m);
}

fn preview(dir: &Path, slot: &str) -> (Process, std::net::SocketAddr) {
    Process::start_command(dir, &["blocks", "dev"], &["--slot", slot, "--locale", "de"])
}

#[test]
fn dev_rejects_a_file_as_the_project_directory() {
    let output = run(&mut cli(&["dev", "--dir", "Cargo.toml", "--json"]), 3);
    let response: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(response["error"]["code"], "unsafe-path");
    assert!(output.contains("Expected a project directory"));
}

#[test]
fn example_validates_and_renders_in_both_slots() {
    run(&mut cli(&["validate", "--dir", EXAMPLE]), 0);
    for slot in ["section", "columns"] {
        let (_process, addr) = preview(Path::new(EXAMPLE), slot);
        let page = html(addr, "/", 200);
        for expected in [
            "data-wf-block=\"1-pricing-card\"",
            "Gartenclub",
            "<strong>€12</strong>",
            "Saisonale Saatgutpakete",
            "href=\"/join\"",
            "Tarif wählen",
        ] {
            assert!(page.contains(expected), "{page}");
        }
        assert!(html(addr, "/?locale=en", 200).contains("Garden club"));
        assert!(
            css(addr, "/__wf_dev/theme.css").contains("[data-wf-block=\"1-pricing-card\"]:where(")
        );
        assert!(css(addr, "/__wf_dev/tokens.css").contains("--wf-space-md:"));
    }
}

#[test]
fn preview_keeps_null_and_missing_billing_unset() {
    let project = project();
    for file in ["block.json", "styles.css"] {
        project.write(file, fs::read(Path::new(EXAMPLE).join(file)).unwrap());
    }
    project.write(
        "block.liquid",
        "<p>{% if props.billing == nil %}Unset{% else %}{{ props.billing }}{% endif %}</p>",
    );
    for (props, expected) in [
        (r#"{"title":"Plan","price":12,"billing":null}"#, "Unset"),
        (r#"{"title":"Plan","price":12}"#, "Unset"),
        (
            r#"{"title":"Plan","price":12,"billing":"yearly"}"#,
            "yearly",
        ),
    ] {
        project.write("preview.json", props);
        let (_process, addr) = preview(&project.0, "section");
        let page = html(addr, "/", 200);
        assert!(page.contains(&format!("<p>{expected}</p>")), "{page}");
    }
}

#[test]
fn css_edits_reload_the_document_only_when_block_scope_changes() {
    let project = project();
    let (_process, addr) = preview(&project.0, "section");
    assert!(html(addr, "/", 200).contains(r#"data-wf-block="1-offer""#));
    let mut events = request(addr, "/__wf_dev/events");
    while !line(&mut events).is_empty() {}
    assert_eq!(line(&mut events), ": connected");
    assert_eq!(line(&mut events), "");

    let styles = r#"/* [data-wf-block="99-offer"] .old { color: red } */
@media (min-width: 600px) {
  [ data-wf-block = '1-offer' ] .card,
  [data-wf-block = "1-offer"] h2 { color: blue }
}"#;
    project.write("styles.css", styles);
    assert_eq!(line(&mut events), "event: css");
    assert!(line(&mut events).starts_with("data: "));
    assert_eq!(line(&mut events), "");

    project.write("styles.css", styles.replace("1-offer", "23-offer"));
    assert_eq!(line(&mut events), "event: reload");
    assert!(html(addr, "/", 200).contains(r#"data-wf-block="23-offer""#));
    assert!(css(addr, "/__wf_dev/theme.css").contains(r#"[data-wf-block="23-offer"]"#));
}

#[test]
fn explicit_placement_and_mock_reload() {
    let project = project();
    project.write("block.liquid","<p>{% if position.splitLayout %}column {{ position.slot }}{% else %}section{% endif %} {{ props.title }}</p>");
    for (slot, text) in [
        ("section", "section Offer"),
        ("columns", "column left Offer"),
    ] {
        let (_process, addr) = preview(&project.0, slot);
        let page = html(addr, "/", 200);
        assert!(page.contains(text), "{page}");
        if slot == "columns" {
            let mut events = request(addr, "/__wf_dev/events");
            while !line(&mut events).is_empty() {}
            assert_eq!(line(&mut events), ": connected");
            assert_eq!(line(&mut events), "");
            project.write("preview.json", r#"{"title":{"de":"Tee & <Brot>"}}"#);
            assert_eq!(line(&mut events), "event: reload");
            assert!(html(addr, "/", 200).contains("Tee &amp; &lt;Brot&gt;"));
        }
    }
}

fn remote(mock: &Mock, action: &str) -> Command {
    let mut command = remote_text(mock, action);
    command.arg("--json");
    command
}

fn remote_text(mock: &Mock, action: &str) -> Command {
    let mut command = cli(&[action, "--tenant", "42"]);
    command
        .env("WEBFLARE_API_URL", mock.url())
        .env("WEBFLARE_API_TOKEN", mock.token);
    command
}

fn release(status: &str) -> Value {
    json!({"id":"7","block":3,"key":"offer","labels":{"en":"Offer","de":"Angebot"},"version":"1.0.0","schemaVersion":1,"runtime":"liquid","status":status})
}

#[test]
fn push_sends_exact_validated_package() {
    let project = project();
    let mock = Mock::new();
    let comments = r#"/* [data-wf-block="99-offer"]
                       [data-wf-block="1-offer"] */"#;
    let rules = r#"
[ data-wf-block="1-offer" ] .card,
[data-wf-block = '1-offer'] h2 { color: blue }
@media (min-width: 600px) {
  [data-wf-block = "1-offer"] .card,
  [data-wf-block /* scope */ =
    '1-offer' ] h2 { color: red }
}"#;
    project.write("styles.css", format!("{comments}{rules}"));
    let mut files = common::sources(&project);
    files.remove("preview.json");
    let styles = String::from_utf8(files["styles.css"].clone()).unwrap();
    files.insert(
        "styles.css".into(),
        format!("{comments}{}", rules.replace("1-offer", "42-offer")).into_bytes(),
    );
    let hash = |data: &[u8]| format!("{:x}", Sha256::digest(data));
    let index: Vec<_> = files.iter().map(|(k, v)| (k, hash(v))).collect();
    let digest = hash(&serde_json::to_vec(&index).unwrap());
    let encoded: Vec<_> = files.iter().map(|(k, v)| (k, STANDARD.encode(v))).collect();
    for promote in [true, false] {
        let mut result = release(if promote { "published" } else { "draft" });
        result["digest"] = json!(digest);
        let (output, request) = mock.exchange(
            remote(&mock, "push").current_dir(&project.0).args([
                "--types",
                "props.d.ts",
                if promote { "--promote" } else { "--draft" },
            ]),
            0,
            201,
            json!({"release":result,"validation":{"files":3}}),
        );
        assert_eq!(response(&output, true)["release"], result);
        assert_eq!(request.line, format!("POST {ROOT} HTTP/1.1"));
        assert_eq!(request.headers["content-type"], "application/json");
        assert!(!request.headers.contains_key("idempotency-key"));
        assert_eq!(
            serde_json::from_slice::<Value>(&request.body).unwrap(),
            json!({"digest":digest,"files":encoded,"promote":promote})
        );
        assert_eq!(
            fs::read_to_string(project.0.join("styles.css")).unwrap(),
            styles
        );
        assert!(project.0.join("props.d.ts").is_file());
    }
    project.write("block.liquid", "{% include 'oops' %}");
    mock.exchanges(remote(&mock, "push").current_dir(&project.0), 3, []);
    run(cli(&["push", "--tenant", "42"]).current_dir(&project.0), 3);
}

#[test]
fn registry_history_preview_and_transitions() {
    let mock = Mock::new();
    let block = json!({"id":3,"key":"offer","activeVersion":null,"activeRelease":null,"labels":{"en":"Offer","de":"Angebot"}});
    let (out, req) = mock.exchange(
        &mut remote(&mock, "list"),
        0,
        200,
        json!({"blocks":[block],"nextCursor":null}),
    );
    assert_eq!(response(&out, true)["blocks"][0]["key"], "offer");
    assert_eq!(req.line, format!("GET {ROOT} HTTP/1.1"));
    assert!(req.body.is_empty());
    let (out, req) = mock.exchange(
        remote(&mock, "versions").args(["--key", "offer", "--limit", "5", "--cursor", "8"]),
        0,
        200,
        json!({"releases":[release("draft")],"nextCursor":7}),
    );
    assert_eq!(response(&out, true)["releases"][0]["id"], "7");
    assert_eq!(
        req.line,
        format!("GET {ROOT}/offer/releases?limit=5&cursor=8 HTTP/1.1")
    );
    assert!(req.body.is_empty());
    let url = "https://garden.test/api/preview?releaseID=7&code=sample&blockKey=offer";
    for action in ["preview", "promote", "rollback", "deprecate"] {
        let mut cmd = remote(&mock, action);
        cmd.args(["--release", "7"]);
        let (status, result) = if action == "preview" {
            cmd.args(["--host", "garden.test"]);
            (201, json!({"url":url}))
        } else {
            (
                200,
                json!({"release":release(if action=="deprecate" {"deprecated"} else {"published"}),"activeVersion":"1.0.0"}),
            )
        };
        let (out, req) = mock.exchange(&mut cmd, 0, status, result.clone());
        assert_eq!(
            req.line,
            format!("POST {ROOT}/releases/7/{action} HTTP/1.1")
        );
        assert!(req.body.is_empty());
        assert!(!req.headers.contains_key("idempotency-key"));
        assert!(!req.headers.contains_key("content-type"));
        assert_eq!(response(&out, true), result);
    }
    let deprecated = json!({"release":release("deprecated"),"activeVersion":null});
    let (out, _) = mock.exchange(
        remote(&mock, "deprecate").args(["--release", "7"]),
        0,
        200,
        deprecated.clone(),
    );
    assert_eq!(response(&out, true), deprecated);
    let (out, _) = mock.exchange(
        remote(&mock, "preview").args(["--release", "7", "--host", "elsewhere.test"]),
        5,
        201,
        json!({"url":url}),
    );
    assert!(!out.contains("sample"));
}

#[test]
fn all_remote_blocks_commands_show_studio_errors() {
    let mock = Mock::new();
    let project = project();
    for (action, args) in [
        ("list", &[][..]),
        ("versions", &["--key", "offer"]),
        ("push", &[]),
        ("preview", &["--release", "7", "--host", "garden.test"]),
        ("promote", &["--release", "7"]),
        ("rollback", &["--release", "7"]),
        ("deprecate", &["--release", "7"]),
    ] {
        let body =
            json!({"errors":[{"message":"Extension access denied.","reason":"plan-required"}]});
        let mut command = remote_text(&mock, action);
        command.current_dir(&project.0).args(args);
        let (text, _) = mock.exchange(&mut command, 4, 403, body.clone());
        assert!(text.contains("error: Extension access denied."), "{action}");

        let (out, _) = mock.exchange(command.arg("--json"), 4, 403, body);
        let error = response(&out, false);
        assert_eq!(error["message"], "Extension access denied.", "{action}");
        assert_eq!(error["family"], "auth");
        assert_eq!(
            error["code"],
            if action == "push" {
                "upload-denied"
            } else {
                "forbidden"
            }
        );
        assert!(out.contains("Growth or Enterprise"));
    }

    let (out, _) = mock.exchange(
        remote(&mock, "push").current_dir(&project.0),
        3,
        422,
        json!({"errors":[{"message":"Missing block manifest."}]}),
    );
    let error = response(&out, false);
    assert_eq!(error["message"], "Missing block manifest.");
    assert_eq!(error["code"], "upload-validation");
}

#[test]
fn remote_diagnostics_escape_controls_only_in_text() {
    let mock = Mock::new();
    let project = project();
    let body = json!({"errors":[{
        "family": "css",
        "file": format!("café\r{TOKEN}.css"),
        "line": 7,
        "column": 2,
        "code": format!("bad\t{TOKEN}\u{9b}"),
        "message": format!("Denied 🪴 \u{1b}[31m{TOKEN}\nnext\u{7}\u{2028}end")
    }]});
    let mut command = remote_text(&mock, "push");
    command.current_dir(&project.0);
    let (text, _) = mock.exchange(&mut command, 3, 422, body.clone());
    assert_eq!(
        text,
        concat!(
            r"café\r[REDACTED].css:7:2: error: Denied 🪴 \u{1b}[31m[REDACTED]\nnext\u{7}\u{2028}end",
            r" [css/bad\t[REDACTED]\u{9b}]",
            "\nhint: Check the block with webflare-studio blocks validate.\n"
        )
    );

    let (out, _) = mock.exchange(command.arg("--json"), 3, 422, body);
    let error = response(&out, false);
    assert_eq!(error["file"], "café\r[REDACTED].css");
    assert_eq!(error["line"], 7);
    assert_eq!(error["column"], 2);
    assert_eq!(error["code"], "bad\t[REDACTED]\u{9b}");
    assert_eq!(
        error["message"],
        "Denied 🪴 \u{1b}[31m[REDACTED]\nnext\u{7}\u{2028}end"
    );
}

#[test]
fn remote_diagnostics_keep_auth_status_when_the_hint_contains_the_token() {
    let mock = Mock::with_token("token");
    let body = json!({"errors":[{"message":"Denied: token\r\nretry"}]});
    let mut command = remote_text(&mock, "list");
    let (text, _) = mock.exchange(&mut command, 4, 403, body.clone());
    assert!(text.starts_with("error: Denied: [REDACTED]\\r\\nretry\nhint: "));
    assert!(text.contains("Growth or Enterprise"));

    let (out, _) = mock.exchange(command.arg("--json"), 4, 403, body);
    let error = response(&out, false);
    assert_eq!(error["family"], "auth");
    assert_eq!(error["code"], "forbidden");
    assert_eq!(error["message"], "Denied: [REDACTED]\r\nretry");
    assert!(
        error["hint"]
            .as_str()
            .unwrap()
            .contains("Growth or Enterprise")
    );
}

#[test]
fn remote_diagnostics_skip_malformed_entries() {
    let mock = Mock::new();
    let body = json!({"errors":[
        {"message":false}, {"message":" "}, {"message":"Access denied."},
        {"message":"Invalid location", "line":"bad"}
    ]});
    let (out, _) = mock.exchange(&mut remote(&mock, "list"), 4, 403, body);
    assert_eq!(response(&out, false)["message"], "Access denied.");
}

#[test]
fn handles_auth_conflicts_and_remote_validation() {
    let mock = Mock::new();
    let project = project();
    for (status, exit, code) in [
        (401, 4, "unauthorized"),
        (403, 4, "forbidden"),
        (409, 5, "conflict"),
    ] {
        let (out, _) = mock.exchange(
            remote(&mock, "deprecate").args(["--release", "7"]),
            exit,
            status,
            Value::Null,
        );
        let error = response(&out, false);
        assert_eq!(error["code"], code);
        assert!(out.contains(&format!("HTTP {status}")));
        if status == 403 {
            assert!(out.contains("Growth or Enterprise"));
        }
    }
    for (status, exit, code) in [
        (401, 4, "upload-denied"),
        (403, 4, "upload-denied"),
        (409, 5, "upload-conflict"),
        (422, 3, "unsafe-selector"),
    ] {
        let (out, _) = mock.exchange(
            remote(&mock, "push").current_dir(&project.0),
            exit,
            status,
            json!({"errors":[{"code":"unsafe-selector","file":"styles.css","message":mock.token}]}),
        );
        assert_eq!(response(&out, false)["code"], code);
        if status == 422 {
            assert_eq!(response(&out, false)["family"], "css");
        }
    }
}

#[test]
fn nested_styles_and_liquid_resolve_local_binary_assets() {
    let project = project();
    let mut m = manifest(&project);
    m["styles"] = json!("art/card.css");
    project.write("block.json", m.to_string());
    fs::remove_file(project.0.join("styles.css")).unwrap();
    let pixel=STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
    project.write("art/pixel.png", &pixel);
    project.write(
        "art/card.css",
        r#"[ data-wf-block="23-offer" ] .card { background-image: url("pixel.png") }"#,
    );
    project.write(
        "block.liquid",
        r#"<img class="card" src='{% wf_asset "art/pixel.png" %}' alt="Tile">"#,
    );
    let validation = validate(&project, 0);
    assert_eq!(validation["assets"], json!(["art/pixel.png"]));
    let (_process, addr) = preview(&project.0, "section");
    let page = html(addr, "/", 200);
    assert!(page.contains("data-wf-block=\"23-offer\""));
    assert!(page.contains("/blocks/offer/1/art/pixel.png"));
    for path in ["/blocks/offer/1/art/pixel.png", "/__wf_dev/pixel.png"] {
        assert_eq!(dev::get(addr, path, 200, "image/png"), pixel);
    }
    let mock = Mock::new();
    mock.exchanges(remote(&mock, "push").current_dir(&project.0), 3, []);
}
