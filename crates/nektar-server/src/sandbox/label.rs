//! The SELinux label of files added to a folder a container has mounted.

use std::io;
use std::path::Path;

/// The SELinux label of the files of an extended attribute's name.
const SELINUX: &std::ffi::CStr = c"security.selinux";

/// Gives `folder` and what it holds the SELinux label `like` has, where they have another: what
/// Podman's `:z` does for a mount's files as its container starts, for files added since. Does
/// nothing where there is no SELinux.
pub(super) fn label_like(like: &Path, folder: &Path) {
    let Some(label) = selinux_label(like) else {
        return;
    };
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        set_label(&folder, &label);
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                Ok(kind) if kind.is_file() => set_label(&entry.path(), &label),
                _ => {}
            }
        }
    }
}

fn c_path(path: &Path) -> Option<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes()).ok()
}

/// A file's SELinux label, without following a link; none without SELinux.
fn selinux_label(path: &Path) -> Option<Vec<u8>> {
    let path = c_path(path)?;
    let mut label = vec![0u8; 256];
    // SAFETY: both pointers are valid for the lengths given, and the path is NUL-terminated
    let size = unsafe {
        libc::lgetxattr(
            path.as_ptr(),
            SELINUX.as_ptr(),
            label.as_mut_ptr().cast(),
            label.len(),
        )
    };
    let size = usize::try_from(size).ok()?;
    label.truncate(size);
    Some(label)
}

fn set_label(path: &Path, label: &[u8]) {
    if selinux_label(path).as_deref() == Some(label) {
        return;
    }
    let Some(c_path) = c_path(path) else {
        return;
    };
    // SAFETY: both pointers are valid for the lengths given, and the path is NUL-terminated
    let set = unsafe {
        libc::lsetxattr(
            c_path.as_ptr(),
            SELINUX.as_ptr(),
            label.as_ptr().cast(),
            label.len(),
            0,
        )
    };
    if set != 0 {
        tracing::warn!(target: crate::telemetry::LOCAL,
            "could not label {} for the sandbox: {}",
            path.display(),
            io::Error::last_os_error()
        );
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn files_linked_into_in_get_its_label() {
        let dir = tempfile::tempdir().unwrap();
        let (like, folder) = (dir.path().join("in"), dir.path().join("in/repos/r"));
        fs::create_dir_all(&folder).unwrap();
        let stored = dir.path().join("stored.txt");
        fs::write(&stored, "x").unwrap();
        fs::hard_link(&stored, folder.join("linked.txt")).unwrap();
        if selinux_label(&like).is_none() {
            eprintln!("no SELinux here: nothing to label");
            label_like(&like, &folder);
            return;
        }
        // `in` as Podman's `:z` leaves it, the file as it was stored
        set_label(&like, b"system_u:object_r:container_file_t:s0\0");
        let label = selinux_label(&like).unwrap();
        assert_ne!(selinux_label(&stored).unwrap(), label);
        label_like(&like, &folder);
        assert_eq!(
            selinux_label(&folder.join("linked.txt")),
            Some(label.clone())
        );
        assert_eq!(selinux_label(&folder), Some(label));
    }
}
