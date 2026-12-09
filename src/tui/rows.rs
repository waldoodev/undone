//! The list of what a step changed: headings, files, functions and notes.

use super::steps::{Task, TaskKind};
use super::text::{cut, cut_left};
use super::theme::{BG, BLUE, CYAN, DIM, GREEN, ORANGE, PURPLE, RED, TEXT, YELLOW};
use crate::analyze;
use crate::analyze::{Category, FileChange, FnKind, Report, Risk};
use crate::engine::History;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

/// Which group of changes the right-hand list shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Important,
    Renamed,
    Added,
    Deleted,
    Modified,
    Functions,
}

pub(super) const FILTERS: [Filter; 7] = [
    Filter::All,
    Filter::Important,
    Filter::Renamed,
    Filter::Added,
    Filter::Deleted,
    Filter::Modified,
    Filter::Functions,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum RowKind {
    Header,
    File(usize),
    Function(usize, usize),
    Folder,
    Note,
}

pub(super) struct Row {
    pub(super) kind: RowKind,
    pub(super) line: Line<'static>,
}

impl Row {
    pub(super) fn selectable(&self) -> bool {
        matches!(self.kind, RowKind::File(_) | RowKind::Function(..))
    }
}

pub(super) fn header(text: &str, count: usize, color: Color) -> Row {
    Row {
        kind: RowKind::Header,
        line: Line::from(vec![
            Span::raw(" "),
            Span::styled(
                format!(" {text} "),
                Style::new().fg(BG).bg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {count}"),
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            ),
        ]),
    }
}

pub(super) fn note(spans: Vec<Span<'static>>) -> Row {
    Row {
        kind: RowKind::Note,
        line: Line::from(spans),
    }
}

fn blank() -> Row {
    note(Vec::new())
}

fn stat(file: &FileChange) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    if file.binary {
        spans.push(Span::styled("  not text", Style::new().fg(DIM)));
    } else if file.lines_added + file.lines_removed > 0 {
        spans.push(Span::styled(
            format!("  +{}", file.lines_added),
            Style::new().fg(GREEN),
        ));
        spans.push(Span::styled(
            format!(" -{}", file.lines_removed),
            Style::new().fg(RED),
        ));
    }
    let fns = file.functions.len();
    if fns > 0 && file.category == Category::Modified {
        spans.push(Span::styled(format!("  {fns} fn"), Style::new().fg(PURPLE)));
    }
    if let Some(note) = &file.note {
        spans.push(Span::styled(format!("  ({note})"), Style::new().fg(DIM)));
    }
    spans
}

/// The list on the right. Every row that can be chosen starts with a
/// one-character span, which becomes the `>` marker when it is selected.
/// `kind` is the kind of step; `mass` is set when the step changed that
/// many files at once.
pub(super) fn build_rows(
    report: &Report,
    width: usize,
    filter: Filter,
    kind: TaskKind,
    mass: Option<usize>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let name_width = width.saturating_sub(26).max(16);
    // A first copy and an undo are not somebody's edits: nothing to warn about.
    let first_copy = !warns(kind);
    let flagged = if first_copy {
        Vec::new()
    } else {
        report.flagged()
    };

    if first_copy && filter == Filter::All && !report.is_empty() {
        let text = if kind == TaskKind::Undo {
            "  This step is an undo. It put these files back the way they were."
        } else {
            "  This is the first copy Undone made, so every file counts as new."
        };
        rows.push(note(vec![Span::styled(text, Style::new().fg(DIM))]));
        rows.push(blank());
    }
    if matches!(filter, Filter::All | Filter::Important) {
        if let Some(count) = mass {
            rows.push(note(vec![
                Span::raw(" "),
                Span::styled(" !! ", Style::new().fg(BG).bg(RED).add_modifier(Modifier::BOLD)),
                Span::styled(format!(" {count} files were changed or deleted in one go. Not what you wanted? Undo this step."), Style::new().fg(RED).add_modifier(Modifier::BOLD)),
            ]));
            rows.push(blank());
        }
        // Whole folders of deleted files are said in one line each.
        let groups: &[analyze::DeletedGroup] = if first_copy { &[] } else { &report.groups };
        if !flagged.is_empty() || !groups.is_empty() {
            let critical = flagged
                .iter()
                .any(|(_, file)| file.risk() == Some(Risk::Critical));
            rows.push(header(
                "LOOK AT THESE FIRST",
                flagged.len() + groups.len(),
                if critical { RED } else { ORANGE },
            ));
            let path_width = (width.saturating_sub(8) * 2 / 5).clamp(16, 44);
            let folder_rows = |rows: &mut Vec<Row>| {
                for group in groups {
                    let path = cut_left(&group.shown(), path_width);
                    rows.push(note(vec![
                        Span::raw(" "),
                        Span::styled(" !  ", Style::new().fg(ORANGE).add_modifier(Modifier::BOLD)),
                        Span::styled(format!("{path:<path_width$}"), Style::new().fg(TEXT)),
                        Span::styled(format!("  {}", group.why()), Style::new().fg(ORANGE)),
                    ]));
                }
            };
            // The order: critical files, then the folders, then the rest.
            let mut folders_shown = false;
            for (index, file) in &flagged {
                if !folders_shown && file.risk() != Some(Risk::Critical) {
                    folder_rows(&mut rows);
                    folders_shown = true;
                }
                let shown = if filter == Filter::Important {
                    file.flags.len()
                } else {
                    1
                };
                for (position, flag) in file.flags.iter().take(shown).enumerate() {
                    let (mark, color) = match flag.risk {
                        Risk::Critical => ("!!", RED),
                        Risk::Check => ("! ", ORANGE),
                    };
                    let more = if shown == 1 && file.flags.len() > 1 {
                        format!("  (+{} more)", file.flags.len() - 1)
                    } else {
                        String::new()
                    };
                    let path = if position == 0 {
                        cut_left(&file.path, path_width)
                    } else {
                        String::new()
                    };
                    rows.push(Row {
                        kind: RowKind::File(*index),
                        line: Line::from(vec![
                            Span::raw(" "),
                            Span::styled(
                                format!(" {mark} "),
                                Style::new().fg(color).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(format!("{path:<path_width$}"), Style::new().fg(TEXT)),
                            Span::styled(format!("  {}", flag.why), Style::new().fg(color)),
                            Span::styled(more, Style::new().fg(DIM)),
                        ]),
                    });
                }
            }
            if !folders_shown {
                folder_rows(&mut rows);
            }
            rows.push(blank());
        } else if filter == Filter::Important {
            rows.push(note(vec![
                Span::raw(" "),
                Span::styled(
                    " OK ",
                    Style::new().fg(BG).bg(GREEN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Nothing risky in this step.", Style::new().fg(GREEN)),
            ]));
            rows.push(blank());
            rows.push(note(vec![Span::styled(
                "  Password files, emptied files, deleted files and deleted functions",
                Style::new().fg(DIM),
            )]));
            rows.push(note(vec![Span::styled(
                "  would be listed here.",
                Style::new().fg(DIM),
            )]));
        } else if !report.is_empty() && !first_copy && mass.is_none() {
            rows.push(note(vec![
                Span::raw(" "),
                Span::styled(
                    " OK ",
                    Style::new().fg(BG).bg(GREEN).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" Nothing risky in this step.", Style::new().fg(GREEN)),
            ]));
            rows.push(blank());
        }
    }

    let sections = [
        (
            Category::Renamed,
            Filter::Renamed,
            "RENAMED / MOVED",
            BLUE,
            "=>",
        ),
        (Category::Added, Filter::Added, "NEW FILES", GREEN, "+ "),
        (
            Category::Deleted,
            Filter::Deleted,
            "DELETED FILES",
            RED,
            "- ",
        ),
        (
            Category::Modified,
            Filter::Modified,
            "CHANGED FILES",
            YELLOW,
            "~ ",
        ),
    ];
    for (category, tab, title, color, sign) in sections {
        if filter != Filter::All && filter != tab {
            continue;
        }
        let files: Vec<(usize, &FileChange)> = report.files_in(category).collect();
        if files.is_empty() {
            continue;
        }
        rows.push(header(title, files.len(), color));
        for (index, file) in files {
            let mut spans = vec![
                Span::raw(" "),
                Span::styled(
                    format!(" {sign} "),
                    Style::new().fg(color).add_modifier(Modifier::BOLD),
                ),
            ];
            match &file.from {
                Some(from) => {
                    let half = name_width / 2;
                    spans.push(Span::styled(cut_left(from, half), Style::new().fg(DIM)));
                    spans.push(Span::styled("  ->  ", Style::new().fg(color)));
                    spans.push(Span::styled(
                        cut_left(&file.path, half),
                        Style::new().fg(TEXT),
                    ));
                }
                None => spans.push(Span::styled(
                    cut_left(&file.path, name_width),
                    Style::new().fg(TEXT),
                )),
            }
            spans.extend(stat(file));
            if !first_copy {
                match file.risk() {
                    Some(Risk::Critical) => spans.push(Span::styled(
                        "   !!",
                        Style::new().fg(RED).add_modifier(Modifier::BOLD),
                    )),
                    Some(Risk::Check) => spans.push(Span::styled(
                        "   !",
                        Style::new().fg(ORANGE).add_modifier(Modifier::BOLD),
                    )),
                    None => {}
                }
            }
            rows.push(Row {
                kind: RowKind::File(index),
                line: Line::from(spans),
            });
        }
        rows.push(blank());
    }

    if matches!(filter, Filter::All | Filter::Functions) {
        let function_sections = [
            (FnKind::Changed, "CHANGED FUNCTIONS", YELLOW, "~ "),
            (FnKind::Added, "NEW FUNCTIONS", GREEN, "+ "),
            (FnKind::Removed, "DELETED FUNCTIONS", RED, "- "),
            (FnKind::Renamed, "RENAMED FUNCTIONS", BLUE, "=>"),
        ];
        for (kind, title, color, sign) in function_sections {
            let found: Vec<(usize, usize)> = report
                .files
                .iter()
                .enumerate()
                .flat_map(|(f, file)| {
                    file.functions
                        .iter()
                        .enumerate()
                        .filter(move |(_, function)| function.kind == kind)
                        .map(move |(n, _)| (f, n))
                })
                .collect();
            if found.is_empty() {
                continue;
            }
            rows.push(header(title, found.len(), color));
            for (f, n) in found {
                let file = &report.files[f];
                let function = &file.functions[n];
                let name = match &function.from {
                    Some(from) => format!("{from}() -> {}()", function.name),
                    None => format!("{}()", function.name),
                };
                let place = format!("{}:{}", file.path, function.line);
                rows.push(Row {
                    kind: RowKind::Function(f, n),
                    line: Line::from(vec![
                        Span::raw(" "),
                        Span::styled(
                            format!(" {sign} "),
                            Style::new().fg(color).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("{:<28}", cut(&name, 28)),
                            Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!(" {}", cut_left(&place, name_width.saturating_sub(10))),
                            Style::new().fg(DIM),
                        ),
                    ]),
                });
            }
            rows.push(blank());
        }
    }

    if filter == Filter::All
        && (!report.folders_added.is_empty() || !report.folders_deleted.is_empty())
    {
        rows.push(header(
            "FOLDERS",
            report.folders_added.len() + report.folders_deleted.len(),
            DIM,
        ));
        for folder in &report.folders_added {
            rows.push(Row {
                kind: RowKind::Folder,
                line: Line::from(vec![
                    Span::styled("  + ", Style::new().fg(GREEN)),
                    Span::styled(format!("{folder}/"), Style::new().fg(DIM)),
                ]),
            });
        }
        for folder in &report.folders_deleted {
            rows.push(Row {
                kind: RowKind::Folder,
                line: Line::from(vec![
                    Span::styled("  - ", Style::new().fg(RED)),
                    Span::styled(format!("{folder}/"), Style::new().fg(DIM)),
                ]),
            });
        }
    }
    while rows
        .last()
        .is_some_and(|row| row.kind == RowKind::Note && row.line.width() == 0)
    {
        rows.pop();
    }
    if rows.is_empty() && kind == TaskKind::Named && report.is_empty() {
        for text in [
            "  A version you gave a name to. Nothing changed at this moment:",
            "  the name marks how every file was right then.",
            "",
            "  To go back to it, click Go back (u): every file goes back to how",
            "  it was here. What you have now is kept first, so Redo takes it back.",
        ] {
            rows.push(note(vec![Span::styled(text, Style::new().fg(TEXT))]));
        }
    }
    if rows.is_empty() {
        let text = if report.is_empty() {
            "  Nothing changed in this step."
        } else {
            "  Nothing in this group. Click All to see everything."
        };
        rows.push(note(vec![Span::styled(text, Style::new().fg(DIM))]));
    }
    rows
}

/// Whether risky changes are pointed out for this kind of step.
/// A first copy or an undo with more files than this is listed without
/// reading the files (no line counts, no functions): nothing in such a step
/// gets a warning, and reading tens of thousands of files would freeze the
/// window for seconds.
const READ_LIMIT: usize = 5_000;

/// What a step changed.
/// What a step changed. With `project`, only in that protected folder.
pub(super) fn step_report(history: &History, task: &Task, project: Option<&str>) -> Option<Report> {
    let mut diffs = history.compare(task.since, task.until).ok()?;
    if let Some(project) = project {
        diffs.retain(|diff| diff.root == project);
    }
    let files: usize = diffs.iter().map(|diff| diff.changes.len()).sum();
    Some(analyze::analyze_with(
        history,
        &diffs,
        warns(task.kind) || files <= READ_LIMIT,
    ))
}

pub(super) fn warns(kind: TaskKind) -> bool {
    !matches!(kind, TaskKind::Start | TaskKind::Undo)
}

pub(super) fn welcome_rows() -> Vec<Row> {
    let line = |text: &str, color: Color| {
        note(vec![Span::styled(text.to_string(), Style::new().fg(color))])
    };
    vec![
        blank(),
        line("  Nothing is protected yet. Three steps to start:", TEXT),
        blank(),
        line("   1  Tell Undone which project to look after:", TEXT),
        line("         press s   (or run: undone setup)", CYAN),
        blank(),
        line("   2  Work as usual, or let an AI agent work.", TEXT),
        blank(),
        line(
            "   3  Come back here. Every step shows up on the left,",
            TEXT,
        ),
        line("      and one click takes it back.", TEXT),
    ]
}
