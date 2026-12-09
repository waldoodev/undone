//! Folders that are protected only when the person says so twice, and what
//! a sandbox may be.

use super::{Result, fail};
use std::fs;
use std::path::{Path, PathBuf};

/// Folders that are not protected as a whole unless the person insists.
/// Undone is made for the folders people work in: for these it would copy
/// half the computer, and an undo there could put back files of the system.
#[derive(Debug, Clone, Default)]
pub struct Refused {
    /// Home folders: these and every folder above them.
    pub homes: Vec<PathBuf>,
    /// Folders of the system and of installed programs: these and
    /// everything inside them.
    pub system: Vec<PathBuf>,
    /// Folders where programs keep their own data, or where other drives
    /// appear: only these themselves (a folder inside them is fine).
    pub busy: Vec<PathBuf>,
}

impl Refused {
    /// The folders of this computer.
    pub fn of_this_computer() -> Refused {
        let env = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let found = |paths: Vec<PathBuf>| {
            paths
                .into_iter()
                .filter_map(|path| fs::canonicalize(path).ok())
                .collect::<Vec<_>>()
        };
        let homes = found(
            ["USERPROFILE", "HOME"]
                .iter()
                .filter_map(|name| env(name))
                .collect(),
        );
        let (system, busy): (Vec<PathBuf>, Vec<PathBuf>) = if cfg!(windows) {
            let system = [
                "SystemRoot",
                "ProgramFiles",
                "ProgramFiles(x86)",
                "ProgramW6432",
                "ProgramData",
            ]
            .iter()
            .filter_map(|name| env(name))
            .collect();
            let mut busy: Vec<PathBuf> = ["APPDATA", "LOCALAPPDATA"]
                .iter()
                .filter_map(|name| env(name))
                .collect();
            if let Some(app_data) =
                env("LOCALAPPDATA").and_then(|local| local.parent().map(Path::to_path_buf))
            {
                busy.push(app_data);
            }
            (system, busy)
        } else {
            let paths = |list: &[&str]| list.iter().map(PathBuf::from).collect::<Vec<_>>();
            (
                paths(&[
                    "/bin", "/sbin", "/usr", "/etc", "/lib", "/lib32", "/lib64", "/boot", "/dev",
                    "/proc", "/sys", "/run", "/System", "/Library",
                ]),
                // On a Mac /etc, /var and /tmp are links into /private, and
                // every folder for temporary files is under /private/var:
                // /private itself is refused, a folder inside it is judged
                // by the lines for /etc, /var and /tmp.
                paths(&[
                    "/private",
                    "/var",
                    "/opt",
                    "/srv",
                    "/mnt",
                    "/media",
                    "/Volumes",
                    "/Applications",
                    "/tmp",
                    "/snap",
                    "/home",
                    "/Users",
                ]),
            )
        };
        Refused {
            homes,
            system: found(system),
            busy: found(busy),
        }
    }

    /// Why `folder` (absolute, without links) is not protected as a whole,
    /// if it is not.
    pub fn why(&self, folder: &Path) -> Option<&'static str> {
        if folder.parent().is_none() {
            return Some("that is a whole drive");
        }
        if self.homes.iter().any(|home| home == folder) {
            return Some("that is your whole home folder");
        }
        if self.homes.iter().any(|home| home.starts_with(folder)) {
            return Some("your home folder is inside it");
        }
        if self.system.iter().any(|dir| folder.starts_with(dir)) {
            return Some("it belongs to the system or to installed programs");
        }
        if self.busy.iter().any(|dir| dir == folder) {
            return Some("programs keep their own data there, or other drives appear there");
        }
        None
    }
}

/// A sandbox must be an ordinary folder: not a whole drive, and not the home
/// folder or anything above it.
pub(super) fn check_sandbox_folder(sandbox: &Path) -> Result<()> {
    if !sandbox.is_dir() {
        return fail("the sandbox must be a folder");
    }
    if sandbox.parent().is_none() {
        return fail("the sandbox folder cannot be a whole drive");
    }
    for name in ["USERPROFILE", "HOME"] {
        let home = std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .and_then(|value| fs::canonicalize(value).ok());
        if home.is_some_and(|home| home.starts_with(sandbox)) {
            return fail("the sandbox folder cannot be your home folder or a folder above it");
        }
    }
    Ok(())
}
