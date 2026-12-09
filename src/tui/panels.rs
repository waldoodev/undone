//! Drawing the two big panels: the steps with their timeline on the left,
//! and on the right what the chosen step changed, or the lines of one file.

use super::input::inside;
use super::rows::{FILTERS, Row, step_report, warns};
use super::steps::Task;
use super::text::{cut, cut_left, when};
use super::theme::{
    BG, BLUE, CYAN, DIM, GREEN, HOVER, LINE, ORANGE, PANEL, PURPLE, RED, SELECT, TEXT, YELLOW,
    panel,
};
use super::{App, Cmd, Focus, Hit};
use crate::analyze::{Category, Risk};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

impl App {
    pub(super) fn render_tasks(&mut self, frame: &mut Frame, area: Rect) {
        let focused = self.focus == Focus::Tasks;
        let mut block = panel(None, "VERSIONS", focused);
        // Which project, when there is more than one.
        if self.roots.len() > 1 {
            let name = match &self.project {
                Some(project) => App::project_name(project),
                None => "all projects".to_string(),
            };
            block = block.title(
                Line::from(Span::styled(
                    format!(" {} (p) ", cut(&name, 18)),
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                ))
                .right_aligned(),
            );
        }
        let inner = block.inner(area);
        // Two lines a version and a free one between them.
        let per = 3;
        let visible = ((inner.height as usize + 1) / per).max(1);
        if self.selected < self.task_scroll {
            self.task_scroll = self.selected;
        } else if self.selected >= self.task_scroll + visible {
            self.task_scroll = self.selected + 1 - visible;
        }
        let below = self.tasks.len().saturating_sub(self.task_scroll + visible);
        if below > 0 {
            block = block.title_bottom(Line::from(Span::styled(
                format!(" v {below} older "),
                Style::new().fg(DIM),
            )));
        }
        if self.task_scroll > 0 {
            block = block.title(
                Line::from(Span::styled(
                    format!(" ^ {} newer ", self.task_scroll),
                    Style::new().fg(DIM),
                ))
                .right_aligned(),
            );
        }
        frame.render_widget(block, area);

        // Work out the exact counts of the steps on screen (each only once).
        let missing: Vec<Task> = self
            .tasks
            .iter()
            .skip(self.task_scroll)
            .take(visible)
            .filter(|task| !self.reports.contains_key(&task.key()))
            .cloned()
            .collect();
        if !missing.is_empty()
            && let Ok(history) = self.open()
        {
            for task in missing {
                if let Some(report) = step_report(&history, &task, self.project.as_deref()) {
                    self.reports.insert(task.key(), report);
                }
            }
        }

        if self.tasks.is_empty() {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    " Nothing here yet.",
                    Style::new().fg(DIM),
                ))),
                inner,
            );
            return;
        }
        let width = inner.width as usize;
        let mouse = self.mouse;
        let mut y = inner.y;
        let shown = self.task_scroll..(self.task_scroll + visible).min(self.tasks.len());
        // The times line up: as wide as the widest one on screen.
        let time_width = self.tasks[shown.clone()]
            .iter()
            .map(|task| when(task.end_ms).chars().count())
            .max()
            .unwrap_or(5);
        for index in shown {
            let height = 2.min(inner.bottom().saturating_sub(y));
            if height == 0 {
                break;
            }
            let rect = Rect {
                x: inner.x,
                y,
                width: inner.width,
                height,
            };
            let task = &self.tasks[index];
            let is_selected = index == self.selected;
            let background = if is_selected {
                SELECT
            } else if inside(mouse, rect) {
                HOVER
            } else {
                PANEL
            };
            let (tag, color) = task.tag();
            let time = when(task.end_ms);
            let (critical, check) = self.risk_of(task);
            let badge = if critical > 0 {
                Some(Span::styled(
                    format!(" !! {critical} "),
                    Style::new()
                        .fg(TEXT)
                        .bg(Color::Rgb(160, 44, 54))
                        .add_modifier(Modifier::BOLD),
                ))
            } else if check > 0 {
                Some(Span::styled(
                    format!(" ! {check} "),
                    Style::new().fg(ORANGE).add_modifier(Modifier::BOLD),
                ))
            } else {
                None
            };
            let badge_width = badge
                .as_ref()
                .map(|badge| badge.content.chars().count() + 1)
                .unwrap_or(0);
            // When, who, what: "23:27  AI  make a random site".
            let title_style = if is_selected {
                Style::new().fg(TEXT).add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(Color::Rgb(190, 196, 210))
            };
            let lead = 2 + time_width + 2 + tag.chars().count() + 1;
            let title_width = width.saturating_sub(lead + badge_width);
            let mut first = vec![
                Span::styled(
                    if is_selected { "> " } else { "  " },
                    Style::new().fg(CYAN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{time:>time_width$}  "),
                    if is_selected {
                        Style::new().fg(TEXT).add_modifier(Modifier::BOLD)
                    } else {
                        Style::new().fg(Color::Rgb(160, 170, 190))
                    },
                ),
                Span::styled(
                    tag,
                    Style::new().fg(BG).bg(color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" {:<title_width$}", cut(&task.title, title_width)),
                    title_style,
                ),
            ];
            if let Some(badge) = badge {
                first.push(badge);
            }

            // Exact, sorted counts once the step has been looked at; quick sums before.
            let (renamed, added, modified, deleted, functions) = match self.reports.get(&task.key())
            {
                Some(report) => (
                    report.count(Category::Renamed),
                    report.count(Category::Added),
                    report.count(Category::Modified),
                    report.count(Category::Deleted),
                    report
                        .files
                        .iter()
                        .map(|file| file.functions.len())
                        .sum::<usize>(),
                ),
                None => (0, task.added, task.modified, task.deleted, 0),
            };
            let parts: Vec<(String, String, Color)> = [
                (renamed, "=>", "renamed", BLUE),
                (added, "+", "new", GREEN),
                (modified, "~", "changed", YELLOW),
                (deleted, "-", "deleted", RED),
            ]
            .into_iter()
            .filter(|(count, ..)| *count > 0)
            .map(|(count, sign, word, color)| {
                (
                    format!("{sign}{count} {word}"),
                    format!("{sign}{count}"),
                    color,
                )
            })
            .chain((functions > 0).then(|| {
                (
                    format!(
                        "{functions} function{}",
                        if functions == 1 { "" } else { "s" }
                    ),
                    format!("fn {functions}"),
                    PURPLE,
                )
            }))
            .collect();
            // Under it, quieter: who it was, and how much changed.
            let who = task.who();
            let indent = 2 + time_width + 2;
            let long = parts.iter().map(|(long, ..)| long.len() + 2).sum::<usize>()
                + indent
                + who.chars().count()
                + 3
                <= width;
            let mut counts = vec![
                Span::raw(" ".repeat(indent)),
                Span::styled(format!("{who}  "), Style::new().fg(color)),
            ];
            for (long_text, short_text, color) in &parts {
                counts.push(Span::styled(
                    format!("{}  ", if long { long_text } else { short_text }),
                    Style::new().fg(*color),
                ));
            }
            if parts.is_empty() {
                counts.push(Span::styled("no file changes", Style::new().fg(DIM)));
            }
            frame.render_widget(
                Paragraph::new(vec![Line::from(first), Line::from(counts)])
                    .style(Style::new().bg(background)),
                rect,
            );
            self.zones.push((rect, Hit::Step(index)));
            y += per as u16;
        }
    }

    pub(super) fn render_changes(&mut self, frame: &mut Frame, area: Rect) {
        let focused = self.focus == Focus::Changes;
        let mut block = panel(None, "WHAT CHANGED", focused);
        // Which step this is, so it is always clear what the list belongs to.
        if let Some(task) = self.current() {
            let room = (area.width as usize).saturating_sub(34).min(70);
            if room >= 12 {
                let (_, color) = task.tag();
                block = block.title(Line::from(vec![
                    Span::styled(" in: ", Style::new().fg(DIM)),
                    Span::styled(
                        format!("{} ", cut(&task.title, room - 6)),
                        Style::new().fg(color).add_modifier(Modifier::BOLD),
                    ),
                ]));
            }
        }
        let inner = block.inner(area);
        self.ensure_rows(inner.width as usize);
        let list = Rect {
            x: inner.x,
            y: inner.y + 2,
            width: inner.width,
            height: inner.height.saturating_sub(2),
        };
        let visible = list.height as usize;
        if self.row < self.row_scroll + 1 {
            self.row_scroll = self.row.saturating_sub(1);
        } else if self.row >= self.row_scroll + visible {
            self.row_scroll = self.row + 1 - visible;
        }
        // Show the heading and any note right above the first choice.
        if self.rows.iter().position(Row::selectable) == Some(self.row) && self.row < visible {
            self.row_scroll = 0;
        }
        if self.rows.len() > self.row_scroll + visible {
            block = block.title_bottom(Line::from(Span::styled(
                format!(
                    " v {} more below ",
                    self.rows.len() - self.row_scroll - visible
                ),
                Style::new().fg(DIM),
            )));
        }
        frame.render_widget(block, area);

        // The tabs: one per group of changes.
        let first_copy = self.current().is_some_and(|task| !warns(task.kind));
        let (counts, critical) = match self.report() {
            Some(report) => {
                let flagged = if first_copy {
                    0
                } else {
                    report
                        .files
                        .iter()
                        .filter(|file| !file.flags.is_empty())
                        .count()
                        + report.groups.len()
                };
                let functions = report
                    .files
                    .iter()
                    .map(|file| file.functions.len())
                    .sum::<usize>();
                (
                    [
                        report.files.len(),
                        flagged,
                        report.count(Category::Renamed),
                        report.count(Category::Added),
                        report.count(Category::Deleted),
                        report.count(Category::Modified),
                        functions,
                    ],
                    !first_copy && report.risk_count(Risk::Critical) > 0,
                )
            }
            None => ([0; 7], false),
        };
        let labels: [(&str, &str, Color); 7] = [
            ("All", "All", CYAN),
            ("! Important", "!", if critical { RED } else { ORANGE }),
            ("Renamed", "=>", BLUE),
            ("New", "+", GREEN),
            ("Deleted", "-", RED),
            ("Changed", "~", YELLOW),
            ("Functions", "fn", PURPLE),
        ];
        let long_width: usize = labels
            .iter()
            .zip(counts)
            .map(|((long, ..), count)| long.len() + count.to_string().len() + 4)
            .sum();
        let long = long_width <= inner.width as usize;
        let mouse = self.mouse;
        let mut x = inner.x;
        for (position, ((long_label, short_label, color), count)) in
            labels.into_iter().zip(counts).enumerate()
        {
            let text = format!(" {} {count} ", if long { long_label } else { short_label });
            let rect = Rect {
                x,
                y: inner.y,
                width: text.len() as u16,
                height: 1,
            }
            .intersection(inner);
            if rect.width == 0 {
                break;
            }
            let filter = FILTERS[position];
            let style = if self.filter == filter {
                Style::new().fg(BG).bg(color).add_modifier(Modifier::BOLD)
            } else if inside(mouse, rect) {
                Style::new()
                    .fg(color)
                    .bg(SELECT)
                    .add_modifier(Modifier::BOLD)
            } else if count == 0 {
                Style::new().fg(LINE)
            } else {
                Style::new().fg(color).add_modifier(Modifier::BOLD)
            };
            frame.render_widget(Paragraph::new(Line::from(Span::styled(text, style))), rect);
            self.zones.push((rect, Hit::Tab(filter)));
            x += rect.width + 1;
        }
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "-".repeat(inner.width as usize),
                Style::new().fg(LINE),
            ))),
            Rect {
                y: inner.y + 1,
                height: 1,
                ..inner
            },
        );

        let show_selection = self.focus != Focus::Tasks;
        for (offset, (index, row)) in self
            .rows
            .iter()
            .enumerate()
            .skip(self.row_scroll)
            .take(visible)
            .enumerate()
        {
            let rect = Rect {
                x: list.x,
                y: list.y + offset as u16,
                width: list.width,
                height: 1,
            };
            let mut line = row.line.clone();
            if row.selectable() {
                if index == self.row && show_selection {
                    line = line.style(Style::new().bg(SELECT));
                    if let Some(first) = line.spans.first_mut() {
                        *first =
                            Span::styled(">", Style::new().fg(CYAN).add_modifier(Modifier::BOLD));
                    }
                } else if inside(mouse, rect) {
                    line = line.style(Style::new().bg(HOVER));
                }
                self.zones.push((rect, Hit::Row(index)));
            }
            frame.render_widget(Paragraph::new(line), rect);
        }
    }

    pub(super) fn render_diff(&mut self, frame: &mut Frame, area: Rect) {
        let Some(diff) = &mut self.diff else { return };
        let mut block = panel(
            None,
            &format!(
                "THE LINES OF {}",
                cut_left(&diff.title, (area.width as usize).saturating_sub(24))
            ),
            true,
        );
        let inner = block.inner(area);
        let body = Rect {
            x: inner.x,
            y: inner.y + 2,
            width: inner.width,
            height: inner.height.saturating_sub(2),
        };
        let visible = body.height as usize;
        diff.scroll = diff.scroll.min(
            diff.lines
                .len()
                .saturating_sub(visible.min(diff.lines.len())),
        );
        let lines: Vec<Line> = diff
            .lines
            .iter()
            .skip(diff.scroll)
            .take(visible)
            .cloned()
            .collect();
        let (from, to, total, many_hunks) = (
            diff.scroll + 1,
            (diff.scroll + visible).min(diff.lines.len()),
            diff.lines.len(),
            diff.hunks.len() > 1,
        );
        if total > visible {
            block = block.title_bottom(Line::from(Span::styled(
                format!(" lines {from}-{to} of {total} "),
                Style::new().fg(DIM),
            )));
        }
        frame.render_widget(block, area);
        frame.render_widget(Paragraph::new(lines), body);

        // The buttons above the lines, the most needed first; one that does
        // not fit in a narrow window is left out (its key still works).
        let mut buttons = vec![
            ("< Back", "esc", TEXT, false, Cmd::Back),
            ("<< Restore this file", "u", ORANGE, true, Cmd::RestoreFile),
            ("All versions", "v", CYAN, false, Cmd::Versions),
        ];
        if many_hunks {
            buttons.push(("Next", "n", CYAN, false, Cmd::NextChange));
            buttons.push(("Prev", "N", CYAN, false, Cmd::PrevChange));
        }
        let mut x = inner.x + 1;
        for (label, key, color, primary, cmd) in buttons {
            // "[ label (key) ]"
            let width = (label.chars().count() + key.chars().count() + 7) as u16;
            if x + width > inner.right() {
                break;
            }
            x += self.button(frame, x, inner.y, label, key, color, primary, cmd) + 1;
        }
        let legend = "- removed   + added ";
        if (x as usize) + legend.len() + 2 < inner.right() as usize {
            let rect = Rect {
                x: inner.right() - legend.len() as u16,
                y: inner.y,
                width: legend.len() as u16,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled("- removed   ", Style::new().fg(RED)),
                    Span::styled("+ added ", Style::new().fg(GREEN)),
                ])),
                rect,
            );
        }
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "-".repeat(inner.width as usize),
                Style::new().fg(LINE),
            ))),
            Rect {
                y: inner.y + 1,
                height: 1,
                ..inner
            },
        );
    }
}
