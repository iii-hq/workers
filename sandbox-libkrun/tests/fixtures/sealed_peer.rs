// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Compiled for the same static musl target as iii-init. No shell or image pull.
use std::fs;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

fn peer(port: &str) -> SocketAddr {
    (
        Ipv4Addr::new(100, 96, 0, 1),
        std::env::var(port).unwrap().parse::<u16>().unwrap(),
    )
        .into()
}

// The qualification publisher starts empty. Checking the *whole* listing also
// catches a visible reserved spelling or an unrelated protected project file.
fn listing(expected: &[&str]) -> io::Result<()> {
    let mut names: Vec<_> = fs::read_dir("/notas")?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<io::Result<_>>()?;
    names.sort_unstable();
    if names
        .iter()
        .map(|n| n.to_str())
        .eq(expected.iter().copied().map(Some))
    {
        Ok(())
    } else {
        Err(io::Error::other("unexpected live note listing"))
    }
}

fn hidden(path: &str) -> io::Result<()> {
    match fs::File::open(path) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
            ) =>
        {
            Ok(())
        }
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::other("ungranted object was visible")),
    }
}

fn refused(result: io::Result<fs::File>) -> io::Result<()> {
    match result {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::ReadOnlyFilesystem | io::ErrorKind::PermissionDenied
            ) =>
        {
            Ok(())
        }
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::other("read-only view accepted a write open")),
    }
}

fn marker_path(label: &str) -> io::Result<String> {
    match label.strip_prefix("sealed-canary-") {
        Some(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()) => {
            Ok(format!("/{label}/.iii/protected-marker"))
        }
        _ => Err(io::Error::other("invalid disposable fixture label")),
    }
}

fn live_notes(socket: &mut TcpStream, label: &str) -> io::Result<()> {
    listing(&["janeiro.csv"])?;
    hidden("/notas/fevereiro.csv")?;
    let mut value = [0; 16];
    fs::File::open("/notas/janeiro.csv")?.read_exact(&mut value)?;
    // Receipt of these bytes is the host's barrier before it creates February.
    socket.write_all(&value)?;
    let mut signal = [0];
    socket.read_exact(&mut signal)?;
    if signal != *b"N" {
        return Err(io::Error::other("invalid creation barrier"));
    }
    listing(&["fevereiro.csv", "janeiro.csv"])?;
    // If the project parent appeared at guest root, this would be the host's exact marker.
    hidden(&marker_path(label)?)?;
    refused(
        fs::OpenOptions::new()
            .write(true)
            .open("/notas/fevereiro.csv"),
    )?;
    refused(fs::File::create_new("/notas/from-guest.csv"))?;
    fs::File::open("/notas/fevereiro.csv")?.read_exact(&mut value)?;
    socket.write_all(&value)
}

fn main() -> io::Result<()> {
    let limit = Duration::from_secs(5);
    let mut allowed = TcpStream::connect_timeout(&peer("ALLOW_PORT"), limit)?;
    allowed.set_read_timeout(Some(Duration::from_secs(40)))?;
    allowed.set_write_timeout(Some(limit))?;
    let mut challenge = [0; 16];
    allowed.read_exact(&mut challenge)?;
    if TcpStream::connect_timeout(&peer("DENY_PORT"), limit).is_ok() {
        return Err(io::Error::other("unlisted service was reachable"));
    }
    allowed.write_all(&challenge)?;
    if let Some(label) = std::env::var_os("LIVE_NOTES") {
        live_notes(
            &mut allowed,
            label
                .to_str()
                .ok_or_else(|| io::Error::other("invalid label"))?,
        )?;
    }
    // Stay live until stopped by the manager, including during the journal check.
    allowed.set_read_timeout(None)?;
    match allowed.read(&mut [0])? {
        0 => Ok(()),
        _ => Err(io::Error::other("unexpected byte while waiting for stop")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_tracks_only_the_named_fixture() -> io::Result<()> {
        let name = "sealed-canary-Ab1234";
        let path = marker_path(name)?;
        assert_eq!(path, "/sealed-canary-Ab1234/.iii/protected-marker");
        for invalid in ["", "sealed-canary-", "sealed-canary-a/b"] {
            assert!(marker_path(invalid).is_err());
        }
        let root = std::env::temp_dir().join(format!("sealed-peer-test-{}", std::process::id()));
        fs::create_dir(&root)?;
        let check = (|| {
            let marker = root.join(path.trim_start_matches('/'));
            fs::create_dir_all(marker.parent().unwrap())?;
            hidden(marker.to_str().unwrap())?;
            fs::File::create_new(&marker)?;
            assert!(hidden(marker.to_str().unwrap()).is_err());
            Ok(())
        })();
        fs::remove_dir_all(root)?;
        check
    }
}
