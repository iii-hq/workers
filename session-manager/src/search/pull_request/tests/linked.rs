use super::*;
use serde_json::{Value, json};

const PR: &str = "https://github.com/acme/shop/pull/12";

fn item(provider: &str, kind: &str, host: &str, scope: &str, key: &str, path: &str) -> Value {
    json!({
        "id": format!("{kind}:{host}/{scope}#{key}").to_lowercase(),
        "kind": kind, "provider": provider, "host": host, "scope": scope, "key": key,
        "label": match (provider, kind) {
            ("gitlab", "pull_request") => format!("!{key}"),
            ("github" | "gitlab" | "bitbucket", _) => format!("#{key}"),
            _ => key.to_string(),
        },
        "url": format!("https://{host}/{path}"), "source": "manual", "linked_at_ms": 1
    })
}

fn github() -> Value {
    item(
        "github",
        "pull_request",
        "github.com",
        "acme/shop",
        "12",
        "acme/shop/pull/12",
    )
}

fn chat(items: Value) -> SessionMeta {
    meta("notes", json!({ "linked_items": items }))
}

#[test]
fn one_number_can_name_two_repositories_but_a_page_names_only_one_item() {
    let issue = item(
        "github",
        "issue",
        "github.com",
        "acme/till",
        "12",
        "acme/till/issues/12",
    );
    let both = chat(json!([github(), issue]));
    for query in [
        " Acme/Shop#12 ",
        PR,
        "GitHub.com/acme/shop/pull/12/files#diff-1",
        "https://GITHUB.COM/acme/shop/pull/12#issuecomment-1",
    ] {
        let hit = find_in(query, &both, &[]).expect(query);
        assert_eq!(hit.tier, Tier::Linked);
        assert!(hit.snippet.is_none());
        assert_eq!(
            json!(hit.pull_request),
            json!({
                "repo": "acme/shop", "number": 12, "source": "linked",
                "url": PR, "label": "#12"
            })
        );
    }
    for query in [
        "#12",
        "acme/till#12",
        "https://github.com/acme/till/issues/12?x=1#issuecomment-2",
    ] {
        let hit = find_in(query, &both, &[]).expect(query);
        assert!(hit.pull_request.is_none());
        assert_eq!(
            json!(hit.linked_item),
            json!({
                "kind": "issue", "key": "12", "label": "#12", "url": issue["url"]
            })
        );
    }
    for query in [
        "12",
        "see #12",
        "#1",
        "#123",
        "other/shop#12",
        "acme/shop!12",
        "!12",
        "github.com/acme/shop/pull/123",
        "github.com/acme/shop/issues/12",
        "github.com/acme/till/pull/12",
        "https://github.com.example/acme/shop/pull/12",
        "https://github.com:444/acme/shop/pull/12",
    ] {
        assert!(find_in(query, &both, &[]).is_none(), "{query}");
    }
}

#[test]
fn gitlab_uses_the_whole_group_and_the_right_kind() {
    let mr = item(
        "gitlab",
        "pull_request",
        "git.example:8443",
        "group/sub/shop",
        "12",
        "group/sub/shop/-/merge_requests/12",
    );
    let issue = item(
        "gitlab",
        "issue",
        "git.example:8443",
        "group/sub/shop",
        "12",
        "group/sub/shop/-/issues/12",
    );
    let both = chat(json!([mr, issue]));
    for query in [
        "!12",
        "Group/Sub/Shop!12",
        "https://GIT.example:8443/group/sub/shop/-/merge_requests/12/diffs#note_1",
    ] {
        let hit = find_in(query, &both, &[]).expect(query);
        let pr = hit.pull_request.expect("merge request");
        assert_eq!(pr.source, PullRequestSource::Linked);
        assert_eq!(pr.label.as_deref(), Some("!12"));
        assert_eq!(json!(pr.url), mr["url"]);
    }
    for query in [
        "group/sub/shop#12",
        "#12",
        "https://git.example:8443/group/sub/shop/-/issues/12#note_2",
        "https://git.example:8443/group/sub/shop/-/work_items/12",
    ] {
        let hit = find_in(query, &both, &[]).expect(query);
        assert_eq!(json!(hit.linked_item)["url"], issue["url"]);
    }
    for query in [
        "sub/shop!12",
        "group/sub/shop!1",
        "https://git.example/group/sub/shop/-/issues/12",
    ] {
        assert!(find_in(query, &both, &[]).is_none(), "{query}");
    }
}

#[test]
fn tickets_match_by_key_or_page_and_words_keep_working() {
    let jira = item(
        "jira",
        "issue",
        "shop.atlassian.net",
        "SHOP",
        "SHOP-7",
        "browse/SHOP-7",
    );
    let linear = item(
        "linear",
        "issue",
        "linear.app",
        "team",
        "SHOP-7",
        "team/issue/SHOP-7",
    );
    for (item, page, other) in [
        (
            &jira,
            "https://shop.atlassian.net/browse/shop-7?focusedCommentId=1",
            "other.atlassian.net/browse/SHOP-7",
        ),
        (
            &linear,
            "linear.app/team/issue/SHOP-7/fix-till#comment",
            "linear.app/other/issue/SHOP-7",
        ),
    ] {
        let linked = chat(json!([item]));
        for query in ["sHoP-7", page] {
            let hit = find_in(query, &linked, &[]).expect(query);
            assert_eq!(hit.linked_item.expect("ticket").key, "SHOP-7");
        }
        for query in ["SHOP-70", "see SHOP-7", other] {
            assert!(find_in(query, &linked, &[]).is_none(), "{query}");
        }
    }
    let linked = chat(json!([jira]));
    for query in [
        "https://shop.atlassian.net/jira/software/c/projects/SHOP/boards/1?a=b&selectedIssue=SHOP-7",
        "https://shop.atlassian.net/jira/software/c/projects/SHOP/issues/SHOP-7?jql=x",
    ] {
        assert!(find_in(query, &linked, &[]).is_some(), "{query}");
    }
    let by_key = chat(json!([{
        "id": "issue:jira#shop-7", "kind": "issue", "provider": "jira",
        "key": "SHOP-7", "label": "Till", "source": "manual"
    }]));
    let hit = find_in("shop-7", &by_key, &[]).expect("by key");
    assert!(hit.linked_item.expect("ticket").url.is_none());
    assert!(find_in("shop.atlassian.net/browse/SHOP-7", &by_key, &[]).is_none());

    let words = [said(1, "user", "Keep UTF-8 and SHA-256")];
    for query in ["UTF-8", "SHA-256"] {
        let hit = find_in(query, &chat(json!([jira])), &words).expect(query);
        assert_eq!(hit.tier, Tier::ContentPhrase);
        assert!(hit.linked_item.is_none());
        assert!(hit.snippet.is_some());
    }
}

#[test]
fn the_best_reason_keeps_the_message_of_the_same_request() {
    let linked = chat(json!([github()]));
    let entries = [
        said(1, "user", PR),
        said(2, "user", "https://github.com/acme/till/pull/12"),
        result(3, CREATE_FN, false, PR),
    ];
    for (count, tier) in [(2, Tier::Linked), (3, Tier::PullRequestCreated)] {
        let hit = find_in("#12", &linked, &entries[..count]).expect("found");
        assert_eq!(hit.tier, tier);
        assert_eq!(hit.snippet.expect("message").entry_id, "e1");
    }
    let dismissed = meta(
        "notes",
        json!({
            "linked_items": [github()], DISMISSED_KEY: ["acme/shop#12"]
        }),
    );
    let hit = find_in("#12", &dismissed, &entries[..1]).expect("linked");
    assert_eq!(hit.tier, Tier::Linked);
    assert!(hit.snippet.is_none());
    // What is unlinked is no more in `linked_items`.
    let removed = meta("notes", json!({ "unlinked_items": [github()["id"]] }));
    assert!(find_in("#12", &removed, &[]).is_none());
    let hit = find_in("#12", &removed, &entries[..1]).expect("mentioned");
    assert_eq!(hit.tier, Tier::PullRequestMentioned);
}

#[test]
fn malformed_or_excess_metadata_never_supplies_a_link() {
    let mut bad = github();
    bad["key"] = json!(12);
    let mut many = vec![Value::Null; 100];
    many.push(github());
    for items in [
        Value::Null,
        github(),
        json!("bad"),
        json!([{}, 4, bad]),
        json!(many),
    ] {
        assert!(find_in("#12", &chat(items), &[]).is_none());
    }
    let mixed = chat(json!([null, {"key": []}, github()]));
    assert_eq!(
        find_in("#12", &mixed, &[]).expect("valid").tier,
        Tier::Linked
    );
}

/// Prevents: an item of a service the search was never told about that nobody
/// finds.
#[test]
fn any_service_and_any_kind_of_item_is_found() {
    let request = item(
        "bitbucket",
        "pull_request",
        "bitbucket.org",
        "acme/shop",
        "12",
        "acme/shop/pull-requests/12",
    );
    let linked = chat(json!([request]));
    for query in [
        "#12",
        "acme/shop#12",
        "https://bitbucket.org/acme/shop/pull-requests/12/diff",
    ] {
        let hit = find_in(query, &linked, &[]).expect(query);
        assert_eq!(json!(hit.pull_request)["url"], request["url"]);
    }
    let card = chat(json!([{
        "id": "card:kanban#till-3", "kind": "card", "provider": "kanban",
        "key": "till-3", "label": "till-3", "url": "javascript:alert(1)", "source": "agent"
    }]));
    let hit = find_in("Till-3", &card, &[]).expect("card");
    assert_eq!(
        json!(hit.linked_item),
        json!({ "kind": "card", "key": "till-3", "label": "till-3" })
    );
}
