//! `tailscale::devices::*` and the admin API's credentials, against a stand-in API.

mod stand_in;

use serde_json::json;
use std::time::Duration;

use stand_in::{hook_token, world};
use tailscale::api::Api;
use tailscale::functions::devices::{
    self, AuthorizeInput, ChangeOutput, DeviceInput, IpInput, KeyExpiryInput, ListInput,
    RenameInput, RoutesInput, TagsInput,
};
use wiremock::matchers::{body_json, body_string_contains, header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

/// Every write that reads the device back, by the path it POSTs to under `/device/nHub`.
const READ_BACK_WRITES: [&str; 6] = ["/authorized", "/expire", "/name", "/tags", "/key", "/ip"];

async fn write(api: &Api, rest: &str) -> Result<ChangeOutput, String> {
    let device = || "nHub".to_string();
    match rest {
        "/authorized" => {
            devices::authorize(
                api,
                AuthorizeInput {
                    device: device(),
                    authorized: true,
                },
            )
            .await
        }
        "/expire" => devices::expire(api, DeviceInput { device: device() }).await,
        "/name" => {
            devices::rename(
                api,
                RenameInput {
                    device: device(),
                    name: "hub2".into(),
                },
            )
            .await
        }
        "/tags" => {
            devices::tags_set(
                api,
                TagsInput {
                    device: device(),
                    tags: vec!["tag:hub".into()],
                },
            )
            .await
        }
        "/key" => {
            devices::key_expiry_set(
                api,
                KeyExpiryInput {
                    device: device(),
                    disabled: true,
                },
            )
            .await
        }
        "/ip" => {
            devices::ip_set(
                api,
                IpInput {
                    device: device(),
                    ipv4: "100.64.0.9".into(),
                },
            )
            .await
        }
        other => panic!("no write posts to {other}"),
    }
}

/// Mounts a POST that succeeds and a read back that answers `read_back`.
async fn mount_write(server: &wiremock::MockServer, rest: &str, read_back: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path(format!("/api/v2/device/nHub{rest}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/device/nHub"))
        .respond_with(read_back)
        .expect(1)
        .mount(server)
        .await;
}

fn device_json() -> serde_json::Value {
    json!({
        "id": "92960230385",
        "nodeId": "nAbC123CNTRL",
        "name": "hub.example.ts.net",
        "hostname": "hub",
        "addresses": ["100.64.0.1", "fd7a:115c:a1e0::1"],
        "user": "person@example.com",
        "os": "linux",
        "clientVersion": "1.102.0",
        "tags": ["tag:hub"],
        "authorized": true,
        "isExternal": false,
        "connectedToControl": true,
        "lastSeen": "2026-12-08T10:00:00Z",
        "created": "2026-01-01T00:00:00Z",
        "expires": "0001-01-01T00:00:00Z",
        "keyExpiryDisabled": true,
        "nodeKey": "nodekey:abc",
        "machineKey": "mkey:abc",
        "advertisedRoutes": ["0.0.0.0/0", "::/0"],
        "enabledRoutes": ["0.0.0.0/0", "::/0"],
    })
}

#[tokio::test]
async fn devices_list_uses_the_token_from_auth_get_token() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("GET"))
        .and(path("/api/v2/tailnet/-/devices"))
        .and(query_param("fields", "all"))
        .and(header("authorization", "Bearer hook-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "devices": [device_json(), {"nodeId": "nOff", "name": "tv", "connectedToControl": false, "tags": []}]
        })))
        .expect(1)
        .mount(&w.server)
        .await;

    let all = devices::list(&w.api, ListInput::default()).await.unwrap();
    assert_eq!(all.devices.len(), 2);
    let hub = &all.devices[0];
    assert_eq!(hub.id, "nAbC123CNTRL");
    assert_eq!(hub.connected, Some(true));
    assert!(hub.exit_node_enabled && hub.offers_exit_node);
    assert_eq!(hub.expires, None, "a disabled expiry has no date");
    let shown = serde_json::to_string(&all).unwrap();
    assert!(!shown.contains("nodekey:") && !shown.contains("mkey:"));

    // The token is kept: the filtered call below asks the hook no second time.
    w.server.reset().await;
    Mock::given(method("GET"))
        .and(path("/api/v2/tailnet/-/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "devices": [device_json(), {"nodeId": "nOff", "connectedToControl": false}]
        })))
        .mount(&w.server)
        .await;
    let online = devices::list(
        &w.api,
        ListInput {
            online_only: true,
            tag: Some("tag:hub".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(online.devices.len(), 1);
    let hook_calls = w
        .engine
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(f, _)| f == "auth::get_token")
        .count();
    assert_eq!(hook_calls, 1);
}

#[tokio::test]
async fn without_the_hook_an_oauth_client_by_reference_is_used() {
    let w = world(None, |api| {
        api.oauth_client_id = "kClient".into();
        api.oauth_client_secret = "secret://TS_OAUTH_SECRET".into();
    })
    .await;
    w.engine.lock().unwrap().secrets.insert(
        "TS_OAUTH_SECRET".into(),
        (
            "tskey-client-kClient-SECRET".into(),
            vec!["tailscale".into()],
        ),
    );
    Mock::given(method("POST"))
        .and(path("/api/v2/oauth/token"))
        .and(body_string_contains("grant_type=client_credentials"))
        .and(body_string_contains("client_id=kClient"))
        .and(body_string_contains(
            "client_secret=tskey-client-kClient-SECRET",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "minted", "token_type": "Bearer", "expires_in": 3600
        })))
        .expect(1)
        .mount(&w.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/device/nAbC123CNTRL"))
        .and(header("authorization", "Bearer minted"))
        .respond_with(ResponseTemplate::new(200).set_body_json(device_json()))
        .mount(&w.server)
        .await;

    let device = devices::get(
        &w.api,
        DeviceInput {
            device: "nAbC123CNTRL".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(device.hostname, "hub");
}

#[tokio::test]
async fn a_refused_token_is_renewed_once() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("GET"))
        .and(path("/api/v2/device/nX"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({"message": "token expired"})))
        .expect(2)
        .mount(&w.server)
        .await;
    let error = devices::get(
        &w.api,
        DeviceInput {
            device: "nX".into(),
        },
    )
    .await
    .unwrap_err();
    assert!(error.starts_with("unauthorized:"), "{error}");
    let hook_calls = w
        .engine
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(f, _)| f == "auth::get_token")
        .count();
    assert_eq!(hook_calls, 2, "asked again after the refusal, then gave up");
}

#[tokio::test]
async fn no_credential_says_what_to_set() {
    let w = world(None, |_| {}).await;
    let error = devices::list(&w.api, ListInput::default())
        .await
        .unwrap_err();
    assert!(error.starts_with("no_credentials:"), "{error}");
    assert!(
        error.contains("no worker serves auth::get_token"),
        "{error}"
    );
    let asked = w
        .engine
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|(f, _)| f == "auth::get_token");
    assert!(!asked, "a hook nobody serves is not called");
}

#[tokio::test]
async fn a_bad_device_id_is_refused_before_anything_is_sent() {
    let w = world(hook_token(), |_| {}).await;
    let error = devices::get(
        &w.api,
        DeviceInput {
            device: "../../oauth/token".into(),
        },
    )
    .await
    .unwrap_err();
    assert!(error.starts_with("invalid_request:"), "{error}");
    assert!(w.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn routes_set_reports_whether_it_is_still_an_exit_node() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/device/nHub/routes"))
        .and(body_json(json!({"routes": ["10.0.0.0/24"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "advertisedRoutes": ["10.0.0.0/24", "0.0.0.0/0", "::/0"],
            "enabledRoutes": ["10.0.0.0/24"],
        })))
        .expect(1)
        .mount(&w.server)
        .await;
    let routes = devices::routes_set(
        &w.api,
        RoutesInput {
            device: "nHub".into(),
            routes: vec!["10.0.0.0/24".into()],
        },
    )
    .await
    .unwrap();
    assert!(!routes.exit_node_enabled);
}

#[tokio::test]
async fn tags_must_be_tags() {
    let w = world(hook_token(), |_| {}).await;
    let error = devices::tags_set(
        &w.api,
        TagsInput {
            device: "nHub".into(),
            tags: vec!["server".into()],
        },
    )
    .await
    .unwrap_err();
    assert!(error.starts_with("invalid_request:"), "{error}");
    assert!(w.server.received_requests().await.unwrap().is_empty());
}

#[test]
fn a_credential_value_in_the_settings_is_refused() {
    let mut config = tailscale::config::WorkerConfig::default();
    config.api.oauth_client_id = "kClient".into();
    config.api.oauth_client_secret = "tskey-client-kClient-SECRET".into();
    let error = config.validate().unwrap_err();
    assert!(error.contains("never the value"), "{error}");
    let mut config = tailscale::config::WorkerConfig::default();
    config.api.base_url = "http://api.example.com".into();
    assert!(config.validate().is_err(), "plain HTTP only to loopback");
    // The token and the OAuth client secret go to base_url: only Tailscale's own origin.
    config.api.base_url = "https://api.evil.example".into();
    assert!(config.validate().is_err());
    config.api.base_url = "https://api.tailscale.com:8443".into();
    assert!(config.validate().is_err());
    config.api.base_url = "https://api.tailscale.com".into();
    assert!(config.validate().is_ok());
}

#[tokio::test]
async fn a_success_that_is_not_json_is_an_error_not_an_empty_tailnet() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("GET"))
        .and(path("/api/v2/tailnet/-/devices"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("{", "application/json"))
        .mount(&w.server)
        .await;
    let error = devices::list(&w.api, ListInput::default())
        .await
        .unwrap_err();
    assert!(error.starts_with("api_error:"), "{error}");
}

#[tokio::test]
async fn an_approved_route_the_device_does_not_advertise_is_no_exit_node() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("GET"))
        .and(path("/api/v2/device/nHub/routes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "advertisedRoutes": [], "enabledRoutes": ["0.0.0.0/0", "::/0"],
        })))
        .mount(&w.server)
        .await;
    let routes = devices::routes_list(
        &w.api,
        DeviceInput {
            device: "nHub".into(),
        },
    )
    .await
    .unwrap();
    assert!(!routes.exit_node_enabled);
    assert_eq!(routes.enabled_routes.len(), 2, "approvals stay visible");
}

#[test]
fn settings_that_cannot_form_an_api_path_are_refused() {
    let mut config = tailscale::config::WorkerConfig::default();
    for bad in [".", "..", "a/b", " corp.example ", ""] {
        config.api.tailnet = bad.into();
        assert!(config.validate().is_err(), "tailnet {bad:?}");
    }
    config.api.tailnet = "example.com".into();
    config.validate().unwrap();
    config.api.tailnet = "-".into();
    config.api.base_url = "https://api.tailscale.com/ ".into();
    assert!(config.validate().is_err(), "a padded base_url");
}

#[test]
fn each_forbidden_part_of_the_api_origin_is_refused_on_its_own() {
    let mut config = tailscale::config::WorkerConfig::default();
    for bad in [
        "https://user:pass@api.tailscale.com",
        "https://api.tailscale.com/api",
        "https://api.tailscale.com?x=1",
        "https://api.tailscale.com#frag",
    ] {
        config.api.base_url = bad.into();
        assert!(config.validate().is_err(), "{bad}");
    }
    config.api.base_url = "https://api.tailscale.com".into();
    config.validate().unwrap();
}

#[tokio::test]
async fn a_write_answers_the_device_it_read_back() {
    let w = world(hook_token(), |_| {}).await;
    for rest in READ_BACK_WRITES {
        mount_write(
            &w.server,
            rest,
            ResponseTemplate::new(200).set_body_json(device_json()),
        )
        .await;
        let answer = write(&w.api, rest).await.unwrap();
        assert!(answer.applied, "{rest}");
        assert_eq!(answer.refreshed.unwrap().hostname, "hub", "{rest}");
        assert_eq!(answer.refresh_error, None, "{rest}");
        w.server.verify().await;
        w.server.reset().await;
    }
}

#[tokio::test]
async fn a_write_whose_read_back_fails_has_still_applied() {
    let w = world(hook_token(), |_| {}).await;
    for rest in READ_BACK_WRITES {
        mount_write(
            &w.server,
            rest,
            ResponseTemplate::new(503).set_body_json(json!({"message": "try later"})),
        )
        .await;
        let answer = write(&w.api, rest).await.unwrap();
        assert!(answer.applied, "{rest}");
        assert!(answer.refreshed.is_none(), "{rest}");
        let why = answer.refresh_error.unwrap();
        assert!(why.starts_with("unavailable:"), "{rest}: {why}");
        assert!(why.contains("try later"), "{rest}: {why}");
        w.server.verify().await;
        w.server.reset().await;
    }
}

#[tokio::test]
async fn a_write_whose_read_back_times_out_has_still_applied() {
    let w = world(hook_token(), |api| api.timeout_ms = 200).await;
    for rest in READ_BACK_WRITES {
        mount_write(
            &w.server,
            rest,
            ResponseTemplate::new(200)
                .set_body_json(device_json())
                .set_delay(Duration::from_secs(5)),
        )
        .await;
        let answer = write(&w.api, rest).await.unwrap();
        assert!(answer.applied, "{rest}");
        assert!(answer.refreshed.is_none(), "{rest}");
        let shown = serde_json::to_value(&answer).unwrap();
        let why = answer.refresh_error.unwrap();
        assert!(why.starts_with("unavailable:"), "{rest}: {why}");
        assert_eq!(shown["refreshed"], serde_json::Value::Null, "{rest}");
        w.server.reset().await;
    }
}

#[tokio::test]
async fn a_write_the_api_refuses_is_an_error_and_reads_nothing_back() {
    let w = world(hook_token(), |_| {}).await;
    for (status, code) in [(500, "unavailable:"), (403, "forbidden:")] {
        for rest in READ_BACK_WRITES {
            Mock::given(method("POST"))
                .and(path(format!("/api/v2/device/nHub{rest}")))
                .respond_with(
                    ResponseTemplate::new(status).set_body_json(json!({"message": "not this one"})),
                )
                .expect(1)
                .mount(&w.server)
                .await;
            Mock::given(method("GET"))
                .and(path("/api/v2/device/nHub"))
                .respond_with(ResponseTemplate::new(200).set_body_json(device_json()))
                .expect(0)
                .mount(&w.server)
                .await;
            let error = write(&w.api, rest).await.unwrap_err();
            assert!(error.starts_with(code), "{status} {rest}: {error}");
            assert!(error.contains("not this one"), "{status} {rest}: {error}");
            w.server.verify().await;
            w.server.reset().await;
        }
    }
}

#[tokio::test]
async fn a_write_answered_2xx_has_applied_whatever_its_body() {
    let w = world(hook_token(), |_| {}).await;
    for rest in READ_BACK_WRITES {
        Mock::given(method("POST"))
            .and(path(format!("/api/v2/device/nHub{rest}")))
            .respond_with(ResponseTemplate::new(200).set_body_raw("not json", "application/json"))
            .expect(1)
            .mount(&w.server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/device/nHub"))
            .respond_with(ResponseTemplate::new(200).set_body_json(device_json()))
            .expect(1)
            .mount(&w.server)
            .await;
        let answer = write(&w.api, rest).await.unwrap();
        assert!(answer.applied, "{rest}");
        assert_eq!(answer.refreshed.unwrap().hostname, "hub", "{rest}");
        assert_eq!(answer.refresh_error, None, "{rest}");
        w.server.verify().await;
        w.server.reset().await;
    }
}

/// An API on a raw socket: a POST answers 200 with headers and then a body that
/// never finishes; a GET answers the device whole.
fn api_whose_post_body_stalls() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            if head.starts_with(b"POST ") {
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n{\"par",
                );
                held.push(stream);
            } else {
                let body = device_json().to_string();
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        }
    });
    format!("http://{address}")
}

#[tokio::test]
async fn a_write_whose_2xx_body_stalls_has_still_applied() {
    let base_url = api_whose_post_body_stalls();
    let w = world(hook_token(), |api| {
        api.base_url = base_url;
        api.timeout_ms = 300;
    })
    .await;
    for rest in READ_BACK_WRITES {
        let answer = write(&w.api, rest).await.unwrap();
        assert!(answer.applied, "{rest}");
        assert_eq!(answer.refreshed.unwrap().hostname, "hub", "{rest}");
        assert_eq!(answer.refresh_error, None, "{rest}");
    }
}
