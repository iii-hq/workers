use std::fs;

use super::super::failure::Reason;
use super::super::progress::Stage;
use super::super::testing::*;
use super::*;

#[tokio::test]
async fn a_repository_arrives_whole_and_under_its_name() {
    let w = world();
    let modules = "[submodule \"m\"]\n\tpath = parts/m\n\turl = https://u:hunter2@git.test/m\n";
    write(&w.source.join(".gitmodules"), modules);
    write(&w.source.join(".gitattributes"), "*.bin filter=lfs\n");
    write(&w.source.join("large.bin"), "version https://git-lfs");
    write(&w.source.join("web/app.txt"), "app");
    sh(&w.source, &["add", "."]);
    let inside = format!("160000,{},parts/m", sh(&w.source, &["rev-parse", "HEAD"]));
    sh(
        &w.source,
        &["update-index", "--add", "--cacheinfo", &inside],
    );
    sh(&w.source, &["commit", "-q", "-m", "app"]);

    let mut request = w.ask("web");
    request.url = "https://octocat:hunter2@git.test/acme/web".into();
    // As on a fresh install: nobody made the worker's folder yet.
    assert!(!w.data.exists());
    let started = w.clones.start_through(request, Arc::new(cfg()), w.near());
    let started = started.await.unwrap();
    assert!(started.created && started.clone.login_removed);
    assert_eq!(started.clone.state, State::Waiting);
    let ended = w.ended(&started.clone.id).await;

    assert_eq!((ended.state, &ended.failure), (State::Done, &None));
    let folder = w.projects.join("web");
    assert_eq!(Path::new(&ended.path), folder);
    assert_eq!(
        fs::read_to_string(folder.join("web/app.txt")).unwrap(),
        "app"
    );
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
    assert_eq!(sh(&folder, &["rev-list", "--count", "HEAD"]), "2");
    let found = ended.found.unwrap();
    assert_eq!(found.branch.as_deref(), Some("main"));
    assert_eq!(
        (found.submodules, found.submodule_count),
        (vec!["parts/m".into()], 1)
    );
    assert_eq!((found.empty, found.placeholders), (false, Some(1)));
    assert_eq!(found.files, 5);
    // Nothing beside it, nothing in the notes but its own.
    assert_eq!(w.in_projects(), ["web"]);
    assert_eq!(fs::read_dir(&w.notes).unwrap().count(), 1);
    // Told in order, and its end last.
    let told = w.clones.0.feed.told.lock().unwrap().clone();
    assert!(told.is_sorted_by_key(|status| status.revision));
    assert_eq!(told.first().unwrap().state, State::Waiting);
    assert_eq!(told.last().unwrap().state, State::Done);
    assert!(
        told.iter()
            .any(|status| status.stage == Some(Stage::Connecting))
    );

    // The login is nowhere, nor is what git was told instead.
    let origin = sh(&folder, &["config", "remote.origin.url"]);
    assert_eq!(origin, URL);
    let all = format!("{:?}{}", told, notes(&w));
    assert!(!all.contains("hunter2") && !all.contains("octocat") && !all.contains("file://"));
}

fn notes(w: &World) -> String {
    let notes = fs::read_dir(&w.notes).unwrap().flatten();
    notes
        .map(|note| fs::read_to_string(note.path()).unwrap())
        .collect()
}

/// The person has hooks, templates and filters for all repositories, and this
/// one brings files that would make them run.
#[cfg(unix)]
#[tokio::test]
async fn nothing_of_a_strangers_repository_runs() {
    use std::os::unix::fs::PermissionsExt;
    let w = world();
    let ran = w.top.join("ran");
    let says = |who: &str| format!("#!/bin/sh\necho {who} >> '{}'\n", ran.display());
    for hook in [
        w.source.join(".githooks/post-checkout"),
        w.top.join("template/hooks/post-checkout"),
    ] {
        write(&hook, &says("hook"));
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    write(&w.source.join(".gitattributes"), "*.x filter=own.one\n");
    write(&w.source.join("a.x"), "x");
    sh(&w.source, &["add", "."]);
    sh(&w.source, &["commit", "-q", "-m", "a stranger's"]);
    let filter = w.top.join("filter");
    write(&filter, &format!("{}cat\n", says("filter")));
    let (top, ran_to) = (w.top.display(), ran.display());
    let settings = format!(
        "[core]\n\thooksPath = .githooks\n[init]\n\ttemplateDir = {top}/template\n\
         [filter \"own.one\"]\n\tsmudge = sh {top}/filter\n\trequired = true\n\
         [hook \"mine\"]\n\tcommand = echo config >> '{ran_to}'\n\tevent = post-checkout\n"
    );
    w.person(&settings);

    let id = w.start("web").await;
    assert_eq!(w.ended(&id).await.state, State::Done);
    let folder = w.projects.join("web");
    assert_eq!(fs::read_to_string(folder.join("a.x")).unwrap(), "x");
    assert!(!folder.join(".git/hooks/post-checkout").exists());
    assert!(!ran.exists(), "{}", fs::read_to_string(&ran).unwrap());

    // It would have: a plain clone with the same settings.
    let plain = std::process::Command::new("git")
        .args(["clone", "-q"])
        .args([&w.source, &w.top.join("plain")])
        .env("GIT_CONFIG_GLOBAL", w.top.join("person"))
        .output()
        .unwrap();
    assert!(plain.status.success(), "{plain:?}");
    let said = fs::read_to_string(&ran).unwrap();
    assert!(said.contains("hook") && said.contains("filter"), "{said}");
}

/// Without the way tests have, the same settings of the person's lead into a
/// folder, and that is no way.
#[tokio::test]
async fn only_https_and_ssh_are_followed() {
    let w = world();
    let source = w.source.display();
    w.person(&format!("[url \"file://{source}\"]\n\tinsteadOf = {URL}\n"));
    let started = w.clones.start(w.ask("web"), Arc::new(cfg())).await.unwrap();
    let ended = w.ended(&started.clone.id).await;
    assert_eq!(ended.state, State::Failed);
    assert_eq!(ended.failure.unwrap().reason, Reason::AddressRefused);
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

/// A relay wants a header, and that is nobody else's to know. Nor does it get
/// one of the person's own.
#[tokio::test]
async fn what_opens_a_relay_is_written_down_nowhere() {
    let w = world();
    let bare = w.top.join("www/r/web");
    fs::create_dir_all(bare.parent().unwrap()).unwrap();
    let to = bare.to_string_lossy();
    sh(&w.source, &["clone", "-q", "--bare", ".", &to]);
    sh(&bare, &["update-server-info"]);
    let www = w.top.join("www");
    let relay = serve(move |head| {
        let path = head.split(' ').nth(1).unwrap_or_default();
        let path = path.split('?').next().unwrap_or_default();
        if !head.contains("X-Relay: s3cret") || head.contains("X-Person") {
            return Some(response("403 Forbidden", "", b""));
        }
        Some(match fs::read(www.join(path.trim_start_matches('/'))) {
            Ok(file) => response("200 OK", "", &file),
            Err(_) => response("404 Not Found", "", b""),
        })
    });
    w.person("[http]\n\textraHeader = X-Person: me\n\tproxy = http://127.0.0.1:1\n");
    let address = format!("{relay}/r/web");
    let through = |header| Through::relay(&address, header);

    let request = w
        .clones
        .start_through(w.ask("web"), Arc::new(cfg()), through("X-Relay: s3cret"));
    let id = request.await.unwrap().clone.id;
    let ended = w.ended(&id).await;
    assert_eq!((ended.state, &ended.failure), (State::Done, &None));
    let folder = w.projects.join("web");
    assert!(folder.join("base.txt").exists());

    let wrong = w
        .clones
        .start_through(w.ask("no"), Arc::new(cfg()), through("X-Relay: wrong"));
    let id = wrong.await.unwrap().clone.id;
    let refused = w.ended(&id).await.failure.unwrap();
    assert_eq!(refused.reason, Reason::NotFound);

    let told = format!("{:?}", w.clones.0.feed.told.lock().unwrap());
    for (what, text) in [("told", told), ("notes", notes(&w))] {
        assert!(
            !text.contains("s3cret") && !text.contains("127.0.0.1"),
            "{what}"
        );
    }
    for file in walkdir::WalkDir::new(&folder).into_iter().flatten() {
        let text = fs::read(file.path()).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let clean = !text.contains("s3cret") && !text.contains("127.0.0.1");
        assert!(clean, "{}", file.path().display());
    }
}

/// Neither to begin with, nor by a rule of the person's, nor on another try.
#[tokio::test]
async fn a_clone_goes_to_no_host_that_is_not_named() {
    let w = world();
    let only = |host: &str| {
        let mut cfg = cfg();
        cfg.repositories.hosts = vec![host.into()];
        Arc::new(cfg)
    };
    let refused = w.clones.start(w.ask("web"), only("github.com")).await;
    let refused = refused.unwrap_err();
    assert_eq!(refused.code, "S210");
    assert!(refused.message.contains("git.test"), "{}", refused.message);

    let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = elsewhere.local_addr().unwrap().port();
    w.person(&format!(
        "[url \"https://127.0.0.1:{port}/hunter2/\"]\n\tinsteadOf = https://git.test/\n"
    ));
    let started = w.clones.start(w.ask("web"), only("git.test")).await;
    let id = started.unwrap().clone.id;
    let why = w.ended(&id).await.failure.unwrap();
    assert_eq!(why.reason, Reason::AddressRefused);
    assert!(
        why.message.contains("repositories.hosts"),
        "{}",
        why.message
    );
    assert!(!why.message.contains("hunter2"), "{}", why.message);
    assert!(w.in_projects().is_empty());
    // Not one byte: nobody even knocked there.
    elsewhere.set_nonblocking(true).unwrap();
    let knocked = elsewhere.accept().unwrap_err();
    assert_eq!(knocked.kind(), std::io::ErrorKind::WouldBlock);

    let again = w.clones.retry(&id, only("github.com"), None).await;
    assert_eq!(again.unwrap_err().code, "S210");
}

/// `http` is open for the relay only.
#[tokio::test]
async fn a_relay_that_leads_elsewhere_is_not_followed() {
    let w = world();
    let (asked, was_asked) = std::sync::mpsc::channel();
    let elsewhere = serve(move |_| {
        let _ = asked.send(());
        Some(response("404 Not Found", "", b""))
    });
    let relay = serve(move |_| {
        let to = format!("Location: {elsewhere}/x\r\n");
        Some(response("302 Found", &to, b""))
    });
    let through = Through::relay(&format!("{relay}/r/web"), "X-Relay: s3cret");
    let started = w
        .clones
        .start_through(w.ask("web"), Arc::new(cfg()), through);
    let id = started.await.unwrap().clone.id;
    assert_eq!(w.ended(&id).await.state, State::Failed);
    assert!(was_asked.try_recv().is_err());
}

#[tokio::test]
async fn a_folder_that_is_taken_is_refused_before_anything_is_fetched() {
    let w = world();
    let refused = async |request: CloneRequest, cfg: ShellConfig| {
        let started = w.clones.start_through(request, Arc::new(cfg), w.near());
        started.await.unwrap_err().code
    };
    write(&w.projects.join("full/theirs.txt"), "theirs");
    assert_eq!(refused(w.ask("full"), cfg()).await, "S213");
    let id = w.start("web").await;
    assert_eq!(w.ended(&id).await.state, State::Done);
    // It is this repository already, however its address is written.
    let mut same = w.ask("web");
    same.url = "ssh://git@git.test:2222/acme/web.git".into();
    assert_eq!(refused(same, cfg()).await, "S228");
    let mut other = w.ask("web");
    other.url = "https://git.test/acme/other".into();
    assert_eq!(refused(other, cfg()).await, "S213");

    assert_eq!(refused(w.ask("none/web"), cfg()).await, "S211");
    let mut relative = w.ask("web");
    relative.path = "web".into();
    assert_eq!(refused(relative, cfg()).await, "S210");
    let mut jailed = cfg();
    jailed.fs.host_roots = vec![w.projects.clone()];
    let mut outside = w.ask("web");
    outside.path = w.top.join("web").to_string_lossy().into_owned();
    assert_eq!(refused(outside, jailed.clone()).await, "S215");
    #[cfg(unix)]
    {
        // Neither the folder nor its parent leads out through a link.
        std::os::unix::fs::symlink(&w.top, w.projects.join("link")).unwrap();
        assert_eq!(refused(w.ask("link"), cfg()).await, "S213");
        assert_eq!(refused(w.ask("link/web"), jailed).await, "S215");
        assert!(!w.top.join("web").exists());
    }

    // An empty one is fine.
    fs::create_dir(w.projects.join("empty")).unwrap();
    let id = w.start("empty").await;
    assert_eq!(w.ended(&id).await.state, State::Done);
}

#[tokio::test]
async fn two_clicks_make_one_clone() {
    let w = world();
    let ask = |url: &str| {
        let mut request = w.ask("web");
        (request.key, request.url) = (Some("a click".into()), url.into());
        w.clones.start_through(request, Arc::new(cfg()), w.near())
    };
    let (a, b) = tokio::join!(ask(URL), ask(URL));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.clone.id, b.clone.id);
    assert!(a.created != b.created);
    assert_eq!(w.ended(&a.clone.id).await.state, State::Done);
    // Also when its folder is there by now.
    let late = ask(URL).await.unwrap();
    assert_eq!((late.created, late.clone.state), (false, State::Done));
    let other = ask("https://git.test/acme/other").await.unwrap_err();
    assert_eq!(other.code, "S210");

    // Without a key the folder decides.
    let first = w.ask("two");
    let second = w.ask("two");
    let first = w.clones.start_through(first, Arc::new(cfg()), silent());
    let id = first.await.unwrap().clone.id;
    let second = w.clones.start_through(second, Arc::new(cfg()), w.near());
    assert_eq!(second.await.unwrap_err().code, "S213");
    w.clones.stop(&id).await.unwrap();
}

#[tokio::test]
async fn an_empty_repository_becomes_a_folder_too() {
    let w = world();
    let none = w.top.join("none");
    fs::create_dir(&none).unwrap();
    sh(&none, &["init", "-q", "-b", "trunk"]);
    let started = w
        .clones
        .start_through(w.ask("none"), Arc::new(cfg()), folder(&none));
    let ended = w.ended(&started.await.unwrap().clone.id).await;
    assert_eq!((ended.state, &ended.failure), (State::Done, &None));
    let found = ended.found.unwrap();
    assert_eq!((found.empty, found.submodule_count), (true, 0));
    assert!(w.projects.join("none/.git").exists());
}

/// Without its older files even the ones of now come with the checkout. It
/// asks the real address, and has nothing any more of the way git was let in
/// for the first step.
#[tokio::test]
async fn the_files_are_written_without_the_way_in() {
    let w = world();
    sh(&w.source, &["config", "uploadpack.allowFilter", "true"]);
    let source = w.source.display();
    w.person(&format!("[url \"file://{source}\"]\n\tinsteadOf = {URL}\n"));
    let mut request = w.ask("part");
    request.older_files_later = true;
    let started = w.clones.start_through(request, Arc::new(cfg()), w.near());
    let id = started.await.unwrap().clone.id;
    let ended = w.ended(&id).await;
    let reason = ended.failure.map(|failure| failure.reason);
    assert_eq!(reason, Some(Reason::AddressRefused));
    let told = w.clones.0.feed.told.lock().unwrap().clone();
    assert!(
        told.iter()
            .any(|status| status.stage == Some(Stage::Connecting))
    );
    assert_eq!(w.in_projects(), Vec::<String>::new());
}
