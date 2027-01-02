pub mod dev;
mod init;
pub(crate) mod lifecycle;
mod package;
pub(crate) mod push;
pub(crate) mod types;
mod validate;

use std::collections::BTreeMap;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use crate::CliError;
use crate::diagnostics::Family;
use crate::renderer::{BundleData, BundleEntry, BundleLimits};

pub(crate) use init::{init, write_project};
pub(crate) use package::ThemePackage;
pub(crate) use validate::validate;

const REPOSITORY_DIRS: &[&str] = &[".git", ".github"];
const REPOSITORY_FILES: &[&str] = &[
    ".git",
    ".gitignore",
    ".gitattributes",
    ".DS_Store",
    "LICENSE",
    "README.md",
    "CHANGELOG.md",
    "COMPATIBILITY.md",
    "THIRD_PARTY_LICENSES.md",
];

fn read_error(path: &Path, error: io::Error) -> CliError {
    CliError::new(
        Family::Bundle,
        "read-bundle",
        format!("Cannot read {} ({error})", path.display()),
    )
}

fn unsafe_path(path: &Path, reason: &str) -> CliError {
    CliError::new(
        Family::Bundle,
        "unsafe-path",
        format!("{reason} at {}", path.display()),
    )
}

fn check_file(path: &Path, metadata: &fs::Metadata) -> Result<(), CliError> {
    if !metadata.is_file() {
        return Err(unsafe_path(path, "Link or special file"));
    }
    #[cfg(unix)]
    if metadata.nlink() > 1 {
        return Err(unsafe_path(path, "Hardlinked file"));
    }
    Ok(())
}

fn checked_metadata(path: &Path) -> Result<fs::Metadata, CliError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| read_error(path, error))?;
    if !metadata.is_dir() {
        check_file(path, &metadata)?;
    }
    Ok(metadata)
}

fn supplied_metadata(path: &Path) -> Result<fs::Metadata, CliError> {
    // symlink_metadata only protects the last component. Inspect each parent
    // before descending, including components that precede a "..".
    let mut prefix = PathBuf::new();
    if let Some(parent) = path.parent() {
        for component in parent.components() {
            prefix.push(component);
            if matches!(component, Component::Normal(_)) && !checked_metadata(&prefix)?.is_dir() {
                return Err(unsafe_path(&prefix, "Expected a directory"));
            }
        }
    }

    // Strip trailing separators and "/." for the link check only. Both suffixes
    // still require the supplied path to name a directory.
    let target = path.components().as_path();
    let metadata = checked_metadata(target)?;
    if !metadata.is_dir() && target.as_os_str() != path.as_os_str() {
        return Err(unsafe_path(path, "Expected a directory"));
    }
    Ok(metadata)
}

fn bundle_limit(path: &str, detail: &str) -> CliError {
    let mut error = CliError::new(Family::Bundle, "bundle-limit", format!("{path} — {detail}"));
    error.file = Some(path.into());
    error
}

struct SourceFile {
    location: PathBuf,
    size: u64,
}

fn inventory(
    root: &Path,
    max_files: usize,
    mut remaining_entries: usize,
    block: bool,
) -> Result<BTreeMap<String, SourceFile>, CliError> {
    let mut files = BTreeMap::new();
    let mut pending = vec![(root.to_owned(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        for entry in fs::read_dir(&dir).map_err(|error| read_error(&dir, error))? {
            if remaining_entries == 0 {
                return Err(bundle_limit(".", "Too many directory entries"));
            }
            remaining_entries -= 1;
            let entry = entry.map_err(|error| read_error(&dir, error))?;
            let file = entry.path();
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| unsafe_path(&file, "Non-UTF-8 filename"))?;
            let metadata = checked_metadata(&file)?;
            if block && !metadata.is_dir() && name.ends_with(".d.ts") {
                continue;
            }
            // Only join actual directory components. The renderer checks the resulting names.
            if metadata.is_dir() {
                if !prefix.is_empty() || !REPOSITORY_DIRS.contains(&name.as_str()) {
                    pending.push((file, format!("{prefix}{name}/")));
                }
            } else if !prefix.is_empty() || !REPOSITORY_FILES.contains(&name.as_str()) {
                files.insert(
                    format!("{prefix}{name}"),
                    SourceFile {
                        location: file,
                        size: metadata.len(),
                    },
                );
                // Keep the first excess path for the diagnostic, regardless of traversal order.
                if files.len() > max_files + 1 {
                    files.pop_last();
                }
            }
        }
    }
    Ok(files)
}

fn read_entry(file: &Path, path: String, size: u64) -> Result<BundleEntry, CliError> {
    let input = fs::File::open(file).map_err(|error| read_error(file, error))?;
    let metadata = input.metadata().map_err(|error| read_error(file, error))?;
    check_file(file, &metadata)?;
    // Even if the file grows after the inventory check, read at most one extra byte.
    let mut bytes = Vec::with_capacity(size as usize);
    input
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| read_error(file, error))?;
    if bytes.len() as u64 != size {
        return Err(read_error(
            file,
            io::Error::other("File size changed during validation"),
        ));
    }
    let data = if path.ends_with(".json") || path.ends_with(".liquid") || path.ends_with(".css") {
        match String::from_utf8(bytes) {
            Ok(text) => BundleData::Text(text),
            Err(error) => BundleData::Bytes(error.into_bytes()),
        }
    } else {
        BundleData::Bytes(bytes)
    };
    Ok(BundleEntry { path, data })
}

fn check_manifest_size(size: u64, limits: &BundleLimits, manifest: &str) -> Result<(), CliError> {
    if size > limits.manifest_bytes {
        let mut error = CliError::new(
            Family::Manifest,
            "manifest-limit",
            format!("{manifest} — Manifest exceeds the UTF-8 byte limit"),
        );
        error.file = Some(manifest.into());
        return Err(error);
    }
    Ok(())
}

fn check_inventory(
    files: &BTreeMap<String, SourceFile>,
    manifest: &str,
    limits: &BundleLimits,
) -> Result<(), CliError> {
    let (mut liquid, mut css, mut total) = (0, 0, 0);
    // Match validateThemeBundle's limit order, including the first offending path.
    for (index, (path, file)) in files.iter().enumerate() {
        if index == limits.files {
            return Err(bundle_limit(path, "Too many bundle files"));
        }
        let size = file.size;
        if path == manifest {
            check_manifest_size(size, limits, manifest)?;
        } else {
            let limit = match path.rsplit_once('.').map(|(_, ext)| ext) {
                Some("liquid") => {
                    liquid += size;
                    limits.liquid_bytes
                }
                Some("css") => {
                    css += size;
                    limits.css_bytes
                }
                Some("woff2") => limits.font_bytes,
                Some("png" | "jpg" | "jpeg" | "webp") => limits.raster_bytes,
                _ => limits.bytes,
            };
            if size > limit {
                return Err(bundle_limit(path, &format!("File exceeds {limit} bytes")));
            }
        }
        if liquid > limits.liquid_bytes {
            return Err(bundle_limit(path, "Combined Liquid source is too large"));
        }
        if css > limits.css_bytes {
            return Err(bundle_limit(path, "Combined CSS source is too large"));
        }
        total += size;
        if total > limits.bytes {
            return Err(bundle_limit(path, "Bundle exceeds the total byte limit"));
        }
    }
    Ok(())
}

fn read_bundle(root: &Path, limits: &BundleLimits) -> Result<Vec<BundleEntry>, CliError> {
    read_inventory(
        &inventory(root, limits.files, usize::MAX, false)?,
        "theme.json",
        limits,
    )
}

fn read_inventory(
    files: &BTreeMap<String, SourceFile>,
    manifest: &str,
    limits: &BundleLimits,
) -> Result<Vec<BundleEntry>, CliError> {
    check_inventory(files, manifest, limits)?;
    files
        .iter()
        .map(|(path, file)| read_entry(&file.location, path.clone(), file.size))
        .collect()
}

pub(crate) fn read_block(
    root: &Path,
    limits: &BundleLimits,
    preview: bool,
) -> Result<Vec<BundleEntry>, CliError> {
    if !supplied_metadata(root)?.is_dir() {
        return Err(unsafe_path(root, "Expected a block directory"));
    }
    let mut files = inventory(root, limits.files + 1, limits.files * 4, true)?;
    let mock = files.remove("preview.json");
    let mut entries = read_inventory(&files, "block.json", limits)?;
    if preview {
        if let Some(file) = mock {
            if file.size > limits.manifest_bytes {
                return Err(bundle_limit(
                    "preview.json",
                    "Preview data exceeds the manifest byte limit",
                ));
            }
            entries.push(read_entry(
                &file.location,
                "preview.json".into(),
                file.size,
            )?);
        }
    }
    Ok(entries)
}
