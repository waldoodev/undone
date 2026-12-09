//! The list of protected projects: show one of them, all of them, or set
//! up one more.

use super::input::inside;
use super::text::cut_left;
use super::theme::{ASCII, BG, CYAN, DIM, GREEN, HOVER, SELECT, TEXT};
use super::{App, Cmd, Hit, Popup};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use std::path::Path;

impl App {
    /// The short name of a project: its folder name.
    pub(super) fn project_name(path: &str) -> String {
        Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string())
    }

    /// The lines of the list: "all", each project, "add".
    fn project_lines(&self) -> usize {
        self.roots.len() + 2
    }

    pub(super) fn open_projects(&mut self) {
        let marked = match &self.project {
            Some(project) => self
                .roots
                .iter()
                .position(|root| root == project)
                .map_or(0, |at| at + 1),
            None => 0,
        };
        self.popup = Some(Popup::Projects(marked));
    }

    /// Shows one project (or all of them, or opens the setup for a new one).
    pub(super) fn pick_project(&mut self, line: usize) {
        self.popup = None;
        if line > self.roots.len() {
            self.begin_setup();
            return;
        }
        let project = line
            .checked_sub(1)
            .and_then(|at| self.roots.get(at))
            .cloned();
        self.show_project(project);
    }

    /// Switches the window to a project, or to all of them.
    pub(super) fn show_project(&mut self, project: Option<String>) {
        if project == self.project {
            return;
        }
        let name = project.as_deref().map(App::project_name);
        self.project = project;
        // Every step looks different now.
        self.reports.clear();
        self.tasks.clear();
        self.selected = 0;
        self.task_scroll = 0;
        self.diff = None;
        self.focus = super::Focus::Tasks;
        self.refresh(true);
        match name {
            Some(name) => self.say(format!("Showing {name} only. Press p for the others."), DIM),
            None => self.say("Showing all projects.", DIM),
        }
    }

    pub(super) fn projects_key(&mut self, code: KeyCode) {
        let Some(Popup::Projects(marked)) = &mut self.popup else {
            return;
        };
        let last = self.roots.len() + 1;
        match code {
            KeyCode::Down | KeyCode::Char('j') => *marked = (*marked + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => *marked = marked.saturating_sub(1),
            KeyCode::Home => *marked = 0,
            KeyCode::End => *marked = last,
            KeyCode::Enter | KeyCode::Char(' ') => {
                let line = *marked;
                self.pick_project(line);
            }
            KeyCode::Char('a') | KeyCode::Char('s') => self.pick_project(last),
            KeyCode::Char(digit @ '1'..='9') => {
                let line = digit as usize - '0' as usize;
                if line <= self.roots.len() {
                    self.pick_project(line);
                }
            }
            KeyCode::Char('0') => self.pick_project(0),
            _ => self.popup = None,
        }
    }

    pub(super) fn render_projects(&mut self, frame: &mut Frame, area: Rect, marked: usize) {
        let lines = self.project_lines();
        let width = (area.width * 2 / 3)
            .clamp(50, 90)
            .min(area.width.saturating_sub(4));
        let height = (lines as u16 + 6).min(area.height.saturating_sub(2));
        let rect = Rect {
            x: area.x + (area.width.saturating_sub(width)) / 2,
            y: area.y + (area.height.saturating_sub(height)) / 2,
            width,
            height,
        };
        // A click outside closes the list.
        self.zones.clear();
        self.zones.push((area, Hit::Cmd(Cmd::No)));
        self.zones.push((rect, Hit::Nothing));
        frame.render_widget(Clear, rect);
        let block = Block::bordered()
            .border_set(ASCII)
            .border_style(Style::new().fg(CYAN).add_modifier(Modifier::BOLD))
            .title(Line::from(Span::styled(
                "[ PROJECTS ]",
                Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
            )))
            .style(Style::new().bg(Color::Rgb(26, 29, 40)));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                " Which project should the window show?",
                Style::new().fg(TEXT),
            ))),
            Rect { height: 1, ..inner },
        );
        let room = inner.width.saturating_sub(12) as usize;
        for line in 0..lines {
            let y = inner.y + 2 + line as u16;
            if y >= inner.bottom().saturating_sub(1) {
                break;
            }
            let row = Rect {
                x: inner.x + 1,
                y,
                width: inner.width.saturating_sub(2),
                height: 1,
            };
            let (key, name, path, color) = if line == 0 {
                (
                    "0".to_string(),
                    "All projects".to_string(),
                    String::new(),
                    TEXT,
                )
            } else if line <= self.roots.len() {
                let root = &self.roots[line - 1];
                (
                    if line <= 9 {
                        line.to_string()
                    } else {
                        " ".into()
                    },
                    App::project_name(root),
                    cut_left(root, room.saturating_sub(24)),
                    TEXT,
                )
            } else {
                (
                    "a".to_string(),
                    "+ Add a project".to_string(),
                    String::new(),
                    GREEN,
                )
            };
            let shown = match (&self.project, line) {
                (None, 0) => true,
                (Some(project), at) if at >= 1 && at <= self.roots.len() => {
                    &self.roots[at - 1] == project
                }
                _ => false,
            };
            let ground = if line == marked {
                SELECT
            } else if inside(self.mouse, row) {
                HOVER
            } else {
                Color::Rgb(26, 29, 40)
            };
            let spans = vec![
                Span::styled(
                    if line == marked { "> " } else { "  " },
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("({key}) "), Style::new().fg(DIM)),
                Span::styled(
                    format!("{name:<22}"),
                    Style::new().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(path, Style::new().fg(DIM)),
                Span::styled(if shown { "  (shown)" } else { "" }, Style::new().fg(GREEN)),
            ];
            frame.render_widget(
                Paragraph::new(Line::from(spans)).style(Style::new().bg(ground)),
                row,
            );
            self.zones.push((row, Hit::Project(line)));
        }
        let hint = Rect {
            y: inner.bottom().saturating_sub(1),
            height: 1,
            ..inner
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                " Click one, or press its key.   (esc) close",
                Style::new().fg(DIM).bg(BG),
            ))),
            hint,
        );
    }
}
