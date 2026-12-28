//! What the reader logs. Alone in its file: a test that runs beside it without a subscriber can switch the log off for
//! the whole process.
mod support;

use std::io;
use std::sync::{Arc, Mutex};

use reader::read::PDF;
use serde_json::json;
use support::{ask, pdf, remote};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn r13_no_link_no_text_and_no_other_workers_message_is_logged_or_answered() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let link = json!({ "url": "https://example.org/private?token=abc" });
    let (reader, _) = pdf("a private text").reader(json!({}));
    ask(&reader, link.clone()).await;
    for code in ["invocation_failed", "invocation_stopped", "TIMEOUT"] {
        let (reader, _) = pdf("a private text")
            .with(PDF, move |_| Err(remote(code)))
            .reader(json!({}));
        let reply = ask(&reader, link.clone()).await.to_string();
        assert!(
            !reply.contains("SECRET") && !reply.contains("example.org"),
            "{reply}"
        );
    }
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("unreadable"), "the code is logged: {log}");
    for private in ["example.org", "token", "private", "SECRET"] {
        assert!(!log.contains(private), "{private} in {log}");
    }
}
