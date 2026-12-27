use super::*;
use tempfile::{TempDir, tempdir};

const SVG: &[u8] = b"<svg><path/></svg>";

/// A PNG as far as anybody looks here; another `mark` is another picture.
fn png(mark: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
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
    find_icon(&text(folder.path()), &ShellConfig::default(), soon())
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
    handle_icon(req, Arc::new(ShellConfig::default()), cache.clone()).await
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
    assert!(find_icon(&app, &ShellConfig::default(), soon()).is_none());

    let outside = text(&parent.path().join("secret.png")).replace('/', "%2F");
    // Two slashes in front, so one is left when the page's own is taken off.
    let page = format!("<link rel=icon href=\"%2F{outside}\">");
    put(&parent, "app/index.html", page.as_bytes());
    assert!(find_icon(&app, &ShellConfig::default(), soon()).is_none());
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
    assert!(find_icon(&path, &cfg, soon()).is_some());
    for none in ["", ".", "src", &format!("{path}/no-such")] {
        assert!(find_icon(none, &cfg, soon()).is_none(), "{none}");
    }
    cfg.fs.denylist_paths = vec![folder.path().join("favicon.png")];
    assert!(find_icon(&path, &cfg, soon()).is_none());
    cfg.fs.denylist_paths = vec![folder.path().to_path_buf()];
    assert!(find_icon(&path, &cfg, soon()).is_none());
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
    assert_eq!(cache.lock().len(), MAX_KEPT);
    assert!(cache.kept("/0", now).is_none());
    assert!(cache.kept("/1", now).is_some());
}

#[test]
fn a_search_ends_when_its_time_is_over() {
    let folder = tempdir().unwrap();
    put(&folder, "favicon.png", &png(1));
    let path = text(folder.path());
    assert!(find_icon(&path, &ShellConfig::default(), Instant::now()).is_none());
}

/// The only thread for files is held, as a drive that doesn't answer holds it.
#[test]
fn a_folder_that_does_not_answer_is_left_behind() {
    let folder = tempdir().unwrap();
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
        let answer = tokio::time::timeout(FOLDER_LIMIT * 5, ask(&cache, &[&folder], None)).await;
        drop(release);
        assert_eq!(answer.unwrap(), WorkspaceIconResponse::default());
        holder.await.unwrap();
    });
}
