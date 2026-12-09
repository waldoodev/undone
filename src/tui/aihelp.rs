//! "AI help" in the window: what Explain and Jev are for, which model
//! Explain uses, and the field for Jev's key. The same as the setup's third
//! step, for whoever did not see it: an AI agent did the setup, or Jev came
//! later.

use super::setup::ai_lines;
use super::theme::{ASCII, DIM, GREEN, PURPLE, RED, TEXT};
use super::{App, Cmd, Hit, Popup};
use crate::ai::{self, JEV, JEV_KEY};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

impl App {
    pub(super) fn open_ai_help(&mut self) {
        self.popup = Some(Popup::Ai { key: String::new() });
    }

    /// Jev is connected, or its key is there and only needs connecting.
    fn jev_ready(&self) -> bool {
        self.decider.is_some() || ai::key_for(JEV_KEY).is_some()
    }

    pub(super) fn ai_help_key(&mut self, code: KeyCode) {
        let ready = self.jev_ready();
        let Some(Popup::Ai { key }) = &mut self.popup else {
            return;
        };
        match code {
            KeyCode::Esc => self.popup = None,
            KeyCode::Enter => self.save_jev(),
            KeyCode::Backspace => {
                key.pop();
            }
            // The field takes every letter, so q cannot close it: esc does.
            KeyCode::Char(letter) if !ready => key.push(letter),
            KeyCode::Char('q') | KeyCode::Char('i') => self.popup = None,
            _ => {}
        }
    }

    /// Enter in "AI help": keeps the typed key and connects Jev.
    pub(super) fn save_jev(&mut self) {
        let Some(Popup::Ai { key }) = &self.popup else {
            return;
        };
        let key = key.trim().to_string();
        if self.decider.is_some() || (key.is_empty() && !self.jev_ready()) {
            self.popup = None;
            return;
        }
        let saved = (|| -> crate::engine::Result<()> {
            if !key.is_empty() {
                ai::save_key(JEV_KEY, &key)?;
            }
            let mut history = self.open()?;
            history.config.decider = Some(ai::settings_for(JEV, None, None, None)?);
            history.save_config()
        })();
        self.popup = None;
        match saved {
            Ok(()) => {
                self.refresh(false);
                self.say(
                    "Jev is connected. On an AI agent's step, t asks it whether the agent stayed on task.",
                    GREEN,
                );
            }
            Err(error) => self.say(format!("Jev is not connected: {error}"), RED),
        }
    }

    pub(super) fn render_ai_help(&mut self, frame: &mut Frame, area: Rect, key: &str) {
        let width = area.width.saturating_sub(4).clamp(40, 100);
        let explain = self
            .ai
            .as_ref()
            .map(ai::where_it_runs)
            .or_else(|| ai::plan_found().map(|settings| ai::where_it_runs(&settings)));
        let ready = self.jev_ready();
        let mut lines = ai_lines(
            explain.as_deref(),
            ready,
            key,
            self.tick,
            width.saturating_sub(4) as usize,
        );
        if ready && self.decider.is_none() {
            lines.push(Line::from(Span::styled(
                "  Its key is there but Jev is not switched on yet: press enter.",
                Style::new().fg(TEXT),
            )));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "  An AI agent never needs the key: it is typed here, or in a terminal with: undone ai setup jev",
            Style::new().fg(DIM),
        )));
        let height = (lines.len() as u16 + 5).min(area.height.saturating_sub(2));
        let rect = Rect {
            x: area.x + (area.width.saturating_sub(width)) / 2,
            y: area.y + (area.height.saturating_sub(height)) / 2,
            width,
            height,
        };
        // A click outside closes it.
        self.zones.clear();
        self.zones.push((area, Hit::Cmd(Cmd::No)));
        self.zones.push((rect, Hit::Nothing));
        frame.render_widget(Clear, rect);
        let block = Block::bordered()
            .border_set(ASCII)
            .border_style(Style::new().fg(PURPLE).add_modifier(Modifier::BOLD))
            .title(Line::from(Span::styled(
                "[ AI HELP ]",
                Style::new().fg(PURPLE).add_modifier(Modifier::BOLD),
            )))
            .style(Style::new().bg(Color::Rgb(26, 29, 40)));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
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
        let save: Option<(&'static str, &'static str, Color, bool, Cmd)> =
            if self.decider.is_none() && (ready || !key.trim().is_empty()) {
                Some(("Connect Jev", "enter", GREEN, true, Cmd::SaveKey))
            } else {
                None
            };
        let left: Vec<_> = save.into_iter().collect();
        self.draw_buttons(
            frame,
            buttons,
            &left,
            &[("Close", "esc", TEXT, false, Cmd::No)],
        );
    }
}
