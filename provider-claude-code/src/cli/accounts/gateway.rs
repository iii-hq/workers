//! A gateway in front of Claude Code can refuse a request with a rate limit
//! that says when to try again. The proxy doesn't see it.

use std::sync::LazyLock;

use regex::Regex;

use super::Failure;

const LONG_PAUSE_MS: u64 = 120_000;
const MAX_PAUSE_MS: u64 = 32 * 86_400_000;

pub(super) fn limit(message: &str, timestamp: Option<&str>) -> Option<Failure> {
    let (before, tail) = message.trim_end().rsplit_once("retry after ")?;
    let duration = if before.ends_with('(') {
        tail.strip_suffix(')')?
    } else if before.ends_with('[') {
        tail.strip_suffix(']')?
    } else if before.is_empty() || before.ends_with(char::is_whitespace) {
        tail
    } else {
        return None;
    };
    let pause = duration_ms(duration)?;
    if !(LONG_PAUSE_MS..=MAX_PAUSE_MS).contains(&pause) {
        return None;
    }
    // A reread must not start the wait again.
    let at = crate::cli::background::timestamp_ms(timestamp.filter(|s| s.is_ascii())?)?;
    Some(Failure::GatewayLimit {
        resets_at_ms: at.checked_add(pause)?,
    })
}

/// Whole seconds or a Go duration. Keep fractions exact at the two-minute boundary.
fn duration_ms(mut text: &str) -> Option<u64> {
    if text.bytes().all(|b| b.is_ascii_digit()) {
        return text.parse::<u64>().ok()?.checked_mul(1000);
    }
    static PART: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([0-9]+)(?:\.([0-9]+))?(h|ms|m|s|us|µs|ns)").unwrap());
    let mut total = 0u64;
    let mut previous = u64::MAX;
    while !text.is_empty() {
        let part = PART.captures(text)?;
        let unit = match &part[3] {
            "h" => 3_600_000_000_000,
            "m" => 60_000_000_000,
            "s" => 1_000_000_000,
            "ms" => 1_000_000,
            "us" | "µs" => 1000,
            "ns" => 1,
            _ => return None,
        };
        if unit >= previous {
            return None;
        }
        previous = unit;
        let whole = part[1].parse::<u64>().ok()?.checked_mul(unit)?;
        let fraction = part.get(2).map_or(0, |digits| {
            digits
                .as_str()
                .bytes()
                .rev()
                .fold(0, |n, b| (n + u64::from(b - b'0') * unit) / 10)
        });
        total = total.checked_add(whole)?.checked_add(fraction)?;
        text = &text[part[0].len()..];
    }
    Some(total / 1_000_000)
}
