//! Timezones: the [`ClockV1`] a response carries so that its reader can write
//! local times by adding a number, without timezone data of its own (the iii
//! app's script has none). The `cron` worker sends the same shape.

use chrono::{DateTime, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const DAY_S: i64 = 86_400;
/// What a clock covers around now: a problem's own past, and the days a page
/// may name ahead.
const BEHIND_S: i64 = 400 * DAY_S;
const AHEAD_S: i64 = 60 * DAY_S;

/// A stretch during which a zone's clock keeps one offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClockOffsetV1 {
    /// Where it starts, epoch ms. It ends where the next one starts.
    pub from: i64,
    /// Seconds to add to UTC to read the clock.
    pub seconds: i64,
}

/// A timezone's clock: local time = instant + the offset of the last entry
/// that starts at or before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClockV1 {
    /// The IANA name. `UTC` when the one asked for is not known here.
    pub timezone: String,
    /// The worker's time when it answered, epoch ms.
    pub now: i64,
    /// In order; the first also covers everything before it.
    pub offsets: Vec<ClockOffsetV1>,
}

fn offset_at(tz: Tz, at_s: i64) -> i64 {
    DateTime::<Utc>::from_timestamp(at_s, 0).map_or(0, |at| {
        i64::from(
            tz.offset_from_utc_datetime(&at.naive_utc())
                .fix()
                .local_minus_utc(),
        )
    })
}

impl ClockV1 {
    /// The clock of `timezone` around `now_ms`.
    pub fn around(timezone: Option<&str>, now_ms: i64) -> Self {
        let tz: Tz = timezone
            .and_then(|name| name.parse().ok())
            .unwrap_or(Tz::UTC);
        let now_s = now_ms.div_euclid(1000);
        let mut at = now_s - BEHIND_S;
        let mut offsets = vec![ClockOffsetV1 {
            from: at * 1000,
            seconds: offset_at(tz, at),
        }];
        while at < now_s + AHEAD_S {
            let seconds = offset_at(tz, at);
            let next = at + DAY_S;
            if offset_at(tz, next) == seconds {
                at = next;
                continue;
            }
            // The change is in (at, next]: halve until it is a second wide.
            // No zone changes its clock twice within a day.
            let (mut low, mut high) = (at, next);
            while high - low > 1 {
                let middle = low + (high - low) / 2;
                if offset_at(tz, middle) == seconds {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            offsets.push(ClockOffsetV1 {
                from: high * 1000,
                seconds: offset_at(tz, high),
            });
            at = high;
        }
        Self {
            timezone: tz.name().to_string(),
            now: now_ms,
            offsets,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 18 December 2026, 14:26 in São Paulo.
    const NOW: i64 = 1_797_614_760_000;

    #[test]
    fn a_zone_without_daylight_saving_has_one_offset() {
        let clock = ClockV1::around(Some("America/Sao_Paulo"), NOW);
        assert_eq!(clock.timezone, "America/Sao_Paulo");
        assert_eq!(clock.now, NOW);
        assert_eq!(clock.offsets.len(), 1);
        assert_eq!(clock.offsets[0].seconds, -3 * 3600);
    }

    #[test]
    fn a_change_of_the_clock_is_found_to_the_second() {
        let clock = ClockV1::around(Some("America/New_York"), NOW);
        let hours: Vec<_> = clock.offsets.iter().map(|o| o.seconds / 3600).collect();
        assert_eq!(hours, [-5, -4, -5]);
        // 8 March 2026 at 07:00 UTC, 1 November at 06:00 UTC.
        assert_eq!(clock.offsets[1].from, 1_772_953_200_000);
        assert_eq!(clock.offsets[2].from, 1_793_512_800_000);
    }

    #[test]
    fn a_zone_nobody_knows_is_read_in_utc_and_says_so() {
        for asked in [None, Some(""), Some("Mars/Olympus")] {
            let clock = ClockV1::around(asked, NOW);
            assert_eq!(clock.timezone, "UTC");
            assert_eq!(clock.offsets.len(), 1);
            assert_eq!(clock.offsets[0].seconds, 0);
        }
    }
}
