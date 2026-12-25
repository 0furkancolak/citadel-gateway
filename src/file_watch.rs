//! Notices changed files by looking at them regularly, which works the same on every system.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(test)]
mod tests;

pub struct FileWatch {
    files: Vec<PathBuf>,
    reported: Vec<Option<Stamp>>,
    last_seen: Vec<Option<Stamp>>,
}

/// Differs after a write as well as after a rename onto the same path.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    inode: u64,
    bytes: u64,
    modified: Option<SystemTime>,
}

impl FileWatch {
    pub fn new(files: Vec<PathBuf>) -> Self {
        let stamps = stamps_of(&files);
        Self { files, reported: stamps.clone(), last_seen: stamps }
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Reports each change once, and only after two equal looks: a file seen while it is being
    /// written is likely to be incomplete.
    pub fn has_settled_change(&mut self) -> bool {
        let stamps = stamps_of(&self.files);
        let is_settled = stamps == self.last_seen;
        self.last_seen = stamps;
        if !is_settled || self.last_seen == self.reported {
            return false;
        }
        self.reported.clone_from(&self.last_seen);
        true
    }
}

fn stamps_of(files: &[PathBuf]) -> Vec<Option<Stamp>> {
    files.iter().map(|path| stamp_of(path)).collect()
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let metadata = fs::metadata(path).ok()?;
    Some(Stamp { inode: metadata.ino(), bytes: metadata.len(), modified: metadata.modified().ok() })
}
