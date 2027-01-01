#[path = "common/http.rs"]
mod http;

use http::Mock;
use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

use serde_json::{Value, json};
use webflare_studio::renderer::artifact::CONFORMANCE_DIGEST;

const URL: &str = "https://example.com/api";
const TOKEN: &str = "redaction-test-value";
const OFFLINE_THEMES: &[&[&str]] = &[
    &["theme", "init"],
    &["theme", "validate"],
    &["theme", "types"],
    &["theme", "schema"],
    &["theme", "dev"],
];
const REMOTE_THEMES: &[&[&str]] = &[
    &["theme", "versions"],
    &["theme", "preview", "--release", "1", "--tenant", "42"],
    &["theme", "promote", "--release", "1"],
    &["theme", "rollback", "--release", "1"],
    &["theme", "deprecate", "--release", "1"],
];

fn cli(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_webflare-studio"));
    command.env_clear();
    #[cfg(windows)]
    if let Some(root) = env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command.args(args);
    command
}

// Every invocation checks both streams, including tests for help and parse errors.
#[track_caller]
fn run(command: &mut Command, status: i32) -> String {
    let output = command.output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        !stdout.contains(TOKEN) && !stderr.contains(TOKEN),
        "token leaked"
    );
    assert_eq!(output.status.code(), Some(status), "{stdout}{stderr}");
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
    let output = run(command, status);
    let response: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(response["schemaVersion"], 1);
    assert_eq!(response["ok"], status == 0);
    if status == 0 {
        assert!(response.get("error").is_none());
        response["data"].clone()
    } else {
        assert!(response.get("data").is_none());
        let error = &response["error"];
        for key in ["family", "code", "message"] {
            assert!(
                error[key].as_str().is_some_and(|s| !s.is_empty()),
                "{error}"
            );
        }
        error.clone()
    }
}

#[test]
fn help_and_version_are_available_without_configuration() {
    let help = run(
        cli(&["--help"]).env("WEBFLARE_API_TOKEN", TOKEN).env(
            "WEBFLARE_API_URL",
            format!("https://example.com?key={TOKEN}"),
        ),
        0,
    );
    for text in [
        "Usage: webflare-studio ",
        "info",
        "theme",
        "--json",
        "--api-url <URL>",
        "--token <TOKEN>",
        "WEBFLARE_API_URL",
        "WEBFLARE_API_TOKEN",
    ] {
        assert!(help.contains(text), "{text}");
    }

    let version = run(&mut cli(&["--version"]), 0);
    assert_eq!(
        version.trim(),
        concat!("webflare-studio ", env!("CARGO_PKG_VERSION"))
    );

    let theme_help = run(&mut cli(&["theme", "--help"]), 0);
    for args in OFFLINE_THEMES
        .iter()
        .chain(REMOTE_THEMES)
        .chain([&["theme", "push"].as_slice()])
    {
        let name = args[1];
        assert!(theme_help.contains(name));
        let help = run(
            cli(&["theme", name, "--help"]).env("WEBFLARE_API_TOKEN", TOKEN),
            0,
        );
        assert!(help.contains(&format!("Usage: webflare-studio theme {name}")));
        if REMOTE_THEMES.contains(args) {
            assert!(
                help.contains("--tenant <ID>") && help.contains("--system"),
                "{help}"
            );
        }
        if name == "versions" {
            for flag in ["--theme <KEY>", "--limit <LIMIT>", "--cursor <ID>"] {
                assert!(help.contains(flag), "{help}");
            }
        }
        if args.len() > 2 {
            assert!(help.contains("--release <ID>"));
        }
        if name == "init" {
            for flag in [
                "--dir <PATH>",
                "--name <NAME>",
                "--template <TEMPLATE>",
                "--no-input",
                "--force",
            ] {
                assert!(help.contains(flag), "{help}");
            }
        }
    }
    assert!(
        response(&mut cli(&["--json", "--help"]), 0)
            .as_str()
            .unwrap()
            .contains("Usage:")
    );
    assert_eq!(
        response(&mut cli(&["--version", "--json"]), 0),
        version.trim()
    );
}

#[test]
fn json_help_is_consistent_for_flags_and_help_subcommands() {
    let help = run(&mut cli(&["theme", "push", "--help"]), 0);
    for args in [
        ["help", "theme", "push", "--json"],
        ["theme", "help", "push", "--json"],
        ["--json", "help", "theme", "push"],
        ["theme", "push", "--help", "--json"],
    ] {
        assert_eq!(response(&mut cli(&args), 0), help.trim_end(), "{args:?}");
    }

    let human = run(&mut cli(&["theme", "push", "--help", "--", "--json"]), 0);
    assert_eq!(human, help);
    for args in [
        ["help", "theme", "push", "--", "--json"],
        ["theme", "help", "push", "--", "--json"],
    ] {
        assert!(run(&mut cli(&args), 2).starts_with("error:"));
    }
}

#[test]
fn info_reports_the_same_contracts_in_both_formats() {
    let output = run(&mut cli(&["info"]), 0);
    assert_eq!(
        output.lines().collect::<Vec<_>>(),
        [
            concat!("webflare-studio ", env!("CARGO_PKG_VERSION")),
            "Theme API v1",
            "Liquid contract v1",
            "Content API v4",
            "Manifest v1",
            "Renderer v1",
            &format!("Conformance digest {CONFORMANCE_DIGEST}"),
        ]
    );

    let expected = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "themeApiVersion": 1,
        "liquidContractVersion": 1,
        "contentApiVersion": 4,
        "manifestVersion": 1,
        "rendererVersion": 1,
        "conformanceDigest": CONFORMANCE_DIGEST,
    });
    assert_eq!(response(&mut cli(&["info", "--json"]), 0), expected);
    assert_eq!(response(&mut cli(&["--json", "info"]), 0), expected);
}

#[test]
fn usage_errors_are_readable_or_json_even_when_json_follows_the_error() {
    for (args, detail) in [
        (&["--unknown"][..], "--unknown"),
        (&["theme", "preview"], "--release"),
        (&["theme", "preview", "--release", "1"], "--tenant"),
        (
            &["theme", "preview", "--release", "1", "--system"],
            "--tenant",
        ),
        (&["theme", "versions", "--limit", "0"], "--limit"),
        (&["theme", "versions", "--limit", "101"], "--limit"),
        (&["theme", "versions", "--cursor", "0"], "--cursor"),
        (
            &["theme", "versions", "--tenant", "42", "--system"],
            "--tenant",
        ),
        (&["theme", "promote", "--release", "0"], "--release"),
        (&["theme", "rollback", "--release", "1/2"], "--release"),
        (
            &[
                "theme",
                "deprecate",
                "--release",
                "2",
                "--tenant",
                "42",
                "--system",
            ],
            "--tenant",
        ),
        (&["theme", "push", "--promote", "--draft"], "--draft"),
        (&["theme", "preview", "--release="], "--release"),
        (&["theme", "promote"], "--release"),
        (&["theme", "rollback"], "--release"),
        (&["theme", "deprecate"], "--release"),
        (&["theme", "dev", "--port", "65536"], "--port"),
        (&["theme", "dev", "--locale", "fr"], "--locale"),
        (&["theme", "dev", "--mode", "auto"], "--mode"),
        (&["theme", "dev", "--host", "0.0.0.0"], "--host"),
        (&["theme", "dev", "--host", "example.com"], "--host"),
        (&["theme", "push", "--tenant", "42", "--system"], "--tenant"),
        (
            &["theme", "push", "--idempotency-key="],
            "--idempotency-key",
        ),
        (
            &["theme", "push", "--idempotency-key", "  "],
            "--idempotency-key",
        ),
        (
            &["theme", "push", "--idempotency-key", " leading"],
            "--idempotency-key",
        ),
        (
            &["theme", "push", "--idempotency-key", "trailing "],
            "--idempotency-key",
        ),
        (
            &["theme", "push", "--idempotency-key=key\u{a0}"],
            "--idempotency-key",
        ),
        (&["theme", "types", "--out"], "--out"),
        (&["theme"], "Usage:"),
    ] {
        let human = run(&mut cli(args), 2);
        assert!(human.contains(detail), "{human}");
        let error = response(cli(args).arg("--json"), 2);
        assert_eq!(error["family"], "cli");
        assert_eq!(error["code"], "invalid-arguments");
        assert!(error["message"].as_str().unwrap().contains(detail));
    }
    assert_eq!(
        response(&mut cli(&["--json", "--unknown"]), 2)["family"],
        "cli"
    );
    // After the option terminator --json is a literal path.
    let dir = TestDir::new("literal-flag");
    let error = run(
        cli(&["theme", "validate", "--", "--json"]).current_dir(&dir.0),
        3,
    );
    assert!(
        error.starts_with("error:") && error.contains("--json"),
        "{error}"
    );
}

#[test]
fn token_values_are_absent_from_usage_errors() {
    for args in [
        &["--token", TOKEN, "--unknown"][..],
        &["theme", "push", "--token", &format!("--{TOKEN}")],
        &["help", &format!("--token={TOKEN}")],
    ] {
        assert!(run(&mut cli(args), 2).starts_with("error:"));
        assert_eq!(response(cli(&["--json"]).args(args), 2)["family"], "cli");
    }
}

#[test]
fn url_credentials_and_query_parameters_are_absent_from_usage_errors() {
    for url in [
        "https://user:secret@example.com",
        "https://example.com/api?access_token=query-secret",
    ] {
        for args in [
            &["help", &format!("--api-url={url}")][..],
            &["theme", "push", "--api-url", &format!("--{url}")],
            &["help", "--api-url", url],
        ] {
            let human = run(&mut cli(args), 2);
            assert!(human.starts_with("error:"));
            let error = response(cli(args).arg("--json"), 2);
            assert_eq!(error["code"], "invalid-arguments");
            for output in [human, error.to_string()] {
                assert!(!output.contains("secret"));
                assert!(!output.contains("example.com"));
            }
        }
    }
}

#[test]
fn offline_commands_ignore_remote_settings() {
    let dir = TestDir::new("offline");
    for args in OFFLINE_THEMES.iter().chain([&["info"].as_slice()]) {
        let mut command = cli(args);
        let status = match *args {
            ["info"] | ["theme", "init" | "schema"] => 0,
            ["theme", "dev"] => {
                command.arg("missing-theme");
                3
            }
            ["theme", "validate" | "types"] => 3,
            _ => panic!("unexpected offline command: {args:?}"),
        };
        run(
            command
                .current_dir(&dir.0)
                .arg("--json")
                .env("WEBFLARE_CONFIG", "missing-config.json")
                .env("WEBFLARE_API_URL", "invalid")
                .env("WEBFLARE_API_TOKEN", " "),
            status,
        );
    }
    assert!(dir.0.join("starter/theme.json").is_file());
}

#[test]
fn versions_accepts_a_theme_key() {
    let error = response(
        &mut cli(&["theme", "versions", "--theme", "example", "--json"]),
        4,
    );
    assert_eq!(error["family"], "config");
}

#[test]
fn push_help_includes_promotion() {
    let help = run(&mut cli(&["theme", "push", "--help"]), 0);
    for flag in [
        "--tenant <ID>",
        "--system",
        "--draft",
        "--promote",
        "--dry-run",
        "--idempotency-key <KEY>",
    ] {
        assert!(help.contains(flag), "{help}");
    }
}

#[test]
fn remote_commands_require_valid_configuration() {
    for &args in REMOTE_THEMES {
        for url in [None, Some("ftp://example.com")] {
            let mut command = cli(args);
            if let Some(url) = url {
                command
                    .env("WEBFLARE_API_URL", url)
                    .env("WEBFLARE_API_TOKEN", TOKEN);
            }
            let error = response(command.arg("--json"), 4);
            assert_eq!(error["family"], "config");
            assert!(error["hint"].as_str().unwrap().contains("WEBFLARE_API_URL"));
        }
        let error = response(cli(args).args(["--api-url", URL, "--json"]), 4);
        assert_eq!(error["family"], "auth");
        assert!(
            error["hint"]
                .as_str()
                .unwrap()
                .contains("WEBFLARE_API_TOKEN")
        );
    }
}

// A successful request proves both settings were resolved. Keep positive
// configuration tests on the same loopback mock used by the lifecycle tests.
fn assert_versions(mock: &Mock, command: &mut Command) {
    let page = json!({"releases": [], "nextCursor": null});
    let (output, request) = mock.exchange(command.arg("--system"), 0, 200, page.clone());
    assert_eq!(
        request.line,
        "GET /api/extensions/system/themes/releases HTTP/1.1"
    );
    assert!(request.body.is_empty());
    assert!(!request.headers.contains_key("idempotency-key"));
    assert_eq!(http::response(&output, true), page);
}

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        let path = env::temp_dir().join(format!("webflare-studio-{}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn configuration_precedence_is_per_field() {
    let mock = Mock::new();
    let dir = TestDir::new("precedence");
    let path = dir.0.join("config.json");
    let versions = || {
        let mut command = cli(&["--json", "theme", "versions"]);
        command.env("WEBFLARE_CONFIG", &path);
        command
    };
    fs::write(
        &path,
        json!({"api_url": mock.url(), "token": TOKEN}).to_string(),
    )
    .unwrap();
    assert_versions(&mock, &mut versions());

    // An explicitly invalid higher-priority setting cannot fall back to the file.
    let mut command = versions();
    command.env("WEBFLARE_API_URL", "invalid");
    assert_eq!(response(&mut command, 4)["family"], "config");
    assert_versions(&mock, command.args(["--api-url", &mock.url()]));

    let mut command = versions();
    command.env("WEBFLARE_API_TOKEN", " ");
    assert_eq!(response(&mut command, 4)["family"], "auth");
    assert_versions(&mock, command.args(["--token", TOKEN]));
    assert_eq!(
        response(
            versions().env("WEBFLARE_API_TOKEN", TOKEN).arg("--token="),
            4
        )["family"],
        "auth"
    );

    fs::write(&path, json!({"apiUrl": mock.url()}).to_string()).unwrap();
    assert_versions(&mock, versions().env("WEBFLARE_API_TOKEN", TOKEN));
}

#[test]
fn config_file_errors_include_locations_without_file_contents() {
    let mock = Mock::new();
    let dir = TestDir::new("invalid");
    let path = dir.0.join("config.json");
    let mut command = cli(&["--json", "theme", "versions"]);
    command.env("WEBFLARE_CONFIG", &path);
    let missing = response(&mut command, 4);
    assert_eq!(missing["code"], "read-config");
    assert_eq!(missing["file"], json!(path));

    for contents in [
        json!([URL, TOKEN]).to_string(),
        json!({"api_url": mock.url(), "apiUrl": mock.url()}).to_string(),
        format!(r#"{{"token":"{TOKEN}","token":"{TOKEN}"}}"#),
    ] {
        fs::write(&path, contents).unwrap();
        assert_eq!(response(&mut command, 4)["code"], "invalid-config");
    }

    fs::write(&path, json!({TOKEN: "unknown field"}).to_string()).unwrap();
    let invalid = response(&mut command, 4);
    assert_eq!(invalid["code"], "invalid-config");
    assert_eq!(invalid["file"], json!(path));
    assert_eq!(invalid["line"], 1);
    assert!(invalid["column"].as_u64().unwrap() > 0);

    let human = run(cli(&["theme", "versions"]).env("WEBFLARE_CONFIG", &path), 4);
    assert!(human.contains("config.json:1:"));
    assert!(human.contains("hint:"));

    // Fully supplied settings never need to open a lower-priority config file.
    command
        .env("WEBFLARE_API_URL", mock.url())
        .arg("--token")
        .arg(TOKEN);
    assert_versions(&mock, &mut command);
}

#[test]
fn a_directory_is_not_a_config_file() {
    let dir = TestDir::new("directory");
    let error = response(
        cli(&["theme", "versions", "--json"]).env("WEBFLARE_CONFIG", &dir.0),
        4,
    );
    assert_eq!(error["code"], "invalid-config");
    assert_eq!(error["file"], json!(dir.0));
}

#[test]
fn buffered_config_parsing_preserves_line_numbers_across_reads() {
    let mock = Mock::new();
    let dir = TestDir::new("buffered");
    let path = dir.0.join("config.json");
    let mut command = cli(&["theme", "versions", "--json"]);
    command.env("WEBFLARE_CONFIG", &path);
    let padding = "\n".repeat(16 * 1024);
    let valid = json!({"api_url": mock.url(), "token": TOKEN});
    fs::write(&path, format!("{padding}{valid}")).unwrap();
    assert_versions(&mock, &mut command);

    fs::write(&path, format!(r#"{padding}{{"token":null}}"#)).unwrap();
    let error = response(&mut command, 4);
    assert_eq!(error["code"], "invalid-config");
    assert_eq!(error["line"], padding.len() + 1);
}

#[test]
fn config_fields_may_be_omitted_but_must_be_strings_when_present() {
    let mock = Mock::new();
    let dir = TestDir::new("fields");
    let path = dir.0.join("config.json");
    let mut command = cli(&["theme", "versions", "--json"]);
    command.env("WEBFLARE_CONFIG", &path);
    for contents in [
        json!({"api_url": "https://example.com", "token": null}),
        json!({"api_url": null, "token": TOKEN}),
        json!({"apiUrl": null}),
        json!({"api_url": 1}),
        json!({"token": false}),
    ] {
        fs::write(&path, contents.to_string()).unwrap();
        assert_eq!(response(&mut command, 4)["code"], "invalid-config");
    }
    fs::write(&path, json!({"token": TOKEN}).to_string()).unwrap();
    assert_versions(&mock, command.env("WEBFLARE_API_URL", mock.url()));
}

#[test]
fn default_config_is_used_only_when_present() {
    let mock = Mock::new();
    let dir = TestDir::new("default");
    let mut command = cli(&["theme", "versions", "--json"]);
    command
        .env("XDG_CONFIG_HOME", &dir.0)
        .env("APPDATA", &dir.0)
        .env("HOME", &dir.0);
    assert_eq!(response(&mut command, 4)["code"], "invalid-api-url");

    let mut root = dir.0.clone();
    if cfg!(target_os = "macos") {
        root.push("Library/Application Support");
    }
    let folder = root.join("webflare-studio");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("config.json"),
        json!({"api_url": mock.url(), "token": TOKEN}).to_string(),
    )
    .unwrap();
    assert_versions(&mock, &mut command);
}
