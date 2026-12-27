//! The shared fetch response envelope, mirroring `scrapling/src/core.py`'s
//! `serialize_page` (core.py:185-208).
//!
//! Every outbound function — `fetch`, `dynamic-fetch`, `stealthy-fetch`,
//! `session-fetch` and each page of `crawl` — returns this shape, so the
//! post-fetch half (inline extraction, markdown/text rendering, raw HTML) is
//! written once here and reuses the parse modules the worker already has.

use serde_json::{Map, Value, json};

use crate::scrapling::{
    crawl::{doc_links, document_base, normalize_link},
    dom, markdown,
    ops::extract::apply_selectors,
    text::normalize_space,
};

pub const SAFE_BODY_BUDGET: usize = 65_536;
const TRUNCATION_MARKER: &str = "[truncated; narrow with css_selector/selectors or fetch one URL]";
const METADATA_STRING_MAX: usize = 2_048;
const OG_MAX_KEYS: usize = 64;
const OG_KEY_MAX_BYTES: usize = 64;

/// What a fetch tier produces, independent of how it fetched.
///
/// `cookies` is a name -> value map for HTTP. Browser tiers preserve the
/// frozen worker's observable serialization quirk and return `{}`.
#[derive(Debug, Default, Clone)]
pub struct PageData {
    pub status: Option<u16>,
    pub url: String,
    pub headers: Map<String, Value>,
    pub cookies: Map<String, Value>,
    pub encoding: Option<String>,
    /// Outer HTML of the fetched document.
    pub html: String,
    /// Undecoded body, kept by the safe HTTP tier only when it starts with a signature `documents::binary_signature` knows (PDF, ZIP, OLE, RTF, gzip).
    pub raw: Option<Vec<u8>>,
    /// Markdown from `document::to-markdown`; when set, `serialize_page` uses it as `content`.
    pub document_markdown: Option<String>,
    pub captured_xhr: Vec<Value>,
}

/// Build the response envelope for one fetched page.
///
/// Key order follows `serialize_page`'s insertion order, which is NOT the
/// property order its JSON Schema declares: the base five, then `extracted`,
/// then `captured_xhr`, then `format` *before* `content`, then `html`, then
/// `metadata` and `links` (only when `include_metadata` / `include_links` is
/// `true`). With `serde_json/preserve_order` on, that order is what goes on the wire.
pub fn serialize_page(
    page: &PageData,
    payload: &Value,
    include_html: bool,
    body_budget: Option<usize>,
) -> Result<Value, String> {
    let mut out = Map::new();
    out.insert(
        "status".into(),
        page.status.map(|s| json!(s)).unwrap_or(Value::Null),
    );
    out.insert("url".into(), json!(page.url));
    out.insert("headers".into(), Value::Object(page.headers.clone()));
    out.insert("cookies".into(), Value::Object(page.cookies.clone()));
    out.insert(
        "encoding".into(),
        page.encoding
            .as_ref()
            .map(|e| json!(e))
            .unwrap_or(Value::Null),
    );

    // Parse at most once, and only when something actually needs the tree.
    let selectors = payload
        .get("selectors")
        .and_then(Value::as_array)
        .filter(|s| !s.is_empty());
    let fmt = payload
        .get("format")
        .and_then(Value::as_str)
        .filter(|f| matches!(*f, "markdown" | "text"));
    let (want_metadata, want_links) = (
        requested(payload, "include_metadata"),
        requested(payload, "include_links"),
    );
    let mut doc =
        if selectors.is_some() || fmt.is_some() || include_html || want_metadata || want_links {
            Some(dom::parse(&page.html)?)
        } else {
            None
        };
    // Read from the page as fetched, before safe cleanup and content scoping.
    let (metadata, links) = match doc.as_ref().filter(|_| want_metadata || want_links) {
        Some(raw) => {
            let base = document_base(raw, &page.url);
            (
                want_metadata.then(|| page_metadata(raw, &base)),
                want_links.then(|| doc_links(raw, &base)),
            )
        }
        None => (None, None),
    };
    // Safe mode cleans the page's own tree: nothing reads it as fetched after this point.
    if let (Some(_), Some(cleaned)) = (body_budget, doc.as_mut()) {
        let main_content_only = payload
            .get("main_content_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let explicit_selector = payload
            .get("css_selector")
            .and_then(Value::as_str)
            .is_some_and(|selector| !selector.is_empty());
        let inline_attributes: Vec<_> = cleaned
            .tree
            .descendants(cleaned.tree.root())
            .filter(|id| cleaned.tree.is_element(*id))
            .flat_map(|id| {
                cleaned
                    .tree
                    .attributes(id)
                    .iter()
                    .filter_map(move |attribute| {
                        let value = attribute.value.trim_start().to_ascii_lowercase();
                        let inline = value.starts_with("data:")
                            || value.starts_with("blob:")
                            || (attribute.name.eq_ignore_ascii_case("srcset")
                                && value.split(',').any(|candidate| {
                                    let candidate = candidate.trim_start();
                                    candidate.starts_with("data:") || candidate.starts_with("blob:")
                                }));
                        inline.then(|| (id, attribute.name.clone()))
                    })
            })
            .collect();
        for (id, name) in inline_attributes {
            cleaned.tree.remove_attribute(id, &name);
        }
        if main_content_only && !explicit_selector {
            let scope = cleaned
                .first_by_tag("main")
                .or_else(|| cleaned.first_by_tag("article"))
                .or_else(|| cleaned.first_by_tag("body"))
                .unwrap_or_else(|| cleaned.root());
            let scope_id = scope.id();
            markdown::sanitize_main_content(cleaned, scope_id);
            let drop_ids: Vec<_> = cleaned
                .tree
                .descendants(scope_id)
                .filter(|id| {
                    matches!(
                        cleaned.tree.node_name(*id),
                        Some("nav" | "aside" | "footer")
                    )
                })
                .collect();
            for id in drop_ids {
                cleaned.tree.remove_node(id);
            }
            let html = dom::outer_html(cleaned.element(scope_id).expect("scope survives cleanup"));
            // Free the page's tree before the scope's own is built.
            drop(doc.take());
            doc = Some(dom::parse(&html)?);
        } else if main_content_only {
            let root_id = cleaned.root().id();
            markdown::sanitize_main_content(cleaned, root_id);
        }
    }
    let doc = doc.as_ref();

    if let Some(specs) = selectors {
        let doc = doc.expect("parsed when selectors present");
        out.insert("extracted".into(), apply_selectors(doc, doc.root(), specs)?);
    }
    if !page.captured_xhr.is_empty() {
        return Err("Object of type Response is not JSON serializable".to_string());
    }
    if let Some(fmt) = fmt {
        let doc = doc.expect("parsed when format present");
        let main_content_only = body_budget.is_none()
            && payload
                .get("main_content_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let css_selector = payload.get("css_selector").and_then(Value::as_str);
        let content = match &page.document_markdown {
            Some(text) => text.clone(),
            None => markdown::render(doc, fmt, css_selector, main_content_only)?,
        };
        out.insert("format".into(), json!(fmt));
        out.insert("content".into(), json!(content));
    }
    if include_html {
        let doc = doc.expect("parsed when HTML is included");
        out.insert("html".into(), json!(dom::outer_html(doc.root())));
    }
    if let Some(metadata) = metadata {
        out.insert("metadata".into(), metadata);
    }
    if let Some(links) = links {
        out.insert("links".into(), json!(links));
    }
    if let Some(budget) = body_budget {
        budget_page_derived_fields(&mut out, budget);
    }
    Ok(Value::Object(out))
}

pub(crate) fn budget_page_derived_fields(out: &mut Map<String, Value>, budget: usize) {
    const REST: [&str; 4] = ["extracted", "content", "links", "html"];
    let mut remaining = budget;
    // At most half when another field needs the budget, so a page's tags never empty its content.
    let share = if REST.iter().any(|key| out.contains_key(*key)) {
        budget / 2
    } else {
        budget
    };
    if let Some(Value::Object(metadata)) = out.get_mut("metadata") {
        let mut fits = |value: &Value| {
            let len = value.as_str().map_or(0, str::len);
            let fits = budget - remaining + len <= share;
            if fits {
                remaining -= len;
            }
            fits
        };
        for value in metadata.values_mut() {
            match value {
                Value::Object(og) => og.retain(|_, value| fits(value)),
                value if !fits(value) => *value = Value::Null,
                _ => {}
            }
        }
    }
    for key in REST {
        match out.get_mut(key) {
            // A cut URL is a wrong URL: keep the leading whole ones, drop the rest unmarked.
            Some(Value::Array(links)) if key == "links" => {
                let kept = links
                    .iter()
                    .take_while(|link| {
                        let len = link.as_str().map_or(0, str::len);
                        remaining
                            .checked_sub(len)
                            .map(|left| remaining = left)
                            .is_some()
                    })
                    .count();
                links.truncate(kept);
            }
            Some(value) => budget_value(value, &mut remaining),
            None => {}
        }
    }
}

fn budget_value(value: &mut Value, remaining: &mut usize) {
    match value {
        Value::String(text) if text.len() > *remaining => {
            let prefix_budget = remaining.saturating_sub(TRUNCATION_MARKER.len());
            let mut end = prefix_budget.min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            if *remaining >= TRUNCATION_MARKER.len() {
                text.truncate(end);
                text.push_str(TRUNCATION_MARKER);
            } else {
                let mut end = (*remaining).min(text.len());
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
            }
            *remaining = 0;
        }
        Value::String(text) => *remaining -= text.len(),
        Value::Array(values) => {
            for value in values {
                budget_value(value, remaining);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                budget_value(value, remaining);
            }
        }
        _ => {}
    }
}

/// `include_html` after the caller-specific default precedence has already
/// been applied. Crawl deliberately passes only its request value.
pub fn include_html(payload: &Value) -> bool {
    requested(payload, "include_html")
}

/// A flag is on only when its JSON value is `true`.
fn requested(payload: &Value, key: &str) -> bool {
    payload.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// `title`, `description`, `language`, `canonical_url` and `og` of the page as
/// fetched; every string is cut to `METADATA_STRING_MAX` bytes in every mode.
pub fn page_metadata(doc: &dom::Doc, base: &str) -> Value {
    let text = |value: &str| Some(normalize_space(value)).filter(|value| !value.is_empty());
    let title = doc
        .first_by_tag("head")
        .and_then(|head| {
            dom::descendant_elements(head)
                .into_iter()
                .find(|element| element.name() == "title")
        })
        .and_then(|title| text(&dom::get_all_text(title, "", false, &[], false)));
    let language = doc
        .first_by_tag("html")
        .and_then(|html| html.attr("lang"))
        .and_then(text);
    let (mut description, mut canonical_url, mut og) = (None, None, Map::new());
    for element in dom::descendant_elements(doc.root()) {
        let content = || element.attr("content").and_then(text);
        match element.name() {
            "meta" => {
                if description.is_none()
                    && element
                        .attr("name")
                        .is_some_and(|name| name.trim().eq_ignore_ascii_case("description"))
                {
                    description = content();
                }
                let name = element
                    .attr("property")
                    .or_else(|| element.attr("name"))
                    .unwrap_or("")
                    .trim();
                if let Some(key) = name
                    .get(..3)
                    .filter(|prefix| prefix.eq_ignore_ascii_case("og:"))
                    .map(|_| name[3..].to_ascii_lowercase())
                    && !key.is_empty()
                    && key.len() <= OG_KEY_MAX_BYTES
                    && !og.contains_key(&key)
                    && og.len() < OG_MAX_KEYS
                    && let Some(value) = content()
                {
                    og.insert(key, Value::String(value));
                }
            }
            "link"
                if canonical_url.is_none()
                    && element.attr("rel").is_some_and(|rel| {
                        rel.split_ascii_whitespace()
                            .any(|token| token.eq_ignore_ascii_case("canonical"))
                    }) =>
            {
                canonical_url = element
                    .attr("href")
                    .and_then(|href| normalize_link(base, href))
                    .filter(|url| url.len() <= METADATA_STRING_MAX);
            }
            _ => {}
        }
    }
    let title = title.or_else(|| og.get("title").and_then(Value::as_str).map(str::to_owned));
    let mut metadata = json!({
        "title": title,
        "description": description,
        "language": language,
        "canonical_url": canonical_url,
        "og": og,
    });
    // Each string gets its own allowance, so one long value never empties the rest.
    for value in metadata
        .as_object_mut()
        .expect("built as an object")
        .values_mut()
    {
        match value {
            Value::Object(og) => og
                .values_mut()
                .for_each(|value| budget_value(value, &mut { METADATA_STRING_MAX })),
            value => budget_value(value, &mut { METADATA_STRING_MAX }),
        }
    }
    metadata
}

/// The bulk `urls` form: one entry per URL, in request order, where a failed
/// URL contributes `{url, error}` instead of sinking the whole batch
/// (handlers.py:26-42).
pub fn bulk_results(results: Vec<Result<Value, (String, String)>>) -> Value {
    let items: Vec<Value> = results
        .into_iter()
        .map(|r| match r {
            Ok(v) => v,
            Err((url, error)) => json!({"url": url, "error": error}),
        })
        .collect();
    json!({ "results": items })
}

/// Read the request's target(s): either a single `url` or a bulk `urls` list.
/// Mirrors handlers.py:20-22, including its error text.
pub fn targets(payload: &Value) -> Result<(Vec<String>, bool), String> {
    if let Some(list) = payload.get("urls").and_then(Value::as_array) {
        let urls: Vec<String> = list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if !urls.is_empty() {
            return Ok((urls, true));
        }
    }
    match payload.get("url").and_then(Value::as_str) {
        Some(u) if !u.is_empty() => Ok((vec![u.to_string()], false)),
        _ => Err("provide `url` or `urls`".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> PageData {
        PageData {
            status: Some(200),
            url: "https://example.com/".into(),
            headers: [("content-type".to_string(), json!("text/html"))]
                .into_iter()
                .collect(),
            cookies: [("sid".to_string(), json!("abc"))].into_iter().collect(),
            encoding: Some("utf-8".into()),
            html: "<html><head></head><body><h1>Hi</h1><a href=\"/x\">go</a></body></html>".into(),
            raw: None,
            document_markdown: None,
            captured_xhr: vec![],
        }
    }

    #[test]
    fn base_envelope_has_exactly_the_five_keys_in_order() {
        let out = serialize_page(&page(), &json!({}), false, None).unwrap();
        let keys: Vec<&str> = out
            .as_object()
            .unwrap()
            .keys()
            .map(|s| s.as_str())
            .collect();
        assert_eq!(keys, ["status", "url", "headers", "cookies", "encoding"]);
    }

    #[test]
    fn selectors_add_extracted() {
        let payload = json!({"selectors": [{"name": "title", "css": "h1"}]});
        let out = serialize_page(&page(), &payload, false, None).unwrap();
        assert_eq!(out["extracted"]["title"], json!("Hi"));
    }

    #[test]
    fn safe_main_content_prefers_first_main_and_removes_page_chrome() {
        let page = PageData {
            html: concat!(
                "<html><body><nav>Nav</nav><main><header><h1>Title</h1></header>",
                "<p>Main</p><aside>Aside</aside><footer>Footer</footer></main></body></html>"
            )
            .into(),
            ..page()
        };
        let out = serialize_page(
            &page,
            &json!({"format": "text", "main_content_only": true}),
            false,
            Some(65_536),
        )
        .unwrap();

        assert_eq!(out["content"], "Title\nMain");
    }

    #[test]
    fn safe_html_strips_inline_data_and_blob_uri_attributes() {
        let page = PageData {
            html: concat!(
                r#"<img src="data:image/png;base64,AAAA" alt="keep">"#,
                r#"<video poster="blob:https://example.com/id"></video>"#,
                r#"<a href="https://example.com/ok">ok</a>"#,
            )
            .into(),
            ..page()
        };
        let out = serialize_page(&page, &json!({}), true, Some(65_536)).unwrap();
        let html = out["html"].as_str().unwrap();

        assert!(!html.contains("data:"), "{html}");
        assert!(!html.contains("blob:"), "{html}");
        assert!(html.contains("alt=\"keep\""), "{html}");
        assert!(html.contains("href=\"https://example.com/ok\""), "{html}");
    }

    #[test]
    fn safe_html_strips_srcset_when_any_candidate_has_an_inline_uri() {
        let page = PageData {
            html: concat!(
                r#"<img srcset="https://example.com/a.png 1x, DaTa:image/png;base64,AAAA 2x" alt="data">"#,
                r#"<img srcset="https://example.com/b.png 1x, BLOB:https://example.com/id 2x" alt="blob">"#,
            )
            .into(),
            ..page()
        };
        let out = serialize_page(&page, &json!({}), true, Some(65_536)).unwrap();
        let html = out["html"].as_str().unwrap();

        assert!(!html.contains("srcset="), "{html}");
        assert!(html.contains("alt=\"data\""), "{html}");
        assert!(html.contains("alt=\"blob\""), "{html}");
    }

    #[test]
    fn safe_explicit_selector_takes_precedence_over_main_content_scope() {
        let page = PageData {
            html: "<html><head><title>Document title</title></head><body><main>Body</main></body></html>"
                .into(),
            ..page()
        };
        let out = serialize_page(
            &page,
            &json!({
                "format": "text",
                "main_content_only": true,
                "css_selector": "title",
            }),
            false,
            Some(65_536),
        )
        .unwrap();

        assert_eq!(out["content"], "Document title");
    }

    #[test]
    fn safe_budget_prioritizes_extracted_and_truncates_utf8_with_guidance() {
        let page = PageData {
            html: format!("<h1>ok</h1><p>{}</p>", "é".repeat(100)),
            ..page()
        };
        let out = serialize_page(
            &page,
            &json!({
                "selectors": [{"name": "title", "css": "h1"}],
                "format": "text",
            }),
            true,
            Some(80),
        )
        .unwrap();
        let marker = "[truncated; narrow with css_selector/selectors or fetch one URL]";

        assert_eq!(out["extracted"]["title"], "ok");
        assert_eq!(out["content"], format!("ok\n{}{}", "é".repeat(5), marker));
        assert_eq!(out["html"], "");
        let used = out["extracted"]["title"].as_str().unwrap().len()
            + out["content"].as_str().unwrap().len()
            + out["html"].as_str().unwrap().len();
        assert!(used <= 80, "page-derived body used {used} bytes");
    }

    #[test]
    fn safe_budget_handles_zero_and_sub_marker_limits() {
        for budget in [0, TRUNCATION_MARKER.len() - 1] {
            let out = serialize_page(
                &page(),
                &json!({
                    "selectors": [{"name": "title", "css": "h1"}],
                    "format": "text",
                }),
                true,
                Some(budget),
            )
            .unwrap();
            let used = out["extracted"]["title"].as_str().unwrap().len()
                + out["content"].as_str().unwrap().len()
                + out["html"].as_str().unwrap().len();

            assert!(used <= budget, "budget {budget} used {used} bytes: {out}");
        }
    }

    #[test]
    fn document_markdown_is_the_content_for_both_formats_and_obeys_the_budget() {
        let doc = PageData {
            html: String::new(),
            document_markdown: Some("# Report\n\nhello".into()),
            ..page()
        };
        for fmt in ["markdown", "text"] {
            let payload = json!({"format": fmt, "css_selector": "h1", "main_content_only": true});
            let out = serialize_page(&doc, &payload, false, Some(SAFE_BODY_BUDGET)).unwrap();
            assert_eq!(
                (out["format"].as_str(), out["content"].as_str()),
                (Some(fmt), Some("# Report\n\nhello"))
            );
        }
        assert!(
            serialize_page(&doc, &json!({}), false, Some(SAFE_BODY_BUDGET))
                .unwrap()
                .get("content")
                .is_none()
        );
        let long = PageData {
            document_markdown: Some("a".repeat(SAFE_BODY_BUDGET + 1)),
            ..doc
        };
        let out = serialize_page(
            &long,
            &json!({"format": "text"}),
            false,
            Some(SAFE_BODY_BUDGET),
        )
        .unwrap();
        let content = out["content"].as_str().unwrap();
        assert!(content.ends_with(TRUNCATION_MARKER));
        assert_eq!(content.len(), SAFE_BODY_BUDGET);
    }

    #[test]
    fn empty_selector_list_adds_nothing() {
        let out = serialize_page(&page(), &json!({"selectors": []}), false, None).unwrap();
        assert!(out.get("extracted").is_none());
    }

    #[test]
    fn captured_browser_responses_preserve_the_public_serialization_error() {
        let mut page = page();
        page.captured_xhr.push(json!({"status": 200}));
        assert_eq!(
            serialize_page(&page, &json!({}), false, None).unwrap_err(),
            "Object of type Response is not JSON serializable"
        );
    }

    #[test]
    fn a_page_past_the_node_cap_fails_the_call() {
        let mut page = page();
        page.html = "<br>".repeat(dom::MAX_NODES);
        assert_eq!(
            serialize_page(&page, &json!({"format": "markdown"}), false, None).unwrap_err(),
            "HTML not parsed: more than 2000000 nodes and attributes"
        );
    }

    #[test]
    fn format_emits_format_before_content() {
        let out = serialize_page(&page(), &json!({"format": "text"}), false, None).unwrap();
        let keys: Vec<&str> = out
            .as_object()
            .unwrap()
            .keys()
            .map(|s| s.as_str())
            .collect();
        let f = keys.iter().position(|k| *k == "format").unwrap();
        let c = keys.iter().position(|k| *k == "content").unwrap();
        assert!(
            f < c,
            "serialize_page inserts format before content: {keys:?}"
        );
        // Verified against the reference implementation: `op_to_markdown` in
        // text mode yields "Hi\ngo" for this HTML (the h1 is a block, so it
        // ends the line).
        assert_eq!(out["content"], json!("Hi\ngo"));
    }

    #[test]
    fn unsupported_format_is_ignored_not_an_error() {
        // core.py only renders for markdown|text; anything else falls through.
        let out = serialize_page(&page(), &json!({"format": "html"}), false, None).unwrap();
        assert!(out.get("content").is_none());
        assert!(out.get("format").is_none());
    }

    #[test]
    fn include_html_appends_libxml_serialized_html_last() {
        let mut page = page();
        page.html = "<p>Hi</p>".into();
        let out = serialize_page(&page, &json!({}), true, None).unwrap();
        let keys: Vec<&str> = out
            .as_object()
            .unwrap()
            .keys()
            .map(|s| s.as_str())
            .collect();
        assert_eq!(*keys.last().unwrap(), "html");
        assert_eq!(out["html"], json!("<html><body><p>Hi</p></body></html>"));
    }

    #[test]
    fn null_status_and_encoding_serialize_as_null() {
        let mut p = page();
        p.status = None;
        p.encoding = None;
        let out = serialize_page(&p, &json!({}), false, None).unwrap();
        assert_eq!(out["status"], Value::Null);
        assert_eq!(out["encoding"], Value::Null);
    }

    #[test]
    fn targets_prefers_urls_then_url_then_errors() {
        assert_eq!(
            targets(&json!({"urls": ["a", "b"]})).unwrap(),
            (vec!["a".to_string(), "b".to_string()], true)
        );
        assert_eq!(
            targets(&json!({"url": "a"})).unwrap(),
            (vec!["a".to_string()], false)
        );
        // an empty `urls` falls back to `url` rather than fetching nothing
        assert_eq!(
            targets(&json!({"urls": [], "url": "a"})).unwrap(),
            (vec!["a".to_string()], false)
        );
        assert_eq!(targets(&json!({})).unwrap_err(), "provide `url` or `urls`");
    }

    #[test]
    fn bulk_results_keeps_order_and_isolates_failures() {
        let out = bulk_results(vec![
            Ok(json!({"url": "a", "status": 200})),
            Err(("b".into(), "boom".into())),
        ]);
        assert_eq!(out["results"][0]["status"], json!(200));
        assert_eq!(out["results"][1], json!({"url": "b", "error": "boom"}));
    }

    const META_PAGE: &str = r#"<html lang=" en-GB "><head><title>  Hello
  World </title><base href="/docs/"><meta name="Description" content=" A  page "><link rel="alternate Canonical" href="guide#top"><meta property="og:title" content="OG T"><meta property="OG:Image" content="/i.png"><meta property="og:image" content="/second.png"><meta name="og:site_name" content="Site"><meta property="og:" content="no key"></head><body><nav><a href="intro">Intro</a></nav><main><p>Main</p><a href="other#x">again</a><a href=" #top">top</a><a href="">self</a><a href="mailto:a@b.c">m</a><a href="javascript:void(0)">j</a><a href="https://o.com/x">o</a></main></body></html>"#;

    fn meta_page_metadata() -> Value {
        json!({"title": "Hello World", "description": "A page", "language": "en-GB", "canonical_url": "https://example.com/docs/guide",
               "og": {"title": "OG T", "image": "/i.png", "site_name": "Site"}})
    }

    fn no_metadata() -> Value {
        json!({"title": null, "description": null, "language": null, "canonical_url": null, "og": {}})
    }

    #[test]
    fn page_metadata_reads_head_tags_and_og() {
        let doc = dom::parse(META_PAGE).unwrap();
        let base = crate::scrapling::crawl::document_base(&doc, "https://example.com/start");
        assert_eq!(base, "https://example.com/docs/");
        let meta = page_metadata(&doc, &base);
        assert_eq!(meta, meta_page_metadata());
        assert_eq!(
            meta.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["title", "description", "language", "canonical_url", "og"]
        );
    }

    #[test]
    fn page_metadata_falls_back_to_og_title_and_ignores_body_titles() {
        let doc = dom::parse(
            r#"<html lang="  "><head><title> </title><meta property="og:title" content="From OG"><link rel="canonical" href="ftp://x/"></head><body></body></html>"#,
        ).unwrap();
        assert_eq!(
            page_metadata(&doc, "https://example.com/"),
            json!({"title": "From OG", "description": null, "language": null, "canonical_url": null, "og": {"title": "From OG"}})
        );
        let doc =
            dom::parse("<html><head></head><body><svg><title>icon</title></svg></body></html>")
                .unwrap();
        assert_eq!(page_metadata(&doc, "https://example.com/"), no_metadata());
    }

    #[test]
    fn page_metadata_of_non_html_is_all_null() {
        for body in ["", r#"{"a":1}"#] {
            let doc = dom::parse(body).unwrap();
            assert_eq!(
                page_metadata(&doc, "https://example.com/"),
                no_metadata(),
                "{body}"
            );
            assert!(
                crate::scrapling::crawl::doc_links(&doc, "https://example.com/").is_empty(),
                "{body}"
            );
        }
    }

    #[test]
    fn page_metadata_bounds_og_and_long_values() {
        let tags: String = (0..200)
            .map(|i| format!(r#"<meta property="og:k{i:03}" content="v">"#))
            .collect();
        let html = format!(
            r#"<head><meta name="description" content="{}"><meta property="og:{}" content="x">{tags}</head>"#,
            "d".repeat(10_000),
            "a".repeat(65)
        );
        let meta = page_metadata(&dom::parse(&html).unwrap(), "https://example.com/");
        let description = meta["description"].as_str().unwrap();
        assert_eq!(
            (description.len(), description.ends_with(TRUNCATION_MARKER)),
            (2_048, true)
        );
        let keys: Vec<&String> = meta["og"].as_object().unwrap().keys().collect();
        assert_eq!(
            (keys.len(), keys[0].as_str(), keys[63].as_str()),
            (64, "k000", "k063")
        );
    }

    #[test]
    fn include_flags_add_metadata_then_links_after_html() {
        let out = serialize_page(
            &page(),
            &json!({"format": "text", "include_metadata": true, "include_links": true}),
            true,
            None,
        )
        .unwrap();
        assert_eq!(
            out.as_object().unwrap().keys().collect::<Vec<_>>(),
            [
                "status", "url", "headers", "cookies", "encoding", "format", "content", "html",
                "metadata", "links"
            ]
        );
        assert_eq!(out["links"], json!(["https://example.com/x"]));
    }

    #[test]
    fn metadata_and_links_ignore_safe_cleanup_and_main_content_scope() {
        let page = PageData {
            url: "https://example.com/start".into(),
            html: META_PAGE.into(),
            ..page()
        };
        for (key, value) in [
            ("main_content_only", json!(true)),
            ("css_selector", json!("main")),
        ] {
            let mut payload =
                json!({"format": "text", "include_metadata": true, "include_links": true});
            payload[key] = value;
            let out = serialize_page(&page, &payload, false, Some(SAFE_BODY_BUDGET)).unwrap();
            assert_eq!(out["metadata"], meta_page_metadata(), "{key}");
            // the nav link appears once, so it survives only if links come from the raw page
            assert_eq!(
                out["links"],
                json!([
                    "https://example.com/docs/intro",
                    "https://example.com/docs/other",
                    "https://o.com/x"
                ]),
                "{key}"
            );
        }
    }

    #[test]
    fn a_converted_document_has_empty_metadata_and_links() {
        // PR 02's documents::convert empties `html`; both reads parse that, never the markdown
        let doc = PageData {
            html: String::new(),
            document_markdown: Some("# Report\n\n[x](https://o.com/x)".into()),
            ..page()
        };
        let out = serialize_page(
            &doc,
            &json!({"format": "markdown", "include_metadata": true, "include_links": true}),
            false,
            Some(SAFE_BODY_BUDGET),
        )
        .unwrap();
        assert_eq!(
            (&out["metadata"], &out["links"]),
            (&no_metadata(), &json!([]))
        );
    }

    #[test]
    fn only_a_true_flag_adds_metadata_or_links() {
        let out = serialize_page(
            &page(),
            &json!({"include_metadata": "true", "include_links": 1}),
            false,
            None,
        )
        .unwrap();
        assert!(out.get("metadata").is_none() && out.get("links").is_none());
    }

    #[test]
    fn safe_budget_spends_metadata_first_and_keeps_whole_links() {
        let page = PageData {
            html: r#"<head><title>T</title></head><body><a href="/a1">1</a><a href="/a2">2</a><a href="/a3">3</a></body>"#.into(),
            ..page()
        };
        let payload = json!({"include_metadata": true, "include_links": true});
        let links = |budget: usize| {
            serialize_page(&page, &payload, false, Some(budget)).unwrap()["links"].clone()
        };
        // 1 byte of title, then 22 + 22
        assert_eq!(
            links(45),
            json!(["https://example.com/a1", "https://example.com/a2"])
        );
        assert_eq!(links(44), json!(["https://example.com/a1"]));
        assert_eq!(links(0), json!([]));
    }

    #[test]
    fn metadata_takes_half_the_safe_budget_and_never_a_cut_value() {
        let og: String = (0..40)
            .map(|i| {
                format!(
                    r#"<meta property="og:k{i:02}" content="{}">"#,
                    "v".repeat(2_000)
                )
            })
            .collect();
        let page = PageData {
            html: format!(
                r#"<html lang="en"><head><title>A title</title><link rel="canonical" href="/canonical">{og}</head><body>{}</body></html>"#,
                "x".repeat(50_000)
            ),
            ..page()
        };
        let out = |payload: Value, budget: usize| {
            serialize_page(&page, &payload, false, Some(budget)).unwrap()
        };
        let both = out(
            json!({"format": "text", "include_metadata": true}),
            SAFE_BODY_BUDGET,
        );
        assert_eq!(both["metadata"]["og"].as_object().unwrap().len(), 16);
        assert!(both["content"].as_str().unwrap().len() > SAFE_BODY_BUDGET / 2);
        let alone = out(json!({"include_metadata": true}), SAFE_BODY_BUDGET);
        assert_eq!(alone["metadata"]["og"].as_object().unwrap().len(), 32);
        // 7 bytes of title, then 2 of language; the 29-byte URL does not fit.
        assert_eq!(
            out(json!({"include_metadata": true}), 20)["metadata"],
            json!({"title": "A title", "description": null, "language": "en", "canonical_url": null, "og": {}})
        );
    }

    #[test]
    fn a_canonical_url_over_the_string_limit_is_null() {
        let html = format!(r#"<link rel="canonical" href="/{}">"#, "c".repeat(3_000));
        let meta = page_metadata(&dom::parse(&html).unwrap(), "https://example.com/");
        assert_eq!(meta["canonical_url"], Value::Null);
    }

    #[test]
    fn safe_budget_spends_content_before_links_and_html_last() {
        let page = PageData {
            html: format!(
                r#"<p>{}</p><a href="/a1">1</a><a href="/a2">2</a>"#,
                "word ".repeat(40)
            ),
            ..page()
        };
        let payload = json!({"format": "text", "include_links": true});
        let out = |budget: Option<usize>| serialize_page(&page, &payload, true, budget).unwrap();
        // same render as safe mode for this page
        let text = out(None)["content"].as_str().unwrap().len();
        let cut = out(Some(text - 1));
        assert!(
            cut["content"]
                .as_str()
                .unwrap()
                .ends_with(TRUNCATION_MARKER)
        );
        assert_eq!((&cut["links"], &cut["html"]), (&json!([]), &json!("")));
        // content fits and leaves exactly one 22-byte URL
        let one = out(Some(text + 22));
        assert_eq!(
            (&one["links"], &one["html"]),
            (&json!(["https://example.com/a1"]), &json!(""))
        );
    }
}
