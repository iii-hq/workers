use super::super::guard::NO_GIT;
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
    assert!(!w.data.exists());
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
    assert_eq!(refused_with(&w, req, &full).await, "S225");
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

#[tokio::test]
async fn without_a_name_and_address_everything_is_there_but_the_commit() {
    let w = world();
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

    w.person(&hook(&w, "pre-commit", "echo 'no ticket' >&2\nexit 1"));
    let new = made(&w, ask(&w, "two")).await;
    let failure = new.commit_failure.unwrap();
    assert_eq!((new.commit, failure.reason), (None, NoCommit::Refused));
    assert!(failure.message.contains("no ticket"), "{failure:?}");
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

#[cfg(unix)]
#[tokio::test]
async fn a_commit_that_hangs_is_given_up_and_the_project_stays() {
    let w = world();
    // Long enough for a commit on a busy computer.
    let limit = Duration::from_secs(3);
    w.person(&hook(&w, "pre-commit", "sleep 60"));
    let began = Instant::now();
    let new = create_within(ask(&w, "web"), &cfg(), &w.data, limit).await;
    let new = new.unwrap();
    assert!(began.elapsed() < Duration::from_secs(30));
    let failure = new.commit_failure.unwrap();
    assert_eq!((new.commit, failure.reason), (None, NoCommit::TimedOut));
    // Nothing is locked: the person can commit now.
    let folder = w.projects.join("web");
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
    let notes = w.data.join("created");
    let long = Duration::from_millis(REMEMBERED_MS + 60_000);
    let old = std::time::SystemTime::now() - long;
    for note in fs::read_dir(&notes).unwrap().flatten() {
        let note = fs::File::options().write(true).open(note.path()).unwrap();
        note.set_modified(old).unwrap();
    }
    made(&w, with_key(&w, "third", "a third click")).await;
    assert_eq!(fs::read_dir(&notes).unwrap().count(), 1);
}

#[tokio::test]
async fn what_breaks_off_leaves_nothing() {
    let w = world();
    // Git itself refuses this one.
    w.person(&format!("{PERSON}[init]\n\tdefaultBranch = a b\n"));
    let ask = || with_key(&w, "web", "a click");
    assert_eq!(refused_with(&w, ask(), &cfg()).await, "S216");
    assert_eq!(w.in_projects(), Vec::<String>::new());
    assert_eq!(fs::read_dir(w.data.join("created")).unwrap().count(), 0);
    // And the same key is free for another try.
    w.person(PERSON);
    assert!(made(&w, ask()).await.commit.is_some());
    assert_eq!(w.in_projects(), ["web"]);
}

/// As a call has it that made its folder and was not done yet.
async fn begun(w: &World, name: &str, key: &str) -> New {
    let parent = w.projects.to_string_lossy();
    let new = New {
        name: name.into(),
        made: claim(name, &parent, &cfg(), &w.data).await.unwrap(),
        note: Some(note_of(w, key)),
        goes: true,
    };
    new.save(None).unwrap();
    new
}

fn note_of(w: &World, key: &str) -> PathBuf {
    let name = format!("{:x}.json", Sha256::digest(key.as_bytes()));
    w.data.join("created").join(name)
}

#[tokio::test]
async fn a_folder_goes_only_with_nothing_of_others_in_it() {
    let w = world();
    let ours = begun(&w, "ours", "a").await;
    fs::create_dir(ours.made.place.join(".git")).unwrap();
    // Half a README, as on a full disk.
    write(&ours.made.place.join(README), "# ou");
    drop(ours);
    let file = begun(&w, "file", "b").await;
    write(&file.made.place.join("theirs.txt"), "theirs");
    drop(file);
    let text = begun(&w, "text", "c").await;
    write(&text.made.place.join(README), "theirs");
    drop(text);
    // Another folder of that name. The first one is kept, so that its number
    // is not given again.
    let moved = begun(&w, "moved", "d").await;
    fs::rename(&moved.made.place, w.top.join("elsewhere")).unwrap();
    fs::create_dir(&moved.made.place).unwrap();
    drop(moved);
    assert_eq!(w.in_projects(), ["file", "moved", "text"]);
    assert!(w.top.join("elsewhere").exists());
}

#[tokio::test]
async fn the_same_key_goes_on_where_a_killed_worker_stopped() {
    let w = world();
    w.person(PERSON);
    let killed = begun(&w, "web", "a click").await;
    fs::create_dir(killed.made.place.join(".git")).unwrap();
    std::mem::forget(killed);
    let new = made(&w, with_key(&w, "web", "a click")).await;
    assert_eq!(Path::new(&new.path), w.projects.join("web"));
    assert!(new.commit.is_some());
    assert_eq!(w.in_projects(), ["web"]);

    // Somebody works in it by now: theirs.
    let killed = begun(&w, "app", "another").await;
    write(&killed.made.place.join("theirs.txt"), "theirs");
    std::mem::forget(killed);
    let new = made(&w, with_key(&w, "app", "another")).await;
    assert_eq!(Path::new(&new.path), w.projects.join("app-2"));
    assert!(!w.projects.join("app/.git").exists());
}
