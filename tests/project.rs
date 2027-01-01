use std::fs;
use std::path::Path;
use std::process::Command;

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
