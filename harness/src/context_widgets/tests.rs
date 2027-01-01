//! What a declaration and an answer must be. How they are asked and told:
//! `tests/context_widgets_engine.rs`, on a real engine.

use super::*;

fn row(id: &str, widgets: Value) -> Value {
    json!({ "function_id": id, "namespace": "default",
        "metadata": { "internal": true, "native_ui": { "widgets": widgets } } })
}

fn context(id: &str, of: &str, on: &str) -> Value {
    json!({ "id": id, "places": ["context"], "context": { "of": of, "on": on } })
}

// Prevents: a function that isn't the worker's own called in the harness's
// name, which may do what the worker may not.
#[test]
fn only_widgets_for_the_context_and_only_of_their_own_worker() {
    let list = json!({ "functions": [
        row("shop::native-ui", json!([
            context("order", "shop::sessions::order", "shop::sessions::on-order-changed"),
            { "id": "sales", "sizes": ["S"], "size": "S" },
            { "id": "stock", "places": ["dashboard"], "sizes": ["S"] },
            context("theft", "session::delete", "shop::on-x"),
            context("near", "shop-2::sessions::order", "shop::on-x"),
            context("nothing", "shop::", "shop::on-x"),
        ])),
        row("board::native-ui", json!([
            { "id": "work", "places": ["dashboard", "context"], "context": { "of": "board::work" } },
            context("deaf", "board::deaf", "session::on-changed"),
        ])),
        // Not a native app's function, and one of another namespace.
        row("shop::native-ui-old", json!([context("a", "shop::a", "shop::on-a")])),
        { "function_id": "far::native-ui", "namespace": "other", "metadata":
            { "native_ui": { "widgets": [context("a", "far::a", "far::on-a")] } } },
        { "function_id": "bare::native-ui" },
        { "function_id": "::native-ui" },
    ] });
    let of = |ns: &str, widget: &str, of: &str, on: Option<&str>| Declared {
        ns: ns.into(),
        widget: widget.into(),
        of: of.into(),
        on: on.map(Into::into),
    };
    assert_eq!(
        declared_in(&list, "default"),
        [
            of("board", "work", "board::work", None),
            of("board", "deaf", "board::deaf", None),
            of(
                "shop",
                "order",
                "shop::sessions::order",
                Some("shop::sessions::on-order-changed")
            ),
        ]
    );
    assert_eq!(declared_in(&json!({}), "default"), []);
}

// Prevents: a worker that declares a lot, whose name comes first, and nobody
// else's widget anywhere.
#[test]
fn no_worker_takes_the_places_of_the_others() {
    let shop = |ns: &str, many: usize| {
        let widgets = (0..many)
            .map(|n| context(&format!("w{n}"), &format!("{ns}::of"), &format!("{ns}::on")));
        row(
            &format!("{ns}::native-ui"),
            json!(widgets.collect::<Vec<_>>()),
        )
    };
    let kept = |rows: Vec<Value>| -> Vec<(String, String)> {
        let all = declared_in(&json!({ "functions": rows }), "default").into_iter();
        all.map(|one| (one.ns, one.widget)).collect()
    };
    let of = |ns: &str, widgets: &[&str]| -> Vec<(String, String)> {
        let of_this = widgets.iter().map(|widget| (ns.into(), widget.to_string()));
        of_this.collect()
    };
    let greedy = [of("aaa", &["w0", "w1", "w2"]), of("kanban", &["w0"])].concat();
    assert_eq!(kept(vec![shop("kanban", 1), shop("aaa", 32)]), greedy);
    // More than there is room for: one of each, then the second ones.
    let names: Vec<String> = (10..34).map(|n| format!("s{n}")).collect();
    let many = kept(names.iter().map(|ns| shop(ns, 3)).collect());
    let wanted: Vec<_> = (names.iter().enumerate())
        .flat_map(|(n, ns)| of(ns, &["w0", "w1"][..if n < 8 { 2 } else { 1 }]))
        .collect();
    assert_eq!((many.len(), &many), (MOST, &wanted));
}

#[test]
fn an_answer_is_a_widget_only_when_a_client_can_read_it() {
    let declared = Declared {
        ns: "shop".into(),
        widget: "order".into(),
        of: "shop::order".into(),
        on: None,
    };
    let read = |answer: Value| widget_of(&declared, answer);
    let whole = read(json!({
        "params": { "id": 7 }, "line": " Mugs, 3 of 9 ",
        "pip": { "done": 3, "all": 9, "text": "3 of 9 are packed" }, "later": true,
    }));
    let whole = whole.unwrap();
    assert_eq!((whole.line.as_str(), whole.quiet), ("Mugs, 3 of 9", false));
    assert_eq!(whole.pip.unwrap().done, 3);
    let quiet = read(json!({ "params": {}, "line": "has nothing new", "quiet": true })).unwrap();
    assert_eq!((quiet.quiet, quiet.pip), (true, None));

    assert_eq!(read(Value::Null), None);
    for wrong in [
        json!([]),
        json!("Mugs"),
        json!({ "line": "Mugs" }),
        json!({ "params": [], "line": "Mugs" }),
        json!({ "params": {}, "line": "  " }),
        json!({ "params": {}, "line": "Mugs\nand more" }),
        json!({ "params": {}, "line": "é".repeat(121) }),
        json!({ "params": { "a": "x".repeat(MAX_ANSWER_BYTES) }, "line": "Mugs" }),
    ] {
        let said = wrong.to_string();
        assert_eq!(read(wrong), None, "{}", &said[..said.len().min(80)]);
    }
    // A pip that can't be drawn is left out, and the rest stays.
    for pip in [
        json!({ "done": 4, "all": 3 }),
        json!({ "done": 0, "all": 0 }),
        json!({ "done": -1, "all": 3 }),
        json!("3 of 9"),
        Value::Null,
    ] {
        let widget = read(json!({ "params": {}, "line": "Mugs", "pip": pip })).unwrap();
        assert_eq!(widget.pip, None);
    }
    // Its sentence has the room of a line, and the squares do without it.
    for (text, kept) in [
        (" 3 of 9 ".to_string(), Some("3 of 9".to_string())),
        ("é".repeat(120), Some("é".repeat(120))),
        ("é".repeat(121), None),
        ("3 of 9\nare packed".into(), None),
        (" ".into(), None),
    ] {
        let pip = json!({ "done": 3, "all": 9, "text": text });
        let widget = read(json!({ "params": {}, "line": "Mugs", "pip": pip })).unwrap();
        assert_eq!(
            widget.pip,
            Some(Pip {
                done: 3,
                all: 9,
                text: kept
            })
        );
    }
}

#[test]
fn a_late_answer_leaves_the_one_before_it_until_it_comes() {
    let declared = |of: &str| Declared {
        ns: "shop".into(),
        widget: of.into(),
        of: format!("shop::{of}"),
        on: None,
    };
    let said =
        |of: &str, line: &str| widget_of(&declared(of), json!({ "params": {}, "line": line }));
    let lines = |round: &Round| -> Vec<String> {
        let widgets = round.said().widgets.into_iter();
        widgets.map(|widget| widget.line).collect()
    };
    let first = Round::new(&[declared("a"), declared("b")], None);
    first.slots[1].now.set(said("b", "B, 1 of 2")).unwrap();
    assert_eq!(lines(&first), ["B, 1 of 2"]);
    first.slots[0].now.set(said("a", "A")).unwrap();
    assert_eq!(lines(&first), ["A", "B, 1 of 2"]);

    // `a` left, and `c` came.
    let next = Round::new(&[declared("b"), declared("c")], Some(&first));
    assert_eq!(lines(&next), ["B, 1 of 2"]);
    next.slots[0].now.set(None).unwrap();
    assert_eq!(lines(&next), [""; 0]);
}

#[test]
fn only_the_conversations_asked_about_last_are_kept() {
    let hub = Hub::default();
    for n in 0..SESSIONS + 10 {
        hub.session(&format!("s-{n}"));
        // One that is asked about all the time stays.
        hub.session("s-0");
    }
    assert_eq!(hub.known(None).len(), SESSIONS);
    assert_eq!(hub.known(Some("s-0")).len(), 1);
    assert_eq!(hub.known(Some("s-1")).len(), 0);
    hub.forget("s-0");
    assert_eq!(hub.known(Some("s-0")).len(), 0);
}

// Prevents: an agent that reads what the workers say of anybody's conversation.
#[test]
fn agents_are_denied_it_by_the_rules_and_by_the_harness() {
    let rules = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../iii-permissions.yaml"
    ));
    assert!(rules.contains(&format!("\n  - '!{LIST_ID}'\n")));
    for id in [LIST_ID, ON_CHANGED_ID, ON_WORKER_CHANGED_ID] {
        assert!(crate::functions::observe::agents_never_call(id), "{id}");
    }
}

/// An engine that takes its time to say which functions there are: the shop's.
struct Slow {
    deps: Deps,
    registry: watch::Sender<u64>,
    lists: Arc<Mutex<usize>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Slow {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Slow {
    async fn start(takes: Duration, timings: Timings) -> Self {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let lists: Arc<Mutex<usize>> = Arc::default();
        let listed = lists.clone();
        let (ready, is_ready) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let (mut out, mut incoming) = socket.split();
            let (say, mut said) = tokio::sync::mpsc::unbounded_channel::<Value>();
            tokio::spawn(async move {
                while let Some(message) = said.recv().await {
                    let message = Message::Text(message.to_string().into());
                    if out.send(message).await.is_err() {
                        return;
                    }
                }
            });
            say.send(json!({ "type": "workerregistered", "worker_id": "slow",
                "features": ["observe.v1", "observe.v2", "local-dispatch.v1"] }))
                .unwrap();
            let _ = ready.send(());
            while let Some(Ok(frame)) = incoming.next().await {
                let request = frame.to_text().map(serde_json::from_str::<Value>);
                let Ok(Ok(request)) = request else { continue };
                if request["type"] != "invokefunction" {
                    continue;
                }
                let (result, after) = if request["function_id"] == LIST_FUNCTIONS {
                    *listed.lock().unwrap() += 1;
                    let shop = row(
                        "shop::native-ui",
                        json!([context("order", "shop::of", "shop::on")]),
                    );
                    (json!({ "functions": [shop] }), takes)
                } else {
                    (json!({ "params": {}, "line": "Mugs" }), Duration::ZERO)
                };
                let say = say.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(after).await;
                    let _ = say.send(json!({ "type": "invocationresult", "result": result,
                        "invocation_id": request["invocation_id"],
                        "function_id": request["function_id"] }));
                });
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(&url, Default::default()));
        is_ready.await.unwrap();
        let mut deps = Deps::new(
            iii.clone(),
            Arc::default(),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        let (registry, changes) = watch::channel(0);
        deps.context_widgets = Hub(Arc::new(Inner {
            timings,
            registry: changes,
            ..Inner::default()
        }));
        Self {
            deps,
            registry,
            lists,
            server,
        }
    }

    fn lists(&self) -> usize {
        *self.lists.lock().unwrap()
    }

    /// The lines it answers for a conversation, and after how long.
    async fn lines(&self, session_id: &str) -> (Vec<String>, Duration) {
        let request = ContextWidgetsRequest {
            session_id: session_id.into(),
        };
        let began = Instant::now();
        let answer = list(&self.deps, request).await.unwrap();
        let lines = answer.widgets.into_iter().map(|widget| widget.line);
        (lines.collect(), began.elapsed())
    }
}

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

const QUICK: Timings = Timings {
    again: ms(50),
    within: ms(2_000),
    first: ms(800),
    settle: ms(10),
    registry: ms(150),
};

// Prevents: a pane that waits up to 5 s, with every other conversation's behind
// it, while the harness reads which functions there are.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_answer_waits_for_the_list_of_functions() {
    let slow = Slow::start(ms(1_500), QUICK).await;
    // Nothing is known: it waits its time for it, and all of them at once.
    let both = tokio::join!(slow.lines("s-1"), slow.lines("s-2"));
    for (lines, took) in [both.0, both.1] {
        assert_eq!(lines, [""; 0]);
        assert!(took < ms(1_400), "{took:?}");
    }
    assert_eq!(slow.lists(), 1, "one reading serves them all");
    let hub = &slow.deps.context_widgets;
    while hub.known_widgets().is_none() {
        tokio::time::sleep(ms(10)).await;
    }
    assert_eq!(slow.lines("s-1").await.0, ["Mugs"]);
    // A worker came or went: what was known serves while it is read again.
    slow.registry.send_replace(1);
    let (lines, took) = slow.lines("s-3").await;
    assert_eq!(lines, ["Mugs"]);
    assert!(took < ms(700), "{took:?}");
    assert!(hub.is_old(), "the new list is still on its way");
    while hub.is_old() {
        tokio::time::sleep(ms(10)).await;
    }
    assert_eq!(slow.lists(), 2);
}

#[test]
fn who_has_an_answer_that_a_reading_changes_is_told() {
    let hub = Hub::default();
    let shop = || {
        vec![Declared {
            ns: "shop".into(),
            widget: "order".into(),
            of: "shop::of".into(),
            on: None,
        }]
    };
    // Read before anybody had an answer without it.
    assert!(!hub.learn(1, shop()));
    assert!(!hub.learn(2, shop()));
    assert!(hub.learn(3, Vec::new()));
    let hub = Hub::default();
    hub.0.missed.store(true, Ordering::SeqCst);
    assert!(hub.learn(1, shop()));
}

// Prevents: one reading of every function for each worker of a stack that
// starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn changes_of_the_registry_that_come_together_are_read_once() {
    let slow = Slow::start(ms(0), QUICK).await;
    let looking = tokio::spawn(look_around(slow.deps.clone()));
    let until = async |lists: usize| {
        while slow.lists() < lists || slow.deps.context_widgets.is_old() {
            tokio::time::sleep(ms(5)).await;
        }
    };
    until(1).await;
    for change in 1..=8 {
        slow.registry.send_replace(change);
        tokio::time::sleep(ms(5)).await;
    }
    until(2).await;
    tokio::time::sleep(ms(400)).await;
    assert_eq!(slow.lists(), 2);
    looking.abort();
}
