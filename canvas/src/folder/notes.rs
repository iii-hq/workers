//! What people say about the screens, and what the agent answers.

use super::model::{By, Kind, Note, Round, Said, Status};
use super::watched::Talk;
use super::{Canvas, Event, What};
use crate::error::{Res, bad, codes, not_found, refuse};

/// Notes not sent yet, and notes in a round.
pub(crate) const MOST_NOTES: usize = 500;
/// Letters in a note, and in an answer.
const MOST_WORDS: usize = 4_000;
/// How far back a note is looked for.
const BACK: usize = 20;
/// An agent just told of notes reads all there are when it comes to them.
const JUST_TOLD: i64 = 20_000;
/// Sent again with nothing new this soon, it is the same press of the button.
const JUST_SENT: i64 = 60_000;

/// What somebody wrote, as it is kept.
pub fn words(text: &str, what: &str) -> Res<String> {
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
                return Err(bad(format!(
                    "the note {to} asked nothing: write this one without `reply_to`"
                )));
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

    /// The round whose notes this request sent. The answer to it may be
    /// nowhere else: a crash can come between the round and `canvas.json`.
    pub fn sent_by(&mut self, request: &str) -> Option<(u32, usize)> {
        let sent = |round: &Round| round.requests.iter().any(|known| known == request);
        self.last_rounds(sent)
    }

    /// The batch that was sent a moment ago.
    pub fn just_sent(&mut self) -> Option<(u32, usize)> {
        let now = self.now;
        self.last_rounds(|round| {
            round.kind == Kind::Notes && (0..JUST_SENT).contains(&(now - round.created_at))
        })
    }

    fn last_rounds(&mut self, is: impl Fn(&Round) -> bool) -> Option<(u32, usize)> {
        let last = self.round_numbers().ok()?.into_iter().rev().take(3);
        for n in last {
            if let Some(round) = self.round(n).ok().filter(|round| is(round)) {
                return Some((n, round.notes.len()));
            }
        }
        None
    }

    /// Sends every note that waits, as one round. With `again`, tells of that
    /// round once more. Its number, and how many notes it has.
    pub fn send_notes(&mut self, again: Option<u32>, request: Option<&str>) -> Res<(u32, usize)> {
        let sent = self.waiting().map(|round| round.n);
        if again.is_some() && again != sent {
            return Err(refuse(
                codes::BAD_REQUEST,
                "only a round that no agent has read is sent again: write what is new with canvas::notes::add, and send it",
            ));
        }
        if self.file.notes.is_empty() && again.is_none() {
            return Err(bad(
                "there are no notes to send: write one with canvas::notes::add",
            ));
        }
        let now = self.now;
        let notes = std::mem::take(&mut self.file.notes);
        self.replies_went(&notes, i64::MAX)?;
        let n = match sent {
            Some(n) => {
                let round = self.round_mut(n)?;
                if round.notes.len() + notes.len() > MOST_NOTES {
                    return Err(refuse(codes::TOO_BIG, "too many notes in one round"));
                }
                round.notes.extend(notes);
                // The wait for an answer begins again.
                round.created_at = now;
                // And so does looking after it.
                round.reminded_at = None;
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
        if let Some(request) = request {
            self.round_mut(n)?.requests.push(request.to_string());
        }
        self.changed(What::Notes);
        self.settle()?;
        let round = self.round(n)?;
        let (count, told_at) = (round.notes.len(), round.told_at);
        // One batch never costs two turns: an agent on its way to the first
        // notes reads these with them.
        let on_its_way = told_at.is_some_and(|at| now - at < JUST_TOLD)
            || (told_at.is_some() && self.heard.agent == Talk::Busy);
        // Who draws a round isn't interrupted: it hears when that one ends.
        if again.is_some() || (self.drawing().is_none() && !on_its_way) {
            self.tell_of_notes(n)?;
        }
        Ok((n, count))
    }

    /// Says that notes wait.
    fn tell_of_notes(&mut self, n: u32) -> Res<()> {
        let now = self.now;
        let round = self.round_mut(n)?;
        round.told_at = Some(now);
        round.reminded_at = None;
        round.tells += 1;
        let count = round.notes.len();
        self.events.push(Event::Notes {
            canvas_id: self.id.clone(),
            title: self.file.title.clone(),
            round: n,
            count,
        });
        Ok(())
    }

    /// Tells of notes that waited for a turn to end, if no agent read them in
    /// it. Whether it did.
    pub fn tell_held(&mut self, n: u32) -> Res<bool> {
        let held = self
            .unread()
            .is_some_and(|round| round.n == n && round.told_at.is_none());
        if held {
            self.tell_of_notes(n)?;
        }
        Ok(held)
    }

    /// What to say to an agent that was told of notes and read nothing. The
    /// key is the same however often it is asked for.
    pub fn reminder(&self, n: u32) -> Option<Reminder> {
        let round = self.unread().filter(|round| {
            round.n == n && round.told_at.is_some() && round.reminded_at.is_none()
        })?;
        let again = match round.tells {
            0 | 1 => String::new(),
            tells => format!("-{tells}"),
        };
        Some(Reminder {
            session_id: self.file.agent.as_ref()?.session_id.clone(),
            text: notes_wait(&self.id, n, round.notes.len()),
            key: format!("canvas-{}-{n}{again}", self.id),
        })
    }

    pub fn reminded(&mut self, n: u32) -> Res<()> {
        if self.unread().is_some_and(|round| round.n == n) {
            let now = self.now;
            self.round_mut(n)?.reminded_at = Some(now);
        }
        Ok(())
    }

    /// The agent was told of what waits in another way.
    pub fn told_already(&mut self) -> Res<()> {
        let now = self.now;
        if let Some(n) = self.unread().map(|round| round.n) {
            let round = self.round_mut(n)?;
            round.told_at = Some(now);
            round.reminded_at = None;
            round.tells += 1;
        }
        Ok(())
    }

    /// The notes of a round. Reading the ones that wait begins their round.
    pub fn read_notes(&mut self, n: Option<u32>, by: Option<By>) -> Res<Round> {
        let waits = self.waiting().map(|round| round.n);
        let new = self.unread().map(|round| round.n);
        let n = match n.or(new) {
            Some(n) => n,
            None => {
                let open = self.drawing().filter(|round| !round.notes.is_empty());
                return open
                    .cloned()
                    .ok_or_else(|| not_found(
                        "no notes wait to be read, and there is nothing to do about it: the person sends them when they like",
                    ));
            }
        };
        if waits == Some(n) {
            self.end_quiet_round()?;
            let was = self.scene();
            self.begin(was, by);
        }
        if new == Some(n) {
            let now = self.now;
            self.round_mut(n)?.read_at = Some(now);
        }
        self.round(n).cloned()
    }

    /// Where a note that was sent is, in the last `back` rounds: its round, and
    /// its place in it.
    pub(super) fn sent_note(&mut self, id: &str, back: usize) -> Res<Option<(u32, usize)>> {
        for n in self.round_numbers()?.into_iter().rev().take(back) {
            let Ok(round) = self.round(n) else { continue };
            if let Some(at) = round.notes.iter().position(|note| note.id == id) {
                return Ok(Some((n, at)));
            }
        }
        Ok(None)
    }

    fn find_note(&mut self, id: &str) -> Res<(u32, usize)> {
        if let Some(found) = self.sent_note(id, BACK)? {
            return Ok(found);
        }
        if self.file.notes.iter().any(|note| note.id == id) {
            return Err(not_found(format!(
                "the person hasn't sent the note {id} yet: it comes when they do"
            )));
        }
        let id: String = id.chars().take(40).collect();
        Err(not_found(format!(
            "there is no note {id:?} in the last {BACK} rounds. canvas::notes::read has the ones to answer, with their ids"
        )))
    }

    /// Says what was done about a note, asks what has to be known, or both:
    /// with a question it is the person's turn. What was said before is
    /// replaced.
    pub fn answer(
        &mut self,
        id: &str,
        text: Option<&str>,
        question: Option<&str>,
    ) -> Res<(u32, Note)> {
        let text = text.map(|text| words(text, "an answer")).transpose()?;
        let question = question.map(|text| words(text, "a question")).transpose()?;
        if text.is_none() && question.is_none() {
            return Err(bad(format!("give `text`, `question` or both for {id}")));
        }
        let (n, at) = self.find_note(id)?;
        if self.waiting().is_some_and(|round| round.n == n) {
            return Err(refuse(
                codes::NOTES_WAIT,
                "read the notes first: canvas::notes::read",
            ));
        }
        let at_once = self.now;
        let said = |text: Option<String>| text.map(|text| Said { text, at: at_once });
        let round = self.round_mut(n)?;
        let note = &mut round.notes[at];
        (note.answer, note.question) = (said(text), said(question));
        let note = note.clone();
        if note.question.is_some() {
            self.asks_again(id);
        }
        self.changed(What::Notes);
        Ok((n, note))
    }

    pub(super) fn tell_what_waits(&mut self) -> Res<()> {
        match self.waiting().map(|round| round.n) {
            Some(n) => self.tell_of_notes(n),
            None => Ok(()),
        }
    }
}

/// How an agent is told, in a line. Nothing in it is of anybody's writing: it
/// is what makes the agent do something.
pub fn notes_wait(canvas_id: &str, round: u32, count: usize) -> String {
    let notes = match count {
        1 => "1 note waits".to_string(),
        count => format!("{count} notes wait"),
    };
    format!(
        "{notes} for you on the canvas {canvas_id}. Read them with canvas::notes::read \
         {{\"canvas_id\":\"{canvas_id}\",\"round\":{round}}}."
    )
}

/// What a conversation is told when it missed that notes came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    pub session_id: String,
    pub text: String,
    /// Said twice with the same one, it is heard once.
    pub key: String,
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
