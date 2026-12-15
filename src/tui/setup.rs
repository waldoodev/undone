//! The first-time setup, inside the window: which folder to protect and
//! which AI agents to connect to it. It opens by itself when nothing is
//! protected yet; `undone setup` and the `s` key open it for one more
//! project.

use super::draw::{Button, place_buttons};
use super::input::inside;
use super::text::{cut, cut_left, wrap_words};
use super::theme::{CYAN, DIM, GREEN, HOVER, ORANGE, PANEL, SELECT, TEXT, YELLOW, panel};
use super::{App, Cmd, Focus, Hit};
use crate::agents::{self, ALL_AGENTS, ALL_APPS, Agent, App as Tool, Launch};
use crate::engine::{Error, History, Result, display_path};
use crate::startup::Place;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Where the window was started, and what the setup has to know about this
/// computer.
#[derive(Clone, Debug)]
pub struct Start {
    /// The folder the window was started in.
    pub dir: PathBuf,
    /// How an agent starts this program.
    pub launch: Launch,
    /// The agents found on this computer; the setup ticks them from the start.
    pub found: Vec<Agent>,
    /// The apps found on this computer (Cursor, VS Code, the Claude app).
    pub apps: Vec<Tool>,
    /// Where Explain can run with a plan this computer already has (Claude
    /// Code or Codex), in words; `None` if neither is installed.
    pub plan: Option<String>,
    /// A key for Jev is in the environment or the key store.
    pub jev_key: bool,
    /// Where this computer keeps what it starts at sign-in, while the
    /// person is still to be asked whether Undone should be one of them.
    /// `None`: there is nothing to ask (answered already, or not possible).
    pub startup: Option<Place>,
    /// Open the setup even when something is protected already.
    pub setup: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Folder,
    Agents,
    /// The AI help that is optional: Explain and the on-task check.
    Ai,
    /// One question about the computer: start the watcher at sign-in?
    Startup,
    Working,
    Done,
}

/// What one line of the agents list connects.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    /// An agent with hooks: Claude Code, Codex, Gemini CLI.
    Agent(Agent),
    /// An app that gets the tools: Cursor, VS Code, the Claude desktop app.
    App(Tool),
    /// Every other agent: rules in AGENTS.md.
    Rules,
}

struct Choice {
    pick: Pick,
    found: bool,
    on: bool,
}

impl Choice {
    /// The name on the line, and what is said next to it.
    fn words(&self) -> (&'static str, &'static str) {
        let found = if self.found {
            "found on this computer"
        } else {
            "not found on this computer"
        };
        match self.pick {
            Pick::Agent(Agent::Claude) => (
                "Claude Code",
                "in the terminal, the desktop app and editors",
            ),
            Pick::Agent(Agent::Codex) => ("Codex", "the app and the CLI"),
            Pick::Agent(agent) => (agent.title(), found),
            Pick::App(Tool::ClaudeDesktop) if self.found => (
                "Claude desktop app",
                "chats get the undo tools; changes the app's settings",
            ),
            Pick::App(app) => (app.title(), found),
            Pick::Rules => (
                "Any other agent",
                "Grok, Aider, Windsurf, ...: rules for it go into AGENTS.md",
            ),
        }
    }
}

/// What the folder on screen is to Undone.
enum Standing {
    Free,
    /// Protected already, as this folder (itself, or one that holds it).
    Protected(String),
    /// Why it cannot be protected, in the engine's words.
    Refused(String),
    /// It can be protected, but it is a whole drive, the home folder or a
    /// folder of the system: the reason, in the engine's words.
    Big(String),
    /// The list of drives, above every drive (Windows).
    Computer,
}

pub(super) struct Setup {
    stage: Stage,
    launch: Launch,
    /// The folder the picker stands in; from the second step on, the project.
    here: PathBuf,
    /// Whether the folder above `here` may be opened.
    up: bool,
    /// The folders inside `here`, by name.
    folders: Vec<String>,
    files: usize,
    git: bool,
    standing: Standing,
    /// Every folder inside `here` becomes a project of its own.
    each: bool,
    /// The person was told the folder is a big one and wants it all the same.
    anyway: bool,
    cursor: usize,
    scroll: usize,
    choices: Vec<Choice>,
    choice: usize,
    /// Where Explain will run ("Claude Code, with your Claude plan"), if a
    /// model is set up or one was found on this computer.
    explain: Option<String>,
    /// Jev is connected already, or its key was found.
    jev: bool,
    /// The Jev key as typed or pasted in the AI step. Never shown.
    key: String,
    /// The question "start at sign-in?" is still open: asked in a step of
    /// its own, about this place.
    startup: Option<Place>,
    /// The person's answer to it.
    at_sign_in: Option<bool>,
    /// The work of the last step, while it runs.
    working: Option<Receiver<Result<Vec<String>>>>,
    /// What was done, in plain words.
    done: Vec<String>,
    failed: Option<String>,
}

impl Setup {
    /// The tip at the top of the window.
    pub(super) fn tip(&self) -> (String, Color) {
        match self.stage {
            Stage::Folder => (
                "Welcome! Setting up takes a minute. First: which project folder should Undone look after?"
                    .into(),
                CYAN,
            ),
            Stage::Agents => (
                "Now tick the AI agents that work in this project.".into(),
                CYAN,
            ),
            Stage::Ai if self.startup.is_some() => (
                "Almost done: the AI help. Explain says what a step did; Jev checks whether an agent stayed on task."
                    .into(),
                CYAN,
            ),
            Stage::Ai => (
                "Last question: the AI help. Explain says what a step did; Jev checks whether an agent stayed on task."
                    .into(),
                CYAN,
            ),
            Stage::Startup => (
                "Last question, about this computer: should Undone start by itself when you sign in?"
                    .into(),
                CYAN,
            ),
            Stage::Working => ("Saving the first copy of the project...".into(), YELLOW),
            Stage::Done if self.failed.is_some() => (
                "That did not work. Go back, change something and try again.".into(),
                ORANGE,
            ),
            Stage::Done => (
                "All set! From now on, whatever changes in this project can be taken back.".into(),
                GREEN,
            ),
        }
    }

    /// True when the folder on screen looks like a folder that holds
    /// projects, not a project: folders and no files of its own, or one
    /// that was protected as a whole before (the setup's own files are in
    /// it then). A git repository is always one project.
    fn holds_projects(&self) -> bool {
        let as_one = match &self.standing {
            Standing::Protected(root) => shown(&self.here) == *root,
            _ => false,
        };
        !self.folders.is_empty()
            && !self.git
            && !matches!(self.standing, Standing::Refused(_) | Standing::Computer)
            && (self.files == 0 || as_one)
    }

    /// The last step is running: the history is in use.
    pub(super) fn busy(&self) -> bool {
        self.working.is_some()
    }

    /// The lines of the picker: the way up, if there is one, and the folders.
    fn entries(&self) -> usize {
        usize::from(self.up) + self.folders.len()
    }

    pub(super) fn wheel(&mut self, down: bool) {
        let (folders, agents) = (self.entries(), self.choices.len());
        let (at, last, step) = match self.stage {
            Stage::Folder => (&mut self.cursor, folders.saturating_sub(1), 2),
            Stage::Agents => (&mut self.choice, agents.saturating_sub(1), 1),
            Stage::Ai | Stage::Startup | Stage::Working | Stage::Done => return,
        };
        *at = if down {
            (*at + step).min(last)
        } else {
            at.saturating_sub(step)
        };
    }
}

/// The folders inside `dir` by name, how many files lie in it, and whether
/// it is a git repository.
fn list(dir: &Path) -> (Vec<String>, usize, bool) {
    let (mut folders, mut files, mut git) = (Vec::new(), 0, false);
    if dir.as_os_str().is_empty() {
        return (drives(), 0, false);
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return (folders, files, git);
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        git |= name == ".git";
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            files += 1;
        } else if !name.starts_with(['.', '$']) {
            // Hidden folders, and the system's own on a Windows drive, are
            // nobody's project.
            folders.push(name);
        }
    }
    folders.sort_by_key(|name| name.to_lowercase());
    (folders, files, git)
}

/// The drives of this computer, as `C:`, `D:`, ... (Windows only).
fn drives() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    (b'A'..=b'Z')
        .map(|letter| format!("{}:", letter as char))
        .filter(|drive| Path::new(&format!("{drive}\\")).is_dir())
        .collect()
}

/// True for the top of a drive on Windows, where "up" leads to the drives.
fn drive_top(path: &Path) -> bool {
    cfg!(windows) && !path.as_os_str().is_empty() && path.parent().is_none()
}

/// The folder for people to read; the list of drives is "This computer".
fn place(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        "This computer".to_string()
    } else {
        shown(path)
    }
}

fn shown(path: &Path) -> String {
    display_path(&path.to_string_lossy())
}

fn count(number: usize, thing: &str) -> String {
    match number {
        0 => format!("no {thing}s"),
        1 => format!("1 {thing}"),
        _ => format!("{number} {thing}s"),
    }
}

/// A message of the engine as a sentence of its own.
fn sentence(text: &str) -> String {
    let mut letters = text.trim().chars();
    let mut out: String = match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => return String::new(),
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

fn plain(text: impl Into<String>, color: Color) -> Line<'static> {
    Line::from(Span::styled(text.into(), Style::new().fg(color)))
}

fn bold(text: impl Into<String>, color: Color) -> Line<'static> {
    Line::from(Span::styled(
        text.into(),
        Style::new().fg(color).add_modifier(Modifier::BOLD),
    ))
}

impl App {
    /// Tells the window where it was started. With nothing protected yet,
    /// or when asked for, the setup comes first.
    pub fn begin(&mut self, start: Start) {
        let wanted = start.setup || self.roots.is_empty();
        let dir = start.dir.clone();
        self.start = Some(start);
        // Started inside one of several projects: that one is shown.
        if self.roots.len() > 1 {
            let here = self
                .open()
                .ok()
                .and_then(|history| history.root_for(&dir))
                .map(|root| display_path(&root.path));
            if here.is_some() {
                self.show_project(here);
                self.toast = None;
            }
        }
        if wanted {
            self.begin_setup();
        } else if self.open().is_ok_and(|history| {
            history.root_for(&dir).is_none() && history.can_protect(&dir).is_ok()
        }) {
            self.say(
                "This folder is not protected yet. Press s to set it up.",
                DIM,
            );
        }
    }

    /// Opens the setup at the folder the window was started in.
    pub(super) fn begin_setup(&mut self) {
        let Some(start) = self.start.clone() else {
            self.say("To set up a project, run: undone setup", DIM);
            return;
        };
        let mut choices: Vec<Choice> = ALL_AGENTS
            .into_iter()
            .map(|agent| {
                let found = start.found.contains(&agent);
                Choice {
                    pick: Pick::Agent(agent),
                    found,
                    on: found,
                }
            })
            .collect();
        choices.extend(ALL_APPS.into_iter().map(|app| {
            let found = start.apps.contains(&app);
            Choice {
                pick: Pick::App(app),
                found,
                // An app's own settings are changed only when ticked by hand.
                on: found && !app.global(),
            }
        }));
        choices.push(Choice {
            pick: Pick::Rules,
            found: false,
            on: false,
        });
        // Started outside the sandbox, the picker begins at the sandbox:
        // it shows nothing that lies outside it.
        let here = match self.open() {
            Ok(history) if history.check_allowed(&start.dir).is_err() => history
                .sandbox()
                .map(|sandbox| PathBuf::from(shown(sandbox)))
                .unwrap_or(start.dir),
            _ => start.dir,
        };
        let mut setup = Setup {
            stage: Stage::Folder,
            launch: start.launch,
            here,
            up: false,
            folders: Vec::new(),
            files: 0,
            git: false,
            standing: Standing::Free,
            anyway: false,
            each: false,
            cursor: 0,
            scroll: 0,
            choices,
            choice: 0,
            // What is set up already, else what this computer offers.
            explain: self
                .ai
                .as_ref()
                .map(crate::ai::where_it_runs)
                .or(start.plan),
            jev: self.decider.is_some() || start.jev_key,
            key: String::new(),
            // Asked once: not again for the next project.
            startup: start
                .startup
                .filter(|place| !place.is_on() && !crate::startup::asked(&self.home)),
            at_sign_in: None,
            working: None,
            done: Vec::new(),
            failed: None,
        };
        self.look(&mut setup);
        self.popup = None;
        self.diff = None;
        self.focus = Focus::Tasks;
        self.setup = Some(setup);
    }

    /// Reads the folder the picker stands in, and asks the history what
    /// that folder is to it.
    fn look(&self, setup: &mut Setup) {
        (setup.folders, setup.files, setup.git) = list(&setup.here);
        setup.cursor = 0;
        setup.scroll = 0;
        setup.anyway = false;
        setup.each = false;
        // Asked as if the person had said yes to a big folder: what is
        // left is what really cannot be protected.
        let history = self.open().map(|mut history| {
            history.anyway = true;
            history
        });
        setup.standing = match &history {
            _ if setup.here.as_os_str().is_empty() => Standing::Computer,
            Err(error) => Standing::Refused(error.to_string()),
            Ok(history) => match history.root_for(&setup.here) {
                Some(root) => Standing::Protected(display_path(&root.path)),
                None => match history.can_protect(&setup.here) {
                    Ok(_) => match history.caution(&setup.here) {
                        Some(why) => Standing::Big(why.to_string()),
                        None => Standing::Free,
                    },
                    Err(error) => Standing::Refused(error.to_string()),
                },
            },
        };
        // Inside a sandbox the picker does not leave it. Without one it goes
        // up to the top, and on Windows from there to the list of drives.
        setup.up = match (&self.sandbox, &history) {
            (None, _) => setup.here.parent().is_some() || drive_top(&setup.here),
            (Some(_), Ok(history)) => setup
                .here
                .parent()
                .is_some_and(|parent| history.check_allowed(parent).is_ok()),
            (Some(_), Err(_)) => false,
        };
        // The mark starts on the first folder, not on the way up.
        setup.cursor = usize::from(setup.up && !setup.folders.is_empty());
    }

    /// Goes into a line of the picker: a folder, or the way up.
    pub(super) fn setup_open(&mut self, index: usize) {
        let Some(mut setup) = self.setup.take() else {
            return;
        };
        let going_up = setup.up && index == 0;
        let target = if going_up {
            match setup.here.parent() {
                Some(parent) => Some(parent.to_path_buf()),
                // From the top of a drive to the list of drives.
                None => Some(PathBuf::new()),
            }
        } else {
            setup
                .folders
                .get(index.wrapping_sub(usize::from(setup.up)))
                .map(|name| {
                    if setup.here.as_os_str().is_empty() {
                        PathBuf::from(format!("{name}\\"))
                    } else {
                        setup.here.join(name)
                    }
                })
        };
        if setup.stage == Stage::Folder
            && let Some(target) = target
        {
            let left = setup
                .here
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            setup.here = target;
            self.look(&mut setup);
            // Coming back up, stay on the folder that was just left.
            if going_up
                && let Some(at) = setup
                    .folders
                    .iter()
                    .position(|name| Some(name) == left.as_ref())
            {
                setup.cursor = at + usize::from(setup.up);
            }
        }
        self.setup = Some(setup);
    }

    /// A click on a line of the agents list ticks or unticks it.
    pub(super) fn setup_tick(&mut self, index: usize) {
        if let Some(setup) = &mut self.setup
            && setup.stage == Stage::Agents
            && let Some(choice) = setup.choices.get_mut(index)
        {
            choice.on = !choice.on;
            setup.choice = index;
        }
    }

    /// What a button or a key of the setup asks for.
    pub(super) fn setup_command(&mut self, cmd: Cmd) {
        let Some(setup) = &mut self.setup else {
            return;
        };
        match (cmd, setup.stage) {
            (Cmd::OpenFolder, Stage::Folder) => {
                let index = setup.cursor;
                self.setup_open(index);
            }
            (Cmd::FolderUp, Stage::Folder) => {
                if setup.up {
                    self.setup_open(0);
                }
            }
            (Cmd::Protect, Stage::Folder) => {
                if matches!(setup.standing, Standing::Refused(_) | Standing::Computer) {
                    self.say(
                        "This folder cannot be protected. Open your project folder first.",
                        ORANGE,
                    );
                } else {
                    // A big folder: the warning was on screen, and this is the yes.
                    setup.anyway = matches!(setup.standing, Standing::Big(_));
                    setup.each = false;
                    setup.stage = Stage::Agents;
                }
            }
            (Cmd::Each, Stage::Folder) => {
                if !setup.holds_projects() {
                    self.say(
                        "This folder looks like one project, not a folder of projects.",
                        ORANGE,
                    );
                } else {
                    setup.anyway = false;
                    setup.each = true;
                    setup.stage = Stage::Agents;
                }
            }
            (Cmd::Toggle, Stage::Agents) => {
                let index = setup.choice;
                self.setup_tick(index);
            }
            (Cmd::SetUp, Stage::Agents) => setup.stage = Stage::Ai,
            (Cmd::SetUp, Stage::Ai) if setup.startup.is_some() => setup.stage = Stage::Startup,
            (Cmd::SetUp, Stage::Ai) => self.setup_work(),
            // The answer to "start at sign-in?": only a yes or a no goes on.
            (Cmd::Yes | Cmd::No, Stage::Startup) => {
                setup.at_sign_in = Some(cmd == Cmd::Yes);
                self.setup_work();
            }
            (Cmd::SetUp, Stage::Startup) => self.say("Press y for yes or n for no.", YELLOW),
            (Cmd::Back, Stage::Startup) => setup.stage = Stage::Ai,
            (Cmd::Back, Stage::Ai) => setup.stage = Stage::Agents,
            (Cmd::Back, Stage::Agents) => setup.stage = Stage::Folder,
            (Cmd::Back, Stage::Done) if setup.failed.is_some() => setup.stage = Stage::Agents,
            (Cmd::Skip, Stage::Folder) => {
                self.setup = None;
                self.say("Nothing was set up. Press s to come back to it.", DIM);
            }
            (Cmd::Finish, Stage::Done) => {
                let here = setup.here.clone();
                self.setup = None;
                self.refresh(true);
                // With more than one project, the new one is shown.
                if self.roots.len() > 1 {
                    let project = self
                        .open()
                        .ok()
                        .and_then(|history| history.root_for(&here))
                        .map(|root| display_path(&root.path));
                    self.show_project(project);
                }
            }
            (Cmd::Again, Stage::Done) => self.begin_setup(),
            (Cmd::Quit, _) => self.quit = true,
            _ => {}
        }
    }

    /// The last step: protect the folder and connect what was ticked. It
    /// runs on the side, so a big folder does not freeze the window.
    fn setup_work(&mut self) {
        let Some(setup) = &mut self.setup else {
            return;
        };
        let picks: Vec<Pick> = setup
            .choices
            .iter()
            .filter(|choice| choice.on)
            .map(|choice| choice.pick)
            .collect();
        let chosen: Vec<Agent> = picks
            .iter()
            .filter_map(|pick| match pick {
                Pick::Agent(agent) => Some(*agent),
                _ => None,
            })
            .collect();
        let apps: Vec<Tool> = picks
            .iter()
            .filter_map(|pick| match pick {
                Pick::App(app) => Some(*app),
                _ => None,
            })
            .collect();
        let rules = picks.contains(&Pick::Rules);
        let (home, sandbox) = (self.home.clone(), self.sandbox.clone());
        let (dir, launch) = (setup.here.clone(), setup.launch.clone());
        let (anyway, each) = (setup.anyway, setup.each);
        // The key leaves the window's memory here and goes to the key store.
        let key = std::mem::take(&mut setup.key);
        // What the person answered to "start at sign-in?", if they were asked.
        let at_sign_in = setup.startup.clone().zip(setup.at_sign_in);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let outcome = History::open(&home, sandbox.as_deref()).and_then(|mut history| {
                if !key.trim().is_empty() {
                    crate::ai::save_key(crate::ai::JEV_KEY, &key)?;
                }
                history.anyway = anyway;
                let mut lines = if each {
                    agents::set_up_each(&mut history, &dir, &launch, &chosen, &apps, rules)?
                } else {
                    agents::set_up(&mut history, &dir, &launch, &chosen, &apps, rules)?
                };
                if let Some((place, yes)) = &at_sign_in {
                    lines.push(crate::startup::answer(&home, place, &launch, *yes));
                }
                Ok(lines)
            });
            let _ = sender.send(outcome);
        });
        setup.working = Some(receiver);
        setup.stage = Stage::Working;
    }

    /// Takes the outcome of the last step once it is there. False while
    /// the work is still going on.
    pub(super) fn take_setup(&mut self) -> bool {
        let Some(setup) = &mut self.setup else {
            return true;
        };
        let Some(receiver) = &setup.working else {
            return true;
        };
        let outcome = match receiver.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                Err(Error("the setup stopped before it was done".to_string()))
            }
        };
        setup.working = None;
        setup.stage = Stage::Done;
        match outcome {
            Ok(lines) => {
                // A file inside the project is named from the project
                // folder: the full path of each would fill the screen.
                let inside = fs::canonicalize(&setup.here)
                    .map(|project| format!("{}{}", shown(&project), std::path::MAIN_SEPARATOR));
                setup.done = match inside {
                    Ok(inside) => lines.iter().map(|line| line.replace(&inside, "")).collect(),
                    Err(_) => lines,
                };
                setup.failed = None;
            }
            Err(error) => setup.failed = Some(error.to_string()),
        }
        // The header counts the save points, and there is one now.
        self.refresh(true);
        true
    }

    /// A key while the setup is open.
    pub(super) fn setup_key(&mut self, code: KeyCode) {
        let Some(setup) = &mut self.setup else {
            return;
        };
        // The AI step has a field to type in: letters are text there.
        if setup.stage == Stage::Ai {
            let cmd = match code {
                KeyCode::Enter => Cmd::SetUp,
                KeyCode::Esc => Cmd::Back,
                KeyCode::Backspace if !setup.key.is_empty() => {
                    setup.key.pop();
                    return;
                }
                KeyCode::Char(letter) if !setup.jev => {
                    if !letter.is_control() && !letter.is_whitespace() {
                        setup.key.push(letter);
                    }
                    return;
                }
                KeyCode::Left | KeyCode::Backspace => Cmd::Back,
                KeyCode::Char('q') => Cmd::Quit,
                _ => return,
            };
            self.setup_command(cmd);
            return;
        }
        // A question that takes a yes or a no, nothing else.
        if setup.stage == Stage::Startup {
            let cmd = match code {
                KeyCode::Char('y' | 'Y') => Cmd::Yes,
                KeyCode::Char('n' | 'N') => Cmd::No,
                KeyCode::Enter => Cmd::SetUp,
                KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => Cmd::Back,
                KeyCode::Char('q') => Cmd::Quit,
                _ => return,
            };
            self.setup_command(cmd);
            return;
        }
        let (folders, agents) = (setup.entries(), setup.choices.len());
        let (at, last) = match setup.stage {
            Stage::Folder => (&mut setup.cursor, folders.saturating_sub(1)),
            _ => (&mut setup.choice, agents.saturating_sub(1)),
        };
        match code {
            KeyCode::Down | KeyCode::Char('j') => *at = (*at + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => *at = at.saturating_sub(1),
            KeyCode::PageDown => *at = (*at + 10).min(last),
            KeyCode::PageUp => *at = at.saturating_sub(10),
            KeyCode::Home => *at = 0,
            KeyCode::End => *at = last,
            _ => {}
        }
        let refused = matches!(setup.standing, Standing::Refused(_) | Standing::Computer);
        let cmd = match (setup.stage, code) {
            (_, KeyCode::Char('q')) => Cmd::Quit,
            (Stage::Folder, KeyCode::Right | KeyCode::Char('l')) => Cmd::OpenFolder,
            (Stage::Folder, KeyCode::Left | KeyCode::Char('h') | KeyCode::Backspace) => {
                Cmd::FolderUp
            }
            // A folder that cannot be protected can only be looked into.
            (Stage::Folder, KeyCode::Enter) if refused => Cmd::OpenFolder,
            (Stage::Folder, KeyCode::Enter | KeyCode::Char('p')) => Cmd::Protect,
            (Stage::Folder, KeyCode::Char('m')) => Cmd::Each,
            (Stage::Folder, KeyCode::Esc) => Cmd::Skip,
            (Stage::Agents, KeyCode::Char(' ' | 'x')) => Cmd::Toggle,
            (Stage::Agents, KeyCode::Enter) => Cmd::SetUp,
            (
                Stage::Agents,
                KeyCode::Esc | KeyCode::Left | KeyCode::Char('h') | KeyCode::Backspace,
            ) => Cmd::Back,
            (Stage::Done, KeyCode::Char('a')) if setup.failed.is_none() => Cmd::Again,
            (Stage::Done, KeyCode::Enter | KeyCode::Esc | KeyCode::Char(' ')) => {
                if setup.failed.is_some() {
                    Cmd::Back
                } else {
                    Cmd::Finish
                }
            }
            _ => return,
        };
        self.setup_command(cmd);
    }

    /// Draws the setup below the header: one panel, and the buttons.
    pub(super) fn render_setup(&mut self, frame: &mut Frame, area: Rect) {
        let Some(mut setup) = self.setup.take() else {
            return;
        };
        // The buttons, on as many rows as they need, and the hint line.
        let (left, right, _) = setup.buttons();
        let rows = place_buttons(&left, &right, area.width).1;
        let [body, bar] =
            Layout::vertical([Constraint::Min(6), Constraint::Length(rows + 1)]).areas(area);
        // One step more while the question about sign-in is still open.
        let last = if setup.startup.is_some() { '5' } else { '4' };
        let (number, title) = match setup.stage {
            Stage::Folder => ('1', "WHICH PROJECT?"),
            Stage::Agents => ('2', "WHICH AI AGENTS?"),
            Stage::Ai => ('3', "AI HELP (OPTIONAL)"),
            Stage::Startup => ('4', "START AT SIGN-IN?"),
            Stage::Working => (last, "SETTING UP"),
            Stage::Done if setup.failed.is_some() => (last, "THAT DID NOT WORK"),
            Stage::Done => (last, "READY"),
        };
        let block = panel(Some(number), title, true).title(
            Line::from(Span::styled(
                format!(" first-time setup: step {number} of {last} "),
                Style::new().fg(DIM),
            ))
            .right_aligned(),
        );
        let inner = block.inner(body);
        frame.render_widget(block, body);
        let room = Rect {
            x: inner.x + 2,
            width: inner.width.saturating_sub(4),
            ..inner
        };
        match setup.stage {
            Stage::Folder => self.draw_picker(frame, room, &mut setup),
            Stage::Agents => self.draw_choices(frame, room, &setup),
            Stage::Ai => draw_ai(frame, room, &setup, self.tick),
            Stage::Startup => draw_startup(frame, room, &setup),
            Stage::Working => draw_working(frame, room, &setup, self.tick),
            Stage::Done => draw_done(frame, room, &setup),
        }
        self.draw_setup_bar(frame, bar, &setup);
        self.setup = Some(setup);
    }

    fn draw_picker(&mut self, frame: &mut Frame, area: Rect, setup: &mut Setup) {
        let width = area.width as usize;
        let mut lines = vec![Line::from("")];
        lines.extend(
            wrap_words(
                "Undone keeps save points of a project folder: whatever you or an AI agent changes \
                 in it can then be taken back. Which folder is your project?",
                width,
            )
            .into_iter()
            .map(|line| plain(line, TEXT)),
        );
        lines.push(Line::from(""));
        lines.push(bold(cut_left(&place(&setup.here), width), CYAN));
        let mut facts = format!(
            "{} and {} in it",
            count(setup.folders.len(), "folder"),
            count(setup.files, "file")
        );
        if setup.git {
            facts.push_str("  |  a git repository");
        }
        lines.push(plain(facts, DIM));
        match &setup.standing {
            Standing::Free => lines.push(plain("This folder can be protected.", GREEN)),
            Standing::Protected(root) if Path::new(root) == setup.here.as_path() || shown(&setup.here) == *root => lines.extend(
                wrap_words(
                    &format!("Protected already ({root}). You can still connect AI agents to it."),
                    width,
                )
                .into_iter()
                .map(|line| plain(line, GREEN)),
            ),
            Standing::Protected(root) => lines.extend(
                wrap_words(
                    &format!(
                        "Part of {root}, which is protected as one project. To make this folder a project of its own, go up there and press m."
                    ),
                    width,
                )
                .into_iter()
                .take(3)
                .map(|line| plain(line, GREEN)),
            ),
            Standing::Big(why) => {
                lines.push(plain(format!("This is a big folder: {why}."), ORANGE));
                lines.extend(
                    wrap_words(
                        "It can be protected all the same: the first copy takes longer and needs more room, and an undo there can also put back other programs' files.",
                        width,
                    )
                    .into_iter()
                    .take(3)
                    .map(|line| plain(line, DIM)),
                );
            }
            Standing::Computer => lines.push(plain("Pick a drive.", DIM)),
            Standing::Refused(why) => {
                lines.push(plain("This folder cannot be protected.", ORANGE));
                lines.extend(
                    wrap_words(&sentence(why), width)
                        .into_iter()
                        .take(3)
                        .map(|line| plain(line, DIM)),
                );
            }
        }
        lines.push(Line::from(""));
        let top = lines.len() as u16;
        frame.render_widget(Paragraph::new(lines), area);

        let list = Rect {
            y: area.y + top,
            height: area.height.saturating_sub(top),
            ..area
        };
        let visible = list.height as usize;
        let total = setup.entries();
        if visible == 0 {
            return;
        }
        if total == 0 {
            frame.render_widget(Paragraph::new(plain("   (no folders inside)", DIM)), list);
            return;
        }
        if setup.cursor < setup.scroll {
            setup.scroll = setup.cursor;
        } else if setup.cursor >= setup.scroll + visible {
            setup.scroll = setup.cursor + 1 - visible;
        }
        for (slot, index) in (setup.scroll..total).take(visible).enumerate() {
            let rect = Rect {
                y: list.y + slot as u16,
                height: 1,
                ..list
            };
            let (name, note) = if setup.up && index == 0 {
                ("..".to_string(), "one folder up")
            } else {
                (
                    format!("{}/", setup.folders[index - usize::from(setup.up)]),
                    "",
                )
            };
            let chosen = index == setup.cursor;
            let ground = if chosen {
                SELECT
            } else if inside(self.mouse, rect) {
                HOVER
            } else {
                PANEL
            };
            let line = Line::from(vec![
                Span::styled(
                    if chosen { " > " } else { "   " },
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{:<34}", cut(&name, 34)),
                    Style::new().fg(TEXT).add_modifier(if chosen {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
                ),
                Span::styled(note, Style::new().fg(DIM)),
            ]);
            frame.render_widget(Paragraph::new(line).style(Style::new().bg(ground)), rect);
            self.zones.push((rect, Hit::Folder(index)));
        }
        let below = total.saturating_sub(setup.scroll + visible);
        if below > 0 {
            let text = format!(" v {below} more below ");
            let width = (text.len() as u16).min(list.width);
            frame.render_widget(
                Paragraph::new(plain(text, DIM)),
                Rect {
                    x: list.right() - width,
                    y: list.bottom() - 1,
                    width,
                    height: 1,
                },
            );
        }
    }

    fn draw_choices(&mut self, frame: &mut Frame, area: Rect, setup: &Setup) {
        let width = area.width as usize;
        let mut lines = vec![
            Line::from(""),
            Line::from(vec![
                Span::styled("Project: ", Style::new().fg(DIM)),
                Span::styled(
                    cut_left(&shown(&setup.here), width.saturating_sub(9)),
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(""),
        ];
        lines.extend(
            wrap_words(
                "Which AI agents work in this project? Every agent you tick takes a save point by \
                 itself before each task, and gets an undo tool: tell it \"undo that\" and its \
                 work is put back in one step.",
                width,
            )
            .into_iter()
            .map(|line| plain(line, TEXT)),
        );
        lines.push(Line::from(""));
        let top = lines.len() as u16;
        for _ in &setup.choices {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(""));
        let mut closing = String::new();
        if matches!(setup.standing, Standing::Free) {
            closing.push_str(
                "The folder is protected in the same step: a first copy of every file is saved. ",
            );
        }
        closing.push_str(
            "All of it is written inside the project folder only, and can be taken back out: undone disconnect",
        );
        lines.extend(
            wrap_words(&closing, width)
                .into_iter()
                .map(|line| plain(line, DIM)),
        );
        frame.render_widget(Paragraph::new(lines), area);

        for (index, choice) in setup.choices.iter().enumerate() {
            let rect = Rect {
                y: area.y + top + index as u16,
                height: 1,
                ..area
            }
            .intersection(area);
            if rect.height == 0 {
                break;
            }
            let (name, note) = choice.words();
            let note_color = if choice.found { GREEN } else { DIM };
            let chosen = index == setup.choice;
            let ground = if chosen {
                SELECT
            } else if inside(self.mouse, rect) {
                HOVER
            } else {
                PANEL
            };
            let strong = if chosen {
                Modifier::BOLD
            } else {
                Modifier::empty()
            };
            let line = Line::from(vec![
                Span::styled(
                    if chosen { " > " } else { "   " },
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    if choice.on { "[x] " } else { "[ ] " },
                    Style::new()
                        .fg(if choice.on { GREEN } else { DIM })
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{name:<20}"),
                    Style::new().fg(TEXT).add_modifier(strong),
                ),
                Span::styled(note, Style::new().fg(note_color)),
            ]);
            frame.render_widget(Paragraph::new(line).style(Style::new().bg(ground)), rect);
            self.zones.push((rect, Hit::Choice(index)));
        }
    }

    /// The buttons of the step on screen, and under them a hint or the
    /// last message.
    fn draw_setup_bar(&mut self, frame: &mut Frame, area: Rect, setup: &Setup) {
        let (left, right, hint) = setup.buttons();
        self.draw_buttons(frame, area, &left, &right);
        let line = Rect {
            y: area.bottom().saturating_sub(1),
            height: 1,
            ..area
        };
        let said = match &self.toast {
            Some((text, color, until)) if self.tick < *until => bold(format!(" {text}"), *color),
            _ => plain(hint, DIM),
        };
        frame.render_widget(Paragraph::new(said), line);
    }
}

impl Setup {
    /// The buttons of the step on screen (left and right), and the hint
    /// under them.
    fn buttons(&self) -> (Vec<Button>, Vec<Button>, &'static str) {
        let setup = self;
        let mut left: Vec<Button> = Vec::new();
        let mut right: Vec<Button> = vec![("Quit", "q", TEXT, false, Cmd::Quit)];
        let hint = match setup.stage {
            Stage::Folder => {
                match setup.standing {
                    Standing::Free => {
                        left.push(("Protect this folder", "enter", GREEN, true, Cmd::Protect));
                        left.push(("Open the marked folder", "->", CYAN, false, Cmd::OpenFolder));
                    }
                    Standing::Protected(_) => {
                        left.push(("Use this folder", "enter", GREEN, true, Cmd::Protect));
                        left.push(("Open the marked folder", "->", CYAN, false, Cmd::OpenFolder));
                    }
                    Standing::Big(_) => {
                        left.push(("Protect it anyway", "enter", ORANGE, true, Cmd::Protect));
                        left.push(("Open the marked folder", "->", CYAN, false, Cmd::OpenFolder));
                    }
                    Standing::Refused(_) | Standing::Computer => {
                        left.push((
                            "Open the marked folder",
                            "enter",
                            CYAN,
                            true,
                            Cmd::OpenFolder,
                        ));
                    }
                }
                if setup.holds_projects() {
                    left.push(("One project per folder in it", "m", CYAN, false, Cmd::Each));
                }
                if setup.up {
                    left.push(("One folder up", "<-", CYAN, false, Cmd::FolderUp));
                }
                right.insert(0, ("Not now", "esc", TEXT, false, Cmd::Skip));
                " Click a folder to open it, or use the arrow keys. Nothing is changed before the last step."
            }
            Stage::Agents => {
                left.push(("Next", "enter", GREEN, true, Cmd::SetUp));
                left.push(("Tick or untick", "space", CYAN, false, Cmd::Toggle));
                left.push(("Back", "esc", TEXT, false, Cmd::Back));
                " Click a line to tick it. Agents can be added or taken out later: undone connect, undone disconnect"
            }
            Stage::Startup => {
                // Two answers of the same weight: neither is the default.
                left.push(("Yes, start at sign-in", "y", GREEN, true, Cmd::Yes));
                left.push(("No", "n", YELLOW, true, Cmd::No));
                left.push(("Back", "esc", TEXT, false, Cmd::Back));
                " Asked once. Change it any time: undone startup on, undone startup off"
            }
            Stage::Ai => {
                let next = if setup.startup.is_some() {
                    "Next"
                } else {
                    "Set it up"
                };
                left.push((next, "enter", GREEN, true, Cmd::SetUp));
                left.push(("Back", "esc", TEXT, false, Cmd::Back));
                if !setup.jev {
                    // Letters go into the key field here.
                    right = vec![("Quit", "ctrl+c", TEXT, false, Cmd::Quit)];
                    " Both are optional. With the field left empty, Jev is simply not connected: i (AI help) in the window does it later."
                } else {
                    " Both are optional and can be changed later: undone ai setup"
                }
            }
            Stage::Working => {
                right.clear();
                " One moment..."
            }
            Stage::Done if setup.failed.is_some() => {
                left.push(("Back", "esc", YELLOW, true, Cmd::Back));
                " Nothing here can lose data."
            }
            Stage::Done => {
                left.push(("Open the window", "enter", GREEN, true, Cmd::Finish));
                left.push(("Set up another project", "a", CYAN, false, Cmd::Again));
                " Come back any time: type undone."
            }
        };
        (left, right, hint)
    }
}

/// The AI step: what Explain and the on-task check are for, what each will
/// use, and the field for Jev's key.
fn draw_ai(frame: &mut Frame, area: Rect, setup: &Setup, tick: u64) {
    let lines = ai_lines(
        setup.explain.as_deref(),
        setup.jev,
        &setup.key,
        tick,
        area.width as usize,
    );
    frame.render_widget(Paragraph::new(lines), area);
}

/// What Explain and Jev are for, which model Explain uses, and the field
/// for Jev's key (only how long the key is shows, never the key). In the
/// setup and in the window's "AI help".
pub(super) fn ai_lines(
    explain: Option<&str>,
    jev: bool,
    key: &str,
    tick: u64,
    width: usize,
) -> Vec<Line<'static>> {
    let text = |words: &str, color: Color| -> Vec<Line<'static>> {
        wrap_words(words, width)
            .into_iter()
            .map(|line| plain(line, color))
            .collect()
    };
    let mut lines = vec![Line::from("")];

    lines.push(bold("EXPLAIN  (the e key in the window)", TEXT));
    lines.extend(text(
        "  A chat model reads what a step changed and says it in plain words: what was done, and what to look at.",
        TEXT,
    ));
    match explain {
        Some(place) => lines.push(plain(
            format!("  [x] Uses {place}. No API key needed."),
            GREEN,
        )),
        None => lines.extend(text(
            "  [ ] No model found here. Any time later: undone ai setup claude | codex | ollama | openai | ...",
            DIM,
        )),
    }
    lines.push(Line::from(""));

    lines.push(bold("ON TASK?  (the t key, on an AI agent's step)", TEXT));
    lines.extend(text(
        "  Jev is a decision model by TypeSafe. For every change an agent made it gives a number: how likely \
         is this part of what you asked for? 97% is fine, 12% is the agent doing something you did not ask. \
         It also says whether the agent cut corners. Explain then takes those numbers into account.",
        TEXT,
    ));
    if jev {
        lines.push(plain("  [x] Jev is connected: its key was found.", GREEN));
    } else {
        lines.extend(text(
            "  It needs a TypeSafe API key (typesafe.ai). Paste it here, or leave the field empty: without Jev \
             the check still works, with the Explain model, but less sharp.",
            DIM,
        ));
        lines.push(Line::from(""));
        // The key is never shown: only how much of it is there.
        let cursor = if (tick / 5).is_multiple_of(2) {
            "_"
        } else {
            " "
        };
        let shown = if key.is_empty() {
            format!("{cursor}{}", " ".repeat(39))
        } else {
            let stars = "*".repeat(key.chars().count().min(38));
            format!(
                "{stars}{cursor}{}",
                " ".repeat(39usize.saturating_sub(stars.len()))
            )
        };
        let note = match key.chars().count() {
            0 => "  (empty: Jev is not connected)".to_string(),
            count => format!("  {count} characters"),
        };
        lines.push(Line::from(vec![
            Span::styled(
                "  Jev key: ",
                Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("[{shown}]"), Style::new().fg(CYAN).bg(SELECT)),
            Span::styled(note, Style::new().fg(DIM)),
        ]));
        if !key.is_empty() {
            lines.push(plain(
                "           Never shown; kept in this computer's key store, not in a file.",
                DIM,
            ));
        }
    }
    lines
}

/// The question about the computer: should the watcher start when the
/// person signs in? What each answer means, and what a yes writes where.
fn draw_startup(frame: &mut Frame, area: Rect, setup: &Setup) {
    let width = area.width as usize;
    let text = |words: &str, color: Color| -> Vec<Line<'static>> {
        wrap_words(words, width)
            .into_iter()
            .map(|line| plain(line, color))
            .collect()
    };
    let mut lines = vec![Line::from("")];
    lines.extend(text(
        "Undone records changes while its watcher runs. The watcher is started by whatever uses \
         Undone first: this window, a command, an AI agent that reports its work. After you \
         switch the computer on, that can be a while.",
        TEXT,
    ));
    lines.push(Line::from(""));
    lines.push(bold(
        "Should the watcher start by itself when you sign in to this computer?",
        CYAN,
    ));
    lines.push(Line::from(""));
    lines.push(bold("YES", GREEN));
    lines.extend(text(
        "  Every change is recorded from the first minute, also before any agent or command has run.",
        TEXT,
    ));
    let adds = match &setup.startup {
        Some(Place::RunKey(_)) => {
            "  Undone is added to the programs Windows starts at sign-in: you will find it under \
             Startup apps (Task Manager, or Settings > Apps > Startup). A console window may \
             blink for a moment at sign-in."
                .to_string()
        }
        Some(place) => format!("  One thing is written: {}.", place.words()),
        None => String::new(),
    };
    lines.extend(text(&adds, DIM));
    lines.push(Line::from(""));
    lines.push(bold("NO", YELLOW));
    lines.extend(text(
        "  Nothing is added to the computer. The watcher starts with the first Undone command or \
         AI agent task; what changed before that is saved then, as one step.",
        TEXT,
    ));
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_working(frame: &mut Frame, area: Rect, setup: &Setup, tick: u64) {
    const SPIN: [&str; 4] = ["|", "/", "-", "\\"];
    let width = area.width as usize;
    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled(
                format!("{} ", SPIN[(tick / 2 % 4) as usize]),
                Style::new().fg(YELLOW).add_modifier(Modifier::BOLD),
            ),
            Span::styled("Saving the first copy of ", Style::new().fg(TEXT)),
            Span::styled(
                cut_left(&shown(&setup.here), width.saturating_sub(28)),
                Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        plain(
            "A big folder takes a moment. Nothing in it is changed.",
            DIM,
        ),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_done(frame: &mut Frame, area: Rect, setup: &Setup) {
    let width = area.width as usize;
    let mut lines = vec![Line::from("")];
    if let Some(error) = &setup.failed {
        lines.extend(
            wrap_words(&sentence(error), width)
                .into_iter()
                .map(|line| plain(line, ORANGE)),
        );
        lines.push(Line::from(""));
        lines.push(plain(
            "Go back to pick another folder or other agents, and try again.",
            TEXT,
        ));
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }
    for done in &setup.done {
        for (number, line) in wrap_words(done, width.saturating_sub(2))
            .into_iter()
            .enumerate()
        {
            lines.push(Line::from(vec![
                Span::styled(
                    if number == 0 { "+ " } else { "  " },
                    Style::new().fg(GREEN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(line, Style::new().fg(TEXT)),
            ]));
        }
    }
    lines.push(Line::from(""));
    lines.push(bold("WHAT NOW", TEXT));
    for (number, text) in [
        "Work as usual, or start your AI agent in the project folder. An agent that is running \
         right now: start it anew, to be sure it picks this up.",
        "To take something back, tell the agent \"undo that\". Or type undone: every step is \
         listed there, and one click undoes it.",
    ]
    .into_iter()
    .enumerate()
    {
        for (row, line) in wrap_words(text, width.saturating_sub(4))
            .into_iter()
            .enumerate()
        {
            let lead = if row == 0 {
                format!(" {}  ", number + 1)
            } else {
                "    ".to_string()
            };
            lines.push(Line::from(vec![
                Span::styled(lead, Style::new().fg(CYAN).add_modifier(Modifier::BOLD)),
                Span::styled(line, Style::new().fg(TEXT)),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod tests {
    use super::{count, sentence};

    #[test]
    fn an_engine_message_becomes_a_sentence() {
        assert_eq!(
            sentence("that folder overlaps with the protected folder C:\\a"),
            "That folder overlaps with the protected folder C:\\a."
        );
        assert_eq!(sentence("Already a sentence."), "Already a sentence.");
        assert_eq!(sentence("  "), "");
    }

    #[test]
    fn things_are_counted_in_words() {
        assert_eq!(count(0, "folder"), "no folders");
        assert_eq!(count(1, "file"), "1 file");
        assert_eq!(count(12, "file"), "12 files");
    }
}
