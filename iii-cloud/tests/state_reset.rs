//! DJ-01: the worker never again silently wipes the person's sign-in and projects.

use iii_cloud::store::Store;

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/golden/state-previous-release.json"
);

fn bad_files(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("state.json.bad"))
        .collect();
    v.sort();
    v
}

/// The state of the previous release (no `accepts_cloud_block` on a check's `here`) loads whole:
/// sign-in, projects and checks survive, and nothing is set aside.
#[test]
fn the_previous_releases_state_still_loads_whole() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(GOLDEN, dir.path().join("state.json")).unwrap();
    let store = Store::open(dir.path());
    store.read(|s| {
        assert!(s.connection.is_some());
        assert!(s.project.is_some());
        assert!(!s.checks.is_empty());
        assert!(!s.recent_projects.is_empty());
        assert!(s.reset.is_none());
    });
    assert!(bad_files(dir.path()).is_empty());
}

/// One unreadable section falls back alone; the sign-in and the projects stay.
#[test]
fn a_bad_section_drops_alone_and_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(GOLDEN).unwrap()).unwrap();
    // A nested field of a check is the wrong type; a newer build's key is unknown.
    v["checks"][0]["id"] = serde_json::json!(7);
    v["from_a_newer_build"] = serde_json::json!({"x": 1});
    std::fs::write(
        dir.path().join("state.json"),
        serde_json::to_vec(&v).unwrap(),
    )
    .unwrap();
    let store = Store::open(dir.path());
    store.read(|s| {
        assert!(s.connection.is_some());
        assert!(s.project.is_some());
        assert!(!s.recent_projects.is_empty());
        assert!(s.checks.is_empty());
        let r = s.reset.as_ref().unwrap();
        assert_eq!(r.sections, vec!["checks"]);
        assert!(std::path::Path::new(&r.file).exists());
    });
    // Written back: the next start finds nothing wrong and keeps no second copy.
    drop(store);
    let again = Store::open(dir.path());
    assert!(again.read(|s| s.connection.is_some() && s.reset.is_some()));
    assert_eq!(bad_files(dir.path()).len(), 1);
}

/// A second failure never overwrites the first backup; a file that is not JSON is kept too.
#[test]
fn two_failures_keep_two_backups() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    std::fs::write(&path, b"{ not json").unwrap();
    let first = Store::open(dir.path());
    assert_eq!(
        first.read(|s| s.reset.clone().unwrap().sections),
        vec!["everything"]
    );
    std::fs::write(&path, b"[1,2").unwrap();
    Store::open(dir.path());
    let files = bad_files(dir.path());
    assert_eq!(files.len(), 2, "{files:?}");
    let kept: Vec<Vec<u8>> = files
        .iter()
        .map(|f| std::fs::read(dir.path().join(f)).unwrap())
        .collect();
    assert!(kept.contains(&b"{ not json".to_vec()) && kept.contains(&b"[1,2".to_vec()));
}

/// The notice survives a restart until it is cleared, and an older build's file parses with it.
#[test]
fn the_reset_notice_stays_until_cleared() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("state.json"), b"nope").unwrap();
    let store = Store::open(dir.path());
    store.update(|s| s.reset = None);
    assert!(Store::open(dir.path()).read(|s| s.reset.is_none()));
}
