//! What comes back from GitHub, and what of it reaches Git.

use std::os::unix::fs::PermissionsExt;

use super::door::REFS;
use super::testing::*;

/// As `ide` does it: Git fetches through the relay, which closes, and then
/// the files are written, with the person's own filter.
#[tokio::test(flavor = "multi_thread")]
async fn git_fetches_a_private_repository_and_never_has_the_login() {
    let github = GitHub::new();
    let relays = github.relays();
    let relay = opened(&relays).await;
    assert_eq!((relay.about.id, &*relay.about.login), (42, "octocat"));
    let web = github.top.join("web");
    std::fs::create_dir(&web).unwrap();
    let from = "https://github.com/acme/web";
    let clone = ["clone", "--no-checkout", "--progress", from, "."];
    let cloned = fetch(&web, &clone, way_in(relay.port)).await;
    assert!(cloned.status.success(), "{}", printed(&cloned));
    assert!(relays.close(&relay.id).await);

    let seen = github.top.join("seen");
    let filter = github.top.join("filter");
    std::fs::write(
        &filter,
        format!("#!/bin/sh\nenv >> '{}'\ncat\n", seen.display()),
    )
    .unwrap();
    std::fs::set_permissions(&filter, std::fs::Permissions::from_mode(0o755)).unwrap();
    let filter = format!("filter.own.smudge={}", filter.display());
    let checkout = fetch(&web, &["-c", &filter, "checkout", "-q", "main"], vec![]).await;
    assert!(checkout.status.success(), "{}", printed(&checkout));
    assert_eq!(
        std::fs::read_to_string(web.join("app.txt")).unwrap(),
        "app\n"
    );

    let seen = std::fs::read_to_string(seen).unwrap();
    let address = format!("127.0.0.1:{}", relay.port);
    for (what, text) in [
        ("folder", all_in(&web)),
        ("printed", printed(&cloned)),
        ("filter", seen),
    ] {
        assert!(!text.is_empty() && is_clean(&text), "{what}");
        assert!(!text.contains(&address), "{what}");
    }
    // Only the login came to GitHub, and what Git needs there.
    let fetches = github.fetches();
    assert!(fetches.len() >= 2);
    for ask in fetches {
        assert!(ask.head.contains(&basic()));
        assert!(!ask.head.contains(SECRET) && !ask.head.contains("x-iii-relay"));
        assert!(!ask.head.contains(&address), "{}", ask.head);
    }
}

/// The same once more, in a process whose environment names a proxy.
#[tokio::test(flavor = "multi_thread")]
async fn a_proxy_of_this_computer_gets_nothing() {
    let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let address = format!("http://{}", proxy.local_addr().unwrap());
    let test = "relay::answer_tests::git_fetches_a_private_repository_and_never_has_the_login";
    let mut again = tokio::process::Command::new(std::env::current_exe().unwrap());
    again.args(["--exact", test]);
    for name in [
        "http_proxy",
        "https_proxy",
        "HTTPS_PROXY",
        "all_proxy",
        "ALL_PROXY",
    ] {
        again.env(name, &address);
    }
    again.env_remove("no_proxy").env_remove("NO_PROXY");
    let done = again.output().await.unwrap();
    let said = printed(&done);
    assert!(done.status.success() && said.contains("1 passed"), "{said}");
    assert!(proxy.accept().is_err());
}

/// Whatever GitHub answers, nobody learns the login, and Git gets no reason
/// to ask the person's helpers.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_is_not_right_stays_here() {
    let kind = "Content-Type: application/x-git-upload-pack-advertisement\r\n";
    let ours = format!("{kind}X-Echo: a {} b\r\n", basic());
    let told = format!("{kind}Set-Cookie: t={TOKEN}\r\n");
    let secret = format!("token {TOKEN}");
    let sign_in = "WWW-Authenticate: Basic realm=\"x\"\r\n";
    let away = "Location: https://github.com/acme/site.git/info/refs\r\n";
    let short = [
        b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n",
        kind.as_bytes(),
        b"\r\n001e",
    ]
    .concat();
    let packed = format!("{kind}Content-Encoding: br\r\n");
    for (what, answer, becomes) in [
        (
            "401",
            response("401 Unauthorized", sign_in, secret.as_bytes()),
            "403",
        ),
        (
            "403",
            response("403 Forbidden", sign_in, secret.as_bytes()),
            "403",
        ),
        (
            "404",
            response("404 Not Found", "", secret.as_bytes()),
            "404",
        ),
        ("429", response("429 Too Many Requests", "", b""), "429"),
        ("500", response("500 Oh No", "", secret.as_bytes()), "502"),
        ("301", response("301 Moved Permanently", away, b""), "502"),
        ("302", response("302 Found", away, b""), "502"),
        ("206", response("206 Partial Content", kind, b""), "502"),
        (
            "page",
            response("200 OK", "Content-Type: text/html\r\n", b"<p>"),
            "502",
        ),
        ("packed", response("200 OK", &packed, b"x"), "502"),
        ("a header", response("200 OK", &ours, b"x"), "502"),
        ("a cookie", response("200 OK", &told, b"x"), "502"),
        (
            "the body",
            response("200 OK", kind, secret.as_bytes()),
            "200",
        ),
        ("broken", short, "200"),
        ("no HTTP", b"hello\r\n\r\n".to_vec(), "502"),
        ("nothing", Vec::new(), "502"),
    ] {
        let github = GitHub::new();
        let relays = github.relays();
        let port = opened(&relays).await.port;
        github.answers(move |_| Some(answer.clone()));
        let got = raw(port, request(port, &format!("GET {REFS}"), "").as_bytes()).await;
        // What breaks off in the body can end before the head was sent.
        let ends = becomes == "200" && got.is_empty();
        assert!(ends || status(&got) == becomes, "{what}: {got}");
        assert!(is_clean(&got), "{what}: {got}");
        let small = got.to_lowercase();
        for no in [
            "www-authenticate",
            "location",
            "cookie",
            "x-echo",
            "acme/site",
        ] {
            assert!(!small.contains(no), "{what}: {got}");
        }
        // An answer that ends too early does not look whole.
        assert!(
            becomes != "200" || !got.ends_with("0\r\n\r\n"),
            "{what}: {got}"
        );

        let helper = github.top.join("helper");
        let mut environment = way_in(port);
        let person = github.top.join("person");
        let asks = format!(
            "[credential]\n\thelper = \"!echo asked >> '{}'\"\n",
            helper.display()
        );
        std::fs::write(&person, asks).unwrap();
        environment.push(("GIT_CONFIG_GLOBAL".into(), person.to_str().unwrap().into()));
        let web = github.top.join("web");
        let from = [
            "clone",
            "--no-checkout",
            "https://github.com/acme/web",
            "web",
        ];
        let cloned = fetch(&github.top, &from, environment).await;
        assert!(!cloned.status.success(), "{what}");
        assert!(is_clean(&printed(&cloned)), "{what}: {}", printed(&cloned));
        assert!(!web.exists() && !helper.exists(), "{what}");
    }
}

/// The login does not come through in two halves either, and what only looks
/// like its start does.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_goes_on_until_the_login_is_in_it() {
    let github = GitHub::new();
    let relays = github.relays();
    let port = opened(&relays).await.port;
    let start = "HTTP/1.1 200 OK\r\nContent-Type: application/x-git-upload-pack-advertisement\r\n\
                 Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    let chunks = |parts: &[&str]| {
        let parts = parts.iter().map(|p| format!("{:x}\r\n{p}\r\n", p.len()));
        format!("{start}{}0\r\n\r\n", parts.collect::<String>()).into_bytes()
    };
    let (a, b) = TOKEN.split_at(9);
    let halves = chunks(&["first ", a, b, " last"]);
    github.answers(move |_| Some(halves.clone()));
    let line = format!("GET {REFS}");
    let got = raw(port, request(port, &line, "").as_bytes()).await;
    assert!(!got.contains(a) && !got.contains("last"), "{got}");
    assert!(!got.ends_with("0\r\n\r\n"), "{got}");

    let alike = chunks(&["first ", a, "?", a]);
    github.answers(move |_| Some(alike.clone()));
    let got = raw(port, request(port, &line, "").as_bytes()).await;
    let body: String = got.split("\r\n").filter(|line| !line.is_empty()).collect();
    assert!(
        body.contains("first ") && got.ends_with("0\r\n\r\n"),
        "{got}"
    );
    assert_eq!(got.matches(a).count(), 2, "{got}");
}
