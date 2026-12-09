//! Drawing: the header with the logo, the buttons at the bottom and the
//! popups. The two panels in between are drawn in `panels`.

use super::input::inside;
use super::logo::{BANNER, INTRO_TICKS, logo_row};
use super::rows::Row;
use super::steps::TaskKind;
use super::text::wrap_words;
use super::theme::{ASCII, BG, BLUE, BUTTON, CYAN, DIM, GREEN, LINE, ORANGE, PURPLE, TEXT, YELLOW};
use super::{App, Cmd, Focus, Hit, Mood, Popup};
use crate::ontask;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

const HELP: &str = "Undone keeps every version of your files. Anything you do here can be taken back, even an undo.

WITH THE MOUSE
  Click a step on the left to see what it changed.
  Click a file on the right to see the exact lines.
  Click a button at the bottom to undo, redo, watch or explain.
  The wheel scrolls.

WITH THE KEYS
  up / down  move          enter  open          esc  back
  u    undo the step, or restore the file you are on
  U    undo the whole step, wherever you are
  r    redo: take the last undo back
  v    versions: every saved version of the file you are on; bring any of them back
  m    name this version (\"before the redesign\"), to find it and go back to it later
  1-7  show one group: all, important, renamed, new, deleted, changed, functions
  w    watching: Undone keeps every saved version, in the background (w says how)
  e    explain: an AI model on your computer or online says what the step did
  t    on task?: a model says which changes of an AI step were not part of what you asked for
  s    set up: protect one more project folder and connect your AI agents to it
  p    projects: show one project, all of them, or add one
  i    AI help: what Explain and Jev are for; paste Jev's key here
  q    quit

MARKS
  !!   look at this first: password files, emptied files, deleted databases, very many files at once
  !    worth a look: deleted files and functions, dependencies, build and AI agent settings";

impl App {
    /// Draws a button and remembers where it is, so it can be clicked.
    /// Returns its width.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn button(
        &mut self,
        frame: &mut Frame,
        x: u16,
        y: u16,
        label: &str,
        key: &str,
        color: Color,
        primary: bool,
        cmd: Cmd,
    ) -> u16 {
        let text = button_text(label, key);
        let width = text.chars().count() as u16;
        let rect = Rect {
            x,
            y,
            width,
            height: 1,
        }
        .intersection(frame.area());
        if rect.width == 0 || rect.height == 0 {
            return width;
        }
        let hot = inside(self.mouse, rect);
        let (fg, bg) = match (primary, hot) {
            (true, false) => (BG, color),
            (true, true) => (BG, TEXT),
            (false, false) => (color, BUTTON),
            (false, true) => (BG, color),
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                text,
                Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD),
            ))),
            rect,
        );
        self.zones.push((rect, Hit::Cmd(cmd)));
        width
    }

    pub fn render(&mut self, frame: &mut Frame) {
        let area = frame.area();
        self.zones.clear();
        frame.render_widget(Block::new().style(Style::new().bg(BG)), area);
        if area.width < 80 || area.height < 22 {
            let text = vec![
                Line::from(""),
                Line::from(Span::styled(
                    "  UNDONE needs a bigger window",
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    format!("  at least 80 x 22 (now {} x {})", area.width, area.height),
                    Style::new().fg(DIM),
                )),
            ];
            frame.render_widget(Paragraph::new(text), area);
            return;
        }
        // An empty line, the logo, and the two lines below it.
        let header_height = BANNER.len() as u16 + 3;
        // The buttons, on as many rows as they need, and the hint line.
        let bar_height = self.bar_buttons(area.width).2 + 1;
        let [top, main, bar] = Layout::vertical([
            Constraint::Length(header_height),
            Constraint::Min(8),
            Constraint::Length(bar_height),
        ])
        .areas(area);
        self.render_header(frame, top);
        if self.setup.is_some() {
            // The first-time setup has everything below the header.
            self.render_setup(
                frame,
                Rect {
                    y: top.bottom(),
                    height: area.height - top.height,
                    ..area
                },
            );
            return;
        }
        let left_width = (area.width * 36 / 100).clamp(30, 60);
        let [left, right] =
            Layout::horizontal([Constraint::Length(left_width), Constraint::Min(40)]).areas(main);
        self.tasks_area = left;
        self.right_area = right;
        self.render_tasks(frame, left);
        if self.focus == Focus::Diff && self.diff.is_some() {
            self.render_diff(frame, right);
        } else {
            self.render_changes(frame, right);
        }
        self.render_bar(frame, bar);
        self.render_popup(frame, area);
    }

    fn render_header(&mut self, frame: &mut Frame, area: Rect) {
        let mood = self.mood_now();
        // The UNDONE logo on the left, a short tip about what to do next on the right.
        let logo_width = BANNER[0].chars().count() as u16 + 6;
        let [logo, tip] =
            Layout::horizontal([Constraint::Length(logo_width), Constraint::Min(30)]).areas(area);
        let tip = Rect {
            width: tip.width.min(76),
            ..tip
        };

        let undoing = mood == Mood::Undoing;
        let warm = matches!(mood, Mood::Alarm | Mood::Undoing);
        let mut lines = vec![Line::from("")];
        for row in 0..BANNER.len() {
            lines.push(logo_row(row, self.tick, undoing, warm));
        }
        // The tagline types itself in after the logo.
        let tagline = if undoing {
            "   << undoing <<"
        } else {
            "   every change, one click away"
        };
        let typed = ((self.tick.saturating_sub(INTRO_TICKS) * 3) as usize).min(tagline.len());
        let color = if undoing { YELLOW } else { DIM };
        lines.push(Line::from(Span::styled(
            &tagline[..if undoing { tagline.len() } else { typed }],
            Style::new().fg(color).add_modifier(Modifier::ITALIC),
        )));
        // Watching (all the time, in the background) and how many versions
        // the list holds (of the project shown).
        let versions = self
            .tasks
            .iter()
            .filter(|task| task.kind != TaskKind::Unsaved)
            .count();
        let (watch, watch_color) = if self.watcher {
            ("   (*) watching", GREEN)
        } else {
            ("   ( ) not watching", YELLOW)
        };
        lines.push(Line::from(vec![
            Span::styled(watch, Style::new().fg(watch_color)),
            Span::styled("  |  ", Style::new().fg(LINE)),
            Span::styled(
                format!(
                    "{} version{}",
                    versions,
                    if versions == 1 { "" } else { "s" }
                ),
                Style::new().fg(TEXT),
            ),
        ]));
        frame.render_widget(Paragraph::new(lines), logo);
        // A newer Undone is out: one quiet line, right of the count.
        if let Some(newer) = &self.newer {
            let note = format!("Undone {newer} is out. To get it, run: undone update");
            let x = logo.x + logo_width;
            let y = logo.y + BANNER.len() as u16 + 2;
            let width = (note.chars().count() as u16).min(area.right().saturating_sub(x));
            if y < area.bottom() && width > 0 {
                frame.render_widget(
                    Paragraph::new(Span::styled(note, Style::new().fg(YELLOW))),
                    Rect::new(x, y, width, 1),
                );
            }
        }
        // A click on the logo says hello.
        let height = BANNER.len() as u16 + 2;
        self.zones.push((Rect { height, ..logo }, Hit::Mascot));

        let (say, color) = self.speech(mood);
        let width = tip.width.saturating_sub(5) as usize;
        let mut shown: Vec<String> = wrap_words(&say, width).into_iter().take(3).collect();
        if shown.len() == 1 {
            shown.insert(0, String::new());
        }
        shown.resize(3, String::new());
        let edge = Style::new().fg(LINE);
        let mut lines = vec![Line::from(Span::styled(
            format!(" .{}.", "-".repeat(width + 2)),
            edge,
        ))];
        for line in &shown {
            lines.push(Line::from(vec![
                Span::styled(" |", edge),
                Span::styled(
                    format!(" {line:<width$} "),
                    Style::new().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::styled("|", edge),
            ]));
        }
        lines.push(Line::from(Span::styled(
            format!(" '{}'", "-".repeat(width + 2)),
            edge,
        )));
        frame.render_widget(
            Paragraph::new(lines),
            Rect {
                y: tip.y + 1,
                height: tip.height.saturating_sub(1),
                ..tip
            },
        );
    }

    /// The buttons of the bottom bar in the wording that fits `width`, and
    /// how many rows they take. Every button keeps its key: when even the
    /// short labels do not fit in one row, they go on to a second one.
    fn bar_buttons(&self, width: u16) -> (Vec<Button>, Vec<Button>, u16) {
        // (long label, short label, key, colour, stands out, what it does)
        type Spec = (&'static str, &'static str, &'static str, Color, bool, Cmd);
        let has_step = self.current().is_some();
        let on_file =
            self.focus != Focus::Tasks && self.rows.get(self.row).is_some_and(Row::selectable);
        let mut left: Vec<Spec> = Vec::new();
        if self.roots.is_empty() && self.start.is_some() {
            left.push(("Set up a project", "Set up", "s", GREEN, true, Cmd::Setup));
        }
        if !self.roots.is_empty() && self.start.is_some() {
            left.push(("Projects", "Projects", "p", CYAN, false, Cmd::Projects));
        }
        if has_step {
            // On a version that was given a name, undo means: back to it.
            let named = self
                .current()
                .is_some_and(|task| task.kind == TaskKind::Named);
            left.push((
                if named {
                    "<< Go back to this version"
                } else {
                    "<< Undo this version"
                },
                if named { "<< Go back" } else { "<< Undo" },
                if on_file { "U" } else { "u" },
                YELLOW,
                true,
                Cmd::UndoStep,
            ));
        }
        if on_file {
            left.push((
                "< Restore only this file",
                "< Restore file",
                "u",
                ORANGE,
                true,
                Cmd::RestoreFile,
            ));
            left.push((
                "All versions of this file",
                "Versions",
                "v",
                CYAN,
                false,
                Cmd::Versions,
            ));
        }
        left.push((">> Redo", ">> Redo", "r", BLUE, false, Cmd::Redo));
        if !self.roots.is_empty() {
            left.push(("Name this version", "Name", "m", CYAN, false, Cmd::Name));
        }
        // Undone watches all the time; a button only when it does not.
        if !self.watcher && !self.roots.is_empty() {
            left.push((
                "( ) Start watching",
                "( ) Watch",
                "w",
                GREEN,
                false,
                Cmd::Watch,
            ));
        }
        left.push((
            "Explain with AI",
            "Explain",
            "e",
            PURPLE,
            false,
            Cmd::Explain,
        ));
        // Only an AI agent's step has a task to hold its changes against.
        // With Jev connected the button stays, so it can be found: on any
        // other step it says why there is nothing to check.
        if self
            .current()
            .is_some_and(|task| task.kind == TaskKind::Agent)
            || (has_step && self.decider.is_some())
        {
            left.push(("On task?", "On task?", "t", PURPLE, false, Cmd::OnTask));
        }
        let mut right: Vec<Spec> = Vec::new();
        // Before the first project the setup has the same step.
        if !self.roots.is_empty() {
            right.push(("AI help", "AI help", "i", PURPLE, false, Cmd::AiHelp));
        }
        right.push(("Help", "Help", "?", TEXT, false, Cmd::Help));
        right.push(("Quit", "Quit", "q", TEXT, false, Cmd::Quit));

        // The long wording if it fits in one row, else the short one.
        let worded = |specs: &[Spec], long: bool| -> Vec<Button> {
            specs
                .iter()
                .map(|spec| {
                    (
                        if long { spec.0 } else { spec.1 },
                        spec.2,
                        spec.3,
                        spec.4,
                        spec.5,
                    )
                })
                .collect()
        };
        let (long_left, long_right) = (worded(&left, true), worded(&right, true));
        if place_buttons(&long_left, &long_right, width).1 == 1 {
            return (long_left, long_right, 1);
        }
        let (left, right) = (worded(&left, false), worded(&right, false));
        let rows = place_buttons(&left, &right, width).1;
        (left, right, rows)
    }

    /// The bottom bar: the buttons, and under them a hint or the last message.
    fn render_bar(&mut self, frame: &mut Frame, area: Rect) {
        let (left, right, _) = self.bar_buttons(area.width);
        self.draw_buttons(frame, area, &left, &right);

        let line = Rect {
            y: area.bottom().saturating_sub(1),
            height: 1,
            ..area
        };
        if let Some((text, color, until)) = &self.toast
            && self.tick < *until
        {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!(" {text}"),
                    Style::new().fg(*color).add_modifier(Modifier::BOLD),
                ))),
                line,
            );
            return;
        }
        let hint = match self.focus {
            Focus::Tasks => {
                " Click anything, or use the keys in (brackets). Nothing here can lose data: Redo takes any undo back."
            }
            Focus::Changes => {
                " Click a file to see its lines.   (1-7) show one group   (esc) back to the steps"
            }
            Focus::Diff => " Scroll with the wheel or the arrow keys.   (esc) back to the list",
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(hint, Style::new().fg(DIM)))),
            line,
        );
    }

    fn render_popup(&mut self, frame: &mut Frame, area: Rect) {
        if let Some(Popup::Projects(marked)) = self.popup {
            self.render_projects(frame, area, marked);
            return;
        }
        if let Some(Popup::Ai { key }) = &self.popup {
            let key = key.clone();
            self.render_ai_help(frame, area, &key);
            return;
        }
        if let Some(Popup::Versions { .. }) = &self.popup {
            self.render_versions(frame, area);
            return;
        }
        if let Some(Popup::Name { text }) = &self.popup {
            let text = text.clone();
            self.render_name(frame, area, &text);
            return;
        }
        // (label, key, colour, stands out, what it does)
        type Choice = (String, &'static str, Color, bool, Cmd);
        let (title, text, scroll, accent, choices): (String, String, u16, Color, Vec<Choice>) =
            match &self.popup {
                None
                | Some(Popup::Projects(_))
                | Some(Popup::Ai { .. })
                | Some(Popup::Versions { .. })
                | Some(Popup::Name { .. }) => return,
                Some(Popup::Confirm { text, yes, .. }) => (
                    "ARE YOU SURE?".into(),
                    text.clone(),
                    0,
                    YELLOW,
                    vec![
                        (yes.to_string(), "y", YELLOW, true, Cmd::Yes),
                        ("No, change nothing".into(), "n", TEXT, false, Cmd::No),
                    ],
                ),
                Some(Popup::Message {
                    title,
                    text,
                    scroll,
                }) => (
                    title.clone(),
                    text.clone(),
                    *scroll,
                    PURPLE,
                    vec![("Close".into(), "esc", TEXT, false, Cmd::No)],
                ),
                Some(Popup::Help) => (
                    "HELP".into(),
                    HELP.to_string(),
                    0,
                    CYAN,
                    vec![("Close".into(), "esc", TEXT, false, Cmd::No)],
                ),
            };
        let width = (area.width * 2 / 3)
            .clamp(52, 100)
            .min(area.width.saturating_sub(4));
        let lines = wrap_words(&text, width.saturating_sub(6) as usize);
        let height = (lines.len() as u16 + 5).clamp(7, area.height.saturating_sub(2));
        let rect = Rect {
            x: area.x + (area.width.saturating_sub(width)) / 2,
            y: area.y + (area.height.saturating_sub(height)) / 2,
            width,
            height,
        };
        // While a question is open, only the question can be clicked;
        // a click anywhere else closes it without changing anything.
        self.zones.clear();
        self.zones.push((area, Hit::Cmd(Cmd::No)));
        self.zones.push((rect, Hit::Nothing));
        // A dark margin around the question keeps it apart from what is behind it.
        let margin = Rect {
            x: rect.x.saturating_sub(2),
            y: rect.y.saturating_sub(1),
            width: rect.width + 4,
            height: rect.height + 2,
        }
        .intersection(area);
        frame.render_widget(Clear, margin);
        frame.render_widget(Block::new().style(Style::new().bg(BG)), margin);
        let block = Block::bordered()
            .border_set(ASCII)
            .border_style(Style::new().fg(accent).add_modifier(Modifier::BOLD))
            .title(Line::from(Span::styled(
                format!("[ {title} ]"),
                Style::new().fg(accent).add_modifier(Modifier::BOLD),
            )))
            .style(Style::new().bg(Color::Rgb(26, 29, 40)));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let body = Rect {
            x: inner.x + 1,
            y: inner.y,
            width: inner.width.saturating_sub(2),
            height: inner.height.saturating_sub(2),
        };
        let most = lines.len().saturating_sub(body.height as usize) as u16;
        let shown: Vec<Line> = lines
            .into_iter()
            .skip(scroll.min(most) as usize)
            .take(body.height as usize)
            .map(|line| {
                let style = box_line_style(&line);
                Line::from(Span::styled(line, style))
            })
            .collect();
        frame.render_widget(Paragraph::new(shown), body);
        if most > 0 {
            let more = Rect {
                x: inner.x,
                y: inner.bottom().saturating_sub(2),
                width: inner.width,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(
                    Line::from(Span::styled("scroll for more ", Style::new().fg(DIM)))
                        .right_aligned(),
                ),
                more,
            );
        }
        let mut x = inner.x + 2;
        let y = inner.bottom().saturating_sub(1);
        for (label, key, color, primary, cmd) in choices {
            x += self.button(frame, x, y, &label, key, color, primary, cmd) + 2;
        }
    }
}

/// How one line of a box is drawn. A heading (all capitals) stands out. A
/// row that begins with a percentage, as in the on-task answer, is green
/// from 50% and orange below it. The line about the task as a whole is the
/// other way round: there a high chance is the bad news.
fn box_line_style(line: &str) -> Style {
    let text = line.trim();
    if let Some(answer) = text.strip_prefix(ontask::GOOD_FAITH) {
        let chances: Vec<f64> = answer
            .split('%')
            .filter_map(|part| part.rsplit(' ').next()?.parse().ok())
            .collect();
        let color = match chances.iter().copied().reduce(f64::max) {
            Some(worst) if worst >= ontask::WORRY * 100.0 => ORANGE,
            Some(_) => GREEN,
            None => DIM,
        };
        return Style::new().fg(color);
    }
    if let Some(percent) = text
        .split_once('%')
        .and_then(|(number, _)| number.trim().parse::<f64>().ok())
    {
        return Style::new().fg(if percent < 50.0 { ORANGE } else { GREEN });
    }
    let letters = text.chars().filter(|letter| letter.is_alphabetic()).count();
    if letters >= 4 && !text.chars().any(char::is_lowercase) {
        return Style::new().fg(TEXT).add_modifier(Modifier::BOLD);
    }
    Style::new().fg(TEXT)
}

/// A button of a bar: label, key, colour, stands out, what it does.
pub(super) type Button = (&'static str, &'static str, Color, bool, Cmd);

/// Where the buttons of a bar go in `width` cells, as (column, row) from
/// the bar's corner, and how many rows that takes. The left ones go on to
/// a new row when a row is full; the right ones end the first row.
pub(super) fn place_buttons(
    left: &[Button],
    right: &[Button],
    width: u16,
) -> (Vec<(u16, u16)>, u16) {
    let size = |button: &Button| button_text(button.0, button.1).chars().count() as u16;
    let right_width: u16 = right.iter().map(|button| size(button) + 1).sum();
    let mut places = Vec::new();
    let (mut x, mut row) = (1u16, 0u16);
    for button in left {
        let room = if row == 0 {
            width.saturating_sub(right_width + 1)
        } else {
            width
        };
        if x > 1 && x + size(button) > room {
            row += 1;
            x = 1;
        }
        places.push((x, row));
        x += size(button) + 1;
    }
    let mut x = if row == 0 {
        x.max(width.saturating_sub(right_width))
    } else {
        width.saturating_sub(right_width)
    };
    for button in right {
        places.push((x, 0));
        x += size(button) + 1;
    }
    (places, row + 1)
}

impl App {
    /// Draws the buttons of a bar where `place_buttons` puts them.
    pub(super) fn draw_buttons(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        left: &[Button],
        right: &[Button],
    ) {
        let (places, _) = place_buttons(left, right, area.width);
        for (button, (x, row)) in left.iter().chain(right).zip(places) {
            let (label, key, color, primary, cmd) = *button;
            self.button(
                frame,
                area.x + x,
                area.y + row,
                label,
                key,
                color,
                primary,
                cmd,
            );
        }
    }
}

fn button_text(label: &str, key: &str) -> String {
    if key.is_empty() {
        format!("[ {label} ]")
    } else {
        format!("[ {label} ({key}) ]")
    }
}
