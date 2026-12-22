// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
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

/// Why a declared destination stops the start. It crosses the private control
/// channel: no text, no address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationFault {
    /// No answer now: the network is down, or a name server failed.
    Temporary,
    /// Any other failure of the resolver.
    Resolver,
    /// The time for the names of the run ended during this lookup.
    Timeout,
    Loopback,
    NotUnicast,
    OnlyIpv6,
}

impl fmt::Display for DestinationFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Temporary => {
                "the host's resolver has a temporary failure; check the host's network and DNS, then start again"
            }
            Self::Resolver => "the host's resolver failed",
            Self::Timeout => "the host's resolver did not answer in time",
            Self::Loopback => "its address is a loopback address of the host",
            Self::NotUnicast => "its address is not a unicast address that a seal permits",
            Self::OnlyIpv6 => "it has no IPv4 address, only IPv6, which a seal does not support",
        })
    }
}

/// Why no policy was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// The declarations are not valid; no name was looked up.
    Invalid(&'static str),
    /// `index`: the first declared destination with the host.
    Destination {
        index: usize,
        fault: DestinationFault,
    },
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(why) => f.write_str(why),
            Self::Destination { index, fault } => write!(f, "seal destination {index}: {fault}"),
        }
    }
}

impl std::error::Error for CompileError {}

fn invalid(message: &'static str) -> CompileError {
    CompileError::Invalid(message)
}

fn supported_v4(ip: IpAddr) -> Result<Ipv4Addr, DestinationFault> {
    // Both guest traffic and the host UDP relay are IPv4-only. In particular,
    // never reinterpret an IPv4-mapped IPv6 literal as a guest IPv4 grant.
    match ip {
        IpAddr::V4(v4)
            if v4.octets()[0] != 0 && v4.octets()[0] < 224 && alias_index(v4).is_none() =>
        {
            Ok(v4)
        }
        IpAddr::V4(_) => Err(DestinationFault::NotUnicast),
        IpAddr::V6(_) => Err(DestinationFault::OnlyIpv6),
    }
}

/// The one address a name is pinned to: its first IPv4 address, when the seal
/// permits it. `None`: the name has no address.
fn pin(addresses: &[IpAddr]) -> Result<Option<Ipv4Addr>, DestinationFault> {
    let v4 = addresses.iter().find(|ip| ip.is_ipv4());
    let Some(first) = v4.or(addresses.first()) else {
        return Ok(None);
    };
    // Host loopback holds the engine's operator listener. Only the exact
    // gateway grant reaches it, never a name.
    if first.is_ipv4() && first.is_loopback() {
        return Err(DestinationFault::Loopback);
    }
    supported_v4(*first).map(Some)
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
    /// `None`: the name has no address. It keeps its place in the table, so
    /// the alias of another name never depends on it.
    ip: Option<Ipv4Addr>,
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
    /// Validate all declarations before invoking the trusted resolver, which
    /// gives every address of a name, or none when the name has no address.
    /// Such a name stays closed for the life of the policy. Any other name has
    /// a supported, pinned peer, or no policy is returned: a unicast IPv4
    /// address outside the alias pool and host loopback.
    pub fn compile(
        destinations: &[SealDestination],
        mut resolve: impl FnMut(&str) -> Result<Vec<IpAddr>, DestinationFault>,
    ) -> Result<Self, CompileError> {
        if destinations.len() > MAX_GRANTS {
            return Err(invalid("too many seal destinations"));
        }
        let mut literals = BTreeSet::new();
        let mut ports_by_name = BTreeMap::<&str, (usize, BTreeSet<u16>)>::new();
        for (index, SealDestination { host, port }) in destinations.iter().enumerate() {
            if *port == 0 || host.len() > 253 {
                return Err(invalid("invalid seal destination"));
            }
            if let Ok(ip) = host.parse::<IpAddr>() {
                let ip =
                    supported_v4(ip).map_err(|fault| CompileError::Destination { index, fault })?;
                literals.insert(SocketAddrV4::new(ip, *port));
            } else if canonical_name(host) {
                let (_, ports) = ports_by_name
                    .entry(host)
                    .or_insert_with(|| (index, BTreeSet::new()));
                ports.insert(*port);
            } else {
                return Err(invalid("noncanonical seal host"));
            }
        }
        let mut names = Vec::with_capacity(ports_by_name.len());
        for (name, (index, ports)) in ports_by_name {
            let ip = resolve(name)
                .and_then(|addresses| pin(&addresses))
                .map_err(|fault| CompileError::Destination { index, fault })?;
            names.push(NamedPeer {
                name: name.to_owned(),
                ip,
                ports,
            });
        }
        Ok(Self { names, literals })
    }

    /// The declared names that have no address.
    pub fn without_address(&self) -> impl Iterator<Item = &str> {
        self.names
            .iter()
            .filter(|peer| peer.ip.is_none())
            .map(|peer| peer.name.as_str())
    }

    /// Answer only declared names with an address. DNS case and a single root
    /// dot do not change identity. This lookup neither resolves nor authorizes
    /// a flow.
    pub fn dns_a(&self, name: &str) -> Option<Ipv4Addr> {
        let name = name.strip_suffix('.').unwrap_or(name);
        if name.len() > 253 {
            return None;
        }
        let key = name.to_ascii_lowercase();
        let index = self.names.binary_search_by(|p| p.name.cmp(&key)).ok()?;
        self.names[index].ip?;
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
            // No guest got the alias of a name with no address: report the
            // address it made up, not the name.
            let (peer, pinned) = self
                .names
                .get(index)
                .and_then(|peer| Some((peer, peer.ip?)))
                .ok_or_else(|| ip.to_string())?;
            if ip == gateway || !peer.ports.contains(&v4.port()) {
                return Err(peer.name.clone());
            }
            return Ok((pinned, v4.port()).into());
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
