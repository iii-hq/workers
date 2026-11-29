//! Memory: `/proc/meminfo`. Used is total − available.

use super::{fields, lines, parse_u64};
use crate::reading::Memory;

/// `MemTotal`, `MemAvailable`, `SwapTotal` and `SwapFree`, in bytes.
pub fn parse_meminfo(data: &[u8]) -> Option<Memory> {
    let (mut total, mut available, mut swap_total, mut swap_free) = (None, None, None, None);
    for line in lines(data) {
        let mut f = fields(line);
        let (Some(key), Some(kb)) = (f.next(), f.next()) else {
            continue;
        };
        let slot = match key {
            b"MemTotal:" => &mut total,
            b"MemAvailable:" => &mut available,
            b"SwapTotal:" => &mut swap_total,
            b"SwapFree:" => &mut swap_free,
            _ => continue,
        };
        *slot = parse_u64(kb).map(|kb| kb * 1024);
        if total.is_some() && available.is_some() && swap_total.is_some() && swap_free.is_some() {
            break;
        }
    }
    Some(Memory {
        total: total?,
        available: available?,
        swap_total: swap_total.unwrap_or(0),
        swap_free: swap_free.unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_numbers_in_bytes() {
        let m = parse_meminfo(
            b"MemTotal:       65536000 kB\nMemFree:  1 kB\nMemAvailable:   37224448 kB\nSwapTotal:       8388604 kB\nSwapFree:        8388604 kB\n",
        )
        .unwrap();
        assert_eq!(m.total, 65_536_000 * 1024);
        assert_eq!(m.available, 37_224_448 * 1024);
        assert_eq!(m.swap_total, m.swap_free);
        assert!(parse_meminfo(b"MemFree: 1 kB\n").is_none());
    }
}
