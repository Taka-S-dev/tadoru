//! Lines and marks in ASCII, for terminals that draw them two columns wide.
//!
//! Unicode leaves the width of `─`, `★` and others to the context. ratatui
//! lays them out in one column, but a terminal set up for East Asian text may
//! use two, and each one then pushes the rest of its row along. The width
//! cannot be asked for: on Windows the console answers in place of the
//! terminal. Moving the cursor back after each one does not help either, as
//! the console passes the row on without the moves. So it is a setting.

use ratatui::buffer::Buffer;
use unicode_width::UnicodeWidthStr;

/// Replaces everything on the drawn screen whose width is in doubt with one
/// ASCII character. That includes characters in names, since a single one
/// that is too wide can wrap its row and move all the rows below.
pub fn apply(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        if let Some(plain) = plain(cell.symbol()) {
            cell.set_symbol(plain);
        }
    }
}

fn plain(symbol: &str) -> Option<&'static str> {
    // Nerd Font icons count as ambiguous too, but have their own setting.
    let icon = symbol.starts_with(|ch| ('\u{e000}'..='\u{f8ff}').contains(&ch));
    let wide = symbol.width_cjk() > symbol.width() || symbol.starts_with(is_ambiguous_letter);
    if symbol.is_ascii() || icon || !wide {
        return None;
    }
    Some(match symbol {
        "─" => "-",
        "│" | "┃" => "|",
        "╭" | "╮" | "╰" | "╯" | "├" | "└" => "+",
        "★" => "*",
        "▌" | "→" | "▶" => ">",
        "←" | "◀" => "<",
        "▲" => "^",
        "…" => "~",
        "·" => "-",
        _ => "?",
    })
}

/// The letters and accents East_Asian_Width.txt lists as ambiguous, which
/// `width_cjk` counts as one column all the same.
fn is_ambiguous_letter(ch: char) -> bool {
    matches!(
        ch,
        '\u{a8}' | '\u{aa}' | '\u{b4}' | '\u{b8}' | '\u{ba}' | '\u{c6}' | '\u{d0}'
            | '\u{d8}' | '\u{de}'..='\u{e1}' | '\u{e6}' | '\u{e8}'..='\u{ea}'
            | '\u{ec}'..='\u{ed}' | '\u{f0}' | '\u{f2}'..='\u{f3}' | '\u{f8}'..='\u{fa}'
            | '\u{fc}' | '\u{fe}' | '\u{101}' | '\u{111}' | '\u{113}' | '\u{11b}'
            | '\u{126}'..='\u{127}' | '\u{12b}' | '\u{131}'..='\u{133}' | '\u{138}'
            | '\u{13f}'..='\u{142}' | '\u{144}' | '\u{148}'..='\u{14b}' | '\u{14d}'
            | '\u{152}'..='\u{153}' | '\u{166}'..='\u{167}' | '\u{16b}' | '\u{1ce}' | '\u{1d0}'
            | '\u{1d2}' | '\u{1d4}' | '\u{1d6}' | '\u{1d8}' | '\u{1da}' | '\u{1dc}' | '\u{251}'
            | '\u{261}' | '\u{2c4}' | '\u{2c7}' | '\u{2c9}'..='\u{2cb}' | '\u{2cd}' | '\u{2d0}'
            | '\u{2d8}'..='\u{2db}' | '\u{2dd}' | '\u{2df}' | '\u{391}'..='\u{3a1}'
            | '\u{3a3}'..='\u{3a9}' | '\u{3b1}'..='\u{3c1}' | '\u{3c3}'..='\u{3c9}' | '\u{401}'
            | '\u{410}'..='\u{44f}' | '\u{451}' | '\u{207f}' | '\u{2113}' | '\u{2126}'
            | '\u{212b}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_could_be_drawn_too_wide_is_replaced() {
        assert_eq!(plain("★"), Some("*"));
        assert_eq!(plain("①"), Some("?"));
        for letter in ["é", "Ω", "я"] {
            assert_eq!(plain(letter), Some("?"), "{letter:?}");
        }
        for kept in ["a", "ñ", " ", "", "日", "ｱ", "\u{f07b}", "\u{2764}\u{fe0f}"] {
            assert_eq!(plain(kept), None, "{kept:?}");
        }
    }
}
