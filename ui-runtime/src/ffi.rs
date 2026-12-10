//! The C ABI of the vendored VM, `vendor/iiiui/iiiui.h` (`IIIUI_ABI` 1), by hand. Read that header's
//! comments for the contract of each call; [`crate::quickjs::QuickJs`] is the safe wrapper.

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void};

pub const IIIUI_ABI: c_int = 1;

#[repr(C)]
pub struct iiiui_vm {
    _private: [u8; 0],
}

pub type iiiui_status = c_int;
pub const IIIUI_OK: iiiui_status = 0;
pub const IIIUI_EXCEPTION: iiiui_status = 1;
pub const IIIUI_INTERRUPTED: iiiui_status = 2;
pub const IIIUI_OUT_OF_MEMORY: iiiui_status = 3;
pub const IIIUI_INVALID: iiiui_status = 4;

pub type iiiui_kind = c_int;
pub const IIIUI_TEXT: iiiui_kind = 0;
pub const IIIUI_BYTES: iiiui_kind = 1;
pub const IIIUI_BIN_V1: iiiui_kind = 2;

pub const IIIUI_NO_EVAL: u32 = 1 << 0;
pub const IIIUI_HOST_GLOBALS: u32 = 1 << 1;

pub type iiiui_log_level = c_int;
pub const IIIUI_LOG_DEBUG: iiiui_log_level = 0;
pub const IIIUI_LOG_INFO: iiiui_log_level = 1;
pub const IIIUI_LOG_WARN: iiiui_log_level = 2;
pub const IIIUI_LOG_ERROR: iiiui_log_level = 3;

pub type iiiui_host_fn = Option<
    unsafe extern "C" fn(
        opaque: *mut c_void,
        data: *const u8,
        len: usize,
        kind: iiiui_kind,
    ) -> c_int,
>;

pub type iiiui_log_fn = Option<
    unsafe extern "C" fn(opaque: *mut c_void, level: iiiui_log_level, utf8: *const u8, len: usize),
>;

#[repr(C)]
pub struct iiiui_config {
    pub memory_limit: usize,
    pub max_stack_size: usize,
    pub host: iiiui_host_fn,
    pub host_opaque: *mut c_void,
    pub flags: u32,
    pub log: iiiui_log_fn,
    pub max_message_bytes: usize,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct iiiui_memory {
    pub malloc_size: i64,
    pub malloc_limit: i64,
    pub memory_used_size: i64,
    pub malloc_count: i64,
    pub atom_count: i64,
    pub str_count: i64,
    pub obj_count: i64,
    pub js_func_count: i64,
    pub js_func_code_size: i64,
}

unsafe extern "C" {
    pub fn iiiui_engine() -> *const c_char;
    pub fn iiiui_abi() -> c_int;
    pub fn iiiui_vm_new(config: *const iiiui_config) -> *mut iiiui_vm;
    pub fn iiiui_vm_free(vm: *mut iiiui_vm);
    pub fn iiiui_vm_set_deadline(vm: *mut iiiui_vm, ns_from_now: u64) -> c_int;
    pub fn iiiui_vm_eval(
        vm: *mut iiiui_vm,
        src: *const c_char,
        len: usize,
        filename: *const c_char,
    ) -> iiiui_status;
    pub fn iiiui_vm_compile(
        vm: *mut iiiui_vm,
        src: *const c_char,
        len: usize,
        filename: *const c_char,
    ) -> iiiui_status;
    pub fn iiiui_vm_run_bytecode(vm: *mut iiiui_vm, code: *const u8, len: usize) -> iiiui_status;
    pub fn iiiui_vm_deliver(
        vm: *mut iiiui_vm,
        data: *const u8,
        len: usize,
        kind: iiiui_kind,
    ) -> iiiui_status;
    pub fn iiiui_vm_run_jobs(vm: *mut iiiui_vm, executed: *mut c_int) -> iiiui_status;
    pub fn iiiui_vm_has_jobs(vm: *mut iiiui_vm) -> c_int;
    pub fn iiiui_vm_run_timers(vm: *mut iiiui_vm, executed: *mut c_int) -> iiiui_status;
    pub fn iiiui_vm_next_timer(vm: *mut iiiui_vm) -> i64;
    pub fn iiiui_vm_result(vm: *const iiiui_vm, len: *mut usize) -> *const u8;
    pub fn iiiui_vm_gc(vm: *mut iiiui_vm);
    pub fn iiiui_vm_memory(vm: *mut iiiui_vm, out: *mut iiiui_memory);
}
