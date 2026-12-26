//! What the person is told after the machine was off (D-83): from when to
//! when, and only the channels that could not hand over what came meanwhile.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use iii_activity::channel::{
    ChannelManifest, DeliverRequest, DeliverResponse, PairRequest, PairSender, WithdrawRequest,
    WithdrawResponse,
};
use iii_sdk::{Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};

const MINUTE: i64 = 60_000;

/// A linked channel whose `status` answers what `says` holds.
async fn channel(engine: &Engine, id: &str, label: &str) -> (Arc<IIIClient>, Arc<Mutex<Value>>) {
    let client = connect(&engine.url, &format!("{id}-fake")).await;
    let says = Arc::new(Mutex::new(json!({ "ready": true, "read_since": 0 })));
    let answer = says.clone();
    client.register_function(
        format!("{id}::attention::status"),
        RegisterFunction::new(move |_: Value| Ok::<_, Error>(answer.lock().unwrap().clone())),
    );
    let mut manifest = ChannelManifest::new(id, label, "dm");
    manifest.status = Some(format!("{id}::attention::status"));
    iii_activity::channel::register(
        &client,
        &manifest,
        |_: DeliverRequest| async {
            Ok::<_, Error>(DeliverResponse {
                delivered: true,
                reason: None,
            })
        },
        |_: WithdrawRequest| async { Ok::<_, Error>(WithdrawResponse {}) },
    );
    (client, says)
}

async fn pair(client: &IIIClient, id: &str) {
    let request = PairRequest {
        by: None,
        text: None,
        channel: id.into(),
        sender: PairSender {
            id: "ada".into(),
            label: Some("Ada".into()),
        },
    };
    until(15, || async {
        let answer = iii_activity::channel::pair(client, &request).await;
        answer.is_ok_and(|a| a.paired).then_some(())
    })
    .await
    .expect("the channel is linked");
}

async fn notices(person: &IIIClient) -> Vec<Value> {
    let listed = call(person, "control-plane::attention::list", json!({}))
        .await
        .unwrap();
    let items = listed["items"].as_array().cloned().unwrap_or_default();
    items
        .into_iter()
        .filter(|i| i["title"].as_str().is_some_and(|t| t.contains("was off")))
        .collect()
}

struct Machine {
    data: tempfile::TempDir,
    plane: ControlPlane,
    person: Arc<IIIClient>,
}

impl Machine {
    /// Turns it off, moves the clock of what it wrote back, turns it on.
    async fn was_off(&mut self, minutes_ago: i64, for_minutes: i64) {
        self.plane.kill();
        let now = iii_activity::now_ms();
        self.write("alive_at", &(now - for_minutes * MINUTE).to_string());
        self.start().await;
        // It noticed; the channels had time to connect since.
        self.plane.kill();
        let db = self.db();
        let noted: Option<String> = db
            .query_row(
                "SELECT value FROM settings WHERE key = 'off_periods'",
                [],
                |r| r.get(0),
            )
            .ok();
        if let Some(noted) = noted {
            let mut periods: Vec<Value> = serde_json::from_str(&noted).unwrap();
            if let Some(last) = periods.last_mut() {
                for edge in ["from", "to"] {
                    last[edge] = json!(last[edge].as_i64().unwrap() - minutes_ago * MINUTE);
                }
            }
            drop(db);
            self.write("off_periods", &json!(periods).to_string());
        }
        self.start().await;
    }

    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.data.path().join("control-plane.db")).unwrap()
    }

    fn write(&self, key: &str, value: &str) {
        let db = self.db();
        db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )
        .unwrap();
        db.execute("UPDATE channel_bindings SET paired_at = 1", [])
            .unwrap();
    }

    async fn start(&mut self) {
        self.plane.restart();
        wait_ready(&self.person).await;
    }
}

#[tokio::test]
async fn after_a_time_off_the_person_is_told_which_channels_to_check() {
    let Some(engine) = Engine::start_configured() else {
        return;
    };
    let (slack, slack_says) = channel(&engine, "slack", "Slack").await;
    let (email, email_says) = channel(&engine, "email", "Email").await;
    let (telegram, _) = channel(&engine, "telegram", "Telegram").await;
    let data = tempfile::tempdir().unwrap();
    let plane = ControlPlane::start(&engine.url, data.path());
    let person = connect(&engine.url, "person").await;
    wait_ready(&person).await;
    for (client, id) in [
        (&slack, "slack"),
        (&email, "email"),
        (&telegram, "telegram"),
    ] {
        pair(client, id).await;
    }
    let mut machine = Machine {
        data,
        plane,
        person,
    };

    // Every channel handed over what came: there is nothing to say.
    machine.was_off(5, 5).await;
    assert_eq!(notices(&machine.person).await, Vec::<Value>::new());

    // Slack cannot read what it missed, and email is not back.
    *slack_says.lock().unwrap() = json!({ "ready": true });
    *email_says.lock().unwrap() = json!({ "ready": false });
    machine.was_off(5, 7).await;
    let told = until(15, || async {
        let found = notices(&machine.person).await;
        (!found.is_empty()).then_some(found)
    })
    .await
    .expect("the person is told");
    assert_eq!(told.len(), 1, "{told:?}");
    let title = told[0]["title"].as_str().unwrap();
    assert!(
        title.contains(" was off from ")
            && title.ends_with(". Check Email and Slack for messages from then."),
        "{title}"
    );
    assert_eq!(told[0]["waits"], true, "it is in Needs you");
    assert_eq!(told[0]["subject"]["type"], "machine");
    assert_eq!(told[0]["actions"][0]["label"], "Got it");

    // Got it: it is not said again.
    call(
        &machine.person,
        "control-plane::attention::respond",
        json!({ "item_id": told[0]["id"], "action_id": "dismiss" }),
    )
    .await
    .unwrap();
    machine.start().await;
    assert_eq!(notices(&machine.person).await, Vec::<Value>::new());

    // A channel that hands it over later takes the notice back.
    machine.was_off(5, 9).await;
    assert_eq!(notices(&machine.person).await.len(), 1);
    *slack_says.lock().unwrap() = json!({ "ready": true, "read_since": 0 });
    *email_says.lock().unwrap() = json!({ "ready": true, "read_since": 0 });
    machine.start().await;
    assert_eq!(notices(&machine.person).await, Vec::<Value>::new());
}
