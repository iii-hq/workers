# system: what the language lacks

1. **The space of a file system** (`statvfs`). Wanted: `File.space(f): { total: Int, free: Int, available: Int }? throws FileError`.
   ```iii
   resource Root = folder("/") read
   fn full(): Int? = Root.space().map(s => s.total - s.free)
   ```
   The mount points are known only while running (`/proc/self/mountinfo`), so it should also take a path that no resource names: it tells
   nothing of what is in the files. Meanwhile `space_of(mount)` in `src/reading.iii` says None, and all that hangs on it is written.
   This is the one that people will miss.
2. **NVML**, the library of NVIDIA's driver, opened while running. A native worker `nvidia-read` would do:
   `nvidia-read::gpus {} -> { gpus: [{ id: "nvidia0", name, vram_total, vram_used, busy, c, w }] }`. The place for it is `find_gpus` in
   `src/devices.iii`.
3. **A command to an NVMe drive** (`ioctl`, and root). `ssd_health` in `src/snapshot.iii` says `unsupported`.
4. **macOS**: IOKit, `host_statistics`, `sysctl`, `proc_pidinfo`. Nothing of it is written.
5. `--config <file>`, and a command line that answers without an engine.
