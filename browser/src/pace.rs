//! How fast one viewer's pictures travel, learnt from when it asks again, and
//! whether they should be lighter while the page moves.
//!
//! A viewer that pulls (`crate::pull`) keeps a few calls waiting, and asks
//! again as soon as one is answered. So the time from an answer to the next
//! call is the way there and back plus what the picture took to go through,
//! and an answer without a picture measures the first alone. From the two
//! comes how many sharp pictures a second would get through, and how many
//! light ones: a phone's sharp picture is some 170 KB, a light one (a pixel
//! per CSS pixel) some 60 KB.
//!
//! Light is only worth it where it moves better. A far network that takes
//! any size at once is as slow with small pictures as with big ones: there
//! they stay sharp.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::time::Instant;

/// The most pictures a second the live view sends.
const MOST: f64 = 30.0;
/// Under this many sharp pictures a second, moving pictures go light...
const TOO_SLOW: f64 = 20.0;
/// ...and from this many on they stay sharp.
const FAST_ENOUGH: f64 = 24.0;
/// How many times more pictures light ones must bring to be worth it.
const WORTH: f64 = 1.25;
/// A picture sent this long after the last one arrived is not of a flow: a
/// connection that was quiet starts slowly again, and says little.
const FLOW: Duration = Duration::from_millis(200);
/// Pictures of a flow measured before anything is decided. Two do when they
/// say it is less than half as fast as it should be.
const ENOUGH: usize = 3;
/// The last pictures measured: the middle one of them counts, so a hiccup of
/// the viewer or of its network decides nothing.
const RECENT: usize = 7;
/// An answer nobody answered in this long went with its connection.
const LOST: Duration = Duration::from_secs(5);
/// After an answer without a picture, the next one that only measures.
const ASK_AGAIN: Duration = Duration::from_secs(1);
/// How long pictures stay light at least, and at most when each return to
/// sharp ones failed.
const HOLD: Duration = Duration::from_secs(10);
const LONGEST_HOLD: Duration = Duration::from_secs(120);

struct Sent {
    at: Instant,
    /// Its `frame_seq`; 0 for an answer without a picture.
    seq: u64,
    /// KB of base64; 0 for an answer without a picture.
    kb: f64,
    /// Part of a flow, so its time counts.
    counts: bool,
}

/// The pace of one viewer.
#[derive(Default)]
pub struct Pace {
    /// Answers whose next call has not come, oldest first.
    out: VecDeque<Sent>,
    last_back: Option<Instant>,
    /// There and back without a picture (ms).
    trip: Option<f64>,
    trip_at: Option<Instant>,
    /// When the last answer without a picture left.
    nothing_at: Option<Instant>,
    /// What each KB added (ms), for the last pictures since the last change.
    per_kb: VecDeque<f64>,
    sharp_kb: Option<f64>,
    light_kb: Option<f64>,
    light: bool,
    light_since: Option<Instant>,
    sharp_since: Option<Instant>,
    hold: Option<Duration>,
}

fn blend(old: Option<f64>, new: f64) -> Option<f64> {
    Some(old.map_or(new, |old| old + 0.3 * (new - old)))
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

impl Pace {
    /// Its moving pictures go light.
    pub fn light(&self) -> bool {
        self.light
    }

    /// The picture `seq`, of `kb`, went out.
    pub fn sent(&mut self, now: Instant, seq: u64, kb: f64, light: bool) {
        let flows = self.out.iter().any(|sent| sent.kb > 0.0)
            || self.last_back.is_some_and(|at| now - at <= FLOW);
        let size = if light {
            &mut self.light_kb
        } else {
            &mut self.sharp_kb
        };
        *size = blend(*size, kb);
        self.out.push_back(Sent {
            at: now,
            seq,
            kb,
            counts: flows,
        });
    }

    /// An answer without a picture went out.
    pub fn sent_nothing(&mut self, now: Instant) {
        self.nothing_at = Some(now);
        self.out.push_back(Sent {
            at: now,
            seq: 0,
            kb: 0.0,
            counts: true,
        });
    }

    /// Whether an answer without a picture would tell something: the time of
    /// the way is unknown or old, and nothing else is on it. One that told
    /// nothing (another call came back meanwhile) is not tried again at once:
    /// each costs the viewer a call.
    pub fn wants_the_trip(&self, now: Instant) -> bool {
        self.out.is_empty()
            && self.nothing_at.is_none_or(|at| now - at > ASK_AGAIN)
            && self
                .trip_at
                .is_none_or(|at| now - at > Duration::from_secs(30))
    }

    /// The viewer asked again, has the picture `seen`, and has `waiting` calls
    /// here now. True when its pictures should be light from now on.
    pub fn back(&mut self, now: Instant, seen: u64, waiting: usize) -> bool {
        while self.out.front().is_some_and(|sent| now - sent.at > LOST) {
            self.out.pop_front();
        }
        // Answers come back in their order. Of several that arrived, or were
        // lost with a connection, `seen` says which it has.
        if let Some(at) = self
            .out
            .iter()
            .position(|sent| sent.seq > 0 && sent.seq == seen)
        {
            self.out.drain(..at);
        }
        // Calls that answer nothing: its first ones.
        let Some(sent) = self.out.pop_front() else {
            return false;
        };
        let calls = waiting + self.out.len();
        let took = ms(now - sent.at);
        let alone = self.last_back.is_none_or(|back| back <= sent.at);
        if sent.kb == 0.0 {
            if alone {
                self.trip = blend(self.trip, took).map(|trip| trip.min(took));
                self.trip_at = Some(now);
            }
        } else if let Some(trip) = self.trip {
            // It left after the way there of the picture before it, or right
            // behind it.
            let from = match self.last_back {
                Some(back) if !alone => trip.max(ms(back - sent.at)),
                _ => trip,
            };
            if sent.counts {
                self.per_kb.push_back((took - from).max(0.0) / sent.kb);
                if self.per_kb.len() > RECENT {
                    self.per_kb.pop_front();
                }
            }
            self.trip = Some(trip.min(took));
        }
        self.last_back = Some(now);
        if self.light {
            return false;
        }
        let Some((sharp, light)) = self.pictures_a_second(calls) else {
            return false;
        };
        let enough = match self.per_kb.len() {
            n if n >= ENOUGH => sharp < TOO_SLOW,
            2 => sharp < TOO_SLOW / 2.0,
            _ => false,
        };
        if !enough || light < sharp * WORTH {
            return false;
        }
        // Back to light soon after a return to sharp: it was too early.
        self.hold = Some(match (self.sharp_since, self.hold) {
            (Some(since), Some(hold)) if now - since < hold => (hold * 2).min(LONGEST_HOLD),
            _ => HOLD,
        });
        self.light = true;
        self.light_since = Some(now);
        self.per_kb.clear();
        true
    }

    /// The page rests. True when the pictures go back to sharp ones: this is
    /// the moment to change, as the change costs a few pictures.
    pub fn rest(&mut self, now: Instant, calls: usize) -> bool {
        if !self.light
            || self.per_kb.len() < ENOUGH
            || self
                .light_since
                .is_some_and(|since| now - since < self.hold.unwrap_or(HOLD))
        {
            return false;
        }
        let Some((sharp, light)) = self.pictures_a_second(calls) else {
            return false;
        };
        if sharp < FAST_ENOUGH && light >= sharp * WORTH {
            return false;
        }
        self.light = false;
        self.sharp_since = Some(now);
        self.per_kb.clear();
        true
    }

    /// How many sharp pictures a second get through with `calls` of the
    /// viewer's, and how many light ones.
    fn pictures_a_second(&self, calls: usize) -> Option<(f64, f64)> {
        let trip = self.trip?;
        let mut recent: Vec<f64> = self.per_kb.iter().copied().collect();
        recent.sort_by(f64::total_cmp);
        let per_kb = *recent.get(recent.len().checked_sub(1)? / 2)?;
        // A light picture is a bit over a third of a sharp one of a phone.
        let sharp_kb = self.sharp_kb.or(self.light_kb.map(|kb| kb * 2.7))?;
        let light_kb = self.light_kb.unwrap_or(sharp_kb / 2.7);
        let rate = |kb: f64| {
            let through = kb * per_kb;
            let one_after_another = 1000.0 / through.max(0.1);
            let by_calls = 1000.0 * calls.max(1) as f64 / (trip + through).max(0.1);
            MOST.min(one_after_another).min(by_calls)
        };
        Some((rate(sharp_kb), rate(light_kb)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARP: f64 = 170.0;
    const LIGHT: f64 = 60.0;

    /// A viewer with `calls` calls behind a network of `trip` ms there and
    /// back and `mbps`, watching a page that moves for `seconds` at 30
    /// pictures a second. The pictures it got per second.
    struct Net {
        now: Instant,
        trip: f64,
        mbps: f64,
        calls: usize,
        seq: u64,
    }

    impl Net {
        fn new(trip: f64, mbps: f64) -> Self {
            Self {
                now: Instant::now(),
                trip,
                mbps,
                calls: 2,
                seq: 0,
            }
        }

        fn ms(&mut self, ms: f64) {
            self.now += Duration::from_secs_f64(ms / 1000.0);
        }

        fn moves(&mut self, pace: &mut Pace, seconds: f64) -> f64 {
            let (tick, start) = (1000.0 / 30.0, self.now);
            let mut waiting = self.calls;
            // When each call comes back, and the picture it has then.
            let mut back: VecDeque<(Instant, u64)> = VecDeque::new();
            let mut free = self.now;
            let mut got = 0;
            for _ in 0..(seconds * 30.0) as usize {
                let next = self.now + Duration::from_secs_f64(tick / 1000.0);
                while let Some(&(at, seq)) = back.front().filter(|(at, _)| *at <= next) {
                    back.pop_front();
                    waiting += 1;
                    got += 1;
                    pace.back(at, seq, waiting);
                }
                self.now = next;
                if waiting > 0 {
                    waiting -= 1;
                    self.seq += 1;
                    let kb = if pace.light() { LIGHT } else { SHARP };
                    pace.sent(self.now, self.seq, kb, pace.light());
                    let through = kb * 1024.0 * 8.0 / (self.mbps * 1000.0);
                    free = free.max(self.now) + Duration::from_secs_f64(through / 1000.0);
                    let at = free + Duration::from_secs_f64(self.trip / 1000.0);
                    back.push_back((at, self.seq));
                }
            }
            for (at, seq) in back {
                self.now = self.now.max(at);
                waiting += 1;
                pace.back(at, seq, waiting);
            }
            f64::from(got) / (self.now - start).as_secs_f64()
        }

        /// What a viewer's second call measures before the first picture.
        fn trip(&mut self, pace: &mut Pace) {
            pace.sent_nothing(self.now);
            self.ms(self.trip);
            pace.back(self.now, 0, self.calls);
            self.ms(500.0);
        }
    }

    fn after(trip: f64, mbps: f64, calls: usize) -> (bool, f64) {
        let (mut pace, mut net) = (Pace::default(), Net::new(trip, mbps));
        net.calls = calls;
        net.trip(&mut pace);
        net.moves(&mut pace, 2.0);
        let rate = net.moves(&mut pace, 4.0);
        (pace.light(), rate)
    }

    #[test]
    fn a_network_that_takes_sharp_pictures_gets_them() {
        assert!(!after(2.0, 1000.0, 2).0);
        assert!(!after(40.0, 100.0, 2).0);
    }

    #[test]
    fn a_narrow_network_gets_light_ones_and_more_of_them() {
        let (light, rate) = after(40.0, 20.0, 2);
        assert!(light);
        assert!(rate > 24.0, "{rate}");
        let (light, rate) = after(40.0, 5.0, 2);
        assert!(light);
        assert!(rate > 9.0, "{rate}");
    }

    /// A far network with room: small pictures would come as seldom.
    #[test]
    fn a_far_network_that_is_wide_keeps_them_sharp() {
        let (light, rate) = after(150.0, 300.0, 2);
        assert!(!light, "{rate}");
    }

    #[test]
    fn one_hiccup_changes_nothing() {
        let (mut pace, mut net) = (Pace::default(), Net::new(5.0, 200.0));
        net.trip(&mut pace);
        net.moves(&mut pace, 1.0);
        net.mbps = 2.0;
        net.moves(&mut pace, 0.05);
        net.mbps = 200.0;
        net.moves(&mut pace, 1.0);
        assert!(!pace.light());
    }

    #[test]
    fn it_returns_to_sharp_ones_at_rest_and_not_before_a_while() {
        let (mut pace, mut net) = (Pace::default(), Net::new(20.0, 10.0));
        net.trip(&mut pace);
        net.moves(&mut pace, 2.0);
        assert!(pace.light());
        net.mbps = 300.0;
        net.moves(&mut pace, 3.0);
        assert!(!pace.rest(net.now, 2), "too soon after the change");
        net.moves(&mut pace, 8.0);
        assert!(pace.light(), "it changes only when the page rests");
        assert!(pace.rest(net.now, 2));
        assert!(!pace.light());
        net.moves(&mut pace, 3.0);
        assert!(!pace.light());
    }

    /// An empty answer that measured nothing is not repeated at every call.
    #[test]
    fn a_measure_that_failed_waits_before_the_next() {
        let (mut pace, net) = (Pace::default(), Net::new(40.0, 5.0));
        let at = |ms: u64| net.now + Duration::from_millis(ms);
        assert!(pace.wants_the_trip(at(0)));
        // A call sent before it comes back first, so it is not the measure.
        pace.back(at(5), 0, 1);
        pace.sent(at(1), 1, 100.0, true);
        pace.sent_nothing(at(2));
        pace.back(at(10), 1, 1);
        pace.back(at(20), 1, 1);
        assert!(!pace.wants_the_trip(at(30)));
        assert!(pace.wants_the_trip(at(1100)));
    }

    /// Without the way there and back nothing tells a far network from a
    /// narrow one.
    #[test]
    fn nothing_is_decided_before_the_trip_is_known() {
        let (mut pace, mut net) = (Pace::default(), Net::new(40.0, 5.0));
        assert!(pace.wants_the_trip(net.now));
        net.moves(&mut pace, 3.0);
        assert!(!pace.light());
    }
}
