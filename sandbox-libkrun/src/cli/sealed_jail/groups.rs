//! The launcher refuses any supplementary group of its service identity
//! (`iii-init` jail/managed/security.rs). The jail inherits the adapter's
//! groups; with more than its own, the launcher drops them through the
//! boot owner's `newgidmap` ([`gidmap`]) before its namespaces. The adapter
//! works out the same plan before any spawn, and names the groups when it
//! cannot. The launcher stays the authority.
mod gidmap;
pub(super) use gidmap::Plan;

pub(crate) const REMEDY: &str = "the jail needs an adapter user with no supplementary groups: run Compose as a dedicated service user, or start it with `setpriv --reuid=<user> --regid=<group> --clear-groups`";
/// The drop's own remedy, after [`REMEDY`].
pub(crate) const DROP_REMEDY: &str = "install uidmap and give this user a /etc/subgid range, or run as a service user with no supplementary groups";

/// Lib tests run as any user: no group refuses unless a test sets these.
#[cfg(test)]
pub(crate) static TEST_GROUPS: std::sync::Mutex<Option<Vec<u32>>> = std::sync::Mutex::new(None);

fn groups() -> Option<Vec<u32>> {
    #[cfg(test)]
    return TEST_GROUPS.lock().unwrap().clone();
    #[cfg(not(test))]
    Some(
        (nix::unistd::getgroups().ok()?.iter())
            .map(|g| g.as_raw())
            .collect(),
    )
}

/// Why the launcher would refuse this process's groups: extra groups that
/// the drop plan cannot handle here. `None` when it would not, or when the
/// groups cannot be read (the launcher then decides). Why the plan fails
/// goes to the manager's log only: it can name host paths.
pub(crate) fn refusal() -> Option<String> {
    let (text, reason) = refusal_for(nix::unistd::getgid().as_raw(), &groups()?, name, || {
        // Lib tests never depend on the host's uidmap.
        if cfg!(test) {
            return Err(std::io::Error::other("lib tests use no drop plan"));
        }
        Plan::prepare().map(drop)
    })?;
    tracing::warn!(reason = %reason, "the jail cannot drop the adapter's supplementary groups here");
    Some(text)
}

/// The S300 text of a drop that failed at launch: the preflight's text.
pub(crate) fn launch_failure() -> String {
    let groups = groups().unwrap_or_default();
    launch_text(nix::unistd::getgid().as_raw(), &groups, name)
}
fn launch_text(gid: u32, groups: &[u32], name: impl Fn(u32) -> Option<String>) -> String {
    let failed = || Err(std::io::Error::other("the drop failed at launch"));
    refusal_for(gid, groups, name, failed).map(|(text, _)| text).unwrap_or_else(|| {
        format!(
            "the jail could not drop the adapter's supplementary groups; {REMEDY}; {DROP_REMEDY}"
        )
    })
}

/// The boot owner's plan: `None` without an extra group. A failure is
/// [`failed`].
pub(super) fn plan() -> std::io::Result<Option<Plan>> {
    let gid = nix::unistd::getgid().as_raw();
    let groups: Vec<u32> = (nix::unistd::getgroups()?.iter())
        .map(|g| g.as_raw())
        .collect();
    if !drop_needed(gid, &groups) {
        return Ok(None);
    }
    Plan::prepare().map(Some).map_err(failed)
}

/// Only a group other than `gid` needs the drop.
fn drop_needed(gid: u32, groups: &[u32]) -> bool {
    groups.iter().any(|&g| g != gid)
}

/// A failed drop: the reason goes to the console log, the manager gets
/// only `GroupsDrop` (S300 with [`launch_failure`]).
pub(super) fn failed(e: std::io::Error) -> std::io::Error {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "iii jail: groups drop failed: {e}");
    typed()
}
pub(super) fn typed() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        crate::sealed::control::StartupFailure::GroupsDrop,
    )
}
pub(super) fn is_failed(e: &std::io::Error) -> bool {
    e.get_ref()
        .and_then(|e| e.downcast_ref::<crate::sealed::control::StartupFailure>())
        == Some(&crate::sealed::control::StartupFailure::GroupsDrop)
}

fn name(gid: u32) -> Option<String> {
    nix::unistd::Group::from_gid(gid.into())
        .ok()
        .flatten()
        .map(|g| g.name)
}

/// The S300 text and why the plan fails, or `None` when no extra group
/// blocks or the plan works. The text never holds the reason.
fn refusal_for(
    gid: u32,
    groups: &[u32],
    name: impl Fn(u32) -> Option<String>,
    plan: impl FnOnce() -> std::io::Result<()>,
) -> Option<(String, std::io::Error)> {
    let text = blocking(gid, groups, name)?;
    let reason = plan().err()?;
    Some((format!("{text}; {DROP_REMEDY}"), reason))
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

    /// Extra groups refuse only when the drop plan fails, with its remedy.
    /// The plan's reason comes back for the manager's log, never in the text.
    #[test]
    fn extra_groups_refuse_only_without_a_drop_plan() {
        let name = |g| (g == 4).then(|| "adm".to_string());
        assert!(refusal_for(1001, &[1001], name, || panic!("no plan")).is_none());
        assert!(refusal_for(1001, &[1001, 4], name, || Ok(())).is_none());
        let why = "/usr/bin/newgidmap: ENOENT";
        let (text, reason) =
            refusal_for(1001, &[1001, 4], name, || Err(std::io::Error::other(why))).unwrap();
        assert_eq!(
            text,
            format!(
                "the jail refuses the adapter's supplementary groups adm (4); {REMEDY}; \
                 install uidmap and give this user a /etc/subgid range, or run as a service \
                 user with no supplementary groups"
            )
        );
        assert_eq!(reason.to_string(), why);
        assert!(!text.contains("/usr/bin"));
    }

    /// Only a group other than the primary one needs the drop.
    #[test]
    fn only_an_extra_group_needs_the_drop() {
        for (groups, needed) in [
            (&[][..], false),
            (&[1001], false),
            (&[1001, 1001], false),
            (&[4], true),
            (&[1001, 4], true),
            (&[4, 1001], true),
            (&[1001, 4, 1001], true),
        ] {
            assert_eq!(drop_needed(1001, groups), needed, "{groups:?}");
        }
    }

    #[test]
    fn a_launch_failure_is_typed_and_names_the_groups() {
        let e = failed(std::io::Error::other("newgidmap exit status: 1"));
        assert!(is_failed(&e));
        assert_eq!(e.kind(), std::io::ErrorKind::Unsupported);
        assert!(!is_failed(&std::io::Error::other("x")));
        let text = launch_text(1001, &[1001, 4_242_424], |_| None);
        assert!(
            text.starts_with("the jail refuses the adapter's supplementary groups 4242424; "),
            "{text}"
        );
        assert!(text.ends_with(&format!("{REMEDY}; {DROP_REMEDY}")));
        let unnamed = launch_text(1001, &[], |_| None);
        assert!(unnamed.ends_with(&format!("{REMEDY}; {DROP_REMEDY}")));
    }
}
