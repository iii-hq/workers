//! A growing reply cut into what can be said: whole sentences, as soon as
//! each is written, without the code references the screen shows instead.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Longest stretch synthesized at once, in characters: a longer sentence is
/// cut at a space.
const LONGEST: usize = 240;
/// Longest bracket looked into for references, in characters.
const LONGEST_BRACKET: usize = 300;

/// A place in the code the agent named, `src/sync.ts:42`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CodeRef {
    pub path: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
}

/// One sentence to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence {
    /// Exactly what the voice reads.
    pub text: String,
    /// The references the voice skips.
    pub refs: Vec<CodeRef>,
}

/// Reads one message while it is written, never the same words twice.
#[derive(Debug, Default)]
pub struct Reader {
    /// The prose already handed out.
    taken: String,
    /// References of a stretch that had nothing else to say.
    refs: Vec<CodeRef>,
    done: bool,
}

impl Reader {
    /// The sentences `raw`, the message so far, adds. `complete` flushes the
    /// last one, whatever it ends with.
    pub fn read(&mut self, raw: &str, complete: bool) -> Vec<Sentence> {
        if self.done {
            return Vec::new();
        }
        self.done = complete;
        let prose = crate::speech_text::streaming_text(raw, complete);
        // What was said cannot be unsaid: an edit of it is not read again.
        let Some(rest) = prose.strip_prefix(self.taken.as_str()) else {
            return Vec::new();
        };
        let (chunks, consumed) = cut(rest, complete);
        self.taken.push_str(&consumed);
        chunks
            .iter()
            .filter_map(|chunk| {
                let (text, refs) = without_refs(chunk);
                self.refs.extend(refs);
                // Punctuation alone makes no sound.
                text.chars().any(char::is_alphanumeric).then(|| Sentence {
                    text,
                    refs: std::mem::take(&mut self.refs),
                })
            })
            .collect()
    }
}

/// Whole sentences of `text` and how much of it they take. The end of a text
/// that still grows waits, since the next letters may belong to it.
fn cut(text: &str, complete: bool) -> (Vec<String>, String) {
    let chars: Vec<char> = text.chars().collect();
    let mut chunks = Vec::new();
    let mut from = 0;
    while from < chars.len() {
        let rest = &chars[from..];
        let ends = |i: usize| {
            matches!(rest[i], '.' | '!' | '?' | '。' | '！' | '？' | '…')
                && rest.get(i + 1).map_or(complete, |c| c.is_whitespace())
        };
        let sentence = (0..rest.len().min(LONGEST))
            .find(|&i| ends(i))
            .map(|i| i + 1);
        let end = match sentence {
            Some(end) => end,
            None if rest.len() > LONGEST => (1..=LONGEST)
                .rev()
                .find(|&i| rest[i].is_whitespace())
                .unwrap_or(LONGEST),
            None if complete => rest.len(),
            None => break,
        };
        let chunk: String = rest[..end].iter().collect();
        from += end;
        if !chunk.trim().is_empty() {
            chunks.push(chunk.trim().to_string());
        }
    }
    (chunks, chars[..from].iter().collect())
}

/// `text` as a person says it, and the references taken out of it. A bracket
/// that holds only references goes whole; one named in the sentence itself
/// keeps the name of its file.
fn without_refs(text: &str) -> (String, Vec<CodeRef>) {
    let mut refs = Vec::new();
    let mut said = String::new();
    let mut rest = text;
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest[open..].starts_with('(') {
            ')'
        } else {
            ']'
        };
        let inner = rest[open + 1..]
            .find(close)
            .filter(|len| *len <= LONGEST_BRACKET)
            .map(|len| &rest[open + 1..open + 1 + len]);
        let cited = inner.and_then(only_refs);
        said.push_str(&rest[..open]);
        match (inner, cited) {
            (Some(inner), Some(found)) => {
                refs.extend(found);
                said.truncate(said.trim_end().len());
                rest = &rest[open + inner.len() + 2..];
            }
            _ => {
                said.push_str(&rest[open..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    said.push_str(rest);

    let words: Vec<String> = said
        .split_whitespace()
        .map(|word| {
            let core = word.trim_matches(|c: char| {
                !(c.is_alphanumeric() || matches!(c, '/' | '_' | '~' | '@')) && c != '.'
            });
            let core = core.trim_end_matches('.');
            match reference(core) {
                Some(found) => {
                    let file = found
                        .path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&found.path)
                        .to_string();
                    refs.push(found);
                    word.replacen(core, &file, 1)
                }
                None => word.to_string(),
            }
        })
        .collect();
    (words.join(" ").trim().to_string(), refs)
}

/// The references of a bracket that holds nothing else.
fn only_refs(inner: &str) -> Option<Vec<CodeRef>> {
    let found: Option<Vec<CodeRef>> = inner
        .split([',', ';', ' ', '\n'])
        .map(|token| token.trim_matches(['`', '"', '\'']))
        .filter(|token| !token.is_empty())
        .map(reference)
        .collect();
    found.filter(|refs| !refs.is_empty())
}

/// `path.ext:12`, `path.ext:12-18`, `path.ext:L12` or `path.ext:12:5`.
fn reference(token: &str) -> Option<CodeRef> {
    if token.contains("://") {
        return None;
    }
    let mut parts = token.split(':');
    let path = parts.next()?;
    let lines = parts.next()?;
    // A column may follow, nothing else.
    if parts
        .next()
        .is_some_and(|column| column.parse::<u32>().is_err())
        || parts.next().is_some()
    {
        return None;
    }
    let name = path.rsplit('/').next()?;
    let named = name.rsplit_once('.').is_some_and(|(_, ext)| {
        ext.len() <= 10 && ext.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
    });
    if !(named || (path.contains('/') && !name.is_empty())) {
        return None;
    }
    let number = |text: &str| {
        text.trim_start_matches(['L', 'l'])
            .parse::<u32>()
            .ok()
            .filter(|line| *line > 0)
    };
    let (line, end_line) = match lines.split_once(['-', '–']) {
        Some((from, to)) => (number(from)?, Some(number(to)?)),
        None => (number(lines)?, None),
    };
    Some(CodeRef {
        path: path.to_string(),
        line,
        end_line: end_line.filter(|end| *end > line),
    })
}

/// The first `share` (0 to 1) of `text`, in whole words.
pub fn heard_part(text: &str, share: f64) -> &str {
    let total = text.chars().count();
    let upto = (total as f64 * share.clamp(0.0, 1.0)).round() as usize;
    if upto >= total {
        return text;
    }
    let mut end = 0;
    for (count, (at, c)) in text.char_indices().enumerate() {
        if count > upto {
            break;
        }
        if c.is_whitespace() {
            end = at;
        }
    }
    text[..end].trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(sentences: &[Sentence]) -> Vec<&str> {
        sentences.iter().map(|s| s.text.as_str()).collect()
    }

    fn at(path: &str, line: u32) -> CodeRef {
        CodeRef {
            path: path.into(),
            line,
            end_line: None,
        }
    }

    #[test]
    fn a_sentence_is_said_once_it_is_whole() {
        let mut reader = Reader::default();
        assert!(reader.read("The wait dou", false).is_empty());
        assert!(
            reader.read("The wait doubles.", false).is_empty(),
            "may go on"
        );
        let said = reader.read("The wait doubles. So five", false);
        assert_eq!(texts(&said), ["The wait doubles."]);
        assert!(reader.read("The wait doubles. So five", false).is_empty());
        let said = reader.read("The wait doubles. So five tries", true);
        assert_eq!(texts(&said), ["So five tries"]);
        assert!(
            reader
                .read("The wait doubles. So five tries", true)
                .is_empty()
        );
    }

    #[test]
    fn a_reply_edited_after_it_was_said_is_not_said_again() {
        let mut reader = Reader::default();
        assert_eq!(reader.read("Five tries. And", false).len(), 1);
        assert!(reader.read("Six tries. And more.", true).is_empty());
    }

    #[test]
    fn a_long_stretch_is_cut_between_words() {
        let mut reader = Reader::default();
        let long = "word ".repeat(120);
        let said = reader.read(&long, true);
        assert_eq!(said.len(), 3);
        assert!(said.iter().all(|s| s.text.chars().count() <= LONGEST));
        assert!(said.iter().all(|s| s.text.split(' ').all(|w| w == "word")));
    }

    #[test]
    fn a_code_block_is_not_read() {
        let mut reader = Reader::default();
        let said = reader.read("Change it.\n\n```ts\nconst a = 1\n```\n\nThen test.", true);
        assert_eq!(texts(&said).join(" "), "Change it. Then test.");
    }

    #[test]
    fn a_reference_in_brackets_is_shown_and_not_said() {
        let mut reader = Reader::default();
        let said = reader.read(
            "The wait doubles (src/sync.ts:42). It stops at two minutes (`src/sync.ts:44-48`, api/retry.rs:7).",
            true,
        );
        assert_eq!(
            texts(&said),
            ["The wait doubles.", "It stops at two minutes."]
        );
        assert_eq!(said[0].refs, [at("src/sync.ts", 42)]);
        assert_eq!(
            said[1].refs,
            [
                CodeRef {
                    end_line: Some(48),
                    ..at("src/sync.ts", 44)
                },
                at("api/retry.rs", 7)
            ]
        );
    }

    #[test]
    fn a_reference_in_the_sentence_keeps_its_file_name() {
        let (said, refs) = without_refs("In `src/sync.ts:42`, the wait doubles.");
        assert_eq!(said, "In `sync.ts`, the wait doubles.");
        assert_eq!(refs, [at("src/sync.ts", 42)]);
    }

    #[test]
    fn other_brackets_and_colons_stay() {
        for text in [
            "It runs at 10:30 (every day).",
            "See https://example.com:8080 for more.",
            "Two cases (a, b) and [one] more.",
            "An open bracket ( stays.",
        ] {
            let (said, refs) = without_refs(text);
            assert_eq!(said, text);
            assert!(refs.is_empty(), "{text}");
        }
    }

    #[test]
    fn a_stretch_of_references_alone_goes_with_the_next_one() {
        let mut reader = Reader::default();
        assert!(reader.read("(src/a.ts:1). ", false).is_empty());
        let said = reader.read("(src/a.ts:1). Here it is.", true);
        assert_eq!(texts(&said), ["Here it is."]);
        assert_eq!(said[0].refs, [at("src/a.ts", 1)]);
    }

    #[test]
    fn the_part_heard_ends_with_a_word() {
        let text = "The wait doubles each time";
        assert_eq!(heard_part(text, 0.0), "");
        assert_eq!(heard_part(text, 0.5), "The wait");
        assert_eq!(heard_part(text, 1.0), text);
        assert_eq!(heard_part("Olá", 0.5), "");
    }
}
