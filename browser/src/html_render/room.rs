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
    let read = |path| std::fs::read_to_string(path).ok();
    let machine = read("/proc/meminfo").and_then(|info| kept(&info, &["MemAvailable:"]));
    let group = read("/proc/self/cgroup").and_then(|groups| {
        let own = groups.lines().find_map(|line| line.strip_prefix("0::/"))?;
        free_in(Path::new("/sys/fs/cgroup"), own)
    });
    machine.map(|kib| kib * 1024).into_iter().chain(group).min()
}

#[cfg(not(target_os = "linux"))]
pub(super) fn free() -> Option<u64> {
    None
}

/// What is free in the control group `own`, or in one it is in, whichever has
/// least. `None` when none has a limit.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn free_in(root: &Path, own: &str) -> Option<u64> {
    let free = |group: &Path| {
        let read = |file| std::fs::read_to_string(root.join(group).join(file)).ok();
        let bytes = |file| read(file)?.trim().parse::<u64>().ok();
        // `max` where it has none.
        let limit = bytes("memory.max")?;
        // The system takes these back before it ends anybody.
        let files = ["active_file", "inactive_file", "slab_reclaimable"];
        let files = read("memory.stat").and_then(|stat| kept(&stat, &files));
        let used = bytes("memory.current")?.saturating_sub(files.unwrap_or(0));
        Some(limit.saturating_sub(used))
    };
    Path::new(own).ancestors().filter_map(free).min()
}

/// The sum of the lines `names` of a list of names and numbers.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn kept(list: &str, names: &[&str]) -> Option<u64> {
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

    #[test]
    fn a_containers_limit_counts_and_so_does_the_one_around_it() {
        let root = std::env::temp_dir().join(format!("browser-room-{}", uuid::Uuid::new_v4()));
        let group = |name: &str, max: &str, current: u64, stat: &str| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("memory.max"), format!("{max}\n")).unwrap();
            std::fs::write(dir.join("memory.current"), format!("{current}\n")).unwrap();
            std::fs::write(dir.join("memory.stat"), stat).unwrap();
        };
        let free = |own: &str| free_in(&root, own);
        group("acme/browser", "max", 900, "");
        assert_eq!(free("acme/browser"), None);
        // Files it read are given back when memory is short; what is shared
        // in memory isn't.
        let stat = "anon 500\nfile 420\nshmem 20\ninactive_file 300\nactive_file 100\nslab_reclaimable 50\n";
        group("acme/browser", "1000", 950, stat);
        assert_eq!(free("acme/browser"), Some(500));
        group("acme", "2000", 1900, "");
        assert_eq!(free("acme/browser"), Some(100));
        // In a container the group is the root of what it sees.
        group("", "700", 800, "");
        assert_eq!(free(""), Some(0));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
