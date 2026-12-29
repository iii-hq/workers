//! A saved secret behind a one-use value: the person lets one worker have it
//! once, without making that worker a consumer. Only its name is kept until
//! the reader comes; the value is read then, so a rotated secret gives its
//! new value and one that is gone gives none.
use super::values::Values;
use super::{State, Store, now};
use crate::api::{SavedSecret, StoreKind};
use crate::error::{SecretsError, codes};
use crate::events::HandedOutEvent;
use crate::names::validate_name;
use crate::once::Chosen;
use crate::secret::SecretString;
use crate::vault::{HANDED_OUT_KEPT, HandedOut, RemoteValue, SecretRecord};

/// What another worker answered when it was asked for the item it keeps.
pub(super) struct Asked {
    pub item: Option<RemoteValue>,
    pub answer: Result<SecretString, SecretsError>,
}

pub(super) enum Read {
    Value(SecretString),
    /// Another worker keeps it: ask that one without the vault lock.
    Ask(Box<SecretRecord>),
}

/// What the reader hears about a secret that is gone. The same as for a value
/// that was forgotten: whether the person typed it or chose a saved one is
/// not the reader's to know.
fn gone() -> SecretsError {
    SecretsError::new(
        codes::SECRET_NOT_FOUND,
        "this one-use value was removed before anything read it",
    )
}

/// Any other reason, for the reader: no word of which secret it is, and a code
/// that a typed value can have too. Those of a worker that keeps secrets would
/// say that it was a saved one. The log has the real one.
pub(super) fn unreadable() -> SecretsError {
    SecretsError::vault("this one-use value could not be read now; it is not used up")
}

impl Store {
    /// `secret` as the person chooses it now: it is there, and no worker made
    /// it for itself.
    pub(super) fn choose(
        &self,
        state: &mut State,
        secret: &SavedSecret,
    ) -> Result<Chosen, SecretsError> {
        let name = &secret.name;
        validate_name(name)?;
        let created_at = match secret.store {
            StoreKind::Vault => {
                let record = state.vault()?.secrets.get(name);
                let record = record.ok_or_else(|| SecretsError::not_found(name))?;
                if record.created_by.is_some() {
                    return Err(SecretsError::new(
                        codes::SECRET_FORBIDDEN,
                        "a worker made this secret for itself; nobody else gets it",
                    ));
                }
                record.created_at.clone()
            }
            StoreKind::Env => {
                let grant = state.vault()?.env.get(name);
                // Nobody shares it any more: for the person it is gone.
                let grant = grant.ok_or_else(|| SecretsError::not_found(name))?;
                let created_at = grant.created_at.clone();
                if self.env_source(state).read_one(name).is_none() {
                    return Err(SecretsError::new(
                        codes::SECRET_NOT_FOUND,
                        format!("environment variable `{name}` is not set"),
                    ));
                }
                created_at
            }
        };
        Ok(Chosen {
            secret: secret.clone(),
            created_at,
        })
    }

    /// The value of `chosen` as it is now. `asked` is what the worker that
    /// keeps it said, if it was asked before; that counts only while the
    /// record still points at the item it was asked for.
    pub(super) async fn read_saved(
        &self,
        state: &mut State,
        chosen: &Chosen,
        asked: Option<Asked>,
    ) -> Result<Read, SecretsError> {
        // An unreadable vault is not a secret that is gone.
        state.vault()?;
        let SavedSecret { name, store } = &chosen.secret;
        if self.choose(state, &chosen.secret).as_ref() != Ok(chosen) {
            tracing::warn!(name, store = ?store, "the saved secret behind a one-use value is gone");
            return Err(gone());
        }
        let value = match store {
            StoreKind::Env => {
                let found = self.env_source(state).read_one(name);
                return found.map(|found| Read::Value(found.value)).ok_or_else(gone);
            }
            StoreKind::Vault => {
                let record = state.vault()?.secrets.get(name).cloned();
                let record = record.ok_or_else(gone)?;
                match asked {
                    Some(asked) if asked.item == record.backend => asked.answer,
                    _ if record.backend.is_some() => return Ok(Read::Ask(Box::new(record))),
                    _ => {
                        let configured = state.backend.clone();
                        Values::of(&record, self.remotes(&configured))
                            .get(state, &self.env_key, &record)
                            .await
                    }
                }
            }
        };
        value.map(Read::Value).map_err(|error| {
            tracing::warn!(name, error = %error, "the saved secret behind a one-use value could not be read");
            unreadable()
        })
    }

    /// The last hand-outs of every saved secret, the newest first.
    pub async fn handed_out(&self) -> Result<Vec<HandedOutEvent>, SecretsError> {
        let mut state = self.state.lock().await;
        let vault = state.vault()?;
        let secrets = vault
            .secrets
            .values()
            .map(|record| (StoreKind::Vault, &record.name, &record.handed_out));
        let variables = vault
            .env
            .values()
            .map(|grant| (StoreKind::Env, &grant.name, &grant.handed_out));
        let mut all: Vec<_> = secrets
            .chain(variables)
            .flat_map(|(store, name, went)| {
                went.iter()
                    .map(move |went| HandedOutEvent::new(store, name, &went.to, &went.at))
            })
            .collect();
        all.sort_by(|a, b| b.at.cmp(&a.at));
        Ok(all)
    }
}

impl State {
    /// Write into the record of `secret` that `worker` gets it now. An error
    /// if that can't be written: then the value must not be handed out.
    ///
    /// Not as `last_resolved_*`: agents may read those, and would know by them
    /// that the value was a saved one.
    pub(super) fn note_handed_out(
        &mut self,
        secret: &SavedSecret,
        worker: Option<&str>,
    ) -> Result<HandedOutEvent, SecretsError> {
        let at = now();
        let worker = worker.unwrap_or_default();
        let mut next = self.vault()?.clone();
        let went = match secret.store {
            StoreKind::Vault => next
                .secrets
                .get_mut(&secret.name)
                .map(|record| &mut record.handed_out),
            StoreKind::Env => next
                .env
                .get_mut(&secret.name)
                .map(|grant| &mut grant.handed_out),
        }
        .ok_or_else(gone)?;
        let now = HandedOut {
            at: at.clone(),
            to: worker.to_owned(),
        };
        went.insert(0, now);
        went.truncate(HANDED_OUT_KEPT);
        self.commit(next)?;
        Ok(HandedOutEvent::new(secret.store, &secret.name, worker, &at))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use serde_json::{Value, json};

    use super::*;
    use crate::api::{OnceSetRequest, OnceState};
    use crate::backend::Target;
    use crate::backend::testing::StandIn;
    use crate::keys::EnvKey;
    use crate::once::BoundTo;
    use crate::store::StorePaths;

    const ID: &str = "request-0000000001";
    const MARKER: &str = "made-up-marker-7730";

    fn fixture() -> (tempfile::TempDir, StorePaths) {
        let root = tempfile::tempdir().unwrap();
        let paths = StorePaths {
            data_dir: root.path().join("project/data/secrets"),
            key_file: None,
            key_dir: Some(root.path().join("home/.config/iii/secrets")),
            project_dir: Some(root.path().join("project")),
            dotenv: Some(root.path().join("project/.env")),
        };
        (root, paths)
    }

    /// A store with the person's ACME_TOKEN in it, shared with `github`.
    async fn with_a_saved_one(paths: &StorePaths) -> Store {
        let store = Store::new(paths.clone(), EnvKey::default()).without_process_env();
        save(&store, MARKER).await;
        store
    }

    async fn save(store: &Store, value: &str) {
        store
            .set(
                "ACME_TOKEN",
                &value.into(),
                Some(vec!["github".into()]),
                None,
            )
            .await
            .unwrap();
    }

    /// The same, with its value kept by another worker.
    async fn kept_by_a_worker(paths: StorePaths) -> (Store, Arc<StandIn>) {
        let stand_in = Arc::new(StandIn::default());
        let store = Store::new(paths, EnvKey::default()).with_caller(stand_in.clone());
        store
            .set_backend(Some(Target {
                worker: "vault-keeper".into(),
                timeout_ms: 5_000,
            }))
            .await;
        save(&store, MARKER).await;
        (store, stand_in)
    }

    fn command() -> Value {
        json!({"command": "npm", "args": ["publish"], "cwd": "/w"})
    }

    fn purpose() -> BoundTo {
        serde_json::from_value(command()).unwrap()
    }

    fn request(from: Value) -> OnceSetRequest {
        serde_json::from_value(json!({"request_id": ID, "reader": "ide",
            "fields": [{"name": "token", "from": from, "for": command()}]}))
        .unwrap()
    }

    async fn let_ide_have(store: &Store, from: Value) -> String {
        let saved = store.once_set(request(from)).await.unwrap();
        saved.refs["token"]
            .strip_prefix("secret://")
            .unwrap()
            .to_owned()
    }

    async fn take(store: &Store, id: &str) -> Result<crate::once::Taken, SecretsError> {
        store.once_take(id, Some("ide"), Some(&purpose())).await
    }

    #[tokio::test]
    async fn a_saved_secret_goes_to_the_reader_once_and_it_is_no_consumer() {
        let (_root, paths) = fixture();
        let store = with_a_saved_one(&paths).await;
        let id = let_ide_have(&store, json!({"name": "ACME_TOKEN"})).await;
        let file = std::fs::read_to_string(paths.once_path()).unwrap();
        assert!(!file.contains(MARKER) && !file.contains("ACME_TOKEN"));
        assert!(store.handed_out().await.unwrap().is_empty());
        let before = store.get("ACME_TOKEN").await.unwrap().unwrap();

        // Rotated before it is read: the new value.
        save(&store, "made-up-newer-value").await;
        let taken = take(&store, &id).await.unwrap();
        assert_eq!(taken.value.expose(), "made-up-newer-value");
        assert!(!taken.open);
        let event = taken.handed_out.unwrap();
        assert_eq!(
            (&*event.name, &*event.reference, &*event.worker),
            ("ACME_TOKEN", "secret://ACME_TOKEN", "ide")
        );
        assert_eq!(
            take(&store, &id).await.unwrap_err().code,
            codes::SECRET_USED
        );

        // What an agent may read says nothing of it.
        let mut after = store.get("ACME_TOKEN").await.unwrap().unwrap();
        after.hint.clone_from(&before.hint);
        after.fingerprint.clone_from(&before.fingerprint);
        after.updated_at.clone_from(&before.updated_at);
        assert_eq!(after, before);
        assert_eq!(
            store.handed_out().await.unwrap(),
            std::slice::from_ref(&event)
        );
        let refused = store.resolve("ACME_TOKEN", Some("ide")).await.unwrap_err();
        assert_eq!(refused.code, codes::SECRET_FORBIDDEN);
        // And after a restart the record still says it.
        let again = Store::new(paths, EnvKey::default());
        assert_eq!(again.handed_out().await.unwrap(), [event]);
    }

    // Prevents: a second hand-out that hides one nobody has seen.
    #[tokio::test]
    async fn each_secret_remembers_its_last_ten() {
        let (_root, paths) = fixture();
        let store = with_a_saved_one(&paths).await;
        store
            .set("SHOP_TOKEN", &MARKER.into(), None, None)
            .await
            .unwrap();
        let mut events = Vec::new();
        for (n, name) in ["SHOP_TOKEN"]
            .into_iter()
            .chain(std::iter::repeat_n("ACME_TOKEN", HANDED_OUT_KEPT + 2))
            .enumerate()
        {
            let mut request = request(json!({"name": name}));
            request.request_id = format!("request-{n:010}");
            let saved = store.once_set(request).await.unwrap();
            let id = saved.refs["token"].strip_prefix("secret://").unwrap();
            events.push(take(&store, id).await.unwrap().handed_out.unwrap());
        }
        let shown = store.handed_out().await.unwrap();
        // The newest first; the oldest two of one are gone, the other stays.
        let mut expected: Vec<_> = events[3..].iter().rev().cloned().collect();
        expected.push(events[0].clone());
        assert_eq!(shown.len(), HANDED_OUT_KEPT + 1);
        assert_eq!(shown, expected);
    }

    // Prevents: a wrong caller or command that leaves a mark, or gets it.
    #[tokio::test]
    async fn another_worker_or_command_gets_nothing_and_leaves_no_mark() {
        let (_root, paths) = fixture();
        let store = with_a_saved_one(&paths).await;
        let id = let_ide_have(&store, json!({"name": "ACME_TOKEN"})).await;
        let other: BoundTo = serde_json::from_value(json!({"command": "sh"})).unwrap();
        for (caller, asked_for) in [
            (Some("harness"), Some(&purpose())),
            (Some("github"), Some(&purpose())),
            (None, Some(&purpose())),
            (Some("ide"), Some(&other)),
            (Some("ide"), None),
        ] {
            let error = store.once_take(&id, caller, asked_for).await.unwrap_err();
            assert_eq!(error.code, codes::SECRET_FORBIDDEN);
            assert!(!error.message.contains("ACME"), "{error}");
        }
        assert!(store.handed_out().await.unwrap().is_empty());
        take(&store, &id).await.unwrap();
    }

    #[tokio::test]
    async fn only_what_the_person_saved_or_shared_can_be_chosen() {
        let (_root, paths) = fixture();
        let store = with_a_saved_one(&paths).await;
        store
            .compare_and_set_checked(
                "OWN_TOKEN",
                None,
                &MARKER.into(),
                Some(vec!["github".into()]),
                Some("github"),
                true,
                Instant::now(),
            )
            .await
            .unwrap();
        std::fs::write(paths.dotenv.as_ref().unwrap(), "NOT_SHARED=made-up\n").unwrap();
        for (from, code) in [
            (json!({"name": "MISSING"}), codes::SECRET_NOT_FOUND),
            (json!({"name": "OWN_TOKEN"}), codes::SECRET_FORBIDDEN),
            (
                json!({"name": "NOT_SHARED", "store": "env"}),
                codes::SECRET_NOT_FOUND,
            ),
        ] {
            let error = store.once_set(request(from)).await.unwrap_err();
            assert_eq!(error.code, code);
            // Nothing was saved, so the same request can be tried again.
            let status = store.once_status(ID).await.unwrap();
            assert_eq!(status.state, OnceState::Unknown);
        }
        let_ide_have(&store, json!({"name": "ACME_TOKEN"})).await;
    }

    // Prevents: an old value of a secret the person has deleted, and one that a
    // worker has put under the name since.
    #[tokio::test]
    async fn a_secret_that_is_gone_meanwhile_is_not_handed_out() {
        let (_root, paths) = fixture();
        let store = with_a_saved_one(&paths).await;
        let id = let_ide_have(&store, json!({"name": "ACME_TOKEN"})).await;
        store.delete("ACME_TOKEN").await.unwrap();
        let error = take(&store, &id).await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_NOT_FOUND);
        store
            .compare_and_set_checked(
                "ACME_TOKEN",
                None,
                &MARKER.into(),
                Some(vec!["github".into()]),
                Some("github"),
                true,
                Instant::now(),
            )
            .await
            .unwrap();
        assert_eq!(
            take(&store, &id).await.unwrap_err().code,
            codes::SECRET_NOT_FOUND
        );
        // Nor another one of the person's own, which they didn't choose here.
        store.delete("ACME_TOKEN").await.unwrap();
        save(&store, "made-up-other-key").await;
        assert_eq!(take(&store, &id).await.unwrap_err(), error);
        assert!(store.handed_out().await.unwrap().is_empty());
        // Told apart from a typed value that was forgotten by nothing.
        store.once_forget(ID).await.unwrap();
        assert_eq!(take(&store, &id).await.unwrap_err(), error);
    }

    #[tokio::test]
    async fn a_shared_variable_goes_out_once_too() {
        let (_root, paths) = fixture();
        let store = with_a_saved_one(&paths).await;
        let dotenv = paths.dotenv.as_ref().unwrap();
        std::fs::write(dotenv, format!("SHOP_TOKEN={MARKER}\n")).unwrap();
        store
            .set_env("SHOP_TOKEN", None, Some(vec![]), None)
            .await
            .unwrap();
        let id = let_ide_have(&store, json!({"name": "SHOP_TOKEN", "store": "env"})).await;
        let taken = take(&store, &id).await.unwrap();
        assert_eq!(taken.value.expose(), MARKER);
        assert_eq!(taken.handed_out.unwrap().reference, "env://SHOP_TOKEN");
        let went = store.handed_out().await.unwrap();
        assert_eq!((&*went[0].name, &*went[0].worker), ("SHOP_TOKEN", "ide"));
        let meta = store.get_env("SHOP_TOKEN").await.unwrap().unwrap();
        assert!(meta.consumers.is_empty() && meta.last_resolved_at.is_none());
    }

    #[tokio::test]
    async fn a_worker_that_keeps_it_is_asked_and_a_failure_uses_nothing_up() {
        let (_root, paths) = fixture();
        let (store, stand_in) = kept_by_a_worker(paths).await;
        let id = let_ide_have(&store, json!({"name": "ACME_TOKEN"})).await;

        *stand_in.missing.lock().unwrap() = true;
        let error = take(&store, &id).await.unwrap_err();
        assert_eq!(error, unreadable());
        *stand_in.missing.lock().unwrap() = false;
        assert!(store.handed_out().await.unwrap().is_empty());

        // Both ask the worker at once; one gets the value.
        *stand_in.delay.lock().unwrap() = Some(std::time::Duration::from_millis(100));
        let (first, second) = tokio::join!(take(&store, &id), take(&store, &id));
        let results = [first, second];
        let values: Vec<_> = results.iter().flatten().collect();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].value.expose(), MARKER);
        let refused = results.iter().find_map(|r| r.as_ref().err()).unwrap();
        assert_eq!(refused.code, codes::SECRET_USED);
    }

    // Prevents: an answer for the item as it was before the worker was asked.
    #[tokio::test]
    async fn what_changes_while_the_worker_is_asked_counts() {
        for deleted in [false, true] {
            let (_root, paths) = fixture();
            let (store, stand_in) = kept_by_a_worker(paths).await;
            let id = let_ide_have(&store, json!({"name": "ACME_TOKEN"})).await;
            let gate = Arc::new(tokio::sync::Notify::new());
            *stand_in.hold.lock().unwrap() = Some(("get", gate.clone()));
            let change = async {
                while stand_in.hold.lock().unwrap().is_some() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
                if deleted {
                    store.delete("ACME_TOKEN").await.unwrap();
                } else {
                    save(&store, "made-up-newer-value").await;
                }
                gate.notify_one();
            };
            let (taken, ()) = tokio::join!(take(&store, &id), change);
            if deleted {
                assert_eq!(taken.unwrap_err(), gone());
            } else {
                assert_eq!(taken.unwrap().value.expose(), "made-up-newer-value");
            }
        }
    }

    // Prevents: a value that left without a trace.
    #[tokio::test]
    async fn nothing_goes_out_that_the_record_cannot_say() {
        let (_root, paths) = fixture();
        let store = with_a_saved_one(&paths).await;
        let id = let_ide_have(&store, json!({"name": "ACME_TOKEN"})).await;
        let before = std::fs::read(paths.once_path()).unwrap();
        // Only the vault can't be saved: a folder stands in its place.
        let vault = std::fs::read(paths.vault_path()).unwrap();
        std::fs::remove_file(paths.vault_path()).unwrap();
        std::fs::create_dir(paths.vault_path()).unwrap();
        let error = take(&store, &id).await.unwrap_err();
        assert_eq!(error.code, codes::VAULT_ERROR);
        assert_eq!(std::fs::read(paths.once_path()).unwrap(), before);
        std::fs::remove_dir(paths.vault_path()).unwrap();
        std::fs::write(paths.vault_path(), vault).unwrap();
        assert_eq!(take(&store, &id).await.unwrap().value.expose(), MARKER);
    }
}
