//! The Linux readers over captured and hand-made `/proc` and `/sys` trees
//! (tests/fixtures/linux): this workstation (AMD, two GPUs, Docker), an
//! Intel laptop, an ARM board and a container; then counters that wrap or
//! reset, an interface that goes away, a sensor that stops answering,
//! no `/proc` at all.

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iii_system::config::Config;
use iii_system::linux::cgroups::Cgroups;
use iii_system::linux::procs::Scanner as ProcScanner;
use iii_system::linux::{Probe, Root};
use iii_system::model::{Fullness, HistoryRequest, Snapshot, Ssd, WindowName};
use iii_system::native_ui::{Hardware, available_widgets};
use iii_system::procs::Table;
use iii_system::reading::{Reading, SsdError};
use iii_system::roster::{Member, Roster};
use iii_system::sampler::State;
use iii_system::streams::{Scanning, workers_event};

fn fixture_source(name: &str) -> PathBuf {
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
    copy_tree(&fixture_source(name), dir.path());
    // Git for Windows cannot check out colons or literal backslashes. Only the
    // Linux test tree needs the exact names used by sysfs and systemd.
    for (parent, stored, native) in [
        ("sys/class/powercap", "intel-rapl-0", "intel-rapl:0"),
        (
            "sys/fs/cgroup/machine.slice",
            "machine-qemu-1-win11.scope",
            r"machine-qemu\x2d1\x2dwin11.scope",
        ),
    ] {
        let parent = dir.path().join(parent);
        let stored = parent.join(stored);
        if stored.is_dir() {
            std::fs::rename(stored, parent.join(native)).unwrap();
        }
    }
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

/// Writes `rel`, its directories made first.
fn create(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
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
    let dir = scratch("workstation");
    let mut p = probe(dir.path());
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
fn the_listers_offer_the_choice_of_all_first() {
    let dir = scratch("workstation");
    let mut state = State::new(Config::default(), probe(dir.path()));
    let options = |list: iii_system::model::Options| -> Vec<(String, String, Option<String>)> {
        list.options
            .into_iter()
            .map(|o| (o.value, o.label, o.detail))
            .collect()
    };
    let gpus = options(state.gpu_options());
    assert_eq!(
        gpus[0],
        (
            String::new(),
            "Automatic".into(),
            Some("the GPU with the most memory".into())
        )
    );
    let values: Vec<&str> = gpus.iter().map(|o| o.0.as_str()).collect();
    assert_eq!(values, ["", "card1", "card2"]);
    assert_eq!(gpus[1].2.as_deref(), Some("16 GB"));
    let nets = options(state.interface_options());
    let values: Vec<(&str, &str)> = nets.iter().map(|o| (o.0.as_str(), o.1.as_str())).collect();
    assert_eq!(
        values,
        [
            ("", "All interfaces"),
            ("enp8s0", "enp8s0"),
            ("wlp9s0", "wlp9s0")
        ]
    );
    assert_eq!(nets[0].2, None);
    assert_eq!(nets[1].2.as_deref(), Some("Ethernet"));
    let disks = options(state.disk_options());
    let values: Vec<(&str, &str)> = disks.iter().map(|o| (o.0.as_str(), o.1.as_str())).collect();
    assert_eq!(
        values,
        [("", "All disks"), ("nvme0n1", "nvme0n1"), ("sda", "sda")]
    );
    // The sensors have no such choice: the CPU's first.
    let sensors = options(state.sensor_options());
    assert_eq!(sensors[0].0, "cpu");
    assert!(sensors.iter().any(|o| o.0 == "gpu:card1"));
}

#[test]
fn a_machine_without_disks_or_interfaces_lists_no_choice_of_all() {
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), "proc/stat", "cpu  1 0 1 10 0 0 0 0 0 0\n");
    let mut state = State::new(Config::default(), probe(dir.path()));
    assert!(state.gpu_options().options.is_empty());
    assert!(state.interface_options().options.is_empty());
    assert!(state.disk_options().options.is_empty());
}

#[test]
fn the_workstation_reads_its_gauges_and_counters() {
    let dir = scratch("workstation");
    let mut p = probe(dir.path());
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
    assert_eq!(r.cpu_temp(&devices), 79.25);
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
    let dir = scratch("workstation");
    let mut state = State::new(Config::default(), probe(dir.path()));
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
    // Each GPU's own sensor is named after it, its others after both.
    for id in [
        "gpu:card1",
        "gpu:card1.junction",
        "gpu:card1.mem",
        "gpu:card2",
    ] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    let temp = |id: &str| s.temps.iter().find(|t| t.id == id).map(|t| t.c);
    assert_eq!(temp("gpu:card1"), s.gpus[0].c);
    assert_eq!(temp("gpu:card2"), s.gpus[1].c);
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
    let dir = scratch("laptop-intel");
    let mut state = State::new(Config::default(), probe(dir.path()));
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
    let dir = scratch("arm-board");
    let mut state = State::new(Config::default(), probe(dir.path()));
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
    // A sample carries them too, in bytes.
    assert_eq!(state.event().volumes, s.volumes);
    assert_eq!(state.event().interval_ms, 1_000);
    for v in &s.volumes {
        let share = value(&state, &format!("space:{}", v.mount));
        let level = share.map_or(Fullness::Ok, Fullness::of);
        assert_eq!(v.level, level, "{} at {share:?}", v.mount);
    }
    assert!(s.gpus.is_empty());
}

// ── A container ────────────────────────────────────────────────────────────

#[test]
fn a_container_says_so_and_has_no_sensors_interfaces_or_volumes() {
    let dir = scratch("container");
    let mut state = State::new(Config::default(), probe(dir.path()));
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
    let dir = scratch("container");
    let mut p = probe(dir.path());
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

// ── Cores, sensors' limits, fans, power, pressure ──────────────────────────

/// The workstation's second reading of `/proc/stat` and the PSI files.
fn next_workstation(root: &Path) {
    for rel in [
        "proc/stat",
        "proc/diskstats",
        "proc/net/dev",
        "proc/pressure/cpu",
        "proc/pressure/memory",
        "proc/pressure/io",
    ] {
        std::fs::copy(root.join("next").join(rel), root.join(rel)).unwrap();
    }
}

#[test]
fn the_workstation_has_series_for_each_core_sensor_fan_power_and_stall() {
    let dir = scratch("workstation");
    let root = dir.path().to_path_buf();
    let state = two_samples(&root, || next_workstation(&root));
    let devices = state.devices();
    assert_eq!(devices.cores, (0..16).collect::<Vec<u32>>());
    // RAPL is there but root's only: no CPU power.
    assert!(!devices.cpu_power);
    assert_eq!(devices.pressure, [true, true, true]);
    assert!(!devices.battery);
    let fans: Vec<&str> = devices.fans.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(fans, ["gpu:card1"]);
    assert!(devices.gpus.iter().all(|g| g.power));

    let keys: Vec<String> = state.event().values.keys().cloned().collect();
    for key in [
        "cpu:0",
        "cpu:15",
        "temp:cpu",
        "temp:nvme0",
        "temp:memory0",
        "temp:gpu:card1",
        "temp:gpu:card1.junction",
        "temp:gpu:card2",
        "power.gpu",
        "power.gpu:card1",
        "power.gpu:card2",
        "fan:gpu:card1",
        "psi.cpu",
        "psi.mem",
        "psi.io",
    ] {
        assert!(keys.iter().any(|k| k == key), "{key} in {keys:?}");
    }
    for gone in ["power.cpu", "battery", "cpu:16"] {
        assert!(!keys.iter().any(|k| k == gone), "{gone} in {keys:?}");
    }
    assert_eq!(value(&state, "temp:cpu"), value(&state, "temp"));
    assert_eq!(value(&state, "temp:nvme0"), Some(38.8));
    assert_eq!(value(&state, "fan:gpu:card1"), Some(0.0));
    // amdgpu's power1_average (card1) and power1_input (card2), µW; the
    // `power.gpu` series is every GPU's together.
    assert_eq!(value(&state, "power.gpu"), Some(16.1));
    assert_eq!(value(&state, "power.gpu:card1"), Some(16.0));
    assert_eq!(value(&state, "power.gpu:card2"), Some(0.1));
    // 5 ms of CPU stall, none of memory and 250 ms of I/O, over a second.
    assert_eq!(value(&state, "psi.cpu"), Some(0.5));
    assert_eq!(value(&state, "psi.mem"), Some(0.0));
    assert_eq!(value(&state, "psi.io"), Some(25.0));
    // Each core's share of the same `/proc/stat` pair.
    for n in 0..16 {
        let v = value(&state, &format!("cpu:{n}")).unwrap();
        assert!((0.0..=100.0).contains(&v), "cpu:{n} {v}");
    }
}

#[test]
fn the_workstation_snapshot_has_limits_fans_power_pressure_and_no_battery() {
    let dir = scratch("workstation");
    let root = dir.path().to_path_buf();
    let mut state = two_samples(&root, || next_workstation(&root));
    let s = state.snapshot(true);
    assert_eq!(s.cpu.cores.len(), 16);
    assert!(s.cpu.cores.iter().all(|c| c.is_some()));
    let max = |id: &str| s.temps.iter().find(|t| t.id == id).and_then(|t| t.max);
    // `temp*_crit` before `temp*_max`; k10temp has neither.
    assert_eq!(max("cpu"), None);
    assert!(max("nvme0").is_some_and(|m| (88.0..89.0).contains(&m)));
    assert_eq!(max("memory0"), Some(85.0));
    assert_eq!(max("gpu:card1"), Some(110.0));
    assert_eq!(max("gpu:card1.mem"), Some(108.0));
    let labels: Vec<&str> = s.temps.iter().map(|t| t.label.as_str()).collect();
    // The board's empty `asus` chip does not make the `asusec` one "Board 2".
    assert!(labels.contains(&"Board (VRM)"), "{labels:?}");
    assert!(labels.contains(&"Memory 1") && labels.contains(&"Memory 2"));
    assert_eq!(s.fans.len(), 1);
    assert_eq!(s.fans[0].id, "gpu:card1");
    assert_eq!(s.fans[0].rpm, 0.0);
    let power: Vec<(&str, f64)> = s.power.iter().map(|p| (p.id.as_str(), p.w)).collect();
    assert_eq!(power, [("gpu:card1", 16.0), ("gpu:card2", 0.1)]);
    let pressure = s.pressure.unwrap();
    assert_eq!(pressure.cpu, Some(0.5));
    assert_eq!(pressure.mem, Some(0.0));
    assert_eq!(pressure.io, Some(25.0));
    assert!(s.battery.is_none());
    // No /dev/nvme0 under the fixture: the log cannot be asked for.
    assert_eq!(s.ssd.len(), 1);
    match &s.ssd[0] {
        Ssd::Unavailable {
            id,
            model,
            error,
            c,
        } => {
            assert_eq!(id, "nvme0");
            assert_eq!(model, "Corsair MP700 PRO");
            assert_eq!(error, "unsupported");
            assert_eq!(*c, Some(38.8));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_nvme_log_refused_says_permission_and_one_read_gives_health() {
    let dir = scratch("workstation");
    let mut p = probe(dir.path());
    p.discover(&Config::default());
    let denied = p.ssd_with(|_| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)));
    assert_eq!(denied[0].health, Err(SsdError::Permission));
    assert_eq!(denied[0].model, "Corsair MP700 PRO");
    assert_eq!(denied[0].c, Some(38.85));

    // A fresh probe (the answer is kept an hour): a log page that reads.
    let dir = scratch("workstation");
    let mut p = probe(dir.path());
    p.discover(&Config::default());
    let mut page = vec![0u8; 512];
    page[1..3].copy_from_slice(&312u16.to_le_bytes());
    page[5] = 3;
    page[48..56].copy_from_slice(&20_000_000u64.to_le_bytes());
    page[128..136].copy_from_slice(&4_321u64.to_le_bytes());
    page[160..168].copy_from_slice(&2u64.to_le_bytes());
    let read = p.ssd_with(|dev| {
        assert!(dev.ends_with("dev/nvme0"), "{dev:?}");
        Ok(page.clone())
    });
    let health = read[0].health.unwrap();
    assert_eq!(health.wear_pct, 3);
    assert_eq!(health.written_bytes, 20_000_000 * 512_000);
    assert_eq!(health.power_on_h, 4_321);
    assert_eq!(health.errors, 2);
    // The controller's sensor now, over the log's.
    assert_eq!(read[0].c, Some(38.85));
    // Kept: a second call does not ask again.
    let again = p.ssd_with(|_| panic!("asked again"));
    assert_eq!(again[0].health, Ok(health));
}

#[test]
fn a_board_chip_lists_only_the_fans_that_spin() {
    let dir = scratch("workstation");
    let chip = dir.path().join("sys/class/hwmon/hwmon8");
    std::fs::create_dir_all(&chip).unwrap();
    put(dir.path(), "sys/class/hwmon/hwmon8/name", "nct6798\n");
    put(dir.path(), "sys/class/hwmon/hwmon8/fan1_input", "0\n");
    put(dir.path(), "sys/class/hwmon/hwmon8/fan2_input", "1184\n");
    put(dir.path(), "sys/class/hwmon/hwmon8/fan2_label", "CPU_FAN\n");
    put(dir.path(), "sys/class/hwmon/hwmon8/fan3_input", "65535\n");
    let mut p = probe(dir.path());
    let devices = p.discover(&Config::default());
    let fans: Vec<(&str, &str)> = devices
        .fans
        .iter()
        .map(|f| (f.id.as_str(), f.label.as_str()))
        .collect();
    // The GPU's idle fan stays (its own chip lists it); the header with
    // nothing plugged in and the bogus 65535 go. The id numbers the chip
    // among the board's three (`asus`, `asusec`, this one); the label only
    // among those with fans.
    assert_eq!(
        fans,
        [
            ("gpu:card1", "GPU fan"),
            ("board2-cpu-fan", "Board (CPU_FAN)")
        ]
    );
}

// ── A laptop: battery, fans, RAPL ──────────────────────────────────────────

#[test]
fn a_laptop_has_a_battery_a_fan_and_package_power_but_no_stall_figures() {
    let dir = scratch("laptop-intel");
    let root = dir.path().to_path_buf();
    let state = two_samples(&root, || {
        // 12.5 J in the second between.
        put(
            &root,
            "sys/class/powercap/intel-rapl:0/energy_uj",
            "135956789\n",
        );
    });
    let devices = state.devices();
    assert!(devices.battery);
    assert!(devices.cpu_power);
    assert_eq!(devices.pressure, [false; 3]);
    assert_eq!(devices.cores, (0..8).collect::<Vec<u32>>());
    assert_eq!(value(&state, "battery"), Some(76.0));
    assert_eq!(value(&state, "power.cpu"), Some(12.5));
    let fan = &devices.fans[0];
    assert_eq!(value(&state, &format!("fan:{}", fan.id)), Some(2_735.0));
    let keys: Vec<String> = state.event().values.keys().cloned().collect();
    assert!(!keys.iter().any(|k| k.starts_with("psi.")), "{keys:?}");
    assert!(!keys.iter().any(|k| k.starts_with("power.gpu")), "{keys:?}");
}

#[test]
fn a_laptop_snapshot_describes_its_battery() {
    let dir = scratch("laptop-intel");
    let root = dir.path().to_path_buf();
    let mut state = two_samples(&root, || {
        put(
            &root,
            "sys/class/powercap/intel-rapl:0/energy_uj",
            "135956789\n",
        );
    });
    let s = state.snapshot(true);
    let battery = s.battery.unwrap();
    assert_eq!(battery.pct, 76.0);
    assert_eq!(battery.state, "discharging");
    // 38 Wh left at 9.5 W.
    assert_eq!(battery.time_s, Some(4 * 3_600));
    assert_eq!(battery.health_pct, Some(87.7));
    assert_eq!(battery.cycles, Some(211));
    assert_eq!(s.temps[0].max, Some(100.0));
    let power: Vec<(&str, f64)> = s.power.iter().map(|p| (p.id.as_str(), p.w)).collect();
    assert_eq!(power, [("cpu", 12.5)]);
    assert!(s.pressure.is_none());
    assert_eq!(s.fans.len(), 1);
    assert_eq!(s.fans[0].rpm, 2_735.0);
    match &s.ssd[0] {
        Ssd::Unavailable { id, model, .. } => {
            assert_eq!(id, "nvme0");
            assert_eq!(model, "SAMSUNG MZVL2512HCJQ-00BL7");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_mouse_battery_is_not_the_machines() {
    let dir = scratch("laptop-intel");
    std::fs::remove_dir_all(dir.path().join("sys/class/power_supply/BAT0")).unwrap();
    let mut p = probe(dir.path());
    assert!(!p.discover(&Config::default()).battery);
}

#[test]
fn missing_files_leave_series_out_and_never_fail() {
    // The ARM board has no PSI, RAPL, battery, fans or NVMe.
    let dir = scratch("arm-board");
    let mut state = State::new(Config::default(), probe(dir.path()));
    let s = state.snapshot(false);
    assert!(s.fans.is_empty() && s.power.is_empty() && s.ssd.is_empty());
    assert!(s.pressure.is_none() && s.battery.is_none());
    let keys: Vec<String> = state.event().values.keys().cloned().collect();
    for prefix in ["fan:", "power.", "psi.", "battery"] {
        assert!(
            !keys.iter().any(|k| k.starts_with(prefix)),
            "{prefix} in {keys:?}"
        );
    }
}

// ── Which widgets each machine shows ───────────────────────────────────────

/// The 17 widgets of `native.widgets.json`, in its order.
const WIDGETS: [&str; 17] = [
    "machine",
    "gpu",
    "temps",
    "traffic",
    "volumes",
    "health",
    "processes",
    "workers",
    "load",
    "host",
    "cores",
    "power",
    "fans",
    "pressure",
    "battery",
    "ssd",
    "containers",
];

/// The widgets left out on the machine at `root`.
fn widgets_dropped(root: &Path) -> Vec<String> {
    let mut p = probe(root);
    let devices = p.discover(&Config::default());
    let containers = Cgroups::new(Root::new(root)).supported();
    let hardware = Hardware::of(&devices, containers);
    let all: Vec<serde_json::Value> = WIDGETS
        .iter()
        .map(|id| serde_json::json!({ "id": id }))
        .collect();
    let all = serde_json::Value::Array(all).to_string();
    let shown: Vec<serde_json::Value> =
        serde_json::from_str(&available_widgets(&all, &hardware)).unwrap();
    let shown: Vec<&str> = shown.iter().filter_map(|v| v["id"].as_str()).collect();
    WIDGETS
        .iter()
        .filter(|id| !shown.contains(id))
        .map(|id| id.to_string())
        .collect()
}

#[test]
fn each_machine_shows_the_widgets_its_hardware_has() {
    // No battery.
    assert_eq!(widgets_dropped(scratch("workstation").path()), ["battery"]);
    // An Intel iGPU (no busy figure), no PSI, no cgroup v2.
    assert_eq!(
        widgets_dropped(scratch("laptop-intel").path()),
        ["gpu", "pressure", "containers"]
    );
    // A board with an SD card and a CPU sensor.
    assert_eq!(
        widgets_dropped(scratch("arm-board").path()),
        [
            "gpu",
            "power",
            "fans",
            "pressure",
            "battery",
            "ssd",
            "containers"
        ]
    );
}

// ── Processes, workers and containers (observed only) ─────────────────────

fn scanning(root: &Path) -> Scanning {
    Scanning::with(
        ProcScanner::new(Root::new(root)),
        Cgroups::new(Root::new(root)),
        Roster::new(""),
    )
}

fn next_procs(root: &Path) {
    for pid in ["1", "2000", "2100", "2200", "2201", "3000", "3001", "3002"] {
        let rel = format!("proc/{pid}/stat");
        std::fs::copy(root.join("next").join(&rel), root.join(&rel)).unwrap();
    }
}

#[test]
fn the_busiest_and_largest_processes_from_two_scans() {
    let dir = scratch("workstation");
    let root = dir.path().to_path_buf();
    let mut scanning = scanning(&root);
    let t0 = Instant::now();
    assert_eq!(scanning.scan([true, false, false], t0), [false; 3]);
    next_procs(&root);
    let measured = scanning.scan([true, false, false], t0 + Duration::from_secs(1));
    assert_eq!(measured, [true, false, false]);
    let event = scanning.processes();
    let rows: Vec<(u32, &str, f64)> = event
        .processes
        .iter()
        .map(|p| (p.pid, p.name.as_str(), p.cpu))
        .collect();
    // 180 ticks of java in a second; the zombie is left out; qemu's name
    // is cut at 15 bytes by the kernel and taken whole from its command.
    assert_eq!(
        rows,
        [
            (3000, "java", 180.0),
            (2201, "esbuild", 30.0),
            (2200, "node", 10.0),
            (2000, "iii", 5.0),
            (3002, "qemu-system-x86_64", 3.0),
            (1, "systemd", 1.0),
            (2100, "system", 1.0),
        ]
    );
    let java = &event.processes[0];
    assert_eq!(java.mem, 512_000 * 4096);
}

#[test]
fn each_worker_counts_its_own_tree() {
    let dir = scratch("workstation");
    let root = dir.path().to_path_buf();
    let mut scanner = ProcScanner::new(Root::new(&root));
    let mut table = Table::default();
    let t0 = Instant::now();
    scanner.scan(&mut table.procs);
    table.measure(t0);
    next_procs(&root);
    scanner.scan(&mut table.procs);
    table.measure(t0 + Duration::from_secs(1));
    let member = |name: &str, pid: u32, engine: bool| Member {
        name: name.into(),
        pid,
        engine,
        since_ms: 0,
    };
    let event = workers_event(
        &table,
        &[
            member("engine", 2000, true),
            member("system", 2100, false),
            member("node-worker", 2200, false),
            // Not running here (another machine's worker).
            member("remote", 9999, false),
        ],
    );
    let rows: Vec<(&str, &str, Vec<u32>, f64)> = event
        .workers
        .iter()
        .map(|w| (w.name.as_str(), w.kind.as_str(), w.pids.clone(), w.cpu))
        .collect();
    assert_eq!(
        rows,
        [
            ("node-worker", "worker", vec![2200, 2201], 40.0),
            ("engine", "engine", vec![2000], 5.0),
            ("system", "worker", vec![2100], 1.0),
        ]
    );
    assert_eq!(event.workers[0].mem, (25_600 + 5_120) * 4096);
}

#[test]
fn containers_from_their_cgroups_named_by_short_id_without_docker() {
    let dir = scratch("workstation");
    let root = dir.path().to_path_buf();
    let mut scanning = scanning(&root);
    assert!(scanning.containers_supported());
    let t0 = Instant::now();
    scanning.scan([false, false, true], t0);
    let docker = "sys/fs/cgroup/system.slice/docker-5d1c0ffee0d15ea5e5eed5a7b0a710e5c0de5d1c0ffee0d15ea5e5eed5a7b0a7.scope/cpu.stat";
    put(&root, docker, "usage_usec 56221394\n");
    put(
        &root,
        "sys/fs/cgroup/machine.slice/machine-qemu\\x2d1\\x2dwin11.scope/cpu.stat",
        "usage_usec 11000000\n",
    );
    let measured = scanning.scan([false, false, true], t0 + Duration::from_secs(1));
    assert_eq!(measured, [false, false, true]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let event = runtime.block_on(scanning.containers_event());
    assert!(!event.unsupported);
    let rows: Vec<(&str, &str, f64, u64)> = event
        .containers
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str(), c.cpu, c.mem))
        .collect();
    // ssh.service is not a container; the VM's scope name is unescaped.
    assert_eq!(
        rows,
        [
            ("qemu-1-win11", "qemu-1-win11", 200.0, 4_294_967_296),
            ("5d1c0ffee0d1", "5d1c0ffee0d1", 50.0, 24_567_808),
        ]
    );
}

#[test]
fn without_cgroup_v2_containers_are_unsupported() {
    let dir = scratch("laptop-intel");
    let mut scanning = scanning(dir.path());
    assert!(!scanning.containers_supported());
    let measured = scanning.scan([false, false, true], Instant::now());
    assert_eq!(measured, [false, false, true]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let event = runtime.block_on(scanning.containers_event());
    assert!(event.unsupported && event.containers.is_empty());
}

#[test]
fn cgroup_v2_without_a_container_runtime_is_unsupported_too() {
    let dir = tempfile::tempdir().unwrap();
    create(
        dir.path(),
        "sys/fs/cgroup/cgroup.controllers",
        "cpu io memory pids\n",
    );
    create(
        dir.path(),
        "sys/fs/cgroup/system.slice/ssh.service/cpu.stat",
        "usage_usec 100\n",
    );
    let cgroups = Cgroups::new(Root::new(dir.path()));
    assert!(!cgroups.supported());
    // Podman installed, no daemon: its containers will be under
    // `user.slice`.
    create(dir.path(), "usr/bin/podman", "");
    assert!(cgroups.supported());
}
