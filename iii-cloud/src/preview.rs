//! `iii-cloud::site::preview`: what the selected environment's address answers, read once for the page's
//! deployment tile. Only the address iii cloud gives the environment in use is read, never one from the caller.

use std::sync::Arc;
use std::time::Duration;

use crate::ctx::Ctx;
use crate::error::{CloudError, Res, cut};
use crate::types::{SitePreview, SitePreviewRequest};

/// Enough HTML for the head of any page; the rest is never read.
const HEAD_BYTES: usize = 256 * 1024;

pub async fn preview(ctx: &Arc<Ctx>, r: SitePreviewRequest) -> Res<SitePreview> {
    let url = ctx
        .store
        .read(|st| st.project.as_ref().and_then(|p| p.environment.clone()))
        .filter(|e| e.id == r.environment_id)
        .and_then(|e| e.url)
        .ok_or_else(|| {
            CloudError::new(
                "NO_ADDRESS",
                "only the environment in use, once it has an address",
            )
        })?;
    let mut res = ctx
        .http
        .get(&url)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| CloudError::new("SITE_UNREACHABLE", cut(&e.to_string(), 200)))?;
    let status = res.status().as_u16();
    let header = |name: &str| {
        res.headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let framable = framable(
        header("x-frame-options").as_deref(),
        header("content-security-policy").as_deref(),
    );
    let html = header("content-type").is_some_and(|t| t.contains("html"));
    let base = res.url().clone();
    let mut body = Vec::new();
    while html && body.len() < HEAD_BYTES {
        match res.chunk().await {
            Ok(Some(chunk)) => body.extend_from_slice(&chunk),
            _ => break,
        }
    }
    let page = String::from_utf8_lossy(&body);
    Ok(SitePreview {
        url,
        status,
        framable,
        title: title(&page),
        image: og_image(&page)
            .and_then(|src| base.join(&src).ok())
            .map(|u| u.to_string()),
    })
}

/// Whether a page from another origin may frame it.
// ponytail: any `frame-ancestors` other than `*` counts as refusing; listing the console's own origin is not checked.
fn framable(xfo: Option<&str>, csp: Option<&str>) -> bool {
    let refuses_csp = csp.is_some_and(|c| {
        c.split(';').map(str::trim).any(|d| {
            d.strip_prefix("frame-ancestors")
                .is_some_and(|v| v.split_whitespace().collect::<Vec<_>>() != ["*"])
        })
    });
    xfo.is_none() && !refuses_csp
}

fn title(page: &str) -> Option<String> {
    let low = page.to_ascii_lowercase();
    let start = low.find("<title")?;
    let open = start + low[start..].find('>')? + 1;
    let close = open + low[open..].find("</title")?;
    let t = page[open..close]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!t.is_empty()).then(|| cut(&t, 120))
}

/// The `content` of `<meta property="og:image">` (or `name=`), as written.
fn og_image(page: &str) -> Option<String> {
    let low = page.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = low[at..].find("<meta") {
        let start = at + i;
        let end = start + low[start..].find('>')?;
        let tag = &low[start..end];
        if tag.contains("\"og:image\"") || tag.contains("'og:image'") {
            let c = tag.find("content=")? + "content=".len();
            let quote = tag[c..].chars().next()?;
            let v = c + 1;
            let len = tag[v..].find(quote)?;
            // Read from the original page: a URL keeps its case.
            return Some(page[start + v..start + v + len].to_string()).filter(|s| !s.is_empty());
        }
        at = end;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_follows_both_headers() {
        assert!(framable(None, None));
        assert!(framable(None, Some("default-src 'self'")));
        assert!(framable(None, Some("frame-ancestors *")));
        assert!(!framable(Some("DENY"), None));
        assert!(!framable(
            None,
            Some("default-src 'self'; frame-ancestors 'none'")
        ));
        assert!(!framable(None, Some("frame-ancestors https://a.example")));
    }

    #[test]
    fn reads_the_title_and_the_og_image() {
        let page = r#"<html><head><TITLE> Registry
            of workers </TITLE><meta name="x" content="y"><meta property="og:image" content="/Img/Card.png"></head>"#;
        assert_eq!(title(page).as_deref(), Some("Registry of workers"));
        assert_eq!(og_image(page).as_deref(), Some("/Img/Card.png"));
        assert_eq!(
            og_image("<meta content='a.png' property='og:image'>").as_deref(),
            Some("a.png")
        );
        assert_eq!(title("<p>no head</p>"), None);
    }
}
