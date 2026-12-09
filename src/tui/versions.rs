//! Versions, made plain: every saved version of one file (and bringing any
//! of them back), and giving the moment a name to go back to later.

use super::input::inside;
use super::text::{cut, size, when, when_exact};
use super::theme::{ASCII, BG, CYAN, DIM, GREEN, HOVER, RED, SELECT, TEXT, YELLOW};
use super::{Action, App, Cmd, Focus, Hit, Popup};
use crate::engine::FileVersion;
use crate::model::{ChangeKind, PointKind};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use std::path::Path;

const GROUND: Color = Color::Rgb(26, 29, 40);

/// Who a saved version of a file is by, as far as the save point says.
fn by(version: &FileVersion) -> String {
    let point = &version.point;
    match point.kind {
        PointKind::Baseline => "first copy".into(),
        PointKind::Undo => "an undo".into(),
        // Found at the start of a task or of an undo: changed before it.
        PointKind::Task | PointKind::PreUndo => "you".into(),
        PointKind::Mark | PointKind::Auto => match &point.agent {
            Some(agent) => format!("AI: {agent}"),
            None => "you".into(),
        },
    }
}

impl App {
    /// `v`: every saved version of the file that is picked on the right.
    pub(super) fn open_versions(&mut self) {
        if self.focus == Focus::Tasks {
            self.say(
                "Click a file on the right first. Then v shows every saved version of it.",
                YELLOW,
            );
            return;
        }
        let Some((file, _)) = self.selected_file() else {
            self.say(
                "Click a file on the right first. Then v shows every saved version of it.",
                YELLOW,
            );
            return;
        };
        let Some(path) = self.paths_of(&file).into_iter().next() else {
            return;
        };
        let listed = self.open().and_then(|history| history.file_history(&path));
        match listed {
            Ok((name, versions)) if !versions.is_empty() => {
                self.popup = Some(Popup::Versions {
                    name,
                    path,
                    versions,
                    marked: 0,
                });
            }
            Ok(_) => self.say("No version of this file is saved yet.", YELLOW),
            Err(error) => self.say(error.to_string(), RED),
        }
    }

    pub(super) fn versions_key(&mut self, code: KeyCode) {
        let Some(Popup::Versions {
            versions, marked, ..
        }) = &mut self.popup
        else {
            return;
        };
        let last = versions.len().saturating_sub(1);
        match code {
            KeyCode::Down | KeyCode::Char('j') => *marked = (*marked + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => *marked = marked.saturating_sub(1),
            KeyCode::PageDown => *marked = (*marked + 8).min(last),
            KeyCode::PageUp => *marked = marked.saturating_sub(8),
            KeyCode::Home => *marked = 0,
            KeyCode::End => *marked = last,
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('u') => {
                let line = *marked;
                self.pick_version(line);
            }
            _ => self.popup = None,
        }
    }

    /// Asks whether the file should go back to one of its versions.
    pub(super) fn pick_version(&mut self, line: usize) {
        let Some(Popup::Versions {
            name,
            path,
            versions,
            ..
        }) = self.popup.take()
        else {
            return;
        };
        let Some(version) = versions.get(line) else {
            return;
        };
        let what = match version.size {
            Some(bytes) => format!(
                "The version saved {} comes back ({}, by {}).",
                when(version.point.time_ms),
                size(bytes),
                by(version)
            ),
            None => format!(
                "At that moment ({}) the file was deleted, so it is removed again.",
                when(version.point.time_ms)
            ),
        };
        self.popup = Some(Popup::Confirm {
            text: format!(
                "Bring this version of the file back?\n\n  {}\n\n{what}\nNo other file changes. The version it has now is kept first, so Redo takes this back.",
                cut(&name, 60)
            ),
            yes: "Yes, bring it back",
            action: Action::Undo {
                target: version.point.id,
                paths: vec![path],
            },
        });
    }

    pub(super) fn render_versions(&mut self, frame: &mut Frame, area: Rect) {
        let Some(Popup::Versions {
            name,
            versions,
            marked,
            ..
        }) = &self.popup
        else {
            return;
        };
        let (name, versions, marked) = (name.clone(), versions.clone(), *marked);
        // Which step of the list on the left each version was saved in, so
        // the two views say the same thing about a moment.
        let steps: Vec<String> = versions
            .iter()
            .map(|version| {
                let id = version.point.id;
                self.tasks
                    .iter()
                    .find(|task| task.until == Some(id))
                    .or_else(|| {
                        self.tasks.iter().find(|task| {
                            task.since < id && task.until.is_none_or(|until| id <= until)
                        })
                    })
                    .map(|task| task.title.clone())
                    .or_else(|| version.point.label.clone())
                    .unwrap_or_default()
            })
            .collect();
        let width = area.width.saturating_sub(4).clamp(40, 110);
        let height = (versions.len() as u16 + 7).min(area.height.saturating_sub(2));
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
        let short = Path::new(&name)
            .file_name()
            .map(|file| file.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.clone());
        let block = Block::bordered()
            .border_set(ASCII)
            .border_style(Style::new().fg(CYAN).add_modifier(Modifier::BOLD))
            .title(Line::from(Span::styled(
                format!(
                    "[ EVERY SAVED VERSION OF {} ]",
                    cut(&short, 40).to_uppercase()
                ),
                Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
            )))
            .style(Style::new().bg(GROUND));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let count = versions.len();
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(Span::styled(
                    format!(
                        " {count} version{} of {} {} kept, newest first. Pick one to bring it back.",
                        if count == 1 { "" } else { "s" },
                        cut(&name, 50),
                        if count == 1 { "is" } else { "are" },
                    ),
                    Style::new().fg(TEXT),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    format!(
                        "      {:<14}{:<20}{:<10}{:>10}   {}",
                        "WHEN", "BY", "WHAT", "SIZE", "IN THE STEP"
                    ),
                    Style::new().fg(DIM),
                )),
            ]),
            Rect {
                height: 3.min(inner.height),
                ..inner
            },
        );
        // The marked line is always in view.
        let room = inner.height.saturating_sub(5) as usize;
        let first = (marked + 1).saturating_sub(room.max(1));
        let label_room = inner.width.saturating_sub(75) as usize;
        for (line, version) in versions.iter().enumerate().skip(first).take(room) {
            let row = Rect {
                x: inner.x + 1,
                y: inner.y + 3 + (line - first) as u16,
                width: inner.width.saturating_sub(2),
                height: 1,
            };
            let (what, color) = match version.what {
                ChangeKind::Added => ("new", GREEN),
                ChangeKind::Deleted => ("deleted", RED),
                _ => ("changed", YELLOW),
            };
            let ground = if line == marked {
                SELECT
            } else if inside(self.mouse, row) {
                HOVER
            } else {
                GROUND
            };
            let spans = vec![
                Span::styled(
                    if line == marked { "> " } else { "  " },
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{:<3}", line + 1), Style::new().fg(DIM)),
                Span::styled(
                    format!("{:<14}", when_exact(version.point.time_ms)),
                    Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{:<20}", cut(&by(version), 19)),
                    Style::new().fg(TEXT),
                ),
                Span::styled(format!("{what:<10}"), Style::new().fg(color)),
                Span::styled(
                    format!("{:>10}   ", version.size.map(size).unwrap_or_default()),
                    Style::new().fg(TEXT),
                ),
                Span::styled(cut(&steps[line], label_room.max(8)), Style::new().fg(DIM)),
                Span::styled(
                    if line == 0 { "  (newest)" } else { "" },
                    Style::new().fg(GREEN),
                ),
            ];
            frame.render_widget(
                Paragraph::new(Line::from(spans)).style(Style::new().bg(ground)),
                row,
            );
            self.zones.push((row, Hit::Version(line)));
        }
        let hint = Rect {
            y: inner.bottom().saturating_sub(1),
            height: 1,
            ..inner
        };
        let more = if count > room {
            format!("   ({} more: arrow keys)", count - room)
        } else {
            String::new()
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(
                    " Click a version, or move with the arrows and press enter.{more}   (esc) close"
                ),
                Style::new().fg(DIM).bg(BG),
            ))),
            hint,
        );
    }

    /// `m`: give this moment a name.
    pub(super) fn open_name(&mut self) {
        if self.roots.is_empty() {
            self.say(
                "Nothing is protected yet. Press s to set up your project.",
                YELLOW,
            );
            return;
        }
        self.popup = Some(Popup::Name {
            text: String::new(),
        });
    }

    pub(super) fn name_key(&mut self, code: KeyCode) {
        let Some(Popup::Name { text }) = &mut self.popup else {
            return;
        };
        match code {
            KeyCode::Esc => self.popup = None,
            KeyCode::Enter => self.save_name(),
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(letter) if text.chars().count() < 60 => text.push(letter),
            _ => {}
        }
    }

    /// Enter in "name this version": a save point with that name, which
    /// gets a row of its own in the list.
    pub(super) fn save_name(&mut self) {
        let Some(Popup::Name { text }) = &self.popup else {
            return;
        };
        let name = text.trim().to_string();
        if name.is_empty() {
            self.say(
                "Type a name first, for example: before the redesign",
                YELLOW,
            );
            return;
        }
        let project = self.project.clone();
        let saved = self.open().and_then(|mut history| match &project {
            Some(project) => history.mark_in(
                Path::new(project),
                PointKind::Mark,
                Some(name.clone()),
                None,
                true,
            ),
            None => history.mark(Some(name.clone()), None),
        });
        self.popup = None;
        match saved {
            Ok(_) => {
                self.refresh(true);
                self.selected = 0;
                self.focus = Focus::Tasks;
                self.diff = None;
                self.say(
                    format!("Saved as \"{name}\". Click it any time and press u to go back to it."),
                    GREEN,
                );
            }
            Err(error) => self.say(format!("Not saved: {error}"), RED),
        }
    }

    pub(super) fn render_name(&mut self, frame: &mut Frame, area: Rect, text: &str) {
        let width = area.width.saturating_sub(4).clamp(40, 84);
        let height = 12.min(area.height.saturating_sub(2));
        let rect = Rect {
            x: area.x + (area.width.saturating_sub(width)) / 2,
            y: area.y + (area.height.saturating_sub(height)) / 2,
            width,
            height,
        };
        self.zones.clear();
        self.zones.push((area, Hit::Cmd(Cmd::No)));
        self.zones.push((rect, Hit::Nothing));
        frame.render_widget(Clear, rect);
        let block = Block::bordered()
            .border_set(ASCII)
            .border_style(Style::new().fg(CYAN).add_modifier(Modifier::BOLD))
            .title(Line::from(Span::styled(
                "[ NAME THIS VERSION ]",
                Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
            )))
            .style(Style::new().bg(GROUND));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let whose = match (&self.project, self.roots.as_slice()) {
            (Some(project), _) => format!("of {}", App::project_name(project)),
            (None, [only]) => format!("of {}", App::project_name(only)),
            (None, _) => "of every project".to_string(),
        };
        let cursor = if (self.tick / 5).is_multiple_of(2) {
            "_"
        } else {
            " "
        };
        let lines = vec![
            Line::from(Span::styled(
                format!(" Every file {whose}, as it is right now, gets a name."),
                Style::new().fg(TEXT),
            )),
            Line::from(Span::styled(
                " It shows in the list as PIN. From there, one click puts every file",
                Style::new().fg(DIM),
            )),
            Line::from(Span::styled(
                " back the way it is at this moment.",
                Style::new().fg(DIM),
            )),
            Line::from(""),
            Line::from(vec![
                Span::styled(" Name:  ", Style::new().fg(DIM)),
                Span::styled(
                    format!("{text}{cursor}"),
                    Style::new().fg(GREEN).add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(""),
            Line::from(Span::styled(
                " For example: before the redesign   or   v1, works",
                Style::new().fg(DIM),
            )),
        ];
        frame.render_widget(
            Paragraph::new(lines),
            Rect {
                x: inner.x + 1,
                width: inner.width.saturating_sub(2),
                height: inner.height.saturating_sub(2),
                ..inner
            },
        );
        let buttons = Rect {
            y: inner.bottom().saturating_sub(1),
            height: 1,
            x: inner.x + 1,
            width: inner.width.saturating_sub(2),
        };
        self.draw_buttons(
            frame,
            buttons,
            &[("Save this version", "enter", GREEN, true, Cmd::SaveName)],
            &[("Cancel", "esc", TEXT, false, Cmd::No)],
        );
    }
}
