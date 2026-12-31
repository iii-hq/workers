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
        let first = (from * 15.0) as usize;
        let shown = self.pictures.iter().skip(first).take(15);
        shown.filter_map(|picture| self.mark(picture)).collect()
    }

    fn mark(&self, picture: &[u8]) -> Option<(usize, usize)> {
        let dark = picture.iter().enumerate().filter(|(_, grey)| **grey < 140);
        // The bar beside a page that scrolls is no mark.
        let dark = dark.map(|(at, _)| (at % self.width, at / self.width));
        let dark: Vec<_> = dark.filter(|(x, _)| x + 12 < self.width).collect();
        let middle = |side: fn(&(usize, usize)) -> usize| {
            let (from, to) = (dark.iter().map(side).min()?, dark.iter().map(side).max()?);
            assert!((30..=44).contains(&(to - from)), "{from} to {to} is dark");
            Some((from + to) / 2)
        };
        Some((middle(|at| at.0)?, middle(|at| at.1)?))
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
             </iframe><div style='height:3000px'></div>{HEARS}",
            other_site(&frame)
        );
        let (id, watcher) = phone_by_video(&client, &serve_html(page.leak())).await;
        wait_for(&client, &id, "document.readyState === 'complete'").await;
        sleep(Duration::from_millis(500)).await;
        let zoom = evaluate(&client, &id, "visualViewport.scale").await;
        let zoom = zoom.as_f64().expect("a number");
        let session = json!({ "session_id": id });
        let started = call(&client, "browser::recording::start", session.clone()).await;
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

/// An agent's film does not tell what a person presses while the page is theirs,
/// or a moment after. And it is the agent's: who stops it takes it from nobody.
#[tokio::test]
async fn an_agents_film_is_its_own_and_keeps_what_a_person_presses_to_themselves() {
    let Some(mut shop) = Shop::new().await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    if !has_ffmpeg() {
        return;
    }
    let white =
        "<!doctype html><body style='margin:0;background:#fff'><div style='height:900px'></div>";
    shop.id = open(&shop.client, &serve_html(white)).await;
    let mut told = shop.hears("browser::on-recording-changed").await;
    let agent = Agent(&shop, "s_1");
    let by_agent = json!({ "kind": "agent", "conversation": { "id": "s_1" } });
    let by_person = json!({ "kind": "person" });
    let click = |x: u32, y: u32| json!({ "action": "click", "x": x, "y": y });

    let started = agent.calls("browser::recording::start", json!({})).await;
    let began = Instant::now();
    assert_eq!(started["started_by"], by_agent, "{started}");
    assert_eq!(told.recv().await.unwrap()["started_by"], by_agent);
    let mut done = Vec::new();
    let press = async |x, y, shows, done: &mut Vec<_>| {
        done.push((
            began.elapsed().as_secs_f64(),
            (f64::from(x), f64::from(y)),
            shows,
        ));
        shop.person("browser::act", click(x, y)).await;
        sleep(Duration::from_millis(900)).await;
    };
    sleep(Duration::from_millis(300)).await;
    press(100, 100, true, &mut done).await;
    shop.take().await;
    press(200, 100, false, &mut done).await;
    shop.give_back().await;
    press(300, 100, false, &mut done).await;
    sleep(Duration::from_millis(1_500)).await;
    press(400, 100, true, &mut done).await;
    let ask = json!({ "instructions": "Type your PIN", "timeout_ms": 400 });
    let asked = agent.calls("browser::handoff", ask).await;
    press(100, 200, false, &mut done).await;
    let confirmed = json!({ "handoff_id": asked["handoff_id"] });
    shop.person("browser::handoff::confirm", confirmed).await;
    sleep(Duration::from_millis(2_100)).await;
    done.push((began.elapsed().as_secs_f64(), (200.0, 200.0), true));
    agent.calls("browser::act", click(200, 200)).await;
    sleep(Duration::from_millis(900)).await;

    // The person stops it, and begins one of their own.
    let first = shop.person("browser::recording::stop", json!({})).await;
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["recording"]["started_by"], by_agent, "{first}");
    let get = json!({ "recording_id": first["recording"]["recording_id"] });
    let got = call(&shop.client, "browser::recording::get", get).await;
    let moments = got["moments"].as_array().expect("moments");
    let words: Vec<_> = moments
        .iter()
        .map(|one| one["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        words,
        ["Pressed", "Pressed", "Pressed on the page"],
        "{got}"
    );
    let shown = done.iter().filter(|(_, _, shows)| *shows);
    for (moment, (at, _, _)) in moments.iter().zip(shown) {
        let late = moment["at_ms"].as_f64().unwrap() / 1_000.0 - at;
        assert!((-0.1..0.6).contains(&late), "{moment} at {at}");
    }
    let film = Film::of(&first["recording"]);
    for (at, place, shows) in done {
        match shows {
            true => film.is_marked(at, place),
            false => assert_eq!(film.marks(at), [], "{place:?}"),
        }
    }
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
    let own = shop.person("browser::recording::stop", json!({})).await;
    assert_eq!(own["recording"]["started_by"], by_person, "{own}");
    Film::of(&own["recording"]).is_marked(at, (300.0, 300.0));
    let none = agent.calls("browser::recording::stop", json!({})).await;
    assert_eq!(none["ok"], false, "{none}");
    let get = json!({ "recording_id": own["recording"]["recording_id"] });
    let got = call(&shop.client, "browser::recording::get", get).await;
    assert_eq!(got["recording"]["started_by"], by_person, "{got}");
    shop.client.shutdown_async().await;
}
