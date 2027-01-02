mod common;
#[path = "common/http.rs"]
mod http;

use std::process::Command;

use common::{TOKEN, Theme, cli, run, sources};
use http::{Mock, Request, response};
use serde_json::{Value, json};

const TENANT: &str = "/api/extensions/tenants/42/themes/releases";
const SYSTEM: &str = "/api/extensions/system/themes/releases";

impl Mock {
    fn command(&self, name: &str, json: bool) -> Command {
        let mut command = cli(name);
        command
            .env("WEBFLARE_API_URL", self.url())
            .env("WEBFLARE_API_TOKEN", self.token)
            .env("WEBFLARE_TENANT_ID", "42");
        if json {
            command.arg("--json");
        }
        command
    }
}

fn check_empty(request: &Request, method: &str, path: &str) {
    assert_eq!(request.line, format!("{method} {path} HTTP/1.1"));
    assert!(request.body.is_empty());
    assert!(!request.headers.contains_key("idempotency-key"));
}

fn release(id: impl serde::Serialize, version: &str, status: &str) -> Value {
    json!({
        "id": id, "key": "garden", "version": version, "status": status,
        "deprecated": false, "schemaVersion": 2
    })
}

fn version_row(id: impl serde::Serialize) -> Value {
    let mut row = release(id, "1.0.0", "draft");
    row["activeVersion"] = Value::Null;
    row
}

fn upload() -> Value {
    json!({"release": release(73, "1.0.0", "draft"), "fallbackBlocks": ["hero"]})
}

fn promotion() -> Value {
    json!({"release": release(73, "1.0.0", "published"), "activeVersion": "1.0.0"})
}

fn incompatible() -> Value {
    json!({"errors": [{
        "family": "manifest", "code": "incompatible-settings",
        "message": format!("Incompatible setting. Bearer {TOKEN}"),
        "file": "theme.json", "line": 8, "column": 4
    }]})
}

#[test]
fn push_promotes_the_returned_release_on_creation_and_replay() {
    let mock = Mock::new();
    let theme = Theme::fixture("fallback");
    let before = sources(&theme);
    for (status, action, base) in [(201, "created", TENANT), (200, "replayed", SYSTEM)] {
        let mut promoted = promotion();
        if status == 200 {
            let dry_run = run(cli("push").arg(&theme.0).args(["--dry-run", "--json"]), 0);
            promoted["release"]["digest"] = response(&dry_run, true)["digest"].clone();
        }
        for json in [true, false] {
            let mut command = mock.command("push", json);
            command.arg(&theme.0).arg("--promote");
            if base == SYSTEM {
                command.arg("--system");
            }
            let (output, [draft, promote]) = mock.exchanges(
                &mut command,
                0,
                [(status, upload()), (200, promoted.clone())],
            );
            assert_eq!(draft.line, format!("POST {base} HTTP/1.1"));
            assert!(draft.headers.contains_key("idempotency-key"));
            let package: Value = serde_json::from_slice(&draft.body).unwrap();
            check_empty(&promote, "POST", &format!("{base}/73/promote"));
            if json {
                let data = response(&output, true);
                assert_eq!(data["status"], action);
                assert_eq!(data["release"], promoted["release"]);
                assert_eq!(data["activeVersion"], theme.manifest()["version"]);
                assert_eq!(data["digest"], package["digest"]);
                assert_eq!(data["fallbackBlocks"], upload()["fallbackBlocks"]);
            } else {
                for part in ["73", action, "promoted", "garden", "1.0.0", "hero"] {
                    assert!(output.contains(part), "{output}");
                }
            }
        }
    }
    assert_eq!(sources(&theme), before);
}

#[test]
fn push_promotes_a_decimal_string_release_id() {
    let mock = Mock::new();
    let theme = Theme::fixture("fallback");
    let mut draft = upload();
    draft["release"]["id"] = json!("42");
    let mut promoted = promotion();
    promoted["release"]["id"] = json!("42");
    let (output, [_, promote]) = mock.exchanges(
        mock.command("push", true).arg(&theme.0).arg("--promote"),
        0,
        [(201, draft), (200, promoted)],
    );
    check_empty(&promote, "POST", &format!("{TENANT}/42/promote"));
    assert_eq!(response(&output, true)["release"]["id"], 42);
}

#[test]
fn push_requires_matching_metadata_even_when_promotion_returns_the_stored_id() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::new();
    for (field, value) in [
        ("key", json!("another-theme")),
        ("version", json!("2.0.0")),
        ("digest", json!("0".repeat(64))),
        ("digest", Value::Null),
    ] {
        let mut body = promotion();
        body["release"][field] = value;
        let (output, [_, promote]) = mock.exchanges(
            mock.command("push", true).arg(&theme.0).arg("--promote"),
            5,
            [(201, upload()), (200, body)],
        );
        check_empty(&promote, "POST", &format!("{TENANT}/73/promote"));
        let error = response(&output, false);
        assert_eq!(error["family"], "network");
        assert_eq!(error["code"], "invalid-response");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("Draft release 73 was stored")
        );
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("promotion status is unconfirmed")
        );
        assert!(
            error["hint"]
                .as_str()
                .unwrap()
                .contains("webflare-studio theme versions --tenant 42")
        );
    }
}

#[test]
fn push_inspects_unconfirmed_promotion_before_retrying() {
    let theme = Theme::fixture("fallback");
    let mock = Mock::new();
    let mut wrong_id = promotion();
    wrong_id["release"]["id"] = json!(74);
    for (status, body, code, scope) in [
        (0, Value::Null, "request-failed", "--system"),
        (408, Value::Null, "request-failed", "--tenant 42"),
        (200, wrong_id, "invalid-response", "--tenant 42"),
    ] {
        for json in [true, false] {
            let mut command = mock.command("push", json);
            command
                .arg(&theme.0)
                .arg("--promote")
                .args(scope.split_whitespace());
            let (output, _) =
                mock.exchanges(&mut command, 5, [(201, upload()), (status, body.clone())]);
            assert!(output.contains("Draft release 73 was stored"), "{output}");
            assert!(
                output.contains("promotion status is unconfirmed"),
                "{output}"
            );
            assert!(!output.contains("promotion failed"));
            assert!(output.contains("before retrying"));
            assert!(output.contains(&format!("webflare-studio theme versions {scope}")));
            assert!(!output.contains("webflare-studio theme promote"));
            if json {
                assert_eq!(response(&output, false)["code"], code);
            }
        }
    }
}

#[test]
fn push_promotion_failures_keep_the_cause_and_identify_the_stored_draft() {
    let theme = Theme::fixture("fallback");
    // A locally valid package can still be incompatible with the active version.
    run(&mut theme.validate(), 0);
    let mock = Mock::new();
    for (status, exit, cause, hint, scope, base) in [
        (422, 3, incompatible(), "--previous", "--tenant 42", TENANT),
        (400, 5, json!({}), "API URL", "--tenant 42", TENANT),
        (
            403,
            4,
            json!({"message": TOKEN}),
            "publisher",
            "--system",
            SYSTEM,
        ),
    ] {
        for json in [true, false] {
            let mut command = mock.command("push", json);
            command
                .arg(&theme.0)
                .arg("--promote")
                .args(scope.split_whitespace());
            let (output, [_, promote]) = mock.exchanges(
                &mut command,
                exit,
                [(201, upload()), (status, cause.clone())],
            );
            check_empty(&promote, "POST", &format!("{base}/73/promote"));
            let retry = format!("webflare-studio theme promote --release 73 {scope}");
            for part in [
                "Draft release 73",
                "stored",
                "promotion failed",
                hint,
                &retry,
            ] {
                assert!(output.contains(part), "{output}");
            }
            if json {
                let error = response(&output, false);
                assert!(error["hint"].as_str().unwrap().contains(&retry));
                if status == 422 {
                    check_incompatible(&error);
                } else if status == 403 {
                    assert_eq!(error["code"], "forbidden");
                } else {
                    assert_eq!(error["code"], "request-failed");
                }
            } else if status == 422 {
                let mut lines = output.lines();
                assert!(
                    lines
                        .next()
                        .unwrap()
                        .ends_with("[manifest/incompatible-settings]")
                );
                assert_eq!(
                    lines.next().unwrap(),
                    "hint: Check settings compatibility with webflare-studio theme validate \
                     --previous <PATH>. Fix validation errors and upload a new version \
                     for changed files. To retry promotion, run webflare-studio theme promote \
                     --release 73 --tenant 42"
                );
                assert_eq!(lines.next(), None);
            }
        }
    }
}

#[test]
fn push_never_promotes_an_unsafe_upload_id_or_a_dry_run() {
    let mock = Mock::new();
    let theme = Theme::fixture("fallback");
    let mut command = mock.command("push", true);
    command.arg(&theme.0).arg("--promote");
    for id in [json!(0), json!("042"), json!("../2"), json!(TOKEN)] {
        let mut body = upload();
        body["release"]["id"] = id;
        let (output, _) = mock.exchange(&mut command, 5, 201, body);
        assert_eq!(response(&output, false)["code"], "invalid-response");
    }
    run(
        command.arg("--dry-run").env("WEBFLARE_API_URL", "invalid"),
        0,
    );
    mock.assert_no_connections();
}

#[test]
fn versions_lists_one_page_at_a_time_and_encodes_filters() {
    let mock = Mock::new();
    let page = json!({
        "releases": [{
            "id": 73, "key": "garden", "name": "Garden", "version": "1.0.0",
            "status": "draft", "deprecated": false, "digest": "abc",
            "schemaVersion": 2, "activeVersion": "0.9.0", "fallbacks": ["hero"],
            "createdAt": "2026-01-02T03:04:05Z"
        }],
        "nextCursor": 73
    });
    let last = json!({
        "releases": [{
            "id": 21, "key": "garden", "version": "0.9.0", "deprecated": false,
            "schemaVersion": 2, "activeVersion": null, "publishedAt": "2025-12-01T08:00:00Z"
        }],
        "nextCursor": null
    });
    for json in [true, false] {
        let mut command = mock.command("versions", json);
        command
            .env("WEBFLARE_TENANT_ID", "7")
            .args(["--tenant", "42", "--theme", "garden", "--limit", "1"]);
        let (output, request) = mock.exchange(&mut command, 0, 200, page.clone());
        check_empty(&request, "GET", &format!("{TENANT}?key=garden&limit=1"));
        if json {
            assert_eq!(response(&output, true), page);
        } else {
            for part in ["garden", "1.0.0", "draft", "0.9.0", "--cursor 73"] {
                assert!(output.contains(part), "{output}");
            }
        }
        let (output, request) =
            mock.exchange(command.args(["--cursor", "73"]), 0, 200, last.clone());
        check_empty(
            &request,
            "GET",
            &format!("{TENANT}?key=garden&limit=1&cursor=73"),
        );
        if json {
            assert_eq!(response(&output, true), last);
        } else {
            assert!(output.contains("0.9.0") && !output.contains("--cursor"));
        }

        let (output, request) = mock.exchange(
            mock.command("versions", json)
                .env("WEBFLARE_API_URL", format!("{}/studio/", mock.url()))
                .args([
                    "--system", "--theme", "a &b", "--limit", "100", "--cursor", "99",
                ]),
            0,
            200,
            json!({"releases": [], "nextCursor": null}),
        );
        check_empty(
            &request,
            "GET",
            &format!("/studio{SYSTEM}?key=a%20%26b&limit=100&cursor=99"),
        );
        if !json {
            assert!(output.contains("No releases"));
        }
    }
}

#[test]
fn versions_normalizes_decimal_string_ids_and_accepts_both_cursor_formats() {
    let mock = Mock::new();
    for (id, cursor) in [
        (42, json!(42)),
        (42, json!("42")),
        (u64::MAX, json!(u64::MAX.to_string())),
    ] {
        let (output, _) = mock.exchange(
            &mut mock.command("versions", true),
            0,
            200,
            json!({"releases": [version_row(id.to_string())], "nextCursor": cursor}),
        );
        let page = response(&output, true);
        assert_eq!(page["releases"][0]["id"], id);
        assert_eq!(page["nextCursor"], id);
    }
}

#[test]
fn versions_rejects_malformed_release_ids_and_cursors() {
    let mock = Mock::new();
    for invalid in [
        json!(0),
        json!(-1),
        json!(1.5),
        json!("0"),
        json!("abc"),
        json!("-1"),
        json!(""),
        json!("01"),
        json!("+1"),
        json!(" 1"),
        json!("1 "),
        json!("1.0"),
        json!("18446744073709551616"),
    ] {
        for page in [
            json!({"releases": [version_row(&invalid)], "nextCursor": null}),
            json!({"releases": [], "nextCursor": invalid}),
        ] {
            let (output, _) = mock.exchange(&mut mock.command("versions", true), 5, 200, page);
            assert_eq!(response(&output, false)["code"], "invalid-response");
        }
    }
}

#[test]
fn preview_is_single_use_and_scoped_to_the_explicit_staging_tenant() {
    let mock = Mock::new();
    for (system, path, host) in [
        (
            false,
            format!("{TENANT}/73/preview"),
            "https://example.com".to_owned(),
        ),
        (true, format!("{SYSTEM}/73/preview/42"), mock.url()),
    ] {
        for json in [true, false] {
            let mut command = mock.command("preview", json);
            command
                .env("WEBFLARE_TENANT_ID", "7")
                .args(["--release", "73", "--tenant", "42"]);
            if system {
                command.arg("--system");
            }
            let url = format!("{host}/api/preview?releaseID=73&code=sample");
            let (output, request) = mock.exchange(&mut command, 0, 201, json!({"url": url}));
            check_empty(&request, "POST", &path);
            if json {
                assert_eq!(response(&output, true), json!({"url": url}));
            } else {
                for part in [
                    &url,
                    "single-use",
                    "60 seconds",
                    "15-minute preview session",
                ] {
                    assert!(output.contains(part), "{output}");
                }
            }
        }
    }
    let error = run(
        mock.command("preview", true)
            .args(["--release", "73", "--system"]),
        2,
    );
    assert!(error.contains("--tenant"));
    mock.assert_no_connections();
}

#[test]
fn transitions_include_any_earlier_published_rollback_target() {
    let mock = Mock::new();
    let rollback = json!({"release": release(21, "0.8.0", "published"), "activeVersion": "0.8.0"});
    let mut deprecated = release(52, "0.9.0", "published");
    deprecated["deprecated"] = json!(true);
    let deprecation = json!({"release": deprecated, "activeVersion": null});
    for base in [TENANT, SYSTEM] {
        for json in [true, false] {
            for (name, id, verb, body) in [
                ("promote", "73", "Promoted", promotion()),
                ("rollback", "21", "Rolled back", rollback.clone()),
                ("deprecate", "52", "Deprecated", deprecation.clone()),
            ] {
                let mut command = mock.command(name, json);
                command.args(["--release", id]);
                if base == SYSTEM {
                    command.arg("--system");
                } else {
                    command.args(["--tenant", "42"]);
                }
                let (output, request) = mock.exchange(&mut command, 0, 200, body.clone());
                check_empty(&request, "POST", &format!("{base}/{id}/{name}"));
                if json {
                    assert_eq!(response(&output, true), body);
                } else {
                    for part in [
                        verb,
                        id,
                        "garden",
                        "Active version",
                        body["activeVersion"].as_str().unwrap_or("none"),
                    ] {
                        assert!(output.contains(part), "{output}");
                    }
                }
            }
        }
    }
}

#[test]
fn transitions_accept_decimal_string_release_ids() {
    let mock = Mock::new();
    let mut body = promotion();
    body["release"]["id"] = json!("42");
    for name in ["promote", "rollback", "deprecate"] {
        let (output, request) = mock.exchange(
            mock.command(name, true).args(["--release", "42"]),
            0,
            200,
            body.clone(),
        );
        check_empty(&request, "POST", &format!("{TENANT}/42/{name}"));
        assert_eq!(response(&output, true)["release"]["id"], 42);
    }
}

fn check_incompatible(error: &Value) {
    assert_eq!(error["family"], "manifest");
    assert_eq!(error["code"], "incompatible-settings");
    assert_eq!(error["file"], "theme.json");
    assert_eq!(error["line"], 8);
    assert_eq!(error["column"], 4);
    assert!(error["message"].as_str().unwrap().contains("[REDACTED]"));
    assert!(error["hint"].as_str().unwrap().contains("--previous"));
}

#[test]
fn validation_diagnostics_retain_the_server_code_and_location() {
    let mock = Mock::new();
    for json in [true, false] {
        let (output, _) = mock.exchange(
            mock.command("promote", json).args(["--release", "73"]),
            3,
            422,
            incompatible(),
        );
        if json {
            check_incompatible(&response(&output, false));
        } else {
            for part in [
                "manifest/incompatible-settings",
                "theme.json:8:4",
                "--previous",
            ] {
                assert!(output.contains(part), "{output}");
            }
        }
    }
    let body = json!({"errors": [{"code": "invalid-setting", "message": TOKEN, "file": TOKEN}]});
    let (output, _) = mock.exchange(
        mock.command("rollback", true).args(["--release", "21"]),
        3,
        422,
        body,
    );
    let error = response(&output, false);
    assert_eq!(error["code"], "invalid-setting");
    assert_eq!(error["file"], "[REDACTED]");

    let (output, _) = mock.exchange(
        mock.command("promote", true).args(["--release", "73"]),
        3,
        422,
        json!({}),
    );
    assert_eq!(response(&output, false)["code"], "release-validation");
}

#[test]
fn client_errors_show_the_first_studio_message_in_both_formats() {
    let mock = Mock::new();
    for (status, exit, code) in [
        (403, 4, "forbidden"),
        (404, 5, "not-found"),
        (409, 5, "conflict"),
        (422, 3, "release-validation"),
        (429, 5, "request-failed"),
    ] {
        for json in [true, false] {
            let (output, _) = mock.exchange(
                mock.command("promote", json).args(["--release", "73"]),
                exit,
                status,
                json!({"errors":[
                    {"message":format!("Rejected request for {TOKEN}")},
                    {"message":"Second error."}
                ]}),
            );
            assert!(!output.contains("Second error."));
            if json {
                let error = response(&output, false);
                assert_eq!(error["message"], "Rejected request for [REDACTED]");
                assert_eq!(error["code"], code);
            } else {
                assert!(output.contains("error: Rejected request for [REDACTED]"));
            }
        }
    }
}

#[test]
fn auth_and_transition_errors_have_actionable_hints() {
    let mock = Mock::new();
    for (name, status, exit, family, code, hints) in [
        (
            "versions",
            401,
            4,
            "auth",
            "unauthorized",
            &["WEBFLARE_API_TOKEN", "publisher secret"][..],
        ),
        (
            "promote",
            403,
            4,
            "auth",
            "forbidden",
            &["Growth", "Enterprise", "publisher"],
        ),
        (
            "preview",
            404,
            5,
            "network",
            "not-found",
            &["release ID", "draft", "expired", "staging host"],
        ),
        (
            "rollback",
            409,
            5,
            "network",
            "conflict",
            &["transition", "deprecated"],
        ),
    ] {
        let mut command = mock.command(name, true);
        command.args(["--tenant", "42"]);
        if name != "versions" {
            command.args(["--release", "73"]);
        }
        let (output, _) = mock.exchange(&mut command, exit, status, json!({"message": TOKEN}));
        let error = response(&output, false);
        assert_eq!(error["family"], family);
        assert_eq!(error["code"], code);
        for hint in hints {
            assert!(error["hint"].as_str().unwrap().contains(hint), "{error}");
        }
    }
}

#[test]
fn list_retries_transient_failures_only_twice() {
    let mock = Mock::new();
    let mut command = mock.command("versions", true);
    command.args(["--theme", "garden"]);
    let page = json!({"releases": [], "nextCursor": null});
    for first in [503, 0] {
        let (output, requests) = mock.exchanges(
            &mut command,
            0,
            [(first, json!({"message": TOKEN})), (200, page.clone())],
        );
        assert_eq!(response(&output, true), page);
        for request in requests {
            check_empty(&request, "GET", &format!("{TENANT}?key=garden"));
        }
    }
    let (output, _) = mock.exchanges(
        &mut command,
        5,
        [(503, Value::Null), (503, Value::Null), (503, Value::Null)],
    );
    let error = response(&output, false);
    assert_eq!(error["family"], "network");
    assert!(error["message"].as_str().unwrap().contains("503"));
    assert!(error["hint"].as_str().unwrap().contains("retry"));
}

#[test]
fn no_redirects_or_automatic_post_retries() {
    let mock = Mock::new();
    for name in ["versions", "preview", "promote", "rollback", "deprecate"] {
        let mut command = mock.command(name, true);
        command.args(["--tenant", "42"]);
        if name != "versions" {
            command.args(["--release", "73"]);
        }
        for status in [302, 503, 0] {
            if name == "versions" && status != 302 {
                continue;
            }
            let (output, _) = mock.exchange(&mut command, 5, status, json!({"message": TOKEN}));
            let error = response(&output, false);
            assert_eq!(error["family"], "network");
            if status == 302 {
                assert!(error["message"].as_str().unwrap().contains("302"));
            } else {
                assert!(error["hint"].as_str().unwrap().contains("retry"));
            }
        }
    }
}

#[test]
fn mismatched_ids_and_unsafe_preview_urls_are_rejected() {
    let mock = Mock::new();
    for name in ["promote", "rollback", "deprecate"] {
        let (output, _) = mock.exchange(
            mock.command(name, true).args(["--release", "74"]),
            5,
            200,
            promotion(),
        );
        let error = response(&output, false);
        assert_eq!(error["family"], "network");
        assert_eq!(error["code"], "invalid-response");
    }
    for url in [
        "invalid",
        "http://example.com/api/preview",
        "http://localhost.example.com/",
        "https://",
        "https://user@example.com/",
        "https://example.com/?code=%GG",
        "https://example.com/\nunsafe",
        &format!("https://example.com/api/preview?releaseID=73&code={TOKEN}"),
        &format!("https://example.com/?code={}", TOKEN.replace('-', "%2D")),
    ] {
        let (output, _) = mock.exchange(
            mock.command("preview", true)
                .args(["--tenant", "42", "--release", "73"]),
            5,
            201,
            json!({"url": url}),
        );
        assert_eq!(response(&output, false)["code"], "invalid-response");
        assert!(!output.contains("example.com"));
    }
}

#[test]
fn unexpected_success_statuses_and_incomplete_responses_are_rejected() {
    let mock = Mock::new();
    for (name, status, body) in [
        (
            "preview",
            200,
            json!({"url": "https://example.com/api/preview?releaseID=73&code=sample"}),
        ),
        ("promote", 201, promotion()),
        ("promote", 200, json!({"release": promotion()["release"]})),
        ("versions", 201, json!({"releases": [], "nextCursor": null})),
        ("versions", 200, json!({"releases": []})),
        (
            "versions",
            200,
            json!({"releases": [], "nextCursor": TOKEN}),
        ),
    ] {
        let mut command = mock.command(name, true);
        command.args(["--tenant", "42"]);
        if name != "versions" {
            command.args(["--release", "73"]);
        }
        let (output, _) = mock.exchange(&mut command, 5, status, body);
        assert_eq!(response(&output, false)["code"], "invalid-response");
    }
}

#[test]
fn echoed_credentials_are_redacted_from_release_metadata() {
    let mock = Mock::new();
    let mut body = promotion();
    body["activeVersion"] = json!(TOKEN);
    body["release"]["key"] = json!(TOKEN);
    body["release"]["name"] = json!(TOKEN);
    body["release"]["fallbacks"] = json!([{(TOKEN): TOKEN}]);
    for json in [true, false] {
        let (output, _) = mock.exchange(
            mock.command("promote", json).args(["--release", "73"]),
            0,
            200,
            body.clone(),
        );
        assert!(output.contains("[REDACTED]"));
        let mut row = body["release"].clone();
        row["activeVersion"] = json!(TOKEN);
        let (output, _) = mock.exchange(
            &mut mock.command("versions", json),
            0,
            200,
            json!({"releases": [row], "nextCursor": null}),
        );
        assert!(output.contains("[REDACTED]"));
    }
}

#[test]
fn numeric_credentials_in_release_responses_are_rejected_before_output() {
    let mock = Mock::with_token("987654321");
    let token = mock.token.parse::<u64>().unwrap();
    let mut nested = promotion();
    nested["release"]["fallbacks"] = json!([{"count": token}]);
    let mut validation = incompatible();
    validation["errors"][0]["message"] = json!("Incompatible setting.");
    validation["errors"][0]["line"] = json!(token);
    for json in [true, false] {
        for (name, status, body) in [
            (
                "versions",
                200,
                json!({"releases": [version_row(token)], "nextCursor": null}),
            ),
            (
                "versions",
                200,
                json!({"releases": [], "nextCursor": token}),
            ),
            (
                "versions",
                200,
                json!({"releases": [version_row(mock.token)], "nextCursor": null}),
            ),
            (
                "versions",
                200,
                json!({"releases": [], "nextCursor": mock.token}),
            ),
            ("promote", 200, nested.clone()),
            ("promote", 422, validation.clone()),
        ] {
            let mut command = mock.command(name, json);
            if name == "promote" {
                command.args(["--release", "73"]);
            }
            let (output, _) = mock.exchange(&mut command, 5, status, body);
            if json {
                let error = response(&output, false);
                assert_eq!(error["family"], "network");
                assert_eq!(error["code"], "invalid-response");
            } else {
                assert!(output.contains("Invalid Studio release response."));
            }
        }
        mock.exchange(
            mock.command("promote", json).args(["--release", "73"]),
            0,
            200,
            promotion(),
        );
    }
}

#[test]
fn tenant_ids_must_be_positive_u64s_before_connecting() {
    let mock = Mock::new();
    for id in ["0", "-1", "1.5", "abc", "18446744073709551616", "../system"] {
        for name in ["versions", "preview", "promote", "rollback", "deprecate"] {
            let mut command = mock.command(name, true);
            if name != "versions" {
                command.args(["--release", "73"]);
            }
            let (output, []) = mock.exchanges(command.args(["--tenant", id]), 2, []);
            assert_eq!(response(&output, false)["code"], "invalid-arguments");
        }
        let (output, []) = mock.exchanges(
            mock.command("versions", true).env("WEBFLARE_TENANT_ID", id),
            4,
            [],
        );
        assert_eq!(response(&output, false)["code"], "invalid-tenant");
    }
    mock.assert_no_connections();
}

#[test]
fn largest_tenant_id_is_accepted_from_either_source() {
    let mock = Mock::new();
    let id = u64::MAX.to_string();
    for flag in [true, false] {
        let mut command = mock.command("versions", true);
        if flag {
            command
                .env("WEBFLARE_TENANT_ID", "invalid")
                .args(["--tenant", &id]);
        } else {
            command.env("WEBFLARE_TENANT_ID", &id);
        }
        let (_, request) = mock.exchange(
            &mut command,
            0,
            200,
            json!({"releases": [], "nextCursor": null}),
        );
        check_empty(
            &request,
            "GET",
            &format!("/api/extensions/tenants/{id}/themes/releases"),
        );
    }
}

#[test]
fn missing_tenant_and_nonlocal_http_fail_before_connecting() {
    let mock = Mock::new();
    for name in ["versions", "preview", "promote", "rollback", "deprecate"] {
        let mut command = mock.command(name, true);
        if name != "versions" {
            command.args(["--release", "73"]);
        }
        let error = run(
            command.args(["--tenant", "42", "--api-url", "http://example.com"]),
            4,
        );
        assert_eq!(response(&error, false)["code"], "invalid-api-url");
    }
    let error = run(
        mock.command("versions", true)
            .env_remove("WEBFLARE_TENANT_ID"),
        4,
    );
    assert_eq!(response(&error, false)["code"], "invalid-tenant");
    mock.assert_no_connections();
}

#[cfg(windows)]
#[test]
fn cleared_test_environment_keeps_system_root_for_winsock() {
    let root = std::env::var_os("SystemRoot").unwrap();
    assert!(cli("versions").get_envs().any(|(key, value)| {
        key.eq_ignore_ascii_case("SystemRoot") && value == Some(root.as_os_str())
    }));
}
