//! A question of the agent is asked until the person answers it, and never
//! again after that: not once the round with the answer began, nor later.

mod support;

use std::path::PathBuf;

use serde_json::{Value, json};
use support::{Desk, desk};

/// A canvas where the agent asked something about the note of round 2.
struct Asked {
    desk: Desk,
    canvas: String,
    note: String,
}

async fn asked() -> Asked {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1>").await;
    let mut asked = Asked {
        desk,
        canvas,
        note: String::new(),
    };
    asked.agent("canvas::rounds::finish", json!({})).await;
    asked.note = asked.write("Make it clearer", None).await;
    asked.send().await;
    asked.agent("canvas::notes::read", json!({})).await;
    asked.ask("The price or the button?").await;
    asked.agent("canvas::rounds::finish", json!({})).await;
    asked
}

impl Asked {
    async fn on(&self, function: &str, mut payload: Value) -> Value {
        payload["canvas_id"] = json!(self.canvas);
        self.desk.call(function, payload).await
    }

    async fn agent(&self, function: &str, mut payload: Value) -> Value {
        payload["session_id"] = json!("s-1");
        self.on(function, payload).await
    }

    async fn write(&self, words: &str, reply_to: Option<&str>) -> String {
        let mut note = json!({ "board": "cart", "words": words });
        if let Some(id) = reply_to {
            note["reply_to"] = json!(id);
        }
        let added = self.on("canvas::notes::add", note).await;
        added["note"]["id"].as_str().unwrap().to_string()
    }

    async fn reply(&self) -> String {
        self.write("The price", Some(&self.note)).await
    }

    async fn send(&self) {
        self.on("canvas::notes::send", json!({})).await;
    }

    async fn ask(&self, question: &str) {
        self.desk.worker.store.pass(1_000);
        let answers = json!([{ "note": self.note, "question": question }]);
        self.agent("canvas::notes::answer", json!({ "answers": answers }))
            .await;
        self.desk.worker.store.pass(1_000);
    }

    /// The agent takes the notes that wait, answers them and ends the round.
    async fn answer_all(&self) {
        let read = self.agent("canvas::notes::read", json!({})).await;
        let notes = read["details"]["notes"].as_array().unwrap().iter();
        let answers = notes.map(|note| json!({ "note": note["id"], "text": "Done" }));
        let answers: Vec<Value> = answers.collect();
        self.agent("canvas::notes::answer", json!({ "answers": answers }))
            .await;
        self.agent("canvas::rounds::finish", json!({})).await;
    }

    /// How the note is, wherever that is said.
    async fn state(&self) -> String {
        let round = self.on("canvas::rounds::get", json!({ "round": 2 })).await;
        let state = round["items"][0]["state"].as_str().unwrap().to_string();
        let notes = self.on("canvas::notes::list", json!({ "round": 2 })).await;
        assert_eq!(notes["notes"][0]["state"], json!(state));
        let row = self.desk.call("canvas::list", json!({})).await["canvases"][0].clone();
        let questions = match row["news"]["questions"].as_u64() {
            Some(_) => "asked",
            None => "done",
        };
        assert_eq!(state, questions, "{}", row["news"]);
        state
    }

    /// What another agent is told of it when it gets the canvas.
    async fn told(&self) -> String {
        let to = json!({ "harness": "claude-code" });
        self.on("canvas::hand", json!({ "to": to })).await;
        let begun = self.desk.around.begun.lock().unwrap();
        let text = begun.last().unwrap().1.clone();
        let line = text.lines().find(|line| line.contains("asked back, and"));
        line.unwrap_or_else(|| panic!("{text}")).to_string()
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.desk.worker.store.folder_of(&self.canvas).join(rel)
    }

    fn file(&self) -> String {
        std::fs::read_to_string(self.path("canvas.json")).unwrap()
    }

    /// As after a crash before `canvas.json` was written: the rounds are.
    fn put_back(&self, file: &str) {
        std::fs::write(self.path("canvas.json"), file).unwrap();
    }

    /// As the version before left it.
    fn forget(&self) {
        let mut file: Value = serde_json::from_str(&self.file()).unwrap();
        let known = file.as_object_mut().unwrap().remove("replied");
        assert!(known.is_some());
        self.put_back(&file.to_string());
    }
}

const OPEN: &str = "> asked back, and nobody answered yet: The price or the button?";
const ANSWERED: &str = "> asked back, and a later note answers it: The price or the button?";

#[tokio::test]
async fn a_question_is_answered_for_good() {
    let it = asked().await;
    assert_eq!(it.state().await, "asked");
    let reply = it.reply().await;
    assert_eq!(it.state().await, "done", "written");
    it.on("canvas::notes::remove", json!({ "note": reply }))
        .await;
    assert_eq!(it.state().await, "asked", "taken back before it went");
    it.reply().await;
    it.send().await;
    assert_eq!(it.state().await, "done", "sent");
    it.agent("canvas::notes::read", json!({})).await;
    assert_eq!(it.state().await, "done", "being drawn");
    it.answer_all().await;
    assert_eq!(it.state().await, "done", "that round is over");
    for words in ["Larger", "Calmer"] {
        it.write(words, None).await;
        it.send().await;
        it.answer_all().await;
        assert_eq!(it.state().await, "done", "{words}");
    }
    for round in [2, 1] {
        it.agent("canvas::rounds::bring-back", json!({ "round": round }))
            .await;
        assert_eq!(it.state().await, "done", "back to {round}");
    }
    assert_eq!(it.told().await, ANSWERED);
}

#[tokio::test]
async fn an_agent_that_takes_over_knows_what_is_still_asked() {
    let it = asked().await;
    assert_eq!(it.told().await, OPEN);
    it.reply().await;
    assert_eq!(it.told().await, OPEN, "nobody was sent the answer");
    it.send().await;
    assert_eq!(it.told().await, ANSWERED);
    it.on("canvas::notes::read", json!({})).await;
    assert_eq!(it.told().await, ANSWERED);
}

#[tokio::test]
async fn what_is_asked_after_the_answer_is_open() {
    let it = asked().await;
    it.reply().await;
    it.send().await;
    // Said again by an agent that hasn't read the answer.
    it.ask("The price, or the button?").await;
    assert_eq!(it.state().await, "done");
    it.agent("canvas::notes::read", json!({})).await;
    assert_eq!(it.state().await, "done");
    let before = it.file();
    it.ask("With the tax?").await;
    assert_eq!(it.state().await, "asked");
    it.put_back(&before);
    assert_eq!(it.state().await, "asked", "a crash came in between");
    it.answer_all().await;
    assert_eq!(it.state().await, "asked");
    it.reply().await;
    it.send().await;
    it.answer_all().await;
    assert_eq!(it.state().await, "done");
}

#[tokio::test]
async fn a_canvas_of_the_version_before_is_read_right() {
    let it = asked().await;
    it.forget();
    assert_eq!(it.state().await, "asked");
    it.reply().await;
    it.forget();
    assert_eq!(it.state().await, "done", "written");
    it.send().await;
    it.forget();
    assert_eq!(it.state().await, "done", "sent");
    it.answer_all().await;
    it.write("Larger", None).await;
    it.send().await;
    it.answer_all().await;
    it.forget();
    assert_eq!(it.state().await, "done", "two rounds later");
    // It was found once, and no round is read for it again.
    let third = it.path("rounds/003.json");
    let round = std::fs::read_to_string(&third).unwrap();
    assert!(round.contains("reply_to"));
    std::fs::write(&third, round.replace("reply_to", "was_to")).unwrap();
    assert_eq!(it.state().await, "done");
    std::fs::write(&third, round).unwrap();
    it.ask("With the tax?").await;
    it.forget();
    assert_eq!(it.state().await, "asked", "that is another question");
}

#[tokio::test]
async fn a_crash_as_the_answer_goes_loses_nothing() {
    for joins in [false, true] {
        let it = asked().await;
        if joins {
            // It goes with notes that wait already.
            it.write("Larger", None).await;
            it.send().await;
        }
        it.reply().await;
        let before = it.file();
        it.send().await;
        it.put_back(&before);
        assert_eq!(it.state().await, "done", "{joins}");
        let left = it.on("canvas::notes::list", json!({})).await;
        assert_eq!(left["notes"], json!([]), "{joins}: it was sent");
        it.answer_all().await;
        assert_eq!(it.state().await, "done", "{joins}: answered");
    }
}
