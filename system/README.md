# system

The machine the engine runs on, as an iii worker: CPU, memory and swap, load,
temperatures, GPUs, disk I/O and space, and network. `system::snapshot`
answers everything now, `system::history` up to 24 hours of each figure, and
`system::on-sample` sends every sample to whoever observes it. The worker
samples every second while someone observes and every 10 seconds otherwise,
reads `/proc` and `/sys` on Linux and IOKit on macOS without starting any
process, and keeps its history in memory (a restart starts it empty). The iii
app shows it all on its System page, and on Home in the Machine widget: the
metrics you pick (one at S, two at M, four with sparklines at L, six beside a
CPU and GPU chart at XL), over the window you pick.

## Install

```bash
iii call compose::add worker=system
```

Linux (x86_64, arm64, armv7) and macOS. There is no Windows build. NVIDIA
GPUs are read through NVML when the driver is installed. AMD GPUs are read
from sysfs and Apple Silicon GPUs through IOKit. Intel GPUs are left out,
because the kernel gives no busy figure for them without perf.

## Quickstart

```rust
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let history = iii.call(CallRequest {
        function_id: "system::history".into(),
        payload: json!({ "series": ["cpu", "ram", "net.rx"], "window": "15m" }),
        action: None,
        timeout_ms: Some(5_000),
    }).await?;

    println!("{history:#}");
    Ok(())
}
```

```json
{ "window": "15m", "step_s": 10, "end_at": 1764400000000,
  "series": { "cpu": [12.4, 9.8, null, 31.0],
              "ram": [48.2, 48.3, null, 48.9],
              "net.rx": [1200, 980, null, 15400] } }
```

The windows are `1m` (60 points, one a second, filled only while someone
observes), `15m` (90 points of 10 s), `1h` (60 of a minute) and `24h` (96 of
15 minutes). The newest point is the slot in progress. A gap is `null`.
Leave `series` out to get every series.

| Key | Unit | What |
|---|---|---|
| `cpu` | % | all cores busy |
| `ram`, `swap` | % | used of total |
| `load` | | 1-minute load average |
| `temp` | °C | the CPU's sensor |
| `gpu`, `vram` | % | the GPU with the most memory; `gpu:<id>`, `vram:<id>` for each |
| `disk.read`, `disk.write` | B/s | all physical disks; `disk.read:<id>` for each |
| `space` | % | `/`; `space:<mount>` for each volume |
| `net.rx`, `net.tx` | B/s | all physical interfaces; `net.rx:<id>` for each |

`system::snapshot` (`{}`) answers the host (name, OS, kernel, uptime, and
`virtual: "container" | "vm"` when it can tell), the CPU (model, threads,
usage, clock, load), memory and swap in bytes, every temperature sensor,
each GPU, disk, volume and interface, and the names of the virtual
interfaces (Docker's bridges and veths, tunnels) it leaves out.
`system::volumes` answers the volumes as `{ options: [{ value, label,
detail }] }`, ready for a picker.

## Configuration

```yaml
observed_interval_ms: 1000              # one sample a second while system::on-sample is observed
idle_interval_ms: 10000                 # one every 10 seconds otherwise
net: { include: [], exclude: [] }       # globs over interface names; empty include = the physical ones
disks: { include: [], exclude: [] }     # globs over block devices; empty include = whole physical disks
volumes: { exclude: [] }                # globs over mount points to leave out
```

`include` admits virtual devices too (`include: ["eth*"]` inside a
container, where `eth0` has no device behind it). The devices are found again
every minute and on each snapshot.

## Event functions

| Function | Args | Called when | Event (what observers receive) |
|---|---|---|---|
| `system::on-sample` | none | Every sample: each second while it has an observer; a new observer first gets the latest sample, sent to it alone | `{ "at": 1764400000500, "values": { "cpu": 12.4, "ram": 48.2, "temp": 61.5, "disk.read": 0, … } }` |

```rust
let follow = iii.observe(Source::function("system::on-sample"), "my-worker::on-machine");
follow.ready().await?;
```

Observing is what makes the worker sample every second, so dispose of the
observer when nothing shows the figures anymore. Rates are computed over the
time that actually passed between two samples.
