//! Rev 3.5e: the one set-ID rule for a requested file mode.

const SET_UID: u32 = 0o4000;
const SET_GID: u32 = 0o2000;
const GROUP_EXEC: u32 = 0o010;

/// A requested mode that grants a set-ID privilege: set-user-ID, or
/// set-group-ID with group execute. A FUSE killpriv SETATTR on a write
/// keeps set-group-ID without group execute, so that mode is not one.
pub fn grants_set_id(mode: u32) -> bool {
    mode & SET_UID != 0 || mode & (SET_GID | GROUP_EXEC) == SET_GID | GROUP_EXEC
}

#[cfg(test)]
mod tests {
    use super::grants_set_id;

    #[test]
    fn only_set_user_id_or_set_group_id_with_group_exec_grants() {
        for (mode, grants) in [
            (0o4644, true),
            (0o4000, true),
            (0o2755, true),
            (0o2010, true),
            (0o6745, true),
            (0o100_2755, true),
            (0o2745, false),
            (0o2644, false),
            (0o755, false),
            (0o1777, false),
            (0o100_644, false),
        ] {
            assert_eq!(grants_set_id(mode), grants, "{mode:o}");
        }
    }
}
