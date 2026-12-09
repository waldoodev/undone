//! Steps: save points that belong together, shown as one line each.

use super::theme::{BLUE, CYAN, DIM, GREEN, ORANGE, PURPLE, YELLOW};
use crate::engine::{PointInfo, TASK_END};
use crate::model::PointKind;
use ratatui::style::Color;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaskKind {
    /// Changes on disk that no save point has seen yet.
    Unsaved,
    /// An AI agent's task.
    Agent,
    /// Changes made by the person (or seen by the watcher).
    Yours,
    /// An undo or redo.
    Undo,
    /// The first copy of a protected folder.
    Start,
    /// A moment the person gave a name to, to find it and go back to it.
    Named,
}

/// One step of the history: a stretch of save points that belong together.
#[derive(Clone, Debug)]
pub struct Task {
    pub kind: TaskKind,
    /// The state before the step.
    pub since: u64,
    /// The state after it (`None` = what is on disk now).
    pub until: Option<u64>,
    pub title: String,
    pub agent: Option<String>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
    pub saves: usize,
    /// Many files were changed or deleted at once.
    pub alarm: bool,
}

pub(super) type TaskKey = (u64, Option<u64>);

impl Task {
    pub(super) fn key(&self) -> TaskKey {
        (self.since, self.until)
    }

    /// A save point Undone made itself (its setup wrote the agents'
    /// settings): neither the person's work nor an agent's.
    pub(super) fn by_undone(&self) -> bool {
        self.kind == TaskKind::Yours && self.agent.as_deref() == Some("Undone")
    }

    pub(super) fn tag(&self) -> (&'static str, Color) {
        match self.kind {
            TaskKind::Unsaved => (" NOW ", YELLOW),
            TaskKind::Agent => (" AI  ", PURPLE),
            TaskKind::Yours if self.by_undone() => (" SET ", DIM),
            TaskKind::Yours => (" YOU ", BLUE),
            TaskKind::Undo => (" <<  ", ORANGE),
            TaskKind::Start => (" NEW ", GREEN),
            TaskKind::Named => (" PIN ", CYAN),
        }
    }

    pub(super) fn who(&self) -> String {
        match self.kind {
            TaskKind::Agent => self.agent.clone().unwrap_or_else(|| "AI agent".into()),
            TaskKind::Yours if self.by_undone() => "Undone's own setup".into(),
            TaskKind::Yours => self.agent.clone().unwrap_or_else(|| "you".into()),
            TaskKind::Unsaved => "not saved yet".into(),
            TaskKind::Undo => "undo".into(),
            TaskKind::Start => "first copy".into(),
            TaskKind::Named => "a version you named".into(),
        }
    }
}

/// Groups save points (oldest first) into steps (oldest first).
pub fn group_tasks(points: &[PointInfo], alarm_files: usize) -> Vec<Task> {
    // Saves closer together than this are one version.
    const BURST_MS: i64 = 2 * 60 * 1000;
    // Changes without a name on them this long after an agent's last save
    // are the person's own again.
    const IDLE_MS: i64 = 15 * 60 * 1000;
    let mut tasks: Vec<Task> = Vec::new();
    let mut open: Option<usize> = None;
    // The open step is an agent's task, and the agent said it was done.
    let mut ended = false;
    // The kind of the save point before this one.
    let mut last: Option<PointKind> = None;
    let new_task = |kind: TaskKind, since: u64, point: &PointInfo, title: String| Task {
        kind,
        since,
        until: Some(point.id),
        title,
        agent: point.agent.clone(),
        start_ms: point.time_ms,
        end_ms: point.time_ms,
        added: 0,
        modified: 0,
        deleted: 0,
        saves: 0,
        alarm: false,
    };
    let add = |task: &mut Task, point: &PointInfo| {
        task.until = Some(point.id);
        task.end_ms = point.time_ms;
        task.added += point.counts.added;
        task.modified += point.counts.modified;
        task.deleted += point.counts.deleted;
        task.saves += 1;
        task.alarm |= point.is_mass_change(alarm_files);
    };
    let changed =
        |point: &PointInfo| point.counts.added + point.counts.modified + point.counts.deleted > 0;
    for point in points {
        match point.kind {
            PointKind::Baseline => {
                let title = match point
                    .label
                    .as_deref()
                    .and_then(|label| label.strip_prefix("protect "))
                {
                    Some(path) => format!(
                        "Started protecting {}",
                        path.trim_end_matches(['/', '\\'])
                            .rsplit(['/', '\\'])
                            .next()
                            .unwrap_or(path)
                    ),
                    None => point
                        .label
                        .clone()
                        .unwrap_or_else(|| "Started protecting".into()),
                };
                let mut task = new_task(TaskKind::Start, point.id - 1, point, title);
                add(&mut task, point);
                task.alarm = false;
                tasks.push(task);
                open = None;
            }
            PointKind::Undo => {
                // The label says which state was put back; say it in terms of steps.
                let target = point
                    .label
                    .as_deref()
                    .and_then(|label| label.rsplit('#').next())
                    .and_then(|number| number.trim().parse::<u64>().ok());
                // Back to a moment that has a name: say the name.
                let named = target.and_then(|target| {
                    tasks
                        .iter()
                        .rev()
                        .find(|task| task.kind == TaskKind::Named && task.since == target)
                });
                let title = match target {
                    Some(_) if named.is_some() => {
                        format!("Went back to: {}", named.map_or("", |task| &task.title))
                    }
                    Some(target) => match tasks.iter().rev().find(|task| task.since == target) {
                        Some(task) if task.kind == TaskKind::Undo => {
                            "Brought back what was undone".to_string()
                        }
                        Some(task) => format!("Took back: {}", task.title),
                        None => format!("Went back to save point #{target}"),
                    },
                    None => "Went back".to_string(),
                };
                let mut task = new_task(TaskKind::Undo, point.id - 1, point, title);
                task.agent = None;
                add(&mut task, point);
                task.alarm = false;
                tasks.push(task);
                open = None;
            }
            PointKind::Task => {
                // Whatever changed before the prompt was the person's own work.
                if changed(point) {
                    match open {
                        Some(index) if tasks[index].kind == TaskKind::Yours => {
                            add(&mut tasks[index], point)
                        }
                        _ => {
                            let mut task = new_task(
                                TaskKind::Yours,
                                point.id - 1,
                                point,
                                "Your own changes".into(),
                            );
                            task.agent = None;
                            add(&mut task, point);
                            tasks.push(task);
                        }
                    }
                }
                tasks.push(new_task(
                    TaskKind::Agent,
                    point.id,
                    point,
                    point
                        .label
                        .clone()
                        .unwrap_or_else(|| "AI agent task".into()),
                ));
                open = Some(tasks.len() - 1);
                ended = false;
            }
            PointKind::Mark | PointKind::Auto | PointKind::PreUndo => {
                // A moment the person named (`undone mark "..."`, or m in
                // the window): a row of its own, so it can be found and gone
                // back to. Whatever was saved with it had changed before.
                if point.kind == PointKind::Mark
                    && point.agent.is_none()
                    && let Some(name) = point
                        .label
                        .as_deref()
                        .filter(|label| !label.starts_with("Undone "))
                {
                    if changed(point) {
                        match open {
                            Some(index)
                                if tasks[index].kind == TaskKind::Yours
                                    || (tasks[index].kind == TaskKind::Agent
                                        && !ended
                                        && point.time_ms - tasks[index].end_ms < IDLE_MS) =>
                            {
                                add(&mut tasks[index], point)
                            }
                            _ => {
                                let mut task = new_task(
                                    TaskKind::Yours,
                                    point.id - 1,
                                    point,
                                    "Your own changes".into(),
                                );
                                add(&mut task, point);
                                tasks.push(task);
                            }
                        }
                    }
                    tasks.push(new_task(TaskKind::Named, point.id, point, name.to_string()));
                    open = None;
                    last = Some(point.kind);
                    continue;
                }
                // A save point with an agent's name on it is the agent's.
                let by_agent = point.agent.is_some() && point.kind != PointKind::PreUndo;
                let is_end = by_agent && point.label.as_deref() == Some(TASK_END);
                // Inside an AI agent's task: part of that task. Once the
                // agent said it was done, only what carries its name is
                // (it went on); the rest is the person's own work again
                // (a save point that changed nothing starts no step).
                // An agent that never says it is done (one that only follows
                // the rules in AGENTS.md) is taken to be done when nothing
                // was saved for a while.
                if let Some(index) = open
                    && tasks[index].kind == TaskKind::Agent
                    && (by_agent
                        || !changed(point)
                        || (!ended && point.time_ms - tasks[index].end_ms < IDLE_MS))
                {
                    add(&mut tasks[index], point);
                    ended = if by_agent { is_end } else { ended };
                    last = Some(point.kind);
                    continue;
                }
                // The agent's work with no task before it (its session began
                // before Undone was connected): still the agent's step.
                if by_agent {
                    let title = point
                        .label
                        .as_deref()
                        .filter(|_| !is_end)
                        .map(titled)
                        .unwrap_or_else(|| "AI agent task".into());
                    let mut task = new_task(TaskKind::Agent, point.id - 1, point, title);
                    add(&mut task, point);
                    tasks.push(task);
                    open = Some(tasks.len() - 1);
                    ended = is_end;
                    last = Some(point.kind);
                    continue;
                }
                // Your own saves: one version per burst of saving, so each
                // version can be seen with its time and brought back.
                let joins = point.kind == PointKind::Auto
                    && last == Some(PointKind::Auto)
                    && open.is_some_and(|index| {
                        let task = &tasks[index];
                        task.kind == TaskKind::Yours && point.time_ms - task.end_ms < BURST_MS
                    });
                if joins {
                    let index = open.expect("a step is open");
                    if let Some(label) = &point.label {
                        tasks[index].title = titled(label);
                    }
                    add(&mut tasks[index], point);
                } else {
                    let title = point
                        .label
                        .as_deref()
                        .filter(|_| point.kind != PointKind::PreUndo)
                        .map(titled)
                        .unwrap_or_else(|| "Your own changes".into());
                    let mut task = new_task(TaskKind::Yours, point.id - 1, point, title);
                    // Undone's own save points (the setup) say so.
                    task.agent = point
                        .label
                        .as_deref()
                        .filter(|label| label.starts_with("Undone "))
                        .map(|_| "Undone".to_string());
                    add(&mut task, point);
                    tasks.push(task);
                    open = Some(tasks.len() - 1);
                }
            }
        }
        last = Some(point.kind);
    }
    // A request that changed nothing (a question, a look around) is no
    // version: there is nothing to see in it and nothing to undo.
    tasks.retain(|task| {
        task.kind != TaskKind::Agent || task.added + task.modified + task.deleted > 0
    });
    tasks
}

/// A save point's label as a version's title: "changed: a.txt" becomes
/// "Changed: a.txt".
fn titled(label: &str) -> String {
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Your own changes".into(),
    }
}
