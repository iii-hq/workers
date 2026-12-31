//! What agents do is told step by step to the person who watches, in words that
//! never have what was typed, chosen or sent.

use std::net::TcpStream;
use std::pin::Pin;

use tokio::sync::mpsc::UnboundedReceiver;

use super::holder::{Agent, Shop};
use super::*;

const FORM: &str = "<!doctype html><title>Checkout</title><meta name=viewport content='width=device-width'>\
    <style>body{margin:0;height:3000px}body>*{position:absolute;left:10px;width:200px;height:30px;margin:0}</style>\
    <button id=order style='top:10px'><span>Place <b>order</b></span></button>\
    <label style='top:50px'>Email <input id=email></label>\
    <label style='top:90px'>Full name <input id=who></label>\
    <select id=day aria-label='Delivery day' style='top:130px'><option>Monday<option>Tuesday</select>\
    <button id=off disabled style='top:170px'>Pay later</button>\
    <button id=icon style='top:210px'><svg width=20 height=20></svg></button>\
    <div id=note contenteditable style='top:250px'><p>Dear Ana, about the divorce</p></div>\
    <div role=listbox style='top:290px'><div role=option id=mail>ana@shop.example</div></div>\
    <label style='top:330px'>Photo <input type=file id=photo></label>\
    <input type=file id=bare style='top:370px'>\
    <a href='#more' style='top:410px' aria-label='About\u{202e} us\u{202c}'>?</a>\
    <div id=message contenteditable role=textbox aria-label=Message style='top:450px'>Not yet sent</div>";

/// All that nobody who watches is to read here.
const SECRETS: [&str; 9] = [
    "ana@", "Bia", "Tuesday", "4242", "divorce", "Not yet", "holiday", "token", "document",
];

async fn form() -> Option<Shop> {
    Shop::of(FORM, "  max_sessions: 40\n", &[]).await
}

/// All that they say but the numbers, which can have any digits.
fn have_no_secret<'a>(steps: impl IntoIterator<Item = &'a Value>) {
    for step in steps {
        let mut step = step.as_object().expect("a step").clone();
        step.retain(|_, value| !value.is_number());
        let said = json!(step).to_string();
        for secret in SECRETS {
            assert!(!said.contains(secret), "{secret} in {said}");
        }
    }
}

async fn steps(shop: &Shop) -> Vec<Value> {
    let read = json!({ "session_id": shop.id });
    let read = call(&shop.client, "browser::steps::read", read).await;
    let steps = read["steps"].as_array().expect("steps").clone();
    have_no_secret(&steps);
    steps
}

fn texts(steps: &[Value]) -> Vec<&str> {
    let texts = steps.iter().map(|step| step["text"].as_str());
    texts.map(|text| text.expect("text")).collect()
}

/// The words of what an agent did just now.
async fn told(shop: &Shop) -> String {
    let steps = steps(shop).await;
    assert!(steps[0]["ended"].is_i64(), "{steps:?}");
    texts(&steps)[0].to_string()
}

/// The ref that a snapshot gives this line.
fn in_tree(snapshot: &Value, line: &str) -> Value {
    let tree = snapshot["tree"].as_str().expect("tree");
    let found = tree.lines().find(|l| l.contains(line));
    let found = found.unwrap_or_else(|| panic!("no {line} in {tree}"));
    let (_, r) = found.split_once("[ref=").expect("a ref");
    json!(r.trim_end_matches(']'))
}

async fn act(agent: &Agent<'_>, act: Value) -> Value {
    agent.calls("browser::act", act).await
}

/// What is told of an act whose name isn't there, or came too late.
const NAMELESS: [&str; 4] = [
    "Pressed on the page",
    "Pointed at the page",
    "Wrote in a field",
    "Added a file to the page",
];

/// Does this, and it is told so. The worker waits a moment for a name and tells none
/// that comes later: on a busy machine the act is done again. Any other name is
/// wrong at once.
async fn told_as(agent: &Agent<'_>, function: &str, args: Value, says: &str) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        agent.calls(function, args.clone()).await;
        let text = told(agent.0).await;
        if text == says || !NAMELESS.contains(&text.as_str()) || Instant::now() > end {
            assert_eq!(text, says, "{function} {args}");
            return;
        }
        // Only what comes right after a write goes on with it, and a look changes
        // nothing in the page.
        agent.calls("browser::console::read", json!({})).await;
    }
}

/// The events until these are all there: whoever observes gets them in their own
/// time.
async fn until(
    events: &mut UnboundedReceiver<Value>,
    all_there: impl Fn(&[Value]) -> bool,
) -> Vec<Value> {
    let mut heard = Vec::new();
    let end = Instant::now() + Duration::from_secs(20);
    while !all_there(&heard) {
        let next = tokio::time::timeout_at(end.into(), events.recv()).await;
        let Ok(Some(event)) = next else {
            panic!("not all of them came: {heard:?}");
        };
        heard.push(event);
    }
    heard
}

fn all_of(events: &mut UnboundedReceiver<Value>) -> Vec<Value> {
    std::iter::from_fn(|| events.try_recv().ok()).collect()
}

#[tokio::test]
async fn each_act_of_an_agent_is_told_as_it_begins_and_as_it_ends() {
    let Some(shop) = form().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let site = shop.row(&shop.id).await["url"]
        .as_str()
        .unwrap()
        .to_string();
    let host = site.trim_start_matches("http://").trim_end_matches('/');
    let opened = format!("Opened {host}");
    assert_eq!(texts(&steps(&shop).await), [opened.as_str()]);
    let mut events = shop.hears("browser::on-step").await;
    let agent = Agent(&shop, "s_1");

    let page = agent.calls("browser::snapshot", json!({})).await;
    let on = |line: &str| in_tree(&page, line);
    let (email, who) = (on("textbox \"Email"), on("textbox \"Full name"));
    for (r, text) in [
        (&email, "ana@shop.example"),
        (&who, "Bia"),
        (&email, "bia@shop.example"),
    ] {
        act(&agent, json!({ "action": "type", "ref": r, "text": text })).await;
    }
    act(
        &agent,
        json!({ "action": "select", "ref": on("combobox"), "option": "Tuesday" }),
    )
    .await;
    act(&agent, json!({ "action": "press", "key": "Enter" })).await;
    for _ in 0..3 {
        act(&agent, json!({ "action": "scroll", "delta_y": 5 })).await;
    }
    act(
        &agent,
        json!({ "action": "click", "ref": on("button \"Place order") }),
    )
    .await;
    let off = json!({ "session_id": shop.id, "action": "click", "ref": on("button \"Pay later") });
    try_call(&shop.client, "browser::act", off)
        .await
        .unwrap_err();
    let card = json!({ "url": format!("{site}pay/?card=4242#token") });
    agent.calls("browser::navigate", card).await;
    agent
        .calls("browser::history", json!({ "action": "back" }))
        .await;
    agent
        .calls(
            "browser::evaluate",
            json!({ "expression": "document.title" }),
        )
        .await;
    agent
        .calls("browser::evaluate", json!({ "expression": "throw 1" }))
        .await;
    agent
        .calls(
            "browser::execute",
            json!({ "code": "return document.title" }),
        )
        .await;
    agent.calls("browser::console::read", json!({})).await;
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let dead = json!({ "url": format!("http://{closed}/a") });
    agent.calls("browser::navigate", dead).await;

    let steps = steps(&shop).await;
    let mut said = texts(&steps);
    said.reverse();
    let want = [
        opened.clone(),
        "Looked at the page".into(),
        "Wrote in “Email” and “Full name”".into(),
        "Chose in “Delivery day”".into(),
        "Pressed Enter".into(),
        "Scrolled".into(),
        "Pressed “Place order”".into(),
        "Couldn't press “Pay later”".into(),
        format!("Opened {host}/pay"),
        "Went back".into(),
        "Ran a script on the page".into(),
        "Couldn't run a script on the page".into(),
        "Ran a script on the page".into(),
        "Looked at the page".into(),
        format!("Couldn't open {closed}/a"),
    ];
    assert_eq!(said, want);

    // The first was before anybody observed.
    let steps = &steps[..steps.len() - 1];
    let begins = |event: &Value, of: &Value| {
        event["step"]["id"] == of["id"] && event["step"]["ended"].is_null()
    };
    let is_write = |event: &&Value| event["step"]["kind"] == "write";
    let mut events = until(&mut events, |events| {
        let is_told = |step: &Value| {
            let is_begun = events.iter().any(|event| begins(event, step));
            is_begun && events.iter().any(|event| event["step"] == *step)
        };
        steps.iter().all(is_told) && events.iter().filter(is_write).count() >= 6
    })
    .await;
    let rev = |event: &Value| event["step"]["rev"].as_u64().expect("rev");
    // One may overtake another on its way.
    events.sort_by_key(rev);
    assert!(
        events
            .iter()
            .all(|event| event["session_id"] == shop.id.as_str())
    );
    have_no_secret(events.iter().map(|event| &event["step"]));
    for step in steps {
        let of = events.iter().map(|event| &event["step"]);
        let of: Vec<&Value> = of.filter(|told| told["id"] == step["id"]).collect();
        assert_eq!(
            (&of[0]["ended"], &of[0]["ok"]),
            (&Value::Null, &Value::Null)
        );
        assert_eq!(of.last().unwrap(), &step);
        assert_eq!(of[0]["began"], step["began"]);
    }
    let writes = events.iter().filter(is_write);
    let writes: Vec<&str> = writes
        .map(|event| event["step"]["text"].as_str().unwrap())
        .collect();
    let want = [
        "Writing in “Email”",
        "Wrote in “Email”",
        "Writing in “Full name”",
        "Wrote in “Email” and “Full name”",
        "Writing in “Email”",
        "Wrote in “Email” and “Full name”",
    ];
    assert_eq!(writes, want);
}

#[tokio::test]
async fn what_an_agent_only_points_at_has_the_name_a_screen_reader_says() {
    let Some(shop) = form().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    let at = |action: &str, y: u32| json!({ "action": action, "x": 30, "y": y });
    for (y, says) in [
        (25, "Pressed “Place order”"),
        (225, "Pressed a button"),
        (265, "Pressed a field"),
        (305, "Pressed an option"),
        (465, "Pressed “Message”"),
        (600, "Pressed on the page"),
    ] {
        told_as(&agent, "browser::act", at("click", y), says).await;
    }
    let about = "Pointed at “About us”";
    told_as(&agent, "browser::act", at("hover", 425), about).await;

    // Where the focus is.
    shop.person(
        "browser::evaluate",
        json!({ "expression": "email.focus()" }),
    )
    .await;
    let write = json!({ "action": "type", "text": "ana@shop.example" });
    told_as(&agent, "browser::act", write, "Wrote in “Email”").await;
    shop.person("browser::evaluate", json!({ "expression": "note.focus()" }))
        .await;
    act(&agent, json!({ "action": "press", "key": "End" })).await;
    act(&agent, json!({ "action": "type", "text": "Bia" })).await;
    assert_eq!(told(&shop).await, "Wrote in a field");

    // The page's own script names an editor by what is written in it.
    let listed = agent.calls("browser::elements", json!({})).await;
    let listed = listed["elements"].as_array().unwrap().iter();
    let fields: Vec<&Value> = listed.filter(|e| e["role"] == "textbox").collect();
    let note = fields
        .iter()
        .find(|e| e["label"].as_str().unwrap().contains("divorce"));
    let note = note.unwrap_or_else(|| panic!("no note in {fields:?}"));
    let click = json!({ "action": "click", "ref": note["ref"] });
    told_as(&agent, "browser::act", click, "Pressed a field").await;
    act(
        &agent,
        json!({ "action": "type", "ref": note["ref"], "text": "Bia" }),
    )
    .await;
    assert_eq!(told(&shop).await, "Wrote in a field");
    act(&agent, json!({ "action": "press", "key": "Tab" })).await;
    let email = fields.iter().find(|e| e["label"] == "Email").unwrap();
    let write = json!({ "action": "type", "ref": email["ref"], "text": "Bia" });
    told_as(&agent, "browser::act", write, "Wrote in “Email”").await;
    // So does a snapshot, by the text in it, which no click works on.
    let page = agent.calls("browser::snapshot", json!({})).await;
    for (line, says) in [
        ("StaticText \"Not yet sent", "Couldn't press “Message”"),
        ("StaticText \"BiaDear Ana", "Couldn't press a field"),
    ] {
        let click = json!({ "action": "click", "ref": in_tree(&page, line) });
        let failed = agent.try_on(&shop.id, "browser::act", click).await;
        failed.unwrap_err();
        assert_eq!(told(&shop).await, says);
    }

    for (selector, says) in [
        ("#photo", "Added a file to “Photo”"),
        ("#bare", "Added a file to the page"),
    ] {
        let file = json!([{ "name": "holiday.png", "data": "YQ==" }]);
        let upload = json!({ "selector": selector, "files": file });
        told_as(&agent, "browser::upload", upload, says).await;
    }
}

/// All with "Ana" is what somebody wrote, wherever that is.
const LETTER: &str = "<!doctype html><title>Mail</title>\
    <style>body{margin:0}body>*{margin:4px}a,button,summary,label{display:inline-block}</style>\
    <div contenteditable><p><a id=link href='#a'>Dear Ana</a> <button id=button>Ana's</button></p>\
      <details><summary id=summary>About Ana</summary></details>\
      <p><span contenteditable=false><a id=chip href='#b'>@Ana</a></span></p>\
      <svg id=svg width=200 height=20><a href='#s' role=link><rect width=200 height=20 fill=#ddd></rect>\
        <text y=15>Ana's shop</text></a></svg><p><b role=checkbox id=check>Call Ana</b></p></div>\
    <div role=textbox aria-label=Message contenteditable><a id=inner href='#c'>Dear Ana</a>\
      <span contenteditable=false><a id=mention href='#d'>@Ana</a></span></div>\
    <div role=tab id=tab tabindex=0>Sheet: <span contenteditable id=title>Ana's</span></div>\
    <div role=tab id=file tabindex=0>File: <input value=\"Ana's\"></div>\
    <label><input type=checkbox id=other> Other <i><u><input id=what value=\"Ana's\"></u></i></label>\
    <label for=far>Else <span><input value=\"Ana's\"></span></label><input type=checkbox id=far>\
    <label>Phone <select id=code><option>+55</select><input value=\"Ana's\"></label>\
    <b id=by>Extend by</b><input id=own aria-labelledby='by own' value=\"Ana's\">\
    <label>City <input id=city value=\"Ana's\"></label>\
    <label><input type=checkbox id=news> News</label>\
    <button id=send aria-label=Send>Go</button>\
    <button id=ask aria-labelledby=asks>Go</button><p id=asks hidden>Ask <input value=\"Ana's\"></p>\
    <button id=help aria-labelledby=helps>Go</button><p id=helps hidden>Help</p>\
    <iframe id=frame height=30 srcdoc=\"<body contenteditable style='margin:0'><a href='#z'>Dear Ana</a>\"></iframe>\
    <iframe id=design height=30 srcdoc=\"<body style='margin:0'><a href='#z'>Dear Ana</a>\"\
      onload=\"contentDocument.designMode = 'on'\"></iframe>\
    <div id=host></div><script>host.attachShadow({ mode: 'open' }).innerHTML =\
      '<div contenteditable><a href=\"#w\">Dear Ana</a></div>'</script>";

/// Prevents: whoever watches reads a letter by the links in it, or what was typed
/// in a field beside a checkbox.
#[tokio::test]
async fn nothing_has_for_a_name_what_somebody_wrote() {
    let Some(shop) = Shop::of(LETTER, "  max_sessions: 40\n", &[]).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let agent = Agent(&shop, "s_1");
    let points_at = async |at: Value| {
        // Not all that has a ref can be acted on.
        let hover = agent.try_on(&shop.id, "browser::act", at).await;
        let step = &steps(&shop).await[0];
        assert_eq!(
            (&step["kind"], &step["ok"]),
            (&json!("hover"), &json!(hover.is_ok()))
        );
        let text = step["text"].as_str().unwrap().to_string();
        assert!(!text.contains("Ana"), "{text}");
        text
    };
    let page = agent.calls("browser::snapshot", json!({})).await;
    for (id, says) in [
        ("link", "a field"),
        ("button", "a field"),
        ("summary", "a field"),
        ("chip", "a field"),
        ("svg", "a field"),
        ("check", "a field"),
        ("inner", "“Message”"),
        ("mention", "“Message”"),
        ("tab", "a button"),
        ("title", "a field"),
        ("file", "a button"),
        ("other", "a checkbox"),
        ("what", "a field"),
        ("far", "a checkbox"),
        ("code", "a field"),
        ("own", "a field"),
        ("city", "“City”"),
        ("news", "“News”"),
        ("send", "“Send”"),
        ("ask", "a button"),
        ("help", "“Help”"),
        ("frame", "a field"),
        ("design", "a field"),
        ("host", "a field"),
    ] {
        let at = format!("(r => [r.x + 5, r.y + 8])({id}.getBoundingClientRect())");
        let at = shop
            .person("browser::evaluate", json!({ "expression": at }))
            .await;
        let (x, y) = (&at["value"][0], &at["value"][1]);
        let hover = json!({ "action": "hover", "x": x, "y": y });
        told_as(&agent, "browser::act", hover, &format!("Pointed at {says}")).await;
    }

    let listed = agent.calls("browser::elements", json!({})).await;
    assert!(!listed.to_string().contains("written"), "{listed}");
    let mut said = Vec::new();
    for element in listed["elements"].as_array().unwrap() {
        let on = points_at(json!({ "action": "hover", "ref": element["ref"] })).await;
        let label = element["label"].as_str().unwrap();
        let is_field = ["textbox", "combobox"].contains(&element["role"].as_str().unwrap());
        if !label.contains("Ana") && !is_field {
            said.push(on);
        }
    }
    let want = [
        "“File:”",
        "“Other”",
        "“Else”",
        "“News”",
        "“Send”",
        "“Ask”",
        "“Help”",
    ];
    assert_eq!(said, want.map(|name| format!("Pointed at {name}")));

    let tree = page["tree"].as_str().unwrap();
    for line in tree.lines() {
        let Some((line, r)) = line.split_once(" [ref=") else {
            continue;
        };
        let hover = json!({ "action": "hover", "ref": r.trim_end_matches(']') });
        let is_it = line.contains("checkbox") || line.contains("button");
        let mut named = ["News", "Send", "Help"].into_iter().filter(|_| is_it);
        match named.find(|name| line.contains(&format!("{name}\""))) {
            Some(name) => {
                let says = format!("Pointed at “{name}”");
                told_as(&agent, "browser::act", hover, &says).await;
            }
            None => drop(points_at(hover).await),
        }
    }
}

#[tokio::test]
async fn only_what_an_agent_does_is_a_step() {
    let Some(mut shop) = form().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut updated = shop.hears("browser::on-session-updated").await;
    let agent = Agent(&shop, "s_1");
    shop.person(
        "browser::act",
        json!({ "action": "click", "x": 30, "y": 25 }),
    )
    .await;
    shop.person("browser::snapshot", json!({})).await;
    assert_eq!(steps(&shop).await.len(), 1);

    let click = json!({ "action": "click", "x": 30, "y": 25 });
    told_as(&agent, "browser::act", click, "Pressed “Place order”").await;
    let has_page = |event: &Value| event["holder"].is_object();
    let mut first = until(&mut updated, |events| events.iter().any(has_page)).await;
    // And what else the page has to tell.
    sleep(Duration::from_millis(500)).await;
    first.extend(all_of(&mut updated));
    let row = shop.row(&shop.id).await;
    let step = &row["holder"]["step"];
    assert_eq!(step, &steps(&shop).await[0], "{row}");
    assert_eq!(step["text"], "Pressed “Place order”");
    act(&agent, json!({ "action": "press", "key": "Tab" })).await;
    // Another agent that looks doesn't have the page.
    Agent(&shop, "s_2")
        .calls("browser::snapshot", json!({}))
        .await;
    let row = shop.row(&shop.id).await;
    assert_eq!(row["holder"]["step"]["text"], "Pressed Tab", "{row}");
    sleep(Duration::from_millis(500)).await;
    // Whose page it is, without what they do in it.
    let mut has = first.iter().filter(|event| has_page(event));
    assert!(has.all(|event| event["holder"].get("step").is_none()));
    assert_eq!(all_of(&mut updated), [Value::Null; 0], "one for each step");

    shop.take().await;
    let before = steps(&shop).await;
    let refused = act(&agent, json!({ "action": "click", "x": 30, "y": 25 })).await;
    assert_eq!(refused["held"], true, "{refused}");
    assert_eq!(steps(&shop).await, before);
    let row = shop.row(&shop.id).await;
    assert!(row["holder"].get("step").is_none(), "{row}");
    agent.calls("browser::cookies::list", json!({})).await;
    assert_eq!(steps(&shop).await, before);
    agent.calls("browser::screenshot", json!({})).await;
    assert_eq!(told(&shop).await, "Looked at the page");

    // Nothing of them is on the disk.
    shop.start_again().await;
    assert_eq!(steps(&shop).await, [Value::Null; 0]);
}

/// Serves this page. When it asks for `/held` it stands still until it gets an
/// answer, which is for whoever has the stream to give.
fn serve_held(page: &'static str) -> (String, UnboundedReceiver<TcpStream>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let url = format!("http://{}/", listener.local_addr().expect("local addr"));
    let (hold, held) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for mut stream in listener.incoming().flatten() {
            let hold = hold.clone();
            // Chromium opens some ahead and sends nothing on them.
            std::thread::spawn(move || {
                let mut asked = [0u8; 4096];
                let len = stream.read(&mut asked).unwrap_or_default();
                if asked[..len].starts_with(b"GET /held") {
                    let _ = hold.send(stream);
                    return;
                }
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8";
                let len = page.len();
                let page =
                    format!("{head}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{page}");
                let _ = stream.write_all(page.as_bytes());
            });
        }
    });
    (url, held)
}

/// A whole page's picture has the page at another size, where something else is at
/// the same place: what is named is what the click then was on, or nothing.
#[tokio::test]
async fn what_was_clicked_is_named_right_while_a_picture_is_taken() {
    // It stands still with the picture or the click under way, once.
    let page = "<!doctype html><style>body{margin:0;height:1500px;display:flex;flex-flow:column}\
        button{flex:none;height:100px}@media (min-height:1000px){#cancel{order:-1}}</style>\
        <button>Place order</button><button id=cancel>Cancel order</button><script>\
        let hold = '', heard;\
        const stand = (event) => { if (hold !== event.type) return; hold = '';\
            const go = new XMLHttpRequest(); go.open('GET', '/held', false); go.send() };\
        addEventListener('resize', stand); addEventListener('mousedown', stand);\
        addEventListener('click', ({ target }) => { heard = [target.textContent, Date.now()] })\
        </script>";
    let (url, mut held) = serve_held(page);
    let Some(shop) = Shop::at(&url, "  max_sessions: 40\n", &[]).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut events = shop.hears("browser::on-step").await;
    let agent = Agent(&shop, "s_1");
    let person = async |expression: &str| {
        let script = json!({ "expression": expression });
        shop.person("browser::evaluate", script).await["value"].clone()
    };
    let rev = |step: &Value| step["rev"].as_u64().expect("rev");
    for picture_first in [true, false] {
        // A name that takes too long is not told, and a picture and a click wait for
        // each other no longer than this (`LIMIT` in src/session/pose.rs): a turn
        // that a busy machine makes slower shows nothing.
        const LIMIT: i64 = 500;
        let (mut named, mut unnamed, mut slow) = (0, 0, 0);
        let end = Instant::now() + Duration::from_secs(60);
        while named < 3 {
            let turns = format!("{named} named, {unnamed} not, {slow} slow");
            assert!(
                Instant::now() < end,
                "picture first: {picture_first}: {turns}"
            );
            let last = steps(&shop).await.iter().map(rev).max();
            let at = if picture_first { "resize" } else { "mousedown" };
            person(&format!("heard = null, hold = '{at}'")).await;
            let picture = agent.calls("browser::screenshot", json!({ "full_page": true }));
            let click = act(&agent, json!({ "action": "click", "x": 60, "y": 50 }));
            let picture: Pin<Box<dyn Future<Output = Value>>> = Box::pin(picture);
            let click: Pin<Box<dyn Future<Output = Value>>> = Box::pin(click);
            let (first, second, kind) = match picture_first {
                true => (picture, click, "click"),
                false => (click, picture, "look"),
            };
            // The page goes on once the worker has the other call.
            let meanwhile = async {
                let page = timeout(Duration::from_secs(20), held.recv()).await;
                let mut page = page.ok().flatten().expect("the page never stood still");
                let goes_on = async {
                    let begins = |event: &Value| {
                        let step = &event["step"];
                        step["kind"] == kind && step["ended"].is_null() && Some(rev(step)) > last
                    };
                    until(&mut events, |heard| heard.iter().any(begins)).await;
                    let go = "HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
                    std::io::Write::write_all(&mut page, go.as_bytes()).expect("the page");
                };
                tokio::join!(second, goes_on);
            };
            tokio::join!(first, meanwhile);

            let heard = person("heard").await;
            let steps = steps(&shop).await;
            let clicked = steps.iter().find(|step| step["kind"] == "click").unwrap();
            let heard_at = heard[1].as_i64().expect("no click was heard");
            if heard_at - steps[1]["began"].as_i64().unwrap() >= LIMIT {
                slow += 1;
            } else if NAMELESS.contains(&clicked["text"].as_str().unwrap()) {
                unnamed += 1;
            } else {
                let said = format!("Pressed “{}”", heard[0].as_str().unwrap());
                assert_eq!(clicked["text"], said, "picture first: {picture_first}");
                named += 1;
            }
        }
        eprintln!("picture first: {picture_first}: {named} named, {unnamed} not, {slow} slow");
    }
}

#[tokio::test]
async fn a_run_is_told_by_its_acts_and_never_by_its_goal() {
    let page = "<!doctype html><title>Sign in</title><style>body{height:3000px}</style>\
        <label>Email <input id=email></label><button onclick=\"n = 1\">Next</button>";
    let Some(shop) = Shop::of(page, "  max_sessions: 40\n", &[]).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let turn = std::sync::atomic::AtomicUsize::new(0);
    // The button is the last thing there that can be pressed.
    let judge = move |input: Value| {
        let turn = turn.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let all = ["TYPE_TEXT", "CLICK", "SCROLL_DOWN", "WAIT", "BLOCKED"];
        let operation = all[turn.min(all.len() - 1)];
        let evaluation = &input["evaluations"][0];
        let mut answers = serde_json::Map::new();
        for (question, asked) in evaluation["questions"].as_object().expect("questions") {
            let Some(options) = asked["criteria"].as_object() else {
                continue;
            };
            let choice = match question.as_str() {
                "operation" => operation,
                _ => options.keys().max().expect("an option"),
            };
            let sure = |option: &String| (option.clone(), json!(u8::from(option == choice)));
            let sure: serde_json::Map<_, _> = options.keys().map(sure).collect();
            let answer = json!({ "choice": choice, "probabilities": sure, "confidence": 0.9 });
            answers.insert(question.clone(), answer);
        }
        let id = evaluation["id"].as_str().expect("id");
        let results = json!({ id: { "answers": answers } });
        Ok::<_, iii_sdk::errors::Error>(json!({ "status": "ok", "results": results }))
    };
    let judge = iii_sdk::RegisterFunction::new(judge);
    shop.client.register_function("judge::evaluate", judge);
    sleep(Duration::from_millis(300)).await;
    let goal =
        json!({ "goal": "Sign in with the token", "inputs": { "email": "ana@shop.example" } });
    let run = Agent(&shop, "s_1").calls("browser::run", goal).await;
    assert_eq!(run["status"], "blocked", "{run}");
    let steps = steps(&shop).await;
    let want = ["Waited for the page", "Scrolled", "Pressed “Next”"];
    let said = texts(&steps);
    assert_eq!(said[..3], want);
    // The name of a field may come too late, and this is done only once.
    let writes = ["Wrote in “Email”", "Wrote in a field"];
    assert!(writes.contains(&said[3]), "{said:?}");
    assert_eq!(steps.len(), 5);
}
