//! The one-use values ([`crate::once`]) under the vault lock, which gives
//! them the master key and the folder of the vault in use. Every call reads
//! the file and, if it changed anything, saves it before it answers.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;

use super::saved::{Asked, Read, unreadable};
use super::values::Values;
use super::{ATTEMPTS, State, Store};
use crate::api::{OnceSetRequest, OnceSetResponse, OnceStatusResponse};
use crate::error::SecretsError;
use crate::fsutil;
use crate::once::file::OnceFile;
use crate::once::{BoundTo, Held, Taken, validate_request_id};

/// The longest the store sleeps while a value waits: the wall clock can jump
/// or go on while the computer sleeps, which a timer does not notice.
const LONGEST_SLEEP: Duration = Duration::from_secs(60);
/// How long until an erasure that failed is tried again.
const RETRY: Duration = Duration::from_secs(600);

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// Take over the one-use values at `path`: whatever ran out meanwhile, or was
/// left by a write a crash cut short, is erased first. Returns when to look
/// at them again.
pub(super) fn open(path: &Path) -> Option<Duration> {
    fsutil::remove_leftovers(path);
    erase_over(path)
}

/// Erase the values whose time is up; returns when to look again, `None`
/// while no value waits. A failure is logged and never stops the worker:
/// a value out of time is refused whether or not it is erased yet.
fn erase_over(path: &Path) -> Option<Duration> {
    let now = now_ms();
    let next = OnceFile::load(path).and_then(|mut file| {
        if file.sweep(now) {
            file.save(path)?;
        }
        Ok(file.next_end())
    });
    match next {
        Ok(end) => end.map(|end| {
            let left = u64::try_from(end.saturating_sub(now)).unwrap_or_default();
            Duration::from_millis(left).min(LONGEST_SLEEP)
        }),
        Err(error) => {
            tracing::error!(error = %error, "one-use values could not be checked for ones out of time");
            Some(RETRY)
        }
    }
}

/// Erase each value when its time is up. Sleeps until then, or, while none
/// waits, until one is saved.
async fn keep_erasing(store: Arc<Store>, mut next: Option<Duration>) {
    loop {
        match next {
            Some(wait) => {
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = store.once_changed.notified() => {}
                }
            }
            None => store.once_changed.notified().await,
        }
        let state = store.state.lock().await;
        next = erase_over(&state.paths.once_path());
    }
}

impl State {
    /// Whether a one-use value still waits, so that its key must not be
    /// replaced. In a file that can't be read they are lost either way.
    pub(super) fn once_waits(&self) -> bool {
        OnceFile::read(&self.paths.once_path()).is_ok_and(|file| file.waits(now_ms()))
    }
}

impl Store {
    /// Erase the one-use values whose time ran out while the worker was off,
    /// before this returns, and every other one when its time is up.
    pub async fn erase_on_time(self: &Arc<Self>) {
        let next = open(&self.state.lock().await.paths.once_path());
        tokio::spawn(keep_erasing(self.clone(), next));
    }

    /// Save a request's values, all or none.
    pub async fn once_set(&self, request: OnceSetRequest) -> Result<OnceSetResponse, SecretsError> {
        request.validate()?;
        let mut guard = self.state.lock().await;
        let state = &mut *guard;
        let path = state.paths.once_path();
        let mut file = OnceFile::load(&path)?;
        let now = now_ms();
        file.admit(&request.request_id, now)?;
        let mut chosen = BTreeMap::new();
        for field in &request.fields {
            if let Some(secret) = &field.from {
                chosen.insert(field.name.clone(), self.choose(state, secret)?);
            }
        }
        let saved = file.add(state.key(&self.env_key, true)?, request, chosen, now)?;
        let written = file.save(&path);
        // Also after an error: the file can be replaced and only the sync of its
        // folder have failed, and then the value has to be erased in time too.
        self.once_changed.notify_one();
        written?;
        Ok(saved)
    }

    /// Hand out the value behind `id` to `caller`, its reader, for the
    /// purpose it was saved for. The file is saved without the value first;
    /// if that fails the value stays there and nothing is returned.
    ///
    /// A saved secret's value is read here. A worker that keeps it is asked
    /// without the vault lock, so everything is checked again afterwards: a
    /// second call may have used the reference up, or the secret be gone.
    pub async fn once_take(
        &self,
        id: &str,
        caller: Option<&str>,
        asked_for: Option<&BoundTo>,
    ) -> Result<Taken, SecretsError> {
        let mut asked = None;
        for asks_left in (0..ATTEMPTS).rev() {
            let mut guard = self.state.lock().await;
            let state = &mut *guard;
            let path = state.paths.once_path();
            let mut file = OnceFile::load(&path)?;
            let field = file.held(id, caller, now_ms())?;
            let (held, open) = field.take(state.key(&self.env_key, false)?, asked_for)?;
            let saved = match held {
                Held::Value(value) => {
                    file.save(&path)?;
                    return Ok(Taken {
                        value,
                        open,
                        handed_out: None,
                    });
                }
                Held::Saved(saved) => saved,
            };
            match self.read_saved(state, &saved, asked.take()).await? {
                Read::Value(value) => {
                    // Written down first: a hand-out nobody can see later must
                    // not happen, one that then fails may stand there.
                    let event = state.note_handed_out(&saved.secret, caller)?;
                    file.save(&path)?;
                    return Ok(Taken {
                        value,
                        open: false,
                        handed_out: Some(event),
                    });
                }
                Read::Ask(_) if asks_left == 0 => break,
                Read::Ask(record) => {
                    let configured = state.backend.clone();
                    drop(guard);
                    let answer = Values::of(&record, self.remotes(&configured))
                        .get_from_worker(&record)
                        .await;
                    asked = Some(Asked {
                        item: record.backend,
                        answer,
                    });
                }
            }
        }
        // It went to another item each time while its worker was asked.
        Err(unreadable())
    }

    pub async fn once_status(&self, request_id: &str) -> Result<OnceStatusResponse, SecretsError> {
        validate_request_id(request_id)?;
        let state = self.state.lock().await;
        let file = OnceFile::load(&state.paths.once_path())?;
        Ok(file.status(request_id, now_ms()))
    }

    /// Remove a request's unread values, or refuse them from now on if none
    /// were saved yet; whether that changed anything.
    pub async fn once_forget(&self, request_id: &str) -> Result<bool, SecretsError> {
        validate_request_id(request_id)?;
        let state = self.state.lock().await;
        let path = state.paths.once_path();
        let mut file = OnceFile::load(&path)?;
        let forgotten = file.forget(request_id, now_ms());
        if forgotten {
            file.save(&path)?;
        }
        Ok(forgotten)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::OnceState;
    use crate::backend::Target;
    use crate::backend::testing::StandIn;
    use crate::error::codes;
    use crate::keys::EnvKey;
    use crate::store::StorePaths;
    use serde_json::{Value, json};

    const ID: &str = "request-0000000001";
    const MARKER: &str = "made-up-marker-5521";

    struct Fixture {
        root: tempfile::TempDir,
        paths: StorePaths,
    }

    fn fixture() -> Fixture {
        let root = tempfile::tempdir().unwrap();
        let paths = StorePaths {
            data_dir: root.path().join("project/data/secrets"),
            key_file: None,
            key_dir: Some(root.path().join("home/.config/iii/secrets")),
            project_dir: Some(root.path().join("project")),
            dotenv: Some(root.path().join("project/.env")),
        };
        Fixture { root, paths }
    }

    fn open_store(fx: &Fixture) -> Store {
        Store::new(fx.paths.clone(), EnvKey::default())
    }

    fn request(request_id: &str, bound_to: Value) -> OnceSetRequest {
        serde_json::from_value(json!({
            "request_id": request_id, "reader": "ide",
            "fields": [{"name": "token", "value": MARKER, "for": bound_to}],
        }))
        .unwrap()
    }

    async fn save(store: &Store, request_id: &str) -> String {
        let saved = store
            .once_set(request(request_id, Value::Null))
            .await
            .unwrap();
        id_of(&saved)
    }

    fn id_of(saved: &OnceSetResponse) -> String {
        saved.refs["token"]
            .strip_prefix("secret://")
            .unwrap()
            .to_owned()
    }

    /// Change the file as if `ms` had passed for everything in it.
    fn let_time_pass(fx: &Fixture, ms: i64) {
        let path = fx.paths.once_path();
        let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for request in file["requests"].as_object_mut().unwrap().values_mut() {
            request["expires_at"] = json!(request["expires_at"].as_i64().unwrap() - ms);
        }
        std::fs::write(&path, file.to_string()).unwrap();
    }

    fn on_disk(fx: &Fixture) -> String {
        std::fs::read_to_string(fx.paths.once_path()).unwrap()
    }

    /// Every file under `dir`, with its content.
    fn files_under(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.extend(files_under(&path));
            } else {
                found.push((path.clone(), std::fs::read(&path).unwrap()));
            }
        }
        found
    }

    #[tokio::test]
    async fn of_two_takes_at_once_one_gets_the_value() {
        let fx = fixture();
        let store = Arc::new(open_store(&fx));
        let id = save(&store, ID).await;
        let take = || {
            let (store, id) = (store.clone(), id.clone());
            tokio::spawn(async move { store.once_take(&id, Some("ide"), None).await })
        };
        let (first, second) = tokio::join!(take(), take());
        let results = [first.unwrap(), second.unwrap()];
        let values: Vec<_> = results.iter().flatten().collect();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].value.expose(), MARKER);
        let refused: Vec<_> = results.iter().filter_map(|r| r.as_ref().err()).collect();
        assert_eq!(refused[0].code, codes::SECRET_USED);
    }

    #[tokio::test]
    async fn a_value_no_file_can_be_saved_without_is_not_handed_out() {
        let fx = fixture();
        let store = open_store(&fx);
        let id = save(&store, ID).await;
        let before = on_disk(&fx);

        // In a folder that cannot be written to, the removal cannot be saved.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |mode| {
                std::fs::set_permissions(&fx.paths.data_dir, std::fs::Permissions::from_mode(mode))
                    .unwrap();
            };
            mode(0o500);
            // Permissions do not stop root.
            let probe = fx.paths.data_dir.join("probe");
            if std::fs::write(&probe, b"").is_err() {
                let error = store.once_take(&id, Some("ide"), None).await.unwrap_err();
                assert_eq!(error.code, codes::VAULT_ERROR);
                assert!(!error.to_string().contains(MARKER));
                assert!(store.once_forget(ID).await.is_err());
            }
            let _ = std::fs::remove_file(&probe);
            mode(0o700);
        }

        // It is still there, and still for one use.
        assert_eq!(on_disk(&fx), before);
        let status = store.once_status(ID).await.unwrap();
        assert_eq!(status.state, OnceState::Saved);
        let taken = store.once_take(&id, Some("ide"), None).await.unwrap();
        assert_eq!(taken.value.expose(), MARKER);
        assert!(store.once_take(&id, Some("ide"), None).await.is_err());
    }

    #[tokio::test]
    async fn the_wrong_worker_or_purpose_does_not_use_a_value_up() {
        let fx = fixture();
        let store = open_store(&fx);
        let command = json!({"command": "npm", "args": ["publish"], "cwd": "/w"});
        let id = id_of(&store.once_set(request(ID, command.clone())).await.unwrap());
        let before = on_disk(&fx);
        let bound = |value: Value| serde_json::from_value::<BoundTo>(value).unwrap();
        let right = bound(command);
        let other = bound(json!({"command": "npm", "args": ["publisH"], "cwd": "/w"}));
        for (caller, asked_for) in [
            (Some("harness"), Some(&right)),
            (None, Some(&right)),
            (Some("ide"), Some(&other)),
            (Some("ide"), None),
        ] {
            let error = store.once_take(&id, caller, asked_for).await.unwrap_err();
            assert_eq!(error.code, codes::SECRET_FORBIDDEN);
            assert!(!error.message.contains("npm"), "{error}");
        }
        assert_eq!(on_disk(&fx), before);
        store
            .once_take(&id, Some("ide"), Some(&right))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_restart_keeps_the_value_its_count_and_its_time() {
        let fx = fixture();
        let first = open_store(&fx);
        let id = save(&first, ID).await;
        let before = first.once_status(ID).await.unwrap();
        drop(first);
        let second = Arc::new(open_store(&fx));
        second.erase_on_time().await;
        assert_eq!(second.once_status(ID).await.unwrap(), before);
        second.once_take(&id, Some("ide"), None).await.unwrap();
        let third = open_store(&fx);
        let error = third.once_take(&id, Some("ide"), None).await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_USED);
        assert_eq!(third.once_status(ID).await.unwrap().state, OnceState::Used);
    }

    #[tokio::test]
    async fn an_open_value_comes_back_as_open_after_a_restart_too() {
        let fx = fixture();
        let request = serde_json::from_value(json!({
            "request_id": ID, "reader": "ide",
            "fields": [
                {"name": "user", "value": MARKER, "open": true},
                {"name": "token", "value": MARKER, "open": false},
                {"name": "other", "value": MARKER}
            ],
        }))
        .unwrap();
        let saved = open_store(&fx).once_set(request).await.unwrap();
        // Sealed like the value it belongs to.
        assert!(!on_disk(&fx).contains("\"open\""));
        assert!(!on_disk(&fx).contains(MARKER));

        let store = open_store(&fx);
        for (field, open) in [("user", true), ("token", false), ("other", false)] {
            let id = saved.refs[field].strip_prefix("secret://").unwrap();
            let error = store
                .once_take(id, Some("harness"), None)
                .await
                .unwrap_err();
            assert_eq!(error.code, codes::SECRET_FORBIDDEN);
            let taken = store.once_take(id, Some("ide"), None).await.unwrap();
            assert_eq!(taken.open, open, "{field}");
            assert_eq!(taken.value.expose(), MARKER);
            let error = store.once_take(id, Some("ide"), None).await.unwrap_err();
            assert_eq!(error.code, codes::SECRET_USED);
        }
    }

    #[tokio::test]
    async fn a_value_whose_time_passed_while_off_is_gone_at_the_start() {
        let fx = fixture();
        let id = save(&open_store(&fx), ID).await;
        let_time_pass(&fx, 3_600_001);
        // What a write cut short by a crash left behind goes with it.
        let leftover = fx.paths.data_dir.join(".once.json.0f.tmp");
        std::fs::write(&leftover, on_disk(&fx)).unwrap();
        assert!(on_disk(&fx).contains("ciphertext"));

        let store = Arc::new(open_store(&fx));
        store.erase_on_time().await;
        assert!(!on_disk(&fx).contains("ciphertext"));
        assert!(!leftover.exists());
        let error = store.once_take(&id, Some("ide"), None).await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_EXPIRED);
        let status = store.once_status(ID).await.unwrap();
        assert_eq!(status.state, OnceState::Expired);
    }

    #[tokio::test]
    async fn the_timer_erases_a_value_when_its_time_is_up() {
        let fx = fixture();
        let store = Arc::new(open_store(&fx));
        store.erase_on_time().await;
        // Nothing waited when the timer started: saving wakes it.
        let mut short = request(ID, Value::Null);
        short.expires_in_s = Some(1);
        store.once_set(short).await.unwrap();
        assert!(on_disk(&fx).contains("ciphertext"));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while on_disk(&fx).contains("ciphertext") {
            assert!(tokio::time::Instant::now() < deadline, "never erased");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_value_is_erased_in_time_also_when_its_save_failed_at_the_end() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        // The key and the vault are there, and no value waits.
        let before = open_store(&fx);
        let id = save(&before, ID).await;
        before.once_take(&id, Some("ide"), None).await.unwrap();
        // A store of its own, whose timer has nothing to wait for yet.
        let store = Arc::new(open_store(&fx));
        store.erase_on_time().await;
        let mode = |bits| {
            let bits = std::fs::Permissions::from_mode(bits);
            std::fs::set_permissions(&fx.paths.data_dir, bits).unwrap();
        };
        // Files can be made and replaced in the folder, but it can't be synced.
        mode(0o300);
        if std::fs::read_dir(&fx.paths.data_dir).is_ok() {
            mode(0o700);
            return; // root may do anything
        }
        let mut short = request("request-0000000002", Value::Null);
        short.expires_in_s = Some(1);
        let error = store.once_set(short).await.unwrap_err();
        mode(0o700);
        assert_eq!(error.code, codes::VAULT_ERROR);
        assert!(on_disk(&fx).contains("ciphertext"), "it was replaced");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while on_disk(&fx).contains("ciphertext") {
            assert!(tokio::time::Instant::now() < deadline, "never erased");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn a_lost_key_is_not_replaced_while_a_value_needs_it() {
        let fx = fixture();
        let id = save(&open_store(&fx), ID).await;
        let home = fx.root.path().join("home");
        let [(key_file, key)] = files_under(&home).try_into().unwrap();
        std::fs::remove_file(&key_file).unwrap();

        let store = open_store(&fx);
        let next = "request-0000000002";
        let error = store
            .once_set(request(next, Value::Null))
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::KEY_UNAVAILABLE);
        assert!(error.message.contains("is missing"), "{error}");
        assert!(files_under(&home).is_empty(), "no other key was made");
        assert!(store.state.lock().await.once_waits());

        std::fs::write(&key_file, key).unwrap();
        let store = open_store(&fx);
        let taken = store.once_take(&id, Some("ide"), None).await.unwrap();
        assert_eq!(taken.value.expose(), MARKER);
        // Read, so nothing needs that key any more: losing it locks nobody out.
        std::fs::remove_file(&key_file).unwrap();
        save(&open_store(&fx), next).await;
        assert_eq!(files_under(&home).len(), 1);
    }

    #[test]
    fn the_timer_sleeps_until_something_is_due() {
        let fx = fixture();
        let path = fx.paths.once_path();
        // No file, and none is made.
        assert_eq!(open(&path), None);
        assert!(!path.exists());
        std::fs::create_dir_all(&fx.paths.data_dir).unwrap();
        std::fs::write(&path, "{").unwrap();
        assert_eq!(open(&path), Some(RETRY));
    }

    #[tokio::test]
    async fn a_request_id_is_refused_again_even_after_use_or_forgetting() {
        let fx = fixture();
        let store = open_store(&fx);
        let id = save(&store, ID).await;
        let again = async || store.once_set(request(ID, Value::Null)).await.unwrap_err();
        let unused = on_disk(&fx);
        assert_eq!(again().await.code, codes::ONCE_EXISTS);
        assert_eq!(on_disk(&fx), unused, "nothing changed");
        store.once_take(&id, Some("ide"), None).await.unwrap();
        assert_eq!(again().await.code, codes::ONCE_EXISTS);

        let other = "request-0000000002";
        let id = save(&store, other).await;
        assert!(store.once_forget(other).await.unwrap());
        assert!(!store.once_forget(other).await.unwrap());
        assert!(!on_disk(&fx).contains("ciphertext"));
        let error = store
            .once_set(request(other, Value::Null))
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::ONCE_EXISTS);
        let status = store.once_status(other).await.unwrap();
        assert_eq!(status.state, OnceState::Forgotten);
        let error = store.once_take(&id, Some("ide"), None).await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_NOT_FOUND);
        let unknown = store.once_status("request-0000000003").await.unwrap();
        assert_eq!(unknown.state, OnceState::Unknown);
        assert!(unknown.refs.is_none() && unknown.expires_at.is_none());
    }

    #[tokio::test]
    async fn a_save_that_lands_after_it_was_forgotten_is_refused() {
        let fx = fixture();
        // Neither a vault nor a key is there yet, and forgetting needs none.
        let store = open_store(&fx);
        assert!(store.once_forget(ID).await.unwrap());
        assert!(!store.once_forget(ID).await.unwrap());
        drop(store);
        let store = Arc::new(open_store(&fx));
        store.erase_on_time().await;
        let status = store.once_status(ID).await.unwrap();
        assert_eq!(status.state, OnceState::Forgotten);
        let error = store.once_set(request(ID, Value::Null)).await.unwrap_err();
        assert_eq!(error.code, codes::ONCE_EXISTS);
        assert!(!on_disk(&fx).contains("ciphertext"));
        save(&store, "request-0000000002").await;
    }

    #[tokio::test]
    async fn the_value_is_nowhere_in_plain_text_and_in_no_list() {
        let fx = fixture();
        let store = open_store(&fx);
        let purpose = json!({"command": format!("echo {MARKER}")});
        let saved = store.once_set(request(ID, purpose)).await.unwrap();
        let vault = std::fs::read(fx.paths.vault_path()).unwrap();
        let files = files_under(fx.root.path());
        // The vault, its key and the one-use values.
        assert_eq!(files.len(), 3, "{files:?}");
        for (path, content) in &files {
            let text = String::from_utf8_lossy(content);
            assert!(!text.contains(MARKER), "{}", path.display());
            assert!(!text.contains(&crate::crypto::encode(MARKER.as_bytes())));
        }
        assert!(!String::from_utf8_lossy(&vault).contains("once."));
        assert!(store.list_all().await.unwrap().is_empty());
        assert!(store.get(&id_of(&saved)).await.unwrap().is_none());
        assert!(!format!("{saved:?}").contains(MARKER));
        #[cfg(unix)]
        assert_eq!(fsutil::mode_of(&fx.paths.once_path()).unwrap(), 0o600);
    }

    #[tokio::test]
    async fn a_backend_worker_is_never_asked() {
        let fx = fixture();
        let stand_in = Arc::new(StandIn::default());
        let store = open_store(&fx).with_caller(stand_in.clone());
        store
            .set_backend(Some(Target {
                worker: "vault-keeper".into(),
                timeout_ms: 5_000,
            }))
            .await;
        let id = save(&store, ID).await;
        store.once_status(ID).await.unwrap();
        store.once_take(&id, Some("ide"), None).await.unwrap();
        save(&store, "request-0000000002").await;
        store.once_forget("request-0000000002").await.unwrap();
        assert!(stand_in.calls.lock().unwrap().is_empty());
        assert!(stand_in.items.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_damaged_file_is_reported_and_never_replaced() {
        let fx = fixture();
        let store = Arc::new(open_store(&fx));
        let id = save(&store, ID).await;
        let good: Value = serde_json::from_str(&on_disk(&fx)).unwrap();
        let mut twice = good.clone();
        twice["requests"]["request-0000000002"] = good["requests"][ID].clone();
        let mut newer = good.clone();
        newer["version"] = json!(2);
        for damaged in [
            String::new(),
            format!("{{ \"{MARKER}\""),
            json!({"version": 1}).to_string(),
            twice.to_string(),
            newer.to_string(),
        ] {
            std::fs::write(fx.paths.once_path(), &damaged).unwrap();
            store.erase_on_time().await;
            let refused = [
                store.once_take(&id, Some("ide"), None).await.err(),
                store.once_status(ID).await.err(),
                store.once_forget(ID).await.err(),
                store
                    .once_set(request("request-0000000003", Value::Null))
                    .await
                    .err(),
            ];
            for error in refused {
                let error = error.expect("refused");
                assert_eq!(error.code, codes::VAULT_ERROR);
                assert!(!error.message.contains(MARKER), "{error}");
            }
            assert_eq!(on_disk(&fx), damaged);
        }
        // The vault goes on, and so does the store once the file is gone.
        store
            .set("A", &"made-up-value".into(), None, None)
            .await
            .unwrap();
        std::fs::remove_file(fx.paths.once_path()).unwrap();
        save(&store, "request-0000000003").await;
    }

    #[tokio::test]
    async fn one_damaged_value_fails_alone_and_is_not_used_up() {
        let fx = fixture();
        let store = open_store(&fx);
        let first = save(&store, ID).await;
        let second = save(&store, "request-0000000002").await;
        let mut file: Value = serde_json::from_str(&on_disk(&fx)).unwrap();
        file["requests"][ID]["fields"]["token"]["sealed"]["ciphertext"] = json!("AAAA");
        std::fs::write(fx.paths.once_path(), file.to_string()).unwrap();
        let error = store
            .once_take(&first, Some("ide"), None)
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::DECRYPT_FAILED);
        let status = store.once_status(ID).await.unwrap();
        assert_eq!(status.state, OnceState::Saved);
        store.once_take(&second, Some("ide"), None).await.unwrap();
    }

    #[tokio::test]
    async fn another_folder_has_its_own_values() {
        let first = fixture();
        let second = fixture();
        let left = save(&open_store(&second), ID).await;
        let_time_pass(&second, 3_600_001);

        let store = open_store(&first);
        let id = save(&store, ID).await;
        assert!(store.reconfigure(second.paths.clone()).await);
        // Taken over as at a start.
        assert!(!on_disk(&second).contains("ciphertext"));
        let error = store.once_take(&left, Some("ide"), None).await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_EXPIRED);
        let error = store.once_take(&id, Some("ide"), None).await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_NOT_FOUND);
        // As the vault's, the first folder's are there when it is again.
        assert!(store.reconfigure(first.paths.clone()).await);
        store.once_take(&id, Some("ide"), None).await.unwrap();
    }
}
