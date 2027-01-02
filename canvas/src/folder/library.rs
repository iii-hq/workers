//! Every canvas at once.

use serde::Serialize;

use super::names::fold;
use super::{Canvas, Event, Store, What};
use crate::error::{Res, codes};
use crate::page::Facts;

/// A folder whose `canvas.json` can't be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unreadable {
    pub canvas_id: String,
    pub folder: String,
    pub why: String,
}

/// Words found on a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub board: String,
    pub title: String,
    /// The words with a few around them.
    pub excerpt: String,
}

impl Store {
    /// Looks at each canvas in turn. One that can't be read is told, and holds
    /// none of the others.
    pub fn each<T>(
        &self,
        mut work: impl FnMut(&mut Canvas) -> Res<T>,
    ) -> Res<(Vec<T>, Vec<Unreadable>)> {
        let (mut found, mut unreadable) = (Vec::new(), Vec::new());
        for id in self.ids()? {
            match self.look(&id, &mut work) {
                Ok(value) => found.push(value),
                Err(refusal) if refusal.code == codes::NOT_FOUND => {}
                Err(refusal) => unreadable.push(Unreadable {
                    folder: self.folder_of(&id).display().to_string(),
                    why: refusal.message,
                    canvas_id: id,
                }),
            }
        }
        Ok((found, unreadable))
    }
}

impl Store {
    /// Says of every canvas something that isn't on disk.
    pub fn tell_all(&self, what: What) -> Res<()> {
        let events = self.ids()?.into_iter().map(|canvas_id| Event::Changed {
            canvas_id,
            round: None,
            what,
        });
        self.tell(events.collect());
        Ok(())
    }

    /// Ends the rounds nobody writes in any more, whoever looks. What changed
    /// on disk meanwhile is found too.
    pub fn settle_all(&self) -> Res<()> {
        for id in self.ids()? {
            if let Err(refusal) = self.with(&id, |_| Ok(())) {
                tracing::debug!(canvas = %id, "{refusal}");
            }
        }
        Ok(())
    }
}

impl Canvas<'_> {
    /// What a page says. `None` for a picture, or before it is drawn.
    pub fn facts_of(&self, id: &str) -> Res<Option<std::sync::Arc<Facts>>> {
        let board = self.board(id)?;
        let Some(seen) = board.seen.as_ref().filter(|_| board.version.is_some()) else {
            return Ok(None);
        };
        if board.is_picture() {
            return Ok(None);
        }
        self.facts.of(&seen.sha, || self.page(id)).map(Some)
    }

    /// The screens on which `text` can be read, or whose title has it. Capital
    /// letters and accents make no difference.
    pub fn find(&self, text: &str) -> Res<Vec<Found>> {
        let wanted = fold(text.trim());
        let mut found = Vec::new();
        if wanted.is_empty() {
            return Ok(found);
        }
        for board in &self.file.boards {
            let facts = self.facts_of(&board.id)?;
            let words = facts.as_ref().map_or("", |facts| facts.said.words.as_str());
            let excerpt = match excerpt(words, &wanted) {
                Some(excerpt) => excerpt,
                None if fold(&board.title).contains(&wanted) => words.chars().take(120).collect(),
                None => continue,
            };
            found.push(Found {
                board: board.id.clone(),
                title: board.title.clone(),
                excerpt,
            });
        }
        Ok(found)
    }
}

/// Where `wanted`, already folded, is in `words`, with some words around it.
fn excerpt(words: &str, wanted: &str) -> Option<String> {
    let folded = fold(words);
    let at = folded.find(wanted)?;
    // Folding may change how many bytes a letter takes, never how many letters
    // come before a point by much: it is an excerpt.
    let before = folded[..at].chars().count();
    let from = before.saturating_sub(40);
    let long = wanted.chars().count() + 80;
    let mut text: String = words.chars().skip(from).take(long).collect();
    if from > 0 {
        text = format!(
            "…{}",
            text.split_once(' ').map_or(text.as_str(), |(_, rest)| rest)
        );
    }
    if words.chars().count() > from + long {
        text = format!(
            "{}…",
            text.rsplit_once(' ')
                .map_or(text.as_str(), |(rest, _)| rest)
        );
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn words_are_found_on_the_screens_that_show_them() {
        let box_ = canvas();
        box_.draw(
            "cart",
            "<style>.pix{}</style><h1>Your cart</h1><p>São Paulo</p>",
        );
        let long = "word ".repeat(100);
        box_.draw(
            "pay",
            &format!("<p>{long}</p><b>Pix</b> or card<p>{long}</p>"),
        );
        let find = |text: &str| box_.with(|canvas| canvas.find(text)).unwrap();
        let pix = find("PIX");
        assert_eq!(pix.len(), 1);
        assert_eq!(pix[0].board, "pay");
        assert!(pix[0].excerpt.starts_with("…word") && pix[0].excerpt.ends_with("word…"));
        assert!(pix[0].excerpt.contains("Pix or card"));
        assert_eq!(find("sao paulo")[0].excerpt, "Your cart São Paulo");
        assert_eq!(find("Pay")[0].board, "pay", "by its title");
        assert!(find("  ").is_empty());
        assert!(find("zebra").is_empty());
    }

    #[test]
    fn one_canvas_that_cant_be_read_holds_no_other() {
        let box_ = canvas();
        let (broken, ()) = box_.store.create("Broken", |_| Ok(())).unwrap();
        let place = box_.store.folder_of(&broken).join("canvas.json");
        std::fs::write(&place, "{\"title\":").unwrap();
        std::fs::create_dir(box_.store.folder_of("not-a-canvas")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(box_.path(""), box_.store.folder_of("a-link")).unwrap();
        let (found, unreadable) = box_.store.each(|canvas| Ok(canvas.id.clone())).unwrap();
        assert_eq!(found, [box_.id.as_str()]);
        assert_eq!(unreadable.len(), 1);
        assert!(unreadable[0].why.contains("nothing was written over it"));
        assert_eq!(std::fs::read_to_string(&place).unwrap(), "{\"title\":");
        // It can still be deleted.
        box_.store.delete(&broken).unwrap();
        assert!(!place.exists());
        for no in ["", "../x", "not-a-canvas", "a-link", "nobody"] {
            let refused = box_.store.with(no, |_| Ok(())).unwrap_err();
            assert_eq!(refused.code, codes::NOT_FOUND, "{no}");
        }
        assert!(box_.store.delete("a-link").is_err());
        assert!(box_.path("canvas.json").exists());
    }
}
