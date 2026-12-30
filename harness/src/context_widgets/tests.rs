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
