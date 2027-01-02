use tempfile::TempDir;

use super::*;

fn draft(session_id: &str, code: &str) -> Draft {
    Draft {
        session_id: session_id.to_string(),
        title: "Orders by day".to_string(),
        text: "Orders of this week".to_string(),
        source: format!("// {code}"),
        code: code.to_string(),
        catalog: 10,
        calls: vec!["orders::by-day".to_string()],
        places: vec![Place::Message],
        ..Draft::default()
    }
}

fn again(widget: &Widget, code: &str) -> Draft {
    Draft {
        widget_id: Some(widget.id.clone()),
        version: Some(widget.version()),
        ..draft(&widget.session_id, code)
    }
}

fn shelf() -> (TempDir, Shelf) {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path().join("widgets")).unwrap();
    (folder, shelf)
}

fn code<T: std::fmt::Debug>(made: Res<T>) -> &'static str {
    made.unwrap_err().code
}

#[test]
fn a_widget_is_there_after_the_worker_starts_again() {
    let (_folder, shelf) = shelf();
    let made = shelf.write(draft("s1", "one()")).unwrap().widget;
    let hash = made.now().hash.clone();
    let served = shelf.bundle(&hash).unwrap();
    assert_eq!(served, format!("{}one()", sdk::SCRIPT));
    assert_eq!(sha256(&[&served]), hash);
    assert_eq!(served.len(), made.now().size);

    let shelf = Shelf::open(shelf.folder().to_path_buf()).unwrap();
    assert_eq!(shelf.get(&made.id).unwrap(), made);
    assert_eq!(shelf.bundle(&hash).unwrap(), served);
    assert_eq!(shelf.source(&made.id, None).unwrap(), "// one()");
}

#[test]
fn it_is_written_again_only_by_who_read_the_last_version() {
    let (_folder, shelf) = shelf();
    let one = shelf.write(draft("s1", "one()")).unwrap().widget;
    let two = shelf.write(again(&one, "two()")).unwrap().widget;
    assert_eq!((two.id.as_str(), two.version()), (one.id.as_str(), 2));
    assert_eq!(code(shelf.write(again(&one, "late()"))), codes::CHANGED);
    let blind = Draft {
        version: None,
        ..again(&two, "blind()")
    };
    assert_eq!(code(shelf.write(blind)), codes::CHANGED);
    let another = Draft {
        session_id: "s2".to_string(),
        ..again(&two, "not mine()")
    };
    assert_eq!(code(shelf.write(another)), codes::NOT_YOURS);
    assert_eq!(shelf.get(&one.id).unwrap(), two);
}

#[test]
fn the_last_versions_are_here_and_the_older_ones_gone() {
    let (_folder, shelf) = shelf();
    let first = shelf.write(draft("s1", "v1()")).unwrap().widget;
    let mut last = first.clone();
    for at in 2..=5 {
        last = shelf
            .write(again(&last, &format!("v{at}()")))
            .unwrap()
            .widget;
    }
    assert_eq!(last.version(), 5);
    assert_eq!(shelf.source(&last.id, Some(3)).unwrap(), "// v3()");
    assert_eq!(code(shelf.source(&last.id, Some(2))), codes::NOT_FOUND);
    assert_eq!(code(shelf.bundle(&first.now().hash)), codes::NOT_FOUND);
    let files = fs::read_dir(shelf.folder().join(&last.id)).unwrap();
    // The three sources, what they compiled to, and what is known of them.
    assert_eq!(files.count(), 7);
}

#[test]
fn a_conversation_has_so_many() {
    let (_folder, shelf) = shelf();
    let mut last = None;
    for at in 0..EACH {
        last = Some(
            shelf
                .write(draft("s1", &format!("n{at}()")))
                .unwrap()
                .widget,
        );
    }
    assert_eq!(code(shelf.write(draft("s1", "more()"))), codes::TOO_BIG);
    assert!(shelf.write(draft("s2", "more()")).is_ok());
    assert!(shelf.write(again(&last.unwrap(), "again()")).is_ok());
    let large = "x".repeat(LARGEST_BUNDLE);
    assert_eq!(code(shelf.write(draft("s3", &large))), codes::TOO_BIG);
}

#[test]
fn a_conversation_takes_its_widgets_with_it() {
    let (_folder, shelf) = shelf();
    let gone = shelf.write(draft("s1", "gone()")).unwrap().widget;
    let kept = shelf.write(draft("s1", "kept()")).unwrap().widget;
    let other = shelf.write(draft("s2", "other()")).unwrap().widget;
    keep(&shelf, &[&kept, &other]);

    let mut went = ids(shelf.forget("s1"));
    went.sort();
    let mut both = [gone.id.clone(), kept.id.clone()];
    both.sort();
    assert_eq!(went, both);
    for id in [&gone.id, &kept.id] {
        assert!(!shelf.folder().join(id).exists());
    }
    assert!(shelf.get(&other.id).is_ok());
    // What was on the Dashboard is remembered, also by a worker that starts.
    let shelf = Shelf::open(shelf.folder().to_path_buf()).unwrap();
    assert_eq!(shelf.left(), BTreeSet::from([kept.id.clone()]));
    shelf.taken_off(&shelf.left()).unwrap();
    let shelf = Shelf::open(shelf.folder().to_path_buf()).unwrap();
    assert!(shelf.left().is_empty());
    assert!(shelf.get(&other.id).unwrap().dashboard.is_some());
}

/// These are on the Dashboard, and no other.
fn keep(shelf: &Shelf, some: &[&Widget]) {
    let some = some.iter().map(|one| (one.id.clone(), Saw::default()));
    shelf.keep(&some.collect()).unwrap();
}

#[test]
fn what_nobody_looks_at_goes_with_its_sdk() {
    let (_folder, shelf) = shelf();
    let old = shelf.write(draft("s1", "old()")).unwrap().widget;
    let kept = shelf.write(draft("s1", "kept()")).unwrap().widget;
    keep(&shelf, &[&kept]);
    let lonely = shelf.sdk_file(&"0".repeat(64));
    fs::write(&lonely, "an older worker's").unwrap();

    let later = |days: i64| now_ms() + days * DAY;
    assert!(shelf.sweep(later(DAYS - 1)).unwrap().is_empty());
    assert!(!lonely.exists() && shelf.sdk_file(&shelf.sdk).exists());
    let went: Vec<_> = shelf.sweep(later(DAYS + 1)).unwrap();
    assert_eq!(went.len(), 1);
    assert_eq!(went[0].id, old.id);

    // No longer on the Dashboard, it goes too.
    keep(&shelf, &[]);
    assert_eq!(shelf.sweep(later(DAYS + 1)).unwrap().len(), 1);
}

/// Nobody looked at it for `days` more days.
fn ago(shelf: &Shelf, widget: &Widget, days: i64) {
    let change = |widget: &mut Widget| {
        widget.looked_ms -= days * DAY;
        Ok(())
    };
    shelf.change(&widget.id, change).unwrap();
}

fn ids(some: Vec<Widget>) -> Vec<String> {
    some.into_iter().map(|widget| widget.id).collect()
}

/// `// one()`, and `one()`.
const ONE: usize = 13;

#[test]
fn all_of_them_have_so_much_room_and_the_quiet_ones_make_it() {
    let (_folder, mut shelf) = shelf();
    let write = |shelf: &Shelf, session_id: &str| shelf.write(draft(session_id, "one()"));
    let [oldest, old, kept, fresh] =
        ["s1", "s2", "s3", "s4"].map(|session| write(&shelf, session).unwrap().widget);
    assert_eq!(fresh.on_disk(), ONE);
    keep(&shelf, &[&kept]);
    ago(&shelf, &oldest, 30);
    ago(&shelf, &old, 8);
    ago(&shelf, &kept, 60);
    ago(&shelf, &fresh, 6);

    // One goes, the one that nobody looked at for longest.
    shelf.whole = 4 * ONE;
    let wrote = write(&shelf, "s5").unwrap();
    assert_eq!(ids(wrote.gone), [oldest.id.as_str()]);
    assert!(!shelf.of(&oldest.id).exists() && shelf.get(&wrote.widget.id).is_ok());
    // Then the next. What somebody keeps, or looked at this week, stays.
    assert_eq!(ids(write(&shelf, "s5").unwrap().gone), [old.id]);
    assert_eq!(code(write(&shelf, "s5")), codes::TOO_BIG);
    assert_eq!(shelf.list(None).len(), 4);
    shelf.whole = 5 * ONE;
    assert!(write(&shelf, "s5").unwrap().gone.is_empty());
}

#[test]
fn a_writing_that_is_refused_takes_nobodys_widget() {
    let (_folder, mut shelf) = shelf();
    let mine = shelf.write(draft("s1", "one()")).unwrap().widget;
    let theirs = shelf.write(draft("s2", "one()")).unwrap().widget;
    ago(&shelf, &mine, 8);
    ago(&shelf, &theirs, 9);
    shelf.whole = 2 * ONE;
    let late = Draft {
        version: Some(7),
        ..again(&mine, "two()")
    };
    let unknown = Draft {
        widget_id: Some("w_0000000000000000".to_string()),
        ..draft("s1", "two()")
    };
    let large = draft("s1", &"x".repeat(LARGEST_BUNDLE));
    for (refused, why) in [
        (late, codes::CHANGED),
        (unknown, codes::NOT_FOUND),
        (large, codes::TOO_BIG),
        // Both would go, and it still wouldn't fit.
        (draft("s3", "much_longer_than_one()"), codes::TOO_BIG),
    ] {
        assert_eq!(code(shelf.write(refused)), why);
        assert!(shelf.get(&mine.id).is_ok() && shelf.get(&theirs.id).is_ok());
    }
}

/// It would otherwise be the first to go: nobody looked at it for longest.
#[test]
fn what_is_written_again_doesnt_make_its_own_room() {
    let (_folder, mut shelf) = shelf();
    let mine = shelf.write(draft("s1", "one()")).unwrap().widget;
    let theirs = shelf.write(draft("s2", "one()")).unwrap().widget;
    ago(&shelf, &mine, 30);
    ago(&shelf, &theirs, 8);
    shelf.whole = 2 * ONE;
    let wrote = shelf.write(again(&mine, "two()")).unwrap();
    assert_eq!(wrote.widget.version(), 2);
    assert_eq!(ids(wrote.gone), [theirs.id]);
    // Nobody is left to go for it, and it stays as it was.
    let refused = shelf.write(again(&wrote.widget, "six()"));
    assert_eq!(code(refused), codes::TOO_BIG);
    assert_eq!(shelf.source(&mine.id, None).unwrap(), "// two()");
    // The versions that a writing leaves behind count no more.
    shelf.whole = 3 * ONE;
    let mut last = wrote.widget;
    for _ in 0..4 {
        last = shelf.write(again(&last, "six()")).unwrap().widget;
    }
    assert_eq!(last.version(), 6);
}

/// Else a conversation that is full could only remove what it has.
#[test]
fn where_there_is_no_room_a_widget_can_be_made_smaller() {
    // Full, or over what may be since the limit is lower.
    for (whole, share) in [(WHOLE, 44), (44, SHARE), (WHOLE, 1), (1, SHARE)] {
        let (_folder, mut shelf) = shelf();
        shelf.write(draft("s1", "one()")).unwrap();
        let large = shelf.write(draft("s1", "one_and_more()")).unwrap().widget;
        assert_eq!(ONE + large.on_disk(), 44);
        (shelf.whole, shelf.share) = (whole, share);
        for more in ["two_and_more()", "one_and_much_more()"] {
            assert_eq!(code(shelf.write(again(&large, more))), codes::TOO_BIG);
        }
        let wrote = shelf.write(again(&large, "two()")).unwrap();
        assert!(wrote.gone.is_empty());
        assert_eq!((wrote.widget.version(), wrote.widget.on_disk()), (2, ONE));
        assert_eq!(shelf.source(&large.id, None).unwrap(), "// two()");
        assert_eq!(code(shelf.source(&large.id, Some(1))), codes::NOT_FOUND);
        let files = fs::read_dir(shelf.folder().join(&large.id)).unwrap();
        assert_eq!(files.count(), 3);
    }
    // The one before stays where there is room for both.
    let (_folder, mut shelf) = shelf();
    let mut widget = shelf.write(draft("s1", "one_and_more()")).unwrap().widget;
    widget = shelf
        .write(again(&widget, "two_and_more()"))
        .unwrap()
        .widget;
    shelf.share = widget.on_disk();
    widget = shelf.write(again(&widget, "six()")).unwrap().widget;
    assert!(shelf.source(&widget.id, Some(2)).is_ok());
    assert_eq!(code(shelf.source(&widget.id, Some(1))), codes::NOT_FOUND);
}

/// Forty full ones leave room.
const _: () = assert!(40 * SHARE < WHOLE);

#[test]
fn a_conversation_has_its_share_and_leaves_the_others_theirs() {
    let (_folder, mut shelf) = shelf();
    (shelf.whole, shelf.share) = (4 * ONE, 2 * ONE);
    let first = shelf.write(draft("s1", "one()")).unwrap().widget;
    shelf.write(draft("s1", "one()")).unwrap();
    for more in [draft("s1", "one()"), again(&first, "two()")] {
        assert_eq!(code(shelf.write(more)), codes::TOO_BIG);
    }
    for _ in 0..2 {
        assert!(shelf.write(draft("s2", "one()")).unwrap().gone.is_empty());
    }
}

#[test]
fn a_widget_of_an_older_worker_keeps_the_sdk_it_came_with() {
    let (_folder, mut shelf) = shelf();
    // What the binary before this one wrote.
    let before = sha256(&["the sdk before;"]);
    let now = std::mem::replace(&mut shelf.sdk, before.clone());
    let old = shelf.write(draft("s1", "old()")).unwrap().widget;
    fs::write(shelf.sdk_file(&before), "the sdk before;").unwrap();
    shelf.sdk = now;
    let served = shelf.bundle(&old.now().hash).unwrap();
    assert_eq!(served, "the sdk before;old()");
}

#[test]
fn one_version_has_one_trouble() {
    let (_folder, shelf) = shelf();
    let one = shelf.write(draft("s1", "one()")).unwrap().widget;
    assert!(shelf.trouble(&one.id, 1, "x is undefined").unwrap());
    assert!(!shelf.trouble(&one.id, 1, "y is undefined").unwrap());
    let trouble = shelf.get(&one.id).unwrap().trouble.unwrap();
    assert_eq!(trouble.error, "x is undefined");
    let two = shelf.write(again(&one, "two()")).unwrap().widget;
    assert_eq!(two.trouble, None);
    assert!(!shelf.trouble(&one.id, 1, "an old screen").unwrap());
    assert!(shelf.trouble(&one.id, 2, "again").unwrap());
}

#[test]
fn what_isnt_whole_is_left_out_and_nothing_else_is_touched() {
    let (_folder, shelf) = shelf();
    let root = shelf.folder().to_path_buf();
    let make = |name: &str, about: Option<&str>| {
        fs::create_dir(root.join(name)).unwrap();
        if let Some(about) = about {
            fs::write(root.join(name).join(ABOUT), about).unwrap();
        }
    };
    make("w_0123456789abcdef", None);
    make("w_fedcba9876543210", Some("{ not json"));
    make("somebody's notes", None);
    let shelf = Shelf::open(root.clone()).unwrap();
    assert!(shelf.list(None).is_empty());
    assert!(!root.join("w_0123456789abcdef").exists());
    assert!(root.join("w_fedcba9876543210").exists());
    assert!(root.join("somebody's notes").exists());
}

#[cfg(unix)]
#[test]
fn nobody_else_on_the_machine_reads_them() {
    use std::os::unix::fs::PermissionsExt;
    let (_folder, shelf) = shelf();
    let one = shelf.write(draft("s1", "one()")).unwrap().widget;
    for folder in [shelf.folder().to_path_buf(), shelf.folder().join(&one.id)] {
        let mode = fs::metadata(folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}

/// What a widget needs of an app is of its version: an update of this worker
/// changes nothing for one that was written before it.
#[test]
fn each_version_keeps_the_catalogue_it_was_written_with() {
    let (folder, shelf) = shelf();
    let widget = shelf.write(draft("s_1", "one()")).ok().unwrap().widget;
    let newer = Draft {
        catalog: 11,
        ..again(&widget, "two()")
    };
    let widget = shelf.write(newer).ok().unwrap().widget;
    assert_eq!(widget.now().catalog, 11);
    let shelf = Shelf::open(folder.path().join("widgets")).ok().unwrap();
    let widget = shelf.get(&widget.id).ok().unwrap();
    let each: Vec<_> = widget.versions.iter().map(|one| one.catalog).collect();
    assert_eq!(each, [10, 11]);
}

/// Writes a widget of `session_id` for the Context, a moment after the last one.
fn for_context(shelf: &Shelf, session_id: &str) -> Wrote {
    std::thread::sleep(std::time::Duration::from_millis(2));
    let draft = Draft {
        places: vec![Place::Message, Place::Context],
        ..draft(session_id, "one()")
    };
    shelf.write(draft).unwrap()
}

/// The ids of those in the Context of `s1`, the newest first.
fn there(shelf: &Shelf) -> Vec<String> {
    let all = shelf.list(Some("s1")).into_iter();
    let there = all.filter(Widget::in_context);
    there.map(|widget| widget.id).collect()
}

fn put_there(shelf: &Shelf, id: &str) -> Option<String> {
    let (widget, out) = shelf.choose(id, Some(Some(true)), None).unwrap();
    assert_eq!(widget.context.shown, Some(true));
    out.map(|out| out.id)
}

/// Prevents: a ninth that takes away what the person put there.
#[test]
fn eight_are_in_the_context_and_the_persons_stay() {
    let (_folder, shelf) = shelf();
    // Another conversation has its own eight.
    (0..IN_CONTEXT).for_each(|_| drop(for_context(&shelf, "s2")));
    let mut its: Vec<String> = Vec::new();
    for _ in 0..IN_CONTEXT {
        let wrote = for_context(&shelf, "s1");
        assert!(wrote.out.is_none() && wrote.widget.out_of_context().is_none());
        its.insert(0, wrote.widget.id);
    }
    assert_eq!(there(&shelf), its);
    // The person keeps the oldest: the agent's next takes the place of the one
    // before it.
    let kept = its[7].clone();
    assert_eq!(put_there(&shelf, &kept), None);
    let ninth = for_context(&shelf, "s1");
    assert_eq!(ninth.out.as_ref().unwrap().id, its[6]);
    let made_way = shelf.get(&its[6]).unwrap();
    assert_eq!(made_way.places, [Place::Message]);
    assert!(
        made_way
            .out_of_context()
            .unwrap()
            .contains("a newer one took the place")
    );
    assert!(there(&shelf).contains(&kept));
    // They keep all eight: nothing of the agent's gets there.
    for id in there(&shelf) {
        assert_eq!(put_there(&shelf, &id), None);
    }
    let before = there(&shelf);
    let tenth = for_context(&shelf, "s1");
    assert!(tenth.out.is_none());
    assert!(
        tenth
            .widget
            .out_of_context()
            .unwrap()
            .contains("the eight widgets that the person keeps")
    );
    assert_eq!(there(&shelf), before);
    // But a ninth of theirs does, in the place of their own oldest.
    assert_eq!(put_there(&shelf, &tenth.widget.id), Some(kept.clone()));
    assert!(tenth.widget.id == there(&shelf)[0] && !there(&shelf).contains(&kept));
    assert_eq!(shelf.get(&kept).unwrap().context.shown, None);
    // And all of it is so after the worker started again.
    let again = Shelf::open(shelf.folder().to_path_buf()).unwrap();
    assert_eq!(there(&again), there(&shelf));
    assert_eq!(
        again
            .list(None)
            .iter()
            .filter(|one| one.in_context())
            .count(),
        2 * IN_CONTEXT
    );
}

/// Prevents: a new version, or an undo, that brings back what has no place there.
#[test]
fn a_new_version_of_what_made_way_goes_by_the_eight_as_a_new_one() {
    let (_folder, shelf) = shelf();
    let first = for_context(&shelf, "s1").widget;
    let second = for_context(&shelf, "s1").widget;
    (0..IN_CONTEXT - 1).for_each(|_| drop(for_context(&shelf, "s1")));
    let first = shelf.get(&first.id).unwrap();
    assert!(!first.in_context());
    // `places` left out, as they are.
    let quiet = Draft {
        places_left: true,
        ..again(&first, "two()")
    };
    let wrote = shelf.write(quiet).unwrap();
    assert!(wrote.out.is_none() && !wrote.widget.in_context());
    assert!(wrote.widget.out_of_context().is_some());
    // Written for the Context once more: the agent's oldest makes way.
    let loud = Draft {
        places: vec![Place::Context],
        ..again(&wrote.widget, "three()")
    };
    let wrote = shelf.write(loud).unwrap();
    assert!(wrote.widget.in_context() && wrote.widget.out_of_context().is_none());
    assert_eq!(wrote.out.unwrap().id, second.id);
    assert_eq!(there(&shelf).len(), IN_CONTEXT);
    // One that was for the Context alone is in the conversation.
    shelf.choose(&second.id, Some(Some(true)), None).unwrap();
    for _ in 0..IN_CONTEXT - 1 {
        for_context(&shelf, "s1");
    }
    assert_eq!(
        shelf.get(&wrote.widget.id).unwrap().places,
        [Place::Message]
    );
}

/// Prevents: one that is back, in the place of another, because it was being written
/// as it made way.
#[test]
fn a_version_that_was_being_written_as_it_made_way_brings_nothing_back() {
    let (_folder, shelf) = shelf();
    let first = for_context(&shelf, "s1").widget;
    let late = Draft {
        places: first.places.clone(),
        places_left: true,
        ..again(&first, "two()")
    };
    (0..IN_CONTEXT).for_each(|_| drop(for_context(&shelf, "s1")));
    let before = there(&shelf);
    let wrote = shelf.write(late).unwrap();
    assert!(wrote.out.is_none() && wrote.widget.out_of_context().is_some());
    assert_eq!(there(&shelf), before);
}

/// Prevents: a widget that is nowhere in its conversation, for it was written for
/// the Context and for the Dashboard.
#[test]
fn what_made_way_is_in_the_conversation_wherever_else_it_was_for() {
    for (wrote, left) in [
        (vec![Place::Context], vec![Place::Message]),
        (
            vec![Place::Context, Place::Dashboard],
            vec![Place::Message, Place::Dashboard],
        ),
        (vec![Place::Context, Place::Page], vec![Place::Page]),
    ] {
        let (_folder, shelf) = shelf();
        let draft = Draft {
            places: wrote,
            ..draft("s1", "one()")
        };
        let first = shelf.write(draft).unwrap().widget;
        (0..IN_CONTEXT).for_each(|_| drop(for_context(&shelf, "s1")));
        let first = shelf.get(&first.id).unwrap();
        assert_eq!(first.told_places(), left);
    }
}

/// Prevents: one that isn't in its conversation, and of which its agent is told nothing,
/// for the person put it back and it made way again.
#[test]
fn what_made_way_twice_is_told_as_after_the_first_time() {
    let (_folder, shelf) = shelf();
    let draft = Draft {
        places: vec![Place::Context, Place::Dashboard],
        ..draft("s1", "one()")
    };
    let its = shelf.write(draft).unwrap().widget.id;
    let kept = HashMap::from([(its.clone(), Saw::default())]);
    shelf.keep(&kept).unwrap();
    let told = || {
        let its = shelf.get(&its).unwrap();
        (its.told_places(), its.out_of_context())
    };
    (0..IN_CONTEXT).for_each(|_| drop(for_context(&shelf, "s1")));
    let first = told();
    assert_eq!(first.0, [Place::Message, Place::Dashboard]);
    assert!(first.1.is_some());
    put_there(&shelf, &its);
    assert_eq!(told().1, None);
    there(&shelf)
        .iter()
        .for_each(|id| drop(put_there(&shelf, id)));
    let next = for_context(&shelf, "s1").widget.id;
    assert_eq!(put_there(&shelf, &next), Some(its.clone()));
    assert_eq!(told(), first);
    // Written again for the Dashboard alone, it is for the Context no more.
    let alone = Draft {
        places: vec![Place::Dashboard],
        ..again(&shelf.get(&its).unwrap(), "two()")
    };
    shelf.write(alone).unwrap();
    assert_eq!(told(), (vec![Place::Dashboard], None));
}

/// Prevents: more than eight for good, of what was written before there was a most
/// or where one that made way isn't on the disk.
#[test]
fn a_start_leaves_eight_in_the_context() {
    let (_folder, shelf) = shelf();
    for _ in 0..IN_CONTEXT + 2 {
        for_context(&shelf, "s1");
    }
    let its = there(&shelf);
    let out: Vec<_> = shelf
        .list(Some("s1"))
        .into_iter()
        .map(|one| one.id)
        .collect();
    for mut widget in shelf.list(Some("s1")) {
        widget.places = vec![Place::Message, Place::Context];
        widget.no_room = None;
        shelf.note(&widget).unwrap();
    }
    for _ in 0..2 {
        let again = Shelf::open(shelf.folder().to_path_buf()).unwrap();
        assert_eq!(there(&again), its);
        for id in &out[IN_CONTEXT..] {
            assert!(again.get(id).unwrap().out_of_context().is_some());
        }
    }
}

/// Prevents: a push or a new version that brings back what the person took out.
#[test]
fn what_the_person_took_out_stays_out() {
    let (_folder, shelf) = shelf();
    let widget = for_context(&shelf, "s1").widget;
    let (out, _) = shelf
        .choose(&widget.id, Some(Some(false)), Some(Some(true)))
        .unwrap();
    assert!(!out.in_context() && out.places.contains(&Place::Context));
    let new = Draft {
        places: vec![Place::Context],
        ..again(&out, "two()")
    };
    let new = shelf.write(new).unwrap();
    assert!(!new.widget.in_context());
    assert!(
        new.widget
            .out_of_context()
            .unwrap()
            .contains("it stays out")
    );
    // It takes nobody's place.
    (0..IN_CONTEXT).for_each(|_| drop(for_context(&shelf, "s1")));
    assert!(for_context(&shelf, "s1").out.unwrap().id != widget.id);
    let (_, made_way) = shelf.choose(&widget.id, Some(None), None).unwrap();
    assert!(
        made_way.is_some(),
        "it is the agent's again, and one of them makes way"
    );
    let back = shelf.get(&widget.id).unwrap();
    assert!(back.in_context() && back.context.open == Some(true) && back.context.shown.is_none());
    // One that its agent never wrote for the Context has nothing to say of it,
    // neither when it made way for another.
    let plain = shelf.write(draft("s1", "one()")).unwrap().widget;
    put_there(&shelf, &plain.id);
    let others: Vec<_> = there(&shelf)
        .into_iter()
        .filter(|id| *id != plain.id)
        .collect();
    others.iter().for_each(|id| drop(put_there(&shelf, id)));
    let last = for_context(&shelf, "s1").widget;
    assert!(!last.in_context());
    while there(&shelf).contains(&plain.id) {
        let next = shelf.write(draft("s1", "one()")).unwrap().widget;
        put_there(&shelf, &next.id);
    }
    assert_eq!(shelf.get(&plain.id).unwrap().out_of_context(), None);
    let (plain, _) = shelf.choose(&plain.id, Some(Some(false)), None).unwrap();
    assert_eq!(plain.out_of_context(), None);
    assert!(
        shelf
            .choose("w_0000000000000000", Some(None), None)
            .is_err()
    );
}
