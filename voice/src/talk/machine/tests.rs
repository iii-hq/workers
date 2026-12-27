use super::*;

/// A talk driven by hand: each step says when, and what happened.
struct Talk {
    machine: Machine,
    last_seq: u64,
    at: f64,
}

const RULES: Rules = Rules {
    sample_rate: 16_000,
    idle_secs: 60.0,
    limit_secs: 1_800.0,
    usd_per_minute: Some(0.05),
    before_secs: 0.0,
    own: false,
};

type Took = (Vec<TalkEvent>, Vec<Effect>);

impl Talk {
    fn new() -> Self {
        Self::with(RULES)
    }

    fn with(rules: Rules) -> Self {
        let mut talk = Self {
            machine: Machine::new("k_1".into(), "s_side".into(), rules),
            last_seq: 0,
            at: 0.0,
        };
        let (events, effects) = talk.now(Machine::linked);
        assert_eq!(events[0].state, TalkState::Listening);
        assert_eq!(effects, [Effect::Look]);
        talk
    }

    fn now(&mut self, step: impl FnOnce(&mut Machine)) -> Took {
        step(&mut self.machine);
        let (events, effects) = self.machine.take();
        for event in &events {
            self.last_seq += 1;
            assert_eq!(event.seq, self.last_seq, "one event after the other");
            assert_eq!((&*event.talk_id, &*event.session_id), ("k_1", "s_side"));
        }
        (events, effects)
    }

    /// `secs` go by, with a microphone that hears nobody.
    fn wait(&mut self, secs: f64) -> Took {
        let until = self.at + secs;
        let (mut events, mut effects) = (Vec::new(), Vec::new());
        while self.at < until {
            self.at = (self.at + 0.25).min(until);
            let at = self.at;
            let (more, then) = self.now(|m| {
                m.at(at);
                m.pushed(false, false);
                m.tick();
            });
            events.extend(more);
            effects.extend(then);
        }
        // What the conversation did is asked now and then, whatever goes on.
        effects.retain(|effect| *effect != Effect::News);
        (events, effects)
    }

    fn hears(&mut self, text: &str) -> Took {
        self.now(|m| m.heard(text))
    }

    /// The person says it, the model asks, and it is whole.
    fn asks_for(&mut self, text: &str) -> u64 {
        self.hears(text);
        let (_, effects) = self.now(|m| m.asks("item_1".into()));
        let number = sent(&effects).expect("it goes to the agent").0;
        self.now(|m| m.sent(number, Ok("turn_1".into())));
        let (_, effects) = self.wait(1.0);
        assert_eq!(effects, [Effect::Settle(number)]);
        number
    }

    fn write(&mut self, text: &str, complete: bool) -> Vec<Effect> {
        self.now(|m| m.messages(vec![reply("turn_1", text, complete)]))
            .1
    }
}

fn reply(turn: &str, text: &str, complete: bool) -> Message {
    Message {
        entry_id: format!("e_{turn}_0"),
        turn_id: Some(turn.into()),
        text: text.into(),
        complete,
        fresh: true,
        ..Message::default()
    }
}

fn card(id: &str) -> Approval {
    Approval {
        item_id: id.into(),
        kind: "permission".into(),
        ..Approval::default()
    }
}

fn sent(effects: &[Effect]) -> Option<(u64, &str)> {
    effects.iter().find_map(|effect| match effect {
        Effect::Send { number, text } => Some((*number, text.as_str())),
        _ => None,
    })
}

fn told(effects: &[Effect]) -> Vec<(How, Option<&str>, &str)> {
    let tells = effects.iter().filter_map(|effect| match effect {
        Effect::Tell { how, of, text, .. } => Some((*how, of.as_deref(), text.as_str())),
        _ => None,
    });
    tells.collect()
}

fn written(effects: &[Effect]) -> Vec<(Speaker, &str, Option<&str>)> {
    let writes = effects.iter().filter_map(|effect| match effect {
        Effect::Write {
            who, text, answers, ..
        } => Some((*who, text.as_str(), answers.as_deref())),
        _ => None,
    });
    writes.collect()
}

fn lines(events: &[TalkEvent]) -> Vec<&Line> {
    events.iter().filter_map(|e| e.line.as_ref()).collect()
}

fn steps(events: &[TalkEvent]) -> Vec<LookUpStep> {
    let steps = events.iter().filter_map(|e| Some(e.look_up.as_ref()?.step));
    steps.collect()
}

#[test]
fn a_request_goes_to_the_agent_and_its_answer_back_from_the_first_sentence() {
    let mut talk = Talk::new();
    talk.hears(" O que quebrou");
    let (events, effects) = talk.hears(" no último teste?");
    assert_eq!(lines(&events)[0].text, "O que quebrou no último teste?");
    assert!(effects.is_empty(), "the model may answer by itself");
    let (events, effects) = talk.now(|m| m.asks("item_1".into()));
    assert_eq!(sent(&effects), Some((1, "O que quebrou no último teste?")));
    let look_up = events[0].look_up.as_ref().unwrap();
    assert_eq!(look_up.step, LookUpStep::Started);
    assert_eq!(look_up.entry_id, "e_idem_k_1-1");
    assert_eq!(look_up.words, ["k_1-w1"]);
    assert_eq!(events[0].state, TalkState::LookingUp);

    // It reads and writes at once; nobody hears it before the phrase is whole.
    talk.now(|m| m.sent(1, Ok("turn_1".into())));
    let effects = talk.write("Foi o do login. Ele es", false);
    assert!(effects.is_empty(), "{effects:?}");
    let (_, effects) = talk.wait(1.0);
    assert_eq!(effects[0], Effect::Settle(1));
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_1"), "Foi o do login.")]
    );

    let effects = talk.write("Foi o do login. Ele espera 200 e recebe 401.", true);
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_1"), "Ele espera 200 e recebe 401.")]
    );
    let (_, effects) = talk.now(|m| m.turn_ended("turn_1", TurnEnd::Whole));
    assert_eq!(effects, [Effect::Fetch("turn_1".into())]);
    // The same again adds nothing.
    let whole = reply(
        "turn_1",
        "Foi o do login. Ele espera 200 e recebe 401.",
        true,
    );
    let (events, effects) = talk.now(|m| m.fetched("turn_1", vec![whole]));
    assert_eq!(steps(&events), [LookUpStep::Answered]);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(events[0].state, TalkState::Listening);
}

/// The person's own example: "Agenda para as 10h... não, pra as 12h".
#[test]
fn a_phrase_that_goes_on_takes_its_first_half_back() {
    let mut talk = Talk::new();
    talk.hears("Agenda para as 10h");
    let (_, effects) = talk.now(|m| m.asks("item_1".into()));
    assert_eq!(sent(&effects), Some((1, "Agenda para as 10h")));
    talk.now(|m| m.sent(1, Ok("turn_1".into())));
    talk.write("Agendado para as 10h.", true);
    let (_, effects) = talk.wait(0.75);
    assert!(effects.is_empty(), "nothing of it may run: {effects:?}");

    let (events, effects) = talk.hears("... não, pra as 12h");
    assert_eq!(effects, [Effect::TakeBack(1)]);
    // One text, the same line.
    assert_eq!(lines(&events)[0].id, "k_1-w1");
    assert_eq!(
        lines(&events)[0].text,
        "Agenda para as 10h... não, pra as 12h"
    );
    let (events, effects) = talk.now(|m| m.took_back(1, true));
    assert_eq!(steps(&events), [LookUpStep::TakenBack]);
    assert!(effects.is_empty(), "and nothing was told: {effects:?}");
    // The model may ask again for the rest; it is the same request.
    let (_, effects) = talk.now(|m| m.asks("item_2".into()));
    assert!(effects.is_empty(), "{effects:?}");

    let (events, effects) = talk.wait(1.0);
    assert_eq!(
        sent(&effects),
        Some((2, "Agenda para as 10h... não, pra as 12h"))
    );
    assert_eq!(steps(&events), [LookUpStep::Started]);
    talk.now(|m| m.sent(2, Ok("turn_2".into())));
    let (_, effects) = talk.wait(0.25);
    assert_eq!(effects, [Effect::Settle(2)]);
    let answer = vec![reply("turn_2", "Agendado para as 12h.", true)];
    let (_, effects) = talk.now(|m| m.messages(answer));
    // The answer of the first half is nowhere, and the last request gets it.
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_2"), "Agendado para as 12h.")]
    );
}

#[test]
fn words_that_come_too_late_to_change_a_request_are_another() {
    let mut talk = Talk::new();
    talk.hears("Roda os testes");
    talk.now(|m| m.asks("item_1".into()));
    talk.now(|m| m.sent(1, Ok("turn_1".into())));
    let (_, effects) = talk.hears(" e o lint");
    assert_eq!(effects, [Effect::TakeBack(1)]);
    talk.now(|m| m.asks("item_2".into()));
    let (events, _) = talk.now(|m| m.took_back(1, false));
    let texts: Vec<_> = lines(&events).iter().map(|l| (&*l.id, &*l.text)).collect();
    assert_eq!(
        texts,
        [("k_1-w1", "Roda os testes"), ("k_1-w2", "e o lint")]
    );
    let (_, effects) = talk.wait(1.0);
    assert_eq!(sent(&effects), Some((2, "e o lint")));
}

#[test]
fn a_loud_room_waits_longer_but_not_for_ever() {
    let mut talk = Talk::new();
    talk.hears("O que mudou?");
    talk.now(|m| m.asks("item_1".into()));
    let mut settled = None;
    for quarter in 1..=16 {
        let at = f64::from(quarter) * 0.25;
        let (_, effects) = talk.now(|m| {
            m.at(at);
            m.pushed(true, false);
            m.tick();
        });
        if effects.contains(&Effect::Settle(1)) {
            settled.get_or_insert(at);
        }
    }
    assert_eq!(settled, Some(LOUD_SETTLE_SECS));
}

// Prevents: a card for ten o'clock while "no," is on its way. The words come
// some 0.4 s after they are said, and after "no," the person takes a breath.
#[test]
fn what_was_heard_and_has_no_words_yet_is_waited_for() {
    let mut talk = Talk::new();
    talk.hears("Agenda para as dez horas");
    talk.now(|m| m.asks("item_1".into()));
    for tenth in 1..=15 {
        let (_, effects) = talk.now(|m| {
            m.at(f64::from(tenth) * 0.1);
            // "no," is said from 0.4 to 0.7.
            m.pushed((4..=7).contains(&tenth), false);
            m.tick();
        });
        assert!(!effects.contains(&Effect::Settle(1)), "at 0.{tenth}");
    }
    talk.hears(" não,");
    let (_, effects) = talk.now(|m| {
        m.at(2.0);
        m.tick();
    });
    assert!(!effects.contains(&Effect::Settle(1)));
}

// As the service sent them (2026-12-26): the voice begins before the person's
// last words are written down, and a phrase ends with a space by itself.
// Prevents: "Oi," / "bem" / "tudo" / "bem? ..." as four messages.
#[test]
fn words_written_down_late_go_on_with_what_the_person_said() {
    let mut talk = Talk::new();
    let mut seen = Vec::new();
    for (at, who, text) in [
        (3.0, Speaker::Person, "Oi, tudo bem"),
        (3.2, Speaker::Person, " "),
        (3.9, Speaker::Person, "? Você"),
        (4.4, Speaker::Person, " me ouve"),
        (4.5, Speaker::Voice, "Oi,"),
        (4.7, Speaker::Person, " bem"),
        (4.7, Speaker::Voice, " tudo"),
        (4.9, Speaker::Person, " "),
        (4.9, Speaker::Voice, " bem?"),
        (5.1, Speaker::Voice, " Tô te ouvindo."),
        (9.0, Speaker::Person, "Em uma frase"),
        (9.1, Speaker::Person, " "),
        (9.9, Speaker::Person, "do que trata?"),
    ] {
        let (events, _) = talk.now(|m| {
            m.at(at);
            match who {
                Speaker::Person => m.heard(text),
                Speaker::Voice => m.spoken(text),
            }
        });
        for line in lines(&events) {
            assert!(!line.text.is_empty(), "at {at}");
            match seen.iter_mut().find(|(id, _)| *id == line.id) {
                Some((_, had)) => *had = line.text.clone(),
                None => seen.push((line.id.clone(), line.text.clone())),
            }
        }
    }
    let texts: Vec<_> = seen.iter().map(|(_, text)| &**text).collect();
    assert_eq!(
        texts,
        [
            "Oi, tudo bem? Você me ouve bem",
            "Oi, tudo bem? Tô te ouvindo.",
            "Em uma frase do que trata?"
        ]
    );
}

#[test]
fn a_space_after_a_request_takes_nothing_back_and_a_late_word_does() {
    let mut talk = Talk::new();
    talk.hears("Agenda para as dez");
    talk.now(|m| m.asks("item_1".into()));
    talk.now(|m| m.sent(1, Ok("turn_1".into())));
    talk.now(|m| m.spoken("Vou ver."));
    let (events, effects) = talk.hears(" ");
    assert!(
        lines(&events).is_empty() && effects.is_empty(),
        "{effects:?}"
    );
    // Its line, though the voice spoke in between.
    let (events, effects) = talk.hears(" horas");
    assert_eq!(effects, [Effect::TakeBack(1)]);
    assert_eq!(
        (&*lines(&events)[0].id, &*lines(&events)[0].text),
        ("k_1-w1", "Agenda para as dez horas")
    );
}

// Prevents: a full stop that the service writes seconds later, for a noise in
// the room, as a message of the person's, or as a link that never idles.
#[test]
fn a_mark_without_a_word_is_nobody_speaking() {
    let mut talk = Talk::new();
    talk.hears("O que mudou");
    let (events, _) = talk.hears("?");
    assert_eq!(&*lines(&events)[0].text, "O que mudou?");
    talk.now(|m| m.asks("item_1".into()));
    talk.now(|m| m.sent(1, Ok("turn_1".into())));
    // Its request left: the words are the same, and it goes on.
    let (events, effects) = talk.hears("...");
    assert!(
        lines(&events).is_empty() && effects.is_empty(),
        "{effects:?}"
    );
    // And a word after it changes it, with what came in between.
    let (events, effects) = talk.hears(" no carrinho");
    assert_eq!(effects, [Effect::TakeBack(1)]);
    assert_eq!(&*lines(&events)[0].text, "O que mudou?... no carrinho");

    let mut talk = Talk::new();
    talk.hears("Certo.");
    talk.now(|m| m.spoken("Beleza."));
    let mut ended = None;
    for quarter in 1..=280 {
        let at = f64::from(quarter) * 0.25;
        let (events, _) = talk.now(|m| {
            m.at(at);
            m.pushed(false, false);
            if quarter % 40 == 0 {
                m.heard(".");
            }
            m.tick();
        });
        assert!(lines(&events).is_empty(), "at {at}");
        if events
            .iter()
            .any(|event| event.reason == Some(TalkOver::Idle))
        {
            ended = Some(at);
        }
    }
    assert_eq!(ended, Some(RULES.idle_secs));
}

// The person speaks over the voice, some time after their own last word: that
// is another thing they say.
#[test]
fn an_interruption_is_a_line_of_its_own() {
    let mut talk = Talk::new();
    talk.hears("O que mudou?");
    talk.now(|m| m.spoken("Primeiro o pagamento,"));
    talk.wait(TRAILING_WORDS_SECS);
    let (events, _) = talk.hears("Espera");
    assert_eq!(&*lines(&events)[0].text, "Espera");
    let (events, _) = talk.now(|m| m.spoken(" depois"));
    let voice = lines(&events)[0].id.clone();
    let (events, _) = talk.hears(", só o carrinho.");
    assert_eq!(&*lines(&events)[0].text, "Espera, só o carrinho.");
    let (events, _) = talk.now(|m| m.spoken(" o carrinho."));
    assert_eq!(
        (&lines(&events)[0].id, &*lines(&events)[0].text),
        (&voice, "depois o carrinho.")
    );
}

#[test]
fn words_that_come_after_their_request_still_go_with_it() {
    let mut talk = Talk::new();
    let (events, effects) = talk.now(|m| m.asks("item_1".into()));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(events[0].state, TalkState::LookingUp);
    talk.hears("Quem chama ");
    talk.hears("essa função?");
    let (_, effects) = talk.wait(1.0);
    assert_eq!(sent(&effects), Some((1, "Quem chama essa função?")));

    // None come: the model answers with what it has.
    let mut talk = Talk::new();
    talk.now(|m| m.asks("item_1".into()));
    let (_, effects) = talk.wait(LATE_WORDS_SECS);
    assert_eq!(
        told(&effects),
        [(
            How::Instruct,
            Some("item_1"),
            prompt::SIDE_CHAT.nothing_asked
        )]
    );
}

#[test]
fn a_yes_said_over_a_card_reaches_nobody() {
    let mut talk = Talk::new();
    talk.asks_for("Apaga a pasta dist");
    let (events, effects) = talk.now(|m| m.waiting(vec![card("n1"), card("n2")]));
    assert_eq!(events[0].state, TalkState::NeedsTap);
    assert_eq!(events[0].approval.as_ref().unwrap().item_id, "n1");
    assert_eq!(events[0].more_approvals, Some(1));
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_1"), prompt::WAITS_FOR_TAP)]
    );

    let (events, effects) = talk.hears("Sim, pode apagar");
    assert!(lines(&events)[0].not_delivered);
    assert!(effects.is_empty(), "{effects:?}");
    let (_, effects) = talk.now(|m| m.asks("item_2".into()));
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_2"), prompt::STILL_WAITS)]
    );
    assert_eq!(sent(&effects), None);

    // Neither once it was tapped, nor in the side chat at the end.
    let (events, effects) = talk.now(|m| m.waiting(vec![]));
    assert!(events[0].approval.is_none());
    assert_eq!(told(&effects), [(How::Progress, None, prompt::TAPPED)]);
    talk.now(|m| m.turn_ended("turn_1", TurnEnd::Whole));
    talk.now(|m| m.fetched("turn_1", vec![]));
    // The request made with that "yes" is answered: new words aren't its own.
    talk.hears("E agora?");
    let (_, effects) = talk.wait(1.0);
    assert!(effects.is_empty(), "{effects:?}");
    let (_, effects) = talk.now(|m| m.asks("item_3".into()));
    assert_eq!(sent(&effects), Some((2, "E agora?")));
    talk.now(|m| m.end(TalkOver::Stopped));
    let (_, effects) = talk.now(Machine::write_rest);
    assert!(
        written(&effects)
            .iter()
            .all(|(_, text, _)| !text.contains("apagar")),
        "{effects:?}"
    );
}

/// The card came between the words and the send.
#[test]
fn words_the_harness_holds_back_are_dropped_too() {
    let mut talk = Talk::new();
    talk.hears("Pode");
    talk.now(|m| m.asks("item_1".into()));
    let (events, effects) = talk.now(|m| m.sent(1, Err(NotSent::Waits)));
    assert_eq!(steps(&events), [LookUpStep::TakenBack]);
    assert!(lines(&events)[0].not_delivered);
    assert_eq!(effects.last(), Some(&Effect::Look));

    // Or between the send and the agent.
    talk.hears("Pode sim");
    talk.now(|m| m.asks("item_2".into()));
    talk.now(|m| m.sent(2, Ok("turn_2".into())));
    talk.now(|m| m.returned("e_other"));
    let (events, _) = talk.now(|m| m.returned("e_idem_k_1-2"));
    assert!(lines(&events)[0].not_delivered);
    talk.now(|m| m.end(TalkOver::Stopped));
    let (_, effects) = talk.now(Machine::write_rest);
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn what_the_two_said_by_themselves_is_written_once_it_is_over() {
    let mut talk = Talk::new();
    talk.hears("Oi.");
    talk.now(|m| m.spoken("Oi! Diga."));
    let (_, effects) = talk.wait(1.5);
    assert!(effects.is_empty(), "it may go on: {effects:?}");
    let (_, effects) = talk.wait(1.0);
    assert_eq!(
        written(&effects),
        [
            (Speaker::Person, "Oi.", None),
            (Speaker::Voice, "Oi! Diga.", None)
        ]
    );
    talk.now(|m| {
        m.wrote("k_1-w1", true);
        m.wrote("k_1-w2", false);
    });
    // A turn ran, and it goes when it does not: not asked ten times a second.
    let (_, effects) = talk.wait(WRITE_AGAIN_SECS - 0.25);
    assert!(effects.is_empty(), "{effects:?}");
    let (_, effects) = talk.wait(0.25);
    assert_eq!(written(&effects), [(Speaker::Voice, "Oi! Diga.", None)]);
    talk.now(|m| m.wrote("k_1-w2", true));

    // Before a request, what came before it; after it, what the voice told.
    talk.hears("Tudo certo?");
    talk.now(|m| m.spoken("Tudo."));
    talk.wait(TRAILING_WORDS_SECS);
    talk.hears("E o teste?");
    let (_, effects) = talk.now(|m| m.asks("item_1".into()));
    assert_eq!(
        written(&effects),
        [
            (Speaker::Person, "Tudo certo?", None),
            (Speaker::Voice, "Tudo.", None)
        ]
    );
    assert_eq!(sent(&effects), Some((1, "E o teste?")));
    talk.now(|m| m.sent(1, Ok("turn_1".into())));
    talk.now(|m| m.spoken("Deixa eu ver."));
    talk.wait(1.0);
    talk.write("Passou.", true);
    talk.now(|m| m.spoken(" Passou, sim."));
    talk.now(|m| m.turn_ended("turn_1", TurnEnd::Whole));
    talk.now(|m| m.fetched("turn_1", vec![]));
    let (_, effects) = talk.wait(2.0);
    assert_eq!(
        written(&effects),
        [(
            Speaker::Voice,
            "Deixa eu ver. Passou, sim.",
            Some("e_idem_k_1-1")
        )]
    );
}

#[test]
fn stop_talking_is_silence_at_once_and_the_next_answer_is_heard() {
    let loud = |ms: usize| 4_000i16.to_le_bytes().repeat(16 * ms);
    let mut talk = Talk::new();
    assert_eq!(talk.machine.give(loud(400)).len(), 400 * 32);
    let (events, _) = talk.now(|_| {});
    assert_eq!(events[0].state, TalkState::Speaking);
    let (events, effects) = talk.now(|m| {
        m.hush();
    });
    assert_eq!(events[0].state, TalkState::Listening);
    assert_eq!(told(&effects), [(How::Instruct, None, prompt::HUSH)]);
    // The rest of that speech still comes, and its words.
    for _ in 0..6 {
        talk.wait(0.25);
        assert!(talk.machine.give(loud(250)).is_empty());
    }
    let (events, _) = talk.now(|m| m.spoken("e além disso"));
    assert!(lines(&events).is_empty());
    talk.wait(HUSHED_SECS);
    assert_eq!(talk.machine.give(loud(100)).len(), 100 * 32);
}

// Prevents: "Stop talking" pressed in a long answer, whose rest the agent goes
// on writing, and the voice begins again.
#[test]
fn the_rest_of_an_answer_that_was_stopped_is_not_told() {
    for own in [false, true] {
        let mut talk = Talk::with(Rules { own, ..RULES });
        if own {
            let number = talk.asks_own("O que mudou?");
            talk.now(|m| m.sent(number, Ok("turn_1".into())));
        } else {
            talk.asks_for("O que mudou?");
        }
        let texts = |effects: &[Effect]| -> Vec<String> {
            let answers = told(effects).into_iter().filter(|it| it.0 == How::Answer);
            answers.map(|it| it.2.to_string()).collect()
        };
        assert_eq!(
            texts(&talk.write("Três coisas. A pri", false)),
            ["Três coisas."]
        );
        talk.now(|m| {
            m.hush();
        });
        let long = format!(
            "Três coisas. A primeira é a fila. {}",
            "Muda a espera. ".repeat(40)
        );
        assert!(texts(&talk.write(&long, false)).is_empty());
        assert!(texts(&talk.write(&long, true)).is_empty());
        // What it does after that is another answer.
        let mut last = reply("turn_1", "Tudo pronto.", true);
        last.entry_id = "e_turn_1_1".into();
        let (_, effects) = talk.now(|m| m.messages(vec![last.clone()]));
        assert_eq!(texts(&effects), ["Tudo pronto."]);
        talk.now(|m| m.turn_ended("turn_1", TurnEnd::Whole));
        let whole = vec![reply("turn_1", &long, true), last];
        let (events, effects) = talk.now(|m| m.fetched("turn_1", whole));
        assert!(texts(&effects).is_empty(), "{effects:?}");
        assert_eq!(steps(&events), [LookUpStep::Answered]);
    }
}

// Prevents: a voice stopped in its "let me see" that then keeps the answer.
#[test]
fn an_answer_that_had_not_begun_is_told_after_a_stop() {
    let mut talk = Talk::new();
    talk.asks_for("O que mudou?");
    talk.now(|m| m.spoken("Deixa eu ver."));
    talk.now(|m| {
        m.hush();
    });
    let effects = talk.write("Três coisas.", true);
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_1"), "Três coisas.")]
    );
}

// Prevents: a talk that ends because of one text longer than theirs may be.
#[test]
fn a_text_longer_than_they_take_is_cut_between_words() {
    let mut talk = Talk::new();
    let (_, effects) = talk.now(|m| m.news(&"palavra ".repeat(3_000)));
    let told = told(&effects);
    let text = told[0].2;
    assert!(text.chars().count() <= MOST_TOLD, "{}", text.len());
    assert!(text.ends_with("palavra …"), "{text}");
    let (_, effects) = talk.now(|m| m.news("Pronto."));
    assert_eq!(self::told(&effects)[0].2, "Pronto.");
}

#[test]
fn a_link_nobody_uses_closes_and_one_that_works_does_not() {
    let mut talk = Talk::new();
    talk.asks_for("Roda tudo");
    let (events, _) = talk.wait(200.0);
    assert_eq!(talk.machine.over(), None, "it works: {events:?}");
    talk.now(|m| m.turn_ended("turn_1", TurnEnd::Whole));
    talk.now(|m| m.fetched("turn_1", vec![]));
    let (events, effects) = talk.wait(60.0);
    let last = events.last().unwrap();
    assert_eq!(
        (last.state, last.reason),
        (TalkState::Ended, Some(TalkOver::Idle))
    );
    assert_eq!(effects.last(), Some(&Effect::CloseLink));

    // An agent that is gone says nothing more, not even that. One that works
    // for long says something now and then.
    let mut talk = Talk::new();
    talk.asks_for("Roda tudo");
    talk.wait(200.0);
    talk.write("Ainda rodando.", false);
    talk.wait(295.0);
    assert_eq!(talk.machine.over(), None, "it said something meanwhile");
    talk.wait(10.0);
    assert_eq!(talk.machine.over(), Some(TalkOver::Idle));

    // A card is there without the link.
    let mut talk = Talk::new();
    talk.asks_for("Apaga a pasta");
    talk.now(|m| m.waiting(vec![card("n1")]));
    talk.wait(61.0);
    assert_eq!(talk.machine.over(), Some(TalkOver::Idle));
}

#[test]
fn the_time_and_its_price_are_the_services_own() {
    let mut talk = Talk::with(Rules {
        before_secs: 30.0,
        ..RULES
    });
    talk.wait(6.0);
    assert_eq!(talk.machine.bill().seconds, 36.0, "until it says something");
    let (events, _) = talk.now(|m| m.used(12.0));
    let bill = events[0].bill.unwrap();
    assert_eq!(
        (bill.seconds, bill.usd, bill.settled),
        (42.0, Some(0.035), false)
    );
    let (events, _) = talk.now(|m| m.end(TalkOver::Stopped));
    let ended = &events[0];
    assert_eq!(ended.reason, Some(TalkOver::Stopped));
    assert!(!ended.bill.unwrap().settled, "it has not answered yet");
    let end = LinkEnd {
        seconds: Some(15.0),
        settled: true,
        refused: false,
        problem: None,
    };
    let (events, _) = talk.now(|m| m.link_ended(end));
    let bill = events[0].bill.unwrap();
    assert_eq!((bill.seconds, bill.settled), (45.0, true));
    assert_eq!(events[0].state, TalkState::Ended);
}

#[test]
fn a_talk_has_a_limit_that_is_told_before_and_a_tap_gives_more() {
    let mut talk = Talk::with(Rules {
        idle_secs: f64::INFINITY,
        ..RULES
    });
    let notices = |events: &[TalkEvent]| -> Vec<u32> {
        events
            .iter()
            .filter_map(|event| event.ends_in_secs)
            .collect()
    };
    // A push that always asks for more, with nobody told that it ends.
    talk.wait(600.0);
    talk.now(|m| m.pushed(false, true));
    let (events, _) = talk.wait(899.0);
    assert!(notices(&events).is_empty());
    let (events, _) = talk.wait(2.0);
    assert_eq!(notices(&events), [300]);
    talk.now(|m| m.pushed(false, true));
    // Tapped twice, it is one more.
    talk.wait(1.0);
    talk.now(|m| m.pushed(false, true));
    let (events, _) = talk.wait(1_497.0);
    assert!(notices(&events).is_empty());
    assert_eq!(talk.machine.over(), None);
    talk.wait(400.0);
    assert_eq!(talk.machine.over(), Some(TalkOver::TimeLimit));
}

#[test]
fn an_app_that_is_gone_ends_it() {
    let mut talk = Talk::new();
    talk.now(|m| {
        m.at(NO_AUDIO_SECS);
        m.tick();
    });
    assert_eq!(talk.machine.over(), Some(TalkOver::AppGone));
}

fn broke() -> LinkEnd {
    LinkEnd {
        seconds: None,
        settled: false,
        refused: false,
        problem: Some(Box::new(Problem::new("offline", "It broke.", &[]))),
    }
}

#[test]
fn a_link_that_breaks_is_replaced_and_what_goes_on_is_told_to_the_new_one() {
    let mut talk = Talk::new();
    talk.hears("Oi.");
    talk.now(|m| m.spoken("Oi!"));
    talk.wait(TRAILING_WORDS_SECS);
    talk.asks_for("O que quebrou?");
    talk.now(|m| m.waiting(vec![card("n1")]));
    talk.hears("Sim");
    talk.now(|m| m.waiting(vec![]));
    talk.wait(LASTED_SECS);
    let (events, effects) = talk.now(|m| m.link_ended(broke()));
    assert_eq!(effects, [Effect::Link]);
    assert_eq!(events[0].state, TalkState::Connecting);
    // Not what reached nobody.
    let tail: Vec<_> = talk.machine.tail();
    assert_eq!(
        tail,
        [
            (Speaker::Person, "Oi.".to_string()),
            (Speaker::Voice, "Oi!".to_string()),
            (Speaker::Person, "O que quebrou?".to_string()),
        ]
    );
    assert!(
        talk.write("O do login.", true).is_empty(),
        "there is nobody to tell"
    );
    let (_, effects) = talk.now(Machine::linked);
    assert_eq!(told(&effects), [(How::Answer, None, "O do login.")]);
    // The time of both.
    talk.wait(1.0);
    assert!(talk.machine.bill().seconds > LASTED_SECS);

    // Right again: whoever hangs up is not called for ever.
    let (events, _) = talk.now(|m| m.link_ended(broke()));
    let last = events.last().unwrap();
    assert_eq!(last.reason, Some(TalkOver::Lost));
    assert_eq!(last.problem.as_ref().unwrap().code, "offline");
}

#[test]
fn a_safety_filter_ends_it_and_another_link_does_not_open() {
    let mut talk = Talk::new();
    talk.wait(LASTED_SECS - 1.0);
    let end = LinkEnd {
        refused: true,
        ..broke()
    };
    let (_, effects) = talk.now(|m| m.link_ended(end));
    assert_eq!(talk.machine.over(), Some(TalkOver::Refused));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn an_end_in_the_middle_of_a_phrase_starts_nothing_and_keeps_the_words() {
    let mut talk = Talk::new();
    talk.hears("Apaga tudo");
    talk.now(|m| m.asks("item_1".into()));
    let (_, effects) = talk.now(|m| m.end(TalkOver::Stopped));
    assert_eq!(effects, [Effect::TakeBack(1), Effect::CloseLink]);
    let (_, effects) = talk.now(Machine::write_rest);
    assert!(effects.is_empty(), "it may be a message yet: {effects:?}");
    assert!(talk.machine.owes());
    talk.now(|m| m.took_back(1, true));
    let (_, effects) = talk.now(Machine::write_rest);
    assert_eq!(written(&effects), [(Speaker::Person, "Apaga tudo", None)]);
    talk.now(|m| m.wrote("k_1-w1", true));
    assert!(!talk.machine.owes());

    // It could not be taken back: it is there once.
    let mut talk = Talk::new();
    talk.hears("O que mudou");
    talk.now(|m| m.asks("item_1".into()));
    talk.now(|m| m.end(TalkOver::Stopped));
    talk.now(|m| m.took_back(1, false));
    let (_, effects) = talk.now(Machine::write_rest);
    assert!(effects.is_empty() && !talk.machine.owes(), "{effects:?}");

    // What is whole goes on: its answer is in the side chat.
    let mut talk = Talk::new();
    talk.asks_for("Roda os testes");
    let (_, effects) = talk.now(|m| m.end(TalkOver::Stopped));
    assert_eq!(effects, [Effect::CloseLink]);
}

#[test]
fn a_look_up_that_fails_is_told_and_guesses_nothing() {
    let mut talk = Talk::new();
    talk.asks_for("O que mudou?");
    talk.now(|m| m.turn_ended("turn_1", TurnEnd::Failed));
    let (events, effects) = talk.now(|m| m.fetched("turn_1", vec![]));
    assert_eq!(steps(&events), [LookUpStep::Failed]);
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_1"), prompt::SIDE_CHAT.failed)]
    );

    let mut talk = Talk::new();
    talk.hears("O que mudou?");
    talk.now(|m| m.asks("item_1".into()));
    let problem = Problem::new("side_chat_no_model", "No model.", &[]);
    let failed = NotSent::Failed(Box::new(problem));
    let (events, effects) = talk.now(|m| m.sent(1, Err(failed)));
    assert_eq!(steps(&events), [LookUpStep::Failed]);
    assert!(events.iter().any(|e| e.problem.is_some()));
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_1"), prompt::SIDE_CHAT.failed)]
    );

    let mut talk = Talk::new();
    talk.hears("Oi?");
    talk.now(|m| m.asks("item_1".into()));
    talk.now(|m| m.sent(1, Err(NotSent::Gone)));
    assert_eq!(talk.machine.over(), Some(TalkOver::ChatGone));
}

#[test]
fn what_it_does_is_told_now_and_then_and_a_long_answer_in_pieces() {
    let mut talk = Talk::new();
    talk.asks_for("Explica tudo");
    let call = |id: &str| Message {
        calls: vec![(id.into(), "shell::exec".into())],
        ..reply("turn_1", "", false)
    };
    let (_, effects) = talk.now(|m| m.messages(vec![call("c1")]));
    assert!(effects.is_empty(), "it just began");
    talk.wait(PROGRESS_SECS);
    let (_, effects) = talk.now(|m| m.messages(vec![call("c1"), call("c2"), call("c3")]));
    assert_eq!(
        told(&effects),
        [(How::Progress, Some("item_1"), prompt::doing("shell::exec"))]
    );
    let long = "Uma frase com umas quantas palavras dentro dela. ".repeat(40);
    let answer = Message {
        entry_id: "e_turn_1_1".into(),
        ..reply("turn_1", &long, true)
    };
    let (_, effects) = talk.now(|m| m.messages(vec![answer]));
    let pieces = told(&effects);
    assert!(pieces.len() > 3, "{}", pieces.len());
    assert!(pieces.iter().all(|(_, _, text)| text.chars().count() < 700));
}

/// The turn wrote, and ended, before its send was answered.
#[test]
fn an_answer_faster_than_its_send_is_not_lost() {
    let mut talk = Talk::new();
    talk.hears("Que dia é hoje?");
    talk.now(|m| m.asks("item_1".into()));
    talk.write("Sexta.", true);
    talk.now(|m| m.turn_ended("turn_1", TurnEnd::Whole));
    talk.now(|m| m.sent(1, Ok("turn_1".into())));
    talk.now(|m| m.fetched("turn_1", vec![]));
    let (events, effects) = talk.wait(1.0);
    assert_eq!(told(&effects), [(How::Answer, Some("item_1"), "Sexta.")]);
    assert_eq!(steps(&events), [LookUpStep::Answered]);
}

#[test]
fn what_is_typed_meanwhile_is_known_and_not_read_out() {
    let mut talk = Talk::new();
    let (_, effects) = talk.now(|m| m.turn_ended("typed", TurnEnd::Whole));
    assert_eq!(effects, [Effect::Fetch("typed".into())]);
    let answer = vec![reply("typed", "São três arquivos.", true)];
    let (_, effects) = talk.now(|m| m.fetched("typed", answer));
    let [(How::Progress, None, text)] = told(&effects)[..] else {
        panic!("{effects:?}")
    };
    assert!(text.starts_with(prompt::SIDE_CHAT.typed) && text.ends_with("São três arquivos."));
}

/// A talk in a conversation of the person's own.
fn own() -> Talk {
    Talk::with(Rules { own: true, ..RULES })
}

impl Talk {
    /// The person says it, the model asks, and it leaves once it is whole.
    fn asks_own(&mut self, text: &str) -> u64 {
        self.hears(text);
        self.now(|m| m.asks("item_1".into()));
        let (_, effects) = self.wait(1.0);
        sent(&effects).expect("it goes once it is whole").0
    }
}

// Prevents: a call of Home's that acts on half a phrase, which nothing there
// takes back.
#[test]
fn in_a_conversation_of_its_own_nothing_leaves_before_the_words_are_whole() {
    let mut talk = own();
    talk.hears("Apaga o quadro de");
    let (_, effects) = talk.now(|m| m.asks("item_1".into()));
    assert!(effects.is_empty(), "{effects:?}");
    let (_, effects) = talk.wait(0.75);
    assert!(effects.is_empty(), "{effects:?}");
    let (_, effects) = talk.hears(" testes, não o de vendas");
    assert!(effects.is_empty(), "nothing to take back: {effects:?}");
    let (events, effects) = talk.wait(1.0);
    assert_eq!(
        effects,
        [Effect::Send {
            number: 1,
            text: "Apaga o quadro de testes, não o de vendas".into()
        }]
    );
    assert_eq!(steps(&events), [LookUpStep::Started]);
    talk.now(|m| m.sent(1, Ok("turn_1".into())));
    // What they add is another message, and nothing is settled or undone.
    talk.hears(" e o de compras");
    let (_, effects) = talk.wait(5.0);
    let undone = |effect: &Effect| {
        matches!(
            effect,
            Effect::Settle(_) | Effect::TakeBack(_) | Effect::News
        )
    };
    assert!(!effects.iter().any(undone), "{effects:?}");
}

#[test]
fn a_message_that_waits_behind_other_work_is_answered_by_its_own_turn() {
    let mut talk = own();
    let number = talk.asks_own("Que PRs esperam por mim?");
    talk.now(|m| m.queued(number));
    // The turn before it is not its answer.
    talk.now(|m| m.turn_began("turn_0", Some("e_other")));
    let before = vec![reply("turn_0", "Pronto, publiquei.", true)];
    let (_, effects) = talk.now(|m| m.messages(before));
    let answers = |effects: &[Effect]| told(effects).iter().any(|(how, ..)| *how == How::Answer);
    assert!(!answers(&effects), "{effects:?}");
    talk.now(|m| m.turn_ended("turn_0", TurnEnd::Whole));

    let entry = talk.machine.entry(number);
    talk.now(|m| m.turn_began("turn_1", Some(&entry)));
    let effects = talk.write("Dois: o 12 e o 15.", true);
    assert_eq!(
        told(&effects),
        [(How::Answer, Some("item_1"), "Dois: o 12 e o 15.")]
    );
}

#[test]
fn an_answer_in_the_turn_that_goes_on_is_the_requests() {
    // The next turn begins after the first said that it goes on, or before.
    for early in [false, true] {
        let mut talk = own();
        let number = talk.asks_own("Arruma a Home");
        talk.now(|m| m.sent(number, Ok("turn_1".into())));
        if early {
            talk.now(|m| m.turn_began("turn_2", None));
        }
        let (events, _) = talk.now(|m| m.turn_ended("turn_1", TurnEnd::GoesOn));
        assert!(steps(&events).is_empty(), "{events:?}");
        talk.now(|m| m.fetched("turn_1", vec![]));
        if !early {
            talk.now(|m| m.turn_began("turn_2", None));
        }
        let answer = vec![reply("turn_2", "Arrumei.", true)];
        let (_, effects) = talk.now(|m| m.messages(answer));
        assert_eq!(
            told(&effects),
            [(How::Answer, Some("item_1"), "Arrumei.")],
            "early: {early}"
        );
    }
}

// Prevents: a talk that waits for ever for a turn that never begins.
#[test]
fn a_turn_that_never_goes_on_is_said() {
    let mut talk = own();
    let number = talk.asks_own("Arruma a Home");
    talk.now(|m| m.sent(number, Ok("turn_1".into())));
    talk.now(|m| m.turn_ended("turn_1", TurnEnd::GoesOn));
    talk.now(|m| m.fetched("turn_1", vec![]));
    let (_, effects) = talk.wait(NEXT_TURN_SECS - 1.0);
    assert!(told(&effects).is_empty(), "{effects:?}");
    let (_, effects) = talk.wait(2.0);
    let nothing = prompt::OWN.nothing_found;
    assert_eq!(told(&effects), [(How::Answer, Some("item_1"), nothing)]);
}

// Prevents: the same said of one that only waits for the person, or never said
// of one that they stopped at its card.
#[test]
fn the_turn_after_a_tap_has_its_time_from_the_tap() {
    // The card is seen after the turn's end, or before.
    for late in [false, true] {
        let mut talk = own();
        let number = talk.asks_own("Pausa o backup");
        talk.now(|m| m.sent(number, Ok("turn_1".into())));
        if !late {
            talk.now(|m| m.waiting(vec![card("n1")]));
        }
        talk.now(|m| m.turn_ended("turn_1", TurnEnd::Asks));
        let (_, effects) = talk.now(|m| m.fetched("turn_1", vec![]));
        assert!(effects.is_empty(), "{effects:?}");
        if late {
            talk.wait(3.0);
            talk.now(|m| m.waiting(vec![card("n1")]));
        }
        let (_, effects) = talk.wait(NEXT_TURN_SECS * 3.0);
        assert!(told(&effects).is_empty(), "late: {late}, {effects:?}");
        talk.now(|m| m.waiting(vec![]));
        let (_, effects) = talk.wait(NEXT_TURN_SECS - 1.0);
        assert!(told(&effects).is_empty(), "late: {late}, {effects:?}");
        let (_, effects) = talk.wait(2.0);
        let nothing = prompt::OWN.nothing_found;
        assert_eq!(told(&effects), [(How::Answer, Some("item_1"), nothing)]);
    }
}

// Prevents: a request looked up for ever, its answer told as one to something
// typed, when the turn after a quick tap is over before the one that asked was
// read.
#[test]
fn a_turn_after_a_tap_that_is_over_at_once_is_still_the_requests() {
    let mut talk = own();
    let number = talk.asks_own("Pausa o backup");
    talk.now(|m| m.sent(number, Ok("turn_1".into())));
    let before = vec![reply("turn_1", "Vou pausar.", true)];
    talk.now(|m| m.messages(before.clone()));
    talk.now(|m| m.turn_ended("turn_1", TurnEnd::Asks));
    talk.now(|m| m.turn_began("turn_2", None));
    let after = vec![reply("turn_2", "Pausei.", true)];
    talk.now(|m| m.messages(after.clone()));
    let (_, effects) = talk.now(|m| m.turn_ended("turn_2", TurnEnd::Whole));
    assert!(effects.is_empty(), "nobody typed it: {effects:?}");
    let (_, effects) = talk.now(|m| m.fetched("turn_1", before));
    let answer = (How::Answer, Some("item_1"), "Pausei.");
    assert_eq!(told(&effects), [answer]);
    assert!(effects.contains(&Effect::Fetch("turn_2".into())));
    let (events, effects) = talk.now(|m| m.fetched("turn_2", after));
    assert_eq!(steps(&events), [LookUpStep::Answered]);
    assert!(told(&effects).is_empty(), "{effects:?}");
}

// Prevents: the answer lost of a turn that another goes on with after a card,
// because the one that asked had said something.
#[test]
fn words_before_a_card_answer_nothing_of_the_turns_after_it() {
    let mut talk = own();
    let number = talk.asks_own("Pausa o backup");
    talk.now(|m| m.sent(number, Ok("turn_1".into())));
    talk.now(|m| m.messages(vec![reply("turn_1", "Vou pausar.", true)]));
    talk.now(|m| m.turn_ended("turn_1", TurnEnd::Asks));
    talk.now(|m| m.fetched("turn_1", vec![]));
    talk.now(|m| m.turn_began("turn_2", None));
    talk.now(|m| m.turn_ended("turn_2", TurnEnd::GoesOn));
    let (events, effects) = talk.now(|m| m.fetched("turn_2", vec![]));
    assert!(steps(&events).is_empty(), "{events:?}");
    assert!(told(&effects).is_empty(), "{effects:?}");
    talk.now(|m| m.turn_began("turn_3", None));
    // Its first sentence as soon as it is there, as of any other answer.
    let (_, effects) = talk.now(|m| m.messages(vec![reply("turn_3", "Pausei. Ele", false)]));
    let answer = (How::Answer, Some("item_1"), "Pausei.");
    assert_eq!(told(&effects), [answer]);
    talk.now(|m| m.turn_ended("turn_3", TurnEnd::Whole));
    let whole = vec![reply("turn_3", "Pausei. Ele volta amanhã.", true)];
    let (events, effects) = talk.now(|m| m.fetched("turn_3", whole));
    let rest = (How::Answer, Some("item_1"), "Ele volta amanhã.");
    assert_eq!(told(&effects), [rest]);
    assert_eq!(steps(&events), [LookUpStep::Answered]);
}

// Prevents: an engine paid by the minute while the chat does something else.
#[test]
fn work_that_a_message_waits_behind_holds_no_link_open() {
    let mut talk = own();
    let number = talk.asks_own("E depois publica");
    talk.now(|m| m.queued(number));
    let (events, _) = talk.wait(RULES.idle_secs + 5.0);
    let ended = events.iter().find_map(|event| event.reason);
    assert_eq!(ended, Some(TalkOver::Idle));
}

// Prevents: a chat that the person deleted, made again for the talk's words.
#[test]
fn a_conversation_that_is_gone_takes_no_words() {
    let mut talk = own();
    talk.hears("Bom dia");
    talk.now(|m| m.end(TalkOver::ChatGone));
    assert!(!talk.machine.owes());
    let (_, effects) = talk.wait(5.0);
    assert!(written(&effects).is_empty(), "{effects:?}");
}

/// What a side chat's talk does with one of everything, in words.
fn side_chat_script() -> String {
    let speech = |ms: usize| 4_000i16.to_le_bytes().repeat(16 * ms);
    let mut talk = Talk::new();
    let mut told = String::new();
    let mut note = |what: &str, at: f64, (events, effects): Took| {
        told += &format!("# {at} {what}\n");
        for event in events {
            let mut event = serde_json::to_value(event).unwrap();
            if let Some(sound) = event["sound_base64"].as_str() {
                event["sound_base64"] = serde_json::json!(sound.len());
            }
            told += &format!("{event}\n");
        }
        for effect in effects {
            told += &format!("{effect:?}\n");
        }
    };
    macro_rules! step {
        ($what:expr, $step:expr) => {{
            let took = talk.now($step);
            note($what, talk.at, took);
        }};
    }
    macro_rules! wait {
        ($secs:expr) => {{
            let took = talk.wait($secs);
            note("time", talk.at, took);
        }};
    }
    // Small talk, and a request whose words come in pieces.
    step!("person", |m| m.heard("Oi"));
    step!("person", |m| m.heard("."));
    step!("voice", |m| m.spoken("Oi!"));
    step!("sound", |m| m.sound(speech(400)));
    wait!(3.0);
    step!("written", |m| {
        m.wrote("k_1-w1", true);
        m.wrote("k_1-w2", true);
    });
    step!("person", |m| m.heard("Por que o teste"));
    step!("asks", |m| m.asks("item_1".into()));
    step!("person", |m| m.heard(" de login falhou?"));
    step!("taken back", |m| m.took_back(1, true));
    wait!(1.25);
    step!("sent", |m| m.sent(2, Ok("turn_1".into())));
    step!("voice", |m| m.spoken("Deixa eu ver."));
    wait!(1.25);
    // Its answer, in pieces, with a call on the way.
    let mut reads = reply("turn_1", "Vou ler o teste. ", false);
    reads.calls = vec![("c_1".into(), "shell::fs::read".into())];
    step!("writes", |m| m.messages(vec![reads.clone()]));
    wait!(11.0);
    reads.calls.push(("c_2".into(), "shell::exec".into()));
    step!("calls", |m| m.messages(vec![reads.clone()]));
    let long = format!(
        "Vou ler o teste. A espera dobra. {}",
        "Nada mais mudou ali. ".repeat(30)
    );
    step!("writes", |m| m
        .messages(vec![reply("turn_1", &long, false)]));
    step!("writes", |m| m.messages(vec![reply("turn_1", &long, true)]));
    step!("voice", |m| m.spoken("A espera dobra."));
    step!("ended", |m| m.turn_ended("turn_1", TurnEnd::Whole));
    step!("fetched", |m| m
        .fetched("turn_1", vec![reply("turn_1", &long, true)]));
    step!("used", |m| m.used(20.0));
    wait!(3.0);
    // A request that nobody finds an answer to, faster than its send.
    step!("person", |m| m.heard("E o de cadastro?"));
    step!("asks", |m| m.asks("item_2".into()));
    step!("ended", |m| m.turn_ended("turn_2", TurnEnd::Whole));
    step!("sent", |m| m.sent(3, Ok("turn_2".into())));
    wait!(1.0);
    step!("fetched", |m| m.fetched("turn_2", vec![]));
    // One that fails, and one that is not taken.
    step!("person", |m| m.heard("Roda de novo"));
    step!("asks", |m| m.asks("item_3".into()));
    step!("sent", |m| m.sent(4, Ok("turn_3".into())));
    wait!(1.0);
    step!("ended", |m| m.turn_ended("turn_3", TurnEnd::Failed));
    step!("fetched", |m| m.fetched("turn_3", vec![]));
    step!("person", |m| m.heard("Mais uma vez"));
    step!("asks", |m| m.asks("item_4".into()));
    let problem = Problem::new("offline", "It broke.", &[]);
    step!("not sent", |m| m
        .sent(5, Err(NotSent::Failed(Box::new(problem)))));
    wait!(16.0);
    step!("asks for nothing", |m| m.asks("item_5".into()));
    wait!(2.0);
    // Something waits for a tap.
    step!("person", |m| m.heard("Apaga a pasta"));
    step!("asks", |m| m.asks("item_6".into()));
    step!("sent", |m| m.sent(6, Ok("turn_4".into())));
    wait!(1.0);
    step!("card", |m| m.waiting(vec![card("n1"), card("n2")]));
    step!("person", |m| m.heard("Sim, pode"));
    step!("asks", |m| m.asks("item_7".into()));
    wait!(2.0);
    step!("tapped", |m| m.waiting(vec![]));
    step!("writes", |m| m
        .messages(vec![reply("turn_4", "Apaguei.", true)]));
    step!("ended", |m| m.turn_ended("turn_4", TurnEnd::Whole));
    step!("fetched", |m| m.fetched("turn_4", vec![]));
    // Typed meanwhile, news, and "Stop talking" once the answer is whole.
    step!("typed", |m| m.turn_ended("turn_9", TurnEnd::Whole));
    step!("fetched", |m| m
        .fetched("turn_9", vec![reply("turn_9", "Na tela.", true)]));
    step!("news", |m| m.news("The conversation goes on."));
    step!("sound", |m| m.sound(speech(400)));
    step!("hush", |m| {
        m.hush();
    });
    step!("sound", |m| m.sound(speech(400)));
    step!("voice", |m| m.spoken("e além disso"));
    wait!(1.0);
    // Held back by the harness, and too late to take back.
    step!("person", |m| m.heard("E agora"));
    step!("asks", |m| m.asks("item_8".into()));
    let entry = talk.machine.entry(7);
    step!("returned", |m| m.returned(&entry));
    step!("person", |m| m.heard("Conta os testes"));
    step!("asks", |m| m.asks("item_9".into()));
    step!("person", |m| m.heard(" e as pastas"));
    step!("sent", |m| m.sent(8, Ok("turn_5".into())));
    step!("not taken back", |m| m.took_back(8, false));
    wait!(3.0);
    // The link breaks, and another opens.
    wait!(30.0);
    step!("broke", |m| m.link_ended(broke()));
    step!("writes", |m| m.messages(vec![reply(
        "turn_5",
        "São nove.",
        true
    )]));
    step!("linked", Machine::linked);
    step!("ended", |m| m.turn_ended("turn_5", TurnEnd::Whole));
    step!("fetched", |m| m.fetched("turn_5", vec![]));
    wait!(3.0);
    // An end in the middle of a phrase.
    step!("person", |m| m.heard("Apaga tudo, menos"));
    step!("asks", |m| m.asks("item_10".into()));
    step!("stop", |m| m.end(TalkOver::Stopped));
    step!("taken back", |m| m.took_back(9, true));
    step!("rest", Machine::write_rest);
    step!("closed", |m| m.link_ended(broke()));
    told += &format!("# {:?}\n", talk.machine.tail());
    for language in [None, Some("pt-BR")] {
        told += &format!(
            "# the voice\n{}\n",
            prompt::instructions("Claude Code", language)
        );
    }
    told
}

// Prevents: a talk in the person's own chat that changes what one in a side
// chat does. `side_chat.txt` is what the machine did before there was the first
// (workers 8fa16d7af1); what is meant to be another way since is in the
// changelog.
#[test]
fn a_side_chat_goes_as_before_talks_in_a_chat_of_the_persons_own() {
    let before = include_str!("side_chat.txt");
    let now = side_chat_script();
    for (number, (now, before)) in now.lines().zip(before.lines()).enumerate() {
        assert_eq!(now, before, "line {}", number + 1);
    }
    assert_eq!(now.lines().count(), before.lines().count());
}
