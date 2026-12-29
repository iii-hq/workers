//! Signing in to ChatGPT, for Codex: the ways the adapter has too, by its
//! names, and what the person is shown.

use serde_json::{Value, json};

use super::peer::PeerError;

/// In a browser on this computer: ChatGPT leads back to a port of Codex's.
const BROWSER: &str = "chat-gpt";
/// With a code, in any browser.
const CODE: &str = "chat-gpt-device-code";

/// The ways to sign in; the code needs a client that can show a link.
pub fn ways(shows_links: bool) -> Value {
    let way = |id: &str, name: &str, description: &str| json!({"methodId": id, "type": "agent", "name": name, "description": description});
    let mut ways = vec![way(BROWSER, "ChatGPT", "Use ChatGPT to authenticate")];
    if shows_links {
        ways.push(way(
            CODE,
            "ChatGPT (device code)",
            "Sign in to ChatGPT by opening a verification page and entering a one-time code",
        ));
    }
    json!(ways)
}

/// What an `account/read` that failed says of a stored ChatGPT login. Codex
/// asks first which workspace it is for.
#[derive(Debug, PartialEq)]
pub enum Unread {
    /// It doesn't work any more.
    Broken,
    /// Nobody could tell, as with no network: a turn will.
    Unknown,
}

/// `None` for any other error.
pub fn unread(error: &PeerError) -> Option<Unread> {
    let PeerError::Refused { message, .. } = error else {
        return None;
    };
    match message.as_str() {
        "workspace routing discovery unauthorized (401)"
        | "selected workspace missing from routing discovery"
        | "workspace routing requires a ChatGPT account id" => Some(Unread::Broken),
        "workspace routing discovery failed" | "workspace routing discovery timed out" => {
            Some(Unread::Unknown)
        }
        _ => None,
    }
}

/// What starts the way `method` in Codex.
pub fn start(method: &Value) -> Option<Value> {
    match method.as_str()? {
        BROWSER => Some(json!({"type": "chatgpt"})),
        CODE => Some(json!({"type": "chatgptDeviceCode"})),
        _ => None,
    }
}

/// The link Codex `begun` with, as a question of ACP's.
pub fn link(begun: &Value) -> Value {
    let (url, message) = match begun["userCode"].as_str() {
        Some(code) => (
            &begun["verificationUrl"],
            format!("Sign in to ChatGPT and enter this code: {code}"),
        ),
        None => (
            &begun["authUrl"],
            "Sign in to ChatGPT in a browser on the computer Codex runs on.".to_string(),
        ),
    };
    json!({"mode": "url", "url": url, "message": message, "elicitationId": begun["loginId"]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_way_offered_can_be_started() {
        for (shows_links, count) in [(false, 1), (true, 2)] {
            let ways = ways(shows_links);
            let ways = ways.as_array().unwrap();
            assert_eq!(ways.len(), count);
            assert!(ways.iter().all(|way| start(&way["methodId"]).is_some()));
        }
        assert_eq!(start(&json!("api-key")), None);
    }

    #[test]
    fn a_broken_login_is_told_from_one_nobody_could_ask_about() {
        let refused = |message: &str| {
            let message = message.to_string();
            unread(&PeerError::Refused {
                code: -32603,
                message,
                data: None,
            })
        };
        let broken = refused("workspace routing discovery unauthorized (401)");
        assert_eq!(broken, Some(Unread::Broken));
        let offline = refused("workspace routing discovery timed out");
        assert_eq!(offline, Some(Unread::Unknown));
        assert_eq!(refused("something else"), None);
    }

    #[test]
    fn a_link_says_what_to_do_there() {
        let by_code = link(
            &json!({"type": "chatgptDeviceCode", "loginId": "l", "userCode": "ABCD-1234",
            "verificationUrl": "https://auth.example/device"}),
        );
        assert_eq!(by_code["url"], "https://auth.example/device");
        assert!(by_code["message"].as_str().unwrap().contains("ABCD-1234"));
        let browser =
            link(&json!({"type": "chatgpt", "loginId": "l", "authUrl": "https://auth.example/go"}));
        assert_eq!(browser["url"], "https://auth.example/go");
        let message = browser["message"].as_str().unwrap();
        assert!(message.contains("the computer Codex runs on"));
    }
}
