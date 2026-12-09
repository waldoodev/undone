//! Looking into the history: the log, what changed between two save
//! points, and what a file used to contain.

use super::state::diff_states;
use super::{
    Counts, DiffItem, FileVersion, History, PointInfo, Result, RootDiff, display_path, fail,
};
use crate::model::{Change, ChangeKind, Entry, Point};
use std::collections::BTreeMap;
use std::path::Path;

impl History {
    /// Every saved version of one file, newest first.
    pub fn file_history(&self, path: &Path) -> Result<(String, Vec<FileVersion>)> {
        let Some((root_id, rel)) = self
            .resolve_filters(&[path.to_path_buf()])?
            .into_iter()
            .next()
        else {
            return fail(format!(
                "{} is not inside a protected folder",
                path.display()
            ));
        };
        let mut versions = Vec::new();
        for id in (self.first_id..=self.last_id).rev() {
            let point = self.load_point(id)?;
            for change in point
                .roots
                .iter()
                .filter(|changes| changes.root == root_id)
                .flat_map(|changes| changes.changes.iter())
            {
                if change.path == rel && !change.is_dir() && change.kind() != ChangeKind::Touched {
                    let size = match &change.after {
                        Some(Entry::File { size, .. }) => Some(*size),
                        _ => None,
                    };
                    versions.push(FileVersion {
                        point: point_info(&point),
                        what: change.kind(),
                        size,
                    });
                }
            }
        }
        Ok((rel, versions))
    }

    /// The oldest kept save point that is not older than `time_ms`
    /// (the newest one, if all are older).
    pub fn first_point_since(&self, time_ms: i64) -> Result<u64> {
        let (mut low, mut high) = (self.first_id, self.last_id);
        while low < high {
            let middle = low + (high - low) / 2;
            if self.load_point(middle)?.time_ms >= time_ms {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        Ok(low)
    }

    /// The oldest save point that is kept.
    pub fn first_point(&self) -> u64 {
        self.first_id
    }

    /// Newest save points first.
    /// Every difference between save point `since` (0 = before anything was
    /// saved) and save point `until` (`None` = what is on disk now), per
    /// protected folder. Folders without differences are left out.
    pub fn compare(&self, since: u64, until: Option<u64>) -> Result<Vec<RootDiff>> {
        if since > self.last_id || until.is_some_and(|until| until > self.last_id) {
            return fail("there is no such save point");
        }
        let mut out = Vec::new();
        if let Some(until) = until {
            // Between two save points: put together what the save points in
            // between recorded. That only reads those few, however long the
            // history is. Per path: how it was before the first of them, and
            // how it was after the last.
            if since + 1 < self.first_id {
                return fail(format!(
                    "save point #{since} was cleaned up; the oldest one kept is #{}",
                    self.first_id
                ));
            }
            let mut merged: BTreeMap<String, BTreeMap<String, Change>> = BTreeMap::new();
            for id in since + 1..=until {
                for changes in self.load_point(id)?.roots {
                    let paths = merged.entry(changes.root).or_default();
                    for change in changes.changes {
                        match paths.get_mut(&change.path) {
                            Some(known) => known.after = change.after,
                            None => {
                                paths.insert(change.path.clone(), change);
                            }
                        }
                    }
                }
            }
            for root in &self.config.roots {
                let changes: Vec<Change> = merged
                    .remove(&root.id)
                    .unwrap_or_default()
                    .into_values()
                    .filter(|change| {
                        change.before != change.after && change.kind() != ChangeKind::Touched
                    })
                    .collect();
                if !changes.is_empty() {
                    out.push(RootDiff {
                        root: display_path(&root.path),
                        root_path: root.path.clone(),
                        changes,
                    });
                }
            }
            return Ok(out);
        }
        let mut warnings = Vec::new();
        for root in &self.config.roots {
            let then = self.state_at(&root.id, since)?;
            let now = self.look(root, &mut warnings)?;
            let changes: Vec<Change> = diff_states(&then, &now)
                .into_iter()
                .filter(|change| change.kind() != ChangeKind::Touched)
                .collect();
            if !changes.is_empty() {
                out.push(RootDiff {
                    root: display_path(&root.path),
                    root_path: root.path.clone(),
                    changes,
                });
            }
        }
        Ok(out)
    }

    /// The listed save points after number `after`, oldest first.
    pub fn log_after(&self, after: u64) -> Result<Vec<PointInfo>> {
        let mut points = Vec::new();
        for id in self.first_id.max(after + 1)..=self.last_id {
            let point = self.load_point(id)?;
            if self.listed(&point) {
                points.push(point_info(&point));
            }
        }
        Ok(points)
    }

    /// The saved content with this hash.
    pub fn read_blob(&self, hash: &str) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.store.read_to(hash, &mut out)?;
        Ok(out)
    }

    /// What one save point changed, file by file.
    pub fn point_changes(&self, id: u64) -> Result<Vec<DiffItem>> {
        let point = self.load_point(self.check_target(Some(id))?)?;
        let mut items = Vec::new();
        for changes in &point.roots {
            let root = self
                .config
                .roots
                .iter()
                .find(|root| root.id == changes.root)
                .map(|root| display_path(&root.path))
                .unwrap_or_else(|| changes.root.clone());
            for change in changes
                .changes
                .iter()
                .filter(|change| change.kind() != ChangeKind::Touched)
            {
                items.push(DiffItem {
                    root: root.clone(),
                    path: change.path.clone(),
                    kind: change.kind(),
                    is_dir: change.is_dir(),
                });
            }
        }
        Ok(items)
    }

    /// The content of a file at save point `point`, in the protected folder
    /// `root` (as `display_path` shows it). `None` when the file did not
    /// exist then (or `point` is 0, before the first save point).
    pub fn content_at(
        &self,
        root: &str,
        rel: &str,
        point: u64,
        limit: u64,
    ) -> Result<Option<Vec<u8>>> {
        let Some(root) = self
            .config
            .roots
            .iter()
            .find(|r| display_path(&r.path) == root)
        else {
            return fail("unknown protected folder");
        };
        if point == 0 {
            return Ok(None);
        }
        if point > self.last_id {
            return fail(format!("there is no save point #{point}"));
        }
        let state = self.state_at(&root.id, point)?;
        match state.get(rel) {
            Some(Entry::File { hash, size, .. }) => {
                if *size > limit {
                    return fail(format!("too large to show ({size} bytes)"));
                }
                let mut out = Vec::new();
                self.store.read_to(hash, &mut out)?;
                Ok(Some(out))
            }
            Some(Entry::Skipped { why, .. }) => fail(format!("this version was not saved ({why})")),
            _ => Ok(None),
        }
    }

    pub fn log(&self, limit: usize) -> Result<Vec<PointInfo>> {
        let mut points = Vec::new();
        for id in (self.first_id..=self.last_id).rev() {
            if points.len() >= limit {
                break;
            }
            let point = self.load_point(id)?;
            if self.listed(&point) {
                points.push(point_info(&point));
            }
        }
        Ok(points)
    }

    /// What differs on disk now compared with save point `since` (default:
    /// the last one). Does not record anything.
    pub fn diff(&self, since: Option<u64>) -> Result<(u64, Vec<DiffItem>, Vec<String>)> {
        self.diff_in(since, None, None)
    }

    /// What changed between save point `since` (default: the last one) and
    /// save point `until` (default: what is on disk now), in every protected
    /// folder or only in the one that contains `dir`.
    pub fn diff_in(
        &self,
        since: Option<u64>,
        until: Option<u64>,
        dir: Option<&Path>,
    ) -> Result<(u64, Vec<DiffItem>, Vec<String>)> {
        let since = self.check_target(since)?;
        let until = match until {
            Some(until) => Some(self.check_target(Some(until))?),
            None => None,
        };
        let only = match dir {
            Some(dir) => Some(self.need_root(dir)?.id),
            None => None,
        };
        let mut items = Vec::new();
        let mut warnings = Vec::new();
        for root in self
            .config
            .roots
            .iter()
            .filter(|root| only.as_ref().is_none_or(|id| *id == root.id))
        {
            let then = self.state_at(&root.id, since)?;
            let now = match until {
                Some(until) => self.state_at(&root.id, until)?,
                None => self.look(root, &mut warnings)?,
            };
            for change in diff_states(&then, &now) {
                if change.kind() != ChangeKind::Touched {
                    items.push(DiffItem {
                        root: display_path(&root.path),
                        path: change.path.clone(),
                        kind: change.kind(),
                        is_dir: change.is_dir(),
                    });
                }
            }
        }
        Ok((since, items, warnings))
    }
}

pub(super) fn point_info(point: &Point) -> PointInfo {
    let mut counts = Counts::default();
    let mut changed_in = Vec::new();
    for root in &point.roots {
        let before = counts.added + counts.modified + counts.deleted;
        // Git's own files count as one changed thing per `.git` folder, the
        // way they are shown. Otherwise a `git gc`, which removes hundreds of
        // them, would look like a runaway program.
        let mut git: BTreeMap<&str, ChangeKind> = BTreeMap::new();
        for change in root.changes.iter().filter(|c| !c.is_dir()) {
            let kind = change.kind();
            if kind == ChangeKind::Touched {
                continue;
            }
            if let Some((git_dir, rest)) = crate::model::git_internal(&change.path) {
                let seen = git.entry(git_dir).or_insert(ChangeKind::Modified);
                if rest == "HEAD" {
                    *seen = kind; // the repository itself appeared or is gone
                }
                continue;
            }
            match kind {
                ChangeKind::Added => counts.added += 1,
                ChangeKind::Modified => counts.modified += 1,
                ChangeKind::Deleted => counts.deleted += 1,
                ChangeKind::Touched => {}
            }
        }
        for kind in git.values() {
            match kind {
                ChangeKind::Added => counts.added += 1,
                ChangeKind::Deleted => counts.deleted += 1,
                _ => counts.modified += 1,
            }
        }
        if counts.added + counts.modified + counts.deleted > before {
            changed_in.push(root.root.clone());
        }
    }
    PointInfo {
        id: point.id,
        time_ms: point.time_ms,
        kind: point.kind,
        label: point.label.clone(),
        agent: point.agent.clone(),
        dir: point.dir.as_deref().map(display_path),
        counts,
        changed_in,
    }
}
