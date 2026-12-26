//! Requests per day and month for a key, counted in a file that survives restarts.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::calendar::{self, Date};
use crate::log;

#[cfg(test)]
mod tests;

pub const QUOTA_RULE: &str = "quota needs `per_day`, `per_month` or both";

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "QuotaConfig")]
pub struct Quota {
    per_day: Option<NonZeroU64>,
    per_month: Option<NonZeroU64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuotaConfig {
    per_day: Option<NonZeroU64>,
    per_month: Option<NonZeroU64>,
}

impl TryFrom<QuotaConfig> for Quota {
    type Error = &'static str;

    fn try_from(config: QuotaConfig) -> Result<Self, Self::Error> {
        if config.per_day.is_none() && config.per_month.is_none() {
            return Err(QUOTA_RULE);
        }
        Ok(Self { per_day: config.per_day, per_month: config.per_month })
    }
}

/// What every key with a quota has used, by key name.
pub struct Ledger {
    path: PathBuf,
    book: Mutex<Book>,
    /// Held while writing, so that an older state never replaces a newer one.
    writing: Mutex<WriteStatus>,
}

struct Book {
    usage: BTreeMap<String, Usage>,
    has_unsaved_changes: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WriteStatus {
    Works,
    Failing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Usage {
    day: String,
    requests_in_day: u64,
    month: String,
    requests_in_month: u64,
}

impl Usage {
    fn new(today: Date) -> Self {
        Self { day: today.to_string(), requests_in_day: 0, month: today.month(), requests_in_month: 0 }
    }

    fn move_on_to(&mut self, today: Date) {
        let fresh = Self::new(today);
        if self.day != fresh.day {
            self.day = fresh.day;
            self.requests_in_day = 0;
        }
        if self.month != fresh.month {
            self.month = fresh.month;
            self.requests_in_month = 0;
        }
    }
}

impl Ledger {
    /// A missing file means that nothing was used yet. A damaged one is an error, because
    /// guessing would forgive or invent usage.
    pub fn open(path: &Path) -> Result<Self, String> {
        let usage = match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|_| {
                "the `usage_file` is damaged: restore it, or remove it to count from zero".to_owned()
            })?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(format!("cannot read the `usage_file`: {error}")),
        };
        Ok(Self {
            path: path.to_owned(),
            book: Mutex::new(Book { usage, has_unsaved_changes: true }),
            writing: Mutex::new(WriteStatus::Works),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Counts one request, or returns how long the used up quota lasts.
    pub fn count(&self, key_name: &str, quota: &Quota, now: SystemTime) -> Result<(), Duration> {
        let today = Date::of(now);
        let mut book = self.book();
        let usage = book.usage.entry(key_name.to_owned()).or_insert_with(|| Usage::new(today));
        usage.move_on_to(today);
        if quota.per_month.is_some_and(|limit| usage.requests_in_month >= limit.get()) {
            return Err(calendar::until_next_month(now));
        }
        if quota.per_day.is_some_and(|limit| usage.requests_in_day >= limit.get()) {
            return Err(calendar::until_next_day(now));
        }
        usage.requests_in_day += 1;
        usage.requests_in_month += 1;
        book.has_unsaved_changes = true;
        Ok(())
    }

    /// Writes new counts to the disk. Reports a failure once and keeps trying at later calls.
    pub fn save(&self) {
        let mut status = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        match self.try_save() {
            Ok(()) => *status = WriteStatus::Works,
            Err(message) => {
                if *status == WriteStatus::Works {
                    log::problem(&message);
                }
                *status = WriteStatus::Failing;
            }
        }
    }

    pub fn try_save(&self) -> Result<(), String> {
        let Some(text) = self.unsaved_text()? else {
            return Ok(());
        };
        replace_file(&self.path, &text).map_err(|error| {
            self.book().has_unsaved_changes = true;
            format!("cannot write the `usage_file`: {error}")
        })
    }

    fn unsaved_text(&self) -> Result<Option<String>, String> {
        let mut book = self.book();
        if !book.has_unsaved_changes {
            return Ok(None);
        }
        let text = toml::to_string(&book.usage)
            .map_err(|error| format!("cannot write the `usage_file`: {error}"))?;
        book.has_unsaved_changes = false;
        Ok(Some(text))
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whoever reads the path sees the old or the new content, even after a crash in between.
fn replace_file(path: &Path, text: &str) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let temporary = PathBuf::from(temporary);
    let mut file = create_private_file(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    save_rename(path)
}

#[cfg(unix)]
fn create_private_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    const OWNER_ONLY: u32 = 0o600;
    OpenOptions::new().write(true).create(true).truncate(true).mode(OWNER_ONLY).open(path)
}

/// Windows gives a new file the permissions of its folder.
#[cfg(windows)]
fn create_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create(true).truncate(true).open(path)
}

/// A rename is on the disk only when its directory is.
#[cfg(unix)]
fn save_rename(path: &Path) -> io::Result<()> {
    let directory = path.parent().filter(|directory| !directory.as_os_str().is_empty());
    File::open(directory.unwrap_or(Path::new(".")))?.sync_all()
}

/// Windows cannot flush a directory. NTFS keeps a journal, so a crash leaves the old or the new name.
#[cfg(windows)]
fn save_rename(_path: &Path) -> io::Result<()> {
    Ok(())
}
