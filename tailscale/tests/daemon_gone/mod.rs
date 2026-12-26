//! Whether a route's daemon is gone: its process, and every listener it had.
#![allow(dead_code)]

use std::path::Path;
use std::time::Duration;

/// The daemon's pid, from the file the worker keeps in the route's state folder.
pub fn pid(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join("tailscaled.pid"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The daemon's own proxy ports, from the arguments the stand-in daemon wrote down.
pub fn ports(dir: &Path) -> Vec<u16> {
    let args = std::fs::read_to_string(dir.join("tailscaled.args")).unwrap();
    args.split_whitespace()
        .filter_map(|arg| {
            arg.strip_prefix("--socks5-server=")
                .or_else(|| arg.strip_prefix("--outbound-http-proxy-listen="))
        })
        .map(|address| address.rsplit_once(':').unwrap().1.parse().unwrap())
        .collect()
}

/// Whether `pid` names a live process: one that exists and is not a zombie waiting for its
/// parent to reap it.
pub fn alive(pid: u32) -> bool {
    // SAFETY: kill(2) with signal 0 only asks whether the process exists.
    if unsafe { libc::kill(pid as libc::pid_t, 0) } != 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        // `/proc/<pid>/stat`: `pid (comm) state …`; the command may hold spaces and brackets.
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                let (_, rest) = stat.rsplit_once(')')?;
                rest.split_whitespace().next().map(|state| state != "Z")
            })
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::process::Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .is_ok_and(|out| {
                let state = String::from_utf8_lossy(&out.stdout);
                let state = state.trim();
                !state.is_empty() && !state.starts_with('Z')
            })
    }
}

/// Waits up to `limit` for `pid` to be gone.
pub async fn gone_within(pid: u32, limit: Duration) -> bool {
    let until = std::time::Instant::now() + limit;
    while std::time::Instant::now() < until {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    !alive(pid)
}

/// Whether any process listens on `127.0.0.1:<port>`. A port in TIME_WAIT after a clean close
/// does not count: that is no listener.
pub fn listened_on(port: u16) -> bool {
    #[cfg(target_os = "linux")]
    {
        // `sl local_address rem_address st …`; LISTEN is state 0A, the address little-endian hex.
        let wanted = format!("0100007F:{port:04X}");
        std::fs::read_to_string("/proc/net/tcp")
            .unwrap()
            .lines()
            .skip(1)
            .any(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                fields.get(1) == Some(&wanted.as_str()) && fields.get(3) == Some(&"0A")
            })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let out = std::process::Command::new("/usr/sbin/lsof")
            .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN"])
            .output()
            .expect("lsof runs");
        !String::from_utf8_lossy(&out.stdout).trim().is_empty()
    }
}

/// Whether a listener with SO_REUSEADDR can take `127.0.0.1:<port>`, as the daemon's does.
pub fn bindable(port: u16) -> bool {
    let Ok(socket) = tokio::net::TcpSocket::new_v4() else {
        return false;
    };
    socket.set_reuseaddr(true).is_ok()
        && socket
            .bind(std::net::SocketAddr::from(([127, 0, 0, 1], port)))
            .is_ok()
        && socket.listen(1).is_ok()
}

/// Asserts nothing listens on `port` any more and a new listener can take it. A killed process
/// can hold its sockets a moment longer, until its last thread has gone, and so can one that
/// another test starts at that moment, until it runs its own program.
pub fn assert_free(port: u16) {
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while (listened_on(port) || !bindable(port)) && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!listened_on(port), "something still listens on port {port}");
    assert!(bindable(port), "port {port} cannot be bound again");
}
