//! Which address a token goes to, and what happens when it isn't taken. By the numbers of the plan.
mod support;

use std::time::Duration;

use atlassian::connection::{Atlassian, Door, Get, Places, Timing};
use atlassian::error::{Res, codes};
use serde_json::{Value, json};
use support::{
    AT_GATEWAY, AT_SITE, CLOUD_ID, EMAIL, LOCKED, MARK, TENANT, World, answer, basic, no, person,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use wiremock::ResponseTemplate;

const ISSUE: &str = "/example.atlassian.net/rest/api/3/issue/WEB-1";

async fn check(world: &World) -> Result<Door, &'static str> {
    let site = world.live.site(None).unwrap();
    world
        .atlassian
        .check(&site)
        .await
        .map_err(|failure| failure.code)
}

async fn issue(world: &World) -> Res<Value> {
    let site = world.live.site(None).unwrap();
    let get = Get {
        path: &["rest", "api", "3", "issue", "WEB-1"],
        query: &[("fields", "summary,a&b")],
    };
    world.atlassian.get(&site, get).await
}

#[tokio::test]
async fn a4_a_token_without_scopes_stays_at_the_site() {
    let world = World::new().await;
    world.at(AT_SITE, person()).await;
    world
        .at(ISSUE, answer(200, json!({ "key": "WEB-1" })))
        .await;
    assert_eq!(check(&world).await, Ok(Door::Site));
    assert_eq!(issue(&world).await.unwrap()["key"], "WEB-1");
    let asked = world.asked().await;
    assert!(
        asked
            .iter()
            .all(|path| path.starts_with("/example.atlassian.net/rest/")),
        "{asked:?}"
    );
    let last = world.requests().await.pop().unwrap();
    assert_eq!(
        last.headers["authorization"],
        basic("token-made-up-1").as_str()
    );
    assert_eq!(last.url.query(), Some("fields=summary%2Ca%26b"));
}

#[tokio::test]
async fn a4_a_token_with_scopes_goes_to_the_gateway_after_a_clear_no() {
    let world = World::new().await;
    world.at(AT_SITE, no()).await;
    world.tenant().await;
    world.at(AT_GATEWAY, person()).await;
    assert_eq!(check(&world).await, Ok(Door::Gateway(CLOUD_ID.into())));
    assert_eq!(world.asked().await[..3], [AT_SITE, TENANT, AT_GATEWAY]);
    // The cloud id is asked for without the token.
    let tenant = &world.requests().await[1];
    assert!(!tenant.headers.contains_key("authorization"));
    // And from then on the site's own address isn't tried again.
    check(&world).await.unwrap();
    let asked = world.asked().await;
    assert_eq!(asked.iter().filter(|path| *path == AT_SITE).count(), 1);
}

#[tokio::test]
async fn a4_no_answer_is_no_no() {
    for silence in [
        answer(503, json!({})),
        person().set_delay(std::time::Duration::from_secs(3)),
    ] {
        let world = World::new().await;
        world.at(AT_SITE, silence).await;
        world.tenant().await;
        world.at(AT_GATEWAY, person()).await;
        assert_eq!(check(&world).await, Err(codes::UNREACHABLE));
        assert_eq!(
            world.asked().await,
            [AT_SITE],
            "the token went nowhere else"
        );
        world.at(AT_SITE, person()).await;
        assert_eq!(check(&world).await, Ok(Door::Site), "and it is tried again");
    }
}

#[tokio::test]
async fn a4_a_cloud_id_that_is_none_is_not_used() {
    let world = World::new().await;
    world.at(AT_SITE, no()).await;
    world
        .at(TENANT, answer(200, json!({ "cloudId": "../../evil" })))
        .await;
    assert_eq!(check(&world).await, Err(codes::UNREADABLE));
    assert_eq!(world.asked().await, [AT_SITE, TENANT]);
}

#[tokio::test]
async fn a5_a_token_nobody_takes_rests_until_there_is_another() {
    let world = World::new().await;
    world.at(AT_SITE, no()).await;
    world.tenant().await;
    world.at(AT_GATEWAY, no()).await;
    for _ in 0..4 {
        assert_eq!(check(&world).await, Err(codes::TOKEN_REFUSED));
        assert_eq!(issue(&world).await.unwrap_err().code, codes::TOKEN_REFUSED);
    }
    assert_eq!(world.asked().await.len(), 3, "each address once");
    world.vault.put("token-made-up-2");
    world.at(AT_SITE, person()).await;
    assert_eq!(check(&world).await, Ok(Door::Site), "A7");
}

#[tokio::test]
async fn a5_many_calls_at_once_try_a_token_once() {
    let world = World::new().await;
    world.at(AT_SITE, no()).await;
    world.tenant().await;
    world.at(AT_GATEWAY, no()).await;
    let calls = (0..10).map(|_| check(&world));
    let all = futures_util::future::join_all(calls).await;
    assert!(all.iter().all(|one| *one == Err(codes::TOKEN_REFUSED)));
    assert_eq!(world.asked().await.len(), 3);
}

#[tokio::test]
async fn a5_a_token_that_ends_later_rests_too() {
    let world = World::new().await;
    world.at(AT_SITE, person()).await;
    assert_eq!(check(&world).await, Ok(Door::Site));
    world.at(ISSUE, no()).await;
    let before = world.asked().await.len();
    for _ in 0..3 {
        assert_eq!(issue(&world).await.unwrap_err().code, codes::TOKEN_REFUSED);
    }
    assert_eq!(world.asked().await.len(), before + 1);
}

#[tokio::test]
async fn a5_a_locked_account_is_left_alone_for_a_while() {
    let captcha = "CAPTCHA_CHALLENGE; login-url=https://evil.example";
    for locked in [
        ResponseTemplate::new(403).insert_header("x-authentication-denied-reason", captcha),
        answer(200, json!([])).insert_header("x-seraph-loginreason", "AUTHENTICATION_DENIED"),
    ] {
        let world = World::new().await;
        world.at(AT_SITE, locked).await;
        world.tenant().await;
        for _ in 0..3 {
            assert_eq!(check(&world).await, Err(codes::ACCOUNT_LOCKED));
        }
        assert_eq!(world.asked().await, [AT_SITE]);
        // The person solved it, and the token is the same.
        tokio::time::sleep(LOCKED).await;
        assert_eq!(check(&world).await, Err(codes::ACCOUNT_LOCKED));
        assert_eq!(check(&world).await, Err(codes::ACCOUNT_LOCKED));
        assert_eq!(world.asked().await, [AT_SITE, AT_SITE], "one try");
        tokio::time::sleep(LOCKED).await;
        world.at(AT_SITE, person()).await;
        assert_eq!(check(&world).await, Ok(Door::Site));
    }
}

/// An answer that breaks off after its headers.
async fn broken_off(header: &str) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let start = format!("HTTP/1.1 200 OK\r\n{header}content-length: 100\r\n\r\n[");
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let _ = socket.read(&mut [0; 4096]).await;
            let _ = socket.write_all(start.as_bytes()).await;
        }
    });
    url.parse().unwrap()
}

#[tokio::test]
async fn a5_a_lock_said_in_a_header_holds_without_the_rest() {
    let world = World::new().await;
    let site = world.live.site(None).unwrap();
    let locked = "x-seraph-loginreason: AUTHENTICATION_DENIED\r\n";
    for (header, code) in [(locked, codes::ACCOUNT_LOCKED), ("", codes::UNREACHABLE)] {
        let timing = Timing {
            request: Duration::from_millis(700),
            locked: LOCKED,
        };
        let places = Places::standing_in(broken_off(header).await);
        let atlassian = Atlassian::new(world.vault.clone(), places, timing);
        assert_eq!(atlassian.check(&site).await.unwrap_err().code, code);
    }
}

#[tokio::test]
async fn a5_a_late_no_to_an_older_token_does_not_count() {
    let world = World::new().await;
    world.at(AT_SITE, person()).await;
    assert_eq!(check(&world).await, Ok(Door::Site));
    let late = no().set_delay(Duration::from_millis(400));
    world.at(ISSUE, late).await;
    world.at(AT_SITE, no()).await;
    world.tenant().await;
    world.at(AT_GATEWAY, no()).await;
    let newer = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        world.vault.put("token-made-up-2");
        assert_eq!(check(&world).await, Err(codes::TOKEN_REFUSED));
        world.asked().await.len()
    };
    let (older, asked) = tokio::join!(issue(&world), newer);
    assert_eq!(older.unwrap_err().code, codes::TOKEN_REFUSED);
    assert_eq!(check(&world).await, Err(codes::TOKEN_REFUSED));
    assert_eq!(
        world.asked().await.len(),
        asked,
        "the newer one still rests"
    );
}

#[tokio::test]
async fn a5_an_empty_list_for_a_bad_token_is_a_refusal() {
    let world = World::new().await;
    world.at(AT_SITE, person()).await;
    assert_eq!(check(&world).await, Ok(Door::Site));
    let nobody = answer(200, json!({ "issues": [], "isLast": true }))
        .insert_header("x-seraph-loginreason", "AUTHENTICATED_FAILED");
    world.at(ISSUE, nobody).await;
    let before = world.asked().await.len();
    for _ in 0..3 {
        let refused = issue(&world).await.unwrap_err();
        assert_eq!(refused.code, codes::TOKEN_REFUSED);
    }
    assert_eq!(world.asked().await.len(), before + 1, "and it rests");
}

#[tokio::test]
async fn a4_a_sites_words_about_scopes_do_not_end_the_search() {
    let world = World::new().await;
    let words = json!({ "message": "Unauthorized; scope does not match" });
    world.at(AT_SITE, answer(401, words)).await;
    world.tenant().await;
    world.at(AT_GATEWAY, person()).await;
    let found = check(&world).await;
    assert_eq!(found, Ok(Door::Gateway(CLOUD_ID.into())));
}

#[tokio::test]
async fn a6_a_missing_scope_is_said_and_ends_nothing() {
    let world = World::new().await;
    let missing = || {
        answer(
            401,
            json!({ "code": 401, "message": "Unauthorized; scope does not match" }),
        )
    };
    world.at(AT_SITE, no()).await;
    world.tenant().await;
    world.at(AT_GATEWAY, missing()).await;
    assert_eq!(
        check(&world).await,
        Ok(Door::Gateway(CLOUD_ID.into())),
        "it is let in"
    );
    let at_gateway = AT_GATEWAY.replace("myself", "issue/WEB-1");
    world.at(&at_gateway, missing()).await;
    assert_eq!(issue(&world).await.unwrap_err().code, codes::SCOPE_MISSING);
    world
        .at(&at_gateway, answer(200, json!({ "key": "WEB-1" })))
        .await;
    assert!(issue(&world).await.is_ok(), "the token doesn't rest");
}

#[tokio::test]
async fn a1_a_redirect_is_not_followed() {
    let world = World::new().await;
    let elsewhere = format!("{}/evil", world.server.uri());
    world
        .at(
            AT_SITE,
            ResponseTemplate::new(302).insert_header("location", elsewhere.as_str()),
        )
        .await;
    assert_eq!(check(&world).await, Err(codes::UNREADABLE));
    assert_eq!(world.asked().await, [AT_SITE]);
}

#[tokio::test]
async fn a12_a13_a27_a28_what_jira_says_comes_through_and_nothing_else() {
    let world = World::new().await;
    world.at(AT_SITE, person()).await;
    let page = || ResponseTemplate::new(200).set_body_raw("<html>Log in</html>", "text/html");
    for (reply, code, words) in [
        (
            answer(
                400,
                json!({ "errorMessages": [format!("{EMAIL}: no field x")], "errors": { "due": "is wrong" } }),
            ),
            codes::REFUSED,
            "Jira says: [email]: no field x due: is wrong",
        ),
        (
            answer(
                404,
                json!({ "errorMessages": ["Issue does not exist or you do not have permission to see it."] }),
            ),
            codes::NOT_FOUND,
            "Jira says: Issue does not exist or you do not have permission to see it.",
        ),
        (
            answer(403, json!("no")),
            codes::REFUSED,
            "Jira refused this (status 403)",
        ),
        (
            answer(429, json!({})).insert_header("retry-after", "7"),
            codes::RATE_LIMITED,
            "Atlassian had too many requests from this account: try again in 7 seconds",
        ),
        (
            page(),
            codes::UNREADABLE,
            "Atlassian answered with a page for a browser",
        ),
        (
            ResponseTemplate::new(200).set_body_raw("{", "application/json"),
            codes::UNREADABLE,
            "Atlassian's answer could not be read",
        ),
    ] {
        world.at(ISSUE, reply).await;
        let failure = issue(&world).await.unwrap_err();
        assert_eq!(failure.code, code, "{failure}");
        assert!(failure.message.starts_with(words), "{failure}");
    }
}

#[tokio::test]
async fn a30_status_shows_whether_a_site_works_and_nothing_private() {
    let world = World::new().await;
    world.at(AT_SITE, person()).await;
    let status = world.status().await;
    assert_eq!(
        status,
        json!({ "sites": [
        { "name": "example", "address": "example.atlassian.net", "works": true, "has_scopes": false },
    ] })
    );
    world.at(AT_SITE, no()).await;
    world.tenant().await;
    world.at(AT_GATEWAY, no()).await;
    let status = world.status().await;
    assert_eq!(status["sites"][0]["works"], false);
    assert_eq!(status["sites"][0]["error"]["code"], codes::TOKEN_REFUSED);
    let text = status.to_string();
    for private in [EMAIL, MARK, "ATLASSIAN_TOKEN", &basic("token-made-up-1")] {
        assert!(!text.contains(private), "{private} in {text}");
    }
}
