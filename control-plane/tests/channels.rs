//! "Needs you" in the channels against a live engine (company view §1.7): the
//! pairing, the closed item a channel receives, delivery and withdrawal, and
//! every refusal of `channels::reply`, with a stand-in channel worker that
//! registers `<c>::attention::deliver` and `withdraw` like the real ones.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use iii_activity::channel::{
    ChannelManifest, ChannelReply, ChannelWindow, ConnectRequest, ConnectResponse, DeliverRequest,
    DeliverResponse, PairRequest, PairSender, PairedBy, ReplyInput, ReplySender, StatusResponse,
    WithdrawRequest, WithdrawResponse,
};
use iii_activity::{
    ActivityRecord, AttentionAction, AttentionInput, AttentionRecord, AttentionSeverity,
    AttentionState, ExecutionContext, Handlers, KindManifest, ProviderManifest, ProviderRuntime,
    RespondRequest, RespondResponse, SnapshotPage, with_context,
};
use iii_sdk::{Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};

const SENTINEL: &str = "SENTINEL-do-not-leak";

/// What a stand-in channel worker saw, and how it answers `deliver`.
#[derive(Default)]
struct Channel {
    delivered: Vec<DeliverRequest>,
    withdrawn: Vec<WithdrawRequest>,
    /// `ok`, `fail` or `thread` (it says `already_in_thread`).
    mode: String,
    /// What `status` answers: `ready`, `not_ready` or `fail`.
    status: String,
    /// What it was told of the person's Connect and Disconnect.
    connected: Vec<bool>,
}

struct World {
    _engine: Engine,
    _plane: ControlPlane,
    data: tempfile::TempDir,
    person: Arc<IIIClient>,
    intruder: Arc<IIIClient>,
    slack: Arc<IIIClient>,
    email: Arc<IIIClient>,
    slack_seen: Arc<Mutex<Channel>>,
    email_seen: Arc<Mutex<Channel>>,
    runtime: ProviderRuntime,
    held: Arc<Mutex<Vec<ActivityRecord>>>,
    items: Arc<Mutex<Vec<AttentionRecord>>>,
    responds: Arc<Mutex<Vec<RespondRequest>>>,
    _provider: Arc<IIIClient>,
}

async fn channel_worker(
    engine: &Engine,
    name: &'static str,
    pairing: &str,
    with_status: bool,
) -> (Arc<IIIClient>, Arc<Mutex<Channel>>) {
    let client = connect(&engine.url, &format!("{name}-fake")).await;
    let seen: Arc<Mutex<Channel>> = Arc::new(Mutex::new(Channel {
        mode: "ok".into(),
        status: "ready".into(),
        ..Channel::default()
    }));
    let (on_deliver, on_withdraw) = (seen.clone(), seen.clone());
    let mut manifest = ChannelManifest::new(name, name, pairing);
    manifest.connect = Some(format!("{name}::attention::connect"));
    let on_connect = seen.clone();
    let worker = client.clone();
    let config = (pairing == "config").then(|| format!("the {name} address"));
    iii_activity::channel::register_connect(&client, &manifest, move |request: ConnectRequest| {
        on_connect.lock().unwrap().connected.push(request.connected);
        let (worker, address, channel) = (worker.clone(), config.clone(), name);
        async move {
            if let Some(address) = address.filter(|_| request.connected) {
                say_where(&worker, channel, &address, Some(PairedBy::Request)).await;
            }
            Ok(ConnectResponse {})
        }
    });
    if with_status {
        manifest.status = Some(format!("{name}::attention::status"));
        let on_status = seen.clone();
        iii_activity::channel::register_status(&client, &manifest, move |_| {
            let status = on_status.lock().unwrap().status.clone();
            async move {
                match status.as_str() {
                    "fail" => Err(Error::Handler("down".into())),
                    "not_ready" => Ok(StatusResponse {
                        ready: false,
                        ..StatusResponse::default()
                    }),
                    _ => Ok(StatusResponse {
                        ready: true,
                        account: Some("Acme".into()),
                        window: Some(ChannelWindow {
                            open: true,
                            until: Some(9),
                        }),
                        ..StatusResponse::default()
                    }),
                }
            }
        });
    }
    iii_activity::channel::register(
        &client,
        &manifest,
        move |request: DeliverRequest| {
            let mode = {
                let mut seen = on_deliver.lock().unwrap();
                seen.delivered.push(request);
                seen.mode.clone()
            };
            async move {
                match mode.as_str() {
                    "fail" => Err(Error::Handler("the platform said no".into())),
                    "thread" => Ok(DeliverResponse {
                        delivered: false,
                        reason: Some("already_in_thread".into()),
                    }),
                    _ => Ok(DeliverResponse {
                        delivered: true,
                        reason: None,
                    }),
                }
            }
        },
        move |request: WithdrawRequest| {
            on_withdraw.lock().unwrap().withdrawn.push(request);
            async { Ok::<_, Error>(WithdrawResponse {}) }
        },
    );
    (client, seen)
}

async fn say_where(worker: &IIIClient, channel: &str, who: &str, by: Option<PairedBy>) -> bool {
    let request = PairRequest {
        channel: channel.into(),
        sender: PairSender {
            id: who.into(),
            label: Some(format!("@{who}")),
        },
        by,
    };
    iii_activity::channel::pair(worker, &request)
        .await
        .unwrap()
        .paired
}

async fn world() -> Option<World> {
    let engine = Engine::start_configured()?;
    let harness = connect(&engine.url, "harness-fake").await;
    harness.register_function(
        "harness::projects::list",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "projects": [
                { "id": "p1", "name": "My-App", "folders": ["/work/app"] },
            ]}))
        }),
    );
    let provider = connect(&engine.url, "shell-worker").await;
    let held: Arc<Mutex<Vec<ActivityRecord>>> = Arc::default();
    let items: Arc<Mutex<Vec<AttentionRecord>>> = Arc::default();
    let responds: Arc<Mutex<Vec<RespondRequest>>> = Arc::default();
    let (snapshot, snapshot_items, on_respond) = (held.clone(), items.clone(), responds.clone());
    let manifest = ProviderManifest::new("shell", "1.0.0")
        .kind(KindManifest::new("shell.job", "Shell job"))
        .kind(KindManifest::new("terminal.agent", "Terminal agent"))
        .kind(KindManifest::new("agent.session", "Agent session"));
    let handlers = Handlers::new(move |_| {
        let activities = snapshot.lock().unwrap().clone();
        let attention = snapshot_items.lock().unwrap().clone();
        async move {
            Ok::<_, Error>(SnapshotPage {
                activities,
                attention,
                cursor: None,
            })
        }
    })
    .respond(move |request: RespondRequest| {
        // Like the harness, it takes an answer as text, and not this one.
        let takes = request.input != Some(json!("not that"));
        on_respond.lock().unwrap().push(request);
        async move {
            Ok::<_, Error>(if takes {
                RespondResponse::completed()
            } else {
                RespondResponse::refused("missing_answer", "That is not an answer.")
            })
        }
    });
    let runtime = ProviderRuntime::register(&provider, manifest, handlers);
    let (slack, slack_seen) = channel_worker(&engine, "slack", "dm", true).await;
    let (email, email_seen) = channel_worker(&engine, "email", "config", false).await;
    let data = tempfile::tempdir().unwrap();
    let plane = ControlPlane::start(&engine.url, data.path());
    let person = connect(&engine.url, "person").await;
    let intruder = connect(&engine.url, "intruder").await;
    wait_ready(&person).await;
    std::mem::forget(harness);
    Some(World {
        _engine: engine,
        _plane: plane,
        data,
        person,
        intruder,
        slack,
        email,
        slack_seen,
        email_seen,
        runtime,
        held,
        items,
        responds,
        _provider: provider,
    })
}

fn job(external: &str, started_from: Option<&str>) -> ActivityRecord {
    let mut record = ActivityRecord::new("default", "shell", "shell.job", external, SENTINEL);
    record.label = "Shell job".into();
    record.context.project_id = Some("p1".into());
    record.context.started_from = started_from.map(str::to_owned);
    record
}

fn action(id: &str, input: Option<AttentionInput>) -> AttentionAction {
    AttentionAction {
        id: id.into(),
        label: SENTINEL.into(),
        style: None,
        input,
        open: None,
    }
}

fn item(id: &str, kind: &str, activity: &str) -> AttentionRecord {
    let actions = match kind {
        "approval" => vec![action("approve", None), action("deny", None)],
        "question" => vec![
            action(
                "reply",
                Some(AttentionInput {
                    kind: "choice".into(),
                    options: vec!["main".into(), "dev".into()],
                    multiple: false,
                }),
            ),
            action("dismiss", None),
        ],
        _ => vec![action("dismiss", None)],
    };
    AttentionRecord {
        id: format!("default:shell:attention:{id}"),
        activity_id: Some(format!("default:shell:shell.job:{activity}")),
        project_id: Some("p1".into()),
        source: "shell".into(),
        kind: kind.into(),
        severity: AttentionSeverity::Warning,
        title: SENTINEL.into(),
        description: if kind == "question" {
            "Which branch?".into()
        } else {
            SENTINEL.into()
        },
        subject: (kind == "approval").then(|| iii_activity::AttentionSubject {
            kind: "function_id".into(),
            value: "github::pr::create".into(),
            words: Some(SENTINEL.into()),
            words_cut: false,
        }),
        actions,
        state: AttentionState::Open,
        created_at: 1,
        resolved_at: None,
        resolved_by: None,
    }
}

impl World {
    async fn put(&self, record: ActivityRecord) {
        {
            let mut list = self.held.lock().unwrap();
            list.retain(|r| r.id != record.id);
            list.push(record.clone());
        }
        self.runtime.emit_upsert(record).await;
    }

    async fn raise(&self, record: AttentionRecord) {
        {
            let mut list = self.items.lock().unwrap();
            list.retain(|r| r.id != record.id);
            list.push(record.clone());
        }
        self.runtime.emit_attention_set(record).await;
    }

    async fn set(&self, channel: &str, change: Value) -> Result<Value, Error> {
        let mut request = change;
        request["channel"] = json!(channel);
        call(&self.person, "control-plane::channels::set", request).await
    }

    async fn pair(&self, channel: &str, who: &str) {
        let client = if channel == "slack" {
            &self.slack
        } else {
            &self.email
        };
        assert!(say_where(client, channel, who, None).await);
    }

    /// Waits until the channel was delivered `count` items.
    async fn delivered(&self, channel: &str, count: usize) -> Vec<DeliverRequest> {
        let seen = if channel == "slack" {
            &self.slack_seen
        } else {
            &self.email_seen
        };
        until(15, || async {
            let list = seen.lock().unwrap().delivered.clone();
            (list.len() >= count).then_some(list)
        })
        .await
        .unwrap_or_else(|| panic!("{channel} was not delivered {count} items"))
    }

    async fn reply(
        &self,
        channel: &str,
        item_ref: &str,
        action: &str,
        input: Option<ReplyInput>,
        sender: &str,
        verified: bool,
    ) -> Value {
        let client = if channel == "slack" {
            &self.slack
        } else {
            &self.email
        };
        let answer = iii_activity::channel::reply(
            client,
            &ChannelReply {
                channel: channel.into(),
                item_ref: item_ref.into(),
                action_id: action.into(),
                input,
                sender: ReplySender {
                    id: sender.into(),
                    verified,
                    label: Some(format!("@{sender}")),
                },
            },
        )
        .await
        .unwrap();
        serde_json::to_value(answer).unwrap()
    }

    async fn item(&self, id: &str) -> Value {
        call(
            &self.person,
            "control-plane::attention::get",
            json!({ "item_id": format!("default:shell:attention:{id}") }),
        )
        .await
        .unwrap()
    }

    fn dump(&self) -> String {
        let conn = rusqlite::Connection::open(self.data.path().join("control-plane.db")).unwrap();
        conn.query_row(
            "SELECT COALESCE((SELECT group_concat(item_id || channel || item_ref || state || COALESCE(error,''), '|') FROM channel_deliveries), '')
                 || COALESCE((SELECT group_concat(channel || sender_id || COALESCE(label,''), '|') FROM channel_bindings), '')",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }
}

fn forbidden(error: &Error) -> bool {
    error.to_string().to_lowercase().contains("forbidden")
}

fn reason(answer: &Value) -> &str {
    answer["reason"].as_str().unwrap_or("")
}

#[tokio::test]
async fn a_channels_own_worker_says_where_it_sends_and_the_newest_wins() {
    let Some(w) = world().await else { return };
    let listed = call(&w.person, "control-plane::channels::list", json!({}))
        .await
        .unwrap();
    let slack = row(&listed, "slack").clone();
    assert_eq!(slack["found"], true);
    assert_eq!(slack["enabled"], false, "a channel starts off");
    assert!(slack.get("level").is_none(), "{slack}");
    assert_eq!(slack["kinds"], json!(["approval", "question"]));
    assert!(slack["sends_to"].is_null());

    let request = |who: &str| json!({ "channel": "slack", "sender": { "id": who, "label": format!("@{who}") } });
    // Another worker, and the other channel's worker, are refused outright.
    let error = call(&w.intruder, "control-plane::channels::pair", request("U1"))
        .await
        .unwrap_err();
    assert!(forbidden(&error), "{error}");
    let error = call(&w.email, "control-plane::channels::pair", request("U1"))
        .await
        .unwrap_err();
    assert!(forbidden(&error), "{error}");
    // Codes are gone with their function.
    assert!(
        call(
            &w.person,
            "control-plane::channels::pair_start",
            json!({ "channel": "slack" })
        )
        .await
        .is_err()
    );

    let paired = call(&w.slack, "control-plane::channels::pair", request("U1"))
        .await
        .unwrap();
    assert_eq!(paired["paired"], true);
    assert!(
        paired["machine_name"]
            .as_str()
            .is_some_and(|n| !n.is_empty()),
        "the machine's name comes back for the confirmation"
    );
    w.pair("slack", "C2").await;
    let listed = call(&w.person, "control-plane::channels::list", json!({}))
        .await
        .unwrap();
    assert_eq!(
        row(&listed, "slack")["sends_to"]["label"],
        "@C2",
        "the newest wins"
    );
    // Disconnecting forgets where it sends.
    let gone = call(
        &w.person,
        "control-plane::channels::unpair",
        json!({ "channel": "slack" }),
    )
    .await
    .unwrap();
    assert_eq!(gone["unpaired"], true);
    assert!(w.dump().is_empty(), "{}", w.dump());
}

/// D-82: the worker hears of a Disconnect at once, and what its configuration
/// says does not undo it.
#[tokio::test]
async fn a_disconnect_reaches_the_worker_and_holds_until_somebody_connects_it_again() {
    let Some(w) = world().await else { return };
    let ask = |function: &'static str, channel: &'static str| {
        let person = &w.person;
        async move {
            let function = format!("control-plane::channels::{function}");
            call(person, &function, json!({ "channel": channel })).await
        }
    };
    let sends_to = |channel: &'static str| {
        let person = &w.person;
        async move {
            let listed = call(person, "control-plane::channels::list", json!({}))
                .await
                .unwrap();
            row(&listed, channel)["sends_to"]["label"].clone()
        }
    };

    // A channel that learns where to send from a message.
    assert!(say_where(&w.slack, "slack", "bob", Some(PairedBy::Message)).await);
    ask("unpair", "slack").await.unwrap();
    assert_eq!(w.slack_seen.lock().unwrap().connected, [false]);
    assert!(sends_to("slack").await.is_null());
    let waiting = ask("connect", "slack").await.unwrap();
    assert!(waiting["sends_to"].is_null(), "it waits for a message");
    assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Message)).await);
    assert_eq!(sends_to("slack").await, "@ada");

    // One whose configuration says it: it starts again, and stays disconnected.
    let config = Some(PairedBy::Config);
    assert!(say_where(&w.email, "email", "a@acme.dev", config).await);
    ask("unpair", "email").await.unwrap();
    assert!(!say_where(&w.email, "email", "a@acme.dev", config).await);
    assert!(!say_where(&w.email, "email", "a@acme.dev", None).await);
    assert!(sends_to("email").await.is_null());
    let back = ask("connect", "email").await.unwrap();
    assert_eq!(back["sends_to"]["label"], "@the email address");
    assert_eq!(w.email_seen.lock().unwrap().connected, [false, true]);
    // Connected again, its configuration says where as before.
    assert!(say_where(&w.email, "email", "b@acme.dev", config).await);
    assert_eq!(sends_to("email").await, "@b@acme.dev");

    // A worker that is off hears of it when it is back.
    ask("unpair", "whatsapp").await.unwrap();
    let (_whatsapp, seen) = channel_worker(&w._engine, "whatsapp", "message", false).await;
    for _ in 0..80 {
        if seen.lock().unwrap().connected == [false] {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("the worker that came back was not told");
}

#[tokio::test]
async fn the_person_sets_a_channel_to_known_kinds_and_another_agent_cannot() {
    let Some(w) = world().await else { return };
    let error = w
        .set("slack", json!({ "kinds": ["approval", "chat"] }))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("kinds"), "{error}");
    let error = w
        .set("nothing", json!({ "enabled": true }))
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("not_found") || error.to_string().contains("No channel"),
        "{error}"
    );
    let agent = ExecutionContext {
        session_id: Some("agent-1".into()),
        ..ExecutionContext::default()
    };
    for function in ["set", "list", "unpair", "connect"] {
        let error = with_context(
            &agent,
            call(
                &w.person,
                &format!("control-plane::channels::{function}"),
                json!({ "channel": "slack", "enabled": true }),
            ),
        )
        .await
        .unwrap_err();
        assert!(forbidden(&error), "{function}: {error}");
    }
    let done = w
        .set(
            "slack",
            json!({ "enabled": true, "kinds": ["approval", "failure"] }),
        )
        .await
        .unwrap();
    let row = done["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["channel"] == "slack")
        .unwrap();
    assert_eq!(row["enabled"], true);
    assert_eq!(row["kinds"], json!(["approval", "failure"]));
}

#[tokio::test]
async fn an_item_goes_once_as_a_closed_notice_and_is_taken_back_where_it_closed() {
    let Some(w) = world().await else { return };
    w.put(job("a", None)).await;
    w.set(
        "slack",
        json!({ "enabled": true, "kinds": ["approval", "question", "failure"] }),
    )
    .await
    .unwrap();
    // No destination yet: nothing goes.
    w.raise(item("early", "approval", "a")).await;
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    assert!(w.slack_seen.lock().unwrap().delivered.is_empty());
    w.pair("slack", "U1").await;

    w.raise(item("ap", "approval", "a")).await;
    w.raise(item("q", "question", "a")).await;
    w.raise(item("f", "failure", "a")).await;
    // `info` is not among this channel's kinds.
    let mut other = item("o", "orphan", "a");
    other.severity = AttentionSeverity::Info;
    w.raise(other).await;
    let got = w.delivered("slack", 3).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(
        w.slack_seen.lock().unwrap().delivered.len(),
        3,
        "once each, and no orphan"
    );
    for request in &got {
        assert_eq!(request.to.sender_id, "U1");
        let shown = serde_json::to_string(&request.item).unwrap();
        assert!(!shown.contains(SENTINEL), "{shown}");
        assert_eq!(request.item.who, "Shell job");
        assert_eq!(request.item.project.as_deref(), Some("My-App"));
        assert!(request.item.item_ref.starts_with("r_"));
    }
    let by_kind = |kind: &str| {
        got.iter()
            .find(|r| r.item.kind == kind)
            .unwrap()
            .item
            .clone()
    };
    let approval = by_kind("approval");
    assert_eq!(approval.function_id.as_deref(), Some("github::pr::create"));
    assert_eq!(
        approval
            .actions
            .iter()
            .map(|a| a.id.as_str())
            .collect::<Vec<_>>(),
        ["approve", "deny"]
    );
    let question = by_kind("question");
    let asked = question
        .question
        .as_ref()
        .expect("a question goes with its text");
    assert_eq!(asked.text, "Which branch?");
    assert_eq!(asked.options, ["main", "dev"]);
    assert_eq!(
        question
            .actions
            .iter()
            .map(|a| a.id.as_str())
            .collect::<Vec<_>>(),
        ["answer", "dismiss"]
    );
    assert!(by_kind("failure").actions.is_empty());

    // What is stored of the deliveries holds none of the item's words.
    let stored = w.dump();
    assert!(
        !stored.contains(SENTINEL) && !stored.contains("Which branch"),
        "{stored}"
    );
    let shown = w.item("ap").await;
    assert_eq!(shown["deliveries"][0]["channel"], "slack");
    assert_eq!(shown["deliveries"][0]["state"], "sent");

    // The person answers it in the Console: the channel is told where.
    let mut closed = item("ap", "approval", "a");
    closed.state = AttentionState::Resolved;
    closed.resolved_at = Some(2);
    closed.resolved_by =
        Some(json!({ "origin": "local", "actor": { "type": "user", "id": "local" } }));
    w.raise(closed).await;
    let withdrawn = until(15, || async {
        let list = w.slack_seen.lock().unwrap().withdrawn.clone();
        (!list.is_empty()).then_some(list)
    })
    .await
    .expect("the channel was told the item closed");
    assert_eq!(withdrawn[0].item_ref, approval.item_ref);
    assert_eq!(withdrawn[0].outcome, "approved");
    assert_eq!(withdrawn[0].resolved_in, "console");
    assert_eq!(w.item("ap").await["deliveries"][0]["state"], "withdrawn");

    // iii cloud's answer is `iii_cloud`; what closed on its own is `closed`.
    let mut by_cloud = item("f", "failure", "a");
    by_cloud.state = AttentionState::Dismissed;
    by_cloud.resolved_by = Some(json!({ "origin": "cloud", "actor": { "type": "cloud_user" } }));
    w.raise(by_cloud).await;
    let mut alone = item("q", "question", "a");
    alone.state = AttentionState::Resolved;
    w.raise(alone).await;
    let both = until(15, || async {
        let list = w.slack_seen.lock().unwrap().withdrawn.clone();
        (list.len() >= 3).then_some(list)
    })
    .await
    .expect("both were withdrawn");
    let of = |item_ref: &str| {
        both.iter()
            .find(|r| r.item_ref == item_ref)
            .unwrap()
            .clone()
    };
    assert_eq!(of(&by_kind("failure").item_ref).resolved_in, "iii_cloud");
    assert_eq!(of(&question.item_ref).outcome, "closed");
}

#[tokio::test]
async fn a_failed_delivery_is_recorded_and_tried_again_only_when_the_item_changes() {
    let Some(w) = world().await else { return };
    w.put(job("a", None)).await;
    w.set("slack", json!({ "enabled": true })).await.unwrap();
    w.pair("slack", "U1").await;
    w.slack_seen.lock().unwrap().mode = "fail".into();
    w.raise(item("ap", "approval", "a")).await;
    w.delivered("slack", 1).await;
    let failed = until(10, || async {
        let item = w.item("ap").await;
        (item["deliveries"][0]["state"] == "failed").then_some(item)
    })
    .await
    .expect("the failure is recorded");
    assert_eq!(failed["deliveries"][0]["channel"], "slack");
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert_eq!(w.slack_seen.lock().unwrap().delivered.len(), 1, "no loop");
    // The next change of the item tries again, with a fresh reference.
    w.slack_seen.lock().unwrap().mode = "ok".into();
    w.raise(item("ap", "approval", "a")).await;
    let got = w.delivered("slack", 2).await;
    assert_ne!(got[0].item.item_ref, got[1].item.item_ref);
    until(10, || async {
        (w.item("ap").await["deliveries"][0]["state"] == "sent").then_some(())
    })
    .await
    .expect("sent after the retry");
}

#[tokio::test]
async fn the_thread_that_opened_the_work_carries_its_own_items() {
    let Some(w) = world().await else { return };
    w.put(job("from-slack", Some("slack"))).await;
    w.put(job("plain", None)).await;
    for channel in ["slack", "email"] {
        w.set(channel, json!({ "enabled": true })).await.unwrap();
        w.pair(channel, "U1").await;
    }
    w.raise(item("t", "approval", "from-slack")).await;
    w.delivered("email", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        w.slack_seen.lock().unwrap().delivered.is_empty(),
        "slack's own thread gets it"
    );
    w.raise(item("p", "approval", "plain")).await;
    w.delivered("slack", 1).await;
    // A worker that decides it by itself: nothing is recorded as delivered.
    w.slack_seen.lock().unwrap().mode = "thread".into();
    w.raise(item("again", "approval", "plain")).await;
    w.delivered("slack", 2).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let again = w.item("again").await;
    let slack_rows = again["deliveries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["channel"] == "slack")
        .count();
    assert_eq!(slack_rows, 0, "{again}");
}

#[tokio::test]
async fn anybody_in_the_channel_answers_an_item_it_was_sent_and_only_what_fits() {
    let Some(w) = world().await else { return };
    w.put(job("a", None)).await;
    let answer = ReplyInput {
        option: Some("dev".into()),
        option_index: None,
        text: None,
    };
    // 1. Only the channel's own worker.
    let error = call(
        &w.intruder,
        "control-plane::channels::reply",
        json!({ "channel": "slack", "item_ref": "r_x", "action_id": "approve", "sender": { "id": "U1", "verified": true } }),
    )
    .await
    .unwrap_err();
    assert!(forbidden(&error), "{error}");
    let error = call(
        &w.email,
        "control-plane::channels::reply",
        json!({ "channel": "slack", "item_ref": "r_x", "action_id": "approve", "sender": { "id": "U1", "verified": true } }),
    )
    .await
    .unwrap_err();
    assert!(forbidden(&error), "{error}");
    w.set(
        "slack",
        json!({ "enabled": true, "kinds": ["approval", "question", "failure"] }),
    )
    .await
    .unwrap();
    w.pair("slack", "U1").await;
    w.set("email", json!({ "enabled": true })).await.unwrap();
    w.pair("email", "ana@example.com").await;
    // 2. The item exists and is open.
    let unknown = w.reply("slack", "r_x", "approve", None, "U1", true).await;
    assert_eq!(reason(&unknown), "unknown_item");
    w.raise(item("ap", "approval", "a")).await;
    w.raise(item("q", "question", "a")).await;
    w.raise(item("f", "failure", "a")).await;
    let got = w.delivered("slack", 3).await;
    let item_ref = |kind: &str| {
        got.iter()
            .find(|r| r.item.kind == kind)
            .unwrap()
            .item
            .item_ref
            .clone()
    };
    // 3. The action fits the kind.
    for (kind, action) in [
        ("approval", "answer"),
        ("approval", "dismiss"),
        ("approval", "stop"),
        ("failure", "approve"),
        ("failure", "dismiss"),
        ("failure", "restart"),
    ] {
        let refused = w
            .reply(
                "slack",
                &item_ref(kind),
                action,
                Some(answer.clone()),
                "U1",
                true,
            )
            .await;
        assert_eq!(refused["result"], "refused", "{kind} {action}");
        assert_eq!(reason(&refused), "action_not_allowed", "{kind} {action}");
    }
    assert!(
        w.responds.lock().unwrap().is_empty(),
        "nothing reached the provider"
    );
    // The same ref on another channel is not an item of that channel.
    let other = w
        .reply(
            "email",
            &item_ref("approval"),
            "approve",
            None,
            "ana@example.com",
            true,
        )
        .await;
    assert_eq!(reason(&other), "unknown_item");

    // Anybody in the channel answers, verified or not; the record names who.
    let applied = w
        .reply("slack", &item_ref("approval"), "deny", None, "U2", false)
        .await;
    assert_eq!(applied["result"], "applied", "{applied}");
    {
        let responds = w.responds.lock().unwrap();
        assert_eq!(responds.len(), 1);
        assert_eq!(responds[0].action_id, "deny");
        let by = serde_json::to_value(&responds[0].by).unwrap();
        assert_eq!(by["origin"], "channel");
        assert_eq!(by["actor"]["id"], "slack");
        assert_eq!(by["actor"]["type"], "user");
        assert_eq!(by["actor"]["person"], "@U2");
    }
    // The worker did it: the item closes at once, signed by who answered and where,
    // without waiting for the worker's own clear (which carries nobody).
    let denied = w.item("ap").await;
    assert_eq!(denied["state"], "dismissed", "{denied}");
    assert_eq!(denied["resolved_by"]["channel"], "slack", "{denied}");

    // A question is answered with an option it offers.
    w.raise(item("q2", "question", "a")).await;
    let got = w.delivered("slack", 4).await;
    let asked = got.last().unwrap().item.clone();
    let question = asked
        .question
        .clone()
        .expect("a question goes with its text");
    assert_eq!(question.text, "Which branch?");
    assert_eq!(question.options, ["main", "dev"]);
    assert_eq!(
        asked
            .actions
            .iter()
            .map(|a| a.id.as_str())
            .collect::<Vec<_>>(),
        ["answer", "dismiss"]
    );
    for bad in [
        None,
        Some(ReplyInput::default()),
        Some(ReplyInput {
            option: Some("not-offered".into()),
            option_index: None,
            text: None,
        }),
    ] {
        let refused = w
            .reply("slack", &asked.item_ref, "answer", bad, "U1", true)
            .await;
        assert_eq!(reason(&refused), "invalid_input");
    }
    // The worker refuses the answer: the channel hears so, the item stays open.
    let not_taken = w
        .reply(
            "slack",
            &asked.item_ref,
            "answer",
            Some(ReplyInput {
                option: None,
                option_index: None,
                text: Some("not that".into()),
            }),
            "U1",
            true,
        )
        .await;
    assert_eq!(reason(&not_taken), "missing_answer", "{not_taken}");
    assert_eq!(w.item("q2").await["state"], "open");
    let applied = w
        .reply("slack", &asked.item_ref, "answer", Some(answer), "U1", true)
        .await;
    assert_eq!(applied["result"], "applied", "{applied}");
    {
        let responds = w.responds.lock().unwrap();
        let last = responds.last().unwrap();
        assert_eq!(
            last.action_id, "reply",
            "the item's own action that takes the answer"
        );
        // The option's label, as the Console sends it; the harness takes no other form.
        assert_eq!(last.input, Some(json!("dev")));
    }
    // The provider reports it closed by the channel: the item says which, the channel is told.
    let mut closed = item("q2", "question", "a");
    closed.state = AttentionState::Resolved;
    closed.resolved_by =
        Some(json!({ "origin": "channel", "actor": { "type": "user", "id": "slack" } }));
    w.raise(closed).await;
    let shown = until(10, || async {
        let shown = w.item("q2").await;
        (shown["state"] == "resolved").then_some(shown)
    })
    .await
    .unwrap();
    assert_eq!(shown["resolved_by"]["channel"], "slack");
    let told = until(10, || async {
        let list = w.slack_seen.lock().unwrap().withdrawn.clone();
        list.into_iter().find(|r| r.item_ref == asked.item_ref)
    })
    .await
    .expect("withdrawn");
    assert_eq!(
        (told.outcome.as_str(), told.resolved_in.as_str()),
        ("answered", "slack")
    );
    // A closed item is not answered again.
    let late = w
        .reply(
            "slack",
            &asked.item_ref,
            "answer",
            Some(ReplyInput {
                option: Some("main".into()),
                option_index: None,
                text: None,
            }),
            "U1",
            true,
        )
        .await;
    assert_eq!(
        reason(&late),
        "item_closed",
        "this machine sent it and it closed: the channel says so"
    );
    // A ref this machine never sent (another machine's, on a shared app) is unknown.
    let elsewhere = w
        .reply("slack", "r_of_another_machine", "approve", None, "U1", true)
        .await;
    assert_eq!(reason(&elsewhere), "unknown_item");
}

fn row<'a>(listed: &'a Value, channel: &str) -> &'a Value {
    listed["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["channel"] == channel)
        .unwrap()
}

#[tokio::test]
async fn a_terminal_wait_names_its_agent_and_nothing_else_needing_action_goes() {
    let Some(w) = world().await else { return };
    let mut terminal = ActivityRecord::new("default", "shell", "terminal.agent", "t1", SENTINEL);
    terminal.attributes.insert("agent".into(), json!("codex"));
    terminal.context.project_id = Some("p1".into());
    w.put(terminal).await;
    let mut unknown = ActivityRecord::new("default", "shell", "terminal.agent", "t2", SENTINEL);
    unknown.attributes.insert("agent".into(), json!("mystery"));
    w.put(unknown).await;
    w.put(job("a", None)).await;
    let mut parent = ActivityRecord::new("default", "shell", "agent.session", "s1", SENTINEL);
    parent.context.project_id = Some("p1".into());
    w.put(parent).await;
    let mut child = ActivityRecord::new("default", "shell", "agent.session", "s2", SENTINEL);
    child.parent_id = Some("default:shell:agent.session:s1".into());
    child.context.project_id = Some("p1".into());
    w.put(child).await;
    w.set(
        "slack",
        json!({ "enabled": true, "kinds": ["terminal_wait", "failure"] }),
    )
    .await
    .unwrap();
    w.pair("slack", "U1").await;
    let mut waiting = item("w1", "action_required", "t1");
    waiting.activity_id = Some("default:shell:terminal.agent:t1".into());
    w.raise(waiting).await;
    // `action_required` of anything else never goes, whatever the person marked.
    w.raise(item("w2", "action_required", "a")).await;
    let mut other = item("w3", "action_required", "t2");
    other.activity_id = Some("default:shell:terminal.agent:t2".into());
    w.raise(other).await;
    let mut sub = item("w4", "failure", "s2");
    sub.activity_id = Some("default:shell:agent.session:s2".into());
    w.raise(sub).await;
    let mut top = item("w5", "failure", "s1");
    top.activity_id = Some("default:shell:agent.session:s1".into());
    w.raise(top).await;
    let got = w.delivered("slack", 4).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(w.slack_seen.lock().unwrap().delivered.len(), 4);
    let who = |kind: &str, who: &str| {
        got.iter()
            .any(|r| r.item.kind == kind && r.item.who == who && r.item.actions.is_empty())
    };
    assert!(who("terminal_wait", "Codex"));
    assert!(
        who("terminal_wait", "Terminal agent"),
        "an unknown agent keeps the kind's label"
    );
    assert!(who("failure", "Subagent"));
    assert!(who("failure", "Agent session"));
    assert!(
        w.item("w2").await["deliveries"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_channel_approves_denies_and_answers_a_terminal_agent_but_never_opens_its_pane() {
    let Some(w) = world().await else { return };
    let mut terminal = ActivityRecord::new("default", "shell", "terminal.agent", "t1", SENTINEL);
    terminal.attributes.insert("agent".into(), json!("claude"));
    terminal.context.project_id = Some("p1".into());
    w.put(terminal).await;
    w.set(
        "slack",
        json!({ "enabled": true, "kinds": ["terminal_wait"] }),
    )
    .await
    .unwrap();
    w.pair("slack", "U1").await;
    let wait = |id: &str| {
        let mut wait = item(id, "action_required", "t1");
        wait.activity_id = Some("default:shell:terminal.agent:t1".into());
        wait.actions = ["approve", "deny", "answer", "open_pane"]
            .into_iter()
            .map(|a| action(a, None))
            .collect();
        wait
    };
    w.raise(wait("w1")).await;
    w.raise(wait("w2")).await;
    let got = w.delivered("slack", 2).await;
    for request in &got {
        let ids: Vec<&str> = request.item.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["approve", "deny", "answer"]);
        assert_eq!(request.item.who, "Claude Code");
        assert!(request.item.question.is_none());
    }
    let ref_of = |n: usize| got[n].item.item_ref.clone();
    // Anybody in the channel answers; the pane is the provider's to touch.
    let approved = w
        .reply("slack", &ref_of(0), "approve", None, "U7", false)
        .await;
    assert_eq!(approved["result"], "applied", "{approved}");
    let open = w
        .reply("slack", &ref_of(1), "open_pane", None, "U7", false)
        .await;
    assert_eq!(reason(&open), "action_not_allowed");
    let empty = w
        .reply(
            "slack",
            &ref_of(1),
            "answer",
            Some(ReplyInput::default()),
            "U7",
            false,
        )
        .await;
    assert_eq!(reason(&empty), "invalid_input");
    let answered = w
        .reply(
            "slack",
            &ref_of(1),
            "answer",
            Some(ReplyInput {
                text: Some("use main".into()),
                ..ReplyInput::default()
            }),
            "U8",
            false,
        )
        .await;
    assert_eq!(answered["result"], "applied", "{answered}");
    let responds = w.responds.lock().unwrap().clone();
    let said: Vec<(&str, Option<&Value>)> = responds
        .iter()
        .map(|r| (r.action_id.as_str(), r.input.as_ref()))
        .collect();
    assert_eq!(
        said,
        [("approve", None), ("answer", Some(&json!("use main")))]
    );
    assert_eq!(responds[1].by.actor.person.as_deref(), Some("@U8"));
}

#[tokio::test]
async fn a_test_goes_only_where_the_channel_sends_and_leaves_no_trace() {
    let Some(w) = world().await else { return };
    let before = call(
        &w.person,
        "control-plane::channels::test",
        json!({ "channel": "slack" }),
    )
    .await
    .unwrap();
    assert_eq!(before["delivered"], false);
    assert_eq!(before["reason"], "not_linked");
    w.pair("slack", "U1").await;
    let sent = call(
        &w.person,
        "control-plane::channels::test",
        json!({ "channel": "slack" }),
    )
    .await
    .unwrap();
    assert_eq!(sent["delivered"], true);
    let got = w.delivered("slack", 1).await;
    assert_eq!(got[0].item.kind, "test");
    assert_eq!(got[0].to.sender_id, "U1");
    assert!(got[0].item.actions.is_empty() && got[0].item.function_id.is_none());
    assert!(!w.dump().contains(&got[0].item.item_ref), "no delivery row");
    let open = call(&w.person, "control-plane::attention::list", json!({}))
        .await
        .unwrap();
    assert_eq!(open["items"], json!([]));
    w.slack_seen.lock().unwrap().mode = "fail".into();
    let failed = call(
        &w.person,
        "control-plane::channels::test",
        json!({ "channel": "slack" }),
    )
    .await
    .unwrap();
    assert_eq!(failed["delivered"], false);
    assert!(failed["reason"].as_str().is_some());
    let agent = ExecutionContext {
        session_id: Some("agent-1".into()),
        ..ExecutionContext::default()
    };
    let error = with_context(
        &agent,
        call(
            &w.person,
            "control-plane::channels::test",
            json!({ "channel": "slack" }),
        ),
    )
    .await
    .unwrap_err();
    assert!(forbidden(&error), "{error}");
}

#[tokio::test]
async fn each_channel_row_has_a_state_and_what_its_worker_says() {
    let Some(w) = world().await else { return };
    let list = || async {
        call(&w.person, "control-plane::channels::list", json!({}))
            .await
            .unwrap()
    };
    let listed = list().await;
    let slack = row(&listed, "slack");
    assert_eq!(slack["state"], "not_linked");
    assert_eq!(slack["account"], "Acme");
    assert_eq!(slack["window"], json!({ "open": true, "until": 9 }));
    assert_eq!(
        row(&listed, "email")["state"],
        "not_linked",
        "no status function: what is known"
    );
    assert!(row(&listed, "email")["account"].is_null());
    w.pair("slack", "U1").await;
    assert_eq!(row(&list().await, "slack")["state"], "off");
    w.set("slack", json!({ "enabled": true })).await.unwrap();
    assert_eq!(row(&list().await, "slack")["state"], "on");
    w.put(job("a", None)).await;
    w.slack_seen.lock().unwrap().mode = "fail".into();
    w.raise(item("ap", "approval", "a")).await;
    until(10, || async {
        (row(&list().await, "slack")["state"] == "error").then_some(())
    })
    .await
    .expect("error after a failed delivery");
    w.slack_seen.lock().unwrap().status = "not_ready".into();
    assert_eq!(row(&list().await, "slack")["state"], "not_set_up");
    w.slack_seen.lock().unwrap().status = "fail".into();
    assert_eq!(row(&list().await, "slack")["state"], "disconnected");
}

#[tokio::test]
async fn the_answer_names_who_gave_it_and_only_that_channel_hears_it() {
    let Some(w) = world().await else { return };
    w.put(job("a", None)).await;
    for channel in ["slack", "email"] {
        w.set(channel, json!({ "enabled": true })).await.unwrap();
        w.pair(channel, "U1").await;
    }
    w.raise(item("q", "question", "a")).await;
    w.raise(item("ap", "approval", "a")).await;
    let got = w.delivered("slack", 2).await;
    w.delivered("email", 2).await;
    let of = |kind: &str| {
        got.iter()
            .find(|r| r.item.kind == kind)
            .unwrap()
            .item
            .item_ref
            .clone()
    };
    let out = ReplyInput {
        option_index: Some(5),
        ..ReplyInput::default()
    };
    let refused = w
        .reply("slack", &of("question"), "answer", Some(out), "U1", true)
        .await;
    assert_eq!(reason(&refused), "invalid_input");
    let second = ReplyInput {
        option_index: Some(1),
        ..ReplyInput::default()
    };
    // Somebody else in the channel answers it.
    let applied = w
        .reply(
            "slack",
            &of("question"),
            "answer",
            Some(second),
            "U9",
            false,
        )
        .await;
    assert_eq!(applied["result"], "applied", "{applied}");
    assert_eq!(
        w.responds.lock().unwrap().last().unwrap().input.clone(),
        Some(json!("dev")),
        "the option by its place, as its label"
    );
    let mut closed = item("q", "question", "a");
    closed.state = AttentionState::Resolved;
    closed.resolved_by = Some(
        json!({ "origin": "channel", "actor": { "type": "user", "id": "slack", "person": "@U9" } }),
    );
    w.raise(closed).await;
    let said = until(10, || async {
        w.slack_seen
            .lock()
            .unwrap()
            .withdrawn
            .iter()
            .find(|r| r.item_ref == of("question"))
            .cloned()
    })
    .await
    .expect("slack was told");
    assert_eq!(said.answer.as_deref(), Some("dev"));
    let heard = until(10, || async {
        let mail: Vec<_> = w.email_seen.lock().unwrap().withdrawn.clone();
        mail.into_iter().find(|r| r.resolved_in == "slack")
    })
    .await
    .expect("email was told");
    assert_eq!(
        heard.answer, None,
        "only the channel where it was answered gets the text"
    );
    let shown = w.item("q").await;
    assert_eq!(shown["resolved_by"]["channel"], "slack");
    assert_eq!(shown["resolved_by"]["account"], "@U9");
}
