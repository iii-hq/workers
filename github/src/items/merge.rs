//! Several searches as one list: each is in order, and each item is there once.

use serde_json::Value;

use super::search::{Place, Sort};
use crate::reads::facts::text;

/// GitHub's search gives no more than these, however many it found.
pub(super) const MOST: u64 = 1000;

/// What one search found of a page.
#[derive(Debug, Default)]
pub(super) struct Stream {
    /// Each with the cursor it has at GitHub.
    pub edges: Vec<(String, Value)>,
    /// There are others after these.
    pub more: bool,
    pub total: u64,
}

impl Stream {
    pub fn read(page: &Value) -> Self {
        let edges = page["edges"].as_array().into_iter().flatten();
        let edges: Vec<(String, Value)> = edges
            .map(|edge| (text(&edge["cursor"]), edge["node"].clone()))
            .collect();
        Self {
            // An empty page is the end, also when GitHub says that there is
            // more: it has no cursor to go on from.
            more: page["pageInfo"]["hasNextPage"] == true && !edges.is_empty(),
            edges,
            total: page["issueCount"].as_u64().unwrap_or(0),
        }
    }
}

/// One search on its way into the page.
pub(super) struct Run<'a> {
    pub source: usize,
    pub wants_me: bool,
    pub from: &'a Place,
    pub stream: &'a Stream,
    pub taken: usize,
}

pub(super) struct Picked<'a> {
    pub source: usize,
    pub wants_me: bool,
    pub node: &'a Value,
}

impl<'a> Run<'a> {
    fn head(&self) -> Option<&'a Value> {
        self.stream.edges.get(self.taken).map(|(_, node)| node)
    }

    /// Where the page after this one goes on.
    pub fn place(&self) -> Place {
        match self.taken.checked_sub(1) {
            _ if self.taken == self.stream.edges.len() && !self.stream.more => Place::End,
            Some(last) => Place::After(self.stream.edges[last].0.clone()),
            None => self.from.clone(),
        }
    }

    /// It ends here, and GitHub found others that it does not give.
    pub fn is_cut_short(&self) -> bool {
        self.stream.total > MOST && self.place() == Place::End
    }
}

/// The first `limit` of all the searches together, each once, in their order.
/// It ends where one of them has more than it gave: what comes there may belong
/// before what the others have.
pub(super) fn pick<'a>(
    runs: &mut [Run<'a>],
    sort: Sort,
    limit: usize,
    fits: impl Fn(usize, &Value) -> bool,
) -> Vec<Picked<'a>> {
    let mut picked: Vec<Picked<'a>> = Vec::new();
    let at = |node: &'a Value| -> &'a str {
        let field = match sort {
            Sort::Updated => "updatedAt",
            Sort::Created | Sort::Oldest => "createdAt",
        };
        node[field].as_str().unwrap_or_default()
    };
    while !runs.iter().any(|r| r.head().is_none() && r.stream.more) {
        let heads = runs.iter_mut().filter_map(|r| Some((at(r.head()?), r)));
        let first = heads.reduce(|a, b| {
            let b_first = match sort {
                Sort::Updated | Sort::Created => b.0 > a.0,
                Sort::Oldest => b.0 < a.0,
            };
            if b_first { b } else { a }
        });
        let Some((_, run)) = first else {
            break;
        };
        let (source, wants_me) = (run.source, run.wants_me);
        // One GitHub kept back has no id.
        let node = run.head().filter(|node| node["id"].is_string());
        let node = node.filter(|node| fits(source, node));
        let there = node.and_then(|node| {
            let mut all = picked.iter_mut();
            all.find(|p| p.source == source && p.node["id"] == node["id"])
        });
        if let Some(there) = there {
            there.wants_me |= wants_me;
        } else if let Some(node) = node {
            if picked.len() == limit {
                break;
            }
            picked.push(Picked {
                source,
                wants_me,
                node,
            });
        }
        run.taken += 1;
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stream(more: bool, rows: &[(&str, &str)]) -> Stream {
        let edges = rows.iter().map(|(id, at)| {
            let node = json!({ "id": id, "updatedAt": at, "createdAt": at });
            (format!("after-{id}"), node)
        });
        Stream {
            edges: edges.collect(),
            more,
            total: rows.len() as u64,
        }
    }

    fn runs(streams: &[Stream]) -> Vec<Run<'_>> {
        let all = streams.iter().enumerate();
        all.map(|(n, stream)| Run {
            source: 0,
            wants_me: n == 1,
            from: &Place::Start,
            stream,
            taken: 0,
        })
        .collect()
    }

    fn ids(picked: &[Picked]) -> String {
        let all = picked.iter().map(|p| p.node["id"].as_str().unwrap());
        all.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn what_two_searches_found_is_there_once() {
        let streams = [
            stream(false, &[("a", "5"), ("b", "3")]),
            stream(false, &[("a", "5"), ("c", "4")]),
        ];
        let mut runs = runs(&streams);
        let picked = pick(&mut runs, Sort::Updated, 10, |_, _| true);
        assert_eq!(ids(&picked), "a c b");
        assert!(picked[0].wants_me && !picked[2].wants_me);
        assert!(runs.iter().all(|run| run.place() == Place::End));
    }

    /// The second has more, and what comes there may be newer than `b`.
    #[test]
    fn it_ends_where_a_search_has_more_than_it_gave() {
        let streams = [
            stream(false, &[("a", "5"), ("b", "1")]),
            stream(true, &[("c", "4")]),
        ];
        let mut runs = runs(&streams);
        let picked = pick(&mut runs, Sort::Updated, 10, |_, _| true);
        assert_eq!(ids(&picked), "a c");
        assert_eq!(runs[0].place(), Place::After("after-a".into()));
        assert_eq!(runs[1].place(), Place::After("after-c".into()));
    }

    #[test]
    fn an_empty_page_is_the_end() {
        let page = json!({ "issueCount": 1203, "pageInfo": { "hasNextPage": true }, "edges": [] });
        let streams = [Stream::read(&page), stream(false, &[("a", "5")])];
        let mut runs = runs(&streams);
        let picked = pick(&mut runs, Sort::Updated, 10, |_, _| true);
        assert_eq!(ids(&picked), "a", "the other search goes on");
        assert!(runs.iter().all(|run| run.place() == Place::End));
        // It found more than it gives, and the other one did not.
        assert!(runs[0].is_cut_short() && !runs[1].is_cut_short());
    }

    #[test]
    fn a_page_goes_on_where_the_one_before_ended() {
        let streams = [
            stream(false, &[("a", "1"), ("b", "2")]),
            stream(false, &[("c", "3")]),
        ];
        let mut runs = runs(&streams);
        let picked = pick(&mut runs, Sort::Oldest, 1, |_, _| true);
        assert_eq!(ids(&picked), "a");
        assert_eq!(runs[0].place(), Place::After("after-a".into()));
        assert_eq!(runs[1].place(), Place::Start, "it was not looked at");
        // What does not belong in the list is passed over, not waited for.
        let mut all = self::runs(&streams);
        let picked = pick(&mut all, Sort::Updated, 10, |_, node| node["id"] != "c");
        assert_eq!(ids(&picked), "a b");
    }
}
