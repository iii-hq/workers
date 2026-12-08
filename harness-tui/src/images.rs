//! Pasted images. The message field holds only text: an attached image is
//! named in it by an `[Image #N]` placeholder, which resolves to the stored
//! picture when the message is sent.

/// What every placeholder starts with; the image number and `]` follow.
const PLACEHOLDER_PREFIX: &str = "[Image #";

/// The longest placeholder, `[Image #4294967295]`, in characters: how far an
/// edit looks for one around the cursor.
pub const PLACEHOLDER_MAX_CHARS: usize = 19;

/// The image number `token` names when it is exactly one placeholder.
pub fn parse_placeholder(token: &str) -> Option<u32> {
    let digits = token.strip_prefix(PLACEHOLDER_PREFIX)?.strip_suffix(']')?;
    // `parse` alone would take a leading `+`.
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_placeholder_reads_the_image_number() {
        assert_eq!(parse_placeholder("[Image #12]"), Some(12));
    }

    #[test]
    fn parse_placeholder_refuses_anything_else() {
        let refused: Vec<Option<u32>> = ["[Image #]", "[Image #+1]", "[Image #1] ", "[image #1]"]
            .iter()
            .map(|token| parse_placeholder(token))
            .collect();
        assert_eq!(refused, vec![None; 4]);
    }

    #[test]
    fn the_longest_placeholder_fits_the_search_window() {
        assert_eq!(
            format!("{PLACEHOLDER_PREFIX}{}]", u32::MAX).chars().count(),
            PLACEHOLDER_MAX_CHARS
        );
    }
}
