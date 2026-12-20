//! The speech settings record: which voice reads each language, which
//! models transcribe it, and the presets that name voices by model. It lives
//! in the worker's configuration entry under `speech`, so every caller of
//! `voice::speak` and every device that reads the record follows one set of
//! choices, and a change made once reaches all of them.
//!
//! A preset is an ordered chain of `{model, voice}` entries tried through
//! `router::speak`; its `fallback` says whether a failed entry hands over to
//! the next one (`chain`) or fails the call (`fail`, for a voice that must
//! never quietly become another).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The whole record. Every field has a default, so a configuration without
/// `speech` reads as an empty record and `voice::speak` behaves as before.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpeechSettings {
    /// Raised by one on every write through `voice::settings::set` and
    /// `voice::presets::*`; `voice::on-settings-changed` carries it so a
    /// device can tell whether its cached copy is current.
    #[serde(default)]
    pub version: u64,

    /// Default speaking-rate multiplier, 0.25 to 4.0; 1.0 is each voice's
    /// own pace. A `voice::speak` call's `speed` overrides it.
    #[serde(default = "default_speed")]
    pub speed: f64,

    /// The language assumed when text gives no sign of its own and several
    /// languages are configured. Must be a key of `languages`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_language: Option<String>,

    /// Per language (a BCP-47 tag such as `en` or `de-CH`): the preset that
    /// reads it and the models that transcribe it.
    #[serde(default)]
    pub languages: BTreeMap<String, LanguageSettings>,

    /// Named voices, by preset id.
    #[serde(default)]
    pub presets: BTreeMap<String, Preset>,

    /// Clean-up profiles a dictation can name, by id. Stored for clients;
    /// this worker does not apply them yet.
    #[serde(default)]
    pub cleanup: BTreeMap<String, CleanupProfile>,

    /// Dictation modes by where the text goes (an app, a site, an Android
    /// package). Stored for clients; this worker does not apply them yet.
    #[serde(default)]
    pub modes: Vec<DictationMode>,
}

fn default_speed() -> f64 {
    1.0
}

impl Default for SpeechSettings {
    fn default() -> Self {
        Self {
            version: 0,
            speed: default_speed(),
            default_language: None,
            languages: BTreeMap::new(),
            presets: BTreeMap::new(),
            cleanup: BTreeMap::new(),
            modes: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LanguageSettings {
    /// Preset id that reads this language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speak: Option<String>,

    /// Models that transcribe this language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcribe: Option<TranscribeSettings>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscribeSettings {
    /// Streaming model for live words, where the client streams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<String>,

    /// Model for the final text. On the `router` backend, `voice::transcribe`
    /// uses it for this language in place of `stt.router.model`.
    #[serde(rename = "final")]
    pub final_model: String,

    /// Clean-up profile id from `cleanup`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<String>,
}

/// A named voice: what to try, in order, and what a failure means.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    /// Name shown to people; the id when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,

    /// Entries tried in order.
    pub chain: Vec<ChainEntry>,

    /// `chain` (default): a failed entry hands over to the next one. `fail`:
    /// the first entry this worker can render is the only one tried.
    #[serde(default)]
    pub fallback: Fallback,

    /// A tag the provider reads as a direction (for example `[calm]`),
    /// placed before each clause or sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<PresetTags>,
}

/// One voice in a chain: a model and a voice, wherever it renders.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChainEntry {
    /// Text-to-speech model as llm-router lists it (`provider::model`, or a
    /// bare id the router resolves).
    pub model: String,

    /// Voice id or name as the provider knows it; the provider's default
    /// when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,

    /// Provider-specific voice settings (for example stability), passed to
    /// `router::speak` as `settings`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Map<String, Value>>,

    /// Where the entry can render. Absent: anywhere. `device`: only on a
    /// client that has the model itself; `voice::speak` skips it.
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// Rendered by the engine through `router::speak`.
    Engine,
    /// Rendered by a client on its own device.
    Device,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fallback {
    /// Try the next entry when one fails.
    #[default]
    Chain,
    /// Fail the call when the first entry fails.
    Fail,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PresetTags {
    /// The tag text, inserted as written.
    pub tag: String,
    /// `clause` or `sentence`.
    pub placement: TagPlacement,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TagPlacement {
    /// Before every clause: after `,` `;` `:` and sentence ends.
    Clause,
    /// Before every sentence.
    Sentence,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CleanupProfile {
    /// Chat model as llm-router lists it.
    pub model: String,
    /// Instructions for the clean-up.
    #[serde(default)]
    pub prompt: String,
    /// What the client may send along with the text.
    #[serde(default)]
    pub context: Vec<CleanupContext>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CleanupContext {
    Selection,
    Clipboard,
    Screen,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DictationMode {
    /// Where the mode applies; at least one field.
    #[serde(rename = "match")]
    pub matches: ModeMatch,
    /// Language key from `languages`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Clean-up profile id from `cleanup`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<String>,
    /// `paste` the text, or `send` it.
    pub output: ModeOutput,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModeMatch {
    /// macOS bundle id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac_app: Option<String>,
    /// Host name of the page in the browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_host: Option<String>,
    /// Android package name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android_package: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModeOutput {
    Paste,
    Send,
}

/// The slowest and fastest speaking rates.
pub const SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.25..=4.0;

/// Refuse a speed no provider can mean.
pub fn check_speed(name: &str, speed: f64) -> Result<(), String> {
    if speed.is_finite() && SPEED_RANGE.contains(&speed) {
        Ok(())
    } else {
        Err(format!(
            "{name} must be between {} and {}, got {speed}",
            SPEED_RANGE.start(),
            SPEED_RANGE.end()
        ))
    }
}

/// A preset or profile id: letters, digits, `-`, `_` and `.`, at most 64.
fn check_id(kind: &str, id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{kind} id `{id}` must be 1 to 64 letters, digits, `-`, `_` or `.`"
        ))
    }
}

/// A BCP-47-shaped tag: subtags of letters and digits joined by `-`.
fn check_language(tag: &str) -> Result<(), String> {
    let ok = !tag.is_empty()
        && tag.len() <= 35
        && tag.split('-').all(|sub| {
            !sub.is_empty() && sub.len() <= 8 && sub.chars().all(|c| c.is_ascii_alphanumeric())
        })
        && tag
            .split('-')
            .next()
            .is_some_and(|p| p.chars().all(|c| c.is_ascii_alphabetic()));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "language `{tag}` is not a BCP-47 tag such as `en` or `de-CH`"
        ))
    }
}

fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

impl SpeechSettings {
    /// Reject a record that parses but cannot mean anything: dangling
    /// references, empty chains, impossible speeds.
    pub fn validate(&self) -> Result<(), String> {
        check_speed("speech.speed", self.speed)?;
        for (id, preset) in &self.presets {
            check_id("preset", id)?;
            if preset.chain.is_empty() {
                return Err(format!("preset `{id}` has an empty chain"));
            }
            for (i, entry) in preset.chain.iter().enumerate() {
                if blank(&entry.model) {
                    return Err(format!("preset `{id}` chain entry {i} has no model"));
                }
            }
            if let Some(tags) = &preset.tags
                && blank(&tags.tag)
            {
                return Err(format!("preset `{id}` has an empty tag"));
            }
        }
        for (id, profile) in &self.cleanup {
            check_id("cleanup profile", id)?;
            if blank(&profile.model) {
                return Err(format!("cleanup profile `{id}` has no model"));
            }
        }
        for (tag, language) in &self.languages {
            check_language(tag)?;
            if let Some(preset) = &language.speak
                && !self.presets.contains_key(preset)
            {
                return Err(format!(
                    "language `{tag}` speaks with preset `{preset}`, which does not exist"
                ));
            }
            if let Some(transcribe) = &language.transcribe {
                if blank(&transcribe.final_model) {
                    return Err(format!(
                        "language `{tag}` has an empty transcribe.final model"
                    ));
                }
                if let Some(profile) = &transcribe.cleanup
                    && !self.cleanup.contains_key(profile)
                {
                    return Err(format!(
                        "language `{tag}` cleans up with profile `{profile}`, which does not exist"
                    ));
                }
            }
        }
        if let Some(language) = &self.default_language
            && !self.languages.contains_key(language)
        {
            return Err(format!(
                "default_language `{language}` is not one of the configured languages"
            ));
        }
        for (i, mode) in self.modes.iter().enumerate() {
            let m = &mode.matches;
            if [&m.mac_app, &m.url_host, &m.android_package]
                .iter()
                .all(|v| v.as_deref().is_none_or(blank))
            {
                return Err(format!("mode {i} matches nothing"));
            }
            if let Some(language) = &mode.language
                && !self.languages.contains_key(language)
            {
                return Err(format!(
                    "mode {i} names language `{language}`, which is not configured"
                ));
            }
            if let Some(profile) = &mode.cleanup
                && !self.cleanup.contains_key(profile)
            {
                return Err(format!(
                    "mode {i} cleans up with profile `{profile}`, which does not exist"
                ));
            }
        }
        Ok(())
    }

    /// The configured language key that best matches `tag`: the same tag
    /// (ignoring case), else the same primary language (`en-GB` finds `en`,
    /// `en` finds a lone `en-US`).
    pub fn language_key(&self, tag: &str) -> Option<&str> {
        let tag = tag.trim();
        if tag.is_empty() {
            return None;
        }
        if let Some(key) = self.languages.keys().find(|k| k.eq_ignore_ascii_case(tag)) {
            return Some(key);
        }
        let primary = |t: &str| t.split('-').next().unwrap_or(t).to_ascii_lowercase();
        let wanted = primary(tag);
        self.languages
            .keys()
            .find(|k| primary(k) == wanted)
            .map(String::as_str)
    }

    /// Ids of the languages that read with `preset`.
    pub fn languages_using(&self, preset: &str) -> Vec<&str> {
        self.languages
            .iter()
            .filter(|(_, l)| l.speak.as_deref() == Some(preset))
            .map(|(k, _)| k.as_str())
            .collect()
    }

    /// The final transcription model configured for `language`, if any.
    pub fn transcribe_model(&self, language: &str) -> Option<&str> {
        let key = self.language_key(language)?;
        self.languages[key]
            .transcribe
            .as_ref()
            .map(|t| t.final_model.trim())
            .filter(|m| !m.is_empty())
    }
}

/// Put `tag` before every clause or sentence of `text`. A segment that
/// already starts with the tag keeps one copy.
pub fn apply_tags(text: &str, tags: &PresetTags) -> String {
    let tag = tags.tag.trim();
    if tag.is_empty() {
        return text.to_string();
    }
    let is_boundary = |c: char| match tags.placement {
        TagPlacement::Sentence => matches!(c, '.' | '!' | '?' | '…'),
        TagPlacement::Clause => matches!(c, '.' | '!' | '?' | '…' | ',' | ';' | ':' | '—'),
    };
    let mut out = String::with_capacity(text.len() + tag.len() * 4);
    let mut at_start = true;
    let mut after_boundary = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            if after_boundary {
                at_start = true;
                after_boundary = false;
            }
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if at_start {
            if !rest.starts_with(tag) {
                out.push_str(tag);
                out.push(' ');
            }
            at_start = false;
        }
        after_boundary = is_boundary(c);
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> SpeechSettings {
        serde_json::from_value(json!({
            "version": 7,
            "speed": 1.0,
            "languages": {
                "en": { "speak": "english", "transcribe": { "final": "parakeet-v3" } },
                "de": { "speak": "deutsch", "transcribe": { "live": "zipformer", "final": "parakeet-v3", "cleanup": "tidy" } }
            },
            "presets": {
                "english": {
                    "label": "English",
                    "chain": [
                        { "model": "edge", "voice": "en-US-AndrewNeural" },
                        { "model": "supertonic-3", "voice": "F1" },
                        { "model": "apple", "voice": "Samantha", "where": "device" }
                    ],
                    "fallback": "chain"
                },
                "deutsch": { "chain": [ { "model": "edge", "voice": "de-DE-KatjaNeural" } ] },
                "cloned": {
                    "chain": [ { "model": "elevenlabs::eleven_v3", "voice": "abc", "settings": { "stability": 1.0 } } ],
                    "fallback": "fail",
                    "tags": { "tag": "[monotone]", "placement": "clause" }
                }
            },
            "cleanup": { "tidy": { "model": "openai::gpt-5-mini", "context": ["selection"] } },
            "modes": [ { "match": { "mac_app": "com.apple.mail" }, "language": "de", "output": "paste" } ]
        }))
        .unwrap()
    }

    #[test]
    fn an_absent_record_is_empty_with_the_default_speed() {
        let parsed: SpeechSettings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(parsed, SpeechSettings::default());
        assert_eq!(parsed.speed, 1.0);
        parsed.validate().unwrap();
    }

    #[test]
    fn the_documented_shape_parses_validates_and_round_trips() {
        let settings = sample();
        settings.validate().unwrap();
        let back: SpeechSettings =
            serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
        assert_eq!(back, settings);
        assert_eq!(settings.presets["cloned"].fallback, Fallback::Fail);
        assert_eq!(settings.presets["deutsch"].fallback, Fallback::Chain);
        assert_eq!(
            settings.presets["english"].chain[2].place,
            Some(Place::Device)
        );
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["presets"]["english"]["chain"][2]["where"], "device");
        assert_eq!(
            json["languages"]["en"]["transcribe"]["final"],
            "parakeet-v3"
        );
    }

    #[test]
    fn dangling_references_are_refused() {
        let mut s = sample();
        s.languages.get_mut("en").unwrap().speak = Some("nope".into());
        assert!(s.validate().unwrap_err().contains("`nope`"));

        let mut s = sample();
        s.default_language = Some("fr".into());
        assert!(s.validate().unwrap_err().contains("default_language"));

        let mut s = sample();
        s.cleanup.clear();
        assert!(s.validate().unwrap_err().contains("tidy"));

        let mut s = sample();
        s.modes[0].language = Some("fr".into());
        assert!(s.validate().unwrap_err().contains("mode 0"));
    }

    #[test]
    fn nonsense_is_refused() {
        let mut s = sample();
        s.presets.get_mut("english").unwrap().chain.clear();
        assert!(s.validate().unwrap_err().contains("empty chain"));

        let mut s = sample();
        s.presets.get_mut("english").unwrap().chain[0].model = " ".into();
        assert!(s.validate().unwrap_err().contains("no model"));

        let mut s = sample();
        s.speed = 9.0;
        assert!(s.validate().unwrap_err().contains("speech.speed"));

        let mut s = sample();
        let preset = s.presets.remove("english").unwrap();
        s.presets.insert("has space".into(), preset);
        assert!(s.validate().is_err());

        let mut s = SpeechSettings::default();
        s.languages
            .insert("english!".into(), LanguageSettings::default());
        assert!(s.validate().unwrap_err().contains("BCP-47"));

        let mut s = sample();
        s.modes[0].matches = ModeMatch::default();
        assert!(s.validate().unwrap_err().contains("matches nothing"));

        let unknown = serde_json::from_value::<SpeechSettings>(json!({ "presetz": {} }));
        assert!(unknown.is_err());
    }

    #[test]
    fn language_keys_match_by_tag_then_primary_language() {
        let mut s = sample();
        assert_eq!(s.language_key("EN"), Some("en"));
        assert_eq!(s.language_key("en-GB"), Some("en"));
        assert_eq!(s.language_key("fr"), None);
        s.languages
            .insert("pt-BR".into(), LanguageSettings::default());
        assert_eq!(s.language_key("pt"), Some("pt-BR"));
        assert_eq!(s.transcribe_model("de-AT"), Some("parakeet-v3"));
        assert_eq!(s.transcribe_model("pt"), None);
        assert_eq!(s.languages_using("english"), vec!["en"]);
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
        assert_eq!(apply_tags("[calm] Hi.", &sentence), "[calm] Hi.");
        assert_eq!(apply_tags("", &sentence), "");
    }
}
