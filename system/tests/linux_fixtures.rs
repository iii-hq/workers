//! The Linux readers over captured and hand-made `/proc` and `/sys` trees
//! (tests/fixtures/linux): this workstation (AMD, two GPUs, Docker), an
//! Intel laptop, an ARM board and a container; then counters that wrap or
//! reset, an interface that goes away, a sensor that stops answering,
//! no `/proc` at all.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iii_system::config::Config;
use iii_system::linux::{Probe, Root};
use iii_system::model::{HistoryRequest, Snapshot, WindowName};
use iii_system::reading::Reading;
use iii_system::sampler::State;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/linux")
        .join(name)
}

fn probe(root: &Path) -> Probe {
    Probe::with_root(Root::new(root)).without_nvml()
}

/// A copy of a fixture the test can change.
fn scratch(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture(name), dir.path());
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// Overwrites `rel` in place (the probe keeps its files open).
fn put(root: &Path, rel: &str, text: &str) {
    std::fs::write(root.join(rel), text).unwrap();
}

/// Two samples a second apart, `between` run in between.
fn two_samples(root: &Path, between: impl FnOnce()) -> State {
    let mut state = State::new(Config::default(), probe(root));
    let t0 = Instant::now();
    state.sample(true, 1_795_000_000_500, t0);
    between();
    state.sample(true, 1_795_000_001_500, t0 + Duration::from_secs(1));
    state
}

fn value(state: &State, key: &str) -> Option<f64> {
    state.event().values.get(key).copied()
}

fn temp_ids(snapshot: &Snapshot) -> Vec<&str> {
    snapshot.temps.iter().map(|t| t.id.as_str()).collect()
}

const NET_HEADER: &str = "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n";

fn net_dev(lines: &[(&str, u64, u64)]) -> String {
    let mut text = NET_HEADER.to_string();
    for (name, rx, tx) in lines {
        text.push_str(&format!(
            "{name:>6}: {rx} 1 0 0 0 0 0 0 {tx} 1 0 0 0 0 0 0\n"
        ));
    }
    text
}

// ── This workstation ───────────────────────────────────────────────────────

#[test]
fn the_workstation_has_two_gpus_two_disks_two_interfaces() {
    let mut p = probe(&fixture("workstation"));
    let devices = p.discover(&Config::default());
    let gpus: Vec<(&str, &str)> = devices
        .gpus
        .iter()
        .map(|g| (g.id.as_str(), g.name.as_str()))
        .collect();
    // The 16 GB card first; names from pci.ids.
    assert_eq!(
        gpus,
        [
            ("card1", "AMD Radeon RX 9070/9070 XT/9070 GRE"),
            ("card2", "AMD Radeon Graphics"),
        ]
    );
    assert_eq!(devices.disks, ["nvme0n1", "sda"]);
    assert_eq!(devices.nets, ["enp8s0", "wlp9s0"]);
    // Docker's bridges and veths, tailscale, loopback.
    assert_eq!(devices.net_virtual.len(), 109);
    for name in ["lo", "docker0", "tailscale0"] {
        assert!(devices.net_virtual.iter().any(|n| n == name), "{name}");
    }
    let mounts: Vec<&str> = devices.volumes.iter().map(|v| v.mount.as_str()).collect();
    assert_eq!(mounts, ["/", "/boot/efi"]);
    assert!(devices.cpu_temp);
}

#[test]
fn the_workstation_reads_its_gauges_and_counters() {
    let mut p = probe(&fixture("workstation"));
    let devices = p.discover(&Config::default());
    let mut r = Reading::sized(&devices);
    p.read(&mut r);
    // No usage before a second reading.
    assert!(r.cpu.is_nan());
    let memory = r.memory.unwrap();
    assert_eq!(memory.total, 94_078_928 * 1024);
    assert_eq!(memory.available, 34_757_244 * 1024);
    assert_eq!(memory.swap_free, 3_944 * 1024);
    assert_eq!(r.load, [8.75, 4.96, 3.86]);
    assert_eq!(r.cpu_temp, 79.25);
    assert_eq!(r.gpus[0].busy, Some(0.0));
    assert_eq!(r.gpus[0].vram_used, Some(2_384_572_416));
    assert_eq!(r.gpus[0].vram_total, Some(17_095_983_104));
    assert_eq!(r.gpus[1].vram_total, Some(2_147_483_648));
    assert_eq!(r.disks[0].read, Some(11_849_964_794 * 512));
    assert_eq!(r.disks[0].busy_ms, Some(49_036_096));
    assert_eq!(r.nets[0].rx, Some(1_150_426_317_662));
    assert_eq!(r.nets[0].tx, Some(215_983_537_383));
}

#[test]
fn rates_come_from_two_readings_over_the_time_between() {
    let dir = scratch("workstation");
    let root = dir.path().to_path_buf();
    let state = two_samples(&root, || {
        for rel in ["proc/stat", "proc/diskstats", "proc/net/dev"] {
            std::fs::copy(root.join("next").join(rel), root.join(rel)).unwrap();
        }
    });
    // busy 483 + 24 over 483 + 24 + 925 idle + 185 iowait.
    assert_eq!(value(&state, "cpu"), Some(31.4));
    assert_eq!(value(&state, "ram"), Some(63.1));
    assert_eq!(value(&state, "load"), Some(8.75));
    assert_eq!(value(&state, "temp"), Some(79.3));
    assert_eq!(value(&state, "gpu"), Some(0.0));
    assert_eq!(value(&state, "vram"), Some(13.9));
    assert_eq!(value(&state, "vram:card2"), Some(0.8));
    // 320 sectors read, 3936 written, 10 ms busy.
    assert_eq!(value(&state, "disk.read:nvme0n1"), Some(163_840.0));
    assert_eq!(value(&state, "disk.write:nvme0n1"), Some(2_015_232.0));
    assert_eq!(value(&state, "disk.read"), Some(163_840.0));
    assert_eq!(value(&state, "disk.write:sda"), Some(0.0));
    assert_eq!(value(&state, "net.rx:enp8s0"), Some(8_209.0));
    assert_eq!(value(&state, "net.tx:enp8s0"), Some(58_318.0));
    assert_eq!(value(&state, "net.rx"), Some(8_209.0));
    // `/` is this machine's: there, whatever it holds.
    assert!(value(&state, "space").is_some_and(|v| (0.0..=100.0).contains(&v)));

    let mut state = state;
    let snapshot = state.snapshot(true);
    let nvme = &snapshot.disks[0];
    assert_eq!(nvme.id, "nvme0n1");
    assert_eq!(nvme.read_bps, Some(163_840));
    assert_eq!(nvme.busy, Some(1.0));
    assert_eq!(snapshot.net[0].rx_bps, Some(8_209));
}

#[test]
fn the_workstation_snapshot_describes_the_host_and_its_sensors() {
    let mut state = State::new(Config::default(), probe(&fixture("workstation")));
    let s = state.snapshot(false);
    assert_eq!(s.host.name, "workstation");
    assert_eq!(s.host.os, "Ubuntu 26.04.1 LTS");
    assert_eq!(s.host.kernel, "7.0.0-43-generic");
    assert_eq!(s.host.uptime_s, 1_362_556);
    assert_eq!(s.host.virtualized, None);
    assert_eq!(s.cpu.model, "AMD Ryzen 7 9800X3D 8-Core Processor");
    assert_eq!(s.cpu.threads, 16);
    assert_eq!(s.cpu.load, [8.75, 4.96, 3.86]);
    assert_eq!(s.temps[0].id, "cpu");
    assert_eq!(s.temps[0].label, "CPU (Tctl)");
    assert_eq!(s.temps[0].c, 79.3);
    let ids = temp_ids(&s);
    assert!(ids.contains(&"nvme0"), "{ids:?}");
    assert!(ids.contains(&"cpu0-tccd1"), "{ids:?}");
    assert!(ids.contains(&"board1-vrm"), "{ids:?}");
    // The unplugged T_Sensor (-62 °C) is not a temperature.
    assert!(!ids.iter().any(|i| i.contains("t-sensor")), "{ids:?}");
    let gpu = &s.gpus[0];
    assert_eq!(gpu.id, "card1");
    assert_eq!(gpu.vram_total, Some(17_095_983_104));
    assert_eq!(gpu.c, Some(30.0));
    assert_eq!(s.gpus[1].c, Some(49.0));
    assert_eq!(s.memory.used, (94_078_928 - 34_757_244) * 1024);
    assert_eq!(s.memory.swap_used, (8_388_604 - 3_944) * 1024);
}

// ── An Intel laptop ────────────────────────────────────────────────────────

#[test]
fn an_intel_laptop_reads_coretemp_and_leaves_its_igpu_out() {
    let mut state = State::new(Config::default(), probe(&fixture("laptop-intel")));
    let s = state.snapshot(false);
    assert_eq!(s.host.name, "laptop");
    assert_eq!(s.host.os, "Fedora Linux 41 (Workstation Edition)");
    assert_eq!(
        s.cpu.model,
        "11th Gen Intel(R) Core(TM) i7-1165G7 @ 2.80GHz"
    );
    assert_eq!(s.cpu.threads, 8);
    // coretemp's package input, not the x86_pkg_temp zone.
    assert_eq!(s.temps[0].id, "cpu");
    assert_eq!(s.temps[0].label, "CPU (Package id 0)");
    assert_eq!(s.temps[0].c, 52.0);
    let ids = temp_ids(&s);
    for id in ["acpi0", "wifi0", "nvme0", "cpu0-core-0"] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    // NVMe: the Composite input only.
    assert_eq!(ids.iter().filter(|i| i.starts_with("nvme")).count(), 1);
    // i915 has no busy figure.
    assert!(s.gpus.is_empty());
    assert_eq!(state.devices().disks, ["nvme0n1"]);
    assert_eq!(state.devices().nets, ["wlp0s20f3"]);
    assert_eq!(state.devices().net_virtual, ["docker0", "lo"]);
    let keys: Vec<String> = state.event().values.keys().cloned().collect();
    assert!(!keys.iter().any(|k| k.starts_with("gpu")), "{keys:?}");
    assert_eq!(value(&state, "temp"), Some(52.0));
    assert_eq!(value(&state, "ram"), Some(50.0));
    assert_eq!(value(&state, "swap"), Some(25.0));
}

#[test]
fn without_coretemp_the_package_thermal_zone_is_the_cpu() {
    let dir = scratch("laptop-intel");
    std::fs::remove_dir_all(dir.path().join("sys/class/hwmon/hwmon1")).unwrap();
    let mut state = State::new(Config::default(), probe(dir.path()));
    let s = state.snapshot(false);
    assert_eq!(s.temps[0].id, "cpu");
    assert_eq!(s.temps[0].label, "CPU (x86_pkg_temp)");
    assert_eq!(s.temps[0].c, 53.0);
}

// ── An ARM board ───────────────────────────────────────────────────────────

#[test]
fn an_arm_board_reads_cpu_thermal_and_its_sd_card() {
    let mut state = State::new(Config::default(), probe(&fixture("arm-board")));
    let s = state.snapshot(false);
    assert_eq!(s.host.name, "raspberrypi");
    assert_eq!(s.host.os, "Debian GNU/Linux 12 (bookworm)");
    assert_eq!(s.cpu.model, "Raspberry Pi 4 Model B Rev 1.4");
    assert_eq!(s.cpu.threads, 4);
    assert_eq!(s.temps.len(), 1);
    assert_eq!(s.temps[0].id, "cpu");
    assert_eq!(s.temps[0].c, 48.7);
    assert_eq!(state.devices().disks, ["mmcblk0"]);
    assert_eq!(state.devices().nets, ["eth0", "wlan0"]);
    let mounts: Vec<&str> = s.volumes.iter().map(|v| v.mount.as_str()).collect();
    // The board's mounts, as this machine's statvfs reads them: listed
    // even where the path is missing here.
    assert_eq!(
        state
            .devices()
            .volumes
            .iter()
            .map(|v| v.mount.as_str())
            .collect::<Vec<_>>(),
        ["/", "/boot/firmware"]
    );
    assert!(mounts.contains(&"/"));
    assert!(s.gpus.is_empty());
}

// ── A container ────────────────────────────────────────────────────────────

#[test]
fn a_container_says_so_and_has_no_sensors_interfaces_or_volumes() {
    let mut state = State::new(Config::default(), probe(&fixture("container")));
    let s = state.snapshot(false);
    assert_eq!(s.host.virtualized.as_deref(), Some("container"));
    assert_eq!(s.host.os, "Alpine Linux v3.21");
    // No hwmon at all.
    assert!(s.temps.is_empty());
    assert!(!state.devices().cpu_temp);
    // eth0 is a veth: no device behind it.
    assert!(state.devices().nets.is_empty());
    assert_eq!(state.devices().net_virtual, ["eth0", "lo"]);
    // An overlay root, and the host's disk only under /etc/hosts & co.
    assert!(state.devices().volumes.is_empty());
    let keys: Vec<String> = state.event().values.keys().cloned().collect();
    for gone in ["temp", "space", "net.rx", "gpu"] {
        assert!(!keys.iter().any(|k| k == gone), "{gone} in {keys:?}");
    }
    assert!(keys.iter().any(|k| k == "load"), "{keys:?}");
    assert_eq!(value(&state, "swap"), None);
    assert_eq!(value(&state, "ram"), Some(50.0));
    assert!(s.volumes.is_empty());
}

#[test]
fn net_include_admits_a_virtual_interface() {
    let config = Config::from_yaml("net: { include: ['eth*'] }").unwrap();
    let mut p = probe(&fixture("container"));
    let devices = p.discover(&config);
    assert_eq!(devices.nets, ["eth0"]);
    assert_eq!(devices.net_virtual, ["lo"]);
}

// ── Counters, interfaces and sensors that change ───────────────────────────

#[test]
fn a_32_bit_counter_that_wraps_still_gives_a_rate_and_a_reset_gives_none() {
    let dir = scratch("arm-board");
    let root = dir.path().to_path_buf();
    put(
        &root,
        "proc/net/dev",
        &net_dev(&[
            ("lo", 0, 0),
            ("eth0", 4_294_967_000, 5_000_000_000),
            ("wlan0", 0, 0),
        ]),
    );
    let state = two_samples(&root, || {
        // rx wraps past 2^32; tx (64-bit) goes back: the interface reset.
        put(
            &root,
            "proc/net/dev",
            &net_dev(&[("lo", 0, 0), ("eth0", 1_000, 7), ("wlan0", 0, 0)]),
        );
    });
    assert_eq!(value(&state, "net.rx:eth0"), Some(1_296.0));
    assert_eq!(value(&state, "net.tx:eth0"), None);
    // The total counts what is known.
    assert_eq!(value(&state, "net.rx"), Some(1_296.0));
    assert_eq!(value(&state, "net.tx"), Some(0.0));
}

#[test]
fn an_interface_that_goes_away_reads_as_unknown_until_rediscovery() {
    let dir = scratch("arm-board");
    let root = dir.path().to_path_buf();
    let lines = [("lo", 0, 0), ("eth0", 1_000, 500), ("wlan0", 2_000, 100)];
    put(&root, "proc/net/dev", &net_dev(&lines));
    let mut state = two_samples(&root, || {
        put(
            &root,
            "proc/net/dev",
            &net_dev(&[("lo", 0, 0), ("eth0", 3_000, 1_500)]),
        );
    });
    assert_eq!(value(&state, "net.rx:eth0"), Some(2_000.0));
    assert_eq!(value(&state, "net.rx:wlan0"), None);
    assert_eq!(value(&state, "net.rx"), Some(2_000.0));

    // It comes back with fresh counters: no rate from the old ones.
    std::fs::remove_file(root.join("sys/class/net/wlan0/device")).unwrap();
    put(&root, "proc/net/dev", &net_dev(&lines));
    // A snapshot finds the devices again: wlan0 has no device now.
    let s = state.snapshot(true);
    assert_eq!(state.devices().nets, ["eth0"]);
    assert!(state.devices().net_virtual.contains(&"wlan0".to_string()));
    assert_eq!(s.net.len(), 1);
    let keys: Vec<String> = state.event().values.keys().cloned().collect();
    assert!(!keys.iter().any(|k| k.ends_with(":wlan0")), "{keys:?}");
}

#[test]
fn a_sensor_that_stops_answering_leaves_a_gap_not_a_zero() {
    let dir = scratch("arm-board");
    let root = dir.path().to_path_buf();
    let state = two_samples(&root, || {
        // The file stays open: a removed device answers nothing.
        put(&root, "sys/class/hwmon/hwmon0/temp1_input", "");
    });
    assert_eq!(value(&state, "temp"), None);
    let history = state.history(&HistoryRequest {
        series: vec!["temp".into(), "ram".into()],
        window: WindowName::M1,
    });
    let temp = &history.series["temp"];
    assert_eq!(temp.len(), 60);
    assert_eq!(temp[58], Some(48.7));
    assert_eq!(temp[59], None);
    assert_eq!(history.series["ram"][59], Some(25.3));
}

#[test]
fn a_disk_counter_that_resets_gives_no_rate() {
    let dir = scratch("arm-board");
    let root = dir.path().to_path_buf();
    let state = two_samples(&root, || {
        put(
            &root,
            "proc/diskstats",
            " 179       0 mmcblk0 1 0 8 0 1 0 8 0 0 1 0 0 0 0 0 0 0\n",
        );
    });
    assert_eq!(value(&state, "disk.read:mmcblk0"), None);
    assert_eq!(value(&state, "disk.read"), None);
}

#[test]
fn a_missing_proc_reads_nothing_and_does_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = State::new(Config::default(), probe(dir.path()));
    let s = state.snapshot(false);
    assert!(s.cpu.usage.is_none());
    assert_eq!(s.memory.total, 0);
    assert!(s.temps.is_empty() && s.gpus.is_empty() && s.disks.is_empty());
    assert!(state.event().values.is_empty() || !state.event().values.contains_key("ram"));
}
