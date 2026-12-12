//! Network: `/proc/net/dev`. Physical interfaces only
//! (`/sys/class/net/<if>/device` exists) unless `net.include` names
//! others: Docker's `veth*` and `br-*`, `docker0`, `tailscale0` and `lo`
//! are listed as virtual and left out of the `net` series.

use super::{Root, fields, lines, parse_u64};
use crate::config::Select;
use crate::reading::NetIo;

/// `(name, counters after the colon)` of a `/proc/net/dev` line; `None`
/// for the two header lines.
fn split(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let colon = line.iter().position(|&b| b == b':')?;
    let name = line[..colon].trim_ascii();
    if name.is_empty() || name.contains(&b'|') {
        return None;
    }
    Some((name, &line[colon + 1..]))
}

/// `(counted, virtual)` interface names.
pub fn discover(root: &Root, netdev: &[u8], select: &Select) -> (Vec<String>, Vec<String>) {
    let (mut counted, mut virtual_) = (Vec::new(), Vec::new());
    for line in lines(netdev) {
        let Some(name) = split(line).and_then(|(n, _)| std::str::from_utf8(n).ok()) else {
            continue;
        };
        let physical = root.exists(&format!("sys/class/net/{name}/device"));
        if select.admits(name, physical) {
            counted.push(name.to_string());
        } else {
            virtual_.push(name.to_string());
        }
    }
    virtual_.sort();
    (counted, virtual_)
}

/// The byte counters of each of `nets` into `out`; an interface no longer
/// in the file reads as unknown.
pub fn read(netdev: &[u8], nets: &[String], out: &mut [NetIo]) {
    out.iter_mut().for_each(|n| *n = NetIo::default());
    for line in lines(netdev) {
        let Some((name, counters)) = split(line) else {
            continue;
        };
        let Some(i) = nets.iter().position(|n| n.as_bytes() == name) else {
            continue;
        };
        // rx: bytes packets errs drop fifo frame compressed multicast | tx: bytes …
        let mut f = fields(counters);
        let rx = f.next().and_then(parse_u64);
        let tx = f.nth(7).and_then(parse_u64);
        out[i] = NetIo { rx, tx };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEV: &[u8] = b"Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    lo: 1794986485786 586733527    0    0    0     0          0         0 1794986485786 586733527    0    0    0     0       0          0\nenp8s0: 1150215912783 885769488    0 2336 4822     0          0   2964569 215428650992 484302247    0   13    0     0       0          0\n";

    #[test]
    fn rx_and_tx_bytes_per_interface() {
        let mut out = [NetIo::default(); 2];
        read(DEV, &["enp8s0".into(), "wlp9s0".into()], &mut out);
        assert_eq!(out[0].rx, Some(1_150_215_912_783));
        assert_eq!(out[0].tx, Some(215_428_650_992));
        assert_eq!(out[1], NetIo::default(), "an interface that went away");
    }
}
