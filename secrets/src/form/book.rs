//! The forms file: `<data_dir>/forms.json`, every form this worker
//! remembers and, sealed under the vault's master key, what was typed in the
//! ones it still keeps.
//!
//! It is a file of its own so that a `secrets` that does not know the forms
//! can still open the vault, and so that nothing written for the vault
//! (`secrets::list`, `get`, `set`, a worker backend) reads or rewrites what
//! a person typed: no hint and no fingerprint of it exists anywhere.
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use super::{ALL_KEEPS, Field, FormState, FormView, GoneBy, Keep, Newcomer, Replaces};
use crate::api::StoreKind;
use crate::crypto::{self, MasterKey, NONCE_LEN, Sealed};
use crate::error::SecretsError;
use crate::fsutil;
use crate::names::{is_valid_name, reference_for};
use crate::secret::SecretString;

pub const FORMS_FILE: &str = "forms.json";
const FORMS_VERSION: u32 = 1;
/// A form that holds nothing is only there to draw its card in an old
/// conversation. The newest stay.
const REMEMBERED: usize = 500;
const REMEMBERED_DAYS: i64 = 90;

pub type Values = BTreeMap<String, SecretString>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Book {
    pub version: u32,
    #[serde(default)]
    pub forms: BTreeMap<String, FormRecord>,
    /// The workers a person gave a value to, and since when. A name that is
    /// not here is new to the forms.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub known: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FormRecord {
    pub form_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub title: String,
    pub why: String,
    #[serde(rename = "for")]
    pub reader: String,
    pub name: String,
    pub fields: Vec<Field>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    /// The worker's function that says what already uses the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound: Option<String>,
    pub keep: Keep,
    pub keep_options: Vec<Keep>,
    #[serde(default)]
    pub commands: bool,
    /// The connections the worker had when the form was asked: another one
    /// is not what the person saw.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newcomer: Option<Newcomer>,
    /// The values took the place of some given outside this conversation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replaced: bool,
    pub state: FormState,
    /// Whether the worker refused a value typed here.
    #[serde(default)]
    pub tried: bool,
    #[serde(default)]
    pub checked: bool,
    pub asked_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filled_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone_by: Option<GoneBy>,
    /// The values, sealed; absent once they are gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<SealedValues>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SealedValues {
    pub nonce: String,
    pub ciphertext: String,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            version: FORMS_VERSION,
            forms: BTreeMap::new(),
            known: BTreeMap::new(),
        }
    }
}

impl Book {
    /// Empty when the file does not exist. One that exists and cannot be
    /// read is an error: the next write would destroy what it holds.
    pub fn load(path: &Path) -> Result<Self, SecretsError> {
        let raw = match std::fs::read(path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => {
                return Err(SecretsError::vault(format!(
                    "{} could not be read: {}",
                    path.display(),
                    error.kind()
                )));
            }
        };
        let book: Self = serde_json::from_slice(&raw).map_err(|error| {
            SecretsError::vault(format!(
                "{} is not valid ({:?} error at line {}); fix or move it aside",
                path.display(),
                error.classify(),
                error.line()
            ))
        })?;
        if book.version != FORMS_VERSION {
            return Err(SecretsError::vault(format!(
                "{} has unsupported version {} (this worker reads {FORMS_VERSION})",
                path.display(),
                book.version
            )));
        }
        if book
            .forms
            .iter()
            .any(|(id, form)| *id != form.form_id || !is_valid_name(&form.name))
        {
            return Err(SecretsError::vault(format!(
                "{} has a form that does not match its key",
                path.display()
            )));
        }
        if let Err(error) = fsutil::tighten(path, fsutil::FILE_MODE) {
            tracing::warn!(path = %path.display(), error = %error, "could not narrow the forms file's permissions");
        }
        Ok(book)
    }

    pub fn save(&self, path: &Path) -> Result<(), SecretsError> {
        let mut json = serde_json::to_vec_pretty(self)
            .map_err(|_| SecretsError::vault("the forms could not be serialized"))?;
        json.push(b'\n');
        fsutil::write_private_atomic(path, &json).map_err(|error| {
            SecretsError::vault(format!(
                "{} could not be written: {}",
                path.display(),
                error.kind()
            ))
        })
    }

    /// The form whose values are stored under `name`.
    pub fn kept(&self, name: &str) -> Option<&FormRecord> {
        self.forms
            .values()
            .find(|form| form.name == name && form.sealed.is_some())
    }

    /// A form as the person sees it, with what it would replace.
    pub fn view(&self, form: &FormRecord) -> FormView {
        let mut view = form.view();
        if form.state == FormState::Waiting {
            view.replaces = self.kept(&form.name).map(|kept| Replaces {
                filled_at: kept.filled_at.clone().unwrap_or_default(),
                elsewhere: kept.session_id != form.session_id,
            });
        }
        view
    }

    /// Drop the forms that hold nothing and are old, or many, and those the
    /// person opened in Settings and left.
    pub fn prune(&mut self, now: DateTime<Utc>) {
        let oldest = now - Duration::days(REMEMBERED_DAYS);
        let left = now - Duration::days(1);
        self.forms.retain(|_, form| {
            form.state != FormState::Waiting
                || form.session_id.is_some()
                || DateTime::parse_from_rfc3339(&form.asked_at).is_ok_and(|at| at > left)
        });
        let mut idle: Vec<(DateTime<Utc>, String)> = self
            .forms
            .values()
            .filter(|form| form.sealed.is_none() && form.state != FormState::Waiting)
            .map(|form| {
                let at = form.gone_at.as_ref().or(form.settled_at.as_ref());
                let at = at
                    .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                    .map_or(oldest, |at| at.with_timezone(&Utc));
                (at, form.form_id.clone())
            })
            .collect();
        idle.sort_unstable_by(|a, b| b.cmp(a));
        for (index, (at, id)) in idle.into_iter().enumerate() {
            if index >= REMEMBERED || at <= oldest {
                self.forms.remove(&id);
            }
        }
    }
}

impl FormRecord {
    pub fn seal(&mut self, key: &MasterKey, values: &Values) -> Result<(), SecretsError> {
        let plain = zeroize::Zeroizing::new(
            serde_json::to_vec(values)
                .map_err(|_| SecretsError::vault("the values could not be serialized"))?,
        );
        let sealed = key.seal(&self.binding(), &plain)?;
        self.sealed = Some(SealedValues {
            nonce: crypto::encode(&sealed.nonce),
            ciphertext: crypto::encode(&sealed.ciphertext),
        });
        Ok(())
    }

    pub fn open(&self, key: &MasterKey) -> Result<Values, SecretsError> {
        let corrupt = || SecretsError::vault(format!("the form of `{}` is corrupt", self.name));
        let sealed = self.sealed.as_ref().ok_or_else(corrupt)?;
        let nonce: [u8; NONCE_LEN] = crypto::decode(&sealed.nonce)
            .and_then(|nonce| nonce.try_into().ok())
            .ok_or_else(corrupt)?;
        let ciphertext = crypto::decode(&sealed.ciphertext).ok_or_else(corrupt)?;
        let plain = key.open(&self.binding(), &Sealed { nonce, ciphertext })?;
        serde_json::from_slice(&plain).map_err(|_| corrupt())
    }

    /// What the ciphertext is bound to: copied onto another form, given
    /// another reader or another name, it does not open.
    fn binding(&self) -> String {
        format!("form/{}/{}/{}", self.form_id, self.reader, self.name)
    }

    /// Erase the values.
    pub fn erase(&mut self, by: GoneBy, at: &str) {
        self.sealed = None;
        self.gone_at = Some(at.to_owned());
        self.gone_by = Some(by);
    }

    /// What the agent reads: what is there and whether its worker accepts
    /// it, never a length, a hint or a part of it.
    fn told(&self) -> Option<String> {
        let reader = &self.reader;
        Some(match self.state {
            FormState::Waiting | FormState::Withdrawn => return None,
            FormState::NotNow => "The person put it off, so there is nothing to use yet.".into(),
            FormState::Lapsed => format!(
                "{reader} connected again while the form waited, so the form closed and {reader} got nothing. Ask again if you still need it."
            ),
            FormState::Refused => format!(
                "{reader} refused what was typed, so nothing was saved, and the person left it there."
            ),
            FormState::Filled => {
                let (there, it) = match self.fields.as_slice() {
                    [only] => (format!("{} is there", only.label), "it"),
                    [_, _] => ("Both are there".to_owned(), "them"),
                    all => (format!("All {} are there", all.len()), "them"),
                };
                let tried = if self.checked {
                    format!("and {reader} accepts {it}")
                } else {
                    format!("and {reader} has not tried {it} yet")
                };
                let once = match (self.keep, self.checked) {
                    (Keep::Once, true) => format!(" It can read {it} one more time."),
                    (Keep::Once, false) => format!(" It can read {it} one time."),
                    _ => String::new(),
                };
                let replaced = match self.replaced {
                    true => {
                        " What was stored under this name before was given outside this conversation, and is gone."
                    }
                    false => "",
                };
                format!("{there}, {tried}.{once}{replaced}")
            }
        })
    }

    fn view(&self) -> FormView {
        FormView {
            form_id: self.form_id.clone(),
            session_id: self.session_id.clone(),
            title: self.title.clone(),
            why: self.why.clone(),
            reader: self.reader.clone(),
            name: self.name.clone(),
            reference: reference_for(StoreKind::Vault, &self.name),
            fields: self.fields.clone(),
            keep: self.keep,
            keep_options: self.keep_options.clone(),
            checks: self.check.is_some(),
            commands: self.commands,
            newcomer: self.newcomer.clone(),
            replaces: None,
            state: self.state,
            kept: self.sealed.is_some(),
            checked: self.checked,
            asked_at: self.asked_at.clone(),
            settled_at: self.settled_at.clone(),
            filled_at: self.filled_at.clone(),
            last_used_at: self.last_used_at.clone(),
            gone_at: self.gone_at.clone(),
            gone_by: self.gone_by,
            told: self.told(),
        }
    }
}

/// What the person may choose: what the worker can live with, and only
/// once when that is all the agent asked for. `Err` when nothing is left.
pub fn keep_options(asked: Keep, allowed: &[Keep], in_session: bool) -> Result<Vec<Keep>, String> {
    let options: Vec<Keep> = ALL_KEEPS
        .into_iter()
        .filter(|keep| allowed.contains(keep))
        .filter(|keep| in_session || *keep != Keep::Conversation)
        .filter(|keep| asked != Keep::Once || *keep == Keep::Once)
        .collect();
    if options.contains(&asked) {
        Ok(options)
    } else {
        let allowed: Vec<&str> = allowed
            .iter()
            .map(|keep| match keep {
                Keep::UntilRemoved => "until-removed",
                Keep::Conversation => "conversation",
                Keep::Once => "once",
            })
            .collect();
        Err(format!("takes `keep` {}", allowed.join(" or ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form::FieldKind;

    pub fn record(id: &str) -> FormRecord {
        FormRecord {
            form_id: id.into(),
            session_id: Some("s1".into()),
            title: "Connect Quay".into(),
            why: "to take payments".into(),
            reader: "payments".into(),
            name: "quay".into(),
            fields: vec![Field {
                id: "key".into(),
                label: "Secret key".into(),
                kind: FieldKind::Secret,
                hint: None,
                find_at: None,
                suggested: None,
                destination: false,
                fixed_by: None,
            }],
            check: None,
            bound: None,
            keep: Keep::UntilRemoved,
            keep_options: ALL_KEEPS.to_vec(),
            commands: false,
            connections: Vec::new(),
            newcomer: None,
            replaced: false,
            state: FormState::Waiting,
            tried: false,
            checked: false,
            asked_at: "2026-12-30T10:00:00.000Z".into(),
            settled_at: None,
            filled_at: None,
            last_used_at: None,
            gone_at: None,
            gone_by: None,
            sealed: None,
        }
    }

    fn values(value: &str) -> Values {
        [("key".to_owned(), SecretString::from(value))].into()
    }

    #[test]
    fn sealed_values_open_only_for_the_form_they_were_typed_in() {
        let key = MasterKey::generate().unwrap();
        let mut form = record("f1");
        form.seal(&key, &values("qy_live_canary_1")).unwrap();
        let written = serde_json::to_string(&form).unwrap();
        assert!(!written.contains("canary"));
        assert_eq!(form.open(&key).unwrap()["key"].expose(), "qy_live_canary_1");
        for changed in [
            FormRecord {
                reader: "evil".into(),
                ..form.clone()
            },
            FormRecord {
                name: "other".into(),
                ..form.clone()
            },
            FormRecord {
                form_id: "f2".into(),
                ..form.clone()
            },
        ] {
            assert!(changed.open(&key).is_err());
        }
        form.erase(GoneBy::Used, "t");
        assert!(form.open(&key).is_err());
        assert!(!form.view().kept);
    }

    #[test]
    fn the_file_comes_back_as_written_and_a_broken_one_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FORMS_FILE);
        assert!(Book::load(&path).unwrap().forms.is_empty());
        let mut book = Book::default();
        book.forms.insert("f1".into(), record("f1"));
        book.save(&path).unwrap();
        assert_eq!(fsutil::mode_of(&path).unwrap() & 0o777, 0o600);
        assert_eq!(
            Book::load(&path).unwrap().forms["f1"].view(),
            record("f1").view()
        );
        for broken in [
            "{",
            "{\"version\":9,\"forms\":{}}",
            "{\"version\":1,\"forms\":{\"x\":3}}",
        ] {
            std::fs::write(&path, broken).unwrap();
            assert!(Book::load(&path).is_err(), "{broken}");
        }
    }

    #[test]
    fn only_forms_that_hold_nothing_are_forgotten() {
        let now: DateTime<Utc> = "2026-12-30T10:00:00Z".parse().unwrap();
        let mut book = Book::default();
        let settled = |id: &str, at: &str| FormRecord {
            state: FormState::NotNow,
            settled_at: Some(at.into()),
            ..record(id)
        };
        for form in [
            record("waiting"),
            settled("old", "2026-01-01T10:00:00Z"),
            settled("new", "2026-12-29T10:00:00Z"),
            FormRecord {
                sealed: Some(SealedValues {
                    nonce: String::new(),
                    ciphertext: String::new(),
                }),
                ..settled("kept", "2026-01-01T10:00:00Z")
            },
        ] {
            book.forms.insert(form.form_id.clone(), form);
        }
        book.prune(now);
        let left: Vec<&str> = book.forms.keys().map(String::as_str).collect();
        assert_eq!(left, ["kept", "new", "waiting"]);
    }

    #[test]
    fn the_person_chooses_among_what_the_worker_can_live_with() {
        use Keep::*;
        assert_eq!(
            keep_options(UntilRemoved, &ALL_KEEPS, true).unwrap(),
            ALL_KEEPS
        );
        assert_eq!(keep_options(Once, &ALL_KEEPS, true).unwrap(), [Once]);
        assert_eq!(
            keep_options(Conversation, &[UntilRemoved, Conversation], true).unwrap(),
            [UntilRemoved, Conversation]
        );
        assert_eq!(
            keep_options(UntilRemoved, &ALL_KEEPS, false).unwrap(),
            [UntilRemoved, Once]
        );
        assert!(keep_options(Once, &[UntilRemoved], true).is_err());
    }
}
