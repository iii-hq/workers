//! What a recording has besides the page: where somebody pressed, and who began
//! it. ffmpeg reads the films, whose pages are white: all that is dark is a mark.

use std::process::Command;

use super::holder::{Agent, Shop};
use super::*;

fn has_ffmpeg() -> bool {
    let found = required::required(which::which("ffmpeg").ok(), "ffmpeg");
    if found.is_none() {
        eprintln!("skipping: no ffmpeg");
    }
    found.is_some()
}

/// What was filmed of a page that is white.
struct Film {
    width: usize,
    /// 15 of them are a second.
    pictures: Vec<Vec<u8>>,
}

impl Film {
    fn of(recording: &Value) -> Self {
        let path = recording["path"].as_str().expect("a path");
        let side = |name: &str| recording[name].as_u64().expect("a size") as usize;
        let read = Command::new("ffmpeg")
            .args(["-v", "error", "-i", path, "-vf", "fps=15"])
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
            .output()
            .expect("ffmpeg runs");
        assert!(read.status.success(), "{read:?}");
        let (width, height) = (side("width"), side("height"));
        let pictures = read.stdout.chunks_exact(width * height);
        Self {
            width,
            pictures: pictures.map(<[u8]>::to_vec).collect(),
        }
    }

    /// The middle of the mark in each picture that has one, from a moment on for a
    /// second.
    fn marks(&self, from: f64) -> Vec<(usize, usize)> {
        self.marks_between(from, from + 1.0)
    }

    fn marks_between(&self, from: f64, to: f64) -> Vec<(usize, usize)> {
        let at = |seconds: f64| ((seconds * 15.0) as usize).min(self.pictures.len());
        let shown = self.pictures[at(from)..at(to)].iter();
        shown.filter_map(|picture| self.mark(picture)).collect()
    }

    fn mark(&self, picture: &[u8]) -> Option<(usize, usize)> {
        let height = picture.len() / self.width;
        let dark = picture.iter().enumerate().filter(|(_, grey)| **grey < 140);
        let dark = dark.map(|(at, _)| (at % self.width, at / self.width));
        // The bars at the edges of a page that scrolls are no mark.
        let is_inside = |(x, y): &(usize, usize)| x + 12 < self.width && y + 12 < height;
        let dark: Vec<_> = dark.filter(is_inside).collect();
        let from_to = |side: fn(&(usize, usize)) -> usize| {
            Some((dark.iter().map(side).min()?, dark.iter().map(side).max()?))
        };
        let (across, down) = (from_to(|at| at.0)?, from_to(|at| at.1)?);
        for (from, to) in [across, down] {
            assert!(
                (30..=44).contains(&(to - from)),
                "{across:?} by {down:?} is dark"
            );
        }
        Some(((across.0 + across.1) / 2, (down.0 + down.1) / 2))
    }

    /// Whether a mark, and one alone, shows there for more than half a second.
    fn is_marked(&self, from: f64, (x, y): (f64, f64)) {
        let marks = self.marks(from);
        assert!((7..=11).contains(&marks.len()), "at {from}: {marks:?}");
        for (at, down) in &marks {
            let off = (*at as f64 - x).hypot(*down as f64 - y);
            assert!(off < 4.0, "at {from}: {marks:?}, not {x} {y}");
        }
    }
}

/// How dark the darkest of a picture is.
fn darkest(base64: &str) -> u8 {
    let bytes = base64::engine::general_purpose::STANDARD.decode(base64);
    let picture = image::load_from_memory(&bytes.expect("base64")).expect("a picture");
    let picture = picture.into_luma8();
    let seen = picture.enumerate_pixels();
    let seen = seen.filter(|(x, _, _)| x + 12 < picture.width());
    seen.map(|(_, _, grey)| grey.0[0]).min().unwrap()
}

/// By video, by pictures and by an agent, on a page as wide as the phone and on
/// one that it shows small. No drag, no scroll and no pinch is a tap.
#[tokio::test]
async fn a_tap_is_in_the_film_and_nowhere_else() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    if !has_ffmpeg() {
        return;
    }
    let client = connect(&h).await;
    let frame = serve_html(format!("<!doctype html><body style='background:#fff'>{TELLS}").leak());
    for viewport in ["<meta name=viewport content='width=device-width'>", ""] {
        let page = format!(
            "<!doctype html>{viewport}<body style='margin:0;background:#fff'>\
             <iframe id=frame src='{}' width=200 height=100 style='display:block;border:0;margin:200px 0 0 40px'>\
             </iframe><button id=spot style='position:absolute;left:250px;top:300px;width:60px;height:40px;\
             border:0;background:#fff;color:#fff'>Buy</button><div style='height:3000px'></div>{HEARS}\
             <script>addEventListener('click', (e) => {{ window.clicked = e }}, true)</script>",
            other_site(&frame)
        );
        let (id, watcher) = phone_by_video(&client, &serve_html(page.leak())).await;
        wait_for(&client, &id, "document.readyState === 'complete'").await;
        sleep(Duration::from_millis(500)).await;
        let zoom = evaluate(&client, &id, "visualViewport.scale").await;
        let zoom = zoom.as_f64().expect("a number");
        let session = json!({ "session_id": id });
        let start = json!({ "session_id": id, "by": "person" });
        let started = call(&client, "browser::recording::start", start).await;
        let began = Instant::now();
        assert_eq!(started["taps_drawn"], true, "{started}");
        sleep(Duration::from_millis(500)).await;

        let mouse = |messages: &str| {
            format!(
                "for (const [t, x, y] of {messages}) {{ ch.send(JSON.stringify({{ t, x, y, b: t === 'u' ? 0 : 1,\
                 button: 0, c: 1 }})); await wait(30) }}"
            )
        };
        let (x, y) = (140.0 * zoom, 250.0 * zoom);
        let on_frame = format!("send('s', [[1, {x}, {y}]], 0); await wait(60); send('e', [], 60)");
        let mut gestures = vec![(on_frame, Some((x, y)))];
        // What the page is as wide as has nothing to do with these.
        gestures.extend((zoom == 1.0).then_some([
            ("send('s', [[1, 100, 400]], 0); await wait(60); send('e', [], 60)".to_string(), Some((100.0, 400.0))),
            (mouse("[['d', 300, 500], ['m', 303, 500], ['u', 303, 500]]"), Some((300.0, 500.0))),
            (mouse("[['d', 60, 420], ['m', 160, 480], ['u', 60, 420]]"), None),
            ("send('s', [[1, 90, 500], [2, 200, 500]], 0); await wait(60); send('e', [[2, 200, 500]], 60);\
              send('e', [], 70)".to_string(), None),
            ("send('s', [[1, 60, 600]], 0); for (let i = 1; i <= 10; i++) { await wait(16);\
              send('m', [[1, 60, 600 - i * 12]], i * 16) } await wait(150); send('e', [], 330)".to_string(), None),
        ]).into_iter().flatten());
        let mut done = Vec::new();
        for (gesture, place) in gestures {
            let at = began.elapsed().as_secs_f64();
            move_fingers(&client, &watcher, &gesture).await;
            sleep(Duration::from_millis(150)).await;
            let live = call(&client, "browser::frame", session.clone()).await;
            let grey = darkest(live["frame"].as_str().expect("a picture"));
            assert!(grey > 200, "the live view has the mark: {grey}");
            done.push((gesture, at, place));
            sleep(Duration::from_millis(900)).await;
        }
        // In the page's own pixels, by whom it may be.
        for by in ["person", "agent"] {
            let at = began.elapsed().as_secs_f64();
            let act = json!({ "session_id": id, "action": "click", "x": 200, "y": 420, "by": by });
            call(&client, "browser::act", act).await;
            let shot = call(&client, "browser::screenshot", session.clone()).await;
            let shot = shot["content"][0]["data"].as_str().expect("a screenshot");
            assert!(darkest(shot) > 200, "a screenshot has the mark");
            done.push((by.to_string(), at, Some((200.0 * zoom, 420.0 * zoom))));
            sleep(Duration::from_millis(900)).await;
        }
        // And in those of a page that two fingers made larger, and moved in that.
        if zoom == 1.0 {
            let pinch = "send('s', [[1, 180, 330], [2, 220, 370]], 0); for (let i = 1; i <= 10; i++) { await wait(16);\
                send('m', [[1, 180 - i * 5, 330 - i * 5], [2, 220 + i * 5, 370 + i * 5]], i * 16) } await wait(150); send('e', [], 330)";
            move_fingers(&client, &watcher, pinch).await;
            let is_in = "visualViewport.scale > 1.2 && visualViewport.offsetTop > 20";
            wait_for(&client, &id, is_in).await;
            sleep(Duration::from_millis(900)).await;
            let elements = call(&client, "browser::elements", session.clone()).await;
            let mut elements = elements["elements"].as_array().expect("elements").iter();
            let button = elements.find(|element| element["label"] == "Buy");
            let button = button.expect("a button")["ref"].clone();
            // Below the frame, wherever the page was scrolled to before.
            for mut act in [json!({ "x": 60, "y": 300 }), json!({ "ref": button })] {
                let place = act.to_string();
                act["session_id"] = json!(id);
                act["action"] = json!("click");
                let at = began.elapsed().as_secs_f64();
                evaluate(&client, &id, "window.clicked = null; true").await;
                let acted = call(&client, "browser::act", act).await;
                assert_eq!(acted["ok"], true, "{acted}");
                wait_for(&client, &id, "!!window.clicked").await;
                let shown = "(() => { const { scale, offsetLeft, offsetTop } = visualViewport;\
                    const by = (x, y) => [(x - offsetLeft) * scale, (y - offsetTop) * scale];\
                    return by(clicked.clientX, clicked.clientY) })()";
                let shown = evaluate(&client, &id, shown).await;
                let side = |i: usize| shown[i].as_f64().expect("a number");
                done.push((place, at, Some((side(0), side(1)))));
                sleep(Duration::from_millis(900)).await;
            }
        }
        let stopped = call(&client, "browser::recording::stop", session.clone()).await;
        assert_eq!(stopped["recording"]["taps_drawn"], true, "{stopped}");
        let heard = evaluate(
            &client,
            &id,
            "heard.filter((what) => /click/.test(what)).join()",
        )
        .await;
        assert!(
            heard.as_str().unwrap().contains("click  100 "),
            "in the frame: {heard}"
        );
        let film = Film::of(&stopped["recording"]);
        for (gesture, at, place) in done {
            eprintln!("zoom {zoom}, at {at:.2}: {gesture}");
            match place {
                Some(place) => film.is_marked(at, place),
                None => assert_eq!(film.marks(at), [], "{gesture}"),
            }
        }
        call(&client, "browser::sessions::stop", session).await;
        call(
            &client,
            "browser::sessions::stop",
            json!({ "session_id": watcher }),
        )
        .await;
    }
    client.shutdown_async().await;
}

/// An agent's film does not tell what a person presses, whoever has the page, and
/// is not a person's by saying so. And it is the agent's: who stops it takes it from
/// nobody.
#[tokio::test]
async fn an_agents_film_is_its_own_and_keeps_what_a_person_presses_to_themselves() {
    let Some(mut shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    if !has_ffmpeg() {
        return;
    }
    let white = "<!doctype html><body style='margin:0;background:#fff'><div style='height:900px'></div>\
        <script>window.clicks = 0; addEventListener('click', () => clicks++)</script>";
    shop.id = open(&shop.client, &serve_html(white)).await;
    let watcher = open(&shop.client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": shop.id, "viewer_id": "desk", "scale": 1 });
    watch(&shop.client, &watcher, &viewer).await;
    wait_for(&shop.client, &watcher, "window.ch?.readyState === 'open'").await;
    let mut told = shop.hears("browser::on-recording-changed").await;
    let agent = Agent(&shop, "s_1");
    let by_agent = json!({ "kind": "agent", "conversation": { "id": "s_1" } });
    let by_person = json!({ "kind": "person" });
    let click = |x: u32, y: u32| json!({ "action": "click", "x": x, "y": y });

    let says_person = json!({ "by": "person" });
    let started = agent.calls("browser::recording::start", says_person).await;
    let began = Instant::now();
    assert_eq!(started["started_by"], by_agent, "{started}");
    assert_eq!(told.recv().await.unwrap()["started_by"], by_agent);
    sleep(Duration::from_millis(300)).await;
    // While nobody has the page, by pictures and by video, and while it is theirs.
    shop.person("browser::act", click(100, 100)).await;
    let mouse = "for (const t of ['d', 'u']) ch.send(JSON.stringify({ t, x: 200, y: 100,\
        b: t === 'd' ? 1 : 0, button: 0, c: 1 }))";
    move_fingers(&shop.client, &watcher, mouse).await;
    wait_for(&shop.client, &shop.id, "clicks === 2").await;
    shop.take().await;
    shop.person("browser::act", click(300, 100)).await;
    shop.give_back().await;
    sleep(Duration::from_millis(900)).await;
    let at = began.elapsed().as_secs_f64();
    agent.calls("browser::act", click(200, 200)).await;
    sleep(Duration::from_millis(900)).await;
    wait_for(&shop.client, &shop.id, "clicks === 4").await;

    // The person stops it, and begins one of their own.
    let first = shop.person("browser::recording::stop", json!({})).await;
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["recording"]["started_by"], by_agent, "{first}");
    let get = json!({ "recording_id": first["recording"]["recording_id"] });
    let got = call(&shop.client, "browser::recording::get", get).await;
    let moments = got["moments"].as_array().expect("moments");
    // `evaluate` of the test itself is an agent's too.
    let moments: Vec<_> = moments
        .iter()
        .filter(|one| one["kind"] != "script")
        .collect();
    let words: Vec<_> = moments
        .iter()
        .map(|one| one["text"].as_str().unwrap())
        .collect();
    assert_eq!(words, ["Pressed on the page"], "{got}");
    let late = moments[0]["at_ms"].as_f64().unwrap() / 1_000.0 - at;
    assert!((-0.1..0.6).contains(&late), "{got} at {at}");
    let film = Film::of(&first["recording"]);
    let before = film.pictures.iter().take((at * 15.0) as usize);
    assert_eq!(before.filter_map(|picture| film.mark(picture)).count(), 0);
    film.is_marked(at, (200.0, 200.0));
    let again = shop.person("browser::recording::stop", json!({})).await;
    assert_eq!(again["ok"], false, "{again}");
    let started = shop.person("browser::recording::start", json!({})).await;
    let began = Instant::now();
    assert_eq!(started["started_by"], by_person, "{started}");
    sleep(Duration::from_millis(300)).await;

    // The agent's own stop has the agent's film, and ends no other.
    let late = agent.calls("browser::recording::stop", json!({})).await;
    assert_eq!(late["ok"], true, "{late}");
    assert_eq!(late["path"], first["path"]);
    let list = agent.calls("browser::recording::list", json!({})).await;
    let list = list["recordings"].as_array().expect("a list").clone();
    let seen: Vec<_> = list
        .iter()
        .map(|one| (&one["state"], &one["started_by"]))
        .collect();
    let (recording, ready) = (json!("recording"), json!("ready"));
    assert_eq!(seen, [(&recording, &by_person), (&ready, &by_agent)]);

    // A person's own film has all that they press.
    shop.take().await;
    let at = began.elapsed().as_secs_f64();
    shop.person("browser::act", click(300, 300)).await;
    sleep(Duration::from_millis(1_000)).await;
    // A click that is none; a button that the host let go, as its viewer was lost for
    // a while; one let go on a page of another size than it was pressed on.
    let nowhere = began.elapsed().as_secs_f64();
    let mut none = shop.on(&shop.id, click(300, 300));
    none["button"] = json!("no such button");
    none["by"] = json!("person");
    let refused = try_call(&shop.client, "browser::act", none).await;
    assert!(refused.is_err(), "{refused:?}");
    let button = |kind: &str| {
        format!(
            "ch.send(JSON.stringify({{ t: '{kind}', x: 300, y: 300, b: 0, button: 0, c: 1 }})); await wait(50)"
        )
    };
    move_fingers(&shop.client, &watcher, &button("d")).await;
    in_host(
        &shop.h,
        "for (const stream of streams.values()) letGo(stream)",
    )
    .await;
    move_fingers(&shop.client, &watcher, &(button("u") + ";" + &button("d"))).await;
    let larger = json!({ "width": 1600, "height": 1000 });
    shop.person("browser::resize", larger).await;
    sleep(Duration::from_millis(300)).await;
    move_fingers(&shop.client, &watcher, &button("u")).await;
    sleep(Duration::from_millis(1_000)).await;
    // Pressed before there is a picture of the page as it is now, or after.
    let at_once = began.elapsed().as_secs_f64();
    let as_before = json!({ "width": 1280, "height": 800 });
    shop.person("browser::resize", as_before).await;
    shop.person("browser::act", click(640, 400)).await;
    sleep(Duration::from_millis(1_000)).await;
    let own = shop.person("browser::recording::stop", json!({})).await;
    assert_eq!(own["recording"]["started_by"], by_person, "{own}");
    let film = Film::of(&own["recording"]);
    film.is_marked(at, (300.0, 300.0));
    assert_eq!(film.marks_between(nowhere, at_once), []);
    for (x, y) in film.marks(at_once) {
        let is_there = x.abs_diff(640) < 4 && y.abs_diff(400) < 4;
        assert!(is_there, "a mark at {x} {y}");
    }
    let none = agent.calls("browser::recording::stop", json!({})).await;
    assert_eq!(none["ok"], false, "{none}");
    let get = json!({ "recording_id": own["recording"]["recording_id"] });
    let got = call(&shop.client, "browser::recording::get", get).await;
    assert_eq!(got["recording"]["started_by"], by_person, "{got}");
    shop.client.shutdown_async().await;
}
