//! Live thumbnails (`browser::screencast::start` with `preview: true`,
//! `max_width` and `every_ms`): a picture a second of a tab at most, for which
//! no tab stays awake or wakes, and the last one of a tab that sleeps.

use super::*;

/// One colour, and `paint(colour)` to change it.
const ONE_COLOUR: &str = "<!doctype html><meta name=viewport content='width=device-width'>\
    <body style='margin:0;background:#c00'><script>const paint=(colour)=>\
    new Promise((done)=>{document.body.style.background=colour;\
    requestAnimationFrame(()=>requestAnimationFrame(()=>done(true)))})</script></body>";

const RED: [u8; 3] = [204, 0, 0];
const GREEN: [u8; 3] = [0, 204, 0];
const BLUE: [u8; 3] = [0, 0, 204];

/// A cell of a grid: what it was last given, and when.
struct Cell<'a> {
    client: &'a IIIClient,
    id: String,
    viewer: String,
    seen: u64,
}

impl<'a> Cell<'a> {
    fn of(client: &'a IIIClient, id: &str, viewer: &str) -> Self {
        Self {
            client,
            id: id.to_string(),
            viewer: viewer.to_string(),
            seen: 0,
        }
    }

    /// Starts, or renews.
    async fn start(&self) {
        let start = json!({
            "session_id": self.id, "viewer_id": self.viewer, "lease_ms": 60_000,
            "preview": true, "max_width": 340, "every_ms": 1_000,
        });
        call(self.client, "browser::screencast::start", start).await;
    }

    async fn ask(&mut self, wait_ms: u64) -> Value {
        let ask = json!({
            "session_id": self.id, "viewer_id": self.viewer, "preview": true,
            "since_frame": self.seen, "wait_ms": wait_ms,
        });
        let answer = call(self.client, "browser::frame", ask).await;
        if answer["frame"].is_string() {
            self.seen = frame_seq(&answer);
        }
        answer
    }

    /// Asks until a picture has this colour in its middle.
    async fn sees(&mut self, colour: [u8; 3]) -> Value {
        let by = Instant::now() + Duration::from_secs(8);
        let mut last = None;
        while Instant::now() < by {
            let answer = self.ask(1_000).await;
            assert_eq!(answer["active"], true, "{answer}");
            if let Some(picture) = answer["frame"].as_str() {
                let there = middle(picture);
                if like(there, colour) {
                    return answer;
                }
                last = Some(there);
            }
        }
        panic!("no picture of {colour:?} in 8 s; the last was {last:?}");
    }

    /// Asks until a picture is of a page this wide.
    async fn sees_sized(&mut self, page: u32, want: (u32, u32)) {
        let by = Instant::now() + Duration::from_secs(8);
        loop {
            let answer = self.ask(1_000).await;
            if answer["width"] == page
                && let Some(picture) = answer["frame"].as_str()
            {
                let size = image_size(picture);
                let fits = size.0 == want.0 && size.1.abs_diff(want.1) <= 1;
                assert!(fits, "{size:?}, not {want:?}");
                return;
            }
            assert!(Instant::now() < by, "no picture of a page {page} wide");
        }
    }

    /// The pictures that come in `during`.
    async fn count(&mut self, during: Duration) -> Vec<Value> {
        let until = Instant::now() + during;
        let mut came = Vec::new();
        while Instant::now() < until {
            let left = until.saturating_duration_since(Instant::now());
            let answer = self.ask(left.as_millis() as u64).await;
            assert_eq!(answer["active"], true, "{answer}");
            if answer["frame"].is_string() {
                came.push(answer);
            }
        }
        came
    }
}

fn like(one: [u8; 3], other: [u8; 3]) -> bool {
    one.iter().zip(other).all(|(a, b)| a.abs_diff(b) < 30)
}

async fn phone(client: &IIIClient, url: &str) -> String {
    let id = open(client, url).await;
    let size = json!({ "session_id": id, "width": 412, "height": 760, "mobile": true });
    call(client, "browser::resize", size).await;
    id
}

async fn row(client: &IIIClient, id: &str) -> Value {
    let listed = call(client, "browser::sessions::list", json!({})).await;
    let rows = listed["sessions"].as_array().expect("sessions");
    let row = rows.iter().find(|row| row["session_id"] == id);
    row.cloned().unwrap_or(Value::Null)
}

async fn paint(client: &IIIClient, id: &str, colour: &str) {
    evaluate(client, id, &format!("paint('{colour}')")).await;
}

/// The files kept of tabs that sleep.
fn kept(h: &Harness) -> Vec<String> {
    let files = walk(&h.data_dir);
    let pictures = files.into_iter().filter(|path| path.contains("/previews/"));
    pictures.collect()
}

fn walk(dir: &std::path::Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .flat_map(|entry| match entry.path() {
            path if path.is_dir() => walk(&path),
            path => vec![path.to_string_lossy().into_owned()],
        })
        .collect()
}

/// The worker ends as it does at an update, and starts again.
async fn restart(h: &mut Harness, client: &IIIClient) {
    // SAFETY: plain libc call on the child pid we spawned.
    unsafe {
        libc::kill(h.worker.id() as i32, libc::SIGTERM);
    }
    h.worker.wait().expect("the worker ends");
    h.worker = worker_cmd(&h.engine_ws, &h.data_dir, &[])
        .spawn()
        .expect("the worker starts again");
    // Its functions come one after another. This is the last, and wants a tab.
    let by = Instant::now() + Duration::from_secs(30);
    while let Err(error) = try_call(client, "browser::cookies::clear", json!({})).await
        && !error.contains("session_id")
    {
        assert!(Instant::now() < by, "the worker isn't back: {error}");
        sleep(Duration::from_millis(100)).await;
    }
}

/// Nothing while the page stands still, each change when its turn comes, one
/// picture a second of a page that moves all the time, and at the end the
/// page as it stopped.
#[tokio::test]
async fn a_thumbnail_follows_its_page_a_picture_a_second() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = phone(&client, &serve_html(ONE_COLOUR)).await;
    let mut cell = Cell::of(&client, &id, "cell");
    cell.start().await;
    let first = cell.sees(RED).await;
    let size = image_size(first["frame"].as_str().unwrap());
    assert!(size.0 == 340 && size.1.abs_diff(627) <= 1, "{size:?}");
    assert_eq!(
        (&first["width"], &first["height"]),
        (&json!(412), &json!(760))
    );
    assert!(first.get("asleep").is_none(), "{first}");
    assert!(!screencast_active(&client, &id).await, "nobody watches it");

    let still = cell.count(Duration::from_secs(4)).await;
    assert!(still.is_empty(), "{} pictures of a still page", still.len());
    paint(&client, &id, "#0c0").await;
    let changed = Instant::now();
    cell.sees(GREEN).await;
    assert!(
        changed.elapsed() < Duration::from_millis(1_000),
        "{changed:?}"
    );

    let mover = "window.moves=setInterval(()=>{const n=(window.n||0)+1;window.n=n;\
        document.body.style.background=`rgb(${n%200},0,204)`},16);true";
    evaluate(&client, &id, mover).await;
    let moving = cell.count(Duration::from_secs(8)).await;
    assert!((4..=9).contains(&moving.len()), "{} in 8 s", moving.len());
    let times: Vec<i64> = moving
        .iter()
        .map(|picture| picture["timestamp"].as_i64().unwrap())
        .collect();
    for pair in times.windows(2) {
        assert!(
            pair[1] - pair[0] >= 700,
            "too soon after another: {times:?}"
        );
    }
    evaluate(&client, &id, "clearInterval(window.moves);paint('#00c')").await;
    cell.sees(BLUE).await;
    let still = cell.count(Duration::from_secs(4)).await;
    assert!(still.len() <= 1, "{} pictures once it rests", still.len());
    client.shutdown_async().await;
}

/// Looking at a thumbnail is no use of the tab: it sleeps when its time
/// comes, shows its last picture then, and after the worker started again,
/// and goes on sleeping. Closed, nothing of it is left.
#[tokio::test]
async fn a_tab_with_only_thumbnails_sleeps_and_shows_its_last_picture() {
    let Some(mut h) = boot("  inactive_after_ms: 4000\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = phone(&client, &serve_html(ONE_COLOUR)).await;
    let mut cell = Cell::of(&client, &id, "cell");
    cell.start().await;
    cell.sees(RED).await;
    paint(&client, &id, "#0c0").await;
    let used = Instant::now();
    let slept = loop {
        cell.start().await;
        let answer = cell.ask(1_000).await;
        if answer["asleep"] == true {
            break answer;
        }
        assert!(used.elapsed() < Duration::from_secs(15), "it stays awake");
    };
    let took = used.elapsed();
    assert!(
        took >= Duration::from_millis(3_500),
        "it slept after {took:?}"
    );
    // Its last picture comes with the news, or with the next call of one whose
    // own ended while it was taken.
    let slept = match slept["frame"].is_string() {
        true => slept,
        false => cell.ask(3_000).await,
    };
    let picture = slept["frame"].as_str().expect("the last picture");
    assert!(like(middle(picture), GREEN), "{:?}", middle(picture));
    assert_eq!(slept["active"], true);

    // Renewed, asked and started by others: it sleeps on.
    let mut other = Cell::of(&client, &id, "another");
    let (_, first) = tokio::join!(async { cell.start().await }, other.ask(3_000));
    assert_eq!(first["active"], false, "it never started: {first}");
    other.start().await;
    let last = other.ask(1_000).await;
    assert!(like(middle(last["frame"].as_str().unwrap()), GREEN));
    assert_eq!(last["asleep"], true);
    let nothing = cell.ask(500).await;
    assert!(nothing.get("frame").is_none(), "{nothing}");
    assert_eq!(
        (&nothing["active"], &nothing["asleep"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(row(&client, &id).await["active"], false);
    assert_eq!(kept(&h).len(), 1, "{:?}", kept(&h));

    restart(&mut h, &client).await;
    let gone = cell.ask(0).await;
    assert_eq!(gone["active"], false, "{gone}");
    cell.start().await;
    let last = cell.sees(GREEN).await;
    assert_eq!(last["asleep"], true);
    assert_eq!(row(&client, &id).await["active"], false);

    // Awake again it is told, though nothing changed.
    evaluate(&client, &id, "true").await;
    let awake = cell.sees(RED).await;
    assert!(awake.get("asleep").is_none(), "{awake}");

    // Cleared with all the browser knows, or closed, nothing of it is left, also
    // when something else can't be deleted.
    let in_the_way = h.data_dir.join("data/browser/lightpanda");
    std::fs::write(&in_the_way, "no folder").unwrap();
    let failed = try_call(&client, "browser::clear-browser-data", json!({})).await;
    let error = failed.expect_err("a file is no folder");
    assert!(error.contains("lightpanda"), "{error}");
    assert!(kept(&h).is_empty(), "{:?}", kept(&h));
    cell.start().await;
    let nothing = cell.ask(500).await;
    assert!(nothing.get("frame").is_none(), "{nothing}");
    std::fs::remove_file(&in_the_way).unwrap();
    call(&client, "browser::clear-browser-data", json!({})).await;
    evaluate(&client, &id, "true").await;
    cell.sees(RED).await;
    let by = Instant::now() + Duration::from_secs(15);
    while kept(&h).len() != 1 {
        assert!(Instant::now() < by, "no picture kept: {:?}", kept(&h));
        sleep(Duration::from_millis(100)).await;
    }
    call(
        &client,
        "browser::sessions::stop",
        json!({ "session_id": id }),
    )
    .await;
    assert!(kept(&h).is_empty(), "{:?}", kept(&h));
    client.shutdown_async().await;
}

/// A grid of all tabs, and one more opens than the worker keeps awake: the
/// one used least gives its place, and shows its last picture.
#[tokio::test]
async fn thumbnails_leave_room_for_another_tab() {
    let Some(mut h) = boot("  max_sessions: 2\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(ONE_COLOUR);
    let one = phone(&client, &url).await;
    let two = phone(&client, &url).await;
    let mut first = Cell::of(&client, &one, "one");
    let mut second = Cell::of(&client, &two, "two");
    first.start().await;
    second.start().await;
    first.sees(RED).await;
    second.sees(RED).await;
    let three = phone(&client, &url).await;
    let slept = first.sees(RED).await;
    assert_eq!(slept["asleep"], true, "{slept}");
    let mut awake = Vec::new();
    for id in [&one, &two, &three] {
        awake.push(row(&client, id).await["active"] == true);
    }
    assert_eq!(awake, [false, true, true]);

    // The worker ends with pages open, one of which had no thumbnail.
    paint(&client, &three, "#0c0").await;
    restart(&mut h, &client).await;
    for (id, colour) in [(&one, RED), (&two, RED), (&three, GREEN)] {
        let mut cell = Cell::of(&client, id, "cell");
        cell.start().await;
        let last = cell.sees(colour).await;
        assert_eq!(last["asleep"], true, "{last}");
    }
    client.shutdown_async().await;
}

/// Another engine is set, one that draws no pages. A tab that sleeps would open
/// in the browser that runs, and has its thumbnail; once it would open in the
/// other, whoever wants one is told so, and doesn't wait for a picture.
#[tokio::test]
async fn a_tab_asleep_that_would_open_in_lightpanda_has_no_thumbnail() {
    let Some(mut h) = boot("  max_sessions: 1\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let url = serve_html(ONE_COLOUR);
    let asleep = phone(&client, &url).await;
    phone(&client, &url).await;
    let settings = json!({ "browser": { "engine": "lightpanda" } });
    let settings = json!({ "id": "browser", "value": settings });
    call(&client, "configuration::set", settings).await;
    call(&client, "browser::on-config-change", json!({})).await;
    let mut cell = Cell::of(&client, &asleep, "cell");
    cell.start().await;
    assert_eq!(cell.sees(RED).await["asleep"], true);

    restart(&mut h, &client).await;
    let start = json!({
        "session_id": asleep, "viewer_id": "cell", "preview": true, "max_width": 340,
    });
    let refused = try_call(&client, "browser::screencast::start", start).await;
    let error = refused.expect_err("no thumbnail of it");
    assert!(error.contains("lightpanda draws no pages"), "{error}");
    client.shutdown_async().await;
}

/// Somebody watches a tab whose thumbnail others look at: the watcher has the
/// screencast as ever, the thumbnail goes on a second at a time, and both
/// hold when the other goes.
#[tokio::test]
async fn a_thumbnail_is_made_of_what_a_watcher_sees() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = phone(&client, &serve_html(ONE_COLOUR)).await;
    let mut cell = Cell::of(&client, &id, "cell");
    cell.start().await;
    cell.sees(RED).await;

    let pane = json!({ "session_id": id, "viewer_id": "pane", "scale": 2 });
    call(&client, "browser::screencast::start", pane.clone()).await;
    let sharp = frame_sized(&client, &id, 0, (824, 1520)).await;
    assert!(like(middle(sharp["frame"].as_str().unwrap()), RED));
    paint(&client, &id, "#0c0").await;
    let green = cell.sees(GREEN).await;
    assert_eq!(image_size(green["frame"].as_str().unwrap()).0, 340);
    let big = frame_sized(&client, &id, frame_seq(&sharp), (824, 1520)).await;
    assert!(like(middle(big["frame"].as_str().unwrap()), GREEN));

    let mover = "window.moves=setInterval(()=>{const n=(window.n||0)+1;window.n=n;\
        document.body.style.background=`rgb(${n%200},0,204)`},16);true";
    evaluate(&client, &id, mover).await;
    let moving = cell.count(Duration::from_secs(6)).await;
    assert!((3..=7).contains(&moving.len()), "{} in 6 s", moving.len());
    evaluate(&client, &id, "clearInterval(window.moves);paint('#c00')").await;
    cell.sees(RED).await;

    // The watcher goes: the thumbnail has its own again.
    call(&client, "browser::screencast::stop", pane.clone()).await;
    assert!(!screencast_active(&client, &id).await);
    paint(&client, &id, "#0c0").await;
    cell.sees(GREEN).await;

    // The other way round. The page stands still: who comes back, and who asks
    // for a wider picture, has the one that the watcher has.
    call(&client, "browser::screencast::start", pane.clone()).await;
    let before = frame_sized(&client, &id, 0, (824, 1520)).await;
    let stop = json!({ "session_id": id, "viewer_id": "cell" });
    call(&client, "browser::screencast::stop", stop).await;
    assert_eq!(cell.ask(0).await["active"], false);
    cell.start().await;
    cell.sees(GREEN).await;
    let wider = json!({
        "session_id": id, "viewer_id": "wide", "lease_ms": 60_000,
        "preview": true, "max_width": 680,
    });
    call(&client, "browser::screencast::start", wider).await;
    let mut wide = Cell::of(&client, &id, "wide");
    let by = Instant::now() + Duration::from_secs(8);
    while image_size(wide.sees(GREEN).await["frame"].as_str().unwrap()).0 != 680 {
        assert!(Instant::now() < by, "no wider picture");
    }
    for viewer in ["cell", "wide"] {
        let stop = json!({ "session_id": id, "viewer_id": viewer });
        call(&client, "browser::screencast::stop", stop).await;
    }
    paint(&client, &id, "#00c").await;
    let blue = frame_sized(&client, &id, frame_seq(&before), (824, 1520)).await;
    assert!(like(middle(blue["frame"].as_str().unwrap()), BLUE));
    client.shutdown_async().await;
}

/// A viewer has a thumbnail or a screen, the one it asked for last: a small
/// picture in the place of a screen, or a tab that stays awake for a thumbnail,
/// is neither.
#[tokio::test]
async fn a_viewer_has_one_of_the_two_and_the_last_it_asked_for() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = phone(&client, &serve_html(ONE_COLOUR)).await;
    let mut one = Cell::of(&client, &id, "one");
    one.start().await;
    one.sees(RED).await;

    let screen = json!({ "session_id": id, "viewer_id": "one", "scale": 2 });
    call(&client, "browser::screencast::start", screen).await;
    let pull = json!({ "session_id": id, "viewer_id": "one", "since_frame": 0, "wait_ms": 1_000 });
    let by = Instant::now() + Duration::from_secs(8);
    loop {
        let answer = call(&client, "browser::frame", pull.clone()).await;
        if answer["frame"].as_str().map(image_size) == Some((824, 1520)) {
            break;
        }
        assert!(Instant::now() < by, "no picture of a screen");
    }
    assert_eq!(one.ask(0).await["active"], false, "no thumbnail any more");
    assert!(screencast_active(&client, &id).await);

    one.start().await;
    assert!(!screencast_active(&client, &id).await);
    paint(&client, &id, "#0c0").await;
    let green = one.sees(GREEN).await;
    assert_eq!(image_size(green["frame"].as_str().unwrap()).0, 340);
    client.shutdown_async().await;
}

/// The same for one who watches by video, where Chromium films the page: the
/// thumbnail has a screencast of its own beside it.
#[tokio::test]
async fn a_thumbnail_goes_on_beside_a_video() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let (id, watcher) = phone_by_video(&client, &serve_html(ONE_COLOUR)).await;
    let mut cell = Cell::of(&client, &id, "cell");
    cell.start().await;
    cell.sees(RED).await;
    paint(&client, &id, "#0c0").await;
    cell.sees(GREEN).await;
    let wide = json!({ "session_id": id, "width": 760, "height": 412, "mobile": true });
    call(&client, "browser::resize", wide).await;
    cell.sees_sized(760, (340, 184)).await;
    paint(&client, &id, "#00c").await;
    cell.sees(BLUE).await;
    let came = evaluate(&client, &watcher, "window.frames").await;
    paint(&client, &id, "#c00").await;
    wait_for(&client, &watcher, &format!("window.frames > {came}")).await;
    client.shutdown_async().await;
}

/// To look at a thumbnail is no act: a page that a person has keeps the ones it
/// has, and gets new ones, whoever asks.
#[tokio::test]
async fn a_page_that_a_person_has_keeps_its_thumbnail() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = phone(&client, &serve_html(ONE_COLOUR)).await;
    let mut before = Cell::of(&client, &id, "before");
    before.start().await;
    before.sees(RED).await;
    let person = |args: Value| {
        let mut payload = json!({ "session_id": id, "by": "person" });
        let args = args.as_object().expect("args").clone();
        payload.as_object_mut().unwrap().extend(args);
        payload
    };
    let take = person(json!({ "viewer_id": "phone" }));
    call(&client, "browser::sessions::take", take).await;
    assert_eq!(row(&client, &id).await["holder"]["kind"], "person");

    let green = person(json!({ "expression": "paint('#0c0')" }));
    call(&client, "browser::evaluate", green).await;
    before.start().await;
    before.sees(GREEN).await;
    let mut after = Cell::of(&client, &id, "after");
    after.start().await;
    after.sees(GREEN).await;
    let stop = json!({ "session_id": id, "viewer_id": "before" });
    call(&client, "browser::screencast::stop", stop).await;
    assert_eq!(before.ask(0).await["active"], false);
    assert_eq!(row(&client, &id).await["holder"]["kind"], "person");
    client.shutdown_async().await;
}

/// The page goes elsewhere, and is given another size: the thumbnail is of
/// the page as it is.
#[tokio::test]
async fn a_thumbnail_follows_its_tab_to_another_page_and_size() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = phone(&client, &serve_html(ONE_COLOUR)).await;
    let mut cell = Cell::of(&client, &id, "cell");
    cell.start().await;
    cell.sees(RED).await;
    let green = serve_html(
        "<!doctype html><meta name=viewport content='width=device-width'>\
         <body style='background:#0c0'></body>",
    );
    // Another site: another renderer.
    let to = json!({ "session_id": id, "url": other_site(&green) });
    call(&client, "browser::navigate", to).await;
    cell.sees(GREEN).await;
    let wide = json!({ "session_id": id, "width": 1280, "height": 800, "mobile": false });
    call(&client, "browser::resize", wide).await;
    cell.sees_sized(1280, (340, 213)).await;
    client.shutdown_async().await;
}

/// What must not reach the disk doesn't: an incognito tab's picture, and one
/// of a site an operator lets nothing be kept of.
#[tokio::test]
async fn a_picture_that_may_not_be_kept_is_not() {
    let private = serve_html(ONE_COLOUR);
    let seed = format!(
        "  inactive_after_ms: 4000\n  origin_policies:\n    \"{}\":\n      downloads: deny\n",
        private.trim_end_matches('/')
    );
    let Some(h) = boot(&seed).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let guarded = phone(&client, &private).await;
    let incognito = json!({ "url": serve_html(ONE_COLOUR), "incognito": true });
    let incognito = call(&client, "browser::sessions::start", incognito).await["session_id"]
        .as_str()
        .unwrap()
        .to_string();
    for id in [&guarded, &incognito] {
        let mut cell = Cell::of(&client, id, "cell");
        cell.start().await;
        cell.sees(RED).await;
    }
    sleep(Duration::from_millis(7_000)).await;
    assert_eq!(row(&client, &guarded).await["active"], false);
    assert_eq!(row(&client, &incognito).await, Value::Null, "it closed");
    assert!(kept(&h).is_empty(), "{:?}", kept(&h));
    let mut cell = Cell::of(&client, &guarded, "cell");
    cell.start().await;
    let answer = cell.ask(500).await;
    assert!(answer.get("frame").is_none(), "{answer}");
    assert_eq!(
        (&answer["active"], &answer["asleep"]),
        (&json!(true), &json!(true))
    );
    client.shutdown_async().await;
}

/// A single-page app takes another address, and nothing on it moves. What its
/// watcher has is of the address before, and a rule lets nobody keep that.
#[tokio::test]
async fn a_page_that_stands_still_at_another_address_has_its_thumbnail() {
    let private = serve_html(ONE_COLOUR);
    let seed = format!(
        "  origin_policies:\n    \"{}\":\n      downloads: deny\n",
        private.trim_end_matches('/')
    );
    let Some(h) = boot(&seed).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = phone(&client, &private).await;
    let pane = json!({ "session_id": id, "viewer_id": "pane" });
    call(&client, "browser::screencast::start", pane).await;
    frame_sized(&client, &id, 0, (412, 760)).await;
    sleep(Duration::from_millis(1_000)).await;
    evaluate(&client, &id, "history.pushState({}, '', '/another');true").await;
    let mut cell = Cell::of(&client, &id, "cell");
    cell.start().await;
    let red = cell.ask(5_000).await;
    // At once: a capture can make Chromium keep the next change to itself, from the
    // watcher as well.
    paint(&client, &id, "#0c0").await;
    assert!(like(middle(red["frame"].as_str().unwrap()), RED));
    cell.sees(GREEN).await;
    client.shutdown_async().await;
}

/// Without `max_width` and `every_ms` a preview is what it always was.
#[tokio::test]
async fn a_corner_preview_still_watches_its_tab() {
    let Some(h) = boot("  inactive_after_ms: 2500\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &serve_html(ONE_COLOUR)).await;
    let corner = json!({ "session_id": id, "preview": true });
    call(&client, "browser::screencast::start", corner.clone()).await;
    // A cell whose app was killed: it neither renews nor stops.
    let mut gone = Cell::of(&client, &id, "gone");
    let start = json!({
        "session_id": id, "viewer_id": "gone", "lease_ms": 5_000, "preview": true, "every_ms": 1_000,
    });
    call(&client, "browser::screencast::start", start).await;
    gone.sees(RED).await;
    sleep(Duration::from_millis(8_000)).await;
    assert_eq!(gone.ask(0).await["active"], false);
    assert!(screencast_active(&client, &id).await);
    call(&client, "browser::screencast::stop", corner).await;
    assert!(!screencast_active(&client, &id).await);
    let nameless = json!({ "session_id": id, "preview": true, "max_width": 340 });
    let refused = try_call(&client, "browser::screencast::start", nameless).await;
    assert!(refused.is_err(), "{refused:?}");
    client.shutdown_async().await;
}
