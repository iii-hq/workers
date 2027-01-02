//! The function's own handler, over buckets in memory.

use super::held::peak;
use super::picture::tests::jpeg;
use super::*;
use crate::backend::mock::{Hold, Memory, MemoryBackend};
use crate::handlers::{AppState, parse_request, thumbnail};
use serde_json::{Value, json};

struct Shelf {
    state: AppState,
    objects: Arc<MemoryBackend>,
    folder: tempfile::TempDir,
}

fn shelf() -> Shelf {
    shelf_with(|_| {})
}

fn shelf_with(change: impl FnOnce(&mut Thumbnails)) -> Shelf {
    let folder = tempfile::tempdir().unwrap();
    let objects = Arc::new(MemoryBackend::default());
    let mut thumbnails = Thumbnails::new(folder.path().join("thumbnails"));
    change(&mut thumbnails);
    let backend: Arc<dyn Backend> = Arc::new(Memory(objects.clone()));
    let buckets = HashMap::from([("shelf".to_string(), backend)]);
    Shelf {
        state: AppState::new(buckets).with_thumbnails(thumbnails),
        objects,
        folder,
    }
}

async fn ask(state: &AppState, request: Value) -> Result<Thumbnail, String> {
    thumbnail::handle(state, parse_request(request)?).await
}

async fn get(shelf: &Shelf, key: &str) -> Result<Thumbnail, String> {
    ask(
        &shelf.state,
        json!({ "bucket": "shelf", "key": key, "edge": 320 }),
    )
    .await
}

fn code(error: &str) -> String {
    let error: Value = serde_json::from_str(error).unwrap();
    error["code"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn it_answers_a_picture_of_the_size_asked_for() {
    let shelf = shelf();
    // A wrong ending says nothing: the bytes do.
    shelf.objects.add_bytes("photo.txt", jpeg(1_000, 500));
    let answer = get(&shelf, "photo.txt").await.unwrap();
    assert_eq!((answer.width, answer.height), (320, 160));
    assert_eq!((answer.source_width, answer.source_height), (1_000, 500));
    assert_eq!(answer.content_type, "image/jpeg");
    let bytes = STANDARD.decode(&answer.body_base64).unwrap();
    assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 320);
    let answer = ask(
        &shelf.state,
        json!({ "bucket": "shelf", "key": "photo.txt" }),
    )
    .await;
    assert_eq!(
        answer.unwrap().width,
        640,
        "unless another edge is asked for"
    );
}

#[tokio::test]
async fn questions_that_make_no_sense_are_refused() {
    let shelf = shelf();
    for edge in [0, 1, 321, 4_000] {
        let request = json!({ "bucket": "shelf", "key": "a", "edge": edge });
        let error = ask(&shelf.state, request).await.unwrap_err();
        assert_eq!(code(&error), "CONFIG_ERROR");
    }
    for (request, expected) in [
        (
            json!({ "bucket": "shelf", "key": "never.png" }),
            "OBJECT_NOT_FOUND",
        ),
        (
            json!({ "bucket": "nowhere", "key": "a.png" }),
            "UNKNOWN_BUCKET",
        ),
    ] {
        assert_eq!(
            code(&ask(&shelf.state, request).await.unwrap_err()),
            expected
        );
    }
    assert_eq!(shelf.objects.gets(), 0);
}

#[tokio::test]
async fn what_is_no_picture_is_said_after_the_first_bytes() {
    let shelf = shelf();
    shelf.objects.add_bytes("empty.png", Vec::new());
    shelf
        .objects
        .add_bytes("page.png", b"<html>".repeat(4_000_000));
    for (key, reason, gets) in [
        ("empty.png", "it is empty", 0),
        ("page.png", "it is not a", 1),
    ] {
        let error = get(&shelf, key).await.unwrap_err();
        assert_eq!(code(&error), "THUMBNAIL_UNSUPPORTED");
        assert!(error.contains(reason), "{error}");
        assert_eq!(shelf.objects.gets(), gets, "{key}");
    }
}

/// What is counted here is this thread's: nothing of a picture is opened on
/// one that serves other calls.
#[test]
fn a_file_that_opens_to_much_is_refused_and_opened_on_the_picture_threads_only() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for (what, bytes) in super::crafted::hostile() {
        let size = bytes.len() as u64;
        let (most, error) = peak::of(|| {
            runtime.block_on(async {
                let shelf = shelf();
                shelf.objects.add_bytes("small", bytes);
                get(&shelf, "small").await.unwrap_err()
            })
        });
        assert_eq!(code(&error), "THUMBNAIL_UNSUPPORTED", "{what}: {error}");
        assert!(most < 4 * size + 1024 * 1024, "{what}: {most} of {size}");
    }
}

#[tokio::test]
async fn a_large_file_is_read_in_pieces_and_a_larger_one_not_at_all() {
    let shelf = shelf();
    let mut photo = jpeg(400, 400);
    photo.resize(25_000_000, 0);
    shelf.objects.add_bytes("large.jpg", photo.clone());
    assert_eq!(get(&shelf, "large.jpg").await.unwrap().width, 320);
    assert_eq!(shelf.objects.gets(), 3);
    photo.resize(40_000_001, 0);
    shelf.objects.add_bytes("larger.jpg", photo);
    let error = get(&shelf, "larger.jpg").await.unwrap_err();
    assert!(error.contains("over 40 MB"), "{error}");
    assert_eq!(shelf.objects.gets(), 3);
}

#[tokio::test]
async fn a_picture_that_changes_while_it_is_read_is_not_mixed() {
    let shelf = shelf();
    shelf.objects.add_bytes("a.jpg", jpeg(400, 400));
    let hold = Hold::default();
    *shelf.objects.hold_get.lock().unwrap() = Some(hold.clone());
    let question = get(&shelf, "a.jpg");
    tokio::pin!(question);
    tokio::select! {
        _ = &mut question => unreachable!("it waits for the bytes"),
        () = hold.reached() => {}
    }
    shelf.objects.add_bytes("a.jpg", jpeg(300, 300));
    hold.release();
    assert_eq!(code(&question.await.unwrap_err()), "SOURCE_CHANGED");
}

#[tokio::test]
async fn a_kept_one_is_not_read_again_until_the_object_changes() {
    let shelf = shelf();
    shelf.objects.add_bytes("a.jpg", jpeg(400, 200));
    let first = get(&shelf, "a.jpg").await.unwrap();
    assert_eq!(get(&shelf, "a.jpg").await.unwrap(), first);
    assert_eq!(shelf.objects.gets(), 1);
    // Another worker on the same folder has it too.
    let folder = shelf.folder.path().join("thumbnails");
    let backend = shelf.state.backend("shelf").await.unwrap();
    let state = AppState::new(HashMap::from([("shelf".to_string(), backend)]))
        .with_thumbnails(Thumbnails::new(folder));
    let request = json!({ "bucket": "shelf", "key": "a.jpg", "edge": 320 });
    assert_eq!(ask(&state, request).await.unwrap(), first);
    assert_eq!(shelf.objects.gets(), 1);

    shelf.objects.add_bytes("a.jpg", jpeg(200, 400));
    let second = get(&shelf, "a.jpg").await.unwrap();
    assert_eq!((second.width, second.height), (160, 320));
    assert_ne!(second.etag, first.etag);
    // Who can no longer read the object gets nothing of it.
    shelf.objects.take("a.jpg");
    assert_eq!(
        code(&get(&shelf, "a.jpg").await.unwrap_err()),
        "OBJECT_NOT_FOUND"
    );
}

/// A HEAD answers without the right on the key: the bytes do not come.
#[tokio::test]
async fn a_kept_one_of_an_encrypted_object_takes_the_right_on_its_key() {
    for may_need_key in [true, false] {
        let shelf = shelf();
        let encrypted = &shelf.objects.may_need_key;
        encrypted.store(may_need_key, std::sync::atomic::Ordering::SeqCst);
        shelf.objects.add_bytes("a.jpg", jpeg(400, 200));
        let first = get(&shelf, "a.jpg").await.unwrap();
        assert_eq!(shelf.objects.gets(), 1);
        // One more read, and nothing is made again.
        assert_eq!(get(&shelf, "a.jpg").await.unwrap(), first);
        assert_eq!(shelf.objects.gets(), 1 + usize::from(may_need_key));
        let refused = BackendError::AuthFailed("kms:Decrypt".into());
        *shelf.objects.fail_get.lock().unwrap() = Some(refused);
        let answer = get(&shelf, "a.jpg").await;
        if may_need_key {
            assert_eq!(code(&answer.unwrap_err()), "PROVIDER_AUTH_FAILED");
        } else {
            assert_eq!(answer.unwrap(), first, "no key, no read");
        }
    }
}

/// The one who asks for what another is making must be able to open it too.
#[tokio::test]
async fn one_being_made_of_an_encrypted_object_takes_the_right_on_its_key() {
    let first = shelf();
    let key_allowed = |allowed: bool| {
        let objects = Arc::new(MemoryBackend::default());
        let encrypted = &objects.may_need_key;
        encrypted.store(true, std::sync::atomic::Ordering::SeqCst);
        objects.add_bytes_at("a.jpg", jpeg(400, 200), 0);
        if !allowed {
            let refused = BackendError::AuthFailed("kms:Decrypt".into());
            *objects.fail_get.lock().unwrap() = Some(refused);
        }
        let backend: Arc<dyn Backend> = Arc::new(Memory(objects.clone()));
        let mut state = AppState::new(HashMap::from([("shelf".to_string(), backend)]));
        state.thumbnails = first.state.thumbnails.clone();
        (state, objects)
    };
    let request = || json!({ "bucket": "shelf", "key": "a.jpg", "edge": 320 });
    let ((one, making), (two, sharing), (three, refused)) =
        (key_allowed(true), key_allowed(true), key_allowed(false));
    let hold = Hold::default();
    *making.hold_get.lock().unwrap() = Some(hold.clone());
    let mut made = Box::pin(ask(&one, request()));
    tokio::select! {
        _ = &mut made => unreachable!("it waits for the bytes"),
        () = hold.reached() => {}
    }
    let mut shared = Box::pin(ask(&two, request()));
    let early = tokio::time::timeout(Duration::from_millis(50), &mut shared);
    early.await.unwrap_err();
    let late = tokio::time::timeout(Duration::from_secs(5), ask(&three, request()));
    let error = late.await.expect("it waits for nobody").unwrap_err();
    assert_eq!(code(&error), "PROVIDER_AUTH_FAILED");
    hold.release();
    assert_eq!(made.await.unwrap(), shared.await.unwrap());
    // Its own read answered the first one.
    assert_eq!((making.gets(), sharing.gets(), refused.gets()), (1, 1, 1));
}

/// The name of a bucket may come to mean another account's, whose object looks
/// the same from outside.
#[tokio::test]
async fn another_bucket_of_the_same_name_gets_its_own() {
    let old = shelf();
    let shelf_of = |source: &str, width: u32| {
        let objects = Arc::new(MemoryBackend::default());
        *objects.source.lock().unwrap() = source.into();
        let mut bytes = jpeg(width, 320);
        bytes.resize(10_000, 0);
        objects.add_bytes_at("a.jpg", bytes, 0);
        objects
    };
    let state = |objects: &Arc<MemoryBackend>| {
        let backend: Arc<dyn Backend> = Arc::new(Memory(objects.clone()));
        let mut state = AppState::new(HashMap::from([("shelf".to_string(), backend)]));
        state.thumbnails = old.state.thumbnails.clone();
        state
    };
    let request = || json!({ "bucket": "shelf", "key": "a.jpg", "edge": 320 });
    // The same size in bytes, version and instant.
    let (first, second) = (shelf_of("one", 320), shelf_of("two", 319));
    let looks = async |objects: &Arc<MemoryBackend>| {
        let client = Memory(objects.clone());
        let head = client.head(HeadReq {
            key: "a.jpg".into(),
            ..HeadReq::default()
        });
        let head = head.await.unwrap();
        (head.size, head.etag, head.last_modified)
    };
    assert_eq!(looks(&first).await, looks(&second).await);

    // While the first one's is being made, and once it is kept.
    let hold = Hold::default();
    *first.hold_get.lock().unwrap() = Some(hold.clone());
    let (one, two) = (state(&first), state(&second));
    let mut made = Box::pin(ask(&one, request()));
    tokio::select! {
        _ = &mut made => unreachable!("it waits for the bytes"),
        () = hold.reached() => {}
    }
    let answer = tokio::time::timeout(Duration::from_secs(5), ask(&two, request()));
    assert_eq!(answer.await.unwrap().unwrap().source_width, 319);
    hold.release();
    assert_eq!(made.await.unwrap().source_width, 320);
    assert_eq!(ask(&two, request()).await.unwrap().source_width, 319);
    assert_eq!((first.gets(), second.gets()), (1, 1));

    // The same bucket under another client: a key that was changed.
    let again = shelf_of("one", 320);
    assert_eq!(
        ask(&state(&again), request()).await.unwrap().source_width,
        320
    );
    assert_eq!(again.gets(), 0, "kept");
}

#[tokio::test]
async fn a_folder_that_cannot_be_written_only_costs_time() {
    let shelf = shelf();
    std::fs::write(shelf.folder.path().join("thumbnails"), "a file").unwrap();
    shelf.objects.add_bytes("a.jpg", jpeg(400, 200));
    for gets in 1..=2 {
        assert_eq!(get(&shelf, "a.jpg").await.unwrap().width, 320);
        assert_eq!(shelf.objects.gets(), gets);
    }
}

#[tokio::test]
async fn the_same_picture_asked_for_at_once_is_made_once() {
    let shelf = shelf();
    shelf.objects.add_bytes("a.jpg", jpeg(400, 200));
    let hold = Hold::default();
    *shelf.objects.hold_get.lock().unwrap() = Some(hold.clone());
    let mut first = Box::pin(get(&shelf, "a.jpg"));
    tokio::select! {
        _ = &mut first => unreachable!("it waits for the bytes"),
        () = hold.reached() => {}
    }
    let others = futures_util::future::join_all((0..10).map(|_| get(&shelf, "a.jpg")));
    // The one who asked first leaves; the others get it all the same.
    drop(first);
    hold.release();
    for answer in others.await {
        assert_eq!(answer.unwrap().width, 320);
    }
    assert_eq!(shelf.objects.gets(), 1);
    assert!(shelf.state.thumbnails.making.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_client_that_panics_leaves_nothing_being_made() {
    let shelf = shelf();
    shelf.objects.add_bytes("panic.jpg", jpeg(64, 64));
    for gets in 1..=2 {
        let error = get(&shelf, "panic.jpg").await.unwrap_err();
        assert_eq!(code(&error), "THUMBNAIL_UNSUPPORTED");
        assert_eq!(shelf.objects.gets(), gets, "asked for again");
    }
    let places = &shelf.state.thumbnails.places;
    assert_eq!(places.available_permits(), AT_A_TIME);
}

#[tokio::test]
async fn two_at_a_time_and_whoever_waits_too_long_hears_so() {
    let shelf = shelf_with(|thumbnails| thumbnails.longest_wait = Duration::from_millis(200));
    let hold = Hold::default();
    *shelf.objects.hold_get.lock().unwrap() = Some(hold.clone());
    let keys: Vec<String> = (0..8).map(|n| format!("{n}.jpg")).collect();
    for key in &keys {
        shelf.objects.add_bytes(key, jpeg(64, 64));
    }
    let answers = futures_util::future::join_all(keys.iter().map(|key| get(&shelf, key)));
    let release = async {
        // Long after the six that wait have given up.
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        assert_eq!(shelf.objects.gets(), AT_A_TIME);
        hold.release();
        hold.release();
    };
    let (answers, ()) = tokio::join!(answers, release);
    let (made, busy): (Vec<_>, Vec<_>) = answers.into_iter().partition(Result::is_ok);
    assert_eq!((made.len(), busy.len()), (2, 6));
    for error in busy {
        let error = error.unwrap_err();
        assert_eq!(code(&error), "THUMBNAIL_BUSY");
        assert!(error.contains("retry_after_seconds"));
    }
    *shelf.objects.hold_get.lock().unwrap() = None;
    assert!(get(&shelf, &keys[7]).await.is_ok() && get(&shelf, &keys[6]).await.is_ok());
}

#[tokio::test]
async fn a_provider_that_does_not_answer_gives_its_place_back() {
    let shelf = shelf_with(|thumbnails| thumbnails.longest = Duration::from_millis(500));
    shelf.objects.add_bytes("a.jpg", jpeg(64, 64));
    *shelf.objects.get_takes.lock().unwrap() = Duration::from_secs(600);
    let error = get(&shelf, "a.jpg").await.unwrap_err();
    assert_eq!(code(&error), "THUMBNAIL_TIMEOUT");
    *shelf.objects.get_takes.lock().unwrap() = Duration::ZERO;
    let places = &shelf.state.thumbnails.places;
    assert_eq!(places.available_permits(), AT_A_TIME);
    let again = get(&shelf, "a.jpg").await;
    assert!(again.is_ok(), "a timeout is not for ever");
}

/// The work a timeout leaves behind still holds its place, so no more than
/// two are ever under way, and what it made is kept.
#[tokio::test]
async fn work_that_took_too_long_is_counted_until_it_ends() {
    let shelf = shelf_with(|thumbnails| thumbnails.longest = Duration::from_millis(30));
    shelf.objects.add_bytes("a.jpg", jpeg(4_000, 3_000));
    let error = get(&shelf, "a.jpg").await.unwrap_err();
    assert_eq!(code(&error), "THUMBNAIL_TIMEOUT");
    let places = &shelf.state.thumbnails.places;
    assert_eq!(places.available_permits(), AT_A_TIME - 1);
    // Asked for again, it is the same work.
    let gets = shelf.objects.gets();
    let error = get(&shelf, "a.jpg").await.unwrap_err();
    assert_eq!(code(&error), "THUMBNAIL_TIMEOUT");
    assert_eq!(places.available_permits(), AT_A_TIME - 1);
    let _all = places.acquire_many(AT_A_TIME as u32).await.unwrap();
    assert_eq!(get(&shelf, "a.jpg").await.unwrap().width, 320);
    assert_eq!(shelf.objects.gets(), gets);
}
