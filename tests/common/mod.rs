use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, fs};

use serde_json::Value;

pub const TOKEN: &str = "mock-redaction-value";

pub struct Theme(pub PathBuf);

impl Theme {
    pub fn empty() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = env::temp_dir();
        // The system temp directory itself can have a symlinked ancestor (e.g. /var).
        #[cfg(unix)]
        let temp = temp.canonicalize().unwrap();
        let path = temp.join(format!(
            "studio-theme-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub fn fixture(name: &str) -> Self {
        let themes: BTreeMap<String, BTreeMap<String, String>> = serde_json::from_str(
            include_str!("../../embedded/conformance/fixtures/content-v4/bundles.json"),
        )
        .unwrap();
        let theme = Self::empty();
        for (path, text) in &themes[name] {
            theme.write(path, text);
        }
        theme
    }

    pub fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }

    pub fn manifest(&self) -> Value {
        serde_json::from_slice(&fs::read(self.0.join("theme.json")).unwrap()).unwrap()
    }

    pub fn validate(&self) -> Command {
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

pub fn cli(subcommand: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_webflare-studio"));
    command.env_clear();
    // Winsock requires SystemRoot to load mswsock.dll on Windows.
    #[cfg(windows)]
    if let Some(root) = env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command.args(["theme", subcommand]);
    command
}

pub fn sources(theme: &Theme) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(&theme.0)
        .unwrap()
        .map(|file| {
            let file = file.unwrap();
            (
                file.file_name().into_string().unwrap(),
                fs::read(file.path()).unwrap(),
            )
        })
        .collect()
}

#[track_caller]
pub fn run(command: &mut Command, status: i32) -> String {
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
