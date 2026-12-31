//! The changes against a made-up Jira, by the numbers of the plan.
mod support;

use atlassian::error::codes;
use atlassian::jira::reads::Jira;
use atlassian::jira::writes::SprintBefore;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use support::{AT_SITE, EMAIL, World, answer, no, person};
use wiremock::ResponseTemplate;

const API: &str = "/example.atlassian.net/rest/api/3";
const AGILE: &str = "/example.atlassian.net/rest/agile/1.0";

/// With WEB-1 in a project of this kind.
async fn world_with(kind: Value) -> World {
    let world = World::new().await;
    world.at(AT_SITE, person()).await;
    let issue = json!({ "key": "WEB-1", "fields": {
        "summary": "Old", "description": doc("Old text"), "assignee": { "accountId": "5b1", "displayName": "Ana", "emailAddress": EMAIL },
        "priority": { "name": "Low" }, "duedate": null, "resolution": { "name": "Won't do" }, "labels": ["wet"], "status": { "name": "To do" },
        "project": { "key": "WEB", "projectTypeKey": kind },
        "customfield_7": { "value": "Red", "self": "https://x", "emailAddress": EMAIL },
    } });
    world
        .at(&format!("{API}/issue/WEB-1"), answer(200, issue))
        .await;
    world
}

async fn world() -> World {
    world_with(json!("software")).await
}

fn jira(world: &World) -> Jira<'_> {
    Jira::at(&world.live, &world.atlassian, None).unwrap()
}

fn request<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn doc(text: &str) -> Value {
    json!({ "type": "doc", "version": 1, "content": [
        { "type": "paragraph", "content": [{ "type": "text", "text": text }] },
    ] })
}

fn done() -> ResponseTemplate {
    ResponseTemplate::new(204)
}

#[tokio::test]
async fn an_issue_is_created_as_said() {
    let world = world().await;
    let made = answer(201, json!({ "id": "1", "key": "WEB-1" }));
    world.on("POST", &format!("{API}/issue"), made).await;
    let created = jira(&world)
        .create(&request(json!({
            "project": "web", "issue_kind": "Bug", "title": " Fix the roof ", "description": "It's *wet*", "assignee": "5b1",
            "labels": ["wet"], "due": "2027-01-31", "parent": "https://example.atlassian.net/browse/WEB-9", "fields": { "customfield_7": { "value": "Red" } },
        })))
        .await
        .unwrap();
    assert_eq!(created.url, "https://example.atlassian.net/browse/WEB-1");
    assert_eq!(created.issue.unwrap().row.title, "Old");
    let (_, _, body) = world.changes().await.remove(0);
    assert_eq!(
        body,
        json!({ "fields": {
            "project": { "key": "WEB" }, "issuetype": { "name": "Bug" }, "summary": "Fix the roof",
            "description": { "type": "doc", "version": 1, "content": [{ "type": "paragraph", "content": [
                { "type": "text", "text": "It's " }, { "type": "text", "text": "wet", "marks": [{ "type": "em" }] },
            ] }] },
            "assignee": { "accountId": "5b1" }, "labels": ["wet"], "duedate": "2027-01-31", "parent": { "key": "WEB-9" },
            "customfield_7": { "value": "Red" },
        } })
    );
}

#[tokio::test]
async fn a20_a_missing_field_comes_back_in_jiras_words() {
    let world = world().await;
    let said = json!({ "errorMessages": [], "errors": { "customfield_9": "Colour is required." } });
    world
        .on("POST", &format!("{API}/issue"), answer(400, said))
        .await;
    let create = json!({ "project": "WEB", "issue_kind": "10001", "title": "x" });
    let failure = jira(&world).create(&request(create)).await.unwrap_err();
    assert_eq!(
        failure.message,
        "Jira says: customfield_9: Colour is required."
    );
    assert_eq!(
        world.changes().await[0].2["fields"]["issuetype"],
        json!({ "id": "10001" })
    );
}

#[tokio::test]
async fn a26_a_change_is_sent_once_and_a_lost_answer_says_so() {
    let create = || request(json!({ "project": "WEB", "issue_kind": "Bug", "title": "x" }));
    for lost in [
        answer(503, json!({})),
        answer(201, json!({ "key": "WEB-1" })).set_delay(std::time::Duration::from_secs(3)),
        ResponseTemplate::new(200).set_body_raw("<html>", "text/html"),
        answer(201, json!({})),
    ] {
        let world = world().await;
        world.on("POST", &format!("{API}/issue"), lost).await;
        let failure = jira(&world).create(&create()).await.unwrap_err();
        assert_eq!(failure.code, codes::OUTCOME_UNKNOWN);
        assert_eq!(world.changes().await.len(), 1);
    }
    let world = world().await;
    let busy = answer(429, json!({})).insert_header("retry-after", "3");
    world.on("POST", &format!("{API}/issue"), busy).await;
    let failure = jira(&world).create(&create()).await.unwrap_err();
    assert_eq!(
        (failure.code, world.changes().await.len()),
        (codes::RATE_LIMITED, 1)
    );
    world.on("POST", &format!("{API}/issue"), no()).await;
    for _ in 0..2 {
        let failure = jira(&world).create(&create()).await.unwrap_err();
        assert_eq!(failure.code, codes::TOKEN_REFUSED);
    }
    assert_eq!(world.changes().await.len(), 2, "a refused token rests");
}

#[tokio::test]
async fn a21_a22_a_change_answers_what_was_there() {
    let world = world().await;
    world.on("PUT", &format!("{API}/issue/WEB-1"), done()).await;
    let update = json!({
        "issue": "WEB-1", "title": "New", "description": "New text", "assignee": null, "priority": "High", "due": "2027-01-31",
        "labels": ["dry"], "fields": { "customfield_7": null },
    });
    let changed = jira(&world)
        .update("WEB-1", &request(update))
        .await
        .unwrap();
    assert_eq!(
        Value::Object(changed.before),
        json!({
            "title": "Old", "description": "Old text", "assignee": { "id": "5b1", "name": "Ana" }, "priority": "Low", "due": null,
            "labels": ["wet"], "customfield_7": { "value": "Red" },
        })
    );
    let (_, _, body) = world.changes().await.remove(0);
    assert_eq!(
        body,
        json!({ "fields": {
            "summary": "New", "description": doc("New text"), "assignee": null, "priority": { "name": "High" }, "duedate": "2027-01-31",
            "labels": ["dry"], "customfield_7": null,
        } })
    );
    let some = json!({ "issue": "WEB-1", "add_labels": ["a"], "remove_labels": ["wet"] });
    let changed = jira(&world).update("WEB-1", &request(some)).await.unwrap();
    assert_eq!(changed.before["labels"], json!(["wet"]));
    let (_, _, body) = world.changes().await.remove(1);
    assert_eq!(
        body,
        json!({ "fields": {}, "update": { "labels": [{ "add": "a" }, { "remove": "wet" }] } })
    );
}

#[tokio::test]
async fn what_does_not_hold_is_refused_before_anything_is_asked() {
    let world = world().await;
    for wrong in [
        json!({}),
        json!({ "title": "" }),
        json!({ "title": "a\nb" }),
        json!({ "assignee": "ana@example.com" }),
        json!({ "due": "tomorrow" }),
        json!({ "labels": ["two words"] }),
        json!({ "labels": ["a"], "add_labels": ["b"] }),
        json!({ "description": "![x](https://example.org/x.png)" }),
        json!({ "fields": { "comment": [{ "add": { "body": "x" } }] } }),
        json!({ "fields": { "customfield_": 1 } }),
        json!({ "fields": { "summary": "x" } }),
    ] {
        let mut update = json!({ "issue": "WEB-1" });
        update
            .as_object_mut()
            .unwrap()
            .extend(wrong.as_object().unwrap().clone());
        let failure = jira(&world)
            .update("WEB-1", &request(update))
            .await
            .unwrap_err();
        assert_eq!(failure.code, codes::INVALID_REQUEST, "{wrong}");
    }
    assert!(world.asked().await.is_empty());
    // And one whose old value Jira doesn't show.
    let unseen = json!({ "issue": "WEB-1", "fields": { "customfield_8": 1 } });
    let failure = jira(&world)
        .update("WEB-1", &request(unseen))
        .await
        .unwrap_err();
    assert!(failure.message.contains("customfield_8"), "{failure}");
    assert!(world.changes().await.is_empty());
}

fn steps() -> Value {
    json!({ "transitions": [
        { "id": "21", "name": "Approve", "to": { "name": "Closed" }, "fields": {} },
        { "id": "31", "name": "Reject", "to": { "name": "Closed" }, "fields": {
            "resolution": { "name": "Resolution", "required": true, "allowedValues": [{ "name": "Won't do" }, { "name": "Duplicate" }] },
        } },
        { "id": "41", "name": "21", "to": { "name": "Odd" } },
    ] })
}

#[tokio::test]
async fn a23_an_issue_takes_the_step_that_is_meant() {
    let world = world().await;
    let at = format!("{API}/issue/WEB-1/transitions");
    world.at(&at, answer(200, steps())).await;
    world.on("POST", &at, done()).await;
    let go = async |more: Value| {
        let mut step = json!({ "issue": "WEB-1" });
        step.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        jira(&world).transition("WEB-1", &request(step)).await
    };
    let several = go(json!({ "to": "closed" })).await.unwrap_err();
    assert!(
        several
            .message
            .ends_with("There are: 21 \"Approve\" to \"Closed\", 31 \"Reject\" to \"Closed\""),
        "{several}"
    );
    let none = go(json!({ "to": "Done" })).await.unwrap_err();
    assert!(
        none.message
            .starts_with("the issue can't take such a step now"),
        "{none}"
    );
    let needs = go(json!({ "to": "reject" })).await.unwrap_err();
    assert_eq!(
        needs.message,
        "this step needs the field \"Resolution\" (resolution). It takes: \"Won't do\", \"Duplicate\""
    );
    assert!(world.changes().await.is_empty());

    let moved = go(json!({ "to": "21", "comment": "Shipped" }))
        .await
        .unwrap();
    assert_eq!(moved.before["status"], "To do");
    let rejected = go(json!({ "to": "Reject", "resolution": "Duplicate" }))
        .await
        .unwrap();
    assert_eq!(rejected.before["resolution"], "Won't do");
    let changes = world.changes().await;
    assert_eq!(
        changes[0].2,
        json!({ "transition": { "id": "21" }, "fields": {}, "update": { "comment": [{ "add": { "body": doc("Shipped") } }] } })
    );
    assert_eq!(
        changes[1].2,
        json!({ "transition": { "id": "31" }, "fields": { "resolution": { "name": "Duplicate" } } })
    );
}

#[tokio::test]
async fn a25_no_comment_goes_where_a_customer_could_read_it() {
    for kind in [
        json!("service_desk"),
        json!("customer_service"),
        json!("new"),
        json!(null),
    ] {
        let world = world_with(kind.clone()).await;
        let transitions = format!("{API}/issue/WEB-1/transitions");
        world.at(&transitions, answer(200, steps())).await;
        world.on("POST", &transitions, done()).await;
        world
            .at(
                &format!("{API}/issue/WEB-1/comment/5"),
                answer(200, json!({ "id": "5", "body": doc("x") })),
            )
            .await;
        let jira = jira(&world);
        let created = jira
            .comment("WEB-1", &request(json!({ "issue": "WEB-1", "text": "Hi" })))
            .await;
        let changed = jira
            .change_comment(
                "WEB-1",
                &request(json!({ "issue": "WEB-1", "comment": "5", "text": "Hi" })),
            )
            .await;
        let moved = jira
            .transition(
                "WEB-1",
                &request(json!({ "issue": "WEB-1", "to": "21", "comment": "Hi" })),
            )
            .await;
        for code in [
            created.unwrap_err().code,
            changed.unwrap_err().code,
            moved.unwrap_err().code,
        ] {
            assert_eq!(code, codes::REFUSED, "{kind}");
        }
        assert!(world.changes().await.is_empty(), "{kind}");
        // Moving it without a comment is fine.
        jira.transition("WEB-1", &request(json!({ "issue": "WEB-1", "to": "21" })))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a24_a_changed_comment_keeps_its_readers() {
    let world = world().await;
    let at = format!("{API}/issue/WEB-1/comment");
    let made = json!({ "id": "5", "body": doc("Hi"), "visibility": { "type": "role", "value": "Admins" } });
    world.on("POST", &at, answer(201, made)).await;
    let new = json!({ "issue": "WEB-1", "text": "Hi", "visible_to": { "kind": "role", "name": "Admins" } });
    let comment = jira(&world).comment("WEB-1", &request(new)).await.unwrap();
    assert_eq!(comment.visible_to.as_deref(), Some("role Admins"));

    let one = format!("{at}/5");
    world.on("PUT", &one, answer(200, json!({}))).await;
    let change = || request(json!({ "issue": "WEB-1", "comment": "5", "text": "New" }));
    for (now, sent) in [
        (
            json!({ "type": "role", "value": "Admins", "identifier": "10" }),
            json!({ "type": "role", "value": "Admins" }),
        ),
        (
            json!({ "type": "group", "value": "staff", "identifier": "g-1" }),
            json!({ "type": "group", "identifier": "g-1" }),
        ),
    ] {
        world
            .at(
                &one,
                answer(
                    200,
                    json!({ "id": "5", "body": doc("Old"), "visibility": now }),
                ),
            )
            .await;
        let changed = jira(&world)
            .change_comment("WEB-1", &change())
            .await
            .unwrap();
        assert_eq!(changed.before.text, "Old");
        let (_, _, body) = world.changes().await.pop().unwrap();
        assert_eq!(body, json!({ "body": doc("New"), "visibility": sent }));
    }
    let sent = world.changes().await.len();
    for unclear in [
        json!(null),
        json!({}),
        json!({ "type": "somebody", "value": "x" }),
    ] {
        world
            .at(
                &one,
                answer(
                    200,
                    json!({ "id": "5", "body": doc("Old"), "visibility": unclear }),
                ),
            )
            .await;
        let refused = jira(&world).change_comment("WEB-1", &change()).await;
        assert_eq!(refused.unwrap_err().code, codes::UNREADABLE);
    }
    assert_eq!(world.changes().await.len(), sent);
}

#[tokio::test]
async fn issues_go_into_a_sprint_and_the_answer_says_where_they_were() {
    let world = world().await;
    let sprint = |key: &str, sprint: Value| {
        (
            format!("{AGILE}/issue/{key}"),
            answer(200, json!({ "fields": { "sprint": sprint } })),
        )
    };
    for (place, reply) in [
        sprint("WEB-1", json!({ "id": 8, "name": "Sprint 8" })),
        sprint("WEB-2", json!(null)),
    ] {
        world.at(&place, reply).await;
    }
    world
        .on("POST", &format!("{AGILE}/sprint/9/issue"), done())
        .await;
    let add = |issues: Value| request(json!({ "sprint": 9, "issues": issues }));
    let changed = jira(&world)
        .add_to_sprint(&add(json!([
            "web-1",
            "https://example.atlassian.net/browse/WEB-2"
        ])))
        .await
        .unwrap();
    assert_eq!(
        changed.before["WEB-1"],
        Some(SprintBefore {
            id: 8,
            name: "Sprint 8".into()
        })
    );
    assert_eq!(changed.before["WEB-2"], None);
    assert_eq!(
        world.changes().await[0].2,
        json!({ "issues": ["WEB-1", "WEB-2"] })
    );
    for wrong in [
        json!([]),
        json!(vec!["WEB-1"; 21]),
        json!(["https://other.atlassian.net/browse/WEB-1"]),
    ] {
        assert_eq!(
            jira(&world)
                .add_to_sprint(&add(wrong))
                .await
                .unwrap_err()
                .code,
            codes::INVALID_REQUEST
        );
    }
    assert_eq!(world.changes().await.len(), 1);
}

#[tokio::test]
async fn what_jira_does_not_show_is_not_changed() {
    let world = world().await;
    // A resolution.
    let issue = json!({ "key": "WEB-1", "fields": { "status": { "name": "To do" } } });
    let at = format!("{API}/issue/WEB-1");
    world.at(&at, answer(200, issue)).await;
    let steps_at = format!("{at}/transitions");
    world.at(&steps_at, answer(200, steps())).await;
    world.on("POST", &steps_at, done()).await;
    let step = json!({ "issue": "WEB-1", "to": "Reject", "resolution": "Duplicate" });
    let refused = jira(&world).transition("WEB-1", &request(step)).await;
    assert!(refused.unwrap_err().message.contains("`resolution`"));
    // Which sprint.
    let sprint = json!({ "fields": { "sprint": { "name": "Sprint 8" } } });
    world
        .at(&format!("{AGILE}/issue/WEB-1"), answer(200, sprint))
        .await;
    let add = request(json!({ "sprint": 9, "issues": ["WEB-1"] }));
    let refused = jira(&world).add_to_sprint(&add).await.unwrap_err();
    assert_eq!(refused.code, codes::UNREADABLE);
    // A comment's text.
    let issue = json!({ "fields": { "project": { "projectTypeKey": "software" } } });
    world.at(&at, answer(200, issue)).await;
    let comment_at = format!("{at}/comment/5");
    for shown in [json!({ "id": "5" }), json!({ "id": "5", "body": null })] {
        world.at(&comment_at, answer(200, shown)).await;
        let change = request(json!({ "issue": "WEB-1", "comment": "5", "text": "New" }));
        let refused = jira(&world).change_comment("WEB-1", &change).await;
        assert_eq!(refused.unwrap_err().code, codes::UNREADABLE);
    }
    assert!(world.changes().await.is_empty());
}

/// A text field of the site's own: what comes back is what Jira takes, and what is lost with it is named first.
#[tokio::test]
async fn a_text_in_a_field_of_the_sites_own_can_be_put_back() {
    let (world, picture) = world_with_a_picture().await;
    let at = format!("{API}/issue/WEB-1");
    let with = |old: &Value| {
        let status = json!({ "name": "To do" });
        answer(
            200,
            json!({ "key": "WEB-1", "fields": { "customfield_8": old, "status": status } }),
        )
    };
    world.at(&at, with(&doc("It's *old* ![x](u)"))).await;
    let set = |loses: Value| {
        request(
            json!({ "issue": "WEB-1", "fields": { "customfield_8": doc("New") }, "loses": loses }),
        )
    };
    let changed = jira(&world).update("WEB-1", &set(json!([]))).await.unwrap();
    assert_eq!(changed.before["customfield_8"], doc("It's *old* ! [x](u)"));
    let sent = world.changes().await.len();

    world.at(&at, with(&picture)).await;
    let refused = jira(&world).update("WEB-1", &set(json!([]))).await;
    assert_eq!(refused.unwrap_err().code, codes::WOULD_LOSE);
    let steps_at = format!("{at}/transitions");
    world.at(&steps_at, answer(200, steps())).await;
    let mut step =
        json!({ "issue": "WEB-1", "to": "21", "fields": { "customfield_8": doc("New") } });
    let refused = jira(&world)
        .transition("WEB-1", &request(step.clone()))
        .await;
    assert_eq!(refused.unwrap_err().code, codes::WOULD_LOSE);
    assert_eq!(world.changes().await.len(), sent);

    let said = json!(["pictures and files", "mentions"]);
    jira(&world)
        .update("WEB-1", &set(said.clone()))
        .await
        .unwrap();
    world.on("POST", &steps_at, done()).await;
    step["loses"] = said;
    jira(&world)
        .transition("WEB-1", &request(step))
        .await
        .unwrap();
    assert_eq!(world.changes().await.len(), sent + 2);
}

/// WEB-1 with a picture and a mention in its description.
async fn world_with_a_picture() -> (World, Value) {
    let world = world().await;
    let old = json!({ "type": "doc", "version": 1, "content": [
        { "type": "mediaSingle", "content": [{ "type": "media", "attrs": { "type": "file", "id": "1" } }] },
        { "type": "paragraph", "content": [{ "type": "mention", "attrs": { "id": "5b1", "text": "@Ana" } }] },
    ] });
    let issue = json!({ "key": "WEB-1", "fields": { "description": old, "project": { "projectTypeKey": "software" } } });
    world
        .at(&format!("{API}/issue/WEB-1"), answer(200, issue))
        .await;
    world.on("PUT", &format!("{API}/issue/WEB-1"), done()).await;
    (world, old)
}

#[tokio::test]
async fn a_picture_in_a_description_is_not_lost_in_silence() {
    let (world, _) = world_with_a_picture().await;
    let replace =
        |loses: Value| request(json!({ "issue": "WEB-1", "description": "New", "loses": loses }));
    for said in [json!([]), json!(["mentions"])] {
        let failure = jira(&world)
            .update("WEB-1", &replace(said))
            .await
            .unwrap_err();
        assert_eq!(failure.code, codes::WOULD_LOSE);
        assert!(
            failure
                .message
                .ends_with(r#"["mentions","pictures and files"]"#),
            "{failure}"
        );
    }
    assert!(world.changes().await.is_empty());
    let said = json!(["pictures and files", "mentions"]);
    jira(&world).update("WEB-1", &replace(said)).await.unwrap();
    assert_eq!(
        world.changes().await[0].2["fields"]["description"],
        doc("New")
    );
}

#[tokio::test]
async fn adding_to_a_description_leaves_what_is_there() {
    let (world, old) = world_with_a_picture().await;
    let add = json!({ "issue": "WEB-1", "add_to_description": "More" });
    jira(&world).update("WEB-1", &request(add)).await.unwrap();
    let sent = &world.changes().await[0].2["fields"]["description"];
    assert_eq!(sent["content"][0], old["content"][0]);
    assert_eq!(sent["content"][1], old["content"][1]);
    assert_eq!(sent["content"][2], doc("More")["content"][0]);
    let both = json!({ "issue": "WEB-1", "description": "a", "add_to_description": "b" });
    let failure = jira(&world)
        .update("WEB-1", &request(both))
        .await
        .unwrap_err();
    assert_eq!(failure.code, codes::INVALID_REQUEST);
}

#[tokio::test]
async fn nor_is_one_in_a_comment() {
    let (world, old) = world_with_a_picture().await;
    let at = format!("{API}/issue/WEB-1/comment/5");
    world
        .at(&at, answer(200, json!({ "id": "5", "body": old })))
        .await;
    let change = json!({ "issue": "WEB-1", "comment": "5", "text": "New" });
    let failure = jira(&world)
        .change_comment("WEB-1", &request(change))
        .await
        .unwrap_err();
    assert_eq!(failure.code, codes::WOULD_LOSE);
    assert!(world.changes().await.is_empty());
}
