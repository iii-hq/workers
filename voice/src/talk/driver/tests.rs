use std::sync::Mutex as StdMutex;

use super::*;
use crate::talk::{LookUpStep, machine};

/// The service's end of a link.
struct Service {
    history: Vec<Value>,
    hears: mpsc::UnboundedReceiver<ToLink>,
    says: mpsc::UnboundedSender<FromLink>,
}

impl Service {
    async fn hears(&mut self) -> ToLink {
        let heard = tokio::time::timeout(Duration::from_secs(60), self.hears.recv());
        heard.await.expect("in time").expect("the link is open")
    }

    /// The next text that it is told.
    async fn told(&mut self) -> (How, String) {
        loop {
            if let ToLink::Tell { how, text, .. } = self.hears().await {
                return (how, text);
            }
        }
    }

    fn says(&self, what: FromLink) {
        self.says.send(what).expect("somebody hears it");
    }

    /// Hears the goodbye and answers it.
    async fn closes(mut self, seconds: f64) {
        while self.hears.recv().await.is_some() {}
        self.says(FromLink::Ended(LinkEnd {
            seconds: Some(seconds),
            settled: true,
            refused: false,
            problem: None,
        }));
    }
}

/// A side chat, a service and an app, by hand.
#[derive(Default)]
struct Fake {
    did: StdMutex<Vec<String>>,
    events: StdMutex<Vec<TalkEvent>>,
    links: StdMutex<Vec<Service>>,
    digest: StdMutex<Digest>,
    /// A turn runs in the side chat.
    busy: StdMutex<bool>,
    waits: StdMutex<Vec<Approval>>,
    /// Sends fail.
    broken: bool,
    /// No link opens.
    offline: StdMutex<bool>,
}

impl Fake {
    fn did(&self, what: String) {
        self.did.lock().unwrap().push(what);
    }

    /// The newest link, once it is there.
    async fn service(&self) -> Service {
        until(|| self.links.lock().unwrap().pop()).await
    }

    async fn event<T>(&self, look: impl Fn(&TalkEvent) -> Option<T>) -> T {
        until(|| self.events.lock().unwrap().iter().find_map(&look)).await
    }

    async fn does(&self, what: &str) {
        until(|| {
            self.did
                .lock()
                .unwrap()
                .iter()
                .any(|it| it == what)
                .then_some(())
        })
        .await;
    }
}

async fn until<T>(look: impl Fn() -> Option<T>) -> T {
    let found = async {
        loop {
            if let Some(found) = look() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(400), found)
        .await
        .expect("it happens")
}

#[async_trait]
impl World for Fake {
    async fn link(&self, history: Vec<Value>) -> Result<Link, Box<Problem>> {
        if *self.offline.lock().unwrap() {
            let service = trouble::service("openai", None);
            return Err(Box::new(trouble::problem(service, Why::Offline)));
        }
        let (to, hears) = mpsc::unbounded_channel();
        let (says, from) = mpsc::unbounded_channel();
        self.links.lock().unwrap().push(Service {
            history,
            hears,
            says,
        });
        Ok(Link { to, from })
    }
    async fn digest(&self, after: Option<&Value>) -> Result<Digest, String> {
        if let Some(after) = after {
            self.did(format!("news after {after}"));
        }
        Ok(self.digest.lock().unwrap().clone())
    }
    async fn before(&self) -> Vec<(Speaker, String)> {
        Vec::new()
    }
    async fn send(&self, text: &str, key: &str) -> Result<Took, NotSent> {
        self.did(format!("send {key}: {text}"));
        if self.broken {
            tokio::time::sleep(Duration::from_millis(500)).await;
            return Err(NotSent::Failed(Box::new(look_up_failed("boom"))));
        }
        *self.busy.lock().unwrap() = true;
        Ok(Took::Turn("turn_1".into()))
    }
    async fn settle(&self, key: &str) -> Result<(), String> {
        self.did(format!("settle {key}"));
        Ok(())
    }
    async fn take_back(&self, key: &str) -> Result<bool, String> {
        self.did(format!("take back {key}"));
        *self.busy.lock().unwrap() = false;
        Ok(!self.broken)
    }
    async fn said(
        &self,
        _id: &str,
        who: Speaker,
        text: &str,
        _answers: Option<&str>,
    ) -> Result<bool, String> {
        if *self.busy.lock().unwrap() {
            return Ok(false);
        }
        self.did(format!("{who:?}: {text}"));
        Ok(true)
    }
    async fn reply(&self, _turn: &str) -> Vec<Message> {
        vec![]
    }
    async fn waiting(&self) -> Result<Vec<Approval>, String> {
        Ok(self.waits.lock().unwrap().clone())
    }
    async fn emit(&self, event: TalkEvent) {
        self.events.lock().unwrap().push(event);
    }
}

struct Talking {
    world: Arc<Fake>,
    talk: Talk,
    runs: tokio::task::JoinHandle<()>,
    seq: u64,
}

impl Talking {
    /// What an app does with its microphone.
    async fn push(&mut self, pcm: Vec<u8>) -> TalkState {
        self.seq += 1;
        self.talk.push(self.seq, pcm, false).await.unwrap()
    }

    /// So many seconds of a silent microphone.
    async fn silence(&mut self, secs: u32) {
        for _ in 0..secs {
            tokio::time::sleep(Duration::from_secs(1)).await;
            self.push(vec![0; 320]).await;
        }
    }

    fn note(&self, note: Note) {
        let _ = self.talk.notes.send(note);
    }
}

const RULES: Rules = Rules {
    sample_rate: 16_000,
    idle_secs: 60.0,
    limit_secs: 1_800.0,
    usd_per_minute: Some(0.05),
    before_secs: 0.0,
    own: false,
};

async fn talking(world: Fake) -> (Talking, Service) {
    talking_by(RULES, world).await
}

async fn talking_by(rules: Rules, world: Fake) -> (Talking, Service) {
    let world = Arc::new(world);
    let before = vec![(Speaker::Person, "Before.".to_string())];
    let seen: Arc<dyn World> = world.clone();
    let opened = open(&seen, &before, vec![]).await.unwrap();
    let (notes, inbox) = mpsc::unbounded_channel();
    let (state_tx, state) = watch::channel(TalkState::Connecting);
    let (over_tx, over) = watch::channel(None);
    let machine = Machine::new("k_1".into(), "s_side".into(), rules);
    let run = Run::new(seen, machine, notes.clone(), before, state_tx, over_tx);
    let runs = tokio::spawn(run.run(opened, inbox));
    let talk = Talk {
        id: "k_1".into(),
        token: "t".into(),
        session_id: "s_side".into(),
        line: Line::default(),
        notes,
        observers: vec![],
        state,
        over,
    };
    let service = world.service().await;
    let talking = Talking {
        world,
        talk,
        runs,
        seq: 0,
    };
    (talking, service)
}

fn answer(text: &str) -> Note {
    Note::Messages(vec![Message {
        entry_id: "e_turn_1_0".into(),
        turn_id: Some("turn_1".into()),
        text: text.into(),
        complete: true,
        fresh: true,
        ..Message::default()
    }])
}

#[tokio::test(start_paused = true)]
async fn the_microphone_goes_to_the_service_and_its_voice_to_the_app() {
    let (mut talking, mut service) = talking(Fake::default()).await;
    talking.push(vec![1, 2]).await;
    assert_eq!(service.hears().await, ToLink::Sound(vec![1, 2]));
    talking.push(vec![]).await;
    talking.push(vec![]).await;
    talking.push(vec![3, 4]).await;
    // Muted once, and heard again before its next sound.
    assert_eq!(service.hears().await, ToLink::Mute);
    assert_eq!(service.hears().await, ToLink::Unmute);
    assert_eq!(service.hears().await, ToLink::Sound(vec![3, 4]));

    // What comes together leaves together, and before the words after it.
    let loud = 9_000i16.to_le_bytes().repeat(100);
    service.says(FromLink::Sound(loud.clone()));
    service.says(FromLink::Sound(loud.clone()));
    service.says(FromLink::Spoken("Oi.".into()));
    let (at, sound) = talking
        .world
        .event(|e| Some((e.seq, e.sound_base64.clone()?)))
        .await;
    let sound = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, sound);
    assert_eq!(sound.unwrap(), loud.repeat(2));
    let line = talking.world.event(|e| e.line.as_ref().map(|_| e.seq));
    assert!(line.await > at);
    assert_eq!(talking.push(vec![0, 0]).await, TalkState::Speaking);
    assert!(talking.talk.hush().await.unwrap() >= at);
    assert_eq!(service.told().await.1, prompt::HUSH);
}

#[tokio::test(start_paused = true)]
async fn a_request_is_looked_up_told_and_written_and_the_bill_is_the_services() {
    let (talking, mut service) = talking(Fake::default()).await;
    let world = talking.world.clone();
    service.says(FromLink::Heard("O que quebrou?".into()));
    service.says(FromLink::Asks("item_1".into()));
    world.does("send k_1-1: O que quebrou?").await;
    world.does("settle k_1-1").await;
    talking.note(answer("Foi o do login."));
    assert_eq!(
        service.told().await,
        (How::Answer, "Foi o do login.".into())
    );
    service.says(FromLink::Spoken("Quebrou o do login.".into()));
    service.says(FromLink::Used(12.0));
    until(|| {
        let events = world.events.lock().unwrap();
        events.iter().find_map(|e| e.bill.as_ref().map(|_| ()))
    })
    .await;

    // The person closes it, and the turn still runs.
    let closes = tokio::spawn(service.closes(14.5));
    let over = talking.talk.end(TalkOver::Stopped).await;
    closes.await.unwrap();
    assert_eq!(over.reason, TalkOver::Stopped);
    assert_eq!((over.bill.seconds, over.bill.settled), (14.5, true));
    assert_eq!(
        talking.talk.push(9, vec![], false).await,
        Err(Refused::Ended(over))
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    let voice = "Voice: Quebrou o do login.";
    assert!(!world.did.lock().unwrap().iter().any(|did| did == voice));
    // Once it ends, what the voice said is written too, and all is over.
    *world.busy.lock().unwrap() = false;
    talking.note(Note::TurnEnded {
        turn: "turn_1".into(),
        end: TurnEnd::Whole,
    });
    world.does(voice).await;
    talking.runs.await.unwrap();
    let steps = world.events.lock().unwrap();
    let steps = steps.iter().filter_map(|e| Some(e.look_up.as_ref()?.step));
    assert_eq!(
        steps.collect::<Vec<_>>(),
        [LookUpStep::Started, LookUpStep::Answered]
    );
}

#[tokio::test(start_paused = true)]
async fn a_send_that_failed_is_a_line_of_the_talk() {
    let world = Fake {
        broken: true,
        ..Fake::default()
    };
    let (talking, service) = talking(world).await;
    service.says(FromLink::Heard("O que quebrou".into()));
    service.says(FromLink::Asks("item_1".into()));
    talking.world.does("send k_1-1: O que quebrou").await;
    // It ends before the send is answered.
    talking.note(Note::End(TalkOver::Stopped));
    let closes = tokio::spawn(service.closes(1.0));
    // Nothing of it is a message, so it is written.
    talking.world.does("Person: O que quebrou").await;
    closes.await.unwrap();
    talking.runs.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_link_that_breaks_is_opened_again_with_what_was_said() {
    let world = Fake::default();
    *world.digest.lock().unwrap() = Digest {
        text: Some("They fix a login.".into()),
        position: Some(json!({ "n": 4, "entry_id": "e_4" })),
        waits: false,
    };
    let (mut talking, service) = talking(world).await;
    let world = talking.world.clone();
    assert_eq!(
        service.history,
        [
            json!({ "role": "developer", "text": "They fix a login." }),
            json!({ "role": "user", "text": "Before." })
        ]
    );
    service.says(FromLink::Heard("Oi.".into()));
    service.says(FromLink::Spoken("Oi!".into()));
    for _ in 0..7 {
        talking.silence(9).await;
        service.says(FromLink::Heard("Hm.".into()));
    }
    // What the conversation did is asked from where it was read to.
    world.does(r#"news after {"entry_id":"e_4","n":4}"#).await;
    drop(service);
    let next = world.service().await;
    let said: Vec<_> = next.history[1..].iter().map(|it| &it["text"]).collect();
    assert_eq!(said, ["Before.", "Oi.", "Oi!", "Hm.Hm.Hm.Hm.Hm.Hm.Hm."]);
    talking.silence(1).await;
    let state = *talking.talk.state.borrow();
    assert_eq!(state, TalkState::Listening);

    // It breaks at once, and no other opens for ever.
    drop(next);
    talking.runs.await.unwrap();
    assert_eq!(talking.talk.ended().unwrap().reason, TalkOver::Lost);
}

#[tokio::test(start_paused = true)]
async fn a_link_that_does_not_open_again_ends_the_talk_and_says_why() {
    let (mut talking, service) = talking(Fake::default()).await;
    for _ in 0..7 {
        talking.silence(9).await;
        service.says(FromLink::Heard("Oi. ".into()));
    }
    *talking.world.offline.lock().unwrap() = true;
    drop(service);
    let problem = talking
        .world
        .event(|e| Some((e.reason?, e.problem.clone()?)));
    let (reason, problem) = problem.await;
    assert_eq!((reason, &*problem.code), (TalkOver::Lost, "talk_offline"));
}

#[tokio::test(start_paused = true)]
async fn a_card_nobody_told_of_is_still_seen() {
    let (mut talking, mut service) = talking(Fake::default()).await;
    talking.world.waits.lock().unwrap().push(Approval {
        item_id: "n1".into(),
        ..Approval::default()
    });
    talking.silence(6).await;
    assert_eq!(service.told().await.1, prompt::WAITS_FOR_TAP);
    assert_eq!(talking.push(vec![0, 0]).await, TalkState::NeedsTap);
}

// Prevents: "That ended without an answer" over a card that still waits, and an
// answer after the tap that nobody hears.
#[tokio::test(start_paused = true)]
async fn a_card_is_told_once_and_what_comes_after_the_tap_too_whoever_has_the_chat() {
    let writes = |turn: &str, n: u8, text: &str| {
        let message = json!({ "entry_id": format!("e_{turn}_{n}"), "origin": { "turn_id": turn },
            "message": { "role": "assistant", "streaming": false,
                "content": [{ "type": "text", "text": text }] } });
        ("session::on-message-added", message)
    };
    let began = |turn: &str| {
        let event = json!({ "turn_id": turn, "entry_id": "e_idem_the_answer" });
        ("harness::on-turn-started", event)
    };
    let ended = |turn: &str, open_asks: u8| {
        let event = json!({ "turn_id": turn, "status": "completed", "terminal": true,
            "open_asks": open_asks });
        ("harness::on-turn-completed", event)
    };
    let in_its_turn = vec![writes("turn_1", 1, "It is paused."), ended("turn_1", 0)];
    let in_the_next = vec![
        began("turn_2"),
        writes("turn_2", 0, "It is paused."),
        ended("turn_2", 0),
    ];
    let its_end = vec![ended("turn_1", 1)];
    // What each tells as something waits, and after the tap: a yes, a no and a
    // choice look the same from here, and so does one made on another device.
    // With words before the card, or none.
    for (harness, before, asks, goes_on) in [
        ("iii, at a call", "I'll pause it.", vec![], &in_its_turn),
        (
            "iii, that asks",
            "There are two.",
            its_end.clone(),
            &in_the_next,
        ),
        (
            "Claude Code",
            "I'll pause it.",
            its_end.clone(),
            &in_the_next,
        ),
        ("Claude Code", "", its_end, &in_the_next),
        ("Codex", "", vec![], &in_its_turn),
    ] {
        let own = Rules { own: true, ..RULES };
        let (mut talking, mut service) = talking_by(own, Fake::default()).await;
        let world = talking.world.clone();
        let tells = |talking: &Talking, events: Vec<(&str, Value)>| {
            for (function_id, event) in events {
                talking.note(read_event(function_id, &event).expect("it is heard"));
            }
        };
        service.says(FromLink::Heard("Pause the backup.".into()));
        service.says(FromLink::Asks("item_1".into()));
        talking.silence(2).await;
        world.does("send k_1-1: Pause the backup.").await;

        tells(&talking, vec![writes("turn_1", 0, before)]);
        world.waits.lock().unwrap().push(Approval {
            item_id: "n1".into(),
            ..Approval::default()
        });
        let look = ("harness::on-needs-you", json!({}));
        tells(&talking, [vec![look.clone()], asks].concat());
        talking.silence(30).await;
        assert_eq!(*talking.talk.state.borrow(), TalkState::NeedsTap);
        world.waits.lock().unwrap().clear();
        tells(&talking, vec![look]);
        talking.silence(1).await;
        tells(&talking, goes_on.clone());
        talking.silence(20).await;

        let mut told = Vec::new();
        while let Ok(heard) = service.hears.try_recv() {
            if let ToLink::Tell { how, text, .. } = heard {
                told.push((how, text));
            }
        }
        let mut said = vec![
            (How::Answer, before.to_string()),
            (How::Answer, prompt::WAITS_FOR_TAP.into()),
            (How::Progress, prompt::TAPPED.into()),
            (How::Answer, "It is paused.".into()),
        ];
        said.retain(|(_, text)| !text.is_empty());
        assert_eq!(told, said, "{harness}");
        let events = world.events.lock().unwrap();
        let steps = events.iter().filter_map(|e| Some(e.look_up.as_ref()?.step));
        assert_eq!(
            steps.collect::<Vec<_>>(),
            [LookUpStep::Started, LookUpStep::Answered],
            "{harness}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn an_app_that_goes_away_closes_the_link() {
    let (talking, mut service) = talking(Fake::default()).await;
    let gone = async { while service.hears.recv().await.is_some() {} };
    let wait = Duration::from_secs_f64(machine::NO_AUDIO_SECS + 1.0);
    tokio::time::timeout(wait, gone).await.expect("it closes");
    assert_eq!(talking.talk.ended().unwrap().reason, TalkOver::AppGone);
}

#[tokio::test]
async fn a_talk_begins_with_the_end_of_what_was_said() {
    let long = "x".repeat(prompt::TAIL_CHARS - 10);
    let before = [
        (Speaker::Person, "too long ago".to_string()),
        (Speaker::Voice, long.clone()),
    ];
    let fake = Arc::new(Fake::default());
    let world: Arc<dyn World> = fake.clone();
    open(&world, &before, vec![(Speaker::Person, "Oi.".into())])
        .await
        .unwrap();
    let history = fake.service().await.history;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0]["text"], json!(long));
    assert_eq!(history[1], json!({ "role": "user", "text": "Oi." }));
}

#[test]
fn the_side_chat_is_read_as_it_is_kept() {
    let item = |role: &str, text: &str| {
        json!({ "entry_id": "e_1", "message": { "role": role,
            "content": [{ "type": "text", "text": text }] } })
    };
    assert_eq!(
        read_before(&item("user", " Oi. ")),
        Some((Speaker::Person, "Oi.".into()))
    );
    assert_eq!(
        read_before(&item("assistant", "Diga.")),
        Some((Speaker::Voice, "Diga.".into()))
    );
    assert_eq!(read_before(&item("function_result", "ls")), None);
    assert_eq!(read_before(&item("assistant", "")), None);
}

#[test]
fn the_events_of_the_side_chat_are_read() {
    let written = json!({ "entry_id": "e_1", "origin": { "turn_id": "t_1" }, "message": {
        "role": "assistant", "streaming": true,
        "content": [{ "type": "text", "text": "Oi" }] } });
    let Some(Note::Messages(messages)) = read_event("session::on-message-updated", &written) else {
        panic!("a message");
    };
    assert_eq!((&*messages[0].text, messages[0].complete), ("Oi", false));
    let ended = json!({ "turn_id": "t_1", "status": "failed" });
    assert!(matches!(
        read_event("harness::on-turn-completed", &ended),
        Some(Note::TurnEnded {
            end: TurnEnd::Failed,
            ..
        })
    ));
    let back = json!({ "entry_id": "e_idem_k_1-1" });
    assert!(matches!(
        read_event("harness::on-message-returned", &back),
        Some(Note::Returned(entry)) if entry == "e_idem_k_1-1"
    ));
    let goes_on = json!({ "turn_id": "t_1", "status": "completed", "terminal": false });
    assert!(matches!(
        read_event("harness::on-turn-completed", &goes_on),
        Some(Note::TurnEnded {
            end: TurnEnd::GoesOn,
            ..
        })
    ));
    // A question open, and a turn that didn't end on it.
    for (status, end) in [
        ("completed", TurnEnd::Asks),
        ("cancelled", TurnEnd::Whole),
        ("failed", TurnEnd::Failed),
    ] {
        let asks = json!({ "status": status, "terminal": true, "open_asks": 1 });
        assert_eq!(turn_end(&asks), end, "{status}");
    }
    let began = json!({ "turn_id": "t_2", "entry_id": "e_idem_k_1-2" });
    assert!(matches!(
        read_event("harness::on-turn-started", &began),
        Some(Note::TurnBegan { turn, entry: Some(entry) })
            if turn == "t_2" && entry == "e_idem_k_1-2"
    ));
    assert!(read_event("harness::on-ready", &ended).is_none());
}

#[test]
fn the_voices_stream_is_read() {
    let read = |message: Value| read_said(&message.to_string());
    assert_eq!(
        read(json!({ "type": "heard", "text": " Oi", "start_ms": 1, "end_ms": 2 })),
        Some(FromLink::Heard(" Oi".into()))
    );
    assert_eq!(
        read(json!({ "type": "asks", "id": "item_1" })),
        Some(FromLink::Asks("item_1".into()))
    );
    assert_eq!(
        read(json!({ "type": "usage", "seconds": 1.5 })),
        Some(FromLink::Used(1.5))
    );
    for other in [
        json!({ "type": "told", "id": "t1" }),
        json!({ "type": "new" }),
    ] {
        assert_eq!(read(other), None);
    }
    assert!(is_started(r#"{"type":"started","expires_at":1}"#));
    assert!(!is_started(r#"{"type":"heard","text":"started"}"#));
}

#[test]
fn how_a_link_ended_is_told_without_the_services_words() {
    let service = || trouble::service("openai", None);
    let end = link_end(
        Ok(json!({ "seconds": 3.5, "confirmed": true, "reason": "content" })),
        service(),
    );
    assert_eq!(
        (end.seconds, end.settled, end.refused),
        (Some(3.5), true, true)
    );
    assert_eq!(end.problem.unwrap().code, "talk_refused");
    let end = link_end(Err("provider/quota_exceeded: sk-1".into()), service());
    let problem = end.problem.unwrap();
    assert_eq!(problem.code, "talk_no_credit");
    assert!(!problem.to_string().contains("sk-1"));
    let end = link_end(Err("boom".into()), service());
    assert_eq!(end.problem.unwrap().code, "talk_lost");
    // What the engine sent was wrong: their connection was fine.
    let end = link_end(Err("provider/invalid_input: a text".into()), service());
    assert_eq!(end.problem.unwrap().code, "talk_broke");
}
