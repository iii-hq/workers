//! What the profile tests stand on: a scratch folder with a worker's
//! configuration, the Chromium it runs, and a site one can sign in to.
//!
//! Without a Chromium they fail: they would otherwise count as passed without
//! having run.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use browser::config::WorkerConfig;

/// A folder of the test's own, gone with it.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "browser-profiles-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        Self(dir)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.0.join("browser")
    }

    pub fn config(&self) -> WorkerConfig {
        WorkerConfig {
            data_dir: self.data_dir().to_string_lossy().into_owned(),
            executable: chromium(&self.0),
            frame_density: 1.0,
            ..WorkerConfig::default()
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The `executable` setting: empty where the worker finds a Chromium by itself,
/// else the one the certification job fetched. That one lies in a folder no
/// AppArmor profile knows, where a Chromium has no sandbox: it opens only the
/// tests' own pages.
fn chromium(scratch: &Path) -> String {
    if browser::chromium::resolve_executable(&WorkerConfig::default()).is_some() {
        return String::new();
    }
    let fetched = std::env::var("SCRAPLING_CHROMIUM_EXECUTABLE")
        .expect("these tests need a Chromium: none is installed");
    let script = scratch.join("chromium");
    std::fs::write(
        &script,
        format!("#!/bin/sh\nexec '{fetched}' --no-sandbox \"$@\"\n"),
    )
    .expect("write the Chromium wrapper");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("make the wrapper executable");
    script.to_string_lossy().into_owned()
}

/// A site one signs in to as anybody: `/as/<who>` sets a cookie, and every page
/// is titled with who the browser says it is, or `nobody`.
pub fn serve_site() -> String {
    use std::io::{Read, Write};
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            // Chromium also opens connections it sends nothing on.
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = request.split(' ').nth(1).unwrap_or("");
            let cookie = path
                .strip_prefix("/as/")
                .map(|who| format!("Set-Cookie: who={who}; Path=/; Max-Age=86400; HttpOnly\r\n"))
                .unwrap_or_default();
            let who = request
                .split("who=")
                .nth(1)
                .and_then(|rest| rest.split([';', '\r']).next())
                .unwrap_or("nobody");
            if let Some(port) = path
                .strip_prefix("/away/")
                .and_then(|s| s.parse::<u16>().ok())
            {
                let _ = write!(
                    stream,
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/resume\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                continue;
            }
            let body = if path == "/resume" {
                // The very first script decides whether the sign-in came back.
                r#"<!doctype html><script>
                    document.title = sessionStorage.getItem('test') === ['only', 'in', 'memory'].join('-')
                      ? 'restored' : 'empty';
                   </script><body style="height:5000px"><textarea></textarea>"#.to_string()
            } else {
                format!("<!doctype html><title>{who}</title>")
            };
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n\
                     {cookie}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    format!("http://{addr}")
}
