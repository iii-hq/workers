// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! The trusted lookup of a declared name, on the host and before the guest
//! exists. It tells a name that does not exist from a lookup that failed.
//!
//! ```text
//! getaddrinfo ─┬─ addresses ───────────────> Ok([..])
//!              ├─ EAI_NONAME, EAI_NODATA ──> Ok([])   (macOS: a name server must say so too)
//!              ├─ EAI_AGAIN ───────────────> Err(Temporary)
//!              └─ any other ───────────────> Err(Resolver)
//! ```

use std::ffi::CString;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use libc::c_int;

use super::policy::DestinationFault;

/// Every address of `name`, in the resolver's order; none when the name does
/// not exist or has no address. It blocks as long as the host's resolver does.
pub fn lookup(name: &str) -> Result<Vec<IpAddr>, DestinationFault> {
    let found = answer(getaddrinfo(name))?;
    // macOS gives EAI_NONAME also with no network and after a DNS failure.
    #[cfg(target_os = "macos")]
    if found.is_empty() {
        confirm::no_address(name)?;
    }
    Ok(found)
}

fn answer(found: Result<Vec<IpAddr>, c_int>) -> Result<Vec<IpAddr>, DestinationFault> {
    match found {
        Ok(addresses) if addresses.is_empty() => Err(DestinationFault::Resolver),
        Ok(addresses) => Ok(addresses),
        Err(libc::EAI_NONAME | libc::EAI_NODATA) => Ok(Vec::new()),
        Err(libc::EAI_AGAIN) => Err(DestinationFault::Temporary),
        Err(_) => Err(DestinationFault::Resolver),
    }
}

/// As `ToSocketAddrs`, which hides the error code.
fn getaddrinfo(name: &str) -> Result<Vec<IpAddr>, c_int> {
    let name = CString::new(name).map_err(|_| libc::EAI_FAIL)?;
    // SAFETY: an all-zero `addrinfo` is a valid hint: any family, no flags.
    let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    hints.ai_socktype = libc::SOCK_STREAM;
    let mut list = std::ptr::null_mut();
    // SAFETY: `name` is a C string, `hints` and `list` live through the call.
    let code = unsafe { libc::getaddrinfo(name.as_ptr(), std::ptr::null(), &hints, &mut list) };
    if code != 0 {
        return Err(code);
    }
    let mut addresses = Vec::new();
    let mut next = list;
    // SAFETY: `list` is the resolver's list; each entry's `ai_addr` has the
    // type of its family. It is freed once, after the last read.
    unsafe {
        while let Some(entry) = next.as_ref() {
            match entry.ai_family {
                libc::AF_INET => {
                    let addr = &*entry.ai_addr.cast::<libc::sockaddr_in>();
                    addresses.push(Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr)).into());
                }
                libc::AF_INET6 => {
                    let addr = &*entry.ai_addr.cast::<libc::sockaddr_in6>();
                    addresses.push(Ipv6Addr::from(addr.sin6_addr.s6_addr).into());
                }
                _ => {}
            }
            next = entry.ai_next;
        }
        libc::freeaddrinfo(list);
    }
    Ok(addresses)
}

#[cfg(any(target_os = "macos", test))]
mod confirm {
    use hickory_resolver::TokioResolver;
    use hickory_resolver::net::{DnsError, NetError};
    use hickory_resolver::proto::op::ResponseCode;

    use super::DestinationFault;

    /// Asks the host's name servers: `Ok` only when one says that `name` does
    /// not exist or has no IPv4 address. No name server: no network.
    #[cfg(target_os = "macos")]
    pub(super) fn no_address(name: &str) -> Result<(), DestinationFault> {
        runtime()?.block_on(async {
            let mut builder = hickory_resolver::Resolver::builder_tokio()
                .map_err(|_| DestinationFault::Temporary)?;
            builder.options_mut().timeout = std::time::Duration::from_secs(2);
            let resolver = builder.build().map_err(|_| DestinationFault::Temporary)?;
            says_no_address(&resolver, name).await
        })
    }

    #[cfg(target_os = "macos")]
    fn runtime() -> Result<tokio::runtime::Runtime, DestinationFault> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| DestinationFault::Resolver)
    }

    pub(super) async fn says_no_address(
        resolver: &TokioResolver,
        name: &str,
    ) -> Result<(), DestinationFault> {
        // With the root dot: no search list.
        match resolver.ipv4_lookup(format!("{name}.")).await {
            Err(NetError::Dns(DnsError::NoRecordsFound(no)))
                if matches!(
                    no.response_code,
                    ResponseCode::NXDomain | ResponseCode::NoError
                ) =>
            {
                Ok(())
            }
            // An address too: the two resolvers do not agree.
            _ => Err(DestinationFault::Temporary),
        }
    }
}

#[cfg(test)]
mod tests;
