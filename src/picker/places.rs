//! The lists of recent places and favorites, floating over the screen.

use std::path::Path;
use std::sync::atomic::Ordering;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use super::mouse::ListArea;
use super::render::RowMarks;
use super::{Action, Picker, mode_index};
use crate::ui::list::{highlight_line, scroll_window};
use crate::ui::text::keep_the_end;
use crate::ui::theme;
use crate::{Mode, icons, open};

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
            self.preview = None;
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
    pub(super) fn handle_places_key(&mut self, key: KeyEvent) -> Action {
        let Some(mode) = self.places else {
            return Action::Continue;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match (key.code, ctrl) {
            (KeyCode::Esc, _) => {
                if self.places_query.is_empty() {
                    self.places = None;
                } else {
                    self.set_places_query("");
                }
            }
            (KeyCode::Char('c'), true) => return Action::Cancel,
            // The key that opened the list closes it; the other one swaps.
            (KeyCode::Char('r'), true) => self.open_places(Mode::Recent),
            (KeyCode::Char('s'), true) => self.open_places(Mode::Favorites),
            (KeyCode::Char('d' | 'f'), true) | (KeyCode::Tab, _) | (KeyCode::BackTab, _) => {
                self.places = None;
                return self.handle_key(key);
            }
            (KeyCode::Enter, _) => return Action::Accept,
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) => match self.selected_path() {
                // Favorites keeps folders that have been deleted, so they
                // can be unpinned, and there is nowhere to go for one.
                Some(path) if !path.exists() => {
                    self.notice
                        .problem(format!("Not there any more: {}", path.display()));
                }
                Some(path) => self.go_to_place(&path),
                None => {}
            },
            (KeyCode::Up, _) | (KeyCode::Char('k'), true) => {
                let s = self.source_for(mode);
                s.selected = s.selected.saturating_sub(1);
            }
            (KeyCode::Down, _) | (KeyCode::Char('j'), true) => {
                let s = self.source_for(mode);
                s.selected = s.selected.saturating_add(1);
            }
            (KeyCode::PageUp, _) => {
                let s = self.source_for(mode);
                s.selected = s.selected.saturating_sub(10);
            }
            (KeyCode::PageDown, _) => {
                let s = self.source_for(mode);
                s.selected = s.selected.saturating_add(10);
            }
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
            (KeyCode::Char('o'), true) => {
                if let Some(path) = self.selected_path() {
                    self.report_open(&path, open::launch(&path));
                }
            }
            (KeyCode::Char('e'), true) => {
                if let Some(path) = self.selected_path() {
                    self.report_open(&path, open::reveal(&path));
                }
            }
            (KeyCode::Char(c), false) if crate::keys::is_typed_text(&key) => {
                let mut query = self.places_query.clone();
                query.push(c);
                self.set_places_query(&query);
            }
            _ => {}
        }
        Action::Continue
    }

    /// The list of recent places or favorites, floating at the bottom right
    /// as the other panels do, with a prompt of its own.
    pub(super) fn render_places(&mut self, mode: Mode, area: Rect, frame: &mut ratatui::Frame) {
        self.source_for(mode);
        let query = self.places_query.clone();
        let icons = self.config.icons;
        let source = self.sources[mode_index(mode)].as_mut().expect("started");
        let snapshot = source.matcher.snapshot();
        let count = snapshot.matched_item_count();
        let total = snapshot.item_count();
        let scanning = !source.scan_done.load(Ordering::Acquire);
        // Nearly the whole width: the rows are paths, and the end of a path
        // is what tells places apart. The screen under it still shows its
        // prompt and where it is, which is all the list needs of it.
        let width = (area.width * 9 / 10).clamp(40.min(area.width), area.width.saturating_sub(4));
        // Tall enough for what there is, up to two fifths of the screen, and
        // never so short that an empty list has no room for its message.
        let rows = (count.max(1) as u16).min(area.height * 2 / 5).max(3);
        let height = rows + 4;
        let (title, footer) = match mode {
            Mode::Favorites => (
                " Favorites ",
                " Enter: cd  Right: go  ^B: unpin  ^N: name  Esc ",
            ),
            _ => (" Recent ", " Enter: cd  Right: go  ^B: pin  Esc "),
        };
        let panel = crate::ui::panel::float(area, width, height);
        let inner = crate::ui::panel::open_panel(panel, frame, title, footer);
        let [prompt_area, info_area, rows_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("> ", theme::PROMPT),
                Span::raw(query.clone()),
            ])),
            prompt_area,
        );
        frame.set_cursor_position((
            prompt_area.x + 2 + query.chars().count() as u16,
            prompt_area.y,
        ));
        let counts = format!(" {count}/{total} ");
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(counts.clone(), theme::INFO),
                Span::styled(
                    "─".repeat((info_area.width as usize).saturating_sub(counts.width())),
                    theme::BORDER,
                ),
            ])),
            info_area,
        );
        self.hits.places = ListArea::new(rows_area, 0, 0);
        if let Some(error) = &source.scan_error {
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
            .filter_map(|idx| snapshot.get_matched_item(idx).map(|item| (idx, item)))
            .map(|(idx, item)| {
                indices.clear();
                pattern.indices(
                    item.matcher_columns[0].slice(..),
                    &mut self.highlighter,
                    &mut indices,
                );
                indices.sort_unstable();
                indices.dedup();
                let current = idx == selected;
                let marks = RowMarks {
                    icons,
                    favorite: self.pinned.contains(&item.data.path()),
                    inside: false,
                };
                let icon = marks.prefix(&item.data.display, true);
                let room = (rows_area.width as usize).saturating_sub(2 + icon.width());
                let (shown, hits) = keep_the_end(&item.data.display, &indices, room);
                let mut line = highlight_line(current, &shown, &hits);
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
