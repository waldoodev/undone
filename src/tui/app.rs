//! What the window knows and what it can do: load the history, open the
//! lines of a file, undo, redo, watch the folders, ask a model.

use super::rows::{Filter, Row, RowKind, build_rows, step_report, warns, welcome_rows};
use super::steps::{Task, TaskKind, group_tasks};
use super::text::{cut, cut_left, when};
use super::theme::{CYAN, DIM, GREEN, LINE, ORANGE, PANEL, PURPLE, RED, TEXT, YELLOW};
use super::{Action, App, DiffView, Focus, Mood, ON_TASK_TITLE, Popup};
use crate::analyze::{Category, FileChange, Report, Risk};
use crate::engine::{Asked, History, PointInfo, Result};
use crate::{ai, analyze, ontask, watch};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

impl App {
    pub fn new(home: PathBuf, sandbox: Option<PathBuf>) -> App {
        let mut app = App {
            home,
            sandbox,
            tasks: Vec::new(),
            selected: 0,
            task_scroll: 0,
            reports: HashMap::new(),
            filter: Filter::All,
            rows: Vec::new(),
            rows_for: None,
            rows_dirty: true,
            row: 0,
            row_scroll: 0,
            diff: None,
            focus: Focus::Tasks,
            popup: None,
            tick: 0,
            mood: None,
            greeting_until: 0,
            sweep: Some(0),
            toast: None,
            watcher: false,
            newer: None,
            explaining: None,
            ai: None,
            decider: None,
            alarm_files: 25,
            roots: Vec::new(),
            points: 0,
            stored_bytes: 0,
            last_refresh: Instant::now(),
            refresh_cost: Duration::ZERO,
            infos: Vec::new(),
            root_ids: Vec::new(),
            mouse: None,
            zones: Vec::new(),
            tasks_area: Rect::default(),
            right_area: Rect::default(),
            start: None,
            setup: None,
            project: None,
            quit: false,
        };
        app.refresh(true);
        app
    }

    pub(super) fn open(&self) -> Result<History> {
        History::open(&self.home, self.sandbox.as_deref())
    }

    pub(super) fn say(&mut self, text: impl Into<String>, color: Color) {
        self.toast = Some((text.into(), color, self.tick + 60));
    }

    pub(super) fn set_mood(&mut self, mood: Mood, ticks: u64) {
        self.mood = Some((mood, self.tick + ticks));
    }

    pub(super) fn current(&self) -> Option<&Task> {
        self.tasks.get(self.selected)
    }

    /// Reloads the history. With `look_at_disk`, also looks for changes not saved yet.
    pub fn refresh(&mut self, look_at_disk: bool) {
        let started = Instant::now();
        self.last_refresh = started;
        let history = match self.open() {
            Ok(history) => history,
            Err(error) => {
                self.say(format!("Cannot open the history: {error}"), RED);
                return;
            }
        };
        let keep = self.current().map(Task::key);
        // A save point never changes once it is written, so only the new
        // ones are read (and the ones a clean-up removed are dropped).
        let ends = |infos: &[PointInfo]| {
            (
                infos.first().map(|info| info.id),
                infos.last().map(|info| info.id),
            )
        };
        let known = ends(&self.infos);
        // Other folders than last time, or a history that was started over:
        // nothing read so far can be trusted.
        let root_ids: Vec<String> = history
            .config
            .roots
            .iter()
            .map(|root| root.id.clone())
            .collect();
        let mut history_changed = self.roots.is_empty();
        if root_ids != self.root_ids
            || self
                .infos
                .last()
                .is_some_and(|info| info.id > history.last_point())
        {
            self.infos.clear();
            self.reports.clear();
            self.root_ids = root_ids;
            history_changed = true;
        }
        let oldest = history.first_point();
        self.infos.retain(|info| info.id >= oldest);
        let after = self.infos.last().map(|info| info.id).unwrap_or(0);
        self.infos
            .extend(history.log_after(after).unwrap_or_default());
        // With one project picked: its own save points, and those that
        // cover several folders at once, unless all they changed was in
        // other projects (an undo there is no step here).
        let picked = self.project.as_ref().and_then(|project| {
            history
                .config
                .roots
                .iter()
                .find(|root| crate::engine::display_path(&root.path) == *project)
                .map(|root| root.id.clone())
        });
        let points: Vec<PointInfo> = self
            .infos
            .iter()
            .filter(|info| match (&self.project, &info.dir) {
                (Some(project), Some(dir)) => dir == project,
                (Some(_), None) => {
                    info.changed_in.is_empty()
                        || picked
                            .as_ref()
                            .is_none_or(|id| info.changed_in.contains(id))
                }
                _ => true,
            })
            .cloned()
            .collect();
        self.alarm_files = history.config.alarm_files;
        self.ai = history.config.ai.clone();
        self.decider = history.config.decider.clone();
        // Adding up the saved copies means walking through all of them:
        // only when the history changed.
        if (history_changed || ends(&self.infos) != known)
            && let Ok(status) = history.status()
        {
            self.roots = status.roots.iter().map(|root| root.path.clone()).collect();
            self.points = status.points;
            self.stored_bytes = status.stored_bytes;
            self.watcher = watch::running(&self.home);
            self.newer = crate::update::known_newer(&self.home);
        }
        let mut tasks = group_tasks(&points, self.alarm_files);
        let had_unsaved = self
            .tasks
            .first()
            .is_some_and(|task| task.kind == TaskKind::Unsaved);
        let mut unsaved = None;
        if look_at_disk && history.last_point() > 0 {
            self.reports.remove(&(history.last_point(), None));
            if let Ok(mut diffs) = history.compare(history.last_point(), None)
                && {
                    if let Some(project) = &self.project {
                        diffs.retain(|diff| &diff.root == project);
                    }
                    !diffs.is_empty()
                }
            {
                let report = analyze::analyze(&history, &diffs);
                let mut task = Task {
                    kind: TaskKind::Unsaved,
                    since: history.last_point(),
                    until: None,
                    title: "Changes that are not saved yet".into(),
                    agent: None,
                    start_ms: points.last().map(|point| point.time_ms).unwrap_or(0),
                    end_ms: crate::engine::now_ms(),
                    added: report.count(Category::Added),
                    modified: report.count(Category::Modified) + report.count(Category::Renamed),
                    deleted: report.count(Category::Deleted),
                    saves: 0,
                    alarm: false,
                };
                task.alarm = task.modified + task.deleted >= self.alarm_files.max(1);
                self.reports.insert(task.key(), report);
                unsaved = Some(task);
            }
        } else if had_unsaved {
            unsaved = self.tasks.first().cloned();
        }
        tasks.reverse();
        if let Some(task) = unsaved {
            tasks.insert(0, task);
        }
        self.tasks = tasks;
        self.selected = keep
            .and_then(|key| {
                self.tasks
                    .iter()
                    .position(|task| task.key() == key || (key.1.is_none() && task.until.is_none()))
            })
            .unwrap_or(0);
        self.rows_dirty = true;
        if look_at_disk {
            // Looking at a big folder takes a moment; the bigger it is, the
            // less often the window looks by itself.
            self.refresh_cost = started.elapsed();
        }
        self.last_refresh = Instant::now();
    }

    /// The report for the selected step, worked out once and kept.
    pub(super) fn report(&mut self) -> Option<&Report> {
        let task = self.current()?.clone();
        if !self.reports.contains_key(&task.key()) {
            let history = self.open().ok()?;
            let report = step_report(&history, &task, self.project.as_deref())?;
            self.reports.insert(task.key(), report);
        }
        self.reports.get(&task.key())
    }

    /// How many (critical, worth-a-look) things a step has.
    pub(super) fn risk_of(&self, task: &Task) -> (usize, usize) {
        if !warns(task.kind) {
            return (0, 0);
        }
        let (critical, check) = match self.reports.get(&task.key()) {
            Some(report) => (
                report.risk_count(Risk::Critical),
                report.risk_count(Risk::Check),
            ),
            None => (0, 0),
        };
        (critical + usize::from(task.alarm), check)
    }

    pub(super) fn ensure_rows(&mut self, width: usize) {
        let key = self.current().map(Task::key);
        let previous = self.rows_for;
        if previous.map(|(key, _, _)| key) != key {
            self.filter = Filter::All;
        }
        let wanted = key.map(|key| (key, width, self.filter));
        if !self.rows_dirty && wanted.is_some() && wanted == previous {
            return;
        }
        let same_view = previous.map(|(key, _, filter)| (key, filter))
            == wanted.map(|(key, _, filter)| (key, filter));
        let (kind, mass) = match self.current() {
            Some(task) => (
                task.kind,
                task.alarm.then_some(task.modified + task.deleted),
            ),
            None => (TaskKind::Yours, None),
        };
        let filter = self.filter;
        let rows = match self.report() {
            Some(report) => build_rows(report, width, filter, kind, mass),
            None => welcome_rows(),
        };
        self.rows = rows;
        self.rows_for = wanted;
        self.rows_dirty = false;
        if !same_view {
            self.row_scroll = 0;
            self.row = self.rows.iter().position(Row::selectable).unwrap_or(0);
        }
        self.row = self.row.min(self.rows.len().saturating_sub(1));
    }

    pub(super) fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        if self.focus == Focus::Diff {
            self.diff = None;
            self.focus = Focus::Changes;
        }
    }

    pub(super) fn selected_file(&mut self) -> Option<(FileChange, Option<usize>)> {
        let kind = self.rows.get(self.row)?.kind;
        let report = self.report()?;
        match kind {
            RowKind::File(index) => Some((report.files.get(index)?.clone(), None)),
            RowKind::Function(index, function) => {
                let file = report.files.get(index)?.clone();
                let line = file.functions.get(function).map(|function| function.line);
                Some((file, line))
            }
            _ => None,
        }
    }

    pub(super) fn open_diff(&mut self) {
        let Some((file, line)) = self.selected_file() else {
            return;
        };
        let Ok(history) = self.open() else { return };
        let old = analyze::read_text(&history, file.before.as_deref());
        let new = analyze::read_text(&history, file.after.as_deref());
        let mut lines = Vec::new();
        let mut hunks = Vec::new();
        let mut jump = 0;
        let unreadable =
            (file.before.is_some() && old.is_none()) || (file.after.is_some() && new.is_none());
        if file.before.is_none() && file.after.is_none() && file.category != Category::Renamed {
            // Nothing to show line by line: a link, a file that was not saved, or git's own data.
            let note = file
                .note
                .clone()
                .unwrap_or_else(|| "There are no lines to show for this one.".to_string());
            lines.push(Line::from(Span::styled(
                format!("  {note}"),
                Style::new().fg(TEXT),
            )));
            if file.path == ".git" || file.path.ends_with("/.git") {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled("  Git keeps many files of its own in this folder. Undone saves them like every other file,", Style::new().fg(DIM))));
                lines.push(Line::from(Span::styled("  so undoing this step also puts git back the way it was (commits, branches, staged files).", Style::new().fg(DIM))));
            }
        } else if file.binary || unreadable {
            lines.push(Line::from(Span::styled(
                "  This file is not text (or is very large), so there are no lines to show.",
                Style::new().fg(DIM),
            )));
            lines.push(Line::from(Span::styled(
                "  It can still be restored.",
                Style::new().fg(DIM),
            )));
        } else if file.category == Category::Renamed {
            lines.push(Line::from(Span::styled(
                format!(
                    "  Renamed from {}. The content is the same.",
                    file.from.clone().unwrap_or_default()
                ),
                Style::new().fg(DIM),
            )));
        } else {
            let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
            let diff = similar::TextDiff::from_lines(&old, &new);
            let mut previous_equal = true;
            for change in diff.iter_all_changes() {
                let text = change
                    .value()
                    .trim_end_matches(['\n', '\r'])
                    .replace('\t', "    ");
                let (sign, color, background) = match change.tag() {
                    similar::ChangeTag::Insert => ("+", GREEN, Color::Rgb(18, 44, 30)),
                    similar::ChangeTag::Delete => ("-", RED, Color::Rgb(52, 22, 26)),
                    similar::ChangeTag::Equal => (" ", DIM, PANEL),
                };
                let is_equal = change.tag() == similar::ChangeTag::Equal;
                if !is_equal && previous_equal {
                    hunks.push(lines.len());
                }
                previous_equal = is_equal;
                let old_number = change
                    .old_index()
                    .map(|n| format!("{:>5}", n + 1))
                    .unwrap_or_else(|| "     ".into());
                let new_number = change
                    .new_index()
                    .map(|n| format!("{:>5}", n + 1))
                    .unwrap_or_else(|| "     ".into());
                if let Some(line) = line {
                    let here = change.new_index().or(change.old_index()).map(|n| n + 1);
                    if jump == 0 && here == Some(line) {
                        jump = lines.len();
                    }
                }
                lines.push(
                    Line::from(vec![
                        Span::styled(format!("{old_number} {new_number} "), Style::new().fg(LINE)),
                        Span::styled(
                            format!("{sign} "),
                            Style::new().fg(color).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(text, Style::new().fg(if is_equal { TEXT } else { color })),
                    ])
                    .style(Style::new().bg(background)),
                );
            }
            if lines.is_empty() {
                lines.push(Line::from(Span::styled(
                    "  (empty file)",
                    Style::new().fg(DIM),
                )));
            }
        }
        let scroll = if line.is_some() {
            jump.saturating_sub(3)
        } else {
            hunks
                .first()
                .map(|first| first.saturating_sub(3))
                .unwrap_or(0)
        };
        self.diff = Some(DiffView {
            title: file.path.clone(),
            lines,
            hunks,
            scroll,
        });
        self.focus = Focus::Diff;
    }

    pub(super) fn jump_change(&mut self, forward: bool) {
        let Some(diff) = &mut self.diff else { return };
        let found = if forward {
            diff.hunks
                .iter()
                .find(|hunk| **hunk > diff.scroll + 3)
                .copied()
        } else {
            diff.hunks
                .iter()
                .rev()
                .find(|hunk| hunk.saturating_sub(3) < diff.scroll)
                .copied()
        };
        if let Some(hunk) = found {
            diff.scroll = hunk.saturating_sub(3);
        }
    }

    pub(super) fn paths_of(&self, file: &FileChange) -> Vec<PathBuf> {
        let root = self
            .roots
            .iter()
            .find(|root| **root == file.root)
            .cloned()
            .unwrap_or_else(|| file.root.clone());
        let join = |rel: &str| {
            let mut path = PathBuf::from(&root);
            path.extend(rel.split('/'));
            path
        };
        let mut paths = vec![join(&file.path)];
        if let Some(from) = &file.from {
            paths.push(join(from));
        }
        paths
    }

    pub(super) fn ask_undo_task(&mut self) {
        let Some(task) = self.current().cloned() else {
            return;
        };
        let newer = self
            .tasks
            .iter()
            .take(self.selected)
            .filter(|task| task.kind != TaskKind::Unsaved)
            .count();
        let also = match newer {
            0 => String::new(),
            1 => "\n\nThe 1 newer step above it is undone too.".to_string(),
            count => format!("\n\nThe {count} newer steps above it are undone too."),
        };
        let (text, yes) = match task.kind {
            TaskKind::Start => {
                self.say("This is the first copy. There is nothing before it to go back to.", YELLOW);
                return;
            }
            TaskKind::Unsaved => ("Throw away the changes that are not saved yet?\n\nThey are kept first, so Redo brings them back.".to_string(), "Yes, throw them away"),
            TaskKind::Undo => (format!("Take this undo back?{also}\n\nNothing is lost either way."), "Yes, take it back"),
            TaskKind::Named => (format!("Go back to this version?\n\n  \"{}\"  ({})\n\nEvery file goes back to how it was when you named it.{also}\n\nWhat you have now is kept first, so Redo brings it back.", cut(&task.title, 60), when(task.end_ms)), "Yes, go back to it"),
            _ => (format!("Put every file back to how it was just before this step?\n\n  \"{}\"{also}\n\nWhat you have now is kept first, so Redo brings it back.", cut(&task.title, 60)), "Yes, undo it"),
        };
        // With one project picked, the other projects stay as they are.
        let (text, paths) = match &self.project {
            Some(project) => (
                format!(
                    "{text}\n\nOnly in {}. Other projects are not touched.",
                    cut_left(project, 60)
                ),
                vec![PathBuf::from(project)],
            ),
            None => (text, Vec::new()),
        };
        self.popup = Some(Popup::Confirm {
            text,
            yes,
            action: Action::Undo {
                target: task.since,
                paths,
            },
        });
    }

    pub(super) fn ask_restore_file(&mut self) {
        let Some(task) = self.current().cloned() else {
            return;
        };
        let Some((file, _)) = self.selected_file() else {
            self.say("Pick a file first.", YELLOW);
            return;
        };
        if task.kind == TaskKind::Start {
            self.say(
                "This is the first copy. There is no older version of this file.",
                YELLOW,
            );
            return;
        }
        let what = match file.category {
            Category::Added => "It is new in this step, so it is removed again.",
            Category::Deleted => "It was deleted in this step, so it comes back.",
            Category::Renamed => "It goes back to its old name.",
            Category::Modified => "The version from just before this step comes back.",
        };
        let text = format!(
            "Restore only this file?\n\n  {}\n\n{what}\nNo other file changes. Its current version is kept first.",
            cut_left(&file.path, 60)
        );
        let paths = self.paths_of(&file);
        self.popup = Some(Popup::Confirm {
            text,
            yes: "Yes, restore it",
            action: Action::Undo {
                target: task.since,
                paths,
            },
        });
    }

    pub(super) fn run(&mut self, action: Action) {
        let result = self.open().and_then(|mut history| match &action {
            Action::Undo { target, paths } => history.undo(Some(*target), paths, false),
            Action::Redo => history.redo(),
        });
        match result {
            Ok(report) => {
                if !report.failed.is_empty() {
                    self.say(
                        format!(
                            "{} could not be put back: {}",
                            report.failed.len(),
                            report.failed.join("; ")
                        ),
                        RED,
                    );
                } else if report.restored + report.deleted == 0 {
                    self.say("Already like that. Nothing to do.", DIM);
                } else {
                    self.sweep = Some(self.tick);
                    self.set_mood(Mood::Undoing, 18);
                    self.say(
                        format!(
                            "Done: {} put back, {} removed. Nothing is lost: Redo takes this back.",
                            report.restored, report.deleted
                        ),
                        GREEN,
                    );
                }
                self.diff = None;
                self.focus = Focus::Tasks;
                self.refresh(true);
                self.selected = 0;
                self.rows_for = None;
            }
            Err(error) => self.say(format!("That did not work: {error}"), RED),
        }
    }

    /// `w`: Undone watches all the time, in the background. When it does,
    /// this says what that means; when it does not, it starts it.
    pub(super) fn toggle_watch(&mut self) {
        if self.watcher {
            self.popup = Some(Popup::Message {
                title: "WATCHING".into(),
                text: "Undone watches all the time, in the background, also while this window is closed: \
                       every version you save of every file in your projects is kept, a moment after it is saved. \
                       Each one is a line under VERSIONS, with its time, and any of them can be brought back.\n\n\
                       What an AI agent does is kept the same way, and on top of that its whole task is one \
                       version with what you asked it: one undo takes the task back.\n\n\
                       To switch watching off: undone watch off"
                    .into(),
                scroll: 0,
            });
            return;
        }
        let _ = std::fs::remove_file(self.home.join(watch::OFF));
        let launch = match &self.start {
            Some(start) => start.launch.clone(),
            None => {
                let mut args = Vec::new();
                if let Some(sandbox) = &self.sandbox {
                    args.extend([
                        "--sandbox".to_string(),
                        sandbox.to_string_lossy().into_owned(),
                    ]);
                }
                args.extend([
                    "--home".to_string(),
                    self.home.to_string_lossy().into_owned(),
                ]);
                crate::agents::Launch {
                    exe: std::env::current_exe()
                        .map(|exe| exe.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| "undone".into()),
                    args,
                }
            }
        };
        if watch::start_background(&launch, &self.home) {
            self.say(
                "Watching: every version you save is kept from now on, also with this window closed.",
                CYAN,
            );
        } else {
            self.say("Watching could not be started.", RED);
        }
    }

    pub(super) fn explain(&mut self) {
        if self.explaining.is_some() {
            return;
        }
        let Some(settings) = self.ai.clone() else {
            self.popup = Some(Popup::Message {
                title: "EXPLAIN WITH AI".into(),
                text: "No AI model is set up yet. Any model with an OpenAI-style API works, on your computer or hosted. Run one of these once:\n\n  undone ai setup ollama              (local, http://localhost:11434)\n  undone ai setup lmstudio            (local, http://localhost:1234)\n  undone ai setup llamacpp            (local, http://localhost:8080)\n  undone ai setup deepseek            (needs DEEPSEEK_API_KEY)\n  undone ai setup openrouter --model deepseek/deepseek-chat\n  undone ai setup custom --url http://host:port/v1 --model name\n\nThen click Explain again.".into(),
                scroll: 0,
            });
            return;
        };
        let Some(task) = self.current().cloned() else {
            return;
        };
        let Ok(history) = self.open() else { return };
        let Some(report) = self.report().cloned() else {
            return;
        };
        let question = ai::prompt(&history, &report, &task.title);
        // An agent's step: what was asked, and what the on-task check finds
        // (Jev is asked now if it has not answered yet).
        let agent = if task.kind == TaskKind::Agent {
            let checker = self.decider.clone().or_else(|| self.ai.clone());
            ontask::for_explain(&history, task.since, Some(&report), checker.as_ref())
        } else {
            None
        };
        drop(history);
        let name = if settings.model.is_empty() {
            settings.provider.clone()
        } else {
            settings.model.clone()
        };
        let jev = agent.is_some() && self.decider.is_some();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let Some(agent) = agent else {
                let _ = sender.send(ai::explain(&settings, &question));
                return;
            };
            let found = agent.run();
            let answer = ai::explain(&settings, &format!("{}\n{question}", found.context));
            let _ = sender.send(answer.map(|text| match found.check {
                // The numbers as the check gave them, then the words.
                Some(check) => format!("ON TASK?\n{check}\n\nEXPLANATION\n{text}"),
                None => text,
            }));
        });
        self.explaining = Some((receiver, format!("WHAT \"{}\" DID", cut(&task.title, 40))));
        if jev {
            self.say(
                format!("Asking Jev about each change, then {name} what this step did..."),
                PURPLE,
            );
        } else {
            self.say(format!("Asking {name} what this step did..."), PURPLE);
        }
    }

    /// Did the agent stay on task? Asks a model, for each change of the
    /// selected AI step, how likely it belongs to what the person asked for.
    pub(super) fn on_task(&mut self) {
        if self.explaining.is_some() {
            return;
        }
        let Some(task) = self.current().cloned() else {
            return;
        };
        if task.kind != TaskKind::Agent {
            let agents = self
                .tasks
                .iter()
                .filter(|task| task.kind == TaskKind::Agent)
                .count();
            let next = if agents == 0 {
                "There is no AI step yet. One appears when an AI agent works on this project: \
                 Claude Code, Codex and Gemini started in the project folder record their tasks by \
                 themselves; other agents follow the rules in the project's AGENTS.md. Then pick that \
                 step and press t, or e for an explanation with the same numbers."
                    .to_string()
            } else {
                format!(
                    "{agents} AI step{} here: they are marked AI on the left. Pick one and press t, \
                     or e for an explanation with the same numbers.",
                    if agents == 1 { " is" } else { "s are" }
                )
            };
            self.popup = Some(Popup::Message {
                title: ON_TASK_TITLE.into(),
                text: format!(
                    "The on-task check holds an AI agent's changes against what you asked it for, \
                     and gives each change a percentage.\n\nThis step was not made by an AI agent's \
                     task (no request was recorded with it), so there is nothing to hold it against.\n\n{next}"
                ),
                scroll: 0,
            });
            return;
        }
        // A decision model if one is set up, else the model that explains.
        let Some(settings) = self.decider.clone().or_else(|| self.ai.clone()) else {
            self.popup = Some(Popup::Message {
                title: ON_TASK_TITLE.into(),
                text: "A model looks at every change of this step and says how likely it is part of what you asked the agent for. What probably is not comes first, so you can take it back.\n\nNo model is set up yet. Run one of these once:\n\n  undone ai setup jev                 (a decision model made for yes-or-no questions; needs TYPESAFE_API_KEY)\n  undone ai setup ollama              (any chat model works too: local ones, deepseek, openrouter, ...)\n\nThen click On task? again.".into(),
                scroll: 0,
            });
            return;
        };
        let Some(report) = self.report().cloned() else {
            return;
        };
        let Ok(history) = self.open() else { return };
        let asked = history.task_asked(task.since).unwrap_or_else(|_| Asked {
            task: task.title.clone(),
            earlier: Vec::new(),
        });
        let (items, left_out) = ontask::items(&history, &report);
        let signs = ontask::signs(&history, task.since, &report);
        // Answers are kept: looking at the same step again sends nothing.
        let options = ontask::Options {
            keep_in: Some(history.data_dir().join("answers")),
            fresh: false,
            waiting: false,
            kept_only: false,
        };
        drop(history);
        if items.is_empty() {
            self.say(
                "This step changed nothing, so there is nothing to check.",
                DIM,
            );
            return;
        }
        let name = if settings.model.is_empty() {
            settings.provider.clone()
        } else {
            settings.model.clone()
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let answer = ontask::check(&settings, &asked, &items, left_out, &options).map(
                |mut outcome| {
                    ontask::good_faith(&mut outcome, &settings, &asked, &items, &signs, &options);
                    let next = if ontask::doubtful(&outcome).is_empty() {
                        ""
                    } else {
                        "\n\nTo take one back: close this, click the file, then click Restore only this file."
                    };
                    format!("{}{next}", ontask::as_text(&outcome))
                },
            );
            let _ = sender.send(answer);
        });
        self.explaining = Some((receiver, ON_TASK_TITLE.to_string()));
        self.say(
            format!("Asking {name} whether this step stayed on task..."),
            PURPLE,
        );
    }

    /// Shows a model's answer once it is there. Returns false while one is
    /// still awaited.
    pub(super) fn take_answer(&mut self) -> bool {
        if !self.take_setup() {
            return false;
        }
        let Some((receiver, title)) = &self.explaining else {
            return true;
        };
        let answer = match receiver.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err(crate::engine::Error(
                "the question was given up".to_string(),
            )),
        };
        let title = title.clone();
        self.explaining = None;
        match answer {
            Ok(text) => {
                self.popup = Some(Popup::Message {
                    title,
                    text,
                    scroll: 0,
                });
                self.toast = None; // "Asking ..." is over
            }
            Err(error) => self.say(format!("The AI could not answer: {error}"), RED),
        }
        true
    }

    /// Called about ten times a second.
    pub fn tick(&mut self) {
        self.tick += 1;
        // The background watcher writes the versions; the window reads them.
        let changed = false;
        self.take_answer();
        // The last step of the setup has the history to itself.
        if self.setup.as_ref().is_some_and(|setup| setup.busy()) {
            return;
        }
        if changed {
            self.refresh(false);
        } else if self.last_refresh.elapsed() > Duration::from_secs(4).max(self.refresh_cost * 20)
            && self.popup.is_none()
        {
            self.refresh(true);
        }
    }

    pub(super) fn mood_now(&self) -> Mood {
        if let Some((mood, until)) = self.mood
            && self.tick < until
        {
            return mood;
        }
        if self.explaining.is_some() {
            return Mood::Thinking;
        }
        if self.fresh_alarm().is_some() {
            return Mood::Alarm;
        }
        if self.roots.is_empty() {
            return Mood::Sleepy;
        }
        if self.watcher {
            Mood::Watching
        } else {
            Mood::Idle
        }
    }

    /// A mass change of the last few minutes that has not been undone.
    fn fresh_alarm(&self) -> Option<&Task> {
        let recent = crate::engine::now_ms() - 10 * 60 * 1000;
        self.tasks
            .iter()
            .take_while(|task| task.kind != TaskKind::Undo)
            .find(|task| task.alarm && task.end_ms >= recent)
    }

    /// What the mascot says.
    pub(super) fn speech(&self, mood: Mood) -> (String, Color) {
        if let Some(setup) = &self.setup {
            return setup.tip();
        }
        if self.tick < self.greeting_until {
            return (
                "Hi! I keep every version of your files, so nothing you do here can lose anything."
                    .into(),
                GREEN,
            );
        }
        match mood {
            Mood::Alarm => {
                let count = self
                    .fresh_alarm()
                    .map(|task| task.modified + task.deleted)
                    .unwrap_or(0);
                (
                    format!(
                        "Heads up: {count} files changed in one go. Not you? Click the step marked !! and then Undo."
                    ),
                    ORANGE,
                )
            }
            Mood::Undoing => ("Undoing... <<".into(), YELLOW),
            Mood::Happy => ("Done! Nothing was lost.".into(), GREEN),
            Mood::Thinking => (
                format!("Let me think{}", ".".repeat((self.tick / 4 % 4) as usize)),
                PURPLE,
            ),
            Mood::Sleepy => (
                "Nothing is protected yet. Press s to set up your project.".into(),
                DIM,
            ),
            Mood::Idle | Mood::Watching => {
                match self.focus {
                    Focus::Diff => (
                        "Red lines were removed, green lines were added.".into(),
                        TEXT,
                    ),
                    Focus::Changes => (
                        "Click a file to see its lines. Restore brings back only that file.".into(),
                        TEXT,
                    ),
                    Focus::Tasks => {
                        let (critical, _) = self
                            .current()
                            .map(|task| self.risk_of(task))
                            .unwrap_or((0, 0));
                        if critical > 0 {
                            ("This step has something marked !! on the right. Have a look at it first.".into(), ORANGE)
                        } else if self
                            .tasks
                            .first()
                            .is_some_and(|task| task.kind == TaskKind::Unsaved)
                            && !self.watcher
                        {
                            ("Watching is off, so changes wait to be saved. Press w and I keep every version.".into(), YELLOW)
                        } else if self.watcher {
                            ("I'm watching. Every version you save is kept.".into(), CYAN)
                        } else {
                            ("1 pick a version, 2 see what changed, 3 undo it if you don't like it.".into(), TEXT)
                        }
                    }
                }
            }
        }
    }
}
