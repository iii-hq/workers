use super::super::showing::{CHANGES_IN, MOST_CHANGES};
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
        { "item": "status", "line": "top", "at": 4 },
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
            let change = current(&self.showing).unwrap();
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
            row(json!({ "item": "title", "line": "top", "befor": "status" })),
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
            row(json!({ "item": "title", "line": "top", "before": "time" })),
            ["no item `time`", "`status`"],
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
            ["`status`", "Settings, Appearance, Chat rows"],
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
    for _ in 0..MOST_CHANGES {
        bench.arrange(json!({ "reset": true })).await.unwrap();
    }
}

#[test]
fn what_can_be_asked_goes_to_the_window_as_it_is() {
    let asked = json!({
        "items": [
            { "item": "spacer", "line": "top" },
            { "item": "pull_request", "line": "top", "before": "status" },
            { "item": "spacer", "line": "bottom", "at": 1 },
            { "item": "issues", "line": "hidden" },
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
    let status = |placed: &&mut Placed| placed.item == Item::Status;
    let items = &mut hidden.arrangement.items;
    items.iter_mut().find(status).unwrap().line = Line::Hidden;
    for seen in [seen(true, false), hidden] {
        let person_hides = seen.arrangement != on_screen();
        let (said, _) = bench.arrange_in_window(pull_request_first(), seen).await;
        let back = json!(said.arrangement.unwrap());
        assert_eq!(back.to_string().contains("status"), !person_hides);
        let again = checked(input(back.clone())).unwrap();
        assert_eq!(json!(again.items), back["items"]);
        assert_eq!(again.title_wraps, Some(true));
        assert_eq!(again.same_height, Some(false));
    }
    // Longer than `arrange` takes: not given in part.
    let mut long = on_screen();
    let spacer = Placed {
        item: Item::Spacer,
        line: Line::Top,
        at: 0,
    };
    long.items.resize(MOST_ITEMS + 1, spacer);
    assert_eq!(given_back(long), None);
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
    assert!(said.note.contains("compact rows"), "{}", said.note);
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
    assert!(said.note.contains("No open window"), "{}", said.note);
    // A window that comes later doesn't change under the person.
    assert_eq!(current(&bench.showing), None);

    let said = bench.arrange(pull_request_first()).await.unwrap();
    assert!(!said.shown);
    assert!(said.note.contains("names no chat"), "{}", said.note);
}

#[tokio::test(start_paused = true)]
async fn looks_and_rows_count_together() {
    let bench = bench();
    // As a look counts itself; see the themes' own test of the limit.
    for _ in 1..MOST_CHANGES {
        bench.showing.room().unwrap();
        bench.showing.count();
    }
    bench.arrange(pull_request_first()).await.unwrap();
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

#[test]
fn looks_and_rows_do_not_take_each_others_change() {
    let Bench { showing, .. } = bench();
    let look = showing::Seen::Look(themes::Seen::default());
    let rows = showing::Seen::Rows(seen(true, false));

    let asked = checked(input(pull_request_first())).unwrap();
    let change = showing.begin("chat-1", What::Rows(asked));
    assert_eq!(themes::current(&showing), None);
    assert!(!showing.take(&change.id, look.clone()));
    assert_eq!(current(&showing).unwrap().id, change.id);
    assert!(showing.take(&change.id, rows.clone()));

    let change = showing.begin("chat-1", What::Look("ocean".into()));
    assert_eq!(current(&showing), None);
    assert!(!showing.take(&change.id, rows));
    assert_eq!(themes::current(&showing).unwrap().theme_id, "ocean");
    assert!(showing.take(&change.id, look));
}

/// The names stand in the refusals, in the description and in the types.
#[test]
fn the_names_are_the_same_everywhere() {
    let schema = json!(schemars::schema_for!(ArrangeInput));
    let of = |kind: &str| schema["definitions"][kind]["enum"].clone();
    assert_eq!(of("Item"), json!(ITEMS));
    assert_eq!(of("Line"), json!(LINES));
    for name in ITEMS.iter().chain(&LINES) {
        assert!(ARRANGE.contains(&format!("`{name}`")), "{name}");
    }
    assert!(ARRANGE.contains(&format!("At most {MOST_CHANGES} changes")));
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
