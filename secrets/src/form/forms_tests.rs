use super::*;
use crate::backend::BoxFuture;
use crate::crypto::MasterKey;
use crate::keys::EnvKey;
use crate::store::StorePaths;
use std::sync::Mutex as StdMutex;

const KEY: &str = "qy_live_canary_4d1f";

/// The engine and the workers `payments` and `shipping`.
#[derive(Default)]
struct World {
    /// What `payments::check` answers; `None`: an error that quotes what it
    /// was given.
    check: StdMutex<Option<Value>>,
    asked: StdMutex<Vec<Value>>,
    slow: StdMutex<Option<Arc<tokio::sync::Notify>>>,
    /// `payments` stopped declaring.
    undeclared: StdMutex<bool>,
}

impl Caller for World {
    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        _: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::errors::Error>> {
        Box::pin(async move {
            match function_id {
                "engine::functions::list" => {
                    let said = if *self.undeclared.lock().unwrap() {
                        json!({})
                    } else {
                        json!({ "private_values": true })
                    };
                    let function = |id: &str, worker: &str, metadata: Value| {
                        json!({ "function_id": id, "worker_name": worker, "namespace": "default",
                                "observable": false, "metadata": metadata })
                    };
                    let mut functions = vec![
                        function("payments::charge", "payments", said.clone()),
                        function("payments::check", "payments", said),
                        function(
                            "shipping::send",
                            "shipping",
                            json!({ "private_values": true }),
                        ),
                        function("todo::list", "todo", json!({})),
                    ];
                    if let Some(worker) = payload["worker"].as_str() {
                        functions.retain(|f| f["worker_name"] == worker);
                    }
                    Ok(json!({ "functions": functions }))
                }
                "payments::check" => {
                    self.asked.lock().unwrap().push(payload.clone());
                    let slow = self.slow.lock().unwrap().clone();
                    if let Some(slow) = slow {
                        slow.notified().await;
                    }
                    self.check.lock().unwrap().clone().ok_or_else(|| {
                        iii_sdk::errors::Error::Remote {
                            code: "BOOM".into(),
                            message: payload.to_string(),
                            stacktrace: None,
                        }
                    })
                }
                other => panic!("unexpected call to {other}"),
            }
        })
    }

    fn host_of<'a>(
        &'a self,
        function_id: &'a str,
        _: u64,
    ) -> BoxFuture<'a, Result<Option<String>, iii_sdk::errors::Error>> {
        Box::pin(async move { Ok(function_id.split("::").next().map(str::to_owned)) })
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    key: String,
    world: Arc<World>,
    store: Arc<Store>,
    forms: Forms,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let key = MasterKey::generate().unwrap().to_base64().to_string();
        let world = Arc::new(World {
            check: StdMutex::new(Some(json!({ "ok": true }))),
            ..World::default()
        });
        let (store, forms) = Self::open(&dir, &key, &world);
        Self {
            dir,
            key,
            world,
            store,
            forms,
        }
    }

    fn open(dir: &tempfile::TempDir, key: &str, world: &Arc<World>) -> (Arc<Store>, Forms) {
        let store = Arc::new(Store::new(
            StorePaths {
                data_dir: dir.path().join("data"),
                key_file: None,
                key_dir: None,
                project_dir: None,
                dotenv: None,
            },
            EnvKey::from_value(Some(key.to_owned())),
        ));
        (store.clone(), Forms::new(store, world.clone()))
    }

    /// The worker starts again.
    fn restart(&mut self) {
        (self.store, self.forms) = Self::open(&self.dir, &self.key, &self.world);
    }

    async fn ask(&self, change: Value) -> Result<FormView, SecretsError> {
        let mut request = json!({
            "session_id": "s1",
            "title": "Connect Quay",
            "why": "to take payments",
            "for": "payments",
            "name": "quay",
            "fields": [{ "id": "key", "label": "Secret key", "kind": "secret" }],
            "check": "payments::check",
        });
        for (field, value) in change.as_object().unwrap() {
            request[field] = value.clone();
        }
        let asked = self
            .forms
            .ask(serde_json::from_value(request).unwrap())
            .await?;
        Ok(asked.0)
    }

    async fn fill(
        &self,
        form: &FormView,
        values: Value,
        keep: Option<Keep>,
    ) -> Result<(FillResponse, Vec<Notice>), SecretsError> {
        let values = serde_json::from_value(values).unwrap();
        self.forms.fill(&form.form_id, values, keep).await
    }

    async fn filled(&self, change: Value, values: Value) -> FormView {
        let form = self.ask(change).await.unwrap();
        let (answer, _) = self.fill(&form, values, None).await.unwrap();
        assert_eq!(answer.state, FormState::Filled, "{answer:?}");
        self.forms.get(&form.form_id).await.unwrap().unwrap()
    }

    /// Everything under the worker's folder.
    fn on_disk(&self) -> String {
        let mut all = String::new();
        let mut folders = vec![self.dir.path().to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                if entry.path().is_dir() {
                    folders.push(entry.path());
                } else {
                    all += &String::from_utf8_lossy(&std::fs::read(entry.path()).unwrap());
                }
            }
        }
        all
    }
}

fn code<T: std::fmt::Debug>(result: Result<T, SecretsError>) -> &'static str {
    result.unwrap_err().code
}

#[tokio::test]
async fn a_key_goes_from_the_form_to_its_worker_and_nowhere_else() {
    let fx = Fixture::new();
    let form = fx.ask(json!({})).await.unwrap();
    assert_eq!(form.state, FormState::Waiting);
    assert_eq!(form.reference, "secret://quay");
    assert_eq!(form.keep_options, crate::form::ALL_KEEPS);
    assert!(form.checks);

    let (answer, notices) = fx.fill(&form, json!({ "key": KEY }), None).await.unwrap();
    assert_eq!(
        answer,
        FillResponse {
            state: FormState::Filled,
            refused: None
        }
    );
    assert_eq!(
        *fx.world.asked.lock().unwrap(),
        [json!({ "name": "quay", "values": { "key": KEY } })]
    );
    assert_eq!(notices.len(), 1);
    assert_eq!(
        notices[0].secret.as_ref().unwrap().action,
        ChangeAction::Created
    );
    assert!(!format!("{notices:?}").contains(KEY));

    let view = fx.forms.get(&form.form_id).await.unwrap().unwrap();
    assert!(view.kept && view.checked && view.state == FormState::Filled);
    let seen = serde_json::to_string(&view).unwrap() + &fx.on_disk();
    assert!(!seen.contains("canary"), "{seen}");

    for other in [None, Some("harness"), Some("shipping")] {
        let refused = fx.forms.resolve("quay", other).await;
        assert_eq!(refused.err().unwrap().code, codes::SECRET_FORBIDDEN);
    }
    let given = fx.forms.resolve("quay", Some("payments")).await.unwrap();
    assert_eq!(given.value.expose(), KEY);
    assert_eq!(given.fields["key"].expose(), KEY);
    let view = fx.forms.get(&form.form_id).await.unwrap().unwrap();
    assert!(view.last_used_at.is_some() && view.kept);
}

#[tokio::test]
async fn a_refused_key_is_stored_nowhere_and_the_words_do_not_repeat_it() {
    let fx = Fixture::new();
    let form = fx.ask(json!({})).await.unwrap();
    *fx.world.check.lock().unwrap() = Some(json!({
        "ok": false,
        "field": "key",
        "message": format!("Quay refused {KEY}.\nSent: {}", KEY.to_uppercase()),
    }));
    let (answer, notices) = fx.fill(&form, json!({ "key": KEY }), None).await.unwrap();
    assert_eq!(answer.state, FormState::Waiting);
    let refused = answer.refused.unwrap();
    assert_eq!(refused.field.as_deref(), Some("key"));
    assert_eq!(refused.message, "Quay refused [private]. Sent: [private]");
    assert!(refused.by_reader && notices.is_empty());
    assert!(!fx.on_disk().contains("canary"));
    assert_eq!(
        fx.forms
            .resolve("quay", Some("payments"))
            .await
            .err()
            .unwrap()
            .code,
        codes::SECRET_NOT_FOUND
    );
    // A worker that keeps it and repeats it later is still cut.
    let (text, cut, any) = fx.forms.scrub(json!(format!("I saw {KEY}"))).await.unwrap();
    assert_eq!((text, cut, any), (json!("I saw [private]"), 1, true));

    // It could not be tried at all: the worker's error is not repeated.
    *fx.world.check.lock().unwrap() = None;
    let error = fx
        .fill(&form, json!({ "key": KEY }), None)
        .await
        .unwrap_err();
    assert_eq!(error.code, form_codes::CHECK_FAILED);
    assert!(!error.message.contains("canary"), "{error}");

    // Left after a refusal is `refused`; left before any try is `not_now`.
    let (left, _) = fx.forms.close(&form.form_id, false).await.unwrap();
    assert_eq!(left.state, FormState::Refused);
    assert_eq!(
        left.told.as_deref(),
        Some(
            "payments refused what was typed, so nothing was saved, and the person left it there."
        )
    );
    let other = fx.ask(json!({ "name": "other" })).await.unwrap();
    let (left, _) = fx.forms.close(&other.form_id, false).await.unwrap();
    assert_eq!(left.state, FormState::NotNow);
    assert_eq!(
        left.told.as_deref(),
        Some("The person put it off, so there is nothing to use yet.")
    );
}

#[tokio::test]
async fn a_long_or_empty_refusal_becomes_one_short_line() {
    let fx = Fixture::new();
    let form = fx.ask(json!({})).await.unwrap();
    for (said, shown) in [
        (json!({ "ok": false }), "It was not accepted.".to_owned()),
        (
            json!({ "ok": false, "message": "x".repeat(500) }),
            format!("{}…", "x".repeat(119)),
        ),
        (
            json!({ "ok": false, "message": "a\u{202e}b", "field": "nope" }),
            "ab".to_owned(),
        ),
    ] {
        *fx.world.check.lock().unwrap() = Some(said);
        let (answer, _) = fx.fill(&form, json!({ "key": KEY }), None).await.unwrap();
        let refused = answer.refused.unwrap();
        assert_eq!(refused.message, shown);
        assert_eq!(refused.field, None);
    }
}

/// What the agent is told is about the fields' names and their worker.
#[tokio::test]
async fn an_agent_is_told_what_is_there_and_nothing_of_what_it_is() {
    let fx = Fixture::new();
    let form = fx.ask(json!({})).await.unwrap();
    assert_eq!(form.told, None, "nothing yet");
    fx.fill(&form, json!({ "key": KEY }), None).await.unwrap();
    let told = |id: String| {
        let fx = &fx;
        async move { fx.forms.get(&id).await.unwrap().unwrap().told.unwrap() }
    };
    let label = &form.fields[0].label;
    assert_eq!(
        told(form.form_id).await,
        format!("{label} is there, and payments accepts it.")
    );
    let text = |id: &str| json!({ "id": id, "label": id, "kind": "text" });
    let sample = fx
        .filled(
            json!({ "for": "shipping", "name": "sample", "check": null, "keep": "once",
                "fields": [text("name"), text("street")] }),
            json!({ "name": "Leo Canary", "street": "Rua do Canary 12" }),
        )
        .await;
    assert_eq!(
        told(sample.form_id).await,
        "Both are there, and shipping has not tried them yet. It can read them one time."
    );
}

#[tokio::test]
async fn once_is_erased_by_its_first_use() {
    let fx = Fixture::new();
    let address = "Rua do Canary 12\n1200-045 Lisbon";
    let view = fx
        .filled(
            json!({ "for": "shipping", "name": "sample", "check": null, "keep": "once", "fields": [
                { "id": "who", "label": "Name", "kind": "text" },
                { "id": "address", "label": "Address", "kind": "address" },
            ]}),
            json!({ "who": "Leo Martins", "address": address }),
        )
        .await;
    assert_eq!(view.keep_options, [Keep::Once]);
    assert!(!view.checked);
    let given = fx.forms.resolve("sample", Some("shipping")).await.unwrap();
    // Two fields and no key: all of it, by name.
    assert_eq!(
        serde_json::from_str::<Value>(given.value.expose()).unwrap(),
        json!({ "who": "Leo Martins", "address": address })
    );
    let used = given.notice.unwrap();
    assert_eq!(used.secret.unwrap().action, ChangeAction::Deleted);
    assert!(!used.form.kept);
    assert_eq!(
        fx.forms
            .resolve("sample", Some("shipping"))
            .await
            .err()
            .unwrap()
            .code,
        codes::SECRET_NOT_FOUND
    );
    assert!(!fx.on_disk().contains("ciphertext"));
    let view = fx.forms.get(&view.form_id).await.unwrap().unwrap();
    assert_eq!((view.kept, view.gone_by), (false, Some(GoneBy::Used)));
    // It is gone, and a worker that repeats it is still cut.
    let (text, ..) = fx
        .forms
        .scrub(json!("sent to Rua do Canary 12, 1200-045 Lisbon"))
        .await
        .unwrap();
    assert_eq!(text, json!("sent to [private]"));
}

#[tokio::test]
async fn a_deleted_conversation_takes_what_was_to_stay_as_long_as_it() {
    let fx = Fixture::new();
    let stays = fx.filled(json!({}), json!({ "key": KEY })).await;
    let goes = fx
        .filled(
            json!({ "name": "goes", "keep": "conversation" }),
            json!({ "key": "qy_other_canary" }),
        )
        .await;
    let unused = fx
        .filled(
            json!({ "name": "unused", "keep": "once" }),
            json!({ "key": "qy_third_canary" }),
        )
        .await;
    let waits = fx.ask(json!({ "name": "waits" })).await.unwrap();
    let elsewhere = fx.ask(json!({ "session_id": "s2" })).await.unwrap();

    let (erased, notices) = fx.forms.forget(&["s1".into()]).await.unwrap();
    assert_eq!((erased, notices.len()), (2, 4));
    for gone in [&goes, &unused, &waits] {
        assert_eq!(fx.forms.get(&gone.form_id).await.unwrap(), None);
    }
    let stays = fx.forms.get(&stays.form_id).await.unwrap().unwrap();
    assert!(stays.kept && stays.session_id.is_none());
    assert_eq!(stays.keep_options, [Keep::UntilRemoved, Keep::Once]);
    assert!(fx.forms.get(&elsewhere.form_id).await.unwrap().is_some());
    assert_eq!(fx.on_disk().matches("ciphertext").count(), 1);
    assert_eq!(fx.forms.forget(&["s1".into()]).await.unwrap().0, 0);
}

#[tokio::test]
async fn nothing_about_a_form_can_be_changed_after_it_is_asked() {
    let fx = Fixture::new();
    let form = fx.filled(json!({}), json!({ "key": KEY })).await;
    // Another worker cannot be put in front of a name that is kept.
    let error = fx.ask(json!({ "for": "shipping", "check": null })).await;
    assert_eq!(code(error), form_codes::NAME_TAKEN);
    // Nor in front of one the vault holds.
    fx.store
        .set("ANTHROPIC_API_KEY", &"sk-made-up-0000".into(), None, None)
        .await
        .unwrap();
    assert_eq!(
        code(fx.ask(json!({ "name": "ANTHROPIC_API_KEY" })).await),
        form_codes::NAME_TAKEN
    );
    // The record on disk opens for the worker the person saw and no other.
    let path = fx.dir.path().join("data/forms.json");
    let edited = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\"for\": \"payments\"", "\"for\": \"shipping\"");
    std::fs::write(&path, edited).unwrap();
    let mut fx = fx;
    fx.restart();
    assert_eq!(
        fx.forms
            .resolve("quay", Some("shipping"))
            .await
            .err()
            .unwrap()
            .code,
        codes::DECRYPT_FAILED
    );
    assert!(fx.forms.get(&form.form_id).await.unwrap().is_some());
}

#[tokio::test]
async fn two_forms_for_one_name_and_two_workers_end_with_the_first() {
    let fx = Fixture::new();
    let first = fx.ask(json!({})).await.unwrap();
    let second = fx
        .ask(json!({ "session_id": "s2", "for": "shipping", "check": null }))
        .await
        .unwrap();
    fx.fill(&first, json!({ "key": KEY }), None).await.unwrap();
    let late = fx
        .fill(&second, json!({ "key": "another_canary" }), None)
        .await;
    assert_eq!(code(late), form_codes::NAME_TAKEN);
    assert_eq!(
        fx.forms.reader_of("quay").await.unwrap().as_deref(),
        Some("payments")
    );
}

#[tokio::test]
async fn asking_again_takes_the_last_form_back_and_filling_it_replaces_the_value() {
    let fx = Fixture::new();
    let kept = fx.filled(json!({}), json!({ "key": KEY })).await;
    let first = fx.ask(json!({})).await.unwrap();
    let second = fx.ask(json!({})).await.unwrap();
    let state = |form: Option<FormView>| form.unwrap().state;
    assert_eq!(
        state(fx.forms.get(&first.form_id).await.unwrap()),
        FormState::Withdrawn
    );
    let (_, notices) = fx
        .fill(&second, json!({ "key": "qy_live_canary_2" }), None)
        .await
        .unwrap();
    assert_eq!(
        notices.last().unwrap().secret.as_ref().unwrap().action,
        ChangeAction::Rotated
    );
    let old = fx.forms.get(&kept.form_id).await.unwrap().unwrap();
    assert_eq!((old.kept, old.gone_by), (false, Some(GoneBy::Replaced)));
    let given = fx.forms.resolve("quay", Some("payments")).await.unwrap();
    assert_eq!(given.value.expose(), "qy_live_canary_2");

    // Replace, from the card or from Settings: the same form again.
    let (answer, _) = fx
        .fill(
            &second,
            json!({ "key": "qy_live_canary_3" }),
            Some(Keep::Conversation),
        )
        .await
        .unwrap();
    assert_eq!(answer.state, FormState::Filled);
    let listed = fx.forms.list(false).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].form_id.as_str(), listed[0].keep),
        (second.form_id.as_str(), Keep::Conversation)
    );

    assert_eq!(fx.forms.remove(&second.form_id).await.unwrap().len(), 1);
    assert!(fx.forms.remove(&second.form_id).await.unwrap().is_empty());
    assert!(fx.forms.list(false).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_form_put_off_while_its_key_is_tried_stores_nothing() {
    let fx = Fixture::new();
    let form = fx.ask(json!({})).await.unwrap();
    let go = Arc::new(tokio::sync::Notify::new());
    *fx.world.slow.lock().unwrap() = Some(go.clone());
    let filling = fx.fill(&form, json!({ "key": KEY }), None);
    let meanwhile = async {
        while fx.world.asked.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            code(fx.fill(&form, json!({ "key": KEY }), None).await),
            form_codes::FORM_BUSY
        );
        fx.forms.close(&form.form_id, false).await.unwrap();
        go.notify_one();
    };
    let (filled, ()) = tokio::join!(filling, meanwhile);
    assert_eq!(code(filled), form_codes::FORM_CLOSED);
    assert!(!fx.on_disk().contains("ciphertext"));
}

#[tokio::test]
async fn a_form_left_for_later_or_emptied_is_filled_later() {
    let fx = Fixture::new();
    let form = fx.ask(json!({})).await.unwrap();
    fx.forms.close(&form.form_id, false).await.unwrap();
    let (answer, _) = fx.fill(&form, json!({ "key": KEY }), None).await.unwrap();
    assert_eq!(answer.state, FormState::Filled);
    let now = async || fx.forms.get(&form.form_id).await.unwrap().unwrap();
    let view = now().await;
    assert!(view.kept && view.told.unwrap().contains("is there"));

    fx.forms.remove(&form.form_id).await.unwrap();
    let view = now().await;
    assert_eq!((view.kept, view.gone_by), (false, Some(GoneBy::Removed)));
    fx.fill(&form, json!({ "key": KEY }), None).await.unwrap();
    let view = now().await;
    assert_eq!((view.kept, view.gone_by, view.gone_at), (true, None, None));

    // Used up or taken back, it takes nothing any more.
    let once = json!({ "keep": "once", "name": "once" });
    let once = fx.filled(once, json!({ "key": KEY })).await;
    fx.forms.resolve("once", Some("payments")).await.unwrap();
    let back = fx.ask(json!({ "name": "back" })).await.unwrap();
    fx.forms.close(&back.form_id, true).await.unwrap();
    for form in [once, back] {
        assert_eq!(
            code(fx.fill(&form, json!({ "key": KEY }), None).await),
            form_codes::FORM_CLOSED
        );
    }
}

#[tokio::test]
async fn what_cannot_be_stored_is_said_before_the_worker_sees_it() {
    let fx = Fixture::new();
    let form = fx.ask(json!({})).await.unwrap();
    for (values, message) in [
        (json!({}), "This is empty."),
        (json!({ "key": "  " }), "This is empty."),
        (json!({ "key": "abc" }), "Too short for a key."),
    ] {
        let (answer, _) = fx.fill(&form, values, None).await.unwrap();
        let refused = answer.refused.unwrap();
        assert_eq!(
            (refused.message.as_str(), refused.by_reader),
            (message, false)
        );
    }
    assert!(fx.world.asked.lock().unwrap().is_empty());
    assert_eq!(
        code(
            fx.fill(&form, json!({ "key": KEY, "other": "x" }), None)
                .await
        ),
        codes::INVALID_REQUEST
    );
    // The worker stopped saying that it keeps quiet.
    *fx.world.undeclared.lock().unwrap() = true;
    assert_eq!(
        code(fx.fill(&form, json!({ "key": KEY }), None).await),
        form_codes::READER_NOT_READY
    );
    assert!(fx.world.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_form_that_promises_too_much_is_refused() {
    let fx = Fixture::new();
    for (change, expected) in [
        (json!({ "for": "todo" }), form_codes::READER_NOT_READY),
        (json!({ "for": "nobody" }), form_codes::READER_NOT_READY),
        (json!({ "check": "shipping::send" }), codes::INVALID_REQUEST),
        (json!({ "name": "not a name" }), codes::INVALID_REQUEST),
        (json!({ "title": "x".repeat(61) }), codes::INVALID_REQUEST),
        (json!({ "why": "" }), codes::INVALID_REQUEST),
        (json!({ "session_id": "" }), codes::INVALID_REQUEST),
        (json!({ "fields": [] }), codes::INVALID_REQUEST),
    ] {
        assert_eq!(code(fx.ask(change.clone()).await), expected, "{change}");
    }
    assert!(fx.forms.list(true).await.unwrap().is_empty());
}

#[tokio::test]
async fn after_a_restart_what_is_stored_is_still_recognised() {
    let mut fx = Fixture::new();
    fx.filled(json!({}), json!({ "key": KEY })).await;
    fx.restart();
    let (value, cut, any) = fx.forms.scrub(json!({ "error": KEY })).await.unwrap();
    assert_eq!(
        (value, cut, any),
        (json!({ "error": "[private]" }), 1, true)
    );
    // Without the key nobody can tell, so nobody gets an answer.
    let other = MasterKey::generate().unwrap().to_base64().to_string();
    let (_, forms) = Fixture::open(&fx.dir, &other, &fx.world);
    assert_eq!(
        code(forms.scrub(json!("anything")).await),
        codes::KEY_MISMATCH
    );
    // What cannot be read can still be erased.
    let form = forms.list(false).await.unwrap().remove(0);
    assert_eq!(forms.remove(&form.form_id).await.unwrap().len(), 1);
    assert_eq!(
        forms.scrub(json!("anything")).await.unwrap().0,
        json!("anything")
    );
}

#[tokio::test]
async fn the_person_adds_one_in_settings() {
    let fx = Fixture::new();
    let add = |fields| Added {
        reader: "payments".into(),
        name: "quay".into(),
        title: None,
        fields,
    };
    let (form, _) = fx.forms.add(add(None)).await.unwrap();
    assert_eq!(form.session_id, None);
    assert_eq!(form.fields[0].kind, FieldKind::Secret);
    assert_eq!(form.keep_options, [Keep::UntilRemoved, Keep::Once]);
    fx.fill(&form, json!({ "key": KEY }), None).await.unwrap();
    assert_eq!(fx.forms.list(false).await.unwrap().len(), 1);
    // One left alone leaves nothing behind.
    let (form, _) = fx
        .forms
        .add(Added {
            name: "x".into(),
            ..add(None)
        })
        .await
        .unwrap();
    fx.forms.close(&form.form_id, false).await.unwrap();
    assert_eq!(fx.forms.get(&form.form_id).await.unwrap(), None);
}

#[test]
fn the_value_of_a_form_is_its_key() {
    let field = |id: &str, kind| Field {
        id: id.into(),
        label: "x".into(),
        kind,
        hint: None,
        find_at: None,
        suggested: None,
    };
    let values: Values =
        serde_json::from_value(json!({ "user": "acme", "password": KEY })).unwrap();
    let both = [
        field("user", FieldKind::Text),
        field("password", FieldKind::Secret),
    ];
    assert_eq!(value_of(&both, &values).unwrap().expose(), KEY);
    let two = [
        field("user", FieldKind::Secret),
        field("password", FieldKind::Secret),
    ];
    assert_eq!(
        serde_json::from_str::<Value>(value_of(&two, &values).unwrap().expose()).unwrap(),
        json!({ "user": "acme", "password": KEY })
    );
}
