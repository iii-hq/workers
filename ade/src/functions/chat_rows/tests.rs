use super::super::showing::{CHANGES_IN, MOST_CHANGES, SHOW_WITHIN};
use super::super::themes;
use super::*;

struct Bench {
    showing: Showing,
    bell: watch::Sender<()>,
}

fn bench() -> Bench {
    Bench {
        showing: Showing::new(),
        bell: watch::Sender::new(()),
    }
}

fn input(value: Value) -> ArrangeInput {
    serde_json::from_value(value).unwrap()
}

fn pull_request_first() -> Value {
    json!({ "items": [{ "item": "pull_request", "line": "top", "at": 0 }] })
}

/// The rows a window has: iii's own, with the pull request at the top.
fn on_screen() -> Arrangement {
    let items = json!([
        { "item": "pull_request", "line": "top", "at": 0 },
        { "item": "project_icon", "line": "top", "at": 1 },
        { "item": "project_name", "line": "top", "at": 2 },
        { "item": "spacer", "line": "top", "at": 3 },
        { "item": "time", "line": "top", "at": 4 },
        { "item": "title", "line": "middle", "at": 0 },
        { "item": "spacer", "line": "bottom", "at": 0 },
        { "item": "sub_agents", "line": "bottom", "at": 1 },
        { "item": "harness", "line": "bottom", "at": 2 },
        { "item": "issues", "line": "hidden", "at": 0 },
    ]);
    serde_json::from_value(json!({
        "items": items, "same_height": false, "title_wraps": true
    }))
    .unwrap()
}

fn seen(changed: bool, compact: bool) -> Seen {
    Seen {
        unplaced: None,
        arrangement: on_screen(),
        changed,
        compact,
    }
}

impl Bench {
    async fn arrange(&self, value: Value) -> Result<ArrangeOutput, Refused> {
        arrange(&self.showing, &self.bell, input(value), None, true).await
    }

    /// `arrange` for a chat that a window has open, which says `seen` to it.
    async fn arrange_in_window(&self, value: Value, seen: Seen) -> (ArrangeOutput, Change) {
        let mut rung = self.bell.subscribe();
        let asking = Some("chat-1".to_string());
        let asked = arrange(&self.showing, &self.bell, input(value), asking, true);
        let window = async {
            rung.changed().await.unwrap();
            let change = changes(&self.showing).pop().unwrap();
            let seen = showing::Seen::Rows(seen);
            assert!(!self.showing.take("another", seen.clone()));
            assert!(self.showing.take(&change.id, seen));
            change
        };
        let (said, change) = tokio::join!(asked, window);
        (said.unwrap(), change)
    }
}

/// Every refusal names what is wrong and what there is, and takes nobody's
/// turn.
#[tokio::test]
async fn what_is_wrong_is_named_and_changes_nothing() {
    let bench = bench();
    let rung = bench.bell.subscribe();
    let row = |item: Value| json!({ "items": [item] });
    let nothing = "`items`, `same_height`, `title_wraps` or `reset`";
    for (wrong, names) in [
        (json!({}), [nothing, "nothing to change"]),
        (
            json!({ "items": [], "reset": false }),
            [nothing, "nothing to change"],
        ),
        (
            json!({ "session_id": "chat-1" }),
            [nothing, "nothing to change"],
        ),
        (
            json!({ "reset": true, "sameheight": true }),
            ["`sameheight`", "`same_height`"],
        ),
        (
            row(json!({ "item": "title", "line": "top", "befor": "time" })),
            ["`befor`", "`before`"],
        ),
        (
            row(json!({ "item": "badge", "line": "top" })),
            ["no item `badge`", "`pull_request`"],
        ),
        // In a layout's own list, and not offered here.
        (
            row(json!({ "item": "environment", "line": "top" })),
            ["no item `environment`", "`spacer`"],
        ),
        (
            row(json!({ "item": "title", "line": "left" })),
            ["no line `left`", "`top`, `middle`, `bottom`, `hidden`"],
        ),
        (
            row(json!({ "item": "title", "line": "top", "before": "age" })),
            ["no item `age`", "`time`"],
        ),
        (
            row(json!({ "item": "issues", "line": "top", "before": "title", "at": 0 })),
            ["`issues`", "both `before` and `at`"],
        ),
        (
            row(json!({ "item": "title", "line": "hidden" })),
            ["`title`", "`top`, `middle` or `bottom`"],
        ),
        (
            row(json!({ "item": "status", "line": "hidden" })),
            ["no item `status`", "`time`"],
        ),
        (
            row(json!({ "item": "spacer", "line": "hidden" })),
            ["`spacer`", "`top`, `middle` or `bottom`"],
        ),
        (
            json!({ "items": [
                { "item": "issues", "line": "top" },
                { "item": "issues", "line": "hidden" },
            ] }),
            ["`issues`", "twice"],
        ),
        (
            json!({ "items": vec![json!({ "item": "spacer", "line": "top" }); MOST_ITEMS + 1] }),
            ["25", "24"],
        ),
    ] {
        let Err(Refused::Invalid(why)) = bench.arrange(wrong.clone()).await else {
            panic!("{wrong} was taken");
        };
        for name in names {
            assert!(why.contains(name), "{name} is not in: {why}");
        }
        assert!(why.ends_with("Nothing was changed"), "{why}");
    }
    assert!(!rung.has_changed().unwrap());
    // None of them counted.
    assert!(bench.showing.room().is_ok());
}

#[test]
fn what_can_be_asked_goes_to_the_window_as_it_is() {
    let asked = json!({
        "items": [
            { "item": "spacer", "line": "top" },
            { "item": "pull_request", "line": "top", "before": "time" },
            { "item": "spacer", "line": "bottom", "at": 1 },
            { "item": "time", "line": "hidden" },
        ],
        "title_wraps": false,
        "reset": true,
    });
    let mut called = asked.clone();
    // The engine's own key in a call.
    called["_caller_worker_id"] = json!("harness");
    assert_eq!(json!(checked(input(called)).unwrap()), asked);
    let most = json!({ "items": vec![json!({ "item": "spacer", "line": "top" }); MOST_ITEMS] });
    assert!(checked(input(most)).is_ok());
    for one in [
        json!({ "same_height": false }),
        json!({ "title_wraps": true }),
    ] {
        assert!(checked(input(one)).is_ok());
    }
}

#[tokio::test]
async fn a_window_with_the_chat_shows_it_and_says_what_it_has() {
    let bench = bench();
    let (said, change) = bench
        .arrange_in_window(pull_request_first(), seen(true, false))
        .await;
    assert_eq!(change.session_id, "chat-1");
    assert_eq!(
        json!(change),
        json!({
            "id": change.id, "session_id": "chat-1", "reset": false,
            "items": [{ "item": "pull_request", "line": "top", "at": 0 }],
        })
    );
    assert!(said.shown && said.changed);
    assert!(said.note.contains("Undo"), "{}", said.note);
    assert!(!said.note.contains("compact"), "{}", said.note);
    assert_eq!(said.arrangement, Some(on_screen()));
}

#[tokio::test]
async fn what_the_rows_have_can_be_sent_back() {
    let bench = bench();
    let mut hidden = seen(true, false);
    let is_time = |placed: &&mut Placed| placed.item == Item::Time;
    let items = &mut hidden.arrangement.items;
    items.iter_mut().find(is_time).unwrap().line = Line::Hidden;
    for seen in [seen(true, false), hidden] {
        let has = json!(seen.arrangement);
        let (said, _) = bench.arrange_in_window(pull_request_first(), seen).await;
        let back = json!(said.arrangement.unwrap());
        assert_eq!(back, has);
        let again = checked(input(back)).unwrap();
        assert_eq!(json!(again.items), has["items"]);
        assert_eq!(again.title_wraps, Some(true));
        assert_eq!(again.same_height, Some(false));
    }
    // Longer than `arrange` takes: not given in part.
    let mut long = seen(true, false);
    let spacer = Placed {
        item: Item::Spacer,
        line: Line::Top,
        at: 0,
    };
    long.arrangement.items.resize(MOST_ITEMS + 1, spacer);
    let (said, _) = bench.arrange_in_window(pull_request_first(), long).await;
    assert!(said.shown);
    assert_eq!(said.arrangement, None);
}

#[tokio::test]
async fn the_note_says_when_there_was_nothing_to_do_and_when_rows_are_compact() {
    let bench = bench();
    let (said, _) = bench
        .arrange_in_window(pull_request_first(), seen(false, false))
        .await;
    assert!(said.shown && !said.changed);
    assert!(said.note.contains("already"), "{}", said.note);
    assert!(!said.note.contains("Undo"), "{}", said.note);

    let (said, _) = bench
        .arrange_in_window(pull_request_first(), seen(true, true))
        .await;
    assert!(
        said.note.contains("only whether the issues show"),
        "{}",
        said.note
    );
    assert!(said.note.contains("Undo"), "{}", said.note);
}

#[tokio::test(start_paused = true)]
async fn without_such_a_window_nothing_changes_and_it_says_so() {
    let bench = bench();
    let rows = || input(pull_request_first());
    let asking = Some("chat-1".to_string());
    let said = arrange(&bench.showing, &bench.bell, rows(), asking, true)
        .await
        .unwrap();
    assert!(!said.shown && !said.changed && said.arrangement.is_none());
    assert!(
        said.note.contains("No open window that can show it"),
        "{}",
        said.note
    );
    // A window that comes later doesn't change under the person.
    assert!(changes(&bench.showing).is_empty());

    let said = bench.arrange(pull_request_first()).await.unwrap();
    assert!(!said.shown);
    assert!(said.note.contains("names no chat"), "{}", said.note);
}

#[tokio::test(start_paused = true)]
async fn calls_nobody_sees_do_not_hold_up_the_others_for_long() {
    let bench = bench();
    let call = || {
        let asking = Some("chat-1".to_string());
        let rows = input(pull_request_first());
        arrange(&bench.showing, &bench.bell, rows, asking, true)
    };
    let since = tokio::time::Instant::now();
    let (one, two, three, four) = tokio::join!(call(), call(), call(), call());
    for said in [one, two, three] {
        assert!(!said.unwrap().shown);
    }
    let Err(Refused::TooMany(why)) = four else {
        panic!("it waited for all of them");
    };
    assert!(why.contains("still on their way"), "{why}");
    assert_eq!(since.elapsed().as_secs(), 12);
}

#[tokio::test(start_paused = true)]
async fn looks_and_rows_count_together() {
    let bench = bench();
    // As a look counts itself; see the themes' own test of the limit.
    for _ in 1..MOST_CHANGES {
        bench.showing.room().unwrap();
        bench.showing.count();
    }
    // What no window took costs nothing.
    for _ in 0..MOST_CHANGES {
        bench.arrange(pull_request_first()).await.unwrap();
    }
    bench
        .arrange_in_window(pull_request_first(), seen(true, false))
        .await;
    let Err(Refused::TooMany(why)) = bench.arrange(pull_request_first()).await else {
        panic!("a fifth change in a minute");
    };
    assert!(why.contains("the look or the chat rows"), "{why}");
    assert!(why.contains("60 s") || why.contains("61 s"), "{why}");
    // A look has no room either.
    assert!(bench.showing.room().is_err());
    tokio::time::advance(CHANGES_IN).await;
    assert!(bench.arrange(pull_request_first()).await.is_ok());
}

fn asked(value: Value) -> What {
    What::Rows(checked(input(value)).unwrap())
}

#[test]
fn looks_and_rows_do_not_take_each_others_change() {
    let Bench { showing, .. } = bench();
    let look = showing::Seen::Look(themes::Seen::default());
    let rows = showing::Seen::Rows(seen(true, false));

    let change = showing.begin("chat-1", asked(pull_request_first()));
    assert_eq!(themes::current(&showing), None);
    assert!(!showing.take(&change.id, look.clone()));

    // Nor does one push the other out.
    let ocean = showing.begin("chat-1", What::Look("ocean".into()));
    assert!(!showing.take(&ocean.id, rows.clone()));
    let iris = showing.begin("chat-1", What::Look("iris".into()));
    let more = showing.begin("chat-1", asked(json!({ "title_wraps": true })));
    let ids: Vec<_> = changes(&showing).into_iter().map(|one| one.id).collect();
    assert_eq!(ids, [change.id.clone(), more.id.clone()]);
    assert!(showing.take(&change.id, rows.clone()));
    assert!(showing.take(&more.id, rows));
    // A look replaces the one before.
    assert_eq!(themes::current(&showing).unwrap().theme_id, "iris");
    assert!(!showing.take(&ocean.id, look.clone()));
    assert!(showing.take(&iris.id, look));
}

/// Two windows with rows of their own, and two changes right after each other:
/// the second window still finds the first change after the other took both.
#[tokio::test(start_paused = true)]
async fn a_slow_window_finds_every_change_and_the_agent_hears_the_first() {
    let bench = bench();
    let (_, one) = bench
        .arrange_in_window(pull_request_first(), seen(true, false))
        .await;
    let wraps = json!({ "title_wraps": true });
    let (_, two) = bench.arrange_in_window(wraps, seen(true, false)).await;
    assert_eq!(changes(&bench.showing), [one.clone(), two.clone()]);

    let showing = &bench.showing;
    let three = showing.begin("chat-1", asked(json!({ "reset": true })));
    let rows = |changed| showing::Seen::Rows(seen(changed, false));
    assert!(showing.take(&three.id, rows(true)));
    // The slow window, with all of them, before the agent's call looks.
    for id in [&one.id, &two.id, &three.id] {
        assert!(showing.take(id, rows(false)));
    }
    assert_eq!(showing.wait(&three).await, Some(rows(true)));

    tokio::time::advance(SHOW_WITHIN).await;
    assert!(changes(showing).is_empty());
    assert!(!showing.take(&three.id, rows(true)));
}

/// Only a window knows what is on a line, so it finds out.
#[tokio::test(start_paused = true)]
async fn a_place_before_what_is_not_on_the_line_is_refused() {
    let bench = bench();
    let asks = || json!({ "items": [{ "item": "issues", "line": "top", "before": "title" }] });
    for (there, says) in [
        (
            vec![Item::ProjectIcon, Item::Time],
            "`top` has `project_icon`, `time`",
        ),
        (vec![], "`top` is empty"),
    ] {
        let mut rung = bench.bell.subscribe();
        let asking = Some("chat-1".to_string());
        let asked = arrange(&bench.showing, &bench.bell, input(asks()), asking, true);
        let windows = async {
            rung.changed().await.unwrap();
            let change = changes(&bench.showing).pop().unwrap();
            let mut refuses = seen(false, false);
            refuses.unplaced = Some(Unplaced {
                item: Item::Issues,
                line: Line::Top,
                before: Item::Title,
                there,
            });
            assert!(!bench.showing.take(&change.id, showing::Seen::Rows(refuses)));
            // No window gets it again, nor shows what the agent hears was refused.
            assert!(changes(&bench.showing).is_empty());
            let other = showing::Seen::Rows(seen(true, false));
            assert!(!bench.showing.take(&change.id, other));
        };
        let (Err(Refused::Invalid(why)), ()) = tokio::join!(asked, windows) else {
            panic!("it was taken");
        };
        assert!(
            why.contains("`issues` can't go before `title` on `top`"),
            "{why}"
        );
        assert!(why.contains(says), "{why}");
        assert!(why.ends_with("Nothing was changed"), "{why}");
    }
    // Neither counted.
    for _ in 1..MOST_CHANGES {
        bench.showing.count();
    }
    assert!(bench.showing.room().is_ok());
}

/// The names stand in the refusals, in the description and in the types.
#[test]
fn the_names_are_the_same_everywhere() {
    let schema = json!(schemars::schema_for!(ArrangeInput));
    let of = |kind: &str| schema["definitions"][kind]["enum"].clone();
    assert_eq!(of("Item"), json!(ITEMS));
    assert_eq!(of("Line"), json!(LINES));
    for name in ITEMS.iter().chain(&LINES) {
        assert!(ARRANGE_DOES.contains(&format!("`{name}`")), "{name}");
    }
    assert!(ARRANGE_DOES.contains(&format!("At most {MOST_CHANGES} changes")));
    let fields = |schema: &Value| {
        let fields = schema["properties"].as_object().unwrap();
        fields.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(
        fields(&schema),
        ["items", "reset", "same_height", "session_id", "title_wraps"]
    );
    let one = &schema["definitions"]["MoveInput"];
    assert_eq!(fields(one), ["at", "before", "item", "line"]);
    assert_eq!(one["required"], json!(["item", "line"]));
}
