//! Interface byte counters: one `sysctl` (`NET_RT_IFLIST2`) lists every
//! interface with its 64-bit counters and its name, into a buffer kept from
//! one sample to the next. (`getifaddrs` and `if_indextoname` would each
//! make that same `sysctl` again, once per interface.)

use std::mem::{offset_of, size_of};

/// The reusable buffer of the routing table's interface list.
#[derive(Default)]
pub struct Interfaces {
    buf: Vec<u8>,
    len: usize,
}

impl Interfaces {
    /// Reads every interface's counters now; `false` when the kernel would
    /// not answer (then [`Self::each`] yields nothing).
    pub fn refresh(&mut self) -> bool {
        self.len = 0;
        let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
        // A list that grows between the two calls gets one more try.
        for _ in 0..2 {
            let mut need = 0usize;
            // SAFETY: a size query: no buffer, the size written to `need`.
            let rc = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    mib.len() as u32,
                    std::ptr::null_mut(),
                    &mut need,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc != 0 {
                return false;
            }
            if self.buf.len() < need {
                self.buf.resize(need + need / 4, 0);
            }
            let mut len = self.buf.len();
            // SAFETY: `buf` has `len` writable bytes; the kernel writes at
            // most that many and says how many in `len`.
            let rc = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    mib.len() as u32,
                    self.buf.as_mut_ptr().cast(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc == 0 {
                self.len = len;
                return true;
            }
        }
        false
    }

    /// `(name, rx bytes, tx bytes)` of each interface of the last refresh.
    pub fn each(&self) -> impl Iterator<Item = (&[u8], u64, u64)> {
        parse(&self.buf[..self.len]).map(|(name, data)| (name, data.ifi_ibytes, data.ifi_obytes))
    }

    /// The link speed the driver reports for `name`, bits per second (0:
    /// no link).
    pub fn baudrate(&self, name: &[u8]) -> Option<u64> {
        parse(&self.buf[..self.len])
            .find(|(n, _)| *n == name)
            .map(|(_, data)| data.ifi_baudrate)
    }
}

/// The `RTM_IFINFO2` messages of a `NET_RT_IFLIST2` answer: each an
/// `if_msghdr2` followed by the interface's `sockaddr_dl`, whose data starts
/// with the name. Messages of other types (the addresses) are skipped.
fn parse(data: &[u8]) -> impl Iterator<Item = (&[u8], libc::if_data64)> {
    let mut off = 0usize;
    std::iter::from_fn(move || {
        while off + 4 <= data.len() {
            let len = u16::from_ne_bytes([data[off], data[off + 1]]) as usize;
            let kind = data[off + 3];
            if len == 0 || off + len > data.len() {
                return None;
            }
            let msg = &data[off..off + len];
            off += len;
            if i32::from(kind) != libc::RTM_IFINFO2 || msg.len() < size_of::<libc::if_msghdr2>() {
                continue;
            }
            // SAFETY: `msg` holds at least an `if_msghdr2`; it is read
            // unaligned, as a copy.
            let header: libc::if_msghdr2 = unsafe { std::ptr::read_unaligned(msg.as_ptr().cast()) };
            let dl = &msg[size_of::<libc::if_msghdr2>()..];
            let name_at = offset_of!(libc::sockaddr_dl, sdl_data);
            let nlen_at = offset_of!(libc::sockaddr_dl, sdl_nlen);
            let Some(&nlen) = dl.get(nlen_at) else {
                continue;
            };
            let Some(name) = dl.get(name_at..name_at + usize::from(nlen)) else {
                continue;
            };
            return Some((name, header.ifm_data));
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_mac_lists_loopback_with_counters() {
        let mut ifs = Interfaces::default();
        assert!(ifs.refresh());
        let names: Vec<String> = ifs
            .each()
            .map(|(n, _, _)| String::from_utf8_lossy(n).into_owned())
            .collect();
        assert!(names.iter().any(|n| n == "lo0"), "{names:?}");
        assert!(ifs.each().all(|(n, _, _)| !n.is_empty() && n.len() <= 16));
    }

    #[test]
    fn a_truncated_answer_yields_what_is_whole() {
        assert_eq!(parse(&[]).count(), 0);
        assert_eq!(parse(&[0, 0, 5, 0x12]).count(), 0);
        assert_eq!(parse(&[200, 0, 5, 0x12, 1, 2]).count(), 0);
    }
}
