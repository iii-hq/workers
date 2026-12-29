// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! The key a Chromium browser locks its cookies with. It is made from a
//! passphrase in the keychain (macOS) or the keyring (Linux).

use std::fmt;

use sha1::Sha1;
use zeroize::Zeroizing;

use crate::Secret;
use crate::host::Os;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

/// What is asked of the keychain or the keyring.
#[derive(Debug, Clone, Copy)]
pub struct KeyRequest {
    pub os: Os,
    /// The browser's name, to tell the person whose key it is.
    pub browser: &'static str,
    /// macOS: the item's service and account.
    pub keychain: Option<(&'static str, &'static str)>,
    /// Linux: the `application` it is filed under.
    pub application: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// The person said no, closed the question, or it stayed locked.
    Refused,
    Missing,
    /// There is no keyring here, or it doesn't answer.
    Unavailable,
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Refused => "The key of its cookies wasn't released.",
            Self::Missing => "There is no key for its cookies. Open that browser once, then try again.",
            Self::Unavailable => {
                "The keyring can't be reached. It has to run and be unlocked, as in a desktop session."
            }
        })
    }
}

/// Where a browser's passphrase comes from. The system may ask the person, so
/// a call can take as long as they need.
pub trait KeyStore {
    fn passphrase(&self, request: &KeyRequest) -> Result<Secret, KeyError>;
}

/// The keychain or the keyring of the person this runs as.
pub struct SystemKeys;

impl KeyStore for SystemKeys {
    fn passphrase(&self, request: &KeyRequest) -> Result<Secret, KeyError> {
        #[cfg(target_os = "macos")]
        if let Some((service, account)) = request.keychain {
            return macos::passphrase(service, account);
        }
        #[cfg(target_os = "linux")]
        if let Some(application) = request.application {
            return linux::passphrase(application);
        }
        let _ = request;
        Err(KeyError::Unavailable)
    }
}

/// An AES-128 key. It has no `Debug`, so nothing can print it.
pub(crate) struct Key(Zeroizing<[u8; 16]>);

impl Key {
    /// macOS makes a key in 1003 rounds, Linux in one.
    pub(crate) fn derive(passphrase: &str, os: Os) -> Self {
        let rounds = if os == Os::MacOs { 1003 } else { 1 };
        let mut key = Zeroizing::new([0u8; 16]);
        pbkdf2::pbkdf2_hmac::<Sha1>(passphrase.as_bytes(), b"saltysalt", rounds, &mut key[..]);
        Self(key)
    }

    pub(crate) fn bytes(&self) -> &[u8; 16] {
        &self.0
    }
}
