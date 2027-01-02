//! Where a widget is after whatever happens to it, for each way that it was.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use crate::support::{Bench, TALK, bench, draws, source, writing};
use cockpit::widgets::broker::At;
use cockpit::widgets::functions::agents::Row;
use cockpit::widgets::shelf::{Draft, IN_CONTEXT, Place, Widget};
use cockpit::widgets::worker::{App, Worker, Writing};
use serde_json::{Value, json};

use Place::{Context, Dashboard, Message, Page};

/// Each line is a widget as it was, and each column what happened to it, with the
/// Context of its conversation full and it the oldest there: from `context` to
/// `dashboard` it is written again for that place alone, and in `no places` with
/// `places` left out. A cell is what
/// `cockpit::widgets::list` then has as its `places`, by their first letters, `+`
/// where it is in the Context, `*` where it is on the Dashboard, and `?` where its
/// agent is told why it isn't in the Context.
const TABLE: &str = "
was, then          | as it was | context | message | page  | dashboard | no places | another | put there | taken out | choice back | kept  | off Dashboard | removed | deleted | archived | older disk | ten on disk
context            | MC+       | MC+     | M       | P     | MD        | MC+       | M?      | MC+       | MC?       | MC+         | MC+*  | MC+           | gone    | gone    | MC+      | MC+        | M?
context, dashboard | MCD+      | MC+     | M       | P     | MD        | MCD+      | MD?     | MCD+      | MCD?      | MCD+        | MCD+* | MCD+          | gone    | gone    | MCD+     | MCD+       | MD?
context, message   | MC+       | MC+     | M       | P     | MD        | MC+       | M?      | MC+       | MC?       | MC+         | MC+*  | MC+           | gone    | gone    | MC+      | MC+        | M?
context, page      | CP+       | MC+     | M       | P     | MD        | CP+       | P?      | CP+       | CP?       | CP+         | CP+*  | CP+           | gone    | gone    | CP+      | CP+        | P?
message            | M         | MC+     | M       | P     | MD        | M         | M       | M+        | M         | M           | M*    | M             | gone    | gone    | M        | M          | M
page               | P         | MC+     | M       | P     | MD        | P         | P       | P+        | P         | P           | P*    | P             | gone    | gone    | P        | P          | P
made way           | M?        | MC+     | M       | P     | MD        | M?        | M?      | M+        | M?        | M?          | M*?   | M?            | gone    | gone    | M?       | M?         | M?
taken out          | MC?       | MC?     | M       | P     | MD        | MC?       | MC?     | MC+       | MC?       | MC+         | MC*?  | MC?           | gone    | gone    | MC?      | MC?        | MC?
put there          | M+        | MC+     | M+      | P+    | MD+       | M+        | M+      | M+        | M         | M           | M+*   | M+            | gone    | gone    | M+       | M+         | M+
kept               | MC+*      | MC+*    | M*      | P*    | D*        | MC+*      | M*?     | MC+*      | MC*?      | MC+*        | MC+*  | MC+           | gone    | gone    | MC+*     | MC+*       | M*?
dashboard          | MD        | MC+     | M       | P     | MD        | MD        | MD      | MD+       | MD        | MD          | D*    | MD            | gone    | gone    | MD       | MD         | MD
kept, dashboard    | D*        | MC+*    | M*      | P*    | D*        | D*        | D*      | D+*       | D*        | D*          | D*    | MD            | gone    | gone    | D*       | D*         | D*
kept, both         | MCD+*     | MC+*    | M*      | P*    | D*        | MCD+*     | MD*?    | MCD+*     | MCD*?     | MCD+*       | MCD+* | MCD+          | gone    | gone    | MCD+*    | MCD+*      | MD*?
";

const STATES: [&str; 13] = [
    "context",
    "context, dashboard",
    "context, message",
    "context, page",
    "message",
    "page",
    "made way",
    "taken out",
    "put there",
    "kept",
    "dashboard",
    "kept, dashboard",
    "kept, both",
];

const EVENTS: [&str; 17] = [
    "as it was",
    "context",
    "message",
    "page",
    "dashboard",
    "no places",
    "another",
    "put there",
    "taken out",
    "choice back",
    "kept",
    "off Dashboard",
    "removed",
    "deleted",
    "archived",
    "older disk",
    "ten on disk",
];

const VIEW: &str = "sales";

/// Straight to the shelf: what it compiles to is nothing here.
async fn write(worker: &Worker, title: &str, places: &[Place]) -> Widget {
    // The newest is by the clock.
    tokio::time::sleep(Duration::from_millis(2)).await;
    let draft = Draft {
        session_id: TALK.to_string(),
        title: title.to_string(),
        text: "Orders of this week".to_string(),
        source: source(&[]),
        code: "one()".to_string(),
        catalog: 10,
        places: places.to_vec(),
        ..Draft::default()
    };
    let wrote = worker.shelf(move |shelf| shelf.write(draft)).await;
    wrote.unwrap().widget
}

async fn all(worker: &Worker) -> Vec<Widget> {
    worker
        .shelf(|shelf| Ok(shelf.list(Some(TALK))))
        .await
        .unwrap()
}

async fn in_context(worker: &Worker) -> usize {
    let all = all(worker).await;
    all.iter().filter(|widget| widget.in_context()).count()
}

/// The widget of the line `state`, and as many newer ones of the agent's as the
/// Context then has room for.
async fn before(bench: &Bench, state: &str) -> Widget {
    let worker = &bench.worker;
    let places: &[Place] = match state {
        "context" | "made way" | "taken out" | "kept" => &[Context],
        "context, dashboard" | "kept, both" => &[Context, Dashboard],
        "context, message" => &[Message, Context],
        "context, page" => &[Context, Page],
        "message" | "put there" => &[Message],
        "page" => &[Page],
        "dashboard" | "kept, dashboard" => &[Dashboard],
        _ => unreachable!("{state}"),
    };
    let its = write(worker, "its", places).await;
    let chosen = match state {
        "taken out" => Some(false),
        "put there" => Some(true),
        _ => None,
    };
    if chosen.is_some() {
        let chosen = worker.choose(its.id.clone(), Some(chosen), None).await;
        chosen.unwrap();
    }
    if state.starts_with("kept") {
        keep(bench, &its).await;
    }
    if state == "made way" {
        for _ in 0..IN_CONTEXT {
            write(worker, "another", &[Context]).await;
        }
    }
    while in_context(worker).await < IN_CONTEXT {
        write(worker, "another", &[Context]).await;
    }
    worker.get(&its.id).await.unwrap()
}

async fn keep(bench: &Bench, widget: &Widget) {
    bench.fake.keep(VIEW, &widget.id, &[], &[]);
    bench.worker.learn().await.unwrap();
}

/// Changes what the disk has of each widget, and starts the worker on that.
async fn start_on(bench: &Bench, change: impl Fn(&mut Value)) -> Arc<Worker> {
    for widget in all(&bench.worker).await {
        let file = bench.about(&widget.id);
        let mut about = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        change(&mut about);
        std::fs::write(file, about.to_string()).unwrap();
    }
    bench.again()
}

/// Does `event` to `its`. The worker from then on.
async fn happens(bench: &Bench, its: &Widget, event: &str) -> Arc<Worker> {
    let worker = bench.worker.clone();
    let id = its.id.clone();
    let places = match event {
        "context" => Some(vec![Context]),
        "message" => Some(vec![Message]),
        "page" => Some(vec![Page]),
        "dashboard" => Some(vec![Dashboard]),
        _ => None,
    };
    match event {
        "as it was" => {}
        "context" | "message" | "page" | "dashboard" | "no places" => {
            let again = Writing {
                widget_id: Some(id),
                version: Some(its.version()),
                places,
                ..writing(&[])
            };
            let written = worker.write(again).await;
            let written = written.unwrap_or_else(|refusal| panic!("{refusal}"));
            // Whoever wrote it reads the same as who lists it.
            let now = worker.get(&its.id).await.unwrap();
            assert_eq!(written.widget, now);
        }
        "another" => drop(write(&worker, "another", &[Context]).await),
        "put there" | "taken out" | "choice back" => {
            let shown = match event {
                "put there" => Some(true),
                "taken out" => Some(false),
                _ => None,
            };
            worker.choose(id, Some(shown), None).await.unwrap();
        }
        "kept" => keep(bench, its).await,
        "off Dashboard" => {
            bench.fake.take_off(VIEW);
            worker.learn().await.unwrap();
        }
        "removed" => worker.remove(id).await.unwrap(),
        "deleted" => {
            bench.fake.say(|said| said.talks = Some(Default::default()));
            worker.forget_the_gone().await.unwrap();
        }
        "archived" => {
            bench.fake.talk(false, true);
            worker.forget_the_gone().await.unwrap();
        }
        // What 0.1.0 wrote of one that nobody chose anything of.
        "older disk" => {
            return start_on(bench, |about| {
                if about["context"] == json!({}) {
                    about.as_object_mut().unwrap().remove("context");
                }
            })
            .await;
        }
        "ten on disk" => {
            while all(&worker).await.len() <= 10 {
                write(&worker, "another", &[Context]).await;
            }
            return start_on(bench, |about| {
                if about["title"] == "another" {
                    about["places"] = json!(["context"]);
                    about.as_object_mut().unwrap().remove("no_room");
                }
            })
            .await;
        }
        _ => unreachable!("{event}"),
    }
    worker
}

/// What `cockpit::widgets::list` and `cockpit::widgets::read` say of `widget`.
fn cell(widget: &Widget) -> String {
    let row = json!(Row::of(widget.clone(), None));
    let places = row["places"].as_array().unwrap().iter();
    let places = places.map(|place| place.as_str().unwrap()[..1].to_uppercase());
    let marks = [
        (widget.in_context(), "+"),
        (row["kept"] == true, "*"),
        (widget.out_of_context().is_some(), "?"),
    ];
    let marks = marks.iter().filter(|(is, _)| *is).map(|(_, mark)| mark);
    places.chain(marks.map(ToString::to_string)).collect()
}

/// The person finds it: as a message or the card of a page, in the Context, or on
/// the Dashboard.
fn is_somewhere(widget: &Widget) -> bool {
    let cell = cell(widget);
    cell.contains(['M', 'P', '+', '*'])
}

/// Where its agent is told that it is in the conversation, it is.
fn is_where_it_says(widget: &Widget) -> bool {
    let says = |why: &str| why.contains("in the conversation");
    !widget.out_of_context().is_some_and(says) || cell(widget).contains(['M', 'P'])
}

/// Prevents: a widget that is nowhere and was not removed, and a ninth in the
/// Context, by something that happened to it while it was as nobody had thought.
#[tokio::test]
async fn whatever_happens_to_a_widget_it_is_somewhere_and_eight_are_in_the_context() {
    let wide = |event: &str, cell: &str| format!(" | {cell:width$}", width = event.len().max(5));
    let columns = EVENTS.map(|event| wide(event, event)).concat();
    let mut lines = vec![format!("{:18}{}", "was, then", columns.trim_end())];
    for state in STATES {
        let mut line = format!("{state:18}");
        for event in EVENTS {
            let bench = bench();
            let its = before(&bench, state).await;
            let were: BTreeMap<_, _> = all(&bench.worker)
                .await
                .into_iter()
                .map(|widget| (widget.id.clone(), widget))
                .collect();
            let worker = happens(&bench, &its, event).await;
            let now = all(&worker).await;
            let about = format!("{state}, then {event}");
            let there = now.iter().filter(|widget| widget.in_context()).count();
            assert!(there <= IN_CONTEXT, "{about}: {there} in the Context");
            for id in were.keys() {
                let gone = event == "deleted" || (event == "removed" && *id == its.id);
                let widget = now.iter().find(|widget| widget.id == *id);
                assert_eq!(widget.is_none(), gone, "{about}: {id}");
                let Some(widget) = widget else { continue };
                assert!(is_somewhere(widget), "{about}: {widget:?}");
                assert!(is_where_it_says(widget), "{about}: {widget:?}");
            }
            let found = now.iter().find(|widget| widget.id == its.id);
            let cell = found.map_or("gone".to_string(), cell);
            line += &wide(event, &cell);
            // And so it is after the worker starts again.
            let again = bench.again();
            assert_eq!(all(&again).await, now, "{about}");
        }
        lines.push(line.trim_end().to_string());
    }
    let table = lines.join("\n");
    assert!(table == TABLE.trim(), "it is now:\n{table}\n");
}

/// Prevents: a widget that an agent says is on the Dashboard and that nobody finds,
/// and a message that goes as the person keeps what is in it.
#[tokio::test]
async fn one_for_the_dashboard_is_in_the_conversation_until_the_person_keeps_it() {
    let bench = bench();
    let worker = &bench.worker;
    let write = async |before: Option<&Widget>, places| {
        let writing = Writing {
            widget_id: before.map(|widget| widget.id.clone()),
            version: before.map(Widget::version),
            places,
            ..writing(&[])
        };
        let written = worker.write(writing).await;
        let written = written.unwrap_or_else(|refusal| panic!("{refusal}"));
        let mut said = written.warnings.into_iter();
        let said = said.find(|one| one.starts_with("only the person puts a widget"));
        (written.widget, said)
    };
    let (its, said) = write(None, Some(vec![Dashboard])).await;
    assert_eq!(its.told_places(), [Message, Dashboard]);
    // What they keep there is a page, and the phone opens none.
    assert!(said.unwrap().ends_with("this one is in the conversation."));
    let desk = App {
        pages: true,
        ..draws(10)
    };
    worker.app_came("desk", desk);
    let (its, said) = write(Some(&its), None).await;
    assert!(
        said.unwrap()
            .contains("if they want this one on their Dashboard")
    );
    let (its, said) = write(Some(&its), Some(vec![Dashboard, Page])).await;
    assert_eq!(its.told_places(), [Dashboard, Page]);
    assert!(said.unwrap().ends_with("this one is in the conversation."));

    keep(&bench, &its).await;
    // The message that it has still opens it.
    assert!(worker.open(its.id.clone(), At::Chat).await.is_ok());
    // And its next versions are where the person has it, and in no message more.
    for places in [Some(vec![Dashboard]), None] {
        let now = worker.get(&its.id).await.unwrap();
        let (now, said) = write(Some(&now), places).await;
        assert_eq!((now.told_places(), said), (vec![Dashboard], None));
    }
    bench.fake.take_off(VIEW);
    worker.learn().await.unwrap();
    let now = worker.get(&its.id).await.unwrap();
    assert_eq!(now.told_places(), [Message, Dashboard]);
}
