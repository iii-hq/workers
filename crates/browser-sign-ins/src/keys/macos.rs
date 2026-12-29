// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

use security_framework::passwords::{PasswordOptions, generic_password};
use zeroize::Zeroize;

use super::KeyError;
use crate::Secret;

/// `errSecItemNotFound`.
const NOT_FOUND: i32 = -25300;

/// Asks the keychain from this process, so its question names this program. It
/// has no time limit: the person may have to look up their password.
pub(super) fn passphrase(service: &str, account: &str) -> Result<Secret, KeyError> {
    let options = PasswordOptions::new_generic_password(service, account);
    let bytes = generic_password(options).map_err(|error| {
        if error.code() == NOT_FOUND {
            KeyError::Missing
        } else {
            KeyError::Refused
        }
    })?;
    match String::from_utf8(bytes) {
        Ok(text) if text.is_empty() => Err(KeyError::Missing),
        Ok(text) => Ok(Secret::new(text)),
        Err(error) => {
            error.into_bytes().zeroize();
            Err(KeyError::Unavailable)
        }
    }
}
