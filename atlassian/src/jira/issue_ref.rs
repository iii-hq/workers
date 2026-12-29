//! How a call names an issue: by its key, or by its address in a browser.
use url::Url;

use crate::error::{Failure, Res, codes};

#[derive(Clone, Debug, PartialEq)]
pub struct IssueRef {
    /// `WEB-12`, in upper case.
    pub key: String,
    /// From an address: the site it is on.
    pub host: Option<String>,
}

impl IssueRef {
    pub fn parse(text: &str) -> Res<Self> {
        let text = text.trim();
        let wrong = || {
            Failure::new(
                codes::INVALID_REQUEST,
                "write the issue as its key, such as WEB-12, or as its address, https://<site>.atlassian.net/browse/WEB-12",
            )
        };
        if let Some(key) = key_of(text) {
            return Ok(Self { key, host: None });
        }
        let url = Url::parse(text).ok().filter(|url| url.scheme() == "https");
        let url = url.ok_or_else(wrong)?;
        let mut parts = url.path_segments().ok_or_else(wrong)?;
        let named = match (parts.next(), parts.next()) {
            (Some("browse"), Some(key)) => key_of(key),
            // A board or a filter with the issue open beside it.
            _ => url
                .query_pairs()
                .find(|(name, _)| name == "selectedIssue")
                .and_then(|(_, key)| key_of(&key)),
        };
        Ok(Self {
            key: named.ok_or_else(wrong)?,
            host: Some(url.host_str().ok_or_else(wrong)?.to_owned()),
        })
    }
}

/// A key goes into an address, so it is letters, digits and `_`, a hyphen and a number, and nothing else.
fn key_of(text: &str) -> Option<String> {
    let (project, number) = text.rsplit_once('-')?;
    let letters = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let holds = project.starts_with(|c: char| c.is_ascii_alphabetic())
        && project.len() <= 100
        && project.chars().all(letters)
        && (1..=18).contains(&number.len())
        && number.chars().all(|c| c.is_ascii_digit());
    holds.then(|| text.to_ascii_uppercase())
}

/// The key of a project, for the same reason.
pub fn project_key(text: &str) -> Res<String> {
    let text = text.trim();
    let letters = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if text.is_empty() || text.len() > 100 || !text.chars().all(letters) {
        return Err(Failure::new(
            codes::INVALID_REQUEST,
            "write the project as its key, such as WEB",
        ));
    }
    Ok(text.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Option<(String, Option<String>)> {
        IssueRef::parse(text).ok().map(|one| (one.key, one.host))
    }

    #[test]
    fn a9_a_key_and_an_address_name_an_issue() {
        assert_eq!(parsed(" web-12 "), Some(("WEB-12".into(), None)));
        let there = Some(("WEB-12".into(), Some("example.atlassian.net".into())));
        for address in [
            "https://example.atlassian.net/browse/WEB-12",
            "https://example.atlassian.net/browse/WEB-12?focusedCommentId=1#x",
            "https://Example.atlassian.net/jira/software/projects/WEB/boards/1?selectedIssue=WEB-12",
        ] {
            assert_eq!(parsed(address), there, "{address}");
        }
    }

    #[test]
    fn a8b_what_does_not_look_like_a_key_is_refused() {
        for wrong in [
            "",
            "WEB",
            "WEB-",
            "-12",
            "12-12",
            "WEB-12/comment",
            "WEB-12?x=1",
            "../WEB-12",
            "WEB-1%2F2",
            "WÖB-12",
            "http://example.atlassian.net/browse/WEB-12",
            "https://example.atlassian.net/browse/",
            "https://example.atlassian.net/wiki/WEB-12",
        ] {
            assert_eq!(parsed(wrong), None, "{wrong}");
        }
        assert_eq!(project_key("web").unwrap(), "WEB");
        for wrong in ["", "WEB/..", "W B", "WEB?"] {
            assert!(project_key(wrong).is_err(), "{wrong}");
        }
    }
}
