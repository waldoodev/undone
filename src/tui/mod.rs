//! The terminal interface: an animated ASCII view of everything that changed,
//! sorted into steps and into kinds of change. Everything on screen can be
//! clicked, and everything also has a key.

use crate::analyze::Report;
use crate::engine::{PointInfo, Result};
use crate::model::AiSettings;
use ratatui::crossterm::ExecutableCommand;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::text::Line;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

mod aihelp;
mod app;
mod colors;
mod draw;
mod input;
mod logo;
mod panels;
mod projects;
mod rows;
mod setup;
mod snapshot;
mod steps;
mod text;
mod theme;
mod versions;

pub use rows::Filter;
pub use setup::Start;
pub use snapshot::{
    snapshot, snapshot_frames, snapshot_frames_from, snapshot_text, snapshot_text_from,
};
pub use steps::{Task, TaskKind, group_tasks};

use rows::*;
use steps::*;

/// The title of the box with the on-task answer.
const ON_TASK_TITLE: &str = "DID IT STAY ON TASK?";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    Idle,
    Watching,
    Undoing,
    Alarm,
    Happy,
    Thinking,
    Sleepy,
}

enum Popup {
    Confirm {
        text: String,
        yes: &'static str,
        action: Action,
    },
    Message {
        title: String,
        text: String,
        scroll: u16,
    },
    Help,
    /// The list of projects; the number is the marked line.
    Projects(usize),
    /// Every saved version of one file, newest first; `marked` is the line
    /// the keys are on.
    Versions {
        name: String,
        path: PathBuf,
        versions: Vec<crate::engine::FileVersion>,
        marked: usize,
    },
    /// "Name this version": the field for the name.
    Name {
        text: String,
    },
    /// "AI help": what Explain and Jev are for, and the field for Jev's key.
    Ai {
        key: String,
    },
}

#[derive(Clone)]
enum Action {
    Undo { target: u64, paths: Vec<PathBuf> },
    Redo,
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Tasks,
    Changes,
    Diff,
}

/// Something a button or a key asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Cmd {
    UndoStep,
    RestoreFile,
    Redo,
    Watch,
    Explain,
    OnTask,
    Help,
    Quit,
    Back,
    NextChange,
    PrevChange,
    Yes,
    No,
    /// Open the first-time setup.
    Setup,
    /// Open the list of projects.
    Projects,
    /// Open "AI help".
    AiHelp,
    /// Every saved version of the file that is picked.
    Versions,
    /// Give this moment a name.
    Name,
    /// Keep the name typed in "name this version".
    SaveName,
    /// Keep the key typed in "AI help" and connect Jev.
    SaveKey,
    // The rest belong to the setup itself.
    Protect,
    OpenFolder,
    FolderUp,
    Toggle,
    SetUp,
    Skip,
    Finish,
    /// Make every folder inside the picked one a project of its own.
    Each,
    /// After one project is set up: the next one.
    Again,
}

/// What a click on a place of the screen means.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Step(usize),
    Row(usize),
    Tab(Filter),
    Cmd(Cmd),
    /// A line of the folder picker in the setup.
    Folder(usize),
    /// A line of the agents list in the setup.
    Choice(usize),
    /// A line of the projects list: 0 is "all", then each project, then "add".
    Project(usize),
    /// A line of the list of one file's versions.
    Version(usize),
    Mascot,
    Nothing,
}

struct DiffView {
    title: String,
    lines: Vec<Line<'static>>,
    /// Line index of the start of each block of changes, for next / previous.
    hunks: Vec<usize>,
    scroll: usize,
}

pub struct App {
    home: PathBuf,
    sandbox: Option<PathBuf>,
    tasks: Vec<Task>,
    selected: usize,
    task_scroll: usize,
    reports: HashMap<TaskKey, Report>,
    filter: Filter,
    rows: Vec<Row>,
    rows_for: Option<(TaskKey, usize, Filter)>,
    rows_dirty: bool,
    row: usize,
    row_scroll: usize,
    diff: Option<DiffView>,
    focus: Focus,
    popup: Option<Popup>,
    tick: u64,
    mood: Option<(Mood, u64)>,
    greeting_until: u64,
    sweep: Option<u64>,
    toast: Option<(String, Color, u64)>,
    /// Whether the background watcher runs (see `watch::running`).
    watcher: bool,
    /// A newer version of Undone that is out, if the last look found one.
    newer: Option<String>,
    /// A model is being asked: where its answer arrives, and the title of
    /// the box that will show it.
    explaining: Option<(Receiver<Result<String>>, String)>,
    ai: Option<AiSettings>,
    /// The decision model for the on-task check, if one is set up.
    decider: Option<AiSettings>,
    alarm_files: usize,
    roots: Vec<String>,
    points: u64,
    stored_bytes: u64,
    last_refresh: Instant,
    /// How long the last look at the disk took.
    refresh_cost: Duration,
    /// The save points read so far, oldest first.
    infos: Vec<PointInfo>,
    /// The protected folders those save points were read for.
    root_ids: Vec<String>,
    /// Where the pointer is, to light up what is under it.
    mouse: Option<(u16, u16)>,
    /// The clickable places of the last drawn frame; later ones lie on top.
    zones: Vec<(Rect, Hit)>,
    tasks_area: Rect,
    right_area: Rect,
    /// Where the window was started, if it was told.
    start: Option<Start>,
    /// The first-time setup, while it is open.
    setup: Option<setup::Setup>,
    /// The protected folder the window shows, or `None` for all of them.
    project: Option<String>,
    pub quit: bool,
}

/// Runs the interface until the person quits.
pub fn run(home: PathBuf, sandbox: Option<PathBuf>, start: Start) -> std::io::Result<()> {
    let mut app = App::new(home, sandbox);
    app.begin(start);
    // Not every terminal shows the 24-bit colours the window is drawn in.
    let depth = colors::Depth::detect();
    let mut terminal = ratatui::init();
    let _ = std::io::stdout().execute(EnableMouseCapture);
    let outcome = (|| -> std::io::Result<()> {
        let frame_time = Duration::from_millis(100);
        let mut next = Instant::now();
        while !app.quit {
            terminal.draw(|frame| {
                app.render(frame);
                colors::fit(frame.buffer_mut(), depth);
            })?;
            let wait = next.saturating_duration_since(Instant::now());
            if event::poll(wait)? {
                // Take what is waiting in one go, so a burst of pointer moves
                // costs one redraw. A click or a key is drawn before the next.
                loop {
                    let acted = match event::read()? {
                        Event::Key(key) if key.kind == KeyEventKind::Press => {
                            app.key(key.code, key.modifiers);
                            true
                        }
                        Event::Mouse(mouse) => {
                            app.mouse(mouse.kind, mouse.column, mouse.row);
                            !matches!(mouse.kind, MouseEventKind::Moved | MouseEventKind::Drag(_))
                        }
                        _ => true,
                    };
                    if acted || app.quit || !event::poll(Duration::ZERO)? {
                        break;
                    }
                }
            }
            if Instant::now() >= next {
                app.tick();
                next = Instant::now() + frame_time;
            }
        }
        Ok(())
    })();
    let _ = std::io::stdout().execute(DisableMouseCapture);
    ratatui::restore();
    outcome
}

#[cfg(test)]
mod tests {
    use super::logo::BANNER;
    use super::text::wrap_words;

    #[test]
    fn the_banner_lines_line_up() {
        assert!(
            BANNER
                .iter()
                .all(|line| line.chars().count() == BANNER[0].chars().count())
        );
    }

    #[test]
    fn text_is_wrapped_with_its_indent() {
        assert_eq!(
            wrap_words("  one two three four", 12),
            ["  one two", "  three four"]
        );
        assert_eq!(wrap_words("a\n\nb", 20), ["a", "", "b"]);
    }
}
