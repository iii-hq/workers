use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::{TempDir, tempdir};

use super::*;

const SVG: &str = "<svg><path/></svg>";
const OURS: &str = "iii.project.json";

fn project(files: &[(&str, &str)]) -> TempDir {
    let folder = tempdir().unwrap();
    for (name, text) in files {
        put(&folder, name, text);
    }
    folder
}

fn put(folder: &TempDir, name: &str, text: &str) {
    let path = folder.path().join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Where a file lies once every link on the way to its folder is followed.
fn path_in(folder: &TempDir, name: &str) -> Option<String> {
    let root = std::fs::canonicalize(folder.path()).unwrap();
    Some(text(&root.join(name)))
}

fn request(folders: &[&TempDir]) -> ProjectFileRequest {
    let folders = folders.iter().map(|folder| text(folder.path()));
    ProjectFileRequest {
        folders: folders.collect(),
    }
}

async fn ask_with(denied: Vec<PathBuf>, folders: &[&TempDir]) -> ProjectFileResponse {
    let mut cfg = ShellConfig::default();
    cfg.fs.denylist_paths = denied;
    let answer = handle_project_file(request(folders), Arc::new(cfg), Arc::default());
    answer.await.unwrap()
}

async fn ask(folders: &[&TempDir]) -> ProjectFileResponse {
    ask_with(Vec::new(), folders).await
}

fn ignored(answer: &ProjectFileResponse) -> Vec<&str> {
    let ignored = answer.ignored.iter();
    ignored.map(|one| one.field.as_str()).collect()
}

#[tokio::test]
async fn a_project_without_a_file_says_nothing() {
    let nothing = ProjectFileResponse::default();
    assert_eq!(ask(&[]).await, nothing);
    assert_eq!(ask(&[&project(&[("a.txt", "")])]).await, nothing);
    let missing = ProjectFileRequest {
        folders: vec!["".into(), "src".into(), "/no/such/folder".into()],
    };
    let answer = handle_project_file(missing, Arc::default(), Arc::default());
    assert_eq!(answer.await, Ok(nothing));
}

#[tokio::test]
async fn a_file_gives_name_colour_and_icon() {
    let says = r#"{"name": "Acme Web", "color": "teal", "icon": "brand/mark.svg"}"#;
    let folder = project(&[(OURS, says), ("brand/mark.svg", SVG)]);
    let answer = ask(&[&folder]).await;
    let expected = ProjectFileResponse {
        path: path_in(&folder, OURS),
        name: Some("Acme Web".into()),
        color: Some("teal".into()),
        icon: Some("brand/mark.svg".into()),
        ignored: Vec::new(),
        more_ignored: 0,
        error: None,
    };
    assert_eq!(answer, expected);
}

#[tokio::test]
async fn ours_wins_in_any_folder_and_then_the_first() {
    let none = project(&[]);
    let t3 = project(&[("t3.json", r#"{"iconPath": "a.svg"}"#), ("a.svg", SVG)]);
    let first = project(&[(OURS, r#"{"name": "First"}"#), ("t3.json", "{}")]);
    let second = project(&[(OURS, r#"{"name": "Second"}"#)]);
    let answer = ask(&[&none, &t3, &first, &second]).await;
    assert_eq!(answer.path, path_in(&first, OURS));
    assert_eq!(answer.name.as_deref(), Some("First"));

    let answer = ask(&[&none, &t3]).await;
    assert_eq!(answer.path, path_in(&t3, "t3.json"));
    assert_eq!(answer.icon.as_deref(), Some("a.svg"));
}

#[tokio::test]
async fn nothing_counts_in_a_broken_file() {
    let folder = project(&[
        (OURS, "{\n  \"name\": \"Acme\"\n  \"color\": \"teal\"\n}"),
        // Not asked instead: the first file is the one that has to be mended.
        ("t3.json", "{}"),
    ]);
    let answer = ask(&[&folder]).await;
    let error = answer.error.clone().unwrap();
    assert!(error.starts_with("line 3: "), "{error}");
    let expected = ProjectFileResponse {
        path: path_in(&folder, OURS),
        error: Some(error),
        ..ProjectFileResponse::default()
    };
    assert_eq!(answer, expected);
}

#[tokio::test]
async fn a_file_has_at_most_64_kb() {
    let mut says = r#"{"name": "Acme"}"#.to_string();
    says.push_str(&" ".repeat(64 * 1024 - says.len()));
    let folder = project(&[(OURS, says.as_str())]);
    assert_eq!(ask(&[&folder]).await.name.as_deref(), Some("Acme"));
    says.push(' ');
    put(&folder, OURS, &says);
    let answer = ask(&[&folder]).await;
    assert_eq!(answer.name, None);
    assert_eq!(answer.error.as_deref(), Some("larger than 64 KB"));
}

#[tokio::test]
async fn one_wrong_field_leaves_the_others() {
    let says = r#"{"name": "Acme", "color": "red", "permissions": "skip", "icon": "a.svg"}"#;
    let folder = project(&[(OURS, says), ("a.svg", "<svg><script/></svg>")]);
    let answer = ask(&[&folder]).await;
    assert_eq!(answer.name.as_deref(), Some("Acme"));
    assert_eq!((&answer.color, &answer.icon), (&None, &None));
    let mut left_out = ignored(&answer);
    left_out.sort();
    assert_eq!(left_out, ["color", "icon", "permissions"]);
    assert_eq!(answer.error, None);
}

#[tokio::test]
async fn the_known_fields_are_named_first_and_the_rest_counted() {
    let others = (0..30).map(|index| format!(r#""a{index}": 1, "#));
    let others: String = others.collect();
    let says = format!(r#"{{{others}"name": 7, "icon": "none.svg"}}"#);
    let answer = ask(&[&project(&[(OURS, says.as_str())])]).await;
    assert_eq!(ignored(&answer)[..2], ["icon", "name"]);
    assert_eq!((answer.ignored.len(), answer.more_ignored), (20, 12));
}

#[tokio::test]
async fn nothing_is_said_of_a_file_outside_or_a_denied_one() {
    let parent = project(&[
        ("secret.svg", SVG),
        ("app/denied.svg", SVG),
        ("app/none.txt", ""),
    ]);
    let mut reasons = Vec::new();
    for icon in ["../secret.svg", "denied.svg", "missing.svg", "none.txt"] {
        put(
            &parent,
            "app/iii.project.json",
            &format!(r#"{{"icon": "{icon}"}}"#),
        );
        let mut cfg = ShellConfig::default();
        cfg.fs.denylist_paths = vec![parent.path().join("app/denied.svg")];
        let req = ProjectFileRequest {
            folders: vec![text(&parent.path().join("app"))],
        };
        let answer = handle_project_file(req, Arc::new(cfg), Arc::default());
        let answer = answer.await.unwrap();
        assert_eq!(answer.icon, None, "{icon}");
        reasons.push(answer.ignored[0].reason.clone());
    }
    reasons.dedup();
    assert_eq!(reasons.len(), 1, "{reasons:?}");

    // The file itself, denied: as if there were none.
    let folder = project(&[(OURS, "{")]);
    let denied = vec![folder.path().join(OURS)];
    let answer = ask_with(denied, &[&folder]).await;
    assert_eq!(answer, ProjectFileResponse::default());
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_counts_as_long_as_it_stays_inside() {
    use std::os::unix::fs::symlink;
    let outside = project(&[("said.json", r#"{"name": "Outside"}"#)]);
    let folder = project(&[("conf/said.json", r#"{"name": "Inside"}"#)]);
    let file = folder.path().join(OURS);
    symlink(outside.path().join("said.json"), &file).unwrap();
    assert_eq!(ask(&[&folder]).await, ProjectFileResponse::default());
    std::fs::remove_file(&file).unwrap();
    symlink("conf/said.json", &file).unwrap();
    let answer = ask(&[&folder]).await;
    assert_eq!(answer.name.as_deref(), Some("Inside"));
    // By the name somebody looks for.
    assert_eq!(answer.path, path_in(&folder, OURS));
}

#[tokio::test]
async fn a_changed_file_is_read_again() {
    let folder = project(&[(OURS, r#"{"name": "Before"}"#)]);
    let files = Arc::new(ProjectFiles::default());
    let ask = || handle_project_file(request(&[&folder]), Arc::default(), files.clone());
    assert_eq!(ask().await.unwrap().name.as_deref(), Some("Before"));
    put(&folder, OURS, r#"{"name": "After"}"#);
    assert_eq!(ask().await.unwrap().name.as_deref(), Some("After"));
    assert!(files.reading().is_empty());
}

/// The answer never comes, as from a drive that is gone.
#[tokio::test]
async fn a_folder_that_does_not_answer_is_an_error_unless_another_has_one() {
    let (gone, folder) = (project(&[]), project(&[(OURS, r#"{"name": "Acme"}"#)]));
    let files = Arc::new(ProjectFiles::default());
    let (_never, coming) = watch::channel(None);
    files.reading().insert(text(gone.path()), coming);
    let ask =
        |folders: &[&TempDir]| handle_project_file(request(folders), Arc::default(), files.clone());
    assert_eq!(ask(&[&gone]).await, Err(Slow));
    let answer = ask(&[&gone, &folder]).await.unwrap();
    assert_eq!(answer.name.as_deref(), Some("Acme"));
    // Nobody started a second thread for it.
    assert_eq!(files.reading().len(), 1);
}

#[tokio::test]
async fn only_so_many_folders_are_read_at_once() {
    let folder = project(&[(OURS, "{}")]);
    let files = Arc::new(ProjectFiles::default());
    let (_never, coming) = watch::channel(None);
    for index in 0..MAX_READS {
        let gone = format!("/gone/{index}");
        files.reading().insert(gone, coming.clone());
    }
    let answer = handle_project_file(request(&[&folder]), Arc::default(), files);
    assert_eq!(answer.await, Err(Slow));
}

#[test]
fn a_file_that_comes_too_late_is_not_taken_for_none() {
    let folder = project(&[(OURS, "{}")]);
    let cfg = ShellConfig::default();
    let path = text(folder.path());
    assert_eq!(find(&path, &cfg, Instant::now()), Err(Slow));
    let soon = Instant::now() + Duration::from_secs(60);
    assert!(find(&path, &cfg, soon).unwrap().unwrap().is_ours);
}
