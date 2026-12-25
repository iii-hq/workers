//! DNS, users and tailnet settings against a stand-in API.

mod stand_in;

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use stand_in::{hook_token, world};
use tailscale::api::Api;
use tailscale::functions::EmptyInput;
use tailscale::functions::tailnet::{
    self, DnsConfig, DnsSetInput, RoleInput, SettingsSetInput, UserInput, UsersListInput,
};
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DNS: &str = "/api/v2/tailnet/-/dns/configuration";
const SETTINGS: &str = "/api/v2/tailnet/-/settings";
const USER: &str = "/api/v2/users/u1";

fn dns_json() -> Value {
    json!({
        "nameservers": [{"address": "1.1.1.1", "useWithExitNode": true}],
        "splitDNS": {
            "corp.example": [{"address": "10.0.0.53", "useWithExitNode": false}],
            "null.example": null,
        },
        "searchPaths": ["corp.example"],
        "preferences": {"magicDNS": true, "overrideLocalDNS": false},
    })
}

fn dns_config() -> DnsConfig {
    serde_json::from_value(json!({
        "nameservers": [{"address": "1.1.1.1", "use_with_exit_node": true}],
        "split_dns": {
            "corp.example": [{"address": "10.0.0.53", "use_with_exit_node": false}],
            "null.example": null,
        },
        "search_paths": ["corp.example"],
        "magic_dns": true,
        "override_local_dns": false,
    }))
    .unwrap()
}

fn user_json() -> Value {
    json!({
        "id": "u1", "loginName": "person@example.com", "displayName": "Person",
        "role": "admin", "status": "active", "type": "member", "deviceCount": 9,
        "currentlyConnected": true, "created": "2026-01-01T00:00:00Z",
        "lastSeen": "2026-12-08T10:00:00Z", "profilePicUrl": "https://example.com/p.png",
    })
}

/// [`user_json`] as a caller receives it.
fn user_answer() -> Value {
    json!({
        "id": "u1", "login_name": "person@example.com", "display_name": "Person",
        "role": "admin", "status": "active", "kind": "member", "device_count": 9,
        "currently_connected": true, "created": "2026-01-01T00:00:00Z",
        "last_seen": "2026-12-08T10:00:00Z",
    })
}

/// An input as a worker's call delivers it: the engine adds `_caller_worker_id`.
fn input<T: DeserializeOwned>(mut payload: Value) -> T {
    payload["_caller_worker_id"] = json!("w1");
    serde_json::from_value(payload).unwrap()
}

fn user() -> UserInput {
    input(json!({"user": "u1"}))
}

fn role(role: &str) -> RoleInput {
    input(json!({"user": "u1", "role": role}))
}

/// A write that reads its subject back: how to call it, what it sends, and what it reads.
struct Write {
    name: &'static str,
    method: &'static str,
    write_path: String,
    body: Value,
    read_path: &'static str,
    read_json: Value,
    /// `read_json` as a caller receives it.
    refreshed: Value,
}

fn read_back_writes() -> Vec<Write> {
    let user_write = |name, action: &str, body| Write {
        name,
        method: "POST",
        write_path: format!("{USER}{action}"),
        body,
        read_path: USER,
        read_json: user_json(),
        refreshed: user_answer(),
    };
    vec![
        Write {
            name: "dns_set",
            method: "POST",
            write_path: DNS.into(),
            body: dns_json(),
            read_path: DNS,
            read_json: dns_json(),
            refreshed: serde_json::to_value(dns_config()).unwrap(),
        },
        user_write("users_approve", "/approve", json!({})),
        user_write("users_suspend", "/suspend", json!({})),
        user_write("users_restore", "/restore", json!({})),
        user_write("users_role_set", "/role", json!({"role": "admin"})),
        Write {
            name: "settings_set",
            method: "PATCH",
            write_path: SETTINGS.into(),
            body: json!({"devicesApprovalOn": true}),
            read_path: SETTINGS,
            read_json: json!({"devicesApprovalOn": true, "devicesKeyDurationDays": 90}),
            refreshed: json!({"devices_approval_on": true, "devices_key_duration_days": 90}),
        },
    ]
}

/// Calls the write and answers it as a caller receives it.
async fn call(api: &Api, name: &str) -> Result<Value, String> {
    fn wire(answer: impl serde::Serialize) -> Value {
        serde_json::to_value(answer).unwrap()
    }
    match name {
        "dns_set" => {
            let config = json!({"config": dns_config()});
            tailnet::dns_set(api, input(config)).await.map(wire)
        }
        "users_approve" => tailnet::users_approve(api, user()).await.map(wire),
        "users_suspend" => tailnet::users_suspend(api, user()).await.map(wire),
        "users_restore" => tailnet::users_restore(api, user()).await.map(wire),
        "users_role_set" => tailnet::users_role_set(api, role("admin")).await.map(wire),
        "settings_set" => {
            let settings = json!({"settings": {"devices_approval_on": true}});
            tailnet::settings_set(api, input(settings)).await.map(wire)
        }
        other => panic!("no write called {other}"),
    }
}

async fn mount(server: &MockServer, write: &Write, wrote: ResponseTemplate) {
    Mock::given(method(write.method))
        .and(path(write.write_path.clone()))
        .and(body_json(write.body.clone()))
        .respond_with(wrote)
        .expect(1)
        .mount(server)
        .await;
}

async fn mount_get(server: &MockServer, at: &str, answer: ResponseTemplate, times: u64) {
    Mock::given(method("GET"))
        .and(path(at))
        .respond_with(answer)
        .expect(times)
        .mount(server)
        .await;
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

#[tokio::test]
async fn a_write_answers_what_it_reads_back() {
    for write in read_back_writes() {
        let w = world(hook_token(), |_| {}).await;
        mount(&w.server, &write, ok(json!({}))).await;
        mount_get(&w.server, write.read_path, ok(write.read_json.clone()), 1).await;
        let answer = call(&w.api, write.name).await.unwrap();
        let expected =
            json!({"applied": true, "refreshed": write.refreshed, "refresh_error": null});
        assert_eq!(answer, expected, "{}", write.name);
    }
}

#[tokio::test]
async fn a_failed_read_back_still_says_the_change_applied() {
    for write in read_back_writes() {
        for (read_back, code) in [
            (ResponseTemplate::new(503), "unavailable:"),
            (ok(json!([])), "api_error:"),
        ] {
            let w = world(hook_token(), |_| {}).await;
            mount(&w.server, &write, ok(json!({}))).await;
            mount_get(&w.server, write.read_path, read_back, 1).await;
            let answer = call(&w.api, write.name).await.unwrap();
            assert_eq!(answer["applied"], true, "{}", write.name);
            assert_eq!(answer["refreshed"], Value::Null, "{}", write.name);
            let error = answer["refresh_error"].as_str().unwrap();
            assert!(error.starts_with(code), "{}: {error}", write.name);
        }
    }
}

#[tokio::test]
async fn a_malformed_answer_to_a_write_does_not_fail_it() {
    for write in read_back_writes() {
        let w = world(hook_token(), |_| {}).await;
        let malformed = ResponseTemplate::new(200).set_body_raw("{", "application/json");
        mount(&w.server, &write, malformed).await;
        mount_get(&w.server, write.read_path, ok(write.read_json.clone()), 1).await;
        let answer = call(&w.api, write.name).await.unwrap();
        assert_eq!(answer["refreshed"], write.refreshed, "{}", write.name);
    }
}

#[tokio::test]
async fn a_read_back_that_times_out_still_says_the_change_applied() {
    let writes = read_back_writes();
    let write = &writes[0];
    let w = world(hook_token(), |api| api.timeout_ms = 1000).await;
    mount(&w.server, write, ok(json!({}))).await;
    let slow = ok(write.read_json.clone()).set_delay(Duration::from_secs(5));
    mount_get(&w.server, write.read_path, slow, 1).await;
    let answer = call(&w.api, write.name).await.unwrap();
    assert_eq!(answer["applied"], true);
    let error = answer["refresh_error"].as_str().unwrap();
    assert!(error.starts_with("unavailable:"), "{error}");
}

#[tokio::test]
async fn a_failed_write_is_an_error_and_reads_nothing_back() {
    for write in read_back_writes() {
        for (status, code) in [(500, "unavailable:"), (403, "forbidden:")] {
            let w = world(hook_token(), |_| {}).await;
            mount(&w.server, &write, ResponseTemplate::new(status)).await;
            mount_get(&w.server, write.read_path, ok(json!({})), 0).await;
            let error = call(&w.api, write.name).await.unwrap_err();
            assert!(error.starts_with(code), "{}: {error}", write.name);
        }
    }
}

#[tokio::test]
async fn dns_config_reads_the_api_shape_and_what_it_leaves_out() {
    let w = world(hook_token(), |_| {}).await;
    mount_get(&w.server, DNS, ok(dns_json()), 1).await;
    let config = tailnet::dns_get(&w.api, EmptyInput {}).await.unwrap();
    assert_eq!(
        serde_json::to_value(config).unwrap(),
        serde_json::to_value(dns_config()).unwrap()
    );

    w.server.reset().await;
    mount_get(&w.server, DNS, ok(json!({"nameservers": null})), 1).await;
    let empty = tailnet::dns_get(&w.api, EmptyInput {}).await.unwrap();
    assert!(empty.nameservers.is_empty() && empty.split_dns.is_empty() && !empty.magic_dns);
}

#[tokio::test]
async fn an_unexpected_answer_is_an_error_not_an_empty_one() {
    // A DNS configuration read as empty would be sent back as one.
    let w = world(hook_token(), |_| {}).await;
    for answer in [
        ResponseTemplate::new(200),
        ok(json!({"nameservers": ["1.1.1.1"]})),
        ok(json!({"preferences": {"magicDNS": "on"}})),
        ok(json!({"preferences": []})),
        // Sending back an answer without a field it had would erase that field.
        ok(json!({"resolvers": []})),
        ok(json!({"preferences": {"magicDNS": true, "new": true}})),
        ok(json!({"nameservers": [{"address": "1.1.1.1", "new": true}]})),
        ok(json!({"splitDNS": {"corp.example": [{"address": "10.0.0.53", "new": true}]}})),
    ] {
        w.server.reset().await;
        mount_get(&w.server, DNS, answer, 1).await;
        let error = tailnet::dns_get(&w.api, EmptyInput {}).await.unwrap_err();
        assert!(error.starts_with("api_error:"), "{error}");
    }

    let users = "/api/v2/tailnet/-/users";
    for answer in [json!({}), json!({"users": [{"loginName": "x"}]})] {
        w.server.reset().await;
        mount_get(&w.server, users, ok(answer), 1).await;
        let error = tailnet::users_list(&w.api, UsersListInput::default())
            .await
            .unwrap_err();
        assert!(error.starts_with("api_error:"), "{error}");
    }

    w.server.reset().await;
    mount_get(&w.server, SETTINGS, ResponseTemplate::new(200), 1).await;
    let error = tailnet::settings_get(&w.api, EmptyInput {})
        .await
        .unwrap_err();
    assert!(error.starts_with("api_error:"), "{error}");
}

#[test]
fn a_partial_or_misspelled_dns_config_is_refused() {
    // POST /dns/configuration replaces everything: a missing field must not mean "off".
    let whole = serde_json::to_value(dns_config()).unwrap();
    for field in whole.as_object().unwrap().keys() {
        let mut config = whole.clone();
        config.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<DnsSetInput>(json!({ "config": config })).is_err(),
            "{field} left out"
        );
    }
    let mut config = whole.clone();
    config["nameservers"] = json!([{"address": "1.1.1.1"}]);
    assert!(serde_json::from_value::<DnsSetInput>(json!({ "config": config })).is_err());
    let mut config = whole;
    config["magicDNS"] = json!(true);
    assert!(serde_json::from_value::<DnsSetInput>(json!({ "config": config })).is_err());
}

#[tokio::test]
async fn users_are_listed_with_the_filters_given() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("GET"))
        .and(path("/api/v2/tailnet/-/users"))
        .and(query_param("type", "all"))
        .and(query_param("role", "admin"))
        .respond_with(ok(json!({"users": [user_json()]})))
        .expect(1)
        .mount(&w.server)
        .await;
    let listed = tailnet::users_list(&w.api, input(json!({"type": "all", "role": "admin"})))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(listed).unwrap(),
        json!({"users": [user_answer()]})
    );
}

/// `known` is taken, with and without what the engine adds; `known` with `extra` is not.
fn refuses_beside<T: DeserializeOwned>(known: Value, extra: &str) {
    let from = |payload: &Value| serde_json::from_value::<T>(payload.clone());
    let mut payload = known;
    assert!(from(&payload).is_ok(), "{payload}");
    payload["_caller_worker_id"] = json!("w1");
    assert!(from(&payload).is_ok(), "{payload}");
    payload[extra] = json!(true);
    assert!(from(&payload).is_err(), "{payload}");
}

#[test]
fn an_unknown_field_is_refused_and_the_engines_own_is_not() {
    // Dropped silently, a misspelled filter would answer the unfiltered list, and a
    // setting beside `settings` would be reported as applied.
    refuses_beside::<UsersListInput>(json!({"role": "admin"}), "roles");
    refuses_beside::<UsersListInput>(json!({}), "kind");
    refuses_beside::<SettingsSetInput>(
        json!({"settings": {"devices_approval_on": true}}),
        "users_approval_on",
    );
    refuses_beside::<DnsSetInput>(json!({"config": dns_config()}), "magic_dns");
    refuses_beside::<UserInput>(json!({"user": "u1"}), "role");
    refuses_beside::<RoleInput>(json!({"user": "u1", "role": "admin"}), "status");
}

#[tokio::test]
async fn what_the_api_does_not_say_about_a_user_is_unknown_not_zero() {
    for (count, connected) in [(None, None), (Some(json!("9")), Some(json!("yes")))] {
        let mut answer = user_json();
        let fields = answer.as_object_mut().unwrap();
        fields.remove("deviceCount");
        fields.remove("currentlyConnected");
        fields.extend(count.map(|count| ("deviceCount".to_string(), count)));
        fields.extend(connected.map(|on| ("currentlyConnected".to_string(), on)));
        let w = world(hook_token(), |_| {}).await;
        mount_get(&w.server, USER, ok(answer), 1).await;
        let user = tailnet::users_get(&w.api, user()).await.unwrap();
        assert_eq!(user.device_count, None);
        assert_eq!(user.currently_connected, None);
    }
}

#[tokio::test]
async fn a_user_never_seen_has_no_date() {
    let mut never = user_json();
    never["lastSeen"] = json!("0001-01-01T00:00:00Z");
    let w = world(hook_token(), |_| {}).await;
    mount_get(&w.server, USER, ok(never), 1).await;
    let answer = tailnet::users_get(&w.api, user()).await.unwrap();
    assert_eq!(answer.last_seen, None, "Go's zero time is no date");
}

#[tokio::test]
async fn deleting_a_user_needs_only_a_success() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/users/u1/delete"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("{", "application/json"))
        .expect(1)
        .mount(&w.server)
        .await;
    assert!(tailnet::users_delete(&w.api, user()).await.unwrap().deleted);

    w.server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&w.server)
        .await;
    let error = tailnet::users_delete(&w.api, user()).await.unwrap_err();
    assert!(error.starts_with("forbidden:"), "{error}");
}

#[tokio::test]
async fn a_bad_request_is_refused_before_anything_is_sent() {
    let w = world(hook_token(), |_| {}).await;
    let bad = || input(json!({"user": "../oauth/token"}));
    for error in [
        tailnet::users_get(&w.api, bad()).await.unwrap_err(),
        tailnet::users_suspend(&w.api, bad()).await.unwrap_err(),
        tailnet::users_delete(&w.api, bad()).await.unwrap_err(),
        tailnet::users_role_set(&w.api, role("root"))
            .await
            .unwrap_err(),
        tailnet::settings_set(&w.api, input(json!({"settings": {}})))
            .await
            .unwrap_err(),
    ] {
        assert!(error.starts_with("invalid_request:"), "{error}");
    }
    assert!(w.server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn each_setting_is_read_and_sent_under_its_own_name() {
    let w = world(hook_token(), |_| {}).await;
    for (ours, theirs, value) in [
        ("devices_approval_on", "devicesApprovalOn", json!(true)),
        (
            "devices_auto_updates_on",
            "devicesAutoUpdatesOn",
            json!(true),
        ),
        (
            "devices_key_duration_days",
            "devicesKeyDurationDays",
            json!(90),
        ),
        ("users_approval_on", "usersApprovalOn", json!(true)),
        (
            "users_role_allowed_to_join_external_tailnets",
            "usersRoleAllowedToJoinExternalTailnets",
            json!("admin"),
        ),
        (
            "network_flow_logging_on",
            "networkFlowLoggingOn",
            json!(true),
        ),
        ("route_selection", "routeSelection", json!("magicroute")),
        (
            "posture_identity_collection_on",
            "postureIdentityCollectionOn",
            json!(true),
        ),
        ("https_enabled", "httpsEnabled", json!(false)),
        (
            "admin_console_session_timeout_minutes",
            "adminConsoleSessionTimeoutMinutes",
            json!(0),
        ),
        (
            "acls_externally_managed_on",
            "aclsExternallyManagedOn",
            json!(true),
        ),
        (
            "acls_external_link",
            "aclsExternalLink",
            json!("https://example.com/policy"),
        ),
    ] {
        w.server.reset().await;
        mount_get(
            &w.server,
            SETTINGS,
            ok(json!({theirs: value, "somethingNew": 1})),
            1,
        )
        .await;
        Mock::given(method("PATCH"))
            .and(path(SETTINGS))
            .and(body_json(json!({theirs: value})))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&w.server)
            .await;
        let given = input(json!({"settings": {ours: value}}));
        let answer = tailnet::settings_set(&w.api, given).await.unwrap();
        assert_eq!(
            serde_json::to_value(answer.refreshed).unwrap(),
            json!({ours: value}),
            "{ours}: {:?}",
            answer.refresh_error
        );
    }
}

#[test]
fn a_misspelled_setting_is_refused() {
    let input = json!({"settings": {"devices_approval_on": true, "https": false}});
    assert!(serde_json::from_value::<SettingsSetInput>(input).is_err());
}
