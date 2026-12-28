//! Count encoded JSON bytes without allocating the encoded representation.
use serde_json::Value;
use std::fmt::{self, Write};

/// `None` when the compact JSON of `value` is longer than `limit` bytes. A
/// `Value` always serializes, so the limit is the one way to fail.
pub(crate) fn size_within(value: &Value, limit: usize) -> Option<usize> {
    struct Counter {
        used: usize,
        limit: usize,
    }
    impl Write for Counter {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            if text.len() > self.limit.saturating_sub(self.used) {
                return Err(fmt::Error);
            }
            self.used += text.len();
            Ok(())
        }
    }
    let mut counter = Counter { used: 0, limit };
    // `Display` of a `Value` is its compact JSON.
    write!(counter, "{value}").ok().map(|()| counter.used)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_encoded_size_with_unicode_and_escapes() {
        let value =
            serde_json::json!({"s":"中文\n\\\"","n":18446744073709551615u64,"v":[true,null,1.25]});
        let len = serde_json::to_vec(&value).unwrap().len();
        assert_eq!(size_within(&value, len), Some(len));
        assert_eq!(size_within(&value, len - 1), None);
    }
}
