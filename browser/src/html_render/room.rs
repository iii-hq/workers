//! Whether there is memory for a page. The worker's share is declared for the
//! tabs, so a page gets what is free, and leaves them some.

use std::path::Path;

const MIB: u64 = 1024 * 1024;
/// Most for one page's browser, all its processes together. An ordinary
/// screen takes about 200 MiB; 40 megapixels of noise in a canvas, 1.7 GiB.
pub(super) const MOST: u64 = 2048 * MIB;
/// With less than this free a page isn't tried.
const LEAST: u64 = 768 * MIB;
/// Left for the tabs: a page ends when it gets there.
const TABS: u64 = 256 * MIB;

/// Whether two pages can be drawn at once, each with all that one may take:
/// what a page gets doesn't depend on who else asked.
pub(super) fn fits_two(free: Option<u64>) -> bool {
    free.is_none_or(|free| free >= 2 * MOST + TABS)
}

/// Refuses a page there is no memory for.
pub(super) fn fits_one(free: Option<u64>) -> Result<(), String> {
    match free {
        Some(free) if free < LEAST => Err(format!(
            "no_memory: a page needs {} MiB of free memory and there are {}; close some tabs, or give the browser worker more",
            LEAST / MIB,
            free / MIB
        )),
        _ => Ok(()),
    }
}

/// Whether only the tabs' memory is left.
pub(super) fn is_gone(free: Option<u64>) -> bool {
    free.is_some_and(|free| free < TABS)
}

/// The bytes that are free: the machine's, or the container's where it has
/// fewer. `None` where the system has no cheap way to say.
#[cfg(target_os = "linux")]
pub(super) fn free() -> Option<u64> {
    free_under(Path::new("/"))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn free() -> Option<u64> {
    None
}

/// Where a version of the control groups tells what a group may take, what it
/// took, and what of that the system takes back before it ends anybody.
struct Files {
    limit: &'static str,
    used: &'static str,
    given_back: &'static [&'static str],
}

const V2: Files = Files {
    limit: "memory.max",
    used: "memory.current",
    given_back: &["active_file", "inactive_file", "slab_reclaimable"],
};
const V1: Files = Files {
    limit: "memory.limit_in_bytes",
    used: "memory.usage_in_bytes",
    given_back: &["total_inactive_file"],
};

/// [`free`], on the system whose files are under `root`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn free_under(root: &Path) -> Option<u64> {
    let read = |file| std::fs::read_to_string(root.join(file)).ok();
    let machine = read("proc/meminfo").and_then(|info| kept(&info, &["MemAvailable:"]));
    let groups = read("proc/self/cgroup").unwrap_or_default();
    let mount = root.join("sys/fs/cgroup");
    // `0::path` in version 2, `number:controllers:path` in version 1.
    let groups = groups.lines().filter_map(|line| {
        let mut parts = line.splitn(3, ':').skip(1);
        match (parts.next()?, parts.next()?) {
            ("", own) => free_in(&mount, own, &V2),
            // One mounted with others has a link of its own name.
            (controllers, own) if controllers.split(',').any(|c| c == "memory") => {
                free_in(&mount.join("memory"), own, &V1)
            }
            _ => None,
        }
    });
    machine
        .map(|kib| kib.saturating_mul(1024))
        .into_iter()
        .chain(groups)
        .min()
}

/// What is free in the control group `own`, or in one it is in, whichever has
/// least. `None` when none has a limit.
///
/// The last one looked at is the root of `mount`: a container that sees its
/// own group there, and is told the machine's path to it, finds it so.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn free_in(mount: &Path, own: &str, files: &Files) -> Option<u64> {
    let free = |group: &Path| {
        let read = |file| std::fs::read_to_string(mount.join(group).join(file)).ok();
        let bytes = |file| read(file)?.trim().parse::<u64>().ok();
        // `max` where it has none in version 2. In version 1, more than any
        // machine has.
        let limit = bytes(files.limit)?;
        let given_back = read("memory.stat").and_then(|stat| kept(&stat, files.given_back));
        let used = bytes(files.used).unwrap_or(0);
        Some(limit.saturating_sub(used.saturating_sub(given_back.unwrap_or(0))))
    };
    let own = Path::new(own.trim_start_matches('/'));
    own.ancestors().filter_map(free).min()
}

/// The sum of the lines `names` of a list of names and numbers.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn kept(list: &str, names: &[&str]) -> Option<u64> {
    list.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            names.contains(&words.next()?).then_some(())?;
            words.next()?.parse::<u64>().ok()
        })
        .reduce(|sum, one| sum + one)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_drawn_where_it_leaves_the_tabs_their_memory() {
        for (free, two, one, gone) in [
            // A big machine, and one that doesn't say.
            (Some(24_000), true, true, false),
            (None, true, true, false),
            (Some(4352), true, true, false),
            // One at a time.
            (Some(4351), false, true, false),
            (Some(768), false, true, false),
            // None, though one that draws already may go on.
            (Some(767), false, false, false),
            (Some(256), false, false, false),
            (Some(255), false, false, true),
        ] {
            let free = free.map(|mib: u64| mib * MIB);
            assert_eq!(fits_two(free), two, "{free:?}");
            assert_eq!(fits_one(free).is_ok(), one, "{free:?}");
            assert_eq!(is_gone(free), gone, "{free:?}");
        }
        let error = fits_one(Some(700 * MIB)).unwrap_err();
        assert!(error.starts_with("no_memory: "), "{error}");
        assert!(
            error.contains("768 MiB") && error.contains("700"),
            "{error}"
        );
    }

    /// The files of a made-up system.
    struct System(std::path::PathBuf);

    impl System {
        /// With `available` MiB free in the machine, and `cgroup` in
        /// `/proc/self/cgroup`.
        fn new(available: u64, cgroup: &str) -> Self {
            let name = format!("browser-room-{}", uuid::Uuid::new_v4());
            let system = Self(std::env::temp_dir().join(name));
            let info = format!(
                "MemTotal: 99999999 kB\nMemAvailable: {} kB\n",
                available << 10
            );
            system.file("proc/meminfo", &info);
            system.file("proc/self/cgroup", cgroup);
            system
        }

        fn file(&self, name: &str, text: &str) {
            let file = self.0.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }

        /// A version 2 group with these MiB.
        fn v2(&self, group: &str, limit: Option<u64>, used: u64) {
            let limit = limit.map_or("max\n".into(), |mib| format!("{}\n", mib * MIB));
            self.file(&format!("sys/fs/cgroup/{group}/memory.max"), &limit);
            let used = format!("{}\n", used * MIB);
            self.file(&format!("sys/fs/cgroup/{group}/memory.current"), &used);
        }

        /// A version 1 group with `limit` bytes, and these MiB.
        fn v1(&self, group: &str, limit: u64, used: u64, inactive: u64) {
            let file = |name: &str, bytes: u64| {
                let name = format!("sys/fs/cgroup/memory/{group}/memory.{name}");
                self.file(&name, &format!("{bytes}\n"));
            };
            file("limit_in_bytes", limit);
            file("usage_in_bytes", used * MIB);
            // `inactive_file` is without the groups in it.
            let stat = format!("inactive_file 1\ntotal_inactive_file {}\n", inactive * MIB);
            self.file(&format!("sys/fs/cgroup/memory/{group}/memory.stat"), &stat);
        }

        /// In MiB.
        fn free(&self) -> Option<u64> {
            free_under(&self.0).map(|bytes| bytes / MIB)
        }
    }

    impl Drop for System {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const V1_LINES: &str = "9:memory:/docker/acme\n4:cpu,cpuacct:/docker/acme\n0::/\n";
    /// What version 1 says of a group with no limit.
    const NO_LIMIT: u64 = 9_223_372_036_854_771_712;

    // Prevents: a container taken for the whole machine it runs in.
    #[test]
    fn a_groups_limit_counts_and_so_does_the_one_around_it() {
        let system = System::new(20_000, "0::/acme/browser\n");
        system.v2("acme/browser", None, 900);
        system.v2("acme", None, 900);
        assert_eq!(system.free(), Some(20_000), "no limit: the machine's");
        system.v2("acme/browser", Some(4000), 3000);
        assert_eq!(system.free(), Some(1000));
        // Files it read are given back when memory is short; what is shared
        // in memory isn't.
        let stat = format!(
            "anon {0}\nfile {0}\nshmem {0}\ninactive_file {1}\nactive_file {1}\nslab_reclaimable {1}\n",
            900 * MIB,
            100 * MIB
        );
        system.file("sys/fs/cgroup/acme/browser/memory.stat", &stat);
        assert_eq!(system.free(), Some(1300));
        system.v2("acme", Some(5000), 4500);
        assert_eq!(system.free(), Some(500));
        system.v2("acme", Some(5000), 6000);
        assert_eq!(system.free(), Some(0));
    }

    #[test]
    fn a_container_told_the_machines_path_finds_its_group_at_the_mount() {
        for told in ["/", "/docker/acme", "/../docker/acme"] {
            let system = System::new(20_000, &format!("0::{told}\n"));
            system.v2("", Some(4000), 1000);
            assert_eq!(system.free(), Some(3000), "{told}");
        }
    }

    #[test]
    fn a_limit_of_version_1_counts() {
        let system = System::new(20_000, V1_LINES);
        // A container's own group, at the mount.
        system.v1("", 4000 * MIB, 1500, 500);
        assert_eq!(system.free(), Some(3000));
        // The group by its path, where the machine's are seen.
        system.v1("docker/acme", 2000 * MIB, 1500, 100);
        assert_eq!(system.free(), Some(600));
        system.file("proc/self/cgroup", "9:cpuset,memory:/docker/acme\n");
        assert_eq!(system.free(), Some(600));
    }

    #[test]
    fn no_limit_in_version_1_is_the_machines() {
        let system = System::new(20_000, V1_LINES);
        system.v1("", NO_LIMIT, 1500, 500);
        system.v1("docker/acme", NO_LIMIT, 1500, 500);
        assert_eq!(system.free(), Some(20_000));
    }

    #[test]
    fn what_isnt_there_or_makes_no_sense_limits_nothing() {
        let system = System::new(20_000, "0::/acme\n");
        assert_eq!(system.free(), Some(20_000), "no groups");
        for cgroup in ["", "nonsense", "::", "0::", "9:memory\n\u{0}:\n"] {
            system.file("proc/self/cgroup", cgroup);
            assert_eq!(system.free(), Some(20_000), "{cgroup:?}");
        }
        system.file("proc/self/cgroup", "0::/acme\n");
        for limit in ["", "-1", "lots", "99999999999999999999999"] {
            system.file("sys/fs/cgroup/acme/memory.max", limit);
            assert_eq!(system.free(), Some(20_000), "{limit:?}");
        }
        // A limit is one, also with no word of what is used.
        system.v2("acme", Some(4000), 0);
        system.file("sys/fs/cgroup/acme/memory.current", "some");
        system.file(
            "sys/fs/cgroup/acme/memory.stat",
            "inactive_file\nactive_file many\n",
        );
        assert_eq!(system.free(), Some(4000));
        std::fs::remove_file(system.0.join("proc/meminfo")).unwrap();
        assert_eq!(system.free(), Some(4000), "only the group's");
        std::fs::remove_dir_all(&system.0).unwrap();
        assert_eq!(system.free(), None);
    }
}
