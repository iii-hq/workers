use std::fmt;
use std::time::{Duration, Instant};

use hpke::kem::X25519HkdfSha256;
use hpke::{Kem, Serializable};

use super::package::{Parts, PrivateKey};
use super::{Code, Purpose, Refusal, Words};
use crate::{SiteCookies, unix_now};

/// How long a code can be used after it was made.
pub const VALID_FOR: Duration = Duration::from_secs(300);
const MAX_WRONG: u32 = 5;

/// A code and the key that opens the one package made for it. It opens one, for
/// a while, and after five wrong ones none. The key is wiped as soon as it can't
/// be used any more, and when this is dropped.
pub struct Offer {
    code: Code,
    /// Boxed as soon as it is made, so moving this copies no key. The library that
    /// makes it gives it back by value: that one copy on the stack isn't wiped.
    key: Option<Box<PrivateKey>>,
    made: Instant,
    wrong: u32,
}

/// What is kept of a package.
#[derive(Debug)]
pub struct Opened {
    pub words: Words,
    pub sites: Vec<SiteCookies>,
}

impl Offer {
    /// `None` when the purpose breaks a rule of the format or doesn't fit into a
    /// code, or without a source of random numbers.
    #[must_use]
    pub fn new(purpose: Purpose, now: Instant) -> Option<Self> {
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).ok()?;
        let (key, public) = X25519HkdfSha256::gen_keypair();
        let key = Box::new(key);
        let until = unix_now() + VALID_FOR.as_secs();
        let code = Code::make(&public.to_bytes(), secret, until, purpose)?;
        Some(Self::with(code, key, now))
    }

    pub(super) fn with(code: Code, key: Box<PrivateKey>, now: Instant) -> Self {
        Self {
            code,
            key: Some(key),
            made: now,
            wrong: 0,
        }
    }

    #[must_use]
    pub fn code(&self) -> &Code {
        &self.code
    }

    /// Whether it opens nothing any more. Wipes the key when the time is up.
    pub fn is_over(&mut self, now: Instant) -> bool {
        if now.saturating_duration_since(self.made) > VALID_FOR {
            self.key = None;
        }
        self.key.is_none()
    }

    /// The question a sender asks before it reads anything: whether this is the
    /// `id` of a code that can still be used. It doesn't count as a try.
    pub fn knows(&mut self, id: &[u8], now: Instant) -> Result<(), Refusal> {
        if id != self.code.id() {
            Err(Refusal::OtherCode)
        } else if self.is_over(now) {
            Err(Refusal::CodeOver)
        } else {
            Ok(())
        }
    }

    /// The checks of the document, in its order.
    pub fn open(&mut self, package: &[u8], now: Instant) -> Result<Opened, Refusal> {
        let parts = Parts::of(package, &self.code)?;
        if self.is_over(now) {
            return Err(Refusal::CodeOver);
        }
        let key = self.key.as_ref().ok_or(Refusal::CodeOver)?;
        match parts.open(&self.code, key) {
            Ok(sites) => {
                self.key = None;
                Ok(Opened {
                    words: parts.words(&self.code),
                    sites,
                })
            }
            Err(refusal) => {
                self.wrong += 1;
                if self.wrong >= MAX_WRONG {
                    self.key = None;
                }
                Err(refusal)
            }
        }
    }
}

impl fmt::Debug for Offer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Offer([hidden])")
    }
}
