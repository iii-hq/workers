//! What people say about the screens, and what the agent answers.

use super::model::{By, Kind, Note, Round, Said, Status};
use super::rounds::Finish;
use super::{Canvas, Event, What};
use crate::error::{Res, bad, codes, not_found, refuse};

/// Notes not sent yet, and notes in a round.
const MOST_NOTES: usize = 500;
/// Letters in a note, and in an answer.
const MOST_WORDS: usize = 4_000;
/// How far back a note is looked for.
const BACK: usize = 20;

fn words(text: &str, what: &str) -> Res<String> {
    let text: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    if text.is_empty() {
        return Err(bad(format!("{what} needs words")));
    }
    if text.chars().count() > MOST_WORDS {
        return Err(refuse(
            codes::TOO_BIG,
            format!("{what} has more than {MOST_WORDS} letters"),
        ));
    }
    Ok(text)
}

fn point(note: &Note) -> Res<()> {
    match (note.x, note.y) {
        (None, None) => Ok(()),
        (Some(x), Some(y)) if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) => {
            match note.board {
                Some(_) => Ok(()),
                None => Err(bad("a place needs the screen it is on")),
            }
        }
        _ => Err(bad(
            "`x` and `y` go together, each from 0 to 1 of the screen",
        )),
    }
}

impl Canvas<'_> {
    /// Keeps a note until it is sent. Its id and its moment are given here.
    pub fn add_note(&mut self, note: Note) -> Res<Note> {
        if self.file.notes.len() >= MOST_NOTES {
            return Err(refuse(codes::TOO_BIG, "too many notes wait to be sent"));
        }
        let mut note = Note {
            id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
            words: words(&note.words, "a note")?,
            at: self.now,
            answer: None,
            question: None,
            ..note
        };
        if let Some(to) = &note.reply_to {
            let (n, at) = self.find_note(to)?;
            let asked = &self.round(n)?.notes[at];
            if asked.question.is_none() {
                return Err(bad(format!("the note {to} asked nothing")));
            }
            if note.board.is_none() {
                (note.board, note.x, note.y) = (asked.board.clone(), asked.x, asked.y);
            }
        } else if let Some(board) = &note.board {
            self.board(board)?;
        }
        point(&note)?;
        self.file.notes.push(note.clone());
        self.changed(What::Notes);
        Ok(note)
    }

    fn draft(&mut self, id: &str) -> Res<usize> {
        let found = self.file.notes.iter().position(|note| note.id == id);
        found.ok_or_else(|| match self.find_note(id) {
            Ok(_) => refuse(codes::BAD_REQUEST, "this note was sent already"),
            Err(refusal) => refusal,
        })
    }

    /// Changes a note that wasn't sent: its words, or where it points.
    pub fn edit_note(
        &mut self,
        id: &str,
        said: Option<String>,
        at: Option<(Option<f64>, Option<f64>)>,
    ) -> Res<Note> {
        let index = self.draft(id)?;
        let mut note = self.file.notes[index].clone();
        if let Some(said) = said {
            note.words = words(&said, "a note")?;
        }
        if let Some((x, y)) = at {
            (note.x, note.y) = (x, y);
        }
        point(&note)?;
        self.file.notes[index] = note.clone();
        self.changed(What::Notes);
        Ok(note)
    }

    pub fn remove_note(&mut self, id: &str) -> Res<Note> {
        let index = self.draft(id)?;
        let note = self.file.notes.remove(index);
        self.changed(What::Notes);
        Ok(note)
    }

    /// Sends every note that waits, as one round. With `again`, tells of that
    /// round once more. Its number, and how many notes it has.
    pub fn send_notes(&mut self, again: Option<u32>) -> Res<(u32, usize)> {
        let sent = self.waiting().map(|round| round.n);
        if again.is_some() && again != sent {
            return Err(refuse(
                codes::BAD_REQUEST,
                "only a round that no agent has read is sent again",
            ));
        }
        if self.file.notes.is_empty() && again.is_none() {
            return Err(bad("there are no notes to send"));
        }
        let now = self.now;
        let notes = std::mem::take(&mut self.file.notes);
        let n = match sent {
            Some(n) => {
                let round = self.round_mut(n)?;
                if round.notes.len() + notes.len() > MOST_NOTES {
                    return Err(refuse(codes::TOO_BIG, "too many notes in one round"));
                }
                round.notes.extend(notes);
                // The wait for an answer begins again.
                round.created_at = now;
                n
            }
            None => self.add_round(Round {
                kind: Kind::Notes,
                status: Status::Sent,
                created_at: now,
                notes,
                ..Round::default()
            }),
        };
        let count = self.round(n)?.notes.len();
        self.changed(What::Notes);
        self.settle()?;
        // Who draws a round isn't interrupted: it hears when that one ends.
        if again.is_some() || self.drawing().is_none() {
            self.tell_of_notes(n, count);
        }
        Ok((n, count))
    }

    /// Says that notes wait.
    fn tell_of_notes(&mut self, round: u32, count: usize) {
        self.events.push(Event::Notes {
            canvas_id: self.id.clone(),
            title: self.file.title.clone(),
            round,
            count,
        });
    }

    /// The notes of a round. Reading the ones that wait begins their round.
    pub fn read_notes(&mut self, n: Option<u32>, by: Option<By>) -> Res<Round> {
        let waits = self.waiting().map(|round| round.n);
        let n = match n.or(waits) {
            Some(n) => n,
            None => {
                let open = self.drawing().filter(|round| !round.notes.is_empty());
                return open
                    .cloned()
                    .ok_or_else(|| not_found("no notes wait to be read"));
            }
        };
        if waits == Some(n) {
            self.end_quiet_round()?;
            let was = self.scene();
            self.begin(was, by);
            let now = self.now;
            self.round_mut(n)?.read_at = Some(now);
        }
        self.round(n).cloned()
    }

    /// Where a note that was sent is: its round, and its place in it.
    fn find_note(&mut self, id: &str) -> Res<(u32, usize)> {
        for n in self.round_numbers()?.into_iter().rev().take(BACK) {
            let Ok(round) = self.round(n) else { continue };
            if let Some(at) = round.notes.iter().position(|note| note.id == id) {
                return Ok((n, at));
            }
        }
        let id: String = id.chars().take(40).collect();
        Err(not_found(format!("there is no note {id:?}")))
    }

    /// Answers a note, or asks about it. The one there was is replaced.
    pub fn answer(&mut self, id: &str, text: &str, asks: bool) -> Res<(u32, Note)> {
        let text = words(text, if asks { "a question" } else { "an answer" })?;
        let (n, at) = self.find_note(id)?;
        if self.waiting().is_some_and(|round| round.n == n) {
            return Err(refuse(
                codes::NOTES_WAIT,
                "read the notes first: canvas::notes::read",
            ));
        }
        let said = Some(Said { text, at: self.now });
        let round = self.round_mut(n)?;
        let note = &mut round.notes[at];
        (note.answer, note.question) = if asks { (None, said) } else { (said, None) };
        let note = note.clone();
        self.changed(What::Notes);
        Ok((n, note))
    }

    /// Ends the round, and tells of the notes that waited for that.
    pub fn finish(&mut self, summary: Option<String>) -> Res<Finish> {
        let ended = self.finish_round(summary)?;
        if matches!(ended, Finish::Closed(_)) {
            self.tell_what_waits();
        }
        Ok(ended)
    }

    pub(super) fn tell_what_waits(&mut self) {
        if let Some((n, count)) = self.waiting().map(|round| (round.n, round.notes.len())) {
            self.tell_of_notes(n, count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn note(board: &str, words: &str) -> Note {
        Note {
            board: Some(board.into()),
            x: Some(0.5),
            y: Some(0.25),
            words: words.into(),
            ..Note::default()
        }
    }

    #[test]
    fn a_note_waits_can_be_changed_and_is_sent_once() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.finish();
        let first = box_
            .with(|canvas| canvas.add_note(note("cart", " Bigger \n")))
            .unwrap();
        assert_eq!(first.words, "Bigger");
        let second = box_
            .with(|canvas| canvas.add_note(note("cart", "No")))
            .unwrap();
        let at = Some((Some(1.0), Some(0.0)));
        let moved = box_
            .with(|canvas| canvas.edit_note(&first.id, Some("Much bigger".into()), at))
            .unwrap();
        assert_eq!((moved.words.as_str(), moved.x), ("Much bigger", Some(1.0)));
        box_.with(|canvas| canvas.remove_note(&second.id)).unwrap();
        box_.heard();
        assert_eq!(box_.with(|canvas| canvas.send_notes(None)).unwrap(), (2, 1));
        assert!(box_.heard().contains(&Event::Notes {
            canvas_id: box_.id.clone(),
            title: "Checkout in one page".into(),
            round: 2,
            count: 1,
        }));
        let late = box_.with(|canvas| canvas.edit_note(&first.id, None, None));
        assert!(late.unwrap_err().message.contains("sent already"));
        let nothing = box_.with(|canvas| canvas.send_notes(None));
        assert_eq!(nothing.unwrap_err().code, codes::BAD_REQUEST);
        // It can be told again while nobody read it.
        assert_eq!(
            box_.with(|canvas| canvas.send_notes(Some(2))).unwrap(),
            (2, 1)
        );
        box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
        assert!(box_.with(|canvas| canvas.send_notes(Some(2))).is_err());
        assert_eq!(box_.round(2).notes, [moved]);
    }

    #[test]
    fn what_isnt_a_note_is_refused() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        let place = |x, y| Note {
            x,
            y,
            ..note("cart", "x")
        };
        for (note, code) in [
            (note("nowhere", "x"), codes::NOT_FOUND),
            (note("cart", " \n\u{0} "), codes::BAD_REQUEST),
            (note("cart", &"x".repeat(MOST_WORDS + 1)), codes::TOO_BIG),
            (place(Some(1.5), Some(0.0)), codes::BAD_REQUEST),
            (place(Some(f64::NAN), Some(0.0)), codes::BAD_REQUEST),
            (place(Some(0.5), None), codes::BAD_REQUEST),
            (
                Note {
                    board: None,
                    ..note("cart", "x")
                },
                codes::BAD_REQUEST,
            ),
            (
                Note {
                    reply_to: Some("nobody".into()),
                    ..note("cart", "x")
                },
                codes::NOT_FOUND,
            ),
        ] {
            let words = note.words.len();
            let refused = box_.with(|canvas| canvas.add_note(note)).unwrap_err();
            assert_eq!(refused.code, code, "{words} {refused}");
        }
        let whole = Note {
            board: None,
            x: None,
            y: None,
            ..note("", "Calmer")
        };
        assert!(
            box_.with(|canvas| canvas.add_note(whole)).is_ok(),
            "about all of it"
        );
    }

    #[test]
    fn a_question_is_answered_by_another_note() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.finish();
        let first = box_
            .with(|canvas| canvas.add_note(note("cart", "Add a tip")))
            .unwrap();
        box_.with(|canvas| canvas.send_notes(None)).unwrap();
        let early = box_.with(|canvas| canvas.answer(&first.id, "Done", false));
        assert_eq!(early.unwrap_err().code, codes::NOTES_WAIT);
        box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
        let reply = Note {
            words: "10 %".into(),
            reply_to: Some(first.id.clone()),
            ..Note::default()
        };
        assert!(
            box_.with(|canvas| canvas.add_note(reply.clone())).is_err(),
            "nothing was asked"
        );
        let (n, asked) = box_
            .with(|canvas| canvas.answer(&first.id, "How much?", true))
            .unwrap();
        assert_eq!((n, asked.question.unwrap().text.as_str()), (2, "How much?"));
        let reply = box_.with(|canvas| canvas.add_note(reply)).unwrap();
        assert_eq!((reply.board.as_deref(), reply.x), (Some("cart"), Some(0.5)));
        box_.with(|canvas| canvas.answer(&first.id, "Added", false))
            .unwrap();
        assert_eq!(box_.round(2).notes[0].question, None);
    }

    #[test]
    fn notes_sent_while_it_draws_are_told_when_it_ends() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.finish();
        let send = |words: &str| {
            box_.with(|canvas| canvas.add_note(note("cart", words)))
                .unwrap();
            box_.with(|canvas| canvas.send_notes(None)).unwrap()
        };
        send("Bigger");
        let first = box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
        assert_eq!(first.status, Status::Drawing);
        box_.heard();
        assert_eq!(send("Bolder"), (3, 1));
        let told = |event: &Event| {
            matches!(
                event,
                Event::Notes {
                    round: 3,
                    count: 1,
                    ..
                }
            )
        };
        assert!(!box_.heard().iter().any(told), "it isn't interrupted");
        let next = box_
            .with(|canvas| canvas.read_notes(None, None))
            .unwrap_err();
        assert_eq!(next.code, codes::ROUND_OPEN, "first the one it has");
        let same = box_
            .with(|canvas| canvas.read_notes(Some(2), None))
            .unwrap();
        assert_eq!(same.notes, first.notes);
        box_.heard();
        let id = first.notes[0].id.clone();
        box_.with(|canvas| canvas.answer(&id, "Done", false))
            .unwrap();
        box_.with(|canvas| canvas.finish(None)).unwrap();
        assert_eq!(box_.heard().iter().filter(|event| told(event)).count(), 1);
        assert_eq!(
            box_.with(|canvas| canvas.read_notes(None, None)).unwrap().n,
            3
        );
        let again = box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
        assert_eq!(again.n, 3, "read once more, it is the same");
    }

    /// What is drawn in a conversation has no end that anybody says.
    #[test]
    fn notes_dont_wait_for_an_end_nobody_says() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        let send = || {
            box_.with(|canvas| canvas.add_note(note("cart", "Bigger")))
                .unwrap();
            box_.with(|canvas| canvas.send_notes(None)).unwrap();
        };
        let told = || {
            let heard = box_.heard();
            let notes = heard
                .iter()
                .filter(|event| matches!(event, Event::Notes { .. }));
            notes.count()
        };
        send();
        assert_eq!(told(), 0, "it may be drawing");
        box_.store.pass(59_000);
        box_.store.settle_all().unwrap();
        assert_eq!(told(), 0);
        box_.store.pass(2_000);
        box_.store.settle_all().unwrap();
        assert_eq!(told(), 1);
        box_.store.settle_all().unwrap();
        assert_eq!(told(), 0, "once");
    }
}
