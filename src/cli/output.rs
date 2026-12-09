//! Printing: save points, lists of changed files, sizes and times.

use std::process::ExitCode;
use undone::{ChangeKind, DiffItem, PointInfo, PointKind, UndoReport};

pub(super) fn print_undo(report: &UndoReport, json: bool) -> ExitCode {
    if json {
        print_json(report);
    } else if report.dry_run {
        if report.planned.is_empty() {
            println!(
                "Everything already is the way it was at save point #{}.",
                report.target
            );
        } else {
            println!(
                "Going back to save point #{} would do this (nothing was changed):",
                report.target
            );
            print_items(&report.planned, true);
        }
    } else {
        if report.restored + report.deleted == 0 && report.failed.is_empty() {
            println!(
                "Everything already is the way it was at save point #{}. Nothing to do.",
                report.target
            );
        } else {
            println!(
                "Back at save point #{}: {} put back, {} removed.",
                report.target,
                plural(report.restored, "file"),
                report.deleted
            );
            println!("What you had before is kept. To get it back: undone redo");
        }
        if !report.failed.is_empty() {
            println!("Could not be put back (left untouched):");
            for line in &report.failed {
                println!("  {line}");
            }
        }
        print_warnings(&report.warnings);
    }
    if report.failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

pub(super) fn print_json<T: serde::Serialize>(value: &T) {
    println!(
        "{}",
        serde_json::to_string_pretty(value)
            .unwrap_or_else(|error| format!("{{\"error\":\"{error}\"}}"))
    );
}

pub(super) fn print_warnings(warnings: &[String]) {
    for warning in warnings.iter().take(20) {
        eprintln!("note: {warning}");
    }
    if warnings.len() > 20 {
        eprintln!("note: ... and {} more", warnings.len() - 20);
    }
}

pub(super) fn print_point(point: &PointInfo) {
    let agent = point
        .agent
        .as_ref()
        .map(|agent| format!("  [{agent}]"))
        .unwrap_or_default();
    println!(
        "#{:<4} {}  {:<11}  {}{}{}",
        point.id,
        when(point.time_ms),
        kind_name(point.kind),
        point.label.as_deref().unwrap_or("-"),
        agent,
        counts(point)
    );
}

fn print_items(items: &[DiffItem], undo: bool) {
    for line in item_lines(items, undo) {
        println!("{line}");
    }
}

/// One line per changed file. `undo` is true when the list describes what an
/// undo does to the disk.
pub(super) fn item_lines(items: &[DiffItem], undo: bool) -> Vec<String> {
    let several_roots = items.iter().any(|item| item.root != items[0].root);
    let mut root = "";
    let mut lines = Vec::new();
    for item in items {
        if several_roots && item.root != root {
            root = &item.root;
            lines.push(format!(" {root}"));
        }
        let word = match (item.kind, undo) {
            (ChangeKind::Added, false) => "+ new       ",
            (ChangeKind::Added, true) => "+ bring back",
            (ChangeKind::Modified, false) => "~ changed   ",
            (ChangeKind::Modified, true) => "~ put back  ",
            (ChangeKind::Deleted, false) => "- deleted   ",
            (ChangeKind::Deleted, true) => "- remove    ",
            (ChangeKind::Touched, _) => "  same      ",
        };
        let slash = if item.is_dir { "/" } else { "" };
        lines.push(format!("  {word} {}{slash}", item.path));
    }
    lines
}

fn kind_name(kind: PointKind) -> &'static str {
    match kind {
        PointKind::Baseline => "first copy",
        PointKind::Mark => "save point",
        PointKind::Task => "task start",
        PointKind::Auto => "auto",
        PointKind::PreUndo => "before undo",
        PointKind::Undo => "undo",
    }
}

pub(super) fn counts(point: &PointInfo) -> String {
    let counts = &point.counts;
    if counts.added + counts.modified + counts.deleted == 0 {
        return String::new();
    }
    format!(
        "  (+{} ~{} -{})",
        counts.added, counts.modified, counts.deleted
    )
}

pub(super) fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

pub(super) fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

pub(super) fn when(time_ms: i64) -> String {
    match chrono::DateTime::from_timestamp_millis(time_ms) {
        Some(utc) => utc
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string(),
        None => "?".to_string(),
    }
}
