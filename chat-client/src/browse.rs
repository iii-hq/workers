//! The channels of the team, for who looks for one: those the person is in, and the open ones they can join.

use iii_chat_protocol::Res;
use iii_chat_protocol::conversation::{Conversation, Kind};
use schemars::JsonSchema;
use serde::Serialize;

use crate::core::Core;
use crate::view::{kind, title};

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChannelView {
    pub id: String,
    /// Without the `#`.
    pub name: String,
    /// `open` or `private`.
    pub kind: String,
    /// What it is for, as somebody wrote it.
    pub topic: String,
    /// How many are in it.
    pub people: u64,
    /// When somebody last wrote in it, or when it was made.
    pub at: i64,
    /// This person is in it.
    pub joined: bool,
    /// It can be read, not written in.
    pub archived: bool,
}

/// The channels whose name or topic has every word of `query`: the last ones written in first, the archived ones at the
/// end. True when there are more than `limit`.
pub fn channels(core: &Core, query: &str, limit: usize) -> Res<(Vec<ChannelView>, bool)> {
    let words = bare(query);
    let words: Vec<&str> = words
        .split_whitespace()
        .map(|word| word.trim_start_matches('#'))
        .collect();
    let mut found = Vec::new();
    for talk in core.store.talks()?.into_iter().filter(|t| !t.gone) {
        let Some(c) = talk.conversation.filter(|c| c.kind != Kind::Direct) else {
            continue;
        };
        let text = bare(&format!("{} {}", c.name, c.topic));
        if words.iter().all(|word| text.contains(word)) {
            found.push(view(core, &c)?);
        }
    }
    found.sort_by(|a, b| {
        let key = |c: &ChannelView| (c.archived, std::cmp::Reverse(c.at), c.name.clone());
        key(a).cmp(&key(b))
    });
    let more = found.len() > limit;
    found.truncate(limit);
    Ok((found, more))
}

fn view(core: &Core, c: &Conversation) -> Res<ChannelView> {
    Ok(ChannelView {
        id: c.id.clone(),
        name: title(core, c),
        kind: kind(c).into(),
        topic: c.topic.clone(),
        people: c.members.len() as u64,
        at: core.store.last(&c.id)?.map_or(c.created_at, |m| m.at),
        joined: c.members.contains(&core.me),
        archived: c.archived,
    })
}

const ACCENTED: &str =
    "àáâãäåāăąçćĉċčďđèéêëēĕėęěĝğġģĥħìíîïĩīĭįıĵķĺļľŀłñńņňòóôõöøōŏőŕŗřśŝşšșţťŧțùúûüũūŭůűųŵýÿŷźżž";
const WITHOUT: &str =
    "aaaaaaaaacccccddeeeeeeeeegggghhiiiiiiiiijklllllnnnnooooooooorrrsssssttttuuuuuuuuuuwyyyzzz";

/// Text to compare as people type it: without capitals and accents.
fn bare(text: &str) -> String {
    let accent = |c: &char| ('\u{300}'..='\u{36f}').contains(c);
    text.to_lowercase()
        .chars()
        .filter(|c| !accent(c))
        .map(|c| {
            let at = ACCENTED.chars().position(|known| known == c);
            at.and_then(|at| WITHOUT.chars().nth(at)).unwrap_or(c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_and_capitals_do_not_count() {
        assert_eq!(ACCENTED.chars().count(), WITHOUT.chars().count());
        assert_eq!(bare("Produção ŽIŻKÓW Straße"), "producao zizkow straße");
        // The accent as a letter of its own, as some keyboards write it.
        assert_eq!(bare("cafe\u{301}"), "cafe");
    }
}
