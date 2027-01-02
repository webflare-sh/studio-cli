use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal, Write};
use std::path::{Component, Path, PathBuf};
use std::{fmt, fs};

use serde::Serialize;

use crate::{CliError, diagnostics::Family, scaffold};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Init {
    dir: String,
    template: String,
    key: String,
    name: String,
    version: String,
    files_count: usize,
    snapshot_digest: &'static str,
}

impl fmt::Display for Init {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Initialized {} ({}) {} in {} ({} files)",
            self.name, self.key, self.version, self.dir, self.files_count
        )
    }
}

pub(crate) fn init(
    dir: Option<PathBuf>,
    name: Option<String>,
    template: String,
    no_input: bool,
    force: bool,
) -> Result<Init, CliError> {
    let name = theme_name(name, no_input)?;
    let key = theme_key(&name)?;
    let dir = dir.unwrap_or_else(|| Path::new(".").join(&key));
    let starter = scaffold::starter(&key, &name)?;
    write_project(&dir, &starter.files, force)?;
    Ok(Init {
        dir: dir.display().to_string(),
        template,
        key,
        name,
        version: starter.version,
        files_count: starter.files.len(),
        snapshot_digest: scaffold::STARTER_DIGEST,
    })
}

fn theme_name(name: Option<String>, no_input: bool) -> Result<String, CliError> {
    const DEFAULT: &str = "Starter";
    let name = if let Some(name) = name {
        name
    } else if !no_input
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal()
    {
        let mut line = String::new();
        let mut prompt = io::stderr().lock();
        write!(prompt, "Theme name [{DEFAULT}]: ")
            .and_then(|_| prompt.flush())
            .and_then(|_| io::stdin().read_line(&mut line))
            .map_err(|error| CliError::new(Family::Cli, "read-name", error.to_string()))?;
        if line.trim().is_empty() {
            DEFAULT.into()
        } else {
            line
        }
    } else {
        DEFAULT.into()
    };
    let name = name.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if name.chars().count() > 80
        || name.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(CliError::new(
            Family::Cli,
            "invalid-name",
            "Theme names must be a single line of at most 80 characters without control characters.",
        ));
    }
    Ok(name.to_owned())
}

fn theme_key(name: &str) -> Result<String, CliError> {
    let key = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    if !(2..=48).contains(&key.len()) || !key.as_bytes()[0].is_ascii_lowercase() {
        return Err(CliError::new(
            Family::Cli,
            "invalid-name",
            "The theme name must produce a key of 2 to 48 characters starting with an ASCII letter.",
        )
        .with_hint("Use --name with ASCII letters and digits, for example \"Acme Studio\"."));
    }
    Ok(key)
}

fn destination_error(path: &Path, reason: impl fmt::Display) -> CliError {
    CliError::new(
        Family::Cli,
        "invalid-destination",
        format!("Cannot initialize {} ({reason})", path.display()),
    )
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, CliError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(destination_error(path, error)),
    }
}

// Inspect without creating anything. A missing component followed by ".."
// cannot be resolved without changing the filesystem. Never normalize it away.
fn inspect_directory(dir: &Path) -> Result<BTreeSet<PathBuf>, CliError> {
    let mut missing = BTreeSet::new();
    let mut prefix = PathBuf::new();
    for component in dir.components() {
        prefix.push(component);
        if component == Component::ParentDir && !missing.is_empty() {
            return Err(destination_error(
                &prefix,
                "cannot traverse .. after a missing directory",
            ));
        }
        if !matches!(component, Component::Normal(_)) {
            continue;
        }
        match metadata(&prefix)? {
            Some(meta) if !meta.is_dir() => {
                return Err(destination_error(
                    &prefix,
                    "expected a directory, symlinks are refused",
                ));
            }
            None => {
                missing.insert(prefix.clone());
            }
            _ => {}
        }
    }
    Ok(missing)
}

fn verify_directory(dir: &Path) -> Result<(), CliError> {
    if let Some(path) = inspect_directory(dir)?.first() {
        return Err(destination_error(path, "directory disappeared"));
    }
    Ok(())
}

fn target_exists(path: &Path, force: bool) -> Result<bool, CliError> {
    match metadata(path)? {
        None => Ok(false),
        Some(meta) if !meta.is_file() => Err(destination_error(
            path,
            "expected a regular file, symlinks are refused",
        )),
        Some(_) if force => Ok(true),
        Some(_) => Err(destination_error(path, "file already exists")),
    }
}

pub(crate) fn write_project(
    dir: &Path,
    files: &BTreeMap<&str, String>,
    force: bool,
) -> Result<(), CliError> {
    let mut missing = inspect_directory(dir)?;
    if missing.is_empty()
        && !force
        && fs::read_dir(dir)
            .map_err(|e| destination_error(dir, e))?
            .next()
            .is_some()
    {
        return Err(CliError::new(
            Family::Cli,
            "destination-not-empty",
            format!("Destination directory {} is not empty.", dir.display()),
        )
        .with_hint("Pass --force to overwrite an existing directory."));
    }

    // Preflight every output before creating even the first missing parent.
    let mut inspected = BTreeSet::from([dir.to_owned()]);
    let mut targets = Vec::with_capacity(files.len());
    for (relative, data) in files {
        let path = dir.join(relative);
        let parent = path.parent().unwrap();
        if inspected.insert(parent.to_owned()) {
            missing.extend(inspect_directory(parent)?);
        }
        let replace = target_exists(&path, force)?;
        targets.push((path, data, replace));
    }

    // Path ordering puts ancestors first. Recheck each parent before mkdir and
    // verify the result. Path-based std operations cannot prevent a concurrent
    // rename between a check and its use, so the tree must not be modified
    // by another process during initialization.
    let mut created = Vec::new();
    let result = (|| {
        for path in &missing {
            verify_directory(path.parent().unwrap())?;
            fs::create_dir(path).map_err(|e| destination_error(path, e))?;
            created.push(path);
            verify_directory(path)?;
        }
        for (path, data, replace) in targets {
            write_file(&path, data.as_bytes(), replace)?;
        }
        Ok(())
    })();
    if result.is_err() {
        // Some errors (e.g. an overlong child name) only surface after mkdir.
        // Remove only directories we created, and only if they are still empty.
        for path in created.into_iter().rev() {
            if verify_directory(path).is_ok() {
                let _ = fs::remove_dir(path);
            }
        }
    }
    result
}

fn verify_temp(path: &Path, file: &fs::File) -> Result<(), CliError> {
    verify_directory(path.parent().unwrap())?;
    let named = fs::symlink_metadata(path).map_err(|e| destination_error(path, e))?;
    let opened = file.metadata().map_err(|e| destination_error(path, e))?;
    if !named.is_file() || !opened.is_file() {
        return Err(destination_error(path, "expected a regular temporary file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (named.dev(), named.ino()) != (opened.dev(), opened.ino()) {
            return Err(destination_error(path, "temporary file changed"));
        }
    }
    Ok(())
}

// Stage a complete file in the verified parent. Never truncate a destination
// (it may be hardlinked). Only use rename for explicitly approved replacements.
fn write_file(path: &Path, data: &[u8], replace: bool) -> Result<(), CliError> {
    let mut index = 0;
    let (temp, mut file) = loop {
        verify_directory(path.parent().unwrap())?;
        let temp = path.with_file_name(format!(".webflare-init-{index}.tmp"));
        match fs::File::create_new(&temp) {
            Ok(file) => break (temp, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => index += 1,
            Err(error) => return Err(destination_error(&temp, error)),
        }
    };
    let verify = |file: &fs::File| {
        verify_temp(&temp, file)?;
        if target_exists(path, replace)? != replace {
            return Err(destination_error(path, "destination file disappeared"));
        }
        Ok(())
    };
    let result = (|| {
        verify(&file)?;
        file.write_all(data)
            .map_err(|e| destination_error(path, e))?;
        verify(&file)?;
        if replace {
            fs::rename(&temp, path)
        } else {
            // Linking publishes atomically and fails if the name is already taken.
            fs::hard_link(&temp, path)
        }
        .map_err(|e| destination_error(path, e))
    })();
    if replace && result.is_ok() {
        return Ok(());
    }
    verify_temp(&temp, &file)?;
    drop(file);
    result.and(fs::remove_file(&temp).map_err(|e| destination_error(&temp, e)))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn writes_recheck_the_target_parent_and_open_temporary_file() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("studio-init-recheck-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let blocks = root.join("blocks");
        fs::create_dir(&blocks).unwrap();
        let target = blocks.join("hero.liquid");
        fs::write(&target, "original").unwrap();
        let replace = target_exists(&target, true).unwrap();

        // Change each path after inspection without depending on thread timing.
        let outside = root.join("outside");
        fs::rename(&blocks, &outside).unwrap();
        symlink(&outside, &blocks).unwrap();
        assert!(write_file(&target, b"changed", replace).is_err());
        fs::remove_file(&blocks).unwrap();
        fs::create_dir(&blocks).unwrap();
        let original = outside.join("hero.liquid");
        symlink(&original, &target).unwrap();
        assert!(write_file(&target, b"changed", replace).is_err());
        assert!(target.is_symlink());
        assert_eq!(fs::read(&original).unwrap(), b"original");
        assert_eq!(fs::read_dir(&blocks).unwrap().count(), 1);

        let temp = blocks.join("temp");
        let opened = fs::File::create_new(&temp).unwrap();
        fs::rename(&temp, blocks.join("moved")).unwrap();
        fs::write(&temp, "replacement").unwrap();
        assert!(verify_temp(&temp, &opened).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
