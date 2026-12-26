use super::*;

const FAKE: &str = "test-not-a-real-token";

fn shown(program: &str, args: &[&str]) -> Vec<String> {
    let args: Vec<_> = args.iter().map(|a| Some(*a)).collect();
    arguments(program, &args, &Paths::default())
        .into_iter()
        .map(|(shown, label)| match shown {
            Shown::Plain(text) => text,
            Shown::Env(name, _) => format!("env://{name}"),
            Shown::Withheld => format!("<{label}>"),
        })
        .collect()
}

#[test]
fn a_value_is_shown_only_as_a_whole_reference() {
    assert_eq!(value("${TOKEN}"), Shown::Env("TOKEN".into(), false));
    assert_eq!(value("${env:TOKEN}"), Shown::Env("TOKEN".into(), false));
    assert_eq!(value("${TOKEN:-abc}"), Shown::Env("TOKEN".into(), true));
    assert_eq!(value(""), Shown::Plain(String::new()));
    for text in [
        FAKE,
        "debug",
        "1",
        "Bearer ${TOKEN}",
        "${TOKEN}x",
        "${A}${B}",
        "${BASE:-https://api.example.com}/mcp/${TEAM}",
        "${HOST:-localhost}:${PORT}",
        "${A:-${B}}",
        "${CLAUDE_PROJECT_DIR}",
        "${abcd1234efgh5678}",
        "$TOKEN",
    ] {
        assert_eq!(value(text), Shown::Withheld, "{text}");
    }
}

#[test]
fn a_package_is_shown_where_a_runner_takes_one() {
    assert_eq!(
        shown("npx", &["-y", "@acme/files-mcp@1.2.0", "--verbose", FAKE]),
        [
            "-y",
            "@acme/files-mcp@1.2.0",
            "--verbose",
            "<Argument 4, after --verbose>"
        ]
    );
    assert_eq!(
        shown("/usr/bin/uvx", &["--from", "acme", "acme-mcp", FAKE]),
        ["--from", "acme", "acme-mcp", "<Argument 4>"]
    );
    // Another program, or an unknown flag before it: it may be a value.
    assert_eq!(shown("node", &["acme-mcp"]), ["<Argument 1>"]);
    assert_eq!(
        shown("npx", &["--registry", "acme-mcp"]),
        ["--registry", "<Argument 2, after --registry>"]
    );
    assert_eq!(
        shown("npx", &["git+https://u:p@h.example/x"]),
        ["<Argument 1>"]
    );
    assert_eq!(shown("npx", &["abcd1234efgh5678"]), ["<Argument 1>"]);
}

#[test]
fn an_argument_that_may_hold_a_secret_is_withheld_whole() {
    assert_eq!(
        shown(
            "acme",
            &[
                "run",
                "--api-key",
                "mcp",
                "--token=abc",
                "-pabc",
                "Authorization: Bearer abc",
                "postgres://u:p@h.example/db",
                "/no/such/path/abc",
                "--token",
                "${TOKEN}",
                "--key",
                "--abc",
            ]
        ),
        [
            "run",
            "--api-key",
            "<Argument 3, after --api-key>",
            "<Argument 4, the whole --token=…>",
            "<Argument 5>",
            "<Argument 6>",
            "<Argument 7>",
            "<Argument 8>",
            "--token",
            "env://TOKEN",
            "--key",
            "<Argument 12, after --key>",
        ]
    );
    assert_eq!(
        arguments("acme", &[None], &Paths::default())[0].0,
        Shown::Withheld
    );
    // No label repeats a value that is withheld.
    assert_eq!(
        shown("acme", &["--key", "--abc", "x", "--key", "--abc=x"]),
        [
            "--key",
            "<Argument 2, after --key>",
            "<Argument 3>",
            "--key",
            "<Argument 5, after --key>"
        ]
    );
}

#[test]
fn an_endpoint_among_the_arguments_follows_the_same_rule() {
    assert_eq!(
        shown(
            "npx",
            &[
                "acme-remote",
                "https://mcp.example.com/sse",
                "https://mcp.example.com/s/abc"
            ]
        ),
        ["acme-remote", "https://mcp.example.com/sse", "<Argument 3>"]
    );
}

#[test]
fn a_path_is_shown_only_when_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("server.js");
    std::fs::write(&file, "").unwrap();
    let (dir, file) = (dir.path().to_str().unwrap(), file.to_str().unwrap());
    let paths = Paths::default();
    assert_eq!(shown("node", &[file]), [file]);
    assert_eq!(command(file, &paths), Shown::Plain(file.into()));
    assert_eq!(folder(dir, &paths), Shown::Plain(dir.into()));
    assert_eq!(folder(file, &paths), Shown::Withheld);
    assert_eq!(folder(".", &paths), Shown::Withheld);
    assert_eq!(command("npx -y acme --token abc", &paths), Shown::Withheld);
    assert_eq!(command("/no/such/acme", &paths), Shown::Withheld);
}

#[test]
fn an_endpoint_is_shown_only_without_anything_of_its_own() {
    for text in [
        "https://mcp.example.com/mcp",
        "https://example.com/v1/mcp/",
        "http://127.0.0.1:8080/mcp",
        "http://[::1]:8080/sse",
    ] {
        assert_eq!(endpoint(text), (Shown::Plain(text.into()), None), "{text}");
    }
    for (text, hint) in [
        (
            "https://mcp.example.com/s/abc/mcp",
            "https://mcp.example.com/…",
        ),
        (
            "https://mcp.example.com/mcp?team=abc",
            "https://mcp.example.com/…",
        ),
        (
            "https://mcp.example.com/mcp#abc",
            "https://mcp.example.com/…",
        ),
        (
            "https://abc:def@example.com:8443/mcp",
            "https://example.com:8443/…",
        ),
        (
            "https://k1a2b3.mcp.example.com/mcp",
            "https://….example.com/…",
        ),
        (
            "https://red-lamp-river.example.com/mcp",
            "https://….example.com/…",
        ),
    ] {
        assert_eq!(
            endpoint(text),
            (Shown::Withheld, Some(hint.into())),
            "{text}"
        );
    }
    for text in [
        "wss://example.com/mcp",
        "abc",
        "https://${HOST}/mcp",
        "https://abcd1234efgh5678.example.com/mcp",
        // Cut off in the middle of a credential, as the parser reads them.
        "https://admin:2024#Xy@mcp.example.com/mcp",
        "https://Qm9/xyz@host/mcp",
        "https://Qm9?xyz@host/mcp",
        "https://user@Qm9/xyz@host/mcp",
    ] {
        assert_eq!(endpoint(text), (Shown::Withheld, None), "{text}");
    }
    assert_eq!(endpoint("${URL}").0, Shown::Env("URL".into(), false));
}

#[test]
fn a_key_in_place_of_a_name_is_no_name() {
    assert!(is_bare_variable("GITHUB_TOKEN"));
    for key in ["abcd_token", "ABCD1234EFGH5678IJKL", "A-B", ""] {
        assert!(!is_bare_variable(key), "{key}");
    }
    assert_eq!(server_name("acme files"), "acme files");
    assert_eq!(server_name("abcd1234efgh5678"), "");
    assert_eq!(server_name("a\u{1b}[2J"), "");
    assert!(is_header("X-API-Key") && !is_header("X: abc"));
}

#[test]
fn after_a_path_that_does_not_answer_none_is_asked() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().to_str().unwrap();
    let paths = Paths::default();
    assert!(paths.ask(dir, |_| true));
    assert!(!paths.ask(dir, |_| {
        std::thread::sleep(ANSWER * 3);
        true
    }));
    assert!(!paths.ask(dir, |_| true));
}

#[test]
fn on_windows_only_a_drive_is_looked_up() {
    for path in [r"C:\tools\acme.exe", "d:/tools"] {
        assert!(on_drive(path), "{path}");
    }
    for path in [
        r"\\host\share\x",
        "//host/share/x",
        r"\\?\C:\x",
        r"\\?\UNC\host\share",
        r"\\.\pipe\x",
        r"\x",
        "C:x",
        "C:",
        "/x",
        "",
    ] {
        assert!(!on_drive(path), "{path}");
    }
}

#[cfg(unix)]
#[test]
fn a_path_through_a_link_is_known_as_one() {
    let dir = tempfile::tempdir().unwrap();
    // The temporary folder itself may be behind a link.
    let dir = dir.path().canonicalize().unwrap();
    std::os::unix::fs::symlink("/no/such/place", dir.join("link")).unwrap();
    assert!(passes_link(&dir.join("link")));
    assert!(passes_link(&dir.join("link/x")));
    assert!(!passes_link(&dir));
    assert!(!passes_link(&dir.join("gone/x")));
    // In doubt it is one: `..`, and an error other than "not found".
    assert!(passes_link(&dir.join("gone/../x")));
    std::fs::write(dir.join("file"), "").unwrap();
    assert!(passes_link(&dir.join("file/x")));
}
