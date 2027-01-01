//! Finding an agent in the list. The words never leave the worker.

use super::{Agent, Download, Platform, Registry};

pub struct Found<'a> {
    pub agents: Vec<&'a Agent>,
    /// How many more there are than asked for.
    pub more: usize,
}

impl Registry {
    /// Every agent that fits all `words`, the best fit first, then by name.
    /// Without words, the whole list by name.
    pub fn search(&self, words: &str, limit: usize) -> Found<'_> {
        let asked = words.trim().to_lowercase();
        let words: Vec<&str> = asked.split_whitespace().collect();
        let mut found: Vec<(u8, String, &Agent)> = self
            .agents
            .iter()
            .filter_map(|agent| {
                Some((
                    rank(agent, &asked, &words)?,
                    agent.name.to_lowercase(),
                    agent,
                ))
            })
            .collect();
        found.sort_by(|a, b| (a.0, &a.1, &a.2.id).cmp(&(b.0, &b.1, &b.2.id)));
        let more = found.len().saturating_sub(limit);
        found.truncate(limit);
        Found {
            agents: found.into_iter().map(|(_, _, agent)| agent).collect(),
            more,
        }
    }
}

/// Smaller fits better. None: it doesn't fit.
fn rank(agent: &Agent, asked: &str, words: &[&str]) -> Option<u8> {
    let names = [agent.id.clone(), agent.name.to_lowercase()];
    let authors = agent.authors.join(" ").to_lowercase();
    let all = format!(
        "{} {} {authors} {}",
        names[0],
        names[1],
        agent.description.to_lowercase()
    );
    let starts_a_word = |word: &&str| {
        names
            .iter()
            .flat_map(|name| name.split(|c: char| !c.is_alphanumeric()))
            .any(|part| part.starts_with(*word))
    };
    if names.iter().any(|name| name == asked) {
        Some(0)
    } else if names.iter().any(|name| name.starts_with(asked)) {
        Some(1)
    } else if words.iter().all(starts_a_word) {
        Some(2)
    } else if names.iter().any(|name| name.contains(asked)) {
        Some(3)
    } else if words.iter().all(|word| authors.contains(word)) {
        Some(4)
    } else {
        words.iter().all(|word| all.contains(word)).then_some(5)
    }
}

impl Agent {
    /// What to download on this computer.
    pub fn download(&self, here: Platform) -> Option<&Download> {
        here.runs()
            .find_map(|platform| self.downloads.get(&platform))
    }
}
