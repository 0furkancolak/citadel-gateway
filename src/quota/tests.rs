use std::time::UNIX_EPOCH;

use super::*;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

struct TempPath(PathBuf);

impl TempPath {
    fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("citadel-usage-{}-{name}", std::process::id())))
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn quota(per_day: u64, per_month: u64) -> Quota {
    Quota { per_day: NonZeroU64::new(per_day), per_month: NonZeroU64::new(per_month) }
}

/// Noon on 2024-01-30, a Tuesday with one more day in its month.
fn january_30() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_706_616_000)
}

#[test]
fn both_periods_are_counted_and_start_anew() {
    let file = TempPath::new("periods");
    let ledger = Ledger::open(&file.0).unwrap();
    let (quota, start) = (quota(2, 3), january_30());
    assert_eq!(ledger.count("a", &quota, start), Ok(()));
    assert_eq!(ledger.count("a", &quota, start), Ok(()));
    assert_eq!(ledger.count("a", &quota, start), Err(DAY / 2));
    assert_eq!(ledger.count("b", &quota, start), Ok(()), "keys are counted separately");
    // The refused request was not counted, so one is left for the month.
    assert_eq!(ledger.count("a", &quota, start + DAY), Ok(()));
    assert_eq!(ledger.count("a", &quota, start + DAY), Err(DAY / 2));
    assert_eq!(ledger.count("a", &quota, start + DAY * 2), Ok(()));
}

#[test]
fn counts_survive_a_restart() {
    let file = TempPath::new("restart");
    let ledger = Ledger::open(&file.0).unwrap();
    ledger.count("name with \"quotes\" and .", &quota(1, 0), january_30()).unwrap();
    ledger.try_save().unwrap();
    let reopened = Ledger::open(&file.0).unwrap();
    assert!(reopened.count("name with \"quotes\" and .", &quota(1, 0), january_30()).is_err());
}

#[test]
fn a_damaged_file_is_refused_and_a_failed_write_is_tried_again() {
    let file = TempPath::new("damaged");
    fs::write(&file.0, "[a]\nday = 5").unwrap();
    assert!(Ledger::open(&file.0).err().unwrap().contains("damaged"));

    let directory = TempPath::new("later");
    let ledger = Ledger::open(&directory.0.join("usage.toml")).unwrap();
    assert!(ledger.try_save().is_err());
    fs::create_dir(&directory.0).unwrap();
    ledger.try_save().unwrap();
    fs::remove_dir_all(&directory.0).unwrap();
}
