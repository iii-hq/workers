//! Project one recording's corrections onto the provider's timed segments.
use super::Dictionary;
use crate::engine::{Segment, Transcript};

/// Find each segment's end in the original transcript. Providers can omit
/// spaces between segments or put those spaces on either side of a break.
fn segment_ends(text: &str, segments: &[Segment]) -> Option<Vec<usize>> {
    let mut chars = text.char_indices().filter(|(_, c)| !c.is_whitespace());
    let mut end = 0;
    let mut ends = Vec::with_capacity(segments.len());
    for segment in segments {
        for ch in segment.text.chars().filter(|c| !c.is_whitespace()) {
            let (offset, original) = chars.next()?;
            if original != ch {
                return None;
            }
            end = offset + ch.len_utf8();
        }
        ends.push(end);
    }
    chars.next().is_none().then_some(ends)
}

impl Dictionary {
    pub(crate) fn correct(&self, transcript: &mut Transcript) {
        let Transcript { text, segments, .. } = transcript;
        let mut corrected = String::new();
        let mut cursor = 0;
        let mut ends = None;
        let mut next = 0;
        self.replacements.edits(text, |span, id| {
            if cursor == 0 {
                ends = segment_ends(text, segments);
            }
            let output_start = corrected.len();
            corrected.push_str(&text[cursor..span.start]);
            corrected.push_str(self.entries[id].word.trim());
            if let Some(ends) = &mut ends {
                // A correction belongs to the segment where it starts. Any
                // breaks inside the match move to the end of its new word.
                while next < ends.len() && ends[next] <= span.end {
                    ends[next] = if ends[next] <= span.start {
                        output_start + (ends[next] - cursor)
                    } else {
                        corrected.len()
                    };
                    next += 1;
                }
            }
            cursor = span.end;
        });
        if cursor == 0 {
            return;
        }
        if let Some(ends) = &mut ends {
            for end in &mut ends[next..] {
                *end = corrected.len() + (*end - cursor);
            }
        }
        corrected.push_str(&text[cursor..]);
        *text = corrected;
        if let Some(ends) = ends {
            let mut start = 0;
            for (segment, end) in segments.iter_mut().zip(ends) {
                segment.text = text[start..end].trim().to_owned();
                start = end;
            }
        } else if let Some(last) = segments.last() {
            // The provider supplied different words. Keep the outer timing
            // without guessing which individual intervals contain the edit.
            let end = last.end_secs;
            segments.truncate(1);
            segments[0].text.clone_from(text);
            segments[0].end_secs = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recording(text: &str, pieces: &[&str]) -> Transcript {
        Transcript {
            text: text.into(),
            segments: pieces
                .iter()
                .enumerate()
                .map(|(i, part)| Segment {
                    segment: i as u32,
                    text: (*part).into(),
                    start_secs: Some(i as f32),
                    end_secs: Some(i as f32 + 1.0),
                })
                .collect(),
            duration_secs: pieces.len() as f32,
            detected_language: None,
        }
    }

    #[test]
    fn edits_cross_segment_breaks_once_and_keep_the_times() {
        let d = Dictionary::from_reply(&json!([
            {"word":"iii", "replaces":["triple i", "triple"]},
            {"word":"other", "replaces":["iii"]},
            {"word":"Élysée", "replaces":["place"]}
        ]))
        .unwrap();
        let mut t = recording(
            "A place: triple\ni today. triple i!",
            &["A", "place: triple", "", "i today.", "triple", "i!"],
        );
        d.correct(&mut t);
        assert_eq!(
            t,
            recording(
                "A Élysée: iii today. iii!",
                &["A", "Élysée: iii", "", "today.", "iii", "!"]
            )
        );
        let mut t = recording("triple i", &["tri", "ple", "i"]);
        d.correct(&mut t);
        assert_eq!(t, recording("iii", &["iii", "", ""]));
    }

    #[test]
    fn only_collapse_incompatible_timings_when_there_is_a_correction() {
        let d = Dictionary::from_reply(&json!([{"word":"iii", "replaces":"triple i"}])).unwrap();
        let mut t = recording("triple i", &["different", "words"]);
        let original = t.clone();
        Dictionary::default().correct(&mut t);
        assert_eq!(t, original);
        d.correct(&mut t);
        assert_eq!(t.text, "iii");
        assert_eq!(t.segments.len(), 1);
        assert_eq!(t.segments[0].text, "iii");
        assert_eq!(t.segments[0].end_secs, Some(2.0));
        let mut unsegmented = recording("triple i", &[]);
        d.correct(&mut unsegmented);
        assert_eq!(unsegmented, recording("iii", &[]));
    }
}
