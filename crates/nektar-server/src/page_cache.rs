//! A model's files in the kernel's page cache: how much of them it holds, and asking it to read
//! the rest ahead.
//!
//! A llama.cpp model handed over to ComfyUI loads again from its files, which ComfyUI's own
//! models may have pushed out of the page cache meanwhile. What is still there loads at memory
//! speed; the rest is read from disk. Before a load, nektar notes how much is there, for the
//! log, and asks the kernel to read the rest: all of it at once, ahead of llama.cpp, which
//! reads it a little at a time as it maps the file.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How much of some files the page cache holds, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cached {
    pub held: u64,
    pub total: u64,
}

/// How much of `paths` the page cache holds. A file that can't be read counts as none of it,
/// with its size unknown.
pub fn cached(paths: &[PathBuf]) -> Cached {
    paths
        .iter()
        .filter_map(|path| file_cached(path))
        .fold(Cached::default(), |sum, one| Cached {
            held: sum.held + one.held,
            total: sum.total + one.total,
        })
}

/// How much of the file at `path` the page cache holds: the file is mapped, not read, and the
/// kernel says which of its pages it has (`mincore`).
fn file_cached(path: &Path) -> Option<Cached> {
    let file = File::open(path).ok()?;
    let total = file.metadata().ok()?.len();
    if total == 0 {
        return Some(Cached { held: 0, total });
    }
    let length = usize::try_from(total).ok()?;
    // SAFETY: a read-only shared mapping of a file that is open, never read through here; it
    // is unmapped below
    let mapped = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            length,
            libc::PROT_READ,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    if mapped == libc::MAP_FAILED {
        return None;
    }
    let page = page_size();
    let mut pages = vec![0u8; length.div_ceil(page)];
    // SAFETY: `pages` has one byte for each page of the mapping, as mincore writes
    let asked = unsafe { libc::mincore(mapped, length, pages.as_mut_ptr()) };
    // SAFETY: the mapping made above, at its length
    unsafe { libc::munmap(mapped, length) };
    if asked != 0 {
        return None;
    }
    // the lowest bit says whether the page is held
    let held_pages = pages.iter().filter(|p| *p & 1 == 1).count() as u64;
    Some(Cached {
        held: (held_pages * page as u64).min(total),
        total,
    })
}

fn page_size() -> usize {
    // SAFETY: sysconf only reads a setting
    let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(size).unwrap_or(4096)
}

/// Asks the kernel to read `paths` into the page cache (`POSIX_FADV_WILLNEED`): it reads what
/// it doesn't hold, and the call returns once the reads are asked for, which can take a moment
/// for many GB. Answers how long that took.
pub fn read_ahead(paths: &[PathBuf]) -> Duration {
    let started = Instant::now();
    for path in paths {
        let Ok(file) = File::open(path) else {
            continue;
        };
        // SAFETY: advice on an open file, the whole of it (a length of 0)
        let asked =
            unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_WILLNEED) };
        if asked != 0 {
            tracing::warn!(target: crate::telemetry::LOCAL,
                "couldn't ask for {} to be read ahead: {}",
                path.display(),
                std::io::Error::from_raw_os_error(asked)
            );
        }
    }
    started.elapsed()
}

/// `cached` as the log says it, in GB of 1024³.
pub fn describe(cached: Cached) -> String {
    let gb = |bytes: u64| bytes as f64 / crate::system::GB;
    format!("{:.1} of {:.1} GB", gb(cached.held), gb(cached.total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_file_just_written_is_held_and_one_missing_counts_as_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.gguf");
        let mut file = File::create(&path).unwrap();
        file.write_all(&vec![7u8; 3 * 1024 * 1024 + 5]).unwrap();
        file.sync_all().unwrap();
        let empty = dir.path().join("empty.gguf");
        File::create(&empty).unwrap();

        let files = [path.clone(), empty, dir.path().join("gone.gguf")];
        let cached = cached(&files);
        assert_eq!(cached.total, 3 * 1024 * 1024 + 5);
        // a file just written stays in the page cache
        assert_eq!(cached.held, cached.total);
        // asking for it to be read ahead is harmless, as is a file that isn't there
        read_ahead(&files);
        assert_eq!(super::cached(&files), cached);
    }

    #[test]
    fn the_log_says_gb() {
        let cached = Cached {
            held: 17_400 * 1024 * 1024,
            total: 23 * 1024 * 1024 * 1024,
        };
        assert_eq!(describe(cached), "17.0 of 23.0 GB");
    }
}
