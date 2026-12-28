use std::sync::Mutex;

use tempfile::TempDir;

use super::*;

const P: usize = PIECE as usize;

/// A session-manager with one attachment.
struct Server {
    bytes: Vec<u8>,
    sha256: String,
    /// The offsets it was asked for.
    asked: Mutex<Vec<u64>>,
    dir: TempDir,
}

impl Server {
    fn with(size: usize) -> Server {
        let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        Server {
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            bytes,
            asked: Mutex::default(),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn answer(&self, offset: Option<usize>, length: usize) -> Value {
        let from = offset.unwrap_or(0).min(self.bytes.len());
        let to = (from + length).min(self.bytes.len());
        let mut answer = json!({
            "attachment": { "name": "clip.mov", "size": self.bytes.len(), "sha256": self.sha256 },
            "data": STANDARD.encode(&self.bytes[from..to]),
        });
        if let Some(offset) = offset {
            answer["offset"] = json!(offset);
        }
        answer
    }

    /// Downloads it, each answer as `reply(offset, how many asks came before)`
    /// changes it: `None` is what session-manager answers.
    async fn download(
        &self,
        reply: impl Fn(usize, usize) -> Option<Result<Value, String>>,
    ) -> Result<Saved, NotSaved> {
        let temp = || Ok(self.dir.path().join(".part"));
        download("s1", "a1", temp, &mut Limit::new(), |payload| {
            assert_eq!(payload["session_id"], "s1");
            assert_eq!(payload["attachment_id"], "a1");
            assert_eq!(payload["length"], PIECE);
            let offset = payload["offset"].as_u64().unwrap();
            let mut asked = self.asked.lock().unwrap();
            let answer = reply(offset as usize, asked.len())
                .unwrap_or_else(|| Ok(self.answer(Some(offset as usize), P)));
            asked.push(offset);
            async { answer }
        })
        .await
    }

    /// Downloads it, each answer coming after `takes`.
    async fn download_slowly(
        &self,
        takes: Duration,
        answer: impl Fn(usize) -> Value,
    ) -> Result<Saved, NotSaved> {
        let temp = || Ok(self.dir.path().join(".part"));
        download("s1", "a1", temp, &mut Limit::new(), |payload| {
            let answer = answer(payload["offset"].as_u64().unwrap() as usize);
            async move {
                tokio::time::sleep(takes).await;
                Ok::<_, String>(answer)
            }
        })
        .await
    }

    fn asked(&self) -> Vec<usize> {
        let asked = self.asked.lock().unwrap();
        asked.iter().map(|offset| *offset as usize).collect()
    }

    fn files(&self) -> Vec<String> {
        let files = std::fs::read_dir(self.dir.path()).unwrap().flatten();
        files
            .map(|f| f.file_name().into_string().unwrap())
            .collect()
    }
}

#[tokio::test]
async fn a_file_comes_in_as_few_pieces_as_it_takes() {
    for (size, asked) in [
        (0, vec![0]),
        (5, vec![0]),
        (P, vec![0]),
        (P + 1, vec![0, P]),
        (2 * P, vec![0, P]),
    ] {
        let server = Server::with(size);
        let saved = server.download(|_, _| None).await.unwrap();
        assert_eq!(server.asked(), asked, "{size} bytes");
        assert_eq!(saved.attachment["name"], "clip.mov");
        #[cfg(unix)]
        {
            let meta = std::fs::metadata(saved.path()).unwrap();
            let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
            assert_eq!(mode & 0o777, 0o600);
        }
        let file = server.dir.path().join("clip.mov");
        saved.rename(&file).unwrap();
        assert_eq!(server.files(), ["clip.mov"]);
        assert!(std::fs::read(file).unwrap() == server.bytes, "{size} bytes");
    }
}

#[tokio::test(start_paused = true)]
async fn a_piece_that_fails_is_asked_for_again() {
    let server = Server::with(P + 1);
    let saved = server
        .download(|_, before| (before == 1).then(|| Err("it restarts".into())))
        .await
        .unwrap();
    assert_eq!(server.asked(), [0, P, P]);
    assert!(std::fs::read(saved.path()).unwrap() == server.bytes);
}

#[tokio::test(start_paused = true)]
async fn a_piece_that_keeps_failing_leaves_nothing_behind() {
    let server = Server::with(P + 1);
    let failed = server
        .download(|offset, _| (offset == P).then(|| Err("it is away".into())))
        .await;
    assert_eq!(failed.unwrap_err(), NotSaved::Failed("it is away".into()));
    assert_eq!(server.asked(), [0, P, P, P]);
    assert!(server.files().is_empty());
}

#[tokio::test]
async fn an_attachment_deleted_halfway_is_not_asked_for_again() {
    let server = Server::with(P + 1);
    let gone = server
        .download(|offset, _| (offset == P).then_some(Ok(Value::Null)))
        .await;
    assert!(gone.is_err());
    assert_eq!(server.asked(), [0, P]);
    assert!(server.files().is_empty());
}

#[tokio::test]
async fn other_bytes_than_the_stored_ones_are_not_kept() {
    let mut server = Server::with(P + 1);
    server.sha256 = format!("{:x}", Sha256::digest(b"something else"));
    assert!(server.download(|_, _| None).await.is_err());
    assert!(server.files().is_empty());
}

#[tokio::test]
async fn a_short_piece_is_followed_by_the_bytes_after_it() {
    let server = Server::with(P + 1);
    let saved = server
        .download(|offset, _| Some(Ok(server.answer(Some(offset), 5_000_000))))
        .await
        .unwrap();
    assert_eq!(server.asked(), [0, 5_000_000]);
    assert!(std::fs::read(saved.path()).unwrap() == server.bytes);
}

#[tokio::test(start_paused = true)]
async fn a_piece_that_is_not_the_one_asked_for_is_refused() {
    let server = Server::with(P + 1);
    for wrong in [
        server.answer(Some(P), 0),
        server.answer(Some(0), P),
        // From an older session-manager that came back in the middle.
        server.answer(None, P + 1),
        json!({ "attachment": {}, "data": null, "offset": P }),
        json!({ "attachment": { "size": P + 1 }, "data": "AAAA", "offset": P }),
    ] {
        server.asked.lock().unwrap().clear();
        let refused = server
            .download(|offset, _| (offset == P).then(|| Ok(wrong.clone())))
            .await;
        assert!(refused.is_err());
        assert_eq!(server.asked(), [0, P, P, P]);
        assert!(server.files().is_empty());
    }
}

#[tokio::test]
async fn an_older_session_manager_answers_the_whole_file() {
    for size in [0, 5, 2 * P + 1] {
        let server = Server::with(size);
        let saved = server
            .download(|_, _| Some(Ok(server.answer(None, size))))
            .await
            .unwrap();
        assert_eq!(server.asked(), [0]);
        assert!(std::fs::read(saved.path()).unwrap() == server.bytes);
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_full_disk_is_said_as_such_and_leaves_nothing_behind() {
    let server = Server::with(P + 1);
    let path = server.dir.path().join(".part");
    let on_a_full_disk = || {
        let partial = Partial::create(path)?;
        // Every write to it fails as on a full disk.
        let file = File::options().write(true).open("/dev/full")?;
        Ok(Partial { file, ..partial })
    };
    let read = |offset| {
        let answer = server.answer(Some(offset as usize), P);
        async { Ok::<_, String>(answer) }
    };
    assert_eq!(
        fill(on_a_full_disk, &mut Limit::new(), read)
            .await
            .unwrap_err(),
        NotSaved::NoSpace
    );
    assert!(server.files().is_empty());
}

#[tokio::test]
async fn a_download_given_up_halfway_leaves_nothing_behind() {
    let server = Server::with(P + 1);
    let halfway = tokio::sync::Notify::new();
    let temp = || Ok(server.dir.path().join(".part"));
    let mut limit = Limit::new();
    let given_up = download("s1", "a1", temp, &mut limit, |payload| {
        let offset = payload["offset"].as_u64().unwrap() as usize;
        let (server, halfway) = (&server, &halfway);
        async move {
            if offset == P {
                assert_eq!(server.files(), [".part"]);
                halfway.notify_one();
                std::future::pending::<()>().await;
            }
            Ok::<_, String>(server.answer(Some(offset), P))
        }
    });
    tokio::select! {
        _ = given_up => panic!("it waits for the second piece"),
        _ = halfway.notified() => {}
    }
    assert!(server.files().is_empty());
}

/// `files` downloads one after the other, each answer after `takes`: how long
/// they took, and how many are there.
async fn in_turn(files: usize, size: usize, takes: Duration) -> (Duration, usize) {
    let server = Server::with(size);
    let (began, mut limit) = (Instant::now(), Limit::new());
    let mut there = Vec::new();
    for n in 0..files {
        let temp = || Ok(server.dir.path().join(n.to_string()));
        let saved = download("s1", "a1", temp, &mut limit, |payload| {
            let answer = server.answer(Some(payload["offset"].as_u64().unwrap() as usize), P);
            let late = Duration::from_millis(TIMEOUT_MS);
            async move {
                // As the workers' calls: one that takes longer fails.
                tokio::time::sleep(takes.min(late)).await;
                (takes < late).then_some(answer).ok_or("timed out")
            }
        });
        there.extend(saved.await.ok());
    }
    assert_eq!(server.files().len(), there.len());
    (began.elapsed(), there.len())
}

#[tokio::test(start_paused = true)]
async fn a_session_manager_that_hangs_holds_a_message_up_once() {
    let hangs = in_turn(5, 5, Duration::from_secs(3600)).await;
    assert_eq!(hangs, (SILENT, 0));
}

#[tokio::test(start_paused = true)]
async fn a_slow_file_is_waited_for_but_not_any_number_of_them() {
    let slow = Duration::from_millis(TIMEOUT_MS - 1);
    // As many pieces as 200 MiB have, of a byte each.
    let server = Server::with(25);
    let began = Instant::now();
    let saved = server
        .download_slowly(slow, |offset| server.answer(Some(offset), 1))
        .await;
    assert!(std::fs::read(saved.unwrap().path()).unwrap() == server.bytes);
    assert!(began.elapsed() > Duration::from_secs(12 * 60));
    // More than fit in the time of a message: the last ones are not asked for.
    let (took, there) = in_turn(40, 5, slow).await;
    assert_eq!((took, there), (ALL, 30));
}

#[test]
fn an_inline_file_is_not_written_on_the_thread_that_asks() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".part");
    runtime.block_on(async {
        // The one thread for such work is busy: the write has to wait.
        let (free, busy) = std::sync::mpsc::channel::<()>();
        tokio::task::spawn_blocking(move || busy.recv());
        let mut saving = std::pin::pin!(save(path.clone(), b"notes".to_vec()));
        let first = std::future::poll_fn(|cx| std::task::Poll::Ready(saving.as_mut().poll(cx)));
        assert!(first.await.is_pending());
        assert!(!path.exists());
        free.send(()).unwrap();
        let saved = saving.await.unwrap();
        assert_eq!(std::fs::read(saved.path()).unwrap(), b"notes");
    });
}
