//! `browser::render-pdf-page` — draw one page of a PDF the caller hands over
//! as bytes, and return it as an image the way `browser::screenshot` does.
//!
//! The render page loads a fixed URL in a fresh context. CDP Fetch answers
//! intercepted requests for the PDF from memory and fails the rest. The
//! caller supplies no URL or path and needs no `file` on `allowed_schemes`.
//!
//! The rules here are pure so they are tested without a browser; the CDP
//! work is in `crate::pdf_render`.

use std::borrow::Cow;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::screenshot::ContentBlock;

/// The one address the render context answers. `.invalid` is reserved
/// (RFC 6761): nothing on any network has this name, so the request can only
/// ever be answered by the interception.
pub const DOCUMENT_URL: &str = "https://render-pdf.invalid/document.pdf";

/// Time for the compositor to paint after the viewer selects and fits the page.
pub const DEFAULT_SETTLE_MS: u64 = 2_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenderPdfPageInput {
    /// The PDF, base64. At most `render_pdf_max_bytes` once decoded.
    pub pdf: String,
    /// 1-based page number. A page past the end draws the last page again,
    /// so a caller walking pages stops when two captures repeat.
    #[schemars(range(min = 1))]
    pub page: u32,
    /// `jpeg` (default, compressed with the configured quality) or `png`
    /// (lossless).
    #[serde(default)]
    pub format: Option<String>,
    /// Milliseconds to wait after the viewer selects and fits the page. Default
    /// 2000; held to `max_timeout_ms`.
    #[serde(default)]
    pub settle_ms: Option<u64>,
    /// Budget for loading the page, in milliseconds. Default
    /// `default_timeout_ms`, held to `max_timeout_ms`.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RenderPdfPageDetails {
    /// The page asked for.
    #[schemars(range(min = 1))]
    pub page: u32,
    /// Decoded size of the PDF.
    pub pdf_bytes: u64,
    pub width: u32,
    pub height: u32,
    /// PDF responses acknowledged by CDP Fetch on the render page.
    pub requests_fulfilled: u64,
    /// Blocks acknowledged by CDP Fetch on the render page. Excludes proxy failures.
    pub requests_blocked: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RenderPdfPageOutput {
    /// An image block and a text line, as `browser::screenshot` returns.
    pub content: Vec<ContentBlock>,
    pub details: RenderPdfPageDetails,
}

/// What the render context does with one intercepted request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intercept {
    /// Answer it with the caller's PDF.
    Fulfill,
    /// Fail it; it never leaves the browser.
    Fail,
}

/// The request rule: a `GET` of exactly [`DOCUMENT_URL`] gets the PDF, and
/// everything else fails. CDP reports a request's URL without its fragment,
/// so the `#page=` the viewer reads is not part of the comparison.
pub fn intercept_for(method: &str, url: &str) -> Intercept {
    if method.eq_ignore_ascii_case("GET") && url == DOCUMENT_URL {
        Intercept::Fulfill
    } else {
        Intercept::Fail
    }
}

/// The address the page is opened at: the document, with the page number in
/// the fragment, which is how Chromium's PDF viewer is told the page.
pub fn page_url(page: u32) -> String {
    format!("{DOCUMENT_URL}#page={page}&view=Fit")
}

/// Refuse a page number that is not a page.
pub fn check_page(page: u32) -> Result<u32, String> {
    if page == 0 {
        return Err("page numbers are 1-based; 0 is not a page".to_string());
    }
    Ok(page)
}

/// Decode `pdf`, refusing more than `max_bytes` decoded.
///
/// The length is checked on the encoded text first, so an oversized input is
/// refused before it is decoded, and again on the decoded bytes, which are
/// exact. ASCII whitespace, as a line-wrapping encoder writes, is ignored.
pub fn decode_pdf(encoded: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let too_large = || {
        format!(
            "pdf is larger than the {max_bytes} byte limit (`render_pdf_max_bytes` in this \
             worker's configuration)"
        )
    };
    let text: Cow<'_, str> = if encoded.bytes().any(|b| b.is_ascii_whitespace()) {
        Cow::Owned(
            encoded
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect(),
        )
    } else {
        Cow::Borrowed(encoded)
    };
    // Four characters carry three bytes, and at most two of those are padding.
    let at_least = (text.len() as u64 / 4).saturating_mul(3).saturating_sub(2);
    if at_least > max_bytes {
        return Err(too_large());
    }
    let bytes = STANDARD
        .decode(text.as_bytes())
        .map_err(|e| format!("pdf is not valid base64: {e}"))?;
    if bytes.is_empty() {
        return Err("pdf is empty".to_string());
    }
    if bytes.len() as u64 > max_bytes {
        return Err(too_large());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_document_request_is_fulfilled() {
        assert_eq!(intercept_for("GET", DOCUMENT_URL), Intercept::Fulfill);
        assert_eq!(intercept_for("get", DOCUMENT_URL), Intercept::Fulfill);
        for url in [
            "https://render-pdf.invalid/",
            "https://render-pdf.invalid/document.pdf?x=1",
            "https://render-pdf.invalid/other.pdf",
            "http://render-pdf.invalid/document.pdf",
            "https://example.com/document.pdf",
            "http://127.0.0.1:8080/",
            "file:///etc/passwd",
            "data:text/html,hi",
            "chrome-extension://abc/index.html",
        ] {
            assert_eq!(intercept_for("GET", url), Intercept::Fail, "{url}");
        }
        assert_eq!(intercept_for("POST", DOCUMENT_URL), Intercept::Fail);
        assert_eq!(intercept_for("HEAD", DOCUMENT_URL), Intercept::Fail);
    }

    #[test]
    fn the_page_rides_in_the_fragment_of_the_one_answered_address() {
        let url = page_url(3);
        assert_eq!(
            url,
            "https://render-pdf.invalid/document.pdf#page=3&view=Fit"
        );
        let without_fragment = url.split('#').next().unwrap();
        assert_eq!(intercept_for("GET", without_fragment), Intercept::Fulfill);
    }

    #[test]
    fn page_zero_is_refused() {
        let schema = serde_json::to_value(schemars::schema_for!(RenderPdfPageInput)).unwrap();
        assert_eq!(schema["properties"]["page"]["minimum"], 1.0);
        let err = check_page(0).expect_err("0 is not a page");
        assert!(err.contains("1-based"), "{err}");
        assert_eq!(check_page(1), Ok(1));
        assert_eq!(check_page(400), Ok(400));
    }

    #[test]
    fn input_is_decoded_from_base64() {
        let pdf = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n";
        let encoded = STANDARD.encode(pdf);
        assert_eq!(decode_pdf(&encoded, 1024).unwrap(), pdf);
        // A line-wrapped encoder's output decodes the same.
        let wrapped = format!("{}\n{}\r\n", &encoded[..8], &encoded[8..]);
        assert_eq!(decode_pdf(&wrapped, 1024).unwrap(), pdf);
    }

    #[test]
    fn bad_or_empty_input_is_refused() {
        let err = decode_pdf("not base64!", 1024).expect_err("invalid");
        assert!(err.contains("not valid base64"), "{err}");
        let err = decode_pdf("", 1024).expect_err("empty");
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn input_over_the_limit_is_refused() {
        let at_limit = STANDARD.encode(vec![b'x'; 100]);
        assert_eq!(decode_pdf(&at_limit, 100).unwrap().len(), 100);

        let over = STANDARD.encode(vec![b'x'; 101]);
        let err = decode_pdf(&over, 100).expect_err("over the limit");
        assert!(err.contains("render_pdf_max_bytes"), "{err}");
        assert!(err.contains("100 byte limit"), "{err}");

        // Far over: refused from the encoded length, before decoding.
        let huge = "A".repeat(4 * 1024 * 1024);
        let err = decode_pdf(&huge, 1024).expect_err("far over");
        assert!(err.contains("render_pdf_max_bytes"), "{err}");
    }
}
