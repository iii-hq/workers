//! Disk I/O: `/proc/diskstats`. Sectors read and written (always 512
//! bytes in this file) and `io_ticks` (ms with I/O in flight) for busy.
//! Whole physical disks only (`/sys/block/<dev>/device` exists), so no
//! partitions, `loop`, `ram`, `zram` or device-mapper, unless
//! `disks.include` names them.

use super::{Root, fields, lines, parse_u64};
use crate::config::Select;
use crate::reading::DiskIo;

const SECTOR: u64 = 512;

/// The device name of a diskstats line (its third field).
fn name(line: &[u8]) -> Option<&[u8]> {
    fields(line).nth(2)
}

pub fn discover(root: &Root, diskstats: &[u8], select: &Select) -> Vec<String> {
    let mut disks = Vec::new();
    for line in lines(diskstats) {
        let Some(name) = name(line).and_then(|n| std::str::from_utf8(n).ok()) else {
            continue;
        };
        let physical = root.exists(&format!("sys/block/{name}/device"));
        if select.admits(name, physical) && !disks.iter().any(|d| d == name) {
            disks.push(name.to_string());
        }
    }
    disks
}

/// The counters of each of `disks` into `out`; a disk not in the file
/// (removed since discovery) reads as unknown.
pub fn read(diskstats: &[u8], disks: &[String], out: &mut [DiskIo]) {
    out.iter_mut().for_each(|d| *d = DiskIo::default());
    for line in lines(diskstats) {
        let mut f = fields(line);
        let (Some(_major), Some(_minor), Some(name)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let Some(i) = disks.iter().position(|d| d.as_bytes() == name) else {
            continue;
        };
        // reads merged sectors ms | writes merged sectors ms | in-flight io_ticks
        let mut v = [None; 10];
        for (slot, field) in v.iter_mut().zip(f) {
            *slot = parse_u64(field);
        }
        out[i] = DiskIo {
            read: v[2].map(|s| s * SECTOR),
            write: v[6].map(|s| s * SECTOR),
            busy_ms: v[9],
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATS: &[u8] = b" 259 0 nvme0n1 290076011 65826172 11847017250 47406254 528634737 1338285308 40365770194 974139954 0 49028966 1060119793 0 0 0 0\n 259 1 nvme0n1p1 2213 4928 36736 1061 3 0 10 0 0 65 1067\n";

    #[test]
    fn bytes_are_sectors_of_512_and_busy_is_io_ticks() {
        let mut out = [DiskIo::default(); 2];
        read(STATS, &["nvme0n1".into(), "sdb".into()], &mut out);
        assert_eq!(out[0].read, Some(11_847_017_250 * 512));
        assert_eq!(out[0].write, Some(40_365_770_194 * 512));
        assert_eq!(out[0].busy_ms, Some(49_028_966));
        assert_eq!(out[1], DiskIo::default(), "a disk gone since discovery");
    }
}
