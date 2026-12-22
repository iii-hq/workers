// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! The trusted lookup of a declared name, on the host and before the guest
//! exists. It tells a name that does not exist from a lookup that failed.
//!
//! ```text
//! getaddrinfo ─┬─ an IPv4 address ──────────> Ok([..])
//!              ├─ only IPv6 ────────────┬───> a name server: "no IPv4 address"?
//!              ├─ EAI_NONAME, EAI_NODATA ┘      ├─ yes ──────> Ok([IPv6..]) or Ok([])
//!              │                                └─ other ────> Err(Temporary)
//!              ├─ EAI_AGAIN ────────────────> Err(Temporary)
//!              └─ any other ────────────────> Err(Resolver)
//! ```
//!
//! The second question is there because getaddrinfo hides failures. glibc says
//! "no such name" also when the server failed for one record type only, or
//! when another source follows `dns` in nsswitch.conf; macOS also with no
//! network.

use std::ffi::CString;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use hickory_resolver::TokioResolver;
use hickory_resolver::net::{DnsError, NetError};
use hickory_resolver::proto::op::ResponseCode;
use libc::c_int;

use super::policy::DestinationFault;

/// Every address of `name`, in the resolver's order; none when the name does
/// not exist or has no address. It blocks as long as the host's resolver does.
pub fn lookup(name: &str) -> Result<Vec<IpAddr>, DestinationFault> {
    answer(getaddrinfo(name), || ask_name_servers(name))
}

fn answer(
    found: Result<Vec<IpAddr>, c_int>,
    no_ipv4: impl FnOnce() -> Result<(), DestinationFault>,
) -> Result<Vec<IpAddr>, DestinationFault> {
    let found = match found {
        Ok(addresses) if addresses.is_empty() => return Err(DestinationFault::Resolver),
        Ok(addresses) => addresses,
        Err(libc::EAI_NONAME | libc::EAI_NODATA) => Vec::new(),
        Err(libc::EAI_AGAIN) => return Err(DestinationFault::Temporary),
        Err(_) => return Err(DestinationFault::Resolver),
    };
    if !found.iter().any(IpAddr::is_ipv4) {
        no_ipv4()?;
    }
    Ok(found)
}

/// Asks the host's name servers. No name server: no network.
fn ask_name_servers(name: &str) -> Result<(), DestinationFault> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| DestinationFault::Resolver)?
        .block_on(async {
            let mut builder = hickory_resolver::Resolver::builder_tokio()
                .map_err(|_| DestinationFault::Temporary)?;
            builder.options_mut().timeout = std::time::Duration::from_secs(2);
            let resolver = builder.build().map_err(|_| DestinationFault::Temporary)?;
            says_no_ipv4(&resolver, name).await
        })
}

/// `Ok` only when a name server says that `name` does not exist or has no IPv4
/// address.
async fn says_no_ipv4(resolver: &TokioResolver, name: &str) -> Result<(), DestinationFault> {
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

#[cfg(test)]
mod tests;
