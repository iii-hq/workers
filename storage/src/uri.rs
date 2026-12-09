//! `iii://storage/<bucket>/<key>`: the engine-wide reference to an object,
//! which the iii apps and the ADE open in their own viewers. Unlike a presigned
//! URL it carries no token and does not expire, so it is what an agent shows
//! the person.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// Everything but RFC 3986's unreserved characters (`A-Z a-z 0-9 - . _ ~`)
/// is escaped inside a segment.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

const PREFIX: &str = "iii://storage/";

/// The reference to `key` in `bucket` (the bucket's name in this worker's
/// configuration, the one every call takes), or `None` for an object no
/// reference can name: a key with an empty, `.` or `..` segment (a final `/`,
/// a folder marker, aside), a bucket that is empty, `.`, `..` or holds a `/`,
/// or a control character in either. Those are the items the apps refuse to
/// open from a link (`StorageLink.of`), and a `.` or `..` segment would be
/// normalised away by a URL parser.
///
/// The bucket and each `/`-separated segment of the key are percent-encoded
/// as UTF-8; the `/` between them stay. A final `.` of the whole reference is
/// written `%2E`, so a reference printed at the end of a sentence keeps its
/// last character; a `.` ending an inner segment stays as it is. The apps
/// format their own links the same way.
pub fn object_uri(bucket: &str, key: &str) -> Option<String> {
    if !nameable(bucket, key) {
        return None;
    }
    let mut uri = String::from(PREFIX);
    uri.extend(utf8_percent_encode(bucket, SEGMENT));
    for segment in key.split('/').filter(|_| !key.is_empty()) {
        uri.push('/');
        uri.extend(utf8_percent_encode(segment, SEGMENT));
    }
    if uri.ends_with('.') {
        uri.pop();
        uri.push_str("%2E");
    }
    Some(uri)
}

fn nameable(bucket: &str, key: &str) -> bool {
    if matches!(bucket, "" | "." | "..") || bucket.contains('/') {
        return false;
    }
    if bucket.chars().chain(key.chars()).any(char::is_control) {
        return false;
    }
    if key.is_empty() {
        return true;
    }
    let path = key.strip_suffix('/').unwrap_or(key);
    !path
        .split('/')
        .any(|segment| matches!(segment, "" | "." | ".."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_encodes_segments() {
        let uri = |bucket: &str, key: &str| object_uri(bucket, key);
        assert_eq!(
            uri("acme-reports", "q4/summary.pdf").as_deref(),
            Some("iii://storage/acme-reports/q4/summary.pdf")
        );
        assert_eq!(
            uri("acme-reports", "q4 drafts/résumé #2?.md").as_deref(),
            Some("iii://storage/acme-reports/q4%20drafts/r%C3%A9sum%C3%A9%20%232%3F.md")
        );
        // Reserved characters inside a segment are escaped; `/` separates.
        assert_eq!(
            uri("b", "a+b=c&d;e:f@g,h!i*j'k(l)m$n").as_deref(),
            Some("iii://storage/b/a%2Bb%3Dc%26d%3Be%3Af%40g%2Ch%21i%2Aj%27k%28l%29m%24n")
        );
        assert_eq!(
            uri("b", "logs/~tmp_1-2.txt").as_deref(),
            Some("iii://storage/b/logs/~tmp_1-2.txt")
        );
        assert_eq!(
            uri("my bucket", "k").as_deref(),
            Some("iii://storage/my%20bucket/k")
        );
        // A folder marker keeps its trailing slash.
        assert_eq!(uri("b", "q4/").as_deref(), Some("iii://storage/b/q4/"));
        // A final dot survives being printed at a sentence's end; an inner
        // segment's final dot stays.
        assert_eq!(
            uri("b", "notes.").as_deref(),
            Some("iii://storage/b/notes%2E")
        );
        assert_eq!(uri("b", "a./b").as_deref(), Some("iii://storage/b/a./b"));
        assert_eq!(
            uri("b", "a./b.").as_deref(),
            Some("iii://storage/b/a./b%2E")
        );
        assert_eq!(
            uri("b", "v1.2/x.tar.gz").as_deref(),
            Some("iii://storage/b/v1.2/x.tar.gz")
        );
        assert_eq!(uri("b", "...").as_deref(), Some("iii://storage/b/..%2E"));
        assert_eq!(uri("b", ".env").as_deref(), Some("iii://storage/b/.env"));
    }

    /// Keys a listing may hold but no reference can name have no `uri`.
    #[test]
    fn uri_absent_for_dot_segments() {
        for key in [
            ".", "..", "./a", "../a", "a/.", "a/..", "a/../b", "a/./b", "./", "../", "a//b", "//a",
            "/", "/a", "a\nb", "a\u{7f}b",
        ] {
            assert_eq!(object_uri("b", key), None, "{key:?}");
        }
        for bucket in ["", ".", "..", "a/b", "a\tb"] {
            assert_eq!(object_uri(bucket, "k"), None, "{bucket:?}");
        }
        // The bucket itself, as the apps' root link.
        assert_eq!(object_uri("b", "").as_deref(), Some("iii://storage/b"));
    }
}
