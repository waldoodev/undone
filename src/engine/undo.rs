//! Undo and redo: putting files back the way they were at a save point.

use super::files::{
    abs_path, clear_readonly, make_link, mtime_ns, real_folders_only, resolve, restore_meta,
    set_mode, set_mtime, set_readonly,
};
use super::scan::parallel_map;
use super::state::{diff_states, matches_filter};
use super::{
    DiffItem, Error, History, Result, TMP_COUNTER, TMP_PREFIX, UndoReport, display_path, fail,
};
use crate::model::{Change, ChangeKind, Entry, PointKind, Root, RootChanges};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::{fs, io};

impl History {
    pub(super) fn check_target(&self, target: Option<u64>) -> Result<u64> {
        if self.last_id == 0 {
            return fail("nothing is saved yet: protect a folder first");
        }
        if self.first_id > self.last_id {
            return fail("there are no save points: every one was cleaned up");
        }
        let target = target.unwrap_or(self.last_id);
        if target == 0 || target > self.last_id {
            return fail(format!("there is no save point #{target}"));
        }
        if target < self.first_id {
            return fail(format!(
                "save point #{target} was cleaned up; the oldest one kept is #{}",
                self.first_id
            ));
        }
        Ok(target)
    }

    /// Puts the protected folders back the way they were at save point
    /// `target` (default: the last one). With `only`, just those files or
    /// folders. The state before the undo is saved first.
    pub fn undo(
        &mut self,
        target: Option<u64>,
        only: &[PathBuf],
        dry_run: bool,
    ) -> Result<UndoReport> {
        let target = self.check_target(target)?;
        let filters = self.resolve_filters(only)?;
        let mut report = UndoReport {
            target,
            dry_run,
            ..Default::default()
        };
        if !dry_run {
            let before = self.mark_inner(
                PointKind::PreUndo,
                Some(format!("before undo to #{target}")),
                None,
                None,
                None,
                false,
                true,
            )?;
            report.saved_before = before.point.map(|p| p.id);
            report.warnings.extend(before.warnings);
        }
        let roots = self.config.roots.clone();
        let mut late: Vec<RootChanges> = Vec::new();
        for root in &roots {
            let base = self.load_state_file(&root.id)?;
            let current = if dry_run {
                self.look(root, &mut Vec::new())?
            } else {
                base.entries
            };
            let wanted = self.state_at(&root.id, target)?;
            let prefixes: Option<Vec<String>> = if only.is_empty() {
                None
            } else {
                Some(
                    filters
                        .iter()
                        .filter(|(id, _)| *id == root.id)
                        .map(|(_, rel)| rel.clone())
                        .collect(),
                )
            };
            let plan: Vec<Change> = diff_states(&current, &wanted)
                .into_iter()
                .filter(|c| prefixes.as_ref().is_none_or(|p| matches_filter(&c.path, p)))
                .collect();
            for change in &plan {
                if change.kind() != ChangeKind::Touched && !change.is_dir() {
                    report.planned.push(DiffItem {
                        root: display_path(&root.path),
                        path: change.path.clone(),
                        kind: change.kind(),
                        is_dir: false,
                    });
                }
            }
            if dry_run || plan.is_empty() {
                continue;
            }
            let mut late_changes = Vec::new();
            self.apply(root, base.scan_ns, &plan, &mut report, &mut late_changes);
            if !late_changes.is_empty() {
                late.push(RootChanges {
                    root: root.id.clone(),
                    changes: late_changes,
                });
            }
        }
        if dry_run {
            return Ok(report);
        }
        if !late.is_empty() {
            self.commit_changes(
                PointKind::PreUndo,
                format!("changed during undo to #{target}"),
                late,
            )?;
        }
        let after = self.mark_inner(
            PointKind::Undo,
            Some(format!("undo to #{target}")),
            None,
            None,
            None,
            false,
            false,
        )?;
        report.point = after.point.map(|p| p.id);
        report.warnings.extend(after.warnings);
        Ok(report)
    }

    /// Takes the last undo back.
    pub fn redo(&mut self) -> Result<UndoReport> {
        self.redo_in(&[])
    }

    /// Takes the last undo back; with `only`, just for those files or folders.
    pub fn redo_in(&mut self, only: &[PathBuf]) -> Result<UndoReport> {
        for id in ((self.first_id + 1).max(2)..=self.last_id).rev() {
            let point = self.load_point(id)?;
            if point.kind == PointKind::Undo && self.listed(&point) {
                return self.undo(Some(id - 1), only, false);
            }
        }
        fail("there is no undo to take back")
    }

    pub(super) fn resolve_filters(&self, paths: &[PathBuf]) -> Result<Vec<(String, String)>> {
        let mut filters = Vec::new();
        for path in paths {
            let absolute = resolve(path).map_err(|e| Error(format!("{}: {e}", path.display())))?;
            let mut found = None;
            for root in &self.config.roots {
                if let Ok(rel) = absolute.strip_prefix(Path::new(&root.path)) {
                    let parts: Option<Vec<&str>> = rel
                        .components()
                        .map(|c| {
                            if let Component::Normal(s) = c {
                                s.to_str()
                            } else {
                                None
                            }
                        })
                        .collect();
                    if let Some(parts) = parts {
                        found = Some((root.id.clone(), parts.join("/")));
                    }
                }
            }
            match found {
                Some(filter) => filters.push(filter),
                None => {
                    return fail(format!(
                        "{} is not inside a protected folder",
                        path.display()
                    ));
                }
            }
        }
        Ok(filters)
    }

    /// Carries out an undo plan for one protected folder. `plan` holds, per
    /// path, what is there now (`before`) and what should be there (`after`).
    fn apply(
        &self,
        root: &Root,
        scan_ns: i64,
        plan: &[Change],
        report: &mut UndoReport,
        late: &mut Vec<Change>,
    ) {
        let root_path = PathBuf::from(&root.path);
        let locate = |rel: &str| -> std::result::Result<PathBuf, String> {
            let path = abs_path(&root_path, rel).ok_or("not a valid path; left untouched")?;
            real_folders_only(&root_path, &path)?;
            Ok(path)
        };

        // 1. Files and links that should not be there, or that must make room.
        for change in plan {
            let must_go = matches!(
                (&change.before, &change.after),
                (
                    Some(Entry::File { .. } | Entry::Link { .. } | Entry::Skipped { .. }),
                    None | Some(Entry::Dir)
                ) | (
                    Some(Entry::Link { .. }),
                    Some(Entry::File { .. } | Entry::Link { .. })
                ) | (
                    Some(Entry::File { .. } | Entry::Skipped { .. }),
                    Some(Entry::Link { .. })
                )
            );
            if !must_go {
                continue;
            }
            let removed = locate(&change.path).and_then(|path| {
                self.remove_file_safely(&path, &change.path, change.before.as_ref(), scan_ns, late)
            });
            match removed {
                Ok(true) => report.deleted += 1,
                Ok(false) => {}
                Err(why) => report.failed.push(format!("{}: {why}", change.path)),
            }
        }

        // 2. Folders that should not be there, deepest first, only if empty.
        let mut folders: Vec<&Change> = plan
            .iter()
            .filter(|c| {
                matches!(c.before, Some(Entry::Dir)) && !matches!(c.after, Some(Entry::Dir))
            })
            .collect();
        folders.sort_by_key(|change| std::cmp::Reverse(change.path.len()));
        for change in folders {
            match locate(&change.path) {
                Ok(path) => {
                    if let Err(error) = fs::remove_dir(&path)
                        && error.kind() != io::ErrorKind::NotFound
                    {
                        report.warnings.push(format!(
                            "folder kept, it is not empty or is in use: {}",
                            change.path
                        ));
                    }
                }
                Err(why) => report.failed.push(format!("{}: {why}", change.path)),
            }
        }

        // 3. Folders that should be there.
        for change in plan.iter().filter(|c| matches!(c.after, Some(Entry::Dir))) {
            if let Err(why) = locate(&change.path)
                .and_then(|path| fs::create_dir_all(path).map_err(|e| e.to_string()))
            {
                report.failed.push(format!("{}: {why}", change.path));
            }
        }

        // 4. Files that should be there, several at a time.
        let to_write: Vec<&Change> = plan
            .iter()
            .filter(|change| matches!(change.after, Some(Entry::File { .. })))
            .collect();
        let written = parallel_map(&to_write, |change| {
            let mut late = Vec::new();
            let Some(Entry::File {
                hash,
                mtime,
                ro,
                mode,
                ..
            }) = &change.after
            else {
                return (Ok(false), late);
            };
            let same_content = matches!(&change.before, Some(Entry::File { hash: current, .. }) if current == hash);
            let done = locate(&change.path).and_then(|path| {
                if same_content {
                    if matches_known(&path, change.before.as_ref()) {
                        restore_meta(&path, *mtime, *ro, *mode).map_err(|e| e.to_string())?;
                    }
                    Ok(false)
                } else {
                    self.ensure_captured(
                        &path,
                        &change.path,
                        change.before.as_ref(),
                        scan_ns,
                        &mut late,
                    )?;
                    self.write_file(&path, hash, *mtime, *ro, *mode)?;
                    Ok(true)
                }
            });
            (done, late)
        });
        for (change, (done, late_here)) in to_write.iter().zip(written) {
            late.extend(late_here);
            match done {
                Ok(true) => report.restored += 1,
                Ok(false) => {}
                Err(why) => report.failed.push(format!("{}: {why}", change.path)),
            }
        }

        // 5. Links that should be there.
        for change in plan {
            let Some(Entry::Link { target }) = &change.after else {
                continue;
            };
            if let Err(why) = locate(&change.path)
                .and_then(|path| make_link(target, &path).map_err(|e| e.to_string()))
            {
                report.failed.push(format!("{}: {why}", change.path));
            }
        }

        // 6. Files whose old content was never saved.
        for change in plan {
            if let Some(Entry::Skipped { why, .. }) = &change.after {
                report.failed.push(format!(
                    "{}: its old content was not saved ({why})",
                    change.path
                ));
            }
        }
    }

    /// Makes sure the current content at `path` is in the store before it is
    /// deleted or replaced. `known` is what the last scan recorded there.
    fn ensure_captured(
        &self,
        path: &Path,
        rel: &str,
        known: Option<&Entry>,
        scan_ns: i64,
        late: &mut Vec<Change>,
    ) -> std::result::Result<(), String> {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("cannot be checked ({error}); left untouched")),
        };
        let file_type = meta.file_type();
        if file_type.is_dir() {
            return Ok(());
        }
        if file_type.is_symlink() {
            let target = fs::read_link(path)
                .map_err(|e| format!("link cannot be read ({e}); left untouched"))?;
            let now = Entry::Link {
                target: target.to_string_lossy().into_owned(),
            };
            if known != Some(&now) {
                late.push(Change {
                    path: rel.to_string(),
                    before: known.cloned(),
                    after: Some(now),
                });
            }
            return Ok(());
        }
        match self.capture_file(path, known, scan_ns, true, false) {
            None => Ok(()),
            Some(Entry::Skipped { why, .. }) => Err(format!(
                "its current content could not be saved ({why}); left untouched"
            )),
            Some(now) => {
                let same = matches!((known, &now), (Some(Entry::File { hash: a, .. }), Entry::File { hash: b, .. }) if a == b);
                if !same {
                    late.push(Change {
                        path: rel.to_string(),
                        before: known.cloned(),
                        after: Some(now),
                    });
                }
                Ok(())
            }
        }
    }

    fn remove_file_safely(
        &self,
        path: &Path,
        rel: &str,
        known: Option<&Entry>,
        scan_ns: i64,
        late: &mut Vec<Change>,
    ) -> std::result::Result<bool, String> {
        self.ensure_captured(path, rel, known, scan_ns, late)?;
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.to_string()),
        };
        if meta.is_dir() {
            return Err("it is a folder now; left untouched".into());
        }
        clear_readonly(path, &meta);
        let removed = if cfg!(windows) && meta.file_type().is_symlink() {
            fs::remove_dir(path).or_else(|_| fs::remove_file(path))
        } else {
            fs::remove_file(path)
        };
        removed.map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// Writes the saved content `hash` to `path` through a temporary file, so
    /// a failure never leaves a half-written file behind.
    fn write_file(
        &self,
        path: &Path,
        hash: &str,
        mtime: i64,
        ro: bool,
        mode: Option<u32>,
    ) -> std::result::Result<(), String> {
        let parent = path.parent().ok_or("it has no parent folder")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let tmp = parent.join(format!(
            "{TMP_PREFIX}{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let written = (|| -> io::Result<()> {
            let mut writer = BufWriter::new(File::create(&tmp)?);
            self.store.read_to(hash, &mut writer)?;
            writer.flush()?;
            drop(writer);
            set_mtime(&tmp, mtime)?;
            set_mode(&tmp, mode)?;
            if let Ok(meta) = fs::symlink_metadata(path) {
                if meta.is_dir() {
                    return Err(io::Error::other("a folder is in the way"));
                }
                clear_readonly(path, &meta);
            }
            fs::rename(&tmp, path)?;
            set_readonly(path, ro)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written.map_err(|e| e.to_string())
    }
}

/// True if the file at `path` still has the size and time the last scan saw.
fn matches_known(path: &Path, known: Option<&Entry>) -> bool {
    match (fs::symlink_metadata(path), known) {
        (Ok(meta), Some(Entry::File { size, mtime, .. })) => {
            meta.is_file() && meta.len() == *size && mtime_ns(&meta) == *mtime
        }
        _ => false,
    }
}
