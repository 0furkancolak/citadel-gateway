//! Calendar dates in UTC.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use toml::value::Datetime;

#[cfg(test)]
mod tests;

pub const DATE_RULE: &str = "valid_until must be a date without a time, such as 2030-12-31";

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "Datetime")]
pub struct Date {
    year: u64,
    month: u64,
    day: u64,
}

impl TryFrom<Datetime> for Date {
    type Error = &'static str;

    fn try_from(value: Datetime) -> Result<Self, Self::Error> {
        match (value.date, value.time, value.offset) {
            (Some(date), None, None) => {
                Ok(Self { year: date.year.into(), month: date.month.into(), day: date.day.into() })
            }
            _ => Err(DATE_RULE),
        }
    }
}

impl Date {
    pub fn of(time: SystemTime) -> Self {
        Self::from_days_since_1970(seconds_since_1970(time) / SECONDS_PER_DAY)
    }

    /// Howard Hinnant's `civil_from_days`. Years start in March there, so that the leap day comes
    /// last, and repeat every 400 years.
    fn from_days_since_1970(days: u64) -> Self {
        const DAYS_FROM_YEAR_0_TO_1970: u64 = 719_468;
        const DAYS_IN_400_YEARS: u64 = 146_097;
        const DAYS_IN_100_YEARS: u64 = 36_524;
        const DAYS_IN_4_YEARS: u64 = 1_460;
        let days = days + DAYS_FROM_YEAR_0_TO_1970;
        let cycle = days / DAYS_IN_400_YEARS;
        let day_of_cycle = days % DAYS_IN_400_YEARS;
        let leap_days = day_of_cycle / DAYS_IN_4_YEARS - day_of_cycle / DAYS_IN_100_YEARS
            + day_of_cycle / (DAYS_IN_400_YEARS - 1);
        let year_of_cycle = (day_of_cycle - leap_days) / 365;
        let day_of_year = day_of_cycle - (365 * year_of_cycle + year_of_cycle / 4 - year_of_cycle / 100);
        let months_since_march = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * months_since_march + 2) / 5 + 1;
        let month = if months_since_march < 10 { months_since_march + 3 } else { months_since_march - 9 };
        let year = 400 * cycle + year_of_cycle + u64::from(month <= 2);
        Self { year, month, day }
    }

    pub fn has_passed(self, now: SystemTime) -> bool {
        Self::of(now) > self
    }

    /// Such as `2030-12`.
    pub fn month(self) -> String {
        format!("{:04}-{:02}", self.year, self.month)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

pub fn until_next_day(now: SystemTime) -> Duration {
    Duration::from_secs(SECONDS_PER_DAY - seconds_since_1970(now) % SECONDS_PER_DAY)
}

pub fn until_next_month(now: SystemTime) -> Duration {
    let month = Date::of(now).month;
    let mut wait = until_next_day(now);
    while Date::of(now + wait).month == month {
        wait += Duration::from_secs(SECONDS_PER_DAY);
    }
    wait
}

/// Such as `2030-12-31T23:59:59.123Z`.
pub fn timestamp(time: SystemTime) -> String {
    let since_1970 = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let second = since_1970.as_secs() % SECONDS_PER_DAY;
    let (hour, minute, second) = (second / 3600, second / 60 % 60, second % 60);
    let date = Date::of(time);
    format!("{date}T{hour:02}:{minute:02}:{second:02}.{:03}Z", since_1970.subsec_millis())
}

fn seconds_since_1970(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
