//! Who comes in, and with what.

use super::door::{PACK, PROOF, REFS, proof};
use super::testing::*;

const PACK_KIND: &str = "Content-Type: application/x-git-upload-pack-request\r\n";

#[tokio::test(flavor = "multi_thread")]
async fn only_two_requests_are_taken_and_each_as_it_is_written() {
    let github = GitHub::new();
    let relays = github.relays();
    let port = opened(&relays).await.port;
    let whole = format!("GET http://127.0.0.1:{port}{REFS}");
    let elsewhere = format!("GET http://example.com{REFS}");
    for line in [
        "GET /repository/info/refs",
        "GET /repository/info/refs?service=git-receive-pack",
        "GET /repository/info/refs?service=git-upload-pack&x=1",
        "GET /repository/info/refs?service=git-upload-pack&service=git-receive-pack",
        "GET /repository/info/refs?x=1&service=git-upload-pack",
        "GET /repository/info/refs?service=git%2dupload-pack",
        "GET /repository/../repository/info/refs?service=git-upload-pack",
        "GET /repository/%2e%2e/repository/info/refs?service=git-upload-pack",
        "GET /repository%2finfo/refs?service=git-upload-pack",
        "GET //repository/info/refs?service=git-upload-pack",
        "GET /repository//info/refs?service=git-upload-pack",
        "GET /repository;x/info/refs?service=git-upload-pack",
        "GET /repository/info/refs;x?service=git-upload-pack",
        // How Git writes `acme/web-secret` with the relay for `acme/web`.
        "GET /repository-secret/info/refs?service=git-upload-pack",
        "GET /repository/HEAD",
        "GET /repository/git-upload-pack",
        "GET /repository/objects/info/packs",
        "GET /",
        "HEAD /repository/info/refs?service=git-upload-pack",
        "PUT /repository/info/refs?service=git-upload-pack",
        "POST /repository/info/refs?service=git-upload-pack",
        "POST /repository/git-receive-pack",
        "POST /repository/git-upload-pack?x=1",
        "POST /repository/git-upload-pack/",
        "PUT /repository/git-upload-pack",
        "DELETE /repository/git-upload-pack",
        "CONNECT github.com:443",
        "OPTIONS *",
        &*whole,
        &*elsewhere,
    ] {
        let answer = raw(port, request(port, line, "").as_bytes()).await;
        assert_eq!(status(&answer), "404", "{line}: {answer}");
    }
    assert_eq!(github.fetches().len(), 0);
    let answer = raw(port, request(port, &format!("GET {REFS}"), "").as_bytes()).await;
    assert_eq!(status(&answer), "200", "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_else_comes_in() {
    let github = GitHub::new();
    let relays = github.relays();
    let port = opened(&relays).await.port;
    let here = format!("Host: 127.0.0.1:{port}\r\n");
    let secret = format!("X-Iii-Relay: {SECRET}\r\n");
    let (first, last) = SECRET.split_at(63);
    let almost = format!(
        "X-Iii-Relay: {first}{}\r\n",
        if last == "0" { "1" } else { "0" }
    );
    for headers in [
        here.clone(),
        format!("{here}X-Iii-Relay: \r\n"),
        format!("{here}X-Iii-Relay: {}\r\n", hex::encode(hash())),
        format!("{here}{almost}"),
        format!("{here}{secret}{secret}"),
        format!("{here}{secret}Origin: http://127.0.0.1:{port}\r\n"),
        format!("{here}{secret}Origin: null\r\n"),
        format!("{here}{here}{secret}"),
        secret.clone(),
        format!("Host: localhost:{port}\r\n{secret}"),
        format!("Host: 127.0.0.1\r\n{secret}"),
        format!("Host: evil.example:{port}\r\n{secret}"),
        format!("Host: 127.0.0.1:{port}.evil.example\r\n{secret}"),
    ] {
        let text = format!("GET {REFS} HTTP/1.1\r\n{headers}\r\n");
        let answer = raw(port, text.as_bytes()).await;
        // Two hosts, or none, are no HTTP for some servers.
        assert!(
            matches!(status(&answer), "403" | "400"),
            "{headers}: {answer}"
        );
        assert!(is_clean(&answer), "{answer}");
    }
    assert_eq!(github.fetches().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn of_the_headers_only_what_git_needs_goes_on() {
    let github = GitHub::new();
    let relays = github.relays();
    let port = opened(&relays).await.port;
    let more = "Authorization: Basic c3RyYW5nZXI=\r\nCookie: a=b\r\nX-Other: 1\r\n\
                X-Forwarded-Host: evil.example\r\nAccept-Encoding: gzip, br\r\n\
                Git-Protocol: version=2\r\n";
    let refs = request(port, &format!("GET {REFS}"), more);
    assert_eq!(status(&raw(port, refs.as_bytes()).await), "200");
    let body = "0000";
    let more = format!("{more}{PACK_KIND}Content-Encoding: gzip\r\nContent-Length: 4\r\n");
    let pack = request(port, &format!("POST {PACK}"), &more) + body;
    raw(port, pack.as_bytes()).await;

    let fetches = github.fetches();
    assert_eq!(fetches.len(), 2);
    let names = |head: &str| {
        let lines = head.lines().skip(1).filter(|line| *line != ":");
        let names = lines.map(|line| line.split(':').next().unwrap().to_string());
        let mut names: Vec<String> = names.filter(|name| !name.is_empty()).collect();
        names.sort();
        names
    };
    let always = [
        "accept",
        "authorization",
        "git-protocol",
        "host",
        "user-agent",
    ];
    assert_eq!(names(&fetches[0].head), always);
    let mut packs = [
        &always[..],
        &["content-encoding", "content-length", "content-type"],
    ]
    .concat();
    packs.sort_unstable();
    assert_eq!(names(&fetches[1].head), packs);
    assert_eq!(fetches[1].body, body.as_bytes());
    assert!(fetches[1].head.contains("\ncontent-encoding: gzip\n"));

    for (line, more) in [
        (format!("GET {REFS}"), "Git-Protocol: version=3\r\n"),
        (format!("GET {REFS}"), "Git-Protocol: version=2:x\r\n"),
        (
            format!("GET {REFS}"),
            "Git-Protocol: version=2\r\nGit-Protocol: version=1\r\n",
        ),
        (format!("GET {REFS}"), "Content-Length: 1\r\n"),
        (format!("POST {PACK}"), "Content-Length: 0\r\n"),
        (
            format!("POST {PACK}"),
            "Content-Type: text/plain\r\nContent-Length: 0\r\n",
        ),
        (
            format!("POST {PACK}"),
            "Content-Type: application/x-git-upload-pack-request\r\n\
             Content-Encoding: br\r\nContent-Length: 0\r\n",
        ),
    ] {
        let answer = raw(port, request(port, &line, more).as_bytes()).await;
        assert_eq!(status(&answer), "400", "{line} {more}: {answer}");
    }
    assert_eq!(github.fetches().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_too_much_is_refused() {
    let github = GitHub::new();
    let relays = github.relays();
    let port = opened(&relays).await.port;
    let long = format!("X-Long: {}\r\n", "x".repeat(64 * 1024));
    let many: String = (0..100).map(|n| format!("X-{n}: 1\r\n")).collect();
    for more in [long, many] {
        let answer = raw(
            port,
            request(port, &format!("GET {REFS}"), &more).as_bytes(),
        )
        .await;
        assert!(answer.is_empty() || status(&answer) == "431", "{answer}");
    }
    let more = format!("{PACK_KIND}Content-Length: 99999999999\r\n");
    let answer = raw(
        port,
        request(port, &format!("POST {PACK}"), &more).as_bytes(),
    )
    .await;
    assert_eq!(status(&answer), "413", "{answer}");
    assert_eq!(github.fetches().len(), 0);
    // One that does not say how long it is.
    let more = format!("{PACK_KIND}Transfer-Encoding: chunked\r\n");
    let mut text = request(port, &format!("POST {PACK}"), &more).into_bytes();
    let chunk = [b"100000\r\n", &vec![b'x'; 1 << 20][..], b"\r\n"].concat();
    for _ in 0..40 {
        text.extend_from_slice(&chunk);
    }
    text.extend_from_slice(b"0\r\n\r\n");
    let answer = raw(port, &text).await;
    assert!(answer.is_empty() || status(&answer) == "502", "{answer}");
    assert_eq!(github.fetches().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_repository_whose_name_starts_the_same_is_refused() {
    let github = GitHub::new();
    let relays = github.relays();
    let port = opened(&relays).await.port;
    let from = ["ls-remote", "https://github.com/acme/web-secret"];
    let asked = fetch(&github.top, &from, way_in(port)).await;
    let said = printed(&asked);
    // Git did come here with it.
    assert!(
        !asked.status.success() && said.contains("/repository-secret/"),
        "{said}"
    );
    assert!(is_clean(&said), "{said}");
    assert_eq!(github.fetches().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn it_proves_itself_without_the_secret() {
    let github = GitHub::new();
    let relays = github.relays();
    let port = opened(&relays).await.port;
    let number = "7".repeat(64);
    let host = format!("127.0.0.1:{port}");
    let text = |number: &str| format!("GET {PROOF}{number} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    let answer = raw(port, text(&number).as_bytes()).await;
    assert_eq!(status(&answer), "200");
    assert!(
        answer.ends_with(&proof(&hash(), &host, &number)),
        "{answer}"
    );
    // Another secret, address or number has another one.
    let own = proof(&hash(), &host, &number);
    assert_ne!(own, proof(&[7; 32], &host, &number));
    assert_ne!(own, proof(&hash(), "127.0.0.1:1", &number));
    assert_ne!(own, proof(&hash(), &host, &"8".repeat(64)));
    for no in ["", "7", &"g".repeat(64), &"7".repeat(65)] {
        assert_eq!(status(&raw(port, text(no).as_bytes()).await), "400");
    }
}

/// Somebody who opens connections and says nothing does not keep Git out for
/// good, and only a few are open at once.
#[tokio::test(flavor = "multi_thread")]
async fn those_who_say_nothing_are_not_waited_for_for_ever() {
    let github = GitHub::new();
    let relays = github.relays();
    let port = opened(&relays).await.port;
    let mut idle = Vec::new();
    for _ in 0..10 {
        idle.push(
            tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap(),
        );
    }
    drop(idle.split_off(4));
    // `raw` gives it forty seconds, and each of the others has ten.
    let refs = request(port, &format!("GET {REFS}"), "");
    assert_eq!(status(&raw(port, refs.as_bytes()).await), "200");
}
