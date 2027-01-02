use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::{Update, check_directory};
use crate::CliError;
use crate::renderer::{BundleEntry, BundleLimits};
use crate::theme::{inventory, read_inventory};

type Fingerprints = BTreeMap<String, [u8; 32]>;

#[derive(Default)]
pub(super) struct Watcher {
    last: Option<Result<Fingerprints, CliError>>,
}

pub(super) struct Change {
    pub entries: Result<Vec<BundleEntry>, CliError>,
    pub update: Update,
}

impl Watcher {
    pub fn poll(&mut self, root: &Path, limits: &BundleLimits, block: bool) -> Option<Change> {
        if block {
            return self.update(crate::theme::read_block(root, limits, true));
        }
        // Count directories too so a tree of empty directories can't grow the
        // traversal stack or consume a whole tick. Allow room for nested assets.
        let entries = check_directory(root)
            .and_then(|()| inventory(root, limits.files, limits.files * 4, false))
            .and_then(|files| read_inventory(&files, "theme.json", limits));
        self.update(entries)
    }

    fn update(&mut self, entries: Result<Vec<BundleEntry>, CliError>) -> Option<Change> {
        // Hash exactly the bytes we'll render, after all bundle limits have
        // been applied. An unsuccessful read only records a diagnostic for
        // deduplication. The next poll always retries even with identical metadata.
        let next = entries
            .as_ref()
            .map(|files| {
                files
                    .iter()
                    .map(|entry| {
                        (
                            entry.path.clone(),
                            Sha256::digest(entry.data.as_bytes()).into(),
                        )
                    })
                    .collect::<Fingerprints>()
            })
            .map_err(Clone::clone);
        if self.last.as_ref() == Some(&next) {
            return None;
        }
        let css_only = match (&self.last, &next) {
            (Some(Ok(before)), Ok(after)) => {
                before.keys().eq(after.keys())
                    && after.iter().all(|(path, hash)| {
                        path.ends_with(".css") || before.get(path) == Some(hash)
                    })
            }
            _ => false,
        };
        self.last = Some(next);
        let update = if css_only {
            Update::Css
        } else {
            Update::Reload
        };
        Some(Change { entries, update })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Family;
    use crate::renderer::BundleData;

    #[test]
    fn failed_reads_are_deduplicated_and_retried_with_unchanged_files() {
        let mut watcher = Watcher::default();
        let read = || {
            Ok(vec![BundleEntry {
                path: "theme.css".into(),
                data: BundleData::Text("body {}".into()),
            }])
        };
        let error = CliError::new(Family::Bundle, "read-bundle", "transient read failure");
        assert!(watcher.update(read()).is_some());
        assert!(watcher.update(read()).is_none());
        let failed = watcher.update(Err(error.clone())).unwrap();
        assert_eq!(failed.entries.unwrap_err(), error);
        assert!(watcher.update(Err(error)).is_none());
        let recovered = watcher.update(read()).unwrap();
        assert!(recovered.entries.is_ok());
        assert!(matches!(recovered.update, Update::Reload));
        assert!(watcher.update(read()).is_none());
    }
}
