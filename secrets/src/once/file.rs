//! `once.json`: the one-use values that wait, sealed, and what became of the
//! others. The clock is the caller's: `now` is Unix time in milliseconds.
//!
//! A request can be forgotten before its values arrive, when a person stops
//! while they are being saved. Its id is then marked, so that the late save
//! is refused.
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::Path;

use chrono::{DateTime, SecondsFormat};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    BoundTo, Chosen, DEFAULT_EXPIRES_IN_S, Held, MAX_EXPIRES_IN_S, MAX_MARKS, MAX_REQUESTS,
    is_once_id,
};
use crate::access::is_authorized;
use crate::api::{
    OnceField, OnceSetRequest, OnceSetResponse, OnceState, OnceStatusResponse, StoreKind,
};
use crate::crypto::{self, MasterKey, Sealed};
use crate::error::{SecretsError, codes};
use crate::fsutil;
use crate::names::{ONCE_PREFIX, reference_for};
use crate::secret::SecretString;

pub const ONCE_FILE: &str = "once.json";
const ONCE_VERSION: u32 = 1;
/// How long a request is still known after its time is up, so that its reader
/// and the page hear `expired` and not that it never existed.
const KNOWN_AFTER_MS: i64 = 86_400_000;
/// How long a mark stands: as long as the longest request.
const MARK_LASTS_MS: i64 = MAX_EXPIRES_IN_S as i64 * 1_000;

/// `once.json`.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct OnceFile {
    version: u32,
    /// By `request_id`.
    requests: BTreeMap<String, Request>,
    /// The marks: `request_id`s forgotten before anything was saved under
    /// them, and the Unix time in milliseconds when each one ends.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    marks: BTreeMap<String, i64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Request {
    reader: String,
    /// Unix time in milliseconds.
    expires_at: i64,
    #[serde(default)]
    forgotten: bool,
    /// By field name.
    fields: BTreeMap<String, Field>,
}

/// One value, or what is left of it.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Field {
    /// `once.<32 hex>`: the name in its reference.
    id: String,
    #[serde(default)]
    used: bool,
    /// Gone once the value was handed out, forgotten or out of time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed: Option<SealedText>,
}

/// [`Sealed`] in base64: a [`Contents`], bound to the field's id.
#[derive(Debug, Serialize, Deserialize)]
struct SealedText {
    nonce: String,
    ciphertext: String,
}

/// What is sealed. The purpose is sealed with every value it binds, so a file
/// that lost a part never yields a value without its condition.
#[derive(Serialize, Deserialize)]
struct Contents {
    /// One of the two: what the person typed, or which saved secret it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<SecretString>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<Chosen>,
    #[serde(rename = "for", default)]
    bound_to: Option<BoundTo>,
    #[serde(default)]
    open: bool,
}

impl OnceFile {
    /// An empty one when there is no file. A file that cannot be read or
    /// parsed is an error for every call and never replaced: nothing tells
    /// which of its values were handed out.
    pub(crate) fn load(path: &Path) -> Result<Self, SecretsError> {
        let file = Self::read(path)?;
        if let Err(error) = fsutil::tighten(path, fsutil::FILE_MODE)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), error = %error, "could not narrow the permissions of the one-use values");
        }
        Ok(file)
    }

    /// [`OnceFile::load`] without touching the file.
    pub(crate) fn read(path: &Path) -> Result<Self, SecretsError> {
        let raw = match std::fs::read(path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    version: ONCE_VERSION,
                    requests: BTreeMap::new(),
                    marks: BTreeMap::new(),
                });
            }
            Err(error) => {
                return Err(SecretsError::vault(format!(
                    "one-use values {} could not be read: {}",
                    path.display(),
                    error.kind()
                )));
            }
        };
        let file: Self = serde_json::from_slice(&raw).map_err(|error| {
            SecretsError::vault(format!(
                "one-use values {} are not valid ({:?} error at line {}); move the file aside, its values are lost",
                path.display(),
                error.classify(),
                error.line()
            ))
        })?;
        if file.version != ONCE_VERSION {
            return Err(SecretsError::vault(format!(
                "one-use values {} have unsupported version {} (this worker reads {ONCE_VERSION})",
                path.display(),
                file.version
            )));
        }
        if !file.has_sound_ids() {
            return Err(SecretsError::vault(format!(
                "one-use values {} have an id that is malformed or not unique; move the file aside, its values are lost",
                path.display()
            )));
        }
        Ok(file)
    }

    /// Whether a value still waits for its reader.
    pub(crate) fn waits(&self, now: i64) -> bool {
        self.requests
            .values()
            .any(|request| request.holds_values() && !request.is_over(now))
    }

    /// Whether every id is well formed and there once: one that stood there
    /// twice would be handed out twice.
    fn has_sound_ids(&self) -> bool {
        let mut ids = HashSet::new();
        self.requests
            .values()
            .flat_map(|request| request.fields.values())
            .all(|field| is_once_id(&field.id) && ids.insert(field.id.as_str()))
    }

    /// Replace the file, durably: a removal that a power cut could undo has
    /// not happened yet. Where a directory cannot be synced at all (Windows,
    /// some network file systems), the replaced file is as sure as it gets.
    pub(crate) fn save(&self, path: &Path) -> Result<(), SecretsError> {
        let mut json = serde_json::to_vec_pretty(self)
            .map_err(|_| SecretsError::vault("one-use values could not be serialized"))?;
        json.push(b'\n');
        fsutil::write_private_atomic(path, &json)
            .and_then(|()| match path.parent().map_or(Ok(()), fsutil::sync_dir) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
                    ) =>
                {
                    Ok(())
                }
                synced => synced,
            })
            .map_err(|error| {
                SecretsError::vault(format!(
                    "one-use values {} could not be written: {}",
                    path.display(),
                    error.kind()
                ))
            })
    }

    /// Whether a request may be saved under `request_id` now.
    pub(crate) fn admit(&self, request_id: &str, now: i64) -> Result<(), SecretsError> {
        if self.known(request_id, now).is_some() || self.is_marked(request_id, now) {
            return Err(SecretsError::new(
                codes::ONCE_EXISTS,
                "this request_id was used before; secrets::once::status says what became of it",
            ));
        }
        let open = self
            .requests
            .values()
            .filter(|request| !request.is_over(now))
            .count();
        if open >= MAX_REQUESTS {
            return Err(SecretsError::new(
                codes::ONCE_FULL,
                format!("{MAX_REQUESTS} requests are open; try again when the time of one is up"),
            ));
        }
        Ok(())
    }

    /// Seal a validated and admitted request into the file. `chosen` has the
    /// fields with a saved secret, by name.
    pub(crate) fn add(
        &mut self,
        key: &MasterKey,
        request: OnceSetRequest,
        mut chosen: BTreeMap<String, Chosen>,
        now: i64,
    ) -> Result<OnceSetResponse, SecretsError> {
        let lasts_ms = i64::from(request.expires_in_s.unwrap_or(DEFAULT_EXPIRES_IN_S)) * 1_000;
        let mut fields = BTreeMap::new();
        for OnceField {
            name,
            value,
            from: _,
            bound_to,
            open,
        } in request.fields
        {
            let contents = Contents {
                value,
                from: chosen.remove(&name),
                bound_to,
                open,
            };
            fields.insert(name, Field::seal(key, contents)?);
        }
        let added = Request {
            reader: request.reader,
            expires_at: now.saturating_add(lasts_ms),
            forgotten: false,
            fields,
        };
        let response = OnceSetResponse {
            refs: added.refs(),
            expires_at: timestamp(added.expires_at),
        };
        self.requests.insert(request.request_id, added);
        Ok(response)
    }

    /// The field behind `id`, whose value `caller` may have now.
    pub(crate) fn held(
        &mut self,
        id: &str,
        caller: Option<&str>,
        now: i64,
    ) -> Result<&mut Field, SecretsError> {
        for request in self.requests.values_mut().filter(|r| r.is_known(now)) {
            let over = request.is_over(now);
            let forgotten = request.forgotten;
            let admitted = is_authorized(std::slice::from_ref(&request.reader), caller);
            let Some(field) = request.fields.values_mut().find(|field| field.id == id) else {
                continue;
            };
            let refusal = if !admitted {
                (
                    codes::SECRET_FORBIDDEN,
                    "this one-use value is for another worker",
                )
            } else if field.used {
                (codes::SECRET_USED, "this one-use value was already read")
            } else if forgotten {
                (
                    codes::SECRET_NOT_FOUND,
                    "this one-use value was removed before anything read it",
                )
            } else if over || field.sealed.is_none() {
                (
                    codes::SECRET_EXPIRED,
                    "this one-use value was not read in time",
                )
            } else {
                return Ok(field);
            };
            return Err(SecretsError::new(refusal.0, refusal.1));
        }
        Err(SecretsError::new(
            codes::SECRET_NOT_FOUND,
            "no secret is stored under that reference",
        ))
    }

    pub(crate) fn status(&self, request_id: &str, now: i64) -> OnceStatusResponse {
        match self.known(request_id, now) {
            None => OnceStatusResponse {
                state: if self.is_marked(request_id, now) {
                    OnceState::Forgotten
                } else {
                    OnceState::Unknown
                },
                refs: None,
                expires_at: None,
            },
            Some(request) => OnceStatusResponse {
                state: request.state(now),
                refs: Some(request.refs()),
                expires_at: Some(timestamp(request.expires_at)),
            },
        }
    }

    /// Remove what nobody has read yet, or mark an unknown request; whether
    /// that changed anything.
    pub(crate) fn forget(&mut self, request_id: &str, now: i64) -> bool {
        let known = self.requests.get_mut(request_id);
        if let Some(request) = known.filter(|request| request.is_known(now)) {
            if request.state(now) != OnceState::Saved {
                return false;
            }
            request.forgotten = true;
            request.erase();
            return true;
        }
        if self.is_marked(request_id, now) {
            return false;
        }
        // Full: the oldest mark goes, never a request.
        if self.marks.len() >= MAX_MARKS {
            let oldest = self.marks.iter().min_by_key(|(_, ends_at)| **ends_at);
            if let Some(oldest) = oldest.map(|(id, _)| id.clone()) {
                self.marks.remove(&oldest);
            }
        }
        self.marks
            .insert(request_id.to_owned(), now.saturating_add(MARK_LASTS_MS));
        true
    }

    /// The request, until a day after its time is up. What is left of it can
    /// stand in the file for longer: nothing in it has to be erased.
    fn known(&self, request_id: &str, now: i64) -> Option<&Request> {
        self.requests
            .get(request_id)
            .filter(|request| request.is_known(now))
    }

    fn is_marked(&self, request_id: &str, now: i64) -> bool {
        self.marks
            .get(request_id)
            .is_some_and(|ends_at| now < *ends_at)
    }

    /// Erase the values whose time is up, and drop the requests nobody asks
    /// about any more; whether anything changed.
    pub(crate) fn sweep(&mut self, now: i64) -> bool {
        let mut changed = false;
        self.requests.retain(|_, request| {
            if request.is_over(now) {
                changed |= request.erase();
            }
            let known = request.is_known(now);
            changed |= !known;
            known
        });
        self.marks.retain(|_, ends_at| {
            let stands = now < *ends_at;
            changed |= !stands;
            stands
        });
        changed
    }

    /// When the next value has to be erased.
    pub(crate) fn next_end(&self) -> Option<i64> {
        self.requests
            .values()
            .filter(|request| request.holds_values())
            .map(|request| request.expires_at)
            .min()
    }
}

impl Request {
    fn is_over(&self, now: i64) -> bool {
        now >= self.expires_at
    }

    fn is_known(&self, now: i64) -> bool {
        now < self.expires_at.saturating_add(KNOWN_AFTER_MS)
    }

    fn holds_values(&self) -> bool {
        self.fields.values().any(|field| field.sealed.is_some())
    }

    fn erase(&mut self) -> bool {
        let held = self.holds_values();
        for field in self.fields.values_mut() {
            field.sealed = None;
        }
        held
    }

    fn state(&self, now: i64) -> OnceState {
        if self.forgotten {
            OnceState::Forgotten
        } else if self.fields.values().all(|field| field.used) {
            OnceState::Used
        } else if self.holds_values() && !self.is_over(now) {
            OnceState::Saved
        } else {
            OnceState::Expired
        }
    }

    fn refs(&self) -> BTreeMap<String, String> {
        self.fields
            .iter()
            .map(|(name, field)| (name.clone(), reference_for(StoreKind::Vault, &field.id)))
            .collect()
    }
}

impl Field {
    fn seal(key: &MasterKey, contents: Contents) -> Result<Self, SecretsError> {
        let id = format!("{ONCE_PREFIX}{}", uuid::Uuid::new_v4().simple());
        let json = serde_json::to_vec(&contents)
            .map(Zeroizing::new)
            .map_err(|_| SecretsError::vault("a one-use value could not be serialized"))?;
        let sealed = key.seal(&id, &json)?;
        Ok(Self {
            id,
            used: false,
            sealed: Some(SealedText {
                nonce: crypto::encode(&sealed.nonce),
                ciphertext: crypto::encode(&sealed.ciphertext),
            }),
        })
    }

    /// Take the value out, for the purpose it was saved for. On an error the
    /// field still has it. The value may be handed on only once the file is
    /// saved without it. Also says whether it was saved as open text.
    pub(crate) fn take(
        &mut self,
        key: &MasterKey,
        asked_for: Option<&BoundTo>,
    ) -> Result<(Held, bool), SecretsError> {
        let damaged = || SecretsError::vault(format!("one-use value `{}` is damaged", self.id));
        let sealed = self
            .sealed
            .as_ref()
            .and_then(SealedText::decode)
            .ok_or_else(damaged)?;
        let json = key.open(&self.id, &sealed)?;
        let contents: Contents = serde_json::from_slice(&json).map_err(|_| damaged())?;
        let agreed = match (&contents.bound_to, asked_for) {
            (None, None) => true,
            (Some(bound_to), Some(asked_for)) => bound_to.is(asked_for),
            _ => false,
        };
        if !agreed {
            return Err(SecretsError::new(
                codes::SECRET_FORBIDDEN,
                "this one-use value was saved for something else than `for` says",
            ));
        }
        let held = match (contents.value, contents.from) {
            (Some(value), None) => Held::Value(value),
            (None, Some(chosen)) => Held::Saved(chosen),
            _ => return Err(damaged()),
        };
        self.used = true;
        self.sealed = None;
        Ok((held, contents.open))
    }
}

impl SealedText {
    fn decode(&self) -> Option<Sealed> {
        Some(Sealed {
            nonce: crypto::decode(&self.nonce)?.try_into().ok()?,
            ciphertext: crypto::decode(&self.ciphertext)?,
        })
    }
}

fn timestamp(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::once::testing::request;
    use serde_json::{Value, json};

    const NOW: i64 = 1_800_000_000_000;
    const HOUR: i64 = 3_600_000;

    fn key() -> MasterKey {
        MasterKey::from_bytes([7; crypto::KEY_LEN])
    }

    fn empty() -> OnceFile {
        OnceFile {
            version: ONCE_VERSION,
            requests: BTreeMap::new(),
            marks: BTreeMap::new(),
        }
    }

    /// Add a request and return the id behind its field `token`.
    fn add(file: &mut OnceFile, change: Value) -> String {
        let request = request(change);
        request.validate().unwrap();
        file.admit(&request.request_id, NOW).unwrap();
        let added = file.add(&key(), request, BTreeMap::new(), NOW).unwrap();
        added.refs["token"]
            .strip_prefix("secret://")
            .unwrap()
            .to_owned()
    }

    fn bound(value: Value) -> BoundTo {
        serde_json::from_value(value).unwrap()
    }

    fn take(
        file: &mut OnceFile,
        id: &str,
        caller: Option<&str>,
        asked_for: Option<&BoundTo>,
        now: i64,
    ) -> Result<SecretString, SecretsError> {
        match file.held(id, caller, now)?.take(&key(), asked_for)? {
            (Held::Value(value), _) => Ok(value),
            (Held::Saved(saved), _) => panic!("a saved secret: {saved:?}"),
        }
    }

    #[test]
    fn a_value_goes_to_its_reader_as_typed_and_once() {
        let mut file = empty();
        let typed = "  made-up\nvalue \n";
        let id = add(
            &mut file,
            json!({"fields": [{"name": "token", "value": typed}]}),
        );
        assert!(is_once_id(&id), "{id}");
        // Nobody else, and asking does not use it up.
        for caller in [None, Some("harness"), Some("ide "), Some("")] {
            let error = take(&mut file, &id, caller, None, NOW).unwrap_err();
            assert_eq!(error.code, codes::SECRET_FORBIDDEN);
        }
        let value = take(&mut file, &id, Some("ide"), None, NOW).unwrap();
        assert_eq!(value.expose(), typed);
        let again = take(&mut file, &id, Some("ide"), None, NOW).unwrap_err();
        assert_eq!(again.code, codes::SECRET_USED);
        // Whoever else asks does not even learn that.
        let other = take(&mut file, &id, Some("harness"), None, NOW).unwrap_err();
        assert_eq!(other.code, codes::SECRET_FORBIDDEN);
        let unknown = format!("{ONCE_PREFIX}{}", "0".repeat(32));
        let error = take(&mut file, &unknown, Some("ide"), None, NOW).unwrap_err();
        assert_eq!(error.code, codes::SECRET_NOT_FOUND);
    }

    #[test]
    fn a_value_is_only_for_what_it_was_saved_for() {
        let command = json!({"command": "npm", "args": ["publish", 0.1, null], "cwd": "/w"});
        let mut file = empty();
        let id = add(
            &mut file,
            json!({"fields": [{"name": "token", "value": "made-up-value", "for": command}]}),
        );
        for wrong in [
            None,
            Some(json!({"command": "npm", "args": ["publisH", 0.1, null], "cwd": "/w"})),
            Some(json!({"command": "npm", "args": ["publish", 0.1], "cwd": "/w"})),
            Some(json!({"command": "npm", "args": ["publish", 0.1, null]})),
            Some(json!("npm")),
        ] {
            let wrong = wrong.map(bound);
            let error = take(&mut file, &id, Some("ide"), wrong.as_ref(), NOW).unwrap_err();
            assert_eq!(error.code, codes::SECRET_FORBIDDEN);
            assert!(!error.message.contains("npm"), "{error}");
        }
        // The same JSON, its fields in another order.
        let same = bound(json!({"cwd": "/w", "args": ["publish", 0.1, null], "command": "npm"}));
        take(&mut file, &id, Some("ide"), Some(&same), NOW).unwrap();

        // Saved for nothing in particular: a purpose is one too many.
        let id = add(&mut file, json!({"request_id": "request-0000000002"}));
        let error = take(&mut file, &id, Some("ide"), Some(&same), NOW).unwrap_err();
        assert_eq!(error.code, codes::SECRET_FORBIDDEN);
        take(&mut file, &id, Some("ide"), None, NOW).unwrap();
    }

    #[test]
    fn each_field_opens_only_with_its_own_purpose() {
        let mut file = empty();
        let publish = json!({"command": "npm", "args": ["publish"]});
        let deploy = json!({"command": "deploy"});
        let token = add(
            &mut file,
            json!({"fields": [
                {"name": "token", "value": "made-up-1", "for": publish},
                {"name": "user", "value": "made-up-2", "for": deploy},
                {"name": "plain", "value": "made-up-3"}
            ]}),
        );
        let refs = file.status("request-0000000001", NOW).refs.unwrap();
        let id = |field: &str| refs[field].strip_prefix("secret://").unwrap().to_owned();
        let (publish, deploy) = (bound(publish), bound(deploy));
        let fields = [
            (token, Some(&publish), "made-up-1"),
            (id("user"), Some(&deploy), "made-up-2"),
            (id("plain"), None, "made-up-3"),
        ];
        for (id, own, _) in &fields {
            for asked_for in [Some(&publish), Some(&deploy), None] {
                if asked_for.map(|b| &b.0) == own.map(|b| &b.0) {
                    continue;
                }
                let error = take(&mut file, id, Some("ide"), asked_for, NOW).unwrap_err();
                assert_eq!(error.code, codes::SECRET_FORBIDDEN);
            }
        }
        for (id, own, value) in &fields {
            let taken = take(&mut file, id, Some("ide"), *own, NOW).unwrap();
            assert_eq!(taken.expose(), *value);
        }
    }

    #[test]
    fn a_request_id_is_known_until_its_time_is_up() {
        let mut file = empty();
        let used = add(&mut file, json!({}));
        take(&mut file, &used, Some("ide"), None, NOW).unwrap();
        let forgotten = add(&mut file, json!({"request_id": "request-0000000002"}));
        assert!(file.forget("request-0000000002", NOW));
        assert!(!file.forget("request-0000000002", NOW));
        assert!(!file.forget("request-0000000001", NOW), "nothing was left");
        let error = take(&mut file, &forgotten, Some("ide"), None, NOW).unwrap_err();
        assert_eq!(error.code, codes::SECRET_NOT_FOUND);

        for now in [NOW, NOW + HOUR - 1] {
            file.sweep(now);
            for id in ["request-0000000001", "request-0000000002"] {
                assert_eq!(file.admit(id, now).unwrap_err().code, codes::ONCE_EXISTS);
            }
            assert_eq!(
                file.status("request-0000000001", now).state,
                OnceState::Used
            );
            assert_eq!(
                file.status("request-0000000002", now).state,
                OnceState::Forgotten
            );
        }
        // No value waits, so no timer comes round, and still it is over.
        let end = NOW + HOUR + KNOWN_AFTER_MS;
        assert_eq!(file.next_end(), None);
        for id in ["request-0000000001", "request-0000000002"] {
            assert_ne!(file.status(id, end - 1).state, OnceState::Unknown);
            let status = file.status(id, end);
            assert_eq!(status.state, OnceState::Unknown);
            assert!(status.refs.is_none() && status.expires_at.is_none());
            file.admit(id, end).unwrap();
        }
        // As for any it never heard of.
        assert!(file.forget("request-0000000001", end));
        assert!(file.admit("request-0000000001", end).is_err());
        let error = take(&mut file, &used, Some("ide"), None, end).unwrap_err();
        assert_eq!(error.code, codes::SECRET_NOT_FOUND);
        assert!(file.sweep(end));
        assert!(file.requests.is_empty());
    }

    #[test]
    fn a_request_forgotten_before_it_is_saved_stays_out_for_a_day() {
        let mut file = empty();
        let id = "request-0000000001";
        assert!(file.forget(id, NOW));
        assert!(!file.forget(id, NOW + 1), "it was already");
        let end = NOW + MARK_LASTS_MS;
        for now in [NOW, end - 1] {
            assert!(!file.sweep(now));
            assert_eq!(file.admit(id, now).unwrap_err().code, codes::ONCE_EXISTS);
            let status = file.status(id, now);
            assert_eq!(status.state, OnceState::Forgotten);
            assert!(status.refs.is_none() && status.expires_at.is_none());
        }
        // No value waits, so nothing has to be erased at a certain time.
        assert_eq!(file.next_end(), None);
        assert_eq!(file.status(id, end).state, OnceState::Unknown);
        file.admit(id, end).unwrap();
        assert!(file.sweep(end));
        assert!(file.marks.is_empty());
    }

    #[test]
    fn marks_have_a_limit_of_their_own_and_the_oldest_goes() {
        let mut file = empty();
        let held = add(&mut file, json!({}));
        let mark = |n: usize| format!("forgotten-{n:010}");
        // Later marks have earlier names: age decides, not the name.
        for n in 0..MAX_MARKS {
            assert!(file.forget(&mark(MAX_MARKS - n), NOW + n as i64));
        }
        let now = NOW + MAX_MARKS as i64;
        file.admit("request-9999999999", now).unwrap();
        assert!(file.forget("request-0000000002", now));
        assert_eq!(file.marks.len(), MAX_MARKS);
        let state = |id: &str| file.status(id, now).state;
        assert_eq!(state(&mark(MAX_MARKS)), OnceState::Unknown);
        assert_eq!(state(&mark(MAX_MARKS - 1)), OnceState::Forgotten);
        assert_eq!(state("request-0000000002"), OnceState::Forgotten);
        assert_eq!(state("request-0000000001"), OnceState::Saved);
        take(&mut file, &held, Some("ide"), None, now).unwrap();
    }

    #[test]
    fn a_value_out_of_time_is_refused_and_then_erased() {
        let mut file = empty();
        let id = add(&mut file, json!({"expires_in_s": 60}));
        let end = NOW + 60_000;
        assert_eq!(file.next_end(), Some(end));
        assert!(!file.sweep(end - 1));
        assert_eq!(
            file.status("request-0000000001", end - 1).state,
            OnceState::Saved
        );
        // Refused at once, whether or not the sweep has come round.
        for swept in [false, true] {
            assert_eq!(file.next_end().is_none(), swept);
            let error = take(&mut file, &id, Some("ide"), None, end).unwrap_err();
            assert_eq!(error.code, codes::SECRET_EXPIRED);
            let status = file.status("request-0000000001", end);
            assert_eq!(status.state, OnceState::Expired);
            assert!(!file.forget("request-0000000001", end));
            assert_eq!(file.sweep(end), !swept);
        }
        assert!(!serde_json::to_string(&file).unwrap().contains("ciphertext"));
        // A clock set back does not bring it back either.
        let error = take(&mut file, &id, Some("ide"), None, NOW).unwrap_err();
        assert_eq!(error.code, codes::SECRET_EXPIRED);
    }

    #[test]
    fn each_of_several_values_is_used_on_its_own() {
        let mut file = empty();
        let fields = json!([{"name": "token", "value": "made-up-1"}, {"name": "user", "value": "made-up-2"}]);
        let token = add(&mut file, json!({"fields": fields}));
        take(&mut file, &token, Some("ide"), None, NOW).unwrap();
        let status = file.status("request-0000000001", NOW);
        assert_eq!(status.state, OnceState::Saved);
        let refs = status.refs.unwrap();
        assert_eq!(refs.keys().collect::<Vec<_>>(), ["token", "user"]);
        let user = refs["user"].strip_prefix("secret://").unwrap();
        // The rest can still be forgotten.
        assert!(file.forget("request-0000000001", NOW));
        let error = take(&mut file, user, Some("ide"), None, NOW).unwrap_err();
        assert_eq!(error.code, codes::SECRET_NOT_FOUND);
        let error = take(&mut file, &token, Some("ide"), None, NOW).unwrap_err();
        assert_eq!(error.code, codes::SECRET_USED);
    }

    #[test]
    fn at_most_256_requests_are_open() {
        let mut file = empty();
        for n in 0..MAX_REQUESTS {
            add(&mut file, json!({"request_id": format!("request-{n:010}")}));
        }
        let error = file.admit("request-9999999999", NOW).unwrap_err();
        assert_eq!(error.code, codes::ONCE_FULL);
        // A known id is told so even then; time makes room.
        let error = file.admit("request-0000000000", NOW).unwrap_err();
        assert_eq!(error.code, codes::ONCE_EXISTS);
        file.admit("request-9999999999", NOW + HOUR).unwrap();
    }

    #[test]
    fn a_value_is_bound_to_its_id_and_its_key() {
        let mut file = empty();
        let first = add(&mut file, json!({}));
        let second = add(
            &mut file,
            json!({"request_id": "request-0000000002", "reader": "harness"}),
        );
        // The other reader's value moved under the caller's own id.
        let moved = file.held(&first, Some("ide"), NOW).unwrap().sealed.take();
        file.held(&second, Some("harness"), NOW).unwrap().sealed = moved;
        let error = take(&mut file, &second, Some("harness"), None, NOW).unwrap_err();
        assert_eq!(error.code, codes::DECRYPT_FAILED);

        let mut file = empty();
        let id = add(&mut file, json!({}));
        let other = MasterKey::from_bytes([8; crypto::KEY_LEN]);
        let field = file.held(&id, Some("ide"), NOW).unwrap();
        assert!(field.take(&other, None).is_err());
        // Not used up by that.
        assert!(field.take(&key(), None).is_ok());
    }

    #[test]
    fn nothing_printed_or_serialized_shows_a_value_or_its_purpose() {
        let mut file = empty();
        add(
            &mut file,
            json!({"fields": [
                {"name": "token", "value": "made-up-value", "for": {"command": "made-up-command"}}
            ]}),
        );
        let shown = format!(
            "{file:?} {} {:?}",
            serde_json::to_string(&file).unwrap(),
            file.status("request-0000000001", NOW)
        );
        assert!(!shown.contains("made-up"), "{shown}");
    }
}
