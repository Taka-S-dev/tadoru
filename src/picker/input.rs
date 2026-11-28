//! Keys, other than those of the panels that float over the screen.

use std::sync::atomic::Ordering;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Action, Nav, Picker, mode_index};
use crate::{Mode, open};

/// How long after Backspace deleted something a press on the empty filter
/// is still taken as clearing rather than as going up. Time alone decides:
/// letting go of the key does not end it, since a finger that lifts for a
/// moment and presses again is exactly the press too many this is for.
pub(super) const ERASE_PAUSE: Duration = Duration::from_millis(1500);

impl Picker {
    /// Whether a button press should be discarded as belonging to the screen
    /// that was on show a moment ago.
    /// Backspace deleted a letter: for a while, a press on the empty filter
    /// clears rather than climbs.
    pub(super) fn note_erase(&mut self) {
        self.last_erase = Some(std::time::Instant::now());
    }

    /// Whether Backspace on an empty filter goes up. It does, unless Backspace
    /// deleted something within ERASE_PAUSE: then it is a press too many
    /// while clearing, and moving would take the reader somewhere they never
    /// meant to go. A swallowed press keeps the pause going, so holding the
    /// key past the empty filter stays put for as long as it is held.
    pub(super) fn backspace_goes_up(&mut self) -> bool {
        let now = std::time::Instant::now();
        if self
            .last_erase
            .is_some_and(|at| now.duration_since(at) <= ERASE_PAUSE)
        {
            self.last_erase = Some(now);
            return false;
        }
        true
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Action {
        self.last_click = None;
        // A filter cleared with Esc was meant to be cleared, so Backspace
        // right after it goes up without the pause.
        if key.code == KeyCode::Esc {
            self.last_erase = None;
        }
        if self.naming.is_some() {
            self.handle_naming_key(key);
            return Action::Continue;
        }
        if let Some(menu) = &mut self.menu {
            let decision = menu.handle(key);
            // Ctrl-X in the menu sets what follows for the rest of the run.
            self.after_action = menu.after;
            return match decision {
                crate::action_menu::Decision::Stay => Action::Continue,
                crate::action_menu::Decision::Close => {
                    self.menu = None;
                    Action::Continue
                }
                crate::action_menu::Decision::Run(action) => {
                    let target = menu.target.clone();
                    self.menu = None;
                    Action::Execute(Box::new((*action, target)))
                }
            };
        }
        if let Some(keys) = &mut self.keys {
            return match keys.handle(key) {
                crate::key_menu::Decision::Stay => Action::Continue,
                crate::key_menu::Decision::Close => {
                    self.keys = None;
                    Action::Continue
                }
                crate::key_menu::Decision::Run(command) => {
                    self.keys = None;
                    match command {
                        crate::key_menu::Command::Go(mode) => {
                            self.switch_to(mode);
                            Action::Continue
                        }
                        crate::key_menu::Command::ToggleTree => {
                            self.toggle_tree();
                            Action::Continue
                        }
                        // Pressed for the reader, so a row and its shortcut
                        // can never come to do different things.
                        crate::key_menu::Command::Press(code, modifiers) => {
                            self.handle_key(KeyEvent::new(code, modifiers))
                        }
                    }
                }
            };
        }
        self.notice.clear();
        if self.places.is_some() {
            return self.handle_places_key(key);
        }
        // Some terminals send Ctrl-Space as a bare NUL.
        if key.code == KeyCode::Null
            || (key.code == KeyCode::Char(' ') && key.modifiers == KeyModifiers::CONTROL)
        {
            self.keys = Some(crate::key_menu::KeyMenu::new(self.mode, self.in_tree()));
            return Action::Continue;
        }
        // Ctrl does the same as Alt here. Terminals that use Alt with the
        // arrows to move between panes never pass those keys on, and a history
        // that only answers to them cannot be reached there at all.
        if key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Left | KeyCode::Right)
        {
            self.navigate(if key.code == KeyCode::Right {
                Nav::Forward
            } else {
                Nav::Back
            });
            return Action::Continue;
        }
        // Ctrl-T goes back too, as it does after a tag jump in Vim. AltGr
        // arrives as Ctrl+Alt on Windows and types a character, so Alt rules
        // it out.
        if key.code == KeyCode::Char('t') && key.modifiers == KeyModifiers::CONTROL {
            self.navigate(Nav::Back);
            return Action::Continue;
        }
        // Straight to a search by its letter; favorites are the starred ones.
        // Shift-Tab only steps forward, so by that key alone favorites is
        // three presses from dirs and four from browse. Ctrl with a letter
        // rather than Alt with a digit, which a terminal may keep for
        // switching its own tabs.
        // AltGr arrives as Ctrl+Alt on Windows and types a character.
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT)
            && let KeyCode::Char(letter) = key.code
            && let Some(mode) = match letter.to_ascii_lowercase() {
                'd' => Some(Mode::Dirs),
                'f' => Some(Mode::Files),
                'r' => Some(Mode::Recent),
                's' => Some(Mode::Favorites),
                _ => None,
            }
        {
            self.switch_to(mode);
            return Action::Continue;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, ctrl) {
            (KeyCode::Char('p'), true) => {
                let target = self.selected_path().unwrap_or_else(|| self.root.clone());
                self.menu = Some(crate::action_menu::Menu::new(target).then(self.after_action));
                return Action::Continue;
            }
            (KeyCode::Char('n'), true) => {
                self.start_naming();
                return Action::Continue;
            }
            (KeyCode::Char('b'), true) => {
                self.toggle_pin();
                return Action::Continue;
            }
            (KeyCode::F(5), _) => {
                self.reload_pinned();
                self.preview = None;
                if self.in_tree() {
                    self.tree().refresh();
                } else if self.mode == Mode::Browse {
                    self.browser().refresh();
                } else {
                    self.sources[mode_index(self.mode)] = None;
                    self.source();
                }
                return Action::Continue;
            }
            (KeyCode::Esc, _) => {
                let has_filter = if self.in_tree() {
                    !self.tree_query.is_empty()
                } else if self.mode == Mode::Browse {
                    !self.browser().filter.is_empty()
                } else {
                    !self.query.is_empty()
                };
                if has_filter {
                    self.set_query("");
                    return Action::Continue;
                }
                return Action::Cancel;
            }
            (KeyCode::Char('c'), true) => return Action::Cancel,
            (KeyCode::Enter, _) => return Action::Accept,
            (KeyCode::Tab, _) => {
                self.toggle_browse();
                return Action::Continue;
            }
            (KeyCode::BackTab, _) => {
                self.next_search_mode();
                return Action::Continue;
            }
            // Hand the selection to the desktop and stay open. O opens, as o
            // does in the action menu and in yazi; E shows it in Explorer.
            (KeyCode::Char('o'), true) => {
                if let Some(path) = self.selected_path() {
                    self.report_open(&path, open::launch(&path));
                }
                return Action::Continue;
            }
            (KeyCode::Char('e'), true) => {
                if let Some(path) = self.selected_path() {
                    self.report_open(&path, open::reveal(&path));
                }
                return Action::Continue;
            }
            _ => {}
        }
        if self.mode == Mode::Browse {
            return self.handle_browse_key(key);
        }
        match (key.code, ctrl) {
            (KeyCode::Up, _) | (KeyCode::Char('k'), true) => {
                let s = self.source();
                s.selected = s.selected.saturating_sub(1);
                Action::Continue
            }
            (KeyCode::Down, _) | (KeyCode::Char('j'), true) => {
                let s = self.source();
                s.selected = s.selected.saturating_add(1);
                Action::Continue
            }
            // Backspace deletes, and on an empty filter widens the search
            // as Left does, unless it has just been clearing: see
            // backspace_goes_up.
            (KeyCode::Backspace, _) => {
                if !self.query.is_empty() {
                    let mut q = self.query.clone();
                    q.pop();
                    self.set_query(&q);
                    self.note_erase();
                } else if self.backspace_goes_up() {
                    self.navigate(Nav::Up);
                }
                Action::Continue
            }
            (KeyCode::Char('u'), true) => {
                self.set_query("");
                Action::Continue
            }
            // Offered only while a list is short, and announced there rather
            // than in the key hints, which stay the same all session.
            (KeyCode::Char('a'), true) => {
                if self.source().truncated.load(Ordering::Acquire) {
                    self.unlimited = true;
                    let idx = mode_index(self.mode);
                    if let Some(stale) = self.sources[idx].take() {
                        stale.retire();
                    }
                    self.source();
                    self.notice
                        .info("Collecting the rest of this folder".into());
                }
                Action::Continue
            }
            // The same key that climbs a level in browse. Here the level is
            // the root the scan started from, so the search widens by one.
            // Ctrl-H is Left, as Ctrl-J, Ctrl-K and Ctrl-L are the other
            // arrows, on every screen.
            (KeyCode::Left, _) | (KeyCode::Char('h'), true) => {
                self.navigate(Nav::Up);
                Action::Continue
            }
            // The same key that goes down a level in browse, and the same move
            // as a click on the preview. Enter would cd there and quit.
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) => {
                match self.selected_path() {
                    // Favorites keeps folders that have been deleted, so they
                    // can be unpinned, and browse has nowhere to open for one.
                    Some(path) if !path.exists() => {
                        self.notice
                            .problem(format!("Not there any more: {}", path.display()));
                    }
                    Some(path) => self.go_into(&path),
                    None => {}
                }
                Action::Continue
            }
            (KeyCode::Char(c), false) if crate::keys::is_typed_text(&key) => {
                let mut q = self.query.clone();
                q.push(c);
                self.set_query(&q);
                Action::Continue
            }
            _ => Action::Continue,
        }
    }

    pub(super) fn handle_browse_key(&mut self, key: KeyEvent) -> Action {
        if self.tree_view {
            return self.handle_tree_key(key);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Backspace deletes, and on an empty filter goes up as in yazi,
        // unless it has just been clearing: see backspace_goes_up.
        if key.code == KeyCode::Backspace {
            let b = self.browser();
            if !b.filter.is_empty() {
                let mut f = b.filter.clone();
                f.pop();
                b.set_filter(&f);
                self.note_erase();
            } else if self.backspace_goes_up() {
                self.browser().up();
            }
            return Action::Continue;
        }
        let b = self.browser();
        match (key.code, ctrl) {
            (KeyCode::Left, _) | (KeyCode::Char('h'), true) => b.up(),
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) => b.enter(),
            (KeyCode::Up, _) | (KeyCode::Char('k'), true) => b.move_selection(-1),
            (KeyCode::Down, _) | (KeyCode::Char('j'), true) => b.move_selection(1),
            (KeyCode::PageUp, _) => b.move_selection(-10),
            (KeyCode::PageDown, _) => b.move_selection(10),
            (KeyCode::Char('u'), true) => b.set_filter(""),
            (KeyCode::Char(c), false) if crate::keys::is_typed_text(&key) => {
                let mut f = b.filter.clone();
                f.push(c);
                b.set_filter(&f);
            }
            _ => {}
        }
        Action::Continue
    }
}
