//! The lists of recent places and favorites, floating over the screen.

use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Span;
use ratatui::widgets::{List, ListItem, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use super::input::{PAGE, history_step};
use super::mouse::ListArea;
use super::notice::Tone;
use super::render::{RowMarks, draw_info, draw_prompt};
use super::source::match_positions;
use super::{Outcome, Picker, mode_index};
use crate::ui::list::{highlight_line, scroll_window};
use crate::ui::text::{fit, keep_the_end};
use crate::ui::theme;
use crate::{Mode, icons};

impl Picker {
    /// Opens the list of recent places or favorites over the screen, or
    /// closes it when it is the one open. Favorites are read again each
    /// time, since another shell may have pinned something meanwhile.
    pub(super) fn open_places(&mut self, mode: Mode) {
        if self.places == Some(mode) {
            self.places = None;
            return;
        }
        self.places_query.clear();
        self.restart_places(mode);
        self.places = Some(mode);
    }

    pub(super) fn restart_places(&mut self, mode: Mode) {
        if mode == Mode::Favorites {
            self.reload_pinned();
        }
        if let Some(stale) = self.sources[mode_index(mode)].take() {
            stale.retire();
        }
        self.source_for(mode);
    }

    pub(super) fn set_places_query(&mut self, query: &str) {
        let Some(mode) = self.places else {
            return;
        };
        let append = query.starts_with(&self.places_query);
        self.places_query = query.to_string();
        self.source_for(mode).set_query(query, append);
    }

    /// A place chosen from the list, to go on from: a search starts from it,
    /// and browse shows it in its folder, selected, as Tab shows a search
    /// result, rather than stepping inside where the highlight would be on
    /// a first row nobody chose.
    pub(super) fn go_to_place(&mut self, path: &Path) {
        self.places = None;
        if self.mode == Mode::Browse {
            self.browser().reveal(path);
            if self.tree_view.shown {
                self.tree().reveal(path);
            }
            return;
        }
        let search = self.mode;
        self.browse_at(path);
        // A share cannot be searched, so the search is not resumed there;
        // browse of it is what there is.
        if let Err(reason) = crate::scan::scan_allowed(path) {
            self.notice.info(format!("Opened in browse: {reason}"));
            return;
        }
        self.switch_to(search);
        self.set_query("");
    }

    /// Keys while a list of places is open. It takes the keys a search
    /// takes, and Enter, Right and the actions work on the place selected.
    /// The keys every screen shares that the list has no use of its own for
    /// go on to the screen, rather than being dropped while the list is up.
    pub(super) fn handle_places_key(&mut self, key: KeyEvent) -> Outcome {
        let Some(mode) = self.places else {
            return Outcome::Continue;
        };
        // The history and Ctrl-G move the screen under the list, so the list
        // gets out of the way to show where that is. A step with nowhere to
        // go says so and leaves the list as it was.
        let to_repository =
            key.code == KeyCode::Char('g') && key.modifiers.contains(KeyModifiers::CONTROL);
        if history_step(&key).is_some() || to_repository {
            let open = self.places.take();
            let outcome = self.handle_key(key);
            if self.notice.tone() == Some(Tone::Problem) {
                self.places = open;
            }
            return outcome;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, ctrl) {
            (KeyCode::Esc, _) => {
                if self.places_query.is_empty() {
                    self.places = None;
                } else {
                    self.set_places_query("");
                }
            }
            (KeyCode::Char('c'), true) => return Outcome::Cancel,
            // The key that opened the list closes it; the other one swaps.
            (KeyCode::Char('r'), true) => self.open_places(Mode::Recent),
            (KeyCode::Char('s'), true) => self.open_places(Mode::Favorites),
            (KeyCode::Char('d' | 'f'), true) | (KeyCode::Tab, _) | (KeyCode::BackTab, _) => {
                self.places = None;
                return self.handle_key(key);
            }
            (KeyCode::Enter, _) => return Outcome::Accept,
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) => {
                if let Some(path) = self.selected_existing() {
                    self.go_to_place(&path);
                }
            }
            (KeyCode::Up, _) | (KeyCode::Char('k'), true) => {
                self.source_for(mode).move_selection(-1)
            }
            (KeyCode::Down, _) | (KeyCode::Char('j'), true) => {
                self.source_for(mode).move_selection(1)
            }
            (KeyCode::PageUp, _) => self.source_for(mode).move_selection(-PAGE),
            (KeyCode::PageDown, _) => self.source_for(mode).move_selection(PAGE),
            (KeyCode::Backspace, _) | (KeyCode::Char('h'), true) => {
                let mut query = self.places_query.clone();
                query.pop();
                self.set_places_query(&query);
            }
            (KeyCode::Char('u'), true) => self.set_places_query(""),
            (KeyCode::F(5), _) => self.restart_places(mode),
            (KeyCode::Char('b'), true) => self.toggle_pin(),
            (KeyCode::Char('n'), true) => self.start_naming(),
            (KeyCode::Char('p'), true) => {
                if let Some(target) = self.selected_path() {
                    self.open_menu(target);
                }
            }
            (KeyCode::Char('o'), true) => self.hand_over(false),
            (KeyCode::Char('e'), true) => self.hand_over(true),
            (KeyCode::Char(c), false) if crate::keys::is_typed_text(&key) => {
                let mut query = self.places_query.clone();
                query.push(c);
                self.set_places_query(&query);
            }
            // Any other key goes to the keys every screen shares, with the
            // list left open: the list of keys opens over it, and a key added
            // there later works here without being listed again.
            _ => return self.handle_shared_key(key).unwrap_or(Outcome::Continue),
        }
        Outcome::Continue
    }

    /// The list of recent places or favorites, in the middle of the screen
    /// with the screen under it greyed out, and a prompt of its own. It is
    /// opened to pick one place and close again, so it takes the eye as a
    /// palette does rather than sitting in a corner beside the list.
    pub(super) fn render_places(&mut self, mode: Mode, area: Rect, frame: &mut ratatui::Frame) {
        self.source_for(mode);
        let query = self.places_query.clone();
        let icons = self.config.icons;
        let source = self.sources[mode_index(mode)].as_mut().expect("started");
        let snapshot = source.matcher.snapshot();
        let count = source.count();
        let total = snapshot.item_count();
        let scanning = source.scanning();
        // Three quarters of the width: the rows are paths, and the end of a
        // path is what tells places apart. On a screen too narrow for 60
        // columns it takes what there is.
        let widest = area.width.saturating_sub(4);
        let width = (area.width * 3 / 4).clamp(60.min(widest), widest);
        // Tall enough for what there is, up to three fifths of the screen,
        // and never so short that an empty list has no room for its message.
        let rows = (count.max(1) as u16).min(area.height * 3 / 5).max(3);
        let height = rows + 4;
        let (title, footer) = match mode {
            Mode::Favorites => (
                " Favorites ",
                " Enter: cd  Right: go  ^B: unpin  ^N: name  Esc ",
            ),
            _ => (" Recent ", " Enter: cd  Right: go  ^B: pin  Esc "),
        };
        crate::ui::panel::dim(area, frame);
        let panel = crate::ui::panel::center(area, width, height);
        let inner = crate::ui::panel::open_panel(panel, frame, title, footer);
        let [prompt_area, info_area, rows_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner);
        draw_prompt(frame, prompt_area, &query);
        draw_info(
            frame,
            info_area,
            vec![Span::styled(format!(" {count}/{total} "), theme::INFO)],
        );
        self.hits.places = ListArea::new(rows_area, 0, 0);
        if let Some(error) = source.scan_error() {
            frame.render_widget(
                Paragraph::new(format!("{error}\nF5: retry"))
                    .style(theme::ERROR)
                    .wrap(Wrap { trim: false }),
                rows_area,
            );
            return;
        }
        if !scanning && total == 0 {
            let text = match mode {
                Mode::Favorites => {
                    "No favorites yet. Close this and press Ctrl-B on a folder to pin it."
                }
                _ => "No history yet.",
            };
            frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), rows_area);
            return;
        }
        let height = rows_area.height as u32;
        if height == 0 || count == 0 {
            return;
        }
        let selected = source.selected;
        source.first = scroll_window(
            source.first,
            selected as usize,
            count as usize,
            height as usize,
        );
        let first = source.first as u32;
        let last = (first + height).min(count);
        self.hits.places = ListArea::new(rows_area, first as usize, count as usize);
        let pattern = snapshot.pattern().column_pattern(0);
        let mut indices = Vec::new();
        let items: Vec<ListItem> = (first..last)
            .filter_map(|idx| source.visible(idx).map(|item| (idx, item)))
            .map(|(idx, item)| {
                match_positions(pattern, &item, &mut self.highlighter, &mut indices);
                let current = idx == selected;
                let marks = RowMarks {
                    icons,
                    favorite: self.pinned.contains(&item.data.path()),
                    inside: false,
                };
                let icon = marks.prefix(&item.data.display, true);
                let room = (rows_area.width as usize).saturating_sub(2 + icon.width());
                let display = item.data.display.as_str();
                // A favorite without a name has blanks where the names line
                // up; the folder's own name goes there, drawn as the names
                // are but without the colon, so the row is not a hole and is
                // not taken for a name `c :name` would know. Only the drawing
                // changes, so typing still matches the path.
                let blank = display.len() - display.trim_start_matches(' ').len();
                let column = (mode == Mode::Favorites && blank > 2).then(|| {
                    let name = item.data.path();
                    let name = name
                        .file_name()
                        .map_or_else(|| name.to_string_lossy(), |n| n.to_string_lossy());
                    let name = fit(&name, blank - 2);
                    let pad = blank - name.width();
                    Span::raw(format!("{name}{:pad$}", ""))
                });
                let (text, from) = match column {
                    Some(_) => (&display[blank..], blank as u32),
                    None => (display, 0),
                };
                let at: Vec<u32> = indices
                    .iter()
                    .filter_map(|&i| i.checked_sub(from))
                    .collect();
                let room = room.saturating_sub(from as usize);
                let (shown, hits) = keep_the_end(text, &at, room);
                let mut line = highlight_line(current, &shown, &hits);
                if let Some(column) = column {
                    line.spans.insert(1, column);
                }
                if !icon.is_empty() {
                    line.spans.insert(1, icons::span(icon));
                }
                if current {
                    line = line.style(theme::CURRENT);
                }
                ListItem::new(line)
            })
            .collect();
        frame.render_widget(List::new(items), rows_area);
    }
}
