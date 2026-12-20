//! "Needs you" in the channels against a live engine (company view §1.7): the
//! pairing, the closed item a channel receives, delivery and withdrawal, and
//! every refusal of `channels::reply`, with a stand-in channel worker that
//! registers `<c>::attention::deliver` and `withdraw` like the real ones.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use iii_activity::channel::{
    ChannelManifest, ChannelReply, DeliverRequest, DeliverResponse, PairRequest, PairSender,
    ReplyInput, ReplySender, WithdrawRequest, WithdrawResponse,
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
    name: &str,
    pairing: &str,
) -> (Arc<IIIClient>, Arc<Mutex<Channel>>) {
    let client = connect(&engine.url, &format!("{name}-fake")).await;
    let seen: Arc<Mutex<Channel>> = Arc::new(Mutex::new(Channel {
        mode: "ok".into(),
        ..Channel::default()
    }));
    let (on_deliver, on_withdraw) = (seen.clone(), seen.clone());
    iii_activity::channel::register(
        &client,
        &ChannelManifest::new(name, name, pairing),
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
    let manifest =
        ProviderManifest::new("shell", "1.0.0").kind(KindManifest::new("shell.job", "Shell job"));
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
        on_respond.lock().unwrap().push(request);
        async { Ok::<_, Error>(RespondResponse::completed()) }
    });
    let runtime = ProviderRuntime::register(&provider, manifest, handlers);
    let (slack, slack_seen) = channel_worker(&engine, "slack", "dm").await;
    let (email, email_seen) = channel_worker(&engine, "email", "email").await;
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
        let started = call(
            &self.person,
            "control-plane::channels::pair_start",
            json!({ "channel": channel }),
        )
        .await
        .unwrap();
        let client = if channel == "slack" {
            &self.slack
        } else {
            &self.email
        };
        let paired = iii_activity::channel::pair(
            client,
            &PairRequest {
                channel: channel.into(),
                code: started["code"].as_str().unwrap().into(),
                sender: PairSender {
                    id: who.into(),
                    label: Some(format!("@{who}")),
                },
            },
        )
        .await
        .unwrap();
        assert!(paired.paired);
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
async fn a_code_pairs_once_for_the_channels_own_worker_and_five_wrong_tries_end_it() {
    let Some(w) = world().await else { return };
    let listed = call(&w.person, "control-plane::channels::list", json!({}))
        .await
        .unwrap();
    let slack = listed["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["channel"] == "slack")
        .unwrap()
        .clone();
    assert_eq!(slack["found"], true);
    assert_eq!(slack["enabled"], false, "everything starts off");
    assert_eq!(slack["level"], "notify");
    assert_eq!(slack["kinds"], json!(["approval", "question"]));
    assert!(slack["paired"].is_null());

    let started = call(
        &w.person,
        "control-plane::channels::pair_start",
        json!({ "channel": "slack" }),
    )
    .await
    .unwrap();
    let code = started["code"].as_str().unwrap().to_owned();
    assert!(iii_activity::channel::is_pairing_code(&code), "{code}");
    assert!(started["expires_at"].as_i64().unwrap() > iii_activity::now_ms());
    let request = |code: &str| json!({ "channel": "slack", "code": code, "sender": { "id": "U1", "label": "@ana" } });
    // Another worker, and the other channel's worker, are refused outright.
    let error = call(&w.intruder, "control-plane::channels::pair", request(&code))
        .await
        .unwrap_err();
    assert!(forbidden(&error), "{error}");
    let error = call(&w.email, "control-plane::channels::pair", request(&code))
        .await
        .unwrap_err();
    assert!(forbidden(&error), "{error}");
    // A person's agent cannot start a pairing.
    let agent = ExecutionContext {
        session_id: Some("agent-1".into()),
        ..ExecutionContext::default()
    };
    let error = with_context(
        &agent,
        call(
            &w.person,
            "control-plane::channels::pair_start",
            json!({ "channel": "slack" }),
        ),
    )
    .await
    .unwrap_err();
    assert!(forbidden(&error), "{error}");
    // The refusals did not spend the code (the agent's did not replace it either).
    let started = call(
        &w.person,
        "control-plane::channels::pair_start",
        json!({ "channel": "slack" }),
    )
    .await
    .unwrap();
    let code = started["code"].as_str().unwrap().to_owned();
    for _ in 0..5 {
        let wrong = call(
            &w.slack,
            "control-plane::channels::pair",
            request("iii-AAAA-AAAA"),
        )
        .await
        .unwrap();
        assert_eq!(wrong["paired"], false);
    }
    let ended = call(&w.slack, "control-plane::channels::pair", request(&code))
        .await
        .unwrap();
    assert_eq!(ended["paired"], false, "five wrong tries end the code");

    w.pair("slack", "U1").await;
    let again = call(&w.slack, "control-plane::channels::pair", request(&code))
        .await
        .unwrap();
    assert_eq!(again["paired"], false, "a code works once");
    let listed = call(&w.person, "control-plane::channels::list", json!({}))
        .await
        .unwrap();
    let slack = listed["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["channel"] == "slack")
        .unwrap();
    assert_eq!(slack["paired"]["label"], "@U1");
    // The machine's name comes back for the confirmation.
    let started = call(
        &w.person,
        "control-plane::channels::pair_start",
        json!({ "channel": "slack" }),
    )
    .await
    .unwrap();
    let paired = call(
        &w.slack,
        "control-plane::channels::pair",
        request(started["code"].as_str().unwrap()),
    )
    .await
    .unwrap();
    assert!(
        paired["machine_name"]
            .as_str()
            .is_some_and(|n| !n.is_empty())
    );
    // Unpairing forgets the person.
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

#[tokio::test]
async fn only_a_person_sets_a_channel_and_only_a_known_level_and_known_kinds() {
    let Some(w) = world().await else { return };
    let error = w
        .set("slack", json!({ "level": "everything" }))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("level"), "{error}");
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
    for function in ["set", "list", "unpair"] {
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
            json!({ "enabled": true, "level": "answer", "kinds": ["approval", "failure"] }),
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
    assert_eq!(row["level"], "answer");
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
    // Not paired yet: nothing goes.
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
    assert!(
        question.question.is_none(),
        "notify level: only that a question waits"
    );
    assert!(question.actions.is_empty());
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
async fn a_reply_passes_each_check_in_order_and_the_channel_only_answers() {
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
    // 2. On.
    let off = w.reply("slack", "r_x", "approve", None, "U1", true).await;
    assert_eq!(reason(&off), "channel_off");
    w.set(
        "slack",
        json!({ "enabled": true, "kinds": ["approval", "question", "failure"] }),
    )
    .await
    .unwrap();
    // 3. Paired.
    let unpaired = w.reply("slack", "r_x", "approve", None, "U1", true).await;
    assert_eq!(reason(&unpaired), "not_paired");
    w.pair("slack", "U1").await;
    // 4. The paired sender (the check comes before the item is looked up).
    let stranger = w.reply("slack", "r_x", "approve", None, "U2", true).await;
    assert_eq!(reason(&stranger), "wrong_sender");
    // The e-mail channel also wants the sender verified.
    w.set("email", json!({ "enabled": true })).await.unwrap();
    w.pair("email", "ana@example.com").await;
    let spoofed = w
        .reply("email", "r_x", "approve", None, "ana@example.com", false)
        .await;
    assert_eq!(reason(&spoofed), "unverified_sender");
    // 5. The item exists and is open.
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
    // 6. The action fits the kind and the level.
    for (kind, action) in [
        ("approval", "answer"),
        ("approval", "dismiss"),
        ("approval", "stop"),
        ("question", "answer"),
        ("question", "dismiss"),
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

    // An approval is answered with the channel's authority.
    let applied = w
        .reply("slack", &item_ref("approval"), "deny", None, "U1", true)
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
    }

    // At the answer level a question is answered with an option it offers.
    w.set("slack", json!({ "level": "answer" })).await.unwrap();
    w.raise(item("q2", "question", "a")).await;
    let got = w.delivered("slack", 4).await;
    let asked = got.last().unwrap().item.clone();
    let question = asked
        .question
        .clone()
        .expect("the question text goes at this level");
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
        assert_eq!(last.input.as_ref().unwrap()["option"], "dev");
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
        "unknown_item",
        "a withdrawn delivery is no longer an item of the channel"
    );
}
