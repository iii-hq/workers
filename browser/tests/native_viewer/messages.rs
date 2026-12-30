//! A conversation whose turn is over hears once, by a message, that a page is free
//! again that a person kept its agent from. Nobody else is ever written to.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use tokio::sync::mpsc::UnboundedReceiver;

use super::holder::{Agent, Shop};
use super::*;

/// The worker looks at an agent two seconds after a hold ended.
const QUIET: Duration = Duration::from_secs(4);

/// A harness and a session-manager, as far as this worker asks them. They answer
/// and tell what the real ones do.
struct Talk {
    statuses: Arc<Mutex<HashMap<String, &'static str>>>,
    sent: UnboundedReceiver<Value>,
}

impl Talk {
    /// `answers`: whether it takes a message.
    async fn on(shop: &Shop, answers: bool) -> Self {
        let statuses = Arc::new(Mutex::new(HashMap::new()));
        let known = statuses.clone();
        shop.client.register_function(
            "harness::status",
            RegisterFunction::new(move |input: Value| {
                let id = input["session_id"].as_str().unwrap_or_default();
                // Null for one that never had a turn.
                let status = known.lock().unwrap().get(id).copied();
                let status = status.map(|status| {
                    json!({
                        "session_id": id, "turn_id": "t_1", "status": status, "step": 1,
                        "turn_count": 2, "children": [], "observing": false,
                        "open_asks": 0, "result_error": null,
                    })
                });
                Ok::<_, Error>(json!(status))
            }),
        );
        shop.client.register_function(
            "session::get",
            RegisterFunction::new(|input: Value| {
                let id = input["session_id"].as_str().unwrap_or_default();
                let meta = json!({
                    "session_id": id, "title": "", "description": "", "kind": "user",
                    "harness": "iii", "status": "done", "message_count": 4,
                    "metadata": metadata_of(id),
                });
                Ok::<_, Error>(json!({ "meta": meta }))
            }),
        );
        let (heard, sent) = tokio::sync::mpsc::unbounded_channel();
        shop.client.register_function(
            "harness::send",
            RegisterFunction::new(move |mut input: Value| {
                // The engine's own.
                input.as_object_mut().unwrap().remove("_caller_worker_id");
                let _ = heard.send(input);
                match answers {
                    true => Ok(json!({
                        "accepted": true, "session_id": "s_1", "turn_id": "t_2",
                    })),
                    false => Err(Error::Handler("harness/invalid_request: read only".into())),
                }
            }),
        );
        shop.client.register_function(
            "session::on-status-changed",
            RegisterFunction::new(|input: Value| Ok::<_, Error>(input)),
        );
        for function in [
            "harness::status",
            "session::get",
            "harness::send",
            "session::on-status-changed",
        ] {
            is_known(shop, function).await;
        }
        Self { statuses, sent }
    }

    fn is(&self, conversation: &str, status: &'static str) {
        let mut statuses = self.statuses.lock().unwrap();
        statuses.insert(conversation.to_string(), status);
    }

    /// Its turn ends, and whoever observes that is told.
    async fn rests(&self, shop: &Shop, conversation: &str) {
        self.is(conversation, "completed");
        self.changes(shop, conversation, "done", None).await;
    }

    /// session-manager says so. It also does each time that a turn goes on to
    /// something else: `working` again, with another reason.
    async fn changes(&self, shop: &Shop, conversation: &str, status: &str, reason: Option<&str>) {
        let mut changed = json!({
            "session_id": conversation, "previous_status": "working", "status": status,
            "session_metadata": metadata_of(conversation), "timestamp": 1_798_000_000_000_i64,
        });
        if let Some(reason) = reason {
            changed["status_reason"] = json!(reason);
        }
        call(&shop.client, "session::on-status-changed", changed).await;
    }

    async fn message(&mut self) -> Value {
        let sent = timeout(Duration::from_secs(10), self.sent.recv()).await;
        sent.expect("nobody was told").unwrap()
    }

    async fn is_quiet(&mut self) {
        sleep(QUIET).await;
        if let Ok(sent) = self.sent.try_recv() {
            panic!("told: {sent}");
        }
    }
}

/// `s_1a` is a sub-agent of `s_1`.
fn metadata_of(conversation: &str) -> Value {
    match conversation {
        "s_1a" => json!({
            "model": "test::small", "parent_session_id": "s_1", "spawned_by": "agent", "depth": 1,
        }),
        _ => json!({ "model": "test::small" }),
    }
}

/// Until the engine has this function.
async fn is_known(shop: &Shop, function: &str) {
    let start = Instant::now();
    let info = json!({ "function_id": function });
    while let Err(error) = try_call(&shop.client, "engine::functions::info", info.clone()).await {
        assert!(start.elapsed() < Duration::from_secs(10), "{error}");
        sleep(Duration::from_millis(50)).await;
    }
}

/// An act of this agent that isn't done.
async fn is_stopped(agent: &Agent<'_>) -> String {
    let held = agent
        .calls("browser::evaluate", json!({ "expression": "1" }))
        .await;
    assert_eq!(held["held"], true, "{held}");
    held["detail"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_conversation_whose_turn_is_over_is_told_once_that_its_page_is_free() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut talk = Talk::on(&shop, true).await;
    talk.is("s_1", "completed");
    let agent = Agent(&shop, "s_1");
    shop.watch(&shop.id, "phone").await;

    // It had the page, and called for nothing while the person did.
    agent.clicks("Buy").await;
    shop.take().await;
    shop.give_back().await;
    talk.is_quiet().await;

    shop.take().await;
    let words = is_stopped(&agent).await;
    assert!(
        words.ends_with(", or end your turn: the conversation gets a message once they are done."),
        "{words}"
    );
    is_stopped(&agent).await;
    shop.give_back().await;
    // Not by its title, which would come to the agent as a person's words.
    let url = shop.row(&shop.id).await["url"].clone();
    let site = url.as_str().unwrap().trim_start_matches("http://");
    let site = site.trim_end_matches('/');
    let page = format!("the page at {site} (`session_id` `{}`)", shop.id);
    let told = talk.message().await;
    assert_eq!(
        told,
        json!({
            "session_id": "s_1",
            "message": format!("From the browser worker: {page} is free again, the person gave \
                it back. Take a new snapshot before you act."),
            "options": { "require_existing_session": true },
        })
    );
    talk.is_quiet().await;

    // What it asked for, once its call gave up.
    let ask = json!({ "instructions": "Sign in", "timeout_ms": 100 });
    let asked = agent.calls("browser::handoff", ask).await;
    let words = asked["detail"].as_str().unwrap();
    assert!(
        words.ends_with("the conversation gets a message once they are done."),
        "{words}"
    );
    shop.person("browser::handoff::confirm", json!({})).await;
    let told = talk.message().await;
    assert_eq!(
        told["message"],
        format!(
            "From the browser worker: a person said that what you asked for on {page} is \
            done. Take a new snapshot, and see for yourself that it is."
        )
    );
    // One that says itself that it is done, as the person told it so.
    let ask = json!({ "instructions": "Pay", "timeout_ms": 100 });
    let asked = agent.calls("browser::handoff", ask).await;
    let done = json!({ "handoff_id": asked["handoff_id"] });
    assert_eq!(
        agent.calls("browser::handoff::confirm", done).await["ok"],
        true
    );
    // And one whose call was there to hear it.
    let ask = json!({ "instructions": "Type the code" });
    let person = async {
        shop.is_held_by(&shop.id, json!("asked"), Duration::from_secs(10))
            .await;
        shop.person("browser::handoff::confirm", json!({})).await
    };
    let (asked, _) = tokio::join!(agent.calls("browser::handoff", ask), person);
    assert_eq!(asked["via"], "confirm_call", "{asked}");
    talk.is_quiet().await;
}

#[tokio::test]
async fn an_agent_in_a_turn_hears_by_its_calls_or_once_that_is_over() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut talk = Talk::on(&shop, true).await;
    let (agent, other) = (Agent(&shop, "s_1"), Agent(&shop, "s_2"));
    let given_back = async |talk: &mut Talk| {
        talk.is("s_1", "running");
        agent.clicks("Buy").await;
        shop.take().await;
        is_stopped(&agent).await;
        shop.give_back().await;
        talk.is_quiet().await;
    };
    // It still wrote its last words when the person was done.
    given_back(&mut talk).await;
    // The harness is asked again as this one rests, and by nothing else.
    talk.is("s_1", "completed");
    talk.changes(&shop, "s_1", "working", Some("running tools"))
        .await;
    talk.changes(&shop, "s_2", "done", None).await;
    talk.is_quiet().await;
    talk.rests(&shop, "s_1").await;
    assert_eq!(talk.message().await["session_id"], "s_1");
    // It went on by itself, or another agent has the page.
    given_back(&mut talk).await;
    agent.calls("browser::snapshot", json!({})).await;
    talk.rests(&shop, "s_1").await;
    talk.is_quiet().await;
    given_back(&mut talk).await;
    other.clicks("Buy").await;
    talk.rests(&shop, "s_1").await;
    talk.is_quiet().await;
    // The person has it again: one message, after that.
    given_back(&mut talk).await;
    shop.take().await;
    talk.rests(&shop, "s_1").await;
    talk.is_quiet().await;
    shop.give_back().await;
    assert_eq!(talk.message().await["session_id"], "s_1");
    // One that a person stopped stays so.
    given_back(&mut talk).await;
    talk.is("s_1", "cancelled");
    talk.changes(&shop, "s_1", "done", Some("stopped")).await;
    talk.is_quiet().await;
}

#[tokio::test]
async fn a_sub_agents_conversation_is_told_for_it() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut talk = Talk::on(&shop, true).await;
    talk.is("s_1a", "completed");
    talk.is("s_1", "running");
    let agent = Agent(&shop, "s_1a");
    agent.clicks("Buy").await;
    shop.take().await;
    is_stopped(&agent).await;
    shop.give_back().await;
    talk.is_quiet().await;
    talk.rests(&shop, "s_1").await;
    let told = talk.message().await;
    assert_eq!(told["session_id"], "s_1");
    let words = told["message"].as_str().unwrap();
    assert!(
        words.contains("A sub-agent of yours waited for it."),
        "{words}"
    );
    talk.is_quiet().await;
}

/// A tab names the conversation of an agent in a shell. Nobody can write to one
/// that neither names.
#[tokio::test]
async fn an_agent_in_a_shell_is_told_where_its_tab_names_its_conversation() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut talk = Talk::on(&shop, true).await;
    talk.is("s_1", "completed");
    let start = json!({
        "url": serve_html("<title>Theirs</title>"),
        "conversation_id": "s_1",
        "incognito": true,
    });
    let started = call(&shop.client, "browser::sessions::start", start).await;
    for (id, is_told) in [(&started["session_id"], true), (&json!(shop.id), false)] {
        let on_tab = |args: Value| {
            let mut args = args;
            args["session_id"] = id.clone();
            args
        };
        let take = on_tab(json!({ "viewer_id": "phone", "by": "person" }));
        call(&shop.client, "browser::sessions::take", take).await;
        let act = on_tab(json!({ "expression": "1" }));
        let held = call(&shop.client, "browser::evaluate", act).await;
        let words = held["detail"].as_str().unwrap();
        assert_eq!(
            words.contains("the conversation gets a message"),
            is_told,
            "{words}"
        );
        let give = on_tab(json!({ "by": "person" }));
        call(&shop.client, "browser::sessions::give_back", give).await;
        if is_told {
            let words = talk.message().await["message"].clone();
            // A conversation is kept, and where a private tab was is not.
            let page = format!(": the page (`session_id` `{}`) is", id.as_str().unwrap());
            assert!(words.as_str().unwrap().contains(&page), "{words}");
        }
    }
    talk.is_quiet().await;
}

// Prevents: a worker that stops between a hold and its end loses who waits, or one
// that stops after it writes a second time.
#[tokio::test]
async fn a_worker_that_starts_again_tells_once_too() {
    let Some(mut shop) = Shop::in_a_hurry().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut talk = Talk::on(&shop, true).await;
    talk.is("s_1", "completed");
    Agent(&shop, "s_1").clicks("Buy").await;
    shop.take().await;
    is_stopped(&Agent(&shop, "s_1")).await;
    shop.start_again().await;
    // Nobody looks at the page any more: over after three minutes.
    let told = talk.message().await;
    let words = told["message"].as_str().unwrap();
    assert!(
        words.contains("the person left it without saying that they were done"),
        "{words}"
    );
    shop.is_held_by(&shop.id, Value::Null, Duration::from_secs(1))
        .await;
    shop.start_again().await;
    talk.is_quiet().await;
}

// Prevents: a page stays held, or a message goes out again and again, as the
// harness doesn't take it.
#[tokio::test]
async fn a_page_comes_back_whatever_the_harness_says() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut talk = Talk::on(&shop, false).await;
    talk.is("s_1", "completed");
    let agent = Agent(&shop, "s_1");
    agent.clicks("Buy").await;
    shop.take().await;
    is_stopped(&agent).await;
    shop.give_back().await;
    talk.message().await;
    talk.is_quiet().await;
    // Nor when the worker looks again for those whom it still has to tell. Before the
    // agent acts, which would hide it: it knows by its own act.
    call(&shop.client, "browser::on-turn-over", json!({})).await;
    talk.is_quiet().await;
    let bought = agent.clicks("Buy").await;
    assert_eq!(bought["ok"], true, "{bought}");
}
