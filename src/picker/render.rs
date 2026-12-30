//! Drawing the search list, browse's columns and the preview pane, and the
//! frame, prompt and rows every screen shares.

use std::path::{Path, PathBuf};

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use super::header::{Tab, mode_tabs, nav_buttons, search_location};
use super::mouse::ListArea;
use super::notice::{Notice, Tone};
use super::preview::Listing;
use super::source::match_positions;
use super::{Picker, mode_index, next_search};
use crate::browse::{self, Browser};
use crate::ui::list::{centred_scroll, draw_scroll_thumb, highlight_line, scroll_window};
use crate::ui::text::{cut_middle, fit, keep_the_end, tail};
use crate::ui::theme;
use crate::{Mode, icons};

/// The preview pane is dropped below this terminal width.
pub(super) const MIN_WIDTH_FOR_PREVIEW: u16 = 80;

/// Shown next to the counts while a scan is still feeding the list.
pub(super) const SPINNER: [char; 4] = ['|', '/', '-', '\\'];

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
    ListItem::new(browse_line(
        label, is_dir, current, side, hits, width, marks,
    ))
}

/// A browse row as a line, so that more can follow the name.
fn browse_line(
    label: &str,
    is_dir: bool,
    current: bool,
    side: bool,
    hits: &[u32],
    width: usize,
    marks: RowMarks,
) -> Line<'static> {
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
    line.style(style)
}

/// A row of browse's own items, followed by where it leads when it is a link.
fn item_row(
    item: &browse::Item,
    current: bool,
    side: bool,
    hits: &[u32],
    width: usize,
    marks: RowMarks,
) -> ListItem<'static> {
    let mut line = browse_line(
        &item.label(),
        item.is_dir,
        current,
        side,
        hits,
        width,
        marks,
    );
    push_note(&mut line, &item.note(), width);
    ListItem::new(line)
}

/// Adds where a link leads after a row's name, dimmed and cut to the columns
/// left in `width`, so the name itself is never shortened for it.
pub(super) fn push_note(line: &mut Line<'static>, note: &str, width: usize) {
    let room = width.saturating_sub(line.width());
    if !note.is_empty() && room > 0 {
        line.spans.push(Span::styled(fit(note, room), theme::TRAIL));
    }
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
/// One too long for the `width` columns of the border loses its middle, as
/// its start says what happened and its end says why.
pub(super) fn footer_line(notice: &Notice, hints: &str, width: usize) -> Line<'static> {
    match (notice.text(), notice.tone()) {
        (Some(text), Some(tone)) => {
            let style = match tone {
                Tone::Info => theme::NOTICE,
                Tone::Problem => theme::NOTICE_BAD,
            };
            let text = cut_middle(text, width.saturating_sub(2));
            Line::from(Span::styled(format!(" {text} "), style)).right_aligned()
        }
        _ => Line::from(Span::styled(hints.to_string(), theme::BORDER)).right_aligned(),
    }
}

/// The prompt, `> ` and what has been typed, with the terminal's cursor at
/// the end of it, counted in columns so a wide character does not leave the
/// cursor behind.
pub(super) fn draw_prompt(frame: &mut ratatui::Frame, area: Rect, text: &str) {
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("> ", theme::PROMPT),
            Span::raw(text.to_string()),
        ])),
        area,
    );
    if area.width > 0 && area.height > 0 {
        let x = (2 + text.width()).min(area.width as usize - 1) as u16;
        frame.set_cursor_position((area.x + x, area.y));
    }
}

/// The row under the prompt: what the list holds, then a rule to the edge.
pub(super) fn draw_info(frame: &mut ratatui::Frame, area: Rect, mut spans: Vec<Span<'static>>) {
    let used: usize = spans.iter().map(|span| span.content.width()).sum();
    spans.push(Span::styled(
        "─".repeat((area.width as usize).saturating_sub(used)),
        theme::BORDER,
    ));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// `area` split for a list with a pane beside it, or the whole of it when
/// the terminal is too narrow for the pane.
pub(super) fn with_preview(area: Rect) -> (Rect, Option<Rect>) {
    if area.width < MIN_WIDTH_FOR_PREVIEW {
        return (area, None);
    }
    let [list, preview] =
        Layout::horizontal([Constraint::Percentage(60), Constraint::Percentage(40)]).areas(area);
    (list, Some(preview))
}

/// The line a preview shows in place of a listing: dim while the folder is
/// being read, why when it cannot be, and `(empty)` for a folder with
/// nothing in it. None once there is something to list.
fn listing_note(listing: &Listing) -> Option<String> {
    let text = match listing {
        Listing::Ready(items) if items.is_empty() => "(empty)".to_string(),
        Listing::Ready(_) => return None,
        Listing::Reading => "· reading…".to_string(),
        // The same words browse uses for its own column, where there are any.
        Listing::Failed(why) => match why.as_str() {
            "access denied" => "(access denied)".to_string(),
            "not found" => "(no longer exists)".to_string(),
            _ => format!("(unreadable: {why})"),
        },
    };
    Some(text)
}

/// The word a folder that shows nothing has in its place, dimmed and set in
/// by the width of the pointer, as the rows around it are.
pub(super) fn draw_blank(frame: &mut ratatui::Frame, area: Rect, text: &str) {
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(format!("  {text}"), theme::MUTED))),
        area,
    );
}

/// What a search that found nothing says in place of its list: what was
/// looked for and where, and the keys that look further. Paths keep their
/// end, which is the part that tells folders apart.
pub(super) fn no_match_lines(
    query: &str,
    root: &Path,
    mode: Mode,
    width: usize,
) -> Vec<Line<'static>> {
    let lead = format!(" No match for \"{query}\" under ");
    let room = width.saturating_sub(lead.width());
    let mut lines = vec![Line::from(format!(
        "{lead}{}",
        tail(&root.display().to_string(), room)
    ))];
    let row = |key: &str, what: String| Line::from(format!(" {key:<6}{what}"));
    if let Some(parent) = root.parent() {
        let room = width.saturating_sub(" Left  search ".width() + " instead".width());
        lines.push(row(
            "Left",
            format!(
                "search {} instead",
                tail(&parent.display().to_string(), room)
            ),
        ));
    }
    lines.push(match mode {
        Mode::Files => row("^D", "look for folders".into()),
        _ => row("^F", "look for files".into()),
    });
    lines.push(row("Esc", "clear".into()));
    lines
        .into_iter()
        .map(|line| line.style(theme::MUTED))
        .collect()
}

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
        self.render_naming(area, frame);
        if self.config.plain_symbols {
            crate::ui::plain::apply(frame.buffer_mut());
        }
    }

    fn render_screen(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        self.hits.clear_screen();
        if self.in_tree() {
            self.render_tree(area, frame);
        } else if self.mode == Mode::Browse {
            self.render_browse(area, frame);
        } else {
            self.render_search(area, frame);
        }
    }

    /// Draws a screen's frame at `area`: the tabs on the top border, and the
    /// notice or the key hints on the bottom one. Returns the rows inside, in
    /// the order fzf --layout=reverse uses: the prompt, the counts, the
    /// path, and the list.
    pub(super) fn draw_frame(
        &mut self,
        frame: &mut ratatui::Frame,
        area: Rect,
        tab: Tab,
        hints: &[&str],
    ) -> [Rect; 4] {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme::BORDER)
            .title(Line::from(mode_tabs(tab, self.places, area.width)))
            .title_bottom(footer_line(
                &self.notice,
                &fit_hints(hints, area.width.saturating_sub(2) as usize),
                area.width.saturating_sub(2) as usize,
            ));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        // The tabs live on the top border, so that row answers their clicks.
        self.hits.header = Rect::new(area.x, area.y, area.width, 1);
        self.hits.modes_x = area.x + 2;
        Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(inner)
    }

    /// The navigation buttons and the path, on a row of their own below the
    /// mode tabs, so a long path is not read as more tabs. Records where each
    /// piece lands so the buttons and every step of the path can be clicked.
    /// `available` says which of back, forward and up can be pressed.
    pub(super) fn draw_location(
        &mut self,
        frame: &mut ratatui::Frame,
        area: Rect,
        available: [bool; 3],
        path: &Path,
    ) {
        let (mut spans, nav, mut x) = nav_buttons(area, available);
        self.hits.nav = nav;
        let mut lead = Vec::new();
        if self.mode == Mode::Browse && self.pinned.contains(path) {
            lead.push(icons::span("★ "));
        }
        if path.as_os_str().is_empty() {
            lead.push(Span::styled("Drives", theme::HERE_PATH));
        }
        for span in lead {
            x += span.content.width() as u16;
            spans.push(span);
        }
        let rest = Rect {
            x,
            width: area.right().saturating_sub(x),
            ..area
        };
        let (crumbs, targets) = search_location(path, rest);
        spans.extend(crumbs);
        self.hits.crumbs = targets;
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    /// The spinner's next frame while `scanning`, a blank otherwise.
    pub(super) fn spinner(&mut self, scanning: bool) -> char {
        if !scanning {
            return ' ';
        }
        self.frame_count = self.frame_count.wrapping_add(1);
        SPINNER[(self.frame_count / 4) as usize % SPINNER.len()]
    }

    /// Records the rows of `area` as naming `paths`, one each from the top,
    /// so a click on one goes there.
    fn record_paths(&mut self, area: Rect, paths: impl IntoIterator<Item = PathBuf>) {
        for (row, path) in paths.into_iter().take(area.height as usize).enumerate() {
            self.hits
                .paths
                .push((Rect::new(area.x, area.y + row as u16, area.width, 1), path));
        }
    }

    /// The prompt for naming a favorite, over the bottom border where the key
    /// hints were, so the list and the folder being named stay in view.
    fn render_naming(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        let Some((path, text)) = &self.naming else {
            return;
        };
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

    /// A search: the list of matches, and the selected folder's contents
    /// beside it.
    fn render_search(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        let mode = self.mode;
        let (list_area, preview_area) = with_preview(area);
        if let Some(preview_area) = preview_area {
            let dir = self.preview_target();
            self.render_preview(preview_area, frame, dir.as_deref());
        }

        // Shift-Tab is named by where it leads, as Tab is in browse.
        let shift_tab = format!("S-Tab: {}", next_search(mode).label());
        // Left widens the search to the folder above, named so the reader
        // knows where it leads before pressing it. Left out at the top.
        let left = self.root.parent().map(|parent| {
            let name = parent.file_name().map_or_else(
                || parent.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            format!("Left: {name}")
        });
        let mut hints = vec!["Tab: browse", "^Space/F1: keys", &shift_tab, "Enter: cd"];
        hints.extend(left.as_deref());
        hints.extend([
            "Right: browse it",
            "^S: favorites",
            "Esc: clear/exit",
            "^P: actions",
            "^B: pin",
            "F5: refresh",
        ]);
        let [prompt_area, info_area, header_area, rows_area] =
            self.draw_frame(frame, list_area, (mode, false), &hints);
        draw_prompt(frame, prompt_area, &self.query);

        let (scanning, truncated) = {
            let source = self.source();
            (source.scanning(), source.truncated())
        };
        let spinner = self.spinner(scanning);
        let source = self.sources[mode_index(mode)]
            .as_mut()
            .expect("current source");
        let snapshot = source.matcher.snapshot();
        let count = source.count();
        let total = snapshot.item_count();
        let mut info = vec![Span::styled(
            format!("{spinner} {count}/{total} "),
            theme::INFO,
        )];
        // A list that stopped early looks complete otherwise, and the reader
        // would take a missing folder for one that is not there.
        if truncated {
            info.push(Span::styled(
                "stopped at scan_limit, ^A: collect the rest ",
                theme::NOTICE_BAD,
            ));
        }
        draw_info(frame, info_area, info);

        // The buttons walk the places the search has started from, so they
        // belong on every mode that has a scan root, not only on browse. The
        // path a scan started from is also the way out of it: clicking a
        // step above the current one searches from there instead.
        let root = self.root.clone();
        let available = [
            self.roots.can_step(false),
            self.roots.can_step(true),
            root.parent().is_some(),
        ];
        self.draw_location(frame, header_area, available, &root);

        let source = self.sources[mode_index(mode)]
            .as_mut()
            .expect("current source");
        if let Some(error) = source.scan_error() {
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
        // Only once the scan is over: until then a match may still arrive.
        // Drawn as text, not as rows, so nothing here can be selected or
        // clicked and the list's rows keep their numbers.
        if count == 0 && !scanning && !self.query.is_empty() {
            let lines = no_match_lines(&self.query, &root, mode, rows_area.width as usize);
            frame.render_widget(Paragraph::new(lines), rows_area);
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
        let snapshot = source.matcher.snapshot();
        let pattern = snapshot.pattern().column_pattern(0);
        let mut indices = Vec::new();
        let items: Vec<ListItem> = (first..last)
            .filter_map(|idx| source.visible(idx).map(|item| (idx, item)))
            .map(|(idx, item)| {
                match_positions(pattern, &item, &mut self.highlighter, &mut indices);
                let current = idx == selected;
                let marks = RowMarks {
                    icons: self.config.icons,
                    favorite: self.pinned.contains(&item.data.output_path(mode)),
                    inside: false,
                };
                let icon = marks.prefix(&item.data.display, mode != Mode::Files);
                // The name at the end is what tells the rows apart, so a
                // path too long for the row loses its start instead.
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
        self.hits.rows = ListArea::new(rows_area, first as usize, count as usize);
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

    /// The arrangement of browse's locations row, shared with the tree:
    /// back, forward and up as browse can take them, and where it is.
    pub(super) fn draw_browse_location(&mut self, frame: &mut ratatui::Frame, area: Rect) {
        let browser = self.browser();
        let available = [
            browser.has_history(false),
            browser.has_history(true),
            browser.parent_dir().is_some(),
        ];
        let cwd = browser.cwd.clone();
        self.draw_location(frame, area, available, &cwd);
    }

    /// Miller columns: parent, current directory, selected entry's contents.
    /// The arrangement predates every terminal file manager; Finder's column
    /// view and ranger use it too.
    fn render_browse(&mut self, area: Rect, frame: &mut ratatui::Frame) {
        // Tab goes back to whichever search was used last, so the hint names
        // it rather than leaving the reader to remember.
        let tab = format!("Tab: {}", self.search_mode.label());
        let hints = [
            &tab,
            "S-Tab: tree",
            "^Space/F1: keys",
            "Enter: cd",
            "Left: up",
            "Right: enter",
            "^←/→: history",
            "^P: actions",
            "^B: pin",
        ];
        let [prompt_area, info_area, header_area, columns_area] =
            self.draw_frame(frame, area, (Mode::Browse, false), &hints);
        self.draw_browse_location(frame, header_area);

        let root = self.root.clone();
        let browser = self.browser.get_or_insert_with(|| Browser::new(root));
        // What the filter applies to is the folder named on the path row just
        // below, so repeating it here only crowded the line being typed on.
        draw_prompt(frame, prompt_area, &browser.filter);
        let shown = browser.rows().len();
        let total = browser.items().len();
        draw_info(
            frame,
            info_area,
            vec![Span::styled(format!("  {shown}/{total} "), theme::INFO)],
        );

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

        let icons = self.config.icons;
        let pinned = &self.pinned;
        // Parent column: the directory we are in is marked. Above the top of a
        // drive it lists the drives.
        let parent_dir = browser.parent_dir();
        let mut parent_paths = Vec::new();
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
                    item_row(
                        item,
                        current,
                        true,
                        &[],
                        parent_area.width as usize,
                        RowMarks {
                            icons,
                            favorite: item.is_dir
                                && parent_dir.as_ref().is_some_and(|parent| {
                                    pinned.contains(&parent.join(&item.name))
                                }),
                            // This row is the directory the middle column is
                            // listing, and the only one on screen truly open.
                            inside: current,
                        },
                    )
                })
                .collect();
            if let Some(parent) = &parent_dir {
                parent_paths.extend(
                    items
                        .iter()
                        .skip(first)
                        .take(height)
                        .map(|item| parent.join(&item.name)),
                );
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
                item_row(
                    item,
                    i == selected,
                    false,
                    &row.hits,
                    current_area.width as usize,
                    RowMarks {
                        icons,
                        favorite: item.is_dir && pinned.contains(&browser.cwd.join(&item.name)),
                        inside: false,
                    },
                )
            })
            .collect();
        frame.render_widget(List::new(rows), current_area);
        if let Some(blank) = browser.blank() {
            draw_blank(frame, current_area, blank);
        }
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
        // asked for in the update phase and read on the preview's own thread,
        // so drawing never touches the disk; until it is asked for the column
        // is simply blank.
        let dir = browser
            .selected_item()
            .filter(|item| item.is_dir)
            .map(|item| browser.cwd.join(&item.name));
        let mut preview_paths = Vec::new();
        if let Some(dir) = dir
            && let Some(listing) = self.preview.listing(&dir)
        {
            // Set in as the rows of browse are, and as the column beside it.
            if let Some(note) = listing_note(listing) {
                draw_blank(frame, preview_area, &note);
            }
            let items: &[browse::Item] = match listing {
                Listing::Ready(items) => items,
                _ => &[],
            };
            preview_paths.extend(
                items
                    .iter()
                    .take(preview_area.height as usize)
                    .map(|item| dir.join(&item.name)),
            );
            let rows: Vec<ListItem> = items
                .iter()
                .take(preview_area.height as usize)
                .map(|item| {
                    let (name, is_dir) = (item.label(), item.is_dir);
                    browse_row(
                        &name,
                        is_dir,
                        false,
                        true,
                        &[],
                        preview_area.width as usize,
                        RowMarks {
                            icons,
                            favorite: is_dir && pinned.contains(&dir.join(&item.name)),
                            inside: false,
                        },
                    )
                })
                .collect();
            if !rows.is_empty() {
                frame.render_widget(List::new(rows), preview_area);
            }
        }
        self.hits.rows = ListArea::new(current_area, first, shown);
        self.record_paths(parent_area, parent_paths);
        self.record_paths(preview_area, preview_paths);
    }

    /// The directory whose contents the preview pane should show.
    ///
    /// Told from what the lists already know, without asking the disk, since
    /// drawing calls it too: browse and the tree read each entry's kind with
    /// its folder, and every search lists folders, or files whose folder it
    /// hands back. A folder that has gone since is reported by the preview.
    pub(super) fn preview_target(&mut self) -> Option<PathBuf> {
        if self.in_tree() {
            let node = self.shown_tree().selected_node();
            return (node.is_dir && !node.path.as_os_str().is_empty()).then(|| node.path.clone());
        }
        if self.mode == Mode::Browse {
            let browser = self.browser();
            return browser
                .selected_item()
                .filter(|item| item.is_dir)
                .map(|item| browser.cwd.join(&item.name));
        }
        let mode = self.mode;
        self.source()
            .selected_entry()
            .map(|entry| entry.output_path(mode))
    }

    /// Asks for the listing behind the preview pane.
    ///
    /// Called from the update phase and never from the drawing code, so a
    /// burst of scroll events asks once, for where it ends. The folder is
    /// read on the preview's thread (see `preview.rs`); a quick read is in
    /// by the time this returns, a slow one arrives on a later tick.
    /// Says whether what the pane shows changed, so the caller knows to redraw.
    pub(super) fn refresh_preview(&mut self) -> bool {
        let target = self.preview_target();
        self.preview.show(target)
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
                let shown = if shown.is_empty() { "." } else { &shown };
                // Cut from the start like the rows, so the folder being
                // listed is the part of the title that stays.
                format!(" {} ", tail(shown, area.width.saturating_sub(4) as usize))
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
        // Asked for in the update phase; blank for a frame while scrolling fast.
        let Some(listing) = self.preview.listing(dir) else {
            return;
        };
        if let Some(note) = listing_note(listing) {
            frame.render_widget(
                List::new([ListItem::new(Line::styled(note, theme::MUTED))]),
                inner,
            );
            return;
        }
        let Listing::Ready(names) = listing else {
            return;
        };
        let items: Vec<ListItem> = names
            .iter()
            .take(inner.height as usize)
            .map(|item| {
                let (name, is_dir) = (item.label(), item.is_dir);
                let style = if is_dir {
                    theme::PREVIEW_DIR
                } else {
                    Style::default()
                };
                let marks = RowMarks {
                    icons: self.config.icons,
                    favorite: is_dir && self.pinned.contains(&dir.join(&item.name)),
                    inside: false,
                };
                let icon = marks.prefix(&name, is_dir);
                ListItem::new(Line::from(vec![icons::span(icon), Span::raw(name)]).style(style))
            })
            .collect();
        let paths: Vec<PathBuf> = names
            .iter()
            .take(inner.height as usize)
            .map(|item| dir.join(&item.name))
            .collect();
        frame.render_widget(List::new(items), inner);
        self.record_paths(inner, paths);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_cursor_follows_wide_characters_and_stays_in_the_row() {
        use ratatui::backend::{Backend, TestBackend};
        let cursor = |width: u16, text: &str| {
            let mut terminal = ratatui::Terminal::new(TestBackend::new(width, 1)).unwrap();
            terminal
                .draw(|frame| draw_prompt(frame, frame.area(), text))
                .unwrap();
            terminal.backend_mut().get_cursor_position().unwrap().x
        };
        // Two columns for each of these, after "> ".
        assert_eq!(cursor(20, "ab"), 4);
        assert_eq!(cursor(20, "日本"), 6);
        // A query longer than the row leaves the cursor on its last column.
        assert_eq!(cursor(5, "日本語"), 4);
    }
    use ratatui::style::Color;

    #[test]
    fn favorite_marker_stays_yellow_and_preserves_matches_without_nerd_icons() {
        use ratatui::buffer::Buffer;
        use ratatui::widgets::Widget;
        for icons in [false, true] {
            for current in [false, true] {
                let area = Rect::new(0, 0, 24, 1);
                let mut buffer = Buffer::empty(area);
                let marks = RowMarks {
                    icons,
                    favorite: true,
                    inside: false,
                };
                let item = browse_row("日本語", true, current, false, &[1], 24, marks);
                List::new(vec![item]).render(area, &mut buffer);
                assert_eq!(buffer[(2, 0)].symbol(), "★");
                assert_eq!(buffer[(2, 0)].fg, Color::Indexed(220));
                let name_x = 2 + "★ ".width() as u16;
                assert_eq!(buffer[(name_x, 0)].symbol(), "日");
                assert_eq!(buffer[(name_x + 2, 0)].symbol(), "本");
                assert_eq!(buffer[(name_x + 2, 0)].fg, theme::MATCH.fg.unwrap());
                if current {
                    assert_eq!(buffer[(2, 0)].bg, theme::CURRENT.bg.unwrap());
                }
                for width in 2..12 {
                    let mut buffer = Buffer::empty(area);
                    List::new(vec![browse_row(
                        "日本語の名前",
                        true,
                        current,
                        false,
                        &[],
                        width,
                        marks,
                    )])
                    .render(area, &mut buffer);
                    for x in width as u16..area.width {
                        assert_eq!(buffer[(x, 0)].symbol(), " ");
                    }
                }
            }
        }
    }

    #[test]
    fn only_the_directory_being_listed_gets_the_open_folder_icon() {
        let marks = |inside| RowMarks {
            icons: true,
            favorite: false,
            inside,
        };
        // The folder the middle column is listing is the one actually open.
        assert_eq!(marks(true).prefix("work", true), icons::OPEN_FOLDER);
        // Everything else, selected or not, is just a folder named in a list.
        assert_ne!(marks(false).prefix("work", true), icons::OPEN_FOLDER);
        // Files are unaffected, and a pin still wins over both.
        assert_ne!(marks(true).prefix("notes.txt", false), icons::OPEN_FOLDER);
        assert_eq!(
            RowMarks {
                icons: true,
                favorite: true,
                inside: true,
            }
            .prefix("work", true),
            "★ "
        );
    }

    #[test]
    fn only_the_focused_column_carries_the_selection_background() {
        let marks = RowMarks {
            icons: false,
            favorite: false,
            inside: false,
        };
        use ratatui::buffer::Buffer;
        use ratatui::widgets::Widget;

        // (background of the name cell, pointer glyph) as actually drawn.
        let drawn = |current: bool, side: bool| {
            let area = Rect::new(0, 0, 20, 1);
            let mut buffer = Buffer::empty(area);
            let item = browse_row("work", true, current, side, &[], 20, marks);
            List::new(vec![item]).render(area, &mut buffer);
            (
                buffer[(4, 0)].bg,
                buffer[(0, 0)].symbol().to_string(),
                buffer[(4, 0)].fg,
            )
        };

        // The middle column owns the cursor: a background and the pointer bar.
        let (bg, pointer, _) = drawn(true, false);
        assert_eq!(bg, Color::Indexed(236));
        assert_eq!(pointer, "▌");

        // A side column marks the same directory without either, so the two
        // highlighted rows on screen cannot be mistaken for each other.
        let (bg, pointer, fg) = drawn(true, true);
        assert_eq!(bg, Color::Reset);
        assert_eq!(pointer, " ");
        assert_eq!(fg, theme::HERE.fg.unwrap());

        // An ordinary side row stays muted.
        let (bg, _, fg) = drawn(false, true);
        assert_eq!(bg, Color::Reset);
        assert_eq!(fg, theme::SIDE_DIR.fg.unwrap());
    }

    #[test]
    fn a_notice_is_told_apart_from_the_permanent_key_hints() {
        const HINTS: &str = " Tab: browse  Enter: cd ";
        let style_of = |line: &Line<'static>| line.spans[0].style;

        // With nothing to say the bar is furniture, drawn like the border.
        let idle = footer_line(&Notice::default(), HINTS, 80);
        assert_eq!(style_of(&idle), theme::BORDER);
        assert_eq!(idle.spans[0].content, HINTS);

        // A confirmation has to stand out from that furniture, or it reads as
        // more of it and goes unnoticed.
        let mut notice = Notice::default();
        notice.flash("Opened: report.xlsx".into());
        let done = footer_line(&notice, HINTS, 80);
        assert_eq!(style_of(&done), theme::NOTICE);
        assert_ne!(style_of(&done), theme::BORDER);

        // A failure is marked apart from a confirmation again.
        notice.problem("Cannot open x: denied".into());
        assert_eq!(
            style_of(&footer_line(&notice, HINTS, 80)),
            theme::NOTICE_BAD
        );
    }

    #[test]
    fn icon_color_survives_selection_without_changing_filename_or_background() {
        use ratatui::buffer::Buffer;
        use ratatui::widgets::Widget;

        for current in [false, true] {
            let area = Rect::new(0, 0, 24, 1);
            let mut buffer = Buffer::empty(area);
            let item = browse_row(
                "表.xlsx",
                false,
                current,
                false,
                &[0],
                24,
                RowMarks {
                    icons: true,
                    favorite: false,
                    inside: false,
                },
            );
            List::new(vec![item]).render(area, &mut buffer);
            let icon = &buffer[(2, 0)];
            assert_eq!(icon.fg, Color::Indexed(71));
            let filename_x = 2 + icons::prefix("表.xlsx", false, true).width() as u16;
            assert_eq!(buffer[(filename_x, 0)].fg, theme::MATCH.fg.unwrap());
            assert_eq!(
                buffer[(filename_x + 2, 0)].fg,
                if current {
                    theme::CURRENT.fg.unwrap()
                } else {
                    Color::Reset
                }
            );
            if current {
                assert_eq!(icon.bg, theme::CURRENT.bg.unwrap());
            }
        }
    }

    #[test]
    fn browse_icons_preserve_highlights_and_fit_narrow_columns() {
        use ratatui::buffer::Buffer;
        use ratatui::widgets::Widget;

        for enabled in [false, true] {
            let area = Rect::new(0, 0, 24, 1);
            let mut buffer = Buffer::empty(area);
            let item = browse_row(
                "日本.rs",
                false,
                false,
                false,
                &[1],
                24,
                RowMarks {
                    icons: enabled,
                    favorite: false,
                    inside: false,
                },
            );
            List::new(vec![item]).render(area, &mut buffer);
            let offset = if enabled {
                icons::prefix("日本.rs", false, true).width()
            } else {
                0
            };
            assert_eq!(buffer[(2 + offset as u16, 0)].symbol(), "日");
            let matched = &buffer[(4 + offset as u16, 0)];
            assert_eq!(matched.symbol(), "本");
            assert_eq!(matched.fg, theme::MATCH.fg.unwrap());
        }

        for width in 2..12 {
            let area = Rect::new(0, 0, 20, 1);
            let mut buffer = Buffer::empty(area);
            let item = browse_row(
                "日本語の名前.rs",
                false,
                false,
                false,
                &[],
                width,
                RowMarks {
                    icons: true,
                    favorite: false,
                    inside: false,
                },
            );
            List::new(vec![item]).render(area, &mut buffer);
            for x in width as u16..area.width {
                assert_eq!(buffer[(x, 0)].symbol(), " ", "overflow at width {width}");
            }
        }
    }
}
