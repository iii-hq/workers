//! The Landlock rights each ABI handles: one answer for every ruleset in
//! this binary (the folder proxy and the jail view). Constants from
//! mainline `include/uapi/linux/landlock.h`.

/// `struct landlock_ruleset_attr` (ABI 6 size).
#[repr(C)]
pub(crate) struct RulesetAttr {
    pub(crate) handled_access_fs: u64,
    pub(crate) handled_access_net: u64,
    pub(crate) scoped: u64,
}

/// The newest Landlock ABI whose rights this code knows. A newer kernel
/// gets the rights of this one, which it accepts: never a guessed right.
pub(crate) const KNOWN_ABI: u32 = 9;

/// Every right Landlock ABI `abi` handles, and the attribute size it reads.
/// ABI 0 does not exist (the version query never returns it); it keeps the
/// jail view's earlier answer: every known filesystem right, size 24.
pub(crate) fn ruleset(abi: u32) -> (RulesetAttr, usize) {
    let abi = abi.min(KNOWN_ABI);
    let fs_rights = match abi {
        1 => 13,     // EXECUTE .. MAKE_SYM
        2 => 14,     // + REFER
        3 | 4 => 15, // + TRUNCATE
        5..=8 => 16, // + IOCTL_DEV
        _ => 17,     // + RESOLVE_UNIX (ABI 9)
    };
    let attr = RulesetAttr {
        handled_access_fs: (1 << fs_rights) - 1,
        // BIND_TCP | CONNECT_TCP (ABI 4).
        handled_access_net: if abi >= 4 { 3 } else { 0 },
        // ABSTRACT_UNIX_SOCKET | SIGNAL (ABI 6).
        scoped: if abi >= 6 { 3 } else { 0 },
    };
    let size = match abi {
        1..=3 => 8,
        4 | 5 => 16,
        _ => size_of::<RulesetAttr>(),
    };
    (attr, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rights(abi: u32) -> (u64, u64, u64, usize) {
        let (a, size) = ruleset(abi);
        (a.handled_access_fs, a.handled_access_net, a.scoped, size)
    }

    #[test]
    fn each_abi_handles_every_right_it_knows() {
        assert_eq!(rights(1), (0x1fff, 0, 0, 8));
        assert_eq!(rights(2), (0x3fff, 0, 0, 8));
        assert_eq!(rights(3), (0x7fff, 0, 0, 8));
        assert_eq!(rights(4), (0x7fff, 3, 0, 16));
        assert_eq!(rights(5), (0xffff, 3, 0, 16));
        assert_eq!(rights(6), (0xffff, 3, 3, 24));
        assert_eq!(rights(7), (0xffff, 3, 3, 24));
        assert_eq!(rights(8), (0xffff, 3, 3, 24));
        assert_eq!(rights(9), (0x1ffff, 3, 3, 24));
    }

    #[test]
    fn abi_0_keeps_the_earlier_jail_view_answer() {
        assert_eq!(rights(0), (0x1ffff, 0, 0, 24));
    }

    #[test]
    fn a_newer_abi_gets_the_known_rights() {
        for abi in [KNOWN_ABI + 1, 40, u32::MAX] {
            assert_eq!(rights(abi), rights(KNOWN_ABI));
        }
    }
}
