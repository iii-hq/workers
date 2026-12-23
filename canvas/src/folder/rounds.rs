//! A round: something asked, what was drawn for it, and the screens before
//! and after. One is drawn at a time; notes sent meanwhile wait as the next.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::model::{By, Kind, Note, Round, Scene, Status, compare};
use super::names::Rel;
use super::{Canvas, MAX_JSON, What};
use crate::error::{Res, codes, not_found, refuse};

const MINUTE: i64 = 60_000;
/// A round nobody started ends this long after the last write.
const QUIET: i64 = 10 * MINUTE;
/// And this long, when notes wait for it to end.
const QUIET_WITH_NOTES: i64 = MINUTE;
/// When a person should be told that no answer came.
const UNREAD: i64 = 2 * MINUTE;
const STILL: i64 = 15 * MINUTE;

/// How far a screen of a round is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Waiting,
    /// The one being drawn now.
    Drawing,
    Done,
}

/// How a request to end a round went.
#[derive(Debug, Clone, PartialEq)]
pub enum Finish {
    Closed(Box<Round>),
    /// These have no answer. Asked again, the round closes all the same.
    Unanswered(u32, Vec<Note>),
}

pub fn place(n: u32) -> Rel {
    super::rel(&format!("rounds/{n:03}.json"))
}

fn number(name: &str) -> Option<u32> {
    let n = name.strip_suffix(".json")?.parse().ok()?;
    (format!("{n:03}.json") == name).then_some(n)
}

/// The screens drawn since `was`.
pub(super) fn differ(was: &Scene, is: &Scene) -> Vec<String> {
    compare(was, is)
        .into_iter()
        .filter(|change| change.what != super::model::ChangeKind::Moved)
        .map(|change| change.board)
        .collect()
}

impl Round {
    /// What to call it. `first`: no round before it drew anything.
    pub fn title(&self) -> String {
        if let Some(title) = &self.title {
            return title.clone();
        }
        match self.kind {
            Kind::Brought => match self.brought.as_ref().map(|brought| brought.round) {
                Some(0) | None => "Back to the start".to_string(),
                Some(n) => format!("Back to round {n}"),
            },
            Kind::Notes => format!("Round {}", self.n),
            _ if self.n == 1 => "First drawing".to_string(),
            Kind::Asked => {
                let about = self.about.as_deref().unwrap_or_default();
                let mut title: String = about
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(60)
                    .collect();
                if title.len() < about.len() {
                    title = format!("{}…", title.trim_end());
                }
                title
            }
            Kind::Conversation => "In the conversation".to_string(),
        }
    }

    /// The screens it has to draw, and how far each is.
    pub fn steps(&self) -> Vec<(String, StepState)> {
        let mut boards: Vec<String> = self.plan.clone();
        let planned = !boards.is_empty();
        if !planned {
            for board in self.notes.iter().filter_map(|note| note.board.as_ref()) {
                if !boards.contains(board) {
                    boards.push(board.clone());
                }
            }
        }
        let mut now = self.status == Status::Drawing;
        boards
            .into_iter()
            .map(|board| {
                let mut notes = self
                    .notes
                    .iter()
                    .filter(|n| n.board.as_ref() == Some(&board));
                let done = match planned {
                    true => self.drawn.contains(&board),
                    false => notes.all(Note::is_answered),
                };
                let state = match done {
                    true => StepState::Done,
                    false if std::mem::take(&mut now) => StepState::Drawing,
                    false => StepState::Waiting,
                };
                (board, state)
            })
            .collect()
    }

    /// Whether the person has waited long enough to be told so.
    pub fn is_stuck(&self, now: i64) -> bool {
        match self.status {
            Status::Sent => now - self.created_at > UNREAD,
            Status::Drawing => now - self.last_sign() > STILL,
            _ => false,
        }
    }

    /// The last moment something came from who draws it.
    fn last_sign(&self) -> i64 {
        [self.wrote_at, self.read_at, self.started_at]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or(self.created_at)
    }

    pub fn unanswered(&self) -> Vec<Note> {
        let open = self.notes.iter().filter(|note| !note.is_answered());
        open.cloned().collect()
    }
}

impl Canvas<'_> {
    /// The rounds that aren't over, and any a crash kept from `canvas.json`.
    pub(super) fn find_rounds(&mut self) -> Res<()> {
        let numbers: Vec<u32> = self.round_numbers()?;
        let mut open = Vec::new();
        for n in numbers {
            if n > self.file.last_round || self.file.open_rounds.contains(&n) {
                match self.load(n) {
                    Ok(round) => {
                        let sent: Vec<_> = round.notes.iter().map(|note| note.id.clone()).collect();
                        if !round.status.is_over() {
                            open.push(n);
                        }
                        // A crash may have left them in both files.
                        self.file.notes.retain(|note| !sent.contains(&note.id));
                    }
                    Err(refusal) => tracing::warn!(canvas = %self.id, "{refusal}"),
                }
                if n > self.file.last_round {
                    self.file.last_round = n;
                    self.touched();
                }
            }
        }
        if open != self.file.open_rounds {
            self.file.open_rounds = open;
            self.touched();
        }
        Ok(())
    }

    /// Every round there is, the first one first.
    pub fn round_numbers(&self) -> Res<Vec<u32>> {
        let files = self.dir.files("rounds")?;
        let mut numbers: Vec<u32> = files.iter().filter_map(|(name, _)| number(name)).collect();
        numbers.sort_unstable();
        Ok(numbers)
    }

    fn load(&mut self, n: u32) -> Res<&mut Round> {
        if !self.rounds.contains_key(&n) {
            let read = self.dir.read(&place(n), MAX_JSON)?;
            let (bytes, _) = read.ok_or_else(|| {
                not_found(format!(
                    "there is no round {n}. canvas::rounds::list has them all"
                ))
            })?;
            let mut round: Round = serde_json::from_slice(&bytes).map_err(|error| {
                refuse(
                    codes::BROKEN,
                    format!("rounds/{n:03}.json can't be read: {error}"),
                )
            })?;
            round.n = n;
            self.rounds.insert(n, round);
        }
        Ok(self.rounds.get_mut(&n).expect("it was just put there"))
    }

    pub fn round(&mut self, n: u32) -> Res<&Round> {
        self.load(n).map(|round| &*round)
    }

    /// A round to change: it is written with the canvas.
    pub(super) fn round_mut(&mut self, n: u32) -> Res<&mut Round> {
        self.load(n)?;
        self.changed_rounds.insert(n);
        self.load(n)
    }

    fn open_one(&self, status: Status) -> Option<&Round> {
        let open = self.file.open_rounds.iter();
        open.filter_map(|n| self.rounds.get(n))
            .find(|round| round.status == status)
    }

    /// The round being drawn.
    pub fn drawing(&self) -> Option<&Round> {
        self.open_one(Status::Drawing)
    }

    /// Notes sent that no agent read yet.
    pub fn waiting(&self) -> Option<&Round> {
        self.open_one(Status::Sent)
    }

    pub(super) fn add_round(&mut self, round: Round) -> u32 {
        let n = self.file.last_round + 1;
        self.file.last_round = n;
        if !round.status.is_over() {
            self.file.open_rounds.push(n);
        }
        self.rounds.insert(n, Round { n, ..round });
        self.changed_rounds.insert(n);
        self.changed(What::Round);
        n
    }

    /// What was drawn since `was`, in the round being drawn: the one whose
    /// notes wait, if none is, or else one nobody announced.
    pub(super) fn drew(&mut self, was: Scene, boards: &[String]) {
        let n = match self.drawing().map(|round| round.n) {
            Some(n) => n,
            None => self.begin(was, None),
        };
        let now = self.now;
        if let Ok(round) = self.round_mut(n) {
            round.drawn.retain(|drawn| !boards.contains(drawn));
            round.drawn.extend(boards.iter().cloned());
            round.wrote_at = Some(now);
        }
    }

    /// A round begins: `was` is how the screens are before it.
    pub(super) fn begin(&mut self, was: Scene, by: Option<By>) -> u32 {
        let now = self.now;
        let by = by.or_else(|| self.drawer());
        if let Some(n) = self.waiting().map(|round| round.n)
            && let Ok(round) = self.round_mut(n)
        {
            round.status = Status::Drawing;
            round.started_at = Some(now);
            round.before = Some(was);
            round.by = by;
            self.changed(What::Round);
            return n;
        }
        self.add_round(Round {
            kind: Kind::Conversation,
            status: Status::Drawing,
            created_at: now,
            started_at: Some(now),
            before: Some(was),
            by,
            ..Round::default()
        })
    }

    /// Ends a round nobody announced, once nobody writes any more.
    pub(super) fn settle(&mut self) -> Res<()> {
        let quiet = match self.waiting() {
            Some(_) => QUIET_WITH_NOTES,
            None => QUIET,
        };
        let over = self.drawing().is_some_and(|round| {
            round.kind == Kind::Conversation && self.now - round.last_sign() >= quiet
        });
        if over {
            self.close_round(None)?;
            self.tell_what_waits();
        }
        Ok(())
    }

    /// A round asked for in words.
    pub fn start_round(&mut self, about: &str, title: Option<String>, by: Option<By>) -> Res<u32> {
        let about: String = about.trim().to_string();
        if about.is_empty() {
            return Err(crate::error::bad("say in `about` what was asked"));
        }
        if about.chars().count() > 4_000 {
            return Err(refuse(codes::TOO_BIG, "`about` has more than 4000 letters"));
        }
        if let Some(round) = self.waiting() {
            let count = round.notes.len();
            return Err(refuse(
                codes::NOTES_WAIT,
                format!("{count} notes wait to be read first: canvas::notes::read"),
            ));
        }
        self.end_quiet_round()?;
        let by = by.or_else(|| self.drawer());
        let (now, before) = (self.now, self.scene());
        Ok(self.add_round(Round {
            kind: Kind::Asked,
            status: Status::Drawing,
            title,
            about: Some(about),
            created_at: now,
            started_at: Some(now),
            before: Some(before),
            by,
            ..Round::default()
        }))
    }

    /// Ends the round being drawn if nobody announced it. Refused if somebody
    /// did: it is theirs to end.
    pub(super) fn end_quiet_round(&mut self) -> Res<()> {
        match self.drawing() {
            Some(round) if round.kind != Kind::Conversation => Err(refuse(
                codes::ROUND_OPEN,
                format!(
                    "round {} (\"{}\") is still open: end it with canvas::rounds::finish",
                    round.n,
                    round.title()
                ),
            )),
            Some(_) => self.close_round(None).map(|_| ()),
            None => Ok(()),
        }
    }

    pub fn finish_round(&mut self, summary: Option<String>) -> Res<Finish> {
        let Some(round) = self.drawing() else {
            return Err(match self.waiting() {
                Some(_) => refuse(
                    codes::NOTES_WAIT,
                    "nothing is being drawn, and notes wait: canvas::notes::read",
                ),
                None => not_found("no round is open: nothing was drawn since the last one ended"),
            });
        };
        let (n, open) = (round.n, round.unanswered());
        if !open.is_empty() && !round.warned {
            self.round_mut(n)?.warned = true;
            return Ok(Finish::Unanswered(n, open));
        }
        self.close_round(summary)
            .map(|round| Finish::Closed(Box::new(round)))
    }

    pub(super) fn close_round(&mut self, summary: Option<String>) -> Res<Round> {
        self.end_round(Status::Done, summary)
    }

    /// Another agent takes the canvas: what this one was drawing ends here.
    pub fn stop_round(&mut self) -> Res<Option<Round>> {
        match self.drawing() {
            Some(_) => self.end_round(Status::Stopped, None).map(Some),
            None => Ok(None),
        }
    }

    fn end_round(&mut self, status: Status, summary: Option<String>) -> Res<Round> {
        let Some(n) = self.drawing().map(|round| round.n) else {
            return Err(not_found("no round is open"));
        };
        let (now, after) = (self.now, self.scene());
        let round = self.round_mut(n)?;
        let before = round.before.clone().unwrap_or_default();
        round.changed = compare(&before, &after);
        round.after = Some(after);
        round.status = status;
        round.summary = summary;
        // One that ended by itself ended with the last write.
        round.done_at = Some(match (status, round.kind, &round.summary) {
            (Status::Done, Kind::Conversation, None) => round.last_sign().min(now),
            _ => now,
        });
        let round = round.clone();
        self.file.open_rounds.retain(|open| *open != n);
        self.changed(What::Round);
        Ok(round)
    }

    /// Who hears the notes, as who wrote something.
    pub(super) fn drawer(&self) -> Option<By> {
        self.file.agent.as_ref().map(|agent| By {
            who: super::model::Who::Agent,
            name: agent.title.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::ChangeKind;
    use super::super::testing::*;
    use super::*;

    fn note(box_: &Box_, board: &str, words: &str) -> String {
        let note = Note {
            board: Some(board.into()),
            words: words.into(),
            ..Note::default()
        };
        box_.with(|canvas| canvas.add_note(note)).unwrap().id
    }

    #[test]
    fn drawing_opens_a_round_that_ends_by_itself() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.store.pass(9 * MINUTE);
        box_.draw("cart", "<p>2");
        box_.store.pass(9 * MINUTE);
        box_.draw("pay", "<p>1");
        let wrote = box_.store.now();
        box_.store.pass(10 * MINUTE);
        let round = box_.round(1);
        assert_eq!(
            (round.status, round.title().as_str()),
            (Status::Done, "First drawing")
        );
        assert_eq!(round.changed.len(), 2);
        assert!(
            round.done_at.unwrap() - wrote < MINUTE,
            "it ended with the last write"
        );
        box_.draw("cart", "<p>3");
        assert_eq!(box_.round(2).title(), "In the conversation");
    }

    #[test]
    fn finish_says_what_changed() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.draw("old", "<p>1");
        box_.finish();
        box_.with(|canvas| canvas.start_round("A tip step", None, None))
            .unwrap();
        box_.draw("cart", "<p>2");
        box_.draw("cart", "<p>1");
        box_.draw("tip", "<p>1");
        box_.with(|canvas| canvas.remove_boards(&["old".into()]))
            .unwrap();
        let changed = box_.finish();
        let told: Vec<_> = changed.iter().map(|c| (c.board.as_str(), c.what)).collect();
        // The cart was drawn again and is as it was.
        assert_eq!(told, [("tip", ChangeKind::New), ("old", ChangeKind::Gone)]);
        let round = box_.round(2);
        assert_eq!(round.title(), "A tip step");
        assert_eq!(round.before.unwrap().boards.len(), 2);
    }

    #[test]
    fn a_round_that_was_announced_waits_to_be_ended() {
        let box_ = canvas();
        box_.with(|canvas| canvas.start_round("A tip step", None, None))
            .unwrap();
        let again = box_.with(|canvas| canvas.start_round("Another", None, None));
        assert_eq!(again.unwrap_err().code, codes::ROUND_OPEN);
        assert!(!box_.round(1).is_stuck(box_.store.now()));
        box_.store.pass(60 * MINUTE);
        let round = box_.round(1);
        assert_eq!(round.status, Status::Drawing);
        assert!(round.is_stuck(box_.store.now()));
        assert!(box_.with(|canvas| canvas.finish_round(None)).is_ok());
        let none = box_.with(|canvas| canvas.finish_round(None));
        assert_eq!(none.unwrap_err().code, codes::NOT_FOUND);
    }

    #[test]
    fn notes_wait_for_who_draws_and_not_for_long() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        note(&box_, "cart", "Bigger");
        let sent = box_.with(|canvas| canvas.send_notes(None)).unwrap();
        assert_eq!(sent, (2, 1));
        assert_eq!(box_.round(1).status, Status::Drawing, "it was just writing");
        let start = box_.with(|canvas| canvas.start_round("More", None, None));
        assert_eq!(start.unwrap_err().code, codes::NOTES_WAIT);
        // More notes before anybody read the first join them.
        note(&box_, "cart", "Bolder");
        assert_eq!(box_.with(|canvas| canvas.send_notes(None)).unwrap(), (2, 2));
        box_.store.pass(MINUTE);
        assert_eq!(box_.round(1).status, Status::Done);
        // Whoever draws now draws for the notes.
        box_.draw("cart", "<p>2");
        let round = box_.round(2);
        assert_eq!((round.status, round.drawn.len()), (Status::Drawing, 1));
        assert!(!box_.round(2).is_stuck(box_.store.now()));
    }

    #[test]
    fn a_note_without_an_answer_holds_the_end_once() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.finish();
        let (first, second) = (note(&box_, "cart", "Bigger"), note(&box_, "cart", "Why?"));
        box_.with(|canvas| canvas.send_notes(None)).unwrap();
        box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
        box_.with(|canvas| canvas.answer(&first, "Done", false))
            .unwrap();
        let end = || box_.with(|canvas| canvas.finish_round(None)).unwrap();
        let Finish::Unanswered(2, open) = end() else {
            panic!("it closed");
        };
        assert_eq!(open[0].id, second);
        assert!(matches!(end(), Finish::Closed(_)));
        assert_eq!(box_.round(2).unanswered().len(), 1);
    }

    #[test]
    fn the_person_sees_how_far_it_is() {
        let steps = |round: &Round| -> Vec<StepState> {
            round.steps().into_iter().map(|(_, state)| state).collect()
        };
        use StepState::*;
        let box_ = canvas();
        box_.with(|canvas| canvas.plan(vec![outline("a"), outline("b"), outline("c")]))
            .unwrap();
        assert_eq!(steps(&box_.round(1)), [Drawing, Waiting, Waiting]);
        box_.draw("b", "<p>1");
        assert_eq!(steps(&box_.round(1)), [Drawing, Done, Waiting]);
        box_.draw("a", "<p>1");
        assert_eq!(steps(&box_.round(1)), [Done, Done, Drawing]);
        box_.finish();
        let first = note(&box_, "b", "Bigger");
        note(&box_, "a", "Smaller");
        box_.with(|canvas| canvas.send_notes(None)).unwrap();
        assert_eq!(steps(&box_.round(2)), [Waiting, Waiting]);
        box_.with(|canvas| canvas.read_notes(None, None)).unwrap();
        assert_eq!(steps(&box_.round(2)), [Drawing, Waiting]);
        box_.with(|canvas| canvas.answer(&first, "Done", false))
            .unwrap();
        assert_eq!(steps(&box_.round(2)), [Done, Drawing]);
    }

    #[test]
    fn a_crash_between_the_two_files_loses_no_round() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.finish();
        note(&box_, "cart", "Bigger");
        let before = std::fs::read(box_.path("canvas.json")).unwrap();
        box_.with(|canvas| canvas.send_notes(None)).unwrap();
        // The round is on disk and what points at it isn't.
        std::fs::write(box_.path("canvas.json"), before).unwrap();
        let box_ = box_.again();
        let round = box_
            .with(|canvas| Ok(canvas.waiting().cloned()))
            .unwrap()
            .unwrap();
        assert_eq!((round.n, round.notes.len()), (2, 1));
        assert!(
            box_.with(|canvas| Ok(canvas.file.notes.is_empty()))
                .unwrap(),
            "sent once"
        );
        // And one that can't be read holds nobody.
        std::fs::write(box_.path("rounds/002.json"), "{").unwrap();
        std::fs::write(box_.path("rounds/9.json"), "{}").unwrap();
        assert!(box_.with(|canvas| Ok(canvas.waiting().is_none())).unwrap());
        assert_eq!(box_.draw("cart", "<p>2").id, "cart");
        assert_eq!(box_.round(3).status, Status::Drawing);
    }
}
