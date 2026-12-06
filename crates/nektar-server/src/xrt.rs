//! XRT's setup for the `flm` command.
//!
//! `flm` needs XRT's libraries (`libxrt_coreutil.so.2`), which XRT keeps in its own folder,
//! `/opt/xilinx/xrt/lib`. A shell gets them from XRT's `setup.sh`, or from the user's shell
//! startup files. An app started from the desktop menu reads neither, so `flm` fails to start.
//! Where XRT's setup is missing, nektar does what `setup.sh` does for `flm`: it sets
//! `XILINX_XRT` and puts XRT's library folder first in `LD_LIBRARY_PATH`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Where XRT installs itself.
const XRT_HOME: &str = "/opt/xilinx/xrt";

/// The variables to give `flm`, for this process's environment: none when XRT's setup is
/// there already, or when XRT isn't installed where it usually is.
pub fn setup() -> Vec<(&'static str, OsString)> {
    setup_for(
        std::env::var_os("XILINX_XRT"),
        std::env::var_os("LD_LIBRARY_PATH"),
        Path::new(XRT_HOME),
    )
}

fn setup_for(
    xilinx_xrt: Option<OsString>,
    library_path: Option<OsString>,
    default_home: &Path,
) -> Vec<(&'static str, OsString)> {
    let set = xilinx_xrt.filter(|home| !home.is_empty());
    let home = set
        .clone()
        .map_or_else(|| default_home.to_path_buf(), PathBuf::from);
    // XRT's own test that this is an install
    if !home.join("version.json").is_file() {
        return Vec::new();
    }
    let libraries = home.join("lib");
    let mut variables = Vec::new();
    if set.is_none() {
        variables.push(("XILINX_XRT", home.into_os_string()));
    }
    let current = library_path.unwrap_or_default();
    if !std::env::split_paths(&current).any(|dir| dir == libraries) {
        let mut paths = vec![libraries];
        paths.extend(std::env::split_paths(&current).filter(|dir| !dir.as_os_str().is_empty()));
        let joined = std::env::join_paths(paths).unwrap_or_else(|_| current.clone());
        variables.push(("LD_LIBRARY_PATH", joined));
    }
    variables
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn install(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("nektar-xrt-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("version.json"), "{}").unwrap();
        home
    }

    fn os(s: impl AsRef<OsStr>) -> OsString {
        s.as_ref().to_owned()
    }

    #[test]
    fn a_desktop_launch_gets_xrt_s_setup() {
        let home = install("desktop");
        assert_eq!(
            setup_for(None, None, &home),
            [
                ("XILINX_XRT", os(&home)),
                ("LD_LIBRARY_PATH", os(home.join("lib"))),
            ]
        );
        // other libraries stay, after XRT's
        let lib = home.join("lib").display().to_string();
        assert_eq!(
            setup_for(None, Some(os("/usr/local/lib")), &home)[1],
            ("LD_LIBRARY_PATH", os(format!("{lib}:/usr/local/lib")))
        );
    }

    #[test]
    fn a_shell_with_xrt_s_setup_is_left_alone() {
        let home = install("shell");
        let lib = os(home.join("lib"));
        assert!(setup_for(Some(os(&home)), Some(lib.clone()), Path::new("/nowhere")).is_empty());
        // libraries set by hand, as a .zshrc may: only XILINX_XRT is added
        assert_eq!(
            setup_for(None, Some(lib), &home),
            [("XILINX_XRT", os(&home))]
        );
    }

    #[test]
    fn nothing_without_xrt() {
        let nowhere = std::env::temp_dir().join("nektar-xrt-nowhere");
        assert!(setup_for(None, None, &nowhere).is_empty());
    }
}
