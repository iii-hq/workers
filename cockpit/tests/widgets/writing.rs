//! `cockpit::widgets::write` and what follows it.

use std::collections::HashMap;
use std::fs;
use std::sync::Arc;

use crate::support::mini::Mini;
use crate::support::{Bench, PHONE, TALK, bench, draws, ids, source, writing};
use cockpit::widgets::broker::At;
use cockpit::widgets::error::{Refusal, codes};
use cockpit::widgets::functions;
use cockpit::widgets::others::Decision;
use cockpit::widgets::shelf::Place;
use cockpit::widgets::worker::{App, Can, Commands, Does, Writing};
use iii_sdk::{InitOptions, register_worker};
use iii_widget_compiler::sdk::TABLE;
use serde_json::{Value, json};

async fn refusal(bench: &Bench, writing: Writing) -> Refusal {
    match bench.worker.write(writing).await {
        Ok(written) => panic!("{} was written", written.widget.id),
        Err(refusal) => refusal,
    }
}

#[tokio::test]
async fn the_person_is_told_what_it_can_do() {
    let bench = bench();
    let calls = ["orders::by-day", "photos::pause", "photos::nowhere"];
    let draft = Writing {
        observes: ids(&["orders::on-new"]),
        source: source(&calls).replace("void iii", "iii.on('orders::on-new', {}, () => {})"),
        ..writing(&calls)
    };
    let written = bench.worker.write(draft).await;
    let written = written.unwrap_or_else(|refusal| panic!("{refusal}"));
    let can = |id: &str, title: Option<&str>, does, here| Can {
        function_id: id.to_string(),
        title: title.map(str::to_string),
        does,
        here,
        new: false,
    };
    let expected = [
        can("orders::on-new", None, Does::Observes, true),
        can(
            "orders::by-day",
            Some("Read the orders of each day"),
            Does::Reads,
            true,
        ),
        can(
            "photos::pause",
            Some("Pause the photos"),
            Does::Changes,
            true,
        ),
        // Nobody says that it only reads.
        can("photos::nowhere", None, Does::Changes, false),
    ];
    assert_eq!(written.can, expected);
    assert_eq!(written.widget.version(), 1);
    let bundle = written.widget.now().hash.clone();
    let bundle = bench.worker.shelf(move |shelf| shelf.bundle(&bundle));
    assert!(bundle.await.unwrap().contains("Hello, Ana"));
}

#[tokio::test]
async fn what_is_left_out_stays_as_it_was() {
    let bench = bench();
    let one = bench.worker.write(writing(&["photos::pause"])).await;
    let one = one.ok().unwrap().widget;
    let again = Writing {
        session_id: TALK.to_string(),
        widget_id: Some(one.id.clone()),
        version: Some(1),
        title: Some("  Photos\n on hold ".to_string()),
        source: source(&["photos::pause"]),
        ..Writing::default()
    };
    let mut changes = bench.worker.changes();
    let two = bench.worker.write(again).await.ok().unwrap().widget;
    assert_eq!(two.title, "Photos on hold");
    assert_eq!((&two.text, &two.calls), (&one.text, &one.calls));
    let changed = changes.try_recv().unwrap();
    assert_eq!((changed.version, changed.removed), (2, false));
}

#[tokio::test]
async fn mistakes_come_back_with_their_place_and_nothing_is_written() {
    let bench = bench();
    let wrong = "import { Text } from '@iii-dev/native-ui'\nexport default function Main() {\n  return <Txt>Hi</Txt>\n}\n";
    let draft = Writing {
        source: wrong.to_string(),
        ..writing(&[])
    };
    let refused = refusal(&bench, draft).await;
    assert_eq!(refused.code, codes::WONT_COMPILE);
    assert!(refused.message.contains("3:11"), "{refused}");
    assert!(refused.message.contains("Did you mean Text"), "{refused}");
    let list = bench.worker.shelf(|shelf| Ok(shelf.list(None)));
    assert!(list.await.unwrap().is_empty());
}

#[tokio::test]
async fn a_request_has_limits() {
    let bench = bench();
    let long = "x".repeat(70 << 10);
    let many: Vec<String> = (0..25).map(|at| format!("a::f{at}")).collect();
    let cases = [
        (
            Writing {
                source: long,
                ..writing(&[])
            },
            codes::TOO_BIG,
        ),
        (
            Writing {
                title: Some("x".repeat(61)),
                ..writing(&[])
            },
            codes::BAD_REQUEST,
        ),
        (
            Writing {
                title: Some(" ".to_string()),
                ..writing(&[])
            },
            codes::BAD_REQUEST,
        ),
        (
            Writing {
                text: None,
                ..writing(&[])
            },
            codes::BAD_REQUEST,
        ),
        (
            Writing {
                places: Some(vec![]),
                ..writing(&[])
            },
            codes::BAD_REQUEST,
        ),
        (
            Writing {
                calls: Some(many),
                ..writing(&[])
            },
            codes::TOO_BIG,
        ),
        (
            Writing {
                calls: ids(&["orders"]),
                ..writing(&[])
            },
            codes::BAD_REQUEST,
        ),
        (
            Writing {
                calls: ids(&["secrets::get"]),
                ..writing(&[])
            },
            codes::BAD_REQUEST,
        ),
        (
            Writing {
                calls: ids(&["engine::fn"]),
                ..writing(&[])
            },
            codes::BAD_REQUEST,
        ),
        (
            Writing {
                widget_id: Some("w_1".to_string()),
                ..writing(&[])
            },
            codes::NOT_FOUND,
        ),
        (
            Writing {
                session_id: "gone".to_string(),
                ..writing(&[])
            },
            codes::NOT_FOUND,
        ),
    ];
    for (at, (draft, code)) in cases.into_iter().enumerate() {
        let refused = refusal(&bench, draft).await;
        assert_eq!(refused.code, code, "{at}: {refused}");
    }
}

#[tokio::test]
async fn an_agent_hears_when_the_app_is_too_old_for_what_it_writes() {
    let bench = bench();
    let too_old = async || {
        let written = bench.worker.write(writing(&[])).await.ok().unwrap();
        written.warnings.iter().any(|one| one.contains("iii app"))
    };
    assert!(!too_old().await);
    // One of before the catalogue of the widget draws its words.
    bench.worker.app_came(PHONE, draws(9));
    assert!(too_old().await);
    bench.worker.app_came("computer", draws(11));
    assert!(!too_old().await);
    bench.worker.app_left("computer");
    assert!(too_old().await);
    // With none here nothing is said: it is drawn when one opens.
    bench.worker.app_left(PHONE);
    assert!(!too_old().await);
}

/// A page in an app without pages is a row that says nothing.
#[tokio::test]
async fn an_agent_hears_when_no_app_opens_the_page_it_wrote() {
    let bench = bench();
    let page = async |places: &[Place]| {
        let mut writing = writing(&[]);
        writing.source =
            "import { Card, Text } from '@iii-dev/native-ui'\nexport default function Main() {\n  \
return <Card testTag=\"orders\"><Text>12</Text></Card>\n}\n"
                .to_string();
        writing.places = Some(places.to_vec());
        bench.worker.write(writing).await.ok().unwrap().warnings
    };
    assert!(page(&[Place::Message]).await.is_empty());
    let warnings = page(&[Place::Page]).await;
    assert!(
        warnings.len() == 1 && warnings[0].contains("can't open a page"),
        "{warnings:?}"
    );
    // One that has pages and can't draw this one is of no use.
    let old = App {
        pages: true,
        ..draws(9)
    };
    bench.worker.app_came("computer", old);
    assert_eq!(page(&[Place::Page]).await.len(), 1);
    let new = App {
        pages: true,
        ..draws(10)
    };
    bench.worker.app_came("computer", new);
    assert!(page(&[Place::Page]).await.is_empty());
    bench.worker.app_left("computer");
    bench.worker.app_left(PHONE);
    assert!(page(&[Place::Page]).await.is_empty());
}

/// Prevents: a script that has to find out its own ids, and one that is given an
/// id which its shell reads as more than that.
#[tokio::test]
async fn who_writes_one_that_is_pushed_to_gets_the_commands() {
    let bench = bench();
    let plain = bench.worker.write(writing(&[])).await.ok().unwrap();
    assert_eq!(plain.push, None);
    let drawn = "import { Text, useData } from '@iii-dev/native-ui'\n\
        export default function Main() { const n = useData<number>(); return <Text>{n() ?? 0}</Text> }\n";
    let fed = Writing {
        source: drawn.to_string(),
        ..writing(&[])
    };
    let fed = bench.worker.write(fed).await.ok().unwrap();
    let (id, push) = (fed.widget.id.clone(), fed.push.unwrap());
    let call = format!("iii call cockpit::widgets::push widget_id={id} session_id={TALK}");
    assert_eq!(push.one, format!("{call} --no-follow"));
    assert_eq!(push.many, format!("{call} --print-result"));
    let mut odd = fed.widget;
    odd.session_id = "a b'; touch x".to_string();
    let odd = Commands::of(&odd).one;
    assert!(
        odd.contains(r"session_id='a b'\''; touch x' --no-follow"),
        "{odd}"
    );
}

/// Prevents: an agent that writes one after another, because nothing says that the
/// person doesn't have them in the Context.
#[tokio::test]
async fn an_agent_is_told_when_its_widget_is_not_in_the_context() {
    let bench = bench();
    let for_context = || Writing {
        places: Some(vec![Place::Context]),
        ..writing(&[])
    };
    let mut changes = bench.worker.changes();
    let wrote = bench.worker.write(for_context()).await.ok().unwrap();
    assert_eq!(wrote.warnings, [""; 0]);
    let id = wrote.widget.id;
    assert!(!changes.try_recv().unwrap().context);
    bench
        .worker
        .choose(id.clone(), Some(Some(false)), None)
        .await
        .unwrap();
    let told = changes.try_recv().unwrap();
    assert_eq!(
        (told.widget_id, told.version, told.context),
        (id.clone(), 1, true)
    );
    let again = Writing {
        widget_id: Some(id),
        version: Some(1),
        ..for_context()
    };
    let warnings = bench.worker.write(again).await.ok().unwrap().warnings;
    let words =
        "the person took it out of the Context, and it stays out. Don't put another in its place.";
    assert_eq!(warnings, [words]);
    changes.try_recv().unwrap();
    // The ninth says which one made way for it, and so does that one.
    for at in 1..=9 {
        let wrote = bench.worker.write(for_context()).await.ok().unwrap();
        assert_eq!(
            wrote.warnings.len(),
            usize::from(at == 9),
            "{:?}",
            wrote.warnings
        );
        assert_eq!(changes.try_recv().unwrap().widget_id, wrote.widget.id);
        if at == 9 {
            let out = changes.try_recv().unwrap();
            assert!(out.context && wrote.warnings[0].contains(&out.widget_id));
        }
        assert!(changes.try_recv().is_err());
    }
    // An app that has no widgets there.
    let bench = self::bench();
    let old = App {
        context: false,
        ..draws(10)
    };
    bench.worker.app_came(PHONE, old);
    let words = "the iii app that is connected has no widgets in the Context: the person sees this one in the conversation.";
    let wrote = bench.worker.write(for_context()).await.ok().unwrap();
    assert_eq!(wrote.warnings, [words]);
    assert_eq!(
        bench
            .worker
            .write(writing(&[]))
            .await
            .ok()
            .unwrap()
            .warnings,
        [""; 0]
    );
    bench.worker.app_came("computer", draws(10));
    assert_eq!(
        bench
            .worker
            .write(for_context())
            .await
            .ok()
            .unwrap()
            .warnings,
        [""; 0]
    );
}

#[tokio::test]
async fn an_agent_is_told_of_blocks_without_a_name_in_a_page_alone() {
    let bench = bench();
    bench.worker.app_left(PHONE);
    for (place, told) in [(Place::Message, 0), (Place::Page, 1)] {
        let mut writing = writing(&[]);
        writing.places = Some(vec![place]);
        let written = bench.worker.write(writing).await.ok().unwrap();
        let of_names = written
            .warnings
            .iter()
            .filter(|one| one.contains("testTag"));
        assert_eq!(of_names.count(), told, "{:?}", written.warnings);
    }
}

#[tokio::test]
async fn the_rules_of_the_conversation_are_heard_while_it_is_written() {
    let bench = bench();
    let fake = &bench.fake;
    fake.rule("photos::pause", Decision::Ask, "asks");
    fake.rule("photos::delete", Decision::Deny, "not_allowed");
    let calls = ["photos::pause", "photos::delete"];
    let written = bench.worker.write(writing(&calls)).await.ok().unwrap();
    assert_eq!(written.warnings.len(), 2, "{:?}", written.warnings);
    assert!(written.warnings[0].contains("asked each time"));
    assert!(written.warnings[1].contains("may not call photos::delete"));

    // In another harness's conversation nobody could answer for its buttons.
    fake.rule("photos::pause", Decision::Deny, "another_harness");
    let refused = refusal(&bench, writing(&["photos::pause"])).await;
    assert_eq!(refused.code, codes::NOT_HERE);
    assert!(refused.message.contains("Leave `calls` and `observes` out"));
    fake.say(|said| said.harness_away = true);
    let refused = refusal(&bench, writing(&["photos::pause"])).await;
    assert_eq!(refused.code, codes::OFFLINE);
    // A drawing needs none of it.
    assert!(bench.worker.write(writing(&[])).await.is_ok());
}

/// Whoever was off as a conversation was deleted hears of it from nobody.
#[tokio::test]
async fn the_widgets_of_a_conversation_that_is_gone_are_found_later() {
    let bench = bench();
    let [gone, kept] = [
        bench.worker.write(writing(&[])),
        bench.worker.write(writing(&[])),
    ];
    let gone = gone.await.ok().unwrap().widget.id;
    let kept = kept.await.ok().unwrap().widget.id;
    bench.fake.keep("sale", &kept, &[], &[]);
    let there = async |id: &String| {
        let id = id.clone();
        bench
            .worker
            .shelf(move |shelf| shelf.get(&id))
            .await
            .is_ok()
    };
    // Nobody can say, so nothing goes.
    bench.fake.say(|said| said.talks = None);
    let unknown = bench.worker.forget_the_gone().await;
    assert_eq!(unknown.unwrap_err().code, codes::OFFLINE);
    assert!(there(&gone).await);
    bench.fake.talk(false, true);
    bench.worker.forget_the_gone().await.unwrap();
    assert!(there(&gone).await, "an archived one may be back");
    bench.fake.say(|said| said.talks = Some(HashMap::new()));
    let mut changes = bench.worker.changes();
    bench.worker.forget_the_gone().await.unwrap();
    assert!(!there(&gone).await && !there(&kept).await);
    for _ in 0..2 {
        let told = changes.try_recv().unwrap();
        assert!(told.removed && [&gone, &kept].contains(&&told.widget_id));
    }
    assert!(bench.fake.views().is_empty(), "nor is it on the Dashboard");
}

#[tokio::test]
async fn its_agent_hears_once_what_went_wrong() {
    let bench = bench();
    let id = bench.worker.write(writing(&[])).await.ok().unwrap();
    let id = id.widget.id;
    let report = |error: &'static str, tell| bench.worker.report(&id, 1, error, tell);
    let told = || bench.fake.say(|said| said.told.clone());

    assert!(
        report("TypeError: x is undefined\n at Main", false)
            .await
            .unwrap()
    );
    assert!(!report("TypeError: x is undefined", false).await.unwrap());
    let [(session, text, _)] = &told()[..] else {
        panic!("{:?}", told());
    };
    assert_eq!(session, TALK);
    assert!(text.starts_with("[widgets] "), "{text}");
    assert!(
        text.contains("x is undefined") && text.contains(&id),
        "{text}"
    );
    // Read again, it is in the row too.
    let shown = id.clone();
    let widget = bench.worker.shelf(move |shelf| shelf.get(&shown)).await;
    assert_eq!(widget.unwrap().trouble.unwrap().version, 1);
    assert!(
        !bench
            .worker
            .report(&id, 7, "an old screen", true)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn an_agent_that_rests_hears_it_when_the_person_says_so() {
    let bench = bench();
    bench.fake.talk(false, false);
    let id = bench.worker.write(writing(&[])).await.ok().unwrap();
    let id = id.widget.id;
    let report = |tell| bench.worker.report(&id, 1, "TypeError", tell);
    assert!(!report(false).await.unwrap());
    assert!(report(true).await.unwrap());
    bench.fake.talk(false, true);
    assert!(!report(true).await.unwrap());
    assert_eq!(bench.fake.say(|said| said.told.len()), 1);
}

#[tokio::test]
async fn a_deleted_conversation_takes_its_widgets() {
    let bench = bench();
    let id = bench.worker.write(writing(&[])).await.ok().unwrap();
    let id = id.widget.id;
    let mut changes = bench.worker.changes();
    bench.worker.forget(TALK.to_string()).await.unwrap();
    let changed = changes.try_recv().unwrap();
    assert!(changed.removed && changed.widget_id == id);
    assert!(bench.worker.open(id, At::Chat).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn the_person_is_taken_for_one_only_while_the_harness_keeps_agents_out() {
    let bench = bench();
    let after = async |seconds: u64, away: bool, older: bool| {
        bench.fake.say(|said| {
            said.harness_away = away;
            said.harness_older = older;
        });
        tokio::time::advance(std::time::Duration::from_secs(seconds)).await;
        let is = bench.worker.is_the_persons().await;
        is.map_or_else(|refusal| refusal.code, |()| "served")
    };
    assert_eq!(after(0, true, false).await, codes::OFFLINE);
    assert_eq!(after(0, false, true).await, codes::HARNESS_OUTDATED);
    assert_eq!(after(0, false, false).await, "served", "updated: at once");
    assert_eq!(
        after(11, true, false).await,
        "served",
        "it did until it left"
    );
    assert_eq!(after(11, false, true).await, codes::HARNESS_OUTDATED);
    assert_eq!(
        after(11, true, false).await,
        codes::OFFLINE,
        "the last was older"
    );
}

/// What the version was kept with, and not what the worker of today has.
#[tokio::test(flavor = "multi_thread")]
async fn the_app_is_told_the_catalogue_that_the_version_needs() {
    let bench = bench();
    let written = bench.worker.write(writing(&[])).await;
    let id = written
        .unwrap_or_else(|refusal| panic!("{refusal}"))
        .widget
        .id;
    let about = bench.about(&id);
    let mut kept: Value = serde_json::from_slice(&fs::read(&about).unwrap()).unwrap();
    let version = &mut kept["versions"][0];
    assert_eq!(version["catalog"], TABLE.since.least);
    version["catalog"] = json!(12);
    fs::write(&about, kept.to_string()).unwrap();

    let mini = Mini::start().await;
    let iii = Arc::new(register_worker(&mini.url, InitOptions::default()));
    functions::register(&iii, &bench.again());
    let is_open = |frame: &Value| {
        frame["type"] == "registerfunction" && frame["id"] == "cockpit::widgets::open"
    };
    mini.wait("cockpit::widgets::open", is_open).await;
    mini.say(
        json!({ "type": "invokefunction", "function_id": "cockpit::widgets::open",
        "invocation_id": "00000000-0000-4000-8000-000000000001", "data": { "widget_id": id } }),
    );
    let is_answer = |frame: &Value| {
        frame["type"] == "invocationresult" && frame["function_id"] == "cockpit::widgets::open"
    };
    let answer = mini.wait("the answer", is_answer).await;
    assert_eq!(answer["result"]["catalog"], 12, "{answer:#}");
}
