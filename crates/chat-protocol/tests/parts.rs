//! A question, a card and a voice message: what a first release reads of them, and what a peer can not do with them.

use iii_chat_protocol::entry::{App, Content, FileRef, Forward, MAX_TEXT, Preview, Text};
use iii_chat_protocol::parts::{
    Ask, Mark, Row, Thing, Tone, Voice, answer, answered, ending, said, spoken, with_ending,
};
use serde::Deserialize;
use serde_json::{Value, json};

const ID: &str = "7b0f6c1e-0000-4000-8000-00000000000a";

/// How the release 0.1.2 reads a content, word for word.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(dead_code)]
enum Released {
    Text {
        text: String,
        #[serde(default)]
        thread: Option<String>,
        #[serde(default)]
        files: Vec<FileRef>,
        #[serde(default)]
        mentions: Vec<String>,
        #[serde(default)]
        agent: bool,
    },
    Edit {
        target: String,
        text: String,
        #[serde(default)]
        mentions: Vec<String>,
    },
    React {
        target: String,
        emoji: String,
        on: bool,
    },
}

impl Released {
    /// What it asks of one; the ids are checked as they are now.
    fn takes(&self) -> bool {
        let long = |text: &str| text.chars().count() > 12_000;
        match self {
            Self::Text { text, files, .. } => {
                !(text.trim().is_empty() && files.is_empty()) && files.len() <= 10 && !long(text)
            }
            Self::Edit { text, .. } => !text.trim().is_empty() && !long(text),
            Self::React { emoji, .. } => {
                !(emoji.is_empty()
                    || emoji.chars().count() > 16
                    || emoji.contains(char::is_whitespace))
            }
        }
    }
}

/// The message of the version on `main` before this one, word for word.
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct OnMain {
    text: String,
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    files: Vec<FileRef>,
    #[serde(default)]
    mentions: Vec<String>,
    #[serde(default)]
    agent: bool,
    #[serde(default)]
    also: bool,
    #[serde(default)]
    me: bool,
    #[serde(default)]
    here: bool,
    #[serde(default)]
    previews: Vec<Preview>,
    #[serde(default)]
    forward: Option<Forward>,
    #[serde(default)]
    app: Option<App>,
}

fn ask() -> Ask {
    Ask {
        question: "When do we record the demo?".into(),
        options: vec!["Thu 15:00".into(), "Fri 10:00".into()],
        ..Ask::default()
    }
}

fn ticket() -> Thing {
    Thing {
        kind: "ticket".into(),
        id: "WEB-31".into(),
        key: "WEB-31".into(),
        title: "Pictures for the launch page".into(),
        text: "Three of them, 1440 wide".into(),
        state: "In progress".into(),
        tone: Tone::Info,
        url: "https://iii.dev/web-31".into(),
        lanes: vec!["To do".into(), "In progress".into(), "Done".into()],
        ..Thing::default()
    }
}

fn numbers() -> Thing {
    let row = |name: &str, value: f64, shown: &str| Row {
        name: name.into(),
        value,
        shown: shown.into(),
    };
    Thing {
        kind: "rows".into(),
        id: "shop/orders".into(),
        title: "Orders by day".into(),
        rows: vec![row("Mon", 1842.5, "1,842.50"), row("Tue", 12.0, "")],
        ..Thing::default()
    }
}

fn sound() -> FileRef {
    FileRef {
        id: ID.into(),
        name: "voice.wav".into(),
        mime: "audio/wav".into(),
        size: 9,
        sha256: String::new(),
        key: None,
        width: None,
        height: None,
    }
}

fn voice(words: &str) -> Voice {
    Voice {
        file: ID.into(),
        seconds: 68,
        peaks: vec![0, 50, 100],
        words: words.into(),
    }
}

fn full(words: &str) -> Text {
    let mut text = Text {
        text: words.into(),
        files: vec![sound()],
        ask: Some(ask()),
        things: vec![ticket(), numbers()],
        voice: Some(voice("hello there")),
        ..Text::default()
    };
    text.say_parts();
    text
}

fn read(value: Value) -> Text {
    let Content::Text(text) = Content::read(&value.to_string()).unwrap() else {
        panic!("a message is a message");
    };
    text
}

/// What a reader has of it after what everybody does with what comes in.
fn taken(value: Value) -> Text {
    let mut content = Content::read(&value.to_string()).unwrap();
    content.tidy();
    content.check().unwrap();
    let Content::Text(text) = content else {
        panic!("a message is a message");
    };
    text
}

#[test]
fn a_released_version_reads_a_message_with_every_part_as_its_words() {
    let content = Content::Text(full("Two things."));
    content.check().unwrap();
    let written = serde_json::to_string(&content).unwrap();
    assert_eq!(Content::read(&written).unwrap(), content);
    let released: Released = serde_json::from_str(&written).unwrap();
    assert!(released.takes());
    let Released::Text { text, files, .. } = released else {
        panic!("a message is a message");
    };
    assert_eq!(files.len(), 1);
    let main: OnMain = serde_json::from_str(&written).unwrap();
    assert_eq!((&main.text, main.files.len()), (&text, 1));
    // Written out, and not made with the function: a change of it would hide nothing any more from what was sent before.
    assert_eq!(
        text,
        "Two things.\n\n\
         🎤 1:08\nhello there\n\n\
         When do we record the demo?\n1️⃣ Thu 15:00\n2️⃣ Fri 10:00\n\n\
         WEB-31 Pictures for the launch page · In progress\nhttps://iii.dev/web-31\n\n\
         Orders by day\nMon: 1,842.50\nTue"
    );
}

#[test]
fn a_released_version_reads_an_edit_as_the_new_words_with_the_same_ending() {
    let mut text = full("Two things.");
    let ending = ending(text.ask.as_ref(), &text.things, text.voice.as_ref());
    let edit = Content::Edit {
        target: ID.into(),
        text: with_ending("Three things.", &ending),
        mentions: vec![],
        previews: None,
    };
    edit.check().unwrap();
    let released: Released = serde_json::from_str(&serde_json::to_string(&edit).unwrap()).unwrap();
    assert!(released.takes());
    let Released::Edit { text: words, .. } = released else {
        panic!("an edit is an edit");
    };
    text.text = "Three things.".into();
    text.say_parts();
    assert_eq!(words, text.text);
    assert_eq!(said(&words, &ending), "Three things.");
}

#[test]
fn a_message_without_parts_is_written_as_before() {
    let content = Content::Text(Text {
        text: "hello".into(),
        ..Text::default()
    });
    let written = serde_json::to_value(&content).unwrap();
    assert_eq!(written, json!({ "type": "text", "text": "hello" }));
}

#[test]
fn the_ending_is_cut_off_again_and_nothing_else() {
    let parts = full("");
    let whole = ending(parts.ask.as_ref(), &parts.things, parts.voice.as_ref());
    for words in [
        "",
        "Two things.",
        "Two\n\nthings.\n",
        // Somebody who writes what the ending says keeps their words.
        "1️⃣ Thu 15:00\n2️⃣ Fri 10:00",
        &whole,
    ] {
        assert_eq!(said(&with_ending(words, &whole), &whole), words);
    }
    // It is not there, or not after an empty line: the text says it all.
    for text in ["hello", "", &format!("hello{whole}"), &format!("{whole}\n")] {
        assert_eq!(said(text, &whole), text);
    }
    assert_eq!(said("hello", ""), "hello");
    assert_eq!(with_ending("hello", ""), "hello");
}

#[test]
fn a_voice_message_that_nobody_listened_to_says_how_long_it_is() {
    let short = Voice {
        seconds: 8,
        ..voice("")
    };
    assert_eq!(ending(None, &[], Some(&short)), "🎤 0:08");
    assert_eq!(spoken(None, &[]), "");
    assert_eq!(spoken(Some(&ask()), &[]).lines().count(), 3);
}

#[test]
fn an_answer_is_one_emoji_that_a_released_version_sends_too() {
    assert_eq!(answer(0, None), "1️⃣");
    assert_eq!(answer(4, Some(24)), "5️⃣×24");
    for (at, number) in [(0, None), (4, None), (1, Some(1)), (2, Some(999))] {
        let emoji = answer(at, number);
        assert_eq!(answered(&emoji), Some((at, number)), "{emoji}");
        let react = Content::React {
            target: ID.into(),
            emoji,
            on: true,
        };
        react.check().unwrap();
        let written = serde_json::to_string(&react).unwrap();
        let released: Released = serde_json::from_str(&written).unwrap();
        assert!(released.takes(), "{written}");
        // So a first server takes it.
        assert!(!react.is_new());
    }
    assert_eq!(answered("1\u{20e3}"), Some((0, None)));
    for other in [
        "👍",
        "0️⃣",
        "6️⃣",
        "1",
        "1️⃣×",
        "1️⃣×0",
        "1️⃣×1000",
        "1️⃣×07",
        "1️⃣×+7",
        "1️⃣x2",
        "1️⃣2",
        "",
        ":one:",
    ] {
        assert_eq!(answered(other), None, "{other}");
    }
}

#[test]
fn what_is_not_well_made_is_not_sent() {
    let good = full("Two things.");
    Content::Text(good.clone()).check().unwrap();
    let refused = |change: &dyn Fn(&mut Text)| {
        let mut text = good.clone();
        change(&mut text);
        Content::Text(text).check().unwrap_err().message
    };
    let ask = |change: &dyn Fn(&mut Ask)| refused(&|t| change(t.ask.as_mut().unwrap()));
    let thing = |change: &dyn Fn(&mut Thing)| refused(&|t| change(&mut t.things[0]));
    let voice = |change: &dyn Fn(&mut Voice)| refused(&|t| change(t.voice.as_mut().unwrap()));

    for question in [
        "",
        " ",
        "a\nb",
        "a ",
        "a\u{202e}b",
        "a\u{2028}b",
        &"a".repeat(301),
    ] {
        assert!(ask(&|a| a.question = question.into()).starts_with("A question is one line"));
    }
    for option in ["", "a\nb", "\u{2066}a", &"a".repeat(61)] {
        assert!(ask(&|a| a.options[1] = option.into()).starts_with("An answer is one line"));
    }
    assert!(ask(&|a| a.options.truncate(1)).contains("2 to 5"));
    let many = ["1", "2", "3", "4", "5", "6"].map(String::from);
    assert!(ask(&|a| a.options = many.to_vec()).contains("2 to 5"));
    assert!(ask(&|a| a.options[1] = "Thu 15:00".into()).contains("the same"));

    let card = "this card is not well made";
    let mark = |name: &str| Mark {
        name: name.into(),
        tone: Tone::Neutral,
    };
    let row = |value: f64, shown: &str| Row {
        name: "Mon".into(),
        value,
        shown: shown.into(),
    };
    assert_eq!(thing(&|t| t.kind = String::new()), card);
    assert_eq!(thing(&|t| t.kind = "k".repeat(41)), card);
    assert_eq!(thing(&|t| t.id = "i".repeat(201)), card);
    assert_eq!(thing(&|t| t.key = "WEB\n31".into()), card);
    assert_eq!(thing(&|t| t.title = String::new()), card);
    assert_eq!(thing(&|t| t.title = "t".repeat(301)), card);
    assert_eq!(thing(&|t| t.text = "t".repeat(601)), card);
    assert_eq!(thing(&|t| t.state = "\u{202e}enoD".into()), card);
    for url in ["javascript:alert(1)", "file:///etc", "https://a b", "x"] {
        assert_eq!(thing(&|t| t.url = url.into()), card, "{url}");
    }
    assert_eq!(thing(&|t| t.lanes = vec!["a".into(); 7]), card);
    assert_eq!(thing(&|t| t.lanes = vec![String::new()]), card);
    assert_eq!(thing(&|t| t.marks = vec![mark("a"); 13]), card);
    assert_eq!(thing(&|t| t.marks = vec![mark("")]), card);
    assert_eq!(thing(&|t| t.rows = vec![row(1.0, ""); 13]), card);
    assert_eq!(thing(&|t| t.rows = vec![row(f64::NAN, "")]), card);
    assert_eq!(thing(&|t| t.rows = vec![row(f64::INFINITY, "")]), card);
    assert_eq!(thing(&|t| t.rows = vec![row(1.0, &"1".repeat(41))]), card);
    assert!(refused(&|t| t.things = vec![ticket(); 6]).contains("at most 5 cards"));

    let bad = "this voice message is not well made";
    assert_eq!(voice(&|v| v.file = "../secret".into()), bad);
    assert_eq!(refused(&|t| t.files[0].mime = "text/html".into()), bad);
    assert_eq!(voice(&|v| v.seconds = 0), bad);
    assert_eq!(voice(&|v| v.seconds = 601), bad);
    assert_eq!(voice(&|v| v.peaks = vec![1; 97]), bad);
    assert_eq!(voice(&|v| v.peaks = vec![101]), bad);
    assert_eq!(voice(&|v| v.words = "w".repeat(MAX_TEXT + 1)), bad);
    assert_eq!(voice(&|v| v.words = "\u{202e}olleh".into()), bad);
}

#[test]
fn a_bad_part_that_comes_in_is_left_out_and_the_words_stay() {
    let good = serde_json::to_value(Content::Text(full("Two things."))).unwrap();
    assert_eq!(taken(good.clone()), full("Two things."));
    let with = |at: &str, value: Value| {
        let mut changed = good.clone();
        *changed.pointer_mut(at).unwrap() = value;
        let text = taken(changed);
        assert_eq!(text.text, full("Two things.").text, "{at}");
        assert_eq!(text.files.len(), 1);
        text
    };
    // What is too long, what writes backwards, what has another shape, and what a later version may write.
    for (at, value) in [
        ("/ask/question", json!("a\nb")),
        ("/ask/options", json!(["only one"])),
        (
            "/ask/options",
            json!([{ "text": "Thu" }, { "text": "Fri" }]),
        ),
        ("/ask/options/0", json!(7)),
        ("/ask", json!("When?")),
        ("/things/0/title", json!("\u{202e}x")),
        ("/things/1/rows/0/value", json!("many")),
        ("/things/1/rows/0/value", json!(null)),
        ("/things/0/lanes", json!(7)),
        ("/things", json!({ "kind": "ticket" })),
        ("/things", json!(vec![ticket(); 6])),
    ] {
        let text = with(at, value);
        // The ending says both, so neither is drawn beside it.
        assert!(text.ask.is_none() && text.things.is_empty(), "{at}");
        assert!(text.voice.is_some());
    }
    for (at, value) in [
        ("/voice/file", json!("7b0f6c1e-0000-4000-8000-00000000000b")),
        ("/voice/seconds", json!(-1)),
        ("/voice/peaks", json!([256])),
        ("/voice", json!([1])),
    ] {
        let text = with(at, value);
        assert!(text.voice.is_none(), "{at}");
        assert!(text.ask.is_some() && text.things.len() == 2);
    }
    // Nothing is not a mistake.
    let mut none = good.clone();
    none["ask"] = Value::Null;
    none["voice"] = Value::Null;
    assert_eq!(taken(none).things.len(), 2);
}

#[test]
fn a_tone_of_a_later_version_is_neutral() {
    let mut newer = serde_json::to_value(ticket()).unwrap();
    newer["tone"] = json!("sparkling");
    newer["kind"] = json!("invoice");
    newer["badge"] = json!({ "deep": [1] });
    let text = read(json!({ "type": "text", "text": "x", "things": [newer] }));
    let thing = &text.things[0];
    assert_eq!(
        (thing.tone, thing.kind.as_str()),
        (Tone::Neutral, "invoice")
    );
    thing.check().unwrap();
    assert_eq!(serde_json::to_value(Tone::Danger).unwrap(), "danger");
}
