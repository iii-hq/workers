//! NVMe health on macOS: each block storage device that says `NVMe SMART
//! Capable` (the internal SSD of every Apple Silicon Mac, NVMe drives on
//! Thunderbolt) serves the `NVMeSMARTLib` plug-in, whose `SMARTReadData`
//! returns the standard SMART / Health Information log page, the one Linux
//! reads with an admin command. No privileges needed. The plug-in is loaded
//! into the process the first time (once an hour at most: the sampler
//! keeps the answer).

#![allow(non_snake_case, non_upper_case_globals)]

use std::ffi::c_void;

use super::iokit::{Io, Key, io_object_t};
use crate::reading::{SsdError, SsdHealth, SsdInfo, parse_smart_log};

type CFUUIDRef = *const c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CFUUIDBytes([u8; 16]);

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    #[allow(clippy::too_many_arguments)]
    fn CFUUIDGetConstantUUIDWithBytes(
        alloc: *const c_void,
        b0: u8,
        b1: u8,
        b2: u8,
        b3: u8,
        b4: u8,
        b5: u8,
        b6: u8,
        b7: u8,
        b8: u8,
        b9: u8,
        b10: u8,
        b11: u8,
        b12: u8,
        b13: u8,
        b14: u8,
        b15: u8,
    ) -> CFUUIDRef;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOCreatePlugInInterfaceForService(
        service: io_object_t,
        plugin_type: CFUUIDRef,
        interface_type: CFUUIDRef,
        interface: *mut *mut *mut PlugIn,
        score: *mut i32,
    ) -> i32;
    fn IODestroyPlugInInterface(interface: *mut *mut PlugIn) -> i32;
}

/// `IUNKNOWN_C_GUTS`, the head of every COM-style plug-in interface.
#[repr(C)]
struct PlugIn {
    _reserved: *mut c_void,
    query_interface:
        unsafe extern "C" fn(this: *mut c_void, iid: CFUUIDBytes, out: *mut *mut c_void) -> i32,
    add_ref: unsafe extern "C" fn(this: *mut c_void) -> u32,
    release: unsafe extern "C" fn(this: *mut c_void) -> u32,
}

/// `IONVMeSMARTInterface` (the layout smartmontools uses), up to the one
/// call made.
#[repr(C)]
struct SmartInterface {
    head: PlugIn,
    version: u16,
    revision: u16,
    smart_read_data: unsafe extern "C" fn(this: *mut c_void, log: *mut u8) -> i32,
}

fn uuid(b: [u8; 16]) -> CFUUIDRef {
    // SAFETY: returns a constant UUID object CoreFoundation keeps; it is
    // never released.
    unsafe {
        CFUUIDGetConstantUUIDWithBytes(
            std::ptr::null(),
            b[0],
            b[1],
            b[2],
            b[3],
            b[4],
            b[5],
            b[6],
            b[7],
            b[8],
            b[9],
            b[10],
            b[11],
            b[12],
            b[13],
            b[14],
            b[15],
        )
    }
}

/// `kIONVMeSMARTUserClientTypeID`: the key of the device's
/// `IOCFPlugInTypes`.
const SMART_USER_CLIENT: [u8; 16] = [
    0xAA, 0x0F, 0xA6, 0xF9, 0xC2, 0xD6, 0x45, 0x7F, 0xB1, 0x0B, 0x59, 0xA1, 0x32, 0x53, 0x29, 0x2F,
];
/// `kIONVMeSMARTInterfaceID`.
const SMART_INTERFACE: [u8; 16] = [
    0xCC, 0xD1, 0xDB, 0x19, 0xFD, 0x9A, 0x4D, 0xAF, 0xBF, 0x95, 0x12, 0x45, 0x4B, 0x23, 0x0A, 0xB6,
];
/// `kIOCFPlugInInterfaceID`.
const CF_PLUGIN_INTERFACE: [u8; 16] = [
    0xC2, 0x44, 0xE8, 0x58, 0x10, 0x9C, 0x11, 0xD4, 0x91, 0xD4, 0x00, 0x50, 0xE4, 0xC6, 0x42, 0x6F,
];

/// The SMART log page of one device, through its plug-in.
fn read_log(device: &Io) -> Option<[u8; 512]> {
    let mut plugin: *mut *mut PlugIn = std::ptr::null_mut();
    let mut score = 0i32;
    // SAFETY: the plug-in is created for a live service; the interface it
    // hands back is used through its own table, released, and the plug-in
    // destroyed, on every path.
    unsafe {
        let rc = IOCreatePlugInInterfaceForService(
            device.raw(),
            uuid(SMART_USER_CLIENT),
            uuid(CF_PLUGIN_INTERFACE),
            &mut plugin,
            &mut score,
        );
        if rc != 0 || plugin.is_null() {
            return None;
        }
        let mut smart: *mut c_void = std::ptr::null_mut();
        let hr =
            ((**plugin).query_interface)(plugin.cast(), CFUUIDBytes(SMART_INTERFACE), &mut smart);
        let mut page = [0u8; 512];
        let mut ok = false;
        if hr == 0 && !smart.is_null() {
            let table = *(smart as *mut *mut SmartInterface);
            ok = ((*table).smart_read_data)(smart, page.as_mut_ptr()) == 0;
            ((*table).head.release)(smart);
        }
        IODestroyPlugInInterface(plugin);
        ok.then_some(page)
    }
}

/// Whether any drive serves its NVMe health log.
pub fn any() -> bool {
    let capable = Key::new("NVMe SMART Capable");
    Io::services(c"IOBlockStorageDevice").iter().any(|device| {
        device
            .property(&capable)
            .and_then(|v| v.value().bool())
            .unwrap_or(false)
    })
}

/// Each NVMe drive's health, by its whole disk's name (`disk0`).
pub fn read_all() -> Vec<SsdInfo> {
    let capable = Key::new("NVMe SMART Capable");
    let characteristics = Key::new("Device Characteristics");
    let product = Key::new("Product Name");
    let bsd_name = Key::new("BSD Name");
    let mut out = Vec::new();
    for device in Io::services(c"IOBlockStorageDevice") {
        let smart = device
            .property(&capable)
            .and_then(|v| v.value().bool())
            .unwrap_or(false);
        if !smart {
            continue;
        }
        let Some(id) = device
            .search(&bsd_name, false)
            .and_then(|v| v.value().string())
        else {
            continue;
        };
        let model = device
            .property(&characteristics)
            .and_then(|d| d.get(&product).and_then(|v| v.string()))
            .map(|m| m.trim().to_string())
            .unwrap_or_else(|| "NVMe SSD".into());
        let (health, c) = match read_log(&device).as_ref().and_then(|p| parse_smart_log(p)) {
            Some((health, c)) => (Ok::<SsdHealth, SsdError>(health), c),
            None => (Err(SsdError::Unsupported), None),
        };
        out.push(SsdInfo {
            id,
            model,
            c,
            health,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}
