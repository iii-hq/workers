use serde_json::json;

use super::*;
use crate::types::SessionEntry;

fn said(id: usize, role: &str, text: &str) -> SessionEntry {
    let mut message = json!({
        "role": role, "timestamp": id, "content": [{ "type": "text", "text": text }],
    });
    if role == "assistant" {
        message["stop_reason"] = json!("end");
        message["model"] = json!("m");
        message["provider"] = json!("p");
    }
    entry(id, message)
}

fn result(id: usize, function_id: &str, is_error: bool, url: &str) -> SessionEntry {
    let message = json!({
        "role": "function_result", "function_call_id": "c", "function_id": function_id,
        "content": [], "details": { "url": url }, "is_error": is_error, "timestamp": id,
    });
    entry(id, message)
}

fn entry(id: usize, message: serde_json::Value) -> SessionEntry {
    serde_json::from_value(json!({
        "kind": "message", "id": format!("e{id}"), "parent_id": null,
        "timestamp": id, "revision": 0, "message": message,
    }))
    .expect("entry")
}

fn meta(title: &str, metadata: serde_json::Value) -> SessionMeta {
    serde_json::from_value(json!({
        "session_id": "s", "title": title, "description": "", "status": "idle",
        "metadata": metadata, "created_at": 0, "updated_at": 0, "message_count": 0,
    }))
    .expect("meta")
}

fn find_in(query: &str, meta: &SessionMeta, entries: &[SessionEntry]) -> Option<DocMatch> {
    let query = Query::parse(query).expect("valid").expect("words");
    match_session(&query, meta, &SearchDoc::from_entries(entries))
}

fn find(query: &str, entries: &[SessionEntry]) -> Option<DocMatch> {
    find_in(query, &meta("notes", json!({})), entries)
}

const LINK: &str = "https://github.com/Acme/Shop/pull/2616";

#[test]
fn every_way_to_write_a_pull_request_finds_the_chat_that_links_it() {
    let chat = [said(1, "assistant", &format!("Opened {LINK}."))];
    for query in [
        "#2616",
        " acme/shop#2616 ",
        "Acme/Shop#2616",
        LINK,
        "https://GitHub.com/Acme/Shop/pull/2616",
        "https://github.com/acme/shop/pull/2616/files#diff-1",
        "https://github.com/acme/shop/pull/2616?w=1",
        "github.com/acme/shop/pull/2616",
    ] {
        let found = find(query, &chat).unwrap_or_else(|| panic!("{query}"));
        assert_eq!(found.tier, Tier::PullRequestMentioned, "{query}");
        let pr = found.pull_request.expect("pull request");
        assert_eq!((pr.repo.as_str(), pr.number), ("acme/shop", 2616));
        assert_eq!(pr.url, "https://github.com/acme/shop/pull/2616");
        assert_eq!(pr.source, PullRequestSource::Mentioned, "{query}");
        let snippet = found.snippet.expect("snippet");
        assert_eq!(snippet.entry_id, "e1");
        let [start, end] = snippet.ranges[0];
        let units: Vec<u16> = snippet.text.encode_utf16().collect();
        assert_eq!(String::from_utf16_lossy(&units[start..end]), "2616");
    }
}

/// Prevents: a chat that links the pull request behind its own words, and is found by
/// neither the number nor the address.
#[test]
fn a_link_with_words_of_its_own_is_found_by_its_pull_request() {
    for (text, marked) in [
        (format!("Opened [the fix]({LINK})."), 0),
        (format!("Opened [#2616]({LINK}/files)."), 1),
    ] {
        for query in ["#2616", "acme/shop#2616", LINK] {
            let found = find(query, &[said(1, "assistant", &text)]).expect(query);
            assert_eq!(found.tier, Tier::PullRequestMentioned, "{query}");
            let snippet = found.snippet.expect("snippet");
            assert!(snippet.text.starts_with("Opened "), "{}", snippet.text);
            assert_eq!(snippet.ranges.len(), marked, "{text}");
        }
    }
    // A long message shows the words of the link, also from its second part on.
    let (long, path) = ("intro ".repeat(100), "x".repeat(300));
    for text in [
        format!("{long}[the fix]({LINK})"),
        format!(
            "{long}[a](https://x.y/{path}) [the fix](http://www.GitHub.com/acme/shop/pull/2616)"
        ),
        format!("ö [b](/c) {long}[the fix]({LINK}) {long}"),
    ] {
        let mut chat = said(1, "assistant", "Hello [there](https://x.y/1)");
        let SessionEntry::Message { message, .. } = &mut chat else {
            panic!("a message")
        };
        let AgentMessage::Assistant { content, .. } = message.as_mut() else {
            panic!("an answer")
        };
        content.push(ContentBlock::Text { text: text.clone() });
        for chat in [chat, said(1, "assistant", &text)] {
            let found = find("#2616", &[chat]).expect("found");
            let shown = found.snippet.expect("snippet").text;
            assert!(shown.contains("the fix"), "{shown}");
        }
    }
    // However the address is written, and with nothing else to read.
    for text in [
        "[the fix](http://github.com/acme/shop/pull/2616)",
        "[the fix](https://www.github.com/acme/shop/pull/2616)",
        "[the fix](https://GitHub.com/Acme/Shop/pull/2616#top)",
        "[1]: https://github.com/acme/shop/pull/2616",
        "[](https://github.com/acme/shop/pull/2616)",
    ] {
        let found = find("acme/shop#2616", &[said(1, "assistant", text)]).expect(text);
        assert_eq!(found.tier, Tier::PullRequestMentioned, "{text}");
    }
    // Its words are what it is searched by.
    let chat = [said(1, "assistant", &format!("Opened [the fix]({LINK})."))];
    assert!(find("acme", &chat).is_none());
}

#[test]
fn another_pull_request_is_no_hit() {
    let chat = [said(1, "assistant", &format!("Opened {LINK}."))];
    for query in [
        "#2617",
        "#261",
        "#26161",
        "other/shop#2616",
        "https://github.com/acme/till/pull/2616",
    ] {
        assert!(find(query, &chat).is_none(), "{query}");
    }
}

#[test]
fn a_bare_number_and_a_longer_query_stay_words() {
    let chat = [said(1, "assistant", &format!("Opened {LINK}."))];
    for query in ["2616", "#2616 opened", "shop 2616", "pull/2616"] {
        let found = find(query, &chat).unwrap_or_else(|| panic!("{query}"));
        assert!(found.pull_request.is_none(), "{query}");
    }
}

#[test]
fn a_created_pull_request_is_found_without_a_word_about_it() {
    let chat = [
        said(1, "user", "ship it"),
        result(2, "github::pr::create", false, LINK),
    ];
    let found = find("acme/shop#2616", &chat).expect("found");
    assert_eq!(found.tier, Tier::PullRequestCreated);
    assert!(found.snippet.is_none());

    // A failed create made none, and a list names everybody's.
    for other in [
        result(2, "github::pr::create", true, LINK),
        result(2, "github::pr::list", false, LINK),
    ] {
        assert!(find("#2616", &[other]).is_none());
    }
}

#[test]
fn the_same_number_in_two_repositories_prefers_the_created_one() {
    let chat = [
        result(1, "github::pr::create", false, LINK),
        said(2, "user", "like https://github.com/acme/till/pull/2616"),
    ];
    let repo = |query: &str| find(query, &chat).unwrap().pull_request.unwrap().repo;
    assert_eq!(repo("#2616"), "acme/shop");
    assert_eq!(repo("acme/till#2616"), "acme/till");
}

#[test]
fn a_chat_that_writes_the_reference_out_is_an_ordinary_hit() {
    let chat = [
        said(1, "user", "port 2616 is taken"),
        said(2, "user", "see acme/shop#2616"),
    ];
    for query in ["#2616", "acme/shop#2616", LINK] {
        let found = find(query, &chat).unwrap_or_else(|| panic!("{query}"));
        assert!(found.pull_request.is_none(), "{query}");
        assert_eq!(found.snippet.expect("snippet").entry_id, "e2", "{query}");
    }
    assert!(find("shop#2616", &chat).is_some(), "words, as before");
    assert!(
        find("#2616", &chat[..1]).is_none(),
        "a port is no reference"
    );
    assert!(find("cme/shop#2616", &chat).is_none());
    let titled = find_in("#2616", &meta("Review #2616", json!({})), &[]).expect("title");
    assert_eq!(titled.tier, Tier::TitlePhrase);
    assert_eq!(titled.title_ranges, [[8, 12]]);
}

/// Prevents: a pasted address that finds nothing in the chat it came from.
#[test]
fn an_address_written_another_way_is_an_ordinary_hit() {
    for text in [
        "see github.com/acme/shop/pull/2616",
        "see http://github.com/acme/shop/pull/2616/files",
        "see https://www.github.com/acme/shop/pull/2616",
        "see https://GitHub.com/Acme/Shop/pull/2616.",
    ] {
        for query in [LINK, "github.com/acme/shop/pull/2616", "#2616"] {
            let found = find(query, &[said(1, "user", text)]).unwrap_or_else(|| panic!("{text}"));
            assert!(found.pull_request.is_none(), "{text}");
            assert!(found.snippet.is_some(), "{text}");
        }
    }
    for other in [
        "github.com/acme/shop/pull/26161",
        "github.com/big-acme/shop/pull/2616",
        "github.com/acme/shop/issues/2616",
    ] {
        assert!(find(LINK, &[said(1, "user", other)]).is_none(), "{other}");
    }
}

#[test]
fn a_number_alone_also_finds_it_written_in_words() {
    for text in ["Review PR 2616.", "pull request 2616 is in", "(pr 2616)"] {
        let found = find("#2616", &[said(1, "user", text)]).unwrap_or_else(|| panic!("{text}"));
        assert!(found.pull_request.is_none(), "{text}");
        let titled = find_in("#2616", &meta(text, json!({})), &[]);
        assert!(titled.is_some(), "{text}");
        // Which repository's it is, the text doesn't say.
        assert!(find("acme/shop#2616", &[said(1, "user", text)]).is_none());
    }
    for text in ["PR 26161", "expr 2616", "PR 2616a", "issue 2616"] {
        assert!(find("#2616", &[said(1, "user", text)]).is_none(), "{text}");
    }
}

#[test]
fn text_may_run_on_after_the_number() {
    let marked = |text: &str| {
        let found = find("#2616", &[said(1, "user", text)]).unwrap_or_else(|| panic!("{text}"));
        assert_eq!(found.snippet.expect("snippet").ranges.len(), 1, "{text}");
        found.pull_request.is_some()
    };
    assert!(marked(&format!("{LINK}を見て")));
    assert!(!marked("#2616を見て"));
}

#[test]
fn a_link_in_the_title_is_found() {
    for title in [LINK, "Review github.com/acme/shop/pull/2616"] {
        for query in [LINK, "acme/shop#2616", "#2616"] {
            let found = find_in(query, &meta(title, json!({})), &[]);
            assert!(found.is_some_and(|f| !f.title_ranges.is_empty()), "{title}");
        }
    }
}

/// Prevents: a side chat ranked above the chat that opened the pull request.
#[test]
fn a_fork_did_not_create_what_its_source_did() {
    let mut fork = meta("fork", json!({}));
    fork.forked_from = Some("s_source".into());
    fork.created_at = 5;
    let source = |at: usize| {
        let created = result(at, "github::pr::create", false, LINK);
        let found = find_in("#2616", &fork, &[created]).expect("found");
        (found.tier, found.pull_request.expect("pull request").source)
    };
    assert_eq!(
        source(4),
        (Tier::PullRequestMentioned, PullRequestSource::Mentioned)
    );
    assert_eq!(
        source(5),
        (Tier::PullRequestCreated, PullRequestSource::Created)
    );
}

#[test]
fn a_dismissed_pull_request_is_an_ordinary_hit() {
    let chat = [said(1, "assistant", &format!("Opened {LINK}."))];
    let dismissed = meta("n", json!({ DISMISSED_KEY: ["acme/shop#2616"] }));
    for query in [LINK, "acme/shop#2616", "#2616"] {
        let found = find_in(query, &dismissed, &chat).unwrap_or_else(|| panic!("{query}"));
        assert!(found.pull_request.is_none(), "{query}");
        assert_eq!(found.snippet.expect("snippet").entry_id, "e1", "{query}");
    }
}

/// `memory` proves each hit by its snippet's `origin`: a hit by pull request
/// has none, and one of them would void the whole answer.
#[test]
fn an_origin_filter_matches_words_only() {
    let mut chat = said(1, "assistant", &format!("Opened {LINK}."));
    let SessionEntry::Message { origin, .. } = &mut chat else {
        unreachable!()
    };
    let bank = json!({ "memory_bank": "a" });
    *origin = bank.as_object().cloned();
    let query = Query::parse(LINK).unwrap().unwrap();
    let want = bank.as_object().cloned().unwrap();
    let doc = SearchDoc::from_entries(&[chat]);
    let found = super::super::match_scoped(&query, &doc, &want).expect("found");
    assert!(found.pull_request.is_none());
    assert!(found.snippet.expect("snippet").origin.is_some());
}
