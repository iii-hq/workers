//! NVIDIA GPUs through NVML, `libnvidia-ml.so.1` loaded with `dlopen` only
//! if it is there: utilisation, memory and temperature. Never
//! `nvidia-smi`. Without the library, without a driver or without a device
//! the machine simply has no NVIDIA GPU.

use std::ffi::{c_char, c_int, c_uint, c_ulonglong, c_void};

use libloading::{Library, Symbol};

use crate::reading::{GpuInfo, GpuNow};

/// The library a driver install puts on the loader's path.
pub const LIBRARY: &str = "libnvidia-ml.so.1";

type Return = c_int;
type Device = *mut c_void;
const SUCCESS: Return = 0;
const TEMPERATURE_GPU: c_int = 0;
const NAME_BUFFER: usize = 96;

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
#[derive(Default)]
struct MemoryInfo {
    total: c_ulonglong,
    free: c_ulonglong,
    used: c_ulonglong,
}

type InitFn = unsafe extern "C" fn() -> Return;
type CountFn = unsafe extern "C" fn(*mut c_uint) -> Return;
type HandleFn = unsafe extern "C" fn(c_uint, *mut Device) -> Return;
type NameFn = unsafe extern "C" fn(Device, *mut c_char, c_uint) -> Return;
type UtilFn = unsafe extern "C" fn(Device, *mut Utilization) -> Return;
type MemFn = unsafe extern "C" fn(Device, *mut MemoryInfo) -> Return;
type TempFn = unsafe extern "C" fn(Device, c_int, *mut c_uint) -> Return;

/// One NVIDIA device: its handle stays valid while NVML is initialised.
#[derive(Debug, Clone)]
pub struct NvDevice {
    pub id: String,
    pub name: String,
    pub vram_total: u64,
    handle: usize,
}

impl NvDevice {
    pub fn info(&self) -> GpuInfo {
        GpuInfo {
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }
}

pub struct Nvml {
    utilization: UtilFn,
    memory: MemFn,
    temperature: TempFn,
    devices: Vec<NvDevice>,
    // Last: the function pointers above live as long as the library.
    _lib: Library,
}

// SAFETY: NVML is thread-safe; the handles are opaque pointers it owns.
unsafe impl Send for Nvml {}
unsafe impl Sync for Nvml {}

impl Nvml {
    /// NVML from the loader's path, or `None`.
    pub fn load() -> Option<Self> {
        Self::load_from(LIBRARY)
    }

    /// NVML from `path`, initialised, with its devices; `None` when the
    /// library is missing or not NVML, or NVML finds no device.
    pub fn load_from(path: &str) -> Option<Self> {
        // SAFETY: loading a library runs its initialisers; NVML's are the
        // driver's own. Every symbol is checked before use.
        let lib = unsafe { Library::new(path) }.ok()?;
        unsafe {
            let init: Symbol<InitFn> = lib
                .get(b"nvmlInit_v2\0")
                .or_else(|_| lib.get(b"nvmlInit\0"))
                .ok()?;
            let count: Symbol<CountFn> = lib
                .get(b"nvmlDeviceGetCount_v2\0")
                .or_else(|_| lib.get(b"nvmlDeviceGetCount\0"))
                .ok()?;
            let handle: Symbol<HandleFn> = lib
                .get(b"nvmlDeviceGetHandleByIndex_v2\0")
                .or_else(|_| lib.get(b"nvmlDeviceGetHandleByIndex\0"))
                .ok()?;
            let name: Symbol<NameFn> = lib.get(b"nvmlDeviceGetName\0").ok()?;
            let utilization: UtilFn = *lib.get(b"nvmlDeviceGetUtilizationRates\0").ok()?;
            let memory: MemFn = *lib.get(b"nvmlDeviceGetMemoryInfo\0").ok()?;
            let temperature: TempFn = *lib.get(b"nvmlDeviceGetTemperature\0").ok()?;
            let shutdown: Option<Symbol<InitFn>> = lib.get(b"nvmlShutdown\0").ok();
            if init() != SUCCESS {
                return None;
            }
            let give_up = || {
                if let Some(shutdown) = &shutdown {
                    shutdown();
                }
            };
            let mut n: c_uint = 0;
            if count(&mut n) != SUCCESS || n == 0 {
                give_up();
                return None;
            }
            let mut devices = Vec::new();
            for i in 0..n {
                let mut device: Device = std::ptr::null_mut();
                if handle(i, &mut device) != SUCCESS || device.is_null() {
                    continue;
                }
                let mut raw = [0 as c_char; NAME_BUFFER];
                let name = if name(device, raw.as_mut_ptr(), NAME_BUFFER as c_uint) == SUCCESS {
                    std::ffi::CStr::from_ptr(raw.as_ptr())
                        .to_string_lossy()
                        .into_owned()
                } else {
                    "NVIDIA GPU".to_string()
                };
                let mut mem = MemoryInfo::default();
                let vram_total = if memory(device, &mut mem) == SUCCESS {
                    mem.total
                } else {
                    0
                };
                devices.push(NvDevice {
                    id: format!("nvidia{i}"),
                    name,
                    vram_total,
                    handle: device as usize,
                });
            }
            if devices.is_empty() {
                give_up();
                return None;
            }
            Some(Nvml {
                utilization,
                memory,
                temperature,
                devices,
                _lib: lib,
            })
        }
    }

    pub fn devices(&self) -> &[NvDevice] {
        &self.devices
    }

    pub fn read(&self, i: usize) -> GpuNow {
        let Some(dev) = self.devices.get(i) else {
            return GpuNow::default();
        };
        let device = dev.handle as Device;
        let mut util = Utilization::default();
        let mut mem = MemoryInfo::default();
        // SAFETY: `device` came from NVML, which stays initialised for the
        // life of `self`; the out pointers are valid locals.
        let (u, m) = unsafe {
            (
                (self.utilization)(device, &mut util),
                (self.memory)(device, &mut mem),
            )
        };
        GpuNow {
            busy: (u == SUCCESS).then_some(util.gpu.min(100) as f32),
            vram_used: (m == SUCCESS).then_some(mem.used),
            vram_total: (m == SUCCESS).then_some(mem.total),
        }
    }

    pub fn temperature(&self, i: usize) -> Option<f32> {
        let dev = self.devices.get(i)?;
        let mut c: c_uint = 0;
        // SAFETY: as in `read`.
        let ok = unsafe { (self.temperature)(dev.handle as Device, TEMPERATURE_GPU, &mut c) };
        (ok == SUCCESS).then_some(c as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_library_is_no_nvidia_gpu() {
        assert!(Nvml::load_from("/nonexistent/libnvidia-ml.so.1").is_none());
    }

    #[test]
    fn a_file_that_is_not_a_library_is_no_nvidia_gpu() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("libnvidia-ml.so.1");
        std::fs::write(&fake, b"not an ELF object").unwrap();
        assert!(Nvml::load_from(fake.to_str().unwrap()).is_none());
    }

    #[test]
    fn a_library_without_nvml_is_no_nvidia_gpu() {
        // The C math library loads everywhere and has none of NVML's symbols.
        assert!(Nvml::load_from("libm.so.6").is_none());
    }
}
