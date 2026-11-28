//! Drawing the search list, browse's columns and the preview pane.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use super::header::{crumb_spans, mode_tabs, nav_buttons, search_location};
use super::{Nav, Picker, mode_index, next_search};
use crate::browse::{self, Browser};
use crate::ui::list::{centred_scroll, draw_scroll_thumb, highlight_line, scroll_window};
use crate::ui::text::fit;
use crate::ui::theme;
use crate::{Mode, icons};

/// The preview pane is dropped below this terminal width.
pub(super) const MIN_WIDTH_FOR_PREVIEW: u16 = 80;

/// Directory entries read for the preview. Enough to fill any pane; bounds the cost on huge folders.
pub(super) const PREVIEW_LIMIT: usize = 500;

/// A favorite marker takes the icon slot, including when Nerd Font icons are disabled.
#[derive(Default, Clone, Copy)]
pub(super) struct RowMarks {
    pub(super) icons: bool,
    pub(super) favorite: bool,
    /// The row stands for the directory the listing is inside, which is the
    /// only folder on screen that is actually open.
    pub(super) inside: bool,
}

impl RowMarks {
    pub(super) fn prefix(self, name: &str, is_dir: bool) -> &'static str {
        if self.favorite {
            "★ "
        } else if self.inside && is_dir && self.icons {
            icons::OPEN_FOLDER
        } else {
            icons::prefix(name, is_dir, self.icons)
        }
    }
}

/// One row of a browse column, trimmed to width. Side columns are drawn muted.
pub(super) fn browse_row(
    label: &str,
    is_dir: bool,
    current: bool,
    side: bool,
    hits: &[u32],
    width: usize,
    marks: RowMarks,
) -> ListItem<'static> {
    let icon = marks.prefix(label, is_dir);
    let icon = if width >= 2 + icon.width() { icon } else { "" };
    let text = fit(label, width.saturating_sub(2 + icon.width()));
    let len = text.chars().count() as u32;
    let kept: Vec<u32> = hits.iter().copied().filter(|&i| i < len).collect();
    // Only the focused column gets a background and a pointer. A side column
    // still marks where the middle one sits, but quietly, so which list the
    // cursor is in can be read at a glance.
    let focused = current && !side;
    let style = match (current, side, is_dir) {
        (true, false, _) => theme::CURRENT,
        (true, true, _) => theme::HERE,
        (_, true, true) => theme::SIDE_DIR,
        (_, false, true) => theme::DIR,
        (_, true, false) => theme::SIDE,
        (_, false, false) => Style::default(),
    };
    let mut line = highlight_line(focused, &text, &kept);
    if !icon.is_empty() {
        line.spans.insert(1, icons::span(icon));
    }
    ListItem::new(line.style(style))
}

/// Key hints for the bottom border, most important first, keeping as many
/// whole hints as fit in `width` columns.
///
/// The border draws them right-aligned and cuts whatever does not fit from
/// the left, which is where Tab is. Dropping the least used hints instead
/// keeps the keys that move between screens on a narrow terminal.
pub(super) fn fit_hints(hints: &[&str], width: usize) -> String {
    let mut kept = hints.len();
    loop {
        let line = format!(" {} ", hints[..kept].join("  "));
        if kept <= 1 || line.width() <= width {
            return line;
        }
        kept -= 1;
    }
}

/// The bottom border: a notice when there is one, otherwise the key hints.
///
/// A notice is drawn in its own colour so it cannot be mistaken for the hints
/// that are always there, and failures are marked apart from confirmations.
pub(super) fn footer_line(notice: Option<&str>, hints: &str) -> Line<'static> {
    match notice {
        Some(text) => {
            let failed = text.starts_with("Cannot") || text.starts_with("No ");
            let style = if failed {
                theme::NOTICE_BAD
            } else {
                theme::NOTICE
            };
            Line::from(Span::styled(format!(" {text} "), style)).right_aligned()
        }
        None => Line::from(Span::styled(hints.to_string(), theme::BORDER)).right_aligned(),
    }
}

/// Directory names first (with a trailing separator), then files, both sorted case-insensitively.
pub(super) fn list_dir(dir: &Path) -> Vec<String> {
    if std::fs::read_dir(dir).is_err() {
        return vec!["(unreadable)".to_string()];
    }
    browse::read_dir(dir)
        .iter()
        .take(PREVIEW_LIMIT)
        .map(browse::Item::label)
        .collect()
}

/// Shown next to the counts while a scan is still feeding the list.
pub(super) const SPINNER: [char; 4] = ['|', '/', '-', '\\'];

impl Picker {
    /// The screen, with the action menu floating over it while one is open.
    /// The list stays in view under the menu, so the item the actions are
    /// about to run on can still be seen.
    pub(super) fn render(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        self.render_screen(area, frame);
        if let Some(mode) = self.places {
            self.render_places(mode, area, frame);
        }
        if let Some(menu) = &mut self.menu {
            menu.render(area, frame);
        }
        if let Some(keys) = &mut self.keys {
            keys.render(area, frame);
        }
        if let Some((path, text)) = &self.naming {
            // One line over the bottom border, where the key hints were, so
            // the list and the folder being named stay in view.
            let row = Rect::new(
                area.x,
                area.y + area.height.saturating_sub(1),
                area.width,
                1,
            );
            // The folder's own name: the end of a path is what tells folders
            // apart, and the row has no room for all of it.
            let shown = path.file_name().map_or_else(
                || path.to_string_lossy().into_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
            let lead = format!(" Name {} as :", fit(&shown, area.width as usize / 3));
            let hint = "  Enter: save  Esc: cancel ";
            let line = Line::from(vec![
                Span::styled(lead.clone(), theme::HEADER),
                Span::styled(text.clone(), theme::PROMPT),
                Span::styled(hint, theme::INFO),
            ]);
            frame.render_widget(ratatui::widgets::Clear, row);
            frame.render_widget(Paragraph::new(line), row);
            let x = (lead.width() + text.width()) as u16;
            if x < area.width {
                frame.set_cursor_position((row.x + x, row.y));
            }
        }
    }

    pub(super) fn render_screen(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        self.mouse_rows = (Rect::default(), 0, 0);
        self.mouse_header = Rect::default();
        self.mouse_nav.clear();
        self.mouse_crumbs.clear();
        self.mouse_paths.clear();
        if self.in_tree() {
            self.render_tree(area, frame);
            return;
        }
        if self.mode == Mode::Browse {
            self.render_browse(area, frame);
            return;
        }
        let mode = self.mode;
        let show_preview = area.width >= MIN_WIDTH_FOR_PREVIEW;
        let [list_area, preview_area] = if show_preview {
            Layout::horizontal([Constraint::Percentage(60), Constraint::Percentage(40)]).areas(area)
        } else {
            [area, Rect::default()]
        };

        let selected = self.source().selected_entry();
        if show_preview {
            let dir = selected
                .as_ref()
                .map(|e| e.output_path(mode))
                .filter(|p| p.is_dir());
            self.render_preview(preview_area, frame, dir.as_deref());
        }

        // Copied out before the source is borrowed, so the header can be laid
        // out without holding a second borrow of the picker.
        let root = self.root.clone();
        let history = [self.has_root_history(false), self.has_root_history(true)];
        let source = self.sources[mode_index(mode)]
            .as_mut()
            .expect("current source");
        let snapshot = source.matcher.snapshot();
        let count = snapshot.matched_item_count();
        let total = snapshot.item_count();
        let scanning = !source.scan_done.load(Ordering::Acquire);
        let truncated = source.truncated.load(Ordering::Acquire);

        let hints: Vec<String> = vec![
            "Tab: browse".to_string(),
            "^Space: keys".to_string(),
            format!("S-Tab: {}", next_search(mode).label()),
            "Enter: cd".to_string(),
            "Right: browse it".to_string(),
            "^S: favorites".to_string(),
            "Esc: clear/exit".to_string(),
            "^P: actions".to_string(),
            "^B: pin".to_string(),
            "F5: refresh".to_string(),
        ];
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme::BORDER)
            .title(Line::from(mode_tabs(
                (mode, false),
                self.places,
                list_area.width,
            )))
            // Shift-Tab is named by where it leads, as Tab is in browse.
            .title_bottom(footer_line(
                self.notice.as_deref(),
                &fit_hints(
                    &hints.iter().map(String::as_str).collect::<Vec<_>>(),
                    list_area.width.saturating_sub(2) as usize,
                ),
            ));
        let inner = block.inner(list_area);
        frame.render_widget(block, list_area);

        // Same vertical order as fzf --layout=reverse: prompt, info, header, list.
        let [prompt_area, info_area, header_area, rows_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner);

        // The tabs live on the top border now, so that row answers their clicks.
        self.mouse_header = Rect::new(list_area.x, list_area.y, list_area.width, 1);
        self.mouse_modes_x = list_area.x + 2;
        let prompt = Paragraph::new(Line::from(vec![
            Span::styled("> ", theme::PROMPT),
            Span::raw(&self.query),
        ]));
        frame.render_widget(prompt, prompt_area);
        frame.set_cursor_position((
            prompt_area.x + 2 + self.query.chars().count() as u16,
            prompt_area.y,
        ));

        let spinner = if scanning {
            self.frame_count = self.frame_count.wrapping_add(1);
            SPINNER[(self.frame_count / 4) as usize % SPINNER.len()]
        } else {
            ' '
        };
        let counts = format!("{spinner} {count}/{total} ");
        // A list that stopped early looks complete otherwise, and the reader
        // would take a missing folder for one that is not there.
        let capped = if truncated {
            "stopped at scan_limit, ^A: collect the rest "
        } else {
            ""
        };
        let rule_width = (info_area.width as usize)
            .saturating_sub(counts.chars().count())
            .saturating_sub(capped.chars().count());
        let info = Paragraph::new(Line::from(vec![
            Span::styled(counts, theme::INFO),
            Span::styled(capped, theme::NOTICE_BAD),
            Span::styled("─".repeat(rule_width), theme::BORDER),
        ]));
        frame.render_widget(info, info_area);
        // The tabs sit in the top border and the path gets a row of its own,
        // so a long path is not read as more tabs.
        // The buttons walk the places the search has started from, so they
        // belong on every mode that has a scan root, not only on browse.
        let (mut header, nav, after) = nav_buttons(
            header_area,
            [history[0], history[1], root.parent().is_some()],
        );
        self.mouse_nav = nav;
        let rest = Rect {
            x: after,
            width: header_area.width.saturating_sub(after - header_area.x),
            ..header_area
        };
        // The path a scan started from is also the way out of it: clicking
        // a step above the current one searches from there instead.
        let (spans, crumbs) = search_location(&root, rest);
        header.extend(spans);
        self.mouse_crumbs = crumbs;
        frame.render_widget(Paragraph::new(Line::from(header)), header_area);

        if let Some(error) = &source.scan_error {
            frame.render_widget(
                Paragraph::new(format!(
                    "Cannot load {}: {error}\nTab: browse  F5: retry  Esc: cancel",
                    mode.label()
                ))
                .style(theme::ERROR)
                .wrap(Wrap { trim: false }),
                rows_area,
            );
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
        self.mouse_rows = (rows_area, first as usize, count as usize);
        let pattern = snapshot.pattern().column_pattern(0);
        let mut indices = Vec::new();
        let items: Vec<ListItem> = (first..last)
            .filter_map(|idx| source.visible(idx).map(|item| (idx, item)))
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
                let mut line = highlight_line(current, &item.data.display, &indices);
                let marks = RowMarks {
                    icons: self.config.icons,
                    favorite: self.pinned.contains(&item.data.output_path(mode)),
                    inside: false,
                };
                let icon = marks.prefix(&item.data.display, mode != Mode::Files);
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
        // The right border is the track, so a list that ends at the bottom
        // edge of the screen cannot pass for the whole result.
        draw_scroll_thumb(
            frame.buffer_mut(),
            list_area.right().saturating_sub(1),
            rows_area.y,
            rows_area.height,
            first as usize,
            count as usize,
        );
    }

    /// The navigation buttons and the path, on a row of their own below the
    /// mode tabs.
    ///
    /// A path is long and changes with every move, so it gets a row to itself
    /// rather than trailing a list of tabs that never change. Records where
    /// each piece lands so the buttons and every step of the path can be
    /// clicked.
    pub(super) fn browse_location(&mut self, area: Rect) -> Vec<Span<'static>> {
        let cwd = self.browser().cwd.clone();
        let available = [
            self.browser().has_history(false),
            self.browser().has_history(true),
            self.browser().parent_dir().is_some(),
        ];
        self.mouse_nav.clear();
        self.mouse_crumbs.clear();

        let mut x = area.x;
        let limit = area.right();
        let mut title: Vec<Span<'static>> = Vec::new();
        for ((nav, glyph), enabled) in Nav::BUTTONS.iter().zip(available) {
            title.push(Span::styled(
                *glyph,
                if enabled {
                    theme::HEADER
                } else {
                    theme::BORDER
                },
            ));
            if enabled && x + Nav::WIDTH <= limit {
                self.mouse_nav
                    .push((Rect::new(x, area.y, Nav::WIDTH, 1), *nav));
            }
            x += Nav::WIDTH;
        }
        title.push(Span::raw(" "));
        x += 1;
        if self.pinned.contains(&cwd) {
            let star = icons::span("★ ");
            x += star.content.width() as u16;
            title.push(star);
        }
        if cwd.as_os_str().is_empty() {
            title.push(Span::styled("Drives", theme::HERE_PATH));
        }
        for (span, dir) in crumb_spans(&cwd) {
            let width = span.content.width() as u16;
            // A path too long for the row is clipped, and the part that is not
            // drawn must not answer clicks.
            if let Some(dir) = dir
                && x + width <= limit
            {
                self.mouse_crumbs
                    .push((Rect::new(x, area.y, width, 1), dir));
            }
            x += width;
            title.push(span);
        }
        title.push(Span::raw(" "));
        title
    }

    pub(super) fn render_browse(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme::BORDER)
            .title(Line::from(mode_tabs(
                (Mode::Browse, false),
                self.places,
                area.width,
            )))
            // Tab goes back to whichever search was used last, so the hint
            // names it rather than leaving the reader to remember.
            .title_bottom(footer_line(
                self.notice.as_deref(),
                &fit_hints(
                    &[
                        &format!("Tab: {}", self.search_mode.label()),
                        "S-Tab: tree",
                        "^Space: keys",
                        "Enter: cd",
                        "Left: up",
                        "Right: enter",
                        "Ctrl/Alt-Left/Right: history",
                        "^P: actions",
                        "^B: pin",
                    ],
                    area.width.saturating_sub(2) as usize,
                ),
            ));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let [prompt_area, info_area, header_area, columns_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner);

        // Built before the listing is borrowed, and drawn into the row the mode
        // tabs vacated when they moved to the border.
        self.mouse_header = Rect::new(area.x, area.y, area.width, 1);
        self.mouse_modes_x = area.x + 2;
        let location = self.browse_location(header_area);

        let root = self.root.clone();
        let browser = self.browser.get_or_insert_with(|| Browser::new(root));
        let filter = browser.filter.clone();
        // What the filter applies to is the folder named on the path row just
        // below, so repeating it here only crowded the line being typed on.
        let prompt = Paragraph::new(Line::from(vec![
            Span::styled("> ", theme::PROMPT),
            Span::raw(filter.as_str()),
        ]));
        frame.render_widget(prompt, prompt_area);
        if prompt_area.width > 0 && prompt_area.height > 0 {
            frame.set_cursor_position((
                prompt_area.x
                    + (2 + filter.width()).min(prompt_area.width.saturating_sub(1) as usize) as u16,
                prompt_area.y,
            ));
        }

        let shown = browser.rows().len();
        let total = browser.items().len();
        let counts = format!("  {shown}/{total} ");
        let rule_width = (info_area.width as usize).saturating_sub(counts.chars().count());
        let info = Paragraph::new(Line::from(vec![
            Span::styled(counts, theme::INFO),
            Span::styled("─".repeat(rule_width), theme::BORDER),
        ]));
        frame.render_widget(info, info_area);
        frame.render_widget(Paragraph::new(Line::from(location)), header_area);

        // The middle column is the subject, so it gets the most room.
        let [parent_area, sep1, current_area, sep2, preview_area] = Layout::horizontal([
            Constraint::Percentage(20),
            Constraint::Length(1),
            Constraint::Percentage(45),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(columns_area);
        for sep in [sep1, sep2] {
            let bar: Vec<Line> = (0..sep.height)
                .map(|_| Line::from(Span::styled("│", theme::BORDER)))
                .collect();
            frame.render_widget(Paragraph::new(bar), sep);
        }

        // Parent column: the directory we are in is marked. Above the top of a
        // drive it lists the drives.
        let parent_dir = browser.parent_dir();
        if let Some((items, here)) = browser.parent_listing() {
            let height = parent_area.height as usize;
            let first = centred_scroll(here.unwrap_or(0), items.len(), height);
            let rows: Vec<ListItem> = items
                .iter()
                .enumerate()
                .skip(first)
                .take(height)
                .map(|(i, item)| {
                    let current = Some(i) == here;
                    browse_row(
                        &item.label(),
                        item.is_dir,
                        current,
                        true,
                        &[],
                        parent_area.width as usize,
                        RowMarks {
                            icons: self.config.icons,
                            favorite: item.is_dir
                                && parent_dir.as_ref().is_some_and(|parent| {
                                    self.pinned.contains(&parent.join(&item.name))
                                }),
                            // This row is the directory the middle column is
                            // listing, and the only one on screen truly open.
                            inside: current,
                        },
                    )
                })
                .collect();
            if let Some(parent) = &parent_dir {
                for (row, item) in items.iter().skip(first).take(height).enumerate() {
                    self.mouse_paths.push((
                        Rect::new(
                            parent_area.x,
                            parent_area.y + row as u16,
                            parent_area.width,
                            1,
                        ),
                        parent.join(&item.name),
                    ));
                }
            }
            frame.render_widget(List::new(rows), parent_area);
        }

        // Current column: filtered rows with match highlights.
        let height = current_area.height as usize;
        let selected = browser.selected;
        browser.first = scroll_window(browser.first, selected, shown, height);
        let first = browser.first;
        let rows: Vec<ListItem> = browser
            .rows()
            .iter()
            .enumerate()
            .skip(first)
            .take(height)
            .map(|(i, row)| {
                let item = &browser.items()[row.index];
                browse_row(
                    &item.label(),
                    item.is_dir,
                    i == selected,
                    false,
                    &row.hits,
                    current_area.width as usize,
                    RowMarks {
                        icons: self.config.icons,
                        favorite: item.is_dir
                            && self.pinned.contains(&browser.cwd.join(&item.name)),
                        inside: false,
                    },
                )
            })
            .collect();
        frame.render_widget(List::new(rows), current_area);
        self.mouse_rows = (current_area, first, shown);
        // The separator to its right is the track, for the same reason as
        // in the search list.
        if sep2.width > 0 {
            draw_scroll_thumb(
                frame.buffer_mut(),
                sep2.x,
                current_area.y,
                current_area.height,
                first,
                shown,
            );
        }

        // Preview column: contents of the selected directory. The listing is
        // loaded in the update phase, so a burst of scroll events costs no
        // directory reads; until it arrives the column is simply blank.
        let dir = browser.selected_path().filter(|p| p.is_dir());
        if let Some(dir) = dir
            && let Some((_, names)) = self.preview.as_ref().filter(|(p, _)| p == &dir)
        {
            {
                for (row, name) in names.iter().take(preview_area.height as usize).enumerate() {
                    self.mouse_paths.push((
                        Rect::new(
                            preview_area.x,
                            preview_area.y + row as u16,
                            preview_area.width,
                            1,
                        ),
                        dir.join(name),
                    ));
                }
                let rows: Vec<ListItem> = names
                    .iter()
                    .take(preview_area.height as usize)
                    .map(|n| {
                        let is_dir = n.ends_with(std::path::MAIN_SEPARATOR);
                        browse_row(
                            n,
                            is_dir,
                            false,
                            true,
                            &[],
                            preview_area.width as usize,
                            RowMarks {
                                icons: self.config.icons,
                                favorite: is_dir && self.pinned.contains(&dir.join(n)),
                                inside: false,
                            },
                        )
                    })
                    .collect();
                frame.render_widget(List::new(rows), preview_area);
            }
        }
    }

    /// The directory whose contents the preview pane should show.
    pub(super) fn preview_target(&mut self) -> Option<PathBuf> {
        if self.in_tree() {
            return self.shown_tree().selected_path().filter(|p| p.is_dir());
        }
        if self.mode == Mode::Browse {
            return self.browser().selected_path().filter(|p| p.is_dir());
        }
        let mode = self.mode;
        self.source()
            .selected_entry()
            .map(|entry| entry.output_path(mode))
            .filter(|path| path.is_dir())
    }

    /// Loads the listing behind the preview pane.
    ///
    /// Called from the update phase and never from the drawing code, because
    /// reading a directory is the only blocking call on that path: doing it per
    /// frame made a fast scroll queue one directory read per notch, and the
    /// picker stopped answering the keyboard until the queue drained.
    /// Says whether the listing changed, so the caller knows to redraw.
    pub(super) fn refresh_preview(&mut self) -> bool {
        match self.preview_target() {
            Some(dir) => {
                if self.preview.as_ref().is_some_and(|(p, _)| p == &dir) {
                    return false;
                }
                self.preview = Some((dir.clone(), list_dir(&dir)));
                true
            }
            None => self.preview.take().is_some(),
        }
    }

    /// Lists the directory the current selection would cd into.
    pub(super) fn render_preview(
        &mut self,
        area: Rect,
        frame: &mut ratatui::Frame,
        dir: Option<&Path>,
    ) {
        let title = match dir {
            Some(d) => {
                let shown = d.strip_prefix(&self.root).unwrap_or(d);
                let shown = shown.display().to_string();
                format!(" {} ", if shown.is_empty() { "." } else { &shown })
            }
            None => String::new(),
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme::BORDER)
            .title(Span::styled(title, theme::HEADER));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let Some(dir) = dir else {
            return;
        };
        // Loaded in the update phase; blank for a frame while scrolling fast.
        let Some((_, names)) = self.preview.as_ref().filter(|(p, _)| p == dir) else {
            return;
        };
        for (row, name) in names.iter().take(inner.height as usize).enumerate() {
            self.mouse_paths.push((
                Rect::new(inner.x, inner.y + row as u16, inner.width, 1),
                dir.join(name),
            ));
        }
        let items: Vec<ListItem> = names
            .iter()
            .take(inner.height as usize)
            .map(|n| {
                let style = if n.ends_with(std::path::MAIN_SEPARATOR) {
                    theme::PREVIEW_DIR
                } else {
                    Style::default()
                };
                let is_dir = n.ends_with(std::path::MAIN_SEPARATOR);
                let marks = RowMarks {
                    icons: self.config.icons,
                    favorite: is_dir && self.pinned.contains(&dir.join(n)),
                    inside: false,
                };
                let icon = marks.prefix(n, is_dir);
                ListItem::new(
                    Line::from(vec![icons::span(icon), Span::raw(n.as_str())]).style(style),
                )
            })
            .collect();
        frame.render_widget(List::new(items), inner);
    }
}
