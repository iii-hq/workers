//! Docker's names for its containers: `GET /containers/json` on its socket
//! (`/var/run/docker.sock`), when this user can reach it (the `docker`
//! group), with a short timeout. No CLI. Without the socket, a container
//! is named by its short id. `system::containers::*` ask the same socket
//! for the list and for stop and restart ([`call`]).

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// How long the whole exchange may take.
pub const TIMEOUT: Duration = Duration::from_millis(750);
/// The most of an answer read (a few hundred containers' summaries).
const MAX_ANSWER: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
struct Summary {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Names", default)]
    names: Vec<String>,
}

/// Each running container's name by its full id; `None` when the socket
/// does not answer in time.
pub async fn names(socket: &Path) -> Option<HashMap<String, String>> {
    tokio::time::timeout(TIMEOUT, ask(socket)).await.ok()?
}

async fn ask(socket: &Path) -> Option<HashMap<String, String>> {
    parse(&exchange(socket, "GET", "/containers/json").await?)
}

/// One request and the whole answer, head and body.
async fn exchange(socket: &Path, method: &str, path: &str) -> Option<Vec<u8>> {
    let mut stream = tokio::net::UnixStream::connect(socket).await.ok()?;
    // HTTP/1.0: the daemon answers with the whole body and closes.
    stream
        .write_all(
            format!("{method} {path} HTTP/1.0\r\nHost: docker\r\nContent-Length: 0\r\n\r\n")
                .as_bytes(),
        )
        .await
        .ok()?;
    let mut answer = Vec::new();
    (&mut stream)
        .take(MAX_ANSWER as u64)
        .read_to_end(&mut answer)
        .await
        .ok()?;
    Some(answer)
}

/// `method path` on the socket, within `timeout`: the answer's status and
/// body. `None` when the socket does not answer.
pub async fn call(
    socket: &Path,
    method: &str,
    path: &str,
    timeout: Duration,
) -> Option<(u16, Vec<u8>)> {
    let answer = tokio::time::timeout(timeout, exchange(socket, method, path))
        .await
        .ok()??;
    split(&answer)
}

/// The status and the (dechunked) body of an HTTP answer.
fn split(answer: &[u8]) -> Option<(u16, Vec<u8>)> {
    let at = answer.windows(4).position(|w| w == b"\r\n\r\n")?;
    let (head, body) = (&answer[..at], &answer[at + 4..]);
    let status = std::str::from_utf8(head.split(|&b| b == b' ').nth(1)?)
        .ok()?
        .parse()
        .ok()?;
    let chunked = String::from_utf8_lossy(head)
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    let body = if chunked {
        dechunk(body)?
    } else {
        body.to_vec()
    };
    Some((status, body))
}

/// The names in an HTTP answer to `/containers/json`.
pub fn parse(answer: &[u8]) -> Option<HashMap<String, String>> {
    let (status, body) = split(answer)?;
    if status != 200 {
        return None;
    }
    let list: Vec<Summary> = serde_json::from_slice(&body).ok()?;
    Some(
        list.into_iter()
            .filter_map(|c| {
                let name = c.names.first()?.trim_start_matches('/').to_string();
                Some((c.id, name))
            })
            .collect(),
    )
}

fn dechunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = body.windows(2).position(|w| w == b"\r\n")?;
        let size = std::str::from_utf8(&body[..eol]).ok()?;
        let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        body = &body[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "55fe274371bb0a8ec2d42ed22e8a6a8d50f1a5c1b6fe0e8bb7f5a0e6c1a2b3c4";

    #[test]
    fn an_answer_names_each_container_by_its_id() {
        let body = format!(r#"[{{"Id":"{ID}","Names":["/buildkit"],"Image":"moby/buildkit"}}]"#);
        let answer = format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}");
        let names = parse(answer.as_bytes()).unwrap();
        assert_eq!(names[ID], "buildkit");
        let chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
            body.len()
        );
        assert_eq!(parse(chunked.as_bytes()).unwrap()[ID], "buildkit");
        assert!(parse(b"HTTP/1.0 403 Forbidden\r\n\r\n").is_none());
        assert!(parse(b"garbage").is_none());
    }

    #[tokio::test]
    async fn the_socket_is_asked_and_a_silent_one_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("docker.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 256];
            let n = s.read(&mut request).await.unwrap();
            assert!(request[..n].starts_with(b"GET /containers/json "));
            let body = format!(r#"[{{"Id":"{ID}","Names":["/web"]}}]"#);
            s.write_all(format!("HTTP/1.0 200 OK\r\n\r\n{body}").as_bytes())
                .await
                .unwrap();
        });
        assert_eq!(names(&path).await.unwrap()[ID], "web");
        server.await.unwrap();
        assert!(names(&dir.path().join("missing.sock")).await.is_none());

        let silent = dir.path().join("silent.sock");
        let _listener = tokio::net::UnixListener::bind(&silent).unwrap();
        let started = std::time::Instant::now();
        assert!(names(&silent).await.is_none());
        assert!(started.elapsed() < TIMEOUT + Duration::from_millis(500));
    }
}
