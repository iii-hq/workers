//! History: fixed rings per series, `f32`, `NaN` for a gap.
//!
//! | Tier | Step | Points | Covers | Filled |
//! |---|---|---|---|---|
//! | 0 | 1 s | 120 | 2 min | only while observed |
//! | 1 | 10 s | 90 | 15 min | always: the mean of the samples in each 10 s |
//! | 2 | 1 min | 60 | 1 h | the mean of the tier-1 points of each minute |
//! | 3 | 15 min | 96 | 24 h | the mean of the tier-2 points of each quarter |
//!
//! A point belongs to a slot of wall-clock time (`at / step`). Each tier
//! keeps the slot being filled as a running sum; when a sample lands in a
//! later slot the sum closes into the ring as a mean, and tiers 1 and 2
//! pass that mean up. A slot nothing landed in is a gap. The open slot is
//! readable too: a window ends with the mean of what arrived so far.
//!
//! 366 points of 4 bytes, about 1.5 KB a series. History lives in memory
//! only.

use std::collections::HashMap;

/// `(step in ms, points)` of each tier.
pub const TIERS: [(i64, usize); 4] = [(1_000, 120), (10_000, 90), (60_000, 60), (900_000, 96)];

/// No slot written yet.
const NONE: i64 = i64::MIN;

/// A window of history and the tier that serves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// The last 60 seconds of tier 0.
    M1,
    /// Tier 1, 15 minutes.
    M15,
    /// Tier 2, one hour.
    H1,
    /// Tier 3, 24 hours.
    H24,
}

impl Window {
    /// `(tier, points)`.
    pub fn tier(self) -> (usize, usize) {
        match self {
            Window::M1 => (0, 60),
            Window::M15 => (1, 90),
            Window::H1 => (2, 60),
            Window::H24 => (3, 96),
        }
    }

    pub fn step_ms(self) -> i64 {
        TIERS[self.tier().0].0
    }
}

#[derive(Debug, Clone)]
struct Tier {
    step: i64,
    ring: Box<[f32]>,
    /// The newest closed slot in `ring`.
    head: i64,
    /// The open slot and its running sum.
    open: i64,
    sum: f64,
    n: u32,
}

impl Tier {
    fn new(step: i64, len: usize) -> Self {
        Self {
            step,
            ring: vec![f32::NAN; len].into_boxed_slice(),
            head: NONE,
            open: NONE,
            sum: 0.0,
            n: 0,
        }
    }

    fn len(&self) -> i64 {
        self.ring.len() as i64
    }

    fn index(&self, slot: i64) -> usize {
        slot.rem_euclid(self.len()) as usize
    }

    /// Writes a closed slot, leaving gaps for the slots skipped since the
    /// head. A slot older than the ring holds is dropped.
    fn write(&mut self, slot: i64, value: f32) {
        if self.head == NONE {
            self.head = slot;
        } else if slot > self.head {
            let skipped = (slot - self.head - 1).min(self.len());
            for s in (slot - skipped)..slot {
                let i = self.index(s);
                self.ring[i] = f32::NAN;
            }
            self.head = slot;
        } else if slot <= self.head - self.len() {
            return;
        }
        let i = self.index(slot);
        self.ring[i] = value;
    }

    /// Adds `value` to `slot`'s sum. Returns the slot and mean it closed,
    /// when `slot` is past the open one. A sample older than the open slot
    /// (the clock went back) is dropped.
    fn add(&mut self, slot: i64, value: f32) -> Option<(i64, f32)> {
        let mut closed = None;
        if self.n > 0 && slot != self.open {
            if slot < self.open {
                return None;
            }
            closed = Some((self.open, (self.sum / f64::from(self.n)) as f32));
        }
        if let Some((s, mean)) = closed {
            self.write(s, mean);
            self.n = 0;
            self.sum = 0.0;
        }
        self.open = slot;
        self.sum += f64::from(value);
        self.n += 1;
        closed
    }

    /// The closed value of `slot`, or `NaN`.
    fn closed(&self, slot: i64) -> f32 {
        if self.head == NONE || slot > self.head || slot <= self.head - self.len() {
            return f32::NAN;
        }
        self.ring[self.index(slot)]
    }
}

/// The four tiers of one series.
#[derive(Debug, Clone)]
pub struct Rings {
    tiers: [Tier; 4],
    /// When a sample last reached it, ms.
    last_at: i64,
}

impl Default for Rings {
    fn default() -> Self {
        Self::new()
    }
}

impl Rings {
    pub fn new() -> Self {
        Self {
            tiers: TIERS.map(|(step, len)| Tier::new(step, len)),
            last_at: NONE,
        }
    }

    /// One sample at `at` ms. `fine`: the sample feeds tier 0 too (it was
    /// taken while observed). A `NaN` sample leaves a gap.
    pub fn push(&mut self, at: i64, value: f32, fine: bool) {
        if !value.is_finite() {
            return;
        }
        self.last_at = at;
        if fine {
            let slot = at.div_euclid(self.tiers[0].step);
            self.tiers[0].add(slot, value);
        }
        let mut carry = Some((at.div_euclid(self.tiers[1].step), value));
        let mut k = 1;
        while let Some((slot, v)) = carry {
            let closed = self.tiers[k].add(slot, v);
            k += 1;
            if k >= self.tiers.len() {
                break;
            }
            // A closed mean is one point of the next tier's slot.
            carry = closed.map(|(s, mean)| {
                let start = s * self.tiers[k - 1].step;
                (start.div_euclid(self.tiers[k].step), mean)
            });
        }
    }

    /// The value of tier `k` at `slot`: the closed mean, or for the open
    /// slot the mean of what arrived so far (in tiers 2 and 3 the open
    /// slot below counts as one more point).
    pub fn value(&self, k: usize, slot: i64) -> f32 {
        let tier = &self.tiers[k];
        let (mut sum, mut n) = if tier.n > 0 && tier.open == slot {
            (tier.sum, tier.n)
        } else {
            (0.0, 0)
        };
        if k >= 2 {
            let below = &self.tiers[k - 1];
            if below.n > 0 && (below.open * below.step).div_euclid(tier.step) == slot {
                let partial = self.value(k - 1, below.open);
                if partial.is_finite() {
                    sum += f64::from(partial);
                    n += 1;
                }
            }
        }
        if n > 0 {
            (sum / f64::from(n)) as f32
        } else {
            tier.closed(slot)
        }
    }

    /// `points` values of tier `k` ending with slot `end`, oldest first.
    pub fn window(&self, k: usize, points: usize, end: i64) -> Vec<f32> {
        (0..points as i64)
            .map(|i| self.value(k, end - (points as i64 - 1 - i)))
            .collect()
    }

    pub fn last_at(&self) -> Option<i64> {
        (self.last_at != NONE).then_some(self.last_at)
    }
}

/// The rings of every series, by key.
#[derive(Debug, Default)]
pub struct History {
    rings: Vec<Rings>,
    keys: Vec<String>,
    index: HashMap<String, usize>,
    /// When the last sample was taken, ms: where every window ends.
    last_at: Option<i64>,
}

/// A window of history, as `system::history` answers it.
#[derive(Debug, Clone, PartialEq)]
pub struct Slice {
    pub step_ms: i64,
    /// The start of the newest point's slot, ms since the epoch.
    pub end_at: i64,
    /// `(key, points)`, oldest point first, `NaN` for a gap.
    pub series: Vec<(String, Vec<f32>)>,
}

impl History {
    /// The ring index of `key`, made on first use.
    pub fn ensure(&mut self, key: &str) -> usize {
        if let Some(&i) = self.index.get(key) {
            return i;
        }
        self.rings.push(Rings::new());
        self.keys.push(key.to_string());
        self.index.insert(key.to_string(), self.rings.len() - 1);
        self.rings.len() - 1
    }

    pub fn push(&mut self, ring: usize, at: i64, value: f32, fine: bool) {
        self.rings[ring].push(at, value, fine);
    }

    /// Marks a sample taken at `at`, whatever it carried.
    pub fn mark(&mut self, at: i64) {
        self.last_at = Some(self.last_at.map_or(at, |last| last.max(at)));
    }

    pub fn len(&self) -> usize {
        self.rings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rings.is_empty()
    }

    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// Drops the series no sample reached for longer than the 24-hour tier
    /// holds. Ring indices change: callers look their keys up again.
    pub fn prune(&mut self, now: i64) {
        let horizon = TIERS[3].0 * TIERS[3].1 as i64 + TIERS[3].0;
        let keep: Vec<bool> = self
            .rings
            .iter()
            .map(|r| r.last_at().is_none_or(|at| now - at <= horizon))
            .collect();
        if keep.iter().all(|k| *k) {
            return;
        }
        let mut i = 0;
        self.rings.retain(|_| {
            i += 1;
            keep[i - 1]
        });
        let mut i = 0;
        self.keys.retain(|_| {
            i += 1;
            keep[i - 1]
        });
        self.index = self
            .keys
            .iter()
            .enumerate()
            .map(|(i, k)| (k.clone(), i))
            .collect();
    }

    /// The window of each of `keys` (every series when empty) that has a
    /// ring; unknown keys are left out.
    pub fn slice(&self, keys: &[String], window: Window) -> Slice {
        let (k, points) = window.tier();
        let step = window.step_ms();
        let end_slot = self.last_at.map_or(0, |at| at.div_euclid(step));
        let pick = |key: &String| self.index.get(key).map(|&i| (key.clone(), i));
        let chosen: Vec<(String, usize)> = if keys.is_empty() {
            self.keys.iter().filter_map(pick).collect()
        } else {
            keys.iter().filter_map(pick).collect()
        };
        Slice {
            step_ms: step,
            end_at: end_slot * step,
            series: chosen
                .into_iter()
                .map(|(key, i)| (key, self.rings[i].window(k, points, end_slot)))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1_000;
    /// A moment aligned to every tier (a multiple of 15 minutes), with each
    /// sample taken in the middle of its second.
    const T0: i64 = 1_764_400_500_000;

    fn finite(points: &[f32]) -> Vec<f32> {
        points.iter().copied().filter(|v| v.is_finite()).collect()
    }

    #[test]
    fn observed_seconds_fill_every_tier_with_means() {
        let mut rings = Rings::new();
        // 15 minutes of one sample a second, the value being the minute.
        for i in 0..900 {
            rings.push(T0 + i * S + 500, (i / 60) as f32, true);
        }
        let end = T0 + 899 * S + 500;
        // Tier 0: the last 120 seconds are minutes 13 and 14.
        let fine = rings.window(0, 120, end / S);
        assert_eq!(fine.len(), 120);
        assert!(fine[..60].iter().all(|v| *v == 13.0));
        assert!(fine[60..].iter().all(|v| *v == 14.0));
        // Tier 1: 90 ten-second means, each a whole minute's value.
        let ten = rings.window(1, 90, end / (10 * S));
        assert_eq!(finite(&ten).len(), 90);
        assert_eq!(ten[0], 0.0);
        assert_eq!(ten[89], 14.0, "the open slot reads as its running mean");
        // Tier 2: one point a minute, the mean of its six tier-1 points.
        let minutes = rings.window(2, 60, end / (60 * S));
        let m = finite(&minutes);
        assert_eq!(m, (0..15).map(|v| v as f32).collect::<Vec<_>>());
        // Tier 3: the quarter so far, as one open point.
        let quarters = rings.window(3, 96, end / (900 * S));
        assert_eq!(finite(&quarters), vec![7.0]);
    }

    #[test]
    fn unobserved_samples_leave_tier_0_empty_and_fill_tier_1() {
        let mut rings = Rings::new();
        // Every 10 s at x5 s, for two minutes, unobserved.
        for i in 0..12 {
            rings.push(T0 + 5 * S + i * 10 * S, i as f32, false);
        }
        let end = T0 + 5 * S + 11 * 10 * S;
        assert!(finite(&rings.window(0, 60, end / S)).is_empty());
        let ten = rings.window(1, 90, end / (10 * S));
        assert_eq!(finite(&ten), (0..12).map(|v| v as f32).collect::<Vec<_>>());
        assert!(
            ten[..78].iter().all(|v| v.is_nan()),
            "before the start: gaps"
        );
    }

    #[test]
    fn a_pause_is_a_gap_in_every_tier_it_spans() {
        let mut rings = Rings::new();
        for i in 0..60 {
            rings.push(T0 + i * S + 500, 1.0, true);
        }
        // Nothing for five minutes, then a minute more.
        for i in 360..420 {
            rings.push(T0 + i * S + 500, 3.0, true);
        }
        let end = T0 + 419 * S + 500;
        let ten = rings.window(1, 90, end / (10 * S));
        let tail = &ten[90 - 42..];
        assert!(tail[..6].iter().all(|v| *v == 1.0));
        assert!(tail[6..36].iter().all(|v| v.is_nan()), "{tail:?}");
        assert!(tail[36..].iter().all(|v| *v == 3.0));
        let minutes = rings.window(2, 60, end / (60 * S));
        let tail = &minutes[60 - 7..];
        assert_eq!(tail[0], 1.0);
        assert!(tail[1..6].iter().all(|v| v.is_nan()));
        assert_eq!(tail[6], 3.0);
    }

    #[test]
    fn a_late_second_does_not_open_a_gap() {
        let mut rings = Rings::new();
        // Samples drift late within their second: still one per slot.
        for i in 0..30 {
            rings.push(T0 + i * S + 500 + (i % 7) * 60, 2.0, true);
        }
        let end = T0 + 29 * S + 500;
        let fine = rings.window(0, 30, end / S);
        assert!(fine.iter().all(|v| *v == 2.0), "{fine:?}");
    }

    #[test]
    fn the_ring_wraps_and_forgets_what_it_cannot_hold() {
        let mut rings = Rings::new();
        for i in 0..300 {
            rings.push(T0 + i * S + 500, i as f32, true);
        }
        let end = (T0 + 299 * S + 500) / S;
        let fine = rings.window(0, 120, end);
        assert_eq!(fine[0], 180.0);
        assert_eq!(fine[119], 299.0);
        // Beyond the ring's reach (120 closed slots and the open one):
        // gaps, not stale values.
        let wide = rings.window(0, 240, end);
        assert!(wide[..119].iter().all(|v| v.is_nan()));
        assert_eq!(wide[119], 179.0);
        assert!(rings.value(0, end + 1).is_nan());
    }

    #[test]
    fn nan_samples_are_gaps_and_the_clock_going_back_is_ignored() {
        let mut rings = Rings::new();
        rings.push(T0 + 500, 1.0, true);
        rings.push(T0 + S + 500, f32::NAN, true);
        rings.push(T0 + 2 * S + 500, 3.0, true);
        rings.push(T0 + 500, 9.0, true);
        let w = rings.window(0, 3, (T0 + 2 * S) / S);
        assert_eq!(w[0], 1.0);
        assert!(w[1].is_nan());
        assert_eq!(w[2], 3.0);
    }

    #[test]
    fn each_window_has_its_tier_step_and_length() {
        let mut history = History::default();
        let cpu = history.ensure("cpu");
        let ram = history.ensure("ram");
        assert_eq!(history.ensure("cpu"), cpu);
        for i in 0..120 {
            let at = T0 + i * S + 500;
            history.push(cpu, at, 50.0, true);
            history.push(ram, at, 20.0, true);
            history.mark(at);
        }
        for (window, step, points) in [
            (Window::M1, 1_000, 60),
            (Window::M15, 10_000, 90),
            (Window::H1, 60_000, 60),
            (Window::H24, 900_000, 96),
        ] {
            let slice = history.slice(&["cpu".into(), "nope".into()], window);
            assert_eq!(slice.step_ms, step);
            assert_eq!(slice.series.len(), 1, "unknown keys are left out");
            assert_eq!(slice.series[0].0, "cpu");
            assert_eq!(slice.series[0].1.len(), points);
            assert_eq!(*slice.series[0].1.last().unwrap(), 50.0);
            assert_eq!(slice.end_at % step, 0);
            assert!(slice.end_at <= T0 + 119 * S + 500);
        }
        let all = history.slice(&[], Window::M1);
        assert_eq!(all.series.len(), 2);
        // Asked right after the first observer: mostly gaps.
        let mut fresh = History::default();
        let i = fresh.ensure("cpu");
        fresh.push(i, T0 + 500, 10.0, true);
        fresh.mark(T0 + 500);
        let slice = fresh.slice(&[], Window::M1);
        assert_eq!(finite(&slice.series[0].1), vec![10.0]);
    }

    #[test]
    fn series_nothing_reached_for_a_day_are_dropped() {
        let mut history = History::default();
        let gone = history.ensure("net.rx:usb0");
        let kept = history.ensure("cpu");
        history.push(gone, T0, 1.0, false);
        history.push(kept, T0 + 25 * 3_600 * S, 1.0, false);
        history.prune(T0 + 25 * 3_600 * S);
        assert_eq!(history.keys(), ["cpu".to_string()]);
        assert_eq!(history.ensure("cpu"), 0);
    }
}
