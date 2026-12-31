use super::super::project_folder::{open_itself, plain_steps};
use super::*;
use std::path::Path;
use tempfile::{TempDir, tempdir};

const SVG: &[u8] = b"<svg><path/></svg>";

/// A PNG as far as anybody looks here; another `mark` is another picture.
fn png(mark: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01".to_vec();
    bytes.push(mark);
    bytes.extend(b"restsum \0\0\0\x01IDAT.sum \0\0\0\0IENDsum ");
    bytes
}

fn put(folder: &TempDir, name: &str, bytes: &[u8]) {
    let path = folder.path().join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn find(folder: &TempDir) -> Option<Icon> {
    in_time(&text(folder.path()), &ShellConfig::default())
}

fn in_time(folder: &str, cfg: &ShellConfig) -> Option<Icon> {
    find_icon(folder, cfg, soon()).unwrap()
}

/// The icon's path as it is called inside the project.
fn found(folder: &TempDir) -> Option<String> {
    let root = std::fs::canonicalize(folder.path()).unwrap();
    let icon = find(folder)?;
    let path = Path::new(&icon.path).strip_prefix(root).unwrap();
    Some(text(path))
}

async fn ask(
    cache: &Arc<IconCache>,
    folders: &[&TempDir],
    version: Option<&str>,
) -> WorkspaceIconResponse {
    let req = WorkspaceIconRequest {
        folders: folders.iter().map(|folder| text(folder.path())).collect(),
        version: version.map(str::to_string),
    };
    let cfg = Arc::new(ShellConfig::default());
    handle_icon(req, cfg, cache.clone()).await.unwrap()
}

#[test]
fn a_usual_name_comes_before_a_link_and_static_comes_last() {
    let folder = tempdir().unwrap();
    assert_eq!(found(&folder), None);
    put(&folder, "static/favicon.png", &png(1));
    assert_eq!(found(&folder).unwrap(), "static/favicon.png");
    put(&folder, "brand/mark.svg", SVG);
    put(
        &folder,
        "index.html",
        b"<link rel=icon href=/brand/mark.svg>",
    );
    assert_eq!(found(&folder).unwrap(), "brand/mark.svg");
    put(&folder, "assets/logo.png", &png(1));
    assert_eq!(found(&folder).unwrap(), "assets/logo.png");
    put(&folder, "public/favicon.ico", &png(1));
    assert_eq!(found(&folder).unwrap(), "public/favicon.ico");
}

#[test]
fn the_projects_own_file_comes_first() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.png", &png(1));
    put(&folder, "brand/mark.svg", SVG);
    put(&folder, "brand/mark-dark.svg", b"<svg><g/></svg>");
    put(&folder, "brand/old.png", &png(2));
    put(&folder, "t3.json", br#"{"iconPath": "brand/old.png"}"#);
    assert_eq!(found(&folder).unwrap(), "brand/old.png");
    let ours = |text: &str| put(&folder, "iii.project.json", text.as_bytes());
    ours(r#"{"icon": "./brand/mark.svg"}"#);
    assert_eq!(found(&folder).unwrap(), "brand/mark.svg");
    assert!(find(&folder).unwrap().dark.is_some());

    // One that doesn't count leaves the usual places, not another file.
    for text in [
        r#"{"icon": "brand/none.png"}"#,
        r#"{"icon": "iii.project.json"}"#,
        r#"{"icon": "https://example.com/a.png"}"#,
        r#"{"icon": "../a.png"}"#,
        r#"{"name": "Acme"}"#,
        "{",
    ] {
        ours(text);
        assert_eq!(found(&folder).unwrap(), "favicon.png", "{text}");
    }
}

#[test]
fn what_is_no_icon_is_passed_over() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.svg", b"<svg><script/></svg>");
    put(&folder, "favicon.ico", b"a PNG by its name only");
    let mut large = png(1);
    large.resize(MAX_ICON_BYTES as usize + 1, 0);
    put(&folder, "favicon.png", &large);
    std::fs::create_dir_all(folder.path().join("public/favicon.svg")).unwrap();
    assert_eq!(found(&folder), None);

    // The largest that counts, and called something else than it is.
    large.truncate(MAX_ICON_BYTES as usize);
    put(&folder, "public/favicon.ico", &large);
    let icon = find(&folder).unwrap();
    assert!(icon.path.ends_with("favicon.ico"), "{}", icon.path);
    assert!(icon.data.starts_with("data:image/png;base64,iVBORw0KGgo"));
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_project_and_a_pipe_are_not_read() {
    use std::os::unix::fs::symlink;
    let (folder, outside) = (tempdir().unwrap(), tempdir().unwrap());
    put(&outside, "logo.png", &png(1));
    symlink(
        outside.path().join("logo.png"),
        folder.path().join("favicon.png"),
    )
    .unwrap();
    symlink(outside.path(), folder.path().join("assets")).unwrap();
    symlink("/dev/zero", folder.path().join("favicon.svg")).unwrap();
    let pipe = text(&folder.path().join("favicon.ico"));
    let pipe = std::ffi::CString::new(pipe).unwrap();
    // SAFETY: `pipe` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    assert_eq!(found(&folder), None);

    put(&folder, "brand/logo.png", &png(1));
    std::fs::create_dir(folder.path().join("app")).unwrap();
    symlink("../brand/logo.png", folder.path().join("app/icon.png")).unwrap();
    assert_eq!(found(&folder).unwrap(), "brand/logo.png");
}

#[test]
fn a_link_in_a_page_leads_to_files_of_the_project_only() {
    let parent = tempdir().unwrap();
    put(&parent, "secret.png", &png(1));
    put(
        &parent,
        "app/index.html",
        b"<link rel=icon href=../secret.png>",
    );
    let app = text(&parent.path().join("app"));
    assert!(in_time(&app, &ShellConfig::default()).is_none());

    let outside = text(&parent.path().join("secret.png")).replace('/', "%2F");
    // Two slashes in front, so one is left when the page's own is taken off.
    let page = format!("<link rel=icon href=\"%2F{outside}\">");
    put(&parent, "app/index.html", page.as_bytes());
    assert!(in_time(&app, &ShellConfig::default()).is_none());
}

#[test]
fn reads_the_links_a_browser_reads() {
    for (html, links) in [
        (r#"<link rel="icon" href="/a.svg">"#, vec!["/a.svg"]),
        (
            "<LINK HREF='a.svg?v=2#x' type=image/svg+xml REL='shortcut Icon' />",
            vec!["a.svg"],
        ),
        (
            "<link\n rel=icon\n href=a%20b.png><link rel=icon href=c.png>",
            vec!["a b.png", "c.png"],
        ),
        ("<link rel=icon href=100%.png>", vec!["100%.png"]),
        ("<link rel=icon href=a.png href=b.png>", vec!["a.png"]),
        ("<!-- <link rel=icon href=a.png> -->", vec![]),
        ("<!-- <link rel=icon href=a.png>", vec![]),
        ("<link rel=apple-touch-icon href=a.png>", vec![]),
        ("<link rel=stylesheet href=icon.css>", vec![]),
        ("<link rel=icon>", vec![]),
        ("<link rel=icon href=https://example.com/a.png>", vec![]),
        ("<link rel=icon href=//example.com/a.png>", vec![]),
        ("<link rel=icon href=' HTTPS://example.com/a.png'>", vec![]),
        ("<link rel=icon href='data:image/png;base64,AAAA'>", vec![]),
    ] {
        assert_eq!(icon_links(html), links, "{html}");
    }
    assert_eq!(files_of("/a.svg", "index.html"), ["public/a.svg", "a.svg"]);
    assert_eq!(
        files_of("/a.svg", "web/index.html"),
        ["public/a.svg", "a.svg", "web/public/a.svg", "web/a.svg"]
    );
    assert_eq!(
        files_of("a.svg", "src/index.html"),
        ["public/a.svg", "a.svg", "src/a.svg", "src/public/a.svg"]
    );
}

#[tokio::test]
async fn the_first_folder_with_an_icon_wins() {
    let folders = [tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap()];
    let [none, first, second] = &folders;
    put(first, "static/favicon.png", &png(1));
    put(second, "favicon.png", &png(2));
    let cache = Arc::new(IconCache::default());

    let answer = ask(&cache, &[none, first, second], None).await;
    assert!(answer.path.unwrap().ends_with("static/favicon.png"));

    let nothing = WorkspaceIconResponse::default();
    assert_eq!(ask(&cache, &[none], None).await, nothing);
    assert_eq!(ask(&cache, &[], None).await, nothing);
}

#[tokio::test]
async fn a_known_version_is_answered_without_its_picture() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.png", &png(1));
    let cache = Arc::new(IconCache::default());
    let first = ask(&cache, &[&folder], Some("of-before")).await;
    let version = first.version.clone().unwrap();
    assert!(first.data.is_some());

    let same = ask(&cache, &[&folder], Some(&version)).await;
    assert_eq!(same.data, None);
    assert_eq!((same.version, same.path), (first.version, first.path));

    put(&folder, "favicon.png", &png(2));
    let changed = ask(&Arc::default(), &[&folder], Some(&version)).await;
    assert!(changed.data.is_some());
    assert_ne!(changed.version.unwrap(), version);
}

#[test]
fn a_folder_that_is_none_or_denied_has_no_icon() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.png", &png(1));
    let path = text(folder.path());
    let mut cfg = ShellConfig::default();
    assert!(in_time(&path, &cfg).is_some());
    for none in ["", ".", "src", &format!("{path}/no-such")] {
        assert!(in_time(none, &cfg).is_none(), "{none}");
    }
    cfg.fs.denylist_paths = vec![folder.path().join("favicon.png")];
    assert!(in_time(&path, &cfg).is_none());
    cfg.fs.denylist_paths = vec![folder.path().to_path_buf()];
    assert!(in_time(&path, &cfg).is_none());
}

#[tokio::test]
async fn an_answer_is_kept_for_a_while() {
    let folder = tempdir().unwrap();
    let cache = Arc::new(IconCache::default());
    assert_eq!(ask(&cache, &[&folder], None).await.path, None);
    put(&folder, "favicon.png", &png(1));
    assert_eq!(ask(&cache, &[&folder], None).await.path, None);

    let now = Instant::now();
    let icon = find(&folder).map(Arc::new);
    let second = Duration::from_secs(1);
    let mut cfg = ShellConfig::default();
    cache.keep("with".into(), icon, &cfg, now);
    cache.keep("without".into(), None, &cfg, now);
    let kept = |folder: &str, after: Duration| cache.kept(folder, &cfg, now + after);
    assert!(kept("with", KEPT - second).unwrap().is_some());
    assert!(kept("with", KEPT).is_none());
    assert!(kept("without", KEPT_WITHOUT - second).unwrap().is_none());
    assert!(kept("without", KEPT_WITHOUT).is_none());
    cfg.fs.denylist_paths = vec!["/other".into()];
    assert!(cache.kept("with", &cfg, now).is_none());
}

#[tokio::test]
async fn an_icon_that_is_denied_later_makes_room_for_the_next() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.png", &png(1));
    put(&folder, "public/favicon.png", &png(2));
    let cache = Arc::new(IconCache::default());
    let first = ask(&cache, &[&folder], None).await;
    assert!(!first.path.unwrap().ends_with("public/favicon.png"));

    let mut cfg = ShellConfig::default();
    cfg.fs.denylist_paths = vec![folder.path().join("favicon.png")];
    let req = WorkspaceIconRequest {
        folders: vec![text(folder.path())],
        version: None,
    };
    let next = handle_icon(req, Arc::new(cfg), cache).await.unwrap();
    assert!(next.path.unwrap().ends_with("public/favicon.png"));
}

/// It would be kept for a minute, and take the picture away that was there.
#[test]
fn a_disk_that_gives_up_late_says_nothing_of_the_folder() {
    let (gone, cfg) = ("/nowhere/at/all", ShellConfig::default());
    assert!(matches!(find_icon(gone, &cfg, soon()), Ok(None)));
    let late = Instant::now() - Duration::from_millis(1);
    assert!(matches!(find_icon(gone, &cfg, late), Err(Slow)));
}

#[tokio::test(start_paused = true)]
async fn no_search_waits_longer_than_whoever_asked() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.png", &png(1));
    let cache = Arc::new(IconCache::default());
    // Every place is held by a disk that doesn't answer.
    let held = cache.places.clone().acquire_many_owned(MAX_SEARCHES as u32);
    let held = held.await.unwrap();
    let ask_once = || {
        let req = WorkspaceIconRequest {
            folders: vec![text(folder.path())],
            version: None,
        };
        handle_icon(req, Arc::new(ShellConfig::default()), cache.clone())
    };
    assert_eq!(ask_once().await, Err(Slow));
    tokio::time::sleep(2 * FOLDER_LIMIT).await;
    assert!(lock(&cache.searched).is_empty());
    drop(held);
    tokio::time::resume();
    assert!(ask_once().await.unwrap().path.is_some());
}

/// As when somebody puts a link in a file's place after it was looked at.
#[test]
fn a_link_that_came_meanwhile_is_not_followed() {
    let (folder, outside) = (tempdir().unwrap(), tempdir().unwrap());
    put(&outside, "secret.png", &png(1));
    put(&folder, "favicon.png", &png(2));
    let is_a_file = |path: &Path| {
        let opened = open_itself(path).and_then(|file| file.metadata());
        opened.is_ok_and(|opened| opened.is_file())
    };
    let icon = folder.path().join("favicon.png");
    assert!(is_a_file(&icon));
    std::fs::remove_file(&icon).unwrap();
    let secret = outside.path().join("secret.png");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&secret, &icon).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&secret, &icon).unwrap();
    assert!(std::fs::metadata(&icon).unwrap().is_file());
    assert!(!is_a_file(&icon));
}

#[test]
fn a_picture_that_is_none_makes_room_for_the_next() {
    let folder = tempdir().unwrap();
    put(
        &folder,
        "favicon.png",
        b"\xff\xd8\xff\xc0\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0\xff\xda\xff\xd9",
    );
    put(&folder, "public/favicon.png", &png(1));
    assert_eq!(found(&folder).unwrap(), "public/favicon.png");
}

/// The way there can change between the look and the opening.
#[cfg(unix)]
#[test]
fn what_was_opened_has_to_lie_in_the_project() {
    let (folder, other) = (tempdir().unwrap(), tempdir().unwrap());
    put(&folder, "brand/logo.png", &png(1));
    put(&other, "logo.png", &png(2));
    let root = std::fs::canonicalize(folder.path()).unwrap();
    let cfg = ShellConfig::default();
    let project = Project {
        root: root.clone(),
        cfg: &cfg,
        deadline: soon(),
    };
    let path = root.join("brand/logo.png");
    let of = |file: &Path| std::fs::File::open(file).unwrap().metadata().unwrap();
    let outside = of(&other.path().join("logo.png"));
    assert!(project.may_be(&path, &of(&path)));
    assert!(!project.may_be(&path, &outside));
    std::fs::rename(root.join("brand"), root.join("old")).unwrap();
    std::os::unix::fs::symlink(other.path(), root.join("brand")).unwrap();
    assert!(!project.may_be(&path, &outside));
}

#[test]
fn only_so_many_answers_are_kept() {
    let (cache, cfg) = (IconCache::default(), ShellConfig::default());
    let start = Instant::now();
    for index in 0..=MAX_KEPT {
        let now = start + Duration::from_millis(index as u64);
        cache.keep(format!("/{index}"), None, &cfg, now);
    }
    let now = start + Duration::from_secs(1);
    assert_eq!(lock(&cache.folders).len(), MAX_KEPT);
    assert!(cache.kept("/0", &cfg, now).is_none());
    assert!(cache.kept("/1", &cfg, now).is_some());
}

#[test]
fn a_name_that_leads_elsewhere_is_never_looked_at() {
    for (name, steps) in [
        ("a/b.png", Some(vec!["a", "b.png"])),
        ("./a//b.png", Some(vec!["a", "b.png"])),
        ("a/../b.png", Some(vec!["a", "..", "b.png"])),
        ("/net/host/a.png", None),
        ("//host/a.png", None),
        ("\\\\host\\share\\a.png", None),
        ("C:/a.png", None),
        ("a.png:stream", None),
        ("a\0.png", None),
    ] {
        let steps = steps.map(|steps| steps.into_iter().map(str::to_string).collect::<Vec<_>>());
        assert_eq!(plain_steps(name), steps, "{name}");
    }
    let page =
        r#"<link rel=icon href="\\host\share\a.png"><link rel=icon href="/%2Fnet/host/a.png">"#;
    let ways: Vec<_> = icon_links(page)
        .iter()
        .flat_map(|link| files_of(link, "index.html"))
        .filter_map(|name| plain_steps(&name))
        .collect();
    // What is left lies in the project: `public/`, then the name.
    assert!(ways.iter().all(|steps| steps[0] == "public"), "{ways:?}");
}

#[cfg(unix)]
#[test]
fn links_are_followed_as_long_as_they_stay_inside() {
    use std::os::unix::fs::symlink;
    let folder = tempdir().unwrap();
    let root = std::fs::canonicalize(folder.path()).unwrap();
    put(&folder, "brand/dark/logo.png", &png(1));
    let link = |to: &Path, name: &str| symlink(to, root.join(name)).unwrap();
    link(Path::new("brand"), "assets");
    link(&root.join("brand/dark"), "whole");
    link(Path::new("whole/../dark/logo.png"), "favicon.png");
    let cfg = ShellConfig::default();
    let project = Project {
        root: root.clone(),
        cfg: &cfg,
        deadline: soon(),
    };
    let real = Some(root.join("brand/dark/logo.png"));
    for name in ["assets/dark/logo.png", "whole/logo.png", "favicon.png"] {
        assert_eq!(project.inside(name), real, "{name}");
    }
    link(Path::new("../../etc"), "up");
    link(Path::new("/net/host"), "away");
    link(Path::new("round"), "round");
    for name in ["up/a.png", "away/a.png", "round", "..", "brand/../../a.png"] {
        assert_eq!(project.inside(name), None, "{name}");
    }
}

#[test]
fn a_search_ends_when_its_time_is_over() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.png", &png(1));
    let path = text(folder.path());
    let answer = find_icon(&path, &ShellConfig::default(), Instant::now());
    assert_eq!(answer.err(), Some(Slow), "it doesn't say there is none");
}

fn asked(
    cache: &Arc<IconCache>,
    folder: &TempDir,
) -> impl Future<Output = Result<WorkspaceIconResponse, Slow>> {
    let req = WorkspaceIconRequest {
        folders: vec![text(folder.path())],
        version: None,
    };
    handle_icon(req, Arc::new(ShellConfig::default()), cache.clone())
}

/// All places are taken, as by folders on a drive that doesn't answer.
#[tokio::test]
async fn a_folder_that_does_not_answer_is_left_behind() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.png", &png(1));
    let cache = Arc::new(IconCache::default());
    let all = cache.places.clone();
    let all = all.acquire_many_owned(MAX_SEARCHES as u32).await.unwrap();
    // Asked for by two, and once more.
    let (one, two) = tokio::join!(asked(&cache, &folder), asked(&cache, &folder));
    assert_eq!((one, two), (Err(Slow), Err(Slow)));
    assert_eq!(asked(&cache, &folder).await, Err(Slow));

    drop(all);
    // The search that was late has an answer for the next who asks.
    let answer = asked(&cache, &folder).await.unwrap();
    assert!(answer.path.unwrap().ends_with("favicon.png"));
}

#[tokio::test]
async fn a_search_that_breaks_off_leaves_room_for_the_next() {
    let cache = Arc::new(IconCache::default());
    lock(&cache.searched).insert("/a".into());
    let mut ended = cache.ended.subscribe();
    let search = Search {
        cache: cache.clone(),
        folder: "/a".into(),
        _place: cache.places.clone().acquire_owned().await.unwrap(),
    };
    let thread = std::thread::spawn(move || {
        let _search = search;
        panic!("on purpose");
    });
    assert!(thread.join().is_err());
    assert!(ended.has_changed().unwrap());
    ended.mark_unchanged();
    assert!(lock(&cache.searched).is_empty());
    assert_eq!(cache.places.available_permits(), MAX_SEARCHES);
}
