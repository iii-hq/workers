//! Who owns the message field: a stack of owners.
//!
//! The base is the person's draft for the conversation shown. A queued or
//! held message being rewritten is pushed over the draft; a free-text answer
//! to a question is pushed over whatever is on top, suspending it with its
//! text and cursor intact (an edit under an answer is neither ended nor
//! saved). Keys act on the top owner only, and when it pops the owner below
//! comes back as it was, with a fresh undo history. Every write into the
//! field that did not come from typing (a failed send given back, a rejected
//! edit restored) asks `accepts` first.

use crate::composer::Composer;

use super::outbox::retry_key;

/// Who the message field belongs to.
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
pub(super) struct DraftKey {
    session: String,
    text: String,
    message_id: String,
}

/// A suspended owner and the field as it left it.
#[derive(Debug)]
struct Suspended {
    owner: ComposerOwner,
    text: String,
    cursor: usize,
}

#[derive(Debug)]
pub(crate) struct Field {
    /// The owner the field belongs to now.
    top: ComposerOwner,
    /// The owners under it, the draft first.
    below: Vec<Suspended>,
    /// The retry key of the draft, after a failed send gave it back.
    pub(super) draft_key: Option<DraftKey>,
    /// Per-editor state, reset whenever the field's content is replaced:
    /// the undo point of the current INSERT session was taken.
    pub(crate) insert_snap: bool,
    /// Where Up has walked in the sent history.
    pub(crate) history_pos: Option<usize>,
    /// The content was replaced by an owner change since it was last read.
    owner_changed: bool,
    /// Bumped by every owner change, the conversation's included: work
    /// started for the field (a paste being read) applies only while it is
    /// unchanged. The owner alone repeats (a draft, an edit, the draft
    /// again), so it cannot tell.
    generation: u64,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            top: ComposerOwner::Draft,
            below: Vec::new(),
            draft_key: None,
            insert_snap: false,
            history_pos: None,
            owner_changed: false,
            generation: 0,
        }
    }
}

/// A composer holding `text` with the cursor at `cursor`, no undo history.
fn fresh(text: &str, cursor: usize) -> Composer {
    let mut composer = Composer::default();
    composer.set(text);
    composer.set_cursor(cursor);
    composer
}

impl Field {
    pub(crate) fn owner(&self) -> &ComposerOwner {
        &self.top
    }

    /// The draft is on top: history recall, queued edits and sends apply.
    pub(super) fn change_conversation(&mut self) {
        self.replaced();
    }

    pub(super) fn base_text(&self, composer: &Composer) -> String {
        self.below
            .first()
            .map_or_else(|| composer.text(), |base| base.text.clone())
    }

    pub(super) fn set_base(&mut self, composer: &mut Composer, text: &str) {
        if let Some(base) = self.below.first_mut() {
            base.text = text.to_owned();
            base.cursor = text.chars().count();
        } else {
            *composer = fresh(text, text.chars().count());
            // The draft on top took other text wholesale: its history walk,
            // suggestion and undo point belonged to the text that left.
            self.replaced();
        }
    }

    /// History recall put `text` in the draft (`pos` in the sent history,
    /// none past its end). The text was replaced wholesale, so work started
    /// for the one that left (a paste being read, an Enter waiting for it)
    /// must not apply to the recalled one: a sent message never sends
    /// itself again.
    pub(crate) fn recall(&mut self, composer: &mut Composer, pos: Option<usize>, text: &str) {
        composer.set(text);
        self.history_pos = pos;
        self.next_generation();
    }

    pub(crate) fn on_draft(&self) -> bool {
        self.top == ComposerOwner::Draft
    }

    /// A free-text answer is on top.
    pub(crate) fn answering(&self) -> bool {
        self.top == ComposerOwner::Answer
    }

    /// The queued or held message being rewritten, on top or suspended.
    pub(crate) fn editing(&self) -> Option<&str> {
        std::iter::once(&self.top)
            .chain(self.below.iter().map(|s| &s.owner))
            .find_map(|owner| match owner {
                ComposerOwner::QueuedEdit { id, .. } => Some(id.as_str()),
                _ => None,
            })
    }

    /// The edit on top, which Enter saves and Ctrl-C cancels.
    pub(crate) fn edit_on_top(&self) -> Option<&str> {
        match &self.top {
            ComposerOwner::QueuedEdit { id, .. } => Some(id),
            _ => None,
        }
    }

    /// The field's content was replaced: the per-editor state of the text
    /// that was there does not carry over.
    fn replaced(&mut self) {
        self.insert_snap = false;
        self.history_pos = None;
        self.owner_changed = true;
        self.next_generation();
    }

    fn next_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// Which field this is: it changes with every owner change.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the field's content was replaced since the last call: an
    /// open suggestion (a `/` command, an `@` file, a skill) was for the
    /// text that left, so it is stale. Typing never sets it.
    pub(crate) fn take_owner_changed(&mut self) -> bool {
        std::mem::take(&mut self.owner_changed)
    }

    /// Suspend the top owner, as the field holds it, under `owner`.
    fn push(&mut self, composer: &mut Composer, owner: ComposerOwner, text: &str) {
        let below = std::mem::replace(&mut self.top, owner);
        self.below.push(Suspended {
            owner: below,
            text: composer.text(),
            cursor: composer.cursor(),
        });
        *composer = fresh(text, text.chars().count());
        self.replaced();
    }

    /// The top owner goes; the one below comes back with its text and
    /// cursor, and a fresh undo history.
    fn pop(&mut self, composer: &mut Composer) -> Option<ComposerOwner> {
        let below = self.below.pop()?;
        *composer = fresh(&below.text, below.cursor);
        self.replaced();
        Some(std::mem::replace(&mut self.top, below.owner))
    }

    /// Start rewriting `id` (of `session`) with `text`, over the draft only.
    /// False, and nothing changes, when `id` already owns the field (that
    /// edit, its text and its marker stay) or when the draft is not on top.
    pub(crate) fn begin_edit(
        &mut self,
        composer: &mut Composer,
        id: String,
        session: Option<String>,
        text: &str,
    ) -> bool {
        if self.editing() == Some(id.as_str()) || !self.on_draft() {
            return false;
        }
        self.push(composer, ComposerOwner::QueuedEdit { id, session }, text);
        true
    }

    /// The edit on top ends, saved or not: the draft comes back. Returns
    /// the edited id and its session; nothing when no edit is on top.
    pub(crate) fn end_edit(&mut self, composer: &mut Composer) -> Option<(String, Option<String>)> {
        self.edit_on_top()?;
        match self.pop(composer)? {
            ComposerOwner::QueuedEdit { id, session } => Some((id, session)),
            _ => None,
        }
    }

    /// Held message `id` went away (`:queue`): its edit leaves the stack.
    /// On top, the draft comes back; suspended under an answer, the answer
    /// stays as it is and the draft shows when the answer ends. True when an
    /// edit was dropped.
    pub(crate) fn remove_edit(&mut self, composer: &mut Composer, id: &str) -> bool {
        if self.edit_on_top() == Some(id) {
            return self.end_edit(composer).is_some();
        }
        let at = self.below.iter().position(
            |s| matches!(&s.owner, ComposerOwner::QueuedEdit { id: edit, .. } if edit == id),
        );
        match at {
            Some(at) => {
                self.below.remove(at);
                self.next_generation();
                true
            }
            None => false,
        }
    }

    /// A free-text answer takes the field with `text`, over whatever owns
    /// it. False when an answer already does.
    pub(crate) fn begin_answer(&mut self, composer: &mut Composer, text: &str) -> bool {
        if self.answering() {
            return false;
        }
        self.push(composer, ComposerOwner::Answer, text);
        true
    }

    /// The answer ends (submitted, cancelled, or its question went away):
    /// the owner it suspended comes back as it was.
    pub(crate) fn end_answer(&mut self, composer: &mut Composer) -> bool {
        self.answering() && self.pop(composer).is_some()
    }

    /// The answer's question went away (answered elsewhere, dismissed, a
    /// new question, the turn moved on): the answer pops like `end_answer`,
    /// and its unfinished text is returned so it is not lost.
    pub(crate) fn abandon_answer(&mut self, composer: &mut Composer) -> Option<String> {
        let text = self.answering().then(|| composer.text())?;
        self.pop(composer);
        Some(text)
    }

    /// Leaving the conversation: an answer on top pops (its unfinished text
    /// is returned), then an edit on top ends (returned, to cancel it). The
    /// draft stays as it is.
    pub(crate) fn leave(
        &mut self,
        composer: &mut Composer,
    ) -> (Option<String>, Option<(String, Option<String>)>) {
        let answer = self.answering().then(|| composer.text());
        if answer.is_some() {
            self.pop(composer);
        }
        let edit = self.end_edit(composer);
        // The draft stays, but in another conversation.
        self.next_generation();
        (answer, edit)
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

    /// The key of a message kept at quit whose send may have reached the
    /// engine, for its text in the restored draft: sent again unchanged, it
    /// is the same message. A key the field already holds stays.
    pub(crate) fn keep_key(&mut self, session_id: &str, text: &str, message_id: &str) {
        if self.draft_key.is_none() {
            self.draft_key = Some(DraftKey {
                session: session_id.to_string(),
                text: text.to_string(),
                message_id: message_id.to_string(),
            });
        }
    }

    /// Whether text given back to `same_session`'s conversation (a failed
    /// send, a rejected edit) may go into the field: only into an empty
    /// draft of that conversation on top, never over an edit, an answer, or
    /// another conversation's draft.
    pub(crate) fn accepts(&self, composer: &Composer, same_session: bool) -> bool {
        same_session && composer.is_empty() && self.on_draft()
    }

    /// A failed send's text comes back as the draft, keeping its key.
    pub(crate) fn restore_failed(
        &mut self,
        composer: &mut Composer,
        session_id: &str,
        text: &str,
        message_id: &str,
    ) {
        *composer = fresh(text, text.chars().count());
        self.replaced();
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

    fn edit(field: &mut Field, composer: &mut Composer, id: &str, text: &str) -> bool {
        field.begin_edit(composer, id.to_string(), Some("s".to_string()), text)
    }

    #[test]
    fn an_answer_suspends_an_edit_and_gives_it_back_intact() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        edit(&mut field, &mut composer, "held-1", "queued");
        composer.insert_str(", edited");
        composer.set_cursor(3);
        // A question's free-text answer arrives during the edit.
        field.begin_answer(&mut composer, "");
        composer.insert_str("yes");
        let while_answering = (
            field.editing().map(str::to_string),
            field.edit_on_top().is_some(),
        );
        field.end_answer(&mut composer);
        let undo = composer.undo();
        assert_eq!(
            (
                while_answering,
                composer.text(),
                composer.cursor(),
                field.edit_on_top(),
                undo
            ),
            (
                (Some("held-1".to_string()), false),
                "queued, edited".to_string(),
                3,
                Some("held-1"),
                false
            )
        );
    }

    #[test]
    fn under_an_answer_an_edit_can_be_neither_ended_nor_replaced() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        edit(&mut field, &mut composer, "held-1", "queued");
        field.begin_answer(&mut composer, "yes");
        let ended = field.end_edit(&mut composer);
        let other = edit(&mut field, &mut composer, "held-2", "other");
        assert_eq!(
            (ended, other, composer.text(), field.answering()),
            (None, false, "yes".to_string(), true)
        );
    }

    #[test]
    fn removing_a_suspended_edit_keeps_the_answer_and_reveals_the_draft_later() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        edit(&mut field, &mut composer, "held-1", "queued");
        field.begin_answer(&mut composer, "yes");
        let removed = field.remove_edit(&mut composer, "held-1");
        let answer = composer.text();
        field.end_answer(&mut composer);
        assert_eq!(
            (removed, answer, composer.text(), field.on_draft()),
            (true, "yes".to_string(), "my draft".to_string(), true)
        );
    }

    #[test]
    fn an_unqueued_message_takes_its_edit_out_of_the_field() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        // An engine-queued message is being edited; :queue removes it.
        edit(&mut field, &mut composer, "e_queued", "queued");
        let removed = field.remove_edit(&mut composer, "e_queued");
        let other = field.remove_edit(&mut composer, "e_other");
        assert_eq!(
            (removed, other, composer.text(), field.editing()),
            (true, false, "my draft".to_string(), None)
        );
    }

    #[test]
    fn an_answer_whose_question_went_away_keeps_its_text() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        field.begin_answer(&mut composer, "");
        composer.insert_str("half an answer");
        let kept = field.abandon_answer(&mut composer);
        let again = field.abandon_answer(&mut composer);
        assert_eq!(
            (kept.as_deref(), again, composer.text()),
            (Some("half an answer"), None, "my draft".to_string())
        );
    }

    #[test]
    fn leaving_pops_the_answer_then_cancels_the_edit() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        edit(&mut field, &mut composer, "held-1", "queued");
        field.begin_answer(&mut composer, "half an answer");
        let (answer, edited) = field.leave(&mut composer);
        assert_eq!(
            (answer.as_deref(), edited.map(|(id, _)| id), composer.text()),
            (
                Some("half an answer"),
                Some("held-1".to_string()),
                "my draft".to_string()
            )
        );
    }

    #[test]
    fn every_owner_change_resets_the_per_editor_state() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        let dirty = |field: &mut Field| {
            field.insert_snap = true;
            field.history_pos = Some(2);
        };
        let clean = |field: &Field| !field.insert_snap && field.history_pos.is_none();
        dirty(&mut field);
        edit(&mut field, &mut composer, "held-1", "queued");
        let pushed = clean(&field);
        dirty(&mut field);
        field.begin_answer(&mut composer, "");
        let answered = clean(&field);
        dirty(&mut field);
        field.end_answer(&mut composer);
        let popped = clean(&field);
        dirty(&mut field);
        field.remove_edit(&mut composer, "held-1");
        let removed = clean(&field);
        assert_eq!(
            (pushed, answered, popped, removed),
            (true, true, true, true)
        );
    }

    #[test]
    fn every_owner_change_invalidates_the_open_suggestion_and_typing_does_not() {
        let mut field = Field::default();
        let mut composer = typed("/he");
        let typing = field.take_owner_changed();
        field.begin_answer(&mut composer, "");
        let pushed = field.take_owner_changed();
        composer.insert_str("@sr");
        let typed_more = field.take_owner_changed();
        field.end_answer(&mut composer);
        let popped = field.take_owner_changed();
        field.restore_failed(&mut composer, "s", "hi", "msg-1");
        let restored = field.take_owner_changed();
        assert_eq!(
            (typing, pushed, typed_more, popped, restored),
            (false, true, false, true, true)
        );
    }

    #[test]
    fn every_owner_change_starts_a_new_generation_even_back_to_the_same_owner() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        let mut seen = vec![field.generation()];
        edit(&mut field, &mut composer, "held-1", "queued");
        seen.push(field.generation());
        field.begin_answer(&mut composer, "");
        seen.push(field.generation());
        // Removing the suspended edit leaves the answer on top.
        field.remove_edit(&mut composer, "held-1");
        seen.push(field.generation());
        field.end_answer(&mut composer);
        seen.push(field.generation());
        field.restore_failed(&mut composer, "s", "hi", "msg-1");
        seen.push(field.generation());
        // Another conversation: the draft stays, the field does not.
        field.leave(&mut composer);
        seen.push(field.generation());
        let mut distinct = seen.clone();
        distinct.dedup();
        assert_eq!((distinct.len(), field.on_draft()), (seen.len(), true));
    }

    #[test]
    fn a_history_recall_starts_a_new_generation() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        let before = field.generation();
        field.recall(&mut composer, Some(0), "sent before");
        let recalled = field.generation();
        field.recall(&mut composer, None, "");
        assert_eq!(
            (
                recalled != before,
                field.generation() != recalled,
                composer.text(),
                field.history_pos
            ),
            (true, true, String::new(), None)
        );
    }

    #[test]
    fn a_restored_draft_resets_the_per_editor_state() {
        let mut field = Field::default();
        let mut composer = typed("typed");
        field.insert_snap = true;
        field.history_pos = Some(1);
        let before = field.generation();
        field.set_base(&mut composer, "saved draft");
        assert_eq!(
            (
                composer.text(),
                field.insert_snap,
                field.history_pos,
                field.take_owner_changed(),
                field.generation() != before
            ),
            ("saved draft".to_string(), false, None, true, true)
        );
    }

    #[test]
    fn typing_keeps_the_generation() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        let before = field.generation();
        composer.insert_str(" more");
        field.discard_draft(&mut composer);
        assert_eq!(field.generation(), before);
    }

    #[test]
    fn beginning_the_edit_that_owns_the_field_keeps_it() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        edit(&mut field, &mut composer, "held-1", "queued");
        composer.insert_str(" and more");
        let again = edit(&mut field, &mut composer, "held-1", "queued");
        assert_eq!(
            (again, composer.text(), field.editing()),
            (false, "queued and more".to_string(), Some("held-1"))
        );
    }

    #[test]
    fn a_queued_edit_never_takes_the_field_from_an_answer() {
        let mut field = Field::default();
        let mut composer = Composer::default();
        field.begin_answer(&mut composer, "yes");
        let began = edit(&mut field, &mut composer, "held-1", "queued");
        assert_eq!((began, composer.text()), (false, "yes".to_string()));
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
        edit(&mut field, &mut composer, "held-1", "queued");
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
        let idle = Field::default();
        let mut editing = Field::default();
        let mut edit_field = Composer::default();
        edit(&mut editing, &mut edit_field, "other", "");
        let mut answering = Field::default();
        let mut answer_field = Composer::default();
        answering.begin_answer(&mut answer_field, "");
        assert_eq!(
            (
                idle.accepts(&empty, true),
                editing.accepts(&edit_field, true),
                answering.accepts(&answer_field, true),
                idle.accepts(&empty, false),
                idle.accepts(&typed("mine"), true),
            ),
            (true, false, false, false, false)
        );
    }

    #[test]
    fn each_queued_edit_starts_and_ends_with_a_fresh_undo_history() {
        let mut field = Field::default();
        let mut composer = typed("my draft");
        edit(&mut field, &mut composer, "held-1", "queued");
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
