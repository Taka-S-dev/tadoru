//! Browse drawn as a tree, and the search typed into it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, Paragraph};
use unicode_width::UnicodeWidthStr;

use super::header::mode_tabs;
use super::mouse::ListArea;
use super::render::{MIN_WIDTH_FOR_PREVIEW, RowMarks, SPINNER, fit_hints, footer_line};
use super::source::Source;
use super::{Action, Picker, TICK_MS};
use crate::ui::list::{match_spans, scroll_window};
use crate::ui::text::fit;
use crate::ui::theme;
use crate::{Mode, icons};

/// Shares out the matched characters of `display`, a path relative to the
/// tree's root, among the rows that show it: each folder on the way and the
/// match itself, as positions in that row's name. A row keeps its own match
/// over one passing through it, and otherwise the best match that reaches it.
pub(super) fn spread_marks(
    path: &Path,
    display: &str,
    indices: &[u32],
    marks: &mut HashMap<PathBuf, Vec<u32>>,
) {
    let names: Vec<&str> = display.split(std::path::is_separator).collect();
    let mut row = path.to_path_buf();
    // From the name at the end back to the first folder, so `row` climbs
    // along with the names.
    let mut end = display.chars().count() as u32;
    for (k, name) in names.iter().enumerate().rev() {
        let start = end - name.chars().count() as u32;
        let own: Vec<u32> = indices
            .iter()
            .filter(|&&i| i >= start && i < end)
            .map(|&i| i - start)
            .collect();
        if k == names.len() - 1 {
            marks.insert(row.clone(), own);
        } else if !own.is_empty() {
            marks.entry(row.clone()).or_insert(own);
        }
        end = start.saturating_sub(1);
        if !row.pop() {
            break;
        }
    }
}

impl Picker {
    /// The tree for where browse is. Built again whenever browse has moved
    /// somewhere else, as its history and the columns can move it; the row
    /// selected in the columns starts out selected.
    pub(super) fn tree(&mut self) -> &mut crate::tree::Tree {
        let root = self.browser().cwd.clone();
        if self.tree.as_ref().is_none_or(|tree| tree.root != root) {
            // A search covers the root it was typed under, so it ends there.
            self.end_tree_search();
            let select = self.browser().selected_path();
            self.tree = Some(crate::tree::Tree::new(root, select.as_deref()));
        }
        self.tree.as_mut().expect("just built")
    }

    /// The tree on screen: the search's matches while something is typed,
    /// the tree of folders otherwise.
    pub(super) fn shown_tree(&mut self) -> &mut crate::tree::Tree {
        if self.found.is_none() {
            return self.tree();
        }
        self.found.as_mut().expect("a search is shown")
    }

    pub(super) fn end_tree_search(&mut self) {
        self.tree_query.clear();
        self.found = None;
        self.found_marks.clear();
        self.tree_dirs.clear();
        if let Some(source) = self.tree_search.take() {
            source.retire();
        }
    }

    /// Types into the tree. The first letter starts a scan of everything
    /// under the root; the matches arrive as it goes.
    pub(super) fn set_tree_query(&mut self, query: &str) {
        if query.is_empty() {
            self.tree_query.clear();
            self.found = None;
            self.found_marks.clear();
            // The scan is kept for the next query, which then starts from
            // nothing rather than from this one.
            if let Some(source) = self.tree_search.as_mut() {
                source.set_query("", false);
            }
            return;
        }
        let root = self.tree().root.clone();
        if root.as_os_str().is_empty() {
            self.notice.problem("Open a drive to search it".into());
            return;
        }
        let append = query.starts_with(&self.tree_query);
        self.tree_query = query.to_string();
        if self.tree_search_root != root
            && let Some(stale) = self.tree_search.take()
        {
            stale.retire();
        }
        if self.tree_search.is_none() {
            self.tree_search_root = root.clone();
            let limit = if self.unlimited {
                0
            } else {
                self.config.scan_limit
            };
            self.tree_search = Some(Source::start(Mode::Browse, &root, &self.config, limit));
        }
        let source = self.tree_search.as_mut().expect("just started");
        source.set_query(query, append);
        source.matcher.tick(TICK_MS);
        self.found_keep = false;
        self.rebuild_found();
    }

    /// Builds the tree of the best matches again. The best match is selected,
    /// unless the reader has moved the selection since the query changed.
    pub(super) fn rebuild_found(&mut self) {
        // Asked for first: it ends the search when the tree has moved to
        // another folder since, as going back in history moves it, and the
        // matches of the old folder must not be built under the new one.
        let root = self.tree().root.clone();
        let Some(source) = self.tree_search.as_ref() else {
            return;
        };
        let snapshot = source.matcher.snapshot();
        let take = snapshot
            .matched_item_count()
            .min(self.tree_rows.max(20) as u32);
        let pattern = snapshot.pattern().column_pattern(0);
        let mut marks = HashMap::new();
        let mut indices = Vec::new();
        let mut paths = Vec::new();
        for item in (0..take).filter_map(|n| snapshot.get_matched_item(n)) {
            indices.clear();
            pattern.indices(
                item.matcher_columns[0].slice(..),
                &mut self.highlighter,
                &mut indices,
            );
            indices.sort_unstable();
            indices.dedup();
            let path = item.data.path();
            spread_marks(&path, &item.data.display, &indices, &mut marks);
            paths.push(path);
        }
        self.found_marks = marks;
        let matches: Vec<(PathBuf, bool)> = paths
            .into_iter()
            .map(|path| {
                let is_dir = *self
                    .tree_dirs
                    .entry(path.clone())
                    .or_insert_with(|| path.is_dir());
                (path, is_dir)
            })
            .collect();
        let keep = self
            .found
            .as_ref()
            .filter(|_| self.found_keep)
            .and_then(|tree| tree.selected_path());
        let mut found = crate::tree::Tree::from_matches(root, &matches);
        if let Some(path) = keep
            && let Some(index) = found.nodes().iter().position(|node| node.path == path)
        {
            found.selected = index;
        }
        self.found = Some(found);
    }

    /// Moves the tree's search on while matches arrive. Says whether anything
    /// on screen may have changed.
    pub(super) fn tick_tree_search(&mut self) -> bool {
        // Ends the search first when the tree has moved to another folder,
        // as going back in history moves it; the old folder's matches would
        // otherwise stay on screen until the next draw.
        self.tree();
        let Some(source) = self.tree_search.as_mut() else {
            return false;
        };
        let just_finished = source.collect_scan_result();
        let busy = !source.scan_done.load(Ordering::Acquire);
        let status = source.matcher.tick(if busy { TICK_MS } else { 0 });
        if (status.changed || just_finished) && !self.tree_query.is_empty() {
            self.rebuild_found();
        }
        just_finished || status.changed || status.running || busy
    }

    pub(super) fn in_tree(&self) -> bool {
        self.mode == Mode::Browse && self.tree_view
    }

    /// Switches browse between its columns and the tree; from a search it
    /// opens browse as a tree. Leaving the tree, what was selected there is
    /// shown selected in the columns, in the folder holding it.
    pub(super) fn toggle_tree(&mut self) {
        if self.mode != Mode::Browse {
            self.tree_view = true;
            self.switch_to(Mode::Browse);
            return;
        }
        if self.tree_view {
            let selected = self
                .found
                .as_ref()
                .or(self.tree.as_ref())
                .and_then(|tree| tree.selected_path());
            self.end_tree_search();
            if let Some(path) = selected
                && path != self.browser().cwd
            {
                self.browser().reveal(&path);
            }
            self.tree = None;
        }
        self.tree_view = !self.tree_view;
        self.preview = None;
    }

    /// Left in the tree: closes a folder, goes to the row above it, and from
    /// the root line moves the root up, as Left climbs in the columns.
    pub(super) fn tree_left(&mut self) {
        if !self.tree().left() {
            return;
        }
        let Some(parent) = self.browser().parent_dir() else {
            return;
        };
        // The tree moves first, keeping its open branches, so that browse
        // arriving at the same place does not have it built again.
        self.tree().rise(parent);
        self.browser().up();
        self.preview = None;
    }

    pub(super) fn handle_tree_key(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let searching = self.found.is_some();
        if searching
            && matches!(
                (key.code, ctrl),
                (
                    KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown,
                    _
                ) | (KeyCode::Char('j' | 'k' | 'h'), true)
                    | (KeyCode::Left, _)
            )
        {
            self.found_keep = true;
        }
        if key.code == KeyCode::Backspace {
            // Backspace deletes, and on an empty filter goes up as Left
            // does, unless it has just been clearing: see backspace_goes_up.
            if !self.tree_query.is_empty() {
                let mut query = self.tree_query.clone();
                query.pop();
                self.set_tree_query(&query);
                self.note_erase();
            } else if self.backspace_goes_up() {
                self.tree_left();
            }
            return Action::Continue;
        }
        match (key.code, ctrl) {
            // In a search Left walks up the matches' folders; the root stays.
            (KeyCode::Left, _) | (KeyCode::Char('h'), true) if searching => {
                self.shown_tree().left();
            }
            (KeyCode::Left, _) | (KeyCode::Char('h'), true) => self.tree_left(),
            // Right on a match goes back to the tree of folders, opened down
            // to it: a search finds the place, and the tree goes on from there.
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) if searching => {
                self.leave_tree_search();
            }
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) => self.tree().right(),
            (KeyCode::Up, _) | (KeyCode::Char('k'), true) => self.shown_tree().move_selection(-1),
            (KeyCode::Down, _) | (KeyCode::Char('j'), true) => self.shown_tree().move_selection(1),
            (KeyCode::PageUp, _) => self.shown_tree().move_selection(-10),
            (KeyCode::PageDown, _) => self.shown_tree().move_selection(10),
            (KeyCode::Char('u'), true) => self.set_tree_query(""),
            (KeyCode::Char(c), false) if crate::keys::is_typed_text(&key) => {
                let mut query = self.tree_query.clone();
                query.push(c);
                self.set_tree_query(&query);
            }
            _ => {}
        }
        Action::Continue
    }

    /// Leaves the tree's search for the tree of folders, opened down to the
    /// selected match: a search finds the place, and the tree goes on from
    /// there.
    pub(super) fn leave_tree_search(&mut self) {
        if let Some(path) = self.shown_tree().selected_path() {
            self.set_tree_query("");
            self.tree().reveal(&path);
        }
    }

    /// Miller columns: parent, current directory, selected entry's contents. The
    /// arrangement predates every terminal file manager; Finder's column view and
    /// ranger use it too.
    /// Browse as a tree: the tree on the left, where the columns were, and
    /// the selected folder's contents on the right, as in a search.
    pub(super) fn render_tree(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        let show_preview = area.width >= MIN_WIDTH_FOR_PREVIEW;
        let [list_area, preview_area] = if show_preview {
            Layout::horizontal([Constraint::Percentage(60), Constraint::Percentage(40)]).areas(area)
        } else {
            [area, Rect::default()]
        };
        if show_preview {
            let dir = self.shown_tree().selected_path().filter(|p| p.is_dir());
            self.render_preview(preview_area, frame, dir.as_deref());
        }
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme::BORDER)
            .title(Line::from(mode_tabs(
                (Mode::Browse, true),
                self.places,
                list_area.width,
            )))
            .title_bottom(footer_line(
                &self.notice,
                &fit_hints(
                    &[
                        &format!("Tab: {}", self.search_mode.label()),
                        "S-Tab: browse",
                        "^Space: keys",
                        "Enter: cd",
                        "Right: open",
                        "Left: close",
                        "Ctrl/Alt-Left/Right: history",
                        "^P: actions",
                        "^B: pin",
                    ],
                    list_area.width.saturating_sub(2) as usize,
                ),
            ));
        let inner = block.inner(list_area);
        frame.render_widget(block, list_area);
        let [prompt_area, info_area, header_area, rows_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner);
        self.hits.header = Rect::new(list_area.x, list_area.y, list_area.width, 1);
        self.hits.modes_x = list_area.x + 2;
        let location = self.browse_location(header_area);
        frame.render_widget(Paragraph::new(Line::from(location)), header_area);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("> ", theme::PROMPT),
                Span::raw(self.tree_query.clone()),
            ])),
            prompt_area,
        );
        if prompt_area.width > 2 {
            let x = (2 + self.tree_query.width()).min(prompt_area.width as usize - 1);
            frame.set_cursor_position((prompt_area.x + x as u16, prompt_area.y));
        }
        // While searching: how many matched, and how many of them are shown.
        let label = match (&self.tree_search, &self.found) {
            // The scan was refused, as on a network drive: the folders can
            // still be opened one at a time.
            (Some(source), _) if source.scan_error.is_some() => format!(
                " Not searched: {} Right opens folders one at a time. ",
                source.scan_error.as_deref().unwrap_or_default()
            ),
            (Some(source), Some(found)) => {
                let snapshot = source.matcher.snapshot();
                let count = snapshot.matched_item_count();
                let shown = found.nodes().iter().filter(|node| !node.dim).count() - 1;
                let spinner = if source.scan_done.load(Ordering::Acquire) {
                    ' '
                } else {
                    self.frame_count = self.frame_count.wrapping_add(1);
                    SPINNER[(self.frame_count / 4) as usize % SPINNER.len()]
                };
                let truncated = if source.truncated.load(Ordering::Acquire) {
                    ", stopped at scan_limit"
                } else {
                    ""
                };
                if (count as usize) > shown {
                    format!(
                        "{spinner} {count}/{} matched, best {shown} shown{truncated} ",
                        snapshot.item_count()
                    )
                } else {
                    format!(
                        "{spinner} {count}/{} matched{truncated} ",
                        snapshot.item_count()
                    )
                }
            }
            _ => " tree ".to_string(),
        };
        let label = label.as_str();
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(label, theme::INFO),
                Span::styled(
                    "─".repeat((info_area.width as usize).saturating_sub(label.width())),
                    theme::BORDER,
                ),
            ])),
            info_area,
        );

        self.tree();
        self.tree_rows = rows_area.height as usize;
        let icons = self.config.icons;
        let found_marks = &self.found_marks;
        let tree = match self.found.as_mut() {
            Some(found) => found,
            None => self.tree.as_mut().expect("built above"),
        };
        let height = rows_area.height as usize;
        let count = tree.nodes().len();
        tree.first = scroll_window(tree.first, tree.selected, count, height);
        let first = tree.first;
        let width = rows_area.width as usize;
        let rows: Vec<ListItem> = tree
            .nodes()
            .iter()
            .enumerate()
            .skip(first)
            .take(height)
            .map(|(i, node)| {
                let current = i == tree.selected;
                let marks = RowMarks {
                    icons,
                    favorite: node.is_dir && self.pinned.contains(&node.path),
                    inside: node.open,
                };
                let icon = marks.prefix(&node.label, node.is_dir);
                let room = width.saturating_sub(2 + node.guide.width() + icon.width());
                // Folders shown only because a match sits in them are dimmed,
                // so the matches themselves stand out.
                let style = match (current, node.depth == 0, node.dim, node.is_dir) {
                    (true, _, _, _) => theme::CURRENT,
                    (false, true, _, _) => theme::HERE_PATH,
                    (false, false, true, _) => theme::SIDE_DIR,
                    (false, false, false, true) => theme::DIR,
                    (false, false, false, false) => Style::default(),
                };
                let pointer = if current {
                    Span::styled("▌ ", theme::POINTER)
                } else {
                    Span::raw("  ")
                };
                ListItem::new(
                    Line::from(
                        vec![
                            pointer,
                            Span::styled(node.guide.clone(), theme::BORDER),
                            icons::span(icon),
                        ]
                        .into_iter()
                        .chain(match_spans(
                            &fit(&node.label, room),
                            found_marks.get(&node.path).map_or(&[], Vec::as_slice),
                        ))
                        .collect::<Vec<_>>(),
                    )
                    .style(style),
                )
            })
            .collect();
        frame.render_widget(List::new(rows), rows_area);
        self.hits.rows = ListArea::new(rows_area, first, count);
    }
}
