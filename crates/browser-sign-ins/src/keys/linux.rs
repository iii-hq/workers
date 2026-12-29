// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! The keyring over the Secret Service interface, which GNOME's keyring,
//! KWallet and KeePassXC answer. T3 Code asks through a small libsecret
//! program; this speaks to the service itself, so nothing has to be compiled
//! or installed beside it.
//!
//! The session is a `plain` one: the passphrase crosses the person's own
//! session bus as it is. Encrypting it would hide it from nobody, since who can
//! listen there can ask the keyring too.

use std::collections::HashMap;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zeroize::Zeroize;

use super::KeyError;
use crate::Secret;

const SERVICE: &str = "org.freedesktop.secrets";

/// `Item.GetSecret`: the session, its parameters, the secret, its type.
type ItemSecret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

pub(super) fn passphrase(application: &str) -> Result<Secret, KeyError> {
    let bus = Connection::session().map_err(|_| KeyError::Unavailable)?;
    let service = proxy(&bus, "/org/freedesktop/secrets", "Service")?;

    // By this attribute alone: items of older libraries name no schema.
    let attributes = HashMap::from([("application", application)]);
    let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = service
        .call("SearchItems", &(attributes,))
        .map_err(|_| KeyError::Unavailable)?;
    let item = match (unlocked.into_iter().next(), locked.into_iter().next()) {
        (Some(item), _) => item,
        (None, Some(item)) => {
            unlock(&bus, &service, &item)?;
            item
        }
        (None, None) => return Err(KeyError::Missing),
    };

    let (_, session): (OwnedValue, OwnedObjectPath) = service
        .call("OpenSession", &("plain", Value::from("")))
        .map_err(|_| KeyError::Unavailable)?;
    // Found and unlocked, but not handed out: that is a no.
    let (_, _, secret, _): ItemSecret = proxy(&bus, item.as_str(), "Item")?
        .call("GetSecret", &(&session,))
        .map_err(|_| KeyError::Refused)?;
    match String::from_utf8(secret) {
        Ok(text) if text.is_empty() => Err(KeyError::Missing),
        Ok(text) => Ok(Secret::new(text)),
        Err(error) => {
            error.into_bytes().zeroize();
            Err(KeyError::Unavailable)
        }
    }
}

fn proxy<'a>(
    bus: &Connection,
    path: &'a str,
    interface: &'static str,
) -> Result<Proxy<'a>, KeyError> {
    let interface = format!("org.freedesktop.Secret.{interface}");
    Proxy::new(bus, SERVICE, path, interface).map_err(|_| KeyError::Unavailable)
}

/// Unlocks the item's collection. The desktop asks the person and says when
/// they are done; there is no time limit.
fn unlock(bus: &Connection, service: &Proxy<'_>, item: &OwnedObjectPath) -> Result<(), KeyError> {
    let (_, question): (Vec<OwnedObjectPath>, OwnedObjectPath) = service
        .call("Unlock", &(vec![item],))
        .map_err(|_| KeyError::Unavailable)?;
    // "/" stands for: no question needed.
    if question.as_str() == "/" {
        return Ok(());
    }
    let prompt = proxy(bus, question.as_str(), "Prompt")?;
    let mut done = prompt
        .receive_signal("Completed")
        .map_err(|_| KeyError::Unavailable)?;
    prompt
        .call::<_, _, ()>("Prompt", &("",))
        .map_err(|_| KeyError::Unavailable)?;
    let answer = done.next().ok_or(KeyError::Unavailable)?;
    let body = answer.body();
    let (dismissed, _): (bool, OwnedValue) =
        body.deserialize().map_err(|_| KeyError::Unavailable)?;
    if dismissed {
        Err(KeyError::Refused)
    } else {
        Ok(())
    }
}
