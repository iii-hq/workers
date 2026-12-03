//! Who owns the message field, and what it set aside.
//!
//! The field holds the person's draft for the conversation shown, a queued
//! or held message being rewritten, or the free-text answer to a question.
//! Every write into it that did not come from typing (a failed send given
//! back, a rejected edit restored) asks `accepts` first, and a queued edit
//! keeps the draft it replaced, with its retry key, until the edit ends.

use crate::composer::Composer;

use super::outbox::retry_key;

/// Who the message field belongs to right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ComposerOwner {
    /// The person's own draft for the conversation shown.
    Draft,
    /// A queued (engine) or held (local) message being rewritten.
    QueuedEdit { id: String, session: Option<String> },
    /// The free-text answer to a question.
    Answer,
}

/// The `msg-` id of a draft given back after a failed send, with its text
/// and the conversation it was sent to.
#[derive(Debug)]
struct DraftKey {
    session: String,
    text: String,
    message_id: String,
}

/// A queued edit in progress, and the draft it set aside.
#[derive(Debug)]
struct QueuedEdit {
    id: String,
    session: Option<String>,
    draft: String,
    draft_key: Option<DraftKey>,
}

#[derive(Debug, Default)]
pub(crate) struct Field {
    edit: Option<QueuedEdit>,
    /// The text and `msg-` id of a draft given back after a failed send.
    draft_key: Option<DraftKey>,
}

/// A composer holding `text`, with no undo history.
fn fresh(text: &str) -> Composer {
    let mut composer = Composer::default();
    composer.set(text);
    composer
}

impl Field {
    /// `answering`: the field holds a free-text answer (an ask with
    /// `typing_other`).
    pub(crate) fn owner(&self, answering: bool) -> ComposerOwner {
        match &self.edit {
            _ if answering => ComposerOwner::Answer,
            Some(edit) => ComposerOwner::QueuedEdit {
                id: edit.id.clone(),
                session: edit.session.clone(),
            },
            None => ComposerOwner::Draft,
        }
    }

    /// Whether a queued edit may take the field: never over a free-text
    /// answer, whose text it would replace.
    pub(crate) fn may_edit(&self, answering: bool) -> bool {
        self.owner(answering) != ComposerOwner::Answer
    }

    /// The queued or held message being rewritten.
    pub(crate) fn editing(&self) -> Option<&str> {
        self.edit.as_ref().map(|e| e.id.as_str())
    }

    /// Start rewriting `id` (of `session`) with `text`. False, and nothing
    /// changes, when `id` already owns the field: that edit, its text and
    /// its marker stay. Otherwise the draft and its retry key are set aside
    /// and the field holds `text` with a fresh undo history, so undo never
    /// brings the draft into the edit. End any other edit first.
    pub(crate) fn begin_edit(
        &mut self,
        composer: &mut Composer,
        id: String,
        session: Option<String>,
        text: &str,
    ) -> bool {
        if self.editing() == Some(id.as_str()) {
            return false;
        }
        self.edit = Some(QueuedEdit {
            id,
            session,
            draft: composer.text(),
            draft_key: self.draft_key.take(),
        });
        *composer = fresh(text);
        true
    }

    /// The edit ends, saved or not: the draft set aside comes back with a
    /// fresh undo history (none of the edit's) and its retry key. Returns
    /// the edited id and its session.
    pub(crate) fn end_edit(&mut self, composer: &mut Composer) -> Option<(String, Option<String>)> {
        let edit = self.edit.take()?;
        *composer = fresh(&edit.draft);
        self.draft_key = edit.draft_key;
        Some((edit.id, edit.session))
    }

    /// Ctrl-C discards an ordinary draft: its retry key goes with it, so a
    /// later message with the same text is a new one.
    pub(crate) fn discard_draft(&mut self, composer: &mut Composer) {
        composer.snapshot();
        composer.clear();
        self.draft_key = None;
    }

    /// The key a submission of `text` sends with, if it is the draft of a
    /// failed send sent again unchanged. Taken either way.
    pub(crate) fn take_key(&mut self, session_id: &str, text: &str) -> Option<String> {
        // The key belongs to the conversation the failed send went to: the
        // same text sent to another one is another message.
        let key = self.draft_key.take().filter(|k| k.session == session_id)?;
        retry_key(Some((key.text, key.message_id)), text)
    }

    /// Whether text given back to `same_session`'s conversation (a failed
    /// send, a rejected edit) may go into the field: only into an empty
    /// ordinary draft of that conversation, never over another edit, an
    /// answer, or another conversation's draft.
    pub(crate) fn accepts(&self, composer: &Composer, answering: bool, same_session: bool) -> bool {
        same_session && composer.is_empty() && self.owner(answering) == ComposerOwner::Draft
    }

    /// A failed send's text comes back as the draft, keeping its key.
    pub(crate) fn restore_failed(
        &mut self,
        composer: &mut Composer,
        session_id: &str,
        text: &str,
        message_id: &str,
    ) {
        *composer = fresh(text);
        self.draft_key = Some(DraftKey {
            session: session_id.to_string(),
            text: text.to_string(),
            message_id: message_id.to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Composer {
        let mut composer = Composer::default();
        composer.snapshot();
        composer.insert_str(text);
        composer
    }

    #[test]
    fn beginning_the_edit_that_owns_the_field_keeps_it() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        field.begin_edit(
            &mut composer,
            "held-1".to_string(),
            Some("s".to_string()),
            "queued",
        );
        composer.insert_str(" and more");
        let again = field.begin_edit(
            &mut composer,
            "held-1".to_string(),
            Some("s".to_string()),
            "queued",
        );
        assert_eq!(
            (again, composer.text(), field.editing()),
            (false, "queued and more".to_string(), Some("held-1"))
        );
    }

    #[test]
    fn a_queued_edit_never_takes_the_field_from_an_answer() {
        let field = Field::default();
        assert_eq!((field.may_edit(true), field.may_edit(false)), (false, true));
    }

    #[test]
    fn ctrl_c_on_a_restored_draft_drops_its_retry_key() {
        let mut field = Field::default();
        let mut composer = Composer::default();
        field.restore_failed(&mut composer, "s", "hi", "msg-1");
        field.discard_draft(&mut composer);
        assert_eq!(field.take_key("s", "hi"), None);
    }

    #[test]
    fn a_retry_key_survives_an_edit_and_an_unchanged_resend() {
        let mut field = Field::default();
        let mut composer = Composer::default();
        field.restore_failed(&mut composer, "s", "hi", "msg-1");
        field.begin_edit(&mut composer, "held-1".to_string(), None, "queued");
        field.end_edit(&mut composer);
        assert_eq!(
            (composer.text(), field.take_key("s", "hi")),
            ("hi".to_string(), Some("msg-1".to_string()))
        );
    }

    #[test]
    fn a_retry_key_stays_with_its_conversation() {
        let mut field = Field::default();
        let mut composer = Composer::default();
        field.restore_failed(&mut composer, "a", "hi", "msg-1");
        // The person switches to conversation b and sends the same text.
        assert_eq!(field.take_key("b", "hi"), None);
    }

    #[test]
    fn a_rejected_edit_goes_back_only_into_an_empty_draft_of_its_conversation() {
        let empty = Composer::default();
        let mut editing = Field::default();
        let mut field = Composer::default();
        editing.begin_edit(&mut field, "other".to_string(), None, "");
        let idle = Field::default();
        assert_eq!(
            (
                idle.accepts(&empty, false, true),
                editing.accepts(&field, false, true),
                idle.accepts(&empty, true, true),
                idle.accepts(&empty, false, false),
                idle.accepts(&typed("mine"), false, true),
            ),
            (true, false, false, false, false)
        );
    }

    #[test]
    fn each_queued_edit_starts_and_ends_with_a_fresh_undo_history() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        field.begin_edit(&mut composer, "held-1".to_string(), None, "queued");
        let undo_in_edit = composer.undo();
        composer.snapshot();
        composer.insert_str(" edited");
        field.end_edit(&mut composer);
        let undo_after = composer.undo();
        assert_eq!(
            (undo_in_edit, undo_after, composer.text()),
            (false, false, "my draft".to_string())
        );
    }
}
