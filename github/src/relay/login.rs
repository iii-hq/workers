//! The login a relay adds to a request, and the look for it in what comes
//! back.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use memchr::memmem;
use reqwest::header::HeaderValue;

/// A shorter one is no token of GitHub's, and would be found in everything.
const SHORTEST: usize = 8;

/// Not `Debug`, so that nothing prints it by accident.
pub(super) struct Login {
    token: String,
    /// As it goes over the wire to Git's address, after `Basic `.
    basic: String,
}

impl Login {
    /// `None` for what cannot be a token.
    pub fn new(token: &str) -> Option<Self> {
        let token = token.trim();
        let plain = token.bytes().all(|b| b.is_ascii_graphic());
        (plain && token.len() >= SHORTEST).then(|| Self {
            token: token.to_string(),
            basic: STANDARD.encode(format!("x-access-token:{token}")),
        })
    }

    pub fn for_git(&self) -> Option<HeaderValue> {
        hidden(format!("Basic {}", self.basic))
    }

    pub fn for_the_api(&self) -> Option<HeaderValue> {
        hidden(format!("Bearer {}", self.token))
    }

    fn forms(&self) -> [&[u8]; 2] {
        [self.token.as_bytes(), self.basic.as_bytes()]
    }

    pub fn is_in(&self, bytes: &[u8]) -> bool {
        let found = |form: &[u8]| memmem::find(bytes, form).is_some();
        self.forms().into_iter().any(found)
    }

    /// How many bytes at the end of `bytes` could be its start.
    pub fn may_start_in(&self, bytes: &[u8]) -> usize {
        let of = |form: &[u8]| {
            let most = bytes.len().min(form.len() - 1);
            let fits = |n: &usize| bytes.ends_with(&form[..*n]);
            (1..=most).rev().find(fits).unwrap_or(0)
        };
        self.forms().into_iter().map(of).max().unwrap_or(0)
    }
}

fn hidden(text: String) -> Option<HeaderValue> {
    let mut value = HeaderValue::try_from(text).ok()?;
    value.set_sensitive(true);
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_found_in_each_form_and_at_the_end() {
        let login = Login::new(" ghs_made-up-token\n").unwrap();
        assert!(login.is_in(b"a ghs_made-up-token b"));
        let basic = STANDARD.encode("x-access-token:ghs_made-up-token");
        assert!(login.is_in(format!("x{basic}x").as_bytes()));
        assert!(!login.is_in(b"ghs_made-up-toke"));
        assert_eq!(login.may_start_in(b"abc ghs_ma"), 6);
        assert_eq!(login.may_start_in(b"abc"), 0);
        for none in ["", "short", "ghs_with a space", "ghs_with\na line"] {
            assert!(Login::new(none).is_none(), "{none:?}");
        }
    }
}
