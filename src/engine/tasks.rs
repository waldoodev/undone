//! AI agent tasks: what was asked for, and where a task ends.

use super::read::point_info;
use super::{Asked, EARLIER_MS, History, PointInfo, Result, TASKS_BACK, fail};
use crate::model::{ChangeKind, Point, PointKind};
use std::path::Path;

/// What "undo that" refers to (see `History::undo_that`).
#[derive(Debug)]
pub enum UndoThat {
    /// The last task that changed something: go back to its start.
    Task(PointInfo),
    /// The last thing that changed the files was an undo (this save point),
    /// and nothing has changed since.
    AlreadyUndone(u64),
    /// No task has changed anything.
    Nothing,
}

impl UndoThat {
    /// The task to go back to, or why there is none.
    pub fn task(self) -> Result<PointInfo> {
        match self {
            UndoThat::Task(task) => Ok(task),
            UndoThat::AlreadyUndone(point) => fail(format!(
                "nothing to undo: the last change to the files here was itself an undo (save point #{point}), and nothing has changed since. \
                 A redo takes that undo back; to go back further, name a save point"
            )),
            UndoThat::Nothing => fail(
                "nothing to undo: no AI agent task has changed a file in this folder. \
                 To go back to a certain save point, name it",
            ),
        }
    }
}

impl History {
    /// What the person asked for at the start of AI agent task `id`, and
    /// what they asked for shortly before it in the same folder (oldest
    /// first, at most three): a task like "yes, do that" only makes sense
    /// next to those.
    pub fn task_asked(&self, id: u64) -> Result<Asked> {
        let point = self.load_point(self.check_target(Some(id))?)?;
        if point.kind != PointKind::Task {
            return fail(format!(
                "save point #{id} is not the start of an AI agent task; see: undone tasks"
            ));
        }
        let words = |point: Point| point.prompt.or(point.label).unwrap_or_default();
        let (dir, mut time_ms) = (point.dir.clone(), point.time_ms);
        let mut earlier = Vec::new();
        // Only a short way back: older requests say little about this one.
        for before in (self.first_id..id).rev().take(400) {
            let Ok(other) = self.load_point(before) else {
                break;
            };
            if other.kind == PointKind::Baseline || time_ms - other.time_ms > EARLIER_MS {
                break;
            }
            if other.kind == PointKind::Task && other.dir == dir {
                time_ms = other.time_ms;
                earlier.push(words(other));
                if earlier.len() == 3 {
                    break;
                }
            }
        }
        earlier.retain(|text| !text.is_empty());
        earlier.reverse();
        Ok(Asked {
            task: words(point),
            earlier,
        })
    }

    /// The last save point of the AI agent task that began at `id`: the one
    /// before the next task in the same folder, or before the next undo.
    /// `None`: nothing of that kind came after it, so the task runs up to
    /// what is on disk now.
    ///
    /// When the agent said it was done (a `TASK_END` save point), the task
    /// ends there: what the person changes afterwards is not the agent's.
    /// If the agent then goes on (asked to fix something), so does the task.
    pub fn task_end(&self, id: u64) -> Result<Option<u64>> {
        let dir = self.load_point(self.check_target(Some(id))?)?.dir;
        // The last save point that is the agent's, once it said it was done.
        let mut done_at = None;
        for later in id + 1..=self.last_id {
            let point = self.load_point(later)?;
            if point.kind == PointKind::Undo || (point.kind == PointKind::Task && point.dir == dir)
            {
                return Ok(Some(done_at.unwrap_or(later - 1)));
            }
            if point.dir != dir {
                continue;
            }
            if point.agent.is_some() {
                done_at = (point.label.as_deref() == Some(super::TASK_END)).then_some(later);
            }
        }
        Ok(done_at)
    }

    /// What "undo that" means in the protected folder that contains `dir`.
    ///
    /// Not simply the last task: the request to undo is a task of its own,
    /// and nothing has changed in it yet. So this walks back from now to
    /// the first thing that changed a file. If that was a task, the task is
    /// meant. If it was an undo, the work is gone already, and undoing
    /// "again" must neither bring it back nor take an older task with it.
    pub fn undo_that(&self, dir: &Path) -> Result<UndoThat> {
        let root = self.need_root(dir)?;
        if self.last_id == 0 || self.first_id > self.last_id {
            return Ok(UndoThat::Nothing);
        }
        // What no save point holds yet belongs to the task that is running.
        let mut work = self
            .compare(self.last_id, None)?
            .iter()
            .any(|diff| diff.root_path == root.path);
        let mut tasks = 0;
        for id in (self.first_id..=self.last_id).rev() {
            let point = self.load_point(id)?;
            if !self.listed(&point) {
                continue;
            }
            let changed = point.roots.iter().any(|changes| {
                changes.root == root.id
                    && changes
                        .changes
                        .iter()
                        .any(|change| change.kind() != ChangeKind::Touched)
            });
            match point.kind {
                PointKind::Task if point.dir.as_ref() == Some(&root.path) => {
                    if work {
                        return Ok(UndoThat::Task(point_info(&point)));
                    }
                    tasks += 1;
                    if tasks == TASKS_BACK {
                        break;
                    }
                }
                PointKind::Undo if changed && !work => return Ok(UndoThat::AlreadyUndone(id)),
                PointKind::Baseline if changed => break,
                _ => {}
            }
            // What a task's own save point holds changed before it began,
            // so it counts for the task before.
            work |= changed;
        }
        Ok(UndoThat::Nothing)
    }

    /// The task whose changes are shown when none is named: the one
    /// `undo_that` would undo, or else the last one.
    pub fn task_to_show(&self, dir: &Path) -> Result<Option<PointInfo>> {
        match self.undo_that(dir)? {
            UndoThat::Task(task) => Ok(Some(task)),
            _ => self.last_task(Some(dir)),
        }
    }

    /// The start of the last AI agent task, in the protected folder that
    /// contains `dir` (or anywhere).
    pub fn last_task(&self, dir: Option<&Path>) -> Result<Option<PointInfo>> {
        let wanted = match dir {
            Some(dir) => Some(self.need_root(dir)?.path),
            None => None,
        };
        for id in (self.first_id..=self.last_id).rev() {
            let point = self.load_point(id)?;
            if point.kind == PointKind::Task
                && (wanted.is_none() || point.dir == wanted)
                && self.listed(&point)
            {
                return Ok(Some(point_info(&point)));
            }
        }
        Ok(None)
    }
}
