//! Which of the agent's questions the person answered. The answer is a note of
//! a later round, so `canvas.json` keeps that it was sent: no round has to be
//! read to know it.

use super::Canvas;
use super::model::Note;
use crate::error::Res;

impl Canvas<'_> {
    /// Whether what the agent asked about this note still waits for the
    /// person. A reply that isn't sent yet is one all the same.
    pub fn is_asking(&self, note: &Note) -> bool {
        let mut unsent = self.file.notes.iter();
        note.question.is_some()
            && !self.was_replied(note)
            && !unsent.any(|reply| reply.reply_to.as_ref() == Some(&note.id))
    }

    /// Whether the person's reply to it was sent. Asked something else since,
    /// it wasn't.
    pub fn was_replied(&self, note: &Note) -> bool {
        let replied = self.file.replied.as_ref();
        let asked = replied.and_then(|replied| replied.get(&note.id));
        asked.is_some_and(|at| note.question.as_ref().is_some_and(|asks| asks.at == *at))
    }

    /// Notes were sent: what they reply to is answered, unless it was asked
    /// after `sent_at`.
    pub(super) fn replies_went(&mut self, notes: &[Note], sent_at: i64) -> Res<()> {
        for id in notes.iter().filter_map(|note| note.reply_to.as_ref()) {
            let Some((n, at)) = self.sent_note(id, usize::MAX)? else {
                continue;
            };
            let asked = self.round(n)?.notes[at].question.as_ref();
            if let Some(asked) = asked.map(|asked| asked.at).filter(|at| *at <= sent_at) {
                let replied = self.file.replied.get_or_insert_default();
                replied.insert(id.clone(), asked);
            }
        }
        Ok(())
    }

    /// The agent asks something about a note, now. It can't have read a reply
    /// that waits for it, and that one stays the answer.
    pub(super) fn asks_again(&mut self, id: &str) {
        let now = self.now;
        let waits = self.unread().is_some_and(|round| {
            let mut notes = round.notes.iter();
            notes.any(|note| note.reply_to.as_deref() == Some(id))
        });
        let replied = self.file.replied.get_or_insert_default();
        match waits {
            true => drop(replied.insert(id.to_string(), now)),
            false => drop(replied.remove(id)),
        }
    }

    /// Once for a canvas of the version that didn't keep it: every round says
    /// what its notes reply to.
    pub(super) fn find_replies(&mut self) -> Res<()> {
        if self.file.replied.is_some() {
            return Ok(());
        }
        self.file.replied = Some(Default::default());
        for n in self.round_numbers()? {
            // One that can't be read is told of where it is looked for.
            let Ok(round) = self.round(n) else { continue };
            let (sent_at, mut notes) = (round.created_at, round.notes.clone());
            notes.retain(|note| note.reply_to.is_some());
            self.replies_went(&notes, sent_at)?;
        }
        self.touched();
        Ok(())
    }
}
