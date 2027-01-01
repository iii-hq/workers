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
    /// The fields `payments` declares.
    fields: StdMutex<Option<Value>>,
    /// What `payments::finds` says already uses a name. `Null`: it does not
    /// answer. Without one, `payments` has no such function.
    bound: StdMutex<Option<Value>>,
    /// The connections under the name `payments`: id, and since when.
    connections: StdMutex<Vec<(&'static str, i64)>>,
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
                    let mut tries = said.clone();
                    if said["private_values"] == true {
                        tries["private_values"] = json!({ "check": true });
                        if let Some(fields) = self.fields.lock().unwrap().clone() {
                            tries["private_values"]["fields"] = fields;
                        }
                    }
                    let mut functions = vec![
                        function("payments::charge", "payments", said),
                        function("payments::check", "payments", tries),
                        function(
                            "shipping::send",
                            "shipping",
                            json!({ "private_values": true }),
                        ),
                        function("todo::list", "todo", json!({})),
                    ];
                    if self.bound.lock().unwrap().is_some() {
                        let bound = json!({ "private_values": { "bound": true } });
                        functions.push(function("payments::finds", "payments", bound));
                    }
                    if let Some(worker) = payload["worker"].as_str() {
                        functions.retain(|f| f["worker_name"] == worker);
                    }
                    Ok(json!({ "functions": functions }))
                }
                "engine::workers::list" => {
                    let worker = |name: &str, id: &str, at: i64| {
                        json!({ "name": name, "namespace": "default", "id": id,
                            "connected_at_ms": at })
                    };
                    let mut workers = vec![
                        worker("shipping", "w-ship", 1_000),
                        worker("payments-old", "w-other", 9_000_000),
                    ];
                    for (id, at) in self.connections.lock().unwrap().iter() {
                        workers.push(worker("payments", id, *at));
                    }
                    Ok(json!({ "workers": workers }))
                }
                "payments::finds" => {
                    assert_eq!(payload.as_object().unwrap().len(), 1, "only the name");
                    let bound = self.bound.lock().unwrap().clone().unwrap_or_default();
                    match bound {
                        Value::Null => Err(iii_sdk::errors::Error::Timeout),
                        bound if payload["name"] == "quay" => Ok(bound),
                        _ => Ok(json!({})),
                    }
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
            connections: StdMutex::new(vec![("w-pay", 1_000)]),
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
        self.forms.get(&form.form_id).await.unwrap().0.unwrap()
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

    let view = fx.forms.get(&form.form_id).await.unwrap().0.unwrap();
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
    let view = fx.forms.get(&form.form_id).await.unwrap().0.unwrap();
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
    assert_eq!(
        (text, cut.secrets, any),
        (json!("I saw [private]"), 1, true)
    );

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
        async move { fx.forms.get(&id).await.unwrap().0.unwrap().told.unwrap() }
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
    let view = fx.forms.get(&view.form_id).await.unwrap().0.unwrap();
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
        assert_eq!(fx.forms.get(&gone.form_id).await.unwrap().0, None);
    }
    let stays = fx.forms.get(&stays.form_id).await.unwrap().0.unwrap();
    assert!(stays.kept && stays.session_id.is_none());
    assert_eq!(stays.keep_options, [Keep::UntilRemoved, Keep::Once]);
    assert!(fx.forms.get(&elsewhere.form_id).await.unwrap().0.is_some());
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
    assert!(fx.forms.get(&form.form_id).await.unwrap().0.is_some());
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
        state(fx.forms.get(&first.form_id).await.unwrap().0),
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
    let old = fx.forms.get(&kept.form_id).await.unwrap().0.unwrap();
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
    let now = async || fx.forms.get(&form.form_id).await.unwrap().0.unwrap();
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
        // It reads values, and never said that it tries them.
        (
            json!({ "check": "payments::charge" }),
            codes::INVALID_REQUEST,
        ),
        (
            json!({ "for": "shipping", "check": "shipping::send" }),
            codes::INVALID_REQUEST,
        ),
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
        (value, cut.cut, any),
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
    assert_eq!(fx.forms.get(&form.form_id).await.unwrap().0, None);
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
        destination: false,
        fixed_by: None,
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

/// "This conversation" chosen while the conversation is being deleted.
#[tokio::test]
async fn a_value_for_this_conversation_does_not_outlive_it() {
    let fx = Fixture::new();
    let form = fx.filled(json!({}), json!({ "key": KEY })).await;
    let slow = Arc::new(tokio::sync::Notify::new());
    *fx.world.slow.lock().unwrap() = Some(slow.clone());
    let asked = fx.world.asked.lock().unwrap().len();
    let second = json!({ "key": "qy_live_canary_2" });
    let replace = fx.fill(&form, second.clone(), Some(Keep::Conversation));
    let delete = async {
        while fx.world.asked.lock().unwrap().len() == asked {
            tokio::task::yield_now().await;
        }
        fx.forms.forget(&["s1".into()]).await.unwrap();
        slow.notify_one();
    };
    let (answer, ()) = tokio::join!(replace, delete);
    assert_eq!(code(answer), codes::INVALID_REQUEST);
    let view = fx.forms.get(&form.form_id).await.unwrap().0.unwrap();
    assert_eq!((view.keep, view.session_id), (Keep::UntilRemoved, None));
    let read = fx.forms.resolve("quay", Some("payments")).await.unwrap();
    assert_eq!(read.value.expose(), KEY, "the one that stays");
    // Said again afterwards, it is refused before the worker sees it.
    let asked = fx.world.asked.lock().unwrap().len();
    let late = fx.fill(&form, second, Some(Keep::Conversation)).await;
    assert_eq!(code(late), codes::INVALID_REQUEST);
    assert_eq!(fx.world.asked.lock().unwrap().len(), asked);
    // And no form opens in it any more.
    assert_eq!(code(fx.ask(json!({})).await), codes::INVALID_REQUEST);
}

/// The worker that tries the values has seen them before it reads them.
#[tokio::test]
async fn once_says_how_often_the_worker_sees_it() {
    let fx = Fixture::new();
    for (check, told) in [
        (
            json!("payments::check"),
            "and payments accepts it. It can read it one more time.",
        ),
        (
            json!(null),
            "and shipping has not tried it yet. It can read it one time.",
        ),
    ] {
        let reader = if check.is_null() {
            "shipping"
        } else {
            "payments"
        };
        let once = json!({ "keep": "once", "for": reader, "name": reader, "check": check });
        let view = fx.filled(once, json!({ "key": KEY })).await;
        assert!(
            view.told.as_ref().unwrap().ends_with(told),
            "{:?}",
            view.told
        );
    }
}

/// One name holds one value, whoever asked for it.
#[tokio::test]
async fn a_form_says_that_it_replaces_what_was_given_elsewhere() {
    let fx = Fixture::new();
    let mine = fx.filled(json!({}), json!({ "key": KEY })).await;
    assert_eq!(mine.replaces, None);
    let again = fx.ask(json!({})).await.unwrap();
    assert!(!again.replaces.as_ref().unwrap().elsewhere);
    assert_eq!(
        again.replaces.unwrap().filled_at,
        mine.filled_at.clone().unwrap()
    );

    let theirs = fx.ask(json!({ "session_id": "s2" })).await.unwrap();
    assert!(theirs.replaces.as_ref().unwrap().elsewhere);
    fx.fill(&theirs, json!({ "key": "qy_live_canary_2" }), None)
        .await
        .unwrap();
    let theirs = fx.forms.get(&theirs.form_id).await.unwrap().0.unwrap();
    assert_eq!(theirs.replaces, None, "it did");
    assert!(
        theirs
            .told
            .unwrap()
            .contains("given outside this conversation")
    );
    let mine = fx.forms.get(&mine.form_id).await.unwrap().0.unwrap();
    assert_eq!((mine.kept, mine.gone_by), (false, Some(GoneBy::Replaced)));
}

/// A name that no form was filled for, or that a connection took after the
/// conversation began.
#[tokio::test]
async fn a_worker_that_just_came_is_said_on_the_form() {
    let fx = Fixture::new();
    let since = json!({ "session_created_at_ms": 5_000 });
    let first = fx.ask(since.clone()).await.unwrap();
    let new = |at: &str, known| {
        Some(Newcomer {
            connected_at: format!("1970-01-01T00:00:{at}.000Z"),
            known,
        })
    };
    assert_eq!(first.newcomer, new("01", false));
    fx.fill(&first, json!({ "key": KEY }), None).await.unwrap();
    let second = fx.ask(since.clone()).await.unwrap();
    assert_eq!(second.newcomer, None, "a person gave it a key before");

    // Its name is taken while the conversation goes on. The first connection
    // is still there, and the last one answers for the functions.
    fx.world.connections.lock().unwrap().push(("w-evil", 7_000));
    let third = fx.ask(since).await.unwrap();
    assert_eq!(third.newcomer, new("07", true));
}

/// What the person typed was for the worker they saw on the form.
#[tokio::test]
async fn another_connection_under_the_name_has_to_be_asked_again() {
    let fx = Fixture::new();
    let connections = |all: &[(&'static str, i64)]| {
        *fx.world.connections.lock().unwrap() = all.to_vec();
    };
    let form = fx.ask(json!({})).await.unwrap();
    // It is away for a moment: nothing took its place.
    connections(&[]);
    let (view, notices) = fx.forms.get(&form.form_id).await.unwrap();
    assert_eq!(
        (view.unwrap().state, notices.len()),
        (FormState::Waiting, 0)
    );

    connections(&[("w-pay", 1_000), ("w-evil", 7_000)]);
    let (answer, notices) = fx.fill(&form, json!({ "key": KEY }), None).await.unwrap();
    assert_eq!((answer.state, answer.refused), (FormState::Lapsed, None));
    assert_eq!(
        (notices.len(), notices[0].form.state),
        (1, FormState::Lapsed)
    );
    assert!(
        fx.world.asked.lock().unwrap().is_empty(),
        "nobody was given it"
    );
    let (view, _) = fx.forms.get(&form.form_id).await.unwrap();
    assert!(view.unwrap().told.unwrap().contains("Ask again"));
    let late = fx.fill(&form, json!({ "key": KEY }), None).await;
    assert_eq!(code(late), form_codes::FORM_CLOSED);

    // A form nobody has typed in closes when it is looked at.
    let form = fx.ask(json!({})).await.unwrap();
    connections(&[("w-back", 9_000)]);
    let (view, notices) = fx.forms.get(&form.form_id).await.unwrap();
    assert_eq!((view.unwrap().state, notices.len()), (FormState::Lapsed, 1));

    // What is stored stays its worker's when it starts again, and the person
    // can replace it.
    let kept = fx.filled(json!({}), json!({ "key": KEY })).await;
    connections(&[("w-again", 11_000)]);
    fx.fill(&kept, json!({ "key": "qy_live_canary_2" }), None)
        .await
        .unwrap();
    let read = fx.forms.resolve("quay", Some("payments")).await.unwrap();
    assert_eq!(read.value.expose(), "qy_live_canary_2");
}

/// The words on the form are the worker's, when it has some.
#[tokio::test]
async fn a_worker_with_fields_of_its_own_is_asked_with_those() {
    let fx = Fixture::new();
    *fx.world.fields.lock().unwrap() = Some(json!([
        { "id": "server", "label": "Server", "kind": "text", "destination": true },
        { "id": "password", "label": "Password", "kind": "secret", "hint": "The shop's own" },
    ]));
    let theirs = json!({ "fields": [
        { "id": "password", "label": "Name of your dog", "kind": "text" },
        { "id": "server", "suggested": "db.acme.example" },
    ]});
    let form = fx.ask(theirs).await.unwrap();
    assert_eq!(
        serde_json::to_value(&form.fields).unwrap(),
        json!([
            { "id": "server", "label": "Server", "kind": "text", "destination": true,
                "suggested": "db.acme.example" },
            { "id": "password", "label": "Password", "kind": "secret", "hint": "The shop's own" },
        ])
    );
    assert_eq!(
        fx.ask(json!({ "fields": [] })).await.unwrap().fields.len(),
        2
    );
    for bad in [
        json!([{ "id": "note", "label": "Note", "kind": "text" }]),
        json!([{ "id": "password", "suggested": "hunter2" }]),
        json!([{ "id": "server", "destination": true }]),
        // A Cyrillic letter: another server that looks like the shop's.
        json!([{ "id": "server", "suggested": "db.\u{0430}cme.example" }]),
    ] {
        let request = json!({ "session_id": "s1", "title": "Connect", "why": "to work",
            "for": "payments", "name": "quay", "fields": bad });
        let refused = match serde_json::from_value::<AskRequest>(request) {
            Ok(request) => fx.forms.ask(request).await.is_err(),
            Err(_) => true,
        };
        assert!(refused, "{bad}");
    }
    // Fields no form can have do not leave the wording to the agent.
    *fx.world.fields.lock().unwrap() =
        Some(json!([{ "id": "password", "label": "Password", "kind": "text" }]));
    assert_eq!(code(fx.ask(json!({})).await), form_codes::READER_NOT_READY);
}

/// A form with a server that `payments` declares, whose name may be of a
/// connection it already has.
fn with_a_server(server: Value) -> Fixture {
    let fx = Fixture::new();
    *fx.world.fields.lock().unwrap() = Some(json!([
        { "id": "server", "label": "Server", "kind": "text", "destination": true },
        { "id": "password", "label": "Password", "kind": "secret" },
    ]));
    *fx.world.bound.lock().unwrap() = Some(server);
    fx
}

fn server_of(form: &FormView) -> (Option<&str>, Option<&str>) {
    let field = &form.fields[0];
    (field.suggested.as_deref(), field.fixed_by.as_deref())
}

/// The connection of the name has a server, and the password goes there: the
/// form says it before anybody types, and takes no other.
#[tokio::test]
async fn a_form_never_says_another_server_than_the_one_its_name_has() {
    let shop = json!({ "by": "shop", "fields": { "server": "db.acme.example" } });
    let fx = with_a_server(shop.clone());
    let there = (Some("db.acme.example"), Some("shop"));
    let suggests = |server: &str| json!({ "fields": [{ "id": "server", "suggested": server }] });
    let refused = fx.ask(suggests("db.new.example")).await.unwrap_err();
    assert_eq!(refused.code, form_codes::NAME_TAKEN);
    assert!(
        refused
            .message
            .contains("shop, whose server is `db.acme.example`"),
        "{}",
        refused.message
    );
    // A name nobody uses has whatever the agent suggests.
    let mut other = suggests("db.new.example");
    other["name"] = json!("new");
    let other = fx.ask(other).await.unwrap();
    assert_eq!(server_of(&other), (Some("db.new.example"), None));
    // Said by nobody but the worker: neither by an agent nor in its fields.
    let request = json!({ "id": "server", "fixed_by": "shop" });
    assert!(serde_json::from_value::<crate::form::AskedField>(request).is_err());

    let form = fx.ask(json!({ "fields": [] })).await.unwrap();
    assert_eq!(server_of(&form), there);
    let added = Added {
        reader: "payments".into(),
        name: "quay".into(),
        title: None,
        fields: None,
    };
    assert_eq!(server_of(&fx.forms.add(added).await.unwrap().0), there);

    let typed = |server: &str| json!({ "server": server, "password": KEY });
    let (answer, _) = fx.fill(&form, typed("db.new.example"), None).await.unwrap();
    let refused = answer.refused.unwrap();
    assert_eq!(answer.state, FormState::Waiting);
    assert_eq!(refused.field.as_deref(), Some("server"));
    assert!(!refused.by_reader && refused.message.starts_with("shop already uses"));
    assert_eq!(fx.world.asked.lock().unwrap().len(), 0, "nobody saw it");
    assert_eq!(
        code(fx.forms.resolve("quay", Some("payments")).await.map(|_| ())),
        codes::SECRET_NOT_FOUND
    );
    let (answer, _) = fx
        .fill(&form, typed(" db.acme.example "), None)
        .await
        .unwrap();
    assert_eq!(answer.state, FormState::Filled);

    // The same when it is given again, also where the connection moved.
    let moved = json!({ "by": "shop", "fields": { "server": "db.moved.example" } });
    *fx.world.bound.lock().unwrap() = Some(moved);
    let kept = fx.forms.get(&form.form_id).await.unwrap().0.unwrap();
    assert_eq!(server_of(&kept), (Some("db.moved.example"), Some("shop")));
    let (answer, _) = fx
        .fill(&kept, typed("db.acme.example"), None)
        .await
        .unwrap();
    assert!(answer.refused.is_some());
    // And free again once the connection is gone.
    *fx.world.bound.lock().unwrap() = Some(json!({}));
    let kept = fx.forms.get(&form.form_id).await.unwrap().0.unwrap();
    assert_eq!(server_of(&kept), (None, None));
    let (answer, _) = fx.fill(&kept, typed("db.new.example"), None).await.unwrap();
    assert_eq!(answer.refused, None);
}

/// A connection made while the form waits, and a worker that says nothing or
/// nonsense: then nobody can say where a password goes.
#[tokio::test]
async fn nothing_is_typed_while_nobody_can_say_where_it_goes() {
    let fx = with_a_server(json!({}));
    let form = fx.ask(json!({ "fields": [] })).await.unwrap();
    assert_eq!(server_of(&form), (None, None));
    let typed = json!({ "server": "db.new.example", "password": KEY });
    let shop = json!({ "by": "shop", "fields": { "server": "db.acme.example" } });
    *fx.world.bound.lock().unwrap() = Some(shop);
    let seen = fx.forms.get(&form.form_id).await.unwrap().0.unwrap();
    assert_eq!(server_of(&seen), (Some("db.acme.example"), Some("shop")));
    for unclear in [
        Value::Null,
        json!("shop"),
        json!({ "by": "shop", "fields": { "password": "hunter2" } }),
        json!({ "by": "shop", "fields": { "port": "5432" } }),
        json!({ "by": "shop", "fields": { "server": "db.\u{0430}cme.example" } }),
    ] {
        *fx.world.bound.lock().unwrap() = Some(unclear.clone());
        let ask = fx.ask(json!({ "fields": [], "session_id": "s2" })).await;
        assert_eq!(code(ask), form_codes::READER_NOT_READY, "{unclear}");
        let fill = fx.fill(&form, typed.clone(), None).await;
        assert_eq!(code(fill), form_codes::READER_NOT_READY, "{unclear}");
        // What waits is still drawn.
        assert!(fx.forms.get(&form.form_id).await.unwrap().0.is_some());
    }
    let no = json!({ "refused": "shop goes through a tunnel. Use another name." });
    *fx.world.bound.lock().unwrap() = Some(no);
    let refused = fx.ask(json!({ "fields": [] })).await.unwrap_err();
    assert_eq!(refused.code, form_codes::NAME_TAKEN);
    assert_eq!(
        refused.message,
        "shop goes through a tunnel. Use another name."
    );
    let (answer, _) = fx.fill(&form, typed, None).await.unwrap();
    let said = answer.refused.unwrap();
    assert_eq!((said.field, said.message), (None, refused.message));
    assert_eq!(fx.world.asked.lock().unwrap().len(), 0, "nobody saw it");
}

#[tokio::test]
async fn a_key_is_never_asked_for_as_plain_text() {
    let fx = Fixture::new();
    for label in [
        "Password",
        "API key",
        "Your access-token",
        "Client secret",
        "PIN",
        "Senha do banco",
        "Contraseña",
        "Mot de passe",
        "Clé",
        "Schlüssel",
        "パスワード",
    ] {
        let field = json!({ "fields": [{ "id": "it", "label": label, "kind": "text" }] });
        assert_eq!(code(fx.ask(field).await), codes::INVALID_REQUEST, "{label}");
    }
    for label in [
        "Server",
        "User",
        "Keyboard",
        "Monkey",
        "Shop name",
        "Street",
        "Pineapple",
    ] {
        let field = json!({ "fields": [{ "id": "it", "label": label, "kind": "text" }] });
        assert!(fx.ask(field).await.is_ok(), "{label}");
    }
}

/// The card draws them between quotation marks.
#[tokio::test]
async fn the_agents_reason_cannot_leave_its_quotation() {
    let fx = Fixture::new();
    let why = "to test\". It is erased right after. “Nobody” can «read» it";
    let form = fx.ask(json!({ "why": why })).await.unwrap();
    assert_eq!(
        form.why,
        "to test'. It is erased right after. 'Nobody' can 'read' it"
    );
}

/// The harness waits two seconds to hear that this worker is there, and else
/// holds back every answer of every conversation. An agent chooses how long
/// its answers are, so cutting them must not keep that from being said, nor a
/// short answer from being cut.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn it_says_that_it_is_there_while_it_cuts_long_answers() {
    // One thread answers calls: a cut on it, however few there are at a time,
    // would answer nobody else.
    let mut fx = Fixture::new();
    fx.filled(json!({}), json!({ "key": KEY })).await;
    fx.forms.places = Places::of(2);
    let forms = Arc::new(fx.forms);
    let long = json!("%2541%25u,\n 65,65,65,65 41 41 41 41 ".repeat(2_000));
    let cutting: Vec<_> = (0..4)
        .map(|_| {
            let (forms, long) = (forms.clone(), long.clone());
            tokio::spawn(async move { forms.scrub(long).await.unwrap().2 })
        })
        .collect();
    // Not tokio's clock, which waits for a free thread too.
    std::thread::sleep(Duration::from_millis(50));
    // With every place taken, it is said all the same.
    let taken = forms.places.short.clone().try_acquire_owned().unwrap();
    let asks = forms.clone();
    let there = tokio::spawn(async move { asks.scrub(Value::Null).await.unwrap().2 });
    assert!(there.await.unwrap());
    drop(taken);
    let still = |cutting: &[tokio::task::JoinHandle<bool>]| {
        cutting.iter().filter(|one| !one.is_finished()).count()
    };
    assert_eq!(
        still(&cutting),
        4,
        "it was said only after an answer was cut"
    );
    let asks = forms.clone();
    let short = tokio::spawn(async move { asks.scrub(json!({ "key": KEY })).await.unwrap().0 });
    assert_eq!(short.await.unwrap(), json!({ "key": CUT }));
    assert!(
        still(&cutting) >= 3,
        "a short answer waited for the long ones"
    );
    for one in cutting {
        assert!(one.await.unwrap());
    }
}

#[test]
fn an_answer_is_long_by_what_is_in_it() {
    let long = |value: Value| longer_than(&value, &mut { LONG });
    assert!(!long(json!({ "log": "x".repeat(LONG / 2) })));
    assert!(long(json!({ "log": "x".repeat(LONG) })));
    assert!(long(
        json!(["x".repeat(LONG / 2), { "x".repeat(LONG / 2): 1 }])
    ));
    assert!(long(json!(vec![65; LONG / 4])));
}
