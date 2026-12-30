//! Containers: their cgroups (v2), only while `system::on-containers` is
//! observed. CPU is `cpu.stat`'s `usage_usec` over the time between two
//! scans (percent of one core), memory `memory.current`.
//!
//! Where containers' cgroups are:
//!
//! | Runtime | cgroup |
//! |---|---|
//! | Docker (systemd driver) | `system.slice/docker-<id>.scope` |
//! | Docker (cgroupfs driver) | `docker/<id>` |
//! | Podman | `machine.slice/libpod-<id>.scope`; rootless, `user.slice/user-<uid>.slice/user@<uid>.service/user.slice/libpod-<id>.scope` |
//! | systemd-nspawn, libvirt | `machine.slice/machine-<name>.scope`, `machine.slice/systemd-nspawn@<name>.service` |
//! | LXC | `lxc.payload.<name>` |
//!
//! Without cgroup v2, or without any container runtime, there is nothing
//! to measure (`unsupported`). Kubernetes pods (`kubepods.slice`) are left
//! out. iii's own sandboxes
//! are libkrun microVMs, child processes of the `sandbox-libkrun` worker
//! rather than cgroups: they show in `system::on-workers`, in that
//! worker's tree.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use super::{Buf, Root, Source, lines, parse_u64};
use crate::streams::ContainerUsage;

/// One container's cgroup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Docker's or Podman's full id, else the machine's or container's
    /// name.
    pub key: String,
    pub docker: bool,
    dir: PathBuf,
}

impl Group {
    /// The id a row shows: 12 hex digits of a Docker or Podman id.
    pub fn short_id(&self) -> &str {
        if is_container_id(&self.key) {
            &self.key[..12]
        } else {
            &self.key
        }
    }
}

fn is_container_id(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// systemd's escaping in unit names: `\x2d` is `-`.
fn unescape(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && bytes.get(i + 1) == Some(&b'x')
            && let Some(v) = name
                .get(i + 2..i + 4)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a cgroup directory's name says it is: `(key, docker)`.
fn classify(name: &str, parent: &str) -> Option<(String, bool)> {
    if parent == "docker" && is_container_id(name) {
        return Some((name.to_string(), true));
    }
    if let Some(id) = name
        .strip_prefix("docker-")
        .and_then(|n| n.strip_suffix(".scope"))
        .filter(|id| is_container_id(id))
    {
        return Some((id.to_string(), true));
    }
    if let Some(id) = name
        .strip_prefix("libpod-")
        .and_then(|n| n.strip_suffix(".scope"))
        .filter(|id| is_container_id(id))
    {
        return Some((id.to_string(), false));
    }
    if parent == "machine.slice" {
        if let Some(machine) = name
            .strip_prefix("machine-")
            .and_then(|n| n.strip_suffix(".scope"))
        {
            return Some((unescape(machine), false));
        }
        if let Some(machine) = name
            .strip_prefix("systemd-nspawn@")
            .and_then(|n| n.strip_suffix(".service"))
        {
            return Some((unescape(machine), false));
        }
    }
    if let Some(lxc) = name.strip_prefix("lxc.payload.") {
        return Some((lxc.to_string(), false));
    }
    None
}

/// The container a `/proc/<pid>/cgroup` file puts its process in: the key of
/// the first cgroup on any of its paths that is a container's (the full id
/// for Docker and Podman). A process in a sub-cgroup of a container counts.
pub fn container_of(cgroup_file: &str) -> Option<String> {
    cgroup_file.lines().find_map(|line| {
        // `hierarchy:controllers:path`; the path may hold colons.
        let path = line.splitn(3, ':').nth(2)?;
        let mut parent = "";
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if let Some((key, _)) = classify(part, parent) {
                return Some(key);
            }
            parent = part;
        }
        None
    })
}

/// The directories containers' cgroups live in, relative to the root.
fn parents(root: &Root) -> Vec<String> {
    let base = "sys/fs/cgroup";
    let mut dirs: Vec<String> = ["", "system.slice", "docker", "machine.slice"]
        .iter()
        .map(|d| {
            if d.is_empty() {
                base.to_string()
            } else {
                format!("{base}/{d}")
            }
        })
        .collect();
    // Rootless Podman, per user.
    if let Ok(users) = std::fs::read_dir(root.path(&format!("{base}/user.slice"))) {
        for user in users.flatten() {
            let slice = user.file_name().to_string_lossy().into_owned();
            let Some(uid) = slice
                .strip_prefix("user-")
                .and_then(|u| u.strip_suffix(".slice"))
            else {
                continue;
            };
            dirs.push(format!(
                "{base}/user.slice/{slice}/user@{uid}.service/user.slice"
            ));
        }
    }
    dirs
}

/// `usage_usec` of a `cpu.stat`.
pub fn usage_usec(cpu_stat: &[u8]) -> Option<u64> {
    lines(cpu_stat).find_map(|l| parse_u64(l.strip_prefix(b"usage_usec ")?))
}

/// The containers' cgroups and their previous CPU counts.
#[derive(Debug)]
pub struct Cgroups {
    root: Root,
    buf: Buf,
    prev: HashMap<String, u64>,
    at: Option<Instant>,
}

impl Default for Cgroups {
    fn default() -> Self {
        Self::new(Root::default())
    }
}

impl Cgroups {
    pub fn new(root: Root) -> Self {
        Self {
            root,
            buf: Buf::default(),
            prev: HashMap::new(),
            at: None,
        }
    }

    /// Where Docker's API may listen.
    pub fn docker_sockets(&self) -> [PathBuf; 2] {
        [
            self.root.path("var/run/docker.sock"),
            self.root.path("run/docker.sock"),
        ]
    }

    /// Whether the machine has a unified (v2) cgroup hierarchy and a
    /// container runtime: Docker's or Podman's socket or program, LXC or
    /// Incus, or systemd-machined's `machine.slice` (nspawn, libvirt).
    pub fn supported(&self) -> bool {
        const RUNTIMES: [&str; 10] = [
            "var/run/docker.sock",
            "run/docker.sock",
            "run/podman/podman.sock",
            "sys/fs/cgroup/docker",
            "sys/fs/cgroup/machine.slice",
            "sys/fs/cgroup/lxc.pivot",
            "usr/bin/docker",
            "usr/bin/podman",
            "usr/bin/lxc-start",
            "usr/bin/incus",
        ];
        self.root.exists("sys/fs/cgroup/cgroup.controllers")
            && RUNTIMES.iter().any(|path| self.root.exists(path))
    }

    /// Every container's cgroup now.
    pub fn discover(&self) -> Vec<Group> {
        let mut found = Vec::new();
        for parent in parents(&self.root) {
            let Ok(entries) = std::fs::read_dir(self.root.path(&parent)) else {
                continue;
            };
            let parent_name = parent.rsplit('/').next().unwrap_or_default().to_string();
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some((key, docker)) = classify(&name, &parent_name) else {
                    continue;
                };
                if !entry.path().is_dir() {
                    continue;
                }
                found.push(Group {
                    key,
                    docker,
                    dir: entry.path(),
                });
            }
        }
        found.sort_by(|a, b| a.key.cmp(&b.key));
        found.dedup_by(|a, b| a.key == b.key);
        found
    }

    /// One scan at `now`: each container's CPU share since the previous
    /// scan and its memory.
    pub fn scan(&mut self, now: Instant) -> Vec<ContainerUsage> {
        let secs = self
            .at
            .map(|at| now.duration_since(at).as_secs_f64())
            .unwrap_or(0.0);
        self.at = Some(now);
        let mut next = HashMap::new();
        let mut rows = Vec::new();
        for group in self.discover() {
            let cpu = Source::open(&group.dir.join("cpu.stat"))
                .read(&mut self.buf)
                .and_then(usage_usec);
            let Some(cpu) = cpu else {
                // Gone between the listing and the read.
                continue;
            };
            let mem = Source::open(&group.dir.join("memory.current"))
                .read(&mut self.buf)
                .and_then(parse_u64)
                .unwrap_or(0);
            let share = match self.prev.get(&group.key) {
                Some(&p) if cpu >= p && secs > 0.0 => (cpu - p) as f64 / (secs * 1e6) * 100.0,
                _ => f64::NAN,
            };
            next.insert(group.key.clone(), cpu);
            rows.push(ContainerUsage {
                id: group.short_id().to_string(),
                key: group.key,
                docker: group.docker,
                cpu: share,
                mem,
            });
        }
        self.prev = next;
        rows
    }

    /// Forgets the previous scan.
    pub fn reset(&mut self) {
        self.prev = HashMap::new();
        self.at = None;
    }

    pub fn has_baseline(&self) -> bool {
        self.at.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00080611b7b203cefe6086b72b1633106756ecced97b439eca20ad25f9bf211b";

    #[test]
    fn cgroup_names_say_which_container_they_are() {
        assert_eq!(
            classify(&format!("docker-{ID}.scope"), "system.slice"),
            Some((ID.to_string(), true))
        );
        assert_eq!(classify(ID, "docker"), Some((ID.to_string(), true)));
        assert_eq!(
            classify(&format!("libpod-{ID}.scope"), "user.slice"),
            Some((ID.to_string(), false))
        );
        assert_eq!(
            classify(&format!("libpod-conmon-{ID}.scope"), "machine.slice"),
            None
        );
        assert_eq!(
            classify("machine-qemu\\x2d1\\x2dvm.scope", "machine.slice"),
            Some(("qemu-1-vm".to_string(), false))
        );
        assert_eq!(
            classify("systemd-nspawn@build.service", "machine.slice"),
            Some(("build".to_string(), false))
        );
        assert_eq!(
            classify("lxc.payload.web", "cgroup"),
            Some(("web".to_string(), false))
        );
        assert_eq!(classify("docker.service", "system.slice"), None);
        assert_eq!(classify("ssh.service", "system.slice"), None);
    }

    #[test]
    fn a_process_cgroup_file_names_its_container() {
        let docker = format!("0::/system.slice/docker-{ID}.scope/init\n");
        assert_eq!(container_of(&docker).as_deref(), Some(ID));
        let v1 = format!("12:cpu:/docker/{ID}\n11:memory:/docker/{ID}\n");
        assert_eq!(container_of(&v1).as_deref(), Some(ID));
        assert_eq!(
            container_of("0::/user.slice/user-1000.slice/session-3.scope\n"),
            None
        );
        assert_eq!(container_of("0::/\n"), None);
        assert_eq!(container_of(""), None);
    }

    #[test]
    fn cpu_stat_gives_its_usage() {
        assert_eq!(
            usage_usec(b"usage_usec 55627570\nuser_usec 47497712\n"),
            Some(55_627_570)
        );
        assert_eq!(usage_usec(b"user_usec 1\n"), None);
    }
}
