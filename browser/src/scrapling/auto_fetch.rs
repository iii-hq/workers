//! `browser::auto-fetch`: when the plain HTTP page needs Chromium (spec 06).

use std::future::Future;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::scrapling::documents;
use crate::scrapling::dom::{self, Doc};
use crate::scrapling::markdown;
use crate::scrapling::page::{self, PageData};
use crate::scrapling::raw_browser::cloudflare_challenge_type;
use crate::scrapling::schemas;

/// Spec rule 7: how most bot-check vendors serve their pages.
const REFUSED_STATUSES: [u16; 2] = [403, 503];
/// Spec rule 8 thresholds: V is visible characters, B the HTML's length in bytes.
const SHELL_EMPTY: usize = 60;
const SHELL_THIN: usize = 300;
const SHELL_MAX: usize = 1_500;
const SHELL_HEAVY_BYTES: usize = 20_000;
/// A larger page is not parsed: a shell is small, and a 32 MiB page took 4 GB to parse.
const PARSE_MAX: usize = 1 << 20;
/// Characters of Chromium's error that the warning carries; a page can write that text.
const ERROR_MAX: usize = 300;

/// Why the HTTP page went to Chromium.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escalation {
    Shell,
    Refused,
}

/// Spec rule 9: non-whitespace characters of the `main_content_only` text render, `None` over `PARSE_MAX`.
pub fn visible_chars(html: &str) -> Option<usize> {
    (html.len() <= PARSE_MAX).then(|| dom::parse(html).map_or(0, doc_visible_chars))
}

/// Markup as Chromium serializes it: every attribute value is in double quotes and every tag is closed.
/// An unclosed one, which only raw text can hold, runs to the end: that keeps the search linear.
static MARKUP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?isx) <!--.*?(?:-->|\z)
        | <script[\s>].*?(?:</script>|\z) | <style[\s>].*?(?:</style>|\z) | <noscript[\s>].*?(?:</noscript>|\z)
        | <[a-z/!](?:[^>"]|"[^"]*(?:"|\z))*(?:>|\z)"#,
    )
    .expect("valid regex")
});

/// The text of a page that is too large to parse. Hidden text counts too.
fn chars_outside_markup(html: &str) -> usize {
    let text = MARKUP.split(html).flat_map(str::chars);
    text.filter(|c| !c.is_whitespace()).count()
}

fn doc_visible_chars(mut doc: Doc) -> usize {
    // The render also takes `font-size:0.9em` and `min-width:0` for hidden, so drop the styles that do not hide.
    let ids: Vec<_> = doc.tree.descendants(doc.tree.root()).collect();
    for id in ids {
        if doc
            .tree
            .attribute(id, "style")
            .is_some_and(|style| !hides(style))
        {
            doc.tree.remove_attribute(id, "style");
        }
    }
    markdown::render(&doc, "text", None, true).map_or(0, |text| {
        text.chars().filter(|c| !c.is_whitespace()).count()
    })
}

/// A hidden-style match that is a whole property with a whole value.
fn hides(style: &str) -> bool {
    markdown::HIDDEN_STYLE_SUBSTRINGS.iter().any(|hidden| {
        style.match_indices(hidden).any(|(at, _)| {
            !style[..at].ends_with('-')
                && !style[at + hidden.len()..].starts_with(|c: char| c == '.' || c.is_ascii_digit())
        })
    })
}

/// Spec rules 6 to 8: `Refused` is checked before `Shell`, on any status.
pub fn escalation(page: &PageData) -> Option<Escalation> {
    let html_type = page
        .headers
        .get("content-type")
        .and_then(|value| value.as_str())
        .is_some_and(|value| value.to_ascii_lowercase().contains("html"));
    if !html_type || documents::is_document(page) {
        return None;
    }
    let status = page.status.unwrap_or(0);
    if REFUSED_STATUSES.contains(&status) || cloudflare_challenge_type(&page.html).is_some() {
        return Some(Escalation::Refused);
    }
    if !(200..400).contains(&status) || page.html.len() > PARSE_MAX {
        return None;
    }
    let doc = dom::parse(&page.html).ok()?;
    doc.first_by_tag("script")?;
    let (v, b) = (doc_visible_chars(doc), page.html.len());
    (v < SHELL_EMPTY
        || (v < SHELL_THIN && v * 100 < b * 3)
        || (v < SHELL_MAX && b > SHELL_HEAVY_BYTES && v * 100 < b))
        .then_some(Escalation::Shell)
}

/// Spec rule 11: whether the Chromium page replaces the HTTP page.
pub fn keep_rendered(why: Escalation, fetched: &PageData, rendered: &PageData) -> bool {
    if cloudflare_challenge_type(&rendered.html).is_some() {
        return false;
    }
    // A refusal too large to parse says nothing about its text, so the Chromium page decides.
    let before = visible_chars(&fetched.html).unwrap_or(0);
    let after =
        visible_chars(&rendered.html).unwrap_or_else(|| chars_outside_markup(&rendered.html));
    match why {
        Escalation::Shell => {
            rendered.status.is_none_or(|status| status < 400)
                && after > 0
                && after * 10 >= before * 8
        }
        Escalation::Refused => after > before.max(200),
    }
}

/// Spec rule 12: the one warning when the HTTP page is kept after an escalation.
pub fn fallback_warning(why: Escalation, error: Option<&str>) -> String {
    let lead = match why {
        Escalation::Shell => "the HTTP page looks like a JavaScript shell",
        Escalation::Refused => "the site refused the HTTP request",
    };
    let outcome = match (error, why) {
        (Some(e), _) => {
            let e: String = e.chars().take(ERROR_MAX).collect();
            format!(", but Chromium failed: {e}")
        }
        (None, Escalation::Shell) => ", but the Chromium page was no better".to_string(),
        (None, Escalation::Refused) => {
            ", and the Chromium page was refused too or had little text".to_string()
        }
    };
    format!("{lead}{outcome}. This is the HTTP page.")
}

/// The page kept, the tier that produced it (`"http"` or `"dynamic"`), and the rule 12 warning.
#[derive(Debug)]
pub struct AutoPage {
    pub page: PageData,
    pub tier: &'static str,
    pub warning: Option<String>,
}

/// Spec rule 2: only the keys the request schema declares reach either tier.
pub fn request(payload: &Value) -> Value {
    let declared = &schemas::auto_fetch_request()["properties"];
    Value::Object(
        payload
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| declared.get(key.as_str()).is_some())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

/// Spec rules 5, 10 to 13: HTTP first; Chromium once, only when the HTTP page escalates.
pub async fn run<H, B, BF>(http: H, browser: B) -> Result<AutoPage, String>
where
    H: Future<Output = Result<PageData, String>>,
    B: FnOnce() -> BF,
    BF: Future<Output = Result<PageData, String>>,
{
    let page = http.await?;
    let Some(why) = escalation(&page) else {
        return Ok(AutoPage {
            page,
            tier: "http",
            warning: None,
        });
    };
    let warning = match browser().await {
        Ok(rendered) if keep_rendered(why, &page, &rendered) => {
            return Ok(AutoPage {
                page: rendered,
                tier: "dynamic",
                warning: None,
            });
        }
        Ok(_) => fallback_warning(why, None),
        Err(error) => fallback_warning(why, Some(&error)),
    };
    Ok(AutoPage {
        page,
        tier: "http",
        warning: Some(warning),
    })
}

/// Spec rule 14: a kept HTTP document is converted as `browser::fetch` converts it, only with `format`.
pub fn converts_document(fetched: &AutoPage, request: &Value) -> bool {
    fetched.tier == "http"
        && matches!(
            request.get("format").and_then(Value::as_str),
            Some("markdown" | "text")
        )
        && documents::is_document(&fetched.page)
}

/// Spec rule 14: the one-URL fetch envelope, then `tier`, then `warnings` when present.
pub fn serialize(
    fetched: &AutoPage,
    request: &Value,
    body_budget: Option<usize>,
) -> Result<Value, String> {
    let mut out = page::serialize_page(
        &fetched.page,
        request,
        page::include_html(request),
        body_budget,
    )?;
    out["tier"] = json!(fetched.tier);
    if let Some(warning) = &fetched.warning {
        out["warnings"] = json!([warning]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn html_page(status: u16, html: &str) -> PageData {
        PageData {
            status: Some(status),
            html: html.into(),
            headers: [(
                "content-type".to_string(),
                json!("text/html; charset=utf-8"),
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn visible_chars_counts_body_text_only() {
        assert_eq!(
            visible_chars(
                "<html><head><title>Title</title></head><body><p>a b</p><script>x()</script><noscript>nn</noscript><div style=\"display:none\">h</div></body></html>"
            ),
            Some(2)
        );
        assert_eq!(visible_chars("<p>abc</p>"), Some(3)); // a fragment: body_or_root falls back to the root
        for (style, chars) in [
            ("font-size:0.9em", 3),
            ("display:flex;min-width:0", 3),
            ("opacity: 0.95", 3),
            ("opacity:0;transition:opacity .3s", 0),
            ("min-width:0;height:0", 0),
            ("font-size: 0", 0),
        ] {
            let html = format!(r#"<body><main style="{style}"><p>abc</p></main></body>"#);
            assert_eq!(visible_chars(&html), Some(chars), "{style}");
        }
    }

    #[test]
    fn a_document_served_as_html_never_escalates() {
        let mut page = html_page(403, "%PDF-1.7");
        assert_eq!(escalation(&page), Some(Escalation::Refused));
        page.raw = Some(b"%PDF-1.7".to_vec());
        assert_eq!(escalation(&page), None);
    }

    #[test]
    fn a_chromium_page_over_the_parse_limit_is_kept_only_for_its_text() {
        let (x, text) = ("x".repeat(PARSE_MAX), "a ".repeat(201));
        let refused = html_page(403, "<p>Forbidden</p>");
        let keeps = |body: &str| {
            let rendered = html_page(200, &format!("<html><body>{body}</body></html>"));
            assert!(rendered.html.len() > PARSE_MAX);
            assert_eq!(escalation(&rendered), None); // never a shell
            keep_rendered(Escalation::Refused, &refused, &rendered)
        };
        for large in [
            format!("<!--{x}-->"),
            format!("<script>'<p>'{x}</script>"),
            format!("<style>{x}</style>"),
            format!("<noscript>{x}</noscript>"),
            format!(r#"<img src="data:image/png;base64,{x}">"#),
            format!(r#"<div title="<script> <!-- > {x}"></div>"#),
            format!("<svg>{}</svg>", "<path d=\"M0 0\"></path>".repeat(60_000)),
        ] {
            let start = &large[..20];
            assert!(!keeps(&large), "no text: {start}");
            assert!(
                keeps(&format!("{large}<p>{text}</p>")),
                "text after: {start}"
            );
            assert!(
                keeps(&format!("<p>{text}</p>{large}")),
                "text before: {start}"
            );
        }
    }

    #[test]
    fn a_refused_page_over_the_parse_limit_leaves_the_choice_to_chromium() {
        let refused = html_page(403, &"<li>a".repeat(PARSE_MAX / 4));
        let text = |n: usize| html_page(200, &format!("<p>{}</p>", "a".repeat(n)));
        assert!(keep_rendered(Escalation::Refused, &refused, &text(201)));
        assert!(!keep_rendered(Escalation::Refused, &refused, &text(200)));
    }

    #[test]
    fn counting_outside_markup_is_linear() {
        let at = std::time::Instant::now();
        for open in [
            "<!--<style></style><a ",
            "<a \"<b>",
            "<style><!--",
            "<script <a>",
            "<b>",
        ] {
            chars_outside_markup(&open.repeat((8 << 20) / open.len()));
        }
        assert!(at.elapsed().as_secs() < 30, "{:?}", at.elapsed());
    }

    #[test]
    fn shells_are_html_pages_with_scripts_and_little_text() {
        let page = |body: String| {
            escalation(&html_page(
                200,
                &format!("<html><body>{body}</body></html>"),
            ))
        };
        assert_eq!(
            page(r#"<div id="root"></div><script src="/app.js"></script>"#.into()),
            Some(Escalation::Shell)
        );
        assert_eq!(
            page(format!("<p>{}</p><script></script>", "a".repeat(59))),
            Some(Escalation::Shell)
        );
        assert_eq!(
            page(format!("<p>{}</p><script></script>", "a".repeat(60))),
            None
        );
        assert_eq!(
            page(format!(
                "<p>{}</p><script>var d=[{}];</script>",
                "word ".repeat(20),
                "{\"t\":\"q\"},".repeat(400)
            )),
            Some(Escalation::Shell)
        );
        assert_eq!(
            page(format!(
                "<p>{}</p><script>{}</script>",
                "word ".repeat(100),
                "x".repeat(50_000)
            )),
            Some(Escalation::Shell)
        );
        assert_eq!(
            page(format!(
                "<p>{}</p><script>{}</script>",
                "word ".repeat(1500),
                "x".repeat(50_000)
            )),
            None
        );
        assert_eq!(
            page(format!(
                "<p>{}</p><script src=\"/a.js\"></script>",
                "word ".repeat(30)
            )),
            None
        );
        assert_eq!(
            page(format!("<p>{}</p><script></script>", "word ".repeat(200))),
            None
        );
        // static chrome around an empty mount point: V 150, B 631, an accepted miss (spec Reference)
        assert_eq!(
            page(format!(
                "<header>{}</header><div id=\"root\"></div><script>{}</script>",
                "a".repeat(150),
                "x".repeat(400)
            )),
            None
        );
        assert_eq!(page("<p>Hi</p>".into()), None);
        assert_eq!(
            escalation(&html_page(
                404,
                "<html><body><script></script></body></html>"
            )),
            None
        );
    }

    #[test]
    fn refusals_are_403_503_or_a_cloudflare_challenge() {
        assert_eq!(
            escalation(&html_page(
                403,
                "<html><body><p>Forbidden</p></body></html>"
            )),
            Some(Escalation::Refused)
        );
        assert_eq!(
            escalation(&html_page(503, "<html><body></body></html>")),
            Some(Escalation::Refused)
        );
        assert_eq!(
            escalation(&html_page(
                200,
                "<html><body><script>/* cType: 'managed' */</script><p>Verifying</p></body></html>"
            )),
            Some(Escalation::Refused)
        );
        let turnstile = format!(
            "<html><body><p>{}</p><script src=\"https://challenges.cloudflare.com/turnstile/v0/api.js\"></script></body></html>",
            "word ".repeat(100)
        );
        assert_eq!(escalation(&html_page(200, &turnstile)), None);
        for status in [401, 429] {
            assert_eq!(
                escalation(&html_page(
                    status,
                    "<html><body><script></script></body></html>"
                )),
                None
            );
        }
        // spec rule 7 reads no words: a 200 check page with neither sign is not refused; with a script it is a shell
        let check = "<h1>One more step</h1><p>Please confirm you are a person to continue.</p>";
        assert_eq!(
            escalation(&html_page(
                200,
                &format!("<html><body>{check}</body></html>")
            )),
            None
        );
        assert_eq!(
            escalation(&html_page(
                200,
                &format!("<html><body>{check}<script src=\"/c.js\"></script></body></html>")
            )),
            Some(Escalation::Shell)
        );
    }

    #[test]
    fn only_html_answers_escalate() {
        let page = |ct: Option<&str>, status: u16, body: &str| PageData {
            status: Some(status),
            html: body.into(),
            headers: ct
                .map(|ct| ("content-type".to_string(), json!(ct)))
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let shell =
            r#"<html><body><div id="root"></div><script src="/app.js"></script></body></html>"#;
        assert_eq!(
            escalation(&page(
                Some("application/json"),
                403,
                "{\"error\":\"forbidden\"}"
            )),
            None
        );
        assert_eq!(
            escalation(&page(
                Some("application/json"),
                200,
                "{\"html\":\"<script>x</script>\"}"
            )),
            None
        );
        assert_eq!(
            escalation(&page(Some("application/pdf"), 200, "%PDF-1.7")),
            None
        );
        assert_eq!(escalation(&page(None, 200, shell)), None);
        assert_eq!(
            escalation(&page(Some("APPLICATION/XHTML+XML"), 200, shell)),
            Some(Escalation::Shell)
        );
    }

    #[test]
    fn rendered_page_is_kept_only_when_it_is_better() {
        let p = |n: usize| {
            html_page(
                200,
                &format!("<html><body><p>{}</p></body></html>", "a".repeat(n)),
            )
        };
        let challenge = html_page(
            200,
            &format!(
                "<html><body><script>/* cType: 'managed' */</script><p>{}</p></body></html>",
                "a".repeat(5000)
            ),
        );
        assert!(keep_rendered(Escalation::Shell, &p(100), &p(80)));
        assert!(!keep_rendered(Escalation::Shell, &p(100), &p(79)));
        assert!(!keep_rendered(Escalation::Shell, &p(0), &p(0)));
        assert!(keep_rendered(Escalation::Shell, &p(0), &p(1)));
        assert!(!keep_rendered(Escalation::Shell, &p(10), &challenge));
        assert!(keep_rendered(Escalation::Refused, &p(10), &p(201)));
        assert!(!keep_rendered(Escalation::Refused, &p(10), &p(200)));
        assert!(!keep_rendered(Escalation::Refused, &p(300), &p(300)));
        assert!(keep_rendered(Escalation::Refused, &p(300), &p(301)));
        assert!(!keep_rendered(Escalation::Refused, &p(10), &challenge));
        // A good answer is not replaced by an error page. A refused one can be: some sites serve the app with a 403.
        let denied = PageData {
            status: Some(403),
            ..p(500)
        };
        assert!(!keep_rendered(Escalation::Shell, &p(0), &denied));
        assert!(keep_rendered(Escalation::Refused, &p(10), &denied));
    }

    #[test]
    fn fallback_warnings_say_why() {
        assert_eq!(
            fallback_warning(Escalation::Shell, Some("boom")),
            "the HTTP page looks like a JavaScript shell, but Chromium failed: boom. This is the HTTP page."
        );
        assert_eq!(
            fallback_warning(Escalation::Refused, Some("boom")),
            "the site refused the HTTP request, but Chromium failed: boom. This is the HTTP page."
        );
        assert_eq!(
            fallback_warning(Escalation::Shell, None),
            "the HTTP page looks like a JavaScript shell, but the Chromium page was no better. This is the HTTP page."
        );
        assert_eq!(
            fallback_warning(Escalation::Refused, None),
            "the site refused the HTTP request, and the Chromium page was refused too or had little text. This is the HTTP page."
        );
        let long = fallback_warning(Escalation::Shell, Some(&"é".repeat(1_000_000)));
        assert!(long.chars().count() < 450, "{}", long.len());
    }

    async fn ok(page: PageData) -> Result<PageData, String> {
        Ok(page)
    }

    async fn fail(error: &'static str) -> Result<PageData, String> {
        Err(error.into())
    }

    const SHELL: &str =
        r#"<html><body><div id="root"></div><script src="/app.js"></script></body></html>"#;

    #[test]
    fn request_keeps_only_declared_keys() {
        let kept = request(
            &json!({"url": "https://e.com/", "format": "text", "timeout": 5, "cookies": {"a": "b"},
            "headers": {"x": "y"}, "proxy": "http://p:1", "cdp_url": "ws://h/", "urls": ["https://e.com/"], "network_idle": false}),
        );
        assert_eq!(kept, json!({"url": "https://e.com/", "format": "text"}));
        assert_eq!(request(&json!("not an object")), json!({}));
    }

    #[tokio::test]
    async fn a_plain_page_never_starts_chromium() {
        let started = std::cell::Cell::new(false);
        let out = run(
            ok(html_page(200, "<html><body><p>Hi</p></body></html>")),
            || {
                started.set(true);
                fail("unused")
            },
        )
        .await
        .unwrap();
        assert_eq!(
            (out.tier, out.warning.as_deref(), started.get()),
            ("http", None, false)
        );
    }

    #[tokio::test]
    async fn an_http_error_is_returned_unchanged_without_chromium() {
        let started = std::cell::Cell::new(false);
        for error in [
            "transport error fetching https://e.com/: connection reset",
            "address 10.0.0.1 is in private range",
        ] {
            let out = run(fail(error), || {
                started.set(true);
                fail("unused")
            })
            .await;
            assert_eq!(out.unwrap_err(), error);
        }
        assert!(!started.get());
    }

    #[tokio::test]
    async fn a_shell_is_rendered_or_falls_back_with_a_warning() {
        let out = run(ok(html_page(200, SHELL)), || {
            ok(html_page(
                200,
                "<html><body><p>rendered text</p></body></html>",
            ))
        })
        .await
        .unwrap();
        assert_eq!(
            (
                out.tier,
                out.page.html.contains("rendered text"),
                out.warning
            ),
            ("dynamic", true, None)
        );
        let out = run(ok(html_page(200, SHELL)), || fail("no chromium"))
            .await
            .unwrap();
        assert_eq!((out.tier, out.page.html.as_str()), ("http", SHELL));
        assert_eq!(
            out.warning.as_deref(),
            Some(
                "the HTTP page looks like a JavaScript shell, but Chromium failed: no chromium. This is the HTTP page."
            )
        );
    }

    #[tokio::test]
    async fn a_refusal_that_stays_refused_keeps_the_http_page() {
        let challenge = html_page(
            200,
            "<html><body><script>/* cType: 'managed' */</script></body></html>",
        );
        let out = run(
            ok(html_page(403, "<html><body><p>Forbidden</p></body></html>")),
            || ok(challenge),
        )
        .await
        .unwrap();
        assert_eq!((out.tier, out.page.status), ("http", Some(403)));
        assert_eq!(
            out.warning,
            Some(fallback_warning(Escalation::Refused, None))
        );
    }

    #[test]
    fn only_an_http_document_with_format_is_converted() {
        let pdf = PageData {
            status: Some(200),
            url: "https://e.com/q3.pdf".into(),
            raw: Some(b"%PDF-1.7\n".to_vec()),
            headers: [("content-type".to_string(), json!("application/pdf"))]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let http = AutoPage {
            page: pdf,
            tier: "http",
            warning: None,
        };
        for format in ["markdown", "text"] {
            assert!(
                converts_document(&http, &json!({"format": format})),
                "{format}"
            );
        }
        assert!(!converts_document(&http, &json!({})));
        assert!(!converts_document(&http, &json!({"format": "html"})));
        let plain = AutoPage {
            page: html_page(200, "<html><body><p>Hi</p></body></html>"),
            tier: "http",
            warning: None,
        };
        assert!(!converts_document(&plain, &json!({"format": "markdown"})));
        let dynamic = AutoPage {
            tier: "dynamic",
            ..http
        };
        assert!(!converts_document(&dynamic, &json!({"format": "markdown"})));
    }

    #[test]
    fn serialize_adds_tier_then_warnings_last() {
        let out = serialize(
            &AutoPage {
                page: html_page(200, "<html><body><p>Hi</p></body></html>"),
                tier: "http",
                warning: None,
            },
            &json!({"format": "text"}),
            None,
        )
        .unwrap();
        assert_eq!(out["content"], "Hi");
        assert_eq!(out.as_object().unwrap().keys().next_back().unwrap(), "tier");
        assert!(out.get("warnings").is_none());
    }

    #[test]
    fn serialize_keeps_the_safe_body_budget() {
        let long = html_page(
            200,
            &format!("<html><body><p>{}</p></body></html>", "a".repeat(100_000)),
        );
        let out = serialize(
            &AutoPage {
                page: long,
                tier: "dynamic",
                warning: Some("w".into()),
            },
            &json!({"format": "text"}),
            Some(page::SAFE_BODY_BUDGET),
        )
        .unwrap();
        let content = out["content"].as_str().unwrap();
        assert!(
            content.len() <= 65_536
                && content
                    .ends_with("[truncated; narrow with css_selector/selectors or fetch one URL]")
        );
        let keys: Vec<&String> = out.as_object().unwrap().keys().collect();
        assert_eq!(keys[keys.len() - 2..], ["tier", "warnings"]);
        assert_eq!(out["warnings"], json!(["w"]));
    }
}
