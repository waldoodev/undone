//! Forgetting folders, and removing old save points.

use super::files::{resolve, write_json};
use super::scan::parallel_map;
use super::{CleanReport, Error, History, Result, display_path, fail};
use crate::model::{Entry, Point, Root};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

impl History {
    /// False for a save point that only belongs to a folder that is no
    /// longer protected (see `forget`). Such points are not listed.
    pub(super) fn listed(&self, point: &Point) -> bool {
        if !point.roots.is_empty() {
            return point
                .roots
                .iter()
                .any(|changes| self.config.roots.iter().any(|root| root.id == changes.root));
        }
        match &point.dir {
            // Protected again later? Then only points since then count.
            Some(dir) => self
                .config
                .roots
                .iter()
                .any(|root| root.path == *dir && root.added_ms <= point.time_ms),
            None => true,
        }
    }

    /// Stops protecting a folder. Its save points are no longer listed, and
    /// the next `clean` removes its saved copies. The folder itself is not
    /// touched.
    pub fn forget(&mut self, dir: &Path) -> Result<Root> {
        // Also works when the folder itself is already gone from the disk.
        let wanted = resolve(dir).map_err(|e| Error(format!("{}: {e}", dir.display())))?;
        let Some(index) = self
            .config
            .roots
            .iter()
            .position(|root| Path::new(&root.path) == wanted)
        else {
            return match self.root_for(dir) {
                Some(root) => fail(format!(
                    "{} is inside the protected folder {}. To stop protecting that folder, name it.",
                    dir.display(),
                    display_path(&root.path)
                )),
                None => fail(format!("{} is not a protected folder", dir.display())),
            };
        };
        let root = self.config.roots.remove(index);
        self.config.forgotten.push(root.clone());
        self.save_config()?;
        let _ = fs::remove_file(self.state_path(&root.id));
        Ok(root)
    }

    /// True for a save point that holds nothing but changes of folders that
    /// were forgotten (see `forget`), so that a clean-up may remove it.
    /// A save point of a folder this history does not know is never one:
    /// after a lost settings file nothing is thrown away.
    fn only_forgotten(&self, point: &Point) -> bool {
        let forgotten = |id: &str| self.config.forgotten.iter().any(|root| root.id == id);
        if !point.roots.is_empty() {
            return point.roots.iter().all(|changes| forgotten(&changes.root));
        }
        match &point.dir {
            Some(dir) => {
                !self.listed(point)
                    && self
                        .config
                        .forgotten
                        .iter()
                        .any(|root| root.path == *dir && root.added_ms <= point.time_ms)
            }
            None => false,
        }
    }

    /// Removes every save point before `keep_from`, and every saved copy
    /// that neither a kept save point nor a protected folder needs any
    /// more. With `dry_run`, only says what would be removed.
    pub fn clean(&mut self, keep_from: u64, dry_run: bool) -> Result<CleanReport> {
        if self.last_id == 0 {
            return fail("nothing is saved yet: protect a folder first");
        }
        let size_of = |path: &Path| fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        // At least the newest save point stays, unless it belongs to a
        // forgotten folder: save points at the old end that hold nothing
        // but forgotten folders go too.
        let mut keep_from = keep_from
            .max(self.first_id)
            .min(self.last_id.max(self.first_id));
        while keep_from <= self.last_id && self.only_forgotten(&self.load_point(keep_from)?) {
            keep_from += 1;
        }
        let mut report = CleanReport {
            dry_run,
            points_removed: keep_from - self.first_id,
            points_left: (self.last_id + 1).saturating_sub(keep_from),
            oldest_kept: keep_from,
            ..Default::default()
        };
        // What must stay: what every protected folder holds now, and both
        // sides of every change in the save points that are kept.
        let mut needed: HashSet<String> = HashSet::new();
        let mut keep = |entry: &Option<Entry>| {
            if let Some(Entry::File { hash, .. }) = entry {
                needed.insert(hash.clone());
            }
        };
        for root in &self.config.roots {
            // Written back first: a folder's state must never be older than
            // the oldest save point that is left.
            let file = self.load_state_file(&root.id)?;
            if !dry_run {
                write_json(&self.state_path(&root.id), &file, false)?;
            }
            for entry in file.entries.into_values() {
                keep(&Some(entry));
            }
        }
        // In the save points that stay, the changes of forgotten folders
        // are emptied out (a first copy of a big folder is a big file).
        let mut emptied: Vec<Point> = Vec::new();
        for id in keep_from..=self.last_id {
            let mut point = self.load_point(id)?;
            let mut changed = false;
            for changes in &mut point.roots {
                if self
                    .config
                    .forgotten
                    .iter()
                    .any(|root| root.id == changes.root)
                {
                    changed |= !changes.changes.is_empty();
                    changes.changes.clear();
                } else {
                    for change in &changes.changes {
                        keep(&change.before);
                        keep(&change.after);
                    }
                }
            }
            if changed {
                report.bytes_freed += size_of(&self.point_path(id))
                    .saturating_sub(serde_json::to_vec(&point)?.len() as u64);
                emptied.push(point);
            }
        }
        for id in self.first_id..keep_from {
            report.bytes_freed += size_of(&self.point_path(id));
        }
        let unneeded = self.store.unneeded(&needed)?;
        report.versions_removed = unneeded.len() as u64;
        report.bytes_freed += unneeded.iter().map(|(_, size)| size).sum::<u64>();
        if dry_run {
            return Ok(report);
        }
        // Remembered first: the numbers of removed save points are never
        // used again.
        self.config.points_made = self.config.points_made.max(self.last_id);
        self.save_config()?;
        // Oldest first, so that the save points that are left always form
        // one unbroken row, also if this is interrupted.
        for id in self.first_id..keep_from {
            fs::remove_file(self.point_path(id))?;
            self.first_id = id + 1;
        }
        for point in &emptied {
            write_json(&self.point_path(point.id), point, true)?;
        }
        // Where the row of save points starts now (see `open`).
        self.config.first_point = self.first_id;
        self.save_config()?;
        // The saved copies go last: a kept save point never points at a
        // copy that is gone.
        let failed = parallel_map(&unneeded, |(path, _)| fs::remove_file(path).err())
            .into_iter()
            .flatten()
            .next();
        match failed {
            Some(error) => fail(format!("a saved copy could not be removed: {error}")),
            None => Ok(report),
        }
    }
}
