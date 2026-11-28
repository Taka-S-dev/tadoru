//! Clicks and the wheel.

use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use super::Picker;
use super::header::{place_buttons, tab_offsets};
use crate::{Mode, open};

/// How long clicks are swallowed after the screen is replaced wholesale.
///
/// Opening or closing the action menu puts different things under the pointer,
/// so a second click from a quick double tap would land on whatever moved into
/// that spot. Roughly a double-click interval is enough to catch those without
/// the screen feeling unresponsive.
pub(super) const CLICK_GUARD: Duration = Duration::from_millis(300);

impl Picker {
    pub(super) fn handle_mouse(&mut self, mouse: MouseEvent) {
        if !self.config.mouse || self.menu.is_some() || self.keys.is_some() {
            return;
        }
        // A press arriving just after the screen was replaced is almost always
        // the tail of a double tap aimed at what used to be there. Wheel and
        // release events are harmless, so only presses are dropped.
        if matches!(mouse.kind, MouseEventKind::Down(_)) && self.clicks_blocked() {
            return;
        }
        let position = (mouse.column, mouse.row).into();
        // With a list of places open, a click on a row selects it, the wheel
        // moves through it, and a click anywhere else closes it.
        if let Some(mode) = self.places {
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some(wanted) = self.place_button_at(mouse.column, mouse.row)
            {
                self.open_places(wanted);
                return;
            }
            let (rows, first, count) = self.mouse_places;
            let next = match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) if rows.contains(position) => {
                    let row = first + (mouse.row - rows.y) as usize;
                    if row >= count {
                        return;
                    }
                    self.source_for(mode).selected = row as u32;
                    // A double click goes to the place, as Right does and as
                    // a double click goes into a folder in browse. Enter,
                    // which would quit, stays on the keyboard as it does in
                    // every list.
                    if let Some(path) = self.selected_path() {
                        let now = std::time::Instant::now();
                        let double =
                            self.last_click
                                .take()
                                .is_some_and(|(previous, x, y, time)| {
                                    previous == path
                                        && x == mouse.column
                                        && y == mouse.row
                                        && now.duration_since(time) <= Duration::from_millis(500)
                                });
                        if double {
                            self.handle_places_key(KeyEvent::new(
                                KeyCode::Right,
                                KeyModifiers::NONE,
                            ));
                        } else {
                            self.last_click = Some((path, mouse.column, mouse.row, now));
                        }
                    }
                    return;
                }
                MouseEventKind::Down(_) => {
                    self.places = None;
                    return;
                }
                MouseEventKind::ScrollUp => {
                    self.source_for(mode).selected.saturating_sub(3) as usize
                }
                MouseEventKind::ScrollDown => (self.source_for(mode).selected.saturating_add(3)
                    as usize)
                    .min(count.saturating_sub(1)),
                _ => return,
            };
            self.source_for(mode).selected = next as u32;
            return;
        }
        if !matches!(
            mouse.kind,
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
        ) {
            self.last_click = None;
        }
        if matches!(
            mouse.kind,
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right)
        ) && let Some((_, path)) = self
            .mouse_paths
            .iter()
            .find(|(area, _)| area.contains(position))
        {
            self.last_click = None;
            let path = path.clone();
            if mouse.kind == MouseEventKind::Down(MouseButton::Right) {
                self.right_click(path, mouse.modifiers);
                return;
            }
            if self.mode != Mode::Browse {
                self.browse_at(&path);
                return;
            }
            if path == self.browser().cwd {
                self.browser().up();
            } else {
                self.browser().navigate_to(&path);
            }
            self.preview = None;
            return;
        }
        // The buttons and the path sit on the top border, which is outside the
        // header row, so they are tested against their own recorded areas.
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some((_, nav)) = self
                .mouse_nav
                .iter()
                .find(|(area, _)| area.contains(position))
            {
                self.navigate(*nav);
                return;
            }
            // A step of the path goes straight to that ancestor, which saves
            // pressing Left once per level. In the search modes the path is
            // the scan root, so the same click searches from there instead.
            if let Some((_, dir)) = self
                .mouse_crumbs
                .iter()
                .find(|(area, _)| area.contains(position))
            {
                let dir = dir.clone();
                self.clear_notice();
                if self.mode != Mode::Browse {
                    self.set_root(dir);
                    return;
                }
                if dir != self.browser().cwd {
                    self.browser().navigate_to(&dir);
                    self.preview = None;
                }
                return;
            }
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && self.mouse_header.contains(position)
        {
            let first = self.mouse_modes_x;
            for (tab, start, end) in tab_offsets() {
                if mouse.column >= first + start && mouse.column < first + end {
                    self.select_tab(tab);
                    return;
                }
            }
            if let Some(mode) = self.place_button_at(mouse.column, mouse.row) {
                self.open_places(mode);
                return;
            }
        }
        let (area, first, count) = self.mouse_rows;
        if !area.contains(position) || count == 0 {
            return;
        }
        let selected = if self.in_tree() {
            self.shown_tree().selected
        } else if self.mode == Mode::Browse {
            self.browser().selected
        } else {
            self.source().selected as usize
        };
        let next = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right) => {
                let row = first + (mouse.row - area.y) as usize;
                if row >= count {
                    return;
                }
                row
            }
            MouseEventKind::ScrollUp => selected.saturating_sub(3),
            MouseEventKind::ScrollDown => selected.saturating_add(3).min(count - 1),
            _ => return,
        };
        if self.in_tree() {
            self.shown_tree().selected = next;
            self.found_keep = self.found.is_some();
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some(path) = self.shown_tree().selected_path()
            {
                // A double click opens or closes the folder, as in a file
                // tree side panel.
                let now = std::time::Instant::now();
                let double = self
                    .last_click
                    .take()
                    .is_some_and(|(previous, x, y, time)| {
                        previous == path
                            && x == mouse.column
                            && y == mouse.row
                            && now.duration_since(time) <= Duration::from_millis(500)
                    });
                // In a search, opening a folder would read it into the list
                // of matches, where what it holds would pass for matches; so
                // there a double click leaves the search, as Right does.
                if double && self.found.is_some() {
                    self.leave_tree_search();
                } else if double {
                    self.tree().toggle();
                } else {
                    self.last_click = Some((path, mouse.column, mouse.row, now));
                }
            }
        } else if self.mode == Mode::Browse {
            self.browser().selected = next;
            if mouse.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some(path) = self.browser().selected_path()
            {
                let now = std::time::Instant::now();
                let double = self
                    .last_click
                    .take()
                    .is_some_and(|(previous, x, y, time)| {
                        previous == path
                            && x == mouse.column
                            && y == mouse.row
                            && now.duration_since(time) <= Duration::from_millis(500)
                    });
                if double {
                    self.browser().enter();
                    self.preview = None;
                } else {
                    self.last_click = Some((path, mouse.column, mouse.row, now));
                }
            }
        } else {
            self.source().selected = next as u32;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Right)
            && let Some(target) = self.selected_path()
        {
            self.right_click(target, mouse.modifiers);
        }
    }

    pub(super) fn right_click(&mut self, target: PathBuf, modifiers: KeyModifiers) {
        if modifiers.contains(KeyModifiers::CONTROL) {
            self.menu = Some(crate::action_menu::Menu::new(target).then(self.after_action));
            return;
        }
        let result = open::launch(&target);
        self.report_open(&target, result);
    }

    /// Starts ignoring clicks, because what is under the pointer has just been
    /// replaced and the next one is most likely a leftover from the old screen.
    pub(super) fn block_clicks(&mut self) {
        self.clicks_blocked_until = Some(std::time::Instant::now() + CLICK_GUARD);
        self.last_click = None;
    }

    /// The list whose button on the top border is at that cell, if any.
    pub(super) fn place_button_at(&self, column: u16, row: u16) -> Option<Mode> {
        if !self.mouse_header.contains((column, row).into()) {
            return None;
        }
        let first = self.mouse_modes_x;
        place_buttons(self.mouse_header.width)
            .into_iter()
            .find(|&(_, start, end)| column >= first + start && column < first + end)
            .map(|(mode, ..)| mode)
    }

    pub(super) fn clicks_blocked(&mut self) -> bool {
        match self.clicks_blocked_until {
            Some(until) if std::time::Instant::now() < until => true,
            Some(_) => {
                self.clicks_blocked_until = None;
                false
            }
            None => false,
        }
    }
}
