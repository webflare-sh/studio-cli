use std::fs;
use std::path::Path;
use std::process::Command;

#[test]
fn locked_dependencies_use_permitted_licenses_on_all_targets() {
    // Include target-specific dependencies, even those absent from the host build.
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--locked", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for package in metadata["packages"].as_array().unwrap() {
        let license = package["license"].as_str().unwrap_or_default();
        // Check the reviewed compound expressions explicitly. The last one
        // offers plain Apache-2.0 or MIT independently of the LLVM exception.
        let allowed = match license {
            "MIT/Apache-2.0"
            | "Apache-2.0 AND ISC"
            | "(MIT OR Apache-2.0) AND Unicode-3.0"
            | "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT" => true,
            _ => license.split(" OR ").all(|id| {
                matches!(
                    id,
                    "MIT"
                        | "Apache-2.0"
                        | "BSD-2-Clause"
                        | "BSD-3-Clause"
                        | "ISC"
                        | "Unlicense"
                        | "Unicode-3.0"
                )
            }),
        };
        assert!(
            allowed,
            "Unexpected license for {}: {license}",
            package["id"]
        );
    }
}

#[test]
fn ci_locks_clippy_and_tests_other_platforms_only_on_main_pushes() {
    // Cargo omits GitHub workflows from published packages.
    if !Path::new(".github").is_dir() {
        return;
    }
    let workflow = fs::read_to_string(".github/workflows/ci.yml").unwrap();
    let (check, cross) = workflow.split_once("  cross-build:").unwrap();
    let has_line = |job: &str, expected: &str| job.lines().any(|line| line.trim() == expected);
    assert!(has_line(
        check,
        "- run: cargo clippy --locked --all-targets -- -D warnings"
    ));
    assert!(has_line(
        cross,
        "if: github.event_name == 'push' && github.ref == 'refs/heads/main'"
    ));
    assert!(has_line(cross, "os: [macos-latest, windows-latest]"));
    assert!(has_line(cross, "- run: cargo test --locked"));
}

#[test]
fn clap_is_built_without_environment_support() {
    let output = Command::new(env!("CARGO"))
        .args([
            "tree", "--frozen", "-p", "clap", "--depth", "0", "--format", "{f}",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let features = String::from_utf8(output.stdout).unwrap();
    assert!(!features.trim().split(',').any(|feature| feature == "env"));
}
