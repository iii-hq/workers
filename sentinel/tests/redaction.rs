//! What the redactor hides, one test a shape. Every value here is made up;
//! the ones a scanner would take for real are written in two pieces.

use std::collections::BTreeMap;

use sentinel::Redactor;
use sentinel::evidence::{EvidenceTruncatedV1, filter_attributes};
use serde_json::json;

#[path = "fixtures/redact/shapes.rs"]
mod shapes;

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
    an_azure_signature: "GET https://acme.blob.core.windows.net/c/f?sv=2022&sig=ab%2Bc0123%3D 403" => "ab%2Bc0123";
    a_google_signature: "https://storage.googleapis.com/b/o?X-Goog-Expires=60&X-Goog-Signature=0a1b2c3d" => "0a1b2c3d";
    a_cloudfront_signature: "https://d1.cloudfront.net/a.jpg?Expires=1&Signature=nitfHRCr~yY&Key-Pair-Id=K2J" => "nitfHRCr~yY";
    a_signature_in_a_page: r#"href="https://acme.blob.core.windows.net/c?sv=1&amp;sig=ab%2Bc0123""# => "ab%2Bc0123";
    a_name_that_ends_in_pass: "DB_PASS=hunter2horse" => "hunter2horse";
    a_pass_in_json: r#"{"smtp_pass":"correct horse"}"# => "correct horse";
    a_pass_in_single_quotes: "{ user: 'mira', pass: 'correct horse' }" => "correct horse";
    a_pass_in_a_header_by_index: "options.smtpPass = 'correct horse'" => "correct horse";
    a_pgp_key: "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nlQVYBGN0123abc\n=ab12\n-----END PGP PRIVATE KEY BLOCK-----" => "lQVYBGN0123abc";
    a_password_after_a_flag: "mysql --password hunter2horse -h db" => "hunter2horse";
    a_quoted_token_after_a_flag: "deploy --api-token 'any words' --force" => "any words";
    a_password_given_to_curl: "curl -s -u admin:hunter https://api.acme.test" => "hunter";
    a_password_given_to_mysql: "mysqldump -uroot -phunter shop" => "hunter";
    a_password_in_sql: "ALTER USER app PASSWORD 'correct horse'" => "correct horse";
    a_password_in_mysqls_sql: "CREATE USER app IDENTIFIED BY 'correct horse'" => "correct horse";
    a_password_in_an_element: "<db:password>correct horse</db:password>" => "correct horse";
    a_sendgrid_key: concat!("401 for SG", ".0123456789abcdefghij.0123456789abcdefghijklmnop") => "0123456789abcdefghij";
    a_telegram_bot: concat!("https://api.telegram.org/bot123456789", ":AA0123456789abcdefghijklmnopqrstuvw/getMe") => "AA0123456789abcdef";
    a_password_on_the_line_below: "password:\n  hunter2horse\n" => "hunter2horse";
    a_password_after_the_word_basic: "auth=basic password=S3cr3t host=smtp" => "S3cr3t";
    a_token_on_the_line_after_bearer: "token_type: Bearer\nrefresh_token: S3cr3t" => "S3cr3t";
    a_password_after_a_quote_somebody_opened: r#"login failed for token="x password="S3cr3t""# => "S3cr3t";
    a_token_that_ends_in_a_backslash: r#"{"token":"a\","password":"S3cr3t"}"# => "S3cr3t";
    a_password_in_front_of_brackets: r#"refresh_token=S3cr3t@h/dbSome("x")"# => "S3cr3t";
    a_password_in_an_address_with_a_signature: "postgres://app:S3cr3t'&sig=@db/shop" => "S3cr3t";
    a_password_with_a_backtick_in_it: "password=x`S3cr3t" => "S3cr3t";
    a_token_in_json_after_a_colon: r#"error:"accessToken":"S3cr3t""# => "S3cr3t";
    a_password_behind_a_signature: "GET /f?sig=password: S3cr3t" => "S3cr3t";
    an_address_after_bearer: "Bearer https://u:S3cr3t" => "S3cr3t";
    a_plain_password_behind_a_webhook: "hooks.slack.com/services/password: swordfish" => "swordfish";
    a_token_behind_a_signature: "&sig=x-Bearer S3cr3t" => "S3cr3t";
    credentials_behind_a_password: "basic password=basic Zm9vOmJhcg==" => "Zm9vOmJhcg";
    an_address_after_another_value: "authorization: key token: https://u:S3cr3t" => "S3cr3t";
    a_password_after_a_described_value: r#"{"name":"token","value":"x password="S3cr3t"}"# => "S3cr3t";
    a_password_behind_half_a_mark: r#"{"password":"[redacted:x, S3cr3t]"}"# => "S3cr3t";
    an_address_after_two_names: "Bearer pass=api-key: https://u:S3cr3t" => "S3cr3t";
    a_token_after_a_mark: "[redacted:api_key]: S3cr3t" => "S3cr3t";
    a_password_in_half_a_mark: "[redacted:api_key='correct horse']" => "horse";
    a_password_in_a_mark_with_more_in_it: "[redacted:api_key: correcthorse]" => "correcthorse";
    a_password_behind_a_mark_of_nobody: "[redacted:password]: correcthorse" => "correcthorse";
    a_password_with_a_name_in_half_a_mark: "[redacted:DB_PASS=S3cr3t]" => "S3cr3t";
    a_password_in_a_mark_that_never_closes: "[redacted:DB_PASSWORD=S3cr3t" => "S3cr3t";
    a_password_behind_a_mark_nobody_writes: "[redacted:DB_PASS]: S3cr3t" => "S3cr3t";
    a_password_in_a_list_of_names: r#"env: [{"name":"DB_PASSWORD","value":"correct horse"}]"# => "correct horse";
    a_password_as_go_prints_it: r#"[{"Name":"DB_PASSWORD","Value":"correct horse"}]"# => "correct horse";
    a_parameter_of_aws: r#"{"Name":"/shop/db/password","Type":"SecureString","Value":"S3cr3t"}"# => "S3cr3t";
    a_password_named_by_a_path: r#"{\"key\":\"db.password\",\"value\":\"S3cr3t\"}"# => "S3cr3t";
    a_password_in_a_manifest: "- name: DB_PASSWORD\n  value: S3cr3t\n" => "S3cr3t";
    a_header_in_an_archive: r#"{\"name\":\"Cookie\",\"value\":\"sid=S3cr3t\"}"# => "S3cr3t";
    a_password_after_an_error_with_its_name: "PasswordError: 401, DB_PASSWORD: hunter2horse" => "hunter2horse";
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

/// Messages people meet every day that name a token, a password or a secret
/// and hold none, each beside what the first redactor made of it. That one is
/// what the groups already in a store are known by, and no word it kept may go.
#[test]
fn an_ordinary_message_reads_as_it_always_did() {
    let ordinary: Vec<(String, String)> =
        serde_json::from_str(include_str!("fixtures/redact/ordinary.json")).unwrap();
    let redactor = Redactor::default();
    let changed: Vec<_> = ordinary
        .iter()
        .filter(|(text, before)| {
            let now = redactor.redact(text).0;
            now != *text && now != *before
        })
        .map(|(text, _)| (text.as_str(), redactor.redact(text).0))
        .collect();
    assert_eq!(
        changed,
        [
            // Credentials in an address, both of them: the shape is the same
            // when they are real.
            (
                "user:pass@tcp(db:3306) refused",
                "[redacted:url_credentials]@tcp(db:3306) refused".to_string()
            ),
            (
                "https://deploy-bot-production@bitbucket.org/acme/app",
                "https://[redacted:url_credentials]@bitbucket.org/acme/app".to_string()
            ),
        ]
    );
}

#[test]
fn a_secret_is_hidden_in_every_shape_it_is_known_in() {
    let redactor = Redactor::default();
    let passes = |text: &str| {
        let (safe, hits) = redactor.redact(text);
        hits == 0 || safe.contains(shapes::S) || safe.contains(shapes::ENCODED)
    };
    for (name, text) in shapes::hidden() {
        assert!(!passes(&text), "{name}: {}", redactor.redact(&text).0);
    }
    for (name, text) in shapes::not_hidden() {
        assert!(passes(&text), "{name} is hidden now: move it up");
    }
}

#[test]
fn after_a_colon_only_what_looks_like_a_secret_goes() {
    let redactor = Redactor::default();
    for text in [
        "clientSecret: S3cr3tV4lue9xQ",
        "encryption_key: dXNlcjpwYXNzd29yZA",
        "session_key: abcdefabcdefabcdefabcdefabcd",
        "webhook secret: p@ssword",
        "refresh_token: \"any words between quotes\"",
        "accessToken: Some(at.0123abc)",
    ] {
        assert_eq!(redactor.redact(text).1, 1, "{text}");
    }
    for text in [
        "JWT_SECRET: must be at least 32 characters",
        "jwt: HS256 is not allowed",
        "credentials: https://sts.acme.test/v2 answered 403",
        "credentials: /home/mira/.aws/credentials2 was not found",
        "Kubernetes secret: default/db-main was not found",
        "login_failed: password was wrong",
        "DB_PASSWORD_FILE=/run/secrets/db_1 was not found",
        "no value for SecretId=shop/db-main-2, secret_version=31af",
        "may not read arn:aws:secretsmanager:us-east-1:0123:secret:db-main-a1b2c3",
        "tests: pass: 12, fail: 3",
        "pass=14 fail=2, bypass=on, compass=north",
        "suite done: pass=1204 fail=2, strict pass=yes",
        "Invalid signature: expected 12 parts",
        "for (;;) { sig=run(a) }",
    ] {
        assert_eq!(redactor.redact(text), (text.to_string(), 0));
    }
}

#[test]
fn what_is_said_about_a_flag_or_a_user_stays() {
    let redactor = Redactor::default();
    for text in [
        "the --token flag is missing",
        "error: unexpected argument '--password' found",
        "missing value for --api-key <KEY>",
        "--secret arn:aws:secretsmanager:us-east-1:0123:secret:db-a1 was not found",
        "docker run -u 1000:1000 acme/shop",
        "ssh -p 2222 db.acme.test",
        "password authentication failed for user 'shop'",
    ] {
        assert_eq!(redactor.redact(text), (text.to_string(), 0));
    }
}

#[test]
fn in_a_file_a_colon_assigns() {
    let (safe, hits) = Redactor::default()
        .redact_source("db:\n  user: shop\n  db_secret: correcthorse\n")
        .unwrap();
    assert_eq!(safe, "db:\n  user: shop\n  db_[redacted:source]\n");
    assert_eq!(hits, 1);
}

#[test]
fn a_private_key_that_was_cut_goes_up_to_where_it_was_cut() {
    let redactor = Redactor::default();
    let line = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC";
    for (text, safe) in [
        (
            format!("read -----BEGIN PRIVATE KEY-----\n{line}\n{line}\nMIIEv9"),
            "read [redacted:pem]",
        ),
        (
            format!(
                "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,AB01\n\n{line}\nMIIEv…"
            ),
            "[redacted:pem]",
        ),
        (
            format!(r"key '-----BEGIN PRIVATE KEY-----\n{line}\nMII9' is cut"),
            "key '[redacted:pem]' is cut",
        ),
        (
            format!("-----BEGIN PRIVATE KEY-----\n{line}\nfailed to parse the key"),
            "[redacted:pem]\nfailed to parse the key",
        ),
        (
            format!("-----BEGIN PRIVATE KEY-----\n{line}\npwd=client_S3cr3t"),
            "[redacted:pem]",
        ),
    ] {
        assert_eq!(redactor.redact(&text).0, safe, "{text}");
    }
    // What is said about a key holds none.
    for text in [
        "expected a -----BEGIN PRIVATE KEY----- header",
        "-----BEGIN PRIVATE KEY----- not found in /app/key.pem",
    ] {
        assert_eq!(redactor.redact(text), (text.to_string(), 0));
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

/// What is stored goes through it again, so a mark has to be left alone.
#[test]
fn a_second_time_takes_nothing_more() {
    let ordinary: Vec<(String, String)> =
        serde_json::from_str(include_str!("fixtures/redact/ordinary.json")).unwrap();
    let texts = ordinary.into_iter().map(|(text, _)| text).chain(
        shapes::hidden()
            .into_iter()
            .chain(shapes::not_hidden())
            .map(|(_, text)| text),
    );
    let (now, stored) = (Redactor::default(), Redactor::for_stored());
    for text in texts {
        let once = now.redact(&text).0;
        assert_eq!(now.redact(&once), (once.clone(), 0));
        assert_eq!(stored.redact(&once), (once.clone(), 0));
    }
}

/// Evidence keeps a call's answer as the text of a JSON document, where a
/// quote is `\"` and version 0.2.10 took a value up to the next one.
#[test]
fn what_an_older_version_left_in_a_document_goes_as_well() {
    let kept: Vec<String> =
        serde_json::from_str(include_str!("fixtures/redact/left_behind_in_json.json")).unwrap();
    assert!(kept.len() >= 37);
    let stored = Redactor::for_stored();
    for text in kept {
        let (safe, hits) = stored.redact(&text);
        for left in [
            "S3cr3t", "dXNlcjp", "9f86d08", "6629fae", "horse", "hunter2", "session=",
        ] {
            assert!(!safe.contains(left), "{left} of {text}: {safe}");
        }
        assert!(hits > 0, "{text}");
        assert_eq!(stored.redact(&safe), (safe.clone(), 0), "a second pass");
        assert!(safe.starts_with("{\"error\":"), "{safe}");
    }
}

/// What failures said right behind the value of a secret, and how version
/// 0.2.10 stored them. Each reads as a failure captured today does: a word
/// more or less would open its problem a second time.
#[test]
fn the_sentence_behind_an_old_mark_stays() {
    let lines: Vec<(String, String)> =
        serde_json::from_str(include_str!("fixtures/redact/after_an_old_mark.json")).unwrap();
    assert_eq!(lines.len(), 22);
    for (said, kept) in lines {
        assert_eq!(
            Redactor::for_stored().redact(&kept).0,
            Redactor::default().redact(&said).0,
            "{kept:?}"
        );
    }
}

/// `[0-9]+` is in `[redacted:custom:0]` as well.
#[test]
fn a_pattern_of_the_operators_does_not_take_its_own_mark() {
    let redactor = Redactor::new(&["[0-9]+".to_string()]).unwrap();
    let once = redactor.redact("card 4929 refused").0;
    assert_eq!(once, "card [redacted:custom:0] refused");
    assert_eq!(redactor.redact(&once), (once.clone(), 0));
}

/// Anybody who writes a log picks its texts, and a mark of ours is a text.
#[test]
fn a_value_that_only_begins_with_a_mark_still_goes() {
    for value in [
        concat!("[redacted:bearer] Bear", "er 0f3ds3cr3t91"),
        "[redacted:key_value]s3cr3t",
        "[redacted:s3cr3t",
        "[redacted:key_value] [redacted:key_value] s3cr3t",
    ] {
        let mut logs = json!([{
            "body": "refused",
            "attributes": { "credentials": value, "retries": 3 },
            "events": [["x-api-key", value], ["db.password", { "now": [value] }]],
        }]);
        let hits = Redactor::default().redact_json(&mut logs);
        let shown = logs.to_string();
        assert!(!shown.contains("s3cr3t"), "{shown}");
        assert_eq!(hits, 3, "{shown}");
        assert_eq!(Redactor::default().redact_json(&mut logs), 0, "{shown}");
    }
}

/// `[name, value]` is how the engine writes an attribute, and any other list
/// of two reads the same.
#[test]
fn the_first_of_two_texts_goes_as_well() {
    let mut logs = json!([{
        "body": "refused",
        "attributes": { "messages": ["password=s3cr3t-a", "s3cr3t-b"] },
        "events": [["db.password", "s3cr3t-c"]],
    }]);
    let hits = Redactor::default().redact_json(&mut logs);
    assert_eq!(
        logs[0]["attributes"]["messages"],
        json!(["[redacted:key_value]", "[redacted:key_value]"])
    );
    assert_eq!(
        logs[0]["events"][0],
        json!(["db.password", "[redacted:key_value]"])
    );
    assert_eq!(hits, 3);
}

/// What somebody could write in front of a secret, and which of the texts it
/// makes the first redactor (0.2.9) left readable: none may join them.
#[test]
fn nothing_written_before_a_secret_uncovers_it() {
    #[derive(serde::Deserialize)]
    struct Beside {
        /// With an `x` for each text that was readable, name by name.
        before: Vec<(String, String)>,
        names: Vec<String>,
        /// What is written, and the word that must go.
        secrets: Vec<(String, String)>,
    }
    let all: Beside = serde_json::from_str(include_str!("fixtures/redact/beside.json")).unwrap();
    let redactor = Redactor::default();
    let mut readable = Vec::new();
    for (before, was) in &all.before {
        let texts = all.names.iter().flat_map(|name| {
            let text = move |secret: &str| format!("{before}{name}{secret}");
            all.secrets
                .iter()
                .map(move |(secret, word)| (text(secret), word))
        });
        for ((text, word), was) in texts.zip(was.chars()) {
            if was == '.' && redactor.redact(&text).0.contains(word) {
                readable.push(text);
            }
        }
    }
    assert_eq!(readable, [""; 0]);
}

/// The rules that read names take what an older mark or a name says, and a
/// sentence about a token is no value.
#[test]
fn a_name_that_is_taken_along_reads_as_before_in_a_sentence() {
    let redactor = Redactor::default();
    for (text, reads) in [
        (
            "Invalid bearer token: token expired",
            "Invalid [redacted:bearer]: token expired",
        ),
        (
            concat!("sk", "-0123456789ab: expired"),
            "[redacted:api_key]: expired",
        ),
        (
            "missing token: jwt: token is expired",
            "missing [redacted:key_value] token is expired",
        ),
        (
            r#"{"name":"password","value":null}"#,
            r#"{"name":"password","value":null}"#,
        ),
        (
            r#"{"name":"replicas","value":"three"}"#,
            r#"{"name":"replicas","value":"three"}"#,
        ),
        (
            r#"{"name":"DB_PASSWORD","value":"correct horse","x":1}"#,
            r#"{"name":"DB_PASSWORD","value":[redacted:key_value],"x":1}"#,
        ),
        // The value of the next one is its own.
        (
            r#"[{"name":"token"},{"name":"replicas","value":"three"}]"#,
            r#"[{"name":"token"},{"name":"replicas","value":"three"}]"#,
        ),
        (
            r#"[{"name":"token"},{"id":1,"value":"three"}]"#,
            r#"[{"name":"token"},{"id":1,"value":"three"}]"#,
        ),
        (
            r#"{"name":"token.count","value":"three"}"#,
            r#"{"name":"token.count","value":"three"}"#,
        ),
        (
            "[redacted:api_key]: S3cr3tS3cr3t42",
            "[redacted:api_key]: [redacted:key_value]",
        ),
    ] {
        assert_eq!(redactor.redact(text).0, reads);
    }
    let mut document = json!([
        { "name": "DB_PASSWORD", "value": "correct horse" },
        { "key": "Authorization", "value": { "stringValue": "correct horse" } },
        { "Name": "db.password", "Type": "SecureString", "Value": "correct horse" },
        { "name": "replicas", "value": "three" },
    ]);
    assert_eq!(redactor.redact_json(&mut document), 3);
    assert_eq!(
        document,
        json!([
            { "name": "DB_PASSWORD", "value": "[redacted:key_value]" },
            { "key": "Authorization", "value": { "stringValue": "[redacted:key_value]" } },
            { "Name": "db.password", "Type": "SecureString", "Value": "[redacted:key_value]" },
            { "name": "replicas", "value": "three" },
        ])
    );
}

/// Whatever shape somebody finds next, this is how much of it there is. A
/// secret the cut goes through doesn't stay without the end that tells it.
#[test]
fn a_text_that_is_too_long_ends_after_a_whole_word() {
    const LONGEST: usize = 64 * 1024;
    let redactor = Redactor::default();
    let secret = "https://mira:correcthorse";
    for (fill, before) in [("word ", " "), ("\",\"x", "\"")] {
        for over in 1..secret.len() {
            let filled = fill.repeat(LONGEST / fill.len() + 1);
            let begins = LONGEST - over;
            let text = format!("{}{before}{secret}@db/shop {fill}", &filled[..begins - 1]);
            let (kept, _) = redactor.redact(&text);
            assert!(
                kept.len() <= LONGEST && kept.ends_with('…'),
                "{}",
                kept.len()
            );
            assert!(kept.len() > LONGEST - 64, "{}", kept.len());
            assert!(
                !kept.contains("mira"),
                "{over}: {}",
                &kept[kept.len() - 60..]
            );
        }
    }
    // Nothing ends in all of it: something is left, and nothing of a secret
    // that either end of the last word goes through.
    for end in [48 * 1024, LONGEST] {
        for over in 0..secret.len() + 16 {
            let filled = "at/x".repeat(LONGEST / 2);
            let begins = &filled[..end - over - 1];
            let (kept, _) = redactor.redact(&format!("{begins}+{secret}@db/{filled}"));
            assert!(kept.len() <= LONGEST && kept.len() > 40 * 1024 && kept.ends_with('…'));
            assert!(!kept.contains("mira"), "{end} {over}");
        }
    }
    // One word without an end, and a character that the cut stands in.
    for fill in ["a", "é"] {
        let (kept, _) = redactor.redact(&fill.repeat(LONGEST));
        if fill == "a" {
            assert_eq!(kept.len(), LONGEST);
        } else {
            assert!(kept.len() <= LONGEST && kept.ends_with("é…"));
        }
    }
    let mut document = json!({ "stack": "at x ".repeat(LONGEST) });
    assert_eq!(redactor.redact_json(&mut document), 0);
    assert!(document["stack"].as_str().unwrap().len() <= LONGEST);
    // What is stored keeps its length.
    let stored = "word ".repeat(LONGEST / 4);
    assert_eq!(Redactor::for_stored().redact(&stored), (stored, 0));
    // The lines of a file keep their numbers.
    let file = "let x = 1;\n".repeat(LONGEST / 8);
    assert_eq!(redactor.redact_source(&file).unwrap().0, file);
}

/// A text of an agent's or of a failure's is as long as they like. Four times
/// the text may take four times as long, and not sixteen.
#[test]
fn a_long_text_takes_as_long_as_it_is() {
    type Shape = (&'static str, fn(usize) -> String);
    let shapes: [Shape; 38] = [
        ("a name of many words", |n| {
            format!("secret_{}value=x", "a_".repeat(n / 2))
        }),
        ("a name of many clients", |n| {
            format!("{}secret=x", "client_".repeat(n / 7))
        }),
        ("backslashes", |n| {
            format!("password=`{}`x", "\\".repeat(n)).replace('`', "")
        }),
        ("backslashes and quotes", |n| {
            format!("password=x{}", "\\\\\"".repeat(n / 3))
        }),
        ("many values", |n| "token=x,".repeat(n / 8)),
        ("many names", |n| "token: ".repeat(n / 7)),
        ("many schemes", |n| "Authorization: Basic ".repeat(n / 21)),
        ("many cookies", |n| {
            format!("Cookie: {}", "a=b; ".repeat(n / 5))
        }),
        ("many wrappers", |n| {
            format!("password={}", "Some(".repeat(n / 5))
        }),
        ("many headers in one word", |n| {
            "authorization=x,cookie=y,".repeat(n / 25)
        }),
        ("many addresses", |n| "https://a:".repeat(n / 10)),
        ("many mails", |n| "a.b@".repeat(n / 4)),
        ("one long mail", |n| "a.".repeat(n / 2)),
        ("many keys that never end", |n| {
            "-----BEGIN PRIVATE KEY-----\n".repeat(n / 28)
        }),
        ("many tokens", |n| "eyJhbGciOi.eyJ".repeat(n / 14)),
        ("one long word", |n| "a".repeat(n)),
        ("many marks", |n| "[redacted:key_value]".repeat(n / 20)),
        ("many marks in a sentence", |n| {
            "[redacted:key_value] is wrong, ".repeat(n / 31)
        }),
        ("many leftovers", |n| {
            "[redacted:key_value] hunter2hunter2hunter2, ".repeat(n / 44)
        }),
        ("many basic leftovers", |n| {
            "[redacted:key_value] dXNlcjpwYXNz ".repeat(n / 34)
        }),
        ("many cookies cut off", |n| {
            "Cookie: [redacted:key_value]; b=2 ".repeat(n / 34)
        }),
        ("many marks before one quote", |n| {
            format!("Some({}\")", "[redacted:key_value]a".repeat(n / 21))
        }),
        ("many marks before one padded quote", |n| {
            format!("{}=\"", "[redacted:key_value](a".repeat(n / 22))
        }),
        ("many marks in JSON", |n| {
            r#"{"[redacted:key_value]a b", \"[redacted:key_value]:x\","#.repeat(n / 58)
        }),
        ("many cookies behind another", |n| {
            "[redacted:key_value]; ".repeat(n / 22)
        }),
        ("many marks that never end", |n| "[redacted:".repeat(n / 10)),
        ("many values with a mark that never ends", |n| {
            format!("{}]", "password=[redacted:".repeat(n / 19))
        }),
        ("many cookies in one word", |n| "cookie:x,".repeat(n / 9)),
        ("many names after bearer", |n| {
            "bearer a_token: ".repeat(n / 16)
        }),
        ("many lines after bearer", |n| {
            "bearer\ntoken: ".repeat(n / 14)
        }),
        ("many signed names", |n| "&sig=password=".repeat(n / 14)),
        ("many open quotes", |n| {
            "token=\"x password=\"".repeat(n / 19)
        }),
        ("many quotes in a sentence", |n| {
            "refresh_token: a/.=\"a ".repeat(n / 23)
        }),
        ("many quotes in brackets", |n| {
            "cookie:x,eyJabcd.Some(\"".repeat(n / 23)
        }),
        ("many backticks", |n| {
            format!("password={}", "`a".repeat(n / 2))
        }),
        ("many descriptions", |n| {
            "name: token value: ".repeat(n / 19)
        }),
        ("many names of names", |n| "name:".repeat(n / 5)),
        ("many ends of a name", |n| {
            format!("bearer {}", "token\"]: ".repeat(n / 9))
        }),
    ];
    let (now, stored) = (Redactor::default(), Redactor::for_stored());
    let taken = |redactor: &Redactor, text: &str| {
        let at = std::time::Instant::now();
        redactor.redact(text);
        at.elapsed().as_secs_f64()
    };
    let mut slow = Vec::new();
    for (name, shape) in shapes {
        let texts = (shape(8 * 1024), shape(32 * 1024));
        for (which, redactor) in [("new", &now), ("stored", &stored)] {
            let (mut short, mut long) = (f64::MAX, f64::MAX);
            // A machine with other work is slow for a while; a shape always.
            for round in 0..30 {
                short = short.min(taken(redactor, &texts.0));
                long = long.min(taken(redactor, &texts.1));
                if round > 1 && long / short < 7.0 {
                    break;
                }
            }
            let times = long / short;
            println!("{name}, {which}: {short:.4} s, {long:.4} s, {times:.1} times");
            if times > 9.0 {
                slow.push(format!("{name}, {which}"));
            }
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}
