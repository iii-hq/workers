#![cfg_attr(not(test), allow(dead_code))]
//! `browser::map`: sitemap files (spec 04).

use std::io::Read;

use flate2::read::MultiGzDecoder;
use xmloxide::parser::{ParseOptions, parse_str_with_options};

use crate::scrapling::page::PageData;

/// sitemaps.org's 50 MB per file; also the per-call total (spec rules 8 and 14).
const MAX_SITEMAP_BYTES: usize = 52_428_800;

/// A sitemap's entries: trimmed `<loc>` texts, not yet resolved (spec rule 9).
#[derive(Debug, PartialEq)]
enum Sitemap {
    Index(Vec<String>),
    Urls(Vec<String>),
}

/// Gzip members read back to back; `None` when corrupt or larger than `cap`.
fn inflate_gzip(raw: &[u8], cap: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    MultiGzDecoder::new(raw)
        .take(cap as u64 + 1)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() <= cap).then_some(out)
}

/// Spec rule 9. Nesting past 64 elements is a parse error: the parser recurses per level,
/// and its default of 256 overflows a 2 MiB stack in a debug build.
fn parse_sitemap(text: &str) -> Option<Sitemap> {
    // The parser refuses `<?xml` after whitespace, even with recovery.
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.contains("<!ENTITY") {
        return None;
    }
    let doc =
        parse_str_with_options(text, &ParseOptions::default().recover(true).max_depth(64)).ok()?;
    let root = doc.root_element()?;
    let (entry, wrap): (&str, fn(Vec<String>) -> Sitemap) = match doc.node_name(root)? {
        "urlset" => ("url", Sitemap::Urls),
        "sitemapindex" => ("sitemap", Sitemap::Index),
        _ => return None,
    };
    let named = |id, name| doc.is_element(id) && doc.node_name(id) == Some(name);
    let locs = doc
        .children(root)
        .filter(|&child| named(child, entry))
        .filter_map(|child| doc.children(child).find(|&loc| named(loc, "loc")))
        .map(|loc| doc.text_content(loc).trim().to_owned())
        .filter(|loc| !loc.is_empty())
        .collect();
    Some(wrap(locs))
}

/// Spec rule 8: (text bytes counted toward `max_bytes`, the sitemap if the text is one).
fn read_sitemap(page: &PageData) -> (usize, Option<Sitemap>) {
    match page.raw.as_deref() {
        Some(raw) if raw.starts_with(&[0x1f, 0x8b]) => match inflate_gzip(raw, MAX_SITEMAP_BYTES) {
            Some(bytes) => (bytes.len(), parse_sitemap(&String::from_utf8_lossy(&bytes))),
            None => (raw.len(), None),
        },
        _ => (page.html.len(), parse_sitemap(&page.html)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gz(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(bytes).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn parse_sitemap_reads_urlset_and_index_locs() {
        let urlset = "\u{feff}\n<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
            <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:image=\"http://www.google.com/schemas/sitemap-image/1.1\">\
            <url><loc> https://e.com/a?x=1&amp;y=2 </loc><image:image><image:loc>https://e.com/i.png</image:loc></image:image></url>\
            <url><loc><![CDATA[https://e.com/b]]></loc><lastmod>2026-01-01</lastmod></url>\
            <url><lastmod>2026-01-01</lastmod></url></urlset>";
        assert_eq!(
            parse_sitemap(urlset),
            Some(Sitemap::Urls(vec![
                "https://e.com/a?x=1&y=2".into(),
                "https://e.com/b".into()
            ]))
        );
        let index = "<sitemapindex><sitemap><loc>https://e.com/s1.xml.gz</loc></sitemap><sitemap><loc>/s2.xml</loc></sitemap></sitemapindex>";
        assert_eq!(
            parse_sitemap(index),
            Some(Sitemap::Index(vec![
                "https://e.com/s1.xml.gz".into(),
                "/s2.xml".into()
            ]))
        );
        assert_eq!(parse_sitemap("<urlset/>"), Some(Sitemap::Urls(vec![])));
    }

    #[test]
    fn parse_sitemap_refuses_other_roots_and_entities() {
        for text in [
            "<rss><channel><item><link>https://e.com/a</link></item></channel></rss>",
            "<html><body><a href=\"/a\">a</a></body></html>",
            "not xml at all",
            "<!DOCTYPE urlset [<!ENTITY a \"https://e.com/x\">]><urlset><url><loc>&a;</loc></url></urlset>",
        ] {
            assert_eq!(parse_sitemap(text), None, "{text}");
        }
    }

    #[test]
    fn parse_sitemap_refuses_deep_nesting() {
        let deep = format!(
            "<urlset><url><loc>x</loc></url>{}{}</urlset>",
            "<a>".repeat(300),
            "</a>".repeat(300)
        );
        // 2 MiB: the stack of tokio's blocking threads, where `run` parses.
        let out = std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || parse_sitemap(&deep))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(out, None);
    }

    #[test]
    fn read_sitemap_inflates_gzip_from_raw_and_skips_past_the_cap() {
        let xml = b"<urlset><url><loc>https://e.com/a</loc></url></urlset>";
        let page = |raw: Option<Vec<u8>>, html: &str| PageData {
            status: Some(200),
            url: "https://e.com/s.xml.gz".into(),
            html: html.into(),
            raw,
            ..Default::default()
        };
        assert_eq!(
            read_sitemap(&page(Some(gz(xml)), "\u{fffd}junk")),
            (
                xml.len(),
                Some(Sitemap::Urls(vec!["https://e.com/a".into()]))
            )
        );
        let mut two = gz(b"<urlset><url><loc>https://e.com/a</loc></url>");
        two.extend(gz(b"<url><loc>https://e.com/b</loc></url></urlset>"));
        assert_eq!(
            read_sitemap(&page(Some(two), "")).1,
            Some(Sitemap::Urls(vec![
                "https://e.com/a".into(),
                "https://e.com/b".into()
            ]))
        );
        assert_eq!(
            read_sitemap(&page(None, "<urlset/>")),
            (9, Some(Sitemap::Urls(vec![])))
        );
        // Compat mode: `raw` is None, so a gzip body is junk text and not a sitemap (spec rule 8).
        assert_eq!(read_sitemap(&page(None, "\u{1f}\u{fffd}\u{8}junk")).1, None);
        assert_eq!(
            read_sitemap(&page(Some(vec![0x1f, 0x8b, 0, 0]), "")),
            (4, None)
        );
        assert_eq!(
            inflate_gzip(&gz(&[b' '; 1024]), 1024).map(|v| v.len()),
            Some(1024)
        );
        assert_eq!(inflate_gzip(&gz(&[b' '; 1025]), 1024), None);
    }
}
