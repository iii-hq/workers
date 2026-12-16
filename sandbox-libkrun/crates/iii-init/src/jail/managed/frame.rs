//! Shared by the host and trusted PID 1. No host paths or launcher options here.
use iii_supervisor::env_channel::{self, EnvPairs};
use std::io::{self, Read, Write};

pub const ISOLATED: &[u8] = b"iii-jail/isolated/1\n";
pub const TAP: &[u8] = b"iii-jail/tap/1";
// Internal launcher-only variant, never accepted as a file descriptor number.
pub const FILTERED: &str = "filtered-read-v1";
// `exact-files-v2:<modes>`: one private FUSE stage per exact file. `<modes>`
// is `ro` or `rw` per slot, in slot order, joined by commas (1 to 64).
pub const EXACT: &str = "exact-files-v2";
// Frozen for R7 N mounts (TODO(A): parse and serve these, then remove
// FILTERED and EXACT). The view tail is zero, one or two words, in this order:
// `folders-v2:<K>` (1 to MAX_FOLDERS) for the one folders stage, then
// `exact-files-v3:<modes>` (1 to MAX_EXACT_FILES) for the one files stage.
pub const FOLDERS_V2: &str = "folders-v2";
pub const EXACT_V3: &str = "exact-files-v3";
pub const DEVICE: &[u8] = b"iii-jail/view-device/1";
pub const INIT_PID: &[u8] = b"iii-jail/view-init/1";
pub const UNMOUNTED: &[u8] = b"iii-jail/view-unmounted/1";
const MAX: usize = 2 * 1024 * 1024;

pub struct Work {
    pub cwd: String,
    pub argv: Vec<String>,
    pub env: EnvPairs,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid private jail workload frame",
    )
}

impl Work {
    pub fn validate(&self) -> io::Result<()> {
        if !self.cwd.starts_with('/')
            || self.cwd.contains('\0')
            || self.argv.first().is_none_or(String::is_empty)
            || self.argv.len() > 8192
            || self.argv.iter().any(|s| s.contains('\0'))
        {
            return Err(invalid());
        }
        env_channel::validate_env(&self.env).map_err(|_| invalid())
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        let mut payload = Vec::new();
        fn string(out: &mut Vec<u8>, s: &str) -> io::Result<()> {
            if out.len().saturating_add(s.len()) > MAX - 4 {
                return Err(invalid());
            }
            out.extend_from_slice(&(s.len() as u32).to_be_bytes());
            out.extend_from_slice(s.as_bytes());
            Ok(())
        }
        string(&mut payload, &self.cwd)?;
        payload.extend_from_slice(&(self.argv.len() as u32).to_be_bytes());
        for arg in &self.argv {
            string(&mut payload, arg)?;
        }
        env_channel::write_frame(&mut payload, &self.env)?;
        if payload.len() > MAX {
            return Err(invalid());
        }
        let mut frame = (payload.len() as u32).to_be_bytes().to_vec();
        frame.write_all(&payload)?;
        Ok(frame)
    }

    pub fn read(mut input: impl Read) -> io::Result<Self> {
        fn number(r: &mut impl Read) -> io::Result<usize> {
            let mut n = [0; 4];
            r.read_exact(&mut n)?;
            Ok(u32::from_be_bytes(n) as usize)
        }
        fn string(r: &mut &[u8]) -> io::Result<String> {
            let n = number(r)?;
            let (s, rest) = r.split_at_checked(n).ok_or_else(invalid)?;
            *r = rest;
            String::from_utf8(s.to_owned()).map_err(|_| invalid())
        }
        let n = number(&mut input)?;
        if n > MAX {
            return Err(invalid());
        }
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes)?;
        let mut r = bytes.as_slice();
        let cwd = string(&mut r)?;
        let argc = number(&mut r)?;
        if argc == 0 || argc > 8192 {
            return Err(invalid());
        }
        let argv = (0..argc)
            .map(|_| string(&mut r))
            .collect::<io::Result<_>>()?;
        let env_size = number(&mut r)?;
        if env_size != r.len() {
            return Err(invalid());
        }
        let work = Self {
            cwd,
            argv,
            env: env_channel::decode_payload(r).map_err(|_| invalid())?,
        };
        work.validate()?;
        Ok(work)
    }
}

/// The `<modes>` of `EXACT` (and of the files view argv): `true` is read-only.
pub fn exact_modes(read_only: &[bool]) -> String {
    let words: Vec<_> = read_only
        .iter()
        .map(|&ro| if ro { "ro" } else { "rw" })
        .collect();
    words.join(",")
}

/// Strict: 1 to 64 items, each `ro` or `rw`; nothing else.
pub fn parse_exact_modes(modes: &str) -> Option<Vec<bool>> {
    let read_only = modes
        .split(',')
        .map(|word| match word {
            "ro" => Some(true),
            "rw" => Some(false),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (1..=64).contains(&read_only.len()).then_some(read_only)
}

/// The launcher's view tail for `folders` read-only folders and exact files
/// of modes `read_only` (`true` is read-only), in the frozen order.
pub fn view_args(folders: usize, read_only: &[bool]) -> Vec<String> {
    let mut args = Vec::new();
    if folders > 0 {
        args.push(format!("{FOLDERS_V2}:{folders}"));
    }
    if !read_only.is_empty() {
        args.push(format!("{EXACT_V3}:{}", exact_modes(read_only)));
    }
    args
}

/// Host half. Both private streams must have deadlines set by the installer.
/// Receive the install confirmation and send the workload only after isolation.
/// Neither leg can, on its own, construct an installed owner.
pub fn install_gate(
    gate: std::os::unix::net::UnixStream,
    mut data: std::os::unix::net::UnixStream,
    id: &str,
    specs: &[iii_supervisor::sealed_gate::MountSpec],
    frame: &[u8],
) -> io::Result<iii_supervisor::sealed_gate::HostGate<std::os::unix::net::UnixStream>> {
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || -> io::Result<()> {
            let mut marker = [0; ISOLATED.len()];
            data.read_exact(&mut marker)?;
            if marker != ISOLATED {
                return Err(io::Error::other(
                    "missing private PID 1 isolation confirmation",
                ));
            }
            data.write_all(frame)
        });
        let installed = iii_supervisor::sealed_gate::HostGate::install(gate, id, specs);
        writer
            .join()
            .map_err(|_| io::Error::other("jail frame writer stopped"))??;
        installed
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_view_tail_lists_folders_then_files() {
        assert!(view_args(0, &[]).is_empty());
        assert_eq!(view_args(2, &[]), ["folders-v2:2"]);
        assert_eq!(view_args(0, &[true, false]), ["exact-files-v3:ro,rw"]);
        assert_eq!(
            view_args(32, &[false]),
            ["folders-v2:32", "exact-files-v3:rw"]
        );
    }
    #[test]
    fn exact_modes_are_one_strict_word_per_slot() {
        for modes in [
            vec![true],
            vec![false],
            vec![true, false, true],
            vec![false; 64],
        ] {
            let text = exact_modes(&modes);
            assert_eq!(parse_exact_modes(&text), Some(modes));
        }
        assert_eq!(exact_modes(&[true, false]), "ro,rw");
        let many = vec!["ro"; 65].join(",");
        for bad in [
            "", ",", "ro,", ",ro", "ro,,rw", "RO", "r", "rwx", "ro rw", " ro", "1", &many,
        ] {
            assert_eq!(parse_exact_modes(bad), None, "{bad:?}");
        }
    }
    #[test]
    fn mock_pid1_receives_work_only_after_isolation_and_waits_for_release() {
        use iii_supervisor::sealed_gate::GuestGate;
        use std::os::unix::net::UnixStream;
        let (host_gate, guest_gate) = UnixStream::pair().unwrap();
        let (host_data, mut guest_data) = UnixStream::pair().unwrap();
        let timeout = Some(std::time::Duration::from_secs(2));
        for stream in [&host_gate, &host_data, &guest_gate, &guest_data] {
            stream.set_read_timeout(timeout).unwrap();
            stream.set_write_timeout(timeout).unwrap();
        }
        let id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let frame = Work {
            cwd: "/".into(),
            argv: vec!["demo".into()],
            env: Vec::new(),
        }
        .encode()
        .unwrap();
        let guest = std::thread::spawn(move || {
            let gate = GuestGate::receive(guest_gate, id).unwrap();
            guest_data.set_nonblocking(true).unwrap();
            assert_eq!(
                guest_data.read(&mut [0u8]).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            guest_data.set_nonblocking(false).unwrap();
            guest_data.write_all(ISOLATED).unwrap();
            assert_eq!(Work::read(guest_data).unwrap().argv, ["demo"]);
            gate.installed_and_wait().unwrap();
        });
        let mut gate = install_gate(host_gate, host_data, id, &[], &frame).unwrap();
        assert!(!guest.is_finished());
        gate.release().unwrap();
        guest.join().unwrap();
    }
    #[test]
    fn bounded_private_workload_round_trip() {
        let work = Work {
            cwd: "/workspace".into(),
            argv: vec!["worker".into(), "two words".into()],
            env: vec![("LABEL".into(), "🦀\n".into())],
        };
        let encoded = work.encode().unwrap();
        let got = Work::read(&encoded[..]).unwrap();
        assert_eq!(
            (got.cwd, got.argv, got.env),
            (work.cwd, work.argv, work.env)
        );
        assert!(Work::read(&encoded[..encoded.len() - 1]).is_err());
        assert!(Work::read(&u32::MAX.to_be_bytes()[..]).is_err());
    }
}
