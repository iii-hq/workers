//! The CPU package's power: RAPL, `/sys/class/powercap/intel-rapl:0`
//! (`energy_uj`, a cumulative µJ count that wraps at
//! `max_energy_range_uj`), which AMD's Zen CPUs expose under the same name.
//! Since 2020 (CVE-2020-8694) the counter is readable by root only on most
//! distributions: then there is simply no `power.cpu`.

use super::{Buf, Root, Source, parse_u64};

/// Package 0's energy counter, when it can be read.
#[derive(Debug)]
pub struct Rapl {
    energy: Source,
    range: u64,
}

impl Rapl {
    pub fn open(root: &Root, buf: &mut Buf) -> Option<Self> {
        let dir = "sys/class/powercap/intel-rapl:0";
        let name = root.text(&format!("{dir}/name"))?;
        if !name.starts_with("package") {
            return None;
        }
        let energy = Source::open(&root.path(&format!("{dir}/energy_uj")));
        energy.read(buf).and_then(parse_u64)?;
        let range = root
            .text(&format!("{dir}/max_energy_range_uj"))
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        Some(Self { energy, range })
    }

    /// `(µJ so far, where the counter wraps)`.
    pub fn read(&self, buf: &mut Buf) -> Option<(u64, u64)> {
        Some((self.energy.read(buf).and_then(parse_u64)?, self.range))
    }
}
