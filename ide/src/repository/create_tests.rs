use std::path::PathBuf;

use super::super::guard::NO_GIT;
use super::super::restart::REMEMBERED_MS;
use super::super::testing::*;
use super::*;

const PERSON: &str = "[user]\n\tname = Ada\n\temail = ada@example.com\n";

fn ask(w: &World, name: &str) -> CreateRequest {
    CreateRequest {
        name: name.into(),
        parent: w.projects.to_string_lossy().into_owned(),
        key: None,
    }
}

fn with_key(w: &World, name: &str, key: &str) -> CreateRequest {
    CreateRequest {
        key: Some(key.into()),
        ..ask(w, name)
    }
}

async fn made(w: &World, req: CreateRequest) -> CreateResponse {
    create(req, &cfg(), &w.data).await.unwrap()
}

/// How many keys have a note.
fn notes(w: &World) -> usize {
    let files = fs::read_dir(w.data.join("created")).unwrap().flatten();
    let is_note = |file: &fs::DirEntry| file.path().extension().is_some_and(|end| end == "json");
    files.filter(is_note).count()
}

async fn refused_with(w: &World, req: CreateRequest, cfg: &ShellConfig) -> &'static str {
    create(req, cfg, &w.data).await.unwrap_err().code
}

#[tokio::test]
async fn a_name_becomes_a_repository_with_one_commit() {
    let w = world();
    // What the person set for all repositories does not keep the README out.
    let ignored = w.top.join("ignored");
    write(&ignored, "*.md\n");
    let settings = format!(
        "{PERSON}[init]\n\tdefaultBranch = trunk\n\
         [core]\n\texcludesFile = {}\n\tautocrlf = true\n\tsafecrlf = true\n",
        ignored.display()
    );
    w.person(&settings);
    let new = made(&w, ask(&w, " Größe & Büro 🚀 ")).await;

    let folder = w.projects.join("grosse-buro");
    assert_eq!(Path::new(&new.path), folder);
    assert_eq!(new.branch, "trunk");
    assert_eq!(new.commit_failure, None);
    assert_eq!(new.commit, Some(sh(&folder, &["rev-parse", "trunk"])));
    let readme = fs::read_to_string(folder.join("README.md")).unwrap();
    assert_eq!(readme, "# Größe & Büro 🚀\n");
    assert_eq!(sh(&folder, &["ls-files"]), "README.md");
    assert_eq!(sh(&folder, &["rev-list", "--count", "HEAD"]), "1");
    let by = sh(&folder, &["log", "-1", "--format=%an %ae %cn %ce %s"]);
    assert_eq!(by, "Ada ada@example.com Ada ada@example.com Initial commit");
    // Without a key nothing is noted.
    assert!(!w.data.exists());

    // The name is taken, by whatever is there.
    write(&w.projects.join("grosse-buro-2"), "a file");
    let next = made(&w, ask(&w, "Größe Büro")).await;
    assert_eq!(Path::new(&next.path), w.projects.join("grosse-buro-3"));
    assert_eq!(
        w.in_projects(),
        ["grosse-buro", "grosse-buro-2", "grosse-buro-3"]
    );
}

#[tokio::test]
async fn the_branch_is_main_and_the_parent_is_made() {
    let w = world();
    w.person(PERSON);
    let mut req = ask(&w, "web");
    req.parent = w.projects.join("a/b").to_string_lossy().into_owned();
    let new = made(&w, req).await;
    assert_eq!(Path::new(&new.path), w.projects.join("a/b/web"));
    assert_eq!(new.branch, "main");
    assert!(new.commit.is_some());
}

/// Refused before anything is made, the parent neither.
#[tokio::test]
async fn it_goes_only_where_a_repository_may_go() {
    let w = world();
    w.person(PERSON);
    let mut jailed = cfg();
    jailed.fs.host_roots = vec![w.projects.clone()];
    let to = |parent: &Path| CreateRequest {
        parent: parent.to_string_lossy().into_owned(),
        ..ask(&w, "web")
    };
    let outside = w.top.join("outside");
    assert_eq!(refused_with(&w, to(&outside), &jailed).await, "S215");
    assert!(!outside.exists());
    for parent in [
        w.data.join("mine"),
        w.source.join(".git/hooks/new"),
        w.projects.join("x/../y"),
        PathBuf::from("relative"),
    ] {
        let code = refused_with(&w, to(&parent), &cfg()).await;
        assert_eq!(code, "S210", "{}", parent.display());
    }
    assert!(!w.data.exists() && !w.source.join(".git/hooks/new").exists());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&w.top, w.projects.join("link")).unwrap();
        let through = w.projects.join("link/new");
        assert_eq!(refused_with(&w, to(&through), &jailed).await, "S215");
        assert!(!w.top.join("new").exists());
        fs::remove_file(w.projects.join("link")).unwrap();
    }
    for name in ["", "  ", "two\nlines"] {
        assert_eq!(refused_with(&w, ask(&w, name), &cfg()).await, "S210");
    }
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

#[tokio::test]
async fn without_git_nothing_is_made() {
    let w = world();
    NO_GIT.set(true);
    let mut req = with_key(&w, "web", "a click");
    req.parent = w.projects.join("new").to_string_lossy().into_owned();
    assert_eq!(refused_with(&w, req, &cfg()).await, "S223");
    NO_GIT.set(false);
    assert_eq!(w.in_projects(), Vec::<String>::new());
    assert_eq!(notes(&w), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn without_room_nothing_is_made() {
    let w = world();
    w.person(PERSON);
    let mut full = cfg();
    full.worktrees.keep_free_mb = u64::MAX;
    let mut req = ask(&w, "web");
    // One that is not there has no disk to ask.
    req.parent = w.projects.join("new").to_string_lossy().into_owned();
    assert_eq!(refused_with(&w, req, &full).await, "S227");
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

#[tokio::test]
async fn without_a_name_and_address_everything_is_there_but_the_commit() {
    let w = world();
    // Git could make both up here: the tests' git has an `EMAIL`.
    for settings in ["", "[user]\n\tname = Ada\n"] {
        w.person(settings);
        let new = made(&w, ask(&w, "web")).await;
        assert_eq!((&*new.branch, &new.commit), ("main", &None));
        let failure = new.commit_failure.unwrap();
        assert_eq!(failure.reason, NoCommit::NoIdentity);
        // Ready for it, and git's settings are as they were.
        let folder = Path::new(&new.path);
        assert_eq!(sh(folder, &["status", "--porcelain"]), "A  README.md");
        let own = fs::read_to_string(folder.join(".git/config")).unwrap();
        assert!(!own.contains("user"), "{own}");
        assert_eq!(fs::read_to_string(w.top.join("person")).unwrap(), settings);
    }
}

/// Settings with a hook of the person's for all repositories.
#[cfg(unix)]
fn hook(w: &World, name: &str, script: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let hooks = w.top.join("hooks");
    let _ = fs::remove_dir_all(&hooks);
    let hook = hooks.join(name);
    write(&hook, &format!("#!/bin/sh\n{script}\n"));
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    format!("{PERSON}[core]\n\thooksPath = {}\n", hooks.display())
}

#[cfg(unix)]
#[tokio::test]
async fn the_persons_hooks_run_and_can_refuse_the_commit() {
    let w = world();
    let ran = w.top.join("ran");
    let touch = format!("touch '{}'", ran.display());
    w.person(&hook(&w, "post-commit", &touch));
    assert!(made(&w, ask(&w, "one")).await.commit.is_some());
    assert!(ran.exists());

    w.person(&hook(&w, "pre-commit", "exit 1"));
    let new = made(&w, ask(&w, "two")).await;
    let failure = new.commit_failure.unwrap();
    assert_eq!((new.commit, failure.reason), (None, NoCommit::Refused));
    assert!(w.projects.join("two/README.md").exists());

    // Nor does it go round their signing.
    let sign = w.top.join("hooks/sign");
    let settings = hook(&w, "sign", "echo 'no key' >&2\nexit 1");
    let gpg = format!(
        "[commit]\n\tgpgSign = true\n[gpg]\n\tprogram = {}\n",
        sign.display()
    );
    w.person(&(settings + &gpg));
    let new = made(&w, ask(&w, "three")).await;
    let failure = new.commit_failure.unwrap();
    assert_eq!((new.commit, failure.reason), (None, NoCommit::Refused));
}

/// Whatever is in this worker's own folder, as one text.
#[cfg(unix)]
fn noted(dir: &Path) -> String {
    let mut all = String::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all += &noted(&path);
        } else {
            all += &String::from_utf8_lossy(&fs::read(&path).unwrap());
        }
    }
    all
}

#[cfg(unix)]
#[tokio::test]
async fn what_a_hook_prints_is_neither_passed_on_nor_noted() {
    let w = world();
    let secret = "https://ada:hunter2@example.com/web.git";
    let ran = w.top.join("ran");
    let print = format!("echo '{secret}' | tee '{}' >&2\nexit 1", ran.display());
    w.person(&hook(&w, "pre-commit", &print));
    let mut req = ask(&w, "web");
    req.key = Some("one".into());
    let new = made(&w, req).await;
    assert!(fs::read_to_string(&ran).unwrap().contains(secret));

    let answer = serde_json::to_string(&new).unwrap();
    assert!(
        answer.contains("refused") && !answer.contains("hunter2"),
        "{answer}"
    );
    let noted = noted(&w.data);
    assert!(
        noted.contains("refused") && !noted.contains("hunter2"),
        "{noted}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_commit_that_hangs_is_given_up_and_the_project_stays() {
    let w = world();
    // Long enough for a commit on a busy computer.
    let limit = Duration::from_secs(3);
    let beats = w.top.join("beats");
    // One that does not end when it is asked to.
    let script = format!(
        "trap '' TERM\nwhile :; do echo beat >> '{}'; sleep 0.1; done",
        beats.display()
    );
    w.person(&hook(&w, "pre-commit", &script));
    let began = Instant::now();
    let new = create_within(ask(&w, "web"), &cfg(), &w.data, limit).await;
    let new = new.unwrap();
    assert!(began.elapsed() < Duration::from_secs(30));
    let failure = new.commit_failure.unwrap();
    assert_eq!((new.commit, failure.reason), (None, NoCommit::TimedOut));
    assert!(w.projects.join("web/README.md").exists());
    // The hook is gone, not only git.
    let heard = || fs::metadata(&beats).unwrap().len();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = heard();
    assert!(before > 0);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(heard(), before);

    // Here git holds its locks, and takes them away when it is asked to end.
    let script = "grep -q ' refs/heads/' && [ \"$1\" = prepared ] && sleep 60\nexit 0";
    w.person(&hook(&w, "reference-transaction", script));
    let new = create_within(ask(&w, "held"), &cfg(), &w.data, limit).await;
    let failure = new.unwrap().commit_failure.unwrap();
    assert_eq!(failure.reason, NoCommit::TimedOut);
    let folder = w.projects.join("held");
    sh(&folder, &["commit", "-q", "-m", "mine"]);
    assert_eq!(sh(&folder, &["ls-files"]), "README.md");

    // After the commit it is no reason any more.
    w.person(&hook(&w, "post-commit", "sleep 60"));
    let new = create_within(ask(&w, "late"), &cfg(), &w.data, limit).await;
    let new = new.unwrap();
    assert!(new.commit.is_some() && new.commit_failure.is_none());
}

#[tokio::test]
async fn the_same_key_gives_the_same_answer() {
    let w = world();
    w.person(PERSON);
    let now = cfg();
    let click = || create(with_key(&w, "web", "a/click"), &now, &w.data);
    let (a, b) = tokio::join!(click(), click());
    let a = a.unwrap();
    assert_eq!(a, b.unwrap());
    assert_eq!(w.in_projects(), ["web"]);
    let other = with_key(&w, "other", "a/click");
    assert_eq!(refused_with(&w, other, &cfg()).await, "S210");
    let new = made(&w, with_key(&w, "web", "another click")).await;
    assert_eq!(Path::new(&new.path), w.projects.join("web-2"));
    // Whatever became of the folder.
    fs::remove_dir_all(w.projects.join("web")).unwrap();
    assert_eq!(click().await.unwrap(), a);
    assert_eq!(w.in_projects(), ["web-2"]);

    // Until it is long ago.
    let created = w.data.join("created");
    let long = Duration::from_millis(REMEMBERED_MS + 60_000);
    let old = std::time::SystemTime::now() - long;
    for note in fs::read_dir(&created).unwrap().flatten() {
        let note = fs::File::options().write(true).open(note.path()).unwrap();
        note.set_modified(old).unwrap();
    }
    made(&w, with_key(&w, "third", "a third click")).await;
    // Its note and its lock.
    assert_eq!(fs::read_dir(&created).unwrap().count(), 2);
}

// Prevents: a second folder for a key whose repository is there already.
#[tokio::test]
async fn a_note_that_cannot_be_read_makes_no_second_one() {
    let w = world();
    w.person(PERSON);
    let ask = || with_key(&w, "web", "a click");
    made(&w, ask()).await;
    let notes = fs::read_dir(w.data.join("created")).unwrap().flatten();
    let mut notes = notes.map(|entry| entry.path());
    let note = notes.find(|note| note.extension().is_some_and(|end| end == "json"));
    let note = note.unwrap();
    write(&note, r#"{ "name": "web", "made": "hunter2" }"#);
    let error = create(ask(), &cfg(), &w.data).await.unwrap_err();
    assert_eq!(error.code, "S216");
    let named = note.display().to_string();
    assert!(error.message.contains(&named), "{}", error.message);
    assert!(!error.message.contains("hunter2"), "{}", error.message);
    assert_eq!(w.in_projects(), ["web"]);
    // As the message says.
    fs::remove_file(&note).unwrap();
    assert_eq!(
        made(&w, ask()).await.path,
        w.projects.join("web-2").to_string_lossy()
    );
}

#[tokio::test]
async fn what_breaks_off_leaves_nothing() {
    let w = world();
    // Git itself refuses this one.
    w.person(&format!("{PERSON}[init]\n\tdefaultBranch = a b\n"));
    let ask = || with_key(&w, "web", "a click");
    assert_eq!(refused_with(&w, ask(), &cfg()).await, "S216");
    assert_eq!(w.in_projects(), Vec::<String>::new());
    assert_eq!(notes(&w), 0);
    // And the same key is free for another try.
    w.person(PERSON);
    assert!(made(&w, ask()).await.commit.is_some());
    assert_eq!(w.in_projects(), ["web"]);
}

async fn key(w: &World, key: &str) -> Key {
    Key::take(&w.data, key).await.unwrap()
}

/// As a call has it that made its folder and was not done yet.
async fn begun<'a>(w: &World, name: &'a str, key: &'a Key) -> New<'a> {
    let parent = w.projects.to_string_lossy();
    let new = New {
        name,
        made: claim(name, &parent, &cfg(), &w.data).await.unwrap(),
        key: Some(key),
        goes: true,
    };
    new.save().unwrap();
    new
}

/// With its worker, so that it takes nothing away.
fn killed(mut new: New<'_>) {
    new.goes = false;
}

async fn filled(new: &New<'_>) -> Result<CreateResponse, FsError> {
    fill(new, &cfg(), COMMIT_LIMIT).await
}

#[tokio::test]
async fn a_readme_of_somebody_elses_is_not_written_over() {
    let w = world();
    w.person(PERSON);
    let a = key(&w, "a").await;
    let new = begun(&w, "file", &a).await;
    let theirs = new.made.place.join(README);
    write(&theirs, "theirs");
    let failure = filled(&new).await.unwrap_err();
    assert_eq!(failure.code, "S213");
    let failure = new.broke_off(failure).message;
    assert!(failure.contains("stays"), "{failure}");
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "theirs");
    assert_eq!(notes(&w), 0);

    #[cfg(unix)]
    {
        // An empty file is a start of every text, but this one is elsewhere.
        let outside = w.top.join("outside");
        write(&outside, "");
        let b = key(&w, "b").await;
        let new = begun(&w, "link", &b).await;
        std::os::unix::fs::symlink(&outside, new.made.place.join(README)).unwrap();
        assert_eq!(filled(&new).await.unwrap_err().code, "S213");
        killed(new);
        drop(b);
        // Nor does the same key go on in there.
        let new = made(&w, with_key(&w, "link", "b")).await;
        assert_eq!(Path::new(&new.path), w.projects.join("link-2"));
        assert_eq!(fs::read_to_string(&outside).unwrap(), "");
        assert!(w.projects.join("link/README.md").is_symlink());
    }
}

#[tokio::test]
async fn a_folder_goes_only_with_nothing_of_others_in_it() {
    let w = world();
    let key = key(&w, "a").await;
    let ours = begun(&w, "ours", &key).await;
    sh(&ours.made.place, &["init", "-q"]);
    // Half a README, as on a full disk.
    write(&ours.made.place.join(README), "# ou");
    drop(ours);
    let file = begun(&w, "file", &key).await;
    write(&file.made.place.join("theirs.txt"), "theirs");
    drop(file);
    let commit = begun(&w, "commit", &key).await;
    sh(&commit.made.place, &["init", "-q"]);
    write(&commit.made.place.join(README), &readme("commit"));
    sh(&commit.made.place, &["add", README]);
    sh(&commit.made.place, &["commit", "-q", "-m", "theirs"]);
    let why = commit.broke_off(FsError::new("S216", "It failed."));
    assert_eq!(why.code, "S216");
    let place = w.projects.join("commit").display().to_string();
    assert!(why.message.starts_with("It failed.") && why.message.contains(&place));
    // Another folder of that name. The first one is kept, so that its number
    // is not given again.
    let moved = begun(&w, "moved", &key).await;
    fs::rename(&moved.made.place, w.top.join("elsewhere")).unwrap();
    fs::create_dir(&moved.made.place).unwrap();
    drop(moved);
    assert_eq!(w.in_projects(), ["commit", "file", "moved"]);
    assert!(w.projects.join("commit/.git").exists() && w.top.join("elsewhere").exists());
}

#[tokio::test]
async fn the_same_key_goes_on_where_a_killed_worker_stopped() {
    let w = world();
    w.person(PERSON);
    let click = key(&w, "a click").await;
    let new = begun(&w, "web", &click).await;
    write(&new.made.place.join(README), "# w");
    killed(new);
    drop(click);
    let new = made(&w, with_key(&w, "web", "a click")).await;
    assert_eq!(Path::new(&new.path), w.projects.join("web"));
    assert!(new.commit.is_some());
    let text = fs::read_to_string(w.projects.join("web/README.md")).unwrap();
    assert_eq!(text, "# web\n");

    // Only the answer was missing.
    let click = key(&w, "late").await;
    let new = begun(&w, "late", &click).await;
    let commit = filled(&new).await.unwrap().commit;
    killed(new);
    drop(click);
    let new = made(&w, with_key(&w, "late", "late")).await;
    assert_eq!((new.commit, new.commit_failure), (commit, None));

    // Somebody works in it by now: theirs.
    let click = key(&w, "another").await;
    let new = begun(&w, "app", &click).await;
    write(&new.made.place.join("theirs.txt"), "theirs");
    killed(new);
    drop(click);
    let new = made(&w, with_key(&w, "app", "another")).await;
    assert_eq!(Path::new(&new.path), w.projects.join("app-2"));
    assert!(!w.projects.join("app/.git").exists());
    assert_eq!(w.in_projects(), ["app", "app-2", "late", "web"]);
}

/// As after a power cut.
#[tokio::test]
async fn a_folder_that_cannot_be_finished_does_not_hold_its_key() {
    let w = world();
    w.person(PERSON);
    let locks = ["index.lock", "HEAD.lock", "refs/heads/main.lock"];
    for (name, lock) in ["web", "app", "api"].into_iter().zip(locks) {
        let click = key(&w, name).await;
        let new = begun(&w, name, &click).await;
        sh(&new.made.place, &["init", "-q"]);
        let lock = new.made.place.join(".git").join(lock);
        write(&lock, "");
        killed(new);
        drop(click);
        let new = made(&w, with_key(&w, name, name)).await;
        assert_eq!(Path::new(&new.path), w.projects.join(format!("{name}-2")));
        assert!(new.commit.is_some() && lock.exists());
        let again = made(&w, with_key(&w, name, name)).await;
        assert_eq!(again, new);
    }
}

/// The one before can still be ending when the next one starts. The system's
/// lock tells them apart, as it does two calls in one worker.
#[tokio::test]
async fn a_worker_waits_for_the_call_of_another() {
    let w = world();
    w.person(PERSON);
    let click = key(&w, "a click").await;
    let old = begun(&w, "web", &click).await;
    filled(&old).await.unwrap();
    // It has not said so yet, and the next one does not go on in it meanwhile.
    let next = made(&w, with_key(&w, "web", "a click"));
    tokio::pin!(next);
    let early = tokio::time::timeout(Duration::from_millis(500), &mut next).await;
    assert!(early.is_err());
    drop(old);
    drop(click);
    // Its commit was made, so its folder stayed and is the answer.
    let new = next.await;
    assert_eq!(Path::new(&new.path), w.projects.join("web"));
    assert!(new.commit.is_some());
    assert_eq!(w.in_projects(), ["web"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_commit_that_was_made_is_told_when_git_says_nothing_any_more() {
    let w = world();
    // Git refuses to do anything here from now on.
    let script = "printf '[broken' >> .git/config";
    w.person(&hook(&w, "post-commit", script));
    let new = made(&w, ask(&w, "web")).await;
    assert_eq!((&*new.branch, &new.commit_failure), ("main", &None));
    let folder = w.projects.join("web");
    let commit = fs::read_to_string(folder.join(".git/refs/heads/main")).unwrap();
    assert_eq!(new.commit.as_deref(), Some(commit.trim()));
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_made_through_a_link_is_not_used() {
    let w = world();
    std::os::unix::fs::symlink(&w.top, w.projects.join("link")).unwrap();
    let mut made = Made::of(w.projects.join("link/web"));
    made.make().unwrap();
    assert!(w.top.join("web").exists());
    assert_eq!(still_there(made).unwrap_err().code, "S210");
    assert!(!w.top.join("web").exists());
}

#[test]
fn git_is_not_led_elsewhere_by_the_workers_environment() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = cfg();
    cfg.env.inherit = true;
    let at = At {
        dir: dir.path(),
        cfg: &cfg,
    };
    let command = asking(at, &["version"]).unwrap();
    let taken: Vec<_> = command
        .as_std()
        .get_envs()
        .filter(|(_, value)| value.is_none())
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    for name in [
        "GIT_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
    ] {
        assert!(taken.iter().any(|taken| taken == name), "{name}: {taken:?}");
    }
}
