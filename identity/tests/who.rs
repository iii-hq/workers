//! Whose a call is: `identity::who` by the connection that makes it.
mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use identity::api::{AdmitRequest, CreatePeopleRequest, Proof, SetPersonRequest, WhoRequest};
use identity::config::IdentityConfig;
use identity::error::codes;
use identity::functions::{Ctx, parse_request};
use identity::manager::ManagerToken;
use serde_json::{Value, json};
use support::{FakeEngine, FakeProvider, with};
use tempfile::TempDir;
use uuid::Uuid;

const MANAGER: &str = "a-manager-token-for-the-tests-0123456789";

struct Case {
    provider: FakeProvider,
    engine: FakeEngine,
    ctx: Ctx,
    root: TempDir,
}

fn context(engine: &FakeEngine, home: &TempDir, settings: Value) -> Ctx {
    Ctx::new(
        Ok(IdentityConfig::from_json(&settings).unwrap()),
        ManagerToken::new(Some(MANAGER.into()), None),
        Arc::new(engine.clone()),
        home.path(),
    )
    .unwrap()
}

impl Case {
    async fn new() -> Self {
        let provider = FakeProvider::start().await;
        let root = tempfile::tempdir().unwrap();
        let engine = FakeEngine::default();
        let settings = provider.settings(json!({ "data_dir": root.path() }));
        let ctx = context(&engine, &root, settings);
        let manager_token = Some(MANAGER.to_owned());
        ctx.create_people(&CreatePeopleRequest { manager_token })
            .unwrap();
        Self {
            provider,
            engine,
            ctx,
            root,
        }
    }

    fn settings(&self, changes: Value) -> Value {
        let mut settings = self
            .provider
            .settings(json!({ "data_dir": self.root.path() }));
        let all = settings.as_object_mut().unwrap();
        all.extend(changes.as_object().unwrap().clone());
        settings
    }

    /// Asks as a listener does, and returns the person who is let in.
    async fn admit(&self, subject: &str, connection: Option<Uuid>) -> String {
        let token = self.provider.token(json!({ "sub": subject }));
        let request = AdmitRequest {
            headers: with(&token),
            connection_id: connection.map(|id| id.to_string()),
        };
        self.ctx.admit(request).await.unwrap().context.user_id
    }

    /// A person's connection as the engine makes it: the sign-in, and only
    /// then the connection.
    async fn connect(&self, subject: &str) -> (Uuid, String) {
        let id = Uuid::new_v4();
        let person = self.admit(subject, Some(id)).await;
        self.engine.open.lock().unwrap().push(id);
        (id, person)
    }

    async fn close(&self, id: Uuid) {
        self.engine.open.lock().unwrap().retain(|open| *open != id);
        self.ctx.ended(&id.to_string()).await;
    }

    fn who(&self, id: Uuid) -> Option<String> {
        who(&self.ctx, json!({ "worker_id": id.to_string() }))
    }

    fn turn(&self, id: &str, on: bool) {
        self.ctx
            .set_person(&SetPersonRequest {
                id: id.to_owned(),
                on,
                manager_token: Some(MANAGER.to_owned()),
            })
            .unwrap();
    }
}

/// Who a call with this `caller` is for. Somebody named without proof fails.
fn who(ctx: &Ctx, caller: Value) -> Option<String> {
    let request = parse_request::<WhoRequest>(json!({ "caller": caller })).unwrap();
    let answer = ctx.who(&request);
    let id = answer.person.map(|person| person.id);
    let proven = answer.proof == Proof::Connection;
    assert_eq!(proven, id.as_deref().is_some_and(|id| id != "local"));
    id
}

#[tokio::test]
async fn a_connection_has_the_person_who_signed_it_in() {
    let case = Case::new().await;
    let (a, ada) = case.connect("ada").await;
    let (b, bo) = case.connect("bo").await;
    assert_ne!(ada, bo);
    assert_eq!(case.who(a), Some(ada.clone()));
    assert_eq!(case.who(b), Some(bo));
    let request = json!({ "caller": { "worker_id": a.to_string() } });
    let answer = case.ctx.who(&parse_request(request).unwrap());
    let answer = serde_json::to_value(answer).unwrap();
    let person = json!({ "id": ada, "groups": ["ops", "staff"] });
    assert_eq!(answer, json!({ "person": person, "proof": "connection" }));
}

#[tokio::test]
async fn nobody_puts_their_name_on_an_open_connection() {
    let case = Case::new().await;
    // A worker that never signed in, such as `queue`. The engine lists its id.
    let queue = Uuid::new_v4();
    case.engine.open.lock().unwrap().push(queue);
    let ada = case.admit("ada", Some(queue)).await;
    assert_eq!(case.who(queue), None);
    // Ada is let in all the same, through a connection of their own.
    let (a, again) = case.connect("ada").await;
    assert_eq!(again, ada);
    assert_eq!(case.who(a), Some(ada));
}

#[tokio::test]
async fn the_second_sign_in_for_a_connection_changes_nothing() {
    let case = Case::new().await;
    let id = Uuid::new_v4();
    let ada = case.admit("ada", Some(id)).await;
    // Before the connection is there, so only the first note stands in the way.
    case.admit("bo", Some(id)).await;
    assert_eq!(case.who(id), Some(ada));
}

#[tokio::test]
async fn without_the_engines_word_nothing_is_noted() {
    let case = Case::new().await;
    case.engine.away.store(true, Ordering::SeqCst);
    let id = Uuid::new_v4();
    case.admit("ada", Some(id)).await;
    case.engine.away.store(false, Ordering::SeqCst);
    assert_eq!(case.who(id), None);
    // An engine that doesn't say the id yet.
    case.admit("ada", None).await;
}

#[tokio::test]
async fn after_a_reconnect_the_old_id_names_nobody() {
    let case = Case::new().await;
    let (old, ada) = case.connect("ada").await;
    // Somebody only says that it is gone.
    case.ctx.ended(&old.to_string()).await;
    assert_eq!(case.who(old), Some(ada.clone()));
    case.close(old).await;
    let (new, _) = case.connect("ada").await;
    assert_eq!(case.who(old), None);
    assert_eq!(case.who(new), Some(ada));
}

#[tokio::test]
async fn an_ended_connection_is_never_somebody_elses() {
    let case = Case::new().await;
    let (signed_in, _) = case.connect("ada").await;
    let never = Uuid::new_v4();
    case.engine.open.lock().unwrap().push(never);
    for id in [signed_in, never] {
        case.close(id).await;
        // A late call of it may still be on its way.
        case.admit("eve", Some(id)).await;
        assert_eq!(case.who(id), None);
    }
}

#[tokio::test]
async fn turning_a_person_off_counts_on_an_open_connection() {
    let case = Case::new().await;
    let (a, ada) = case.connect("ada").await;
    let (b, bo) = case.connect("bo").await;
    case.turn(&ada, false);
    assert_eq!(case.who(a), None);
    assert_eq!(case.who(b), Some(bo.clone()));
    // On again: the old connection stays unknown, a new one is known.
    case.turn(&ada, true);
    assert_eq!(case.who(a), None);
    let (again, _) = case.connect("ada").await;
    assert_eq!(case.who(again), Some(ada));

    // Another instance with the same list turns Bo off.
    let other = context(&case.engine, &case.root, case.settings(json!({})));
    other
        .set_person(&SetPersonRequest {
            id: bo,
            on: false,
            manager_token: Some(MANAGER.to_owned()),
        })
        .unwrap();
    assert_eq!(case.who(b), None);
}

#[tokio::test]
async fn a_relay_is_nobody() {
    let case = Case::new().await;
    let (a, _) = case.connect("ada").await;
    let relay = Uuid::new_v4();
    case.engine.open.lock().unwrap().push(relay);
    let a = a.to_string();
    for caller in [
        json!({ "worker_id": relay.to_string() }),
        // What a client's SDK says about the call before its own.
        json!({ "worker_id": relay.to_string(), "parent": { "worker_id": a } }),
        json!({ "parent": { "worker_id": a } }),
        json!({ "worker_name": a, "function_id": a }),
        json!({ "worker_name": "iii-engine" }),
        json!({ "worker_id": "local" }),
        json!({ "worker_id": null }),
        json!({}),
        Value::Null,
    ] {
        assert_eq!(who(&case.ctx, caller.clone()), None, "{caller}");
    }
}

#[tokio::test]
async fn a_restart_and_new_settings_make_everybody_unknown() {
    let case = Case::new().await;
    let (a, ada) = case.connect("ada").await;
    let restarted = context(&case.engine, &case.root, case.settings(json!({})));
    assert_eq!(who(&restarted, json!({ "worker_id": a.to_string() })), None);
    let connections = restarted.status().await.connections;
    assert_eq!((connections.known, connections.unknown), (0, Some(1)));

    // The same settings again are no change.
    let settings = |changes| IdentityConfig::from_json(&case.settings(changes));
    case.ctx.apply(settings(json!({})));
    assert_eq!(case.who(a), Some(ada));
    let connections = case.ctx.status().await.connections;
    assert_eq!((connections.known, connections.unknown), (1, Some(0)));
    case.ctx
        .apply(settings(json!({ "allowed_groups": ["admins"] })));
    assert_eq!(case.who(a), None);
    case.ctx.apply(settings(json!({})));
    assert_eq!(case.who(a), None);
}

/// `local` is the one person of a computer where nobody ever set up a sign-in.
/// It must never come back by losing something.
#[tokio::test]
async fn local_only_where_no_sign_in_was_ever_set_up() {
    let root = tempfile::tempdir().unwrap();
    let engine = FakeEngine::default();
    let alone = context(&engine, &root, json!({ "data_dir": root.path() }));
    let anybody = json!({ "worker_id": Uuid::new_v4().to_string() });
    assert_eq!(who(&alone, anybody.clone()).as_deref(), Some("local"));
    assert_eq!(who(&alone, Value::Null).as_deref(), Some("local"));

    // Begun, though not finished.
    let begun = json!({ "data_dir": root.path(), "issuer": "https://login.example.com" });
    assert_eq!(who(&context(&engine, &root, begun), anybody.clone()), None);
    alone.apply(Err("the settings cannot be read".into()));
    assert_eq!(who(&alone, anybody.clone()), None);

    // The settings are lost, and the list is still there.
    let case = Case::new().await;
    let lost = json!({ "data_dir": case.root.path() });
    let other = tempfile::tempdir().unwrap();
    let after = context(&engine, &other, lost);
    assert_eq!(who(&after, anybody.clone()), None);

    // Then data_dir leads somewhere else too, to a folder without a list. It
    // counts where the list was begun and where it was only seen.
    let empty = tempfile::tempdir().unwrap();
    let moved = json!({ "data_dir": empty.path() });
    after.apply(Ok(IdentityConfig::from_json(&moved).unwrap()));
    assert_eq!(who(&after, anybody.clone()), None);
    for home in [&case.root, &other] {
        let restarted = context(&engine, home, moved.clone());
        assert_eq!(who(&restarted, anybody.clone()), None);
    }
    assert_eq!(std::fs::read_dir(empty.path()).unwrap().count(), 0);
}

/// Nobody can tell whether there is a list where `data_dir` can't be looked
/// into. That is no reason to say for good that there was one.
#[tokio::test]
async fn a_mistyped_data_dir_does_not_end_local_for_good() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let file = root.path().join("a-file");
    std::fs::write(&file, "").unwrap();
    let mistyped = json!({ "data_dir": file.join("identity") });
    let right = json!({ "data_dir": root.path() });
    let ctx = context(&FakeEngine::default(), &home, mistyped);
    let anybody = json!({ "worker_id": Uuid::new_v4().to_string() });
    assert_eq!(who(&ctx, anybody.clone()), None);
    ctx.apply(Ok(IdentityConfig::from_json(&right).unwrap()));
    assert_eq!(who(&ctx, anybody).as_deref(), Some("local"));
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
}

/// Without the note there would be a list that `local` could come back over.
#[tokio::test]
async fn no_list_begins_where_it_cannot_be_noted() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let nowhere = home.path().join("a-file");
    std::fs::write(&nowhere, "").unwrap();
    let ctx = Ctx::new(
        Ok(IdentityConfig::from_json(&json!({ "data_dir": root.path() })).unwrap()),
        ManagerToken::new(Some(MANAGER.into()), None),
        Arc::new(FakeEngine::default()),
        &nowhere,
    )
    .unwrap();
    let manager_token = Some(MANAGER.to_owned());
    let refused = ctx.create_people(&CreatePeopleRequest { manager_token });
    assert_eq!(refused.unwrap_err().code, codes::PEOPLE_UNAVAILABLE);
    assert!(!root.path().join("people.json").exists());
}
