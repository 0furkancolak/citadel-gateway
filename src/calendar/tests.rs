use super::*;

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

#[test]
fn dates_match_known_timestamps() {
    for (seconds, expected) in [
        (0, "1970-01-01T00:00:00.000Z"),
        (951_782_400, "2000-02-29T00:00:00.000Z"),
        (1_709_164_799, "2024-02-28T23:59:59.000Z"),
        (1_735_689_599, "2024-12-31T23:59:59.000Z"),
        (4_107_542_400, "2100-03-01T00:00:00.000Z"),
    ] {
        assert_eq!(timestamp(at(seconds)), expected);
    }
}

#[test]
fn every_day_follows_the_one_before() {
    let mut previous = Date::from_days_since_1970(0);
    for day in 1..60_000 {
        let date = Date::from_days_since_1970(day);
        let is_next_day =
            (date.year, date.month) == (previous.year, previous.month) && date.day == previous.day + 1;
        let is_next_month = date.day == 1 && date.month == previous.month % 12 + 1 && previous.day >= 28;
        assert!(date > previous && (is_next_day || is_next_month), "{previous} {date}");
        previous = date;
    }
}

#[test]
fn the_next_period_starts_at_midnight() {
    let start_of_leap_february = 1_706_745_600;
    let noon_on_the_28th = at(start_of_leap_february + 27 * SECONDS_PER_DAY + SECONDS_PER_DAY / 2);
    assert_eq!(until_next_day(noon_on_the_28th), Duration::from_secs(SECONDS_PER_DAY / 2));
    assert_eq!(until_next_month(noon_on_the_28th), Duration::from_secs(SECONDS_PER_DAY * 3 / 2));
    assert_eq!(until_next_day(at(0)), Duration::from_secs(SECONDS_PER_DAY));
}
