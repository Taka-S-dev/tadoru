//! The top of the screen: the tabs and list buttons on the border, and the
//! navigation buttons and path on the row below.

use std::path::{Path, PathBuf};

use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::Span;
use unicode_width::UnicodeWidthStr;

use super::{MODE_ORDER, Nav};
use crate::Mode;
use crate::ui::text::tail;
use crate::ui::theme;

/// The three buttons, greyed out where there is nowhere to go.
pub(super) fn nav_buttons(
    area: Rect,
    available: [bool; 3],
) -> (Vec<Span<'static>>, Vec<(Rect, Nav)>, u16) {
    let limit = area.right();
    let mut x = area.x;
    let mut spans = Vec::new();
    let mut targets = Vec::new();
    for ((nav, glyph), enabled) in Nav::BUTTONS.iter().zip(available) {
        spans.push(Span::styled(
            *glyph,
            if enabled {
                theme::HEADER
            } else {
                theme::BORDER
            },
        ));
        if enabled && x + Nav::WIDTH <= limit {
            targets.push((Rect::new(x, area.y, Nav::WIDTH, 1), *nav));
        }
        x += Nav::WIDTH;
    }
    spans.push(Span::raw(" "));
    (spans, targets, x + 1)
}

/// A folder as a breadcrumb: the scan root in a search, the folder shown in
/// browse and the tree. Paired with where each step drawn can be clicked.
/// The last segment is bold, so the folder a search covers can be found in
/// the header at a glance.
///
/// A path too long for the row keeps its drive and as many steps from the
/// end as fit, with an ellipsis for the steps between: the folder in view is
/// the one the row is there to show, so it is the last to go.
pub(super) fn search_location(
    path: &Path,
    area: Rect,
) -> (Vec<Span<'static>>, Vec<(Rect, PathBuf)>) {
    let limit = area.width as usize;
    let crumbs = crumb_spans(path);
    let whole: usize = crumbs.iter().map(|(span, _)| span.content.width()).sum();
    let shown = if whole <= limit {
        crumbs
    } else {
        shortened(crumbs, limit)
    };
    let mut x = area.x;
    let mut spans = Vec::new();
    let mut targets = Vec::new();
    for (span, dir) in shown {
        let width = span.content.width() as u16;
        // Whatever still runs past the row is clipped, and the part that is
        // not drawn must not answer clicks.
        if let Some(dir) = dir
            && x + width <= area.right()
        {
            targets.push((Rect::new(x, area.y, width, 1), dir));
        }
        x += width;
        spans.push(span);
    }
    (spans, targets)
}

/// `crumbs`, too wide for `limit` columns, as the root, an ellipsis and the
/// longest run of trailing steps that fits. When not even the last step fits
/// beside the root, the last step alone, cut from its start.
fn shortened(
    mut crumbs: Vec<(Span<'static>, Option<PathBuf>)>,
    limit: usize,
) -> Vec<(Span<'static>, Option<PathBuf>)> {
    let separator = std::path::MAIN_SEPARATOR.to_string();
    let mut lead = vec![crumbs[0].clone()];
    if !crumbs[0].0.content.ends_with(std::path::MAIN_SEPARATOR) {
        lead.push((Span::styled(separator.clone(), theme::TRAIL), None));
    }
    lead.push((Span::styled("…", theme::TRAIL), None));
    lead.push((Span::styled(separator, theme::TRAIL), None));
    let lead_width: usize = lead.iter().map(|(span, _)| span.content.width()).sum();
    let mut kept = 0;
    let mut used = lead_width;
    for (span, _) in crumbs.iter().skip(1).rev() {
        let width = span.content.width();
        if used + width > limit {
            break;
        }
        used += width;
        kept += 1;
    }
    // The lead already ends in a separator, so the run starts on a step.
    let mut start = crumbs.len() - kept;
    while start < crumbs.len() && crumbs[start].1.is_none() {
        start += 1;
    }
    if start >= crumbs.len() {
        let (span, dir) = crumbs.pop().expect("a path has at least one step");
        let cut = tail(&span.content, limit);
        return vec![(Span::styled(cut, span.style), dir)];
    }
    lead.extend(crumbs.drain(start..));
    lead
}

/// Each step of `path` paired with the directory it stands for, root first.
pub(super) fn breadcrumb(path: &Path) -> Vec<(String, PathBuf)> {
    let mut dirs: Vec<&Path> = path.ancestors().collect();
    dirs.reverse();
    dirs.into_iter()
        .map(|dir| {
            let text = match dir.file_name() {
                Some(name) => name.to_string_lossy().into_owned(),
                // The root has no file name, so it prints whole: "C:\" or "/".
                None => dir.display().to_string(),
            };
            (text, dir.to_path_buf())
        })
        .collect()
}

/// The path as spans, each paired with the directory it leads to.
///
/// The trailing segment is the one being looked at, so it is white and bold
/// while the trail above it stays grey; a path that reads as one flat string
/// is easy to overlook next to the mode tabs.
pub(super) fn crumb_spans(path: &Path) -> Vec<(Span<'static>, Option<PathBuf>)> {
    let crumbs = breadcrumb(path);
    let last = crumbs.len().saturating_sub(1);
    let mut spans: Vec<(Span<'static>, Option<PathBuf>)> = Vec::new();
    for (index, (text, dir)) in crumbs.into_iter().enumerate() {
        if index > 0
            && !spans
                .last()
                .is_some_and(|(span, _)| span.content.ends_with(std::path::MAIN_SEPARATOR))
        {
            spans.push((
                Span::styled(std::path::MAIN_SEPARATOR.to_string(), theme::TRAIL),
                None,
            ));
        }
        let style = if index == last {
            theme::HERE_PATH
        } else {
            theme::TRAIL
        };
        spans.push((Span::styled(text, style), Some(dir)));
    }
    spans
}

/// A tab on the top border: a mode, and for browse which way it is drawn,
/// true for the tree.
pub(super) type Tab = (Mode, bool);

/// Every search, then browse as columns and as a tree. The tree is a tab of
/// its own so that it can be seen, and reached, without the key panel.
pub(super) fn tabs() -> Vec<Tab> {
    MODE_ORDER
        .iter()
        .filter(|m| !matches!(m, Mode::Recent | Mode::Favorites))
        .map(|&m| (m, false))
        .chain([(Mode::Browse, true)])
        .collect()
}

pub(super) fn tab_label((mode, tree): Tab) -> &'static str {
    if tree { "tree" } else { mode.label() }
}

/// What is drawn before a tab's label, after the one before it.
///
/// The two searches share a bracket and browse has its own: Shift-Tab steps
/// within a bracket and Tab goes across, and four tabs in one row would read
/// as four of the same kind.
pub(super) fn tab_separator(tab: Tab) -> &'static str {
    if tab == (Mode::Browse, false) {
        "]  ["
    } else {
        "|"
    }
}

/// Where each tab's label starts and ends, counted in columns from the first
/// label. Clicking goes by it; `mode_tabs` lays the labels out the same way,
/// and the tests of clicks on the tabs keep the two in step.
pub(super) fn tab_offsets() -> Vec<(Tab, u16, u16)> {
    let mut offsets = Vec::new();
    let mut x = 0;
    for (i, tab) in tabs().into_iter().enumerate() {
        if i > 0 {
            x += tab_separator(tab).len() as u16;
        }
        let end = x + tab_label(tab).len() as u16;
        offsets.push((tab, x, end));
        x = end;
    }
    offsets
}

/// The lists that open over the screen, as buttons after the tabs, each
/// with its icon: the star the rows mark favorites with, and a clock for the
/// recent places. They sit outside the brackets so they read
/// as lists rather than as more tabs. Ctrl-S and Ctrl-R do the same from the
/// keyboard. The icons are plain Unicode, so they show without a Nerd Font.
pub(super) const PLACE_BUTTONS: [(Mode, &str, &str); 2] = [
    (Mode::Favorites, "★ ", "favorites"),
    (Mode::Recent, "◷ ", "recent"),
];

/// Where each button starts and ends, counted in columns from the first tab
/// label, leaving out any that would run into the border's corner at `width`.
/// Drawing and clicking both go by it. The buttons are the last thing on the
/// border, so a narrow screen loses them and keeps the tabs.
pub(super) fn place_buttons(width: u16) -> Vec<(Mode, u16, u16)> {
    // After the closing bracket and a gap the width of the one between tabs.
    let mut x = tab_offsets().last().map_or(0, |&(_, _, end)| end) + 3;
    let mut buttons = Vec::new();
    for (i, (mode, icon, label)) in PLACE_BUTTONS.into_iter().enumerate() {
        if i > 0 {
            x += 2;
        }
        let end = x + (icon.width() + label.width()) as u16;
        // The first label sits at column 2 of the box, and the corner takes
        // the last column.
        if end + 3 > width {
            break;
        }
        buttons.push((mode, x, end));
        x = end;
    }
    buttons
}

/// The tabs, `[dirs|files]  [browse|tree]`, drawn on the top border with the
/// one shown underlined, then the buttons for the lists of places with the
/// open one underlined. Recent and favorites are not screens but lists that
/// open over one, so they are buttons rather than tabs.
pub(super) fn mode_tabs(shown: Tab, open: Option<Mode>, width: u16) -> Vec<Span<'static>> {
    let mut header: Vec<Span> = vec![Span::styled("[", theme::HEADER)];
    for (i, tab) in tabs().into_iter().enumerate() {
        if i > 0 {
            header.push(Span::styled(tab_separator(tab), theme::HEADER));
        }
        let style = if tab == shown {
            theme::HEADER.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            theme::HEADER
        };
        header.push(Span::styled(tab_label(tab), style));
    }
    header.push(Span::styled("]", theme::HEADER));
    for (mode, ..) in place_buttons(width) {
        header.push(Span::styled("  ", theme::HEADER));
        let (_, icon, label) = PLACE_BUTTONS
            .into_iter()
            .find(|&(m, ..)| m == mode)
            .expect("a drawn button is one of the two");
        let style = if open == Some(mode) {
            theme::HEADER.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            theme::HEADER
        };
        header.push(Span::styled(icon, theme::HEADER));
        header.push(Span::styled(label, style));
    }
    header.push(Span::styled(" ", theme::HEADER));
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_spans_bold_the_last_segment() {
        #[cfg(windows)]
        let (path, parent) = (r"C:\Users\example\tadoru", r"C:\Users\example");
        #[cfg(not(windows))]
        let (path, parent) = ("/home/example/tadoru", "/home/example");

        // The pieces still read as the path, so nothing is lost by splitting it.
        let wide = Rect::new(0, 0, 200, 1);
        let (spans, clickable) = search_location(Path::new(path), wide);
        let joined: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(joined, path);

        // Every step of a path that fits can be clicked, in the search modes
        // as well as in browse, which is how a scan moves up a level. Counted
        // from the steps themselves rather than from the text: on Linux the
        // root step is a lone "/", which reads like a separator but is not.
        let steps: Vec<PathBuf> = crumb_spans(Path::new(path))
            .into_iter()
            .filter_map(|(_, dir)| dir)
            .collect();
        let targets: Vec<PathBuf> = clickable.iter().map(|(_, dir)| dir.clone()).collect();
        assert_eq!(targets, steps);
        let narrow = search_location(Path::new(path), Rect::new(0, 0, 4, 1)).1;
        assert!(narrow.len() < clickable.len());

        // Only the folder in view is emphasised; the trail stays quiet.
        let bold: Vec<String> = spans
            .iter()
            .filter(|s| s.style.add_modifier.contains(Modifier::BOLD))
            .map(|s| s.content.to_string())
            .collect();
        assert_eq!(bold, vec!["tadoru".to_string()]);

        // Every step points at the directory it names, so a click can go there.
        let targets: Vec<PathBuf> = crumb_spans(Path::new(path))
            .into_iter()
            .filter_map(|(_, dir)| dir)
            .collect();
        assert_eq!(targets.last().unwrap(), Path::new(path));
        assert_eq!(targets[targets.len() - 2], Path::new(parent));
        assert!(targets.first().unwrap().parent().is_none());
    }
}
