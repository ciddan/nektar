//! A stand-in for NVIDIA's NVML library (`libnvidia-ml.so.1`), for the tests: the five
//! functions nektar calls, answering for one GPU as NVML would. Its numbers come from the
//! environment of the process that loads it:
//!
//! - `FAKE_NVML_TOTAL`: the GPU's memory in bytes (16 GB)
//! - `FAKE_NVML_USED`: what is in use (3 GB)
//! - `FAKE_NVML_BUSY`: how busy it is, in percent (42)

use std::ffi::{c_int, c_uint, c_void};

const SUCCESS: c_int = 0;
const INVALID_ARGUMENT: c_int = 2;

/// The one device's handle: any pointer that isn't null.
static DEVICE: u8 = 0;

#[repr(C)]
pub struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
pub struct Utilization {
    gpu: c_uint,
    memory: c_uint,
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn device() -> *mut c_void {
    (&raw const DEVICE).cast_mut().cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn nvmlInit_v2() -> c_int {
    SUCCESS
}

/// # Safety
/// `count` is null or points to a `c_uint` to write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nvmlDeviceGetCount_v2(count: *mut c_uint) -> c_int {
    if count.is_null() {
        return INVALID_ARGUMENT;
    }
    // SAFETY: checked above; the caller gives a place to write.
    unsafe { *count = 1 };
    SUCCESS
}

/// # Safety
/// `handle` is null or points to a pointer to write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nvmlDeviceGetHandleByIndex_v2(
    index: c_uint,
    handle: *mut *mut c_void,
) -> c_int {
    if index != 0 || handle.is_null() {
        return INVALID_ARGUMENT;
    }
    // SAFETY: checked above.
    unsafe { *handle = device() };
    SUCCESS
}

/// # Safety
/// `memory` is null or points to an `nvmlMemory_t` to write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nvmlDeviceGetMemoryInfo(
    handle: *mut c_void,
    memory: *mut Memory,
) -> c_int {
    if handle != device() || memory.is_null() {
        return INVALID_ARGUMENT;
    }
    let total = number("FAKE_NVML_TOTAL", 16_000_000_000);
    let used = number("FAKE_NVML_USED", 3_000_000_000).min(total);
    // SAFETY: checked above.
    unsafe {
        *memory = Memory {
            total,
            free: total - used,
            used,
        }
    };
    SUCCESS
}

/// # Safety
/// `utilization` is null or points to an `nvmlUtilization_t` to write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nvmlDeviceGetUtilizationRates(
    handle: *mut c_void,
    utilization: *mut Utilization,
) -> c_int {
    if handle != device() || utilization.is_null() {
        return INVALID_ARGUMENT;
    }
    let busy = number("FAKE_NVML_BUSY", 42).min(100) as c_uint;
    // SAFETY: checked above.
    unsafe {
        *utilization = Utilization {
            gpu: busy,
            memory: busy,
        }
    };
    SUCCESS
}
