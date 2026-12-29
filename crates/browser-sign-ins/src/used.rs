//! The addresses sign-ins were sent to before.

use std::io::{self, Write};

use crate::{Address, Host};

/// Whether sign-ins were sent to this address before. An unreadable list says
/// no: then the address is shown as new.
#[must_use]
pub fn was_used(host: &Host, address: &Address) -> bool {
    std::fs::read_to_string(&host.used_addresses)
        .is_ok_and(|list| list.lines().any(|line| line == address.as_str()))
}

/// Puts the address on the list, once.
pub fn remember(host: &Host, address: &Address) -> io::Result<()> {
    if was_used(host, address) {
        return Ok(());
    }
    if let Some(folder) = host.used_addresses.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut list = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&host.used_addresses)?;
    writeln!(list, "{}", address.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Os;

    #[test]
    fn an_address_is_new_until_it_is_remembered() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::at(Os::Linux, home.path());
        let address = |text: &str| Address::parse(text).unwrap();
        let mine = address("https://iii.example.com");
        assert!(!was_used(&host, &mine));
        remember(&host, &mine).unwrap();
        remember(&host, &mine).unwrap();
        assert!(was_used(&host, &mine));
        assert!(!was_used(&host, &address("https://iii.example.com:8443")));
        assert!(!was_used(&host, &address("https://iii.example.co")));
        let list = std::fs::read_to_string(&host.used_addresses).unwrap();
        assert_eq!(list, "https://iii.example.com\n");
    }
}
