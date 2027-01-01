//! What two looks have that is news, without GitHub. `on_change_tests.rs` has
//! the rest.

use super::*;

/// Rows as `id repository number updated`, the last updated first.
fn look(scopes: &[&str], rows: &[(&str, &str, u64, &str)]) -> Look {
    let rows = rows.iter().map(|(id, scope, number, updated)| {
        let row = Row {
            scope: scope.to_string(),
            number: *number,
            updated: updated.to_string(),
            open: true,
            stamp: updated.to_string(),
            merges: None,
            unsettled: false,
            checks: None,
        };
        (id.to_string(), row)
    });
    Look {
        host: "looks.test".into(),
        closed: false,
        asked: Order::next(),
        scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
        rows: rows.collect(),
        more: false,
        rest: Vec::new(),
        wait: Duration::ZERO,
    }
}

fn told(before: Look, now: &Look) -> Vec<String> {
    let all = news(&[Arc::new(before)], now, Kind::Issue).into_iter();
    let mut ids: Vec<String> = all.map(|moved| moved.id).collect();
    ids.sort();
    ids
}

/// It is renamed between two looks: one was closed there, one updated and
/// one opened.
#[test]
fn a_new_name_in_between_loses_nothing() {
    let of = |name: &str| Repo::from(&format!("acme/{name}").parse().unwrap());
    let before = look(
        &["acme/jest"],
        &[("a", "acme/jest", 1, "1"), ("b", "acme/jest", 2, "2")],
    );
    names::learn(
        "looks.test",
        &[of("jest")],
        &[Some("acme/jest-now".to_string())],
    );
    let now = look(
        &["acme/jest", "acme/jest-now"],
        &[
            ("b", "acme/jest-now", 2, "3"),
            ("c", "acme/jest-now", 3, "4"),
        ],
    );
    let ids = [
        "issue:looks.test/acme/jest#1",
        "issue:looks.test/acme/jest-now#2",
        "issue:looks.test/acme/jest-now#3",
    ];
    assert_eq!(told(before, &now), ids);
}

/// Of a repository that only one of them was over nothing is news.
#[test]
fn only_what_both_were_over_is_compared() {
    let before = look(&["acme/a", "acme/b"], &[("a", "acme/a", 1, "1")]);
    let now = look(&["acme/b", "acme/c"], &[("c", "acme/c", 3, "3")]);
    assert!(told(before, &now).is_empty());
}

#[test]
fn an_answer_from_before_what_is_known_brings_nothing() {
    let old = look(&["acme/a"], &[("a", "acme/a", 1, "1")]);
    let known = look(&["acme/a"], &[("a", "acme/a", 1, "2")]);
    assert!(told(known, &old).is_empty());
    let known = look(&["acme/a"], &[("a", "acme/a", 1, "2")]);
    assert_eq!(told(old, &known).len(), 1);
}

/// With more than one page of open ones, one that is gone from the page may
/// only be pushed off it. The ones that were closed last say which it was.
#[test]
fn what_is_past_the_first_page_is_seen_to_be_closed() {
    let open = || {
        look(
            &["acme/a"],
            &[("a", "acme/a", 1, "1"), ("b", "acme/a", 2, "2")],
        )
    };
    let before = open();
    let mut now = look(&["acme/a"], &[("z", "acme/a", 9, "9")]);
    now.more = true;
    assert_eq!(told(before, &now), ["issue:looks.test/acme/a#9"]);
    let last = |rows: &[(&str, &str, u64, &str)]| Look {
        closed: true,
        ..look(&["acme/a"], rows)
    };
    let before = open();
    let ended = last(&[("a", "acme/a", 1, "8"), ("old", "acme/a", 5, "3")]);
    assert_eq!(told(before, &ended), ["issue:looks.test/acme/a#1"]);
    // And from then on by the ones that were closed before.
    let later = last(&[
        ("y", "acme/a", 7, "10"),
        ("a", "acme/a", 1, "8"),
        ("old", "acme/a", 5, "3"),
    ]);
    assert_eq!(told(ended, &later), ["issue:looks.test/acme/a#7"]);
}
