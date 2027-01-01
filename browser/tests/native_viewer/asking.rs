//! What a page asks (`browser::ask::*`): whoever watches answers with their
//! own device, a page nobody watches never stands still, and one question
//! takes one answer.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use iii_sdk::{Capture, ObserverHandle, RegisterFunction, Source};
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;

/// A tab, and what is heard of its questions.
struct Asking {
    client: IIIClient,
    id: String,
    events: UnboundedReceiver<Value>,
    observer: Option<ObserverHandle>,
    watched: u32,
}

impl Asking {
    /// With nobody who could answer.
    async fn alone(h: &Harness, url: &str) -> Self {
        let client = connect(h).await;
        let id = open(&client, url).await;
        let size = json!({ "session_id": id, "width": 412, "height": 760, "mobile": true });
        call(&client, "browser::resize", size).await;
        let (_, events) = tokio::sync::mpsc::unbounded_channel();
        Self {
            client,
            id,
            events,
            observer: None,
            watched: 0,
        }
    }

    async fn on(h: &Harness, url: &str) -> Self {
        let mut on = Self::alone(h, url).await;
        on.watch().await;
        on
    }

    async fn watch(&mut self) {
        let source =
            Source::function("browser::on-ask-event").args(json!({ "session_id": self.id }));
        let (events, observer) = self.hears(source).await;
        self.events = events;
        self.observer = Some(observer);
    }

    async fn hears(&mut self, source: Source) -> (UnboundedReceiver<Value>, ObserverHandle) {
        let (heard, events) = tokio::sync::mpsc::unbounded_channel();
        self.watched += 1;
        let hears = format!("iii::browser-test::ask-{}", self.watched);
        self.client.register_function(
            &hears,
            RegisterFunction::new(move |event: Value| {
                let _ = heard.send(event["output"].clone());
                Ok::<_, iii_sdk::errors::Error>(json!(null))
            }),
        );
        let observer = self
            .client
            .observe(source.capture([Capture::Output]), &hears);
        timeout(Duration::from_secs(30), observer.ready())
            .await
            .expect("observer not active in time")
            .expect("observer refused");
        (events, observer)
    }

    async fn leave(&mut self) {
        let observer = self.observer.take().expect("nobody watches");
        observer.dispose().await.expect("observer not disposed");
    }

    async fn page(&self, script: &str) -> Value {
        evaluate(&self.client, &self.id, script).await
    }

    /// Between two documents a page answers nothing.
    async fn arrives(&self, title: &str) {
        let ask = json!({ "session_id": self.id, "expression": "document.title" });
        let start = Instant::now();
        while call(&self.client, "browser::evaluate", ask.clone()).await["value"] != title {
            assert!(start.elapsed() < Duration::from_secs(10), "no {title}");
            sleep(Duration::from_millis(50)).await;
        }
    }

    async fn sleeps(&self, within: Duration) {
        let start = Instant::now();
        loop {
            let list = call(&self.client, "browser::sessions::list", json!({})).await;
            let tabs = list["sessions"].as_array().unwrap();
            let tab = tabs
                .iter()
                .find(|tab| tab["session_id"] == self.id.as_str());
            if tab.expect("the tab")["active"] == false {
                return;
            }
            assert!(start.elapsed() < within, "it never slept");
            sleep(Duration::from_millis(100)).await;
        }
    }

    /// A person's tap in the middle of what `script` finds.
    async fn tap(&self, script: &str) {
        let at = self
            .page(&format!(
                "(() => {{ const r = ({script}).getBoundingClientRect();\
                 return [r.x + r.width / 2, r.y + r.height / 2] }})()"
            ))
            .await;
        self.tap_at(at[0].as_f64().unwrap(), at[1].as_f64().unwrap())
            .await;
    }

    async fn tap_at(&self, x: f64, y: f64) {
        let tap =
            json!({ "session_id": self.id, "action": "click", "x": x, "y": y, "by": "person" });
        call(&self.client, "browser::act", tap).await;
    }

    /// What is open once it is as `is` wants.
    async fn asks(&mut self, what: &str, is: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let mut last = Value::Null;
        let found = timeout(Duration::from_secs(12), async {
            while let Some(event) = self.events.recv().await {
                assert_eq!(event["session_id"], self.id.as_str());
                let asks = event["asks"].as_array().expect("asks").clone();
                if is(&asks) {
                    return asks;
                }
                last = event;
            }
            unreachable!("the observer went")
        });
        match found.await {
            Ok(asks) => asks,
            Err(_) => panic!("not heard: {what}; the last: {last}"),
        }
    }

    /// The question of this kind that is open next.
    async fn ask(&mut self, kind: &str) -> Value {
        let asks = self
            .asks(kind, |asks| asks.iter().any(|ask| ask["kind"] == kind))
            .await;
        let ask = asks.into_iter().find(|ask| ask["kind"] == kind);
        ask.unwrap()
    }

    async fn nothing(&mut self) {
        self.asks("nothing", <[Value]>::is_empty).await;
    }

    async fn try_answer(&self, ask: &Value, answer: Value) -> Result<Value, String> {
        let answer = json!({
            "session_id": self.id,
            "ask_id": ask["id"],
            "secret_answer": answer,
            "by": "person",
        });
        try_call(&self.client, "browser::ask::answer", answer).await
    }

    async fn answer(&self, ask: &Value, answer: Value) -> bool {
        let answered = self.try_answer(ask, answer).await;
        answered.unwrap()["ok"].as_bool().unwrap()
    }

    async fn piece(&self, ask: &Value, file: Value) -> Result<Value, String> {
        let file = json!({ "session_id": self.id, "ask_id": ask["id"], "secret_file": file,
            "by": "person" });
        try_call(&self.client, "browser::ask::file", file).await
    }

    async fn done(self) {
        let stop = json!({ "session_id": self.id });
        call(&self.client, "browser::sessions::stop", stop).await;
        self.client.shutdown_async().await;
    }
}

fn piece(n: u32, name: &str, whole: &[u8], at: usize, end: usize) -> Value {
    json!({
        "n": n, "name": name, "mime": "text/plain", "size": whole.len(), "at": at,
        "data": STANDARD.encode(&whole[at..end]),
    })
}

const DIALOGS: &str = "<!doctype html><meta name=viewport content='width=device-width'>\
    <style>button{display:block;margin:8px;height:40px;width:200px}</style>\
    <button id=sure onclick=\"log.push(confirm('Remove Ana?\\nIt stays gone.'))\">Remove</button>\
    <button id=naming onclick=\"log.push(prompt('A new name', 'Ana'))\">Name</button>\
    <button id=three onclick=\"alert('one'), log.push(confirm('two')), log.push(prompt('three', 'x'))\">Three</button>\
    <input id=field><script>log = []; navigation.onnavigate = () => routed++; routed = 0; addEventListener('beforeunload', (event) => {\
      if (field.value) event.preventDefault() })</script>";

#[tokio::test]
async fn a_question_waits_for_who_watches_and_takes_one_answer() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let url = serve_html(DIALOGS);
    let site = url.trim_start_matches("http://").trim_end_matches('/');
    let mut on = Asking::on(&h, &url).await;
    // The tap is answered though the page stands still.
    timeout(Duration::from_secs(5), on.tap("sure"))
        .await
        .unwrap();
    let ask = on.ask("confirm").await;
    assert_eq!(ask["message"], "Remove Ana?\nIt stays gone.", "{ask}");
    assert_eq!((&ask["site"], &ask["by"]), (&json!(site), &json!("person")));
    assert!(
        ask.get("secure").is_none() && ask.get("often").is_none(),
        "{ask}"
    );
    let read = json!({ "session_id": on.id });
    let read = call(&on.client, "browser::ask::get", read).await;
    assert_eq!(read["asks"], json!([ask]));
    // Longer than a page waits that nobody watches.
    sleep(Duration::from_millis(1_800)).await;
    // An agent hears that it is a person's to answer, and does nothing.
    let act = json!({ "session_id": on.id, "action": "press", "key": "Tab" });
    let act = call(&on.client, "browser::act", act).await;
    assert_eq!(act["ok"], false, "{act}");
    assert_eq!(act["asked"][0]["kind"], "confirm", "{act}");
    assert_eq!(act["asked"][0]["answered"], Value::Null);
    assert_eq!(act["asked"][0]["id"], ask["id"]);
    // One answer, whoever gives it.
    let (one, other) = tokio::join!(
        on.answer(&ask, json!({ "ok": true })),
        on.answer(&ask, json!({ "ok": true })),
    );
    assert!(one != other, "{one} {other}");
    on.nothing().await;
    assert_eq!(on.page("log.splice(0)").await, json!([true]));

    on.tap("naming").await;
    let ask = on.ask("prompt").await;
    assert_eq!(
        (&ask["message"], &ask["secret_value"]),
        (&json!("A new name"), &json!("Ana"))
    );
    let missing = on.try_answer(&ask, json!({ "value": "Bia" })).await;
    assert!(missing.unwrap_err().contains("`ok`"));
    assert!(on.answer(&ask, json!({ "ok": true, "value": "Bia" })).await);
    on.nothing().await;
    assert_eq!(on.page("log.splice(0)").await, json!(["Bia"]));

    // The page asks again and again, and is told to stop.
    on.tap("three").await;
    let ask = on.ask("alert").await;
    assert_eq!(ask["often"], true, "{ask}");
    let start = Instant::now();
    assert!(on.answer(&ask, json!({ "ok": true, "again": false })).await);
    wait_for(&on.client, &on.id, "log.length === 2").await;
    // At once: with nobody to ask, each would stand for a second.
    assert!(start.elapsed() < Duration::from_millis(1500));
    assert_eq!(on.page("log.splice(0)").await, json!([false, null]));

    // It is asked whether to leave all the same, and stays when told so.
    on.tap("field").await;
    on.page("field.value = 'x'").await;
    let next =
        serve_html("<!doctype html><title>Next</title><button id=b onclick='alert(1)'>b</button>");
    let go = json!({ "session_id": on.id, "url": next });
    let went = call(&on.client, "browser::navigate", go.clone()).await;
    assert_eq!(
        went["asked"].as_array().unwrap().last().unwrap()["kind"],
        "leave",
        "{went}"
    );
    let ask = on.ask("leave").await;
    assert!(on.answer(&ask, json!({ "ok": false })).await);
    on.nothing().await;
    let kept = on.page("[field.value, routed, history.length]").await;
    assert_eq!((&kept[0], &kept[1]), (&json!("x"), &json!(1)), "{kept}");
    let start = Instant::now();
    let again = json!({ "session_id": on.id, "action": "reload" });
    let again = call(&on.client, "browser::history", again).await;
    assert_eq!(again["moved"], false, "{again}");
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    let ask = on.ask("leave").await;
    assert!(on.answer(&ask, json!({ "ok": false })).await);
    on.nothing().await;
    call(&on.client, "browser::navigate", go).await;
    let ask = on.ask("leave").await;
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    on.arrives("Next").await;
    // Another page may ask again.
    on.tap("b").await;
    let ask = on.ask("alert").await;
    assert!(ask.get("often").is_none(), "{ask}");
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    on.done().await;
}

/// The viewer of a page may not know of questions: the page goes on all the
/// same, and the agent hears what was asked.
// A grid of tabs shows that a page asks, and answers for nobody.
#[tokio::test]
async fn how_many_questions_wait_is_told_with_the_tab() {
    // The two minutes of an agent's page are two seconds.
    let Some(h) = boot_with("", &[("BROWSER_TEST_HOLDS_FASTER", "60")]).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Asking::alone(&h, &serve_html(DIALOGS)).await;
    let (mut updated, _observer) = on
        .hears(Source::function("browser::on-session-updated"))
        .await;
    let row = async |on: &Asking, what: &str| {
        let list = call(&on.client, "browser::sessions::list", json!({})).await;
        list["sessions"][0][what].clone()
    };
    // Once nobody has the page, nothing else has the worker look again.
    while row(&on, "holder").await != json!(null) {
        sleep(Duration::from_millis(100)).await;
    }
    // The next number that is not the one before.
    let mut last = json!(0);
    let mut next = async || {
        let other = async {
            loop {
                let event = updated.recv().await.expect("the observer went");
                if event["asks"] != last {
                    assert_eq!(event["holder"], json!(null), "{event}");
                    last = event["asks"].clone();
                    return last.clone();
                }
            }
        };
        timeout(Duration::from_secs(3), other).await.ok()
    };
    // Nobody watches: the page goes on by itself, and nothing waits.
    on.tap_at(60.0, 28.0).await;
    assert_eq!(next().await, None);

    on.watch().await;
    for ok in [true, false] {
        on.tap_at(60.0, 28.0).await;
        let ask = on.ask("confirm").await;
        assert_eq!(next().await, Some(json!(1)));
        assert_eq!(row(&on, "asks").await, 1);
        assert!(on.answer(&ask, json!({ "ok": ok })).await);
        assert_eq!(next().await, Some(json!(0)));
        assert_eq!(row(&on, "asks").await, 0);
        on.nothing().await;
    }
    // One after another is one that waits.
    on.tap_at(60.0, 124.0).await;
    assert_eq!(next().await, Some(json!(1)));
    for kind in ["alert", "confirm", "prompt"] {
        let ask = on.ask(kind).await;
        let answer = json!({ "ok": true, "value": "Ana" });
        assert!(on.answer(&ask, answer).await);
    }
    assert_eq!(next().await, Some(json!(0)));
    assert_eq!(row(&on, "asks").await, 0);
    let answered = json!([false, true, false, true, "Ana"]);
    assert_eq!(on.page("log").await, answered);
    on.done().await;
}

#[tokio::test]
async fn a_page_with_nobody_to_ask_never_stands_still() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let on = Asking::alone(&h, &serve_html(DIALOGS)).await;
    let viewer = json!({ "session_id": on.id, "viewer_id": "phone", "lease_ms": 60_000 });
    call(&on.client, "browser::screencast::start", viewer).await;
    let start = Instant::now();
    let at = on
        .page("(({x, y}) => [x + 20, y + 20])(three.getBoundingClientRect())")
        .await;
    let act = json!({ "session_id": on.id, "action": "click", "x": at[0], "y": at[1] });
    let act = call(&on.client, "browser::act", act).await;
    let took = start.elapsed();
    assert!(took < Duration::from_secs(6), "{took:?}");
    let answered = |kind: &str, message: &str, ok: bool| json!({ "kind": kind, "message": message, "answered": { "ok": ok } });
    let want = json!([
        answered("alert", "one", true),
        answered("confirm", "two", false),
        answered("prompt", "three", false),
    ]);
    assert_eq!(act["asked"], want, "{act}");
    assert_eq!(on.page("log.splice(0)").await, json!([false, null]));

    let detail = act["detail"].as_str().unwrap();
    assert!(detail.contains("browser::ask::answer"), "{detail}");

    // A page keeps what is not saved from a click, not from who says where to go.
    on.page("field.value = 'x'").await;
    let next = serve_html("<!doctype html><title>Next</title>");
    on.page(&format!(
        "naming.onclick = () => {{ location.href = '{next}' }}"
    ))
    .await;
    let link = on
        .page("(({x, y}) => [x + 20, y + 20])(naming.getBoundingClientRect())")
        .await;
    let act = json!({ "session_id": on.id, "action": "click", "x": link[0], "y": link[1] });
    let act = call(&on.client, "browser::act", act).await;
    let leave = |ok: bool| json!([{ "kind": "leave", "answered": { "ok": ok } }]);
    assert_eq!(act["asked"], leave(false), "{act}");
    let detail = act["detail"].as_str().unwrap();
    assert!(detail.contains("browser::navigate"), "{detail}");
    assert_eq!(on.page("field.value").await, "x");
    // Nor from a click after a step within the page, which left nothing.
    on.page("history.pushState(null, '', '#step'), field.value = 'x'")
        .await;
    let back = json!({ "session_id": on.id, "action": "back" });
    let back = call(&on.client, "browser::history", back).await;
    assert_eq!(back["moved"], true, "{back}");
    let act = json!({ "session_id": on.id, "action": "click", "x": link[0], "y": link[1] });
    let act = call(&on.client, "browser::act", act).await;
    assert_eq!(act["asked"], leave(false), "{act}");
    let start = Instant::now();
    let go = json!({ "session_id": on.id, "url": next });
    let went = call(&on.client, "browser::navigate", go).await;
    assert_eq!(
        (&went["ok"], &went["title"]),
        (&json!(true), &json!("Next")),
        "{went}"
    );
    assert_eq!(went["asked"], leave(true));
    let back = json!({ "session_id": on.id, "action": "back" });
    call(&on.client, "browser::history", back).await;
    on.tap("field").await;
    on.page("field.value = 'x'").await;
    let again = json!({ "session_id": on.id, "action": "reload" });
    let again = call(&on.client, "browser::history", again).await;
    assert_eq!(
        (&again["moved"], &again["asked"]),
        (&json!(true), &leave(true)),
        "{again}"
    );
    assert_eq!(on.page("field.value").await, "");
    assert!(
        start.elapsed() < Duration::from_secs(8),
        "{:?}",
        start.elapsed()
    );

    // An agent that knows better answers in time, by the id it reads.
    let start = Instant::now();
    let clicked = {
        let click = json!({ "session_id": on.id, "action": "click", "x": at[0], "y": 28 });
        let client = on.client.clone();
        tokio::spawn(async move { call(&client, "browser::act", click).await })
    };
    let ask = loop {
        let read = json!({ "session_id": on.id });
        let read = call(&on.client, "browser::ask::get", read).await;
        if let Some(ask) = read["asks"].get(0) {
            break ask.clone();
        }
        assert!(start.elapsed() < Duration::from_secs(20));
    };
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    clicked.await.unwrap();
    assert_eq!(on.page("log.splice(0)").await, json!([true]));
    on.done().await;
}

const CHOICES: &str = "<!doctype html><meta name=viewport content='width=device-width'>\
    <style>select,input{display:block;margin:8px 0;width:200px}</style>\
    <label>Country <select id=country><option value=''>Choose</option><optgroup label=Europe>\
      <option>Portugal</option><option disabled>Atlantis</option></optgroup>\
      <option hidden>Hidden</option><option>Brazil</option></select></label>\
    <select id=toppings aria-label=Toppings multiple><option selected>Basil<option>Olives<option>Onion<option hidden selected>Salt</select>\
    <label>Day <input id=day type=date min=2026-01-01 value=2026-12-24></label>\
    <label for=paint>Paint</label><input id=paint type=color value='#112233' list=paints style='opacity:0'>\
    <datalist id=paints><option value='#1E90FF'><option value=red></datalist>\
    <select id=own><option>Drawn by the page</select><select id=late><option>Loading</select>\
    <script>log = []; own.onmousedown = (event) => event.preventDefault();\
      for (const type of ['input', 'change']) addEventListener(type, ({ target }) =>\
        log.push(`${type} ${target.id}=${target.multiple ? [...target.selectedOptions].map((o) => o.value) : target.value}`))</script>";

#[tokio::test]
async fn a_list_a_date_and_a_colour_are_chosen_from_afar() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let url = serve_html(CHOICES);
    let mut on = Asking::on(&h, &url).await;
    on.tap("country").await;
    let ask = on.ask("list").await;
    assert_eq!(ask["label"], "Country", "{ask}");
    assert_eq!(
        (&ask["multiple"], &ask["by"]),
        (&json!(false), &json!("person"))
    );
    assert_eq!(
        ask["options"],
        json!([
            { "i": 0, "text": "Choose", "selected": true },
            { "i": 1, "text": "Portugal", "group": "Europe" },
            { "i": 2, "text": "Atlantis", "group": "Europe", "disabled": true },
            { "i": 4, "text": "Brazil" },
        ])
    );
    assert_eq!(ask["rect"][2], 200.0, "{ask}");
    let several = on
        .try_answer(&ask, json!({ "ok": true, "picked": [1, 4] }))
        .await;
    assert!(several.unwrap_err().contains("one option"));
    assert!(on.answer(&ask, json!({ "ok": true, "picked": [4] })).await);
    on.nothing().await;
    let changes = json!(["input country=Brazil", "change country=Brazil"]);
    assert_eq!(on.page("log.splice(0)").await, changes);
    assert_eq!(on.page("document.activeElement.id").await, "country");

    on.tap("toppings").await;
    let ask = on.ask("list").await;
    assert_eq!(
        (&ask["label"], &ask["multiple"]),
        (&json!("Toppings"), &json!(true))
    );
    assert!(
        on.answer(&ask, json!({ "ok": true, "picked": [1, 2] }))
            .await
    );
    on.nothing().await;
    let changes = json!([
        "input toppings=Olives,Onion,Salt",
        "change toppings=Olives,Onion,Salt"
    ]);
    assert_eq!(on.page("log.splice(0)").await, changes);

    // What a field keeps to itself is not in a question about it.
    on.page("day.autocomplete = 'new-password'").await;
    on.tap("day").await;
    let ask = on.ask("date").await;
    assert_eq!(ask["secret_value"], "", "{ask}");
    assert!(on.answer(&ask, json!({ "ok": false })).await);
    on.nothing().await;
    on.page("day.replaceWith(day.cloneNode())").await;
    on.page("day.autocomplete = ''").await;

    // Nothing chosen changes nothing.
    on.tap("day").await;
    let ask = on.ask("date").await;
    assert_eq!(
        (&ask["type"], &ask["secret_value"]),
        (&json!("date"), &json!("2026-12-24"))
    );
    assert_eq!(
        (&ask["min"], &ask["max"]),
        (&json!("2026-01-01"), &json!(""))
    );
    let wrong = on
        .try_answer(&ask, json!({ "ok": true, "value": "Christmas" }))
        .await;
    assert!(!wrong.unwrap_err().contains("Christmas"));
    assert!(on.answer(&ask, json!({ "ok": false })).await);
    on.nothing().await;
    assert_eq!(on.page("log.splice(0)").await, json!([]));
    on.tap("day").await;
    let ask = on.ask("date").await;
    assert!(
        on.answer(&ask, json!({ "ok": true, "value": "2026-12-29" }))
            .await
    );
    on.nothing().await;
    let changes = json!(["input day=2026-12-29", "change day=2026-12-29"]);
    assert_eq!(on.page("log.splice(0)").await, changes);

    // By its label, as an unseen field of a page's own design is.
    on.tap("document.querySelector('[for=paint]')").await;
    let ask = on.ask("color").await;
    assert_eq!(ask["suggestions"], json!(["#1e90ff"]), "{ask}");
    assert!(
        on.answer(&ask, json!({ "ok": true, "value": "#1E90FF" }))
            .await
    );
    on.nothing().await;
    assert_eq!(on.page("log.splice(0)[1]").await, "change paint=#1e90ff");

    // A page that fills its list once it is opened, and then draws it anew.
    on.tap("late").await;
    on.ask("list").await;
    on.page("late.innerHTML = '<option>Red<option>Green', true")
        .await;
    let full = on
        .asks("the whole list", |asks| {
            asks.iter().any(|ask| ask["options"][1]["text"] == "Green")
        })
        .await;
    on.page("late.innerHTML = '<option>None<option>Red<option>Green', true")
        .await;
    let green = full[0]["options"][1]["i"].clone();
    assert!(
        on.answer(&full[0], json!({ "ok": true, "picked": [green] }))
            .await
    );
    on.nothing().await;
    assert_eq!(on.page("late.value").await, "Green");

    // Two of the same words, drawn anew: the one that was meant, by its group
    // and its place in it.
    let twins = "<option>Any<optgroup label=Tea><option value=t1>Other</optgroup>\
        <optgroup label=Coffee><option value=c1>Other<option value=c2>Other</optgroup>";
    let draw = format!("late.innerHTML = '{twins}', true");
    for (at, value) in [(1, "t1"), (2, "c1"), (3, "c2")] {
        on.page(&draw).await;
        on.tap("late").await;
        let ask = on.ask("list").await;
        on.page(&draw).await;
        let picked = ask["options"][at]["i"].clone();
        assert!(
            on.answer(&ask, json!({ "ok": true, "picked": [picked] }))
                .await
        );
        on.nothing().await;
        assert_eq!(on.page("late.value").await, value, "{ask}");
    }
    // One of them went: which of the two is left, nobody can tell.
    on.page(&draw).await;
    on.tap("late").await;
    let ask = on.ask("list").await;
    on.page("late.innerHTML = late.innerHTML.replace('<option value=\"c1\">Other</option>', ''), late.selectedIndex = 0, true")
        .await;
    let picked = ask["options"][2]["i"].clone();
    assert!(
        !on.answer(&ask, json!({ "ok": true, "picked": [picked] }))
            .await
    );
    on.nothing().await;
    assert_eq!(on.page("late.value").await, "Any");

    // One beyond what is offered, chosen: its own place counts, not the one it
    // has among the others offered.
    on.page("late.innerHTML = '<option>Same'.repeat(5002), late.selectedIndex = 5001, true")
        .await;
    on.tap("late").await;
    let ask = on.ask("list").await;
    assert_eq!(ask["options"].as_array().unwrap().len(), 5_000);
    on.page("late.innerHTML = '<option>Same'.repeat(5002), true")
        .await;
    let picked = ask["options"][4_999]["i"].clone();
    assert!(
        on.answer(&ask, json!({ "ok": true, "picked": [picked] }))
            .await
    );
    on.nothing().await;
    assert_eq!(on.page("late.selectedIndex").await, 5_001);

    // A hidden one keeps its state, whoever has its words.
    let draw =
        "toppings.innerHTML = '<option>Olives<option hidden selected>Olives<option>Salt', true";
    on.page(draw).await;
    on.tap("toppings").await;
    let ask = on.ask("list").await;
    assert_eq!(ask["options"].as_array().unwrap().len(), 2, "{ask}");
    on.page(draw).await;
    let picked = ask["options"][1]["i"].clone();
    assert!(
        on.answer(&ask, json!({ "ok": true, "picked": [picked] }))
            .await
    );
    on.nothing().await;
    let chosen = "[...toppings.options].map((one) => one.selected)";
    assert_eq!(on.page(chosen).await, json!([false, true, true]));
    on.page(
        "toppings.innerHTML = '<option>Cheese<option>Olives<option>Onion', log.splice(0), true",
    )
    .await;
    on.page("late.innerHTML = '<option>None<option>Red<option selected>Green', true")
        .await;

    // An option that comes from another list is one of this list's, whatever
    // its number was there.
    on.tap("country").await;
    on.ask("list").await;
    on.page("country.append(toppings.options[1]), true").await;
    let more = on
        .asks("the option that came", |asks| {
            let options = asks[0]["options"].as_array();
            let options = options.map_or(&[][..], Vec::as_slice);
            options.iter().any(|option| option["text"] == "Olives")
        })
        .await;
    let options = more[0]["options"].as_array().unwrap();
    assert_eq!(options.len(), 5, "{}", more[0]);
    let came = options.last().unwrap()["i"].clone();
    let answer = json!({ "ok": true, "picked": [came] });
    assert!(on.answer(&more[0], answer).await);
    on.nothing().await;
    assert_eq!(on.page("country.value").await, "Olives");

    // The page draws a list of its own there, and says so at the field, around
    // it, or for the whole page.
    for script in [
        "late.parentNode.onmousedown = (event) => event.preventDefault()",
        "late.parentNode.onmousedown = null, onmousedown = (event) => event.preventDefault()",
    ] {
        on.page(&format!("{script}, true")).await;
        on.tap("late").await;
        let get = json!({ "session_id": on.id });
        let open = call(&on.client, "browser::ask::get", get).await;
        assert_eq!(open["asks"], json!([]), "{script}");
    }
    // One that only keeps its events to itself has the browser's.
    on.page("onmousedown = null, late.parentNode.onmousedown = (event) => event.stopPropagation(), true").await;
    on.tap("late").await;
    let ask = on.ask("list").await;
    assert_eq!(ask["options"][2]["text"], "Green", "{ask}");
    assert!(on.answer(&ask, json!({ "ok": false })).await);
    on.nothing().await;
    on.tap("own").await;
    // The next field of the page is one to choose from, too.
    on.page("country.focus(), log.splice(0), true").await;
    let step = json!({ "session_id": on.id, "step": 1, "by": "person" });
    call(&on.client, "browser::field::step", step).await;
    let ask = on.ask("list").await;
    assert_eq!(ask["label"], "Toppings", "{ask}");
    // What went with its page asks nothing more.
    let away = json!({ "session_id": on.id, "url": serve_html("<!doctype html>") });
    call(&on.client, "browser::navigate", away).await;
    on.nothing().await;
    assert!(!on.answer(&ask, json!({ "ok": true, "picked": [1] })).await);
    on.done().await;
}

/// Chromium numbers the documents of each site from the start: that of the next
/// page is often the number of the one before.
#[tokio::test]
async fn a_question_goes_with_its_page_to_another_site() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let page = |title: &str, options: &str| {
        let page = format!(
            "<!doctype html><title>{title}</title><meta name=viewport content='width=device-width'>\
             <select id=s style='width:200px;height:40px'>{options}</select>"
        );
        serve_html(Box::leak(page.into_boxed_str()))
    };
    // The first of a tab has the empty page before it.
    let mut on = Asking::on(&h, &page("First", "<option>None")).await;
    let one = other_site(&page("One", "<option>May<option>June"));
    let go = json!({ "session_id": on.id, "url": one });
    call(&on.client, "browser::navigate", go).await;
    on.arrives("One").await;
    on.tap("s").await;
    let old = on.ask("list").await;
    let go = json!({ "session_id": on.id, "url": page("Two", "<option>Rome<option>Lima") });
    call(&on.client, "browser::navigate", go).await;
    on.arrives("Two").await;
    on.nothing().await;
    on.tap("s").await;
    let new = on.ask("list").await;
    assert_ne!(new["id"], old["id"]);
    assert_eq!(new["options"][1]["text"], "Lima");
    assert!(!on.answer(&old, json!({ "ok": true, "picked": [1] })).await);
    assert!(on.answer(&new, json!({ "ok": true, "picked": [1] })).await);
    on.nothing().await;
    assert_eq!(on.page("s.value").await, "Lima");
    on.done().await;
}

#[tokio::test]
async fn a_frame_of_another_site_asks_too() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let inner = serve_html(
        "<!doctype html><body style='margin:0'><select id=s aria-label=Month style='height:40px;width:100px'>\
         <option>May<option>June</select><input type=file id=f aria-label=Proof style='height:40px'>\
         <button id=b style='height:40px;width:90px' onclick=\"alert('inside')\">b</button>\
         <script>const say = (what) => parent.postMessage(what, '*');\
         s.onchange = () => say(s.value); f.oncancel = () => say('cancel');\
         f.onchange = async () => say(f.files[0].name + ':' + await f.files[0].text())</script>",
    );
    let other = other_site(&inner);
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'><body style='margin:0'>\
         <iframe src='{other}' style='position:absolute;left:10px;top:100px;width:380px;height:200px;border:0'></iframe>\
         <script>log = []; onmessage = ({{ data }}) => log.push(data)</script>"
    );
    let mut on = Asking::on(&h, &serve_html(Box::leak(page.into_boxed_str()))).await;
    sleep(Duration::from_millis(500)).await;
    on.tap_at(30.0, 120.0).await;
    let ask = on.ask("list").await;
    let site = other.trim_start_matches("http://").trim_end_matches('/');
    assert_eq!(
        (&ask["label"], &ask["site"]),
        (&json!("Month"), &json!(site))
    );
    let ask = match ask["rect"].is_array() {
        true => ask,
        false => on
            .asks("its place", |asks| asks[0]["rect"].is_array())
            .await[0]
            .clone(),
    };
    assert_eq!(ask["rect"], json!([10.0, 100.0, 100.0, 40.0]), "{ask}");
    assert!(on.answer(&ask, json!({ "ok": true, "picked": [1] })).await);
    on.nothing().await;
    wait_for(&on.client, &on.id, "log.join() === 'June'").await;

    on.tap_at(140.0, 120.0).await;
    let ask = on.ask("file").await;
    assert_eq!(
        (&ask["label"], &ask["multiple"]),
        (&json!("Proof"), &json!(false))
    );
    on.piece(&ask, piece(0, "proof.txt", b"Ana was here", 0, 12))
        .await
        .unwrap();
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    on.nothing().await;
    wait_for(&on.client, &on.id, "log[1] === 'proof.txt:Ana was here'").await;

    on.done().await;
}

const FILES: &str = "<!doctype html><meta name=viewport content='width=device-width'>\
    <style>input,button{display:block;margin:8px 0;width:300px;height:40px}</style>\
    <label>Photos <input id=photos type=file accept='image/*,.pdf' multiple></label>\
    <input id=album type=file webkitdirectory aria-label=Album>\
    <button id=one>Attach</button><script>log = [];\
    const show = async ({ target }) => { const all = [];\
      for (const file of target.files) all.push([file.webkitRelativePath || file.name, file.type, file.size, (await file.text()).slice(0, 9)]);\
      log.push(all.sort()) };\
    for (const field of [photos, album]) { field.onchange = show; field.oncancel = () => log.push('cancel') }\
    one.onclick = () => { const field = document.createElement('input'); field.type = 'file';\
      field.setAttribute('capture', ''); field.onchange = show; field.click() }</script>";

#[tokio::test]
async fn a_file_comes_in_pieces_and_goes_with_its_tab() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let kept = |h: &Harness| {
        let owner = format!("iii-browser-upload-{}-", h.worker.id());
        let entries = std::fs::read_dir(h.data_dir.join("data/browser/uploads"))
            .unwrap()
            .flatten();
        entries
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(&owner))
            .count()
    };
    let mut on = Asking::on(&h, &serve_html(FILES)).await;
    on.tap("photos").await;
    let ask = on.ask("file").await;
    assert_eq!(
        (&ask["label"], &ask["multiple"]),
        (&json!("Photos"), &json!(true))
    );
    assert_eq!(
        (&ask["accept"], &ask["folder"]),
        (&json!(["image/*", ".pdf"]), &json!(false))
    );
    assert!(ask.get("capture").is_none(), "{ask}");
    assert!(on.answer(&ask, json!({ "holding": true })).await);

    let long: Vec<u8> = (0..900_000u32).map(|i| b'a' + (i % 26) as u8).collect();
    let half = 512 * 1024;
    let first = piece(0, "../../etc/a long name.jpg", &long, 0, half);
    on.piece(&ask, first.clone()).await.unwrap();
    // The answer was lost, and it is sent again.
    on.piece(&ask, first).await.unwrap();
    let early = on.try_answer(&ask, json!({ "ok": true })).await;
    assert!(early.unwrap_err().contains("not whole"));
    let gap = on
        .piece(&ask, piece(0, "a", &long, half + 10, long.len()))
        .await;
    assert!(gap.unwrap_err().contains(&format!("at {half}")));
    let rest = piece(0, "a", &long, half, long.len());
    on.piece(&ask, rest.clone()).await.unwrap();
    on.piece(&ask, rest).await.unwrap();
    on.piece(&ask, piece(1, "empty.txt", b"", 0, 0))
        .await
        .unwrap();
    let mut huge = piece(2, "huge.bin", b"x", 0, 1);
    huge["size"] = json!(201 * 1024 * 1024);
    assert!(on.piece(&ask, huge).await.unwrap_err().contains("200 MB"));
    let mut wide = piece(2, "wide.bin", &long, 0, half + 1);
    wide["size"] = json!(half + 1);
    assert!(on.piece(&ask, wide).await.unwrap_err().contains("512 KiB"));
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    on.nothing().await;
    wait_for(&on.client, &on.id, "log.length === 1").await;
    let files = json!([
        [
            ".._.._etc_a long name.jpg",
            "image/jpeg",
            900_000,
            "abcdefghi"
        ],
        ["empty.txt", "text/plain", 0, ""],
    ]);
    assert_eq!(on.page("log.splice(0)[0]").await, files);
    assert!(
        !on.piece(&ask, piece(0, "a", b"x", 0, 1)).await.unwrap()["ok"]
            .as_bool()
            .unwrap()
    );

    // A choice that stopped halfway, and then another one, of fewer.
    on.tap("photos").await;
    let ask = on.ask("file").await;
    for whole in [&b"one"[..], b"two"] {
        let n = u32::from(whole == b"two");
        on.piece(&ask, piece(n, "old.txt", whole, 0, 3))
            .await
            .unwrap();
    }
    on.piece(&ask, piece(2, "old.bin", &long, 0, half))
        .await
        .unwrap();
    on.piece(&ask, piece(0, "new.txt", b"new", 0, 3))
        .await
        .unwrap();
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    on.nothing().await;
    wait_for(&on.client, &on.id, "log.length === 1").await;
    let files = json!([["new.txt", "text/plain", 3, "new"]]);
    assert_eq!(on.page("log.splice(0)[0]").await, files);

    on.tap("album").await;
    let ask = on.ask("file").await;
    assert_eq!(ask["folder"], true, "{ask}");
    for name in [
        "../a.txt",
        "/etc/a.txt",
        "photos/../../a.txt",
        "photos//a.txt",
        "C:/a.txt",
    ] {
        let refused = on.piece(&ask, piece(0, name, b"x", 0, 1)).await;
        assert!(refused.unwrap_err().contains("inside its folder"), "{name}");
    }
    on.piece(&ask, piece(0, "photos/2026/a.txt", b"one", 0, 3))
        .await
        .unwrap();
    on.piece(&ask, piece(1, "photos/b?.txt", b"two", 0, 3))
        .await
        .unwrap();
    // The same name, once it is one of a file's.
    on.piece(&ask, piece(2, "photos/b*.txt", b"three", 0, 5))
        .await
        .unwrap();
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    on.nothing().await;
    wait_for(&on.client, &on.id, "log.length === 1").await;
    let files = json!([
        ["photos/2026/a.txt", "text/plain", 3, "one"],
        ["photos/b_ (1).txt", "text/plain", 5, "three"],
        ["photos/b_.txt", "text/plain", 3, "two"],
    ]);
    assert_eq!(on.page("log.splice(0)[0]").await, files);

    // A field that is not in the page at all, and nothing chosen.
    on.tap("one").await;
    let ask = on.ask("file").await;
    assert_eq!(ask["capture"], "environment", "{ask}");
    assert!(ask.get("rect").is_none(), "{ask}");
    on.piece(&ask, piece(0, "photo.jpg", b"jpeg", 0, 4))
        .await
        .unwrap();
    let several = on.piece(&ask, piece(1, "photo.jpg", b"jpeg", 0, 4)).await;
    assert!(several.unwrap_err().contains("one file"));
    assert_eq!(kept(&h), 4);
    assert!(on.answer(&ask, json!({ "ok": false })).await);
    on.nothing().await;
    assert_eq!(kept(&h), 3);
    on.tap("photos").await;
    let ask = on.ask("file").await;
    assert!(on.answer(&ask, json!({ "ok": false })).await);
    on.nothing().await;
    assert_eq!(on.page("log.splice(0)").await, json!(["cancel"]));

    // Files that are not wanted any more are not kept, those still on their way
    // neither, and none of what the page has goes for them.
    for _ in 0..20 {
        on.tap("photos").await;
        let ask = on.ask("file").await;
        let pieces = (0..6).map(|n| on.piece(&ask, piece(n, "late.bin", &long, 0, half)));
        let (_, closed) = tokio::join!(
            futures::future::join_all(pieces),
            on.answer(&ask, json!({ "ok": false }))
        );
        assert!(closed);
        on.nothing().await;
        assert_eq!(kept(&h), 3);
    }
    on.done().await;
    assert_eq!(kept(&h), 0);
}

/// The operator's rules hold for files that a person gives, as they do for an
/// agent's: those of the document that wants them, whatever page it is in.
#[tokio::test]
async fn a_site_that_may_have_no_files_is_given_none() {
    let rules = "  origin_policies:\n    localhost:\n      uploads: deny\n";
    let Some(h) = boot(rules).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    const FIELD: &str = "<!doctype html><title>Files</title><meta name=viewport content='width=device-width'>\
        <style>input,iframe{display:block;margin:0;width:300px;height:60px;border:0}</style>\
        <input id=proof type=file><script>said = []; proof.oncancel = () => said.push('nothing');\
        proof.onchange = async () => said.push(await proof.files[0].text());\
        if (parent !== window) setInterval(() => top.postMessage(said, '*'), 50)</script>";
    let field = serve_html(FIELD);
    let far = other_site(&field);
    let around = format!(
        "{FIELD}<iframe id=theirs src='{far}'></iframe>\
         <iframe id=ours sandbox='allow-scripts' src='data:text/html,{}'></iframe>\
         <script>heard = new Map(); onmessage = ({{ source, data }}) => heard.set(source, data)</script>",
        FIELD.replace('#', "%23").replace('\'', "&#39;")
    );
    let around = serve_html(around.leak());

    // In a page of the site's, by a person and by an agent.
    let mut on = Asking::on(&h, &far).await;
    on.tap("proof").await;
    wait_for(&on.client, &on.id, "said.length === 1").await;
    // The agent hears of what was asked before, and then of its own.
    let click = json!({ "session_id": on.id, "action": "click", "x": 150, "y": 30 });
    let act = call(&on.client, "browser::act", click.clone()).await;
    assert_eq!(act["asked"].as_array().unwrap().len(), 2, "{act}");
    let act = call(&on.client, "browser::act", click).await;
    let detail = act["detail"].as_str().unwrap();
    let why = "is denied by origin_policies (uploads)";
    assert!(
        detail.contains("wanted files") && detail.contains(why),
        "{act}"
    );
    let asked = act["asked"].as_array().unwrap();
    assert_eq!(asked.len(), 1, "{act}");
    assert!(asked.iter().all(|asked| {
        asked["kind"] == "file" && asked["answered"]["ok"] == false && asked["denied"].is_string()
    }));
    wait_for(&on.client, &on.id, "said.length === 3").await;

    // In a frame of another page, which itself may have them, as may one that
    // it made without an address.
    let to = json!({ "session_id": on.id, "url": around });
    call(&on.client, "browser::navigate", to).await;
    wait_for(&on.client, &on.id, "heard.size === 2").await;
    // The frames are followed a moment later.
    sleep(Duration::from_millis(500)).await;
    on.tap("theirs").await;
    wait_for(
        &on.client,
        &on.id,
        "heard.get(theirs.contentWindow)[0] === 'nothing'",
    )
    .await;
    for field in ["ours", "proof"] {
        on.tap(field).await;
        let ask = on.ask("file").await;
        on.piece(&ask, piece(0, "a.txt", b"Ana", 0, 3))
            .await
            .unwrap();
        assert!(on.answer(&ask, json!({ "ok": true })).await);
        on.nothing().await;
    }
    wait_for(
        &on.client,
        &on.id,
        "said[0] === 'Ana' && heard.get(ours.contentWindow)[0] === 'Ana'",
    )
    .await;

    // The rules change while the person chooses.
    let rule = async |on: &Asking, uploads: &str| {
        let settings = json!({ "browser": { "default_origin_policy": { "uploads": uploads } } });
        let settings = json!({ "id": "browser", "value": settings });
        call(&on.client, "configuration::set", settings).await;
        call(&on.client, "browser::on-config-change", json!({})).await;
    };
    let why = "is denied by default_origin_policy (uploads)";
    on.page("said.length = 0, true").await;
    for piece_first in [true, false] {
        rule(&on, "allow").await;
        on.tap("proof").await;
        let ask = on.ask("file").await;
        let file = piece(0, "a.txt", b"Ana", 0, 3);
        on.piece(&ask, file.clone()).await.unwrap();
        rule(&on, "deny").await;
        let refused = match piece_first {
            true => on.piece(&ask, file).await,
            false => on.try_answer(&ask, json!({ "ok": true })).await,
        };
        assert!(refused.unwrap_err().contains(why));
        on.nothing().await;
        assert!(!on.answer(&ask, json!({ "ok": true })).await);
    }
    assert_eq!(on.page("said").await, json!(["nothing", "nothing"]));
    on.done().await;
}

/// The camera covers the app, which watches nothing meanwhile.
#[tokio::test]
async fn files_are_chosen_with_nobody_watching() {
    const TIME: Duration = Duration::from_secs(16);
    let time = TIME.as_millis().to_string();
    let seed = "  inactive_after_ms: 2500\n  max_sessions: 2\n";
    let Some(h) = boot_with(seed, &[("BROWSER_TEST_ASK_WAITS_MS", &time)]).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let url = serve_html(
        "<!doctype html><title>Files</title><meta name=viewport content='width=device-width'>\
         <input id=proof type=file style='width:300px;height:40px'><input id=other type=file><script>\
         proof.onchange = async () => document.title = await proof.files[0].text();\
         proof.oncancel = () => document.title = 'Nothing'</script>",
    );
    let mut on = Asking::on(&h, &url).await;
    on.tap("proof").await;
    let ask = on.ask("file").await;
    assert!(on.answer(&ask, json!({ "holding": true })).await);
    on.leave().await;
    // Other tabs come, and one has to make room. They stay on no page: one that
    // arrives on its page counts as watched for a moment.
    for _ in 0..2 {
        call(&on.client, "browser::sessions::start", json!({})).await;
    }
    // Longer than somebody who went counts as watching.
    sleep(Duration::from_secs(13)).await;
    for (at, end) in [(0, 5), (5, 12)] {
        let piece = piece(0, "proof.txt", b"Ana was here", at, end);
        let taken = on.piece(&ask, piece).await.unwrap();
        assert_eq!(taken["ok"], true, "{at}: {taken}");
        // More folders of an agent's than a tab keeps.
        for _ in 0..17 {
            let files = json!([{ "name": "a.txt", "data": "YQ==" }]);
            let upload = json!({ "session_id": on.id, "selector": "#other", "files": files });
            call(&on.client, "browser::upload", upload).await;
        }
    }
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    wait_for(&on.client, &on.id, "document.title === 'Ana was here'").await;

    // Nobody comes back, and the page hears of it in the end.
    on.watch().await;
    on.tap("proof").await;
    let ask = on.ask("file").await;
    assert!(on.answer(&ask, json!({ "holding": true })).await);
    let start = Instant::now();
    on.leave().await;
    wait_for(&on.client, &on.id, "document.title === 'Nothing'").await;
    assert!(start.elapsed() >= TIME, "after {:?}", start.elapsed());
    assert!(!on.answer(&ask, json!({ "ok": true })).await);
    on.done().await;
}

/// Chromium has no history of a tab that slept: the worker opens the page of
/// before itself, and one that asks as it loads holds nobody up.
#[tokio::test]
async fn a_page_from_before_a_sleep_asks_and_holds_no_call() {
    let seed = "  inactive_after_ms: 2500\n";
    let Some(h) = boot(seed).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let asks = serve_html("<!doctype html><title>Asks</title><script>alert('Hello')</script>");
    let quiet = serve_html("<!doctype html><title>Quiet</title>");
    let mut on = Asking::on(&h, &quiet).await;
    let to = |url: &str| json!({ "session_id": on.id, "url": url });
    let (there, away) = (to(&asks), to(&quiet));
    call(&on.client, "browser::navigate", there).await;
    let ask = on.ask("alert").await;
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    on.nothing().await;
    on.arrives("Asks").await;
    call(&on.client, "browser::navigate", away).await;
    on.leave().await;
    on.sleeps(Duration::from_secs(30)).await;

    on.watch().await;
    let back = json!({ "session_id": on.id, "action": "back" });
    let start = Instant::now();
    let there = call(&on.client, "browser::history", back).await;
    let took = start.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?} {there}");
    assert_eq!(there["asked"][0]["kind"], "alert", "{there}");
    let ask = on.ask("alert").await;
    assert!(on.answer(&ask, json!({ "ok": true })).await);
    on.nothing().await;
    on.arrives("Asks").await;
    on.done().await;
}

/// Whoever began to choose files never came back.
#[tokio::test]
async fn a_tab_sleeps_once_nobody_chooses_files_any_more() {
    const TIME: Duration = Duration::from_secs(16);
    let time = TIME.as_millis().to_string();
    let seed = "  inactive_after_ms: 2500\n";
    let Some(h) = boot_with(seed, &[("BROWSER_TEST_ASK_WAITS_MS", &time)]).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let url = serve_html("<!doctype html><input id=proof type=file>");
    let mut on = Asking::on(&h, &url).await;
    on.tap("proof").await;
    let ask = on.ask("file").await;
    assert!(on.answer(&ask, json!({ "holding": true })).await);
    let start = Instant::now();
    on.leave().await;
    on.sleeps(TIME * 2).await;
    assert!(start.elapsed() >= TIME, "after {:?}", start.elapsed());
    on.done().await;
}

/// The page does what it can to hold the tab, and whoever answered goes.
#[tokio::test]
async fn a_page_cannot_hold_its_tab_with_questions() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let url = serve_html(
        "<!doctype html><title>Storm</title><meta name=viewport content='width=device-width'>\
         <style>button,select,input{display:block;margin:8px;width:200px;height:40px}</style>\
         <button id=storm onclick='for (let i = 0; i < 99; i++) alert(\"x\".repeat(9000))'>s</button>\
         <button id=once onclick=\"done = confirm('Still there?')\">o</button>\
         <select id=many></select><input id=field><input id=proof type=file oncancel='cancelled++'>\
         <script>cancelled = 0; many.innerHTML = '<option>One of far too many'.repeat(50000);\
         addEventListener('beforeunload', (event) => { if (field.value) event.preventDefault() })</script>",
    );
    let mut on = Asking::alone(&h, &url).await;
    // Nobody can choose for the page, which is the browser's again.
    on.tap("many").await;
    sleep(Duration::from_millis(600)).await;
    on.page("document.activeElement.blur()").await;
    let next = serve_html(
        "<!doctype html><title>Next</title><button id=endless onclick='for (;;) alert(1)'>e</button>",
    );
    let go = json!({ "session_id": on.id, "url": next });
    on.watch().await;
    on.tap("many").await;
    let ask = on.ask("list").await;
    // As many as fit, the one that is chosen among them.
    assert_eq!(ask["options"].as_array().unwrap().len(), 4_999);
    assert!(on.answer(&ask, json!({ "ok": false })).await);
    on.nothing().await;

    // The one who watched went, and the page is not left standing.
    on.tap("once").await;
    on.ask("confirm").await;
    on.leave().await;
    // It could have been a phone between two networks.
    sleep(Duration::from_secs(13)).await;
    assert_eq!(on.page("done").await, false);
    // Files are the browser's to ask for again, and this one has no window.
    on.tap("proof").await;
    wait_for(&on.client, &on.id, "cancelled === 1").await;

    // Many windows to come, and still the tab goes elsewhere at once.
    on.watch().await;
    on.tap("storm").await;
    for _ in 0..5 {
        let ask = on.ask("alert").await;
        assert_eq!(ask["message"].as_str().unwrap().chars().count(), 2_000);
        assert!(on.answer(&ask, json!({ "ok": true })).await);
    }
    let went = call(&on.client, "browser::navigate", go).await;
    assert!(went["error"].is_null(), "{went}");
    on.arrives("Next").await;
    on.nothing().await;
    // Without any end, it can at least be closed.
    on.tap("endless").await;
    on.ask("alert").await;
    timeout(Duration::from_secs(5), on.done()).await.unwrap();
}

/// What a finger over the video opens is asked about as well, and the hand is
/// free again once it was answered.
#[tokio::test]
async fn a_finger_over_the_video_is_asked_and_goes_on() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let page = "<!doctype html><meta name=viewport content='width=device-width'>\
        <style>body{margin:0;height:3000px}button,select,input{position:absolute;left:0;width:200px;height:50px;box-sizing:border-box}</style>\
        <button style='top:0' onclick=\"log.push(confirm('Sure?'))\">Sure</button>\
        <select id=many multiple aria-label=Many style='top:100px;height:80px' onchange='log.push(value)'>\
          <option>One<option>Two</select>\
        <input id=day type=date style='top:200px' onchange='log.push(value)'><script>log = []</script>";
    let (id, watcher) = phone_by_video(&client, &serve_html(page)).await;
    let mut on = Asking {
        client,
        id,
        events: tokio::sync::mpsc::unbounded_channel().1,
        observer: None,
        watched: 0,
    };
    on.watch().await;
    let tap = |y: u32| {
        format!("send('s', [[7, 100, {y}]], 0); await wait(40); send('e', [], 40); await wait(200)")
    };
    for round in 0..2 {
        move_fingers(&on.client, &watcher, &tap(25)).await;
        let ask = on.ask("confirm").await;
        assert_eq!(
            (&ask["message"], &ask["by"]),
            (&json!("Sure?"), &json!("person"))
        );
        // Taps on a page that stands still do not wait for it.
        move_fingers(&on.client, &watcher, &tap(225)).await;
        sleep(Duration::from_millis(500 * round)).await;
        assert!(on.answer(&ask, json!({ "ok": round == 0 })).await);
        wait_for(&on.client, &on.id, &format!("log.length === {}", round + 1)).await;
        on.asks("the end of the window", |asks| {
            asks.iter().all(|ask| ask["kind"] != "confirm")
        })
        .await;
        if let Ok(left) = timeout(Duration::from_millis(600), on.ask("date")).await {
            assert!(on.answer(&left, json!({ "ok": false })).await);
            on.nothing().await;
        }
    }
    assert_eq!(on.page("log.splice(0)").await, json!([true, false]));

    move_fingers(&on.client, &watcher, &tap(140)).await;
    let ask = on.ask("list").await;
    assert_eq!(ask["label"], "Many", "{ask}");
    assert!(on.answer(&ask, json!({ "ok": true, "picked": [1] })).await);
    on.nothing().await;
    move_fingers(&on.client, &watcher, &tap(225)).await;
    let ask = on.ask("date").await;
    assert_eq!(ask["rect"], json!([0.0, 200.0, 200.0, 50.0]), "{ask}");
    assert!(
        on.answer(&ask, json!({ "ok": true, "value": "2026-12-29" }))
            .await
    );
    on.nothing().await;
    wait_for(&on.client, &on.id, "log.join() === 'Two,2026-12-29'").await;
    let swipe = "send('s', [[7, 300, 650]], 0); for (let i = 1; i <= 12; i++)\
        { await wait(16); send('m', [[7, 300, 650 - i * 25]], i * 16) } send('e', [], 208)";
    move_fingers(&on.client, &watcher, swipe).await;
    wait_for(&on.client, &on.id, "scrollY > 250").await;
    on.done().await;
}

/// Between the end of a load and the read of the title, the page can ask: the
/// title waits for the answer, and whoever sent the tab there does not.
#[tokio::test]
async fn a_page_that_asks_once_it_is_loaded_holds_no_call() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let asks = serve_html(
        "<!doctype html><title>Asks</title><script>\
         onload = () => setTimeout(() => confirm('Stay signed in?'))</script>",
    );
    let quiet = serve_html("<!doctype html><title>Quiet</title>");
    let mut on = Asking::on(&h, &quiet).await;
    for i in 0..6 {
        for (function, input) in [
            (
                "browser::navigate",
                json!({ "session_id": on.id, "url": asks }),
            ),
            (
                "browser::history",
                json!({ "session_id": on.id, "action": "reload" }),
            ),
        ] {
            let start = Instant::now();
            let there = call(&on.client, function, input).await;
            let took = start.elapsed();
            assert!(took < Duration::from_secs(5), "{i}: {took:?} {there}");
            let ask = on.ask("confirm").await;
            assert!(on.answer(&ask, json!({ "ok": true })).await);
            on.nothing().await;
        }
        let to = json!({ "session_id": on.id, "url": quiet });
        call(&on.client, "browser::navigate", to).await;
    }
    on.done().await;
}

#[tokio::test]
async fn an_open_list_survives_pressure_and_a_phone_coming_back() {
    let Some(h) = boot("  inactive_after_ms: 2500\n  max_sessions: 1\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let url = serve_html(
        "<!doctype html><meta name=viewport content='width=device-width'>\
         <select id=pick><option>One<option>Two</select>",
    );
    let mut on = Asking::on(&h, &url).await;
    on.tap("pick").await;
    let question = on.ask("list").await;
    on.leave().await;
    call(&on.client, "browser::sessions::start", json!({})).await;
    sleep(Duration::from_secs(3)).await;
    on.watch().await;
    let input = json!({ "session_id": on.id });
    let read = call(&on.client, "browser::ask::get", input).await;
    assert_eq!(read["asks"][0]["id"], question["id"], "{read}");
    assert!(on.answer(&question, json!({"ok": false})).await);
    on.nothing().await;
    on.sleeps(Duration::from_secs(10)).await;
    on.done().await;
}
