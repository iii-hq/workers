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
/// configuration, the one every call takes). The bucket and each `/`-separated
/// segment of the key are percent-encoded as UTF-8; the `/` between them stay.
/// A final `.` is written `%2E`, so a reference printed at the end of a
/// sentence keeps its last character. The apps format their own links the
/// same way.
pub fn object_uri(bucket: &str, key: &str) -> String {
    let mut uri = String::from(PREFIX);
    uri.extend(utf8_percent_encode(bucket, SEGMENT));
    for segment in key.split('/') {
        uri.push('/');
        uri.extend(utf8_percent_encode(segment, SEGMENT));
    }
    if uri.ends_with('.') {
        uri.pop();
        uri.push_str("%2E");
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_encodes_segments() {
        assert_eq!(
            object_uri("acme-reports", "q4/summary.pdf"),
            "iii://storage/acme-reports/q4/summary.pdf"
        );
        assert_eq!(
            object_uri("acme-reports", "q4 drafts/résumé #2?.md"),
            "iii://storage/acme-reports/q4%20drafts/r%C3%A9sum%C3%A9%20%232%3F.md"
        );
        // Reserved characters inside a segment are escaped; `/` separates.
        assert_eq!(
            object_uri("b", "a+b=c&d;e:f@g,h!i*j'k(l)m$n"),
            "iii://storage/b/a%2Bb%3Dc%26d%3Be%3Af%40g%2Ch%21i%2Aj%27k%28l%29m%24n"
        );
        assert_eq!(
            object_uri("b", "logs/~tmp_1-2.txt"),
            "iii://storage/b/logs/~tmp_1-2.txt"
        );
        assert_eq!(object_uri("my bucket", "k"), "iii://storage/my%20bucket/k");
        // A folder marker keeps its trailing slash; empty segments stay.
        assert_eq!(object_uri("b", "q4/"), "iii://storage/b/q4/");
        assert_eq!(object_uri("b", "a//b"), "iii://storage/b/a//b");
        // A final dot survives being printed at a sentence's end.
        assert_eq!(object_uri("b", "notes."), "iii://storage/b/notes%2E");
        assert_eq!(
            object_uri("b", "v1.2/x.tar.gz"),
            "iii://storage/b/v1.2/x.tar.gz"
        );
    }
}
