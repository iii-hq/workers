//! Typing in a page from afar (`browser::field::*`): the field a tap gives the
//! focus is said with all that a phone's keyboard needs, what is written lands
//! in it once, in order and nowhere else, and the page has the last word.

use iii_sdk::{Capture, ObserverHandle, RegisterFunction, Source};
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;

/// A tab as somebody with a phone has it.
struct Typing {
    client: IIIClient,
    id: String,
    events: UnboundedReceiver<Value>,
    _observer: ObserverHandle,
    n: u64,
}

const VIEWER_ID: &str = "phone";

impl Typing {
    /// Watched by pictures, and its fields observed.
    async fn on(h: &Harness, html: &'static str) -> Self {
        Self::at(h, &serve_html(html)).await
    }

    async fn at(h: &Harness, url: &str) -> Self {
        let client = connect(h).await;
        let id = open(&client, url).await;
        let size = json!({ "session_id": id, "width": 412, "height": 760, "mobile": true });
        call(&client, "browser::resize", size).await;
        let (heard, events) = tokio::sync::mpsc::unbounded_channel();
        client.register_function(
            "iii::browser-test::field",
            RegisterFunction::new(move |event: Value| {
                let _ = heard.send(event["output"].clone());
                Ok::<_, iii_sdk::errors::Error>(json!(null))
            }),
        );
        let observer = client.observe(
            Source::function("browser::on-field-event")
                .args(json!({ "session_id": id }))
                .capture([Capture::Output]),
            "iii::browser-test::field",
        );
        timeout(Duration::from_secs(30), observer.ready())
            .await
            .expect("observer not active in time")
            .expect("observer refused");
        let mut typing = Self {
            client,
            id,
            events,
            _observer: observer,
            n: 0,
        };
        typing.watched().await;
        typing
            .event("before a field", |event| event["field"].is_null())
            .await;
        typing
    }

    async fn watched(&self) {
        let viewer = json!({ "session_id": self.id, "viewer_id": VIEWER_ID, "lease_ms": 120_000 });
        call(&self.client, "browser::screencast::start", viewer).await;
    }

    async fn page(&self, script: &str) -> Value {
        evaluate(&self.client, &self.id, script).await
    }

    async fn get(&self) -> Value {
        let who = json!({ "session_id": self.id, "viewer_id": VIEWER_ID });
        call(&self.client, "browser::field::get", who).await
    }

    /// A tap in the middle of what `script` finds.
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

    /// The first event from here on for which `is` holds.
    async fn event(&mut self, what: &str, is: impl Fn(&Value) -> bool) -> Value {
        let mut last = Value::Null;
        let found = timeout(Duration::from_secs(10), async {
            while let Some(event) = self.events.recv().await {
                if is(&event) {
                    return event;
                }
                last = event;
            }
            unreachable!("the observer went")
        });
        match found.await {
            Ok(event) => event,
            Err(_) => panic!("no event {what}; the last: {last}"),
        }
    }

    /// What was said until now is heard.
    async fn caught_up(&mut self, rev: u64) {
        self.event("of now", |event| event["rev"].as_u64() >= Some(rev))
            .await;
    }

    /// The event of a field with this label.
    async fn field(&mut self, label: &str) -> Value {
        self.event(label, |event| event["field"]["label"] == label)
            .await
    }

    /// The state once the field has this value: what a page changes by itself is
    /// known a moment later, when it is looked at again.
    async fn has(&self, value: &str) -> Value {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let state = self.get().await;
            if state["field"]["secret_value"] == value {
                return state;
            }
            assert!(Instant::now() < end, "not {value:?}: {state}");
            sleep(Duration::from_millis(20)).await;
        }
    }

    /// Edits of this viewer, numbered on.
    async fn edit(&mut self, field: &Value, edits: Value) -> Value {
        let mut edits = edits;
        for edit in edits.as_array_mut().expect("edits") {
            self.n += 1;
            edit["n"] = json!(self.n);
        }
        self.send(field, edits).await
    }

    async fn send(&self, field: &Value, edits: Value) -> Value {
        let edit = json!({ "session_id": self.id, "viewer_id": VIEWER_ID, "field": field,
            "secret_edits": edits, "by": "person" });
        call(&self.client, "browser::field::edit", edit).await
    }

    async fn step(&self, field: &Value, step: i32) -> Value {
        let step = json!({ "session_id": self.id, "viewer_id": VIEWER_ID, "field": field,
            "step": step, "by": "person" });
        call(&self.client, "browser::field::step", step).await
    }

    fn ack(&self) -> Value {
        json!({ VIEWER_ID: self.n })
    }
}

const FORM: &str = "<!doctype html><meta name=viewport content='width=device-width'>\
    <body style='margin:20px;font:16px sans-serif'><form action='/pay' onsubmit='return !(window.sent = 1)'>\
    <p><label for=mail>Email</label><br><input id=mail type=email autocomplete=email \
      placeholder='you@example.com'>\
    <p><label>Name <input id=name maxlength=8></label>\
    <p><label>Card <input id=card inputmode=numeric autocomplete=cc-number></label>\
    <p><label>Word <input id=word type=password></label>\
    <p><label>Notes <textarea id=notes></textarea></label><button>Pay</button>\
    <input type=hidden name=getAttribute></form>\
    <div id=rich contenteditable aria-label=Letter>Dear all</div>\
    <input readonly value=no style='width:9px'><button id=out>Out</button><script>\
    card.addEventListener('input', () => {\
      const digits = card.value.replace(/\\D/g, '').slice(0, 16);\
      card.value = digits.replace(/(.{4})(?=.)/g, '$1 ')\
    })</script>";

/// A tap in a field says it: all of what a keyboard needs, and that a person
/// did it. An agent's click and the page's own script are said as theirs.
#[tokio::test]
async fn a_tap_in_a_field_says_which_one_it_is() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Typing::on(&h, FORM).await;
    let at = on
        .page("(({x, y}) => [x + 10, y + 10])(mail.getBoundingClientRect())")
        .await;
    on.tap_at(at[0].as_f64().unwrap(), at[1].as_f64().unwrap())
        .await;
    let said = on.field("Email").await;
    let field = &said["field"];
    let rect = on
        .page("(({x, y, width, height}) => [x, y, width, height])(mail.getBoundingClientRect())")
        .await;
    for i in 0..4 {
        let (a, b) = (
            field["rect"][i].as_f64().unwrap(),
            rect[i].as_f64().unwrap(),
        );
        assert!((a - b).abs() < 1.0, "{field} {rect}");
    }
    let mut known = field.clone();
    let known = known.as_object_mut().unwrap();
    assert!(known.remove("id").unwrap().is_string());
    known.remove("rect");
    assert!(
        known
            .remove("site")
            .unwrap()
            .as_str()
            .unwrap()
            .starts_with("127.0.0.1:")
    );
    assert_eq!(
        json!(known),
        json!({
            "kind": "text", "mode": "email", "action": "next", "autofill": ["email"],
            "label": "Email", "placeholder": "you@example.com", "index": 1, "count": 6,
            "secret_value": "", "selection": [0, 0], "length": 0, "secret": false,
            "multiline": false, "max": null, "correct": false, "capitalize": "none",
            "by": "person",
        })
    );
    assert_eq!(on.get().await, said, "what is read is what was said");

    let agent = json!({ "session_id": on.id, "action": "click", "x": 1, "y": 1 });
    call(&on.client, "browser::act", agent).await;
    on.event("without a field", |event| event["field"].is_null())
        .await;
    on.page("document.getElementById('name').focus(), true")
        .await;
    assert_eq!(on.field("Name").await["field"]["by"], "agent");
    sleep(Duration::from_millis(1_200)).await;
    on.page("setTimeout(() => card.focus(), 1200), true").await;
    assert_eq!(on.field("Card").await["field"]["by"], "page");
    // The keyboard closed meanwhile: a tap in the same field opens it again.
    sleep(Duration::from_millis(1_200)).await;
    on.tap("card").await;
    let again = on.event("by a person", |event| event["field"]["by"] == "person");
    assert_eq!(again.await["field"]["label"], "Card");
    on.client.shutdown_async().await;
}

/// The page has the last word: a limit cuts, a mask puts its spaces, and what
/// is typed meanwhile goes on from the viewer's own text.
#[tokio::test]
async fn what_is_written_lands_in_order_in_a_field_that_changes_it() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Typing::on(&h, FORM).await;
    on.page(
        "window.heard = []; for (const type of ['beforeinput', 'input', 'change'])\
             addEventListener(type, (e) => heard.push(type + ':' + (e.data ?? '')), true); true",
    )
    .await;
    on.tap("document.getElementById('name')").await;
    let name = on.field("Name").await;
    let id = &name["field"]["id"];
    assert_eq!(name["field"]["max"], 8);
    let (rev, now) = (&name["rev"], |state: &Value| {
        state["field"]["secret_value"].clone()
    });
    let state = on
        .edit(
            id,
            json!([
                { "rev": rev, "from": 0, "to": 0, "text": "Paulo" },
                { "rev": rev, "from": 4, "to": 5, "text": "inha da Silva" },
            ]),
        )
        .await;
    assert_eq!(now(&state), "Paulinha", "{state}");
    assert_eq!(state["field"]["selection"], json!([8, 8]));
    assert_eq!(state["ack"], on.ack());
    assert!(state.get("refused").is_none(), "{state}");
    let state = on
        .edit(
            id,
            json!([
                { "rev": state["rev"], "from": 0, "to": 8, "text": "" },
                { "rev": state["rev"], "from": 0, "to": 0, "text": "\u{e9}\u{1f600}" },
                { "rev": state["rev"], "select": [1, 1], "composing": true },
                { "rev": state["rev"], "from": 1, "to": 1, "text": "a" },
            ]),
        )
        .await;
    assert_eq!(now(&state), "\u{e9}a\u{1f600}");
    assert_eq!(state["field"]["selection"], json!([2, 2]));
    let heard = on.page("heard.join(' ')").await;
    assert!(
        heard
            .as_str()
            .unwrap()
            .starts_with("beforeinput:Paulo input:Paulo "),
        "{heard}"
    );

    // Sixteen digits within one round trip: all on the same state.
    on.tap("card").await;
    let card = on.field("Card").await;
    let (id, rev) = (&card["field"]["id"], &card["rev"]);
    let digits = "4242123456789012";
    let letters = |from: usize, digits: &str| {
        let each = digits.chars().enumerate();
        let edit =
            |(i, digit)| json!({ "rev": rev, "from": from + i, "to": from + i, "text": digit });
        Value::Array(each.map(edit).collect())
    };
    let calls = [&digits[..3], &digits[3..4], &digits[4..11], &digits[11..]];
    let mut from = 0;
    let mut state = Value::Null;
    for part in calls {
        state = on.edit(id, letters(from, part)).await;
        from += part.len();
    }
    assert_eq!(now(&state), "4242 1234 5678 9012", "{state}");
    assert_eq!(state["field"]["selection"], json!([19, 19]));
    // The mirror has the spaces now, and deletes the 8 before one of them.
    let rev = state["rev"].clone();
    let state = on
        .edit(
            id,
            json!([{ "rev": rev, "from": 13, "to": 14, "text": "" }]),
        )
        .await;
    assert_eq!(now(&state), "4242 1234 5679 012", "{state}");

    // A letter that is two in the page's small ones: what follows is after it.
    on.page("notes.oninput = () => (notes.value = notes.value.toLowerCase()); true")
        .await;
    on.tap("notes").await;
    let notes = on.field("Notes").await;
    let (id, rev) = (&notes["field"]["id"], &notes["rev"]);
    let state = on
        .edit(
            id,
            json!([
                { "rev": rev, "from": 0, "to": 0, "text": "\u{130}" },
                { "rev": rev, "from": 1, "to": 1, "text": "x" },
            ]),
        )
        .await;
    assert_eq!(now(&state), "i\u{307}x", "{state}");
    on.page("notes.oninput = null; notes.value = ''; true")
        .await;

    // An email has no selection of its own: the caret is kept for it.
    on.tap("mail").await;
    let mail = on.field("Email").await;
    let (id, rev) = (&mail["field"]["id"], &mail["rev"]);
    let state = on
        .edit(
            id,
            json!([
                { "rev": rev, "from": 0, "to": 0, "text": "ana@acme.example" },
                { "rev": rev, "from": 3, "to": 3, "text": ".b" },
            ]),
        )
        .await;
    assert_eq!(now(&state), "ana.b@acme.example");
    assert_eq!(state["field"]["selection"], json!([5, 5]));

    // Enter sends the form, after the letters before it.
    on.edit(
        id,
        json!([
            { "rev": rev, "from": 0, "to": 4, "text": "" },
            { "key": "Enter" },
        ]),
    )
    .await;
    assert_eq!(
        on.page("[mail.value, window.sent]").await,
        json!(["b@acme.example", 1])
    );

    on.tap("notes").await;
    let notes = on.field("Notes").await;
    assert_eq!(notes["field"]["action"], "enter");
    let state = on
        .edit(
            &notes["field"]["id"],
            json!([
                { "rev": notes["rev"], "from": 0, "to": 0, "text": "one\ntwo" },
            ]),
        )
        .await;
    assert_eq!(now(&state), "one\ntwo");
    on.tap("rich").await;
    let rich = on.field("Letter").await;
    assert_eq!(
        (&rich["field"]["kind"], &rich["field"]["secret_value"]),
        (&json!("rich"), &Value::Null)
    );
    on.client.shutdown_async().await;
}

/// The keyboard's Next, right after letters and before the page answered:
/// it goes on once they are written, and what was still meant for the field it
/// left lands nowhere.
#[tokio::test]
async fn a_step_among_the_letters_waits_for_those_before_it() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Typing::on(&h, FORM).await;
    on.page("document.getElementById('name').focus(); true")
        .await;
    let name = on.field("Name").await;
    let (id, rev) = (&name["field"]["id"], &name["rev"]);
    let card = on
        .edit(
            id,
            json!([
                { "rev": rev, "from": 0, "to": 0, "text": "A" },
                { "rev": rev, "from": 1, "to": 1, "text": "na" },
                { "step": 1 },
                { "rev": rev, "from": 3, "to": 3, "text": "!" },
            ]),
        )
        .await;
    assert_eq!(card["field"]["label"], "Card", "{card}");
    assert_eq!(card["field"]["secret_value"], "");
    assert_eq!(card["ack"], on.ack());
    assert_eq!(card["refused"], json!({ VIEWER_ID: [4] }));
    let name = on.page("document.getElementById('name').value").await;
    assert_eq!(name, "Ana");
    let back = on.edit(&card["field"]["id"], json!([{ "step": -1 }])).await;
    assert_eq!(back["field"]["label"], "Name", "{back}");
    assert_eq!(back["field"]["secret_value"], "Ana");
    on.client.shutdown_async().await;
}

const NUMBERS: &str = "<!doctype html><meta name=viewport content='width=device-width'>\
    <label>Amount <input id=amount type=number step=any></label>\
    <label>Price <input id=price type=number step=any></label>\
    <label>Text <input id=text inputmode=decimal></label><button id=out>Out</button><script>\
    price.addEventListener('input', () => {\
      if (/\\.\\d{3}/.test(price.value)) price.value = Number(price.value).toFixed(2)\
    })</script>";

/// `12.` in a number field is `12` for the browser: what is written there is
/// kept and said as it is, so the next digit lands after the point. A comma is
/// a point, as on the decimal pad of a phone in German; a pasted number loses
/// those between its thousands. When the page itself changes the value, that
/// is what the field has.
#[tokio::test]
async fn a_number_keeps_the_point_that_is_written_in_it() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Typing::on(&h, NUMBERS).await;
    for (field, letters, value) in [
        ("amount", "12.5", "12.5"),
        ("amount", "1.05", "1.05"),
        ("amount", "0.50", "0.50"),
        ("amount", "-3.2", "-3.2"),
        ("amount", "12,5", "12.5"),
        ("amount", "1.5,", "1.5"),
        ("price", "1.237", "1.24"),
        ("text", "12,5", "12,5"),
    ] {
        // Each letter on the text that the last answer had, and then all of
        // them within one round trip.
        for at_once in [false, true] {
            let begin = format!("out.focus(); {field}.value = ''; {field}.focus(); true");
            on.page(&begin).await;
            let mut state = on.has("").await;
            let id = state["field"]["id"].clone();
            if at_once {
                let rev = state["rev"].clone();
                let edits: Vec<Value> = letters
                    .char_indices()
                    .map(|(at, text)| json!({ "rev": rev, "from": at, "to": at, "text": text }))
                    .collect();
                state = on.edit(&id, json!(edits)).await;
            } else {
                for letter in letters.chars() {
                    let at = state["field"]["length"].clone();
                    let edit = json!({ "rev": state["rev"], "from": at, "to": at, "text": letter });
                    state = on.edit(&id, json!([edit])).await;
                }
            }
            assert_eq!(
                state["field"]["secret_value"], value,
                "{letters} at once {at_once}"
            );
            let there = on.page(&format!("{field}.value")).await;
            assert_eq!(there, value, "{letters} at once {at_once}");
        }
    }

    on.page("out.focus(); amount.value = ''; amount.focus(); true")
        .await;
    let state = on.has("").await;
    let id = state["field"]["id"].clone();
    let pasted = json!([{ "rev": state["rev"], "from": 0, "to": 0, "text": "1,234.50" }]);
    let state = on.edit(&id, pasted).await;
    assert_eq!(state["field"]["secret_value"], "1234.50", "{state}");
    let point = json!([{ "rev": state["rev"], "from": 0, "to": 7, "text": "7." }]);
    let state = on.edit(&id, point).await;
    assert_eq!(state["field"]["secret_value"], "7.", "{state}");
    on.page("amount.value = '9'; true").await;
    on.has("9").await;
    on.client.shutdown_async().await;
}

/// An edit counts once however often it is sent, and one for a field that is
/// not there any more lands nowhere and is named.
#[tokio::test]
async fn an_edit_lands_once_and_only_where_it_was_made() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let boxes = "<!doctype html><meta name=viewport content='width=device-width'><body>\
        <label>Code <input class=o maxlength=1></label><input class=o maxlength=1>\
        <input class=o maxlength=1><p><label>Other <input id=other></label><script>\
        const all = [...document.querySelectorAll('.o')];\
        all.forEach((o, i) => o.addEventListener('input', () => all[i + 1]?.focus()))</script>";
    let mut on = Typing::on(&h, boxes).await;
    on.tap("all[0]").await;
    let code = on.field("Code").await;
    let first = code["field"]["id"].clone();
    let state = on
        .edit(
            &first,
            json!([
                { "rev": code["rev"], "from": 0, "to": 0, "text": "1" },
                { "rev": code["rev"], "from": 1, "to": 1, "text": "2" },
                { "rev": code["rev"], "from": 2, "to": 2, "text": "3" },
            ]),
        )
        .await;
    assert_eq!(state["ack"], on.ack());
    assert_eq!(state["refused"], json!({ VIEWER_ID: [2, 3] }), "{state}");
    assert_eq!(state["field"]["index"], 2);
    assert_eq!(on.page("all.map((o) => o.value).join('|')").await, "1||");
    // Given to the box that has the focus, as an app does, twice.
    let second = &state["field"]["id"];
    let edits = json!([{ "n": 4, "rev": state["rev"], "from": 0, "to": 0, "text": "2" }]);
    on.send(second, edits.clone()).await;
    let state = on.send(second, edits).await;
    assert_eq!(state["ack"], json!({ VIEWER_ID: 4 }));
    assert!(
        state.get("refused").is_none(),
        "they went on from it: {state}"
    );
    assert_eq!(on.page("all.map((o) => o.value).join('|')").await, "1|2|");

    // The same letters sent again, to a field that would take them.
    on.tap("other").await;
    let other = on.field("Other").await;
    let id = &other["field"]["id"];
    for edits in [
        json!([{ "n": 5, "rev": other["rev"], "from": 0, "to": 0, "text": "a" }]),
        json!([{ "n": 5, "rev": other["rev"], "from": 0, "to": 0, "text": "a" },
               { "n": 6, "rev": other["rev"], "from": 1, "to": 1, "text": "b" }]),
        json!([{ "n": 6, "rev": other["rev"], "from": 1, "to": 1, "text": "b" }]),
    ] {
        on.send(id, edits).await;
    }
    let state = on.get().await;
    assert_eq!(
        (&state["field"]["secret_value"], &state["ack"]),
        (&json!("ab"), &json!({ VIEWER_ID: 6 }))
    );
    let gone = on
        .send(&first, json!([{ "n": 7, "from": 0, "to": 1, "text": "9" }]))
        .await;
    assert_eq!(gone["refused"], json!({ VIEWER_ID: [7] }));
    assert_eq!(on.page("all[0].value + other.value").await, "1ab");

    // Another viewer counts for itself, and is told of only while it is there.
    let who = json!({ "session_id": on.id, "viewer_id": "tablet", "field": id,
        "secret_edits": [{ "n": 1, "from": 2, "to": 2, "text": "c" }], "by": "person" });
    let state = call(&on.client, "browser::field::edit", who).await;
    assert_eq!(state["ack"], json!({ VIEWER_ID: 7, "tablet": 1 }));
    assert_eq!(state["field"]["secret_value"], "abc");
    on.client.shutdown_async().await;
}

/// The value of a password stays in the page, also while it is shown and in
/// the worker's answers and log.
#[tokio::test]
async fn a_password_never_leaves_its_page() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Typing::on(&h, FORM).await;
    on.tap("word").await;
    let word = on.field("Word").await;
    assert_eq!(word["field"]["secret"], true);
    assert_eq!(word["field"]["autofill"], json!(["current-password"]));
    let state = on
        .edit(
            &word["field"]["id"],
            json!([
                { "rev": word["rev"], "from": 0, "to": 0, "text": "opensesame" },
                { "rev": word["rev"], "from": 4, "to": 5, "text": "S" },
            ]),
        )
        .await;
    assert_eq!(on.page("word.value").await, "openSesame");
    assert_eq!(
        (&state["field"]["secret_value"], &state["field"]["length"]),
        (&Value::Null, &json!(10))
    );
    on.page("word.type = 'text', true").await;
    sleep(Duration::from_millis(500)).await;
    on.page("word.value += '!', true").await;
    let shown = on
        .event("of a longer one", |event| event["field"]["length"] == 11)
        .await;
    assert_eq!(
        (&shown["field"]["secret"], &shown["field"]["secret_value"]),
        (&json!(true), &Value::Null)
    );

    // Nor one that was shown before anybody was in it, by an eye that gives it
    // the focus at once, or before anybody watched: it says what it is.
    on.page(
        "for (const [id, type, autocomplete] of [['pin', 'password', ''],\
           ['again', 'text', 'section-a new-password']]) {\
           rich.before(Object.assign(document.createElement('input'),\
             { id, type, autocomplete, ariaLabel: id, value: 'opensesame' })) } true",
    )
    .await;
    for show in [
        "pin.type = 'text'; pin.focus(); true",
        "again.focus(); true",
    ] {
        on.page(show).await;
        let label = show.split('.').next().unwrap();
        let field = &on.field(label).await["field"];
        assert_eq!(
            (&field["secret"], &field["secret_value"], &field["length"]),
            (&json!(true), &Value::Null, &json!(10)),
            "{field}"
        );
    }
    on.client.shutdown_async().await;
}

/// What the page does not take is told by its number, however many and
/// whatever the page makes of the field meanwhile. An address that is full
/// takes no more, as from a keyboard.
#[tokio::test]
async fn an_edit_the_page_does_not_take_is_refused_by_its_number() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Typing::on(&h, FORM).await;
    on.page(
        "mail.maxLength = 5; card.addEventListener('keydown', () => (card.type = 'date'));\
         notes.addEventListener('beforeinput', () => rich.focus()); true",
    )
    .await;
    on.tap("mail").await;
    let mail = on.field("Email").await;
    let write = |field: &Value, text: &str| json!([{ "rev": field["rev"], "from": 0, "to": 0, "text": text }]);
    let state = on.edit(&mail["field"]["id"], write(&mail, "abcdef")).await;
    assert_eq!(state["field"]["secret_value"], "abcde");
    let state = on.edit(&mail["field"]["id"], write(&state, "x")).await;
    assert_eq!(state["field"]["secret_value"], "abcde");
    // Room for one unit, and an emoji is two.
    on.page("mail.value = 'abcd'; true").await;
    let state = on.has("abcd").await;
    let state = on
        .edit(&mail["field"]["id"], write(&state, "\u{1f600}"))
        .await;
    assert_eq!(state["field"]["secret_value"], "abcd");
    assert_eq!(on.page("mail.value").await, "abcd");
    on.page("mail.value = 'abcde'; true").await;
    assert_eq!(on.page("mail.value").await, "abcde");

    on.tap("notes").await;
    let notes = on.field("Notes").await;
    let state = on.edit(&notes["field"]["id"], write(&notes, "a")).await;
    assert_eq!(state["refused"], json!({ VIEWER_ID: [4] }), "{state}");
    assert_eq!(on.page("notes.value + rich.textContent").await, "Dear all");

    on.tap("card").await;
    let card = on.field("Card").await;
    let state = on.edit(&card["field"]["id"], write(&card, "4")).await;
    assert_eq!(state["refused"], json!({ VIEWER_ID: [4, 5] }), "{state}");
    assert_eq!(state["ack"], on.ack());

    let many: Vec<Value> = (0..65).map(|_| json!({ "text": "a" })).collect();
    let state = on.edit(&card["field"]["id"], json!(many)).await;
    let refused = state["refused"][VIEWER_ID].as_array().unwrap();
    // All of these; those before were told already.
    assert_eq!((refused.len(), &refused[0]), (65, &json!(6)));
    assert_eq!(state["ack"], on.ack());
    on.client.shutdown_async().await;
}

/// The frame of a card's number stands in its form: the field before it leads
/// there, and says so.
#[tokio::test]
async fn a_frame_in_a_form_is_a_field_of_it_to_come() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let page = "<!doctype html><meta name=viewport content='width=device-width'><body>\
        <form><label>Holder <input id=holder></label>\
        <iframe height=90 srcdoc='<label>Number <input></label>'></iframe></form>\
        <iframe height=90 srcdoc='An ad'></iframe>";
    let mut on = Typing::on(&h, page).await;
    on.tap("holder").await;
    let holder = on.field("Holder").await["field"].clone();
    let place = |field: &Value| (field["index"].clone(), field["count"].clone());
    assert_eq!(place(&holder), (json!(1), json!(2)), "{holder}");
    assert_eq!(holder["action"], "next");
    let number = on.step(&holder["id"], 1).await["field"].clone();
    assert_eq!(number["label"], "Number");
    assert_eq!(place(&number), (json!(2), json!(2)), "{number}");
    on.client.shutdown_async().await;
}

/// The next and the previous field, through frames of the same and of another
/// site and shadow roots, open or closed; what is written lands there too.
#[tokio::test]
async fn a_field_in_a_frame_or_a_shadow_root_is_one_like_any_other() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let inner = serve_html(
        "<!doctype html><body style='margin:0'><p><label>Holder <input id=holder></label>\
         <p><label>Code <input id=code></label>",
    );
    let other = inner.replace("127.0.0.1", "localhost");
    let between = serve_html(Box::leak(
        format!("<!doctype html><body><iframe id=deep src='{other}' height=120></iframe>")
            .into_boxed_str(),
    ));
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'><style>iframe{{display:block}}</style><body style='margin:0'>\
         <label>First <input id=first></label><div id=open></div><div id=shut></div>\
         <iframe id=near style='border:3px solid;padding:5px' height=90 \
           srcdoc='<label>Near <input></label>'></iframe>\
         <iframe id=far style='transform:scale(.5);transform-origin:0 0' width=300 height=200 \
           src='{between}'></iframe>\
         <label style='position:absolute;top:600px'>Last <input id=last></label><script>\
         for (const [at, mode] of [[open_, 'open'], [shut, 'closed']])\
           at.attachShadow({{ mode }}).innerHTML = `<label>${{mode}} <input></label>`</script>"
    )
    .replace("id=open>", "id=open_>");
    let mut on = Typing::on(&h, Box::leak(page.into_boxed_str())).await;
    // What a closed root hides is known once somebody was in it.
    on.tap("shut").await;
    on.field("closed").await;
    on.tap("first").await;
    let mut state = on.field("First").await;
    let labels = ["open", "closed", "Near", "Holder", "Code", "Last"];
    for label in labels {
        state = on.step(&state["field"]["id"], 1).await;
        assert_eq!(state["field"]["label"], label, "{state}");
        assert_eq!(state["field"]["by"], "person");
        let last = label == "Last";
        assert_eq!(state["field"]["action"], if last { "done" } else { "next" });
        let id = &state["field"]["id"];
        let written = on
            .edit(
                id,
                json!([
                    { "rev": state["rev"], "from": 0, "to": 0, "text": label },
                ]),
            )
            .await;
        assert_eq!(written["field"]["secret_value"], label, "{written}");
        assert_eq!(&written["field"]["id"], id);
    }
    // At the end it stays.
    let end = on.step(&state["field"]["id"], 1).await;
    assert_eq!(end["field"]["label"], "Last");
    for label in labels.iter().rev().skip(1) {
        state = on.step(&json!(null), -1).await;
        assert_eq!(&state["field"]["label"], label, "{state}");
    }

    // A tap in the frame of another site in one of this site's, which is
    // drawn at half its size.
    let at = on
        .page("(({x, y}) => [x, y])(far.getBoundingClientRect())")
        .await;
    let (x, y) = (at[0].as_f64().unwrap(), at[1].as_f64().unwrap());
    let state = on.get().await;
    assert_eq!(state["field"]["label"], "open");
    on.caught_up(state["rev"].as_u64().unwrap()).await;
    on.tap_at(x + 60.0, y + 17.0).await;
    let holder = on
        .event("in the far frame", |event| {
            ["Holder", "Code"].contains(&event["field"]["label"].as_str().unwrap_or_default())
        })
        .await;
    let rect: Vec<f64> = holder["field"]["rect"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(
        rect[0] > x && rect[1] > y && rect[1] < y + 100.0 && rect[3] < 16.0,
        "{holder} {at}"
    );
    let left = on.step(&json!(null), 0).await;
    assert_eq!(left["field"], Value::Null);
    on.client.shutdown_async().await;
}

/// A page that gets another size (a phone turned, a fold opened) keeps its
/// field in view, also one in a frame of another site.
#[tokio::test]
async fn a_field_stays_in_view_when_its_page_gets_another_size() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let inner = serve_html(
        "<!doctype html><body style='margin:0'>\
         <label style='position:absolute;top:180px'>Far <input></label>",
    )
    .replace("127.0.0.1", "localhost");
    let page = format!(
        "<!doctype html><meta name=viewport content='width=device-width'>\
         <style>html{{scroll-behavior:smooth}}body{{margin:0;height:4000px}}\
           body>*{{position:absolute}}</style>\
         <iframe style='top:480px' height=220 src='{inner}'></iframe>\
         <label style='top:710px'>Low <input id=low></label>"
    );
    let mut on = Typing::on(&h, Box::leak(page.into_boxed_str())).await;
    on.tap("low").await;
    let mut state = on.field("Low").await;
    for label in ["Low", "Far"] {
        if label == "Far" {
            state = on.step(&state["field"]["id"], -1).await;
            assert_eq!(state["field"]["label"], label, "{state}");
        }
        for (width, height) in [(412, 760), (760, 412), (412, 760), (412, 300)] {
            let size =
                json!({ "session_id": on.id, "width": width, "height": height, "mobile": true });
            call(&on.client, "browser::resize", size).await;
            let end = Instant::now() + Duration::from_secs(5);
            loop {
                sleep(Duration::from_millis(50)).await;
                let now = on.get().await;
                assert_eq!(now["field"]["label"], label, "{now}");
                let side = |i: usize| now["field"]["rect"][i].as_f64().unwrap();
                let sees = side(1) >= 0.0 && side(1) + side(3) <= f64::from(height);
                let scrolled = on.page("scrollY").await;
                if sees {
                    break;
                }
                assert!(
                    Instant::now() < end,
                    "{width}x{height} at {scrolled}: {now}"
                );
            }
        }
    }
    // One that is in view stays where it is.
    let before = on.page("scrollY").await;
    let size = json!({ "session_id": on.id, "width": 412, "height": 320, "mobile": true });
    call(&on.client, "browser::resize", size).await;
    sleep(Duration::from_millis(400)).await;
    assert_eq!(on.page("scrollY").await, before);
    on.client.shutdown_async().await;
}

/// The page is written in only by who is in the field: a page left by a link
/// says no field, the next one's is said, and one that is gone takes nothing.
#[tokio::test]
async fn a_field_goes_with_its_page() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Typing::on(&h, FORM).await;
    let next = serve_html("<!doctype html><body><label>Next <input autofocus></label>")
        .replace("127.0.0.1", "localhost");
    on.tap("mail").await;
    let mail = on.field("Email").await;
    let to = json!({ "session_id": on.id, "url": next });
    call(&on.client, "browser::navigate", to).await;
    let field = on.field("Next").await;
    assert!(field["rev"].as_u64() > mail["rev"].as_u64());
    let state = on
        .edit(
            &mail["field"]["id"],
            json!([{ "from": 0, "to": 0, "text": "x" }]),
        )
        .await;
    assert_eq!(state["refused"], json!({ VIEWER_ID: [1] }));
    assert_eq!(state["field"]["secret_value"], "");
    // A page that draws its field anew says the new one, not that there is
    // none in between.
    on.page(
        "setTimeout(() => { const old = document.querySelector('input');\
             const now = old.cloneNode(); old.replaceWith(now); now.focus() }, 100), true",
    )
    .await;
    let id = field["field"]["id"].clone();
    let anew = on
        .event("another", |event| event["field"]["id"] != id)
        .await;
    assert_eq!(anew["field"]["label"], "Next", "{anew}");
    let back = json!({ "session_id": on.id, "action": "back" });
    call(&on.client, "browser::history", back).await;
    wait_for(&on.client, &on.id, "!!document.getElementById('mail')").await;
    on.tap("mail").await;
    on.field("Email").await;
    on.client.shutdown_async().await;
}

/// With nobody there the page runs nothing of ours, and it never sees what
/// runs while somebody is.
#[tokio::test]
async fn a_page_nobody_watches_runs_nothing_for_its_fields() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    // The page counts what is done to it: listeners added, and its focus read.
    let page = "<!doctype html><body><label>Field <input id=field></label><script>\
        window.count = 0; const add = EventTarget.prototype.addEventListener;\
        EventTarget.prototype.addEventListener = function (...a) { count++; return add.apply(this, a) }</script>";
    let mut on = Typing::on(&h, page).await;
    on.tap("field").await;
    on.field("Field").await;
    let trace = "[typeof iiiField, typeof __iiiField, count,\
        Object.getOwnPropertyNames(window).filter((name) => /iii/i.test(name)).join()]";
    let seen = on.page(trace).await;
    assert_eq!(
        (&seen[0], &seen[1], &seen[2]),
        (&json!("undefined"), &json!("undefined"), &json!(0)),
        "{seen}"
    );
    let stop = json!({ "session_id": on.id, "viewer_id": VIEWER_ID });
    call(&on.client, "browser::screencast::stop", stop).await;
    sleep(Duration::from_millis(2_600)).await;
    while on.events.try_recv().is_ok() {}
    on.page("field.blur(), field.value = 'x', field.focus(), true")
        .await;
    sleep(Duration::from_millis(800)).await;
    assert!(on.events.try_recv().is_err(), "said to nobody");
    on.watched().await;
    assert_eq!(on.field("Field").await["field"]["secret_value"], "x");
    on.client.shutdown_async().await;
}

/// Over the video, letters are there before the key that comes after them.
#[tokio::test]
async fn letters_over_the_video_are_there_before_the_next_key() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Typing::on(&h, FORM).await;
    let watcher = open(&on.client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": on.id, "viewer_id": "video" });
    watch(&on.client, &watcher, &viewer).await;
    wait_for(&on.client, &watcher, "window.ch?.readyState === 'open'").await;
    on.page(
        // The page takes its time over each letter, more over all of them than
        // a key waits for one.
        "window.order = []; addEventListener('input', () => { order.push(mail.value);\
               for (const from = performance.now(); performance.now() - from < 80;); }, true);\
             addEventListener('keydown', (e) => e.isTrusted && order.push(e.key), true); true",
    )
    .await;
    let at = on
        .page("(({x, y}) => [x + 10, y + 10])(mail.getBoundingClientRect())")
        .await;
    sleep(Duration::from_millis(1_200)).await;
    let tap = format!(
        "ch.send(JSON.stringify({{ t: 't', k: 's', p: [[1, {}, {}]], ts: 0 }}));\
        ch.send(JSON.stringify({{ t: 't', k: 'e', p: [], ts: 40 }})); true",
        at[0], at[1]
    );
    evaluate(&on.client, &watcher, &tap).await;
    let mail = on.field("Email").await;
    assert_eq!(mail["field"]["by"], "person");
    let (id, rev) = (&mail["field"]["id"], &mail["rev"]);
    let mut letters = String::new();
    for (i, letter) in "ana@acme.example".chars().enumerate() {
        letters += &format!(
            "send({{ t: 'e', f: {id}, e: [{{ n: {}, rev: {rev}, from: {i}, to: {i}, text: '{letter}' }}] }});",
            i + 1
        );
    }
    let script = format!(
        "(() => {{ const send = (m) => ch.send(JSON.stringify(m)); {letters}\
        send({{ t: 'k', type: 'down', key: 'End', code: 'End', kc: 35 }});\
        send({{ t: 'k', type: 'up', key: 'End', code: 'End', kc: 35 }}); return true }})()"
    );
    evaluate(&on.client, &watcher, &script).await;
    let written = on
        .event("all written", |event| event["ack"]["video"] == 16)
        .await;
    assert_eq!(written["field"]["secret_value"], "ana@acme.example");
    wait_for(&on.client, &on.id, "order.includes('End')").await;
    let order = on.page("order").await;
    let order = order.as_array().unwrap();
    assert_eq!(order.len(), 17, "{order:?}");
    assert_eq!(order[15..], [json!("ana@acme.example"), json!("End")]);

    // More than is taken at once is refused, not dropped without a word.
    let long = format!(
        "ch.send(JSON.stringify({{ t: 'e', f: {id}, e: [\
         {{ n: 17, rev: {rev}, from: 0, to: 0, text: 'a'.repeat(200_001) }}] }}));\
         ch.send(JSON.stringify({{ t: 'e', f: {id}, e: [\
         {{ n: 18, rev: {rev}, from: 16, to: 16, text: 's' }}] }})); true"
    );
    evaluate(&on.client, &watcher, &long).await;
    let refused = on
        .event("of the long one", |event| {
            event["refused"]["video"] == json!([17])
        })
        .await;
    assert!(refused["ack"]["video"].as_u64() >= Some(17), "{refused}");
    wait_for(&on.client, &on.id, "mail.value === 'ana@acme.examples'").await;

    // With the channel of the keys gone, one that comes over the other would
    // be held for good.
    on.page("order = []; true").await;
    let key = |key: &str, channel: &str| {
        format!(
            "{channel}.send(JSON.stringify({{ t: 'k', type: 'down', key: '{key}', code: '{key}', kc: 36 }})); true"
        )
    };
    evaluate(&on.client, &watcher, &key("Home", "hover")).await;
    wait_for(&on.client, &on.id, "order.includes('Home')").await;
    evaluate(&on.client, &watcher, "ch.close(); true").await;
    sleep(Duration::from_millis(500)).await;
    evaluate(&on.client, &watcher, &key("End", "hover")).await;
    sleep(Duration::from_millis(500)).await;
    assert_eq!(on.page("order").await, json!(["Home"]));
    on.client.shutdown_async().await;
}
