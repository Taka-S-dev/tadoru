//! The frame every floating panel shares, and where it floats.

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, Clear};

use super::theme;

/// Where a panel of this size floats: the bottom right of `area`, inside the
/// picker's own border. A screen too small to float in gives it the whole area.
pub fn float(area: Rect, width: u16, height: u16) -> Rect {
    if area.width < width + 4 || area.height < height + 2 {
        return area;
    }
    Rect {
        x: area.right() - width - 2,
        y: area.bottom() - height - 1,
        width,
        height,
    }
}

/// Where a panel of this size sits in the middle of `area`, shrunk to fit
/// when the screen is smaller than it.
pub fn center(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// Greys out what is already drawn in `area`, so a panel opened over it is
/// the one thing on screen that reads as live.
pub fn dim(area: Rect, frame: &mut ratatui::Frame) {
    frame.buffer_mut().set_style(area, theme::BEHIND);
}

/// Clears `area`, draws the frame every floating panel shares and returns the
/// space inside it. The picker is still drawn underneath, and the border has a
/// colour of its own so the panel is not taken for part of it.
pub fn open_panel(
    area: Rect,
    frame: &mut ratatui::Frame,
    title: &'static str,
    footer: &'static str,
) -> Rect {
    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme::PANEL)
        .title(title)
        .title_bottom(Line::from(footer).centered());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}
