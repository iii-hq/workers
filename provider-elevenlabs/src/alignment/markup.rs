//! Remove only the directions the selected voice model interprets.
//! See <https://elevenlabs.io/docs/help-center/technical/do-pauses-and-ssml-phoneme-tags-work-with-the-api>

/// Whether the model reads bracketed audio tags (Eleven v3 and later).
pub(super) fn reads_audio_tags(model: &str) -> bool {
    model
        .strip_prefix("eleven_v")
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .and_then(|generation| generation.parse::<u32>().ok())
        .is_some_and(|generation| generation >= 3)
}

/// A pause or a pronunciation tag, without its angle brackets. Keep
/// ordinary comparisons, unknown elements and the word inside a phoneme.
fn ssml_tag(inner: &[char], model: &str) -> bool {
    let tag: String = inner.iter().collect();
    let tag = tag.trim_end();
    let name = tag.split(char::is_whitespace).next().unwrap_or_default();
    match name {
        "break" | "break/" => tag.ends_with('/'),
        "phoneme" | "/phoneme" => matches!(model, "eleven_flash_v2" | "eleven_turbo_v2"),
        _ => false,
    }
}

/// One flag per character, so removing markup preserves the original
/// indices into the service's timing arrays.
pub(super) fn tag_mask(chars: &[char], model: &str) -> Vec<bool> {
    let audio_tags = reads_audio_tags(model);
    let (left, right) = if audio_tags { ('[', ']') } else { ('<', '>') };
    let mut mask = vec![false; chars.len()];
    let mut open = None;
    for (i, &c) in chars.iter().enumerate() {
        if c == left {
            open = Some(i);
        } else if c == right {
            if let Some(start) = open.take()
                && (audio_tags || ssml_tag(&chars[start + 1..i], model))
            {
                mask[start..=i].fill(true);
            }
        } else if audio_tags && matches!(c, '\n' | '\r') {
            open = None;
        }
    }
    mask
}
