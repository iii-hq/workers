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
//! "no such name" also when the server failed for one record type only, when it
//! failed for the name in a search domain, or when another source follows `dns`
//! in nsswitch.conf; macOS also with no network.

use std::ffi::CString;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use hickory_resolver::Resolver;
use hickory_resolver::config::{NameServerConfig, ResolverConfig};
use hickory_resolver::net::runtime::TokioRuntimeProvider;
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

fn ask_name_servers(name: &str) -> Result<(), DestinationFault> {
    // No configuration: no network.
    let (config, _) = hickory_resolver::system_conf::read_system_conf()
        .map_err(|_| DestinationFault::Temporary)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| DestinationFault::Resolver)?
        .block_on(no_ipv4(&config, name, Duration::from_secs(2)))
}

/// `Ok` only when a name server says that no name getaddrinfo asks for exists
/// with an IPv4 address.
async fn no_ipv4(
    config: &ResolverConfig,
    name: &str,
    wait: Duration,
) -> Result<(), DestinationFault> {
    for name in names(config, name) {
        says_no(config.name_servers(), &name, wait).await?;
    }
    Ok(())
}

/// The names that getaddrinfo asks for: `name`, then `name` in each search
/// domain. Not a `.local` one: that is mDNS (RFC 6762), which no name server
/// knows. The root dot stops a second search.
fn names(config: &ResolverConfig, name: &str) -> Vec<String> {
    let search = config.search();
    let domain = config.domain().filter(|_| search.is_empty());
    let mut names = vec![format!("{name}.")];
    for domain in search.iter().chain(domain) {
        let domain = domain.to_ascii();
        let domain = domain.trim_end_matches('.');
        if !domain.is_empty() {
            names.push(format!("{name}.{domain}."));
        }
    }
    names.retain(|name| !name.ends_with(".local."));
    names
}

/// One server after the other, as glibc: the first clear answer counts. A pool
/// of them stops at the first failure.
async fn says_no(
    servers: &[NameServerConfig],
    name: &str,
    wait: Duration,
) -> Result<(), DestinationFault> {
    for server in servers {
        let mut builder = Resolver::builder_with_config(
            ResolverConfig::from_name_servers(vec![server.clone()]),
            TokioRuntimeProvider::default(),
        );
        builder.options_mut().timeout = wait;
        builder.options_mut().attempts = 1;
        let Ok(resolver) = builder.build() else {
            continue;
        };
        match resolver.ipv4_lookup(name).await {
            Err(NetError::Dns(DnsError::NoRecordsFound(no)))
                if matches!(
                    no.response_code,
                    ResponseCode::NXDomain | ResponseCode::NoError
                ) =>
            {
                return Ok(());
            }
            // An address: the two resolvers do not agree.
            Ok(_) => break,
            Err(_) => {}
        }
    }
    Err(DestinationFault::Temporary)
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
