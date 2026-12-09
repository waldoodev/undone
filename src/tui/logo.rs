//! The animated UNDONE logo.

use super::theme::{BG, YELLOW};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

pub(super) const BANNER: [&str; 4] = [
    r" _   _ _  _ ___   ___  _  _ ___ ",
    r"| | | | \| |   \ / _ \| \| | __|",
    r"| |_| | .` | |) | (_) | .` | _| ",
    r" \___/|_|\_|___/ \___/|_|\_|___|",
];

fn wave(offset: i64, warm: bool) -> Color {
    let palette: [Color; 6] = if warm {
        [
            Color::Rgb(255, 209, 102),
            Color::Rgb(255, 190, 100),
            Color::Rgb(255, 170, 90),
            Color::Rgb(255, 190, 100),
            Color::Rgb(255, 209, 102),
            Color::Rgb(255, 225, 140),
        ]
    } else {
        [
            Color::Rgb(94, 220, 255),
            Color::Rgb(122, 180, 255),
            Color::Rgb(160, 150, 255),
            Color::Rgb(200, 130, 255),
            Color::Rgb(160, 150, 255),
            Color::Rgb(122, 180, 255),
        ]
    };
    palette[offset.rem_euclid(palette.len() as i64) as usize]
}

/// How long the logo takes to play in when the window opens.
pub(super) const INTRO_TICKS: u64 = 18;

/// One row of the UNDONE logo, animated:
/// - when the window opens it plays in backwards, right to left, like a tape;
/// - every few seconds a light sweeps over it from right to left;
/// - while undoing, the rows jump like a video tape winding back.
pub(super) fn logo_row(row: usize, tick: u64, undoing: bool, warm: bool) -> Line<'static> {
    let text: Vec<char> = BANNER[row].chars().collect();
    let width = text.len() as i64;
    let t = tick as i64;
    let mut spans: Vec<Span<'static>> = vec![Span::raw("  ")];
    // A VHS tracking jump: one row slips a column for a moment.
    if undoing && (t + row as i64 * 3) % 7 == 0 {
        spans.push(Span::raw(" "));
    }
    let intro = tick < INTRO_TICKS;
    let edge = width - t * 2;
    let sweep = t % 90;
    let shine = if !intro && !undoing && sweep < 24 {
        Some(width + 2 - sweep * 2)
    } else {
        None
    };
    // While undoing, a "<<" head runs through the logo again and again.
    let head = width + 4 - (t * 3).rem_euclid(width + 8);
    let direction: i64 = if undoing { 2 } else { -1 };
    for (x, ch) in text.iter().enumerate() {
        let x = x as i64;
        let (shown, style) = if intro && x < edge {
            (' ', Style::new())
        } else if intro && x < edge + 2 {
            ('<', Style::new().fg(YELLOW).add_modifier(Modifier::BOLD))
        } else if undoing && !intro && (head..head + 2).contains(&x) {
            (
                '<',
                Style::new().fg(BG).bg(YELLOW).add_modifier(Modifier::BOLD),
            )
        } else if undoing && !intro && x >= head + 2 {
            (
                *ch,
                Style::new()
                    .fg(Color::Rgb(150, 115, 60))
                    .add_modifier(Modifier::BOLD),
            )
        } else if shine.is_some_and(|at| (x - at).abs() <= 1) {
            (
                *ch,
                Style::new()
                    .fg(Color::Rgb(255, 255, 255))
                    .bg(Color::Rgb(45, 70, 110))
                    .add_modifier(Modifier::BOLD),
            )
        } else if shine.is_some_and(|at| x > at + 1 && x <= at + 5) {
            (
                *ch,
                Style::new()
                    .fg(Color::Rgb(215, 240, 255))
                    .bg(Color::Rgb(28, 40, 62))
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            (
                *ch,
                Style::new()
                    .fg(wave((x + direction * t / 2) / 3, warm))
                    .add_modifier(Modifier::BOLD),
            )
        };
        spans.push(Span::styled(shown.to_string(), style));
    }
    Line::from(spans)
}
