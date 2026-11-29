//! Fitting text into a number of terminal columns: cut at the end, at the
//! start, or in the middle. Widths are display widths, so a Japanese name is
//! never cut through the middle of a cell.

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
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width - 1 {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push('…');
    out
}

/// The end of `text` that fits in `width` columns, led by an ellipsis when
/// something was cut. The name at the end of a path is the part that says
/// which item the actions run on, so that is the end that is kept.
pub fn tail(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    let mut kept = String::new();
    let mut used = 1;
    for ch in text.chars().rev() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        kept.insert(0, ch);
    }
    format!("…{kept}")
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
    let mut kept = 0;
    let mut used = 1;
    for ch in rest.chars().rev() {
        let w = ch.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        kept += 1;
    }
    let rest_chars = rest.chars().count();
    let dropped = rest_chars - kept;
    let tail: String = rest.chars().skip(dropped).collect();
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
