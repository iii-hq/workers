//! The launcher refuses any supplementary group of its service identity
//! (`iii-init` jail/managed/security.rs). The jail inherits the adapter's
//! groups, so the adapter names them before any spawn. The launcher stays
//! the authority.

pub(crate) const REMEDY: &str = "the jail needs an adapter user with no supplementary groups: run Compose as a dedicated service user, or start it with `setpriv --reuid=<user> --regid=<group> --clear-groups`";

/// Lib tests run as any user: no group refuses unless a test sets these.
#[cfg(test)]
pub(crate) static TEST_GROUPS: std::sync::Mutex<Option<Vec<u32>>> = std::sync::Mutex::new(None);

/// Why the launcher would refuse this process's groups; `None` when it
/// would not, or when they cannot be read (the launcher then decides).
pub(crate) fn refusal() -> Option<String> {
    #[cfg(test)]
    let groups = TEST_GROUPS.lock().unwrap().clone()?;
    #[cfg(not(test))]
    let groups: Vec<u32> = (nix::unistd::getgroups().ok()?.iter())
        .map(|g| g.as_raw())
        .collect();
    blocking(nix::unistd::getgid().as_raw(), &groups, |gid| {
        nix::unistd::Group::from_gid(gid.into())
            .ok()
            .flatten()
            .map(|g| g.name)
    })
}

fn blocking(gid: u32, groups: &[u32], name: impl Fn(u32) -> Option<String>) -> Option<String> {
    let mut extra: Vec<u32> = groups.iter().copied().filter(|&g| g != gid).collect();
    extra.sort_unstable();
    extra.dedup();
    if extra.is_empty() {
        return None;
    }
    let named: Vec<String> = extra
        .into_iter()
        .map(|g| name(g).map_or_else(|| g.to_string(), |n| format!("{n} ({g})")))
        .collect();
    Some(format!(
        "the jail refuses the adapter's supplementary groups {}; {REMEDY}",
        named.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_each_blocking_group_once_with_the_remedy() {
        let name = |g| (g == 4).then(|| "adm".to_string());
        assert_eq!(blocking(1001, &[], name), None);
        assert_eq!(blocking(1001, &[1001], name), None);
        assert_eq!(
            blocking(1001, &[1001, 118, 4, 118], name).unwrap(),
            format!("the jail refuses the adapter's supplementary groups adm (4), 118; {REMEDY}")
        );
    }
}
