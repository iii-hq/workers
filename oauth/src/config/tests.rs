use super::*;
use serde_json::json;

fn both() -> Value {
    json!({
        "public_url": "",
        "providers": {
            "google": {
                "issuer": "https://accounts.google.com",
                "client_id": "1234.apps.googleusercontent.com",
                "client_secret": "secret://GOOGLE_CLIENT_SECRET",
                "authorize_params": { "access_type": "offline", "prompt": "consent" }
            },
            "tailscale": {
                "token_url": "https://api.tailscale.com/api/v2/oauth/token",
                "client_id": "k123",
                "client_secret": "secret://TAILSCALE_CLIENT_SECRET",
                "grant": "client_credentials"
            }
        },
        "tokens": {
            "email::support": { "provider": "google", "scopes": ["https://mail.google.com/"], "readers": ["email"] },
            "tailscale": { "provider": "tailscale", "scopes": ["devices:core:read"], "readers": ["tailscale"] }
        }
    })
}

/// `both`, with `value` at `pointer`'s place, or put there.
fn with(parent: &str, field: &str, value: Value) -> Value {
    let mut all = both();
    all.pointer_mut(parent).unwrap()[field] = value;
    all
}

fn problem(value: &Value) -> String {
    Settings::parse(value).expect_err("refused")
}

#[test]
fn the_documented_settings_hold() {
    let settings = Settings::parse(&both()).unwrap();
    assert_eq!(settings.public_url, None);
    let email = settings.token("email::support").unwrap();
    assert_eq!(email.provider.name, "google");
    assert_eq!(email.readers, ["email"]);
    assert_eq!(
        settings.token("tailscale").unwrap().provider.grant,
        Grant::ClientCredentials
    );
    Settings::parse(&OauthConfig::default().to_json()).unwrap();
}

#[test]
fn o3_a_missing_list_is_an_empty_one() {
    let mut value = both();
    value["tokens"]["tailscale"]
        .as_object_mut()
        .unwrap()
        .remove("readers");
    let settings = Settings::parse(&value).unwrap();
    assert!(settings.token("tailscale").unwrap().readers.is_empty());
}

#[test]
fn o5_a_worker_that_calls_for_others_is_no_reader() {
    for name in [
        "queue",
        "iii-queue",
        "sandbox-code-runner",
        "sandbox-code-runner:run",
        "code-runner",
        "fp",
        "harness",
        "mcp-server",
        "bridge",
        "mesh-laptop",
        "http",
        "workflow",
        "cron",
        "rbac-proxy:abc:fp",
    ] {
        let why = problem(&with("/tokens/tailscale", "readers", json!([name])));
        assert!(
            why.contains(name) && why.contains("calls for others"),
            "{why}"
        );
    }
    Settings::parse(&with("/tokens/tailscale", "readers", json!(["fpga"]))).unwrap();
}

#[test]
fn o28_addresses_are_https_or_on_this_machine() {
    for good in [
        "https://as.example",
        "http://127.0.0.1:9",
        "http://localhost:9",
        "http://[::1]:9",
    ] {
        Settings::parse(&with("/providers/google", "issuer", json!(good))).unwrap();
    }
    for bad in [
        "http://as.example",
        "http://localhost.example",
        "ftp://127.0.0.1",
        "as.example",
        "https://u:p@as.example",
        "https://as.example#x",
    ] {
        let why = problem(&with("/providers/google", "issuer", json!(bad)));
        assert!(why.starts_with("providers.google.issuer"), "{bad}: {why}");
        let why = problem(&with("/providers/tailscale", "token_url", json!(bad)));
        assert!(
            why.starts_with("providers.tailscale.token_url"),
            "{bad}: {why}"
        );
    }
    for bad in ["http://iii.example", "https://iii.example/iii"] {
        let mut value = both();
        value["public_url"] = json!(bad);
        assert!(problem(&value).starts_with("public_url"), "{bad}");
    }
}

#[test]
fn o29_a_secret_is_a_reference() {
    let why = problem(&with(
        "/providers/google",
        "client_secret",
        json!("GOCSPX-made-up"),
    ));
    assert!(why.contains("secret://NAME"), "{why}");
    assert!(!why.contains("made-up"), "{why}");
    for bad in ["secret://", "secret://1A", "secret://A B", "SECRET://A"] {
        problem(&with("/providers/google", "client_secret", json!(bad)));
    }
    Settings::parse(&with(
        "/providers/google",
        "client_secret",
        json!("env://A"),
    ))
    .unwrap();
}

#[test]
fn a_wrong_shape_names_the_setting_and_never_its_value() {
    let why = problem(&with(
        "/providers/google",
        "client_secret",
        json!({ "x": "GOCSPX-made-up" }),
    ));
    assert!(why.contains("providers.google.client_secret"), "{why}");
    assert!(!why.contains("made-up"), "{why}");
    problem(&with("/tokens/tailscale", "reader", json!(["email"])));
}

#[test]
fn what_makes_the_address_of_a_sign_in_cannot_be_replaced() {
    for name in ["redirect_uri", "state", "code_challenge_method", "SCOPE"] {
        let why = problem(&with(
            "/providers/google",
            "authorize_params",
            json!({ name: "x" }),
        ));
        assert!(why.contains(name), "{why}");
    }
}

#[test]
fn a_provider_has_one_way_to_its_addresses() {
    problem(&with(
        "/providers/google",
        "token_url",
        json!("https://as.example/token"),
    ));
    problem(&with("/providers/google", "issuer", json!("")));
    problem(&with(
        "/providers/tailscale",
        "grant",
        json!("authorization_code"),
    ));
    problem(&with("/providers/tailscale", "client_secret", json!("")));
    problem(&with("/tokens/tailscale", "provider", json!("nobody")));
}

#[test]
fn o27_the_binding_follows_addresses_and_client_id_only() {
    let binding = |value: &Value| {
        let settings = Settings::parse(value).unwrap();
        settings.provider("google").unwrap().binding.clone()
    };
    let was = binding(&both());
    for (field, value) in [
        ("client_secret", json!("env://OTHER")),
        ("authorize_params", json!({})),
    ] {
        assert_eq!(binding(&with("/providers/google", field, value)), was);
    }
    for (field, value) in [
        ("client_id", json!("5678")),
        ("issuer", json!("https://other.example")),
    ] {
        assert_ne!(binding(&with("/providers/google", field, value)), was);
    }
}

#[test]
fn o30_settings_that_do_not_hold_keep_the_last_good_ones() {
    let live = Live::default();
    live.apply(&both());
    assert_eq!(live.problem(), None);
    live.apply(&with("/providers/google", "client_secret", json!("plain")));
    assert!(live.get().token("email::support").is_some());
    assert!(live.problem().unwrap().contains("client_secret"));
    live.apply(&json!({}));
    assert!(live.get().token("email::support").is_none());
    assert_eq!(live.problem(), None);
}

#[test]
fn a_provider_gets_no_sign_in_as_its_secret() {
    let own = format!("secret://{}", crate::store::secret_name("email::support"));
    let value = with("/providers/google", "client_secret", json!(own));
    assert!(problem(&value).contains("oauth's own"));
}

#[test]
fn a_teams_token_shares_neither_its_client_id_nor_its_readers() {
    let team = |client_id: &str, readers: Value| {
        let mut all = both();
        all["providers"]["team"] =
            json!({ "issuer": "https://login.example", "client_id": client_id });
        all["tokens"]["identity-oidc::team.example"] =
            json!({ "provider": "team", "scopes": ["openid"], "readers": readers });
        all
    };
    let settings = Settings::parse(&team("team-app", json!(["identity-oidc"]))).unwrap();
    let token = settings.token("identity-oidc::team.example").unwrap();
    assert!(token.has_identity());
    assert!(!settings.token("email::support").unwrap().has_identity());

    // The mailbox's, though at another issuer.
    let shared = team("1234.apps.googleusercontent.com", json!(["identity-oidc"]));
    let why = problem(&shared);
    assert!(
        why.contains("`email::support` has the same client_id"),
        "{why}"
    );
    let why = problem(&team("team-app", json!(["identity-oidc", "email"])));
    assert!(why.contains("no other readers"), "{why}");

    // Nor do two teams.
    let mut two = team("team-app", json!(["identity-oidc"]));
    two["tokens"]["identity-oidc::other.example"] =
        json!({ "provider": "team", "scopes": ["openid"], "readers": ["identity-oidc"] });
    assert!(problem(&two).contains("same client_id"));

    // Without a team, two tokens of one app are fine.
    let mut mailboxes = both();
    mailboxes["tokens"]["email::sales"] = mailboxes["tokens"]["email::support"].clone();
    Settings::parse(&mailboxes).unwrap();
}

#[test]
fn a_person_s_token_and_the_app_s_own_have_two_keys() {
    let key = |grant: &str| {
        let mut all = both();
        all["providers"]["tailscale"]["authorize_url"] = json!("https://login.example/authorize");
        all["providers"]["tailscale"]["grant"] = json!(grant);
        let settings = Settings::parse(&all).unwrap();
        settings.token("tailscale").unwrap().key.clone()
    };
    assert_ne!(key("authorization_code"), key("client_credentials"));
}

#[test]
fn with_id_tokens_only_a_token_without_one_is_refused_by_name() {
    let live = Live::new(HandsOut::IdTokens);
    let team = json!({ "provider": "work", "scopes": ["openid", "offline_access"], "readers": ["identity-oidc"] });
    let mut settings = both();
    settings["providers"]["work"] =
        json!({ "issuer": "https://login.example", "client_id": "iii-team" });
    settings["tokens"] = json!({ "team": team });
    live.apply(&settings);
    assert_eq!(live.problem(), None);

    // A mailbox, and an app that signs in without a person, also if it asks for `openid`.
    let mail = both()["tokens"]["email::support"].clone();
    let app = json!({ "provider": "tailscale", "scopes": ["openid"], "readers": ["tailscale"] });
    for (name, token) in [("mail", mail), ("app", app)] {
        let mut more = settings.clone();
        more["tokens"][name] = token;
        live.apply(&more);
        let problem = live.problem().unwrap();
        assert!(
            problem.starts_with(&format!("tokens.{name}: ")),
            "{problem}"
        );
        assert!(live.get().token("team").is_some() && live.get().token(name).is_none());
        let usual = Live::default();
        usual.apply(&more);
        assert!(usual.get().token(name).is_some(), "{:?}", usual.problem());
    }
}
