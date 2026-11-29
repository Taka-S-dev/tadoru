//! The picker driven as a whole: keys and clicks in, what is on screen out.

mod bench;
mod drawing;
mod keys;
mod links;
mod mouse;
mod places;
mod preview;
mod repo;
mod screens;
mod search;
mod tree;

#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::layout::Rect;

use super::header::tabs;
use super::input::ERASE_PAUSE;
use super::mouse::ListArea;
use super::notice::Tone;
#[cfg(windows)]
use super::opening_screen;
use super::preview::{Listing, Preview, Reader};
use super::source::{Source, TICK_MS};
use super::{Nav, Outcome, Picker, browse_reveal, first_search, mode_index, next_search};
use crate::Mode;
use crate::browse::Browser;
use crate::config::Config;
use crate::scan::Entry;
use crate::ui::theme;

fn test_picker(root: PathBuf, mode: Mode) -> Picker {
    Picker::new(root, mode, Config::default())
}

fn ctrl_left() -> KeyEvent {
    KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL)
}
