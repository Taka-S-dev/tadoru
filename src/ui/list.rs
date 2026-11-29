//! Rows of a list: match highlighting, the window onto a long list, and the
//! scrollbar drawn over a border.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::theme;

/// Builds one row, colouring the characters at `indices` (sorted, char positions).
/// The current row gets fzf's pointer bar in the gutter.
pub fn highlight_line(current: bool, text: &str, indices: &[u32]) -> Line<'static> {
    let pointer = if current {
        Span::styled("▌ ", theme::POINTER)
    } else {
        Span::raw("  ")
    };
    let mut spans = vec![pointer];
    spans.extend(match_spans(text, indices));
    Line::from(spans)
}

/// `text` in runs, the characters at `indices` (sorted, char positions) coloured.
pub fn match_spans(text: &str, indices: &[u32]) -> Vec<Span<'static>> {
    let matched = theme::MATCH;
    let mut spans = Vec::new();
    let mut next = indices.iter().peekable();
    let mut run_start = 0;
    let mut run_hit = false;
    for (pos, (byte, _)) in text.char_indices().enumerate() {
        let hit = next.peek().is_some_and(|&&i| i as usize == pos);
        if hit {
            next.next();
        }
        if hit != run_hit && byte > run_start {
            let style = if run_hit { matched } else { Style::default() };
            spans.push(Span::styled(text[run_start..byte].to_string(), style));
            run_start = byte;
        }
        run_hit = hit;
    }
    if run_start < text.len() {
        let style = if run_hit { matched } else { Style::default() };
        spans.push(Span::styled(text[run_start..].to_string(), style));
    }
    spans
}

/// The row to draw first, given where the last frame started.
///
/// The window only moves when the selection would fall outside it, which is
/// how a list is normally read: the cursor travels to the edge and the rows
/// start moving only once it is there. Recomputing the start from the
/// selection alone glued the selection to the bottom row for good, once the
/// list was longer than the screen.
pub fn scroll_window(first: usize, selected: usize, count: usize, height: usize) -> usize {
    if height == 0 {
        return 0;
    }
    let first = first.min(count.saturating_sub(height));
    if selected < first {
        selected
    } else if selected >= first + height {
        selected + 1 - height
    } else {
        first
    }
}

/// First visible row that puts `focus` in the middle of a `height`-tall window.
///
/// The parent column is context, so the folders either side of the current one
/// matter as much as the row itself; pinning it to the last line hid them and
/// left the marker against the bottom edge. Near the ends of the list the
/// window stops rather than scrolling past them.
pub fn centred_scroll(focus: usize, len: usize, height: usize) -> usize {
    if height == 0 || len <= height {
        return 0;
    }
    focus
        .saturating_sub(height / 2)
        .min(len.saturating_sub(height))
}

/// Where a scrollbar's thumb goes, as its first row and its length, or
/// `None` when every row already fits.
///
/// The thumb reaches an end of the track only when the window reaches that
/// end of the list. Rounding alone parks it on the last row while rows are
/// still hidden below, which is the one thing a scrollbar must not say.
pub fn scroll_thumb(first: usize, count: usize, height: usize) -> Option<(usize, usize)> {
    if height == 0 || count <= height {
        return None;
    }
    let len = (height * height / count).max(1);
    let travel = height - len;
    let last = count - height;
    let first = first.min(last);
    let start = if first == 0 {
        0
    } else if first == last {
        travel
    } else {
        let start = (first * travel + last / 2) / last;
        // A track too short to leave a row between its ends has nowhere
        // else to put a position in the middle.
        if travel >= 2 {
            start.clamp(1, travel - 1)
        } else {
            start
        }
    };
    Some((start, len))
}

/// Draws the thumb over a column that already holds a vertical line, so the
/// line is the track and no row gives up a column of width to it.
pub fn draw_scroll_thumb(
    buffer: &mut ratatui::buffer::Buffer,
    x: u16,
    y: u16,
    height: u16,
    first: usize,
    count: usize,
) {
    let Some((start, len)) = scroll_thumb(first, count, height as usize) else {
        return;
    };
    for row in start..start + len {
        if let Some(cell) = buffer.cell_mut((x, y + row as u16)) {
            cell.set_symbol("┃").set_style(theme::SCROLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    #[test]
    fn the_parent_column_keeps_the_current_folder_off_the_edges() {
        // Short lists never scroll.
        assert_eq!(centred_scroll(0, 3, 10), 0);
        assert_eq!(centred_scroll(2, 3, 10), 0);
        // In a long list the row sits in the middle, with context either side.
        assert_eq!(centred_scroll(20, 100, 10), 15);
        // Near the start and the end the window stops instead of overshooting.
        assert_eq!(centred_scroll(1, 100, 10), 0);
        assert_eq!(centred_scroll(99, 100, 10), 90);
        // A zero-height column asks for nothing.
        assert_eq!(centred_scroll(5, 100, 0), 0);
    }

    #[test]
    fn the_cursor_walks_the_window_before_the_rows_start_moving() {
        // Ten rows on screen, forty in the list.
        let (count, height) = (40, 10);
        let mut first = 0;

        // Walking down: the rows hold still until the cursor reaches the last
        // line, then move one at a time.
        for selected in 0..height {
            first = scroll_window(first, selected, count, height);
            assert_eq!(first, 0, "moved early at {selected}");
        }
        first = scroll_window(first, height, count, height);
        assert_eq!(first, 1);

        // Now at the bottom of the window. Walking back up must bring the
        // cursor up the screen, not drag the rows with it: the start is kept
        // from the last frame, not recomputed from the selection.
        let mut selected = height;
        for step in 1..height {
            selected -= 1;
            let before = first;
            first = scroll_window(first, selected, count, height);
            assert_eq!(first, before, "rows moved at step {step}");
        }
        // Only once the cursor is on the first line do the rows follow.
        selected -= 1;
        first = scroll_window(first, selected, count, height);
        assert_eq!(first, 0);

        // A jump lands the target on screen rather than off it.
        assert_eq!(scroll_window(0, 39, count, height), 30);
        assert_eq!(scroll_window(30, 0, count, height), 0);
        // A list that shrank pulls the start back to where rows still exist.
        assert_eq!(scroll_window(30, 2, 20, height), 2);
        // One that now fits entirely starts at the top.
        assert_eq!(scroll_window(30, 2, 5, height), 0);
        // No room to draw anything is not a panic.
        assert_eq!(scroll_window(7, 3, count, 0), 0);
    }

    #[test]
    fn the_thumb_touches_an_end_only_when_the_list_does() {
        assert_eq!(scroll_thumb(0, 10, 10), None);
        assert_eq!(scroll_thumb(0, 40, 0), None);
        for height in [2, 3, 7, 10] {
            for count in height + 1..=120 {
                let last = count - height;
                let mut previous = 0;
                for first in 0..=last {
                    let (start, len) = scroll_thumb(first, count, height).unwrap();
                    let at = format!("{first}/{count} in {height}");
                    assert!(len >= 1 && start + len <= height, "{at}");
                    assert!(start >= previous, "thumb moved back at {at}");
                    previous = start;
                    if height - len >= 2 {
                        assert_eq!(start == 0, first == 0, "{at}");
                        assert_eq!(start + len == height, first == last, "{at}");
                    }
                }
            }
        }
    }

    fn pieces(line: &Line) -> Vec<(String, bool)> {
        line.spans
            .iter()
            .map(|s| {
                (
                    s.content.to_string(),
                    s.style.fg == Some(Color::Indexed(108)),
                )
            })
            .collect()
    }

    #[test]
    fn highlights_runs_of_matched_chars() {
        let line = highlight_line(true, "openssl", &[0, 1, 2]);
        assert_eq!(
            pieces(&line),
            vec![
                ("▌ ".into(), false),
                ("ope".into(), true),
                ("nssl".into(), false)
            ]
        );
    }

    #[test]
    fn highlights_scattered_and_multibyte_chars() {
        let line = highlight_line(false, r"ドキュメント\src", &[1, 7]);
        assert_eq!(
            pieces(&line),
            vec![
                ("  ".into(), false),
                ("ド".into(), false),
                ("キ".into(), true),
                ("ュメント\\".into(), false),
                ("s".into(), true),
                ("rc".into(), false)
            ]
        );
    }

    #[test]
    fn no_indices_means_plain_text() {
        let line = highlight_line(false, "docs", &[]);
        assert_eq!(
            pieces(&line),
            vec![("  ".into(), false), ("docs".into(), false)]
        );
    }
}
