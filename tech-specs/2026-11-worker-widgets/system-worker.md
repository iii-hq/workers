# System worker

Status: proposed 2026-11-29. Part of [worker widgets](README.md), milestone 3.
The name is `system` (W17).

## Why

Nothing in iii measures the machine the engine runs on. The engine reports
each worker's own process (`WorkerMetrics`, shown in the ADE's worker view),
not the machine. A person running agents on a workstation wants to see, at a
glance, whether the machine keeps up: CPU, memory, temperature, GPU, disk
and network, now and over the last minutes or hours.

A monitor must not become a cost. The worker reads the kernel's counters
directly, samples fast only while someone looks, and keeps its history in a
fixed amount of memory.

## Goals and non-goals

Goals:

- Linux and macOS (W18): CPU (all cores and each), memory and swap, load,
  temperatures (the CPU's and every other sensor, each GPU's named after
  it, with the sensor's limit), fans, power (each GPU, all of them together,
  the CPU package), pressure (PSI; macOS's memory pressure level), the
  battery, NVMe health, GPU (AMD through sysfs and NVIDIA through NVML on
  Linux, the Apple GPU on macOS; W19), disk I/O, space per volume, network.
- Pickers for the widgets' parameters (the `param.from` contract): volumes,
  GPUs, interfaces and disks (the last three led by the choice that stands
  for them all), sensors.
- What uses the machine, while someone looks: the busiest and the largest
  processes, each iii worker with the processes it started, each container.
- History for 1 minute, 15 minutes, 1 hour and 24 hours.
- One sample a second while something observes it; one every 10 seconds
  otherwise.
- Under 8 MB of RSS, under 0.2 % of one core at 1 Hz, under 5 MB of binary,
  for the base sample.
- A System page in the app and its widgets, each offered only on a machine
  that has what it shows.

Non-goals:

- Scanning processes, workers or containers in the base sample. A scan is
  the expensive part of every monitor: the process table, the workers'
  trees and the containers' cgroups are read only while their own
  observable function is observed (each with its own observer count), every
  3 seconds, and never otherwise.
- Subprocesses of any kind (`nvidia-smi`, `sensors`, `iostat`, `smartctl`,
  `ps`, the `docker` CLI).
- Privileges. Where the kernel keeps a figure for root (RAPL's energy
  counter since CVE-2020-8694, the NVMe health log), the worker run as a
  person goes without it and says so (`power.cpu` absent, `ssd[].error:
  "permission"`); no setuid helper, no capability asked for. On macOS a
  person's worker lists that person's processes.
- Fans and power on macOS (the SMC and IOReport are private), NVIDIA fans
  (NVML gives a percentage, not RPM), Intel GPU busy (it needs the perf PMU).
- Kubernetes pods, and containers on macOS (they run in a Linux VM).
- Alerts and thresholds that act on their own. The page draws a threshold
  line; acting on it is a later question.
- Windows (no `/proc`; `windows_exception` in the deploy catalogue).
- Other machines of the mesh (README W7).

## Functions

| Function | Request | Response |
|---|---|---|
| `system::snapshot` | `{}` | everything now, plus what does not change (below) |
| `system::history` | `{series: string[], window: "1m" \| "15m" \| "1h" \| "24h"}` | `{window, step_s, end_at, series: {<key>: (number \| null)[]}}` |
| `system::on-sample` | observable | each sample: `{at, values: {<key>: number}, volumes, interval_ms}` |
| `system::volumes` | `{}` | `{options: [{value, label, detail}]}` (the `param.from` contract) |
| `system::gpus` | `{}` | `{options: [{value, label, detail?}]}`: first `{value: "", label: "Automatic", detail: "the GPU with the most memory"}` (the `gpu` series), then each GPU, detail its own memory (`16 GB`) or `Shared memory` |
| `system::interfaces` | `{}` | as above: first `{value: "", label: "All interfaces"}` (`net.rx`), then each, detail `Wi-Fi`, `Ethernet · 1 Gb/s` (Linux `speed`, macOS the driver's baud rate), `Thunderbolt`, `USB` |
| `system::disks` | `{}` | as above: first `{value: "", label: "All disks"}` (`disk.read`), then each, detail `<model> · <size>` |
| `system::sensors` | `{}` | as above: the `temp:<id>` sensors, detail `limit 89 °C` when the sensor has one |
| `system::on-processes` | observable, private | every 3 s while observed: `{at, processes: [{pid, name, cpu, mem}]}` |
| `system::on-workers` | observable, private | every 3 s while observed: `{at, workers: [{name, kind, pids, cpu, mem}]}` |
| `system::on-containers` | observable, private | every 3 s while observed: `{at, containers: [{id, name, cpu, mem}], unsupported?}` |
| `system::native-ui` | (the crate's) | the System page and the widgets |

`system::snapshot`:

```json
{
  "at": 1764400000000,
  "host": { "name": "workstation", "os": "Ubuntu 26.04", "kernel": "7.0.0-43-generic",
            "arch": "x86_64", "uptime_s": 381200 },
  "cpu": { "model": "AMD Ryzen 7 9800X3D 8-Core Processor", "threads": 16, "usage": 24.1,
           "cores": [4.0, 31.2, …], "mhz": 4900, "load": [0.28, 2.08, 4.02] },
  "memory": { "total": 67108864000, "used": 28991029248, "available": 38117834752,
              "swap_total": 8589934592, "swap_used": 0 },
  "temps": [ { "id": "cpu", "label": "CPU (Tctl)", "c": 61.5, "max": null },
             { "id": "nvme0", "label": "NVMe (Composite)", "c": 44.9, "max": 88.8 },
             { "id": "gpu:card1", "label": "GPU 1 (edge)", "c": 37.0, "max": 110.0 },
             { "id": "gpu:card1.junction", "label": "GPU 1 (junction)", "c": 39.0, "max": 110.0 } ],
  "fans": [ { "id": "gpu:card1", "label": "GPU fan", "rpm": 0 } ],
  "power": [ { "id": "gpu:card1", "label": "AMD Radeon …", "w": 12.0 },
             { "id": "cpu", "label": "CPU package", "w": 41.3 } ],
  "pressure": { "cpu": 0.2, "mem": 3.0, "io": 43.5 },
  "battery": { "pct": 76, "state": "discharging", "time_s": 14400, "health_pct": 87.7,
               "cycles": 211 },
  "ssd": [ { "id": "nvme0", "model": "Corsair MP700 PRO", "error": "permission", "c": 46.8 } ],
  "gpus": [ { "id": "card1", "name": "AMD Radeon …", "busy": 1, "vram_used": 2384576512,
              "vram_total": 17095983104, "c": 52.0 } ],
  "disks": [ { "id": "nvme0n1", "read_bps": 0, "write_bps": 81920, "busy": 0.4 } ],
  "volumes": [ { "mount": "/", "fs": "ext4", "total": 1967317549056, "used": 1203982336000 } ],
  "net": [ { "id": "enp8s0", "rx_bps": 12400, "tx_bps": 3100 } ]
}
```

Series keys (what `history` and `on-sample` carry):

| Key | Unit | What |
|---|---|---|
| `cpu` | % | all cores busy; `cpu:<n>` for each logical CPU |
| `ram`, `swap` | % | used of total |
| `load` | — | 1-minute load average |
| `temp` | °C | the CPU sensor (see Readers); `temp:<id>` for every id of the snapshot's `temps` (`temp:cpu` repeats `temp`) |
| `fan:<id>` | RPM | each fan that reports its speed |
| `gpu`, `vram` | % | the first GPU; `gpu:<id>`, `vram:<id>` for each |
| `power.gpu` | W | every GPU that reports its power, together; `power.gpu:<id>` for each |
| `power.cpu` | W | the CPU package (RAPL) |
| `psi.cpu`, `psi.mem`, `psi.io` | % | time some task stalled (PSI `some`), over the time between two samples |
| `battery` | % | charge |
| `disk.read`, `disk.write` | B/s | all physical disks; `disk.read:<id>` for each |
| `space` | % | `/`; `space:<mount>` for each volume |
| `net.rx`, `net.tx` | B/s | all physical interfaces; `net.rx:<id>` for each |

Rates are computed from consecutive counters over the time actually
elapsed, so a late tick does not make a spike. A series the machine lacks
(no battery, no fan, no readable RAPL counter) is absent, not zero.

The temperatures other than the CPU's, the fans and the battery are read
every 4.5 seconds and repeat their last value in between (observed or
not): each sits behind a slow bus (the board's embedded controller, SMBus
for memory modules, the GPU's firmware, the NVMe drive itself) and costs
0.1 to 0.8 ms of CPU a read, while the CPU's own sensor costs 8 µs.

The empty value of a picker (`""`) is the choice of them all: the series
without a colon (`gpu`, `net.rx`, `disk.read`).

## Sampling and observers

- The worker counts observers of `system::on-sample` with the SDK's hooks
  (`on_observer_added_for` / `on_observer_removed_for`, iii-sdk 0.27
  `hooks.rs:964,990`), set before the function is registered. No polling of
  `is_observed`.
- One loop: with a count above zero it samples every second; at zero, every
  10 seconds. A new observer wakes the loop and gets the current sample at
  once, sent to that observer only (the tmux pattern,
  `tmux/src/events.rs:174-187`).
- Publishing is a Void call to the worker's own function:
  `CallRequest { action: Some(CallAction::Void), ..CallRequest::new(ID, sample) }`
  (as `cron/src/on_tick.rs:183-186`; `CallRequest` has no `.action()` in
  0.27). Skipped unless the connection is up, so samples do not pile up in
  the SDK's buffer while the engine is away (`cron/src/on_tick.rs:164-173`).
- Device lists (disks, interfaces, volumes, sensors, GPUs) are rediscovered
  every 60 seconds and on a snapshot, not on every sample.

## History

Fixed rings per series, `f32`, `NaN` for a gap:

| Tier | Step | Points | Covers | Filled |
|---|---|---|---|---|
| 1 | 1 s | 120 | 2 min | only while observed |
| 2 | 10 s | 90 | 15 min | always (the mean of the tier-1 points, or the 10 s sample) |
| 3 | 1 min | 60 | 1 h | the mean of 6 tier-2 points |
| 4 | 15 min | 96 | 24 h | the mean of 15 tier-3 points |

`window` maps to a tier: `1m` → tier 1 (the last 60), `15m` → 2, `1h` → 3,
`24h` → 4. A 1-minute history asked right after the first observer arrives
is mostly gaps; the widget draws what exists and fills as it goes.

366 points × 4 bytes is about 1.5 KB per series. This workstation has 62
series (16 cores, 13 sensors, two GPUs with their power, a fan, three
stall figures, two disks, two interfaces, two volumes), about 91 KB in
all; the Mac mini 56 (18 cores, four sensor groups, `psi.mem`, eight
interfaces), about 82 KB. History lives in memory only; a restart starts
empty.

## Readers (Linux)

Each source file is opened once and re-read from offset 0 into a reusable
buffer, parsed over byte slices: no allocation per sample.

| Metric | Source | Notes |
|---|---|---|
| CPU | `/proc/stat` (the `cpu` line, and `cpu<n>` for each core from the same read) | busy = user + nice + system + irq + softirq + steal; iowait is idle. The parser of `sandbox-libkrun/crates/iii-loadtest/src/sample.rs:75-100` already does this. A core that goes offline is skipped until the next discovery. |
| Frequency | `/sys/devices/system/cpu/cpu*/cpufreq/scaling_cur_freq` | the highest core; snapshot only. |
| Memory | `/proc/meminfo` | `MemTotal`, `MemAvailable`, `SwapTotal`, `SwapFree`; used = total − available. |
| Load | `/proc/loadavg` | |
| Temperature | `/sys/class/hwmon/*` | CPU: `k10temp` `Tctl`, `coretemp` `Package id 0`, `cpu_thermal` (ARM), else a `thermal_zone` of type `x86_pkg_temp`. Others go in the snapshot's `temps`: `nvme` `Composite`, `amdgpu` `edge`/`junction`/`mem`, `spd5118` (memory), the board. This workstation: `k10temp`, `nvme`, `asusec`, two `spd5118`, two `amdgpu`. |
| A GPU's sensors | the chips under `/sys/class/drm/card<n>/device/hwmon/` | named after the card: the first input (amdgpu's `edge`, which `gpus[].c` reads too) is `gpu:card<n>`, the others `gpu:card<n>.junction`, `gpu:card<n>.mem`; the card's fan `gpu:card<n>`. NVIDIA GPUs join the sensors from NVML as `gpu:nvidia<n>` (read with the slow sensors). |
| Sensors' limits | `temp<n>_crit`, else `temp<n>_max` | 0 to 150 °C; k10temp has neither. Labels number a chip only among the chips of its kind that have inputs (`Memory 1`, `Memory 2`; the board's empty `asus` chip does not make its `asusec` "Board 2"); ids number it among all of them, so they stay put. |
| Fans | `/sys/class/hwmon/*/fan<n>_input` | RPM; 65535 is no reading. A board's Super-I/O chip (`nct*`, `it8*`, `f71*`, `w83*`, `asusec`, `gigabyte*`) lists every header, so its fans at 0 RPM are dropped at discovery; a GPU's or a laptop's at 0 stay (a fan that stopped). NVML gives a fan's % only, not RPM: no NVIDIA fans. |
| GPU, AMD | `/sys/class/drm/card*/device/` | `gpu_busy_percent`, `mem_info_vram_used`, `mem_info_vram_total`, the card's hwmon for its temperature and power (`power1_average`, else `power1_input`, µW; 0 W while the card is in runtime suspend, without waking it). This workstation: `card1` (16 GB, `power1_average`) and `card2` (2 GB iGPU, `power1_input`). The busy figure makes the driver fetch the firmware's metrics (0.73 ms for `card1`, 0.13 ms for `card2`), kept for about a millisecond: the GPUs are read before the sensors, and a slow round reads the GPUs' temperatures and fans first, so they answer from that copy (3 µs each) instead of fetching it again (0.64 ms). |
| GPU, NVIDIA | NVML, `libnvidia-ml.so.1` through `dlopen`, only if present | utilisation, memory, temperature, power (`nvmlDeviceGetPowerUsage`, mW). Never `nvidia-smi`. |
| CPU power | `/sys/class/powercap/intel-rapl:0/energy_uj` (`name` starts with `package`) | µJ, wrapping at `max_energy_range_uj`; watts over the time between two samples. AMD Zen exposes it under the same name. Root-only on most distributions since CVE-2020-8694 (this workstation): then no `power.cpu`. |
| Pressure | `/proc/pressure/{cpu,memory,io}` | the `some … total=` µs count; % = Δ total / (elapsed × 10⁶) × 100, not the kernel's `avg10`. Absent without PSI (kernels before 4.20, or `psi=0`). |
| Battery | `/sys/class/power_supply/*` of `type` `Battery`, `scope` not `Device` (a mouse's) | `capacity` each slow tick; the snapshot adds `status`, `time_to_{empty,full}_now` or energy (or charge) over power (or current), health = full / design, `cycle_count`. |
| NVMe health | `NVME_IOCTL_ADMIN_CMD` Get Log Page `0x02` on `/dev/nvme<N>`; `/sys/class/nvme/nvme<N>/model` and its hwmon | percent used, data units written (× 512 000 bytes), media errors, power-on hours. Needs `CAP_SYS_ADMIN`: `EACCES`/`EPERM` → `error: "permission"` with the model and temperature, which anyone can read. Read at most once an hour, on a snapshot. |
| GPU, Intel | — | i915 has no busy figure in sysfs (it needs the perf PMU); left out of v1. |
| Disk I/O | `/proc/diskstats` | sectors read and written (× 512) and io_ticks for busy; whole physical disks only (`/sys/block/<dev>/device` exists), so no partitions, `loop`, `ram`, `zram`. |
| Space | `statvfs` on `/proc/self/mountinfo` | real filesystems only (`ext4`, `xfs`, `btrfs`, `zfs`, `f2fs`, `bcachefs`, `vfat`, `exfat`, `ntfs3`), one per device; no `tmpfs`, `overlay`, `squashfs` or snaps. `libc::statvfs` as in `ide/src/turn_snapshot.rs:714-733`. |
| Network | `/proc/net/dev` | physical interfaces only (`/sys/class/net/<if>/device` exists). This workstation has over 100 `veth*` and `br-*` interfaces from Docker plus `docker0` and `tailscale0`: they are listed in the snapshot as virtual and left out of `net`. |

Inside a container or a libkrun microVM, `/proc` describes that sandbox (and
libkrun rewrites `/proc/meminfo`). The worker reports what it reads and says
so in `host` (`"virtual": "container" | "vm"` when it can tell).

## macOS

- `sysinfo` 0.38 is already in every worker's dependency graph through
  `iii-helpers` 0.27 (`cron/Cargo.lock`). On macOS it covers CPU, memory,
  disks, networks and temperatures (Apple Silicon included) without a
  subprocess. Its refresh cost is measured before it is adopted. (Measured:
  the worker keeps it for CPU, memory and temperatures, and reads disk
  counters from IOKit's `IOBlockStorageDriver` and interface counters with
  one `NET_RT_IFLIST2` sysctl; see Measurements.)
- Load through `getloadavg`; the GPU through IOKit's `IOAccelerator`
  `PerformanceStatistics` ("Device Utilization %", and the in-use memory).
- Each core from the same `host_processor_info` that sysinfo reads for the
  total. Temperatures by group (the CPU's clusters or the power manager's
  die sensors, `pmu-tdev`, `pmu-tcal`, the SSD's NAND, the GPU's when the
  SoC names them, as `gpu:gpu0`): the mean of four of the CPU's sensors and
  of two of each other group's, the same sensors for the series and the
  snapshot; no limits (`max` is null). The Mac mini (M5 Pro) has no GPU
  group.
- `psi.mem` from `kern.memorystatus_vm_pressure_level`, the level Activity
  Monitor colours its memory pressure graph by: normal (1) is 0 %, warning
  (2) 50 %, critical (4) 100 %. A level, not a stall time; macOS gives no
  CPU or I/O stall figure.
- The battery from IOKit's `AppleSmartBattery` (`BatteryInstalled`, which
  desktops have as false): `CurrentCapacity` over `MaxCapacity`, `IsCharging`,
  `FullyCharged`, `ExternalConnected`, `AvgTimeToFull`/`AvgTimeToEmpty`,
  `AppleRawMaxCapacity` over `DesignCapacity`, `CycleCount`.
- NVMe health from the `NVMeSMARTLib` plug-in of each block storage device
  that says `NVMe SMART Capable` (`IOCreatePlugInInterfaceForService`, then
  `SMARTReadData`): the same log page as Linux, without privileges. The
  plug-in is loaded the first time a snapshot asks.
- No fans (the SMC's are private), no power (IOReport is private), no
  containers (they run in a Linux VM).
- The interfaces' detail walks up the registry from the `IONetworkInterface`
  to its driver (`…WLAN…`/`…80211…`: Wi-Fi; `…Thunderbolt…`; `…USBDeviceNCM…`:
  USB) and reads `ifi_baudrate` from the same `NET_RT_IFLIST2` answer.
- Tested on the Mac mini (Apple Silicon, macOS 27).
- The readers sit behind `cfg(target_os)`; the rings, the functions and the
  page are shared.

## Processes, workers and containers

Three observable functions, each with its own observer count from the same
SDK hooks as `system::on-sample`, scanned by one loop that sleeps while no
one observes any of them. The loop scans every 3 seconds what the observed
ones need; a new observer gets its first event, sent to it alone, as soon
as two scans a second apart measured something. When a stream loses its
last observer, its state is dropped (the process table, the roster, the
cgroups' previous counts).

- `system::on-processes`: Linux reads `/proc/<pid>/stat` of every process,
  each opened relative to `/proc` (`openat`) into one buffer: the parent,
  start time, utime + stime and the resident set, all from that one file
  (`statm` is not needed). The name is `comm`; for a row reported whose
  `comm` fills the kernel's 15 bytes, the base name of `argv[0]` from
  `cmdline` when it starts with it (`qemu-system-x86_64`). macOS lists the
  pids with `proc_listpids(PROC_UID_ONLY, <uid>)` and reads each with one
  `proc_pidinfo(PROC_PIDTASKALLINFO)`: the kernel answers that only for the
  caller's own processes (all of them to root), so a worker run as a person
  shows that person's processes. Its name is `pbi_name` (32 bytes), and the
  executable's file name when that is full. CPU is % of one core over the
  time between two scans (a pid seen with another start time starts
  again); the rows are the union of the 10 busiest and the 10 largest,
  sorted by CPU.
- `system::on-workers`: the engine's roster (`engine::workers::list` on
  every scan, then `engine::workers::info` once per new worker id for its
  pid; each call with a 2 s timeout), the
  workers running here (a pid in the table that started before the worker
  connected, plus 2 s), without the engine's own runtime entries and
  isolated (VM) workers, whose pid is not on this machine. Each row counts
  its worker's process and every descendant that is not itself a worker
  (each process for its nearest root); workers sharing a process are one
  row, names joined. The engine is a row too (`kind: "engine"`) when its
  run marker (`~/.iii/run/engine-<pid>-<port>.json`, the port of the
  worker's own URL) names a live process, looked up once a minute. No RBAC
  permission is needed on a plain engine; behind an RBAC proxy the worker
  needs `engine::workers::list` and `engine::workers::info`.
- `system::on-containers`: cgroup v2 (`/sys/fs/cgroup/cgroup.controllers`)
  and a container runtime (Docker's or Podman's socket or program, LXC,
  Incus, or `machine.slice`).
  Docker (`system.slice/docker-<id>.scope`, or `docker/<id>` with the
  cgroupfs driver), Podman (`machine.slice/libpod-<id>.scope`, and rootless
  under each `user@<uid>.service/user.slice`), systemd-nspawn and libvirt
  machines (`machine.slice/machine-<name>.scope`), LXC (`lxc.payload.<name>`).
  CPU from `cpu.stat`'s `usage_usec` over the time between scans, memory
  `memory.current`. Docker's names from `GET /containers/json` on
  `/var/run/docker.sock` (HTTP/1.0 over the socket, a 750 ms timeout),
  asked every 30 s, or after 5 s when an unnamed container appeared; else
  the 12-digit id. Kubernetes pods are left out. iii's sandboxes are libkrun
  microVMs, processes of the `sandbox-libkrun` worker rather than cgroups:
  they show in that worker's tree. Without cgroup v2 or a runtime, and on
  macOS, the event is `{at, containers: [], unsupported: true}`.

## The widgets each machine shows

The native app's widget declarations are filtered at start-up by what the
first discovery found: `battery` without a battery, `fans` without a fan,
`power` without any power figure, `gpu` without a GPU, `containers` without
cgroup v2 or a container runtime, `pressure` without any stall figure,
`ssd` without an NVMe drive. Any other id is kept, ids not known yet
included. The filter is `native_ui::available_widgets(json, &Hardware)`,
applied to `native.widgets.json` before `NativeUi::widgets` in
`native_ui_for`; `Hardware::of(devices, containers_supported)` is computed
in `boot.rs` after the first discovery.

## Configuration

A YAML seed passed with `--config` (the engine's `config:` block for the
worker), as tmux does (`tmux/src/main.rs:44-55`). No `configuration` worker
in v1.

```yaml
observed_interval_ms: 1000
idle_interval_ms: 10000
net:     { include: [], exclude: [] }   # globs over interface names
disks:   { include: [], exclude: [] }
volumes: { exclude: [] }                # mount points
```

## The page and the widgets

- The System page (catalogue 3): the host, uptime and OS; a CPU `Chart`
  with the GPU as a second line and the 85 % threshold; `Stat` tiles with
  sparklines for memory, temperature, GPU, disk and network; volumes with a
  `Meter`; a window picker (1 min, 15 min, 1 h, 24 h).
- The Home widgets (catalogue 4, `native-ui/src/*.tsx`): 17 in one app,
  declared in the descriptor's `widgets` so the app lists them without
  running the bundle (`limits.maxWidgetsPerApp` is 24). The worker leaves
  out a widget whose hardware the machine lacks (battery, fans, power, GPU,
  containers, pressure); each view still says what is missing when the
  data is not there, with an icon, a title and the reason sized for an S or
  M cell (an `EmptyState` alone fills one).
- What they share: they observe only while `env.visible`; they read
  `system::history` once when they start following and then follow
  `system::on-sample`; a failed read is tried again on the first sample
  after it and then every fifth (every 15 s for those that read without
  following); `open` is the System page; Stats draw their history as an
  area behind the value (`chart: backdrop`) with smooth curves; testTags
  are `<id>-…`.

| Widget | Sizes | Parameters | Data |
|---|---|---|---|
| `machine` Machine | S M L XL | Metrics (ordered; S 1, M 2, L 6, XL 8 of CPU, memory, temperature, GPU, GPU memory, disk, network, space, load, swap), History (1 min, 15 min, 1 h, 24 h), Volume (`system::volumes`, with Space), GPU (`system::gpus`, with GPU), Chart (behind, under, none), Layout (L and XL: auto, chart, grid, highlight, gauges, overlay, list) | The chosen metrics' series and `cpu`, at every size; the snapshot for the gauges' temperature limit |
| `gpu` GPU | S M L | GPU (`system::gpus`; Automatic, `""`, = the one with the most memory) | The snapshot every 10 s (name, memory, temperature); `gpu:<id>`, `vram:<id>`, `temp:gpu:<id>`, and `power.gpu:<id>` for one GPU of several or `power.gpu` for the only one |
| `temps` Temperatures | M L XL | none | The snapshot every minute (sensors and limits); `temp:<id>` at L and XL |
| `traffic` Traffic | M L XL | Source (network, disk), Interface (`system::interfaces`, with network; All interfaces is `""`), Disk (`system::disks`, with disk; All disks is `""`) | `net.rx` and `net.tx`, or `disk.read` and `disk.write`, with `:<device>` for one device |
| `volumes` Volumes | M L | none | The snapshot every 5 min; `space:<mount>` from the samples |
| `health` Health | S M | none | The snapshot every 5 min; `cpu`, `ram`, every `temp:<id>` and `space:<mount>` |
| `processes` Processes | M L XL | Sort (CPU, memory) | `system::on-processes` |
| `workers` iii workers | M L XL | none | `system::on-workers` |
| `load` Load | S M | none | `load`; the snapshot every minute (the 5 and 15 minute loads, threads) |
| `host` This machine | M L | none | The snapshot every hour, no samples (L adds the storage, the disks and the interfaces); the uptime counts on by the minute |
| `cores` Cores | M L XL | none | The snapshot (how many CPUs); `cpu:<n>` from the samples |
| `power` Power | S M L | none | The snapshot every minute (the sources); `power.gpu` (the sum of every GPU), `power.cpu`, `power.<id>` |
| `fans` Fans | M L | none | The snapshot every minute; `fan:<id>` at L |
| `pressure` Pressure | S M L | none | `psi.cpu`, `psi.mem`, `psi.io` |
| `battery` Battery | S M | none | `battery` over 1 h; the snapshot every 30 s (state, time left, health, cycles) |
| `ssd` SSD health | M L | none | The snapshot every 5 min, no samples |
| `containers` Containers | M L XL | none | `system::on-containers` |

- Machine: S one metric and M two, each a Stat with its series; L and XL
  follow Layout. Auto is grid at L (four, peak and its time under each)
  and chart at XL (a CPU and GPU chart with the 85 % line, axes, and the
  other metrics as numbers beside it; the legend carries CPU and GPU now).
  Highlight puts the first metric large, with its average, peak and time,
  and the minutes at or over 85 % for the CPU, over the others as numbers;
  gauges draws rings for what has a ceiling (L four, XL six; temperature
  against the sensor's own limit); overlay draws up to four percentages on
  one chart, with a tile per line at XL (now, in the line's hue, and the
  peak); list gives each metric a row with a sparkline (XL adds the
  average and the peak). At XL the chart layout's numbers carry their
  history behind them too. The frame turns `attention` while the CPU is at
  or above 85 %.
- GPU: S how busy; M and GPU memory; L and temperature and power, the
  subtitle the GPU's name. The temperature is the sensor `gpu:<id>`, else
  the snapshot's `gpus[].c`. `power.gpu` is the sum of every GPU, so it
  stands for the GPU only when the machine has one; otherwise the widget
  reads `power.gpu:<id>`.
- Temperatures: every sensor, the hottest against its limit first, M as
  bars and L and XL as sparklines with a badge (XL adds the limit), the
  rows sharing the height; teal, amber within 15 °C of the limit, rose
  within 5 °C (80 and 90 °C without one). Fans at L: a row per fan, its
  speed over 15 minutes across the row. Traffic mirrors in above the line
  and out below it on one scale, each side as tall as its own peak
  rounded up (1, 1.5, 2, 2.5, 3, 4, 5, 6, 8 × 10ⁿ) and at least 15 % of
  the other's, with the rates now in the legend; the chart takes the
  height the text leaves; L adds the peaks and what went through, XL the
  axes and the two sides as numbers.
- Health judges, in `src/rules.ts`: the CPU at or above 85 % for 5
  minutes (a warning, and only with its history); memory at 90 % for a
  minute (critical from 97 %); a volume 90 % full (critical from 98 %); a
  temperature within 5 °C of its limit for a minute (critical at it; 90
  and 100 °C without a limit). S shows the headline (All normal, 1
  warning, 1 critical · 2 warnings) and the first finding; M adds a dot per
  check.
- Processes, iii workers and Containers: a NAME / CPU / MEMORY table, M 3
  rows, L and XL as many as fit, XL with a PID, process-count or ID
  column. Load: S the minute load against the threads, M the three.
  Cores: a thin bar per logical CPU (10 dp at most), its length the load
  and its hue blue, amber from 60 %, rose from 85 %, read as a heat map:
  the columns that give the cells the most room without a half-empty last
  row, the rows sharing the height, and at L and XL, where they fit, each
  cell's number and load above its bar; past what fits, one bar chart. Pressure: S the
  resource waited on most, M the three, L the three side by side, each
  with its peak. Battery: S the charge with its state, M and health and
  cycles. SSD health: each NVMe drive's wear, data written, errors and
  hours on; a drive the worker may not read says it needs root or
  `CAP_SYS_ADMIN`.

## Layout

```
system/
  Cargo.toml  Cargo.lock  iii.worker.yaml  README.md  config.yaml  build.rs
  skills/SKILL.md
  src/main.rs  boot.rs  config.rs  functions.rs  native_ui.rs
  src/sampler.rs  ring.rs  series.rs  reading.rs  model.rs
  src/streams.rs  procs.rs  roster.rs
  src/linux/{mod,cpu,mem,load,hwmon,gpu_amd,nvml,disk,volumes,net}.rs
  src/linux/{pressure,power,battery,nvme,procs,cgroups,docker}.rs
  src/macos/{mod,iokit,net,battery,smart,procs}.rs
  native-ui/{package.json,build.mjs,src/app.tsx,src/machine.tsx,test/}
  tests/fixtures/linux/…   tests/common/engine.rs   tests/e2e_*.rs
```

- From `cron/`: its own `[workspace]`, edition 2024, `iii-sdk = "=0.27.0"`,
  the clap CLI (`--config`, `--url` from `III_URL`, `--manifest`), the boot
  that watches for `WORKER_NAMESPACE_CONFLICT`, and the e2e harness. Not its
  `ui/` or `iii-console-ui`.
- Release profile for size: `opt-level = "s"`, `lto = "fat"`,
  `codegen-units = 1`, `strip = true` (as `memory/Cargo.toml:49-60`, which
  went from 14.3 to 6.3 MiB).
- `.deploy/workers.yaml`: a `rust-binary` entry with the Linux and macOS
  targets and a `windows_exception` (as tmux, `:2283-2292`); `publish: true`.
  The root `README.md` modules table and `iii-permissions.yaml` if agents
  should not call it. The checklist is `docs/sops/new-worker.md`
  (`docs/sops/binary-worker.md` is out of date: edition 2021 and a
  `validation:` block the deploy compiler now refuses).

## Validation

- Parsers, on fixtures captured from this workstation (AMD, two GPUs,
  Docker), a laptop with `coretemp` and an Intel GPU, an ARM board, and a
  container: values, missing files, a counter that wraps, an interface that
  comes and goes. The workstation's carry its real PSI files, sensors'
  limits, the GPU's fan and power files, the NVMe controller and a root-only
  RAPL counter, plus crafted processes (an engine, two workers, a zombie, a
  name the kernel cut) and cgroups (a Docker scope, a VM); the laptop's a
  battery (and a mouse's), a ThinkPad fan, a readable RAPL counter; a board
  chip's unplugged fan header is added in a test. The NVMe log page is
  refused (`permission`) and read (health) through an injected reader.
- Each GPU's sensors and fan named after its card; `power.gpu` the sum of
  both cards; the listers' choice of all first (and none on a machine with
  no disk or interface).
- The process, worker and container scans on those fixtures (two scans a
  second apart); containers unsupported without cgroup v2, and with cgroup
  v2 but no runtime; the widget filter on each machine, over the 17 widget
  ids.
- Rings: roll-ups between tiers, gaps while unobserved, each window's slice.
- Observers (e2e against an engine, `tests/common/engine.rs`): no observer →
  a sample every 10 s; one observer → every second, the first at once; the
  observer leaves → back to 10 s. The three scanned streams each deliver a
  first event to a new observer (the test's own process is a worker row);
  the four listers name what the snapshot reports, the GPUs, interfaces and
  disks after their choice of all.
- Cost, a 10-minute run on this workstation with one observer at 1 Hz: RSS
  from `/proc/<pid>/status`, CPU from `/proc/<pid>/stat` (utime + stime over
  wall time), the stripped binary's size. The numbers go on this page and in
  the pull request; the targets are 8 MB, 0.2 % of one core and 5 MB.
- The page and the widget in the native-ui test host (every size, every
  parameter), and in the app once milestone 2 lands.

## Measurements

Release binary (`opt-level = "s"`, fat LTO, one codegen unit, stripped),
one observer of `system::on-sample` at 1 Hz (`examples/observe.rs`), a
scratch engine (0.26.0) on its own port. CPU is utime + stime over wall
time; RSS is `VmRSS` on Linux and `ps -o rss` on macOS.

**Linux**, this workstation (Ryzen 7 9800X3D, 16 threads, Ubuntu 26.04.1,
kernel 7.0.0-43; two GPUs, two disks, 111 interfaces of which two physical,
two volumes; 26 series), 2026-11-29:

| | Result | Target |
|---|---|---|
| Binary | 4,810,088 bytes (4.6 MiB) | 5 MB |
| CPU, 10 min observed (600 samples delivered) | 0.198 % of one core | 0.2 % |
| CPU, idle (a sample every 10 s) | 0.033 % | |
| RSS, observed | 8.1 MiB at the start, 8.5 MiB at the end | 8 MB |

The RSS is mostly code: 2.1 MB is anonymous (heap and stacks); the rest is
clean file-backed pages, the binary's 3.9 MB and libc's 1.8 MB. The SDK's
OpenTelemetry, on by default as in every worker, accounts for 0.05 % and
1.4 MB: with `OTEL_ENABLED=false` the same run is 0.150 % and 7.1 MiB. The
sampler alone (`--soak 60`, no engine) uses 0.06 s of CPU a minute,
start-up and discovery included. Per sample the costliest read is
`/proc/net/dev` (95 µs with 111 interfaces), then `/proc/diskstats` (14 µs)
and `/proc/stat` (10 µs); each other file is 0.3 to 2 µs.

**macOS**, a Mac mini (Apple M5 Pro, 18 cores, 64 GB, macOS 27.2.1; one
GPU, one disk, 28 interfaces of which eight physical `en*`, one volume; 33
series), 2026-11-29. The scratch engine is `iiii` 0.26.0, since the mini's
`iii` is 0.25.1. The mini runs other projects' engines and builds, so its
1-minute load went from 2 to 15 during the runs:

| | Result | Target |
|---|---|---|
| Binary | 4,270,880 bytes (4.1 MiB) | 5 MB |
| CPU, 150 s observed (151 samples delivered) | 0.166 % of one core | 0.2 % |
| CPU, idle (a sample every 10 s) | 0.050 % | |
| RSS (`ps`), observed | 11.9 MiB at the start, 12.3 MiB at the end | 8 MB |
| Physical footprint (`vmmap`), observed | 5.5 MiB | |

On macOS the RSS counts the pages of the system frameworks (CoreFoundation,
IOKit) the process maps from the shared cache; the physical footprint, what
Activity Monitor shows as its memory, is 5.5 MiB. With
`OTEL_ENABLED=false` the observed run is 0.106 %. The sampler alone
(`--soak 60`) uses 0.04 s of CPU a minute and 9 MiB of RSS. Two reads
dominated the first runs (0.41 %): every HID temperature sensor of the CPU
(14 on the M5, now four of them, spread over the die), and sysinfo's network
list, which calls `if_indextoname` (a `getifaddrs`, that is, a sysctl of the
whole interface list) once per interface. One `NET_RT_IFLIST2` sysctl per
sample now reads every interface's counters.

**With every reader** (each core, the sensors and their limits, fans,
power, pressure, the battery, NVMe health, the listers and the three
observed streams), 2026-11-29. The workstation now carries 62 series and
the Mac mini 56. Each run below was interleaved with the build before
these readers, against the same scratch engine, because the workstation
was busy with other builds (its CPU at 93 °C): the comparison, not the
absolute figure, is what the runs measure.

| Linux | Before | Now | Target |
|---|---|---|---|
| Binary | 4,810,088 bytes | 5,197,432 bytes (4.96 MiB) | 5 MB |
| CPU, observed (two 4-minute runs each) | 0.196–0.233 % | 0.208–0.221 % | 0.2 % |
| CPU, idle (30 to 60 s: too short to tell apart) | 0.033–0.067 % | 0.000–0.067 % | |
| CPU, the sampler alone (`--soak 90`, two runs) | 0.119 % | 0.131–0.135 % | |
| RSS, observed | 6.6–8.3 MiB | 8.3–9.2 MiB | 8 MB |
| Event | 1.4 KB | 2.7 KB | |

The new readers cost 0.014 % of one core in the sampler. Most of it is the
slow round, every 4.5 s: 0.5 ms, of which the board's embedded controller
(`asusec`, 0.18 ms) and the two memory modules' SMBus sensors (0.24 ms);
the GPUs' sensors cost 3 µs each since the round reads them right after the
busy figure (before, the card's `edge` fetched the firmware's metrics again,
0.64 ms, and the sampler alone used 0.145 %). Of the RSS, 2.5 MiB is
anonymous (2.2 MiB before; the heap grew 0.4 MiB with the series and the
larger event) and the rest file-backed pages of the binary (3.9 MB touched,
3.4 MB before) and libc. Under this load the two builds cannot be told
apart through the engine (before the slow round read the GPUs first, two
5-minute pairs gave 0.230 and 0.190 % before, 0.237 and 0.250 % now): the
base sample was already at 0.2 %, and stays there. The 8 MB RSS target is
not met (it was not before either, at the end of a run), and the binary
meets 5 MB in MiB only.

The observed streams, measured alone (`--soak --streams`): processes
0.61 % of one core (13 ms a scan of about 1,200 processes, 11 µs each,
every 3 s), containers 0.26 % (3.8 ms a scan, 125 Docker containers, names
asked of Docker every 30 s). Through the engine, one observer of
`system::on-processes` for 5 minutes: 0.433 % of one core in all (samples
included), RSS 8.7–9.3 MiB, 5.4 KB an event.

| macOS, the Mac mini | Before | Now | Target |
|---|---|---|---|
| Binary | 4,270,880 bytes | 4,553,008 bytes (4.3 MiB) | 5 MB |
| CPU, observed (same session) | 0.161 % | 0.170–0.173 % | 0.2 % |
| CPU, idle | 0.042 % | 0.042 % | |
| CPU, the sampler alone (`--soak 120`) | | 0.091 % | |
| RSS (`ps`), observed | 12.1–12.5 MiB | 12.5–12.9 MiB | 8 MB |
| Physical footprint, observed | 5.5 MiB | 5.8–6.3 MiB | |

`system::on-processes` observed on the mini: 0.226 % of one core in all,
with about 1,400 processes (the worker's user's); alone, a scan costs
4.5 ms.
