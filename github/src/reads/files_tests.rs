use super::super::facts::tests::user;
use super::*;

fn whole() -> Whole {
    let thread = |path: &str, resolved: bool| {
        json!({
            "isResolved": resolved, "isOutdated": false, "path": path, "line": 14, "diffSide": "RIGHT",
            "comments": { "totalCount": 1, "nodes": [{ "fullDatabaseId": "1", "author": user("mira"), "body": "Why?", "createdAt": "", "diffHunk": "@@\n+x", "pullRequestReview": null }] }
        })
    };
    let pull = json!({
        "headRefOid": "9f2c1ab", "changedFiles": 3,
        "reviewThreads": { "totalCount": 103, "nodes": [thread("a.ts", false), thread("a.ts", true), thread("b.ts", false)] }
    });
    let viewed = [
        json!({ "path": "a.ts", "viewerViewedState": "VIEWED" }),
        json!({ "path": "b.ts", "viewerViewedState": "DISMISSED" }),
    ];
    let big = "x".repeat(PATCH_BYTES);
    let rows = [
        json!({ "filename": "a.ts", "status": "modified", "additions": 1, "deletions": 0, "patch": "@@ -1 +1 @@\n+x" }),
        json!({ "filename": "b.ts", "previous_filename": "c.ts", "status": "renamed", "additions": 9, "deletions": 9, "patch": big }),
        json!({ "filename": "logo.png", "status": "added", "additions": 0, "deletions": 0 }),
    ];
    assess(&pull, &viewed, &rows)
}

#[test]
fn the_list_has_no_patches() {
    let r = answer(&whole(), None, false);
    assert_eq!((r.total, r.files.len(), r.threads.len()), (3, 3, 0));
    assert_eq!(r.more_threads, Some(100));
    assert!(
        r.files
            .iter()
            .all(|f| f.patch.is_none() && f.no_patch.is_none())
    );
    assert!(r.files[0].viewed && r.files[1].changed_since);
    assert_eq!(
        (r.files[0].open_threads, r.files[1].was.as_deref()),
        (1, Some("c.ts"))
    );
}

#[test]
fn a_file_comes_with_its_patch_and_threads() {
    let r = answer(&whole(), Some("a.ts"), false);
    assert_eq!((r.files.len(), r.threads.len()), (1, 2));
    assert!(r.files[0].patch.is_some());
    let r = answer(&whole(), None, true);
    let why: Vec<_> = r.files.iter().map(|f| f.no_patch.as_deref()).collect();
    assert_eq!(why, [None, Some("too_big"), Some("none")]);
    assert_eq!(r.threads.len(), 3);
}

#[test]
fn a_part_begins_where_the_one_before_ended() {
    let of = Of {
        head: "9f2c1ab",
        base: "release/2.4",
    };
    let start = Start {
        of,
        page: 4,
        cursor: "MzAw a",
    };
    assert_eq!(Start::read(&start.write()), Some(start));
    for other in [
        "",
        "x",
        "9f2c1ab main 4",
        "9f2c1ab main 4 ",
        "9f2c1ab 4 MzAw",
        "a main 1 b",
        "a main 31 b",
        "a main -4 b",
    ] {
        assert_eq!(Start::read(other), None, "{other:?}");
    }
}

#[test]
fn another_commit_or_another_base_is_another_list() {
    let of = |head, base| Of { head, base };
    let was = of("9f2c1ab", "main");
    assert!(was.still(was, 7).is_ok());
    for (now, wants) in [
        (of("eeeeeee", "main"), "head_moved"),
        (of("9f2c1ab", "release"), "base_moved"),
        // GitHub said neither.
        (of("", ""), "head_moved"),
    ] {
        let Err(Error::Remote { code, .. }) = was.still(now, 7) else {
            panic!("the same as {now:?}");
        };
        assert_eq!(code, wants);
    }
}
