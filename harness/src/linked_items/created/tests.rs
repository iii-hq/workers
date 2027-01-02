use super::*;

#[test]
fn gitlab_names_the_new_item_in_its_own_web_url() {
    let issue = "https://gitlab.com/acme/shop/-/issues/7";
    let request = "https://gitlab.com/acme/shop/-/merge_requests/12";
    let creators = BTreeSet::from(["gitlab::issue::create".to_string()]);
    for (function, url) in [
        ("gitlab::issue::create", issue),
        ("gitlab::mr::create", request),
    ] {
        let mut result = json!({
            "function_id": function, "is_error": false,
            "details": {
                "web_url": url,
                "author": { "web_url": "https://gitlab.com/alice" },
                "assignees": [{ "web_url": "https://gitlab.com/bob" }]
            }
        });
        let items = created_in(&result, None, &creators);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url.as_deref(), Some(url));
        result["details"].as_object_mut().unwrap().remove("web_url");
        assert!(created_in(&result, None, &creators).is_empty());
    }
}

#[test]
fn url_comes_before_web_url_and_web_url_before_output() {
    let first = "https://gitlab.com/acme/shop/-/issues/1";
    let second = "https://gitlab.com/acme/shop/-/issues/2";
    let third = "https://gitlab.com/acme/shop/-/issues/3";
    let mut result = json!({ "details": { "url": first, "web_url": second, "output": third } });
    for (field, expected) in [("url", first), ("web_url", second), ("output", third)] {
        let item = opened_by("gitlab", &result).expect("issue");
        assert_eq!(item.url.as_deref(), Some(expected));
        result["details"].as_object_mut().unwrap().remove(field);
    }
}
