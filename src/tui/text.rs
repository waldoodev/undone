//! Small text helpers: cutting, wrapping, sizes and times.

use chrono::TimeZone;

pub(super) fn when(time_ms: i64) -> String {
    let Some(time) = chrono::Local.timestamp_millis_opt(time_ms).single() else {
        return "?".into();
    };
    // Today: the time. This week: the day and the time. Before: the date.
    let days = (chrono::Local::now().date_naive() - time.date_naive()).num_days();
    match days {
        0 => time.format("%H:%M").to_string(),
        1..=6 => time.format("%a %H:%M").to_string(),
        _ => time.format("%d %b %H:%M").to_string(),
    }
}

/// The same with seconds, for telling apart versions saved in one minute.
pub(super) fn when_exact(time_ms: i64) -> String {
    let Some(time) = chrono::Local.timestamp_millis_opt(time_ms).single() else {
        return "?".into();
    };
    let days = (chrono::Local::now().date_naive() - time.date_naive()).num_days();
    match days {
        0 => time.format("%H:%M:%S").to_string(),
        1..=6 => time.format("%a %H:%M:%S").to_string(),
        _ => time.format("%d %b %H:%M").to_string(),
    }
}

/// A file size in the unit that reads best: "418 bytes", "1.2 KB".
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

pub(super) fn cut(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let keep = width.saturating_sub(3);
    format!("{}...", text.chars().take(keep).collect::<String>())
}

/// Shortens a path from the left, keeping the file name.
pub(super) fn cut_left(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        return text.to_string();
    }
    let keep = width.saturating_sub(3);
    format!("...{}", text.chars().skip(count - keep).collect::<String>())
}

/// Breaks text into lines of at most `width` characters, keeping line breaks
/// and the indent of each paragraph. A line that fits is left as it is, so
/// columns made with spaces stay columns.
pub(super) fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.chars().count() <= width {
            out.push(paragraph.trim_end().to_string());
            continue;
        }
        let indent: String = paragraph.chars().take_while(|c| *c == ' ').collect();
        let mut line = indent.clone();
        let mut empty = true;
        for word in paragraph.split_whitespace() {
            if !empty && line.chars().count() + 1 + word.chars().count() > width {
                out.push(line);
                line = indent.clone();
                empty = true;
            }
            if !empty {
                line.push(' ');
            }
            line.push_str(word);
            empty = false;
        }
        out.push(if empty { String::new() } else { line });
    }
    out
}
