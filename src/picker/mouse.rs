//! Clicks and the wheel.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::header::{place_buttons, tab_offsets};
use super::{Nav, Picker};
use crate::{Mode, open};

/// How long clicks are swallowed after the screen is replaced wholesale.
///
/// Opening or closing the action menu puts different things under the pointer,
/// so a second click from a quick double tap would land on whatever moved into
/// that spot. Roughly a double-click interval is enough to catch those without
/// the screen feeling unresponsive.
const CLICK_GUARD: Duration = Duration::from_millis(300);
/// Two clicks on the same cell within this long are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// Rows moved by one notch of the wheel.
const WHEEL_STEP: usize = 3;

/// A list as the last frame drew it: where its rows are, the row drawn at the
/// top, and how many rows the list has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ListArea {
    pub(super) area: Rect,
    pub(super) first: usize,
    pub(super) count: usize,
}

impl ListArea {
    pub(super) fn new(area: Rect, first: usize, count: usize) -> Self {
        Self { area, first, count }
    }

    /// The row of the list drawn at that cell. None outside the list, and on
    /// the blank lines below its last row.
    fn row_at(&self, column: u16, row: u16) -> Option<usize> {
        if !self.area.contains(Position::new(column, row)) {
            return None;
        }
        let index = self.first + (row - self.area.y) as usize;
        (index < self.count).then_some(index)
    }
}

/// Where the last frame put what can be clicked. Drawing records it, so a
/// click is tested against what is on screen. The tabs and the buttons after
/// them are the exception: their places within the header are worked out
/// again from `header.rs`, and only where the header starts is recorded.
#[derive(Default)]
pub(super) struct Hits {
    /// The rows of the list being worked in.
    pub(super) rows: ListArea,
    /// The rows of the list of places, while it is open.
    pub(super) places: ListArea,
    /// The top border, where the tabs and the list buttons are.
    pub(super) header: Rect,
    /// Column where the mode tabs start, which the buttons push to the right.
    pub(super) modes_x: u16,
    /// The navigation buttons that can be pressed.
    pub(super) nav: Vec<(Rect, Nav)>,
    /// The steps of the header path, each the folder it stands for.
    pub(super) crumbs: Vec<(Rect, PathBuf)>,
    /// Rows naming a path outside the list itself: browse's side columns
    /// and the preview.
    pub(super) paths: Vec<(Rect, PathBuf)>,
}

impl Hits {
    /// Forgets the screen under the floating list, which is drawn again in
    /// full before anything is clicked.
    pub(super) fn clear_screen(&mut self) {
        let places = self.places;
        *self = Self {
            places,
            ..Self::default()
        };
    }

    fn nav_at(&self, at: Position) -> Option<Nav> {
        self.nav
            .iter()
            .find(|(area, _)| area.contains(at))
            .map(|&(_, nav)| nav)
    }

    fn crumb_at(&self, at: Position) -> Option<PathBuf> {
        find_path(&self.crumbs, at)
    }

    fn path_at(&self, at: Position) -> Option<PathBuf> {
        find_path(&self.paths, at)
    }

    /// The list whose button on the top border is at that cell, if any.
    pub(super) fn place_button_at(&self, column: u16, row: u16) -> Option<Mode> {
        if !self.header.contains(Position::new(column, row)) {
            return None;
        }
        place_buttons(self.header.width)
            .into_iter()
            .find(|&(_, start, end)| column >= self.modes_x + start && column < self.modes_x + end)
            .map(|(mode, ..)| mode)
    }

    fn tab_at(&self, column: u16, row: u16) -> Option<super::header::Tab> {
        if !self.header.contains(Position::new(column, row)) {
            return None;
        }
        tab_offsets()
            .into_iter()
            .find(|&(_, start, end)| column >= self.modes_x + start && column < self.modes_x + end)
            .map(|(tab, ..)| tab)
    }
}

fn find_path(targets: &[(Rect, PathBuf)], at: Position) -> Option<PathBuf> {
    targets
        .iter()
        .find(|(area, _)| area.contains(at))
        .map(|(_, path)| path.clone())
}

/// Tells a double click from two single ones, and drops presses left over
/// from a screen that has just been replaced.
#[derive(Default)]
pub(super) struct Clicks {
    /// The last single click: on what, at which cell, and when.
    last: Option<(PathBuf, u16, u16, Instant)>,
    /// Until when a press is taken as left over from the previous screen.
    blocked_until: Option<Instant>,
}

impl Clicks {
    /// Whether this click on `path` completes a double click. A click that
    /// does not is remembered as the first of one.
    fn double(&mut self, path: PathBuf, column: u16, row: u16) -> bool {
        let now = Instant::now();
        let double = self.last.take().is_some_and(|(previous, x, y, at)| {
            previous == path && x == column && y == row && now.duration_since(at) <= DOUBLE_CLICK
        });
        if !double {
            self.last = Some((path, column, row, now));
        }
        double
    }

    /// Anything in between two clicks makes them two single ones.
    pub(super) fn forget(&mut self) {
        self.last = None;
    }

    /// Starts ignoring presses, because what is under the pointer has just
    /// been replaced and the next one is most likely a leftover from the old
    /// screen.
    pub(super) fn block(&mut self) {
        self.blocked_until = Some(Instant::now() + CLICK_GUARD);
        self.last = None;
    }

    /// Whether a press should be discarded as belonging to the screen that was
    /// on show a moment ago.
    pub(super) fn blocked(&mut self) -> bool {
        match self.blocked_until {
            Some(until) if Instant::now() < until => true,
            Some(_) => {
                self.blocked_until = None;
                false
            }
            None => false,
        }
    }

    /// Lets the guard run out, so a test need not wait for it.
    #[cfg(test)]
    pub(super) fn age(&mut self) {
        if self.blocked_until.is_some() {
            self.blocked_until = Some(Instant::now());
        }
    }
}

pub(super) fn is_press(mouse: &MouseEvent) -> bool {
    matches!(mouse.kind, MouseEventKind::Down(_))
}

impl Picker {
    pub(super) fn handle_mouse(&mut self, mouse: MouseEvent) {
        if !self.config.mouse || self.menu.is_some() || self.keys.is_some() {
            return;
        }
        // A press arriving just after the screen was replaced is almost always
        // the tail of a double tap aimed at what used to be there. Wheel and
        // release events are harmless, so only presses are dropped.
        if is_press(&mouse) && self.clicks.blocked() {
            return;
        }
        if let Some(mode) = self.places {
            self.places_mouse(mode, mouse);
            return;
        }
        if !matches!(
            mouse.kind,
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
        ) {
            self.clicks.forget();
        }
        if self.click_path(mouse) {
            return;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) && self.click_header(mouse) {
            return;
        }
        self.list_mouse(mouse);
    }

    /// With a list of places open, a click on a row selects it, the wheel
    /// moves through it, and a click anywhere else closes it.
    fn places_mouse(&mut self, mode: Mode, mouse: MouseEvent) {
        let rows = self.hits.places;
        let next = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(wanted) = self.hits.place_button_at(mouse.column, mouse.row) {
                    self.open_places(wanted);
                    return;
                }
                if !rows.area.contains(Position::new(mouse.column, mouse.row)) {
                    self.places = None;
                    return;
                }
                let Some(row) = rows.row_at(mouse.column, mouse.row) else {
                    return;
                };
                self.source_for(mode).selected = row as u32;
                // A double click goes to the place, as Right does and as a
                // double click goes into a folder in browse. Enter, which
                // would quit, stays on the keyboard as it does in every list.
                if let Some(path) = self.selected_path()
                    && self.clicks.double(path, mouse.column, mouse.row)
                {
                    self.handle_places_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
                }
                return;
            }
            MouseEventKind::Down(_) => {
                self.places = None;
                return;
            }
            MouseEventKind::ScrollUp => {
                (self.source_for(mode).selected as usize).saturating_sub(WHEEL_STEP)
            }
            MouseEventKind::ScrollDown => (self.source_for(mode).selected as usize)
                .saturating_add(WHEEL_STEP)
                .min(rows.count.saturating_sub(1)),
            _ => return,
        };
        self.source_for(mode).selected = next as u32;
    }

    /// A press on a row naming a path outside the list: browse's side columns
    /// and the preview. Says whether it was one.
    fn click_path(&mut self, mouse: MouseEvent) -> bool {
        if !matches!(
            mouse.kind,
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right)
        ) {
            return false;
        }
        let Some(path) = self.hits.path_at(Position::new(mouse.column, mouse.row)) else {
            return false;
        };
        self.clicks.forget();
        if mouse.kind == MouseEventKind::Down(MouseButton::Right) {
            self.right_click(path, mouse.modifiers);
        } else if self.mode != Mode::Browse {
            self.browse_at(&path);
        } else {
            if path == self.browser().cwd {
                self.browser().up();
            } else {
                self.browser().navigate_to(&path);
            }
            self.preview = None;
        }
        true
    }

    /// A click on the top border or the row below it: the buttons, a step of
    /// the path, a tab or a list button. The buttons and the path sit outside
    /// the list's own rows, so they are tested against their own recorded
    /// areas. Says whether the click hit any of them.
    fn click_header(&mut self, mouse: MouseEvent) -> bool {
        let at = Position::new(mouse.column, mouse.row);
        if let Some(nav) = self.hits.nav_at(at) {
            self.navigate(nav);
            return true;
        }
        // A step of the path goes straight to that ancestor, which saves
        // pressing Left once per level. In the search modes the path is the
        // scan root, so the same click searches from there instead.
        if let Some(dir) = self.hits.crumb_at(at) {
            self.notice.clear();
            if self.mode != Mode::Browse {
                self.set_root(dir);
            } else if dir != self.browser().cwd {
                self.browser().navigate_to(&dir);
                self.preview = None;
            }
            return true;
        }
        if let Some(tab) = self.hits.tab_at(mouse.column, mouse.row) {
            self.select_tab(tab);
            return true;
        }
        if let Some(mode) = self.hits.place_button_at(mouse.column, mouse.row) {
            self.open_places(mode);
            return true;
        }
        false
    }

    /// Clicks and the wheel on the list being worked in.
    fn list_mouse(&mut self, mouse: MouseEvent) {
        let rows = self.hits.rows;
        if !rows.area.contains(Position::new(mouse.column, mouse.row)) || rows.count == 0 {
            return;
        }
        let selected = self.selected_row();
        let next = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right) => {
                match rows.row_at(mouse.column, mouse.row) {
                    Some(row) => row,
                    None => return,
                }
            }
            MouseEventKind::ScrollUp => selected.saturating_sub(WHEEL_STEP),
            MouseEventKind::ScrollDown => selected.saturating_add(WHEEL_STEP).min(rows.count - 1),
            _ => return,
        };
        self.select_row(next);
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            self.double_click(mouse);
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Right)
            && let Some(target) = self.selected_path()
        {
            self.right_click(target, mouse.modifiers);
        }
    }

    /// The row selected in the list being worked in.
    fn selected_row(&mut self) -> usize {
        if self.in_tree() {
            self.shown_tree().selected
        } else if self.mode == Mode::Browse {
            self.browser().selected
        } else {
            self.source().selected as usize
        }
    }

    fn select_row(&mut self, row: usize) {
        if self.in_tree() {
            self.shown_tree().selected = row;
            self.tree_view.keep = self.tree_view.searching();
        } else if self.mode == Mode::Browse {
            self.browser().selected = row;
        } else {
            self.source().selected = row as u32;
        }
    }

    /// A left click on a folder of browse or the tree, which a second one
    /// makes a double click that opens it. A search result is entered with
    /// Right instead, since Enter there means cd.
    fn double_click(&mut self, mouse: MouseEvent) {
        let selected = if self.in_tree() {
            self.shown_tree().selected_path()
        } else if self.mode == Mode::Browse {
            self.browser().selected_path()
        } else {
            return;
        };
        let Some(path) = selected else {
            return;
        };
        if !self.clicks.double(path, mouse.column, mouse.row) {
            return;
        }
        if self.in_tree() {
            // In a search, opening a folder would read it into the list of
            // matches, where what it holds would pass for matches; so there a
            // double click leaves the search, as Right does. Otherwise it
            // opens or closes the folder, as in a file tree side panel.
            if self.tree_view.searching() {
                self.leave_tree_search();
            } else {
                self.tree().toggle();
            }
        } else {
            self.browser().enter();
            self.preview = None;
        }
    }

    pub(super) fn right_click(&mut self, target: PathBuf, modifiers: KeyModifiers) {
        if modifiers.contains(KeyModifiers::CONTROL) {
            self.open_menu(target);
            return;
        }
        let result = open::launch(&target);
        self.report_open(&target, result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_found_only_where_the_list_drew_one() {
        let list = ListArea::new(Rect::new(2, 3, 10, 4), 5, 7);
        assert_eq!(list.row_at(2, 3), Some(5));
        assert_eq!(list.row_at(11, 4), Some(6));
        // Blank lines below the last row, and cells outside the list.
        assert_eq!(list.row_at(2, 5), None);
        assert_eq!(list.row_at(1, 3), None);
        assert_eq!(list.row_at(2, 7), None);
    }

    #[test]
    fn a_double_click_is_two_clicks_on_one_cell_in_quick_succession() {
        let mut clicks = Clicks::default();
        let path = PathBuf::from("a");
        assert!(!clicks.double(path.clone(), 1, 1));
        assert!(clicks.double(path.clone(), 1, 1));
        // A third click starts over rather than counting as another double.
        assert!(!clicks.double(path.clone(), 1, 1));
        // Another cell, or something else under the same one, is a new first.
        assert!(!clicks.double(path.clone(), 2, 1));
        assert!(!clicks.double(PathBuf::from("b"), 2, 1));
        clicks.forget();
        assert!(!clicks.double(PathBuf::from("b"), 2, 1));
    }
}
