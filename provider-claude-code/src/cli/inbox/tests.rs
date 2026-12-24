use super::*;
use crate::cli::owner::tests::fake_worker_with;

fn file(dir: &Path, text: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let file = dir.join("settings.json");
    std::fs::write(&file, text).unwrap();
    file
}

fn text(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap()
}

/// `claude-code::inbox::set`, on these files.
fn set(files: &[PathBuf], always: bool) -> Result<(), String> {
    if always {
        return turn_on(&over(files)?);
    }
    let off: Over = files.iter().map(|f| (f.clone(), Value::Null)).collect();
    take_back(&off)
}

fn now(files: &[PathBuf]) -> Value {
    state(files, &[]).unwrap()
}

// Prevents: a person's settings changed beyond the one key, or a linked
// settings file replaced by a copy that no longer follows its original.
#[test]
fn always_is_written_once_in_every_folder_and_taken_out_again() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let shared = "{\n  // no comment here\n}";
    let kept = "{\n    \"env\": { \"A\": \"1\" },\n    \"theme\":\"dark\"\n}\n";
    let main = file(&root.join("main"), kept);
    // One account with a file of its own, one linked to the main one's, one
    // folder linked whole, one with none yet, one that is gone.
    let studio = file(&root.join("studio"), "{\"model\": \"opus\"}");
    let client = root.join("client");
    std::fs::create_dir_all(&client).unwrap();
    std::os::unix::fs::symlink("../main/settings.json", client.join("settings.json")).unwrap();
    std::os::unix::fs::symlink(root.join("studio"), root.join("linked")).unwrap();
    std::fs::create_dir_all(root.join("new")).unwrap();
    let dirs: Vec<PathBuf> = ["main", "studio", "client", "linked", "new", "gone"]
        .iter()
        .map(|d| root.join(d))
        .collect();
    let files = user_files(&dirs);
    assert_eq!(files.len(), 3, "{files:?}");
    assert_eq!(now(&files)["always"], false);
    assert_eq!(now(&files)["value"], Value::Null);

    set(&files, true).unwrap();
    assert_eq!(
        now(&files),
        json!({ "v": 1, "always": true, "value": "accept", "locked": null })
    );
    assert!(dirs[..5].iter().all(|dir| accepts(dir)));
    assert!(client.join("settings.json").is_symlink());
    assert!(!root.join("gone").exists());
    // On again changes nothing.
    let on = text(&main);
    set(&files, true).unwrap();
    assert_eq!(text(&main), on);

    // One that cannot be read may still say it: off says so, and leaves none
    // of the others on for it.
    std::fs::write(&main, shared).unwrap();
    let why = set(&files, false).unwrap_err();
    assert!(why.contains("main/settings.json is not JSON"), "{why}");
    assert_eq!(text(&main), shared);
    assert_eq!(text(&studio), "{\"model\": \"opus\"}");
    // What it says is not known, rather than nothing.
    assert!(state(&files, &[]).is_err());
    // On is for all of them, or for none.
    assert!(set(&files, true).is_err());
    assert!(!accepts(&root.join("studio")));

    std::fs::write(&main, on).unwrap();
    set(&files, false).unwrap();
    assert_eq!(text(&main), kept);
    assert_eq!(now(&files)["always"], false);
}

// Prevents: "every conversation" that takes in the conversations of some
// accounts and not of others, or a value someone wrote meanwhile lost as it
// is undone.
#[test]
fn on_is_undone_where_it_cannot_be_everywhere() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let before = [
        "{\n  \"theme\": \"dark\"\n}\n",
        "{ \"crossSessionInbound\": \"hold\" }",
        "{ \"crossSessionInbound\": \"accept\" }",
    ];
    let mut files: Vec<PathBuf> = before
        .iter()
        .enumerate()
        .map(|(n, said)| file(&root.join(n.to_string()), said))
        .collect();
    // No file, where none can be made.
    std::fs::create_dir_all(root.join("shut")).unwrap();
    let nowhere = "/proc/nowhere/settings.json";
    std::os::unix::fs::symlink(nowhere, root.join("shut/settings.json")).unwrap();
    files.extend(user_files(&[root.join("shut")]));
    let why = set(&files, true).unwrap_err();
    assert!(why.contains(nowhere), "{why}");
    let after: Vec<String> = files[..3].iter().map(|f| text(f)).collect();
    assert_eq!(after, before);
    // The one that took all messages before still does, and that is said.
    let mixed = now(&files);
    assert_eq!(
        (&mixed["always"], &mixed["value"]),
        (&json!(false), &json!("accept"))
    );

    // As it is undone, only what still says what was written.
    let over = over(&files[..2]).unwrap();
    turn_on(&over).unwrap();
    std::fs::write(&files[0], "{ \"crossSessionInbound\": \"refuse\" }").unwrap();
    take_back(&over).unwrap();
    assert_eq!(read(&files[0])[KEY], "refuse");
    assert_eq!(text(&files[1]), before[1]);
    // Nor does on take the place of a value that came as it was given.
    assert!(turn_on(&over).is_err());
    assert_eq!(read(&files[0])[KEY], "refuse");
}

// Prevents: some conversations that take every message, with nothing that
// says so, when what was written cannot be taken back.
#[test]
fn what_cannot_be_undone_is_said() {
    let root = tempfile::tempdir().unwrap();
    let mine = file(&root.path().join("a"), "{}");
    let pipe = root.path().join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let over = [(mine.clone(), Value::Null), (pipe.clone(), Value::Null)];
    // Read only once something writes to it.
    let on = std::thread::spawn(move || turn_on(&over));
    while read(&mine)[KEY] != ACCEPT {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // One that is not taken out of a file without other changes.
    let twice = "{ \"crossSessionInbound\": \"accept\", \"crossSessionInbound\": \"accept\" }";
    std::fs::write(&mine, twice).unwrap();
    std::fs::write(&pipe, "{").unwrap();
    let why = on.join().unwrap().unwrap_err();
    let (first, then) = why.split_once("Taking it back failed too").unwrap();
    assert!(first.contains(&pipe.display().to_string()), "{why}");
    assert!(then.contains(&mine.display().to_string()), "{why}");

    // Nor is off done while one still says it; the others are off.
    let other = file(
        &root.path().join("b"),
        "{ \"crossSessionInbound\": \"accept\" }",
    );
    let files = [mine.clone(), other.clone()];
    let why = set(&files, false).unwrap_err();
    assert!(why.contains(&mine.display().to_string()), "{why}");
    assert_eq!(read(&other), json!({}));
    assert_eq!(now(&files)["value"], "accept");
}

// Prevents: a `refuse` the person writes as they turn "always" off taken out
// with it.
#[test]
fn off_looks_again_as_it_writes() {
    let root = tempfile::tempdir().unwrap();
    let mine = file(root.path(), "{ \"crossSessionInbound\": \"accept\" }");
    let files = vec![mine.clone()];
    // Its write waits for this one.
    let writing = crate::cli::rules::rules_lock();
    let off = std::thread::spawn(move || set(&files, false));
    std::thread::sleep(std::time::Duration::from_millis(200));
    let newer = "{ \"crossSessionInbound\": \"refuse\" }";
    std::fs::write(&mine, newer).unwrap();
    drop(writing);
    off.join().unwrap().unwrap();
    assert_eq!(text(&mine), newer);
}

// Prevents: a `hold` the person wrote lost when they turn "always" off.
#[test]
fn off_takes_out_only_what_on_wrote() {
    let root = tempfile::tempdir().unwrap();
    let holds = file(
        &root.path().join("a"),
        "{ \"crossSessionInbound\": \"hold\" }",
    );
    let accepts = file(
        &root.path().join("b"),
        "{ \"crossSessionInbound\": \"accept\" }",
    );
    let files = [holds.clone(), accepts.clone()];
    // Some conversations take every message.
    let mixed = now(&files);
    assert_eq!(
        (&mixed["always"], &mixed["value"]),
        (&json!(false), &json!("accept"))
    );
    set(&files, false).unwrap();
    assert_eq!(text(&holds), "{ \"crossSessionInbound\": \"hold\" }");
    assert_eq!(read(&accepts), json!({}));
    assert_eq!(now(&files)["value"], "hold");
}

#[test]
fn the_organization_decides_over_the_person() {
    let root = tempfile::tempdir().unwrap();
    let mine = file(
        &root.path().join("a"),
        "{ \"crossSessionInbound\": \"accept\" }",
    );
    let managed = file(
        &root.path().join("m"),
        "{ \"crossSessionInbound\": \"refuse\" }",
    );
    let now = state(&[mine], &[managed]).unwrap();
    assert_eq!(now["always"], false);
    assert_eq!(now["value"], "refuse");
    assert_eq!(
        now["locked"]["text"],
        "Your organization's settings decide this."
    );
}

#[tokio::test]
async fn the_worker_writes_the_folders_it_knows() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let w = fake_worker_with(root, "#!/bin/sh\n");
    let kept = "{\n  \"theme\": \"dark\"\n}\n";
    let main = file(&root.join("slot"), kept);
    let studio = file(&root.join("studio"), kept);
    w.with("c1", |s| s.config_dir = Some(root.join("studio")));
    assert_eq!(w.inbox_get().await.unwrap()["always"], false);
    assert_eq!(w.inbox_set(true).await.unwrap()["always"], true);
    assert_eq!(
        (&read(&main)[KEY], &read(&studio)[KEY]),
        (&json!("accept"), &json!("accept"))
    );
    assert_eq!(w.inbox_set(false).await.unwrap()["always"], false);
    assert_eq!((text(&main), text(&studio)), (kept.into(), kept.into()));
}

// Prevents: "Always deliver in every conversation" offered where a stricter
// setting of the project would keep holding the message.
#[test]
fn a_stricter_setting_decides_over_the_persons() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path();
    let none: Vec<String> = Vec::new();
    assert!(!overridden(cwd, &none));
    file(
        &cwd.join(".claude"),
        "{ \"crossSessionInbound\": \"accept\" }",
    );
    assert!(!overridden(cwd, &none));
    file(
        &cwd.join(".claude"),
        "{ \"crossSessionInbound\": \"refuse\" }",
    );
    assert!(overridden(cwd, &none));
    std::fs::remove_dir_all(cwd.join(".claude")).unwrap();
    let args = |args: &[&str]| args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    assert!(overridden(
        cwd,
        &args(&["--settings", "{\"crossSessionInbound\":\"hold\"}"])
    ));
    assert!(overridden(
        cwd,
        &args(&["--settings={\"crossSessionInbound\":\"hold\"}"])
    ));
    assert!(!overridden(
        cwd,
        &args(&["--settings", "{\"theme\":\"dark\"}", "--verbose"])
    ));
    // A file, for `claude` where the conversation runs.
    std::fs::write(
        cwd.join("own.json"),
        "{ \"crossSessionInbound\": \"hold\" }",
    )
    .unwrap();
    assert!(overridden(cwd, &args(&["--settings", "own.json"])));
    let whole = cwd.join("own.json").to_string_lossy().into_owned();
    assert!(overridden(
        Path::new("/w/acme-web"),
        &args(&["--settings", &whole])
    ));
}

// Prevents: the 24 hours given over a deadline the person or their
// organization chose; or a card that tells a deadline Claude Code does not
// have.
#[test]
fn a_deadline_the_person_chose_stays_theirs() {
    let root = tempfile::tempdir().unwrap();
    let user = file(&root.path().join("u"), "{}");
    let says = |settings: &str| {
        std::fs::write(&user, settings).unwrap();
        chosen(std::slice::from_ref(&user))
    };
    assert_eq!(says("{}"), None);
    for (expiry, ms) in [
        ("60s", Some(60_000)),
        ("5m", Some(300_000)),
        ("10m", Some(600_000)),
        ("never", None),
    ] {
        assert_eq!(
            says(&json!({ "dialogExpiry": expiry }).to_string()),
            Some(Own::Setting(ms))
        );
    }
    assert_eq!(says("{ \"dialogExpiry\": \"soon\" }"), None);
    // The variable is over it; 0 or less waits for good.
    for (set, ms) in [
        (json!("90000"), 90_000),
        (json!(90_000), 90_000),
        (json!("0"), 0),
        (json!(-1), 0),
    ] {
        let both =
            json!({ "dialogExpiry": "10m", "env": { "CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS": set } });
        assert_eq!(says(&both.to_string()), Some(Own::Variable(ms)), "{both}");
    }
    let odd =
        json!({ "dialogExpiry": "10m", "env": { "CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS": "soon" } });
    assert_eq!(says(&odd.to_string()), Some(Own::Setting(Some(600_000))));
    // The organization's is over the person's.
    let managed = file(&root.path().join("m"), "{ \"dialogExpiry\": \"never\" }");
    says("{ \"dialogExpiry\": \"5m\" }");
    assert_eq!(chosen(&[managed, user.clone()]), Some(Own::Setting(None)));
}

#[test]
fn a_card_says_when_its_message_expires() {
    // Started by the worker: a day is not said, nor what waits for good.
    assert_eq!(expires_ms(Some(WAIT_MS), None, 5), None);
    assert_eq!(expires_ms(Some(0), None, 5), None);
    assert_eq!(expires_ms(Some(40_000), None, 5), Some(40_005));
    let two_days = 2 * WAIT_MS;
    assert_eq!(expires_ms(Some(two_days), None, 5), Some(two_days + 5));
    // Started before, or with the person's own: theirs, else Claude Code's.
    let setting = |ms| Some(Own::Setting(ms));
    assert_eq!(expires_ms(None, setting(Some(600_000)), 5), Some(600_005));
    assert_eq!(expires_ms(None, setting(None), 5), None);
    assert_eq!(expires_ms(None, Some(Own::Variable(9)), 5), Some(14));
    assert_eq!(expires_ms(None, Some(Own::Variable(0)), 5), None);
    assert_eq!(expires_ms(None, None, 5), Some(300_005));
    // What its settings file gets.
    assert_eq!(given_ms(setting(Some(600_000))), None);
    assert_eq!(given_ms(Some(Own::Variable(0))), Some(0));
    assert_eq!(given_ms(None), Some(WAIT_MS));
}

// Prevents: On, or Off, said of every conversation when the accounts that
// have the other folders could not be listed.
#[tokio::test]
async fn an_accounts_listing_that_fails_writes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let engine = crate::accounts::testing::FakeEngine::new(|_, _| {
        Err(crate::accounts::testing::tmux_error("timeout"))
    });
    let w = crate::cli::owner::tests::fake_worker_on(root, "#!/bin/sh\n", engine);
    let kept = "{\n  \"theme\": \"dark\"\n}\n";
    let main = file(&root.join("slot"), kept);
    let failed = w.inbox_set(true).await;
    assert!(failed.is_err(), "{failed:?}");
    assert!(w.inbox_get().await.is_err());
    assert_eq!(text(&main), kept);
}
