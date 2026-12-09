//! NVIDIA's GPUs, through NVML (`libnvidia-ml`), which comes with NVIDIA's driver. The driver
//! doesn't report its memory under `/sys/class/drm` as amdgpu does, so nektar asks NVML. The
//! library is loaded when first asked for, and only if it's there: without NVIDIA's driver,
//! nektar reads the GPUs as before.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

/// NVML's success code.
const SUCCESS: c_int = 0;

/// `nvmlMemory_t`, in bytes.
#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

/// `nvmlUtilization_t`, in percent of the last sample period.
#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: c_uint,
    memory: c_uint,
}

type Device = *mut c_void;

type Init = unsafe extern "C" fn() -> c_int;
type Count = unsafe extern "C" fn(*mut c_uint) -> c_int;
type Handle = unsafe extern "C" fn(c_uint, *mut Device) -> c_int;
type MemoryInfo = unsafe extern "C" fn(Device, *mut Memory) -> c_int;
type UtilizationRates = unsafe extern "C" fn(Device, *mut Utilization) -> c_int;

/// The functions nektar uses, from a library loaded once and never unloaded.
struct Nvml {
    count: Count,
    handle: Handle,
    memory: MemoryInfo,
    utilization: UtilizationRates,
}

/// What NVIDIA's GPUs hold together, and how busy the busiest one is.
#[derive(Debug, PartialEq)]
pub struct Reading {
    pub busy_pct: f64,
    pub used_bytes: u64,
    pub total_bytes: u64,
}

/// The library, loaded and set up on first use; None when it isn't there or won't start.
static LOADED: OnceLock<Option<Nvml>> = OnceLock::new();

/// NVIDIA's GPUs, from the library named `library` (`libnvidia-ml.so.1`): None without one.
pub fn read(library: &str) -> Option<Reading> {
    let nvml = LOADED.get_or_init(|| load(library)).as_ref()?;
    let mut count: c_uint = 0;
    // SAFETY: the functions are NVML's, called as its header declares them, with pointers to
    // values that live through each call. NVML is safe to call from any thread.
    unsafe {
        if (nvml.count)(&mut count) != SUCCESS || count == 0 {
            return None;
        }
        let mut reading = Reading {
            busy_pct: 0.0,
            used_bytes: 0,
            total_bytes: 0,
        };
        for index in 0..count {
            let mut device: Device = std::ptr::null_mut();
            if (nvml.handle)(index, &mut device) != SUCCESS {
                continue;
            }
            let mut memory = Memory::default();
            if (nvml.memory)(device, &mut memory) == SUCCESS {
                reading.used_bytes += memory.used;
                reading.total_bytes += memory.total;
            }
            let mut utilization = Utilization::default();
            if (nvml.utilization)(device, &mut utilization) == SUCCESS {
                reading.busy_pct = reading.busy_pct.max(f64::from(utilization.gpu));
            }
        }
        (reading.total_bytes > 0).then_some(reading)
    }
}

/// Loads the library and starts NVML.
fn load(library: &str) -> Option<Nvml> {
    let name = CString::new(library).ok()?;
    // SAFETY: dlopen with a valid C string; the handle is kept for the life of the process.
    let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if handle.is_null() {
        return None;
    }
    let symbol = |name: &str| -> Option<*mut c_void> {
        let name = CString::new(name).ok()?;
        // SAFETY: dlsym on the handle just opened, with a valid C string.
        let found = unsafe { libc::dlsym(handle, name.as_ptr() as *const c_char) };
        (!found.is_null()).then_some(found)
    };
    // SAFETY: each symbol is NVML's function of that name, with the signature its header gives.
    let nvml = unsafe {
        use std::mem::transmute;
        let init = transmute::<*mut c_void, Init>(symbol("nvmlInit_v2")?);
        if init() != SUCCESS {
            return None;
        }
        Nvml {
            count: transmute::<*mut c_void, Count>(symbol("nvmlDeviceGetCount_v2")?),
            handle: transmute::<*mut c_void, Handle>(symbol("nvmlDeviceGetHandleByIndex_v2")?),
            memory: transmute::<*mut c_void, MemoryInfo>(symbol("nvmlDeviceGetMemoryInfo")?),
            utilization: transmute::<*mut c_void, UtilizationRates>(symbol(
                "nvmlDeviceGetUtilizationRates",
            )?),
        }
    };
    Some(nvml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_that_isnt_there_reads_as_no_gpu() {
        assert!(load("libnvidia-ml-that-isnt-there.so.1").is_none());
    }
}
