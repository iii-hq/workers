//! Word timings out of ElevenLabs' character alignment.
//!
//! `POST /text-to-speech/{voice}/with-timestamps` answers with one start and
//! end time per character of the text it was sent. A caller wants words:
//! the words of its own text split on whitespace, one entry per word.
//! Exclude the model's audio tags or SSML markup before splitting.
//!
//! Both sides go through the same filter (tags removed when the model reads
//! them, whitespace dropped), which leaves the input's word characters and
//! the alignment's timed characters. When the counts match, each word takes the times of
//! its own characters. When they do not (the API normalised something),
//! each word takes the times of the same share of the timed characters, so
//! the result always has exactly one entry per input word, in order.

use llm_router::speech::SpokenWord;
use serde::Deserialize;

mod markup;
pub(crate) use markup::reads_audio_tags;
use markup::tag_mask;

/// The `alignment` / `normalized_alignment` object of a with-timestamps
/// reply.
#[derive(Debug, Default, Deserialize)]
pub struct WireAlignment {
    #[serde(default)]
    pub characters: Vec<String>,
    #[serde(default)]
    pub character_start_times_seconds: Vec<f64>,
    #[serde(default)]
    pub character_end_times_seconds: Vec<f64>,
}

impl WireAlignment {
    /// The latest end time in the alignment.
    pub fn end_secs(&self) -> Option<f64> {
        self.character_end_times_seconds
            .iter()
            .copied()
            .filter(|t| t.is_finite() && *t > 0.0)
            .reduce(f64::max)
    }
}

/// The input's words: whitespace-separated runs of the text once markup tags
/// are removed. Each word comes with the range of its characters among all
/// word characters of the text.
fn input_words(text: &str, model: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let chars: Vec<char> = text.chars().collect();
    let mask = tag_mask(&chars, model);
    let mut words = Vec::new();
    let mut current = String::new();
    let mut start = 0usize;
    let mut seen = 0usize;
    let mut flush = |current: &mut String, start: usize, seen: usize| {
        if !current.is_empty() {
            words.push((std::mem::take(current), start..seen));
        }
    };
    for (c, tagged) in chars.iter().zip(mask) {
        if tagged {
            continue;
        }
        if c.is_whitespace() {
            flush(&mut current, start, seen);
            continue;
        }
        if current.is_empty() {
            start = seen;
        }
        current.push(*c);
        seen += 1;
    }
    flush(&mut current, start, seen);
    words
}

/// The alignment's timed word characters: tags and whitespace dropped the
/// same way as in [`input_words`]. A multi-char entry gives each of its
/// chars the entry's times.
fn timed_chars(alignment: &WireAlignment, model: &str) -> Vec<(f64, f64)> {
    let mut chars = Vec::new();
    let mut times = Vec::new();
    let entries = alignment
        .characters
        .iter()
        .zip(&alignment.character_start_times_seconds)
        .zip(&alignment.character_end_times_seconds);
    for ((entry, &start), &end) in entries {
        for c in entry.chars() {
            chars.push(c);
            times.push((start, end));
        }
    }
    let mask = tag_mask(&chars, model);
    chars
        .into_iter()
        .zip(times)
        .zip(mask)
        .filter(|((c, _), tagged)| !tagged && !c.is_whitespace())
        .map(|((_, t), _)| t)
        .collect()
}

/// One [`SpokenWord`] per input word. Without timed characters, try
/// the other alignment before giving up on the timings.
pub fn words_from_alignment(
    text: &str,
    alignment: &WireAlignment,
    model: &str,
) -> Option<Vec<SpokenWord>> {
    let words = input_words(text, model);
    if words.is_empty() {
        return Some(Vec::new());
    }
    // A truncated zip would spread the prefix's times across the whole text.
    // Normalization can change the text length, but these three arrays must agree.
    let entries = alignment.characters.len();
    if alignment.character_start_times_seconds.len() != entries
        || alignment.character_end_times_seconds.len() != entries
    {
        return None;
    }
    let timed = timed_chars(alignment, model);
    if timed.is_empty() {
        return None;
    }
    let total = words.last().map_or(0, |(_, r)| r.end);
    let (n, m) = (total as f64, timed.len() as f64);
    let last = timed.len() - 1;
    let (mut previous_start, mut previous_end) = (0.0, 0.0);
    let out = words
        .into_iter()
        .map(|(text, range)| {
            let (first, final_) = if timed.len() == total {
                (range.start, range.end - 1)
            } else {
                let first = ((range.start as f64 * m / n).floor() as usize).min(last);
                let final_ = ((range.end as f64 * m / n).ceil() as usize)
                    .saturating_sub(1)
                    .clamp(first, last);
                (first, final_)
            };
            // Keep both boundaries monotone without removing valid overlaps.
            let start = timed[first].0.max(previous_start);
            let end = timed[final_].1.max(start).max(previous_end);
            (previous_start, previous_end) = (start, end);
            SpokenWord { text, start, end }
        })
        .collect();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An alignment for `text` with each char lasting 0.1 s.
    fn uniform(text: &str) -> WireAlignment {
        let characters: Vec<String> = text.chars().map(String::from).collect();
        let n = characters.len();
        WireAlignment {
            characters,
            character_start_times_seconds: (0..n).map(|i| i as f64 / 10.0).collect(),
            character_end_times_seconds: (0..n).map(|i| (i + 1) as f64 / 10.0).collect(),
        }
    }

    fn texts(words: &[SpokenWord]) -> Vec<&str> {
        words.iter().map(|w| w.text.as_str()).collect()
    }

    #[test]
    fn characters_group_into_the_input_words() {
        let text = "Hi  there, you.";
        let words = words_from_alignment(text, &uniform(text), "eleven_v3").unwrap();
        assert_eq!(texts(&words), ["Hi", "there,", "you."]);
        assert_eq!((words[0].start, words[0].end), (0.0, 0.2));
        assert!((words[1].start - 0.4).abs() < 1e-9);
        assert!((words[1].end - 1.0).abs() < 1e-9);
        assert!((words[2].end - 1.5).abs() < 1e-9);
    }

    #[test]
    fn audio_tags_are_not_words() {
        let text = "[monotone] Read this [pause] slowly.[sighs]";
        let words = words_from_alignment(text, &uniform(text), "eleven_v3").unwrap();
        assert_eq!(texts(&words), ["Read", "this", "slowly."]);
        // "Read" starts after the 11 chars of "[monotone] ".
        assert!((words[0].start - 1.1).abs() < 1e-9);
    }

    #[test]
    fn an_alignment_without_the_tags_lines_up_too() {
        let text = "[whispers] quiet now";
        let words = words_from_alignment(text, &uniform("quiet now"), "eleven_v3").unwrap();
        assert_eq!(texts(&words), ["quiet", "now"]);
        assert_eq!(words[0].start, 0.0);
        assert!((words[1].end - 0.9).abs() < 1e-9);
    }

    #[test]
    fn a_tag_inside_a_word_does_not_split_it() {
        let text = "Hello[laughs]there [speaking softly] you";
        let words = words_from_alignment(text, &uniform(text), "eleven_v3").unwrap();
        assert_eq!(texts(&words), ["Hellothere", "you"]);
    }

    #[test]
    fn models_that_read_brackets_aloud_keep_them_as_words() {
        let text = "see [1] and array[0]";
        let words = words_from_alignment(text, &uniform(text), "eleven_multilingual_v2").unwrap();
        assert_eq!(texts(&words), ["see", "[1]", "and", "array[0]"]);
        assert!(reads_audio_tags("eleven_v3"));
        assert!(reads_audio_tags("eleven_v3_conversational"));
        assert!(reads_audio_tags("eleven_v4_turbo"));
        assert!(reads_audio_tags("eleven_v10"));
        assert!(!reads_audio_tags("eleven_multilingual_v2"));
        assert!(!reads_audio_tags("eleven_flash_v2_5"));
        assert!(!reads_audio_tags("eleven_v2"));
    }

    #[test]
    fn breaks_do_not_move_the_next_words_timing() {
        let text = r#"Hold on <break time="1.5s" /> now"#;
        for aligned in [text, "Hold on  now"] {
            let words =
                words_from_alignment(text, &uniform(aligned), "eleven_multilingual_v2").unwrap();
            assert_eq!(texts(&words), ["Hold", "on", "now"]);
            assert_eq!(words[2].start, aligned.find("now").unwrap() as f64 / 10.0);
        }
        let words = words_from_alignment(text, &uniform(text), "eleven_v3").unwrap();
        assert_eq!(texts(&words), text.split_whitespace().collect::<Vec<_>>());
    }

    #[test]
    fn flash_and_turbo_v2_interpret_phoneme_tags_and_keep_the_word() {
        let text =
            r#"Say <phoneme alphabet="cmu-arpabet" ph="M AE1 D IH0 S AH0 N">Madison</phoneme>."#;
        for model in ["eleven_flash_v2", "eleven_turbo_v2"] {
            for aligned in [text, "Say Madison."] {
                let words = words_from_alignment(text, &uniform(aligned), model).unwrap();
                assert_eq!(texts(&words), ["Say", "Madison."]);
                assert_eq!(
                    words[1].start,
                    aligned.find("Madison").unwrap() as f64 / 10.0
                );
            }
        }
        for model in ["eleven_flash_v2_5", "eleven_turbo_v2_5"] {
            let words = words_from_alignment(text, &uniform(text), model).unwrap();
            assert_eq!(texts(&words), text.split_whitespace().collect::<Vec<_>>());
        }
    }

    #[test]
    fn ordinary_angle_brackets_and_unknown_elements_are_text() {
        let text = "a < b > c <breakfast/> <unclosed";
        let words = words_from_alignment(text, &uniform(text), "eleven_multilingual_v2").unwrap();
        assert_eq!(texts(&words), text.split_whitespace().collect::<Vec<_>>());
    }

    #[test]
    fn an_unclosed_bracket_is_text() {
        let text = "a [b c";
        let words = words_from_alignment(text, &uniform(text), "eleven_v3").unwrap();
        assert_eq!(texts(&words), ["a", "[b", "c"]);
    }

    #[test]
    fn a_normalised_alignment_still_yields_one_entry_per_word() {
        // The API spoke "$5" as "five dollars".
        let text = "Pay $5 now";
        let words =
            words_from_alignment(text, &uniform("Pay five dollars now"), "eleven_v3").unwrap();
        assert_eq!(texts(&words), ["Pay", "$5", "now"]);
        for pair in words.windows(2) {
            assert!(pair[0].start <= pair[1].start);
        }
        assert!(words.iter().all(|w| w.end >= w.start));
        assert!((words[2].end - 2.0).abs() < 1e-9);
    }

    #[test]
    fn word_ends_never_retreat_but_words_can_overlap() {
        let mut alignment = uniform("a b");
        alignment.character_end_times_seconds = vec![1.0, 0.2, 0.3];
        let words = words_from_alignment("a b", &alignment, "eleven_v3").unwrap();
        assert_eq!((words[0].start, words[0].end), (0.0, 1.0));
        assert_eq!((words[1].start, words[1].end), (0.2, 1.0));

        alignment.character_end_times_seconds = vec![0.25, 0.26, 0.3];
        let words = words_from_alignment("a b", &alignment, "eleven_v3").unwrap();
        assert_eq!((words[1].start, words[1].end), (0.2, 0.3));
    }

    #[test]
    fn multi_char_entries_share_their_times() {
        let alignment = WireAlignment {
            characters: vec!["ab".into(), " ".into(), "c".into()],
            character_start_times_seconds: vec![0.0, 0.5, 0.6],
            character_end_times_seconds: vec![0.5, 0.6, 0.8],
        };
        let words = words_from_alignment("ab c", &alignment, "eleven_v3").unwrap();
        assert_eq!(texts(&words), ["ab", "c"]);
        assert_eq!((words[0].start, words[0].end), (0.0, 0.5));
        assert_eq!((words[1].start, words[1].end), (0.6, 0.8));
    }

    #[test]
    fn mismatched_arrays_do_not_spread_a_prefix_over_the_remaining_words() {
        for (starts, ends) in [(3, 2), (2, 3), (2, 2), (4, 4)] {
            let alignment = WireAlignment {
                characters: vec!["ab".into(), " ".into(), "c".into()],
                character_start_times_seconds: [0.0, 0.5, 0.6, 0.8][..starts].to_vec(),
                character_end_times_seconds: [0.5, 0.6, 0.8, 0.9][..ends].to_vec(),
            };
            assert!(words_from_alignment("ab c", &alignment, "eleven_v3").is_none());
        }
    }

    #[test]
    fn no_timed_characters_means_no_words() {
        assert_eq!(
            words_from_alignment("hello", &WireAlignment::default(), "eleven_v3"),
            None
        );
        assert_eq!(
            words_from_alignment("[sighs]", &WireAlignment::default(), "eleven_v3"),
            Some(vec![])
        );
    }
}
