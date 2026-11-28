//! Pinning a folder to the favorites, and naming it.

use crossterm::event::{KeyCode, KeyEvent};

use super::{Picker, mode_index};
use crate::Mode;

impl Picker {
    /// Pins or unpins the folder Ctrl-B is pressed on, and says which.
    pub(super) fn toggle_pin(&mut self) {
        let Some(path) = self.pin_target() else {
            self.notice
                .problem("Nothing selected. Switch to browse to pin this folder.".into());
            return;
        };
        match crate::favorites::path().and_then(|file| {
            let added = crate::favorites::update(&file, &path, None)?;
            crate::favorites::Index::read(&file).map(|index| (added, index))
        }) {
            Ok((added, index)) => {
                self.pinned = index;
                self.refresh_favorites_list();
                self.notice.info(format!(
                    "{}: {}",
                    if added { "Pinned" } else { "Unpinned" },
                    path.display()
                ));
            }
            Err(error) => self
                .notice
                .problem(format!("Cannot update favorites: {error}")),
        }
    }

    /// The list of favorites reads the file again next time it is shown,
    /// and straight away while it is open.
    pub(super) fn refresh_favorites_list(&mut self) {
        self.sources[mode_index(Mode::Favorites)] = None;
        if self.places == Some(Mode::Favorites) {
            self.source_for(Mode::Favorites);
        }
    }

    /// Opens the name prompt on the folder Ctrl-N is pressed on, with the
    /// name it has, so a name can be changed as well as given.
    pub(super) fn start_naming(&mut self) {
        match self.pin_target() {
            None => self
                .notice
                .problem("Nothing selected. Switch to browse to name this folder.".into()),
            Some(path) => {
                let current = crate::favorites::path()
                    .and_then(|file| crate::favorites::read(&file))
                    .ok()
                    .and_then(|all| {
                        all.into_iter()
                            .find(|f| f.path == path)
                            .and_then(|f| f.name)
                    })
                    .unwrap_or_default();
                self.naming = Some((path, current));
            }
        }
    }

    /// The name prompt: letters type, Backspace deletes, Enter saves and
    /// Esc leaves the favorite as it was. An empty name saved takes the
    /// name away; the folder stays pinned, and is pinned if it was not.
    pub(super) fn handle_naming_key(&mut self, key: KeyEvent) {
        let Some((_, text)) = &mut self.naming else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.naming = None,
            KeyCode::Enter => {
                let (path, text) = self.naming.take().expect("open");
                let name = text.trim();
                let result = crate::favorites::path().and_then(|file| {
                    let outcome = if name.is_empty() {
                        crate::favorites::set_name(&file, &path, None)
                    } else {
                        crate::favorites::set_name(&file, &path, Some(name))
                    };
                    outcome.and_then(|()| crate::favorites::Index::read(&file))
                });
                match result {
                    Ok(index) => {
                        self.pinned = index;
                        self.sources[mode_index(Mode::Favorites)] = None;
                        self.notice.flash(if name.is_empty() {
                            format!("Name removed: {}", path.display())
                        } else {
                            format!("{} is now :{name}", path.display())
                        });
                    }
                    Err(error) => self
                        .notice
                        .problem(format!("Cannot name the favorite: {error}")),
                }
            }
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(c) if crate::keys::is_typed_text(&key) && !c.is_whitespace() => {
                text.push(c);
            }
            _ => {}
        }
    }
}
