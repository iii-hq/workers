//! No inheritable or ambient capability reaches a sealed backend. A systemd
//! `User=` unit with seccomp settings and the default bounding set keeps
//! `CAP_SYS_ADMIN` and `CAP_SETPCAP` inheritable, and the backends' entry
//! checks (`unprivileged`, the signed door, the managed launcher) refuse any.
//! Dropping them is always permitted; the checks stay strict.

/// `_LINUX_CAPABILITY_VERSION_3`: two 32-bit words per set.
const VERSION_3: u32 = 0x2008_0522;
const INHERITABLE: [usize; 2] = [2, 5];

/// Clears the calling thread's ambient and inheritable sets; the permitted
/// and effective sets stay. Best effort: a failure leaves a set that the
/// entry checks refuse by name. Raw syscalls only, so a `pre_exec` closure
/// can call it.
pub(crate) fn drop_inherited() {
    let header = [VERSION_3, 0];
    let mut data = [0u32; 6];
    // SAFETY: scalar prctl, and capget/capset with the header and the two
    // records that capability ABI v3 specifies.
    unsafe {
        libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_CLEAR_ALL,
            0,
            0,
            0,
        );
        if libc::syscall(libc::SYS_capget, header.as_ptr(), data.as_mut_ptr()) == 0
            && let Some(cleared) = without_inheritable(data)
        {
            libc::syscall(libc::SYS_capset, header.as_ptr(), cleared.as_ptr());
        }
    }
}

/// The same sets with an empty inheritable set, or `None` when it is empty.
fn without_inheritable(mut data: [u32; 6]) -> Option<[u32; 6]> {
    if INHERITABLE.iter().all(|&i| data[i] == 0) {
        return None;
    }
    for i in INHERITABLE {
        data[i] = 0;
    }
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;

    #[test]
    fn only_the_inheritable_words_change() {
        assert_eq!(without_inheritable([7, 7, 0, 9, 9, 0]), None);
        // CAP_SETPCAP (8) and CAP_SYS_ADMIN (21) in word 0; bit 1 of word 1.
        assert_eq!(
            without_inheritable([0, 0, 0x0020_0100, 0, 0, 2]),
            Some([0; 6])
        );
        assert_eq!(
            without_inheritable([3, 3, 1, 4, 4, 0]),
            Some([3, 3, 0, 4, 4, 0])
        );
    }

    /// In a forked child: a new user namespace may set inheritable bits
    /// (also where AppArmor leaves it no permitted capability), then the
    /// real syscalls must clear them.
    #[test]
    fn a_kept_inheritable_set_is_cleared() {
        const UNAVAILABLE: i32 = libc::EOPNOTSUPP;
        const KEPT: i32 = libc::EBADE;
        let mut cmd = std::process::Command::new("/bin/true");
        // SAFETY: only raw syscalls on stack arrays in the forked child.
        unsafe {
            cmd.pre_exec(|| {
                let header = [VERSION_3, 0];
                let mut data = [0u32; 6];
                if libc::unshare(libc::CLONE_NEWUSER) != 0
                    || libc::syscall(libc::SYS_capget, header.as_ptr(), data.as_mut_ptr()) != 0
                {
                    return Err(std::io::Error::from_raw_os_error(UNAVAILABLE));
                }
                data[2] = 1 << 21 | 1 << 8;
                if libc::syscall(libc::SYS_capset, header.as_ptr(), data.as_ptr()) != 0 {
                    return Err(std::io::Error::from_raw_os_error(UNAVAILABLE));
                }
                drop_inherited();
                data = [u32::MAX; 6];
                if libc::syscall(libc::SYS_capget, header.as_ptr(), data.as_mut_ptr()) != 0
                    || data[2] != 0
                    || data[5] != 0
                    || libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_IS_SET, 21, 0, 0) != 0
                {
                    return Err(std::io::Error::from_raw_os_error(KEPT));
                }
                Ok(())
            });
        }
        match cmd.status() {
            Ok(status) => assert!(status.success()),
            Err(e) if e.raw_os_error() == Some(UNAVAILABLE) => {
                eprintln!("skipped: this host gives no new user namespace");
            }
            Err(e) => panic!("inheritable capabilities kept: {e}"),
        }
    }
}
