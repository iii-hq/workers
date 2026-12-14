use std::os::unix::fs::MetadataExt;
use std::{fs, io};

use crate::InitError;
use nix::mount::{MsFlags, mount};

fn heap_limit(bytes: &str) -> io::Result<()> {
    let limit: u64 = bytes
        .parse()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| io::Error::other("invalid worker memory limit"))?;
    let base = std::path::Path::new("/sys/fs/cgroup");
    mount(
        Some("cgroup2"),
        base,
        Some("cgroup2"),
        MsFlags::MS_NODEV | MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC,
        None::<&str>,
    )?;
    fs::write(base.join("cgroup.subtree_control"), "+memory")?;
    let worker = base.join("worker");
    fs::create_dir(&worker)?;
    let memory = worker.join("memory.max");
    fs::write(&memory, limit.to_string())?;
    if fs::read_to_string(memory)?.trim().parse::<u64>().ok() != Some(limit) {
        return Err(io::Error::other("worker memory limit not installed"));
    }
    // Move the installer itself. Every future child starts inside this cgroup;
    // there is no post-spawn attachment race, and the workload cannot edit it.
    fs::write(worker.join("cgroup.procs"), "0")
}

pub(super) fn restrict() -> io::Result<()> {
    match std::env::var("III_WORKER_MEM_BYTES") {
        Ok(bytes) => heap_limit(&bytes)?,
        Err(std::env::VarError::NotPresent) => (),
        Err(_) => return Err(io::Error::other("invalid worker memory limit")),
    }
    let cap_limit = |resource, bound: libc::rlim_t| -> io::Result<()> {
        let mut r = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: the kernel writes to/read from one valid rlimit structure.
        if unsafe { libc::getrlimit(resource, &mut r) } != 0 {
            return Err(io::Error::last_os_error());
        }
        r.rlim_max = r.rlim_max.min(bound);
        r.rlim_cur = r.rlim_cur.min(r.rlim_max);
        if unsafe { libc::setrlimit(resource, &r) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    };
    let nofile = match std::env::var("III_INIT_NOFILE") {
        Err(std::env::VarError::NotPresent) => crate::rlimit::DEFAULT_NOFILE,
        Ok(v) => v
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| io::Error::other("invalid descriptor limit"))?,
        Err(_) => return Err(io::Error::other("invalid descriptor limit")),
    };
    cap_limit(
        libc::RLIMIT_NOFILE,
        nofile.min(crate::rlimit::DEFAULT_NOFILE),
    )?;
    cap_limit(libc::RLIMIT_CORE, 0)?;
    cap_limit(libc::RLIMIT_NPROC, 512)?;
    // SAFETY: scalar Linux prctl arguments, no user pointers. The workload
    // inherits no_new_privs and cannot ptrace the privileged installer.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
        {
            return Err(io::Error::last_os_error());
        }
        libc::umask(0o077);
    }
    Ok(())
}

// The caller owns the private guest root; no workload is running and /etc is
// reserved from mounts. Only the fixed network configuration names are trusted.
fn prepare_network_files(root: &std::path::Path) -> io::Result<()> {
    let etc = root.join("etc");
    let metadata = match fs::symlink_metadata(&etc) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(&etc)?;
            fs::symlink_metadata(&etc)?
        }
        result => result?,
    };
    if !metadata.is_dir() {
        return Err(io::Error::other("invalid /etc"));
    }
    for name in ["hosts", "resolv.conf"] {
        match fs::symlink_metadata(etc.join(name)) {
            Ok(m) if m.is_file() && m.nlink() == 1 => (),
            Ok(_) => return Err(io::Error::other("invalid network configuration target")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(super) fn network() -> Result<(), InitError> {
    if std::env::var_os("III_INIT_IP").is_none() {
        return Ok(());
    }
    prepare_network_files(std::path::Path::new("/")).map_err(InitError::Sealed)?;
    crate::network::configure_sealed_network()?;
    crate::network::write_resolv_conf()
}

#[cfg(test)]
mod network_files_tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    #[test]
    fn fresh_root_and_existing_files() -> io::Result<()> {
        let root = tempdir()?;
        prepare_network_files(root.path())?;
        let etc = root.path().join("etc");
        assert_eq!(fs::read_dir(&etc)?.count(), 0);
        for name in ["hosts", "resolv.conf"] {
            fs::write(etc.join(name), name)?;
        }
        prepare_network_files(root.path())?;
        for name in ["hosts", "resolv.conf"] {
            assert_eq!(fs::read_to_string(etc.join(name))?, name);
        }
        Ok(())
    }

    #[test]
    fn rejects_non_directory_and_symlink_etc() -> io::Result<()> {
        let root = tempdir()?;
        let target = tempdir()?;
        let etc = root.path().join("etc");
        fs::write(&etc, "original")?;
        assert!(prepare_network_files(root.path()).is_err());
        assert_eq!(fs::read_to_string(&etc)?, "original");
        fs::remove_file(&etc)?;
        symlink(target.path(), &etc)?;
        assert!(prepare_network_files(root.path()).is_err());
        assert_eq!(fs::read_link(&etc)?, target.path());
        assert_eq!(fs::read_dir(target.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn rejects_wrong_type_and_aliased_leaves() -> io::Result<()> {
        let root = tempdir()?;
        let etc = root.path().join("etc");
        fs::create_dir(&etc)?;
        let alias = root.path().join("alias");
        for name in ["hosts", "resolv.conf"] {
            let leaf = etc.join(name);
            fs::create_dir(&leaf)?;
            assert!(prepare_network_files(root.path()).is_err());
            fs::remove_dir(&leaf)?;
            symlink(&alias, &leaf)?;
            assert!(prepare_network_files(root.path()).is_err());
            assert_eq!(fs::read_link(&leaf)?, alias);
            fs::remove_file(&leaf)?;
            fs::write(&alias, "original")?;
            fs::hard_link(&alias, &leaf)?;
            assert!(prepare_network_files(root.path()).is_err());
            assert_eq!(fs::metadata(&leaf)?.nlink(), 2);
            assert_eq!(fs::read_to_string(&alias)?, "original");
            fs::remove_file(&leaf)?;
            fs::remove_file(&alias)?;
        }
        Ok(())
    }
}
