//! The machine, for `/health`: its memory, and the memory and CPU the runner's processes use
//! (`flm`, or `llama-server`).
//! Read from Linux's `/proc`; elsewhere there is nothing to report.

use std::fs;
use std::sync::Mutex;
use std::time::Instant;

/// Total and available RAM in GB, or None off Linux.
pub fn meminfo() -> Option<(f64, f64)> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| -> f64 {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<f64>().ok())
            .map_or(0.0, |kb| kb * 1024.0 / 1e9)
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
        let previous = self
            .last
            .lock()
            .unwrap()
            .replace((now, name.to_owned(), ticks));
        let previous = previous.filter(|(_, last_name, _)| last_name == name);
        let cpu = previous.and_then(|(then, _, then_ticks)| {
            let seconds = now.duration_since(then).as_secs_f64();
            (seconds > 0.0 && ticks >= then_ticks)
                .then(|| 100.0 * (ticks - then_ticks) as f64 / clock_ticks_per_second() / seconds)
        });
        (rss_bytes as f64 / 1e9, cpu)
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
