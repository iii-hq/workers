use super::*;
use tempfile::{TempDir, tempdir};

const SVG: &[u8] = b"<svg><path/></svg>";

/// A PNG as far as anybody looks here; another `mark` is another picture.
fn png(mark: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0".to_vec();
    bytes.push(mark);
    bytes.extend(b"IEND");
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
        ["public/a.svg", "a.svg", "web/public/a.svg"]
    );
    assert_eq!(
        files_of("a.svg", "src/index.html"),
        ["public/a.svg", "a.svg", "src/a.svg"]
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
    cache.keep("with".into(), icon, now);
    cache.keep("without".into(), None, now);
    assert!(cache.kept("with", now + KEPT - second).unwrap().is_some());
    assert!(cache.kept("with", now + KEPT).is_none());
    assert!(
        cache
            .kept("without", now + KEPT_WITHOUT - second)
            .unwrap()
            .is_none()
    );
    assert!(cache.kept("without", now + KEPT_WITHOUT).is_none());
}

#[test]
fn only_so_many_answers_are_kept() {
    let cache = IconCache::default();
    let start = Instant::now();
    for index in 0..=MAX_KEPT {
        let now = start + Duration::from_millis(index as u64);
        cache.keep(format!("/{index}"), None, now);
    }
    let now = start + Duration::from_secs(1);
    assert_eq!(lock(&cache.folders).len(), MAX_KEPT);
    assert!(cache.kept("/0", now).is_none());
    assert!(cache.kept("/1", now).is_some());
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

/// The only thread for files is held, as a drive that doesn't answer holds it.
#[test]
fn a_folder_that_does_not_answer_is_left_behind() {
    let (folder, other) = (tempdir().unwrap(), tempdir().unwrap());
    put(&folder, "favicon.png", &png(1));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let holder = tokio::task::spawn_blocking(move || {
            let _ = held.recv();
        });
        let cache = Arc::new(IconCache::default());
        let asked = |folder: &TempDir| {
            let folders = vec![text(folder.path())];
            let req = WorkspaceIconRequest {
                folders,
                version: None,
            };
            handle_icon(req, Arc::new(ShellConfig::default()), cache.clone())
        };
        // Asked for by two, and once more: it is still one search.
        let (one, two) = tokio::join!(asked(&folder), asked(&folder));
        assert_eq!((one, two), (Err(Slow), Err(Slow)));
        assert_eq!(asked(&folder).await, Err(Slow));
        assert_eq!(lock(&cache.searched).len(), 1);
        assert_eq!(cache.places.available_permits(), MAX_SEARCHES - 1);

        drop(release);
        holder.await.unwrap();
        // The search that was late has an answer for the next who asks.
        let answer = asked(&folder).await.unwrap();
        assert!(answer.path.unwrap().ends_with("favicon.png"));
        assert_eq!(asked(&other).await, Ok(WorkspaceIconResponse::default()));
        assert!(lock(&cache.searched).is_empty());
    });
}
