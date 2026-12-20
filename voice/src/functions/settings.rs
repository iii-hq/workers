//! `voice::settings::{get,set}` and `voice::presets::{list,get,set,remove}`:
//! the speech settings record, read from the live configuration and written
//! back into the worker's own configuration entry.
//!
//! A write reads the stored value as written (environment references left
//! alone), changes `speech` only, raises its version, validates the record
//! and stores it; the new record is live before the call returns, and
//! `voice::on-settings-changed` announces it. Writes are serialized in the
//! worker, and `if_version` lets a caller refuse to overwrite a change it has
//! not seen.

use std::sync::Mutex;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::AppState;
use crate::events::{Emitter, EventKind, SettingsChangedEvent};
use crate::speech_settings::{Preset, SpeechSettings};

pub const GET_ID: &str = "voice::settings::get";
pub const GET_DESC: &str = "The speech settings record: presets (named voices as chains of \
                            {model, voice}), each language's preset and transcription models, the \
                            default speed, and its version.";
pub const SET_ID: &str = "voice::settings::set";
pub const SET_DESC: &str = "Replace the whole speech settings record. Raises its version and emits \
                            voice::on-settings-changed. Pass if_version to refuse the write when \
                            the record changed since it was read.";
pub const PRESETS_LIST_ID: &str = "voice::presets::list";
pub const PRESETS_LIST_DESC: &str = "Every speech preset with its chain, fallback policy and tags, \
                                     plus the languages that read with it and the record version.";
pub const PRESETS_GET_ID: &str = "voice::presets::get";
pub const PRESETS_GET_DESC: &str = "One speech preset by id, with the languages that read with it.";
pub const PRESETS_SET_ID: &str = "voice::presets::set";
pub const PRESETS_SET_DESC: &str = "Add or replace one speech preset. Raises the record version and \
                                    emits voice::on-settings-changed.";
pub const PRESETS_REMOVE_ID: &str = "voice::presets::remove";
pub const PRESETS_REMOVE_DESC: &str = "Remove one speech preset. Refused while a language reads \
                                       with it; raises the record version and emits \
                                       voice::on-settings-changed.";

/// Serializes writes and remembers what was last announced, so a change
/// written here and the configuration reload that follows it raise one
/// event, and a change made in Settings raises one too.
pub struct SettingsStore {
    write: tokio::sync::Mutex<()>,
    announced: Mutex<SpeechSettings>,
    /// Records announced before the last one, newest last, so an old copy
    /// saved back can be told from a new edit.
    earlier: Mutex<std::collections::VecDeque<SpeechSettings>>,
}

/// How many earlier records are remembered.
const EARLIER_KEPT: usize = 32;

impl SettingsStore {
    pub fn new(initial: &SpeechSettings) -> Self {
        Self {
            write: tokio::sync::Mutex::new(()),
            announced: Mutex::new(initial.clone()),
            earlier: Mutex::new(std::collections::VecDeque::new()),
        }
    }

    /// Whether `speech` is a record announced before the last one.
    fn was_announced(&self, speech: &SpeechSettings) -> bool {
        self.earlier
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(speech)
    }

    /// The version last announced: no write may go below it.
    pub fn floor(&self) -> u64 {
        self.announced
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .version
    }

    /// The record last announced.
    fn announced(&self) -> SpeechSettings {
        self.announced
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Emit `voice::on-settings-changed` when `speech` differs from the
    /// record last announced.
    pub async fn announce(&self, emitter: &Emitter, speech: &SpeechSettings) {
        {
            let mut last = self.announced.lock().unwrap_or_else(|e| e.into_inner());
            if *last == *speech {
                return;
            }
            let previous = std::mem::replace(&mut *last, speech.clone());
            let mut earlier = self.earlier.lock().unwrap_or_else(|e| e.into_inner());
            earlier.push_back(previous);
            if earlier.len() > EARLIER_KEPT {
                earlier.pop_front();
            }
        }
        let event = SettingsChangedEvent {
            version: speech.version,
            timestamp_ms: crate::events::now_ms(),
        };
        emitter.emit(EventKind::SettingsChanged, &event).await;
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct GetRequest {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetRequest {
    /// The whole record; its `version` is ignored and raised by one.
    pub settings: SpeechSettings,
    /// Refuse the write unless the stored record is at this version.
    #[serde(default)]
    pub if_version: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WriteResponse {
    /// The record's version after the write.
    pub version: u64,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PresetsListRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PresetEntry {
    pub id: String,
    #[serde(flatten)]
    pub preset: Preset,
    /// Languages that read with this preset.
    pub languages: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PresetsListResponse {
    pub version: u64,
    pub presets: Vec<PresetEntry>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PresetsGetRequest {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PresetsSetRequest {
    pub id: String,
    pub preset: Preset,
    /// Refuse the write unless the stored record is at this version.
    #[serde(default)]
    pub if_version: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PresetsRemoveRequest {
    pub id: String,
    /// Refuse the write unless the stored record is at this version.
    #[serde(default)]
    pub if_version: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PresetsRemoveResponse {
    /// False when there was no such preset (nothing was written).
    pub removed: bool,
    pub version: u64,
}

fn entry(settings: &SpeechSettings, id: &str, preset: &Preset) -> PresetEntry {
    PresetEntry {
        id: id.to_string(),
        preset: preset.clone(),
        languages: settings
            .languages_using(id)
            .into_iter()
            .map(str::to_string)
            .collect(),
    }
}

pub async fn get(state: &AppState, _req: GetRequest) -> Result<SpeechSettings, String> {
    Ok(state.cfg.read().await.speech.clone())
}

pub async fn presets_list(
    state: &AppState,
    _req: PresetsListRequest,
) -> Result<PresetsListResponse, String> {
    let cfg = state.cfg.read().await.clone();
    let speech = &cfg.speech;
    Ok(PresetsListResponse {
        version: speech.version,
        presets: speech
            .presets
            .iter()
            .map(|(id, preset)| entry(speech, id, preset))
            .collect(),
    })
}

pub async fn presets_get(state: &AppState, req: PresetsGetRequest) -> Result<PresetEntry, String> {
    let cfg = state.cfg.read().await.clone();
    let preset = cfg
        .speech
        .presets
        .get(req.id.trim())
        .ok_or_else(|| format!("no preset `{}`", req.id.trim()))?;
    Ok(entry(&cfg.speech, req.id.trim(), preset))
}

pub async fn set(state: &AppState, req: SetRequest) -> Result<WriteResponse, String> {
    let settings = req.settings;
    let next = write(state, req.if_version, move |speech| {
        let next = SpeechSettings {
            version: speech.version,
            ..settings
        };
        let changed = *speech != next;
        *speech = next;
        Ok(changed)
    })
    .await?;
    Ok(WriteResponse {
        version: next.version,
    })
}

pub async fn presets_set(
    state: &AppState,
    req: PresetsSetRequest,
) -> Result<WriteResponse, String> {
    let id = req.id.trim().to_string();
    let preset = req.preset;
    let next = write(state, req.if_version, move |speech| {
        let changed = speech.presets.get(&id) != Some(&preset);
        speech.presets.insert(id, preset);
        Ok(changed)
    })
    .await?;
    Ok(WriteResponse {
        version: next.version,
    })
}

pub async fn presets_remove(
    state: &AppState,
    req: PresetsRemoveRequest,
) -> Result<PresetsRemoveResponse, String> {
    let id = req.id.trim().to_string();
    let mut removed = false;
    let next = write(state, req.if_version, |speech| {
        let using = speech.languages_using(&id);
        if !using.is_empty() {
            return Err(format!(
                "preset `{id}` reads {}; assign those languages another preset first",
                using.join(", ")
            ));
        }
        removed = speech.presets.remove(&id).is_some();
        Ok(removed)
    })
    .await?;
    Ok(PresetsRemoveResponse {
        removed,
        version: next.version,
    })
}

/// The stored entry with `change` applied to its speech record: the record
/// it read, the version checked against `if_version`, raised above both the
/// stored version and `floor` when `change` says it changed something, and
/// the record validated. `None` when nothing changed.
pub fn change_entry(
    raw: Value,
    if_version: Option<u64>,
    floor: u64,
    change: impl FnOnce(&mut SpeechSettings) -> Result<bool, String>,
) -> Result<Option<(Value, SpeechSettings)>, String> {
    let mut raw = match raw {
        Value::Null => Value::Object(Default::default()),
        Value::Object(map) => Value::Object(map),
        _ => return Err("the voice configuration is not an object".to_string()),
    };
    let current: SpeechSettings = match raw.get("speech") {
        None | Some(Value::Null) => SpeechSettings::default(),
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|e| format!("the stored speech settings do not parse: {e}"))?,
    };
    if let Some(expected) = if_version
        && expected != current.version
    {
        return Err(format!(
            "the speech settings are at version {}, not {expected}; read them again",
            current.version
        ));
    }
    let mut next = current.clone();
    if !change(&mut next)? {
        return Ok(None);
    }
    next.version = current.version.max(floor) + 1;
    next.validate()?;
    raw["speech"] = serde_json::to_value(&next).map_err(|e| e.to_string())?;
    Ok(Some((raw, next)))
}

async fn write(
    state: &AppState,
    if_version: Option<u64>,
    change: impl FnOnce(&mut SpeechSettings) -> Result<bool, String>,
) -> Result<SpeechSettings, String> {
    let _guard = state.settings.write.lock().await;
    write_locked(state, if_version, change).await
}

/// [`write`] for a caller that holds the write lock.
async fn write_locked(
    state: &AppState,
    if_version: Option<u64>,
    change: impl FnOnce(&mut SpeechSettings) -> Result<bool, String>,
) -> Result<SpeechSettings, String> {
    let raw = crate::configuration::get_raw_value(&state.iii).await?;
    let floor = state.settings.floor();
    let Some((value, next)) = change_entry(raw, if_version, floor, change)? else {
        return Ok(state.cfg.read().await.speech.clone());
    };
    crate::configuration::set_value(&state.iii, value).await?;
    // Live now, not only once the configuration worker's update arrives,
    // and announced as the worker reads it. The write is stored either way.
    match crate::configuration::fetch_config(&state.iii).await {
        // Something saved an older record in between: this write's record
        // stays the current one, and when that record was one announced
        // earlier (a Settings form saving the copy it opened with) the reload
        // of that save puts this one back.
        Ok(mut cfg) if cfg.speech.version < next.version => {
            cfg.speech = next.clone();
            crate::configuration::apply_config(&state.cfg, cfg).await;
            state.settings.announce(&state.emitter, &next).await;
            Ok(next)
        }
        Ok(cfg) => {
            let speech = cfg.speech.clone();
            crate::configuration::apply_config(&state.cfg, cfg).await;
            state.settings.announce(&state.emitter, &speech).await;
            Ok(speech)
        }
        Err(e) => {
            tracing::warn!(error = %e, "speech settings stored; reading them back failed");
            Ok(next)
        }
    }
}

/// What a configuration reload means for the speech settings record.
#[derive(Debug, PartialEq, Eq)]
pub enum ReloadAction {
    /// The record is the one last announced.
    Nothing,
    /// A newer record: announce it.
    Announce,
    /// Changed without raising the version (with `configuration::set`, say):
    /// raise it so the version moves with every change.
    Raise,
    /// A record announced earlier came back exactly (a Settings form saving
    /// the copy it opened with): put the announced record back, so a change
    /// made meanwhile through these functions is not lost.
    Restore,
}

pub fn reload_action(
    announced: &SpeechSettings,
    loaded: &SpeechSettings,
    announced_earlier: bool,
) -> ReloadAction {
    if loaded == announced {
        ReloadAction::Nothing
    } else if loaded.version > announced.version {
        ReloadAction::Announce
    } else if loaded.version < announced.version && announced_earlier {
        ReloadAction::Restore
    } else {
        ReloadAction::Raise
    }
}

/// After the configuration reloads, decide on the record the worker now
/// holds (read again under the write lock, so a reload that lost a race
/// with a write decides on the newest record) and act on it.
pub async fn on_reload(state: &AppState) {
    let _guard = state.settings.write.lock().await;
    let cfg = match crate::configuration::fetch_config(&state.iii).await {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::warn!(error = %e, "speech settings reload: could not read the configuration");
            return;
        }
    };
    let loaded = cfg.speech.clone();
    crate::configuration::apply_config(&state.cfg, cfg).await;
    let announced = state.settings.announced();
    let earlier = state.settings.was_announced(&loaded);
    let result = match reload_action(&announced, &loaded, earlier) {
        ReloadAction::Nothing => return,
        ReloadAction::Announce => {
            state.settings.announce(&state.emitter, &loaded).await;
            return;
        }
        ReloadAction::Raise => write_locked(state, None, |_| Ok(true)).await,
        ReloadAction::Restore => {
            tracing::warn!(
                stored = loaded.version,
                announced = announced.version,
                "an earlier speech settings record was saved over the current one; restoring the current one"
            );
            write_locked(state, None, move |speech| {
                *speech = announced;
                Ok(true)
            })
            .await
        }
    };
    if let Err(e) = result {
        tracing::warn!(error = %e, "could not write the speech settings back; announcing as stored");
        state.settings.announce(&state.emitter, &loaded).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::test_support::RecordingDeliverer;
    use serde_json::json;
    use std::sync::Arc;

    fn preset(model: &str) -> Preset {
        serde_json::from_value(json!({ "chain": [ { "model": model } ] })).unwrap()
    }

    #[test]
    fn a_write_changes_only_speech_and_raises_the_version() {
        let raw = json!({ "stt": { "openai": { "api_key": "${OPENAI_API_KEY}" } }, "speech": { "version": 4 } });
        let (value, next) = change_entry(raw, Some(4), 0, |s| {
            s.presets.insert("english".into(), preset("edge"));
            Ok(true)
        })
        .unwrap()
        .unwrap();
        assert_eq!(next.version, 5);
        assert_eq!(value["stt"]["openai"]["api_key"], "${OPENAI_API_KEY}");
        assert_eq!(value["speech"]["version"], 5);
        assert_eq!(
            value["speech"]["presets"]["english"]["chain"][0]["model"],
            "edge"
        );
    }

    #[test]
    fn a_version_never_goes_below_the_one_announced() {
        let (_, next) = change_entry(json!({ "speech": { "version": 2 } }), None, 9, |_| Ok(true))
            .unwrap()
            .unwrap();
        assert_eq!(next.version, 10);
    }

    #[test]
    fn a_stale_version_is_refused() {
        let err = change_entry(json!({ "speech": { "version": 2 } }), Some(1), 0, |_| {
            Ok(true)
        })
        .unwrap_err();
        assert!(err.contains("version 2"), "{err}");
    }

    #[test]
    fn an_empty_entry_starts_at_version_one() {
        let (value, next) = change_entry(Value::Null, None, 0, |s| {
            s.speed = 1.1;
            Ok(true)
        })
        .unwrap()
        .unwrap();
        assert_eq!(next.version, 1);
        assert_eq!(value["speech"]["speed"], 1.1);
    }

    #[test]
    fn an_invalid_result_is_refused_and_nothing_is_written() {
        let err = change_entry(Value::Null, None, 0, |s| {
            s.languages.insert(
                "en".into(),
                crate::speech_settings::LanguageSettings {
                    speak: Some("missing".into()),
                    ..Default::default()
                },
            );
            Ok(true)
        })
        .unwrap_err();
        assert!(err.contains("missing"), "{err}");
    }

    #[test]
    fn no_change_writes_nothing() {
        assert!(
            change_entry(Value::Null, None, 0, |_| Ok(false))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_reload_is_announced_raised_or_restored() {
        let at = |version: u64, speed: f64| SpeechSettings {
            version,
            speed,
            ..SpeechSettings::default()
        };
        let announced = at(5, 1.0);
        let action =
            |loaded: SpeechSettings, earlier: bool| reload_action(&announced, &loaded, earlier);
        assert_eq!(action(at(5, 1.0), false), ReloadAction::Nothing);
        assert_eq!(action(at(6, 1.0), false), ReloadAction::Announce);
        assert_eq!(action(at(5, 1.2), false), ReloadAction::Raise);
        // An old copy saved back is undone; a new edit at a low version is kept.
        assert_eq!(action(at(4, 1.2), true), ReloadAction::Restore);
        assert_eq!(action(at(0, 1.3), false), ReloadAction::Raise);
    }

    #[tokio::test]
    async fn a_change_is_announced_once() {
        let recorder = Arc::new(RecordingDeliverer::default());
        let emitter = Emitter::new(recorder.clone());
        let store = SettingsStore::new(&SpeechSettings::default());
        let next = SpeechSettings {
            version: 3,
            speed: 1.2,
            ..SpeechSettings::default()
        };
        store.announce(&emitter, &next).await;
        store.announce(&emitter, &next).await;
        assert!(store.was_announced(&SpeechSettings::default()));
        assert!(!store.was_announced(&next));
        store.announce(&emitter, &SpeechSettings::default()).await;
        let calls = recorder.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "voice::on-settings-changed");
        assert_eq!(calls[0].1["version"], 3);
    }
}
