//! Whether a process runs in Chromium's sandbox, asked of the system and not of
//! Chromium: a setting, a version or an argument only says what was wanted.

/// Whether this system can be asked. Where it can't, a sandboxed page is
/// refused before any Chromium starts: arguments alone are no proof.
pub(super) const CAN_TELL: bool = cfg!(target_os = "linux");

/// Whether `process`, one of the browser that leads `group`, is closed in now.
#[cfg(target_os = "linux")]
pub(super) fn holds(process: u64, group: Option<u32>) -> bool {
    let read = |of: &str| std::fs::read_to_string(format!("/proc/{of}/status"));
    let stat = std::fs::read_to_string(format!("/proc/{process}/stat"));
    // A Chromium in a namespace of its own counts its processes in another way
    // than this worker: the number would be somebody else's.
    let is_its_own = stat.is_ok_and(|stat| group.is_some() && group_of(&stat) == group);
    match (read(&process.to_string()), read("self")) {
        (Ok(it), Ok(ours)) => is_its_own && is_closed_in(&it, &ours),
        _ => false,
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn holds(_process: u64, _group: Option<u32>) -> bool {
    false
}

/// `pid (name) state parent group ...`: the name may hold anything.
#[cfg(any(target_os = "linux", test))]
fn group_of(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(2)?.parse().ok()
}

/// By the `status` files of the process and of this worker. Both of Chromium's
/// sandboxes, the namespaces' and the setuid helper's, give a process that runs
/// pages a process namespace below the worker's; and it filters its system
/// calls and can gain no rights.
#[cfg(any(target_os = "linux", test))]
fn is_closed_in(status: &str, ours: &str) -> bool {
    fn field<'a>(status: &'a str, name: &str) -> Option<&'a str> {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    }
    let depth = |status| field(status, "NSpid").map(|ids| ids.split_whitespace().count());
    let filters = |status| field(status, "Seccomp_filters")?.parse::<u32>().ok();
    // In a container the worker is filtered itself, and so is what it starts:
    // a filter of Chromium's own is one more. An older kernel doesn't count
    // them, and there only a worker without any can tell.
    let filtered = match (filters(status), filters(ours)) {
        (Some(its), Some(ours)) => its > ours,
        _ => field(ours, "Seccomp") == Some("0"),
    };
    depth(status)
        .zip(depth(ours))
        .is_some_and(|(its, ours)| its > ours)
        && field(status, "Seccomp") == Some("2")
        && filtered
        && field(status, "NoNewPrivs") == Some("1")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(pids: &str, privileges: &str, seccomp: &str, filters: &str) -> String {
        let filters = match filters {
            "" => String::new(),
            count => format!("Seccomp_filters:\t{count}\n"),
        };
        format!(
            "Name:\tchrome\nNSpid:\t{pids}\nNoNewPrivs:\t{privileges}\nSeccomp:\t{seccomp}\n{filters}"
        )
    }

    #[test]
    fn a_process_is_closed_in_only_with_all_three() {
        let ours = status("10", "0", "0", "0");
        assert!(is_closed_in(
            &status("3177907\t14\t1", "1", "2", "1"),
            &ours
        ));
        // Without a namespace of its own, a filter, or the bar on new rights.
        assert!(!is_closed_in(&status("3177907", "1", "2", "1"), &ours));
        assert!(!is_closed_in(&status("3177907\t14", "1", "0", "0"), &ours));
        assert!(!is_closed_in(&status("3177907\t14", "0", "2", "1"), &ours));
        assert!(!is_closed_in("", &ours));
    }

    #[test]
    fn a_containers_own_filter_is_not_chromiums() {
        let ours = status("900\t10", "1", "2", "1");
        assert!(is_closed_in(&status("901\t11\t1", "1", "2", "2"), &ours));
        assert!(!is_closed_in(&status("901\t11\t1", "1", "2", "1"), &ours));
        assert!(!is_closed_in(&status("901\t11", "1", "2", "2"), &ours));
        // A kernel that doesn't count them: only a worker without one can tell.
        let old = status("901\t11\t1", "1", "2", "");
        assert!(!is_closed_in(&old, &status("900\t10", "1", "2", "")));
        assert!(is_closed_in(&old, &status("900\t10", "0", "0", "")));
    }

    #[test]
    fn the_group_is_read_past_any_name() {
        assert_eq!(group_of("12 (a) b) R 1 77 77 0"), Some(77));
        assert_eq!(group_of("12 (chrome) S"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_process_is_in_no_sandbox_and_a_gone_one_neither() {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        assert!(!holds(u64::from(std::process::id()), group_of(&stat)));
        assert!(!holds(u64::MAX, Some(1)));
    }
}
