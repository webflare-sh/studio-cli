mod common;
#[path = "common/http.rs"]
mod http;

use std::process::Command;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use common::{TOKEN, Theme, cli, run, sources};
use http::{Mock, response};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const DIGEST: &str = "0d2b1fd797d4d2e0cbefd0c3da6f437482380f0a8adc26cbcda2e2c7eb5ff4e6";

impl Mock {
    fn push(&self, theme: &Theme) -> Command {
        let mut command = cli("push");
        command
            .arg(&theme.0)
            .env("WEBFLARE_API_URL", self.url())
            .env("WEBFLARE_API_TOKEN", self.token)
            .env("WEBFLARE_TENANT_ID", "42");
        command
    }
}

fn release() -> Value {
    json!({
        "release": {"id": 73, "key": "garden", "version": "1.0.0", "schemaVersion": 2, "deprecated": false},
        "fallbackBlocks": ["hero", "form"],
        "validation": {"extra": true}
    })
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn tenant_uploads_exact_bytes_on_create_and_replay_in_both_formats() {
    let theme = Theme::fixture("fallback");
    let files = sources(&theme);
    let pairs: Vec<_> = files
        .iter()
        .map(|(path, data)| json!([path, sha256(data)]))
        .collect();
    assert_eq!(sha256(json!(pairs).to_string().as_bytes()), DIGEST);
    let encoded: Vec<_> = files
        .iter()
        .map(|(path, data)| json!([path, STANDARD.encode(data)]))
        .collect();
    let expected = serde_json::to_vec(&json!({"digest": DIGEST, "files": encoded})).unwrap();

    let mock = Mock::new();
    for (status, action) in [(201, "created"), (200, "replayed")] {
        for json in [true, false] {
            let mut command = mock.push(&theme);
            if json {
                command
                    .args(["--json", "--draft", "--tenant", "42"])
                    .env("WEBFLARE_TENANT_ID", "7");
            }
            let (output, request) = mock.exchange(&mut command, 0, status, release());
            assert_eq!(
                request.line,
                "POST /api/extensions/tenants/42/themes/releases HTTP/1.1"
            );
            assert!(request.headers["authorization"] == format!("Bearer {TOKEN}"));
            assert_eq!(request.headers["content-type"], "application/json");
            assert_eq!(
                request.headers["idempotency-key"],
                "webflare-theme-garden-1.0.0-0d2b1fd797d4d2e0"
            );
            assert_eq!(request.body, expected);
            if json {
                assert_eq!(
                    response(&output, true),
                    json!({
                        "status": action, "digest": DIGEST, "release": release()["release"],
                        "fallbackBlocks": ["hero", "form"]
                    })
                );
            } else {
                for part in ["73", "garden", "1.0.0", DIGEST, action, "hero, form"] {
                    assert!(output.contains(part), "{output}");
                }
            }
        }
    }
    assert_eq!(sources(&theme), files);
}

#[test]
fn system_push_uses_config_base_path_and_custom_key_with_binary_assets() {
    let mock = Mock::new();
    let theme = Theme::fixture("fallback");
    let mut manifest = theme.manifest();
    manifest["assets"] = json!(["media/dot.png"]);
    theme.write("theme.json", manifest.to_string());
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    theme.write("media/dot.png", STANDARD.decode(png).unwrap());
    let config = Theme::empty();
    config.write(
        "config.json",
        json!({
            "api_url": format!("{}/studio/", mock.url()), "token": TOKEN
        })
        .to_string(),
    );
    let mut command = cli("push");
    command
        .current_dir(&theme.0)
        .env("WEBFLARE_CONFIG", config.0.join("config.json"))
        .env("WEBFLARE_TENANT_ID", "42")
        .args(["--system", "--idempotency-key", "chosen-key"]);
    let (_, request) = mock.exchange(&mut command, 0, 201, release());
    assert_eq!(
        request.line,
        "POST /studio/api/extensions/system/themes/releases HTTP/1.1"
    );
    assert_eq!(request.headers["idempotency-key"], "chosen-key");
    assert!(request.headers["authorization"] == format!("Bearer {TOKEN}"));
    let payload: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(payload["files"][2], json!(["media/dot.png", png]));
}

#[test]
fn dry_run_is_reproducible_offline_and_validation_does_not_write() {
    let theme = Theme::fixture("fallback");
    let before = sources(&theme);
    run(&mut theme.validate(), 0);
    assert_eq!(sources(&theme), before);
    let mock = Mock::new();
    let first = run(mock.push(&theme).args(["--dry-run", "--json"]), 0);
    let second = run(
        cli("push")
            .arg(&theme.0)
            .args(["--dry-run", "--json"])
            .env("WEBFLARE_CONFIG", "missing.json"),
        0,
    );
    assert_eq!(first, second);
    let package = response(&first, true);
    assert_eq!(package["digest"], DIGEST);
    let expected: Vec<_> = before
        .iter()
        .map(|(path, bytes)| {
            let kind = match path.as_str() {
                "theme.json" => "manifest",
                "theme.css" => "css",
                _ => "liquid",
            };
            json!({"path": path, "bytes": bytes.len(), "sha256": sha256(bytes), "kind": kind})
        })
        .collect();
    assert_eq!(package["inventory"], json!(expected));
    let human = run(mock.push(&theme).arg("--dry-run"), 0);
    assert!(human.contains(DIGEST));
    for path in before.keys() {
        assert!(human.contains(path));
    }
    assert_eq!(sources(&theme), before);
    mock.assert_no_connections();
}

#[test]
fn invalid_local_bundle_fails_before_credentials_or_network() {
    let theme = Theme::fixture("fallback");
    theme.write("extra.js", "unsupported");
    let before = sources(&theme);
    let mock = Mock::new();
    for command in [&mut mock.push(&theme), cli("push").arg(&theme.0)] {
        let error = response(&run(command.arg("--json"), 3), false);
        assert_eq!(error["code"], "invalid-path");
        assert_eq!(error["file"], "extra.js");
    }
    assert_eq!(sources(&theme), before);
    mock.assert_no_connections();
}

#[test]
fn uploads_require_credentials_and_a_safe_tenant_unless_system() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::new();
    for (variable, code) in [
        ("WEBFLARE_API_URL", "invalid-api-url"),
        ("WEBFLARE_API_TOKEN", "invalid-token"),
        ("WEBFLARE_TENANT_ID", "invalid-tenant"),
    ] {
        let output = run(mock.push(&theme).env_remove(variable).arg("--json"), 4);
        assert_eq!(response(&output, false)["code"], code);
    }
    run(mock.push(&theme).args(["--tenant", "../system"]), 2);
    run(mock.push(&theme).args(["--tenant", "0"]), 2);
    run(mock.push(&theme).env("WEBFLARE_TENANT_ID", "abc"), 4);
    run(mock.push(&theme).args(["--draft", "--promote"]), 2);
    mock.assert_no_connections();
}

#[test]
fn remote_http_is_rejected_during_configuration() {
    let theme = Theme::fixture("fallback");
    let proxy = Mock::new();
    let mut command = proxy.push(&theme);
    command
        .env("ALL_PROXY", proxy.url())
        .args(["--api-url", "http://example.com"]);
    let human = run(&mut command, 4);
    assert!(human.contains("HTTPS"), "{human}");
    let error = response(&run(command.arg("--json"), 4), false);
    assert_eq!(error["family"], "config");
    assert_eq!(error["code"], "invalid-api-url");
    proxy.assert_no_connections();
}

#[test]
fn mismatched_releases_are_never_reported_as_success() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::new();
    for (status, field, value) in [
        (201, "/release/key", json!("another-theme")),
        (200, "/release/version", json!("1.0.1")),
        (201, "/release/digest", json!("0".repeat(64))),
        (200, "/digest", json!("1".repeat(64))),
        (200, "/digest", Value::Null),
    ] {
        let mut body = release();
        body["digest"] = json!(DIGEST);
        body["release"]["digest"] = json!(DIGEST);
        *body.pointer_mut(field).unwrap() = value;
        let (output, _) = mock.exchange(mock.push(&theme).arg("--json"), 5, status, body);
        let error = response(&output, false);
        assert_eq!(error["family"], "network");
        assert_eq!(error["code"], "invalid-response");
    }
}

#[test]
fn successful_uploads_redact_echoed_bearer_tokens() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::new();
    let mut body = release();
    body["digest"] = json!(DIGEST);
    body["release"]["digest"] = json!(DIGEST);
    body["release"]["id"] = json!(format!("Bearer {TOKEN}"));
    body["fallbackBlocks"] = json!([format!("echo-{TOKEN}")]);
    for status in [200, 201] {
        let mut command = mock.push(&theme);
        let (human, _) = mock.exchange(&mut command, 0, status, body.clone());
        assert!(human.contains("Bearer [REDACTED]"));
        assert!(human.contains("echo-[REDACTED]"));
        let (output, _) = mock.exchange(command.arg("--json"), 0, status, body.clone());
        let data = response(&output, true);
        assert_eq!(data["release"]["id"], "Bearer [REDACTED]");
        assert_eq!(data["fallbackBlocks"], json!(["echo-[REDACTED]"]));
        assert_eq!(data["digest"], DIGEST);
    }
}

#[test]
fn numeric_token_in_upload_id_is_never_printed_or_promoted() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::with_token("987654321");
    let mut body = release();
    body["release"]["id"] = json!(987654321);
    for mode in ["--draft", "--promote"] {
        let mut command = mock.push(&theme);
        let (human, _) = mock.exchange(command.arg(mode), 5, 201, body.clone());
        assert!(human.contains("Invalid Studio release response."));
        let (output, _) = mock.exchange(command.arg("--json"), 5, 201, body.clone());
        let error = response(&output, false);
        assert_eq!(error["family"], "network");
        assert_eq!(error["code"], "invalid-response");
    }
}

#[test]
fn assembled_upload_report_cannot_echo_a_token_in_the_digest() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::with_token("797");
    assert!(DIGEST.contains(mock.token));
    let mut body = release();
    body["digest"] = json!(DIGEST);
    let mut command = mock.push(&theme);
    let (human, _) = mock.exchange(&mut command, 5, 201, body.clone());
    assert!(human.contains("Invalid Studio release response."));
    let (output, _) = mock.exchange(command.arg("--json"), 5, 201, body);
    assert_eq!(response(&output, false)["code"], "invalid-response");
}

#[test]
fn upload_does_not_follow_a_redirect_even_on_the_same_origin() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::new();
    let (output, request) = mock.exchange(mock.push(&theme).arg("--json"), 5, 302, json!({}));
    assert_eq!(
        request.line,
        "POST /api/extensions/tenants/42/themes/releases HTTP/1.1"
    );
    let error = response(&output, false);
    assert_eq!(error["code"], "upload-failed");
    assert!(error["message"].as_str().unwrap().contains("302"));
    // exchange rejects extra requests while the child runs. Check the backlog too.
    mock.assert_no_connections();
}

#[test]
fn remote_errors_have_stable_exit_codes_and_redact_echoed_tokens() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::new();
    for (status, exit, family, code) in [
        (401, 4, "auth", "upload-denied"),
        (403, 4, "auth", "upload-denied"),
        (409, 5, "network", "upload-conflict"),
        (400, 3, "bundle", "invalid-setting"),
        (413, 3, "bundle", "invalid-setting"),
        (422, 3, "bundle", "invalid-setting"),
        (503, 5, "network", "upload-failed"),
        (201, 5, "network", "invalid-response"),
        (0, 5, "network", "upload-failed"), // peer disconnect
    ] {
        let body = json!({"errors": [{
            "code": "invalid-setting", "message": format!("Rejected value {TOKEN}"),
            "file": "theme.json", "line": 2, "column": 4
        }]});
        let (output, _) = mock.exchange(mock.push(&theme).arg("--json"), exit, status, body);
        let error = response(&output, false);
        assert_eq!(error["family"], family);
        assert_eq!(error["code"], code);
        if (400..500).contains(&status) {
            assert_eq!(error["message"], "Rejected value [REDACTED]");
        } else {
            assert!(!output.contains("Rejected value"));
        }
        if status == 409 {
            assert!(error["hint"].as_str().unwrap().contains("version"));
        }
        if exit == 3 {
            assert_eq!(error["file"], "theme.json");
            assert_eq!(error["line"], 2);
            assert_eq!(error["column"], 4);
        }
    }
    for status in [400, 413, 422] {
        let (output, _) = mock.exchange(mock.push(&theme).arg("--json"), 3, status, json!({}));
        assert_eq!(response(&output, false)["code"], "upload-validation");
    }
    let (output, _) = mock.exchange(&mut mock.push(&theme), 4, 403, json!({"message": TOKEN}));
    assert!(output.contains("403"));
}
