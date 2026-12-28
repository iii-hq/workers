//! The network of a jail: a TAP named `eth0` in its own namespace, set up as
//! `crate::network` sets up a VM's virtio-net `eth0`. The host serves the
//! TAP with the VM's stack; `lo` stays down, as in the VM.

use std::net::Ipv4Addr;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

use super::sys::{Res, check, cstr};

const TUNSETIFF: libc::c_ulong = 0x4004_54ca;
const IFF_TAP: libc::c_short = 0x0002;
const IFF_NO_PI: libc::c_short = 0x1000;

/// The name of the interface, as in the VM.
pub const IFACE: &str = "eth0";

/// What the host's stack expects of the guest side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetConfig {
    pub ip: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub mac: [u8; 6],
    pub mtu: u16,
}

impl NetConfig {
    /// `ip,gateway,mac,mtu`, e.g. `100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500`.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let parts: Vec<&str> = spec.split(',').collect();
        let [ip, gateway, mac, mtu] = parts.as_slice() else {
            return Err(format!("--net {spec:?}: want ip,gateway,mac,mtu"));
        };
        let bad = |what: &str| format!("--net {spec:?}: bad {what}");
        let mut octets = [0u8; 6];
        let mac_parts: Vec<&str> = mac.split(':').collect();
        if mac_parts.len() != 6 {
            return Err(bad("mac"));
        }
        for (slot, part) in octets.iter_mut().zip(mac_parts) {
            *slot = u8::from_str_radix(part, 16).map_err(|_| bad("mac"))?;
        }
        Ok(NetConfig {
            ip: ip.parse().map_err(|_| bad("ip"))?,
            gateway: gateway.parse().map_err(|_| bad("gateway"))?,
            mac: octets,
            mtu: mtu.parse().map_err(|_| bad("mtu"))?,
        })
    }
}

fn ifreq(name: &str) -> libc::ifreq {
    // SAFETY: an all-zero ifreq is valid.
    let mut req: libc::ifreq = unsafe { std::mem::zeroed() };
    for (dst, src) in req.ifr_name.iter_mut().zip(name.bytes()) {
        *dst = src as libc::c_char;
    }
    req
}

fn sockaddr_in(addr: Ipv4Addr) -> libc::sockaddr {
    let sin = libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: 0,
        sin_addr: libc::in_addr {
            s_addr: u32::from(addr).to_be(),
        },
        sin_zero: [0; 8],
    };
    // SAFETY: sockaddr_in and sockaddr have the same size on Linux.
    unsafe { std::mem::transmute::<libc::sockaddr_in, libc::sockaddr>(sin) }
}

fn ioctl(fd: RawFd, request: libc::c_ulong, req: &mut libc::ifreq, step: &str) -> Res<()> {
    // SAFETY: `req` is a valid ifreq for these requests.
    check(
        unsafe { libc::ioctl(fd, request as _, req as *mut libc::ifreq) },
        step,
    )
    .map(|_| ())
}

/// Open a TAP named `eth0` in the current network namespace.
pub fn open_tap() -> Res<OwnedFd> {
    let path = cstr("/dev/net/tun")?;
    // SAFETY: valid path.
    let fd = check(
        unsafe { libc::open(path.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) },
        "open /dev/net/tun",
    )?;
    // SAFETY: a new fd, owned here.
    let tap = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut req = ifreq(IFACE);
    req.ifr_ifru.ifru_flags = IFF_TAP | IFF_NO_PI;
    ioctl(
        fd,
        TUNSETIFF,
        &mut req,
        "ioctl TUNSETIFF (IFF_TAP|IFF_NO_PI)",
    )?;
    Ok(tap)
}

/// MAC, MTU, address, a /30 netmask, up, and the default route.
pub fn configure(net: &NetConfig) -> Res<()> {
    // SAFETY: plain socket call.
    let sock = check(
        unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) },
        "socket for the interface setup",
    )?;
    // SAFETY: a new fd, owned here.
    let _owned = unsafe { OwnedFd::from_raw_fd(sock) };

    let mut req = ifreq(IFACE);
    // SAFETY: the union's hwaddr member is a sockaddr.
    unsafe {
        req.ifr_ifru.ifru_hwaddr.sa_family = libc::ARPHRD_ETHER;
        for (dst, src) in req.ifr_ifru.ifru_hwaddr.sa_data.iter_mut().zip(net.mac) {
            *dst = src as libc::c_char;
        }
    }
    ioctl(sock, libc::SIOCSIFHWADDR, &mut req, "set the MAC of eth0")?;

    let mut req = ifreq(IFACE);
    req.ifr_ifru.ifru_mtu = net.mtu as libc::c_int;
    ioctl(sock, libc::SIOCSIFMTU, &mut req, "set the MTU of eth0")?;

    let mut req = ifreq(IFACE);
    req.ifr_ifru.ifru_addr = sockaddr_in(net.ip);
    ioctl(sock, libc::SIOCSIFADDR, &mut req, "set the address of eth0")?;

    let mut req = ifreq(IFACE);
    req.ifr_ifru.ifru_netmask = sockaddr_in(crate::network::cidr_to_mask(30));
    ioctl(
        sock,
        libc::SIOCSIFNETMASK,
        &mut req,
        "set the netmask of eth0",
    )?;

    let mut req = ifreq(IFACE);
    req.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
    ioctl(sock, libc::SIOCSIFFLAGS, &mut req, "bring eth0 up")?;

    // SAFETY: an all-zero rtentry is valid.
    let mut route: libc::rtentry = unsafe { std::mem::zeroed() };
    route.rt_dst = sockaddr_in(Ipv4Addr::UNSPECIFIED);
    route.rt_genmask = sockaddr_in(Ipv4Addr::UNSPECIFIED);
    route.rt_gateway = sockaddr_in(net.gateway);
    route.rt_flags = libc::RTF_UP | libc::RTF_GATEWAY;
    // SAFETY: `route` is a valid rtentry.
    check(
        unsafe { libc::ioctl(sock, libc::SIOCADDRT as _, &route) },
        "add the default route",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_config_parses_the_launcher_argument() {
        let net = NetConfig::parse("100.96.0.2,100.96.0.1,02:6d:73:00:00:02,1500").unwrap();
        assert_eq!(net.ip, Ipv4Addr::new(100, 96, 0, 2));
        assert_eq!(net.gateway, Ipv4Addr::new(100, 96, 0, 1));
        assert_eq!(net.mac, [0x02, 0x6d, 0x73, 0, 0, 0x02]);
        assert_eq!(net.mtu, 1500);
        for bad in [
            "",
            "100.96.0.2,100.96.0.1,02:6d:73:00:00,1500",
            "x,100.96.0.1,02:6d:73:00:00:02,1500",
            "100.96.0.2,100.96.0.1,02:6d:73:00:00:02",
        ] {
            assert!(NetConfig::parse(bad).is_err(), "{bad}");
        }
    }
}
