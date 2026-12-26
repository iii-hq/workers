use serde_json::{Value, json};

use super::super::line::LINE;
use super::super::look::{Channel, Facts, Kind, Message, Person, Team};
use super::*;
use crate::clients::slack::{Route, TokenKind};
use crate::functions::chat::POST_ID;

fn person(name: &str) -> Person {
    Person {
        name: name.into(),
        team: Some("T1".into()),
        ..Person::default()
    }
}

/// A channel, two people and a message, as Slack told them.
fn facts() -> Facts {
    Facts {
        sender: Some(TokenKind::User),
        team: Some(Team {
            id: "T1".into(),
            name: "Acme".into(),
            user: "ada".into(),
            enterprise: None,
        }),
        channel: Some(Channel {
            kind: Kind::Public,
            name: "general".into(),
            outside: false,
        }),
        people: [
            ("U1".to_string(), person("Ben")),
            ("U2".to_string(), person("Zoë")),
        ]
        .into(),
        message: Some(Message {
            by: Some("U1".into()),
            text: "Shall we meet?".into(),
            ..Message::default()
        }),
    }
}

fn say(facts: &Facts, line: impl Fn(&Say) -> Line) -> Option<String> {
    [false, true].into_iter().find_map(|brief| {
        let say = Say {
            facts,
            route: &Route::default(),
            brief,
            lacks: false,
        };
        Line::default().own("Slack: ").and(line(&say)).fit()
    })
}

fn post(facts: &Facts, call: Value) -> String {
    let req: PostMessageReq = serde_json::from_value(call).unwrap();
    assert_eq!(req.refused(), None);
    say(facts, |say| req.line(POST_ID, say)).unwrap()
}

#[test]
fn a_message_says_where_it_goes_and_what_it_says() {
    assert_eq!(
        post(
            &facts(),
            json!({ "channel": "C1", "text": "See you at eight" })
        ),
        r#"Slack: send a message to the channel "general", in the workspace "Acme", as "ada": "See you at eight""#
    );
    assert_eq!(
        post(
            &facts(),
            json!({ "channel": "C1", "markdown_text": "**Hi**" })
        ),
        r#"Slack: send a message to the channel "general", in the workspace "Acme", as "ada": "**Hi**""#
    );
    let mut direct = facts();
    direct.channel.as_mut().unwrap().kind = Kind::Direct("U2".into());
    let line = post(&direct, json!({ "channel": "D1", "text": "Hi" }));
    assert!(line.contains(r#"to "Zoë" directly"#), "{line}");
    let mut shared = facts();
    shared.channel = Some(Channel {
        kind: Kind::Private,
        name: "deal".into(),
        outside: true,
    });
    let line = post(&shared, json!({ "channel": "C1", "text": "Hi" }));
    let place = r#"the private channel "deal" (shared with another organisation)"#;
    assert!(line.contains(place), "{line}");
}

#[test]
fn an_answer_says_what_it_answers() {
    let call = json!({ "channel": "C1", "text": "Yes", "thread_ts": "1.2" });
    assert_eq!(
        post(&facts(), call.clone()),
        r#"Slack: answer the message "Shall we meet?" by "Ben" in the channel "general", in the workspace "Acme", as "ada": "Yes""#
    );
    let mut shown = call.clone();
    shown["reply_broadcast"] = json!(true);
    let line = post(&facts(), shown);
    assert!(line.contains(", shown outside the thread too,"), "{line}");
    let mut by_app = facts();
    by_app.message = Some(Message {
        app: Some("Ada".into()),
        by: Some("U1".into()),
        ..Message::default()
    });
    let line = post(&by_app, call);
    let app = r#"answer a message without text by "Ben" through the app "Ada" in"#;
    assert!(line.contains(app), "{line}");
    by_app.message.as_mut().unwrap().by = None;
    let call = json!({ "channel": "C1", "text": "Yes", "thread_ts": "1.2" });
    let line = post(&by_app, call);
    assert!(line.contains(r#"text by the app "Ada" in"#), "{line}");
}

#[test]
fn a_name_that_was_not_read_is_said_and_the_id_stands_for_it() {
    let line = post(
        &Facts::default(),
        json!({ "channel": "C1", "text": "Yes <@U7>", "thread_ts": "1.2" }),
    );
    for said in [
        "answer a message (which couldn't be read) in the conversation C1 (whose name couldn't be read)",
        "in the workspace configured as \"default\" (its name couldn't be read), as whom couldn't be read",
    ] {
        assert!(line.contains(said), "{line}");
    }
    let mut direct = facts();
    direct.channel.as_mut().unwrap().kind = Kind::Direct("U7".into());
    let line = post(&direct, json!({ "channel": "D1", "text": "Hi" }));
    let who = "to U7 (whose name couldn't be read) directly";
    assert!(line.contains(who), "{line}");
}

/// The line of a call of which Slack said nothing in time.
pub fn unread_line<T: Asks>(id: &str, call: Value) -> Option<String> {
    let req: T = serde_json::from_value(call).unwrap();
    assert_eq!(req.refused(), None);
    let route = Route {
        workspace: Some("w".repeat(64)),
        use_user_token: false,
    };
    let say = Say {
        facts: &Facts::default(),
        route: &route,
        brief: true,
        lacks: true,
    };
    Line::default().own("Slack: ").and(req.line(id, &say)).fit()
}

/// A slow Slack is no reason to refuse: with ids alone every call has a line.
#[test]
fn a_call_with_nothing_but_ids_has_a_line() {
    let text = format!("{}<!channel> <@U0123456789>", "word ".repeat(1_900));
    let call = json!({ "channel": "C0123456789", "text": text, "thread_ts": "1.2",
        "reply_broadcast": true });
    let line = unread_line::<PostMessageReq>(POST_ID, call).unwrap();
    for said in [
        "a message (not read) in C0123456789, and to the channel, in",
        "(not read), sender and names not read",
        ", telling @channel, U0123456789: \"word",
    ] {
        assert!(line.contains(said), "{line}");
    }
    let call = json!({ "channel": "C0123456789", "timestamp": "1.2", "name": "n".repeat(60) });
    let line = unread_line::<ReactionReq>(reactions::REMOVE_ID, call).unwrap();
    assert!(line.contains(&"n".repeat(60)), "{line}");
}

#[test]
fn what_is_unusual_about_a_person_is_said() {
    let mut facts = facts();
    facts.channel.as_mut().unwrap().kind = Kind::Direct("U1".into());
    facts.people.insert(
        "U1".into(),
        Person {
            name: "ben".into(),
            full: Some("Ben Okri".into()),
            team: Some("T9".into()),
            guest: true,
            gone: true,
            ..Person::default()
        },
    );
    let line = post(&facts, json!({ "channel": "D1", "text": "Hi" }));
    let who = r#""ben" ("Ben Okri", a guest, of another organisation, deactivated) directly"#;
    assert!(line.contains(who), "{line}");
    // Another workspace of the same company is none.
    facts.team.as_mut().unwrap().enterprise = Some("E1".into());
    facts.people.get_mut("U1").unwrap().enterprise = Some("E1".into());
    let line = post(&facts, json!({ "channel": "D1", "text": "Hi" }));
    assert!(!line.contains("another organisation"), "{line}");
}

#[test]
fn whom_it_tells_stands_before_the_text() {
    let long = "word ".repeat(400);
    let text = format!("{long}<!channel> <@U1> <@U2> <!subteam^S1>");
    let line = post(&facts(), json!({ "channel": "C1", "text": text }));
    let told = r#", telling @channel, "Ben", "Zoë", the user group S1: "word word"#;
    assert!(line.contains(told), "{line}");
    assert!(line.ends_with("characters: open the whole call)"), "{line}");
    assert!(line.chars().count() <= LINE, "{line}");
    let line = |more: Value| {
        let mut call = json!({ "channel": "C1", "text": "Hi @here" });
        call.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        post(&facts(), call)
    };
    assert!(!line(json!({})).contains("telling"));
    let told = ", telling @here, and every group it names with an @:";
    for links in [json!({ "link_names": true }), json!({ "parse": "full" })] {
        assert!(line(links).contains(told));
    }
}

#[test]
fn what_slack_shows_in_place_of_the_text_is_what_the_line_shows() {
    let blocks =
        json!([{ "type": "section", "text": { "type": "mrkdwn", "text": "Pay <@U1> now" } }]);
    let line = post(
        &facts(),
        json!({ "channel": "C1", "text": "All fine", "blocks": blocks, "attachments": [{ "title": "More" }] }),
    );
    let said = r#"telling "Ben": in blocks (open the whole call) "Pay <@U1> now", in attachments (open the whole call) "More", announced as "All fine""#;
    assert!(line.ends_with(said), "{line}");
    let line = post(
        &facts(),
        json!({ "channel": "C1", "text": "Hi", "blocks": [], "username": "The \"boss\"",
            "icon_emoji": ":tada:", "metadata": { "event_type": "x", "event_payload": {} } }),
    );
    let said =
        r#", under the name "The \"boss\"", with a picture of its own, with data for apps: "Hi""#;
    assert!(line.ends_with(said), "{line}");
}

#[test]
fn what_nobody_could_say_yes_to_is_refused() {
    for (call, why) in [
        (json!({ "channel": "general", "text": "Hi" }), NO_ID),
        (json!({ "channel": "#general", "text": "Hi" }), NO_ID),
        (
            json!({ "channel": "C1", "text": "Hi", "thread_ts": "x" }),
            NO_TS,
        ),
        (json!({ "channel": "U1", "text": "Hi" }), NO_PERSON),
        (json!({ "channel": "W1", "text": "Hi" }), NO_PERSON),
        (
            json!({ "channel": "C1" }),
            "There is nothing in the message.",
        ),
        (
            json!({ "channel": "C1", "text": " " }),
            "There is nothing in the message.",
        ),
        (
            json!({ "channel": "C1", "text": "Hi", "blocks": "nonsense" }),
            "Its blocks or attachments can't be read.",
        ),
        (
            json!({ "channel": "C1", "text": "Hi", "as_user": true }),
            "With as_user nobody can say who sends it: leave it out, and choose the token with use_user_token.",
        ),
        (
            json!({ "channel": "C1", "text": "Hi", "markdown_text": "Ho" }),
            "Slack takes markdown_text only without text and blocks.",
        ),
    ] {
        let req: PostMessageReq = serde_json::from_value(call).unwrap();
        assert_eq!(req.refused(), Some(why));
    }
}

#[test]
fn names_as_long_as_slack_allows_fit_or_nothing_is_shown() {
    let mut facts = facts();
    facts.team.as_mut().unwrap().name = "w".repeat(80);
    for long in 1..=300 {
        facts.channel.as_mut().unwrap().name = "c".repeat(long);
        let req: PostMessageReq =
            serde_json::from_value(json!({ "channel": "C1", "text": "x".repeat(900) })).unwrap();
        let Some(line) = say(&facts, |say| req.line(POST_ID, say)) else {
            assert!(long > 80, "{long}");
            continue;
        };
        assert!(line.chars().count() <= LINE, "{line}");
        assert!(
            line.contains(&format!("\"{}\"", "c".repeat(long))),
            "{line}"
        );
        assert!(
            line.contains("(900 characters: open the whole call)"),
            "{line}"
        );
    }
}

#[test]
fn a_reaction_says_which_message_it_is_about() {
    let req: ReactionReq =
        serde_json::from_value(json!({ "channel": "C1", "timestamp": "1.2", "name": "tada" }))
            .unwrap();
    assert_eq!(req.refused(), None);
    let line = |id: &str| say(&facts(), |say| req.line(id, say)).unwrap();
    let on = r#"the message "Shall we meet?" by "Ben" in the channel "general", in the workspace "Acme", as "ada""#;
    assert_eq!(
        line(reactions::ADD_ID),
        format!(r#"Slack: put the reaction "tada" on {on}"#)
    );
    assert_eq!(
        line(reactions::REMOVE_ID),
        format!(r#"Slack: take the reaction "tada" off {on}"#)
    );
}

/// Everybody at once is never counted, however little room there is.
#[test]
fn whoever_tells_everybody_says_so_in_every_line() {
    let mut facts = facts();
    facts.team.as_mut().unwrap().name = "Acme Holding Europe".into();
    facts.team.as_mut().unwrap().user = "ada.lovelace".into();
    let text = |told: &str| format!("{} {told}", "Please read this now. ".repeat(17));
    for (told, all) in [
        ("<!channel> <@U1>", vec!["@channel"]),
        ("<!channel> <@U1> <@U2>", vec!["@channel"]),
        ("<!here> <!channel>", vec!["@here", "@channel"]),
        ("<@U1> <@U2> <!everyone|x>", vec!["@everyone"]),
    ] {
        for long in 1..=80 {
            facts.channel.as_mut().unwrap().name = "c".repeat(long);
            let line = post(&facts, json!({ "channel": "C1", "text": text(told) }));
            for all in &all {
                assert!(line.contains(all), "{long} {told}: {line}");
            }
        }
    }
}

#[test]
fn people_nobody_looked_for_are_only_counted() {
    let mut facts = facts();
    let ids: Vec<String> = (10..22).map(|n| format!("U{n}")).collect();
    for id in &ids {
        facts.people.insert(id.clone(), person(&id[1..]));
    }
    let text = ids.iter().map(|id| format!("<@{id}>"));
    let text = text.collect::<Vec<_>>().join(" ");
    let line = post(&facts, json!({ "channel": "C1", "text": text }));
    assert!(line.contains(r#", telling "10", "11","#), "{line}");
    assert!(line.contains(r#""17" and 4 more: "#), "{line}");
    assert!(!line.contains("read"), "{line}");
}

/// Two workspaces are told apart, whatever else a line holds.
#[test]
fn a_workspace_keeps_its_name() {
    let mut facts = facts();
    let name = "Acme Holding Europe and Asia, Sales";
    facts.team.as_mut().unwrap().name = name.into();
    for long in 1..=80 {
        facts.channel.as_mut().unwrap().name = "c".repeat(long);
        let call = json!({ "channel": "C1", "text": "word ".repeat(300) });
        assert!(post(&facts, call).contains(name), "{long}");
    }
}

#[test]
fn metadata_is_data_for_apps_or_refused() {
    let refused = |metadata: Value| {
        let call = json!({ "channel": "C1", "text": "Hi", "metadata": metadata });
        let req: PostMessageReq = serde_json::from_value(call).unwrap();
        req.refused()
    };
    let event = json!({ "event_type": "x", "event_payload": { "id": 1 } });
    assert_eq!(refused(event.clone()), None);
    assert_eq!(refused(Value::Null), None);
    let mut more = event.clone();
    more["entities"] = json!([{ "url": "https://example.com" }]);
    for bad in [
        more,
        json!(event.to_string()),
        json!({ "entities": [] }),
        json!({ "event_type": "x" }),
        json!({ "event_type": 1, "event_payload": {} }),
        json!({ "event_type": "x", "event_payload": "y" }),
        json!({}),
        json!([event]),
    ] {
        assert!(refused(bad.clone()).is_some(), "{bad}");
    }
}

/// What a gate shows of a line has to have room for the way out as well.
#[test]
fn every_refusal_is_read_whole() {
    let whole = |id: &str, why: &str| {
        let line = format!("Slack: {id}. {why} It is refused, whatever you answer.");
        assert!(line.chars().count() <= LINE, "{line}");
    };
    for why in [NO_ID, NO_PERSON, NO_TS] {
        whole(POST_ID, why);
    }
    for (id, shorter) in [
        (POST_ID, PostMessageReq::SHORTER),
        (reactions::REMOVE_ID, ReactionReq::SHORTER),
    ] {
        let why = format!("Its line is 100 characters too long for a person to read. {shorter}");
        whole(id, &why);
    }
}
