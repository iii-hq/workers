// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SealDestination {
    pub host: String,
    pub port: u16,
}

// Reserve 4096 addresses from the benchmarking range for guest identities.
// No literal or pinned transport address may occupy this pool.
const MAX_GRANTS: usize = 4096;
const ALIAS_BASE: u32 = u32::from_be_bytes([198, 18, 0, 1]);

fn alias_index(ip: Ipv4Addr) -> Option<usize> {
    let offset = u32::from(ip).checked_sub(ALIAS_BASE)? as usize;
    (offset < MAX_GRANTS).then_some(offset)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn unicast_v4(ip: IpAddr) -> io::Result<Ipv4Addr> {
    // Both guest traffic and the host UDP relay are IPv4-only. In particular,
    // never reinterpret an IPv4-mapped IPv6 literal as a guest IPv4 grant.
    match ip {
        IpAddr::V4(v4)
            if v4.octets()[0] != 0 && v4.octets()[0] < 224 && alias_index(v4).is_none() =>
        {
            Ok(v4)
        }
        _ => Err(invalid(
            "seal requires a unicast IPv4 peer outside its alias pool",
        )),
    }
}

// Mirror contract 1.8 SealHost: no resolver-dependent IPv4 shorthand, even
// when the earlier labels would otherwise make this look like a DNS name.
fn canonical_name(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or("");
    !last.bytes().all(|b| b.is_ascii_digit())
        && !last
            .strip_prefix("0x")
            .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_hexdigit()))
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

#[derive(Debug)]
struct NamedPeer {
    name: String,
    ip: Ipv4Addr,
    ports: BTreeSet<u16>,
}

/// Prepared once. The sorted name table doubles as an immutable alias index;
/// the pinned peer IP is never a key in the literal grant table.
#[derive(Debug)]
pub struct SealPolicy {
    names: Vec<NamedPeer>,
    literals: BTreeSet<SocketAddrV4>,
}

impl SealPolicy {
    /// Validate all declarations before invoking the trusted resolver. No policy
    /// is returned unless every distinct name has a supported, pinned peer: a
    /// unicast IPv4 address outside the alias pool and host loopback.
    pub fn compile(
        destinations: &[SealDestination],
        mut resolve: impl FnMut(&str) -> io::Result<IpAddr>,
    ) -> io::Result<Self> {
        if destinations.len() > MAX_GRANTS {
            return Err(invalid("too many seal destinations"));
        }
        let mut literals = BTreeSet::new();
        let mut ports_by_name = BTreeMap::<&str, BTreeSet<u16>>::new();
        for SealDestination { host, port } in destinations {
            if *port == 0 || host.len() > 253 {
                return Err(invalid("invalid seal destination"));
            }
            if let Ok(ip) = host.parse::<IpAddr>() {
                literals.insert(SocketAddrV4::new(unicast_v4(ip)?, *port));
            } else if canonical_name(host) {
                ports_by_name.entry(host).or_default().insert(*port);
            } else {
                return Err(invalid("noncanonical seal host"));
            }
        }
        let mut names = Vec::with_capacity(ports_by_name.len());
        for (name, ports) in ports_by_name {
            let ip = unicast_v4(resolve(name)?)?;
            // Host loopback holds the engine's operator listener. Only the
            // exact gateway grant reaches it, never a name.
            if ip.is_loopback() {
                return Err(invalid("seal name resolves to host loopback"));
            }
            names.push(NamedPeer {
                name: name.to_owned(),
                ip,
                ports,
            });
        }
        Ok(Self { names, literals })
    }

    /// Answer only declared names. DNS case and a single root dot do not
    /// change identity. This lookup neither resolves nor authorizes a flow.
    pub fn dns_a(&self, name: &str) -> Option<Ipv4Addr> {
        let name = name.strip_suffix('.').unwrap_or(name);
        if name.len() > 253 {
            return None;
        }
        let key = name.to_ascii_lowercase();
        let index = self.names.binary_search_by(|p| p.name.cmp(&key)).ok()?;
        Some(Ipv4Addr::from(ALIAS_BASE + index as u32))
    }

    /// Returns the final host socket address, not an address to be translated
    /// or resolved again. Errors identify the refused guest destination.
    pub fn route(&self, dst: SocketAddr, gateway: Ipv4Addr) -> Result<SocketAddr, String> {
        let SocketAddr::V4(v4) = dst else {
            return Err(dst.ip().to_string());
        };
        let ip = *v4.ip();
        if let Some(index) = alias_index(ip) {
            let peer = self.names.get(index).ok_or_else(|| ip.to_string())?;
            if ip == gateway || !peer.ports.contains(&v4.port()) {
                return Err(peer.name.clone());
            }
            return Ok((peer.ip, v4.port()).into());
        }
        if !self.literals.contains(&v4) {
            return Err(ip.to_string());
        }
        // The engine grant is its guest-visible address AND port. Neither
        // a loopback grant nor a name resolving to loopback grants the gateway.
        let host_ip = if ip == gateway {
            Ipv4Addr::LOCALHOST
        } else {
            ip
        };
        Ok((host_ip, v4.port()).into())
    }
}

#[cfg(test)]
mod tests;
