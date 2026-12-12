//! CPU: `/proc/stat` (the aggregate `cpu` line and each `cpuN`) and the
//! clock of each core.

use super::{Root, fields, lines, parse_u64};

/// Jiffies busy and in all since boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    pub busy: u64,
    pub total: u64,
}

impl Times {
    /// Percent busy between `prev` and these. Busy is summed from the busy
    /// fields rather than total minus idle: iowait can go backwards (it does
    /// in a guest), the others cannot.
    pub fn usage_since(self, prev: Times) -> f32 {
        let total = self.total.saturating_sub(prev.total);
        if total == 0 {
            return f32::NAN;
        }
        let busy = self.busy.saturating_sub(prev.busy).min(total);
        (busy as f64 / total as f64 * 100.0) as f32
    }
}

/// The `cpu` line: user nice system idle iowait irq softirq steal (guest
/// time is inside user). Busy is user + nice + system + irq + softirq +
/// steal; iowait counts as idle.
pub fn parse_stat(data: &[u8]) -> Option<Times> {
    let line = lines(data).next()?;
    let mut f = fields(line);
    if f.next()? != b"cpu" {
        return None;
    }
    times(f)
}

fn times<'a>(f: impl Iterator<Item = &'a [u8]>) -> Option<Times> {
    let mut v = [0u64; 8];
    for (slot, field) in v.iter_mut().zip(f) {
        *slot = parse_u64(field)?;
    }
    let [user, nice, system, idle, iowait, irq, softirq, steal] = v;
    let busy = user + nice + system + irq + softirq + steal;
    Some(Times {
        busy,
        total: busy + idle + iowait,
    })
}

/// Each `cpuN` line (an online logical CPU): its number and times, in the
/// file's order (by number).
pub fn cores(data: &[u8]) -> impl Iterator<Item = (u32, Times)> {
    lines(data)
        .skip(1)
        .take_while(|l| l.starts_with(b"cpu"))
        .filter_map(|line| {
            let mut f = fields(line);
            let n = f.next()?.strip_prefix(b"cpu")?;
            let n = u32::try_from(parse_u64(n)?).ok()?;
            Some((n, times(f)?))
        })
}

/// The online CPUs: the `cpuN` lines.
pub fn count_threads(data: &[u8]) -> u32 {
    cores(data).count() as u32
}

/// The fastest core now, MHz: the highest `scaling_cur_freq`, else the
/// highest `cpu MHz` of `/proc/cpuinfo`.
pub fn max_mhz(root: &Root) -> Option<u32> {
    let mut best: Option<u64> = None;
    if let Ok(entries) = std::fs::read_dir(root.path("sys/devices/system/cpu")) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !(name.starts_with("cpu") && name[3..].bytes().all(|b| b.is_ascii_digit()))
                || name.len() == 3
            {
                continue;
            }
            let khz = std::fs::read(entry.path().join("cpufreq/scaling_cur_freq"))
                .ok()
                .and_then(|b| parse_u64(&b));
            if let Some(khz) = khz {
                best = Some(best.map_or(khz, |b| b.max(khz)));
            }
        }
    }
    if let Some(khz) = best {
        return u32::try_from(khz / 1000).ok();
    }
    let cpuinfo = std::fs::read_to_string(root.path("proc/cpuinfo")).ok()?;
    cpuinfo
        .lines()
        .filter(|l| l.starts_with("cpu MHz"))
        .filter_map(|l| l.split(':').nth(1)?.trim().parse::<f64>().ok())
        .fold(None, |best: Option<f64>, v| {
            Some(best.map_or(v, |b| b.max(v)))
        })
        .map(|mhz| mhz.round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_leaves_idle_and_iowait_out() {
        let t = parse_stat(b"cpu  100 5 50 1000 20 3 2 1 7 0\ncpu0 1 2 3 4 5 6 7 8 0 0\n").unwrap();
        assert_eq!(t.busy, 161);
        assert_eq!(t.total, 1181);
        assert!(parse_stat(b"cpu0 1 2 3\n").is_none());
        assert!(parse_stat(b"").is_none());
    }

    #[test]
    fn usage_is_the_busy_share_of_the_time_between_two_readings() {
        let a = Times {
            busy: 100,
            total: 1000,
        };
        let b = Times {
            busy: 150,
            total: 1200,
        };
        assert_eq!(b.usage_since(a), 25.0);
        assert!(a.usage_since(a).is_nan());
        assert_eq!(
            count_threads(
                b"cpu 1 1 1 1 1 1 1 1\ncpu0 1 1 1 1 1 1 1 1\ncpu1 1 1 1 1 1 1 1 1\nintr 5\n"
            ),
            2
        );
    }

    #[test]
    fn each_logical_cpu_has_its_times() {
        let stat = b"cpu  100 5 50 1000 20 3 2 1 7 0\ncpu0 10 0 5 100 2 0 0 0 0 0\ncpu3 20 0 0 80 0 0 0 0 0 0\nintr 1 2 3\nctxt 9\n";
        let all: Vec<(u32, Times)> = cores(stat).collect();
        assert_eq!(
            all,
            [
                (
                    0,
                    Times {
                        busy: 15,
                        total: 117
                    }
                ),
                (
                    3,
                    Times {
                        busy: 20,
                        total: 100
                    }
                )
            ]
        );
    }
}
