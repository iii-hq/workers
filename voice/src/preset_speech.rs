//! How `voice::speak` reads with a preset: which preset a call means, and
//! walking its chain under the preset's fallback policy. Both are pure over
//! the settings record and an `attempt` function, so the rules are tested
//! without an engine.

use std::future::Future;

use crate::speech_settings::{
    ChainEntry, Fallback, Place, Preset, PresetTags, SpeechSettings, TagPlacement, match_language,
};

/// The preset a call resolved to, and the language it was chosen for.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub preset: String,
    /// The caller's language, else the configured language it was detected
    /// as or defaulted to.
    pub language: Option<String>,
}

/// What a `voice::speak` call asked for that bears on the preset.
#[derive(Debug, Default, Clone, Copy)]
pub struct Ask<'a> {
    pub preset: Option<&'a str>,
    pub voice: Option<&'a str>,
    pub language: Option<&'a str>,
}

fn given(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// Pick the preset for `text`:
///
/// 1. `preset` when given (with `voice` too is an error: one or the other);
/// 2. a `voice` without a preset keeps the configured backend, as before;
/// 3. the language's preset: the caller's language (matched among the
///    languages that have a preset), else the language the text is reliably
///    detected as among those, else the only such language, else
///    `default_language` (also for a language without a preset of its own);
/// 4. otherwise none, and the configured backend answers as before.
pub fn resolve(
    settings: &SpeechSettings,
    ask: Ask<'_>,
    text: &str,
) -> Result<Option<Resolved>, String> {
    let normalized = crate::language_choice::normalized(ask.language);
    let language = normalized.as_deref();
    if let Some(preset) = given(ask.preset) {
        if given(ask.voice).is_some() {
            return Err("pass preset or voice, not both".to_string());
        }
        if !settings.presets.contains_key(preset) {
            return Err("unknown preset; voice::presets::list lists them".into());
        }
        return Ok(Some(Resolved {
            preset: preset.to_string(),
            language: language.map(str::to_string),
        }));
    }
    if given(ask.voice).is_some() || settings.presets.is_empty() {
        return Ok(None);
    }
    let speaking: Vec<&str> = settings
        .languages
        .iter()
        .filter(|(_, l)| l.speak.is_some())
        .map(|(k, _)| k.as_str())
        .collect();
    // The default counts only when it has a preset.
    let default = settings
        .default_language
        .as_deref()
        .filter(|k| speaking.contains(k));
    let key = match language {
        Some(tag) => match_language(speaking.iter().copied(), tag),
        None if speaking.len() > 1 => crate::language::detect(text, speaking.iter().copied())
            .map(|found| found.preferred_tag(default)),
        None => speaking.first().copied(),
    }
    .or(default);
    let preset_of = |key: &str| settings.languages.get(key).and_then(|l| l.speak.clone());
    let chosen = key.and_then(|k| preset_of(k).map(|p| (p, k)));
    Ok(chosen.map(|(preset, key)| Resolved {
        preset,
        language: Some(language.unwrap_or(key).to_string()),
    }))
}

/// The entry that answered, by its place in the chain.
#[derive(Debug)]
pub struct Walked<T> {
    pub output: T,
    pub index: usize,
    /// An entry was tried and failed before this one.
    pub fell_back: bool,
}

/// Try the preset's entries in order with `attempt`. Entries marked
/// `where: device` are a client's to render and are skipped. Under
/// `fallback: fail` only the first entry tried counts: its failure is the
/// call's. Every failure is named in the error when nothing answers.
pub async fn walk<T, F, Fut>(preset: &Preset, mut attempt: F) -> Result<Walked<T>, String>
where
    F: FnMut(&ChainEntry) -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let mut failures: Vec<String> = Vec::new();
    for (index, entry) in preset.chain.iter().enumerate() {
        if entry.place == Some(Place::Device) {
            continue;
        }
        match attempt(entry).await {
            Ok(output) => {
                return Ok(Walked {
                    output,
                    index,
                    fell_back: !failures.is_empty(),
                });
            }
            Err(e) => {
                failures.push(format!("chain entry {}: {e}", index + 1));
                if preset.fallback == Fallback::Fail {
                    return Err(format!(
                        "preset failed and does not fall back: {}",
                        failures.join("; ")
                    ));
                }
            }
        }
    }
    if failures.is_empty() {
        return Err(
            "preset has no entry the engine can render (every entry is where: device)".into(),
        );
    }
    Err(format!(
        "every preset attempt failed: {}",
        failures.join("; ")
    ))
}

/// Maximum sequential router calls made by `walk`. Device entries do
/// not consume an attempt, and strict presets stop at the first failure.
pub fn engine_attempts(preset: &Preset) -> usize {
    engine_entries(preset).count()
}

/// Every entry that `walk` could try, including fallbacks.
pub fn engine_entries(preset: &Preset) -> impl Iterator<Item = &ChainEntry> {
    let limit = if preset.fallback == Fallback::Fail {
        1
    } else {
        preset.chain.len()
    };
    preset
        .chain
        .iter()
        .filter(|entry| entry.place != Some(Place::Device))
        .take(limit)
}

/// The first entry this worker renders: the one a preset's tags are for.
pub fn first_engine_entry(preset: &Preset) -> Option<&ChainEntry> {
    engine_entries(preset).next()
}

/// Put `tag` before every clause or sentence of `text`. A boundary is end
/// punctuation (and, for clauses, `,` `;` `:` `—`), with any closing quote or
/// bracket after it, followed by white space, or a line break. A segment
/// that already starts with the tag keeps one copy.
pub fn apply_tags(text: &str, tags: &PresetTags) -> String {
    let tag = tags.tag.trim();
    if tag.is_empty() {
        return text.to_string();
    }
    let is_boundary = |c: char| match tags.placement {
        TagPlacement::Sentence => matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？'),
        TagPlacement::Clause => matches!(
            c,
            '.' | '!' | '?' | '…' | '。' | '！' | '？' | ',' | ';' | ':' | '—' | '、' | '，'
        ),
    };
    let closing = |c: char| matches!(c, '"' | '\'' | '”' | '’' | ')' | ']' | '»' | '」');
    let mut out = String::with_capacity(text.len() + tag.len() * 4);
    let mut at_start = true;
    let mut after_boundary = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            if after_boundary || c == '\n' {
                at_start = true;
                after_boundary = false;
            }
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if at_start {
            at_start = false;
            out.push_str(tag);
            if let Some(untagged) = rest.strip_prefix(tag) {
                rest = untagged;
                after_boundary = false;
                continue;
            }
            out.push(' ');
        }
        after_boundary = is_boundary(c) || (after_boundary && closing(c));
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings() -> SpeechSettings {
        serde_json::from_value(json!({
            "languages": {
                "en": { "speak": "english" },
                "de": { "speak": "deutsch" },
                "fr": {}
            },
            "presets": {
                "english": { "chain": [
                    { "model": "a", "voice": "A" },
                    { "model": "device-only", "where": "device" },
                    { "model": "b" },
                    { "model": "c" }
                ] },
                "deutsch": { "chain": [ { "model": "d" } ] },
                "strict": { "chain": [
                    { "model": "x", "where": "device" },
                    { "model": "a" },
                    { "model": "b" }
                ], "fallback": "fail" }
            }
        }))
        .unwrap()
    }

    fn resolved(preset: &str, language: Option<&str>) -> Option<Resolved> {
        Some(Resolved {
            preset: preset.into(),
            language: language.map(str::to_string),
        })
    }

    #[test]
    fn attempts_match_the_walk_policy() {
        let s = settings();
        assert_eq!(engine_attempts(&s.presets["english"]), 3);
        assert_eq!(engine_attempts(&s.presets["strict"]), 1);
        let mut device = s.presets["strict"].clone();
        device.chain.truncate(1);
        assert_eq!(engine_attempts(&device), 0);
    }

    #[test]
    fn a_given_preset_wins_and_must_exist() {
        let s = settings();
        let ask = Ask {
            preset: Some("strict"),
            ..Ask::default()
        };
        assert_eq!(resolve(&s, ask, "Hallo").unwrap(), resolved("strict", None));
        let ask = Ask {
            preset: Some("nope"),
            ..Ask::default()
        };
        let error = resolve(&s, ask, "x").unwrap_err();
        assert!(error.contains("preset") && !error.contains("nope"));
        let ask = Ask {
            preset: Some("strict"),
            voice: Some("v"),
            ..Ask::default()
        };
        assert!(resolve(&s, ask, "x").unwrap_err().contains("not both"));
    }

    #[test]
    fn a_voice_without_a_preset_and_an_empty_record_keep_the_old_path() {
        let ask = Ask {
            voice: Some("Samantha"),
            ..Ask::default()
        };
        assert_eq!(resolve(&settings(), ask, "Hi").unwrap(), None);
        assert_eq!(
            resolve(&SpeechSettings::default(), Ask::default(), "Hi").unwrap(),
            None
        );
    }

    #[test]
    fn the_language_picks_the_preset() {
        let s = settings();
        let ask = Ask {
            language: Some("de-AT"),
            ..Ask::default()
        };
        assert_eq!(
            resolve(&s, ask, "x").unwrap(),
            resolved("deutsch", Some("de-AT"))
        );
        let ask = Ask {
            language: Some("fr"),
            ..Ask::default()
        };
        assert_eq!(resolve(&s, ask, "x").unwrap(), None);
    }

    #[test]
    fn a_region_or_auto_can_override_the_default_preset() {
        let mut s = settings();
        s.default_language = Some("en".into());
        let ask = |tag| Ask {
            language: Some(tag),
            ..Ask::default()
        };
        assert_eq!(
            resolve(&s, ask("de_DE"), "x").unwrap(),
            resolved("deutsch", Some("de-DE"))
        );
        assert_eq!(
            resolve(
                &s,
                ask("AUTO"),
                "Der Build ist fertig und drei Tests sind fehlgeschlagen."
            )
            .unwrap(),
            resolved("deutsch", Some("de"))
        );
        let named = Ask {
            preset: Some("english"),
            ..ask("auto")
        };
        assert_eq!(resolve(&s, named, "x").unwrap(), resolved("english", None));
    }

    #[test]
    fn the_language_is_detected_when_several_have_presets() {
        let s = settings();
        assert_eq!(
            resolve(
                &s,
                Ask::default(),
                "Der Build ist fertig und drei Tests sind fehlgeschlagen."
            )
            .unwrap(),
            resolved("deutsch", Some("de"))
        );
        assert_eq!(
            resolve(
                &s,
                Ask::default(),
                "The build finished and three tests failed."
            )
            .unwrap(),
            resolved("english", Some("en"))
        );
    }

    #[test]
    fn tags_go_before_each_clause_or_sentence() {
        let clause = PresetTags {
            tag: "[calm]".into(),
            placement: TagPlacement::Clause,
        };
        let sentence = PresetTags {
            placement: TagPlacement::Sentence,
            ..clause.clone()
        };
        let text = "First, the build. Then: tests! Version 1.5 ships.";
        assert_eq!(
            apply_tags(text, &clause),
            "[calm] First, [calm] the build. [calm] Then: [calm] tests! [calm] Version 1.5 ships."
        );
        assert_eq!(
            apply_tags(text, &sentence),
            "[calm] First, the build. [calm] Then: tests! [calm] Version 1.5 ships."
        );
        assert_eq!(
            apply_tags("He said \"Done.\" Next one.\nHeading\nBody", &sentence),
            "[calm] He said \"Done.\" [calm] Next one.\n[calm] Heading\n[calm] Body"
        );
        assert_eq!(apply_tags("[calm] Hi.", &sentence), "[calm] Hi.");
        assert_eq!(apply_tags("", &sentence), "");
        let direction = PresetTags {
            tag: "[warm, clear]".into(),
            ..clause
        };
        assert_eq!(
            apply_tags("[warm, clear] Hello, again.", &direction),
            "[warm, clear] Hello, [warm, clear] again."
        );
    }

    #[test]
    fn tags_are_for_the_first_entry_the_engine_renders() {
        let s = settings();
        assert_eq!(first_engine_entry(&s.presets["strict"]).unwrap().model, "a");
        assert_eq!(
            first_engine_entry(&s.presets["english"]).unwrap().model,
            "a"
        );
    }

    #[test]
    fn a_language_without_a_preset_of_its_own_does_not_shadow_one_that_has() {
        let mut s = settings();
        s.languages
            .insert("de-CH".into(), s.languages["de"].clone());
        s.languages.get_mut("de").unwrap().speak = None;
        let ask = Ask {
            language: Some("de-AT"),
            ..Ask::default()
        };
        assert_eq!(
            resolve(&s, ask, "x").unwrap(),
            resolved("deutsch", Some("de-AT"))
        );
    }

    #[test]
    fn a_regional_tie_does_not_change_a_reliably_detected_language() {
        let mut s = settings();
        let english = s.languages.remove("en").unwrap();
        s.languages.insert("en-GB".into(), english.clone());
        s.languages.insert("en-US".into(), english);
        let text = "The children were playing in the garden when it started raining. \
                    They came inside and asked their mother to read them a story about \
                    the animals that live in the forest behind their house.";
        s.default_language = Some("de".into());
        assert_eq!(
            resolve(&s, Ask::default(), text).unwrap(),
            resolved("english", Some("en-GB"))
        );
        s.default_language = Some("en-US".into());
        assert_eq!(
            resolve(&s, Ask::default(), text).unwrap(),
            resolved("english", Some("en-US"))
        );
        s.languages.remove("de");
        assert_eq!(
            resolve(&s, Ask::default(), "OK").unwrap(),
            resolved("english", Some("en-US"))
        );
    }

    #[test]
    fn a_guess_on_short_text_yields_to_the_default_language() {
        let mut s = settings();
        s.default_language = Some("de".into());
        assert_eq!(
            resolve(&s, Ask::default(), "OK").unwrap(),
            resolved("deutsch", Some("de"))
        );
    }

    #[test]
    fn the_default_language_covers_what_cannot_be_detected() {
        let mut s = settings();
        assert_eq!(resolve(&s, Ask::default(), "1234").unwrap(), None);
        s.default_language = Some("en".into());
        assert_eq!(
            resolve(&s, Ask::default(), "1234").unwrap(),
            resolved("english", Some("en"))
        );
        let ask = Ask {
            language: Some("fr"),
            ..Ask::default()
        };
        assert_eq!(
            resolve(&s, ask, "x").unwrap(),
            resolved("english", Some("fr"))
        );
    }

    #[test]
    fn one_language_with_a_preset_needs_no_detection() {
        let mut s = settings();
        s.languages.remove("de");
        assert_eq!(
            resolve(&s, Ask::default(), "Bonjour tout le monde").unwrap(),
            resolved("english", Some("en"))
        );
    }

    async fn run(preset: &str, failing: &[&str]) -> (Result<Walked<String>, String>, Vec<String>) {
        let s = settings();
        let mut tried = Vec::new();
        let result = walk(&s.presets[preset], |entry| {
            tried.push(entry.model.clone());
            let fails = failing.contains(&entry.model.as_str());
            let model = entry.model.clone();
            async move {
                if fails {
                    Err("down".to_string())
                } else {
                    Ok(model)
                }
            }
        })
        .await;
        (result, tried)
    }

    #[tokio::test]
    async fn the_first_entry_that_answers_wins() {
        let (result, tried) = run("english", &[]).await;
        let walked = result.unwrap();
        assert_eq!(
            (walked.output.as_str(), walked.index, walked.fell_back),
            ("a", 0, false)
        );
        assert_eq!(tried, ["a"]);
    }

    #[tokio::test]
    async fn a_chain_falls_back_past_failures_and_device_entries() {
        let (result, tried) = run("english", &["a"]).await;
        let walked = result.unwrap();
        assert_eq!(
            (walked.output.as_str(), walked.index, walked.fell_back),
            ("b", 2, true)
        );
        assert_eq!(tried, ["a", "b"]);
    }

    #[tokio::test]
    async fn a_failing_chain_names_every_failure() {
        let (result, tried) = run("english", &["a", "b", "c"]).await;
        let err = result.unwrap_err();
        assert!(
            err.contains("chain entry 1: down") && err.contains("chain entry 4: down"),
            "{err}"
        );
        assert_eq!(tried, ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn fail_tries_only_the_first_entry_the_engine_can_render() {
        let (result, tried) = run("strict", &["a"]).await;
        assert!(result.unwrap_err().contains("does not fall back"));
        assert_eq!(tried, ["a"]);
        let (result, _) = run("strict", &[]).await;
        assert_eq!(result.unwrap().output, "a");
    }

    #[tokio::test]
    async fn a_chain_of_device_entries_says_so() {
        let preset: Preset =
            serde_json::from_value(json!({ "chain": [ { "model": "x", "where": "device" } ] }))
                .unwrap();
        let err = walk(&preset, |_| async { Ok::<_, String>(()) })
            .await
            .unwrap_err();
        assert!(err.contains("where: device"), "{err}");
    }
}
