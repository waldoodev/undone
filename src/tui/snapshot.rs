//! Runs the window without a terminal and returns what it would show, as
//! text or as HTML. The tests use it, and so do the screenshots in the README.

use super::colors::{Depth, fit, rgb_of};
use super::{App, Start};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::style::{Color, Modifier};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Draws one frame after pressing `keys` and letting `ticks` animation steps
/// pass. In `keys`: `J`/`K` are down/up, a line break is enter, `{x,y}` is a
/// click on that cell and `{h:x,y}` moves the pointer there.
pub(super) fn play(
    home: PathBuf,
    sandbox: Option<PathBuf>,
    start: Option<Start>,
    width: u16,
    height: u16,
    keys: &str,
    ticks: u64,
) -> Buffer {
    play_frames(home, sandbox, start, width, height, keys, ticks, 1)
        .pop()
        .expect("one frame")
}

/// Like `play`, but keeps drawing: `frames` frames, one animation step
/// apart. With `start`, the window knows where it was started, as the real
/// one does, and the first-time setup can open.
#[allow(clippy::too_many_arguments)]
fn play_frames(
    home: PathBuf,
    sandbox: Option<PathBuf>,
    start: Option<Start>,
    width: u16,
    height: u16,
    keys: &str,
    ticks: u64,
    frames: usize,
) -> Vec<Buffer> {
    let mut app = App::new(home, sandbox);
    if let Some(start) = start {
        app.begin(start);
    }
    app.sweep = None;
    // The keys are pressed at this moment, and the frames follow them.
    app.tick = ticks;
    let mut terminal =
        Terminal::new(TestBackend::new(width, height)).unwrap_or_else(|never| match never {});
    let mut chars = keys.chars();
    while let Some(c) = chars.next() {
        terminal
            .draw(|frame| app.render(frame))
            .unwrap_or_else(|never| match never {});
        if c == '{' {
            let inner: String = chars.by_ref().take_while(|c| *c != '}').collect();
            let (hover, numbers) = match inner.strip_prefix("h:") {
                Some(rest) => (true, rest),
                None => (false, inner.as_str()),
            };
            if let Some((x, y)) = numbers
                .split_once(',')
                .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))
            {
                app.mouse(
                    if hover {
                        MouseEventKind::Moved
                    } else {
                        MouseEventKind::Down(MouseButton::Left)
                    },
                    x,
                    y,
                );
            }
        } else {
            let code = match c {
                '\n' => KeyCode::Enter,
                '\t' => KeyCode::Tab,
                '\x1b' => KeyCode::Esc,
                'J' => KeyCode::Down,
                'K' => KeyCode::Up,
                other => KeyCode::Char(other),
            };
            app.key(code, KeyModifiers::NONE);
        }
        // A key or a click that asks a model: the next one, or the picture,
        // comes after its answer (in the real window the answer just
        // arrives later).
        let asked = Instant::now();
        while !app.take_answer() && asked.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let base = app.tick;
    let mut out = Vec::new();
    for frame_number in 0..frames.max(1) as u64 {
        app.tick = base + frame_number;
        terminal
            .draw(|frame| app.render(frame))
            .unwrap_or_else(|never| match never {});
        let mut buffer = terminal.backend().buffer().clone();
        // Only on request: a picture must not depend on who makes it.
        if let Some(depth) = Depth::forced() {
            fit(&mut buffer, depth);
        }
        out.push(buffer);
    }
    out
}

/// One frame as an HTML page. Used to make screenshots for the README.
pub fn snapshot(
    home: PathBuf,
    sandbox: Option<PathBuf>,
    width: u16,
    height: u16,
    keys: &str,
    ticks: u64,
) -> std::io::Result<String> {
    Ok(to_html(&play(
        home, sandbox, None, width, height, keys, ticks,
    )))
}

/// Several frames in a row as HTML pages, for an animated demo.
pub fn snapshot_frames(
    home: PathBuf,
    sandbox: Option<PathBuf>,
    width: u16,
    height: u16,
    keys: &str,
    ticks: u64,
    frames: usize,
) -> Vec<String> {
    play_frames(home, sandbox, None, width, height, keys, ticks, frames)
        .iter()
        .map(to_html)
        .collect()
}

/// Like `snapshot_frames`, for a window that knows where it was started.
#[allow(clippy::too_many_arguments)]
pub fn snapshot_frames_from(
    home: PathBuf,
    sandbox: Option<PathBuf>,
    start: Start,
    width: u16,
    height: u16,
    keys: &str,
    ticks: u64,
    frames: usize,
) -> Vec<String> {
    play_frames(
        home,
        sandbox,
        Some(start),
        width,
        height,
        keys,
        ticks,
        frames,
    )
    .iter()
    .map(to_html)
    .collect()
}

/// One frame as plain text, one line per row of the screen.
pub fn snapshot_text(
    home: PathBuf,
    sandbox: Option<PathBuf>,
    width: u16,
    height: u16,
    keys: &str,
    ticks: u64,
) -> String {
    to_text(&play(home, sandbox, None, width, height, keys, ticks))
}

/// Like `snapshot_text`, for a window that knows where it was started.
pub fn snapshot_text_from(
    home: PathBuf,
    sandbox: Option<PathBuf>,
    start: Start,
    width: u16,
    height: u16,
    keys: &str,
    ticks: u64,
) -> String {
    to_text(&play(
        home,
        sandbox,
        Some(start),
        width,
        height,
        keys,
        ticks,
    ))
}

fn to_text(buffer: &Buffer) -> String {
    let area = buffer.area;
    let mut text = String::new();
    for y in area.top()..area.bottom() {
        let mut line = String::new();
        for x in area.left()..area.right() {
            line.push_str(buffer.cell((x, y)).map(|cell| cell.symbol()).unwrap_or(" "));
        }
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

fn css(color: Color, fallback: &str) -> String {
    // The 16 named colours, as xterm shows them.
    let named = |index: u8| {
        let (r, g, b) = rgb_of(index);
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    match color {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Indexed(index) => named(index),
        Color::Reset => fallback.to_string(),
        Color::Black => named(0),
        Color::Red => named(1),
        Color::Green => named(2),
        Color::Yellow => named(3),
        Color::Blue => named(4),
        Color::Magenta => named(5),
        Color::Cyan => named(6),
        Color::Gray => named(7),
        Color::DarkGray => named(8),
        Color::LightRed => named(9),
        Color::LightGreen => named(10),
        Color::LightYellow => named(11),
        Color::LightBlue => named(12),
        Color::LightMagenta => named(13),
        Color::LightCyan => named(14),
        Color::White => named(15),
    }
}

fn to_html(buffer: &Buffer) -> String {
    let area = buffer.area;
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><body style=\"margin:0;background:#0e1016\"><pre style=\"margin:0;padding:10px;font:15px/1.25 'Cascadia Mono',Consolas,monospace;color:#e2e6ee\">",
    );
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let Some(cell) = buffer.cell((x, y)) else {
                continue;
            };
            let symbol = match cell.symbol() {
                "<" => "&lt;",
                ">" => "&gt;",
                "&" => "&amp;",
                other => other,
            };
            let bold = if cell.modifier.contains(Modifier::BOLD) {
                "font-weight:bold;"
            } else {
                ""
            };
            let italic = if cell.modifier.contains(Modifier::ITALIC) {
                "font-style:italic;"
            } else {
                ""
            };
            html.push_str(&format!(
                "<span style=\"color:{};background:{};{bold}{italic}\">{symbol}</span>",
                css(cell.fg, "#e2e6ee"),
                css(cell.bg, "#0e1016")
            ));
        }
        html.push('\n');
    }
    html.push_str("</pre></body>");
    html
}
