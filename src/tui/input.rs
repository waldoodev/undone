//! Keys, clicks and the mouse wheel.

use super::rows::{FILTERS, Row};
use super::theme::DIM;
use super::{Action, App, Cmd, Focus, Hit, Mood, Popup};
use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;

impl App {
    fn command(&mut self, cmd: Cmd) {
        // While the setup is open, every button on screen is one of its own.
        if self.setup.is_some() {
            self.setup_command(cmd);
            return;
        }
        match cmd {
            Cmd::Yes => {
                if let Some(Popup::Confirm { action, .. }) = self.popup.take() {
                    self.run(action);
                }
            }
            Cmd::No => self.popup = None,
            Cmd::UndoStep => self.ask_undo_task(),
            Cmd::RestoreFile => self.ask_restore_file(),
            Cmd::Redo => self.popup = Some(Popup::Confirm { text: "Take the last undo back?\n\nThe files go back to how they were right before it.".into(), yes: "Yes, redo", action: Action::Redo }),
            Cmd::Watch => self.toggle_watch(),
            Cmd::Explain => self.explain(),
            Cmd::OnTask => self.on_task(),
            Cmd::Help => self.popup = Some(Popup::Help),
            Cmd::Quit => self.quit = true,
            Cmd::Back => match self.focus {
                Focus::Diff => {
                    self.diff = None;
                    self.focus = Focus::Changes;
                }
                Focus::Changes => self.focus = Focus::Tasks,
                Focus::Tasks => {}
            },
            Cmd::NextChange => self.jump_change(true),
            Cmd::PrevChange => self.jump_change(false),
            Cmd::Setup => self.begin_setup(),
            Cmd::Projects => self.open_projects(),
            Cmd::AiHelp => self.open_ai_help(),
            Cmd::SaveKey => self.save_jev(),
            Cmd::Versions => self.open_versions(),
            Cmd::Name => self.open_name(),
            Cmd::SaveName => self.save_name(),
            Cmd::Protect
            | Cmd::OpenFolder
            | Cmd::FolderUp
            | Cmd::Toggle
            | Cmd::SetUp
            | Cmd::Skip
            | Cmd::Finish
            | Cmd::Each
            | Cmd::Again => {}
        }
    }

    pub fn key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        if code == KeyCode::Char('c') && modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        if self.setup.is_some() {
            self.setup_key(code);
            return;
        }
        match &mut self.popup {
            Some(Popup::Confirm { .. }) => {
                match code {
                    KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                        self.command(Cmd::Yes)
                    }
                    KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Char('q') => {
                        self.command(Cmd::No)
                    }
                    _ => {}
                }
                return;
            }
            Some(Popup::Message { scroll, .. }) => {
                match code {
                    KeyCode::Down | KeyCode::Char('j') => *scroll += 1,
                    KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                    KeyCode::PageDown | KeyCode::Char(' ') => *scroll += 10,
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
                    _ => self.popup = None,
                }
                return;
            }
            Some(Popup::Projects(_)) => {
                self.projects_key(code);
                return;
            }
            Some(Popup::Ai { .. }) => {
                self.ai_help_key(code);
                return;
            }
            Some(Popup::Versions { .. }) => {
                self.versions_key(code);
                return;
            }
            Some(Popup::Name { .. }) => {
                self.name_key(code);
                return;
            }
            Some(Popup::Help) => {
                self.popup = None;
                return;
            }
            None => {}
        }
        match code {
            KeyCode::Char('q') if self.focus != Focus::Diff => self.quit = true,
            KeyCode::Char('?') | KeyCode::F(1) => self.command(Cmd::Help),
            KeyCode::Char('R') | KeyCode::F(5) => {
                self.refresh(true);
                self.say("Refreshed.", DIM);
            }
            KeyCode::Char('s') => self.command(Cmd::Setup),
            KeyCode::Char('p') => self.command(Cmd::Projects),
            KeyCode::Char('i') => self.command(Cmd::AiHelp),
            KeyCode::Char('v') => self.command(Cmd::Versions),
            KeyCode::Char('m') => self.command(Cmd::Name),
            KeyCode::Char('w') => self.command(Cmd::Watch),
            KeyCode::Char('e') => self.command(Cmd::Explain),
            KeyCode::Char('t') => self.command(Cmd::OnTask),
            KeyCode::Char('r') => self.command(Cmd::Redo),
            KeyCode::Char('U') => self.command(Cmd::UndoStep),
            KeyCode::Char(digit @ '1'..='7') => {
                self.set_filter(FILTERS[digit as usize - '1' as usize])
            }
            _ => match self.focus {
                Focus::Tasks => self.key_tasks(code),
                Focus::Changes => self.key_changes(code),
                Focus::Diff => self.key_diff(code),
            },
        }
    }

    fn key_tasks(&mut self, code: KeyCode) {
        let last = self.tasks.len().saturating_sub(1);
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.selected = (self.selected + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::PageDown => self.selected = (self.selected + 8).min(last),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(8),
            KeyCode::Home | KeyCode::Char('g') => self.selected = 0,
            KeyCode::End | KeyCode::Char('G') => self.selected = last,
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => {
                if self.rows.iter().any(Row::selectable) {
                    self.focus = Focus::Changes;
                }
            }
            KeyCode::Char('u') | KeyCode::Backspace | KeyCode::Delete => {
                self.command(Cmd::UndoStep)
            }
            KeyCode::Esc => self.say("Press q to quit.", DIM),
            _ => {}
        }
    }

    fn move_row(&mut self, step: isize) {
        let mut index = self.row as isize;
        loop {
            index += step;
            if index < 0 || index >= self.rows.len() as isize {
                return;
            }
            if self.rows[index as usize].selectable() {
                self.row = index as usize;
                return;
            }
        }
    }

    fn key_changes(&mut self, code: KeyCode) {
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.move_row(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_row(-1),
            KeyCode::PageDown => (0..10).for_each(|_| self.move_row(1)),
            KeyCode::PageUp => (0..10).for_each(|_| self.move_row(-1)),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Esc | KeyCode::Tab | KeyCode::BackTab => {
                self.command(Cmd::Back)
            }
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.open_diff(),
            KeyCode::Char('u') | KeyCode::Backspace | KeyCode::Delete => {
                self.command(Cmd::RestoreFile)
            }
            _ => {}
        }
    }

    fn key_diff(&mut self, code: KeyCode) {
        let Some(diff) = &mut self.diff else {
            self.focus = Focus::Changes;
            return;
        };
        let last = diff.lines.len().saturating_sub(1);
        match code {
            KeyCode::Down | KeyCode::Char('j') => diff.scroll = (diff.scroll + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => diff.scroll = diff.scroll.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => diff.scroll = (diff.scroll + 20).min(last),
            KeyCode::PageUp => diff.scroll = diff.scroll.saturating_sub(20),
            KeyCode::Home | KeyCode::Char('g') => diff.scroll = 0,
            KeyCode::End | KeyCode::Char('G') => diff.scroll = last,
            KeyCode::Char('n') => self.command(Cmd::NextChange),
            KeyCode::Char('N') => self.command(Cmd::PrevChange),
            KeyCode::Esc
            | KeyCode::Left
            | KeyCode::Char('h')
            | KeyCode::Char('q')
            | KeyCode::Backspace => self.command(Cmd::Back),
            KeyCode::Char('u') | KeyCode::Delete => self.command(Cmd::RestoreFile),
            _ => {}
        }
    }

    /// A mouse event at a cell of the screen.
    pub fn mouse(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        self.mouse = Some((column, row));
        match kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self
                    .zones
                    .iter()
                    .rev()
                    .find(|(rect, _)| inside(Some((column, row)), *rect))
                    .map(|(_, hit)| *hit);
                if let Some(hit) = hit {
                    self.click(hit);
                }
            }
            MouseEventKind::ScrollDown => self.wheel(column, row, true),
            MouseEventKind::ScrollUp => self.wheel(column, row, false),
            _ => {}
        }
    }

    pub(super) fn click(&mut self, hit: Hit) {
        match hit {
            Hit::Step(index) => {
                if index < self.tasks.len() {
                    self.selected = index;
                    self.focus = Focus::Tasks;
                    self.diff = None;
                }
            }
            Hit::Row(index) => {
                if self.rows.get(index).is_some_and(Row::selectable) {
                    self.row = index;
                    self.focus = Focus::Changes;
                    self.open_diff();
                }
            }
            Hit::Tab(filter) => self.set_filter(filter),
            Hit::Cmd(cmd) => self.command(cmd),
            Hit::Folder(index) => self.setup_open(index),
            Hit::Choice(index) => self.setup_tick(index),
            Hit::Project(line) => self.pick_project(line),
            Hit::Version(line) => self.pick_version(line),
            Hit::Mascot => {
                self.set_mood(Mood::Happy, 14);
                self.greeting_until = self.tick + 45;
            }
            Hit::Nothing => {}
        }
    }

    pub(super) fn wheel(&mut self, column: u16, row: u16, down: bool) {
        match &mut self.popup {
            Some(Popup::Message { scroll, .. }) => {
                *scroll = if down {
                    *scroll + 2
                } else {
                    scroll.saturating_sub(2)
                };
                return;
            }
            Some(Popup::Versions {
                versions, marked, ..
            }) => {
                *marked = if down {
                    (*marked + 1).min(versions.len().saturating_sub(1))
                } else {
                    marked.saturating_sub(1)
                };
                return;
            }
            Some(_) => return,
            None => {}
        }
        if let Some(setup) = &mut self.setup {
            setup.wheel(down);
            return;
        }
        let at = Some((column, row));
        if inside(at, self.tasks_area) {
            let last = self.tasks.len().saturating_sub(1);
            self.selected = if down {
                (self.selected + 1).min(last)
            } else {
                self.selected.saturating_sub(1)
            };
            self.focus = Focus::Tasks;
            self.diff = None;
        } else if inside(at, self.right_area) {
            if let (Focus::Diff, Some(diff)) = (self.focus, &mut self.diff) {
                let last = diff.lines.len().saturating_sub(1);
                diff.scroll = if down {
                    (diff.scroll + 3).min(last)
                } else {
                    diff.scroll.saturating_sub(3)
                };
            } else if self.rows.iter().any(Row::selectable) {
                self.focus = Focus::Changes;
                for _ in 0..2 {
                    self.move_row(if down { 1 } else { -1 });
                }
            }
        }
    }
}

pub(super) fn inside(mouse: Option<(u16, u16)>, rect: Rect) -> bool {
    mouse.is_some_and(|(x, y)| {
        x >= rect.x
            && x < rect.x.saturating_add(rect.width)
            && y >= rect.y
            && y < rect.y.saturating_add(rect.height)
    })
}
