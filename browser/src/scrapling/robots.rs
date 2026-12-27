//! robots.txt per RFC 9309; only the `User-agent: *` group applies, because
//! the worker sends a browser User-Agent with no product token of its own.

use std::time::Duration;

/// Spec rule 2: lines that end past this byte are ignored (RFC 9309 section 2.5).
const MAX_PARSE_BYTES: usize = 512_000;

/// A longer path is not compared: it is disallowed when the file has any
/// `Disallow` rule, so a hostile file and a huge link cost milliseconds per URL.
const MAX_PATH_BYTES: usize = 8_192;

/// The merged `*` group rules, the Crawl-delay and the Sitemap lines of one
/// robots.txt.
#[derive(Debug)]
pub struct Robots {
    /// (allow, pattern after `normalize`).
    rules: Vec<(bool, String)>,
    delay: Option<Duration>,
    sitemaps: Vec<String>,
}

/// Spec rules 1 to 5, 8 and 9. Never fails: text with no usable line allows
/// everything.
pub fn parse(text: &str) -> Robots {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut read = text.len() - body.len();
    let (mut rules, mut delay, mut sitemaps) = (Vec::new(), None, Vec::new());
    let (mut in_star, mut agent_run) = (false, false);
    for line in body.split(['\r', '\n']) {
        if read + line.len() > MAX_PARSE_BYTES {
            break;
        }
        read += line.len() + 1;
        let line = line.split('#').next().unwrap_or_default();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "user-agent" => {
                if !agent_run {
                    in_star = false;
                }
                in_star |= value == "*";
                agent_run = true;
            }
            key @ ("allow" | "disallow") => {
                agent_run = false;
                if in_star && !value.is_empty() {
                    rules.push((key == "allow", normalize(value)));
                }
            }
            "crawl-delay" if in_star => {
                if let Ok(v) = value.parse::<f64>()
                    && v.is_finite()
                    && v > 0.0
                {
                    let d = Duration::try_from_secs_f64(v).unwrap_or(Duration::MAX);
                    delay = delay.max(Some(d));
                }
            }
            "sitemap" if !value.is_empty() => sitemaps.push(value.to_string()),
            _ => {}
        }
    }
    Robots {
        rules,
        delay,
        sitemaps,
    }
}

impl Robots {
    /// Spec rule 7. `path_and_query` is percent-encoded as `url::Url` writes it.
    pub fn allowed(&self, path_and_query: &str) -> bool {
        if path_and_query == "/robots.txt" || self.rules.iter().all(|(allow, _)| *allow) {
            return true;
        }
        if path_and_query.len() > MAX_PATH_BYTES {
            return false;
        }
        let path = normalize(path_and_query);
        self.rules
            .iter()
            .filter(|(_, pattern)| matches(pattern, &path))
            .map(|(allow, pattern)| (pattern.len(), *allow))
            .max()
            .is_none_or(|(_, allow)| allow)
    }

    /// Spec rule 8: the largest valid `*` group Crawl-delay.
    pub fn crawl_delay(&self) -> Option<Duration> {
        self.delay
    }

    /// Spec rule 9: every non-empty Sitemap value, in file order.
    pub fn sitemaps(&self) -> &[String] {
        &self.sitemaps
    }
}

/// Spec rule 5: one spelling for patterns and paths (RFC 9309 section 2.2.2). A
/// byte outside ASCII becomes `%XX`, the escape of an unreserved character is
/// decoded, and any other escape gets uppercase hex.
fn normalize(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        let hex = |at: usize| bytes.get(at).and_then(|b| char::from(*b).to_digit(16));
        let escaped = match (byte, hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => Some((high * 16 + low) as u8),
            _ => None,
        };
        i += if escaped.is_some() { 3 } else { 1 };
        match escaped {
            Some(b) if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => out.push(b.into()),
            None if byte.is_ascii() => out.push(byte.into()),
            _ => out.push_str(&format!("%{:02X}", escaped.unwrap_or(byte))),
        }
    }
    out
}

/// Spec rule 6. Each literal between stars is taken at its first place after
/// the previous one, so a pattern costs one pass over the path.
fn matches(pattern: &str, path: &str) -> bool {
    let (pattern, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let Some((head, tail)) = pattern.rsplit_once('*') else {
        return path
            .strip_prefix(pattern)
            .is_some_and(|rest| !anchored || rest.is_empty());
    };
    let mut parts = head.split('*');
    let Some(mut rest) = path.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    for part in parts {
        let Some((_, after)) = rest.split_once(part) else {
            return false;
        };
        rest = after;
    }
    if anchored {
        rest.ends_with(tail)
    } else {
        rest.contains(tail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_the_star_group_applies_and_star_groups_merge() {
        let r = parse(
            "User-agent: Googlebot\nDisallow: /\n\nUser-agent: *\nDisallow: /a\nSitemap: https://e.com/s.xml\nDisallow: /b\nUser-agent: other\nDisallow: /c\nUser-agent: *\nDisallow: /d\n",
        );
        for p in ["/a", "/b/x", "/d"] {
            assert!(!r.allowed(p), "{p}");
        }
        for p in ["/", "/c", "/e"] {
            assert!(r.allowed(p), "{p}");
        }
        assert_eq!(r.sitemaps(), ["https://e.com/s.xml"]);
        assert!(
            parse("User-agent: bot\nDisallow: /\n").allowed("/"),
            "no * group: all allowed"
        );
    }

    #[test]
    fn consecutive_user_agent_lines_share_one_group() {
        assert!(!parse("User-agent: bot\nUser-agent: *\nDisallow: /x\n").allowed("/x"));
    }

    #[test]
    fn longest_match_wins_and_allow_wins_a_tie() {
        let r = parse(
            "User-agent: *\nDisallow: /shop\nAllow: /shop/public\nAllow: /tie\nDisallow: /tie\n",
        );
        assert!(!r.allowed("/shop/cart"));
        assert!(r.allowed("/shop/public/a"));
        assert!(r.allowed("/tie"));
    }

    #[test]
    fn wildcards_end_anchor_and_case() {
        let r =
            parse("User-agent: *\nDisallow: /*.pdf$\nDisallow: /search*q=\nDisallow: /exact$\n");
        assert!(!r.allowed("/doc.pdf"));
        assert!(r.allowed("/doc.pdf?x=1"));
        assert!(r.allowed("/DOC.PDF"));
        assert!(!r.allowed("/search?q=a"));
        assert!(!r.allowed("/searchall?x=1&q=a"));
        assert!(!r.allowed("/exact"));
        assert!(r.allowed("/exact/more"));
    }

    #[test]
    fn comments_bom_key_case_cr_and_empty_values() {
        let r = parse("\u{feff}USER-AGENT: * # all\rDISALLOW: /x # not /y\rDisallow:\rAllow:\r");
        assert!(!r.allowed("/x"));
        assert!(r.allowed("/y"));
        assert!(r.allowed("/"));
    }

    #[test]
    fn rules_before_any_user_agent_are_ignored_and_robots_txt_is_allowed() {
        let r = parse("Disallow: /\nUser-agent: *\nDisallow: /x\n");
        assert!(r.allowed("/"));
        assert!(!r.allowed("/x"));
        let all = parse("User-agent: *\nDisallow: /\n");
        assert!(all.allowed("/robots.txt"));
        assert!(!all.allowed("/"));
    }

    #[test]
    fn non_ascii_patterns_match_the_percent_encoded_path() {
        let r = parse("User-agent: *\nDisallow: /wiki/Служебная:\n");
        let u = url::Url::parse("https://e.com/wiki/Служебная:Поиск?q=1").unwrap();
        assert!(!r.allowed(&u[url::Position::BeforePath..url::Position::AfterQuery]));
        assert!(r.allowed("/wiki/Main"));
    }

    #[test]
    fn crawl_delay_is_the_largest_valid_star_value() {
        let r = parse(
            "User-agent: other\nDisallow: /o\nCrawl-delay: 99\nUser-agent: *\nCrawl-delay: 2\nCrawl-delay: 0.5\nCrawl-delay: NaN\nCrawl-delay: inf\nCrawl-delay: -3\nCrawl-delay: 0\nCrawl-delay: soon\n",
        );
        assert_eq!(r.crawl_delay(), Some(Duration::from_secs(2)));
        assert_eq!(
            parse("User-agent: *\nCrawl-delay: 1e30\n").crawl_delay(),
            Some(Duration::MAX)
        );
        assert_eq!(parse("User-agent: *\nDisallow: /\n").crawl_delay(), None);
    }

    #[test]
    fn sitemaps_come_from_anywhere_in_file_order() {
        let r = parse(
            "Sitemap: https://e.com/a.xml\nUser-agent: x\nSITEMAP:   https://e.com/b.xml  \nsitemap:\n",
        );
        assert_eq!(r.sitemaps(), ["https://e.com/a.xml", "https://e.com/b.xml"]);
    }

    #[test]
    fn an_html_page_has_no_rules() {
        let r = parse(
            "<html><body><h1>Not found: try /home</h1>\n<a href=\"/\">home</a></body></html>",
        );
        assert!(r.allowed("/") && r.allowed("/home") && r.sitemaps().is_empty());
    }

    #[test]
    fn parsing_stops_after_500_kib() {
        let text = format!(
            "User-agent: *\n#{}\nDisallow: /late\nSitemap: https://e.com/late.xml\n",
            "x".repeat(512_000)
        );
        let r = parse(&text);
        assert!(r.allowed("/late"));
        assert!(r.sitemaps().is_empty());
        // 14 + 511,971 + 15: `Disallow: /edge` ends exactly at byte 512,000.
        let pad = "x".repeat(512_000 - 31);
        let edge = parse(&format!(
            "User-agent: *\n#{pad}\nDisallow: /edge\nDisallow: /late\n"
        ));
        assert!(
            !edge.allowed("/edge"),
            "a line ending at byte 512,000 is read"
        );
        assert!(edge.allowed("/late"));
    }

    #[test]
    fn a_long_literal_costs_one_pass() {
        // Comparing byte by byte from every start took minutes on input like this.
        let start = std::time::Instant::now();
        let pattern = format!("*{}b", "a".repeat(100_000));
        assert!(!matches(&pattern, &"a".repeat(200_000)));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_path_over_8_kib_is_disallowed_when_there_is_a_disallow_rule() {
        let r = parse("User-agent: *\nDisallow: /x\n");
        let path = |len: usize| format!("/{}", "a".repeat(len - 1));
        assert!(r.allowed(&path(8_192)));
        assert!(!r.allowed(&path(8_193)));
        for no_disallow in ["", "User-agent: *\nAllow: /\n"] {
            assert!(parse(no_disallow).allowed(&path(8_193)), "{no_disallow}");
        }
    }

    #[test]
    fn percent_escapes_compare_in_one_spelling() {
        let r = parse("User-agent: *\nDisallow: /private\nDisallow: /%7Ejoe\nDisallow: /a%3cb\n");
        for p in ["/%70rivate", "/~joe", "/%7ejoe", "/a%3Cb"] {
            assert!(!r.allowed(p), "{p}");
        }
        // An escaped slash is not a path separator, and a lone `%` stays.
        let r = parse("User-agent: *\nDisallow: /a/b\nDisallow: /100%\n");
        assert!(r.allowed("/a%2Fb"));
        assert!(!r.allowed("/100%"));
    }

    #[test]
    fn many_wildcards_do_not_backtrack_exponentially() {
        let r = parse(&format!("User-agent: *\nDisallow: /{}$\n", "*a".repeat(40)));
        assert!(r.allowed(&format!("/{}b", "a".repeat(5_000))));
    }
}
