//! The host: name, OS, kernel, uptime, the CPU's model, and whether the
//! worker runs in a container or a VM (then `/proc` describes that).

use super::{Root, load};
use crate::reading::HostInfo;

pub fn read(root: &Root) -> HostInfo {
    HostInfo {
        name: root
            .text("proc/sys/kernel/hostname")
            .unwrap_or_else(|| "localhost".into()),
        os: os_name(root),
        kernel: root.text("proc/sys/kernel/osrelease").unwrap_or_default(),
        arch: std::env::consts::ARCH.to_string(),
        uptime_s: std::fs::read(root.path("proc/uptime"))
            .ok()
            .and_then(|b| load::parse_uptime(&b))
            .unwrap_or(0),
        virtualized: virtualized(root),
    }
}

/// `PRETTY_NAME` of os-release.
fn os_name(root: &Root) -> String {
    for rel in ["etc/os-release", "usr/lib/os-release"] {
        let Some(text) = root.text(rel) else {
            continue;
        };
        if let Some(name) = text
            .lines()
            .find_map(|l| l.strip_prefix("PRETTY_NAME="))
            .map(|v| v.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
            .filter(|v| !v.is_empty())
        {
            return name;
        }
    }
    "Linux".into()
}

/// `container` when a container runtime left its mark, `vm` when the CPU
/// says it runs under a hypervisor.
fn virtualized(root: &Root) -> Option<String> {
    if root.exists(".dockerenv") || root.exists("run/.containerenv") {
        return Some("container".into());
    }
    let cpuinfo = std::fs::read_to_string(root.path("proc/cpuinfo")).unwrap_or_default();
    let hypervisor = cpuinfo
        .lines()
        .filter(|l| l.starts_with("flags"))
        .any(|l| l.split_whitespace().any(|f| f == "hypervisor"));
    hypervisor.then(|| "vm".into())
}

/// The CPU's model: `model name` (x86), else `Hardware` or `Model` (ARM),
/// else the device tree's model.
pub fn cpu_model(root: &Root) -> String {
    let cpuinfo = std::fs::read_to_string(root.path("proc/cpuinfo")).unwrap_or_default();
    let field = |key: &str| {
        cpuinfo.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == key && !v.trim().is_empty()).then(|| v.trim().to_string())
        })
    };
    field("model name")
        .or_else(|| field("Hardware"))
        .or_else(|| field("Model"))
        .or_else(|| {
            root.text("sys/firmware/devicetree/base/model")
                .map(|m| m.trim_end_matches('\0').to_string())
        })
        .unwrap_or_else(|| "CPU".into())
}
