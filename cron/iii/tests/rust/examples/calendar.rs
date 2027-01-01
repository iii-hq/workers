//! What the Rust worker says about random expressions in random timezones, one case a line: `tests/calendar` reads them
//! and looks whether the worker in iii says the same. `calendar <how many> <seed>`
use chrono::{DateTime, Duration, TimeZone, Utc};
use real::{
    cadence::{Cadence, Fires},
    describe::{Viewer, describe_for},
    zone::{Clock, parse},
};
use serde_json::{Value, json};

struct Numbers(u64);
impl Numbers {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }
    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len() as u64) as usize]
    }
    fn field(&mut self, min: u64, max: u64) -> String {
        let span = max - min + 1;
        let value = |n: &mut Self| min + n.below(span);
        match self.below(9) {
            0 | 1 => "*".into(),
            2 => format!("*/{}", 1 + self.below(span)),
            3 | 4 => value(self).to_string(),
            5 => {
                let n = 2 + self.below(3);
                (0..n)
                    .map(|_| value(self).to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            }
            6 => {
                let (a, b) = (value(self), value(self));
                format!("{}-{}", a.min(b), a.max(b))
            }
            7 => {
                let (a, b) = (value(self), value(self));
                format!("{}-{}/{}", a.min(b), a.max(b), 1 + self.below(span))
            }
            _ => format!("{}/{}", value(self), 1 + self.below(span)),
        }
    }
    fn expression(&mut self) -> String {
        let seconds = if self.below(3) == 0 {
            self.field(0, 59)
        } else {
            "0".into()
        };
        let (minutes, hours) = (self.field(0, 59), self.field(0, 23));
        let days = if self.below(4) == 0 {
            self.field(1, 31)
        } else {
            self.pick(&["*", "?", "1-31", "29", "31", "29-31"]).into()
        };
        let months = match self.below(8) {
            0 => self.field(1, 12),
            1 => self
                .pick(&[
                    "Feb",
                    "feb,MARCH",
                    "Jun-aug",
                    "February-November/3",
                    "december",
                ])
                .into(),
            _ => "*".into(),
        };
        let weekdays = match self.below(4) {
            0 => self.field(1, 7),
            1 => self
                .pick(&[
                    "Mon-Fri",
                    "2-6",
                    "Sat,Sun",
                    "Mon,Wed",
                    "TUES",
                    "Sun-Sat",
                    "thurs",
                    "mon-Sat/2",
                    "?/3",
                ])
                .into(),
            _ => self.pick(&["*", "?"]).into(),
        };
        let year = match self.below(12) {
            0 => " 2027",
            1 => " 2026-2028",
            2 => " *",
            3 => " 2026/5",
            4 => " 2024",
            _ => "",
        };
        format!("{seconds} {minutes} {hours} {days} {months} {weekdays}{year}")
    }
    /// Something that is nearly an expression.
    fn broken(&mut self) -> String {
        let mut s: Vec<u8> = self.expression().into_bytes();
        for _ in 0..1 + self.below(3) {
            let at = self.below(s.len() as u64 + 1) as usize;
            match self.below(3) {
                0 if at < s.len() => {
                    s.remove(at);
                }
                1 if at < s.len() => s[at] = b" ,-/*?0159aMFr\t"[self.below(15) as usize],
                _ => s.insert(at, b" ,-/*?0159aMFr\n"[self.below(15) as usize]),
            }
        }
        String::from_utf8(s).unwrap()
    }
}
/// Without Morocco, whose clocks the newest data of the system and the one in the crate do not agree on.
const ZONES: [&str; 21] = [
    "UTC",
    "America/New_York",
    "Europe/Lisbon",
    "Australia/Lord_Howe",
    "America/Santiago",
    "Africa/Cairo",
    "Atlantic/Azores",
    "America/Sao_Paulo",
    "Asia/Kolkata",
    "Asia/Kathmandu",
    "Pacific/Kiritimati",
    "America/Toronto",
    "Europe/Berlin",
    "Asia/Gaza",
    "America/Chicago",
    "Pacific/Apia",
    "Antarctica/Troll",
    "Europe/Dublin",
    "America/Asuncion",
    "US/Pacific",
    "Asia/Tehran",
];
fn ms(at: Option<DateTime<Utc>>) -> Value {
    json!(at.map(|a| a.timestamp_millis()))
}
fn fires(f: &Fires) -> Value {
    match f {
        Fires::Each(all) => {
            json!({"each": all.iter().map(|f| f.timestamp_millis()).collect::<Vec<_>>()})
        }
        Fires::Band(b) => {
            json!({"count": b.count, "every": b.every().num_milliseconds(), "spans": b.spans.iter().map(|(a, b)| [a.timestamp_millis(), b.timestamp_millis()]).collect::<Vec<_>>()})
        }
    }
}
fn main() {
    let arg = |n: usize, or: u64| {
        std::env::args()
            .nth(n)
            .and_then(|a| a.parse().ok())
            .unwrap_or(or)
    };
    let (many, mut n) = (arg(1, 20000), Numbers(arg(2, 7)));
    let base = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    for i in 0..many {
        let expression = match i % 8 {
            0 => n.broken(),
            1 => n
                .pick(&[
                    "@daily",
                    " @hourly\n",
                    "@weekly",
                    "@monthly",
                    "@yearly",
                    "@Daily",
                    "@dailyx",
                    "",
                    "  ",
                    "* * * * *",
                    "0 0 9 5 1 * 2027",
                    "0 0 9 29 2 * *",
                    "* * * * * *",
                    "0 0 0 31 2 *",
                    "0 1 , 2 0 * * *",
                    "0 0 12 24 12 * 2026",
                ])
                .to_string(),
            _ => n.expression(),
        };
        let (zone, viewer) = (n.pick(&ZONES), n.pick(&ZONES));
        // Some at a change of the clock of the zone, some anywhere.
        let after = base + Duration::milliseconds((n.below(3 * 365 * 86_400_000)) as i64);
        let after = if i % 3 == 0 {
            let c = Clock::over(
                parse(zone).unwrap(),
                after,
                after,
                after + Duration::days(366),
            );
            c.offsets
                .get(1)
                .and_then(|o| {
                    DateTime::from_timestamp_millis(
                        o.from - 7_200_000
                            + n.below(4 * 3600) as i64 * 1000
                            + [0, 0, 1, 500][n.below(4) as usize],
                    )
                })
                .unwrap_or(after)
        } else {
            after
        };
        let out = match Cadence::parse(&expression, parse(zone).unwrap()) {
            Err(e) => json!({"error": e.to_string()}),
            Ok(c) => {
                let mut at = after;
                let mut next = vec![];
                for _ in 0..4 {
                    let f = c.next(at);
                    next.push(ms(f));
                    if let Some(f) = f { at = f } else { break }
                }
                let day = if c.per_day() > 2000 { 2 } else { 20 };
                let to = after + Duration::milliseconds(n.below(day * 86_400_000) as i64);
                let most = 1 + n.below(40) as usize;
                let nth = 1 + n.below(60);
                json!({"next": next, "to": to.timestamp_millis(), "most": most, "count": c.count(after, to), "fires": fires(&c.fires(after, to, most)), "n": nth, "nth": ms(c.nth(nth, after)),
                    "says": describe_for(&c, &Viewer::new(parse(viewer).unwrap(), after)), "day": c.per_day()})
            }
        };
        println!(
            "{}",
            json!({"expression": expression, "zone": zone, "viewer": viewer, "after": after.timestamp_millis(), "out": out})
        );
    }
}
