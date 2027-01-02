use super::*;
use tokio::sync::mpsc::UnboundedSender;

fn files() -> Vec<FoundFile> {
    vec![
        FoundFile::unanswered(CLAUDE, "a".into()),
        FoundFile::unanswered(CODEX, "b".into()),
    ]
}

fn server(name: &str) -> Event {
    Event::Server(FoundServer {
        name: name.into(),
        places: vec![],
        entry: Map::new(),
        target: String::new(),
        needs: vec![],
        left_out: vec![],
        notes: vec![],
        skipped: None,
    })
}

/// The first file answered, a project did not, and two more were to come.
fn stuck_in_a_project(tx: &UnboundedSender<Event>) {
    let project = FoundFile::unanswered(CLAUDE, "c".into());
    for event in [
        Event::Projects(4),
        server("first"),
        Event::Done(0, Some(FileState::Read)),
        Event::Done(1, Some(FileState::Absent)),
        Event::Gone,
        Event::Project(project),
        server("second"),
    ] {
        tx.send(event).unwrap();
    }
}

fn states(found: &FoundServers) -> Vec<FileState> {
    found.files.iter().map(|f| f.state).collect()
}

#[tokio::test(start_paused = true)]
async fn what_was_found_before_the_deadline_arrives() {
    let (tx, rx) = unbounded_channel();
    stuck_in_a_project(&tx);
    let started = Instant::now();
    let found = collect(files(), rx, started + LIMIT).await;
    assert!(started.elapsed() >= LIMIT);
    let names: Vec<_> = found.servers.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["first", "second"]);
    assert_eq!(
        states(&found),
        [FileState::Read, FileState::Absent, FileState::TimedOut]
    );
    assert_eq!(found.projects_skipped, 2);
    assert!(tx.is_closed(), "a search that goes on is told to stop");
}

#[tokio::test(start_paused = true)]
async fn a_search_that_breaks_off_took_no_time() {
    let (tx, rx) = unbounded_channel();
    stuck_in_a_project(&tx);
    drop(tx);
    let started = Instant::now();
    let found = collect(files(), rx, started + LIMIT).await;
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(states(&found)[2], FileState::Unreadable);
}
