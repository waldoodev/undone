//! Taking save points: by hand, on a timer, and around AI agent tasks.

use super::files::{abs_path, rel_path, resolve, write_json};
use super::read::point_info;
use super::state::{apply_forward, diff_states};
use super::{
    ASKED_MAX, Clock, History, MarkOutcome, READ_AGAIN_LIMIT, Result, SETTLE_NS, TMP_PREFIX,
    Update, fail, now_ms, now_ns,
};
use crate::model::{Entry, Point, PointKind, Root, RootChanges, StateFile};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::{fs, io};

impl History {
    /// Records a save point. Without a label, a point is only made when
    /// something changed.
    pub fn mark(&mut self, label: Option<String>, agent: Option<String>) -> Result<MarkOutcome> {
        if self.config.roots.is_empty() {
            return fail("no folder is protected yet");
        }
        let force = label.is_some();
        self.mark_inner(PointKind::Mark, label, agent, None, None, force, false)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn mark_inner(
        &mut self,
        kind: PointKind,
        label: Option<String>,
        agent: Option<String>,
        prompt: Option<String>,
        only_root: Option<&str>,
        force: bool,
        durable: bool,
    ) -> Result<MarkOutcome> {
        let mut warnings = Vec::new();
        let mut updates = Vec::new();
        let roots: Vec<Root> = self
            .config
            .roots
            .iter()
            .filter(|r| only_root.is_none_or(|id| id == r.id))
            .cloned()
            .collect();
        for root in &roots {
            let clock = Clock::start();
            let previous = self.load_state_file(&root.id)?;
            clock.lap("read the last known state");
            let scan_ns = now_ns();
            // Time to check the first copy? (Long enough after it that the
            // system has written everything to the disk, or lost it.)
            let verify = previous.check_after_ns != 0 && scan_ns >= previous.check_after_ns;
            self.read_again.store(0, Ordering::Relaxed);
            let entries = self.scan(
                root,
                &previous.entries,
                previous.scan_ns,
                durable,
                verify,
                &mut warnings,
            )?;
            let read_again = self.read_again.load(Ordering::Relaxed);
            let clock = Clock::start();
            let changes = diff_states(&previous.entries, &entries);
            clock.lap("compared with the last known state");
            let check_after_ns = match kind {
                PointKind::Baseline => scan_ns + SETTLE_NS,
                _ if verify => 0,
                _ => previous.check_after_ns,
            };
            // After a scan that read files again (the check of the first
            // copy, a state that had to be put together from the save
            // points, or files that were written just before the last
            // scan), the state is written even if nothing changed: that
            // moves the time of the last scan on. Otherwise every later
            // scan would read the same files again too.
            let checked = verify || previous.scan_ns == 0 || read_again >= READ_AGAIN_LIMIT;
            updates.push(Update {
                root: root.id.clone(),
                scan_ns,
                check_after_ns,
                checked,
                changes,
                entries,
            });
        }
        let dir = only_root
            .and_then(|id| roots.iter().find(|r| r.id == id))
            .map(|r| r.path.clone());
        self.record(kind, label, agent, prompt, dir, updates, force, warnings)
    }

    /// Writes a save point for `updates`, unless nothing changed and `force` is off.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &mut self,
        kind: PointKind,
        label: Option<String>,
        agent: Option<String>,
        prompt: Option<String>,
        dir: Option<String>,
        mut updates: Vec<Update>,
        force: bool,
        warnings: Vec<String>,
    ) -> Result<MarkOutcome> {
        if !force && updates.iter().all(|update| update.changes.is_empty()) {
            // No save point, but remember that the saved copies were checked.
            for update in updates.into_iter().filter(|update| update.checked) {
                write_json(
                    &self.state_path(&update.root),
                    &StateFile {
                        at_point: self.last_id,
                        scan_ns: update.scan_ns,
                        check_after_ns: update.check_after_ns,
                        entries: update.entries,
                    },
                    false,
                )?;
            }
            return Ok(MarkOutcome {
                point: None,
                warnings,
            });
        }
        let roots = updates
            .iter_mut()
            .filter(|update| !update.changes.is_empty())
            .map(|update| RootChanges {
                root: update.root.clone(),
                changes: std::mem::take(&mut update.changes),
            })
            .collect();
        let point = Point {
            id: self.last_id + 1,
            time_ms: now_ms(),
            kind,
            label,
            agent,
            dir,
            prompt,
            roots,
        };
        let clock = Clock::start();
        self.write_point(&point)?;
        clock.lap("wrote the save point");
        let clock = Clock::start();
        for update in updates {
            write_json(
                &self.state_path(&update.root),
                &StateFile {
                    at_point: point.id,
                    scan_ns: update.scan_ns,
                    check_after_ns: update.check_after_ns,
                    entries: update.entries,
                },
                false,
            )?;
        }
        clock.lap("wrote the new state");
        Ok(MarkOutcome {
            point: Some(point_info(&point)),
            warnings,
        })
    }

    /// Records an automatic save point of every protected folder, if anything changed.
    pub fn mark_auto(&mut self, label: Option<String>) -> Result<MarkOutcome> {
        self.mark_inner(PointKind::Auto, label, None, None, None, false, false)
    }

    /// Records a save point for the protected folder that contains `dir` only.
    pub fn mark_in(
        &mut self,
        dir: &Path,
        kind: PointKind,
        label: Option<String>,
        agent: Option<String>,
        force: bool,
    ) -> Result<MarkOutcome> {
        let root = self.need_root(dir)?;
        self.mark_inner(kind, label, agent, None, Some(&root.id), force, false)
    }

    /// The start of an AI agent's task in the protected folder that contains
    /// `dir`: a save point that is always made, and that keeps what the
    /// person asked for (`asked`, cut to `ASKED_MAX` characters) so that the
    /// changes can be held against it later.
    pub fn mark_task(
        &mut self,
        dir: &Path,
        label: String,
        asked: &str,
        agent: Option<String>,
    ) -> Result<MarkOutcome> {
        let root = self.need_root(dir)?;
        let asked = asked.trim();
        let prompt = match asked.char_indices().nth(ASKED_MAX) {
            _ if asked.is_empty() => None,
            Some((end, _)) => Some(format!("{}…", &asked[..end])),
            None => Some(asked.to_string()),
        };
        self.mark_inner(
            PointKind::Task,
            Some(label),
            agent,
            prompt,
            Some(&root.id),
            true,
            false,
        )
    }

    /// Records the current content of just these files, without looking at
    /// anything else. Whatever is not a plain file in a known folder falls
    /// back to a full scan of its protected folder. Paths outside protected
    /// folders are ignored. Nothing is recorded if nothing changed.
    pub fn mark_paths(
        &mut self,
        paths: &[PathBuf],
        kind: PointKind,
        label: Option<String>,
        agent: Option<String>,
    ) -> Result<MarkOutcome> {
        let mut warnings = Vec::new();
        let mut updates = Vec::new();
        let mut dirs = Vec::new();
        for root in self.config.roots.clone() {
            let root_path = PathBuf::from(&root.path);
            let rels: Vec<String> = paths
                .iter()
                .filter_map(|path| rel_path(&root_path, &resolve(path).ok()?))
                .collect();
            if rels.is_empty() {
                continue;
            }
            let excludes: HashSet<&str> = self
                .config
                .excludes
                .iter()
                .chain(root.excludes.iter())
                .map(|s| s.as_str())
                .collect();
            let clock = Clock::start();
            let previous = self.load_state_file(&root.id)?;
            clock.lap("read the last known state");
            let mut entries = previous.entries.clone();
            let mut full_scan = false;
            for rel in &rels {
                if rel
                    .split('/')
                    .any(|name| excludes.contains(name) || name.starts_with(TMP_PREFIX))
                {
                    continue;
                }
                let Some(path) = abs_path(&root_path, rel) else {
                    continue;
                };
                if path.starts_with(&self.dir) {
                    continue;
                }
                let parents_known = rel
                    .rmatch_indices('/')
                    .all(|(at, _)| matches!(entries.get(&rel[..at]), Some(Entry::Dir)));
                let was_dir = matches!(entries.get(rel), Some(Entry::Dir));
                let captured = match fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_file() && parents_known && !was_dir => self.capture_file(
                        &path,
                        previous.entries.get(rel),
                        previous.scan_ns,
                        false,
                        false,
                    ),
                    Err(error)
                        if error.kind() == io::ErrorKind::NotFound && parents_known && !was_dir =>
                    {
                        entries.remove(rel);
                        continue;
                    }
                    _ => None,
                };
                match captured {
                    Some(entry) => {
                        if let Entry::Skipped { why, .. } = &entry {
                            warnings.push(format!("not saved ({why}): {rel}"));
                        }
                        entries.insert(rel.clone(), entry);
                    }
                    None => {
                        full_scan = true;
                        break;
                    }
                }
            }
            let mut scan_ns = previous.scan_ns;
            if full_scan {
                scan_ns = now_ns();
                entries = self.scan(
                    &root,
                    &previous.entries,
                    previous.scan_ns,
                    false,
                    false,
                    &mut warnings,
                )?;
            }
            let changes = diff_states(&previous.entries, &entries);
            updates.push(Update {
                root: root.id.clone(),
                scan_ns,
                check_after_ns: previous.check_after_ns,
                checked: false,
                changes,
                entries,
            });
            dirs.push(root.path.clone());
        }
        let dir = if dirs.len() == 1 { dirs.pop() } else { None };
        self.record(kind, label, agent, None, dir, updates, false, warnings)
    }

    /// Records changes that were found outside a normal scan.
    pub(super) fn commit_changes(
        &mut self,
        kind: PointKind,
        label: String,
        roots: Vec<RootChanges>,
    ) -> Result<u64> {
        let mut states = Vec::new();
        for changes in &roots {
            let mut file = self.load_state_file(&changes.root)?;
            apply_forward(&mut file.entries, &changes.changes);
            states.push((changes.root.clone(), file));
        }
        let point = Point {
            id: self.last_id + 1,
            time_ms: now_ms(),
            kind,
            label: Some(label),
            agent: None,
            dir: None,
            prompt: None,
            roots,
        };
        self.write_point(&point)?;
        for (root_id, mut file) in states {
            file.at_point = point.id;
            write_json(&self.state_path(&root_id), &file, false)?;
        }
        Ok(point.id)
    }
}
