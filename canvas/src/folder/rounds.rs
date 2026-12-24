//! A round: something asked, what was drawn for it, and the screens before
//! and after. One is drawn at a time; notes sent meanwhile wait as the next.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::model::{By, Kind, Note, Round, Scene, Status, compare};
use super::names::Rel;
use super::watched::Talk;
use super::{Canvas, MAX_JSON, What};
use crate::error::{Res, codes, not_found, refuse};

const MINUTE: i64 = 60_000;
/// A round nobody started ends this long after the last write, when nobody can
/// tell whether who draws it is still at it.
const QUIET: i64 = 10 * MINUTE;
/// And this long, when notes wait for it to end.
const QUIET_WITH_NOTES: i64 = MINUTE;
/// An agent whose turn ended may have written this long ago at least.
const BREATH: i64 = 5_000;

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
    /// It had ended before.
    Already(Box<Round>),
    /// These have no answer. Asked again, the round closes all the same.
    Unanswered(u32, Vec<Note>),
}

pub fn place(n: u32) -> Rel {
    super::rel(&format!("rounds/{n:03}.json"))
}

pub(crate) fn number(name: &str) -> Option<u32> {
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

    /// The screens it has to draw or has drawn, and how far each is: what was
    /// planned, what the notes are on, and what was drawn besides. Of one that
    /// is over, only what it did.
    pub fn steps(&self) -> Vec<(String, StepState)> {
        let mut boards = self.plan.clone();
        let noted = self.notes.iter().filter_map(|note| note.board.as_ref());
        for board in noted.chain(&self.drawn) {
            if !boards.contains(board) {
                boards.push(board.clone());
            }
        }
        let mut now = self.status == Status::Drawing;
        let steps = boards.into_iter().map(|board| {
            let mut notes = self
                .notes
                .iter()
                .filter(|note| note.board.as_ref() == Some(&board))
                .peekable();
            let done = match self.plan.contains(&board) || notes.peek().is_none() {
                true => self.drawn.contains(&board),
                false => notes.all(Note::is_answered),
            };
            let state = match done {
                true => StepState::Done,
                false if std::mem::take(&mut now) => StepState::Drawing,
                false => StepState::Waiting,
            };
            (board, state)
        });
        let over = self.status.is_over();
        steps
            .filter(|(_, state)| !over || *state == StepState::Done)
            .collect()
    }

    /// The last moment something came from who draws it.
    pub(super) fn last_sign(&self) -> i64 {
        [self.wrote_at, self.read_at, self.started_at]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or(self.created_at)
    }

    /// The moments something waits from, none of them later than `now`.
    /// Whether one was.
    fn no_later_than(&mut self, now: i64) -> bool {
        let mut later = self.created_at > now;
        self.created_at = self.created_at.min(now);
        let moments = [
            &mut self.free_at,
            &mut self.told_at,
            &mut self.reminded_at,
            &mut self.read_at,
            &mut self.started_at,
            &mut self.wrote_at,
        ];
        for moment in moments.into_iter().flatten() {
            later |= *moment > now;
            *moment = (*moment).min(now);
        }
        later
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
                        let sent_at = round.created_at;
                        if !round.status.is_over() {
                            open.push(n);
                        }
                        // A crash may have left them in both files.
                        let both = |note: &mut Note| sent.contains(&note.id);
                        let went: Vec<_> = self.file.notes.extract_if(.., both).collect();
                        if !went.is_empty() {
                            self.replies_went(&went, sent_at)?;
                            self.touched();
                        }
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

    /// The machine's clock was set back while this worker didn't run: what is
    /// written as still to come happened just now. A wait would else take as
    /// much longer as the clock went back.
    pub(super) fn no_future(&mut self) {
        let now = self.now;
        for n in self.file.open_rounds.clone() {
            let round = self.rounds.get_mut(&n);
            if round.is_some_and(|round| round.no_later_than(now)) {
                self.changed_rounds.insert(n);
            }
        }
        if self.file.updated_at > now {
            self.file.updated_at = now;
            self.touched();
        }
    }

    /// Every round there is, the first one first.
    pub fn round_numbers(&self) -> Res<Vec<u32>> {
        let files = self.dir.files("rounds")?;
        let mut numbers: Vec<u32> = files.iter().filter_map(|(name, _)| number(name)).collect();
        numbers.sort_unstable();
        Ok(numbers)
    }

    /// A round as it is on the disk.
    pub(crate) fn read_round(&self, n: u32) -> Res<Round> {
        let read = self.dir.read(&place(n), MAX_JSON)?;
        let (bytes, _) = read.ok_or_else(|| {
            not_found(format!(
                "there is no round {n}. canvas::rounds::list has them all"
            ))
        })?;
        let mut round: Round = serde_json::from_slice(&bytes).map_err(|error| {
            refuse(
                codes::BROKEN,
                format!(
                    "{} can't be read: {error}. Correct it there, or take it away",
                    self.path(&place(n)).display()
                ),
            )
        })?;
        round.n = n;
        Ok(round)
    }

    fn load(&mut self, n: u32) -> Res<&mut Round> {
        if !self.rounds.contains_key(&n) {
            let round = self.read_round(n)?;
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
        let (now, hand) = (self.now, self.hand.clone());
        if let Ok(round) = self.round_mut(n) {
            round.session = hand.or(round.session.take());
            round.drawn.retain(|drawn| !boards.contains(drawn));
            round.drawn.extend(boards.iter().cloned());
            round.wrote_at = Some(now);
        }
    }

    /// A round begins: `was` is how the screens are before it.
    pub(super) fn begin(&mut self, was: Scene, by: Option<By>) -> u32 {
        let now = self.now;
        let by = by.or_else(|| self.drawer());
        let session = self.drawer_session();
        if let Some(n) = self.waiting().map(|round| round.n)
            && let Ok(round) = self.round_mut(n)
        {
            round.status = Status::Drawing;
            round.started_at = Some(now);
            round.before = Some(was);
            round.by = by;
            round.session = session;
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
            session,
            ..Round::default()
        })
    }

    /// Ends a round nobody announced, because the turn it was drawn in ended.
    /// Whether it did.
    pub fn end_unannounced(&mut self, n: u32) -> Res<bool> {
        let over = self.drawing().is_some_and(|round| {
            round.n == n
                && round.kind == Kind::Conversation
                && self.now - round.last_sign() >= BREATH
        });
        if over {
            self.close_round(None)?;
            self.tell_what_waits()?;
        }
        Ok(over)
    }

    /// Ends a round nobody announced, once nobody writes any more. Only when
    /// nobody can tell whether the turn it is drawn in ended.
    pub(super) fn settle(&mut self) -> Res<()> {
        if self.heard.drawer != Talk::Unknown {
            return Ok(());
        }
        let quiet = match self.waiting() {
            Some(_) => QUIET_WITH_NOTES,
            None => QUIET,
        };
        let over = self.drawing().is_some_and(|round| {
            round.kind == Kind::Conversation && self.now - round.last_sign() >= quiet
        });
        if over {
            self.close_round(None)?;
            self.tell_what_waits()?;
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
        let by = by.or_else(|| self.drawer());
        if let Some(n) = self.only_planned() {
            let round = self.round_mut(n)?;
            round.kind = Kind::Asked;
            (round.title, round.about, round.by) = (title, Some(about), by);
            self.changed(What::Round);
            return Ok(n);
        }
        self.end_quiet_round()?;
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
            session: self.drawer_session(),
            ..Round::default()
        }))
    }

    /// The round being drawn, when nobody announced it and nothing is drawn in
    /// it yet: what is announced now is that one.
    fn only_planned(&self) -> Option<u32> {
        let round = self.drawing()?;
        let quiet = round.kind == Kind::Conversation && round.drawn.is_empty();
        quiet.then_some(round.n)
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

    /// Ends the round. Notes that waited for that are told of once the turn
    /// ends: the agent learns of them now, and may read them in this one.
    pub fn finish(&mut self, title: Option<String>, summary: Option<String>) -> Res<Finish> {
        let Some(round) = self.drawing() else {
            if let Some(round) = self.just_finished(&title, &summary)? {
                return Ok(Finish::Already(Box::new(round)));
            }
            return Err(match self.waiting() {
                Some(_) => refuse(
                    codes::NOTES_WAIT,
                    "nothing is being drawn, and notes wait: canvas::notes::read",
                ),
                None => not_found(
                    "no round is open: nothing was drawn since the last one ended. canvas::rounds::start begins one",
                ),
            });
        };
        let (n, open) = (round.n, round.unanswered());
        if !open.is_empty() && !round.warned {
            self.round_mut(n)?.warned = true;
            return Ok(Finish::Unanswered(n, open));
        }
        if title.is_some() {
            self.round_mut(n)?.title = title;
        }
        self.close_round(summary)
            .map(|round| Finish::Closed(Box::new(round)))
    }

    /// The last round, when it ended as it should and is an agent's. One that
    /// ended by itself takes the words it still wants.
    fn just_finished(
        &mut self,
        title: &Option<String>,
        summary: &Option<String>,
    ) -> Res<Option<Round>> {
        let numbers = self.round_numbers()?;
        let waits = self.waiting().map(|round| round.n);
        let last = numbers.into_iter().rev().find(|n| Some(*n) != waits);
        let Some(n) = last else { return Ok(None) };
        let round = self.round(n)?;
        if round.status != Status::Done || round.kind == Kind::Brought {
            return Ok(None);
        }
        let title = title.as_ref().filter(|_| round.title.is_none());
        let summary = summary.as_ref().filter(|_| round.summary.is_none());
        if title.is_some() || summary.is_some() {
            let round = self.round_mut(n)?;
            round.title = title.cloned().or(round.title.take());
            round.summary = summary.cloned().or(round.summary.take());
            self.changed(What::Round);
        }
        self.round(n).cloned().map(Some)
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
        if let Some(next) = self.waiting().map(|next| next.n) {
            self.round_mut(next)?.free_at = Some(now);
        }
        self.changed(What::Round);
        Ok(round)
    }

    /// Who draws now, as who wrote something: the one that hears the notes,
    /// unless it is known to be another.
    fn drawer(&self) -> Option<By> {
        let agent = self.file.agent.as_ref();
        let known = agent.filter(|agent| {
            let hand = self.hand.as_ref();
            hand.is_none_or(|hand| *hand == agent.session_id)
        });
        (agent.is_some() || self.hand.is_some()).then(|| By {
            who: super::model::Who::Agent,
            name: known.and_then(|agent| agent.title.clone()),
        })
    }

    fn drawer_session(&self) -> Option<String> {
        let agent = || {
            self.file
                .agent
                .as_ref()
                .map(|agent| agent.session_id.clone())
        };
        self.hand.clone().or_else(agent)
    }
}

#[cfg(test)]
#[path = "rounds_tests.rs"]
mod tests;
