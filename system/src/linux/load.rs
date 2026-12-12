//! Load averages (`/proc/loadavg`) and uptime (`/proc/uptime`).

use super::{fields, parse_f32, parse_u64};

pub fn parse_loadavg(data: &[u8]) -> Option<[f32; 3]> {
    let mut f = fields(data);
    Some([
        parse_f32(f.next()?)?,
        parse_f32(f.next()?)?,
        parse_f32(f.next()?)?,
    ])
}

/// Seconds since boot.
pub fn parse_uptime(data: &[u8]) -> Option<u64> {
    let secs = fields(data).next()?;
    parse_u64(secs.split(|&b| b == b'.').next()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_averages_and_the_seconds_since_boot() {
        assert_eq!(
            parse_loadavg(b"0.28 2.08 4.02 2/1234 5678\n"),
            Some([0.28, 2.08, 4.02])
        );
        assert_eq!(parse_loadavg(b"0.28\n"), None);
        assert_eq!(parse_uptime(b"381200.12 123.45\n"), Some(381_200));
    }
}
