//! What the redactor hides, one test a shape. Every value here is made up;
//! the ones a scanner would take for real are written in two pieces.

use std::collections::BTreeMap;

use sentinel::Redactor;
use sentinel::evidence::{EvidenceTruncatedV1, filter_attributes};
use serde_json::json;

/// `secret` leaves `text` wherever the text travels: as a message, inside a
/// JSON document kept as a string, and as a line of source.
fn hides(text: &str, secret: &str) {
    let redactor = Redactor::default();
    let inside = json!({ "body": text, "ok": true }).to_string();
    for text in [text, &inside] {
        let (safe, hits) = redactor.redact(text);
        assert!(!safe.contains(secret), "{secret} is still there: {safe}");
        assert!(hits > 0, "{safe}");
        assert_eq!(redactor.redact(&safe), (safe.clone(), 0), "a second pass");
        let (source, _) = redactor.redact_source(text).unwrap();
        assert!(!source.contains(secret), "{secret} is in source: {source}");
    }
}

macro_rules! hides {
    ($($name:ident: $text:expr => $secret:expr;)*) => {
        $(#[test] fn $name() { hides($text, $secret) })*
    };
}

hides! {
    a_password_in_an_environment_name: "exited 1: DB_PASSWORD=hunter2horse" => "hunter2horse";
    a_name_that_ends_in_password: "PGPASSWORD=hunter2horse psql failed" => "hunter2horse";
    a_password_with_the_place_after_it: "DB_PASSWORD_PROD=hunter2horse" => "hunter2horse";
    an_aws_secret_access_key: "AWS_SECRET_ACCESS_KEY=wJalrXUt/bPx+Rfi" => "wJalrXUt";
    an_access_token_in_json: r#"{"access_token":"at.0123abc","n":1}"# => "at.0123abc";
    a_refresh_token: "refresh_token=rt-0123abc&grant=x" => "rt-0123abc";
    a_token_in_camel_case: "accessToken: 'at.0123abc'" => "at.0123abc";
    a_stripe_key: concat!("charge failed for sk_", "live_0123456789abcdefABCDEFgh") => "0123456789abcdef";
    a_google_key: concat!("GET /v1?key=AI", "zaSyA0123456789abcdefghijklmnopqrstu") => "SyA0123456789";
    a_fine_grained_github_token: concat!("remote: github_", "pat_11ABCDEFG0123456789_abcdefghij") => "11ABCDEFG0123456789";
    a_cookie_header: "Cookie: theme=dark; sid=s3cr3tsid; lang=pt" => "s3cr3tsid";
    a_set_cookie_header: "Set-Cookie: sid=\"s3cr3tsid\"; Path=/; HttpOnly" => "s3cr3tsid";
    a_cookie_in_json: r#"{"cookie":"theme=dark; sid=s3cr3tsid"}"# => "s3cr3tsid";
    a_slack_webhook: concat!("POST https://hooks.slack", ".com/services/T000/B000/XXXXabcd1234 403") => "XXXXabcd1234";
    a_discord_webhook: "https://discord.com/api/webhooks/1234/abcd-1234_xyz" => "abcd-1234_xyz";
    basic_credentials: "Authorization: Basic bWlyYTpodW50ZXIy" => "bWlyYTpodW50ZXIy";
    basic_credentials_in_json: r#"{"authorization":"Basic bWlyYTpodW50ZXIy"}"# => "bWlyYTpodW50ZXIy";
    basic_credentials_on_their_own: "sent Basic bWlyYTpodW50ZXI= to the gateway" => "bWlyYTpodW50ZXI";
    a_digest_header: r#"Authorization: Digest username="mira", response="6629fae49393""# => "6629fae49393";
    a_signed_request: "Authorization: AWS4-HMAC-SHA256 Credential=acme/20261222, Signature=fe5f80f7" => "fe5f80f7";
    a_header_named_x_api_key: "x-api-key: 0123abc456" => "0123abc456";
    a_header_by_index: "headers['x-api-key'] = '0123abc456'" => "0123abc456";
    a_quoted_password_with_spaces: r#"{"password": "correct horse battery"}"# => "horse battery";
    a_password_in_single_quotes: "{'password': 'hunter2horse'}" => "hunter2horse";
    a_password_in_a_ruby_hash: r#"{:password=>"hunter2horse"}"# => "hunter2horse";
    a_password_in_a_rust_struct: r#"Config { password: Some("hunter2horse") }"# => "hunter2horse";
    a_password_with_commas_in_it: "password=hunter2,horse;battery" => "horse;battery";
    a_password_the_quote_of_which_was_cut: "\"password\": \"hunter2 horse batt" => "horse batt";
    a_password_that_starts_like_a_key: concat!("password=sk", "-0123456789!hunter2horse") => "hunter2horse";
    a_password_with_an_at_in_a_url: "postgres://mira:hun@ter2@db:5432/shop" => "ter2";
    a_password_alone_in_a_url: "redis://:hunter2horse@cache:6379" => "hunter2horse";
    a_token_alone_in_a_url: "https://0123456789abcdef0123@sentry.acme.test/1" => "0123456789abcdef0123";
    a_mysql_address_without_a_scheme: "dial root:hunter2horse@tcp(db:3306)/shop" => "hunter2horse";
    an_azure_account_key: "AccountName=acme;AccountKey=0123abc+/==;Suffix=x" => "0123abc+/==";
    a_presigned_url: "GET /b/o?X-Amz-Expires=60&X-Amz-Signature=fe5f80f77d5f" => "fe5f80f77d5f";
}

#[test]
fn what_was_hidden_before_reads_the_same() {
    // A group is known by its redacted message: another text for the same
    // secret would open a second group for a failure people already have.
    let redactor = Redactor::default();
    for (text, safe) in [
        (
            "password: hunter2 rejected",
            "[redacted:key_value] rejected",
        ),
        ("(api_key=abcd1234) and x", "([redacted:key_value] and x"),
        (r#"{"client_secret": "shhh"}"#, "{[redacted:key_value]}"),
        ("x-api-key: abcd1234", "x-[redacted:key_value]"),
        (
            "--access-token=abcd1234 -v",
            "--access-[redacted:key_value] -v",
        ),
        ("token=abcd1234&page=2", "[redacted:key_value]&page=2"),
        ("Unexpected token: }", "Unexpected [redacted:key_value]"),
        (
            "acme::password::reset failed",
            "acme::[redacted:key_value] failed",
        ),
        (
            "401 for Authorization: Bearer abc.def-ghi=",
            "401 for Authorization: [redacted:bearer]",
        ),
        (
            "token: eyJhbGciOi.eyJzdWIiOi.SflKxwRJSM.",
            "token: [redacted:jwt].",
        ),
        (
            "postgres://mira:hunter2@db:5432/shop",
            "postgres://[redacted:url_credentials]@db:5432/shop",
        ),
    ] {
        assert_eq!(redactor.redact(text).0, safe, "{text}");
    }
}

#[test]
fn a_new_name_keeps_the_part_that_tells_which_secret_it_was() {
    let redactor = Redactor::default();
    assert_eq!(
        redactor.redact("DB_PASSWORD=hunter2 DB_HOST=db").0,
        "DB_[redacted:key_value] DB_HOST=db"
    );
}

#[test]
fn what_only_sounds_like_a_secret_is_left_alone() {
    let redactor = Redactor::default();
    for text in [
        "prompt is too long: max_tokens: 4096 > 2048, tokens=12",
        "token_count=12, token_type: bearer, token_limit = 9",
        "at verify (src/auth/token.rs:12:5)",
        "at login (src/password.ts:40:1)",
        "Unexpected token < in JSON at position 0",
        "basic authentication is required",
        "failed: expected version 41, found 42 for session s_7a1",
        "https://acme.test:8443/shop?page=2",
        "git@github.com:acme/shop.git: permission denied",
    ] {
        let (safe, _) = redactor.redact(text);
        assert_eq!(safe, text.replace("git@github.com", "[redacted:email]"));
    }
}

#[test]
fn source_keeps_its_lines_when_a_value_goes() {
    let (safe, hits) = Redactor::default()
        .redact_source("DB_HOST=db\nDB_PASSWORD=hunter2\nport = 1\n")
        .unwrap();
    assert_eq!(safe, "DB_HOST=db\nDB_[redacted:source]\nport = 1\n");
    assert_eq!(hits, 1);
}

#[test]
fn an_attribute_with_the_name_of_a_secret_is_never_kept() {
    let names = [
        "http.cookie",
        "http.response.header.set-cookie",
        "http.x-api-key",
        "iii.dsn",
        "iii.session",
        "error.credentials",
        "rpc.passphrase",
    ];
    // Not even when somebody lists it as one to keep.
    let allowed: Vec<String> = ["cookie", "x-api-key", "dsn", "session", "iii.session.id"]
        .map(String::from)
        .into();
    let mut dropped = EvidenceTruncatedV1::default();
    let kept = filter_attributes(
        names
            .into_iter()
            .chain(allowed.iter().map(String::as_str))
            .map(|name| (name, "s3cr3t")),
        &allowed,
        &Redactor::default(),
        &mut dropped,
        &mut 0,
    );
    assert_eq!(
        kept,
        BTreeMap::from([("iii.session.id".to_string(), "s3cr3t".to_string())]),
        "the id of a conversation is no secret"
    );
    assert_eq!(dropped.attributes, 11);
}

#[test]
fn a_live_trace_loses_the_values_whose_names_are_secret() {
    // The engine writes attributes as pairs and logs as a map; a caller may
    // nest its own document under a name.
    let mut trace = json!({
        "spans": [{ "name": "pay", "attributes": [
            ["cookie", "s3cr3t-a"],
            ["db.password", "s3cr3t-b"],
            ["session", "s3cr3t-c"],
            ["iii.session.id", "s_7a1"],
            ["http.status_code", 401]
        ]}],
        "logs": [{ "body": "no", "attributes": { "x-api-key": "s3cr3t-d", "retries": 3 } }],
        "credentials": { "user": "s3cr3t-e", "keys": ["s3cr3t-f"] },
        "total_tokens": 12,
    });
    let hits = Redactor::default().redact_json(&mut trace);
    let shown = trace.to_string();
    assert!(!shown.contains("s3cr3t"), "{shown}");
    assert_eq!(hits, 6, "{shown}");
    for kept in [
        "\"pay\"",
        "\"s_7a1\"",
        "401",
        "\"cookie\"",
        "\"x-api-key\"",
        "\"no\"",
    ] {
        assert!(shown.contains(kept), "{kept} is gone: {shown}");
    }
    assert_eq!(trace["total_tokens"], 12);
}
