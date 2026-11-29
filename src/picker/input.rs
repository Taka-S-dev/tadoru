//! Keys: which part of the picker takes a key, and what each screen does with it.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Nav, Outcome, Picker, mode_index};
use crate::Mode;
use crate::action_menu::Decision as MenuDecision;
use crate::key_menu::{Command, Decision as KeysDecision};

/// How long after Backspace deleted something a press on the empty filter
/// is still taken as clearing rather than as going up. Time alone decides:
/// letting go of the key does not end it, since a finger that lifts for a
/// moment and presses again is exactly the press too many this is for.
pub(super) const ERASE_PAUSE: Duration = Duration::from_millis(1500);

/// Said for Right on a file, which has no level below it to go down to.
pub(super) const NOT_A_FOLDER: &str = "Not a folder";

/// Rows that PageUp and PageDown move.
pub(super) const PAGE: isize = 10;

/// Whether the key is Ctrl with a letter, AltGr aside: AltGr arrives as
/// Ctrl+Alt on Windows and types a character.
fn ctrl_letter(key: &KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(letter)
            if key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT) =>
        {
            Some(letter.to_ascii_lowercase())
        }
        _ => None,
    }
}

/// Whether the key opens the panel of keys: Ctrl-Space, which some terminals
/// send as a bare NUL, or F1, for where an input method takes Ctrl-Space to
/// switch languages and it never arrives.
fn opens_keys(key: &KeyEvent) -> bool {
    key.code == KeyCode::Null
        || key.code == KeyCode::F(1)
        || (key.code == KeyCode::Char(' ') && key.modifiers == KeyModifiers::CONTROL)
}

/// The step through the history a key asks for: Ctrl or Alt with an arrow,
/// or Ctrl-T for back.
///
/// Ctrl does the same as Alt. Terminals that use Alt with the arrows to move
/// between panes never pass those keys on, and a history that only answers
/// to them cannot be reached there at all. Ctrl-T goes back as it does after
/// a tag jump in Vim; Alt rules out AltGr, which arrives as Ctrl+Alt on
/// Windows.
pub(super) fn history_step(key: &KeyEvent) -> Option<Nav> {
    if key
        .modifiers
        .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
    {
        match key.code {
            KeyCode::Left => return Some(Nav::Back),
            KeyCode::Right => return Some(Nav::Forward),
            _ => {}
        }
    }
    (key.code == KeyCode::Char('t') && key.modifiers == KeyModifiers::CONTROL).then_some(Nav::Back)
}

impl Picker {
    /// Backspace deleted a letter: for a while, a press on the empty filter
    /// clears rather than climbs.
    pub(super) fn note_erase(&mut self) {
        self.last_erase = Some(Instant::now());
    }

    /// Whether Backspace on an empty filter goes up. It does, unless Backspace
    /// deleted something within ERASE_PAUSE: then it is a press too many
    /// while clearing, and moving would take the reader somewhere they never
    /// meant to go. A swallowed press keeps the pause going, so holding the
    /// key past the empty filter stays put for as long as it is held.
    pub(super) fn backspace_goes_up(&mut self) -> bool {
        let now = Instant::now();
        if self
            .last_erase
            .is_some_and(|at| now.duration_since(at) <= ERASE_PAUSE)
        {
            self.last_erase = Some(now);
            return false;
        }
        true
    }

    /// Backspace on the empty filter of browse, held back by the pause:
    /// nothing moves, and the reader is told why and what does go up.
    pub(super) fn swallowed_backspace(&mut self) {
        self.notice.nudge("Filter is empty · Left goes up");
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Outcome {
        self.clicks.forget();
        // A filter cleared with Esc was meant to be cleared, so Backspace
        // right after it goes up without the pause.
        if key.code == KeyCode::Esc {
            self.last_erase = None;
        }
        if let Some(outcome) = self.handle_panel_key(key) {
            return outcome;
        }
        self.notice.clear();
        if self.places.is_some() {
            return self.handle_places_key(key);
        }
        if let Some(outcome) = self.handle_shared_key(key) {
            return outcome;
        }
        if self.mode == Mode::Browse {
            self.handle_browse_key(key)
        } else {
            self.handle_search_key(key)
        }
    }

    /// Keys for whichever panel is open over the screen: the name prompt, the
    /// action menu or the panel of keys. None when no panel is open.
    fn handle_panel_key(&mut self, key: KeyEvent) -> Option<Outcome> {
        if self.naming.is_some() {
            self.handle_naming_key(key);
            return Some(Outcome::Continue);
        }
        if let Some(menu) = &mut self.menu {
            let decision = menu.handle(key);
            // Ctrl-X in the menu sets what follows for the rest of the run.
            self.after_action = menu.after;
            return Some(match decision {
                MenuDecision::Stay => Outcome::Continue,
                MenuDecision::Close => {
                    self.menu = None;
                    Outcome::Continue
                }
                MenuDecision::Run(action) => {
                    let target = menu.target.clone();
                    self.menu = None;
                    Outcome::Execute(Box::new((*action, target)))
                }
            });
        }
        let keys = self.keys.as_mut()?;
        Some(match keys.handle(key) {
            KeysDecision::Stay => Outcome::Continue,
            KeysDecision::Close => {
                self.keys = None;
                Outcome::Continue
            }
            KeysDecision::Run(command) => {
                self.keys = None;
                match command {
                    // Another screen, so a list of places open over this one
                    // closes, as it does for the shortcuts these rows name.
                    Command::Go(mode) => {
                        self.places = None;
                        self.switch_to(mode);
                        Outcome::Continue
                    }
                    Command::ToggleTree => {
                        self.places = None;
                        self.toggle_tree();
                        Outcome::Continue
                    }
                    // Pressed for the reader, so a row and its shortcut can
                    // never come to do different things.
                    Command::Press(code, modifiers) => {
                        self.handle_key(KeyEvent::new(code, modifiers))
                    }
                }
            }
        })
    }

    /// Keys that do the same on every screen. None for a key they leave to
    /// the screen.
    pub(super) fn handle_shared_key(&mut self, key: KeyEvent) -> Option<Outcome> {
        if opens_keys(&key) {
            self.keys = Some(crate::key_menu::KeyMenu::new(self.mode, self.in_tree()));
            return Some(Outcome::Continue);
        }
        if let Some(nav) = history_step(&key) {
            self.navigate(nav);
            return Some(Outcome::Continue);
        }
        // Straight to a search by its letter; favorites are the starred ones.
        // Shift-Tab only steps forward, so by that key alone favorites is
        // three presses from dirs and four from browse. Ctrl with a letter
        // rather than Alt with a digit, which a terminal may keep for
        // switching its own tabs.
        if let Some(mode) = ctrl_letter(&key).and_then(|letter| match letter {
            'd' => Some(Mode::Dirs),
            'f' => Some(Mode::Files),
            'r' => Some(Mode::Recent),
            's' => Some(Mode::Favorites),
            _ => None,
        }) {
            self.switch_to(mode);
            return Some(Outcome::Continue);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, ctrl) {
            (KeyCode::Char('p'), true) => {
                let target = self.selected_path().unwrap_or_else(|| self.root.clone());
                self.open_menu(target);
            }
            (KeyCode::Char('n'), true) => self.start_naming(),
            (KeyCode::Char('b'), true) => self.toggle_pin(),
            (KeyCode::Char('g'), true) => self.jump_to_repository(),
            (KeyCode::F(5), _) => self.refresh(),
            (KeyCode::Esc, _) => {
                let has_filter = if self.in_tree() {
                    !self.tree_view.query.is_empty()
                } else if self.mode == Mode::Browse {
                    !self.browser().filter.is_empty()
                } else {
                    !self.query.is_empty()
                };
                if !has_filter {
                    return Some(Outcome::Cancel);
                }
                self.set_query("");
            }
            (KeyCode::Char('c'), true) => return Some(Outcome::Cancel),
            (KeyCode::Enter, _) => return Some(Outcome::Accept),
            (KeyCode::Tab, _) => self.toggle_browse(),
            (KeyCode::BackTab, _) => self.next_search_mode(),
            // Hand the selection to the desktop and stay open. O opens, as o
            // does in the action menu and in yazi; E shows it in Explorer.
            (KeyCode::Char('o'), true) => self.hand_over(false),
            (KeyCode::Char('e'), true) => self.hand_over(true),
            _ => return None,
        }
        Some(Outcome::Continue)
    }

    /// F5: reads again what the screen shows.
    fn refresh(&mut self) {
        self.reload_pinned();
        self.preview.clear();
        if self.in_tree() {
            self.tree().refresh();
        } else if self.mode == Mode::Browse {
            self.browser().refresh();
        } else {
            self.sources[mode_index(self.mode)] = None;
            self.source();
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> Outcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, ctrl) {
            (KeyCode::Up, _) | (KeyCode::Char('k'), true) => self.source().move_selection(-1),
            (KeyCode::Down, _) | (KeyCode::Char('j'), true) => self.source().move_selection(1),
            (KeyCode::PageUp, _) => self.source().move_selection(-PAGE),
            (KeyCode::PageDown, _) => self.source().move_selection(PAGE),
            // Backspace deletes, and on an empty filter widens the search
            // as Left does, unless it has just been clearing: see
            // backspace_goes_up.
            (KeyCode::Backspace, _) => {
                if !self.query.is_empty() {
                    let mut query = self.query.clone();
                    query.pop();
                    self.set_query(&query);
                    self.note_erase();
                } else if self.backspace_goes_up() {
                    self.navigate(Nav::Up);
                }
            }
            (KeyCode::Char('u'), true) => self.set_query(""),
            // Offered only while a list is short, and announced there rather
            // than in the key hints, which stay the same all session.
            (KeyCode::Char('a'), true) => {
                if self.source().truncated() {
                    self.unlimited = true;
                    if let Some(stale) = self.sources[mode_index(self.mode)].take() {
                        stale.retire();
                    }
                    self.source();
                    self.notice
                        .info("Collecting the rest of this folder".into());
                }
            }
            // The same key that climbs a level in browse. Here the level is
            // the root the scan started from, so the search widens by one.
            // Ctrl-H is Left, as Ctrl-J, Ctrl-K and Ctrl-L are the other
            // arrows, on every screen.
            (KeyCode::Left, _) | (KeyCode::Char('h'), true) => self.navigate(Nav::Up),
            // The same key that goes down a level in browse, and the same move
            // as a click on the preview. Enter would cd there and quit.
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) => {
                if let Some(path) = self.selected_existing() {
                    self.browse_at(&path);
                }
            }
            (KeyCode::Char(c), false) if crate::keys::is_typed_text(&key) => {
                let mut query = self.query.clone();
                query.push(c);
                self.set_query(&query);
            }
            _ => {}
        }
        Outcome::Continue
    }

    fn handle_browse_key(&mut self, key: KeyEvent) -> Outcome {
        if self.tree_view.shown {
            return self.handle_tree_key(key);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Backspace deletes, and on an empty filter goes up as in yazi,
        // unless it has just been clearing: see backspace_goes_up.
        if key.code == KeyCode::Backspace {
            let b = self.browser();
            if !b.filter.is_empty() {
                let mut filter = b.filter.clone();
                filter.pop();
                b.set_filter(&filter);
                self.note_erase();
            } else if self.backspace_goes_up() {
                self.browser().up();
            } else {
                self.swallowed_backspace();
            }
            return Outcome::Continue;
        }
        let b = self.browser();
        match (key.code, ctrl) {
            (KeyCode::Left, _) | (KeyCode::Char('h'), true) => b.up(),
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) => {
                if b.selected_item().is_some_and(|item| !item.is_dir) {
                    self.notice.nudge(NOT_A_FOLDER);
                } else {
                    b.enter();
                }
            }
            (KeyCode::Up, _) | (KeyCode::Char('k'), true) => b.move_selection(-1),
            (KeyCode::Down, _) | (KeyCode::Char('j'), true) => b.move_selection(1),
            (KeyCode::PageUp, _) => b.move_selection(-PAGE),
            (KeyCode::PageDown, _) => b.move_selection(PAGE),
            (KeyCode::Char('u'), true) => b.set_filter(""),
            (KeyCode::Char(c), false) if crate::keys::is_typed_text(&key) => {
                let mut filter = b.filter.clone();
                filter.push(c);
                b.set_filter(&filter);
            }
            _ => {}
        }
        Outcome::Continue
    }
}
