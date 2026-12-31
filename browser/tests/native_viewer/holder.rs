//! Who has a page: agents act in it until a person takes it, or is asked for
//! something there, and it always comes back. No agent loses work without a
//! word, and nobody who acted before persons could take pages notices any of it.

use iii_sdk::{Capture, RegisterFunction, Source};
use opentelemetry::KeyValue;
use opentelemetry::baggage::BaggageExt;
use opentelemetry::context::FutureExt;
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;

const SHOP: &str = "<!doctype html><title>Cart</title><meta name=viewport content='width=device-width'>\
    <style>button,input{display:block;margin:8px;height:40px;width:220px}body{height:3000px}</style>\
    <button id=buy onclick=\"document.title = 'Orders'; n = (window.n || 0) + 1\">Buy</button>\
    <input id=name><button id=sure onclick=\"said = confirm('Sure?')\">Sure</button>\
    <button id=popup onclick=\"window.open('about:blank')\">Popup</button>";

const HURRY: &[(&str, &str)] = &[("BROWSER_TEST_HOLDS_FASTER", "60")];

/// One engine: those who call are told apart by what their calls carry.
pub struct Shop {
    pub h: Harness,
    pub client: IIIClient,
    pub id: String,
}

/// The agent of a conversation, as the harness makes its calls.
pub struct Agent<'a>(pub &'a Shop, pub &'static str);

impl Shop {
    async fn with(seed: &str, env: &[(&str, &str)]) -> Option<Self> {
        Self::of(SHOP, seed, env).await
    }

    pub async fn of(page: &'static str, seed: &str, env: &[(&str, &str)]) -> Option<Self> {
        Self::at(&serve_html(page), seed, env).await
    }

    pub async fn at(url: &str, seed: &str, env: &[(&str, &str)]) -> Option<Self> {
        let h = boot_with(seed, env).await?;
        let client = connect(&h).await;
        let id = open(&client, url).await;
        Some(Self { h, client, id })
    }

    pub async fn new() -> Option<Self> {
        Self::with("  max_sessions: 40\n", &[]).await
    }

    /// Time goes sixty times as fast: seconds for minutes.
    pub async fn in_a_hurry() -> Option<Self> {
        Self::with(
            "  max_sessions: 40\n",
            &[("BROWSER_TEST_HOLDS_FASTER", "60")],
        )
        .await
    }

    /// The worker stops, as for its update, and comes back.
    pub async fn start_again(&mut self) {
        let worker = &mut self.h.worker;
        // SAFETY: plain libc call on the child pid we spawned.
        unsafe { libc::kill(worker.id() as i32, libc::SIGTERM) };
        let start = Instant::now();
        while worker.try_wait().expect("the worker").is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "it never stopped"
            );
            sleep(Duration::from_millis(100)).await;
        }
        *worker = worker_cmd(&self.h.engine_ws, &self.h.data_dir, HURRY)
            .spawn()
            .expect("the worker again");
        sleep(Duration::from_millis(3000)).await;
    }

    /// With the page's own keys.
    pub fn on(&self, id: &str, args: Value) -> Value {
        let mut payload = json!({ "session_id": id });
        let args = args.as_object().expect("args").clone();
        payload.as_object_mut().unwrap().extend(args);
        payload
    }

    /// Who says nothing of itself: `iii call` in a shell.
    pub async fn shell(&self, function: &str, args: Value) -> Value {
        call(&self.client, function, self.on(&self.id, args)).await
    }

    /// What a screen of the worker's own calls.
    pub async fn person(&self, function: &str, args: Value) -> Value {
        let mut payload = self.on(&self.id, args);
        payload["by"] = json!("person");
        call(&self.client, function, payload).await
    }

    pub async fn watch(&self, id: &str, viewer: &str) {
        let start =
            json!({ "session_id": id, "viewer_id": viewer, "lease_ms": 60_000, "scale": 1.0 });
        call(&self.client, "browser::screencast::start", start).await;
    }

    async fn leave(&self, id: &str, viewer: &str) {
        let stop = json!({ "session_id": id, "viewer_id": viewer });
        call(&self.client, "browser::screencast::stop", stop).await;
    }

    pub async fn take(&self) {
        let taken = self
            .person("browser::sessions::take", json!({ "viewer_id": "phone" }))
            .await;
        assert_eq!(taken["holder"]["kind"], "person", "{taken}");
    }

    pub async fn give_back(&self) {
        let given = self.person("browser::sessions::give_back", json!({})).await;
        assert_eq!(given["ok"], true, "{given}");
    }

    pub async fn row(&self, id: &str) -> Value {
        let list = call(&self.client, "browser::sessions::list", json!({})).await;
        let mut rows = list["sessions"].as_array().expect("sessions").iter();
        rows.find(|row| row["session_id"] == id)
            .unwrap_or(&Value::Null)
            .clone()
    }

    /// The holder's kind, once it is as wanted.
    pub async fn is_held_by(&self, id: &str, kind: Value, within: Duration) {
        let start = Instant::now();
        loop {
            let row = self.row(id).await;
            assert_eq!(row["session_id"], id, "the tab is gone");
            let holder = &row["holder"];
            if holder["kind"] == kind {
                return;
            }
            assert!(start.elapsed() < within, "still {holder}, and not {kind}");
            sleep(Duration::from_millis(100)).await;
        }
    }

    /// Read as nobody, who takes the page from no one by it.
    async fn title(&self) -> Value {
        self.shell("browser::snapshot", json!({})).await["title"].clone()
    }

    /// What a function that observers hear of is called with from now on.
    pub async fn hears(&self, function: &'static str) -> UnboundedReceiver<Value> {
        let (heard, events) = tokio::sync::mpsc::unbounded_channel();
        let hears = format!("iii::browser-test::{}", function.replace("::", "-"));
        self.client.register_function(
            &hears,
            RegisterFunction::new(move |event: Value| {
                let _ = heard.send(event["output"].clone());
                Ok::<_, iii_sdk::errors::Error>(json!(null))
            }),
        );
        let observer = self.client.observe(
            Source::function(function).capture([Capture::Output]),
            &hears,
        );
        timeout(Duration::from_secs(30), observer.ready())
            .await
            .expect("observer not active in time")
            .expect("observer refused");
        std::mem::forget(observer);
        events
    }
}

impl Agent<'_> {
    pub async fn try_on(&self, id: &str, function: &str, args: Value) -> Result<Value, String> {
        let request = CallRequest {
            function_id: function.to_string(),
            payload: self.0.on(id, args),
            action: None,
            timeout_ms: Some(45_000),
        };
        let stamp = json!({ "__harness_session": self.1 });
        let called = self.0.client.call(request.metadata(stamp)).await;
        called.map_err(|error| error.to_string())
    }

    pub async fn on(&self, id: &str, function: &str, args: Value) -> Value {
        let called = self.try_on(id, function, args).await;
        called.unwrap_or_else(|error| panic!("{function}: {error}"))
    }

    pub async fn calls(&self, function: &str, args: Value) -> Value {
        self.on(&self.0.id, function, args).await
    }

    pub async fn clicks(&self, what: &str) -> Value {
        let elements = self.calls("browser::elements", json!({})).await;
        let mut all = elements["elements"].as_array().expect("elements").iter();
        let found = all.find(|element| element["label"] == what);
        let found = found.unwrap_or_else(|| panic!("no {what} in {elements}"));
        let click = json!({ "action": "click", "ref": found["ref"] });
        self.calls("browser::act", click).await
    }
}

/// Every act of an agent, each with what it needs.
fn acts() -> Vec<(&'static str, Value)> {
    vec![
        (
            "browser::act",
            json!({ "action": "click", "x": 60, "y": 30 }),
        ),
        ("browser::navigate", json!({ "url": "about:blank" })),
        ("browser::history", json!({ "action": "reload" })),
        (
            "browser::evaluate",
            json!({ "expression": "document.title = 'Theirs'" }),
        ),
        (
            "browser::execute",
            json!({ "code": "document.title = 'Theirs'" }),
        ),
        ("browser::run", json!({ "goal": "Buy it" })),
        (
            "browser::upload",
            json!({ "selector": "input", "files": [{ "name": "a.txt", "data": "YQ==" }] }),
        ),
        ("browser::download::remove", json!({ "guid": "g1" })),
        ("browser::resize", json!({ "width": 300, "height": 300 })),
        ("browser::zoom", json!({ "action": "in" })),
        ("browser::find-in-page", json!({ "query": "Buy" })),
        (
            "browser::cookies::set",
            json!({ "cookies": [{ "name": "a", "value": "b", "url": "https://shop.example/" }] }),
        ),
        ("browser::cookies::clear", json!({})),
        ("browser::clear-data", json!({})),
        ("browser::sessions::stop", json!({})),
        (
            "browser::ask::answer",
            json!({ "ask_id": "a1", "secret_answer": { "ok": true } }),
        ),
    ]
}

#[tokio::test]
async fn no_agent_acts_in_a_page_that_a_person_has() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let (own, other) = (Agent(&shop, "s_1"), Agent(&shop, "s_2"));
    let bought = own.clicks("Buy").await;
    assert_eq!(bought["ok"], true, "{bought}");
    assert!(bought.get("held").is_none() && bought.get("person_acted").is_none());
    let holder = shop.row(&shop.id).await["holder"].clone();
    assert_eq!(holder["kind"], "agent", "{holder}");
    assert_eq!(holder["conversation"], json!({ "id": "s_1" }));

    shop.watch(&shop.id, "phone").await;
    shop.take().await;
    let to_wait = format!(
        "To wait for it, call `browser::handoff` with `{{\"session_id\": \"{}\"}}`, or end your \
         turn: the conversation gets a message once they are done.",
        shop.id
    );
    for (function, args) in acts() {
        let held = own.calls(function, args.clone()).await;
        assert_eq!(held["held"], true, "{function}: {held}");
        let words = match function {
            "browser::run" => {
                assert_eq!(held["status"], "held", "{held}");
                held["reason"].as_str()
            }
            _ => {
                assert_eq!(held["ok"], false, "{function}: {held}");
                held["detail"].as_str()
            }
        };
        let words = words.unwrap_or_default();
        assert!(
            words.starts_with("Nothing was done: for ")
                && words.contains("a person has been using this page themselves")
                && words.ends_with(&to_wait),
            "{function}: {words}"
        );
        // What it is of is said to others alone, with where to go.
        let held = other.calls(function, args).await;
        let words = held["detail"].as_str().or(held["reason"].as_str());
        let words = words.unwrap_or_default();
        assert!(
            words.contains("it is of another conversation")
                && words.ends_with("Open a tab of your own with `browser::sessions::start`."),
            "{function}: {words}"
        );
    }
    // One that has no `ok` fails with the words.
    let write = json!({ "ref": "e1", "property": "color", "value": "red" });
    let failed = own.try_on(&shop.id, "browser::styles::write", write).await;
    assert!(failed.unwrap_err().contains("Nothing was done"));
    let all = own.calls("browser::clear-browser-data", json!({})).await;
    assert_eq!((&all["ok"], &all["held"]), (&json!(false), &json!(true)));

    // They look, and are told.
    for function in [
        "browser::snapshot",
        "browser::elements",
        "browser::screenshot",
    ] {
        let seen = own.calls(function, json!({})).await;
        assert!(seen.get("held").is_none(), "{function}: {}", seen["detail"]);
        let words = seen["detail"].as_str().unwrap_or_default();
        assert!(words.contains("you can look"), "{function}: {words}");
    }
    let picture = own.calls("browser::screenshot", json!({})).await;
    let last = picture["content"].as_array().unwrap().last().unwrap();
    assert!(last["text"].as_str().unwrap().contains("you can look"));

    // The page is as the person had it, who acts in it all the same.
    assert_eq!(shop.title().await, "Orders");
    let act = json!({ "action": "type", "text": "x" });
    let typed = shop.person("browser::act", act).await;
    assert_eq!(typed["ok"], true, "{typed}");
    assert!(typed.get("detail").is_some() && typed.get("held").is_none());

    // Given back, on another screen.
    shop.give_back().await;
    let bought = own.clicks("Buy").await;
    assert_eq!(bought["ok"], true, "{bought}");
    // The look before it was the first to hear.
    assert!(bought.get("person_acted").is_none(), "{bought}");
}

#[tokio::test]
async fn an_agent_is_told_once_what_the_person_did_in_its_page() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    let snapshot = || agent.calls("browser::snapshot", json!({}));
    // The first look has nothing to compare with.
    shop.person(
        "browser::act",
        json!({ "action": "click", "x": 60, "y": 30 }),
    )
    .await;
    assert!(snapshot().await.get("person_acted").is_none());

    let secret = "correct horse";
    for act in [
        json!({ "action": "click", "x": 60, "y": 80 }),
        json!({ "action": "click", "x": 60, "y": 80 }),
        json!({ "action": "type", "text": secret }),
        json!({ "action": "scroll", "delta_y": 100 }),
    ] {
        shop.person("browser::act", act).await;
    }
    // It never said whose the page is: the act of the agent is done all the same.
    let acted = agent
        .calls("browser::act", json!({ "action": "press", "key": "End" }))
        .await;
    assert_eq!(
        (&acted["ok"], &acted["person_acted"]),
        (&json!(true), &json!(true))
    );
    let words = acted["detail"].as_str().unwrap();
    assert!(
        words.ends_with(
            "Since your last call the person who watches used this page too (2 touches, typing, \
             and scrolling). Take a new snapshot if you act on an old one."
        ),
        "{words}"
    );
    assert!(!acted.to_string().contains(secret));
    let after = snapshot().await;
    assert!(after.get("person_acted").is_none() && after.get("detail").is_none());

    // A person who had it for themselves.
    shop.take().await;
    shop.person("browser::history", json!({ "action": "reload" }))
        .await;
    shop.give_back().await;
    let after = snapshot().await;
    assert_eq!(after["person_acted"], true, "{after}");
    assert_eq!(
        after["detail"],
        "Since your last call a person had this page to themselves (going to another address). \
         Take a new snapshot if you act on an old one."
    );
}

#[tokio::test]
async fn what_comes_over_the_video_is_the_persons() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let (id, watcher) = phone_by_video(&shop.client, &serve_html(SHOP)).await;
    let agent = Agent(&shop, "s_1");
    let looks = || agent.on(&id, "browser::snapshot", json!({}));
    looks().await;
    let taps = "send('s', [[7, 60, 80]], 0); await wait(40); send('e', [], 40)";
    move_fingers(&shop.client, &watcher, taps).await;
    let types = "ch.send(JSON.stringify({ t: 'i', text: 'mug' })); \
        ch.send(JSON.stringify({ t: 'w', x: 60, y: 300, dx: 0, dy: 40 }));";
    move_fingers(&shop.client, &watcher, types).await;
    // The page answers through others, and what a hand did is told by the way.
    let start = Instant::now();
    let mut said = String::new();
    while !(said.contains("1 touch") && said.contains("typing") && said.contains("scrolling")) {
        assert!(start.elapsed() < Duration::from_secs(10), "{said}");
        sleep(Duration::from_millis(100)).await;
        said += looks().await["detail"].as_str().unwrap_or_default();
    }
    assert!(
        !said.contains("mug") && !said.contains("2 touches"),
        "{said}"
    );
}

#[tokio::test]
async fn whoever_acted_before_persons_took_pages_notices_nothing() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    // The web page and a shell, on one page at once.
    shop.watch(&shop.id, "phone").await;
    let own = Agent(&shop, "s_1");
    own.clicks("Buy").await;
    let new = ["held", "person_acted"];
    for (function, args) in [
        (
            "browser::evaluate",
            json!({ "expression": "document.title" }),
        ),
        ("browser::execute", json!({ "code": "return 1" })),
        ("browser::zoom", json!({ "action": "in" })),
        ("browser::snapshot", json!({})),
        ("browser::console::read", json!({})),
        ("browser::resize", json!({ "width": 500, "height": 700 })),
        ("browser::history", json!({ "action": "reload" })),
        ("browser::clear-data", json!({})),
    ] {
        let answer = shop.shell(function, args).await;
        assert!(answer.get("ok").is_none_or(|ok| *ok == true), "{answer}");
        for key in new {
            assert!(answer.get(key).is_none(), "{function}: {answer}");
        }
        assert!(answer.get("detail").is_none(), "{function}: {answer}");
    }
    // A tab that never was fails as ever, and one that is gone is gone.
    for function in ["browser::snapshot", "browser::evaluate"] {
        let nowhere = json!({ "session_id": "b99", "expression": "1" });
        let error = try_call(&shop.client, function, nowhere).await.unwrap_err();
        assert!(error.contains("unknown session 'b99'"), "{error}");
    }
    let error = try_call(&shop.client, "browser::evaluate", json!({})).await;
    assert!(error.unwrap_err().contains("missing field `session_id`"));
    let stopped = shop.shell("browser::sessions::stop", json!({})).await;
    assert_eq!(stopped, json!({ "ok": true, "was_running": true }));
    let stopped = shop.shell("browser::sessions::stop", json!({})).await;
    assert_eq!(stopped, json!({ "ok": true, "was_running": false }));
}

#[tokio::test]
async fn an_act_that_waited_is_not_done_once_a_person_came() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    for is_over in [false, true] {
        let slow =
            "await new Promise(done => setTimeout(done, 3000)); document.title = 'Slow'; return 1";
        let slow = agent.calls("browser::execute", json!({ "code": slow }));
        let queued = async {
            sleep(Duration::from_millis(500)).await;
            let queued = "document.title = 'Queued'; return 2";
            agent
                .calls("browser::execute", json!({ "code": queued }))
                .await
        };
        let taken = async {
            sleep(Duration::from_millis(1500)).await;
            shop.take().await;
            if is_over {
                sleep(Duration::from_millis(200)).await;
                shop.give_back().await;
            }
        };
        let (slow, queued, ()) = tokio::join!(slow, queued, taken);
        // The one under way ends, and its agent hears of the person.
        assert_eq!((&slow["ok"], &slow["result"]), (&json!(true), &json!(1)));
        let (hears, reads) = match is_over {
            false => ("you can look", "To wait for it"),
            true => ("a person had this page to themselves", "and that is over"),
        };
        assert!(slow["detail"].as_str().unwrap().contains(hears), "{slow}");
        assert_eq!(
            (&queued["ok"], &queued["held"]),
            (&json!(false), &json!(true))
        );
        let words = queued["detail"].as_str().unwrap();
        assert!(words.starts_with("Nothing was done: "), "{words}");
        assert!(words.contains(reads), "{words}");
        shop.give_back().await;
        sleep(Duration::from_millis(300)).await;
        assert_eq!(shop.title().await, "Slow");
    }
}

/// The page is busy for a while, and what is meant for it waits in lines of its
/// own: that for its fields, and that for its size.
#[tokio::test]
async fn what_waits_in_line_for_a_busy_page_is_left_out_once_a_person_came() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    shop.watch(&shop.id, "phone").await;
    let who = json!({ "viewer_id": "phone" });
    shop.person("browser::field::get", who.clone()).await;
    let focus = json!({ "expression": "document.getElementById('name').focus()" });
    shop.person("browser::evaluate", focus).await;
    let start = Instant::now();
    let field = loop {
        let state = shop.person("browser::field::get", who.clone()).await;
        if state["field"]["id"].is_string() {
            break state["field"]["id"].clone();
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{state}");
        sleep(Duration::from_millis(100)).await;
    };
    let read = json!({ "expression": "[document.getElementById('name').value, innerWidth]" });
    let was = shop.shell("browser::evaluate", read.clone()).await["value"].clone();

    let busy = "for (const from = Date.now(); Date.now() - from < 3000;);";
    let busy = shop.person("browser::evaluate", json!({ "expression": busy }));
    let tries = |function: &'static str, after: u64, args: Value| {
        let args = shop.on(&shop.id, args);
        let client = &shop.client;
        async move {
            sleep(Duration::from_millis(after)).await;
            let words = match try_call(client, function, args).await {
                Ok(done) if done["held"] == true => done["detail"].to_string(),
                Ok(done) => return Ok(done),
                Err(error) => error,
            };
            Err(words)
        }
    };
    let edit = |n: u32, text: &str| {
        json!({ "viewer_id": "shell", "field": field,
            "secret_edits": [{ "n": n, "from": 0, "to": 0, "text": text }] })
    };
    let person = async {
        sleep(Duration::from_millis(1500)).await;
        shop.take().await;
        shop.give_back().await;
    };
    let (_, _, written, stepped, _, resized, ()) = tokio::join!(
        busy,
        // It has begun: the page is asked already.
        tries("browser::field::edit", 400, edit(1, "A")),
        tries("browser::field::edit", 700, edit(2, "B")),
        tries("browser::field::step", 900, json!({ "step": 0 })),
        // It has the size of the page in hand.
        tries("browser::screenshot", 400, json!({ "full_page": true })),
        tries(
            "browser::resize",
            700,
            json!({ "width": 333, "height": 444 })
        ),
        person,
    );
    for (what, done) in [("edit", written), ("step", stepped), ("resize", resized)] {
        let words = done.expect_err(what);
        assert!(words.contains("Nothing was done: since you"), "{words}");
    }
    let now = shop.shell("browser::evaluate", read).await["value"].clone();
    assert!(!now[0].as_str().unwrap().contains('B'), "{now}");
    assert_eq!(now[1], was[1]);
    let focus = json!({ "expression": "document.activeElement.id" });
    let focus = shop.shell("browser::evaluate", focus).await;
    assert_eq!(focus["value"], "name");
}

/// Has a run wait for its page for ever, and says when it was asked.
fn a_judge(client: &IIIClient) -> UnboundedReceiver<()> {
    let (asked, asks) = tokio::sync::mpsc::unbounded_channel();
    client.register_function(
        "judge::evaluate",
        RegisterFunction::new_async(move |input: Value| {
            let _ = asked.send(());
            async move {
                sleep(Duration::from_millis(400)).await;
                Ok::<_, iii_sdk::errors::Error>(wait_on(&input))
            }
        }),
    );
    asks
}

fn wait_on(input: &Value) -> Value {
    let evaluation = &input["evaluations"][0];
    let options = evaluation["questions"]["operation"]["criteria"].as_object();
    let sure = |option: &String| (option.clone(), json!(u8::from(option == "WAIT")));
    let options: serde_json::Map<_, _> = options.expect("options").keys().map(sure).collect();
    let wait = json!({ "choice": "WAIT", "probabilities": options, "confidence": 0.9 });
    let id = evaluation["id"].as_str().expect("id");
    json!({ "status": "ok", "results": { id: { "answers": { "operation": wait } } } })
}

#[tokio::test]
async fn what_was_asked_for_waits_for_the_person_longer_than_the_call() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut requested = shop.hears("browser::on-handoff-requested").await;
    let mut resolved = shop.hears("browser::on-handoff-resolved").await;
    let mut updated = shop.hears("browser::on-session-updated").await;
    let agent = Agent(&shop, "s_1");
    let ask = json!({ "instructions": "Sign in to acme admin", "confirm_label": "I'm signed in", "timeout_ms": 400 });
    let first = agent.calls("browser::handoff", ask.clone()).await;
    assert_eq!(
        (&first["confirmed"], &first["via"]),
        (&json!(false), &json!("timeout"))
    );
    assert!(
        first["detail"]
            .as_str()
            .unwrap()
            .contains("still on their screen")
    );
    let id = first["handoff_id"].clone();
    let event = requested.recv().await.unwrap();
    assert_eq!(
        (&event["handoff_id"], &event["confirm_label"]),
        (&id, &ask["confirm_label"])
    );

    let row = shop.row(&shop.id).await;
    let holder = &row["holder"];
    assert_eq!(
        (&holder["kind"], &holder["since"]),
        (&json!("asked"), &event["timestamp"])
    );
    assert_eq!(holder["request"]["handoff_id"], id);
    assert_eq!(holder["request"]["instructions"], ask["instructions"]);
    assert_eq!(row["handoffs"][0]["handoff_id"], id);
    let told = loop {
        let event = updated.recv().await.unwrap();
        if event["holder"]["kind"] == "asked" {
            break event;
        }
    };
    assert_eq!(told["holder"], *holder);

    // It says what they were asked, and nothing it does goes on.
    let held = agent.clicks("Buy").await;
    let words = held["detail"].as_str().unwrap();
    assert!(
        words.contains("a person was asked for something on this page (“Sign in to acme admin”)")
    );
    assert!(words.contains(&format!(
        "`browser::handoff::confirm` with `{{\"handoff_id\": {id}}}`"
    )));

    // Asked again it is the same, and the button that is pressed counts for it.
    let (again, pressed) = tokio::join!(
        agent.calls("browser::handoff", {
            let mut ask = ask.clone();
            ask["timeout_ms"] = json!(20_000);
            ask
        }),
        async {
            sleep(Duration::from_millis(700)).await;
            shop.person(
                "browser::act",
                json!({ "action": "click", "x": 60, "y": 30 }),
            )
            .await;
            shop.person("browser::handoff::confirm", json!({ "handoff_id": id }))
                .await
        }
    );
    assert_eq!(pressed, json!({ "ok": true, "handoff_id": id }));
    assert_eq!(
        (&again["confirmed"], &again["via"]),
        (&json!(true), &json!("confirm_call"))
    );
    assert_eq!(
        (&again["handoff_id"], &again["title"]),
        (&id, &json!("Orders"))
    );
    assert_eq!(again["was"]["title"], "Cart");
    let words = again["detail"].as_str().unwrap();
    assert!(
        words.contains("It is at “Orders” now; it was at “Cart”."),
        "{words}"
    );
    assert_eq!(resolved.recv().await.unwrap()["via"], "confirm_call");
    assert!(requested.try_recv().is_err(), "it was asked for once");
    assert_eq!(shop.row(&shop.id).await["holder"], Value::Null);

    // Whoever comes late hears of it too, and the page is the agent's.
    let late = agent
        .calls("browser::handoff", json!({ "handoff_id": id }))
        .await;
    assert_eq!(
        (&late["confirmed"], &late["via"]),
        (&json!(true), &json!("confirm_call"))
    );
    let bought = agent.clicks("Buy").await;
    assert_eq!(bought["ok"], true, "{bought}");
    assert!(
        bought.get("person_acted").is_none(),
        "it was told: {bought}"
    );
    let unknown = agent
        .calls("browser::handoff", json!({ "handoff_id": "h0-0" }))
        .await;
    assert_eq!(
        (&unknown["confirmed"], &unknown["via"]),
        (&json!(false), &json!("cancelled"))
    );
}

#[tokio::test]
async fn an_agent_waits_for_its_page_with_one_call() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    let waits = |ms: u64| agent.calls("browser::handoff", json!({ "timeout_ms": ms }));
    let free = waits(20_000).await;
    assert_eq!(
        (&free["confirmed"], &free["detail"]),
        (&json!(true), &json!("Nobody else has this page: go on."))
    );
    assert!(free.get("handoff_id").is_none());
    let touch = || json!({ "action": "click", "x": 60, "y": 80 });
    shop.person("browser::act", touch()).await;
    let free = waits(20_000).await;
    assert_eq!(free["person_acted"], true, "{free}");
    let words = free["detail"].as_str().unwrap();
    assert!(words.contains("used this page too (1 touch)"), "{words}");
    let seen = agent.calls("browser::snapshot", json!({})).await;
    assert!(seen.get("person_acted").is_none(), "it was told: {seen}");

    shop.take().await;
    let early = waits(300).await;
    assert_eq!(
        (&early["confirmed"], &early["via"]),
        (&json!(false), &json!("timeout"))
    );
    assert!(
        early["detail"]
            .as_str()
            .unwrap()
            .starts_with("A person still has this page")
    );
    let (back, ()) = tokio::join!(waits(20_000), async {
        sleep(Duration::from_millis(500)).await;
        shop.person(
            "browser::act",
            json!({ "action": "click", "x": 60, "y": 30 }),
        )
        .await;
        shop.give_back().await;
    });
    assert_eq!(
        (&back["confirmed"], &back["via"]),
        (&json!(true), &json!("given_back"))
    );
    assert_eq!(back["handoff_id"], early["handoff_id"]);
    assert_eq!(
        (&back["title"], &back["was"]["title"]),
        (&json!("Orders"), &json!("Cart"))
    );
    let words = back["detail"].as_str().unwrap();
    assert!(
        words.starts_with("The page is yours again, after "),
        "{words}"
    );
    assert!(
        words.ends_with("Take a new snapshot before you act."),
        "{words}"
    );
    let seen = agent.calls("browser::snapshot", json!({})).await;
    assert!(seen.get("person_acted").is_none(), "it was told: {seen}");
    // Given back between two calls that wait, it is said as well.
    let late = agent
        .calls(
            "browser::handoff",
            json!({ "handoff_id": early["handoff_id"] }),
        )
        .await;
    assert_eq!(late["detail"], back["detail"]);

    // The tab goes meanwhile, and the person is in a window that it opened.
    shop.take().await;
    let mut started = shop.hears("browser::on-session-started").await;
    let popup = json!({ "action": "click", "x": 60, "y": 170 });
    shop.person("browser::act", popup).await;
    let window = started.recv().await.unwrap()["session_id"].clone();
    let window = window.as_str().unwrap();
    let (gone, _) = tokio::join!(waits(20_000), async {
        sleep(Duration::from_millis(500)).await;
        shop.person("browser::sessions::stop", json!({})).await
    });
    assert_eq!(shop.row(window).await["holder"]["kind"], "person");
    assert_eq!(
        (&gone["confirmed"], &gone["via"]),
        (&json!(false), &json!("cancelled"))
    );
    assert_eq!(gone["detail"], "The tab was closed.");
}

#[tokio::test]
async fn a_page_comes_back_when_the_screen_is_gone_for_three_minutes() {
    let Some(shop) = Shop::in_a_hurry().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    agent.clicks("Buy").await;
    shop.watch(&shop.id, "phone").await;
    shop.take().await;
    // On the screen it stays, longer than those three seconds.
    sleep(Duration::from_secs(5)).await;
    shop.is_held_by(&shop.id, json!("person"), Duration::ZERO)
        .await;
    let waits = agent.calls("browser::handoff", json!({ "timeout_ms": 20_000 }));
    let (back, ()) = tokio::join!(waits, shop.leave(&shop.id, "phone"));
    assert_eq!(back["via"], "given_back", "{back}");
    let words = back["detail"].as_str().unwrap();
    assert!(
        words.contains("the person left it without saying that they were done"),
        "{words}"
    );
    assert_eq!(agent.clicks("Buy").await["ok"], true);
    // And an agent that is done has it no longer than two.
    shop.is_held_by(&shop.id, Value::Null, Duration::from_secs(6))
        .await;
}

#[tokio::test]
async fn a_page_comes_back_when_the_person_does_nothing_for_ten_minutes() {
    let Some(shop) = Shop::in_a_hurry().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    shop.watch(&shop.id, "phone").await;
    shop.take().await;
    sleep(Duration::from_secs(7)).await;
    shop.person("browser::act", json!({ "action": "scroll", "delta_y": 50 }))
        .await;
    sleep(Duration::from_secs(7)).await;
    // A screen that turns is no hand.
    shop.person("browser::resize", json!({ "width": 700, "height": 400 }))
        .await;
    shop.is_held_by(&shop.id, json!("person"), Duration::ZERO)
        .await;
    shop.is_held_by(&shop.id, Value::Null, Duration::from_secs(6))
        .await;
}

#[tokio::test]
async fn a_request_nobody_answers_ends_and_the_agent_goes_on() {
    let Some(shop) = Shop::in_a_hurry().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut resolved = shop.hears("browser::on-handoff-resolved").await;
    let agent = Agent(&shop, "s_1");
    let ask = json!({ "instructions": "Sign in", "timeout_ms": 11_000 });
    // As long as the call waits it stays, whatever that is.
    let first = agent.calls("browser::handoff", ask).await;
    assert_eq!(first["via"], "timeout", "{first}");
    shop.is_held_by(&shop.id, json!("asked"), Duration::ZERO)
        .await;
    // Whoever only waits for the page doesn't keep up what another asked for,
    // and is told of the page.
    let waits = json!({ "timeout_ms": 20_000 });
    let free = Agent(&shop, "s_2").calls("browser::handoff", waits).await;
    assert_eq!(
        (&free["confirmed"], &free["detail"]),
        (&json!(true), &json!("Nobody else has this page: go on."))
    );
    shop.is_held_by(&shop.id, Value::Null, Duration::ZERO).await;
    let event = resolved.recv().await.unwrap();
    assert_eq!(
        (&event["handoff_id"], &event["via"]),
        (&first["handoff_id"], &json!("timeout"))
    );
    let late = agent
        .calls(
            "browser::handoff",
            json!({ "handoff_id": first["handoff_id"] }),
        )
        .await;
    assert_eq!(
        (&late["confirmed"], &late["via"]),
        (&json!(false), &json!("timeout"))
    );
    assert!(
        late["detail"]
            .as_str()
            .unwrap()
            .starts_with("Nobody did it")
    );
    assert_eq!(agent.clicks("Buy").await["ok"], true);
}

#[tokio::test]
async fn a_worker_that_starts_again_still_keeps_agents_out() {
    let Some(mut shop) = Shop::in_a_hurry().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let private = json!({ "url": serve_html(SHOP), "incognito": true });
    let private = call(&shop.client, "browser::sessions::start", private).await;
    let private = private["session_id"].as_str().unwrap().to_string();
    let take = json!({ "session_id": private, "viewer_id": "phone", "by": "person" });
    call(&shop.client, "browser::sessions::take", take).await;
    shop.take().await;
    let asked = Agent(&shop, "s_1")
        .calls(
            "browser::handoff",
            json!({ "instructions": "Sign in", "timeout_ms": 1 }),
        )
        .await;
    sleep(Duration::from_millis(500)).await;
    let store = find_store(&shop.h.data_dir).expect("tabs.json");
    assert!(
        store.contains("\"kept\"") && !store.contains(&private),
        "{store}"
    );

    shop.start_again().await;
    let row = shop.row(&shop.id).await;
    assert_eq!(row["holder"]["kind"], "person", "{row}");
    assert_eq!(row["holder"]["viewer_id"], "phone");
    assert_eq!(row["holder"]["request"]["handoff_id"], asked["handoff_id"]);
    let agent = Agent(&shop, "s_1");
    let held = agent
        .calls("browser::evaluate", json!({ "expression": "1" }))
        .await;
    assert_eq!(held["held"], true, "{held}");
    // No screen shows it any more: it is the agent's soon, and what it asked
    // for is still there until it, too, is over.
    shop.is_held_by(&shop.id, json!("asked"), Duration::from_secs(8))
        .await;
    shop.is_held_by(&shop.id, Value::Null, Duration::from_secs(12))
        .await;
}

fn find_store(dir: &std::path::Path) -> std::io::Result<String> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if path.ends_with("tabs.json") {
            return std::fs::read_to_string(path);
        }
        if path.is_dir()
            && let Ok(found) = find_store(&path)
        {
            return Ok(found);
        }
    }
    Err(std::io::ErrorKind::NotFound.into())
}

#[tokio::test]
async fn a_window_that_a_site_opens_is_whose_the_page_is() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut started = shop.hears("browser::on-session-started").await;
    let agent = Agent(&shop, "s_1");
    let opened = agent.clicks("Popup").await;
    let of_agent = opened["opened"][0]["session_id"]
        .as_str()
        .expect("a window")
        .to_string();
    let holder = shop.row(&of_agent).await["holder"].clone();
    assert_eq!(
        (&holder["kind"], &holder["conversation"]["id"]),
        (&json!("agent"), &json!("s_1"))
    );
    started.recv().await.unwrap();

    shop.watch(&shop.id, "phone").await;
    shop.take().await;
    // That of the agent stays its own.
    let on_window = json!({ "expression": "1" });
    let done = agent
        .on(&of_agent, "browser::evaluate", on_window.clone())
        .await;
    assert_eq!(done["ok"], true, "{done}");
    // A person's own is theirs with the page, and comes back with it.
    shop.person(
        "browser::act",
        json!({ "action": "click", "x": 60, "y": 190 }),
    )
    .await;
    let window = started.recv().await.unwrap()["session_id"]
        .as_str()
        .unwrap()
        .to_string();
    let row = shop.row(&window).await;
    assert_eq!(row["holder"]["kind"], "person", "{row}");
    let held = agent
        .on(&window, "browser::evaluate", on_window.clone())
        .await;
    assert_eq!(held["held"], true, "{held}");
    shop.give_back().await;
    let done = agent.on(&window, "browser::evaluate", on_window).await;
    assert_eq!(done["ok"], true, "{done}");
}

#[tokio::test]
async fn a_sites_question_is_for_the_person_who_watches() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    let answer = |ask: Value| json!({ "ask_id": ask, "secret_answer": { "ok": true } });
    // Nobody is there but an agent that looks: it answers, as ever.
    agent.calls("browser::ask::get", json!({})).await;
    let asked = agent.clicks("Sure").await;
    assert_eq!(asked["asked"][0]["kind"], "confirm", "{asked}");
    let done = agent
        .calls(
            "browser::ask::answer",
            answer(asked["asked"][0]["id"].clone()),
        )
        .await;
    assert_eq!(done, json!({ "ok": true }));

    shop.person("browser::ask::get", json!({})).await;
    // After the one that was answered meanwhile.
    let asked = agent.clicks("Sure").await;
    let id = asked["asked"][1]["id"].clone();
    assert_eq!(shop.row(&shop.id).await["asks"], 1);
    let refused = agent
        .calls("browser::ask::answer", answer(id.clone()))
        .await;
    assert_eq!(
        (&refused["ok"], &refused["held"]),
        (&json!(false), &json!(true))
    );
    let words = refused["detail"].as_str().unwrap();
    assert!(
        words.starts_with("The person who watches this page was asked "),
        "{words}"
    );
    assert!(
        words.ends_with(" ago. Wait for them with `browser::handoff`."),
        "{words}"
    );
    let waits = agent.calls("browser::handoff", json!({ "timeout_ms": 20_000 }));
    let (waited, answered) = tokio::join!(waits, async {
        sleep(Duration::from_millis(600)).await;
        shop.person("browser::ask::answer", answer(id)).await
    });
    assert_eq!(answered, json!({ "ok": true }));
    assert_eq!(waited["confirmed"], true, "{waited}");
    let words = waited["detail"].as_str().unwrap();
    assert!(
        words.starts_with("The person answered what the page asked"),
        "{words}"
    );
    assert_eq!(shop.row(&shop.id).await["asks"], 0);
}

/// Two agents ask for something on one page, and one of them waits for the page.
#[tokio::test]
async fn a_page_is_free_once_all_is_done_that_was_asked_for_there() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let (one, other) = (Agent(&shop, "s_1"), Agent(&shop, "s_2"));
    let asks = |what: &str| json!({ "instructions": what, "timeout_ms": 0 });
    let mine = one.calls("browser::handoff", asks("Buy it")).await["handoff_id"].clone();
    let theirs = other.calls("browser::handoff", asks("Sign in")).await["handoff_id"].clone();
    assert!(mine.is_string() && theirs.is_string() && mine != theirs);
    let confirm = |id: &Value| {
        let done = json!({ "handoff_id": id });
        async { shop.person("browser::handoff::confirm", done).await }
    };
    let waits = async {
        let free = json!({ "timeout_ms": 20_000 });
        let told = one.calls("browser::handoff", free).await;
        (told, Instant::now())
    };
    let person = async {
        sleep(Duration::from_millis(500)).await;
        confirm(&mine).await;
        sleep(Duration::from_millis(1500)).await;
        // Who waits for that alone hears of the other.
        let args = json!({ "handoff_id": mine });
        let done = one.calls("browser::handoff", args).await;
        assert_eq!(done["confirmed"], true, "{done}");
        let words = done["detail"].as_str().unwrap();
        assert!(words.starts_with("The person said that it is done"));
        assert!(words.contains("(“Sign in”), and has not said"), "{words}");
        let last = Instant::now();
        confirm(&theirs).await;
        last
    };
    let ((told, came), last) = tokio::join!(waits, person);
    assert!(came > last, "not free yet: {told}");
    assert!(came - last < Duration::from_secs(3), "{:?}", came - last);
    assert_eq!(
        (&told["confirmed"], &told["via"], &told["handoff_id"]),
        (&json!(true), &json!("confirm_call"), &mine)
    );
    let words = told["detail"].as_str().unwrap();
    assert!(words.ends_with("see for yourself that it is."), "{words}");
    assert_eq!(one.clicks("Buy").await["ok"], true);
}

/// The person says that it is done, and the page still asks them something.
#[tokio::test]
async fn a_page_that_still_asks_the_person_is_not_the_agents_yet() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    let mut done = Value::Null;
    for (answers, wait) in [(true, 15_000), (false, 3_000)] {
        shop.watch(&shop.id, "phone").await;
        shop.person("browser::ask::get", json!({})).await;
        let ask = json!({ "instructions": "Buy it", "timeout_ms": wait });
        let waits = agent.calls("browser::handoff", ask);
        let person = async {
            shop.is_held_by(&shop.id, json!("asked"), Duration::from_secs(5))
                .await;
            let sure = json!({ "action": "click", "x": 60, "y": 125 });
            shop.person("browser::act", sure).await;
            let asked = shop.person("browser::ask::get", json!({})).await;
            let question = asked["asks"][0]["id"].clone();
            assert!(question.is_string(), "{asked}");
            let holder = shop.row(&shop.id).await["holder"].clone();
            let done = json!({ "handoff_id": holder["request"]["handoff_id"] });
            let confirmed = shop.person("browser::handoff::confirm", done).await;
            assert_eq!(confirmed["ok"], true, "{confirmed}");
            if answers {
                // Longer than a page that stands still is asked where it is.
                sleep(Duration::from_millis(3000)).await;
                let yes = json!({ "ask_id": question, "secret_answer": { "ok": true } });
                let answered = shop.person("browser::ask::answer", yes).await;
                assert_eq!(answered["ok"], true, "{answered}");
            }
            Instant::now()
        };
        let (told, last) = tokio::join!(waits, person);
        // Not before the answer, nor at the end of its time without a word.
        let after = last.elapsed();
        assert!(!answers || after < Duration::from_secs(2), "{after:?}");
        assert_eq!(
            (&told["confirmed"], &told["via"]),
            (&json!(true), &json!("confirm_call"))
        );
        let words = told["detail"].as_str().unwrap();
        assert_eq!(
            words.ends_with(" ago. Wait for them with `browser::handoff`."),
            !answers,
            "{words}"
        );
        done = told["handoff_id"].clone();
    }

    // The tab goes, and its question with it.
    let waits = agent.calls("browser::handoff", json!({ "timeout_ms": 20_000 }));
    let (told, closed) = tokio::join!(waits, async {
        sleep(Duration::from_millis(500)).await;
        shop.person("browser::sessions::stop", json!({})).await;
        Instant::now()
    });
    assert!(closed.elapsed() < Duration::from_secs(3), "{told}");
    assert_eq!(
        (&told["confirmed"], &told["detail"]),
        (&json!(false), &json!("The tab was closed."))
    );
    // What they did before that is done all the same.
    let late = json!({ "handoff_id": done });
    let late = agent.calls("browser::handoff", late).await;
    assert_eq!(late["confirmed"], true, "{late}");
    let words = late["detail"].as_str().unwrap();
    assert!(words.ends_with(", and the tab is closed now."), "{words}");
}

#[tokio::test]
async fn an_answer_that_the_page_did_not_get_is_none() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    shop.watch(&shop.id, "phone").await;
    shop.person("browser::ask::get", json!({})).await;
    let asks = json!({ "expression": "setTimeout(() => prompt('Name?'), 0)" });
    shop.person("browser::evaluate", asks).await;
    let start = Instant::now();
    let question = loop {
        let asked = shop.person("browser::ask::get", json!({})).await;
        if asked["asks"][0]["id"].is_string() {
            break asked["asks"][0]["id"].clone();
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{asked}");
        sleep(Duration::from_millis(100)).await;
    };
    let waits = agent.calls("browser::handoff", json!({ "timeout_ms": 15_000 }));
    let person = async {
        sleep(Duration::from_millis(500)).await;
        // Nothing for the page to read.
        let empty = shop.on(
            &shop.id,
            json!({ "ask_id": question, "secret_answer": { "ok": true }, "by": "person" }),
        );
        let refused = try_call(&shop.client, "browser::ask::answer", empty).await;
        refused.expect_err("it has no value");
        let goes = json!({ "url": serve_html(SHOP) });
        shop.person("browser::navigate", goes).await;
    };
    let (told, ()) = tokio::join!(waits, person);
    assert_eq!(told["confirmed"], false, "{told}");
    let words = told["detail"].as_str().unwrap();
    assert!(words.contains("did not answer it"), "{words}");
}

#[tokio::test]
async fn a_conversation_is_known_by_its_name() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let (asked, mut asks) = tokio::sync::mpsc::unbounded_channel();
    shop.client.register_function(
        "session::get",
        RegisterFunction::new(move |input: Value| {
            let id = input["session_id"].as_str().unwrap_or_default().to_string();
            let _ = asked.send(id.clone());
            let (title, parent) = match id.as_str() {
                "s_1" => ("Checkout redesign", ""),
                "s_1a" => ("Look at the form", "s_1"),
                _ => return Ok::<_, iii_sdk::errors::Error>(Value::Null),
            };
            let metadata = json!({ "parent_session_id": parent });
            Ok(json!({ "meta": { "session_id": id, "title": title, "metadata": metadata } }))
        }),
    );
    let mut started = shop.hears("browser::on-session-started").await;
    // From a shell, and from a turn, whose word wins.
    let url = serve_html(SHOP);
    let open = |conversation: &str| json!({ "url": url, "conversation_id": conversation });
    let first = call(&shop.client, "browser::sessions::start", open("s_1")).await;
    let turn = opentelemetry::Context::new().with_baggage([
        KeyValue::new("iii.session.id", "s_1a"),
        KeyValue::new("iii.session.name", "Look at the form"),
    ]);
    let second = call(&shop.client, "browser::sessions::start", open("s_9"))
        .with_context(turn)
        .await;
    let checkout = json!({ "id": "s_1", "name": "Checkout redesign" });
    for (tab, id) in [(&first, "s_1"), (&second, "s_1a")] {
        assert_eq!(started.recv().await.unwrap()["conversation_id"], id);
        let row = shop.row(tab["session_id"].as_str().unwrap()).await;
        assert_eq!(row["conversation_id"], id, "{row}");
        assert_eq!(row["conversation"], checkout);
        assert_eq!(row["holder"]["kind"], "agent", "{row}");
        assert_eq!(row["holder"]["conversation"], checkout);
    }
    // One of a conversation nobody knows has what it says.
    let row = shop.row(&shop.id).await;
    assert!(row.get("conversation_id").is_none() && row.get("conversation").is_none());
    for _ in 0..5 {
        shop.row(&shop.id).await;
    }
    let mut times = 0;
    while asks.try_recv().is_ok() {
        times += 1;
    }
    assert!(times <= 3, "asked for {times} names");

    // The sub-agent of a page that is its conversation's reads that it is its
    // own, and another reads whose it is.
    let id = first["session_id"].as_str().unwrap();
    let take = json!({ "session_id": id, "viewer_id": "phone", "by": "person" });
    call(&shop.client, "browser::sessions::take", take).await;
    let script = json!({ "expression": "1" });
    let sub = Agent(&shop, "s_1a")
        .on(id, "browser::evaluate", script.clone())
        .await;
    assert!(
        sub["detail"]
            .as_str()
            .unwrap()
            .contains("It comes back to you"),
        "{sub}"
    );
    let other = Agent(&shop, "s_2")
        .on(id, "browser::evaluate", script)
        .await;
    let words = other["detail"].as_str().unwrap();
    assert!(words.contains("it is of “Checkout redesign”."), "{words}");
}

#[tokio::test]
async fn no_agent_takes_a_page_or_gives_it_back() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    shop.take().await;
    let take = json!({ "viewer_id": "agent", "by": "person" });
    for (function, args) in [
        ("browser::sessions::take", take),
        ("browser::sessions::give_back", json!({ "by": "person" })),
    ] {
        let error = agent.try_on(&shop.id, function, args).await.unwrap_err();
        assert!(error.contains("only the person who watches"), "{error}");
    }
    // Nor by calling itself a person where that is asked.
    let act = json!({ "action": "click", "x": 60, "y": 30, "by": "person", "ghost_cursor": false });
    assert_eq!(agent.calls("browser::act", act).await["held"], true);
    let edit = json!({ "viewer_id": "agent", "field": "f1", "secret_edits": [] });
    let edited = agent.try_on(&shop.id, "browser::field::edit", edit).await;
    assert!(edited.unwrap_err().contains("Nothing was done"));
    assert_eq!(shop.row(&shop.id).await["holder"]["viewer_id"], "phone");
}

/// An agent in a shell brings nothing (`iii call`): only `by` makes a call a
/// person's, also of what no agent has a reason to call.
#[tokio::test]
async fn who_says_nothing_of_itself_is_an_agent() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    shop.take().await;
    let taken = shop.row(&shop.id).await["holder"].clone();
    let file = json!({ "n": 0, "name": "a.txt", "size": 1, "at": 0, "data": "YQ==" });
    for (function, args) in [
        (
            "browser::act",
            json!({ "action": "click", "x": 60, "y": 30, "ghost_cursor": false }),
        ),
        (
            "browser::field::edit",
            json!({ "viewer_id": "shell", "field": "f1", "secret_edits": [] }),
        ),
        ("browser::field::step", json!({ "step": 1 })),
        (
            "browser::ask::file",
            json!({ "ask_id": "a1", "secret_file": file }),
        ),
        ("browser::sessions::take", json!({ "viewer_id": "shell" })),
        ("browser::sessions::give_back", json!({})),
    ] {
        let called = try_call(&shop.client, function, shop.on(&shop.id, args)).await;
        let words = match &called {
            Ok(held) => {
                assert_eq!((&held["ok"], &held["held"]), (&json!(false), &json!(true)));
                held["detail"].as_str().unwrap_or_default()
            }
            Err(error) => error,
        };
        assert!(words.contains("Nothing was done"), "{function}: {called:?}");
        assert_eq!(shop.row(&shop.id).await["holder"], taken, "{function}");
    }
    assert_eq!(shop.title().await, "Cart");
}

/// Its time is over while a person types in it: it goes after them, and not at
/// once. The page that nobody has goes when its time is over.
#[tokio::test]
async fn a_tab_does_not_end_by_its_time_while_a_person_has_it() {
    let Some(shop) = Shop::in_a_hurry().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut stopped = shop.hears("browser::on-session-stopped").await;
    let start = json!({ "url": serve_html(SHOP), "ttl_ms": 5_000 });
    let mut tabs = Vec::new();
    for _ in 0..2 {
        let tab = call(&shop.client, "browser::sessions::start", start.clone()).await;
        tabs.push(tab["session_id"].as_str().unwrap().to_string());
    }
    let (theirs, other) = (&tabs[0], &tabs[1]);
    let began = Instant::now();
    shop.watch(theirs, "phone").await;
    let on_theirs = |args: Value| {
        let mut on = shop.on(theirs, args);
        on["by"] = json!("person");
        on
    };
    let take = on_theirs(json!({ "viewer_id": "phone" }));
    call(&shop.client, "browser::sessions::take", take).await;
    let first = timeout(Duration::from_secs(10), stopped.recv()).await;
    let first = first.expect("nobody closed it").unwrap();
    assert_eq!(
        (&first["session_id"], &first["reason"]),
        (&json!(other), &json!("expired"))
    );
    // Ten of their minutes without a touch are ten seconds here.
    while began.elapsed() < Duration::from_secs(8) {
        let key = on_theirs(json!({ "action": "press", "key": "Tab" }));
        call(&shop.client, "browser::act", key).await;
        sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(shop.row(theirs).await["holder"]["kind"], "person");

    let back = on_theirs(json!({}));
    call(&shop.client, "browser::sessions::give_back", back).await;
    let given = Instant::now();
    let agent = Agent(&shop, "s_1");
    let done = agent
        .on(theirs, "browser::evaluate", json!({ "expression": "1" }))
        .await;
    assert_eq!(done["ok"], true, "{done}");
    let last = timeout(Duration::from_secs(10), stopped.recv()).await;
    let last = last.expect("it stays for good").unwrap();
    assert_eq!(
        (&last["session_id"], &last["reason"]),
        (&json!(theirs), &json!("expired"))
    );
    // Two minutes for the agent.
    assert!(given.elapsed() > Duration::from_millis(1_900));
}

/// All that is private closes for good with the browser.
#[tokio::test]
async fn no_agent_clears_a_browser_while_a_person_has_a_private_page() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let private = json!({ "url": serve_html(SHOP), "incognito": true });
    let private = call(&shop.client, "browser::sessions::start", private).await;
    let private = private["session_id"].as_str().unwrap().to_string();
    let theirs = |more: Value| {
        shop.on(
            &private,
            json!({ "by": "person", "viewer_id": more["viewer"] }),
        )
    };
    let take = theirs(json!({ "viewer": "phone" }));
    call(&shop.client, "browser::sessions::take", take).await;
    let clear = "browser::clear-browser-data";
    let held = call(&shop.client, clear, json!({})).await;
    assert_eq!(held["held"], true, "{held}");
    assert_eq!(shop.row(&private).await["active"], true);
    let cleared = call(&shop.client, clear, json!({ "by": "person" })).await;
    assert_eq!(cleared["ok"], true, "{cleared}");
    assert_eq!(shop.row(&private).await, Value::Null);
}

/// The browser dies, and a private tab with it.
#[cfg(unix)]
#[tokio::test]
async fn who_waits_for_a_person_hears_that_the_browser_died() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut resolved = shop.hears("browser::on-handoff-resolved").await;
    let private = json!({ "url": serve_html(SHOP), "incognito": true });
    let private = call(&shop.client, "browser::sessions::start", private).await;
    let private = private["session_id"].as_str().unwrap().to_string();
    let agent = Agent(&shop, "s_1");
    let ask = json!({ "instructions": "Sign in", "timeout_ms": 40_000 });
    let waits = agent.on(&private, "browser::handoff", ask);
    let dies = async {
        shop.is_held_by(&private, json!("asked"), Duration::from_secs(10))
            .await;
        // `<host>-<pid>`
        let lock = shop.h.data_dir.join("data/browser/profile/SingletonLock");
        let lock = std::fs::read_link(lock).expect("the browser's lock");
        let pid = lock.to_str().unwrap().rsplit('-').next().unwrap().parse();
        // SAFETY: plain libc call on the Chromium that the worker above started.
        unsafe { libc::kill(pid.expect("a pid"), libc::SIGKILL) };
        Instant::now()
    };
    let (told, died) = tokio::join!(waits, dies);
    assert!(died.elapsed() < Duration::from_secs(15), "{told}");
    assert_eq!(
        (&told["confirmed"], &told["via"]),
        (&json!(false), &json!("cancelled")),
        "{told}"
    );
    assert!(
        told["detail"].as_str().unwrap().contains("closed"),
        "{told}"
    );
    let event = timeout(Duration::from_secs(5), resolved.recv()).await;
    let event = event.expect("nobody was told").unwrap();
    assert_eq!(event["handoff_id"], told["handoff_id"]);
}

/// Its page is on its way when the tab closes: there is nobody to ask then.
#[tokio::test]
async fn nobody_is_asked_in_a_tab_that_closed_while_it_woke() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut requested = shop.hears("browser::on-handoff-requested").await;
    // The next call for the tab starts a browser.
    shop.shell("browser::clear-browser-data", json!({})).await;
    let agent = Agent(&shop, "s_1");
    let ask = json!({ "instructions": "Sign in", "timeout_ms": 20_000 });
    let began = Instant::now();
    let asks = agent.try_on(&shop.id, "browser::handoff", ask);
    let closes = async {
        sleep(Duration::from_millis(100)).await;
        shop.shell("browser::sessions::stop", json!({})).await
    };
    let (asked, _) = tokio::join!(asks, closes);
    let error = asked.expect_err("it waits for a tab that is gone");
    assert!(error.contains("unknown session"), "{error}");
    assert!(began.elapsed() < Duration::from_secs(15));
    assert!(requested.try_recv().is_err());
}

#[tokio::test]
async fn a_run_stops_before_its_next_step() {
    let Some(shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut judged = a_judge(&shop.client);
    sleep(Duration::from_millis(300)).await;
    let agent = Agent(&shop, "s_1");
    let run = agent.calls(
        "browser::run",
        json!({ "goal": "Wait", "max_steps": 12, "timeout_ms": 20_000 }),
    );
    let (run, ()) = tokio::join!(run, async {
        for _ in 0..2 {
            judged.recv().await;
        }
        shop.take().await;
    });
    assert_eq!(
        (&run["status"], &run["held"]),
        (&json!("held"), &json!(true)),
        "{run}"
    );
    let words = run["reason"].as_str().unwrap();
    assert!(words.starts_with("Nothing more was done: "), "{words}");
    let steps = run["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1, "{run}");
    assert_eq!(run["page"]["title"], "Cart", "{run}");
}
