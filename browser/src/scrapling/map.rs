//! `browser::map`: a site's URLs from its start page, robots.txt and sitemap files (spec 04).

use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::io::Read;
use std::time::Duration;

use flate2::read::MultiGzDecoder;
use serde_json::Value;
use tokio::time::{Instant, timeout_at};
use xmloxide::parser::{ParseOptions, parse_str_with_options};

use crate::scrapling::page::PageData;
use crate::scrapling::{crawl, robots};

/// sitemaps.org's 50 MB per file; also the per-call total (spec rules 8 and 14).
const MAX_SITEMAP_BYTES: usize = 52_428_800;
/// Spec rule 9: only this much of a text is parsed, since the tree costs many times the text.
const MAX_PARSE_BYTES: usize = 4_194_304;
const DEFAULT_LIMIT: usize = 1000;
const MAX_LIMIT: usize = 5000;
const MAX_URL_BYTES: usize = 2048; // sitemaps.org's URL limit
const MAX_HOPS: usize = 5;
/// Spec rule 14.
const MAX_SITEMAP_FILES: usize = 20;
const MAX_CALL_TIME: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq)]
pub struct MapOpts {
    pub url: String,
    /// ASCII-lowercased; `None` when empty.
    pub search: Option<String>,
    pub limit: usize,
    pub include_subdomains: bool,
}

impl MapOpts {
    /// Spec rule 1.
    pub fn from_payload(payload: &Value) -> Result<Self, String> {
        let url = payload
            .get("url")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .ok_or("provide `url`")?;
        let search = match payload.get("search") {
            None | Some(Value::Null) => None,
            Some(Value::String(search)) => {
                Some(search.to_ascii_lowercase()).filter(|s| !s.is_empty())
            }
            Some(_) => return Err("`search` must be a string".into()),
        };
        let limit = match payload.get("limit") {
            None | Some(Value::Null) => DEFAULT_LIMIT,
            Some(limit) => limit
                .as_i64()
                // Past i64::MAX is still an integer: it clamps to the cap.
                .or_else(|| limit.as_u64().map(|_| i64::MAX))
                .ok_or("`limit` must be an integer")?
                .clamp(1, MAX_LIMIT as i64) as usize,
        };
        Ok(Self {
            url: url.to_string(),
            search,
            limit,
            // As `browser::crawl` reads it.
            include_subdomains: payload
                .get("include_subdomains")
                .filter(|value| !value.is_null())
                .is_none_or(crawl::json_truthy),
        })
    }
}

#[derive(Debug)]
pub struct MapOutcome {
    pub urls: Vec<String>,
    pub sitemaps: Vec<String>,
    /// What ended the walk (spec rule 15).
    pub stopped: &'static str,
}

/// Spec rules 3 to 16. `fetch(url, follow_redirects)`: `true` for the start page only.
pub async fn run<F, Fut>(
    opts: &MapOpts,
    body_budget: Option<usize>,
    fetch: F,
) -> Result<MapOutcome, String>
where
    F: Fn(String, bool) -> Fut,
    Fut: Future<Output = Result<PageData, String>>,
{
    // tokio's clock, so a paused test drives it.
    let deadline = Instant::now() + MAX_CALL_TIME;
    let start = fetch(opts.url.clone(), true).await?;
    let mut walk = Walk {
        opts,
        budget: body_budget,
        host: crawl::host_of(&start.url).unwrap_or_default(),
        seen: HashSet::new(),
        queue: VecDeque::new(),
        listed: HashSet::new(),
        used: 1,
        urls: Vec::new(),
        sitemaps: Vec::new(),
        deadline,
        files: 0,
        bytes: 0,
        capped: false,
    };
    let stopped = walk.walk(&fetch, start).await?;
    Ok(MapOutcome {
        urls: walk.urls,
        sitemaps: walk.sitemaps,
        stopped,
    })
}

/// The state of one call.
struct Walk<'a> {
    opts: &'a MapOpts,
    budget: Option<usize>,
    /// The site host H; empty matches nothing.
    host: String,
    /// Every file URL ever queued or followed (spec rule 7).
    seen: HashSet<String>,
    queue: VecDeque<String>,
    listed: HashSet<String>,
    /// `serde_json::to_string(&urls).len()` once `urls` holds one.
    used: usize,
    urls: Vec<String>,
    sitemaps: Vec<String>,
    /// No request starts or goes on after this instant (spec rule 14).
    deadline: Instant,
    /// Queued files whose first request was made.
    files: usize,
    /// Text bytes read from queued files (spec rule 14).
    bytes: usize,
    /// The file cap alone refused a URL (spec rule 15).
    capped: bool,
}

impl Walk<'_> {
    async fn walk<F, Fut>(&mut self, fetch: &F, start: PageData) -> Result<&'static str, String>
    where
        F: Fn(String, bool) -> Fut,
        Fut: Future<Output = Result<PageData, String>>,
    {
        let site = start.url;
        if is_2xx(start.status) {
            let links = crawl::extract_links(&start.html, &site)?;
            for url in crawl::normalize_link(&site, &site).into_iter().chain(links) {
                if let Some(stop) = self.offer(url) {
                    return Ok(stop);
                }
            }
        }
        if let Some(url) = crawl::normalize_link(&site, "/robots.txt") {
            match self.get_file(fetch, url).await {
                Err(stop) => return Ok(stop),
                Ok(Some(page)) if is_2xx(page.status) => {
                    for sitemap in robots::parse(&page.html).sitemaps() {
                        self.enqueue(crawl::normalize_link(&page.url, sitemap));
                    }
                }
                Ok(_) => {}
            }
        }
        self.enqueue(crawl::normalize_link(&site, "/sitemap.xml"));
        while let Some(queued) = self.queue.pop_front() {
            if self.bytes >= MAX_SITEMAP_BYTES {
                return Ok("max_bytes");
            }
            self.files += 1;
            let page = match self.get_file(fetch, queued.clone()).await {
                Err(stop) => return Ok(stop),
                Ok(Some(page)) if is_2xx(page.status) => page,
                Ok(_) => continue,
            };
            let base = page.url.clone();
            // A 50 MiB parse must not stall the runtime.
            let (read, sitemap) =
                tokio::task::spawn_blocking(move || read_sitemap(&page, parse_sitemap))
                    .await
                    .unwrap_or((0, None));
            self.bytes += read;
            match sitemap {
                Some(Sitemap::Index(locs)) => {
                    self.sitemaps.push(queued);
                    for loc in locs {
                        self.enqueue(crawl::normalize_link(&base, &loc));
                    }
                }
                Some(Sitemap::Urls(locs)) => {
                    self.sitemaps.push(queued);
                    for url in locs
                        .iter()
                        .filter_map(|loc| crawl::normalize_link(&base, loc))
                    {
                        if let Some(stop) = self.offer(url) {
                            return Ok(stop);
                        }
                    }
                }
                None => {}
            }
        }
        Ok(if self.capped { "max_sitemaps" } else { "done" })
    }

    /// Spec rule 11.
    fn on_site(&self, url: &str) -> bool {
        !self.host.is_empty()
            && crawl::host_of(url).is_some_and(|host| {
                if self.opts.include_subdomains {
                    crawl::same_site(&host, &self.host)
                } else {
                    crawl::same_host(&host, &self.host)
                }
            })
    }

    /// Spec rule 7 without the file cap, as redirect targets pass it (rule 8).
    fn fresh(&self, url: &str) -> bool {
        url.len() <= MAX_URL_BYTES && self.on_site(url) && !self.seen.contains(url)
    }

    /// A redirect target: marks `url` as queued (spec rule 8).
    fn admit(&mut self, url: &str) -> bool {
        self.fresh(url) && self.seen.insert(url.to_string())
    }

    /// Spec rule 7.
    fn enqueue(&mut self, url: Option<String>) {
        let Some(url) = url.filter(|url| self.fresh(url)) else {
            return;
        };
        if self.files + self.queue.len() < MAX_SITEMAP_FILES {
            self.seen.insert(url.clone());
            self.queue.push_back(url);
        } else {
            self.capped = true;
        }
    }

    /// Spec rule 12: `Some(reason)` ends the walk at once.
    fn offer(&mut self, url: String) -> Option<&'static str> {
        let missed = |search: &String| !url.to_ascii_lowercase().contains(search.as_str());
        if url.len() > MAX_URL_BYTES
            || !self.on_site(&url)
            || self.opts.search.as_ref().is_some_and(missed)
            || self.listed.contains(&url)
        {
            return None;
        }
        if self.urls.len() == self.opts.limit {
            return Some("limit");
        }
        let json_len = serde_json::to_string(&url).unwrap().len();
        if self
            .budget
            .is_some_and(|budget| self.used + json_len + 1 > budget)
        {
            return Some("budget");
        }
        self.used += json_len + 1;
        self.listed.insert(url.clone());
        self.urls.push(url);
        None
    }

    /// Spec rule 8: `Ok(None)` on a fetch error or a refused hop. A 3xx left after `MAX_HOPS`
    /// is returned as is, and the caller skips it as non-2xx. `Err("max_time")` when the
    /// deadline passes before the answer (rule 14).
    async fn get_file<F, Fut>(
        &mut self,
        fetch: &F,
        url: String,
    ) -> Result<Option<PageData>, &'static str>
    where
        F: Fn(String, bool) -> Fut,
        Fut: Future<Output = Result<PageData, String>>,
    {
        let (mut next, mut hops) = (url, 0);
        loop {
            if Instant::now() >= self.deadline {
                return Err("max_time");
            }
            let page = match timeout_at(self.deadline, fetch(next, false)).await {
                Err(_) => return Err("max_time"),
                Ok(Err(_)) => return Ok(None),
                Ok(Ok(page)) => page,
            };
            let location = match redirect_location(&page) {
                Some(location) if hops < MAX_HOPS => location,
                _ => return Ok(Some(page)),
            };
            hops += 1;
            match crawl::normalize_link(&page.url, location).filter(|url| self.admit(url)) {
                Some(url) => next = url,
                None => return Ok(None),
            }
        }
    }
}

fn is_2xx(status: Option<u16>) -> bool {
    status.is_some_and(|status| (200..300).contains(&status))
}

/// The `location` of a 3xx. The compat engine may keep the header name's case.
fn redirect_location(page: &PageData) -> Option<&str> {
    page.status.filter(|status| (300..400).contains(status))?;
    page.headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("location"))?
        .1
        .as_str()
}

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

/// Spec rule 9.
fn parse_sitemap(text: &str) -> Option<Sitemap> {
    if text.len() <= MAX_PARSE_BYTES {
        return parse_entries(text);
    }
    // Back to the last `<`, so no entry is read in part. Even with recovery the parser fails
    // at end of input inside an open element, but takes any end tag for the open one:
    // 64 of them close every element `max_depth` allows, and the rest are ignored.
    let head = &text[..text.floor_char_boundary(MAX_PARSE_BYTES)];
    let parse_to = |end: usize| parse_entries(&format!("{}{}", &head[..end], "</x>".repeat(64)));
    parse_to(head.rfind('<')?).or_else(|| {
        // The cut may be inside a comment that holds a `<`: go back to where it opens.
        parse_to(head.rfind("<!--")?)
    })
}

/// Nesting past 64 elements is a parse error: the parser recurses per level, and its default
/// of 256 overflows a 2 MiB stack in a debug build.
fn parse_entries(text: &str) -> Option<Sitemap> {
    // The parser refuses `<?xml` after whitespace, even with recovery.
    let text = text.trim_start_matches('\u{feff}').trim_start();
    // Declarations that make a small text expand to gigabytes.
    if text.contains("<!ENTITY") || text.contains("<!ATTLIST") {
        return None;
    }
    // With no `<!ENTITY` an entity is one character, so `&amp;` needs no count limit.
    let options = ParseOptions::default()
        .recover(true)
        .max_depth(64)
        .max_entity_expansions(u32::MAX);
    let doc = parse_str_with_options(text, &options).ok()?;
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
/// `parse` is `parse_sitemap`; a panic in it is a failed parse whose text still counts (rule 14).
fn read_sitemap(page: &PageData, parse: fn(&str) -> Option<Sitemap>) -> (usize, Option<Sitemap>) {
    let guarded = |text: &str| std::panic::catch_unwind(|| parse(text)).ok().flatten();
    match page.raw.as_deref() {
        Some(raw) if raw.starts_with(&[0x1f, 0x8b]) => match inflate_gzip(raw, MAX_SITEMAP_BYTES) {
            // Decode only what the parser reads (+4: a character on the boundary stays whole).
            Some(bytes) => {
                let head = &bytes[..bytes.len().min(MAX_PARSE_BYTES + 4)];
                (bytes.len(), guarded(&String::from_utf8_lossy(head)))
            }
            None => (raw.len(), None),
        },
        _ => (page.html.len(), guarded(&page.html)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    const E: &str = "https://e.com/";
    const R: &str = "https://e.com/robots.txt";
    const M: &str = "https://e.com/sitemap.xml";

    fn opts(v: serde_json::Value) -> MapOpts {
        MapOpts::from_payload(&v).unwrap()
    }

    fn urlset(locs: &[&str]) -> String {
        let urls: String = locs
            .iter()
            .map(|loc| format!("<url><loc>{loc}</loc></url>"))
            .collect();
        format!("<urlset>{urls}</urlset>")
    }

    fn index(locs: &[&str]) -> String {
        let maps: String = locs
            .iter()
            .map(|loc| format!("<sitemap><loc>{loc}</loc></sitemap>"))
            .collect();
        format!("<sitemapindex>{maps}</sitemapindex>")
    }

    /// (url, status, body); for a 3xx the body is the `location` header. A URL not listed is a
    /// fetch error "unreachable". Returns the outcome and every URL passed to `fetch`.
    async fn map_on(
        o: &MapOpts,
        budget: Option<usize>,
        site: &[(&str, u16, &str)],
    ) -> (Result<MapOutcome, String>, Vec<String>) {
        let fetched = RefCell::new(Vec::new());
        let out = run(o, budget, |mut url: String, follow: bool| {
            fetched.borrow_mut().push(url.clone());
            let answer = loop {
                let Some(&(_, status, body)) = site.iter().find(|(u, ..)| *u == url) else {
                    break Err("unreachable".to_string());
                };
                let redirect = (300..400).contains(&status);
                if redirect && follow {
                    url = body.to_string();
                    continue;
                }
                break Ok(if redirect {
                    PageData {
                        status: Some(status),
                        url,
                        headers: [("location".to_string(), json!(body))]
                            .into_iter()
                            .collect(),
                        ..Default::default()
                    }
                } else {
                    PageData {
                        status: Some(status),
                        url,
                        html: body.to_string(),
                        ..Default::default()
                    }
                });
            };
            std::future::ready(answer)
        })
        .await;
        (out, fetched.into_inner())
    }

    #[test]
    fn from_payload_defaults_clamps_and_errors() {
        assert_eq!(
            opts(json!({"url": E})),
            MapOpts {
                url: E.into(),
                search: None,
                limit: 1000,
                include_subdomains: true
            }
        );
        for (limit, want) in [
            (json!(0), 1),
            (json!(-5), 1),
            (json!(99999), 5000),
            (json!(null), 1000),
            (json!(u64::MAX), 5000),
        ] {
            assert_eq!(
                opts(json!({"url": E, "limit": limit})).limit,
                want,
                "{limit}"
            );
        }
        for (search, want) in [
            (json!(""), None),
            (json!(null), None),
            (json!("BLOG"), Some("blog")),
        ] {
            assert_eq!(
                opts(json!({"url": E, "search": search})).search.as_deref(),
                want
            );
        }
        for (value, want) in [
            (json!(null), true),
            (json!(false), false),
            (json!(0), false),
            (json!("false"), true),
        ] {
            assert_eq!(
                opts(json!({"url": E, "include_subdomains": value})).include_subdomains,
                want,
                "{value}"
            );
        }
        for (payload, err) in [
            (json!({}), "provide `url`"),
            (json!({"url": ""}), "provide `url`"),
            (json!({"url": 3}), "provide `url`"),
            (
                json!({"url": "u", "search": 1}),
                "`search` must be a string",
            ),
            (
                json!({"url": "u", "limit": "10"}),
                "`limit` must be an integer",
            ),
            (
                json!({"url": "u", "limit": 2.5}),
                "`limit` must be an integer",
            ),
        ] {
            assert_eq!(
                MapOpts::from_payload(&payload),
                Err(err.to_string()),
                "{payload}"
            );
        }
    }

    #[tokio::test]
    async fn lists_the_start_page_then_sitemaps_in_order_once() {
        let idx = index(&["/s2.xml", "https://www.e.com/index.xml"]);
        let s2 = urlset(&[
            "https://www.e.com/b",
            "https://e.com/c",
            "https://www.e.com/feed.xml",
        ]);
        let site = [
            (E, 301, "https://www.e.com/"),
            (
                "https://www.e.com/",
                200,
                r#"<a href="/a">a</a><a href="/b#top">b</a><a href="/a">a</a><a href="https://other.com/x">x</a><a href="mailto:m@e.com">m</a>"#,
            ),
            (
                "https://www.e.com/robots.txt",
                200,
                "User-agent: *\nDisallow: /b\nSitemap: https://www.e.com/index.xml\n",
            ),
            ("https://www.e.com/index.xml", 200, &idx),
            ("https://www.e.com/s2.xml", 200, &s2),
        ];
        let (out, fetched) = map_on(&opts(json!({"url": E})), None, &site).await;
        let out = out.unwrap();
        // `/b` is listed despite `Disallow` (spec rule 16); the `.xml` page is never fetched.
        assert_eq!(
            out.urls,
            [
                "https://www.e.com/",
                "https://www.e.com/a",
                "https://www.e.com/b",
                "https://e.com/c",
                "https://www.e.com/feed.xml"
            ]
        );
        assert_eq!(
            out.sitemaps,
            ["https://www.e.com/index.xml", "https://www.e.com/s2.xml"]
        );
        assert_eq!(out.stopped, "done");
        assert_eq!(
            fetched,
            [
                E,
                "https://www.e.com/robots.txt",
                "https://www.e.com/index.xml",
                "https://www.e.com/sitemap.xml",
                "https://www.e.com/s2.xml"
            ]
        );
    }

    #[tokio::test]
    async fn a_failed_start_page_fails_the_call_and_a_404_one_still_reads_sitemaps() {
        let (out, _) = map_on(&opts(json!({"url": E})), None, &[]).await;
        assert_eq!(out.unwrap_err(), "unreachable");
        let huge = "<br>".repeat(crate::scrapling::dom::MAX_NODES);
        let (out, _) = map_on(&opts(json!({"url": E})), None, &[(E, 200, &huge)]).await;
        assert_eq!(
            out.unwrap_err(),
            "HTML not parsed: more than 2000000 nodes and attributes"
        );
        let c = urlset(&["https://e.com/c"]);
        let site = [
            ("https://e.com/x", 404, "<a href=\"/a\">a</a>"),
            (M, 200, &c),
        ];
        let (out, _) = map_on(&opts(json!({"url": "https://e.com/x"})), None, &site).await;
        let out = out.unwrap();
        assert_eq!(out.urls, ["https://e.com/c"]);
        assert_eq!(out.sitemaps, [M]);
        assert_eq!(out.stopped, "done");
    }

    #[tokio::test]
    async fn nothing_found_is_done_and_empty() {
        let site = [(E, 404, "<a href=\"/a\">a</a>"), (R, 404, ""), (M, 404, "")];
        let (out, fetched) = map_on(&opts(json!({"url": E})), None, &site).await;
        let out = out.unwrap();
        assert!(out.urls.is_empty());
        assert!(out.sitemaps.is_empty());
        assert_eq!(out.stopped, "done");
        assert_eq!(fetched, [E, R, M]);
    }

    #[tokio::test]
    async fn off_site_sitemaps_and_redirects_are_never_read() {
        let leak = urlset(&["https://e.com/leak"]);
        let cdn = urlset(&["https://cdn.e.com/p"]);
        let site = [
            (E, 200, ""),
            (
                R,
                200,
                "Sitemap: https://evil.com/s.xml\nSitemap: https://cdn.e.com/s.xml\nSitemap: https://e.com:8443/s.xml\nSitemap: https://e.com/moved.xml\n",
            ),
            ("https://e.com/moved.xml", 302, "https://evil.com/moved.xml"),
            ("https://evil.com/moved.xml", 200, &leak),
            ("https://cdn.e.com/s.xml", 200, &cdn),
        ];
        let (out, fetched) = map_on(&opts(json!({"url": E})), None, &site).await;
        let out = out.unwrap();
        assert_eq!(
            fetched,
            [
                E,
                R,
                "https://cdn.e.com/s.xml",
                "https://e.com/moved.xml",
                M
            ]
        );
        assert_eq!(out.urls, [E, "https://cdn.e.com/p"]);
        assert_eq!(out.sitemaps, ["https://cdn.e.com/s.xml"]);
        let all = [fetched];

        let o = opts(json!({"url": E, "include_subdomains": false}));
        let (out, fetched) = map_on(&o, None, &site).await;
        let out = out.unwrap();
        assert_eq!(fetched, [E, R, "https://e.com/moved.xml", M]);
        assert_eq!(out.urls, [E]);
        assert!(out.sitemaps.is_empty());
        let all = [&all[..], &[fetched]].concat();

        let site = [
            (E, 200, ""),
            (R, 302, "https://evil.com/robots.txt"),
            (
                "https://evil.com/robots.txt",
                200,
                "Sitemap: https://e.com/s9.xml\n",
            ),
        ];
        let (_, fetched) = map_on(&opts(json!({"url": E})), None, &site).await;
        assert_eq!(fetched, [E, R, M]);
        for url in all.iter().flatten().chain(&fetched) {
            assert!(!url.contains("evil.com"), "{url}");
        }
    }

    #[tokio::test]
    async fn on_site_redirects_are_followed_by_hand() {
        let o = opts(json!({"url": "http://e.com/"}));
        let c = urlset(&["https://e.com/c"]);
        let mut site = vec![
            ("http://e.com/", 200, ""),
            ("http://e.com/sitemap.xml", 301, "https://e.com/sitemap.xml"),
            ("https://e.com/sitemap.xml", 301, "/sitemap_index.xml"),
            ("https://e.com/sitemap_index.xml", 200, c.as_str()),
        ];
        let (out, fetched) = map_on(&o, None, &site).await;
        let out = out.unwrap();
        assert_eq!(
            fetched,
            [
                "http://e.com/",
                "http://e.com/robots.txt",
                "http://e.com/sitemap.xml",
                "https://e.com/sitemap.xml",
                "https://e.com/sitemap_index.xml"
            ]
        );
        assert_eq!(out.urls, ["http://e.com/", "https://e.com/c"]);
        assert_eq!(out.sitemaps, ["http://e.com/sitemap.xml"]);

        site.push((
            "http://e.com/robots.txt",
            200,
            "Sitemap: https://e.com/sitemap_index.xml\n",
        ));
        let (out, fetched) = map_on(&o, None, &site).await;
        let out = out.unwrap();
        // The last hop's target was queued already, so it is refused.
        assert_eq!(
            fetched,
            [
                "http://e.com/",
                "http://e.com/robots.txt",
                "https://e.com/sitemap_index.xml",
                "http://e.com/sitemap.xml",
                "https://e.com/sitemap.xml"
            ]
        );
        assert_eq!(out.sitemaps, ["https://e.com/sitemap_index.xml"]);
        assert_eq!(out.urls, ["http://e.com/", "https://e.com/c"]);

        let z = urlset(&["http://e.com/z"]);
        let site = [
            ("http://e.com/", 200, ""),
            ("http://e.com/sitemap.xml", 302, "/h1"),
            ("http://e.com/h1", 302, "/h2"),
            ("http://e.com/h2", 302, "/h3"),
            ("http://e.com/h3", 302, "/h4"),
            ("http://e.com/h4", 302, "/h5"),
            ("http://e.com/h5", 302, "/h6"),
            ("http://e.com/h6", 200, &z),
        ];
        let (out, fetched) = map_on(&o, None, &site).await;
        let out = out.unwrap();
        assert_eq!(fetched.len(), 8);
        assert_eq!(fetched.last().unwrap(), "http://e.com/h5");
        assert!(out.sitemaps.is_empty());
        assert_eq!(out.urls, ["http://e.com/"]);
    }

    #[tokio::test]
    async fn search_limit_and_subdomains_filter_the_result() {
        let site = [(
            "https://www.e.com/",
            200,
            r#"<a href="/Blog/One"></a><a href="/about"></a><a href="https://docs.e.com/blog/x"></a><a href="https://e.com/blog/two"></a>"#,
        )];
        let o = opts(
            json!({"url": "https://www.e.com/", "search": "BLOG", "include_subdomains": false}),
        );
        let out = map_on(&o, None, &site).await.0.unwrap();
        assert_eq!(
            out.urls,
            ["https://www.e.com/Blog/One", "https://e.com/blog/two"]
        );
        assert_eq!(out.stopped, "done");

        let o = opts(json!({"url": "https://www.e.com/", "search": "BLOG"}));
        let out = map_on(&o, None, &site).await.0.unwrap();
        assert_eq!(
            out.urls,
            [
                "https://www.e.com/Blog/One",
                "https://docs.e.com/blog/x",
                "https://e.com/blog/two"
            ]
        );

        let o = opts(
            json!({"url": "https://www.e.com/", "search": "blog", "include_subdomains": false, "limit": 1}),
        );
        let (out, fetched) = map_on(&o, None, &site).await;
        let out = out.unwrap();
        assert_eq!(out.urls, ["https://www.e.com/Blog/One"]);
        assert_eq!(out.stopped, "limit");
        assert_eq!(fetched, ["https://www.e.com/"]);
    }

    #[tokio::test]
    async fn parent_domain_is_on_site_and_siblings_are_not() {
        let set = urlset(&[
            "https://e.com/x",
            "https://a.blog.e.com/x",
            "https://docs.e.com/x",
        ]);
        let site = [
            ("https://blog.e.com/", 200, ""),
            ("https://blog.e.com/sitemap.xml", 200, &set),
        ];
        let out = map_on(&opts(json!({"url": "https://blog.e.com/"})), None, &site)
            .await
            .0
            .unwrap();
        assert_eq!(
            out.urls,
            [
                "https://blog.e.com/",
                "https://e.com/x",
                "https://a.blog.e.com/x"
            ]
        );
    }

    #[tokio::test]
    async fn overlong_urls_are_dropped_quietly() {
        let long = format!("https://e.com/{}", "a".repeat(3000));
        let robots = format!("Sitemap: {long}.xml\n");
        let set = urlset(&[&long, "https://e.com/ok"]);
        let site = [(E, 200, ""), (R, 200, &robots), (M, 200, &set)];
        let budget = Some(crate::scrapling::page::SAFE_BODY_BUDGET);
        let (out, fetched) = map_on(&opts(json!({"url": E})), budget, &site).await;
        let out = out.unwrap();
        assert_eq!(out.urls, [E, "https://e.com/ok"]);
        assert_eq!(out.stopped, "done");
        assert_eq!(fetched, [E, R, M]);
    }

    #[tokio::test]
    async fn safe_budget_caps_the_serialized_urls() {
        let pages: Vec<String> = (0..3000)
            .map(|i| format!("https://e.com/page/{i:05}"))
            .collect();
        let set = urlset(&pages.iter().map(String::as_str).collect::<Vec<_>>());
        let site = [(E, 200, ""), (M, 200, set.as_str())];
        let o = opts(json!({"url": E, "limit": 5000}));

        let budget = Some(crate::scrapling::page::SAFE_BODY_BUDGET);
        let out = map_on(&o, budget, &site).await.0.unwrap();
        assert_eq!(out.stopped, "budget");
        // Recorded before its entries.
        assert_eq!(out.sitemaps, [M]);
        assert_eq!(out.urls[0], E);
        let n = serde_json::to_string(&out.urls).unwrap().len();
        assert!(n <= 65_536 && n > 65_536 - 64, "{n}");

        let out = map_on(&o, None, &site).await.0.unwrap();
        assert_eq!(out.urls.len(), 3001);
        assert_eq!(out.stopped, "done");
    }

    #[tokio::test]
    async fn sitemap_files_are_capped_at_twenty() {
        let files: Vec<String> = (0..30).map(|i| format!("https://e.com/s{i}.xml")).collect();
        let sets: Vec<String> = (0..30)
            .map(|i| urlset(&[&format!("https://e.com/p{i}")]))
            .collect();
        let idx = index(&files.iter().map(String::as_str).collect::<Vec<_>>());
        let mut site = vec![(E, 200, ""), (M, 200, idx.as_str())];
        site.extend(
            files
                .iter()
                .zip(&sets)
                .map(|(file, set)| (file.as_str(), 200, set.as_str())),
        );
        let (out, fetched) = map_on(&opts(json!({"url": E})), None, &site).await;
        let out = out.unwrap();
        assert_eq!(out.stopped, "max_sitemaps");
        assert_eq!(out.sitemaps.len(), 20);
        assert_eq!(out.sitemaps[0], M);
        assert_eq!(out.sitemaps[19], "https://e.com/s18.xml");
        assert_eq!(out.urls.len(), 20);
        assert_eq!(out.urls[19], "https://e.com/p18");
        assert_eq!(fetched.len(), 22);
    }

    #[tokio::test]
    async fn sitemap_bytes_are_capped_at_fifty_mib() {
        let big = "x".repeat(26 * 1024 * 1024);
        let c = urlset(&["https://e.com/c"]);
        let site = [
            (E, 200, ""),
            (
                R,
                200,
                "Sitemap: https://e.com/s1.xml\nSitemap: https://e.com/s2.xml\nSitemap: https://e.com/s3.xml\n",
            ),
            // Not sitemaps, yet counted.
            ("https://e.com/s1.xml", 200, &big),
            ("https://e.com/s2.xml", 200, &big),
            ("https://e.com/s3.xml", 200, &c),
        ];
        let (out, fetched) = map_on(&opts(json!({"url": E})), None, &site).await;
        let out = out.unwrap();
        assert_eq!(out.stopped, "max_bytes");
        assert!(out.sitemaps.is_empty());
        assert_eq!(out.urls, [E]);
        assert_eq!(
            fetched,
            [E, R, "https://e.com/s1.xml", "https://e.com/s2.xml"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_stops_after_120_seconds() {
        let files: Vec<String> = (0..10).map(|i| format!("https://e.com/s{i}.xml")).collect();
        let idx = index(&files.iter().map(String::as_str).collect::<Vec<_>>());
        let fetched = RefCell::new(Vec::new());
        let began = Instant::now();
        let out = run(&opts(json!({"url": E})), None, |url: String, _| {
            fetched.borrow_mut().push(url.clone());
            let slow = files.iter().position(|file| *file == url);
            let body = match url.as_str() {
                E => Some(String::new()),
                M => Some(idx.clone()),
                _ => slow.map(|i| urlset(&[&format!("https://e.com/p{i}")])),
            };
            async move {
                if slow.is_some() {
                    tokio::time::sleep(Duration::from_secs(50)).await;
                }
                let Some(html) = body else {
                    return Err("unreachable".to_string());
                };
                Ok(PageData {
                    status: Some(200),
                    url,
                    html,
                    ..Default::default()
                })
            }
        })
        .await
        .unwrap();
        assert_eq!(out.stopped, "max_time");
        assert_eq!(out.urls, [E, "https://e.com/p0", "https://e.com/p1"]);
        // `s2` starts at 100 s and is dropped at 120 s.
        assert_eq!(began.elapsed().as_secs(), 120);
        assert_eq!(
            fetched.into_inner(),
            [
                E,
                R,
                M,
                "https://e.com/s0.xml",
                "https://e.com/s1.xml",
                "https://e.com/s2.xml"
            ]
        );
    }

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
        let read = |page| read_sitemap(&page, parse_sitemap);
        assert_eq!(
            read(page(Some(gz(xml)), "\u{fffd}junk")),
            (
                xml.len(),
                Some(Sitemap::Urls(vec!["https://e.com/a".into()]))
            )
        );
        let mut two = gz(b"<urlset><url><loc>https://e.com/a</loc></url>");
        two.extend(gz(b"<url><loc>https://e.com/b</loc></url></urlset>"));
        assert_eq!(
            read(page(Some(two), "")).1,
            Some(Sitemap::Urls(vec![
                "https://e.com/a".into(),
                "https://e.com/b".into()
            ]))
        );
        assert_eq!(
            read(page(None, "<urlset/>")),
            (9, Some(Sitemap::Urls(vec![])))
        );
        // Compat mode: `raw` is None, so a gzip body is junk text and not a sitemap (spec rule 8).
        assert_eq!(read(page(None, "\u{1f}\u{fffd}\u{8}junk")).1, None);
        assert_eq!(read(page(Some(vec![0x1f, 0x8b, 0, 0]), "")), (4, None));
        // A parser panic is not a sitemap, and the text still counts toward `max_bytes`.
        let boom: fn(&str) -> Option<Sitemap> = |_| panic!("parser bug");
        assert_eq!(
            read_sitemap(&page(Some(gz(xml)), ""), boom),
            (xml.len(), None)
        );
        assert_eq!(read_sitemap(&page(None, "<urlset/>"), boom), (9, None));
        assert_eq!(
            inflate_gzip(&gz(&[b' '; 1024]), 1024).map(|v| v.len()),
            Some(1024)
        );
        assert_eq!(inflate_gzip(&gz(&[b' '; 1025]), 1024), None);
    }

    #[test]
    fn a_cut_inside_a_comment_keeps_the_entries_before_it() {
        let entry = |name: &str| format!("<url><loc>https://e.com/{name}</loc></url>");
        let hidden = entry("hidden").repeat(MAX_PARSE_BYTES / 20);
        let text = format!(
            "<urlset>{}<!-- closed --><n><![CDATA[ <!-- ]]></n>{}<!-- {hidden} -->{}</urlset>",
            entry("a"),
            entry("b"),
            entry("late"),
        );
        let locs = ["https://e.com/a", "https://e.com/b"].map(String::from);
        assert_eq!(parse_sitemap(&text), Some(Sitemap::Urls(locs.to_vec())));

        // `<!--` inside CDATA opens no comment.
        let text = format!(
            "<urlset>{}<n><![CDATA[ <!-- ]]></n>{hidden}</urlset>",
            entry("a")
        );
        let Some(Sitemap::Urls(locs)) = parse_sitemap(&text) else {
            panic!("not a sitemap")
        };
        assert!(locs.len() > 50_000, "{}", locs.len());
    }

    #[test]
    fn parse_sitemap_refuses_default_attributes() {
        // The parser would add them to every element: 4 MiB of `<a/>` took 4.8 GB.
        let text = r#"<!DOCTYPE urlset [<!ATTLIST a b CDATA "">]><urlset><a/></urlset>"#;
        assert_eq!(parse_sitemap(text), None);
    }

    #[test]
    fn escaped_ampersands_have_no_limit() {
        let entry = "<url><loc>https://e.com/?a=1&amp;b=2</loc></url>";
        let text = format!("<urlset>{}</urlset>", entry.repeat(10_001));
        let Some(Sitemap::Urls(locs)) = parse_sitemap(&text) else {
            panic!("not a sitemap")
        };
        assert_eq!(locs.len(), 10_001);
        assert_eq!(locs[0], "https://e.com/?a=1&b=2");
    }

    #[test]
    fn parse_sitemap_reads_only_the_first_4_mib() {
        let mut xml = String::from("<urlset>");
        let mut total = 0;
        while xml.len() < MAX_PARSE_BYTES + 1_000_000 {
            xml.push_str(&format!("<url><loc>https://e.com/{total}</loc></url>"));
            total += 1;
        }
        xml.push_str("</urlset>");
        let Some(Sitemap::Urls(urls)) = parse_sitemap(&xml) else {
            panic!("not a sitemap")
        };
        assert!(
            urls.len() > 100_000 && urls.len() < total,
            "{} of {total}",
            urls.len()
        );
        // Exactly the first entries, each one whole.
        assert!(
            urls.iter()
                .enumerate()
                .all(|(i, u)| *u == format!("https://e.com/{i}"))
        );
        // An entity declaration past the cut never reaches the parser.
        let late = format!(
            "<urlset><url><loc>https://e.com/a</loc></url>{}<!ENTITY x \"y\"></urlset>",
            " ".repeat(MAX_PARSE_BYTES)
        );
        assert_eq!(
            parse_sitemap(&late),
            Some(Sitemap::Urls(vec!["https://e.com/a".into()]))
        );
        // The whole text still counts toward max_bytes (rule 14).
        let page = PageData {
            status: Some(200),
            url: "https://e.com/s.xml".into(),
            html: xml.clone(),
            ..Default::default()
        };
        assert_eq!(read_sitemap(&page, parse_sitemap).0, xml.len());
        // The gzip path decodes only the head and reads what the plain path reads, even when a
        // byte-order mark and blank lines come first (the cut is made before they are dropped).
        let bom = format!("\u{feff}\r\n\r\n{xml}");
        let gz_page = PageData {
            raw: Some(gz(bom.as_bytes())),
            ..page
        };
        let plain = parse_sitemap(&bom);
        assert!(matches!(&plain, Some(Sitemap::Urls(u)) if u.len() > 100_000));
        assert!(read_sitemap(&gz_page, parse_sitemap) == (bom.len(), plain));
    }
}
