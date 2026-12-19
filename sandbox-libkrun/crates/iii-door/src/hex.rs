//! Lowercase hex, the only hex form in every door file (key ids, public
//! keys, seeds, pins). Uppercase is refused.

/// Decode exactly `2 * N` lowercase hex digits.
pub fn decode_lower<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    if text.len() != 2 * N {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; N];
    for (i, pair) in text.chunks_exact(2).enumerate() {
        out[i] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(out)
}

/// Lowercase hex of `bytes`.
pub fn encode_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    out
}

/// Whether `text` is all lowercase hex digits.
pub fn is_lower_hex(text: &[u8]) -> bool {
    text.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercase_only() {
        assert_eq!(decode_lower::<2>(b"00ff"), Some([0, 255]));
        assert_eq!(decode_lower::<2>(b"00FF"), None);
        assert_eq!(decode_lower::<2>(b"00f"), None);
        assert_eq!(encode_lower(&[0, 255, 16]), "00ff10");
    }

    #[test]
    fn every_byte_round_trips_and_nothing_else_decodes() {
        for b in 0..=255u8 {
            let text = encode_lower(&[b]);
            assert_eq!(decode_lower::<1>(text.as_bytes()), Some([b]));
            assert!(is_lower_hex(text.as_bytes()));
        }
        for c in 0..=255u8 {
            let ok = matches!(c, b'0'..=b'9' | b'a'..=b'f');
            assert_eq!(decode_lower::<1>(&[c, b'0']).is_some(), ok, "{c}");
            assert_eq!(decode_lower::<1>(&[b'0', c]).is_some(), ok, "{c}");
            assert_eq!(is_lower_hex(&[c]), ok, "{c}");
        }
        assert_eq!(decode_lower::<0>(b""), Some([]));
        assert_eq!(decode_lower::<1>(b"0"), None);
        assert_eq!(decode_lower::<1>(b"000"), None);
    }
}
