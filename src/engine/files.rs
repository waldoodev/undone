//! Small file-system helpers: safe paths, timestamps, permissions, links.

use super::Result;
use serde::Serialize;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use std::{fs, io};

pub(super) fn write_json<T: Serialize>(path: &Path, value: &T, sync: bool) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    {
        let mut writer = BufWriter::new(File::create(&tmp)?);
        serde_json::to_writer(&mut writer, value)?;
        writer.flush()?;
        if sync {
            writer.get_ref().sync_all()?;
        }
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// An absolute, link-free form of `path`, which may not exist yet.
pub(super) fn resolve(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut existing = absolute.as_path();
    let mut missing = Vec::new();
    while fs::symlink_metadata(existing).is_err() {
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name);
                existing = parent;
            }
            _ => return Err(io::Error::other("no existing parent folder")),
        }
    }
    let mut resolved = fs::canonicalize(existing)?;
    for name in missing.into_iter().rev() {
        resolved.push(name);
    }
    Ok(resolved)
}

pub(super) fn rel_path(root: &Path, path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.strip_prefix(root).ok()?.components() {
        match component {
            Component::Normal(name) => parts.push(name.to_str()?),
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn valid_component(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('\0')
        && !(cfg!(windows) && name.contains(['\\', ':']))
}

pub(super) fn abs_path(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for name in rel.split('/') {
        if !valid_component(name) {
            return None;
        }
        path.push(name);
    }
    Some(path)
}

/// Checks that no folder between `root` and `path` is a link, so a write or
/// delete at `path` cannot land outside the protected folder.
pub(super) fn real_folders_only(root: &Path, path: &Path) -> std::result::Result<(), String> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| "outside the protected folder; left untouched".to_string())?;
    let mut current = root.to_path_buf();
    let mut components = rel.components().peekable();
    while let Some(component) = components.next() {
        if components.peek().is_none() {
            break;
        }
        current.push(component);
        if fs::symlink_metadata(&current).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err("a link is in the way; left untouched".into());
        }
    }
    Ok(())
}

pub(super) fn mtime_ns(meta: &fs::Metadata) -> i64 {
    match meta.modified() {
        Ok(time) => match time.duration_since(UNIX_EPOCH) {
            Ok(since) => since.as_nanos() as i64,
            Err(before) => -(before.duration().as_nanos() as i64),
        },
        Err(_) => 0,
    }
}

pub(super) fn set_mtime(path: &Path, mtime: i64) -> io::Result<()> {
    let time = if mtime >= 0 {
        UNIX_EPOCH + Duration::from_nanos(mtime as u64)
    } else {
        UNIX_EPOCH - Duration::from_nanos(mtime.unsigned_abs())
    };
    OpenOptions::new()
        .write(true)
        .open(path)?
        .set_modified(time)
}

#[cfg(unix)]
pub(super) fn unix_mode(meta: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
pub(super) fn unix_mode(_meta: &fs::Metadata) -> Option<u32> {
    None
}

#[cfg(unix)]
pub(super) fn set_mode(path: &Path, mode: Option<u32>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    match mode {
        Some(mode) => fs::set_permissions(path, fs::Permissions::from_mode(mode)),
        None => Ok(()),
    }
}

#[cfg(not(unix))]
pub(super) fn set_mode(_path: &Path, _mode: Option<u32>) -> io::Result<()> {
    Ok(())
}

/// On Windows a read-only file cannot be replaced or deleted; lift the flag.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
pub(super) fn clear_readonly(path: &Path, meta: &fs::Metadata) {
    let mut permissions = meta.permissions();
    if permissions.readonly() && !meta.file_type().is_symlink() {
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
}

#[cfg(not(windows))]
pub(super) fn clear_readonly(_path: &Path, _meta: &fs::Metadata) {}

#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
pub(super) fn set_readonly(path: &Path, ro: bool) -> io::Result<()> {
    let mut permissions = fs::symlink_metadata(path)?.permissions();
    if permissions.readonly() != ro {
        permissions.set_readonly(ro);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn set_readonly(_path: &Path, _ro: bool) -> io::Result<()> {
    Ok(())
}

/// Puts back the time and permissions of a file whose content is already right.
pub(super) fn restore_meta(path: &Path, mtime: i64, ro: bool, mode: Option<u32>) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    clear_readonly(path, &meta);
    set_mtime(path, mtime)?;
    set_mode(path, mode)?;
    set_readonly(path, ro)
}

#[cfg(unix)]
pub(super) fn make_link(target: &str, path: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}

#[cfg(windows)]
pub(super) fn make_link(target: &str, path: &Path) -> io::Result<()> {
    let points_at = path
        .parent()
        .map(|parent| parent.join(target))
        .unwrap_or_else(|| PathBuf::from(target));
    if points_at.is_dir() {
        std::os::windows::fs::symlink_dir(target, path)
    } else {
        std::os::windows::fs::symlink_file(target, path)
    }
}

#[cfg(not(any(unix, windows)))]
pub(super) fn make_link(_target: &str, _path: &Path) -> io::Result<()> {
    Err(io::Error::other("links are not supported on this system"))
}
