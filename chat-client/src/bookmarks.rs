//! The links that stand over a conversation, for everyone in it. Each change is an entry with the whole list, and the
//! last one counts.

use iii_chat_protocol::conversation::CHANGED_MEANWHILE;
use iii_chat_protocol::entry::{Bookmark, Content, line};
use iii_chat_protocol::{ChatError, Res};

use crate::session::Session;
use crate::store::{Item, Outgoing};
use crate::view;

const MAX_TITLE: usize = 100;

/// A bookmark as somebody typed or pasted it: without a title it is called by its address.
pub fn tidy(typed: &Bookmark) -> Bookmark {
    let url = typed.url.trim().to_owned();
    let title = line(&typed.title, MAX_TITLE);
    let address = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let title = match title.is_empty() {
        true => line(address.trim_end_matches('/'), MAX_TITLE),
        false => title,
    };
    Bookmark { title, url }
}

fn is_list(out: &Outgoing) -> bool {
    matches!(
        &out.item,
        Item::Content {
            content: Content::Bookmarks { .. }
        }
    )
}

impl Session {
    /// The links over a conversation, with a change that waits to be sent.
    pub fn bookmarks(&self, conversation: &str) -> Res<Vec<Bookmark>> {
        let core = self.core();
        let talk = core.store.talk(conversation)?.unwrap_or_default();
        Ok(view::conversation(&core, &talk)?.map_or_else(Vec::new, |c| c.bookmarks))
    }

    /// Writes the list down to be sent and answers the id it goes out with; none when it is so already. `before` is the
    /// list as who changes it saw it: with another one there by now, nothing is done. One that the server refused is
    /// forgotten, also when the list stays as it is.
    pub fn set_bookmarks(
        &self,
        conversation: &str,
        items: &[Bookmark],
        before: Option<&[Bookmark]>,
    ) -> Res<Option<String>> {
        let now = self.bookmarks(conversation)?;
        if before.is_some_and(|before| before != now) {
            return Err(ChatError::new(
                CHANGED_MEANWHILE,
                "Somebody changed the bookmarks meanwhile. Look at them, and try again.",
            ));
        }
        let items: Vec<Bookmark> = items.iter().map(tidy).collect();
        let id = match items == now {
            true => None,
            false => {
                let content = Content::Bookmarks { items };
                Some(self.queue(conversation, Item::Content { content })?)
            }
        };
        self.drop_refused(|out| out.conversation == conversation)?;
        Ok(id)
    }

    /// Why the server did not take a list, for who still waits for the answer. It is dropped then: they have it before
    /// them. One that went out later stays, and is told over the conversation.
    pub fn bookmarks_refused(&self, id: &str) -> Res<Option<ChatError>> {
        let reason = self.drop_refused(|out| out.id == id)?;
        Ok(reason.map(|reason| ChatError::new("NOT_ALLOWED", reason)))
    }

    fn drop_refused(&self, which: impl Fn(&Outgoing) -> bool) -> Res<Option<String>> {
        let mut reason = None;
        let outbox = self.core().store.outbox()?;
        for out in outbox {
            if out.error.is_some() && is_list(&out) && which(&out) {
                self.core().store.sent(&out.id)?;
                self.note_of(&out);
                reason = out.error;
            }
        }
        Ok(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tidied(title: &str, url: &str) -> (String, String) {
        let Bookmark { title, url } = tidy(&Bookmark {
            title: title.into(),
            url: url.into(),
        });
        (title, url)
    }

    #[test]
    fn one_without_a_title_is_called_by_its_address() {
        let url = "https://example.com/plan";
        let named = |title: &str| (title.to_owned(), url.to_owned());
        assert_eq!(
            tidied(" \n", " https://example.com/plan "),
            named("example.com/plan")
        );
        assert_eq!(tidied("The\nplan", url), named("The plan"));
        assert_eq!(tidied("", "https://example.com/").0, "example.com");
        // A long address still has a name, and one that is no link is told as that.
        let long = tidied("", &format!("https://example.com/{}", "a".repeat(300)));
        assert_eq!(long.0.chars().count(), MAX_TITLE);
        let (title, url) = tidied("", "javascript:alert(1)");
        assert!(Bookmark { title, url }.check().is_err());
    }
}
