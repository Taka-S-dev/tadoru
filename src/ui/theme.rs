//! Colours, from fzf's default dark theme by 256-colour index, so the picker
//! looks like the fzf-based commands it replaces. The floating panels share
//! them, so a change of colour is made in one place. The colours of the file
//! icons and the favorite star stay with the icons, in `icons.rs`.

use ratatui::style::{Color, Modifier, Style};

pub const BORDER: Style = Style::new().fg(Color::Indexed(240));
/// The scrollbar's thumb, drawn over a border line. A heavier line in a
/// lighter grey, so it reads by shape as well as by colour.
pub const SCROLL: Style = Style::new().fg(Color::Indexed(248));
pub const PROMPT: Style = Style::new().fg(Color::Indexed(110));
pub const INFO: Style = Style::new().fg(Color::Indexed(144));
pub const HEADER: Style = Style::new().fg(Color::Indexed(109));
pub const POINTER: Style = Style::new().fg(Color::Indexed(161));
pub const MATCH: Style = Style::new().fg(Color::Indexed(108));
/// Directories in the column being worked in. Bright enough to read on a
/// black background, which the terminal's own blue is not.
pub const DIR: Style = Style::new().fg(Color::Indexed(75));
/// The side columns are context, not the subject, so they are muted and
/// the eye lands on the middle column.
pub const SIDE: Style = Style::new().fg(Color::Indexed(244));
pub const SIDE_DIR: Style = Style::new().fg(Color::Indexed(67));
/// Marks the middle column's directory inside a side column. It borrows the
/// pointer's colour so it reads as related to the cursor, and stands out
/// against a column of blue folders; the background and the bar stay with
/// the focused column, which is what says where the cursor actually is.
pub const HERE: Style = Style::new()
    .fg(Color::Indexed(161))
    .add_modifier(Modifier::BOLD);
/// The ancestors in the header path, kept quiet so the folder in view reads
/// as the subject rather than as more of the mode tabs beside it.
pub const TRAIL: Style = Style::new().fg(Color::Indexed(244));
/// A message about something that just happened. The key hints it replaces
/// are permanent furniture drawn in the border colour, so a notice left in
/// that colour reads as furniture too and goes unnoticed.
pub const NOTICE: Style = Style::new()
    .fg(Color::Indexed(109))
    .add_modifier(Modifier::BOLD);
pub const NOTICE_BAD: Style = Style::new()
    .fg(Color::Indexed(161))
    .add_modifier(Modifier::BOLD);
pub const HERE_PATH: Style = Style::new()
    .fg(Color::Indexed(255))
    .add_modifier(Modifier::BOLD);
pub const CURRENT: Style = Style::new()
    .fg(Color::Indexed(255))
    .bg(Color::Indexed(236))
    .add_modifier(Modifier::BOLD);

/// The frame of a panel floating over the picker. A colour of its own, so the
/// panel is not taken for part of the picker's border underneath.
pub const PANEL: Style = Style::new().fg(Color::Indexed(109));
/// A key in a panel's list. The key is what gets pressed, so it is the bright
/// part of a row, and the arrow only joins it to the name.
pub const KEY: Style = Style::new().fg(Color::Indexed(110));
pub const ARROW: Style = Style::new().fg(Color::Indexed(240));
/// The selected row of a panel.
pub const SELECTED: Style = Style::new()
    .fg(Color::White)
    .bg(Color::Indexed(236))
    .add_modifier(Modifier::BOLD);
/// The screen behind a panel that takes the eye: one grey, its colours and
/// highlights gone, so only the panel reads as live.
pub const BEHIND: Style = Style::new()
    .fg(Color::Indexed(239))
    .bg(Color::Reset)
    .remove_modifier(Modifier::BOLD);
/// A rule between groups of rows in a panel.
pub const RULE: Style = Style::new().fg(Color::Indexed(238));
/// Text that explains rather than lists: hints, shortcuts, suffixes.
pub const MUTED: Style = Style::new().fg(Color::DarkGray);
/// Something that failed and has to be read.
pub const ERROR: Style = Style::new().fg(Color::Red);
/// The item an action menu is about to run on.
pub const TARGET: Style = Style::new().fg(Color::Cyan);
/// A folder in the preview pane beside a search.
pub const PREVIEW_DIR: Style = Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD);
