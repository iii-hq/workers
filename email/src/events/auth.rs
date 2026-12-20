//! What the account's own mail provider says about a message's DKIM, read from
//! the topmost `Authentication-Results` header (RFC 8601).
//!
//! A receiving server prepends the header it adds, so the topmost instance is
//! the last hop's: the account provider's. An instance further down was added
//! earlier, possibly by the sender, and is never read. Only the result is
//! kept: the headers themselves stay out of the event.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The DKIM verdict the account's provider recorded for one message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Authentication {
    /// `pass` when the provider verified at least one signature, `fail` when it
    /// reported DKIM but none passed, `none` when it reported nothing.
    pub dkim: String,
    /// The signing domain (`header.d`) of the aligned signature, else of the
    /// first passing one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Whether a passing signature's domain is the `From` domain or its parent.
    pub aligned: bool,
}

impl Default for Authentication {
    fn default() -> Self {
        Self {
            dkim: "none".into(),
            domain: None,
            aligned: false,
        }
    }
}

impl Authentication {
    /// The sender is who the `From` says: DKIM passed, signed for that domain.
    pub fn is_aligned_pass(&self) -> bool {
        self.dkim == "pass" && self.aligned
    }
}

/// The unfolded value of the first `name` header in `raw` (a message or just
/// its header block), which is the topmost one. Stops at the blank line.
pub fn first_header(raw: &[u8], name: &str) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    let mut found: Option<String> = None;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(value) = found.as_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
            continue;
        }
        if found.is_some() {
            break;
        }
        if let Some((field, value)) = line.split_once(':')
            && field.trim().eq_ignore_ascii_case(name)
        {
            found = Some(value.trim().to_owned());
        }
    }
    found
}

/// The ids in an `In-Reply-To` value, without the angle brackets.
pub fn message_ids(value: &str) -> Vec<String> {
    value
        .split('<')
        .skip(1)
        .filter_map(|part| part.split_once('>').map(|(id, _)| id.trim().to_owned()))
        .filter(|id| !id.is_empty())
        .collect()
}

/// The domain of an address, lower-cased.
pub fn domain_of(address: &str) -> Option<String> {
    let (_, domain) = address.rsplit_once('@')?;
    let domain = domain.trim().trim_end_matches('>').to_ascii_lowercase();
    (!domain.is_empty()).then_some(domain)
}

fn strip_comments(value: &str) -> String {
    let mut depth = 0usize;
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Whether `signer` is the `From` domain itself or a parent of it (relaxed
/// alignment, RFC 7489).
fn aligned(signer: &str, from_domain: &str) -> bool {
    from_domain == signer
        || from_domain
            .strip_suffix(signer)
            .is_some_and(|rest| rest.ends_with('.'))
}

/// Reads the DKIM results out of one `Authentication-Results` value, against
/// the domain of the `From` address.
pub fn dkim_result(header: Option<&str>, from_domain: Option<&str>) -> Authentication {
    let Some(header) = header else {
        return Authentication::default();
    };
    let from_domain = from_domain.map(str::to_ascii_lowercase);
    let cleaned = strip_comments(header);
    let mut result = Authentication::default();
    // The first segment is the authserv-id, not a result.
    for segment in cleaned.split(';').skip(1) {
        let segment = segment.replace(" =", "=").replace("= ", "=");
        let mut tokens = segment.split_whitespace();
        let Some(first) = tokens.next() else { continue };
        let Some((method, verdict)) = first.split_once('=') else {
            continue;
        };
        if !method.eq_ignore_ascii_case("dkim") {
            continue;
        }
        if !verdict.eq_ignore_ascii_case("pass") {
            if result.dkim == "none" {
                result.dkim = "fail".into();
            }
            continue;
        }
        let mut signer = None;
        for token in tokens {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            if key.eq_ignore_ascii_case("header.d") {
                signer = Some(value.to_ascii_lowercase());
            } else if key.eq_ignore_ascii_case("header.i") && signer.is_none() {
                signer = domain_of(value);
            }
        }
        result.dkim = "pass".into();
        let is_aligned = match (&signer, &from_domain) {
            (Some(signer), Some(from)) => aligned(signer, from),
            _ => false,
        };
        if is_aligned || result.domain.is_none() {
            result.domain = signer;
        }
        result.aligned |= is_aligned;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_topmost_header_wins_and_continuation_lines_are_joined() {
        let raw = b"Received: x\r\nAuthentication-Results: mx.example.net;\r\n dkim=pass header.d=example.com\r\nAuthentication-Results: forged; dkim=pass header.d=evil.test\r\nSubject: hi\r\n\r\nAuthentication-Results: in the body\r\n";
        let top = first_header(raw, "authentication-results").unwrap();
        assert_eq!(top, "mx.example.net; dkim=pass header.d=example.com");
    }

    #[test]
    fn a_pass_for_the_from_domain_or_its_parent_is_aligned() {
        let header = "mx.example.net; dkim=pass (good signature) header.d=example.com header.s=k1; spf=pass smtp.mailfrom=a@example.com";
        let same = dkim_result(Some(header), Some("example.com"));
        assert!(same.is_aligned_pass());
        assert_eq!(same.domain.as_deref(), Some("example.com"));
        assert!(dkim_result(Some(header), Some("Mail.Example.com")).is_aligned_pass());
    }

    #[test]
    fn a_pass_for_another_domain_is_not_aligned() {
        let header = "mx.example.net; dkim=pass header.d=other.test";
        let result = dkim_result(Some(header), Some("example.com"));
        assert_eq!(result.dkim, "pass");
        assert!(!result.aligned);
        assert!(!result.is_aligned_pass());
        let lookalike = dkim_result(
            Some("mx; dkim=pass header.d=ample.com"),
            Some("example.com"),
        );
        assert!(!lookalike.aligned, "a suffix that is not a parent label");
    }

    #[test]
    fn a_failure_or_no_dkim_at_all_never_passes() {
        let fail = dkim_result(
            Some("mx; dkim=fail header.d=example.com"),
            Some("example.com"),
        );
        assert_eq!(fail.dkim, "fail");
        assert!(!fail.is_aligned_pass());
        let spf_only = dkim_result(
            Some("mx; spf=pass smtp.mailfrom=a@example.com"),
            Some("example.com"),
        );
        assert_eq!(spf_only, Authentication::default());
        assert_eq!(
            dkim_result(None, Some("example.com")),
            Authentication::default()
        );
    }

    #[test]
    fn a_second_signature_can_be_the_aligned_one() {
        let header = "mx; dkim=pass header.d=list.test; dkim=pass header.i=@example.com";
        let result = dkim_result(Some(header), Some("example.com"));
        assert!(result.is_aligned_pass());
        assert_eq!(result.domain.as_deref(), Some("example.com"));
    }

    #[test]
    fn ids_are_read_without_brackets() {
        assert_eq!(
            message_ids("<a@x.test> <b@y.test>"),
            vec!["a@x.test", "b@y.test"]
        );
        assert!(message_ids("no ids").is_empty());
        assert_eq!(domain_of("Ana@Example.COM").as_deref(), Some("example.com"));
    }
}
