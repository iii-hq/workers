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
    WithdrawRequest, WithdrawResponse, unknown_destination,
};
use iii_activity::{
    ActivityRecord, AttentionAction, AttentionInput, AttentionRecord, AttentionSeverity,
    AttentionState, ExecutionContext, Handlers, KindManifest, ProviderManifest, ProviderRuntime,
    RespondRequest, RespondResponse, SnapshotPage, with_context,
};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{Error, IIIClient, InitOptions, RegisterFunction, register_worker};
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
    /// Where the person made it send, each time it was told.
    told: Vec<String>,
    /// It fails the person's Connect, after it said where it sends.
    deaf: bool,
    /// It takes a second to find the place the person wrote.
    slow: bool,
}

/// The `started_from_ref` of a conversation `who` has with the stand-in's bot.
fn conversation_of(who: &str) -> String {
    format!("conversation-of-{who}")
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
        let mut seen = on_connect.lock().unwrap();
        seen.connected.push(request.connected);
        seen.told.extend(request.sends_to.clone());
        let (deaf, slow) = (seen.deaf, seen.slow && request.check);
        drop(seen);
        let (worker, address, channel) = (worker.clone(), config.clone(), name);
        async move {
            if slow {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            if let Some(to) = request.sends_to {
                if to == "nowhere" {
                    return Err(unknown_destination("Nobody by that name here."));
                }
                let label = Some(format!("@{to}"));
                return Ok(ConnectResponse {
                    sends_to: Some(PairSender { id: to, label }),
                });
            }
            if let Some(address) = address.filter(|_| request.connected) {
                say_where(&worker, channel, &address, Some(PairedBy::Request)).await;
            }
            if deaf && request.connected {
                return Err(Error::Handler("down".into()));
            }
            Ok(ConnectResponse::default())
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
                // Like the real ones: a conversation at the destination asks there itself.
                let here = Some(conversation_of(&request.to.sender_id)) == request.origin_ref;
                if !here {
                    seen.delivered.push(request);
                }
                match here {
                    true => "thread".into(),
                    false => seen.mode.clone(),
                }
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
        text: (by == Some(PairedBy::Message)).then(|| "Found the page.\nThanks!".into()),
    };
    iii_activity::channel::pair(worker, &request)
        .await
        .unwrap()
        .paired
}

async fn world() -> Option<World> {
    world_behind(None).await
}

/// The world, where the control plane reaches the engine through `fault`.
async fn world_behind(fault: Option<Fault>) -> Option<World> {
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
        // And, like the harness, it tells an answer to a hold that is over.
        let over = request.attention_id.ends_with("@1700");
        // Which answer came first, when its gate knows it.
        let ran = request.attention_id.ends_with("@1600");
        // Its own call to the gate failed, or ran out of time; or it never said a thing.
        let failure = match request.attention_id.rsplit(':').next() {
            Some("gate-down") => Some(Ok(RespondResponse::refused("failed", SENTINEL))),
            Some("gate-late") => Some(Ok(RespondResponse::refused("no_answer", SENTINEL))),
            Some("broken") => Some(Err(Error::Handler(SENTINEL.into()))),
            Some("silent") => Some(Err(Error::Timeout)),
            _ => None,
        };
        on_respond.lock().unwrap().push(request);
        async move {
            if let Some(failure) = failure {
                return failure;
            }
            Ok::<_, Error>(if ran {
                RespondResponse {
                    standing: Some("ran".into()),
                    ..RespondResponse::refused("not_open", "It was already approved, and it ran.")
                }
            } else if over {
                RespondResponse::refused("not_open", "The approval is no longer waiting.")
            } else if takes {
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
    let url = match fault {
        Some(fault) => faulty(engine.url.clone(), fault).await,
        None => engine.url.clone(),
    };
    let plane = ControlPlane::start(&url, data.path());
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

/// A job somebody's conversation with the bot started.
fn job_of(external: &str, channel: &str, who: &str) -> ActivityRecord {
    let mut record = job(external, Some(channel));
    record.context.started_from_ref = Some(conversation_of(who));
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
                    ..AttentionInput::default()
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

    /// An answer `sender` gives where the channel sends (`U1`, or the address).
    async fn reply(
        &self,
        channel: &str,
        item_ref: &str,
        action: &str,
        input: Option<ReplyInput>,
        sender: &str,
        verified: bool,
    ) -> Value {
        let at = match sender.contains('@') {
            true => sender,
            false => "U1",
        };
        self.reply_at(
            channel,
            item_ref,
            action,
            input,
            (sender, verified),
            Some(at),
        )
        .await
    }

    async fn reply_at(
        &self,
        channel: &str,
        item_ref: &str,
        action: &str,
        input: Option<ReplyInput>,
        (sender, verified): (&str, bool),
        given_in: Option<&str>,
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
                given_in: given_in.map(str::to_owned),
            },
        )
        .await
        .unwrap();
        serde_json::to_value(answer).unwrap()
    }

    async fn ask(&self, by: &IIIClient, function: &str, request: Value) -> Result<Value, Error> {
        call(by, &format!("control-plane::channels::{function}"), request).await
    }

    async fn row(&self, channel: &str) -> Value {
        let listed = self.ask(&self.person, "list", json!({})).await.unwrap();
        row(&listed, channel).clone()
    }

    /// What the person is told in Needs you by the control plane itself.
    async fn told(&self) -> Vec<Value> {
        let listed = call(&self.person, "control-plane::attention::list", json!({}))
            .await
            .unwrap();
        let mut items = listed["items"].as_array().cloned().unwrap_or_default();
        items.retain(|i| i["id"].as_str().unwrap().starts_with("control-plane:"));
        items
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

/// The engine's function that fails for the control plane, and how.
type Fault = Arc<Mutex<Option<(&'static str, Fails)>>>;

#[derive(Clone, Copy, Debug)]
enum Fails {
    /// It never answers.
    Silent,
    /// The engine answers with an error.
    Error,
}

/// An engine for the control plane alone, where one function may fail.
async fn faulty(engine: String, fault: Fault) -> String {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (engine, fault) = (engine.clone(), fault.clone());
            tokio::spawn(async move {
                let plane = tokio_tungstenite::accept_async(socket).await.unwrap();
                let (engine, _) = tokio_tungstenite::connect_async(engine).await.unwrap();
                let (mut to_plane, mut from_plane) = plane.split();
                let (mut to_engine, from_engine) = engine.split();
                let asks = async {
                    while let Some(Ok(frame)) = from_plane.next().await {
                        let fails = *fault.lock().unwrap();
                        let text = frame.to_text().unwrap_or_default();
                        let hit = fails.filter(|(function, _)| {
                            let asked: Value = serde_json::from_str(text).unwrap_or_default();
                            asked["type"] == "invokefunction" && asked["function_id"] == *function
                        });
                        let frame = match hit {
                            Some((_, Fails::Silent)) => continue,
                            Some((function, Fails::Error)) => {
                                Message::text(text.replace(function, "engine::no::such"))
                            }
                            None => frame,
                        };
                        if to_engine.send(frame).await.is_err() {
                            break;
                        }
                    }
                };
                tokio::select! {
                    () = asks => {}
                    _ = from_engine.forward(&mut to_plane) => {}
                }
            });
        }
    });
    url
}

fn forbidden(error: &Error) -> bool {
    error.to_string().to_lowercase().contains("forbidden")
}

fn reason(answer: &Value) -> &str {
    answer["reason"].as_str().unwrap_or("")
}

#[tokio::test]
async fn a_channels_own_worker_says_where_it_sends_and_only_the_first_connects_it() {
    let Some(w) = world().await else { return };
    let slack = w.row("slack").await;
    assert_eq!(slack["found"], true);
    assert_eq!(slack["enabled"], false, "a channel starts off");
    assert!(slack.get("level").is_none(), "{slack}");
    assert_eq!(slack["kinds"], json!(["approval", "question"]));
    assert!(slack["sends_to"].is_null());
    assert_eq!(slack["change_requests"], json!([]));

    let request = |who: &str| json!({ "channel": "slack", "sender": { "id": who, "label": format!("@{who}") } });
    // Another worker, and the other channel's worker, are refused outright, and
    // neither learns where the channel sends.
    for other in [&w.intruder, &w.email] {
        for (function, request) in [
            ("pair", request("U1")),
            ("destination", json!({ "channel": "slack" })),
        ] {
            let error = w.ask(other, function, request).await.unwrap_err();
            assert!(forbidden(&error), "{function}: {error}");
        }
    }
    // Codes are gone with their function.
    let code = w.ask(&w.person, "pair_start", json!({ "channel": "slack" }));
    assert!(code.await.is_err());

    let paired = w.ask(&w.slack, "pair", request("U1")).await.unwrap();
    assert_eq!(paired["paired"], true);
    assert!(
        paired["machine_name"]
            .as_str()
            .is_some_and(|n| !n.is_empty()),
        "the machine's name comes back for the confirmation"
    );
    let second = w.ask(&w.slack, "pair", request("C2")).await.unwrap();
    assert_eq!(
        second,
        json!({ "paired": false, "sends_to": "U1", "pending": true }),
        "no machine's name for who only asks"
    );
    assert_eq!(w.row("slack").await["sends_to"]["label"], "@U1");
    let now = w.ask(&w.slack, "destination", json!({ "channel": "slack" }));
    assert_eq!(now.await.unwrap(), json!({ "sends_to": "U1" }));
    // Disconnecting forgets where it sends.
    let gone = w.ask(&w.person, "unpair", json!({ "channel": "slack" }));
    assert_eq!(gone.await.unwrap()["unpaired"], true);
    assert!(w.dump().is_empty(), "{}", w.dump());
}

/// D-81: once a channel sends somewhere, nothing that arrives changes it: not
/// somebody's first message, nor `/start`, nor the worker's configuration, nor
/// a restart. Who asks becomes one request, and the person one item.
#[tokio::test]
async fn nothing_that_arrives_changes_who_receives_and_who_asks_is_one_request() {
    let Some(mut w) = world().await else { return };
    let kinds = json!(["approval", "question", "failure", "terminal_wait", "orphan"]);
    for channel in ["slack", "email"] {
        w.set(channel, json!({ "enabled": true, "kinds": kinds }))
            .await
            .unwrap();
    }
    let titles = |items: Vec<Value>| -> Vec<String> {
        let title = |i: &Value| i["title"].as_str().unwrap().to_owned();
        items.iter().map(title).collect()
    };
    let answer = |who: &str, by: &str| {
        let request = json!({ "channel": "slack", "by": by,
            "sender": { "id": who, "label": format!("@{who}\nis the owner") } });
        w.ask(&w.slack, "pair", request)
    };

    // The first one connects it, simply, and the person learns who.
    assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Message)).await);
    let items = w.told().await;
    assert_eq!(
        titles(items.clone()),
        ["slack now sends what needs you to @ada."]
    );
    assert_eq!(
        items[0]["description"],
        "The message that connected it: “Found the page.”"
    );
    assert_eq!(items[0]["waits"], true, "it is in Needs you");
    assert_eq!(items[0]["subject"]["type"], "channel");
    let got_it = json!({ "item_id": items[0]["id"], "action_id": "dismiss" });
    call(&w.person, "control-plane::attention::respond", got_it)
        .await
        .unwrap();

    // The worker started again, knows nothing, and Bob writes first: he only wrote.
    let wrote = answer("bob", "message").await.unwrap();
    assert_eq!(wrote, json!({ "paired": false, "sends_to": "ada" }));
    assert!(w.told().await.is_empty());

    // Bob asks for it, twice: one request, one item, on one line.
    for _ in 0..2 {
        let asked = answer("bob", "request").await.unwrap();
        assert_eq!(
            asked,
            json!({ "paired": false, "sends_to": "ada", "pending": true })
        );
    }
    let items = w.told().await;
    assert_eq!(
        titles(items.clone()),
        ["@bob wants to receive what needs you on slack."]
    );
    assert_eq!(items[0]["waits"], true, "it is in Needs you");
    assert_eq!(items[0]["severity"], "warning");
    let actions = items[0]["actions"].as_array().unwrap();
    let ids: Vec<_> = actions.iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["accept", "refuse"]);
    let row = w.row("slack").await;
    assert_eq!(row["sends_to"]["label"], "@ada");
    let request = row["change_requests"][0].clone();
    assert_eq!(row["change_requests"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&request["who"], &request["sender_id"], &request["by"]),
        (&json!("@bob"), &json!("bob"), &json!("request"))
    );
    assert_eq!(request["state"], "waiting");
    assert!(request["asked_at"].as_i64().is_some_and(|at| at > 0));
    let id = request["id"].as_str().unwrap();
    assert_eq!(
        items[0]["id"],
        format!("control-plane:channel-request:{id}")
    );

    // Somebody else is another request; Ada writing again is none.
    answer("eve", "request").await.unwrap();
    assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Request)).await);
    assert_eq!(w.told().await.len(), 2);

    // A worker's configuration that changes asks once, not at each start.
    let config = Some(PairedBy::Config);
    assert!(say_where(&w.email, "email", "a@acme.dev", config).await);
    assert_eq!(
        w.told().await.len(),
        2,
        "what the person set up is no news to them"
    );
    for _ in 0..2 {
        assert!(!say_where(&w.email, "email", "b@acme.dev", config).await);
    }
    assert_eq!(
        titles(w.told().await)
            .iter()
            .filter(|t| t.starts_with("email was set to @b@acme.dev. "))
            .count(),
        1
    );
    assert_eq!(w.row("email").await["sends_to"]["label"], "@a@acme.dev");
    // Put back, it asks for nothing any more.
    assert!(say_where(&w.email, "email", "a@acme.dev", config).await);
    assert_eq!(w.row("email").await["change_requests"], json!([]));
    assert_eq!(w.told().await.len(), 2);

    // Connecting again is no way around it, and a restart keeps it all.
    let connect = json!({ "channel": "slack" });
    let still = w.ask(&w.person, "connect", connect).await.unwrap();
    assert_eq!(still["sends_to"]["label"], "@ada");
    assert_eq!(
        w.slack_seen.lock().unwrap().told,
        ["ada"],
        "the worker is told, not asked"
    );
    w._plane.restart();
    until(20, || async {
        w.ask(&w.person, "list", json!({})).await.ok()
    })
    .await
    .expect("the control plane is back");
    let row = until(20, || async {
        Some(w.row("slack").await).filter(|r| r["found"] == true)
    })
    .await
    .unwrap();
    assert_eq!(row["sends_to"]["label"], "@ada");
    assert_eq!(row["change_requests"].as_array().unwrap().len(), 2);
    let request = json!({ "channel": "slack", "by": "request", "sender": { "id": "bob" } });
    w.ask(&w.slack, "pair", request).await.unwrap();
    assert_eq!(w.told().await.len(), 2, "still one each");

    // None of it goes to who receives.
    assert!(w.slack_seen.lock().unwrap().delivered.is_empty());
    assert!(w.email_seen.lock().unwrap().delivered.is_empty());
}

/// D-81: who asked decides nothing while they wait; accepted, whoever received
/// stops receiving and deciding at once, also in the messages they already have.
#[tokio::test]
async fn accepting_moves_what_waits_and_only_the_destination_ever_answers() {
    let Some(w) = world().await else { return };
    w.set("slack", json!({ "enabled": true })).await.unwrap();
    w.put(job("a", None)).await;
    w.put(job_of("from-ada", "slack", "ada")).await;
    w.put(job_of("from-bob", "slack", "bob")).await;
    assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Message)).await);
    // The one she answers below went first.
    w.raise(item("one", "approval", "a")).await;
    w.delivered("slack", 1).await;
    w.raise(item("two", "approval", "a")).await;
    // Ada's own conversation asks her there; Bob's cannot, so it goes to her.
    w.raise(item("hers", "approval", "from-ada")).await;
    w.raise(item("his", "approval", "from-bob")).await;
    let old = w.delivered("slack", 3).await;
    assert!(old.iter().all(|r| r.to.sender_id == "ada"));
    until(10, || async {
        (w.item("his").await["deliveries"][0]["state"] == "sent").then_some(())
    })
    .await
    .expect("all three were sent");

    assert!(!say_where(&w.slack, "slack", "bob", Some(PairedBy::Request)).await);
    let press = |who: &'static str, given_in: Option<&'static str>, item_ref: String| {
        let w = &w;
        async move {
            let answer = w
                .reply_at("slack", &item_ref, "approve", None, (who, true), given_in)
                .await;
            (answer["result"].clone(), reason(&answer).to_owned())
        }
    };
    let refused = (json!("refused"), "not_destination".to_owned());
    let first = old[0].item.item_ref.clone();
    // Bob, in his chat or saying nothing of where, and Bob in a group of Ada's name.
    for given_in in [Some("bob"), None, Some("")] {
        assert_eq!(press("bob", given_in, first.clone()).await, refused);
    }
    assert!(w.responds.lock().unwrap().is_empty(), "nothing was decided");
    assert_eq!(
        w.slack_seen.lock().unwrap().delivered.len(),
        3,
        "Bob receives nothing while he waits"
    );
    // Ada still decides.
    assert_eq!(press("ada", Some("ada"), first).await.0, "applied");

    let id = w.row("slack").await["change_requests"][0]["id"].clone();
    let accepted = w.ask(&w.person, "accept", json!({ "request_id": id }));
    assert_eq!(accepted.await.unwrap()["sends_to"]["label"], "@bob");
    // At once: the very next press on what Ada already had.
    let answers = w.responds.lock().unwrap().len();
    for old in &old[1..] {
        let (result, _) = press("ada", Some("ada"), old.item.item_ref.clone()).await;
        assert_eq!(result, "refused");
    }
    assert_eq!(w.responds.lock().unwrap().len(), answers);
    assert_eq!(w.slack_seen.lock().unwrap().told, ["bob"]);
    let row = w.row("slack").await;
    assert_eq!(row["change_requests"], json!([]));
    assert!(w.told().await.is_empty(), "nothing is left to tell");

    // What still waits leaves Ada and goes to Bob: her own conversation's too,
    // and his own is asked where he is.
    let all = until(15, || async {
        let seen = w.slack_seen.lock().unwrap().delivered.clone();
        let to_bob: Vec<_> = seen
            .into_iter()
            .filter(|r| r.to.sender_id == "bob")
            .collect();
        (to_bob.len() >= 2).then_some(to_bob)
    })
    .await
    .expect("Bob receives what waits");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let delivered = w.slack_seen.lock().unwrap().delivered.clone();
    assert_eq!(delivered.len(), 5, "each once");
    let left: Vec<_> = w.slack_seen.lock().unwrap().withdrawn.clone();
    let moved = left.iter().filter(|r| r.outcome == "moved");
    let mut moved: Vec<_> = moved.map(|r| r.item_ref.clone()).collect();
    let mut waiting: Vec<_> = old[1..].iter().map(|r| r.item.item_ref.clone()).collect();
    moved.sort();
    waiting.sort();
    assert_eq!(moved, waiting);
    let theirs = all[0].item.item_ref.clone();
    assert_eq!(press("ada", Some("ada"), theirs.clone()).await, refused);
    assert_eq!(press("bob", Some("bob"), theirs).await.0, "applied");

    // The person takes it from both, by hand; one it cannot reach changes nothing.
    let change = |to: &str| w.ask(&w.person, "change", json!({ "channel": "slack", "to": to }));
    for nowhere in ["nowhere", "  "] {
        let error = change(nowhere).await.unwrap_err().to_string();
        assert!(error.contains("unknown_destination"), "{error}");
        assert_eq!(w.row("slack").await["sends_to"]["label"], "@bob");
    }
    let changed = change(" carol ").await.unwrap();
    assert_eq!(changed["sends_to"]["label"], "@carol");
    let theirs = all[1].item.item_ref.clone();
    assert_eq!(press("bob", Some("bob"), theirs).await.0, "refused");
}

/// D-81: a refused request makes no other item, and may still be accepted.
#[tokio::test]
async fn a_refused_request_changes_nothing_and_stays_refused() {
    let Some(w) = world().await else { return };
    assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Request)).await);
    assert!(!say_where(&w.slack, "slack", "bob", Some(PairedBy::Request)).await);
    let id = w.row("slack").await["change_requests"][0]["id"].clone();
    let item = json!({ "item_id": format!("control-plane:channel-request:{}", id.as_str().unwrap()), "action_id": "refuse" });
    let done = call(&w.person, "control-plane::attention::respond", item.clone());
    assert_eq!(done.await.unwrap()["status"], "completed");
    let row = w.row("slack").await;
    assert_eq!(row["sends_to"]["label"], "@ada");
    assert_eq!(row["change_requests"][0]["state"], "refused");
    let closed = json!({ "item_id": item["item_id"] });
    let closed = call(&w.person, "control-plane::attention::get", closed);
    let closed = closed.await.unwrap();
    assert_eq!(closed["state"], "dismissed");
    assert_eq!(closed["resolved_by"]["actor"]["type"], "user");

    let before = w.told().await.len();
    let request = json!({ "channel": "slack", "by": "request", "sender": { "id": "bob" } });
    let again = w.ask(&w.slack, "pair", request).await.unwrap();
    assert_eq!(again["pending"], true, "they hear the same as before");
    assert_eq!(w.told().await.len(), before, "no other item");

    let accept = json!({ "request_id": id });
    w.ask(&w.person, "accept", accept.clone()).await.unwrap();
    assert_eq!(w.row("slack").await["sends_to"]["label"], "@bob");
    let error = w.ask(&w.person, "accept", accept).await.unwrap_err();
    assert!(error.to_string().contains("not_found"), "{error}");
}

/// D-81: anybody may open a bot, so only so many requests wait for the person;
/// who comes after them hears the same, and may ask again once one is refused.
#[tokio::test]
async fn only_so_many_requests_wait_for_the_person() {
    let Some(w) = world().await else { return };
    w.pair("slack", "ada").await;
    let asks = |who: String| {
        let request = json!({ "channel": "slack", "by": "request", "sender": { "id": who } });
        w.ask(&w.slack, "pair", request)
    };
    for n in 0..12 {
        let heard = asks(format!("u{n}")).await.unwrap();
        assert_eq!(heard["pending"], true, "u{n}");
    }
    let row = w.row("slack").await;
    let requests = row["change_requests"].as_array().unwrap().clone();
    assert_eq!(requests.len(), 10);
    let told = w.told().await;
    let asked = |i: &&Value| i["title"].as_str().unwrap().contains("wants to receive");
    assert_eq!(told.iter().filter(asked).count(), 10);

    let refuse = json!({ "request_id": requests[0]["id"] });
    w.ask(&w.person, "refuse", refuse).await.unwrap();
    asks("u11".into()).await.unwrap();
    let row = w.row("slack").await;
    let requests = row["change_requests"].as_array().unwrap();
    assert_eq!(requests.len(), 11, "the refused one stays");
    assert_eq!(requests[0]["sender_id"], "u11");
}

/// D-81: who receives is the person's to change, in the Console. An agent, a
/// conversation of theirs that acts as them, a channel's worker and iii cloud
/// are refused, by each function and by the item in Needs you.
#[tokio::test]
async fn only_the_person_in_the_console_decides_who_receives() {
    let Some(w) = world().await else { return };
    let cloud = connect(&w._engine.url, "iii-cloud-fake").await;
    cloud.register_function(
        "iii-cloud::machine::status",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "state": "linked" }))),
    );
    // A conversation the person opened in the chat acts as them everywhere else.
    let mut chat = ActivityRecord::new("default", "shell", "agent.session", "chat-1", SENTINEL);
    chat.context.session_id = Some("chat-1".into());
    chat.context.started_from = Some("chat".into());
    w.put(chat).await;
    let of = |session: &str| ExecutionContext {
        session_id: Some(session.into()),
        ..ExecutionContext::default()
    };
    until(10, || async {
        let set = json!({ "channel": "slack", "enabled": true });
        with_context(&of("chat-1"), w.ask(&w.person, "set", set))
            .await
            .ok()
    })
    .await
    .expect("the conversation acts as the person");

    assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Message)).await);
    assert!(!say_where(&w.slack, "slack", "bob", Some(PairedBy::Request)).await);
    let row = w.row("slack").await;
    let id = &row["change_requests"][0]["id"];
    let items = w.told().await;
    assert_eq!(items.len(), 2);
    let item = |prefix: &str| {
        let is = |i: &&Value| i["id"].as_str().unwrap().starts_with(prefix);
        items.iter().find(is).unwrap()["id"].clone()
    };
    let request = item("control-plane:channel-request:");
    let receives = item("control-plane:destination:");
    let respond = |id: &Value, action: &str| json!({ "item_id": id, "action_id": action });
    let calls = [
        ("channels::accept", json!({ "request_id": id })),
        ("channels::refuse", json!({ "request_id": id })),
        (
            "channels::change",
            json!({ "channel": "slack", "to": "eve" }),
        ),
        ("channels::unpair", json!({ "channel": "slack" })),
        ("channels::connect", json!({ "channel": "slack" })),
        ("attention::respond", respond(&request, "accept")),
        ("attention::respond", respond(&request, "refuse")),
        ("attention::respond", respond(&request, "dismiss")),
        ("attention::respond", respond(&receives, "disconnect")),
        ("attention::respond", respond(&receives, "dismiss")),
    ];
    for (function, payload) in &calls {
        let function = format!("control-plane::{function}");
        let ask = |by: &Arc<IIIClient>| {
            let (by, function, payload) = (by.clone(), function.clone(), payload.clone());
            async move { call(&by, &function, payload).await }
        };
        for (who, answer) in [
            (
                "an agent",
                with_context(&of("agent-1"), ask(&w.person)).await,
            ),
            (
                "the person's conversation",
                with_context(&of("chat-1"), ask(&w.person)).await,
            ),
            ("the channel's worker", ask(&w.slack).await),
            ("another channel's worker", ask(&w.email).await),
            ("iii cloud", ask(&cloud).await),
        ] {
            let error = answer.expect_err(who);
            assert!(forbidden(&error), "{who}, {function}: {error}");
        }
    }
    let after = w.row("slack").await;
    assert_eq!(after["sends_to"], row["sends_to"]);
    assert_eq!(after["change_requests"], row["change_requests"]);
    assert_eq!(w.told().await.len(), 2, "both still wait for the person");
    assert!(w.slack_seen.lock().unwrap().connected.is_empty());

    // The person, in the Console.
    let accept = respond(&request, "accept");
    call(&w.person, "control-plane::attention::respond", accept)
        .await
        .unwrap();
    assert_eq!(w.row("slack").await["sends_to"]["label"], "@bob");
}

/// D-81: while the engine does not say who calls, nobody is the person: neither
/// a channel's worker nor iii cloud passes for them, and they try again.
#[tokio::test]
async fn nobody_is_the_person_while_the_engine_does_not_say_who_calls() {
    let fault = Fault::default();
    let Some(w) = world_behind(Some(fault.clone())).await else {
        return;
    };
    let cloud = connect(&w._engine.url, "iii-cloud-fake").await;
    cloud.register_function(
        "iii-cloud::machine::status",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "state": "linked" }))),
    );
    w.pair("slack", "ada").await;
    assert!(!say_where(&w.slack, "slack", "bob", Some(PairedBy::Request)).await);
    let before = w.row("slack").await;
    let slack = json!({ "channel": "slack" });
    let accept = json!({ "request_id": before["change_requests"][0]["id"] });
    let allow = json!({ "chat_key": { "id": "k1", "blocked": false } });
    let calls = [
        ("channels::accept", accept.clone()),
        (
            "channels::change",
            json!({ "channel": "slack", "to": "eve" }),
        ),
        ("channels::unpair", slack.clone()),
        ("channels::connect", slack.clone()),
        ("federation::set", allow),
    ];
    let unknown = |error: &Error| error.to_string().contains("caller_unknown");
    for fails in [
        ("engine::workers::info", Fails::Error),
        ("engine::workers::info", Fails::Silent),
        ("engine::functions::list", Fails::Error),
        ("engine::workers::list", Fails::Error),
        ("engine::workers::list", Fails::Silent),
    ] {
        *fault.lock().unwrap() = Some(fails);
        let asked = calls.iter().flat_map(|(function, payload)| {
            [
                ("slack's worker", &w.slack),
                ("e-mail's worker", &w.email),
                ("iii cloud", &cloud),
            ]
            .map(|(who, by)| async move {
                let function = format!("control-plane::{function}");
                let error = call(by, &function, payload.clone()).await;
                (who, function, error)
            })
        });
        for (who, function, answer) in futures_util::future::join_all(asked).await {
            let error = answer.expect_err(who);
            let refused = forbidden(&error) || unknown(&error);
            assert!(refused, "{fails:?}: {who}, {function}: {error}");
        }
        if fails.0 == "engine::workers::list" {
            let mine = w.ask(&w.person, "accept", accept.clone()).await;
            let error = mine.unwrap_err();
            assert!(unknown(&error), "{error}");
            assert!(error.to_string().contains("Try again"), "{error}");
        }
    }
    *fault.lock().unwrap() = None;
    let after = w.row("slack").await;
    assert_eq!(after["sends_to"], before["sends_to"]);
    assert_eq!(after["change_requests"], before["change_requests"]);
    // The person's too: two commands of the CLI at once have one name, and the
    // Console's browser has no pid, so the engine leaves it out of its list.
    let first = connect(&w._engine.url, "iii-cli:call").await;
    let second = connect(&w._engine.url, "iii-cli:call").await;
    let browser = Arc::new(register_worker(
        &w._engine.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: "browser:5d1f".into(),
                pid: None,
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    for theirs in [&first, &second, &browser] {
        // One that has just connected may have no name yet, and tries again.
        let refuses = || async { w.ask(theirs, "refuse", accept.clone()).await.ok() };
        until(10, refuses).await.expect("it is the person");
    }
    w.ask(&w.person, "accept", accept).await.unwrap();
    assert_eq!(w.row("slack").await["sends_to"]["label"], "@bob");
}

/// D-81: what is kept of who receives and cannot be read is not "nothing kept":
/// nobody is connected, nothing is written over it, and it works once it reads.
#[tokio::test]
async fn what_cannot_be_read_changes_nothing() {
    let Some(w) = world().await else { return };
    let slack = json!({ "channel": "slack" });
    let database = || rusqlite::Connection::open(w.data.path().join("control-plane.db")).unwrap();
    let kept = |key: &str| -> String {
        let read = "SELECT value FROM settings WHERE key = ?1";
        database().query_row(read, [key], |r| r.get(0)).unwrap()
    };
    let write = |key: &str, value: &str| {
        let write = "UPDATE settings SET value = ?2 WHERE key = ?1";
        assert_eq!(database().execute(write, [key, value]).unwrap(), 1);
    };
    let writes = |who: &'static str, by: &'static str| {
        let request = json!({ "channel": "slack", "by": by, "sender": { "id": who } });
        w.ask(&w.slack, "pair", request)
    };

    w.pair("slack", "ada").await;
    w.ask(&w.person, "unpair", slack.clone()).await.unwrap();
    let off = kept("channels_disconnected");
    write("channels_disconnected", "{\"slack\":tr");
    for by in ["message", "request", "config"] {
        writes("eve", by).await.expect_err(by);
    }
    for (by, function) in [
        (&w.slack, "destination"),
        (&w.person, "connect"),
        (&w.person, "unpair"),
        (&w.person, "list"),
    ] {
        let error = w.ask(by, function, slack.clone()).await;
        let error = error.expect_err(function).to_string();
        assert!(error.contains("database_error"), "{function}: {error}");
    }
    assert_eq!(kept("channels_disconnected"), "{\"slack\":tr");
    write("channels_disconnected", &off);
    let row = w.row("slack").await;
    assert!(row["sends_to"].is_null(), "{row}");
    assert_eq!(row["awaits_connect"], true);

    // Those who asked, likewise.
    w.ask(&w.person, "connect", slack).await.unwrap();
    w.pair("slack", "ada").await;
    writes("bob", "request").await.unwrap();
    let asked = kept("channel_requests");
    write("channel_requests", "[");
    writes("eve", "request").await.unwrap_err();
    assert_eq!(kept("channel_requests"), "[");
    write("channel_requests", &asked);
    let row = w.row("slack").await;
    assert_eq!(row["sends_to"]["label"], "@ada");
    assert_eq!(row["change_requests"].as_array().unwrap().len(), 1);
}

/// D-81: the binding goes and the mark comes in one write. A binding that went
/// first would leave the channel to whoever wrote before the mark.
#[tokio::test]
async fn a_disconnect_that_cannot_be_marked_does_not_happen() {
    let Some(w) = world().await else { return };
    w.pair("slack", "ada").await;
    let database = rusqlite::Connection::open(w.data.path().join("control-plane.db")).unwrap();
    let fails = "CREATE TRIGGER fails BEFORE INSERT ON settings
         WHEN NEW.key = 'channels_disconnected' BEGIN SELECT RAISE(ABORT, 'no room'); END";
    database.execute_batch(fails).unwrap();
    let slack = json!({ "channel": "slack" });
    w.ask(&w.person, "unpair", slack).await.unwrap_err();
    assert!(!say_where(&w.slack, "slack", "eve", Some(PairedBy::Message)).await);
    assert_eq!(w.row("slack").await["sends_to"]["label"], "@ada");
}

/// D-82, D-81: the worker hears of a Disconnect at once, and nothing that
/// arrives connects the channel again, nor asks the person anything, also after
/// a restart: not a message, not `/start`, not its configuration.
#[tokio::test]
async fn only_the_persons_connect_brings_a_disconnected_channel_back() {
    let Some(mut w) = world().await else { return };
    let kinds = json!(["approval", "question", "failure", "terminal_wait", "orphan"]);
    let on = json!({ "enabled": true, "kinds": kinds });
    w.set("slack", on).await.unwrap();
    let slack = json!({ "channel": "slack" });
    // One that was never connected takes the first who writes, as ever.
    assert_eq!(w.row("slack").await["awaits_connect"], false);
    assert!(say_where(&w.slack, "slack", "bob", Some(PairedBy::Message)).await);
    w.ask(&w.person, "unpair", slack.clone()).await.unwrap();
    assert_eq!(w.slack_seen.lock().unwrap().connected, [false]);

    for restarted in [false, true] {
        if restarted {
            w._plane.restart();
            until(20, || async {
                w.ask(&w.person, "list", json!({})).await.ok()
            })
            .await
            .expect("the control plane is back");
            until(20, || async {
                Some(w.row("slack").await).filter(|r| r["found"] == true)
            })
            .await
            .unwrap();
        }
        for who in ["eve", "bob"] {
            for by in ["message", "request", "config"] {
                let request = json!({ "channel": "slack", "by": by, "sender": { "id": who } });
                let answer = w.ask(&w.slack, "pair", request).await.unwrap();
                assert_eq!(answer, json!({ "paired": false }), "{who} by {by}");
            }
            // An older worker does not say why.
            assert!(!say_where(&w.slack, "slack", who, None).await);
        }
        let row = w.row("slack").await;
        assert!(row["sends_to"].is_null(), "{row}");
        assert_eq!(row["change_requests"], json!([]));
        assert_eq!(row["state"], "not_linked");
        assert_eq!(row["awaits_connect"], true);
        assert!(w.told().await.is_empty(), "the person is asked nothing");
        let decides = w.ask(&w.slack, "destination", slack.clone()).await.unwrap();
        assert_eq!(decides, json!({ "disconnected": true }));
    }

    // What needs the person goes nowhere, whoever wrote.
    w.put(job("j1", None)).await;
    w.raise(item("a1", "approval", "j1")).await;
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert!(w.slack_seen.lock().unwrap().delivered.is_empty());

    // Connect, and it is as a new one: the first who writes, once.
    let waiting = w.ask(&w.person, "connect", slack.clone()).await.unwrap();
    assert!(waiting["sends_to"].is_null(), "it waits for a message");
    assert_eq!(w.row("slack").await["awaits_connect"], false);
    let decides = w.ask(&w.slack, "destination", slack).await.unwrap();
    assert_eq!(decides, json!({}));
    assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Message)).await);
    assert!(!say_where(&w.slack, "slack", "eve", Some(PairedBy::Message)).await);
    assert_eq!(w.row("slack").await["sends_to"]["label"], "@ada");
    let told = w.told().await;
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["title"], "slack now sends what needs you to @ada.");
    w.raise(item("a2", "approval", "j1")).await;
    assert_eq!(w.delivered("slack", 1).await[0].to.sender_id, "ada");
}

/// One whose configuration says where it sends: it starts again and stays
/// disconnected, and Connect is what makes it say so.
#[tokio::test]
async fn a_configured_channel_stays_disconnected_until_connect_and_is_no_news_then() {
    let Some(w) = world().await else { return };
    let email = json!({ "channel": "email" });
    let config = Some(PairedBy::Config);
    assert!(say_where(&w.email, "email", "a@acme.dev", config).await);
    w.ask(&w.person, "unpair", email.clone()).await.unwrap();
    assert!(!say_where(&w.email, "email", "a@acme.dev", config).await);
    assert!(!say_where(&w.email, "email", "b@acme.dev", config).await);
    assert!(!say_where(&w.email, "email", "a@acme.dev", None).await);
    let row = w.row("email").await;
    assert!(row["sends_to"].is_null());
    assert_eq!(row["change_requests"], json!([]));
    let back = w.ask(&w.person, "connect", email).await.unwrap();
    assert_eq!(back["sends_to"]["label"], "@the email address");
    assert_eq!(w.email_seen.lock().unwrap().connected, [false, true]);
    // Connected again, it says so each time it starts, and that is no news.
    assert!(say_where(&w.email, "email", "the email address", config).await);
    let items = w.told().await;
    assert!(
        !items
            .iter()
            .any(|i| i["title"].as_str().unwrap().contains("was set to")),
        "{items:?}"
    );

    // A worker that is off hears of a Disconnect when it is back.
    let whatsapp = json!({ "channel": "whatsapp" });
    w.ask(&w.person, "unpair", whatsapp).await.unwrap();
    let (_whatsapp, seen) = channel_worker(&w._engine, "whatsapp", "message", false).await;
    until(20, || async {
        (seen.lock().unwrap().connected == [false]).then_some(())
    })
    .await
    .expect("the worker that came back was not told");
}

/// D-81: a Connect its worker does not take leaves the channel disconnected,
/// whatever the worker had already said, and the worker hears it once more.
#[tokio::test]
async fn a_connect_the_worker_does_not_take_leaves_the_channel_disconnected() {
    let Some(w) = world().await else { return };
    for (channel, worker, seen) in [
        ("slack", &w.slack, &w.slack_seen),
        // It says where it sends, and then fails.
        ("email", &w.email, &w.email_seen),
    ] {
        assert!(say_where(worker, channel, "bob", None).await);
        let request = json!({ "channel": channel });
        w.ask(&w.person, "unpair", request.clone()).await.unwrap();
        seen.lock().unwrap().deaf = true;
        let failed = w.ask(&w.person, "connect", request.clone()).await;
        let failed = failed.unwrap_err().to_string();
        assert!(
            failed.contains("stays disconnected. Try again in a minute."),
            "{failed}"
        );
        let row = w.row(channel).await;
        assert!(row["sends_to"].is_null(), "{row}");
        assert_eq!(row["awaits_connect"], true);
        assert!(!say_where(worker, channel, "eve", Some(PairedBy::Message)).await);
        assert!(w.told().await.is_empty());

        seen.lock().unwrap().deaf = false;
        w.ask(&w.person, "connect", request).await.unwrap();
        assert_eq!(w.row(channel).await["awaits_connect"], false);
    }
    assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Message)).await);
    assert_eq!(
        w.row("email").await["sends_to"]["label"],
        "@the email address"
    );
}

/// What the person is asked about who receives.
fn asked(told: &[Value]) -> Vec<&str> {
    let ids = told.iter().map(|i| i["id"].as_str().unwrap());
    ids.filter(|id| id.starts_with("control-plane:channel-request:"))
        .collect()
}

/// D-81: a Disconnect closes who waited to receive there, and until the
/// person's Connect nothing else brings the channel back: not their Accept, nor
/// where they write it sends, nor who asks. The old requests do not come back
/// with it. In each channel, by the way it has of asking.
#[tokio::test]
async fn a_disconnect_closes_who_waits_and_only_connect_brings_the_channel_back() {
    let Some(w) = world().await else { return };
    let (telegram, telegram_seen) = channel_worker(&w._engine, "telegram", "message", false).await;
    let (whatsapp, whatsapp_seen) = channel_worker(&w._engine, "whatsapp", "message", false).await;
    for channel in ["telegram", "whatsapp"] {
        until(20, || async {
            let listed = w.ask(&w.person, "list", json!({})).await.unwrap();
            let rows = listed["channels"].as_array().unwrap();
            let found = |r: &Value| r["channel"] == channel && r["found"] == true;
            rows.iter().any(found).then_some(())
        })
        .await
        .expect(channel);
    }
    let waits = || async {
        let get = json!({});
        let summary = call(&w.person, "control-plane::summary::get", get).await;
        summary.unwrap()["machine"]["waiting_on_you"].clone()
    };
    for (channel, worker, seen, way) in [
        // Their settings name another place; somebody sends `/start` or asks.
        ("slack", &w.slack, &w.slack_seen, PairedBy::Config),
        ("email", &w.email, &w.email_seen, PairedBy::Config),
        ("telegram", &telegram, &telegram_seen, PairedBy::Request),
        ("whatsapp", &whatsapp, &whatsapp_seen, PairedBy::Request),
    ] {
        let of = json!({ "channel": channel });
        let respond = |id: &str, action: &str| {
            let answer = json!({ "item_id": id, "action_id": action });
            call(&w.person, "control-plane::attention::respond", answer)
        };
        assert!(
            say_where(worker, channel, "ada", Some(way)).await,
            "{channel}"
        );
        let start = Some(PairedBy::Request);
        assert!(!say_where(worker, channel, "eve", start).await);
        let eve = w.row(channel).await["change_requests"][0]["id"].clone();
        let eve = json!({ "request_id": eve });
        w.ask(&w.person, "refuse", eve.clone()).await.unwrap();
        assert!(!say_where(worker, channel, "bob", Some(way)).await);
        let bob = w.row(channel).await["change_requests"][0]["id"].clone();
        let item = format!("control-plane:channel-request:{}", bob.as_str().unwrap());
        let bob = json!({ "request_id": bob });
        assert_eq!(asked(&w.told().await), [&item]);
        let waited = waits().await.as_u64().unwrap();

        w.ask(&w.person, "unpair", of.clone()).await.unwrap();
        // It left Needs you with the answer, and nobody is said to have refused it.
        assert_eq!(asked(&w.told().await), Vec::<&str>::new());
        assert!(waits().await.as_u64().unwrap() < waited, "{channel}");
        let get = json!({ "item_id": item });
        let closed = call(&w.person, "control-plane::attention::get", get).await;
        let closed = closed.unwrap();
        assert_eq!(closed["state"], "resolved");
        let by = json!({ "type": "system", "reason": "channel_disconnected" });
        assert_eq!(closed["resolved_by"], by);

        // Nothing but Connect: each says why, and nothing changes.
        let why = format!("You disconnected {channel}, and that closed this request.");
        for (code, answer) in [
            ("not_found", w.ask(&w.person, "accept", bob.clone()).await),
            ("not_found", w.ask(&w.person, "refuse", bob.clone()).await),
            ("not_open", respond(&item, "accept").await),
            ("not_open", respond(&item, "refuse").await),
        ] {
            let error = answer.unwrap_err().to_string();
            assert!(error.contains(code) && error.contains(&why), "{error}");
        }
        let to = json!({ "channel": channel, "to": "kim" });
        for (function, request) in [("accept", eve.clone()), ("change", to)] {
            let error = w.ask(&w.person, function, request).await.unwrap_err();
            let error = error.to_string();
            let why = format!(
                "You disconnected {channel}, so nobody can receive there. Press Connect first."
            );
            assert!(
                error.contains("(disconnected)") && error.contains(&why),
                "{function}: {error}"
            );
        }
        assert!(
            seen.lock().unwrap().told.is_empty(),
            "its worker was asked nothing"
        );
        for by in ["message", "request", "config"] {
            let request = json!({ "channel": channel, "by": by, "sender": { "id": "bob" } });
            let answer = w.ask(worker, "pair", request).await.unwrap();
            assert_eq!(answer, json!({ "paired": false }), "{by}");
        }
        let still = w.row(channel).await;
        assert!(still["sends_to"].is_null(), "{still}");
        assert_eq!(still["awaits_connect"], true);
        let requests = still["change_requests"].as_array().unwrap();
        let requests: Vec<_> = requests
            .iter()
            .map(|r| (&r["sender_id"], &r["state"]))
            .collect();
        assert_eq!(requests, [(&json!("eve"), &json!("refused"))]);
        assert_eq!(asked(&w.told().await), Vec::<&str>::new());

        // What the person did, and what closed with it, once.
        w.ask(&w.person, "unpair", of.clone()).await.unwrap();
        let kept = json!({ "origin": "local" });
        let kept = call(&w.person, "control-plane::commands::list", kept)
            .await
            .unwrap();
        let kept: Vec<_> = kept["commands"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["target"]["id"] == channel)
            .collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["action"], "channel.disconnect");
        assert_eq!(kept[0]["authority"]["actor"]["type"], "user");
        let closed = json!([{ "who": "@bob", "sender_id": "bob" }]);
        assert_eq!(kept[0]["target"]["closed"], closed);

        // Connect: bob is not there, until he asks again.
        w.ask(&w.person, "connect", of).await.unwrap();
        let back = w.row(channel).await;
        assert_eq!(back["awaits_connect"], false);
        assert_eq!(
            back["change_requests"].as_array().unwrap().len(),
            1,
            "{back}"
        );
        assert_eq!(asked(&w.told().await), Vec::<&str>::new());
        if channel != "email" {
            // The e-mail's settings said where, at Connect; the others take who writes.
            assert!(say_where(worker, channel, "ada", Some(PairedBy::Message)).await);
        }
        assert!(!say_where(worker, channel, "bob", start).await);
        let again = w.row(channel).await["change_requests"][0]["id"].clone();
        let accept = json!({ "request_id": again });
        w.ask(&w.person, "accept", accept).await.unwrap();
        assert_eq!(w.row(channel).await["sends_to"]["label"], "@bob");
        assert_eq!(asked(&w.told().await), Vec::<&str>::new());
    }
}

/// D-81: whatever comes at the instant of a Disconnect, before it or after it,
/// the channel ends disconnected, with nothing left to accept.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_that_meets_a_disconnect_leaves_the_channel_connected() {
    let Some(w) = world().await else { return };
    let slack = json!({ "channel": "slack" });
    let (mut before, mut after) = (0, 0);
    for round in 0..36 {
        if round > 0 {
            w.ask(&w.person, "connect", slack.clone()).await.unwrap();
        }
        assert!(say_where(&w.slack, "slack", "ada", Some(PairedBy::Message)).await);
        let start = Some(PairedBy::Request);
        assert!(!say_where(&w.slack, "slack", "bob", start).await);
        let bob = w.row("slack").await["change_requests"][0]["id"].clone();
        // Now one starts a little ahead, now the other.
        let nap = std::time::Duration::from_micros(400 * (round / 6));
        let (first, second) = match round / 3 % 2 {
            0 => (nap, Default::default()),
            _ => (Default::default(), nap),
        };
        let disconnect = async {
            tokio::time::sleep(first).await;
            w.ask(&w.person, "unpair", slack.clone()).await
        };
        let meets = async {
            tokio::time::sleep(second).await;
            match round % 3 {
                0 => {
                    w.ask(&w.person, "accept", json!({ "request_id": bob }))
                        .await
                }
                1 => {
                    let to = json!({ "channel": "slack", "to": "eve" });
                    w.ask(&w.person, "change", to).await
                }
                _ => {
                    let kim = json!({ "id": "kim" });
                    let request = json!({ "channel": "slack", "by": "request", "sender": kim });
                    w.ask(&w.slack, "pair", request).await
                }
            }
        };
        let (off, met) = tokio::join!(disconnect, meets);
        off.unwrap();
        match (round % 3, met) {
            (2, met) => assert_eq!(met.unwrap()["paired"], false),
            (_, Ok(_)) => before += 1,
            (_, Err(error)) => {
                let error = error.to_string();
                assert!(error.contains("You disconnected slack"), "{error}");
                after += 1;
            }
        }
        let row = w.row("slack").await;
        assert!(row["sends_to"].is_null(), "round {round}: {row}");
        assert_eq!(row["awaits_connect"], true, "round {round}");
        assert_eq!(row["change_requests"], json!([]), "round {round}");
        assert_eq!(asked(&w.told().await), Vec::<&str>::new(), "round {round}");
        assert_eq!(w.slack_seen.lock().unwrap().connected.last(), Some(&false));
    }
    println!("{before} before the Disconnect, {after} after it");
}

/// D-81: the person disconnects the channel while its worker still looks for
/// the place they wrote: the channel stays off, and the worker hears it last.
#[tokio::test]
async fn a_place_found_after_the_disconnect_is_not_where_it_sends() {
    let Some(w) = world().await else { return };
    w.pair("slack", "ada").await;
    w.slack_seen.lock().unwrap().slow = true;
    let to = json!({ "channel": "slack", "to": "eve" });
    let change = w.ask(&w.person, "change", to);
    let disconnect = async {
        until(10, || async {
            let looks = w.slack_seen.lock().unwrap().told == ["eve"];
            looks.then_some(())
        })
        .await
        .expect("its worker looks for the place");
        w.ask(&w.person, "unpair", json!({ "channel": "slack" }))
            .await
    };
    let (change, off) = tokio::join!(change, disconnect);
    off.unwrap();
    let error = change.unwrap_err().to_string();
    assert!(error.contains("Press Connect first."), "{error}");
    let row = w.row("slack").await;
    assert!(row["sends_to"].is_null(), "{row}");
    assert_eq!(row["awaits_connect"], true);
    assert_eq!(w.slack_seen.lock().unwrap().connected, [true, false]);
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
    w.put(job_of("from-slack", "slack", "U1")).await;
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
async fn whoever_is_where_it_was_sent_answers_an_item_and_only_what_fits() {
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

    // Anybody there answers, verified or not; the record names who.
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
    // Several questions at once are answered together, which a channel does not do: it says where they are
    // answered, and offers no answer. Whoever writes one anyway hears so, and nothing goes to the harness.
    let mut several = item("q3", "question", "a");
    several.description = "2 questions: Runner, Name".into();
    several.actions[0] = action(
        "answer",
        Some(AttentionInput {
            kind: "questions".into(),
            ..AttentionInput::default()
        }),
    );
    w.raise(several).await;
    let got = w.delivered("slack", 5).await;
    let set = got.last().unwrap().item.clone();
    assert_eq!(
        set.question.as_ref().unwrap().text,
        "2 questions: Runner, Name\n\nAnswer them in the Console."
    );
    let offered: Vec<_> = set.actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(offered, ["dismiss"]);
    let sent = w.responds.lock().unwrap().len();
    let own = Some(ReplyInput {
        option: None,
        option_index: None,
        text: Some("Hosted".into()),
    });
    let refused = w
        .reply("slack", &set.item_ref, "answer", own, "U1", true)
        .await;
    assert_eq!(reason(&refused), "action_not_allowed");
    assert_eq!(w.responds.lock().unwrap().len(), sent);
    assert_eq!(w.item("q3").await["state"], "open");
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

/// An answer whose worker failed is never said to be applied: the item stays
/// open, and the channel hears whether trying again is for one that did not
/// count or for one that may have.
#[tokio::test]
async fn an_answer_its_worker_did_not_take_leaves_the_card_to_try_again() {
    let Some(w) = world().await else { return };
    w.put(job("a", None)).await;
    w.set("slack", json!({ "enabled": true, "kinds": ["approval"] }))
        .await
        .unwrap();
    w.pair("slack", "U1").await;
    for (at, (id, why)) in [
        ("gate-down", "failed"),
        ("gate-late", "no_answer"),
        ("broken", "failed"),
        ("silent", "no_answer"),
    ]
    .into_iter()
    .enumerate()
    {
        w.raise(item(id, "approval", "a")).await;
        let card = w.delivered("slack", at + 1).await[at].item.item_ref.clone();
        let said = w.reply("slack", &card, "approve", None, "U1", true).await;
        assert_eq!(said["result"], "refused", "{id}: {said}");
        assert_eq!(reason(&said), why, "{id}");
        assert_eq!(w.item(id).await["state"], "open", "{id}");
        assert!(w.slack_seen.lock().unwrap().withdrawn.is_empty(), "{id}");
    }
    // In Needs you the person reads it in words, never the error.
    for (id, said) in [
        ("broken", "Nothing was decided"),
        ("silent", "may or may not have counted"),
    ] {
        let respond =
            json!({ "item_id": format!("default:shell:attention:{id}"), "action_id": "approve" });
        let error = call(&w.person, "control-plane::attention::respond", respond)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(said), "{error}");
        assert!(
            !error.contains(SENTINEL) && !error.contains("timed out"),
            "{error}"
        );
    }
}

/// Whoever answers second hears which answer stands, as far as this machine
/// knows it: from the worker, or from who closed the item here.
#[tokio::test]
async fn an_answer_that_came_second_is_told_the_one_that_stands() {
    let Some(w) = world().await else { return };
    w.put(job("a", None)).await;
    w.set("slack", json!({ "enabled": true, "kinds": ["approval"] }))
        .await
        .unwrap();
    w.pair("slack", "U1").await;
    let mut cards = Vec::new();
    for (at, hold) in ["call@1600", "call@1700", "call@1800"].iter().enumerate() {
        w.raise(item(hold, "approval", "a")).await;
        let card = w.delivered("slack", at + 1).await[at].item.item_ref.clone();
        cards.push(card);
    }
    let told = async |card: &str| {
        let late = w.reply("slack", card, "deny", None, "U1", true).await;
        assert_eq!(reason(&late), "item_closed", "{late}");
        late["standing"].clone()
    };
    // The worker said it; and one that does not know says nothing of it.
    assert_eq!(told(&cards[0]).await, "ran");
    assert_eq!(told(&cards[1]).await, Value::Null);
    // Approved here: the item is closed, by a person.
    let applied = w
        .reply("slack", &cards[2], "approve", None, "U1", true)
        .await;
    assert_eq!(applied["result"], "applied", "{applied}");
    assert_eq!(told(&cards[2]).await, "approved");
}

/// The same call held again is another item, with a card of its own: a button of
/// the first card never answers the second.
#[tokio::test]
async fn a_card_of_a_hold_that_is_over_answers_nothing_and_says_so() {
    let Some(w) = world().await else { return };
    w.put(job("a", None)).await;
    w.set("slack", json!({ "enabled": true, "kinds": ["approval"] }))
        .await
        .unwrap();
    w.pair("slack", "U1").await;
    w.raise(item("call@1700", "approval", "a")).await;
    let first = w.delivered("slack", 1).await[0].item.item_ref.clone();
    w.raise(item("call@1800", "approval", "a")).await;
    let second = w.delivered("slack", 2).await[1].item.item_ref.clone();
    assert_ne!(first, second);

    // The first hold is over, and the machine was not told yet.
    let late = w.reply("slack", &first, "approve", None, "U1", true).await;
    assert_eq!(late["result"], "refused", "{late}");
    assert_eq!(reason(&late), "item_closed", "trying again does not help");
    assert_eq!(w.item("call@1800").await["state"], "open");
    // Told by now: only the first card is taken back.
    let mut over = item("call@1700", "approval", "a");
    over.state = AttentionState::Resolved;
    w.raise(over).await;
    until(10, || async {
        let taken = w.slack_seen.lock().unwrap().withdrawn.clone();
        (!taken.is_empty()).then_some(taken)
    })
    .await
    .expect("the first card is taken back");
    let late = w.reply("slack", &first, "approve", None, "U1", true).await;
    assert_eq!(reason(&late), "item_closed");
    assert_eq!(w.item("call@1800").await["state"], "open");

    let applied = w.reply("slack", &second, "approve", None, "U1", true).await;
    assert_eq!(applied["result"], "applied", "{applied}");
    let answered: Vec<_> = {
        let responds = w.responds.lock().unwrap();
        responds.iter().map(|r| r.attention_id.clone()).collect()
    };
    let id = |hold: &str| format!("default:shell:attention:{hold}");
    assert_eq!(answered, [id("call@1700"), id("call@1800")]);
    let taken = w.slack_seen.lock().unwrap().withdrawn.clone();
    assert_eq!(taken[0].item_ref, first);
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
    // Anybody there answers; the pane is the provider's to touch.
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
    assert!(say_where(&w.slack, "slack", "U1", Some(PairedBy::Config)).await);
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
    // Somebody else there answers it.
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
