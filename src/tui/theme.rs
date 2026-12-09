//! Colours, the ASCII border and the frame around a panel.

use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::border;
use ratatui::text::{Line, Span};
use ratatui::widgets::Block;

pub(super) const BG: Color = Color::Rgb(14, 16, 22);
pub(super) const PANEL: Color = Color::Rgb(22, 25, 33);
pub(super) const LINE: Color = Color::Rgb(70, 78, 98);
pub(super) const TEXT: Color = Color::Rgb(226, 230, 238);
pub(super) const DIM: Color = Color::Rgb(128, 138, 160);
pub(super) const CYAN: Color = Color::Rgb(94, 220, 255);
pub(super) const BLUE: Color = Color::Rgb(122, 162, 255);
pub(super) const PURPLE: Color = Color::Rgb(190, 140, 255);
pub(super) const GREEN: Color = Color::Rgb(95, 211, 141);
pub(super) const RED: Color = Color::Rgb(255, 107, 107);
pub(super) const YELLOW: Color = Color::Rgb(255, 209, 102);
pub(super) const ORANGE: Color = Color::Rgb(255, 170, 90);
pub(super) const SELECT: Color = Color::Rgb(40, 48, 74);
pub(super) const HOVER: Color = Color::Rgb(32, 37, 54);
pub(super) const BUTTON: Color = Color::Rgb(40, 46, 66);

pub(super) const ASCII: border::Set = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

/// A bordered panel. `number` is the step of the flow it stands for.
pub(super) fn panel(number: Option<char>, title: &str, focused: bool) -> Block<'static> {
    let color = if focused { CYAN } else { LINE };
    let mut spans = vec![Span::styled("[ ", Style::new().fg(color))];
    if let Some(number) = number {
        spans.push(Span::styled(
            format!(" {number} "),
            Style::new()
                .fg(BG)
                .bg(if focused { CYAN } else { DIM })
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(
        title.to_string(),
        Style::new()
            .fg(if focused { TEXT } else { DIM })
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::styled(" ]", Style::new().fg(color)));
    Block::bordered()
        .border_set(ASCII)
        .border_style(Style::new().fg(color))
        .title(Line::from(spans))
        .style(Style::new().bg(PANEL))
}
