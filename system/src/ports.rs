//! The TCP ports something listens on, and the process that owns each.
//!
//! Linux: `/proc/net/tcp` and `/proc/net/tcp6` (state `LISTEN`) give each
//! socket's address, port and inode; the inode is found among the processes'
//! file descriptors (`/proc/<pid>/fd/*` -> `socket:[inode]`). What this
//! worker's user cannot read (another user's descriptors) is left out, as is
//! a socket in a network namespace of another process. UDP has no listening
//! state and is not listed.
//!
//! macOS: not supported here (the socket tables need `proc_pidfdinfo`
//! structures this worker does not read); `system::ports::list` answers
//! `supported: false` and `system::capabilities` says `ports: false`.

use crate::procs::Proc;
use crate::resources::Listener;

#[cfg(target_os = "linux")]
pub const SUPPORTED: bool = true;
#[cfg(not(target_os = "linux"))]
pub const SUPPORTED: bool = false;

/// Every listening TCP socket whose owner is among `procs`; `None` where the
/// machine cannot list them.
#[cfg(not(target_os = "linux"))]
pub fn listeners(_procs: &[Proc]) -> Option<Vec<Listener>> {
    None
}

#[cfg(target_os = "linux")]
pub fn listeners(procs: &[Proc]) -> Option<Vec<Listener>> {
    use std::collections::HashMap;

    let mut sockets: HashMap<u64, (String, u16)> = HashMap::new();
    for (file, v6) in [("/proc/net/tcp", false), ("/proc/net/tcp6", true)] {
        match std::fs::read_to_string(file) {
            Ok(text) => sockets.extend(parse_listening(&text, v6)),
            // IPv6 may be compiled out; no IPv4 table means no support.
            Err(_) if v6 => {}
            Err(_) => return None,
        }
    }
    let mut out: Vec<Listener> = Vec::new();
    if sockets.is_empty() {
        return Some(out);
    }
    for p in procs {
        let Ok(fds) = std::fs::read_dir(format!("/proc/{}/fd", p.pid)) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(link) = std::fs::read_link(fd.path()) else {
                continue;
            };
            let Some(inode) = socket_inode(&link.to_string_lossy()) else {
                continue;
            };
            let Some((address, port)) = sockets.get(&inode) else {
                continue;
            };
            let listener = Listener {
                protocol: "tcp".into(),
                address: address.clone(),
                port: *port,
                pid: p.pid,
                start_time: p.start_ms / 1_000,
                name: Some(p.name.to_text()).filter(|n| !n.is_empty()),
                cwd: crate::procs::cwd_of(p.pid),
            };
            if !out.contains(&listener) {
                out.push(listener);
            }
        }
    }
    out.sort_by(|a, b| (a.port, a.pid, &a.address).cmp(&(b.port, b.pid, &b.address)));
    Some(out)
}

/// `socket:[12345]` -> 12345.
#[cfg(target_os = "linux")]
fn socket_inode(link: &str) -> Option<u64> {
    link.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// The sockets in `LISTEN` state of a `/proc/net/tcp[6]` table:
/// inode -> (address, port).
#[cfg(target_os = "linux")]
fn parse_listening(table: &str, v6: bool) -> Vec<(u64, (String, u16))> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let local = f.nth(1)?;
            // rem_address, st, tx:rx, tr:tm, retrnsmt, uid, timeout, inode.
            let mut rest = f.skip(1);
            let state = rest.next()?;
            if state != "0A" {
                return None;
            }
            let inode: u64 = rest.nth(5)?.parse().ok()?;
            let (address, port) = local.split_once(':')?;
            let port = u16::from_str_radix(port, 16).ok()?;
            Some((inode, (address_of(address, v6)?, port)))
        })
        .collect()
}

/// The kernel prints each 32-bit word of the address in host byte order.
#[cfg(target_os = "linux")]
fn address_of(hex: &str, v6: bool) -> Option<String> {
    let word = |i: usize| -> Option<[u8; 4]> {
        let part = hex.get(i * 8..i * 8 + 8)?;
        Some(u32::from_str_radix(part, 16).ok()?.to_ne_bytes())
    };
    if v6 {
        let mut bytes = [0u8; 16];
        for i in 0..4 {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&word(i)?);
        }
        Some(std::net::Ipv6Addr::from(bytes).to_string())
    } else {
        Some(std::net::Ipv4Addr::from(word(0)?).to_string())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    const TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1 0000000000000000 100 0 0 10 0\n   1: 0100007F:C350 0100007F:1F90 01 00000000:00000000 00:00000000 00000000  1000        0 4343 1 0000000000000000 20 4 30 10 -1\n   2: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 4444 1 0000000000000000 100 0 0 10 0\n";

    #[test]
    fn only_listening_sockets_are_read_with_their_address_and_port() {
        let got = parse_listening(TCP, false);
        assert_eq!(
            got,
            [
                (4242, ("127.0.0.1".to_string(), 8080)),
                (4444, ("0.0.0.0".to_string(), 22)),
            ]
        );
    }

    #[test]
    fn an_ipv6_address_is_read_word_by_word() {
        let table = "header\n   0: 00000000000000000000000001000000:0050 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 77 1 0 100 0 0 10 0\n";
        assert_eq!(
            parse_listening(table, true),
            [(77, ("::1".to_string(), 80))]
        );
    }

    #[test]
    fn a_descriptor_link_gives_its_socket_inode() {
        assert_eq!(socket_inode("socket:[4242]"), Some(4242));
        assert_eq!(socket_inode("pipe:[4242]"), None);
        assert_eq!(socket_inode("/dev/null"), None);
    }
}
