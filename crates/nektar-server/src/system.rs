//! The machine: its name, which the page shows when it is served to another one; and for
//! `/health`, its memory, the memory and CPU the runner's processes use
//! (`flm`, or `llama-server`: the router and the server it runs for a model), and how busy the
//! GPU is and the memory it holds.
//! Read from Linux's `/proc` and `/sys`; elsewhere there is nothing to report.

use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use parking_lot::Mutex;

/// Bytes in a GB as memory is sold and as Nektar shows it: 1024³, so a 16 GB card reads 16.
pub const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// This machine's name, as the page shows it for a server elsewhere; None off Linux.
pub fn hostname() -> Option<&'static str> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| {
        let name = fs::read_to_string("/proc/sys/kernel/hostname").ok()?;
        Some(name.trim().to_owned()).filter(|name| !name.is_empty())
    })
    .as_deref()
}

/// Total and available RAM in GB, or None off Linux.
pub fn meminfo() -> Option<(f64, f64)> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| -> f64 {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<f64>().ok())
            .map_or(0.0, |kb| kb * 1024.0 / GB)
    };
    Some((field("MemTotal"), field("MemAvailable")))
}

/// Samples the runner's processes' resident memory and CPU time.
#[derive(Default)]
pub struct FlmUsage {
    /// when the last sample was taken, of which processes, and the CPU ticks counted then
    last: Mutex<Option<(Instant, String, u64)>>,
}

impl FlmUsage {
    /// The `name` processes' resident memory in GB, and CPU % summed over cores since the last
    /// call (None the first time, or when the last was of other processes). Work on the NPU or
    /// the GPU doesn't show as CPU.
    pub fn sample(&self, name: &str) -> (f64, Option<f64>) {
        let mut rss_bytes = 0u64;
        let mut ticks = 0u64;
        for pid in pids(name) {
            rss_bytes += resident_bytes(pid).unwrap_or(0);
            ticks += cpu_ticks(pid).unwrap_or(0);
        }

        let now = Instant::now();
        let previous = self.last.lock().replace((now, name.to_owned(), ticks));
        let previous = previous.filter(|(_, last_name, _)| last_name == name);
        let cpu = previous.and_then(|(then, _, then_ticks)| {
            let seconds = now.duration_since(then).as_secs_f64();
            (seconds > 0.0 && ticks >= then_ticks)
                .then(|| 100.0 * (ticks - then_ticks) as f64 / clock_ticks_per_second() / seconds)
        });
        (rss_bytes as f64 / GB, cpu)
    }
}

fn pids(name: &str) -> Vec<u32> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|comm| comm.trim() == name)
        })
        .collect()
}

fn resident_bytes(pid: u32) -> Option<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    Some(line.split_whitespace().next()?.parse::<u64>().ok()? * 1024)
}

/// User and system CPU time, in clock ticks.
fn cpu_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name, in parentheses, may hold spaces: count the fields after it.
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

fn clock_ticks_per_second() -> f64 {
    // SAFETY: sysconf only reads a system constant.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks > 0 { ticks as f64 } else { 100.0 }
}

/// NVIDIA's NVML library, as the driver installs it.
pub const NVML: &str = "libnvidia-ml.so.1";

/// The GPU models run on: how busy it is, and the memory it holds.
#[derive(Debug, PartialEq)]
pub struct Gpu {
    pub busy_pct: f64,
    /// in GB: a card's own memory; or, for a GPU that shares the system's memory (amdgpu, as in
    /// a laptop), its small carve-out and the system memory it maps (GTT)
    pub mem_gb: f64,
    pub mem_total_gb: f64,
    /// whether that memory is the GPU's own, beside the system's, rather than the system's
    pub own_memory: bool,
}

/// The GPU models run on: NVIDIA's, from the NVML library `nvml` names, when there is one; else
/// the first under `drm` that says how busy it is. A desktop that draws its screen with the
/// processor's own graphics and runs models on an NVIDIA card has both: the card is the one.
pub fn gpu(drm: &Path, nvml: Option<&str>) -> Option<Gpu> {
    let nvidia = nvml.and_then(crate::nvml::read).map(|reading| Gpu {
        busy_pct: reading.busy_pct,
        mem_gb: reading.used_bytes as f64 / GB,
        mem_total_gb: reading.total_bytes as f64 / GB,
        own_memory: true,
    });
    nvidia.or_else(|| drm_gpu(drm))
}

/// The first GPU under `drm` (`/sys/class/drm`) that says how busy it is, or None.
fn drm_gpu(drm: &Path) -> Option<Gpu> {
    let mut cards: Vec<_> = fs::read_dir(drm)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            name.strip_prefix("card")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    cards.sort();
    cards.into_iter().find_map(|card| {
        let device = drm.join(card).join("device");
        let number = |name: &str| -> Option<f64> {
            fs::read_to_string(device.join(name))
                .ok()?
                .trim()
                .parse()
                .ok()
        };
        let bytes = |kind: &str| number(&format!("mem_info_{kind}")).unwrap_or(0.0);
        Some(Gpu {
            busy_pct: number("gpu_busy_percent")?,
            mem_gb: (bytes("gtt_used") + bytes("vram_used")) / GB,
            mem_total_gb: (bytes("gtt_total") + bytes("vram_total")) / GB,
            own_memory: false,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gpu_is_the_first_card_that_says_how_busy_it_is() {
        let drm = tempfile::tempdir().unwrap();
        assert_eq!(gpu(drm.path(), None), None);
        let card = |name: &str, files: &[(&str, &str)]| {
            let device = drm.path().join(name).join("device");
            fs::create_dir_all(&device).unwrap();
            for (file, text) in files {
                fs::write(device.join(file), text).unwrap();
            }
        };
        card("card0", &[("vendor", "0x8086\n")]);
        card("card1-eDP-1", &[("gpu_busy_percent", "99\n")]);
        card(
            "card1",
            &[
                ("gpu_busy_percent", "37\n"),
                ("mem_info_gtt_used", "12884901888\n"),
                ("mem_info_gtt_total", "25769803776\n"),
                ("mem_info_vram_used", "536870912\n"),
                ("mem_info_vram_total", "536870912\n"),
            ],
        );
        assert_eq!(
            gpu(drm.path(), None),
            Some(Gpu {
                busy_pct: 37.0,
                mem_gb: 12.5,
                mem_total_gb: 24.5,
                own_memory: false,
            })
        );
        // without NVIDIA's library, the card under drm still
        assert_eq!(
            gpu(drm.path(), Some("libnvidia-ml-that-isnt-there.so.1")).map(|g| g.busy_pct),
            Some(37.0)
        );
    }
}
