//! Which safe-tier bodies keep their bytes, which of them are documents, and
//! the call to `document::to-markdown`.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::scrapling::page::{self, PageData};

pub const TO_MARKDOWN_FN: &str = "document::to-markdown";
const MAX_CHARS: usize = page::SAFE_BODY_BUDGET + 1;

const PDF: &[u8] = b"%PDF-";
const ZIP: &[u8] = b"PK\x03\x04";
const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
const RTF: &[u8] = b"{\\rtf";
const GZIP: &[u8] = b"\x1F\x8B";

/// Spec rule 1: `%PDF-` begins the first 32 bytes once leading ASCII
/// whitespace and UTF-8 BOM bytes are skipped.
fn is_pdf(body: &[u8]) -> bool {
    let head = &body[..body.len().min(32)];
    let start = head
        .iter()
        .position(|b| !b.is_ascii_whitespace() && !matches!(b, 0xEF | 0xBB | 0xBF))
        .unwrap_or(head.len());
    head[start..].starts_with(PDF)
}

/// Whether the safe HTTP tier keeps this body's bytes in `PageData.raw`:
/// it starts with a PDF, ZIP, OLE, RTF or gzip signature (spec rule 1).
pub fn binary_signature(body: &[u8]) -> bool {
    is_pdf(body)
        || [ZIP, OLE, RTF, GZIP]
            .iter()
            .any(|sig| body.starts_with(sig))
}

const OFFICE_MEDIA_PARTS: &[&str] = &[
    "officedocument",
    "msword",
    "ms-excel",
    "ms-powerpoint",
    "opendocument",
];
const OFFICE_MEDIA_TYPES: &[&str] = &["application/rtf", "text/rtf", "application/epub+zip"];
const OFFICE_EXTENSIONS: &[&str] = &[
    ".doc", ".docx", ".docm", ".odt", ".rtf", ".epub", ".xls", ".xlsx", ".xlsm", ".xlsb", ".ods",
    ".ppt", ".pptx", ".pptm", ".pps", ".ppsx", ".ppsm", ".pot", ".odp",
];

/// Spec rule 2: a PDF or RTF body is a document; a ZIP or OLE body only with
/// an office media type or file extension; anything else (gzip) never.
pub fn is_document(page: &PageData) -> bool {
    let Some(raw) = page.raw.as_deref() else {
        return false;
    };
    if is_pdf(raw) || raw.starts_with(RTF) {
        return true;
    }
    if !(raw.starts_with(ZIP) || raw.starts_with(OLE)) {
        return false;
    }
    let media = page
        .headers
        .get("content-type")
        .and_then(Value::as_str)
        .and_then(|ct| ct.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if OFFICE_MEDIA_PARTS.iter().any(|part| media.contains(part))
        || OFFICE_MEDIA_TYPES.contains(&media.as_str())
    {
        return true;
    }
    last_segment(&page.url).is_some_and(|name| {
        let name = name.to_ascii_lowercase();
        OFFICE_EXTENSIONS.iter().any(|ext| name.ends_with(ext))
    })
}

/// The final URL's last path segment as written (percent-encoded, no
/// query); `None` when empty.
fn last_segment(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let segment = url.path_segments()?.next_back()?;
    (!segment.is_empty()).then(|| segment.to_string())
}

/// Spec rule 4: the bytes, the safe cap and the file name when there is one.
fn payload(url: &str, raw: &[u8]) -> Value {
    let mut payload = json!({"bytes_base64": STANDARD.encode(raw), "max_chars": MAX_CHARS});
    if let Some(name) = last_segment(url) {
        payload["file_name"] = json!(name);
    }
    payload
}

/// Spec rule 8: the reply's `body.text`, or an error that says what to do.
fn read_reply(url: &str, reply: Result<Value, Error>) -> Result<String, String> {
    let lead = format!("{url} is a document (PDF, Office, EPUB or RTF) and");
    match reply {
        Err(Error::Remote { code, .. }) if code == "function_not_found" => Err(format!(
            "{lead} converting it needs the document worker, which is not installed; install it with: iii call compose::add worker=document"
        )),
        Err(e) => Err(format!("{lead} {TO_MARKDOWN_FN} failed: {e}")),
        Ok(reply) => reply["body"]["text"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("{url}: {TO_MARKDOWN_FN} returned no body.text")),
    }
}

/// Convert a document page through `document::to-markdown` (spec rules 4-8).
/// `html` and `raw` are dropped before the call so neither is held during it.
pub async fn convert(iii: &IIIClient, page: &mut PageData, timeout_ms: u64) -> Result<(), String> {
    let raw = page.raw.take().unwrap_or_default();
    page.html = String::new();
    let payload = payload(&page.url, &raw);
    drop(raw);
    let call = iii.call(CallRequest {
        function_id: TO_MARKDOWN_FN.into(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    });
    let reply = tokio::time::timeout(Duration::from_millis(timeout_ms), call)
        .await
        .unwrap_or(Err(Error::Timeout));
    page.document_markdown = Some(read_reply(&page.url, reply)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(raw: &[u8], content_type: &str, url: &str) -> PageData {
        PageData {
            url: url.into(),
            raw: Some(raw.to_vec()),
            headers: [("content-type".to_string(), json!(content_type))]
                .into_iter()
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn is_document_needs_a_signature_and_an_office_hint_for_zip_and_ole() {
        let zip = b"PK\x03\x04zzzz";
        let ole = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0";
        assert!(is_document(&doc(
            b"%PDF-1.5",
            "text/html",
            "https://example.com/d/41"
        )));
        assert!(is_document(&doc(
            b"{\\rtf1",
            "text/plain",
            "https://example.com/memo"
        )));
        assert!(is_document(&doc(
            zip,
            "application/octet-stream",
            "https://example.com/files/q3-summary.XLSX"
        )));
        assert!(is_document(&doc(
            zip,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "https://example.com/get?doc=7"
        )));
        assert!(is_document(&doc(
            zip,
            "Application/EPUB+zip; charset=binary",
            "https://example.com/book"
        )));
        assert!(is_document(&doc(
            ole,
            "application/octet-stream",
            "https://example.com/minutes.doc"
        )));
        assert!(!is_document(&doc(
            zip,
            "application/zip",
            "https://example.com/bundle.zip"
        )));
        assert!(!is_document(&doc(
            zip,
            "application/java-archive",
            "https://example.com/tool.jar"
        )));
        assert!(!is_document(&doc(
            ole,
            "application/x-msi",
            "https://example.com/setup.msi"
        )));
        assert!(!is_document(&doc(
            b"\x1F\x8B\x08\0",
            "application/gzip",
            "https://example.com/sitemap.xml.gz"
        )));
        assert!(!is_document(&PageData {
            raw: None,
            ..doc(b"%PDF-1.5", "application/pdf", "https://example.com/q3.pdf")
        }));
    }

    #[test]
    fn payload_carries_the_bytes_the_last_segment_and_the_safe_cap() {
        assert_eq!(
            payload("https://example.com/files/q3.pdf?rev=4", b"%PDF-1.5"),
            json!({"bytes_base64": "JVBERi0xLjU=", "max_chars": 65_537, "file_name": "q3.pdf"})
        );
        assert_eq!(
            payload("https://example.com/", b"%PDF-1.5"),
            json!({"bytes_base64": "JVBERi0xLjU=", "max_chars": 65_537})
        );
        assert!(
            payload("https://example.com/files/", b"%PDF-1.5")
                .get("file_name")
                .is_none()
        );
    }

    #[test]
    fn read_reply_returns_the_markdown_or_an_error_that_says_what_to_do() {
        let url = "https://example.com/q3.pdf";
        let lead = "https://example.com/q3.pdf is a document (PDF, Office, EPUB or RTF) and ";
        let remote = |code: &str, message: &str| Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        };
        assert_eq!(
            read_reply(
                url,
                Ok(json!({"body": {"text": "# T\n\nx", "truncated": false}}))
            )
            .unwrap(),
            "# T\n\nx"
        );
        assert_eq!(
            read_reply(url, Err(remote("function_not_found", "Function not found"))).unwrap_err(),
            format!(
                "{lead}converting it needs the document worker, which is not installed; install it with: iii call compose::add worker=document"
            )
        );
        let err = read_reply(
            url,
            Err(remote(
                "handler_error",
                "markdown conversion failed: encrypted — ask for an unlocked copy",
            )),
        )
        .unwrap_err();
        assert!(
            err.starts_with(&format!("{lead}document::to-markdown failed: "))
                && err.contains("unlocked copy"),
            "{err}"
        );
        assert_eq!(
            read_reply(url, Err(Error::Timeout)).unwrap_err(),
            format!("{lead}document::to-markdown failed: invocation timed out")
        );
        assert_eq!(
            read_reply(url, Ok(json!({"body": {}}))).unwrap_err(),
            "https://example.com/q3.pdf: document::to-markdown returned no body.text"
        );
    }

    #[test]
    fn binary_signature_matches_documents_and_gzip_only() {
        for body in [
            &b"%PDF-1.5\n"[..],
            b"\xEF\xBB\xBF%PDF-1.6",
            b"\r\n %PDF-1.3",
            b"PK\x03\x04zzzz",
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0",
            b"{\\rtf1\\ansi",
            b"\x1F\x8B\x08\0",
        ] {
            assert!(binary_signature(body), "{body:?}");
        }
        let mut padded = vec![b' '; 27];
        padded.extend_from_slice(b"%PDF-");
        assert!(binary_signature(&padded));
        padded.insert(0, b' ');
        assert!(!binary_signature(&padded));
        for body in [
            &b""[..],
            b"<html lang=\"en\"><body>",
            b"a note that cites %PDF- in prose",
            b"PK\x05\x06",
            b"\xD0\xCF\x11\xE0",
        ] {
            assert!(!binary_signature(body), "{body:?}");
        }
    }
}
