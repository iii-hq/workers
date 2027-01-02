//! Finding a chat by its branch.
//!
//! The harness keeps the branch a session's folder was on at its last turn in
//! the session's metadata, as `git`. It is read from there at each search: it
//! changes without a new message, so a cached doc would hold an old one.
//!
//! A branch is made of everyday words, and many chats share one. So a query
//! of a single word (`main`, `fix`) finds chats by branch only below every
//! title and message hit. A query of several words written as one
//! (`login-fix`) may be a branch or just such a word (`sign-in`): the whole
//! name comes first, a start or part of one below the messages that hold the
//! query as it stands.
//!
//! A chat is also found by the branch that a linked pull request was opened
//! from ([`with_linked`]), by its whole name. The harness knows those (see
//! [`crate::linked_branches`]).

use super::{DocMatch, Query, SearchDoc, Tier, match_doc, words};
use crate::types::SessionMeta;

/// The session's branch. One that was read in another folder is not its own:
/// it moved since, or was forked.
fn branch_of(meta: &SessionMeta) -> Option<&str> {
    let metadata = meta.metadata.as_ref()?;
    let folder = metadata.get("fs_scope")?.get("root")?.as_str()?;
    let git = metadata.get("git")?;
    if git.get("folder")?.as_str()? != folder {
        return None;
    }
    git.get("branch")?.as_str()
}

/// Where a hit of `query` on `branch` ranks; `None` when neither the name nor
/// one of its words starts with the query.
fn tier_of(query: &Query, branch: &str) -> Option<Tier> {
    let asked = query.phrase.as_str();
    let name = branch.to_lowercase();
    let mut starts = words(&name).into_iter().map(|(at, _)| at);
    if !name.starts_with(asked) && !starts.any(|at| name[at..].starts_with(asked)) {
        return None;
    }
    Some(if query.terms.len() == 1 {
        Tier::BranchWord
    } else if name == asked {
        Tier::Branch
    } else {
        Tier::BranchPart
    })
}

/// Match one session by its words ([`match_doc`]) and by its branch, whichever
/// ranks higher.
pub(super) fn match_words_or_branch(
    query: &Query,
    meta: &SessionMeta,
    doc: &SearchDoc,
) -> Option<DocMatch> {
    let by_words = match_doc(query, &meta.title, doc);
    let by_branch = branch_of(meta).and_then(|branch| Some((branch, tier_of(query, branch)?)));
    let Some((branch, tier)) = by_branch else {
        return by_words;
    };
    if by_words.as_ref().is_some_and(|found| found.tier < tier) {
        return by_words;
    }
    Some(by_name(by_words, tier, branch))
}

/// A session's match, `found` without it, with `linked`, the branch of a pull
/// request linked to it.
pub fn with_linked(
    query: &Query,
    found: Option<DocMatch>,
    linked: Option<&str>,
) -> Option<DocMatch> {
    let asked = query.as_branch().map(str::to_lowercase);
    let whole = |branch: &&str| asked.as_ref() == Some(&branch.to_lowercase());
    let Some(branch) = linked.filter(whole) else {
        return found;
    };
    // The chat's own first, where both rank the same.
    if found
        .as_ref()
        .is_some_and(|found| found.tier <= Tier::Branch)
    {
        return found;
    }
    Some(by_name(found, Tier::Branch, branch))
}

/// The match by the name of `branch`.
fn by_name(found: Option<DocMatch>, tier: Tier, branch: &str) -> DocMatch {
    // What the words found stays on the hit: the message to jump to.
    let found = found.unwrap_or(DocMatch {
        tier,
        title_ranges: Vec::new(),
        snippet: None,
        match_count: None,
        pull_request: None,
        linked_item: None,
        branch: None,
    });
    DocMatch {
        tier,
        branch: Some(branch.to_string()),
        ..found
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::search::match_session;

    fn meta(title: &str, metadata: Value) -> SessionMeta {
        serde_json::from_value(json!({
            "session_id": "s", "title": title, "description": "", "status": "idle",
            "metadata": metadata, "created_at": 0, "updated_at": 0, "message_count": 0,
        }))
        .expect("meta")
    }

    fn on(branch: &str) -> Value {
        json!({
            "fs_scope": { "root": "/work/shop" },
            "git": {
                "folder": "/work/shop", "root": "/work/shop", "branch": branch, "head": "c0ffee",
            },
        })
    }

    fn find(query: &str, title: &str, metadata: Value) -> Option<DocMatch> {
        let query = Query::parse(query).expect("valid").expect("words");
        match_session(&query, &meta(title, metadata), &SearchDoc::default())
    }

    fn tier(query: &str, branch: &str) -> Option<Tier> {
        let found = find(query, "notes", on(branch))?;
        assert_eq!(found.branch.as_deref(), Some(branch), "{query}");
        Some(found.tier)
    }

    #[test]
    fn the_whole_name_finds_it_in_any_case() {
        for (query, branch) in [
            ("feat/login-fix", "feat/login-fix"),
            (" Feat/Login-Fix ", "feat/login-fix"),
            ("shop-12-till", "SHOP-12-till"),
            ("release_1.2", "release_1.2"),
            ("_drafts/till", "_drafts/till"),
        ] {
            assert_eq!(tier(query, branch), Some(Tier::Branch), "{query}");
        }
    }

    #[test]
    fn a_start_or_a_part_finds_it_lower_down() {
        for query in ["feat/login", "feat/login-f", "login-fix", "LOGIN-fix"] {
            let found = tier(query, "feat/login-fix");
            assert_eq!(found, Some(Tier::BranchPart), "{query}");
        }
        // The one it starts at overlaps an earlier `1.1`.
        assert_eq!(tier("1.1", "release/11.1.1"), Some(Tier::BranchPart));
        for query in ["ogin-fix", "login-fixes", "fix-login", "login fix"] {
            assert_eq!(tier(query, "feat/login-fix"), None, "{query}");
        }
    }

    /// Prevents: every chat on `main` above the ones about it.
    #[test]
    fn a_single_word_finds_it_last_even_as_the_whole_name() {
        for (query, branch) in [
            ("main", "main"),
            ("feat", "feat/login-fix"),
            ("feat/", "feat/login-fix"),
            ("fix", "feat/login-fix"),
            ("log", "feat/login-fix"),
        ] {
            assert_eq!(tier(query, branch), Some(Tier::BranchWord), "{query}");
        }
        assert!(Tier::BranchWord > Tier::ContentLoose);
        let titled = find("main", "The main menu", on("main")).expect("found");
        assert_eq!((titled.tier, titled.branch), (Tier::TitlePhrase, None));
    }

    /// Prevents: a chat not found by the branch of a pull request it opened
    /// before the one its folder is on now.
    #[test]
    fn the_branch_of_a_linked_pull_request_finds_it_by_its_whole_name() {
        let hit = |text: &str, own: &str, linked: &str| {
            let query = Query::parse(text).expect("valid").expect("words");
            let found = with_linked(&query, find(text, "notes", on(own)), Some(linked))?;
            Some((found.tier, found.branch.expect("a branch")))
        };
        let on_till = |query: &str, linked: &str| hit(query, "feat/till", linked);
        for (query, linked) in [
            ("feat/login-fix", "Feat/Login-Fix"),
            (" Fix/Caf\u{e9} ", "fix/caf\u{e9}"),
        ] {
            assert_eq!(on_till(query, linked), Some((Tier::Branch, linked.into())));
        }
        // Only the whole name counts, and one of a single word doesn't.
        for (part, linked) in [
            ("feat/login", "feat/login-fix"),
            ("login-fix", "feat/login-fix"),
            ("feat/login-fixes", "feat/login-fix"),
            ("fix/cafe", "fix/caf\u{e9}"),
            ("main", "main"),
        ] {
            assert_eq!(on_till(part, linked), None, "{part}");
        }
        // The chat's own is found as before, and named first.
        for query in ["feat", "feat/till"] {
            assert_eq!(on_till(query, "FEAT/till").expect("own").1, "feat/till");
        }
        // A whole name before a part of the chat's own.
        assert_eq!(
            hit("feat/till", "feat/till-2", "FEAT/till"),
            Some((Tier::Branch, "FEAT/till".into()))
        );
    }

    #[test]
    fn a_query_that_can_be_a_whole_branch_is_one_name_of_several_words() {
        for (query, branch) in [
            (" Feat/Login-Fix ", Some("Feat/Login-Fix")),
            ("main", None),
            ("feat/", None),
            ("the login fix", None),
            ("feat/login fix", None),
            ("#12", None),
            ("acme/shop#12", None),
        ] {
            let query = Query::parse(query).expect("valid").expect("words");
            assert_eq!(query.as_branch(), branch);
        }
    }

    /// Prevents: a chat found by the branch of the folder it was in before.
    #[test]
    fn a_branch_read_in_another_folder_is_not_the_chats() {
        let mut moved = on("feat/login-fix");
        moved["fs_scope"]["root"] = json!("/work/shop-2");
        assert!(find("feat/login-fix", "notes", moved).is_none());
        let mut nowhere = on("feat/login-fix");
        nowhere.as_object_mut().expect("object").remove("fs_scope");
        assert!(find("feat/login-fix", "notes", nowhere).is_none());
    }

    #[test]
    fn odd_metadata_is_no_hit() {
        let scope = json!({ "root": "/work/shop" });
        for git in [
            Value::Null,
            json!("feat/login-fix"),
            json!([{ "branch": "feat/login-fix" }]),
            json!({ "branch": "feat/login-fix" }),
            json!({ "folder": 1, "branch": "feat/login-fix" }),
            json!({ "folder": "/work/shop" }),
            json!({ "folder": "/work/shop", "branch": "" }),
            json!({ "folder": "/work/shop", "branch": ["feat/login-fix"] }),
        ] {
            let metadata = json!({ "fs_scope": scope, "git": git });
            for query in ["feat/login-fix", "feat"] {
                assert!(find(query, "notes", metadata.clone()).is_none(), "{git}");
            }
        }
        for metadata in [json!({}), json!({ "fs_scope": "/work/shop" }), Value::Null] {
            assert!(find("feat/login-fix", "notes", metadata).is_none());
        }
    }

    #[test]
    fn a_pull_request_is_never_looked_for_in_a_branch() {
        for query in ["#12", "acme/shop#12"] {
            assert!(
                find(query, "notes", on("acme/shop#12")).is_none(),
                "{query}"
            );
        }
    }
}
