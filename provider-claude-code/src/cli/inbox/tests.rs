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
    assert_eq!(state(&files, &[])["always"], false);
    assert_eq!(state(&files, &[])["value"], Value::Null);

    write(&files, true).unwrap();
    assert_eq!(
        state(&files, &[]),
        json!({ "v": 1, "always": true, "value": "accept", "locked": null })
    );
    assert!(dirs[..5].iter().all(|dir| accepts(dir)));
    assert!(client.join("settings.json").is_symlink());
    assert!(!root.join("gone").exists());
    // On again changes nothing.
    let on = text(&main);
    write(&files, true).unwrap();
    assert_eq!(text(&main), on);

    write(&files, false).unwrap();
    assert_eq!(text(&main), kept);
    assert_eq!(text(&studio), "{\"model\": \"opus\"}");
    assert_eq!(state(&files, &[])["always"], false);

    // One that cannot be read as settings is left, said, and stops no other.
    std::fs::write(&main, shared).unwrap();
    assert!(write(&files, true).is_err());
    assert_eq!(text(&main), shared);
    assert!(accepts(&root.join("studio")));
    assert_eq!(state(&files, &[])["always"], false);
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
    let now = state(&files, &[]);
    assert_eq!(
        (&now["always"], &now["value"]),
        (&json!(false), &json!("hold"))
    );
    write(&files, false).unwrap();
    assert_eq!(text(&holds), "{ \"crossSessionInbound\": \"hold\" }");
    assert_eq!(read(&accepts), json!({}));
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
    let now = state(&[mine], &[managed]);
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
