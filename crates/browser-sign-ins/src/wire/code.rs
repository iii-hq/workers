use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Address, Secret};

const BEGINNING: &str = "iii-sign-ins-";
const VERSION: &str = "1.";
const MAX_LENGTH: usize = 1000;
const MAX_NAME: usize = 80;
const MAX_HOSTS: usize = 16;

/// The kind of receiver that made a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Receiver {
    /// iii's browser.
    Browser,
    /// An account of a service.
    Account,
}

/// The one service a receiver takes sign-ins for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    #[serde(rename = "service")]
    pub name: String,
    /// In lower case, without a dot in front. A receiver takes them from the
    /// service's registered description, never from whoever asks for a code.
    pub hosts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Any {
    Any,
}

/// How [`Sites`] is written: a word, or the service.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Written {
    Any(Any),
    Of(Service),
}

/// Which sites a receiver takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Written", into = "Written")]
pub enum Sites {
    Any,
    Of(Service),
}

impl From<Written> for Sites {
    fn from(written: Written) -> Self {
        match written {
            Written::Any(Any::Any) => Self::Any,
            Written::Of(service) => Self::Of(service),
        }
    }
}

impl From<Sites> for Written {
    fn from(sites: Sites) -> Self {
        match sites {
            Sites::Any => Self::Any(Any::Any),
            Sites::Of(service) => Self::Of(service),
        }
    }
}

impl Sites {
    /// The only hosts whose cookies are taken; `None` for all.
    #[must_use]
    pub fn hosts(&self) -> Option<&[String]> {
        match self {
            Self::Any => None,
            Self::Of(service) => Some(&service.hosts),
        }
    }
}

/// What a code is for, as its maker says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purpose {
    pub receiver: Receiver,
    /// Where the person has this iii open.
    pub address: Address,
    /// Where the sign-ins go, in words the person knows.
    pub into: String,
    pub sites: Sites,
}

/// What a receiver makes and the person pastes. It is a secret: `Debug` prints
/// nothing of it.
pub struct Code {
    text: Secret,
    key: [u8; 32],
    until: u64,
    purpose: Purpose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeError {
    NotACode,
    OtherVersion,
    OtherAddress,
    Over,
}

impl CodeError {
    /// Its name in the document.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::NotACode => "not_a_code",
            Self::OtherVersion => "other_version",
            Self::OtherAddress => "other_address",
            Self::Over => "code_over",
        }
    }
}

impl fmt::Display for CodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotACode => "That isn't a whole code. Copy all of it, from \"iii-sign-ins\" on.",
            Self::OtherVersion => {
                "That code is of another version. This program has to be updated."
            }
            // Which address it names is not said: a stranger's would only tell
            // the person what to type.
            Self::OtherAddress => {
                "That code was made at another address than the one you typed, so it isn't used. \
                 If somebody gave it to you, stop here: they would get your sign-ins."
            }
            Self::Over => {
                "That code is over: it works for five minutes. Make a new one. If it is new, look \
                 whether the clock of this computer is right."
            }
        })
    }
}

impl std::error::Error for CodeError {}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    receiver: Receiver,
    address: String,
    into: String,
    sites: Sites,
    until: u64,
    key: String,
    secret: String,
}

impl Code {
    pub fn parse(pasted: &str) -> Result<Self, CodeError> {
        let text = pasted.trim();
        if text.len() > MAX_LENGTH {
            return Err(CodeError::NotACode);
        }
        let rest = text.strip_prefix(BEGINNING).ok_or(CodeError::NotACode)?;
        let Some(encoded) = rest.strip_prefix(VERSION) else {
            let other = rest
                .split_once('.')
                .is_some_and(|(version, _)| version.parse::<u32>().is_ok());
            return Err(if other {
                CodeError::OtherVersion
            } else {
                CodeError::NotACode
            });
        };
        Self::read(text, encoded).ok_or(CodeError::NotACode)
    }

    fn read(text: &str, encoded: &str) -> Option<Self> {
        let payload = URL_SAFE_NO_PAD.decode(encoded).ok()?;
        let payload: Payload = serde_json::from_slice(&payload).ok()?;
        let _secret: [u8; 16] = fixed(&payload.secret)?;
        let key = fixed(&payload.key)?;
        // Written the one way there is, so that two can be compared.
        let address = Address::parse(&payload.address)
            .ok()
            .filter(|address| address.as_str() == payload.address)?;
        let sites_fit = match &payload.sites {
            Sites::Any => payload.receiver == Receiver::Browser,
            Sites::Of(service) => {
                is_name(&service.name)
                    && (1..=MAX_HOSTS).contains(&service.hosts.len())
                    && service.hosts.iter().all(|host| is_host(host))
            }
        };
        (is_name(&payload.into) && sites_fit).then(|| Self {
            text: Secret::new(text.to_string()),
            key,
            until: payload.until,
            purpose: Purpose {
                receiver: payload.receiver,
                address,
                into: payload.into,
                sites: payload.sites,
            },
        })
    }

    /// `None` when it breaks a rule of the document.
    pub(super) fn make(key: &[u8], secret: [u8; 16], until: u64, purpose: Purpose) -> Option<Self> {
        let payload = Payload {
            receiver: purpose.receiver,
            address: purpose.address.as_str().to_string(),
            into: purpose.into,
            sites: purpose.sites,
            until,
            key: URL_SAFE_NO_PAD.encode(key),
            secret: URL_SAFE_NO_PAD.encode(secret),
        };
        let payload = serde_json::to_vec(&payload).ok()?;
        let encoded = URL_SAFE_NO_PAD.encode(payload);
        Self::parse(&format!("{BEGINNING}{VERSION}{encoded}")).ok()
    }

    /// What the sender asks of a code before it reads anything: that it was
    /// made at the address the person typed, and isn't over. `now` is in
    /// seconds since 1970.
    pub fn check(&self, typed: &Address, now: u64) -> Result<(), CodeError> {
        if self.purpose.address != *typed {
            Err(CodeError::OtherAddress)
        } else if now > self.until {
            Err(CodeError::Over)
        } else {
            Ok(())
        }
    }

    /// The code itself: for showing it once, and for the calculations.
    #[must_use]
    pub fn text(&self) -> &str {
        self.text.expose()
    }

    /// What it is for. Its maker says so, which proves nothing.
    #[must_use]
    pub fn purpose(&self) -> &Purpose {
        &self.purpose
    }

    pub(super) fn key(&self) -> &[u8; 32] {
        &self.key
    }

    /// What a receiver knows its code by. It gives nothing of the code away.
    #[must_use]
    pub fn id(&self) -> [u8; 16] {
        let digest = Sha256::new()
            .chain_update("iii-sign-ins-1 id\0")
            .chain_update(self.text())
            .finalize();
        let mut id = [0u8; 16];
        id.copy_from_slice(&digest[..16]);
        id
    }
}

impl fmt::Debug for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Code([hidden])")
    }
}

fn fixed<const N: usize>(encoded: &str) -> Option<[u8; N]> {
    URL_SAFE_NO_PAD.decode(encoded).ok()?.try_into().ok()
}

fn is_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.chars().count()) && !name.chars().any(char::is_control)
}

/// A host in lower case without a dot in front, or an IPv6 address in brackets.
pub(crate) fn is_host(host: &str) -> bool {
    let ipv6 = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|address| address.parse::<std::net::Ipv6Addr>().is_ok());
    let plain = !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-._".contains(&b));
    (1..=253).contains(&host.len()) && (ipv6 || plain)
}
