//! Browse drawn as a tree, and the search typed into it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem};
use unicode_width::UnicodeWidthStr;

use super::input::{NOT_A_FOLDER, PAGE};
use super::mouse::ListArea;
use super::render::{RowMarks, draw_info, draw_prompt, push_note, with_preview};
use super::source::{Source, TICK_MS, match_positions};
use super::{Outcome, Picker};
use crate::tree::Tree;
use crate::ui::list::{match_spans, scroll_window};
use crate::ui::text::fit;
use crate::ui::theme;
use crate::{Mode, icons};

/// Browse drawn as a tree, and the search typed into it.
pub(super) struct TreeView {
    /// Whether browse is drawn as a tree rather than in columns. Kept while
    /// in a search, so Tab comes back to the layout left.
    pub(super) shown: bool,
    /// The tree, rooted where browse is. Built when first drawn and again
    /// whenever browse has moved somewhere else.
    pub(super) tree: Option<Tree>,
    /// What is typed in the tree, which searches everything under its root.
    pub(super) query: String,
    /// The scan behind that search: folders and files under the tree's root,
    /// started at the first letter typed.
    pub(super) search: Option<Source>,
    /// The folder that scan walked. The tree's root can move without the
    /// tree being built again, as Left on its top line does, and a scan of
    /// the old root must not answer for the new one.
    pub(super) search_root: PathBuf,
    /// The best matches of that search, under their folders. Shown instead
    /// of the tree while something is typed.
    pub(super) found: Option<Tree>,
    /// Whether the row selected in `found` is kept when it is built again as
    /// more matches arrive: only once the reader has moved it. Until then the
    /// best match so far is selected, and a new query starts over.
    pub(super) keep: bool,
    /// The matched characters of each row in `found`, as char positions in
    /// its name.
    pub(super) marks: HashMap<PathBuf, Vec<u32>>,
    /// Rows the tree had on screen last time, so a search collects about as
    /// many matches as can be shown.
    pub(super) rows: usize,
    /// Whether each path shown by the search is a folder, so it is asked of
    /// the disk once rather than on every rebuild.
    pub(super) dirs: HashMap<PathBuf, bool>,
}

impl Default for TreeView {
    fn default() -> Self {
        Self {
            shown: false,
            tree: None,
            query: String::new(),
            search: None,
            search_root: PathBuf::new(),
            found: None,
            keep: false,
            marks: HashMap::new(),
            rows: 20,
            dirs: HashMap::new(),
        }
    }
}

impl TreeView {
    /// Whether the matches of a search are on screen instead of the tree.
    pub(super) fn searching(&self) -> bool {
        self.found.is_some()
    }

    /// Ends the search, letting its scan go in the background.
    pub(super) fn end_search(&mut self) {
        self.query.clear();
        self.found = None;
        self.marks.clear();
        self.dirs.clear();
        if let Some(source) = self.search.take() {
            source.retire();
        }
    }

    /// Forgets the tree and its search, so the tree is built afresh where
    /// browse is the next time it is shown.
    pub(super) fn discard(&mut self) {
        self.end_search();
        self.tree = None;
    }
}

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
    pub(super) fn tree(&mut self) -> &mut Tree {
        let root = self.browser().cwd.clone();
        if self
            .tree_view
            .tree
            .as_ref()
            .is_none_or(|tree| tree.root != root)
        {
            // A search covers the root it was typed under, so it ends there.
            self.tree_view.end_search();
            let select = self.browser().selected_path();
            self.tree_view.tree = Some(Tree::new(root, select.as_deref()));
        }
        self.tree_view.tree.as_mut().expect("just built")
    }

    /// The tree on screen: the search's matches while something is typed,
    /// the tree of folders otherwise.
    pub(super) fn shown_tree(&mut self) -> &mut Tree {
        if !self.tree_view.searching() {
            return self.tree();
        }
        self.tree_view.found.as_mut().expect("a search is shown")
    }

    /// Types into the tree. The first letter starts a scan of everything
    /// under the root; the matches arrive as it goes.
    pub(super) fn set_tree_query(&mut self, query: &str) {
        if query.is_empty() {
            self.tree_view.query.clear();
            self.tree_view.found = None;
            self.tree_view.marks.clear();
            // The scan is kept for the next query, which then starts from
            // nothing rather than from this one.
            if let Some(source) = self.tree_view.search.as_mut() {
                source.set_query("", false);
            }
            return;
        }
        let root = self.tree().root.clone();
        if root.as_os_str().is_empty() {
            self.notice.problem("Open a drive to search it".into());
            return;
        }
        let append = query.starts_with(&self.tree_view.query);
        self.tree_view.query = query.to_string();
        if self.tree_view.search_root != root
            && let Some(stale) = self.tree_view.search.take()
        {
            stale.retire();
        }
        if self.tree_view.search.is_none() {
            self.tree_view.search_root = root.clone();
            self.tree_view.search = Some(self.start_scan(Mode::Browse, &root));
        }
        let source = self.tree_view.search.as_mut().expect("just started");
        source.set_query(query, append);
        source.matcher.tick(TICK_MS);
        self.tree_view.keep = false;
        self.rebuild_found();
    }

    /// Builds the tree of the best matches again. The best match is selected,
    /// unless the reader has moved the selection since the query changed.
    pub(super) fn rebuild_found(&mut self) {
        // Asked for first: it ends the search when the tree has moved to
        // another folder since, as going back in history moves it, and the
        // matches of the old folder must not be built under the new one.
        let root = self.tree().root.clone();
        let Some(source) = self.tree_view.search.as_ref() else {
            return;
        };
        let snapshot = source.matcher.snapshot();
        let take = snapshot
            .matched_item_count()
            .min(self.tree_view.rows.max(20) as u32);
        let pattern = snapshot.pattern().column_pattern(0);
        let mut marks = HashMap::new();
        let mut indices = Vec::new();
        let mut paths = Vec::new();
        for item in (0..take).filter_map(|n| snapshot.get_matched_item(n)) {
            match_positions(pattern, &item, &mut self.highlighter, &mut indices);
            let path = item.data.path();
            spread_marks(&path, &item.data.display, &indices, &mut marks);
            paths.push(path);
        }
        self.tree_view.marks = marks;
        let matches: Vec<(PathBuf, bool)> = paths
            .into_iter()
            .map(|path| {
                let is_dir = *self
                    .tree_view
                    .dirs
                    .entry(path.clone())
                    .or_insert_with(|| path.is_dir());
                (path, is_dir)
            })
            .collect();
        let keep = self
            .tree_view
            .found
            .as_ref()
            .filter(|_| self.tree_view.keep)
            .and_then(|tree| tree.selected_path());
        let mut found = Tree::from_matches(root, &matches);
        if let Some(path) = keep
            && let Some(index) = found.nodes().iter().position(|node| node.path == path)
        {
            found.selected = index;
        }
        self.tree_view.found = Some(found);
    }

    /// Moves the tree's search on while matches arrive. Says whether anything
    /// on screen may have changed.
    pub(super) fn tick_tree_search(&mut self) -> bool {
        // Ends the search first when the tree has moved to another folder,
        // as going back in history moves it; the old folder's matches would
        // otherwise stay on screen until the next draw.
        self.tree();
        let Some(source) = self.tree_view.search.as_mut() else {
            return false;
        };
        let tick = source.tick();
        if tick.changed && !self.tree_view.query.is_empty() {
            self.rebuild_found();
        }
        tick.redraw
    }

    pub(super) fn in_tree(&self) -> bool {
        self.mode == Mode::Browse && self.tree_view.shown
    }

    /// Switches browse between its columns and the tree; from a search it
    /// opens browse as a tree. Leaving the tree, what was selected there is
    /// shown selected in the columns, in the folder holding it.
    pub(super) fn toggle_tree(&mut self) {
        if self.mode != Mode::Browse {
            self.tree_view.shown = true;
            self.switch_to(Mode::Browse);
            return;
        }
        if self.tree_view.shown {
            let selected = self
                .tree_view
                .found
                .as_ref()
                .or(self.tree_view.tree.as_ref())
                .and_then(|tree| tree.selected_path());
            self.tree_view.discard();
            if let Some(path) = selected
                && path != self.browser().cwd
            {
                self.browser().reveal(&path);
            }
        }

        self.tree_view.shown = !self.tree_view.shown;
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
    }

    pub(super) fn handle_tree_key(&mut self, key: KeyEvent) -> Outcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let searching = self.tree_view.searching();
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
            self.tree_view.keep = true;
        }
        if key.code == KeyCode::Backspace {
            // Backspace deletes, and on an empty filter goes up as Left
            // does, unless it has just been clearing: see backspace_goes_up.
            if !self.tree_view.query.is_empty() {
                let mut query = self.tree_view.query.clone();
                query.pop();
                self.set_tree_query(&query);
                self.note_erase();
            } else if self.backspace_goes_up() {
                self.tree_left();
            } else {
                self.swallowed_backspace();
            }
            return Outcome::Continue;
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
            (KeyCode::Right, _) | (KeyCode::Char('l'), true) => {
                if self.tree().selected_node().is_dir {
                    self.tree().right();
                } else {
                    self.notice.nudge(NOT_A_FOLDER);
                }
            }
            (KeyCode::Up, _) | (KeyCode::Char('k'), true) => self.shown_tree().move_selection(-1),
            (KeyCode::Down, _) | (KeyCode::Char('j'), true) => self.shown_tree().move_selection(1),
            (KeyCode::PageUp, _) => self.shown_tree().move_selection(-PAGE),
            (KeyCode::PageDown, _) => self.shown_tree().move_selection(PAGE),
            (KeyCode::Char('u'), true) => self.set_tree_query(""),
            (KeyCode::Char(c), false) if crate::keys::is_typed_text(&key) => {
                let mut query = self.tree_view.query.clone();
                query.push(c);
                self.set_tree_query(&query);
            }
            _ => {}
        }
        Outcome::Continue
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

    /// The row under the tree's prompt: while searching, how many matched and
    /// how many of them are shown.
    fn tree_search_label(&mut self) -> String {
        let (Some(source), found) = (&self.tree_view.search, &self.tree_view.found) else {
            return " tree ".to_string();
        };
        // The scan was refused, as on a network drive: the folders can still
        // be opened one at a time.
        if let Some(error) = source.scan_error() {
            return format!(" Not searched: {error} Right opens folders one at a time. ");
        }
        let Some(found) = found else {
            return " tree ".to_string();
        };
        let snapshot = source.matcher.snapshot();
        let count = snapshot.matched_item_count();
        let total = snapshot.item_count();
        let shown = found.nodes().iter().filter(|node| !node.dim).count() - 1;
        let truncated = if source.truncated() {
            ", stopped at scan_limit"
        } else {
            ""
        };
        let scanning = source.scanning();
        let spinner = self.spinner(scanning);
        if (count as usize) > shown {
            format!("{spinner} {count}/{total} matched, best {shown} shown{truncated} ")
        } else {
            format!("{spinner} {count}/{total} matched{truncated} ")
        }
    }

    /// Browse as a tree: the tree on the left, where the columns were, and
    /// the selected folder's contents on the right, as in a search.
    pub(super) fn render_tree(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        let (list_area, preview_area) = with_preview(area);
        if let Some(preview_area) = preview_area {
            let dir = self.preview_target();
            self.render_preview(preview_area, frame, dir.as_deref());
        }
        let tab = format!("Tab: {}", self.search_mode.label());
        let hints = [
            &tab,
            "S-Tab: browse",
            "^Space/F1: keys",
            "Enter: cd",
            "Right: open",
            "Left: close",
            "Ctrl/Alt-Left/Right: history",
            "^P: actions",
            "^B: pin",
        ];
        let [prompt_area, info_area, header_area, rows_area] =
            self.draw_frame(frame, list_area, (Mode::Browse, true), &hints);
        self.draw_browse_location(frame, header_area);
        draw_prompt(frame, prompt_area, &self.tree_view.query);
        let label = self.tree_search_label();
        draw_info(frame, info_area, vec![Span::styled(label, theme::INFO)]);

        self.tree();
        self.tree_view.rows = rows_area.height as usize;
        let icons = self.config.icons;
        let found_marks = &self.tree_view.marks;
        let tree = match self.tree_view.found.as_mut() {
            Some(found) => found,
            None => self.tree_view.tree.as_mut().expect("built above"),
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
                // An open folder with nothing under it says why on its own
                // row, so no row is added that could be selected.
                let blank = node
                    .blank
                    .filter(|_| node.open)
                    .map(|text| format!("  {text}"));
                let room = room.saturating_sub(blank.as_ref().map_or(0, |text| text.width()));
                let mut line = Line::from(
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
                    .chain(blank.map(|text| Span::styled(text, theme::MUTED)))
                    .collect::<Vec<_>>(),
                );
                push_note(&mut line, &node.note, width);
                ListItem::new(line.style(style))
            })
            .collect();
        frame.render_widget(List::new(rows), rows_area);
        self.hits.rows = ListArea::new(rows_area, first, count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matched_letters_are_shared_out_among_the_rows_of_a_path() {
        let sep = std::path::MAIN_SEPARATOR;
        let root = PathBuf::from("r");
        let src = root.join("src");
        let ui = src.join("ui");
        let gauge = ui.join("gauge.rs");
        let mut marks = HashMap::new();
        // The s of src at 0, the u of ui at 4, and g and a at 7 and 8.
        let display = format!("src{sep}ui{sep}gauge.rs");
        spread_marks(&gauge, &display, &[0, 4, 7, 8], &mut marks);
        assert_eq!(marks[&src], [0]);
        assert_eq!(marks[&ui], [0]);
        assert_eq!(marks[&gauge], [0, 1]);

        // A worse match passing through a folder does not repaint it, and a
        // folder with none of the letters gets no entry.
        let x = ui.join("x");
        spread_marks(&x, &format!("src{sep}ui{sep}x"), &[1, 7], &mut marks);
        assert_eq!(marks[&src], [0]);
        assert_eq!(marks[&x], [0]);
        // A folder's own match wins over one passing through it.
        spread_marks(&ui, &format!("src{sep}ui"), &[5], &mut marks);
        assert_eq!(marks[&ui], [1]);
        assert!(!marks.contains_key(&root));
    }
}
