use tempfile::TempDir;

use super::*;

fn draft(session_id: &str, code: &str) -> Draft {
    Draft {
        session_id: session_id.to_string(),
        title: "Orders by day".to_string(),
        text: "Orders of this week".to_string(),
        source: format!("// {code}"),
        code: code.to_string(),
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
    let made = shelf.write(draft("s1", "one()")).unwrap();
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
    let one = shelf.write(draft("s1", "one()")).unwrap();
    let two = shelf.write(again(&one, "two()")).unwrap();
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
    let first = shelf.write(draft("s1", "v1()")).unwrap();
    let mut last = first.clone();
    for at in 2..=5 {
        last = shelf.write(again(&last, &format!("v{at}()"))).unwrap();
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
        last = Some(shelf.write(draft("s1", &format!("n{at}()"))).unwrap());
    }
    assert_eq!(code(shelf.write(draft("s1", "more()"))), codes::TOO_BIG);
    assert!(shelf.write(draft("s2", "more()")).is_ok());
    assert!(shelf.write(again(&last.unwrap(), "again()")).is_ok());
    let large = "x".repeat(LARGEST_BUNDLE);
    assert_eq!(code(shelf.write(draft("s3", &large))), codes::TOO_BIG);
}

#[test]
fn a_conversation_takes_its_widgets_with_it_but_for_the_kept() {
    let (_folder, shelf) = shelf();
    let gone = shelf.write(draft("s1", "gone()")).unwrap();
    let kept = shelf.write(draft("s1", "kept()")).unwrap();
    let other = shelf.write(draft("s2", "other()")).unwrap();
    shelf.keep(&kept.id, "home/work/1", true).unwrap();

    let went: Vec<_> = shelf.forget("s1").into_iter().map(|one| one.id).collect();
    assert_eq!(went, [gone.id.as_str()]);
    assert!(!shelf.folder().join(&gone.id).exists());
    assert!(shelf.get(&kept.id).is_ok() && shelf.get(&other.id).is_ok());
    assert_eq!(code(shelf.keep(&kept.id, " ", true)), codes::BAD_REQUEST);
}

#[test]
fn what_nobody_looks_at_goes_with_its_sdk() {
    let (_folder, shelf) = shelf();
    let old = shelf.write(draft("s1", "old()")).unwrap();
    let kept = shelf.write(draft("s1", "kept()")).unwrap();
    shelf.keep(&kept.id, "home/work/1", true).unwrap();
    let lonely = shelf.sdk_file(&"0".repeat(64));
    fs::write(&lonely, "an older worker's").unwrap();

    let later = |days: i64| now_ms() + days * DAY;
    assert!(shelf.sweep(later(DAYS - 1)).unwrap().is_empty());
    assert!(!lonely.exists() && shelf.sdk_file(&shelf.sdk).exists());
    let went: Vec<_> = shelf.sweep(later(DAYS + 1)).unwrap();
    assert_eq!(went.len(), 1);
    assert_eq!(went[0].id, old.id);

    // No longer kept anywhere, it goes too.
    shelf.keep(&kept.id, "home/work/1", false).unwrap();
    assert_eq!(shelf.sweep(later(DAYS + 1)).unwrap().len(), 1);
}

#[test]
fn all_of_them_have_so_much_room_and_the_quiet_ones_make_it() {
    let (_folder, mut shelf) = shelf();
    let write = |shelf: &Shelf, session_id: &str| shelf.write(draft(session_id, "one()")).unwrap();
    let [oldest, old, kept, fresh] = ["s1", "s2", "s3", "s4"].map(|session| write(&shelf, session));
    shelf.keep(&kept.id, "dashboard", true).unwrap();
    let ago = |widget: &Widget, days: i64| {
        let change = |widget: &mut Widget| {
            widget.looked_ms -= days * DAY;
            Ok(())
        };
        shelf.change(&widget.id, change).unwrap();
    };
    ago(&oldest, 30);
    ago(&old, 8);
    ago(&kept, 60);
    ago(&fresh, 6);
    let each = "// one()".len() + "one()".len();
    assert_eq!(fresh.on_disk(), each);
    let ids = |gone: Res<Vec<Widget>>| -> Vec<String> {
        gone.unwrap().into_iter().map(|widget| widget.id).collect()
    };

    shelf.whole = 5 * each;
    assert!(ids(shelf.make_room(each, now_ms())).is_empty());
    // One goes, the one that nobody looked at for longest.
    shelf.whole = 4 * each;
    let gone = ids(shelf.make_room(each, now_ms()));
    assert_eq!(gone.as_slice(), std::slice::from_ref(&oldest.id));
    assert!(!shelf.of(&oldest.id).exists());
    // Then the next. What somebody keeps, or looked at this week, stays.
    shelf.whole = 3 * each;
    assert_eq!(ids(shelf.make_room(each, now_ms())), [old.id]);
    shelf.whole = 2 * each;
    assert_eq!(code(shelf.make_room(each, now_ms())), codes::TOO_BIG);
    assert_eq!(shelf.list(None).len(), 2);
}

#[test]
fn a_widget_of_an_older_worker_keeps_the_sdk_it_came_with() {
    let (_folder, mut shelf) = shelf();
    // What the binary before this one wrote.
    let before = sha256(&["the sdk before;"]);
    let now = std::mem::replace(&mut shelf.sdk, before.clone());
    let old = shelf.write(draft("s1", "old()")).unwrap();
    fs::write(shelf.sdk_file(&before), "the sdk before;").unwrap();
    shelf.sdk = now;
    let served = shelf.bundle(&old.now().hash).unwrap();
    assert_eq!(served, "the sdk before;old()");
}

#[test]
fn one_version_has_one_trouble() {
    let (_folder, shelf) = shelf();
    let one = shelf.write(draft("s1", "one()")).unwrap();
    assert!(shelf.trouble(&one.id, 1, "x is undefined").unwrap());
    assert!(!shelf.trouble(&one.id, 1, "y is undefined").unwrap());
    let trouble = shelf.get(&one.id).unwrap().trouble.unwrap();
    assert_eq!(trouble.error, "x is undefined");
    let two = shelf.write(again(&one, "two()")).unwrap();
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
    let one = shelf.write(draft("s1", "one()")).unwrap();
    for folder in [shelf.folder().to_path_buf(), shelf.folder().join(&one.id)] {
        let mode = fs::metadata(folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
