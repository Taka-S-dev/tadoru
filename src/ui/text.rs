//! Fitting text into a number of terminal columns: cut at the end, at the
//! start, or in the middle. Widths are display widths, so a Japanese name is
//! never cut through the middle of a cell. What is kept is measured as a
//! whole string, as the screen lays it out, since a character can change the
//! width of the one before it (U+FE0F makes ❤ an emoji two columns wide).

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Trims `text` to `width` terminal columns, ending in an ellipsis when it does
/// not fit. Counts display width, so a Japanese name is not cut mid-cell.
pub fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.width() <= width {
        return text.to_string();
    }
    let end = text
        .char_indices()
        .map(|(at, ch)| at + ch.len_utf8())
        .take_while(|&end| text[..end].width() < width)
        .last()
        .unwrap_or(0);
    format!("{}…", &text[..end])
}

/// The end of `text` that fits in `width` columns, led by an ellipsis when
/// something was cut. The name at the end of a path is the part that says
/// which item the actions run on, so that is the end that is kept.
pub fn tail(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    format!("…{}", &text[kept_from(text, width.saturating_sub(1))..])
}

/// `text` cut to `width` columns from the front, since the end of a path is
/// what tells places apart, with `hits` (sorted char positions) moved to
/// match. A favorite's name, the `:name` before the two spaces, is kept
/// whole and the path after it is what gets cut.
pub fn keep_the_end(text: &str, hits: &[u32], width: usize) -> (String, Vec<u32>) {
    if text.width() <= width {
        return (text.to_string(), hits.to_vec());
    }
    let (head, rest) = match text.strip_prefix(':').and_then(|_| text.find("  ")) {
        Some(at) => text.split_at(at + 2),
        None => ("", text),
    };
    let head_chars = head.chars().count();
    let room = width.saturating_sub(head.width());
    // Kept from the end, leaving one column for the ellipsis.
    let from = kept_from(rest, room.saturating_sub(1));
    let dropped = rest[..from].chars().count();
    let tail = &rest[from..];
    let shown = format!("{head}…{tail}");
    // Positions in the head stay; in the tail they move left by the chars
    // dropped, less the one the ellipsis takes; in between they are gone.
    let moved = hits
        .iter()
        .filter_map(|&i| {
            let i = i as usize;
            if i < head_chars {
                Some(i as u32)
            } else if i >= head_chars + dropped {
                Some((i - dropped + 1) as u32)
            } else {
                None
            }
        })
        .collect();
    (shown, moved)
}

/// Where the longest end of `text` that fits in `width` columns starts.
fn kept_from(text: &str, width: usize) -> usize {
    text.char_indices()
        .rev()
        .map(|(at, _)| at)
        .take_while(|&at| text[at..].width() <= width)
        .last()
        .unwrap_or(text.len())
}

/// `text` cut to `width` columns in the middle, an ellipsis where the cut
/// is. A notice starts with what was done and ends with why, and both halves
/// are needed to read it, so the words in between are what go.
pub fn cut_middle(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let room = width - 1;
    // The start gets the odd column, as it is read first.
    let mut head = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w > room.div_ceil(2) {
            break;
        }
        used += w;
        head.push(ch);
    }
    let room = room - used;
    let mut tail = Vec::new();
    let mut used = 0;
    for ch in text.chars().rev() {
        let w = ch.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        tail.push(ch);
    }
    let tail: String = tail.into_iter().rev().collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_emoji_made_wide_by_its_selector_is_counted_as_drawn() {
        // U+2764 U+FE0F: one column by its chars, two as drawn.
        let heart = "a\\b\\\u{2764}\u{fe0f}x";
        for width in 1..heart.width() {
            assert!(tail(heart, width).width() <= width.max(1), "tail {width}");
            assert!(fit(heart, width).width() <= width, "fit {width}");
            let (shown, _) = keep_the_end(heart, &[], width);
            assert!(shown.width() <= width.max(1), "keep_the_end {width}");
        }
        assert_eq!(tail(heart, 4), "…\u{2764}\u{fe0f}x");
    }

    #[test]
    fn a_long_notice_keeps_what_happened_and_why() {
        assert_eq!(cut_middle("Opened it", 20), "Opened it");
        // Ten columns: five of the start, the ellipsis, four of the end.
        assert_eq!(cut_middle("Cannot open it: denied", 10), "Canno…nied");
        assert_eq!(cut_middle("Cannot open it: denied", 10).width(), 10);
        // A wide character that would straddle the limit is left out whole,
        // so the result never runs past the width.
        let cut = cut_middle("開けません: アクセスが拒否されました", 12);
        assert_eq!(cut, "開けま…した");
        assert!(cut.width() <= 12);
        let cut = cut_middle("開けません: アクセスが拒否されました", 11);
        assert_eq!(cut, "開け…ました");
        assert_eq!(cut.width(), 11);
        assert_eq!(cut_middle("anything", 0), "");
        assert_eq!(cut_middle("anything", 1), "…");
    }

    #[test]
    fn a_long_place_keeps_its_end_and_its_name_with_the_matches_moved() {
        // Fits: nothing changes.
        assert_eq!(keep_the_end("abc", &[0, 2], 10), ("abc".into(), vec![0, 2]));
        // Cut from the front, one column left for the ellipsis; a hit in the
        // dropped part goes, the rest move with the text.
        let (shown, hits) = keep_the_end("0123456789", &[1, 7, 9], 5);
        assert_eq!(shown, "…6789");
        assert_eq!(hits, [2, 4]);
        // The name of a favorite stays whole; its hits stay put.
        let (shown, hits) = keep_the_end(":work  C:\\a\\b\\work", &[1, 2, 14, 15], 12);
        assert_eq!(shown, ":work  …work");
        assert_eq!(hits, [1, 2, 8, 9]);
    }

    #[test]
    fn fit_trims_by_display_width() {
        assert_eq!(fit("docs", 10), "docs");
        assert_eq!(fit("devsense.composer-php", 10), "devsense.…");
        // Japanese names take two columns per character.
        assert_eq!(fit("画面録画", 8), "画面録画");
        assert_eq!(fit("画面録画", 7), "画面録…");
        assert_eq!(fit("anything", 0), "");
    }

    #[test]
    fn a_long_target_keeps_its_name_in_sight() {
        assert_eq!(tail("short", 10), "short");
        assert_eq!(tail(r"C:\work\project\report.xlsx", 12), "…report.xlsx");
        // Wide characters are counted by the columns they take.
        assert_eq!(tail("資料/日本語.txt", 11), "…日本語.txt");
    }
}
