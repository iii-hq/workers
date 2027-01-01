//! `cron::on-tick` counts in UTC, and `daily_at` is a time on this computer.
use chrono::{DateTime, Days, NaiveTime, TimeZone, Utc};
use std::collections::BTreeSet;

/// A cron expression with every UTC time at which `time` falls in `zone` within
/// a year: two of them where clocks change. `is_due` picks the right one.
pub fn expression<Z: TimeZone>(time: NaiveTime, zone: &Z, from: DateTime<Utc>) -> String {
    let (mut minutes, mut hours) = (BTreeSet::new(), BTreeSet::new());
    let first = from.with_timezone(zone).date_naive();
    for day in 0..=366 {
        let Some(date) = first.checked_add_days(Days::new(day)) else {
            break;
        };
        let local = zone.from_local_datetime(&date.and_time(time));
        for moment in [local.clone().earliest(), local.latest()]
            .into_iter()
            .flatten()
        {
            let utc = moment.with_timezone(&Utc).format("%M %H").to_string();
            let (minute, hour) = utc.split_once(' ').unwrap_or_default();
            minutes.insert(minute.parse::<u8>().unwrap_or_default());
            hours.insert(hour.parse::<u8>().unwrap_or_default());
        }
    }
    let list = |values: BTreeSet<u8>| {
        let values: Vec<_> = values.iter().map(u8::to_string).collect();
        values.join(",")
    };
    format!("0 {} {} * * *", list(minutes), list(hours))
}

pub fn is_due<Z: TimeZone>(time: NaiveTime, zone: &Z, tick: DateTime<Utc>) -> bool {
    let local = tick.with_timezone(zone).naive_local().time();
    local.format("%H:%M").to_string() == time.format("%H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn a_fixed_offset_gives_one_time_a_day() {
        let zone = FixedOffset::east_opt(5 * 3600 + 1800).unwrap();
        let time = NaiveTime::from_hms_opt(3, 0, 0).unwrap();
        assert_eq!(expression(time, &zone, Utc::now()), "0 30 21 * * *");
        let tick = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        assert!(is_due(time, &zone, tick("2026-07-01T21:30:00Z")));
        assert!(!is_due(time, &zone, tick("2026-07-01T22:30:00Z")));
    }
}
