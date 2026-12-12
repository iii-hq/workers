//! Pressure stall information: `/proc/pressure/{cpu,memory,io}`. The
//! `some` line's `total=` is the µs at least one task stalled since boot;
//! the sampler turns two readings into the percent of the time between
//! them (not the kernel's `avg10`, which lags by design).
//!
//! A kernel built without PSI has no such files; one booted with `psi=0`
//! has them but refuses to read them: either way, no series.

use super::{lines, parse_u64};

/// The files, in the order of the `psi.cpu`, `psi.mem`, `psi.io` series.
pub const FILES: [&str; 3] = [
    "proc/pressure/cpu",
    "proc/pressure/memory",
    "proc/pressure/io",
];

/// The `some total=` count, µs.
pub fn parse_some_total(data: &[u8]) -> Option<u64> {
    let line = lines(data).find(|l| l.starts_with(b"some "))?;
    let at = line.windows(6).position(|w| w == b"total=")?;
    let rest = &line[at + 6..];
    let end = rest
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(rest.len());
    parse_u64(&rest[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_some_total_is_the_stalled_microseconds() {
        let cpu = b"some avg10=0.00 avg60=0.15 avg300=0.31 total=91164339056\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
        assert_eq!(parse_some_total(cpu), Some(91_164_339_056));
        assert_eq!(parse_some_total(b"full avg10=0.00 total=5\n"), None);
        assert_eq!(parse_some_total(b""), None);
    }
}
