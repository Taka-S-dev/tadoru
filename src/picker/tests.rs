use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use nucleo::{Config as MatchConfig, Matcher};
use ratatui::Terminal;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::text::Line;
use ratatui::widgets::List;
use unicode_width::UnicodeWidthStr;

use super::header::{crumb_spans, search_location, tabs};
use super::input::ERASE_PAUSE;
use super::render::{RowMarks, browse_row, footer_line, list_dir};
use super::source::Source;
use super::tree_view::spread_marks;
use super::{
    Action, Nav, Picker, TICK_MS, browse_reveal, first_search, mode_index, next_search,
    opening_screen,
};
use crate::browse::Browser;
use crate::config::Config;
use crate::scan::Entry;
use crate::ui::theme;
use crate::{Mode, icons};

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

fn test_picker(root: PathBuf, mode: Mode) -> Picker {
    Picker {
        sources: std::array::from_fn(|_| None),
        browser: None,
        mode,
        query: String::new(),
        root,
        config: Config::default(),
        highlighter: Matcher::new(MatchConfig::DEFAULT.match_paths()),
        preview: None,
        frame_count: 0,
        notice_until: None,
        clicks_blocked_until: None,
        notice: None,
        pinned: crate::favorites::Index::default(),
        menu: None,
        naming: None,
        keys: None,
        tree_view: false,
        tree: None,
        tree_query: String::new(),
        tree_search: None,
        tree_search_root: PathBuf::new(),
        found: None,
        found_keep: false,
        found_marks: HashMap::new(),
        tree_rows: 20,
        tree_dirs: HashMap::new(),
        places: None,
        places_query: String::new(),
        mouse_places: (Rect::default(), 0, 0),
        browser_root: PathBuf::new(),
        search_mode: first_search(mode),
        unlimited: false,
        roots_back: Vec::new(),
        roots_forward: Vec::new(),
        mouse_rows: (Rect::default(), 0, 0),
        mouse_header: Rect::default(),
        mouse_nav: Vec::new(),
        mouse_crumbs: Vec::new(),
        mouse_modes_x: 0,
        mouse_paths: Vec::new(),
        last_click: None,
        after_action: crate::actions::Then::Stay,
        after_cd: None,
        last_erase: None,
    }
}

#[test]
fn double_click_enters_directory_and_filters_its_children() {
    use ratatui::backend::TestBackend;
    let root = std::env::temp_dir().join(format!("tadoru-double-click-{}", std::process::id()));
    std::fs::create_dir_all(root.join("C/ssl")).unwrap();
    std::fs::create_dir_all(root.join("C/other")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(100, 25)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let (area, _, _) = picker.mouse_rows;
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    };
    picker.handle_mouse(click);
    assert_eq!(picker.browser().cwd, root);
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        ..click
    });
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    picker.handle_mouse(click);
    assert_eq!(picker.browser().cwd, root.join("C"));
    for ch in "ssl".chars() {
        picker.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    assert_eq!(picker.browser().rows().len(), 1);
    assert_eq!(picker.browser().selected_path(), Some(root.join("C/ssl")));
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    // The path row names the folder being filtered, so the prompt does
    // not repeat it.
    assert!(!screen.contains("[Filter:"), "the label came back");
    let shown = root.join("C");
    assert!(
        screen.contains(&shown.display().to_string()),
        "the path row should name the folder being filtered"
    );
    drop(picker);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn switching_modes_restores_browse_location_selection_and_filter() {
    let root = std::env::temp_dir().join(format!("tadoru-mode-restore-{}", std::process::id()));
    std::fs::create_dir_all(root.join("ahktest")).unwrap();
    std::fs::create_dir_all(root.join("AWS")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().set_filter("AWS");
    let selected = picker.browser().selected_path();
    picker.toggle_browse();
    assert_eq!(picker.mode, Mode::Dirs);
    let source = picker.source();
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    picker.toggle_browse();
    assert_eq!(picker.browser().cwd, root);
    assert_eq!(picker.browser().filter, "AWS");
    assert_eq!(picker.browser().selected_path(), selected);
    drop(picker);
    std::fs::remove_dir_all(root).unwrap();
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
    let idle = footer_line(None, HINTS);
    assert_eq!(style_of(&idle), theme::BORDER);
    assert_eq!(idle.spans[0].content, HINTS);

    // A confirmation has to stand out from that furniture, or it reads as
    // more of it and goes unnoticed.
    let done = footer_line(Some("Opened: report.xlsx"), HINTS);
    assert_eq!(style_of(&done), theme::NOTICE);
    assert_ne!(style_of(&done), theme::BORDER);

    // A failure is marked apart from a confirmation again.
    for bad in ["Cannot open x: denied", "No available directory in history"] {
        assert_eq!(style_of(&footer_line(Some(bad), HINTS)), theme::NOTICE_BAD);
    }
}

#[test]
fn a_notice_reaches_the_screen_in_its_own_colour() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-notice-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();

    for (mode, expected) in [
        (Mode::Browse, theme::NOTICE_BAD),
        (Mode::Dirs, theme::NOTICE_BAD),
    ] {
        let mut picker = test_picker(root.clone(), mode);
        picker.notice = Some("Cannot open it: denied".into());
        let mut terminal = Terminal::new(TestBackend::new(90, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(Rect::new(0, 0, 90, 12), frame))
            .unwrap();

        // Find the message on the bottom border and check it is not drawn
        // in the same colour as the key hints it replaced.
        let buffer = terminal.backend().buffer();
        let bottom = 11;
        // Count in columns, not bytes: the border glyphs are multi-byte.
        let cells: Vec<&str> = (0..90).map(|x| buffer[(x, bottom)].symbol()).collect();
        let at = (0..cells.len() - 6)
            .find(|&x| cells[x..x + 6].concat() == "Cannot")
            .unwrap_or_else(|| panic!("{mode:?}: {}", cells.concat())) as u16;
        assert_eq!(buffer[(at, bottom)].fg, expected.fg.unwrap(), "{mode:?}");
        assert_ne!(buffer[(at, bottom)].fg, theme::BORDER.fg.unwrap());
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_scan_stops_at_the_limit_and_the_screen_says_so() {
    let root = crate::testing::temp_dir().join(format!("tadoru-limit-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..40 {
        std::fs::create_dir_all(root.join(format!("folder{i:02}"))).unwrap();
    }
    let config = Config {
        scan_limit: 10,
        ..Config::default()
    };

    let mut source = Source::start(Mode::Dirs, &root, &config, config.scan_limit);
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    let found = source.matcher.snapshot().item_count() as usize;
    assert!(source.truncated.load(Ordering::Acquire), "found {found}");
    // Workers stop as soon as one of them passes the ceiling, so a few
    // more can land first. What matters is that the walk ends early.
    assert!((10..40).contains(&found), "found {found}");

    // A short list must not look like the whole folder.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.config = config;
    picker.sources[mode_index(Mode::Dirs)] = Some(source);
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(90, 12)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(screen.contains("stopped at scan_limit"), "{screen}");

    // Without a ceiling the same folder comes back whole and says nothing.
    let plain = Config::default();
    let mut source = Source::start(Mode::Dirs, &root, &plain, plain.scan_limit);
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    assert_eq!(source.matcher.snapshot().item_count(), 40);
    assert!(!source.truncated.load(Ordering::Acquire));
    crate::testing::remove_tree(&root);
}

#[test]
fn a_short_list_can_be_collected_in_full_from_the_screen() {
    let root = crate::testing::temp_dir().join(format!("tadoru-collect-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..40 {
        std::fs::create_dir_all(root.join(format!("folder{i:02}"))).unwrap();
    }
    let config = Config {
        scan_limit: 10,
        ..Config::default()
    };
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.config = config;
    picker.query = "folder".into();
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    assert!(picker.source().truncated.load(Ordering::Acquire));

    // Without this the only way past the ceiling is to edit a file and
    // start the picker again, in the middle of looking for something.
    picker.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    assert_eq!(picker.source().matcher.snapshot().item_count(), 40);
    assert!(!picker.source().truncated.load(Ordering::Acquire));
    // The filter is still the one that was typed before asking.
    assert_eq!(picker.query, "folder");

    // The next mode entered collects in full too, without asking again.
    picker.mode = Mode::Files;
    picker.source().finish_scan();
    assert!(!picker.source().truncated.load(Ordering::Acquire));
    crate::testing::remove_tree(&root);
}

#[test]
fn a_list_longer_than_the_screen_shows_where_the_window_is() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-thumb-{}", std::process::id()));
    for i in 0..40 {
        std::fs::create_dir_all(root.join(format!("folder{i:02}"))).unwrap();
    }
    // Beside the long list, not in it: dirs searches the whole tree.
    let small =
        crate::testing::temp_dir().join(format!("tadoru-thumb-small-{}", std::process::id()));
    for i in 0..3 {
        std::fs::create_dir_all(small.join(format!("inner{i}"))).unwrap();
    }
    // Where the thumb was drawn, as (column, row).
    let thumb = |picker: &mut Picker| {
        let mut terminal = Terminal::new(TestBackend::new(90, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let mut cells = Vec::new();
        for y in 0..12 {
            for x in 0..90 {
                if buffer[(x, y)].symbol() == "┃" {
                    cells.push((x, y));
                }
            }
        }
        cells
    };
    let scanned = |picker: &mut Picker| {
        picker.source().finish_scan();
        while picker.source().matcher.tick(TICK_MS).running {}
    };
    // The rows sit below the prompt, the counts and the path, and above
    // the bottom border.
    let (top, bottom) = (4, 10);

    let mut dirs = test_picker(root.clone(), Mode::Dirs);
    scanned(&mut dirs);
    let mut browse = test_picker(root.clone(), Mode::Browse);
    for (name, picker) in [("dirs", &mut dirs), ("browse", &mut browse)] {
        let cells = thumb(picker);
        assert!(!cells.is_empty(), "{name}: no thumb");
        assert!(
            cells.iter().all(|&(x, _)| x == cells[0].0),
            "{name}: {cells:?}"
        );
        assert!(cells.iter().any(|&(_, y)| y == top), "{name}: {cells:?}");
        assert!(cells.iter().all(|&(_, y)| y < bottom), "{name}: {cells:?}");

        // At the last row the thumb reaches the bottom and leaves the top.
        if name == "dirs" {
            picker.source().selected = 39;
        } else {
            picker.browser().selected = 39;
        }
        let cells = thumb(picker);
        assert!(cells.iter().any(|&(_, y)| y == bottom), "{name}: {cells:?}");
        assert!(cells.iter().all(|&(_, y)| y > top), "{name}: {cells:?}");
    }

    // A list that fits has nothing hidden to point at.
    let mut dirs = test_picker(small.clone(), Mode::Dirs);
    scanned(&mut dirs);
    assert!(thumb(&mut dirs).is_empty());
    let mut browse = test_picker(small.clone(), Mode::Browse);
    assert!(thumb(&mut browse).is_empty());

    crate::testing::remove_tree(&root);
    crate::testing::remove_tree(&small);
}

#[test]
fn a_real_scan_hands_back_the_whole_path_it_found() {
    let root = crate::testing::temp_dir().join(format!("tadoru-roundtrip-{}", std::process::id()));
    let folder = root.join("outer").join("日本語 folder");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("note.txt");
    std::fs::write(&file, "x").unwrap();

    // Entries carry the name relative to the scan root, so what a mode
    // hands the shell is rebuilt rather than stored. It has to come back
    // byte for byte, including a name outside ASCII.
    let config = Config::default();
    for (mode, expected) in [(Mode::Dirs, folder.clone()), (Mode::Files, folder.clone())] {
        let mut source = Source::start(mode, &root, &config, config.scan_limit);
        source.finish_scan();
        let query = if mode == Mode::Files {
            "note.txt"
        } else {
            "日本語 folder"
        };
        source.set_query(query, false);
        while source.matcher.tick(TICK_MS).running {}
        let entry = source.selected_entry().expect("one match");
        // Files hand back the folder that holds the file.
        assert_eq!(entry.output_path(mode), expected, "{mode:?}");
    }
    crate::testing::remove_tree(&root);
}

#[test]
fn browse_opens_on_the_searched_folder_with_the_highlight_in_place() {
    let root = crate::testing::temp_dir().join(format!("tadoru-round-{}", std::process::id()));
    let inside = root.join("crypto");
    let nested = inside.join("aes");
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let file = nested.join("aes_core.c");
    std::fs::write(&file, "").unwrap();
    let pick = |p: &std::path::Path| Some(Entry::absolute(p.to_path_buf()));

    // A list of this folder says what to show; the other two do not.
    assert_eq!(
        browse_reveal(Mode::Dirs, pick(&inside)),
        Some(inside.clone())
    );
    assert_eq!(browse_reveal(Mode::Files, pick(&file)), Some(file.clone()));
    for mode in [Mode::Recent, Mode::Favorites] {
        assert_eq!(
            browse_reveal(mode, pick(&elsewhere)),
            None,
            "{mode:?} chose where browse opened"
        );
    }
    assert_eq!(browse_reveal(Mode::Dirs, None), None);

    // Shown in place: the folder searched stays on screen, with the row
    // that was highlighted still highlighted. Stepping into it instead
    // replaced the list the reader had just been reading.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    picker.toggle_browse();
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, root);
    let shown = picker.browser().selected_path();
    assert!(
        shown.is_some_and(|p| p.starts_with(&root)),
        "nothing selected"
    );

    // A highlight further down opens the folder that holds it, not the
    // folder it is, so its neighbours are still in view.
    let mut browser = Browser::new(root.clone());
    browser.reveal(&nested);
    assert_eq!(browser.cwd, inside);
    assert_eq!(browser.selected_path(), Some(nested.clone()));
    browser.reveal(&file);
    assert_eq!(browser.cwd, nested);
    assert_eq!(browser.selected_path(), Some(file));

    crate::testing::remove_tree(&root);
}

#[test]
fn browse_follows_the_search_once_the_search_has_moved() {
    let root = crate::testing::temp_dir().join(format!("tadoru-anchor-{}", std::process::id()));
    let deep = root.join("one").join("two");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    let mut picker = test_picker(deep.clone(), Mode::Dirs);

    // Browse opens where the search is.
    picker.toggle_browse();
    assert_eq!(picker.browser().cwd, deep);

    // Flipping back and forth keeps the place, which is the point of
    // browse remembering anything at all.
    picker.browser().up();
    let stopped = picker.browser().cwd.clone();
    picker.toggle_browse();
    picker.toggle_browse();
    assert_eq!(picker.browser().cwd, stopped);

    // Once the search moves somewhere else, browse lines up with it
    // rather than coming back to a folder from earlier on. Every way of
    // moving the search has to do this, not just the one tried by hand.
    for (name, mut move_root) in [
        (
            "Left",
            Box::new(|p: &mut Picker| {
                p.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
            }) as Box<dyn FnMut(&mut Picker)>,
        ),
        (
            "Alt-Left",
            Box::new(|p: &mut Picker| {
                p.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
            }),
        ),
        // Alt-Left has just used up the way back, so Ctrl is checked going
        // forward here. Going back with Ctrl has a test of its own.
        (
            "Ctrl-Right",
            Box::new(|p: &mut Picker| {
                p.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL));
            }),
        ),
        (
            "the back button",
            Box::new(|p: &mut Picker| p.navigate(Nav::Back)),
        ),
    ] {
        picker.toggle_browse();
        let before = picker.root.clone();
        move_root(&mut picker);
        let moved = picker.root.clone();
        assert_ne!(moved, before, "{name} did not move the search");
        picker.toggle_browse();
        assert_eq!(picker.browser().cwd, moved, "browse stayed behind: {name}");
    }

    crate::testing::remove_tree(&root);
}

#[cfg(windows)]
#[test]
fn left_at_the_top_of_a_drive_lists_the_drives() {
    let top = crate::testing::temp_dir()
        .ancestors()
        .last()
        .unwrap()
        .to_path_buf();
    let mut picker = test_picker(top.clone(), Mode::Browse);
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert!(picker.browser().at_drives());
    // The drive just left is selected, so Enter goes to it.
    assert_eq!(picker.browser().target(), top);
    assert_eq!(picker.selected_path(), Some(top.clone()));

    // A search started from here starts at the drive selected. Favorites
    // is used because it scans nothing.
    picker.switch_to(Mode::Favorites);
    assert_eq!(picker.root, top);

    // With nothing matching the filter nothing is selected, and neither
    // the actions nor pinning are handed an empty path.
    picker.switch_to(Mode::Browse);
    assert!(picker.browser().at_drives());
    picker.browser().set_filter("no such drive");
    assert_eq!(picker.selected_path(), None);
    picker.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    assert!(
        picker
            .notice
            .as_deref()
            .unwrap()
            .starts_with("Nothing selected")
    );
}

#[test]
fn the_tree_opens_folders_in_place_and_shares_browse_s_place() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treeview-{}", std::process::id()));
    let inner = root.join("top/a");
    std::fs::create_dir_all(inner.join("deep")).unwrap();
    std::fs::write(inner.join("x.txt"), "").unwrap();
    let top = root.join("top");
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let ctrl_space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL);

    let mut picker = test_picker(top.clone(), Mode::Browse);
    picker.browser().navigate_to(&inner);
    picker.handle_key(ctrl_space);
    picker.handle_key(key(KeyCode::Char('v')));
    assert!(picker.in_tree());
    assert_eq!(picker.tree().root, inner);

    // It opens on the row selected in the columns. Down to x.txt: Enter
    // goes to the folder holding it.
    assert_eq!(picker.selected_path(), Some(inner.join("deep")));
    picker.handle_key(key(KeyCode::Down));
    assert_eq!(picker.selected_path(), Some(inner.join("x.txt")));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Enter)),
        Action::Accept
    ));
    assert_eq!(picker.tree().target(), inner);

    // Left from a row goes to the root line; Left there moves the root up
    // and browse with it, keeping the old root open and selected.
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.tree().selected, 0);
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.tree().root, top);
    assert_eq!(picker.browser().cwd, top);
    assert_eq!(picker.selected_path(), Some(inner.clone()));
    assert!(picker.tree().selected_node().open);
    // The move is in browse's history.
    picker.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
    assert_eq!(picker.browser().cwd, inner);
    assert_eq!(picker.tree().root, inner);

    // Back to the columns: the row chosen in the tree is selected there.
    assert_eq!(picker.selected_path(), Some(inner.join("deep")));
    picker.handle_key(key(KeyCode::Down));
    picker.handle_key(ctrl_space);
    picker.handle_key(key(KeyCode::Char('v')));
    assert!(!picker.in_tree());
    assert_eq!(picker.browser().selected_path(), Some(inner.join("x.txt")));

    // The tree is remembered: from a search, Tab comes back to it, and a
    // search started from the tree starts at its root.
    picker.handle_key(ctrl_space);
    picker.handle_key(key(KeyCode::Char('v')));
    picker.switch_to(Mode::Dirs);
    assert_eq!(picker.root, inner);
    picker.switch_to(Mode::Browse);
    assert!(picker.in_tree());
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn typing_takes_fzf_s_marks_for_exact_start_end_and_leaving_out() {
    let root = crate::testing::temp_dir().join(format!("tadoru-exact-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a_x_b_c.txt"), "").unwrap();
    std::fs::write(root.join("abc.txt"), "").unwrap();
    std::fs::write(root.join("abc.md"), "").unwrap();
    let matched = |query: &str| {
        let mut source = Source::start(Mode::Files, &root, &Config::default(), 0);
        source.finish_scan();
        source.set_query(query, false);
        while source.matcher.tick(TICK_MS).running {}
        let snapshot = source.matcher.snapshot();
        let mut names: Vec<String> = (0..snapshot.matched_item_count())
            .filter_map(|n| snapshot.get_matched_item(n))
            .map(|item| item.data.display.clone())
            .collect();
        names.sort();
        names
    };
    // Plain letters match in order with gaps; a leading ' wants them
    // side by side, and ! leaves out what matches.
    assert_eq!(matched("abc"), ["a_x_b_c.txt", "abc.md", "abc.txt"]);
    assert_eq!(matched("'abc"), ["abc.md", "abc.txt"]);
    assert_eq!(matched("!'abc"), ["a_x_b_c.txt"]);
    // After !, the letters are taken side by side even without the '.
    assert_eq!(matched("!abc"), ["a_x_b_c.txt"]);
    // ^ holds to the start of the path and $ to its end.
    assert_eq!(matched("^a_x"), ["a_x_b_c.txt"]);
    assert_eq!(matched(".md$"), ["abc.md"]);
    // Words apart must all match.
    assert_eq!(matched("'abc txt$"), ["abc.txt"]);
    // Upper and lower case are not told apart.
    assert_eq!(matched("'ABC.MD"), ["abc.md"]);
    crate::testing::remove_tree(&root);
}

#[test]
fn going_back_in_history_during_a_tree_search_shows_the_new_folder() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treehist-{}", std::process::id()));
    std::fs::create_dir_all(root.join("a/inner")).unwrap();
    std::fs::write(root.join("a/gauge.rs"), "").unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let mut picker = test_picker(root.join("a"), Mode::Browse);
    picker.tree_view = true;
    // Move up, so that there is somewhere to go back to, then search.
    picker.tree().selected = 0;
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.tree().root, root);
    picker.handle_key(key(KeyCode::Char('g')));
    picker.tree_search.as_mut().unwrap().finish_scan();
    while picker
        .tree_search
        .as_mut()
        .unwrap()
        .matcher
        .tick(TICK_MS)
        .running
    {}
    picker.rebuild_found();
    assert!(picker.found.is_some());

    // Ctrl-Left: back to a. The next pass of the run loop ticks the
    // search before drawing, as run_tui does.
    picker.navigate(Nav::Back);
    picker.tick_tree_search();
    assert_eq!(picker.browser().cwd, root.join("a"));
    assert!(
        picker.found.is_none(),
        "the search of another folder is over"
    );
    assert!(picker.tree_query.is_empty());
    let labels: Vec<&str> = picker
        .tree()
        .nodes()
        .iter()
        .map(|n| n.label.as_str())
        .collect();
    assert!(labels.iter().any(|l| l.starts_with("inner")), "{labels:?}");
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn a_double_click_on_a_match_leaves_the_search_as_right_does() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treeclick-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src/ui")).unwrap();
    std::fs::write(root.join("src/ui/gauge.rs"), "").unwrap();
    std::fs::write(root.join("src/other.rs"), "").unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.tree_view = true;
    for c in "src".chars() {
        picker.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    picker.tree_search.as_mut().unwrap().finish_scan();
    while picker
        .tree_search
        .as_mut()
        .unwrap()
        .matcher
        .tick(TICK_MS)
        .running
    {}
    picker.rebuild_found();
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 14)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let (area, first, _) = picker.mouse_rows;
    let row = picker
        .found
        .as_ref()
        .unwrap()
        .nodes()
        .iter()
        .position(|n| n.path == root.join("src"))
        .unwrap();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 3,
        row: area.y + (row - first) as u16,
        modifiers: KeyModifiers::NONE,
    };
    picker.handle_mouse(click);
    picker.handle_mouse(click);
    // Not a folder read into the list of matches, where what it holds
    // would pass for matches: the tree of folders, opened to src.
    assert!(picker.found.is_none(), "still in the search");
    assert!(picker.tree_query.is_empty());
    assert_eq!(picker.selected_path(), Some(root.join("src")));
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn ctrl_n_names_the_selected_folder_s_favorite_from_the_screen() {
    let root = crate::testing::temp_dir().join(format!("tadoru-name-{}", std::process::id()));
    std::fs::create_dir_all(root.join("work")).unwrap();
    let config = root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    // The picker reads and writes favorites through the configuration
    // folder, pointed at this test's own for as long as the guard lives.
    let _config = crate::testing::config_dir(&config);
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().reveal(&root.join("work"));
    assert_eq!(picker.browser().target(), root.join("work"));

    picker.handle_key(ctrl('n'));
    assert!(picker.naming.is_some());
    for c in "wo rk".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    picker.handle_key(key(KeyCode::Enter));
    assert!(picker.naming.is_none());
    let file = crate::favorites::path().unwrap();
    let named = crate::favorites::find(&file, "work")
        .unwrap()
        .expect("named");
    assert_eq!(named.path, root.join("work"));
    assert!(picker.pinned.contains(&root.join("work")));
    assert!(picker.notice.as_deref().unwrap().ends_with("is now :work"));

    // Opens on the name it has; Esc changes nothing, an empty name clears it.
    picker.handle_key(ctrl('n'));
    assert_eq!(picker.naming.as_ref().unwrap().1, "work");
    picker.handle_key(key(KeyCode::Esc));
    assert!(crate::favorites::find(&file, "work").unwrap().is_some());
    picker.handle_key(ctrl('n'));
    for _ in 0..4 {
        picker.handle_key(key(KeyCode::Backspace));
    }
    picker.handle_key(key(KeyCode::Enter));
    assert!(crate::favorites::find(&file, "work").unwrap().is_none());
    assert!(picker.pinned.contains(&root.join("work")), "still pinned");
    drop(_config);
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[cfg(windows)]
#[test]
fn a_search_asked_for_on_a_share_opens_in_browse_and_says_why() {
    // The share is never touched: the path's prefix refuses the scan.
    let share = Path::new(r"\\server\share");
    let (mode, notice) = opening_screen(Mode::Dirs, share);
    assert_eq!(mode, Mode::Browse);
    assert!(notice.unwrap().starts_with("Opened in browse: "));
    assert_eq!(opening_screen(Mode::Files, share).0, Mode::Browse);
    // Browse itself is not changed.
    assert_eq!(opening_screen(Mode::Browse, share), (Mode::Browse, None));
    // A local folder opens in the search asked for.
    let local = std::env::current_dir().unwrap();
    assert_eq!(opening_screen(Mode::Dirs, &local), (Mode::Dirs, None));
}

#[test]
fn ctrl_x_in_the_menu_sets_what_follows_an_action_for_the_rest_of_the_run() {
    let root = crate::testing::temp_dir().join(format!("tadoru-then-{}", std::process::id()));
    std::fs::create_dir_all(root.join("a")).unwrap();
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.after_action = crate::actions::Then::Quit;
    picker.handle_key(ctrl('p'));
    assert!(picker.menu.is_some());
    assert_eq!(
        picker.menu.as_ref().unwrap().after,
        crate::actions::Then::Quit
    );
    picker.handle_key(ctrl('x'));
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.menu.is_none());
    assert_eq!(picker.after_action, crate::actions::Then::Stay);
    // The next menu opens on the switched setting.
    picker.handle_key(ctrl('p'));
    assert_eq!(
        picker.menu.as_ref().unwrap().after,
        crate::actions::Then::Stay
    );
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn a_double_click_on_a_place_goes_there_as_right_does() {
    let root = crate::testing::temp_dir().join(format!("tadoru-dblclick-{}", std::process::id()));
    std::fs::create_dir_all(root.join("notes")).unwrap();
    let config = root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let file = crate::favorites::path().unwrap();
    crate::favorites::pin(&file, &root.join("notes"), Some(true), Some("notes")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    let source = picker.source_for(Mode::Favorites);
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    source.clamp_selection();
    // Where the rows were last drawn.
    picker.mouse_places = (Rect::new(10, 10, 50, 4), 0, 1);
    let click = |picker: &mut Picker| {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 12,
            row: 10,
            modifiers: KeyModifiers::NONE,
        });
    };

    // One click selects and keeps the list open; the second, on the
    // same row, takes the search to the place and closes it.
    click(&mut picker);
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert_eq!(picker.selected_path(), Some(root.join("notes")));
    click(&mut picker);
    assert_eq!(picker.places, None);
    assert_eq!(picker.mode, Mode::Dirs);
    assert_eq!(picker.root, root.join("notes"));
    drop(_config);
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn the_favorites_list_opens_over_the_screen_and_enter_or_right_take_a_place() {
    let root = crate::testing::temp_dir().join(format!("tadoru-places-{}", std::process::id()));
    std::fs::create_dir_all(root.join("work/inner")).unwrap();
    std::fs::create_dir_all(root.join("notes")).unwrap();
    let config = root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let file = crate::favorites::path().unwrap();
    crate::favorites::pin(&file, &root.join("work"), Some(true), Some("work")).unwrap();
    crate::favorites::pin(&file, &root.join("notes"), Some(true), Some("notes")).unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let settle = |picker: &mut Picker| {
        let source = picker.source_for(Mode::Favorites);
        source.finish_scan();
        while source.matcher.tick(TICK_MS).running {}
        source.clamp_selection();
    };

    // Over a search, the list takes the typing, and Enter chooses the
    // place while the search under it keeps what it had.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("inn");
    picker.handle_key(ctrl('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    for c in "not".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    settle(&mut picker);
    assert_eq!(picker.places_query, "not");
    assert_eq!(picker.query, "inn", "the search's own filter is untouched");
    assert_eq!(picker.selected_path(), Some(root.join("notes")));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Enter)),
        Action::Accept
    ));

    // Esc clears what was typed first, then closes the list.
    picker.handle_key(key(KeyCode::Esc));
    assert_eq!(picker.places_query, "");
    assert!(picker.places.is_some());
    picker.handle_key(key(KeyCode::Esc));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Dirs);

    // Right takes the search to the place: it starts there, with the
    // filter cleared, and Ctrl-Left brings both back.
    picker.handle_key(ctrl('s'));
    for c in "work".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    settle(&mut picker);
    picker.handle_key(key(KeyCode::Right));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Dirs);
    assert_eq!(picker.root, root.join("work"));
    assert_eq!(picker.query, "");
    picker.handle_key(ctrl_left());
    assert_eq!(picker.root, root);
    assert_eq!(picker.query, "inn");

    // Over browse, Right shows the place in its folder, selected.
    picker.handle_key(key(KeyCode::Tab));
    assert_eq!(picker.mode, Mode::Browse);
    picker.handle_key(ctrl('s'));
    for c in "work".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    settle(&mut picker);
    picker.handle_key(key(KeyCode::Right));
    assert_eq!(picker.browser().cwd, root);
    assert_eq!(picker.browser().target(), root.join("work"));

    // The tab bar has no tab for the lists.
    assert_eq!(
        tabs(),
        [
            (Mode::Dirs, false),
            (Mode::Files, false),
            (Mode::Browse, false),
            (Mode::Browse, true)
        ]
    );
    drop(_config);
    drop(picker);
    crate::testing::remove_tree(&root);
}

fn ctrl_left() -> KeyEvent {
    KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL)
}

#[test]
fn a_search_after_the_tree_moves_up_covers_the_new_top() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treeup-{}", std::process::id()));
    std::fs::create_dir_all(root.join("a/inner")).unwrap();
    std::fs::create_dir_all(root.join("b")).unwrap();
    std::fs::write(root.join("b/openssl.h"), "").unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let settle = |picker: &mut Picker| {
        picker.tree_search.as_mut().unwrap().finish_scan();
        while picker
            .tree_search
            .as_mut()
            .unwrap()
            .matcher
            .tick(TICK_MS)
            .running
        {}
        picker.rebuild_found();
    };

    // A search in a, cleared, keeps its scan of a for the next query.
    let mut picker = test_picker(root.join("a"), Mode::Browse);
    picker.tree_view = true;
    picker.handle_key(key(KeyCode::Char('x')));
    settle(&mut picker);
    picker.handle_key(key(KeyCode::Esc));
    // Left on the top line moves the tree up to root.
    picker.tree().selected = 0;
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.tree().root, root);

    // The next search covers root, not the a it was scanned under.
    for c in "openssl".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    settle(&mut picker);
    assert_eq!(
        picker.selected_path(),
        Some(root.join("b").join("openssl.h"))
    );
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn typing_in_the_tree_searches_everything_under_it() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treefind-{}", std::process::id()));
    let deep = root.join("src/ui/widgets");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(deep.join("gauge.rs"), "").unwrap();
    std::fs::write(root.join("docs/notes.md"), "").unwrap();
    let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
    let settle = |picker: &mut Picker| {
        picker.tree_search.as_mut().unwrap().finish_scan();
        while picker
            .tree_search
            .as_mut()
            .unwrap()
            .matcher
            .tick(TICK_MS)
            .running
        {}
        picker.rebuild_found();
    };

    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.tree_view = true;
    for c in "gauge".chars() {
        picker.handle_key(key(c));
    }
    settle(&mut picker);
    // The match is shown under its folders, which are dimmed, and is
    // selected; Enter goes to the folder holding it.
    let found = picker.found.as_ref().unwrap();
    let shown: Vec<(PathBuf, bool)> = found
        .nodes()
        .iter()
        .skip(1)
        .map(|node| (node.path.clone(), node.dim))
        .collect();
    assert_eq!(
        shown,
        [
            (root.join("src"), true),
            (root.join("src/ui"), true),
            (deep.clone(), true),
            (deep.join("gauge.rs"), false),
        ]
    );
    assert_eq!(picker.selected_path(), Some(deep.join("gauge.rs")));
    // The letters that matched are coloured in its name, as in the lists.
    assert_eq!(
        picker.found_marks.get(&deep.join("gauge.rs")),
        Some(&vec![0, 1, 2, 3, 4])
    );
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 14)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let cells = |y: u16| {
        (0..100u16)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<Vec<_>>()
    };
    let row = (0..14u16)
        .find(|&y| cells(y).concat().contains("gauge.rs"))
        .expect("the match is drawn");
    let line = cells(row);
    let at = (0..100 - 8)
        .find(|&x| line[x..x + 8].concat() == "gauge.rs")
        .unwrap() as u16;
    assert_eq!(buffer[(at, row)].fg, theme::MATCH.fg.unwrap());
    assert_ne!(buffer[(at + 5, row)].fg, theme::MATCH.fg.unwrap());
    assert!(matches!(
        picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        Action::Accept
    ));
    assert_eq!(picker.shown_tree().target(), deep);

    // Right leaves the search for the tree of folders, opened down to it.
    picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert!(picker.found.is_none());
    assert!(picker.tree_query.is_empty());
    assert_eq!(picker.selected_path(), Some(deep.join("gauge.rs")));
    assert!(
        picker
            .tree()
            .nodes()
            .iter()
            .any(|n| n.path == deep && n.open)
    );

    // Backspace deletes what was typed; Esc clears it and the tree is back.
    for c in "notes".chars() {
        picker.handle_key(key(c));
    }
    settle(&mut picker);
    assert_eq!(picker.selected_path(), Some(root.join("docs/notes.md")));
    picker.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert_eq!(picker.tree_query, "note");
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.tree_query.is_empty());
    assert!(picker.found.is_none());
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn ctrl_arrows_step_through_history_where_alt_arrows_are_taken() {
    let root = crate::testing::temp_dir().join(format!("tadoru-ctrlnav-{}", std::process::id()));
    let middle = root.join("a");
    let deep = middle.join("b");
    std::fs::create_dir_all(&deep).unwrap();
    let ctrl = |code| KeyEvent::new(code, KeyModifiers::CONTROL);

    // In browse: jump straight to a/b, so going back (to the root) and
    // going up (to a) lead to different places and cannot be confused.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().navigate_to(&deep);
    assert_eq!(picker.browser().cwd, deep);
    picker.handle_key(ctrl(KeyCode::Left));
    assert_eq!(
        picker.browser().cwd,
        root,
        "Ctrl-Left climbed instead of going back"
    );
    picker.handle_key(ctrl(KeyCode::Right));
    assert_eq!(picker.browser().cwd, deep);
    // The plain arrow still climbs one level.
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(picker.browser().cwd, middle);

    // In a search, the same keys walk the places the search started from.
    let mut picker = test_picker(deep.clone(), Mode::Dirs);
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(picker.root, middle);
    picker.handle_key(ctrl(KeyCode::Left));
    assert_eq!(picker.root, deep);
    picker.handle_key(ctrl(KeyCode::Right));
    assert_eq!(picker.root, middle);
    // Ctrl-T goes back as Ctrl-Left does, as after a tag jump in Vim.
    picker.handle_key(ctrl(KeyCode::Char('t')));
    assert_eq!(picker.root, deep);
    drop(picker);

    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().navigate_to(&deep);
    picker.handle_key(ctrl(KeyCode::Char('t')));
    assert_eq!(picker.browser().cwd, root);
    // AltGr with t types a character; it does not go back.
    picker.handle_key(ctrl(KeyCode::Right));
    picker.handle_key(KeyEvent::new(
        KeyCode::Char('t'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(picker.browser().cwd, deep);

    crate::testing::remove_tree(&root);
}

#[test]
fn leaving_browse_somewhere_else_is_announced_and_can_be_undone() {
    let root = crate::testing::temp_dir().join(format!("tadoru-roots-{}", std::process::id()));
    let deep = root.join("one").join("two");
    std::fs::create_dir_all(&deep).unwrap();
    let mut picker = test_picker(deep.clone(), Mode::Dirs);
    picker.query = "keep".into();

    // Wander up in browse, then leave: the search now covers somewhere
    // the reader never chose, which is the whole complaint.
    picker.toggle_browse();
    assert_eq!(picker.mode, Mode::Browse);
    picker.browser().up();
    picker.browser().up();
    picker.toggle_browse();
    assert_eq!(picker.root, root);
    // Saying so is what stops it happening unnoticed.
    let notice = picker.notice.clone().expect("no notice");
    assert!(notice.contains("Ctrl-Left"), "{notice}");

    // One key puts it back, with what had been typed there.
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
    assert_eq!(picker.root, deep);
    assert_eq!(picker.query, "keep");
    // And forward returns to where it had gone.
    picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT));
    assert_eq!(picker.root, root);

    // Widening by hand is part of the same trail.
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(picker.root, root.parent().unwrap());
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
    assert_eq!(picker.root, root);

    // Nothing further back is said plainly rather than ignored.
    while picker.root_history(false) {}
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
    let notice = picker.notice.clone().expect("no notice");
    assert!(notice.contains("No earlier"), "{notice}");

    crate::testing::remove_tree(&root);
}

#[test]
fn the_path_in_the_search_header_climbs_to_its_ancestors() {
    let root = crate::testing::temp_dir().join(format!("tadoru-widen-{}", std::process::id()));
    let deep = root.join("one/two");
    std::fs::create_dir_all(&deep).unwrap();
    let mut picker = test_picker(deep.clone(), Mode::Dirs);
    picker.query = "keep".into();

    // Left widens the search by one level, as it climbs one in browse.
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(picker.root, root.join("one"));
    // The typed filter survives, so widening does not restart the search.
    assert_eq!(picker.query, "keep");

    // A click on a step of the path goes straight there.
    use ratatui::backend::TestBackend;
    let mut terminal = Terminal::new(TestBackend::new(120, 12)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let (area, target) = picker
        .mouse_crumbs
        .iter()
        .find(|(_, dir)| dir == &root)
        .expect("the root is a step of the path")
        .clone();
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(picker.root, target);
    crate::testing::remove_tree(&root);
}

#[test]
fn alt_chars_do_not_reach_the_search_or_browse_filter() {
    let root = crate::testing::temp_dir().join(format!("tadoru-alt-{}", std::process::id()));
    std::fs::create_dir_all(root.join("child")).unwrap();
    for mode in [Mode::Dirs, Mode::Browse] {
        let mut picker = test_picker(root.clone(), mode);
        picker.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT));
        let filter = |p: &mut Picker| match mode {
            Mode::Browse => p.browser().filter.clone(),
            _ => p.query.clone(),
        };
        assert!(filter(&mut picker).is_empty(), "{mode:?}");
        picker.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert_eq!(filter(&mut picker), "d", "{mode:?}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_click_left_over_from_the_action_menu_does_not_reach_the_list() {
    let root = crate::testing::temp_dir().join(format!("tadoru-guard-{}", std::process::id()));
    let child = root.join("child");
    std::fs::create_dir_all(child.join("grandchild")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().move_selection(0);
    let start = picker.browser().cwd.clone();
    picker.mouse_rows = (Rect::new(0, 0, 20, 5), 0, 1);
    let click = |x, y| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    };

    // Picking from the menu closes it under the pointer, so the rest of a
    // quick double tap must not land on whatever moved into that spot.
    picker.block_clicks();
    picker.handle_mouse(click(0, 0));
    assert_eq!(picker.browser().cwd, start, "a leftover click got through");

    // The wheel is not a press and keeps working.
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        ..click(0, 0)
    });

    // Once the moment has passed, clicks count again.
    picker.clicks_blocked_until = Some(std::time::Instant::now());
    assert!(!picker.clicks_blocked());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn opening_a_path_elsewhere_always_reports_what_happened() {
    let root = crate::testing::temp_dir().join(format!("tadoru-report-{}", std::process::id()));
    let file = root.join("report.xlsx");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&file, "").unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);

    // Launching an application changes nothing on this screen, so both
    // outcomes have to be said out loud, by name rather than by full path.
    picker.report_open(&file, Ok(()));
    assert_eq!(picker.notice.as_deref(), Some("Opened: report.xlsx"));

    // A confirmation is about something already finished, so it retires
    // itself rather than sitting on the screen.
    assert!(picker.notice_until.is_some());
    picker.expire_notice();
    assert!(picker.notice.is_some(), "it should not vanish immediately");
    picker.notice_until = Some(std::time::Instant::now());
    picker.expire_notice();
    assert!(
        picker.notice.is_none(),
        "it should retire once its time is up"
    );

    // A failure has to be read, so it waits for the next action instead.
    picker.report_open(
        &file,
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing")),
    );
    let notice = picker.notice.clone().unwrap();
    assert!(notice.starts_with("Cannot open report.xlsx"), "{notice}");
    assert!(notice.contains("missing"), "{notice}");
    assert!(picker.notice_until.is_none(), "a failure must not time out");
    picker.expire_notice();
    assert!(picker.notice.is_some());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_mode_tabs_answer_clicks_from_the_border_they_moved_to() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-tabs-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let area = Rect::new(0, 0, 100, 12);
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
    terminal.draw(|frame| picker.render(area, frame)).unwrap();

    // The tabs sit on the top border, one row above the box contents.
    assert_eq!(picker.mouse_header.y, area.y);
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: picker.mouse_modes_x,
        row: picker.mouse_header.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(picker.mode, Mode::Dirs);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_lists_of_places_open_from_buttons_after_the_tabs() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-buttons-{}", std::process::id()));
    std::fs::create_dir_all(root.join("config")).unwrap();
    let _config = crate::testing::config_dir(&root.join("config"));
    let top_row = |picker: &mut Picker, width: u16| {
        let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..width)
            .map(|x| buffer[(x, 0)].symbol().to_string())
            .collect::<Vec<_>>()
    };
    let find = |cells: &[String], text: &str| -> Option<u16> {
        let len = text.chars().count();
        (0..=cells.len() - len)
            .find(|&x| cells[x..x + len].concat() == text)
            .map(|x| x as u16)
    };
    let click = |picker: &mut Picker, column: u16| {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
    };

    // Outside the brackets, each with its icon.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    let row = top_row(&mut picker, 100);
    let favorites = find(&row, "[browse|tree]  ★ favorites  ◷ recent ").unwrap() + 15;
    let recent = find(&row, "◷ recent").unwrap();

    // A click opens the list, the other button swaps, and the same
    // button closes it, as the keys do. The screen under it stays.
    click(&mut picker, favorites);
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert_eq!(picker.mode, Mode::Dirs);
    click(&mut picker, recent + 5);
    assert_eq!(picker.places, Some(Mode::Recent));
    click(&mut picker, recent);
    assert_eq!(picker.places, None);

    // A screen too narrow for the buttons keeps the tabs and drops them,
    // and a click where they would have been does nothing.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let row = top_row(&mut picker, 40);
    assert!(find(&row, "[dirs|files]  [browse|tree]").is_some());
    assert!(find(&row, "favorites").is_none(), "{}", row.concat());
    click(&mut picker, 33);
    assert_eq!(picker.places, None);
    drop(_config);
    crate::testing::remove_tree(&root);
}

#[test]
fn browse_sits_apart_from_the_searches_and_each_tab_takes_its_own_clicks() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-groups-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    // The top border, one cell per column: the border glyphs are multi-byte.
    let top_row = |picker: &mut Picker| {
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..100u16)
            .map(|x| buffer[(x, 0)].symbol().to_string())
            .collect::<Vec<_>>()
    };
    let find = |cells: &[String], text: &str| -> u16 {
        let len = text.chars().count();
        (0..=cells.len() - len)
            .find(|&x| cells[x..x + len].concat() == text)
            .unwrap_or_else(|| panic!("{text:?} not in {}", cells.concat())) as u16
    };
    let click = |picker: &mut Picker, column: u16| {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
    };

    // The two searches share one bracket; browse, which Tab pairs with
    // them, has its own, with the columns and the tree side by side.
    // Recent and favorites are lists over the screen, not tabs.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    find(&top_row(&mut picker), "[dirs|files]  [browse|tree]");

    // The first and last letter of each label switch to that mode.
    for mode in [Mode::Dirs, Mode::Files, Mode::Browse] {
        let start_in = if mode == Mode::Browse {
            Mode::Dirs
        } else {
            Mode::Browse
        };
        for offset in [0, mode.label().len() as u16 - 1] {
            let mut picker = test_picker(root.clone(), start_in);
            let at = find(&top_row(&mut picker), mode.label()) + offset;
            click(&mut picker, at);
            assert_eq!(picker.mode, mode, "{} at +{offset}", mode.label());
        }
    }

    // The space between the groups switches nothing.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let gap = find(&top_row(&mut picker), "]  [") + 1;
    click(&mut picker, gap);
    assert_eq!(picker.mode, Mode::Browse, "the gap switched modes");

    // tree draws browse as a tree, from browse or from a search, and
    // browse draws it as columns again.
    for start_in in [Mode::Browse, Mode::Dirs] {
        let mut picker = test_picker(root.clone(), start_in);
        let at = find(&top_row(&mut picker), "|tree") + 1;
        click(&mut picker, at);
        assert!(picker.in_tree(), "tree from {start_in:?}");
        let at = find(&top_row(&mut picker), "browse");
        click(&mut picker, at);
        assert_eq!(picker.mode, Mode::Browse);
        assert!(!picker.tree_view, "browse from the tree");
    }

    // From a search, browse is columns even if the tree was used last.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let at = find(&top_row(&mut picker), "|tree") + 1;
    click(&mut picker, at);
    let at = find(&top_row(&mut picker), "dirs");
    click(&mut picker, at);
    assert_eq!(picker.mode, Mode::Dirs);
    let at = find(&top_row(&mut picker), "browse");
    click(&mut picker, at);
    assert!(picker.mode == Mode::Browse && !picker.tree_view);

    crate::testing::remove_tree(&root);
}

#[test]
fn clicking_a_step_of_the_header_path_jumps_to_that_ancestor() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-crumb-{}", std::process::id()));
    let deep = root.join("one").join("two").join("three");
    std::fs::create_dir_all(&deep).unwrap();
    let mut picker = test_picker(deep.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
    terminal
        .draw(|frame| picker.render(Rect::new(0, 0, 120, 20), frame))
        .unwrap();

    // Every visible step offers the directory it names, the last being
    // where we already are.
    let target = root.join("one");
    let (area, _) = picker
        .mouse_crumbs
        .iter()
        .find(|(_, dir)| dir == &target)
        .expect("the ancestor is clickable")
        .clone();
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(picker.browser().cwd, target);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn header_buttons_move_back_forward_and_up_and_dim_where_they_cannot() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-nav-{}", std::process::id()));
    let child = root.join("child");
    std::fs::create_dir_all(child.join("grandchild")).unwrap();
    let mut picker = test_picker(child.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();
    let draw = |picker: &mut Picker, terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|frame| picker.render(Rect::new(0, 0, 90, 20), frame))
            .unwrap();
    };
    let button = |picker: &Picker, nav: Nav| {
        picker
            .mouse_nav
            .iter()
            .find(|(_, kind)| *kind == nav)
            .map(|(area, _)| *area)
    };
    let click = |picker: &mut Picker, area: Rect| {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        });
    };

    // Nothing visited yet, so only the step to the parent is offered.
    draw(&mut picker, &mut terminal);
    assert!(button(&picker, Nav::Back).is_none());
    assert!(button(&picker, Nav::Forward).is_none());
    let up = button(&picker, Nav::Up).expect("up is available below the root");
    click(&mut picker, up);
    assert_eq!(picker.browser().cwd, root);

    // Having moved, back becomes available and returns to the child.
    draw(&mut picker, &mut terminal);
    let back = button(&picker, Nav::Back).expect("back after moving up");
    click(&mut picker, back);
    assert_eq!(picker.browser().cwd, child);

    // And forward retraces that step.
    draw(&mut picker, &mut terminal);
    let forward = button(&picker, Nav::Forward).expect("forward after going back");
    click(&mut picker, forward);
    assert_eq!(picker.browser().cwd, root);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn drawing_never_reads_a_directory_so_a_scroll_burst_costs_nothing() {
    use ratatui::backend::TestBackend;
    let root =
        crate::testing::temp_dir().join(format!("tadoru-preview-idle-{}", std::process::id()));
    std::fs::create_dir_all(root.join("child")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();

    // Every frame drawn while input is still queued must leave the listing
    // alone, otherwise a fast scroll queues one directory read per notch.
    for _ in 0..5 {
        terminal
            .draw(|frame| picker.render(Rect::new(0, 0, 90, 20), frame))
            .unwrap();
        assert!(
            picker.preview.is_none(),
            "rendering loaded a directory listing"
        );
    }

    // Once the queue drains the update phase fills it in.
    picker.refresh_preview();
    let (path, names) = picker.preview.clone().expect("listing after refresh");
    assert_eq!(path, root.join("child"));
    assert!(names.is_empty(), "child is empty: {names:?}");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn search_preview_click_targets_child_without_changing_search_for_menu() {
    use ratatui::backend::TestBackend;
    let root = std::env::temp_dir().join(format!("tadoru-preview-mouse-{}", std::process::id()));
    let child = root.join("child");
    std::fs::create_dir_all(&child).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
    // The real loop loads the listing before drawing; rendering never does.
    picker.preview = Some((root.clone(), list_dir(&root)));
    terminal
        .draw(|frame| picker.render_preview(Rect::new(40, 3, 35, 12), frame, Some(&root)))
        .unwrap();
    let (area, target) = picker.mouse_paths.first().unwrap().clone();
    assert_eq!(target, child);
    let mut click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::CONTROL,
    };
    picker.handle_mouse(click);
    assert_eq!(picker.menu.as_ref().unwrap().target, child);
    assert_eq!(picker.mode, Mode::Dirs);
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    click.kind = MouseEventKind::Down(MouseButton::Left);
    click.modifiers = KeyModifiers::NONE;
    picker.handle_mouse(click);
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, child);
    drop(picker);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ctrl_space_opens_the_keys_and_a_plain_letter_runs_one() {
    let root = crate::testing::temp_dir().join(format!("tadoru-keys-{}", std::process::id()));
    let inner = root.join("only/inner");
    std::fs::create_dir_all(&inner).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("inner");
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    let ctrl_space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL);
    let plain = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);

    // The letter goes to the panel, not into the filter, and the panel
    // closes once it has run something.
    picker.handle_key(ctrl_space);
    assert!(picker.keys.is_some());
    picker.handle_key(plain('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert!(picker.keys.is_none());
    assert_eq!(picker.query, "inner");
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.places.is_none());

    // Esc closes the panel and nothing else: the filter is still there,
    // where Esc on the picker itself would have cleared it.
    picker.handle_key(ctrl_space);
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.keys.is_none());
    assert_eq!(picker.query, "inner");
    assert_eq!(picker.mode, Mode::Dirs);

    // A row that stands for a shortcut does what the shortcut does.
    picker.handle_key(ctrl_space);
    picker.handle_key(plain('d'));
    while picker.source().matcher.tick(TICK_MS).running {}
    picker.handle_key(KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
    assert!(picker.keys.is_some(), "a bare NUL is Ctrl-Space too");
    picker.handle_key(plain('l'));
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, inner);
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn ctrl_with_a_letter_goes_straight_to_that_search() {
    let root = crate::testing::temp_dir().join(format!("tadoru-jump-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);

    // The lists open over the screen, which stays as it was; the
    // searches replace it, and close a list that was open.
    picker.handle_key(ctrl('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert_eq!(picker.mode, Mode::Dirs);
    picker.handle_key(ctrl('r'));
    assert_eq!(picker.places, Some(Mode::Recent));
    picker.handle_key(ctrl('r'));
    assert!(picker.places.is_none(), "the same key closes the list");
    picker.handle_key(ctrl('s'));
    picker.handle_key(ctrl('f'));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Files);
    picker.handle_key(ctrl('d'));
    assert_eq!(picker.mode, Mode::Dirs);
    // Over browse too, and Tab from there still goes to the search.
    picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(picker.mode, Mode::Browse);
    picker.handle_key(ctrl('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Dirs);

    // The plain letter and AltGr leave the mode alone, and the plain
    // letter is typed into the filter.
    picker.handle_key(ctrl('f'));
    for key in [
        KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
        KeyEvent::new(
            KeyCode::Char('s'),
            KeyModifiers::ALT | KeyModifiers::CONTROL,
        ),
    ] {
        picker.handle_key(key);
        assert_eq!(picker.mode, Mode::Files, "{key:?}");
    }
    assert_eq!(picker.query, "s");
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn backspace_goes_up_only_once_it_has_not_been_clearing_for_a_while() {
    let root = crate::testing::temp_dir().join(format!("tadoru-ctrl-h-{}", std::process::id()));
    let inner = root.join("only/inner");
    std::fs::create_dir_all(&inner).unwrap();
    let ctrl_h = KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL);
    let backspace = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE);
    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
    let long_ago = Some(std::time::Instant::now() - ERASE_PAUSE - Duration::from_millis(1));

    // In browse: deleting, then a press too many, stays put; after the
    // pause the same press goes up, and so does the next one at once.
    let mut picker = test_picker(inner.clone(), Mode::Browse);
    picker.browser().set_filter("x");
    picker.handle_key(backspace);
    assert_eq!(picker.browser().filter, "");
    picker.handle_key(backspace);
    picker.handle_key(backspace);
    assert_eq!(
        picker.browser().cwd,
        inner,
        "a press too many must not move"
    );
    picker.last_erase = long_ago;
    picker.handle_key(backspace);
    assert_eq!(picker.browser().cwd, root.join("only"));
    picker.handle_key(backspace);
    assert_eq!(
        picker.browser().cwd,
        root,
        "going up has no pause of its own"
    );
    drop(picker);

    // Esc clears without the pause: Backspace right after it goes up.
    let mut picker = test_picker(inner.clone(), Mode::Browse);
    picker.browser().set_filter("x");
    picker.handle_key(backspace);
    picker.handle_key(esc);
    picker.handle_key(backspace);
    assert_eq!(picker.browser().cwd, root.join("only"));
    drop(picker);

    // Ctrl-H is Left and never waits: it goes up even mid-clearing.
    let mut picker = test_picker(inner.clone(), Mode::Browse);
    picker.browser().set_filter("x");
    picker.handle_key(backspace);
    picker.handle_key(ctrl_h);
    assert_eq!(picker.browser().cwd, root.join("only"));
    drop(picker);

    // In the search the same, widening by a level and keeping nothing.
    let mut picker = test_picker(inner.clone(), Mode::Dirs);
    picker.set_query("ab");
    picker.handle_key(backspace);
    picker.handle_key(backspace);
    picker.handle_key(backspace);
    assert_eq!(picker.query, "");
    assert_eq!(picker.root, inner, "a press too many must not widen");
    picker.last_erase = long_ago;
    picker.handle_key(backspace);
    assert_eq!(picker.root, root.join("only"));
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn right_goes_into_the_selection_and_tab_searches_from_there() {
    let root = crate::testing::temp_dir().join(format!("tadoru-right-{}", std::process::id()));
    let inner = root.join("only/inner");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(root.join("only/note.txt"), "").unwrap();
    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);

    // A folder is stepped into. Enter would have ended the session there.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("inner");
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    assert!(matches!(picker.handle_key(right), Action::Continue));
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, inner);
    // Tab goes back to the search, which now covers the folder reached.
    picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(picker.mode, Mode::Dirs);
    assert_eq!(picker.root, inner);
    drop(picker);

    // The lists of places open over the screen, and Right in them takes
    // the screen to the place chosen: a search goes on from there.
    let mut picker = test_picker(root.clone(), Mode::Files);
    picker.switch_to(Mode::Favorites);
    assert_eq!(picker.places, Some(Mode::Favorites));
    picker.query = "inn".into();
    picker.go_to_place(&inner);
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Files);
    assert_eq!(picker.root, inner);
    // The filter that found the favorite is not carried into it, and going
    // back restores it along with where the search started.
    assert_eq!(picker.query, "");
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL));
    assert_eq!(picker.root, root);
    assert_eq!(picker.query, "inn");
    drop(picker);

    // Over browse, the place is shown in its folder and selected, so
    // Enter goes to it rather than to whatever sorts first inside it.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.switch_to(Mode::Favorites);
    picker.go_to_place(&inner);
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, root.join("only"));
    assert_eq!(picker.browser().target(), inner);
    // Right again goes into it.
    picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(picker.browser().cwd, inner);
    drop(picker);

    // A file opens the folder holding it, with the file selected. Ctrl-L
    // stands in for Right here as it does in browse.
    let mut picker = test_picker(root.clone(), Mode::Files);
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    picker.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, root.join("only"));
    assert_eq!(
        picker.browser().selected_path(),
        Some(root.join("only/note.txt"))
    );
    drop(picker);

    // With nothing selected the key does nothing.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("no such folder");
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    picker.handle_key(right);
    assert_eq!(picker.mode, Mode::Dirs);
    drop(picker);

    // A folder deleted since it was listed, as a favorite can be, is
    // reported and the search stays where it was.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("inner");
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    std::fs::remove_dir(&inner).unwrap();
    picker.handle_key(right);
    assert_eq!(picker.mode, Mode::Dirs);
    assert!(picker.notice.as_deref().unwrap().contains("inner"));
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn mouse_uses_rendered_rows_and_ignores_blank_space_and_disabled_input() {
    use ratatui::backend::TestBackend;
    let root = std::env::temp_dir().join(format!("tadoru-mouse-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for index in 0..30 {
        std::fs::create_dir_all(root.join(format!("item-{index:02}"))).unwrap();
    }
    let child = root.join("item-00/child");
    std::fs::create_dir_all(&child).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().selected = 20;
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| picker.render(Rect::new(2, 5, 90, 15), frame))
        .unwrap();
    let (area, first, _) = picker.mouse_rows;
    assert!(first > 0);
    let mouse = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    picker.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x,
        area.y,
    ));
    assert_eq!(picker.browser().selected, first);
    picker.handle_mouse(mouse(MouseEventKind::ScrollDown, area.x, area.y));
    assert_eq!(picker.browser().selected, first + 3);
    picker.config.mouse = false;
    picker.handle_mouse(mouse(MouseEventKind::ScrollUp, area.x, area.y));
    assert_eq!(picker.browser().selected, first + 3);
    picker.config.mouse = true;
    picker.set_query("item-00");
    picker.refresh_preview();
    terminal
        .draw(|frame| picker.render(Rect::new(2, 5, 90, 15), frame))
        .unwrap();
    let (area, _, _) = picker.mouse_rows;
    picker.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x,
        area.y + 2,
    ));
    assert_eq!(picker.browser().selected, 0);
    let (hit, _) = picker
        .mouse_paths
        .iter()
        .find(|(_, path)| path == &child)
        .unwrap()
        .clone();
    picker.handle_mouse(MouseEvent {
        modifiers: KeyModifiers::CONTROL,
        ..mouse(MouseEventKind::Down(MouseButton::Right), hit.x, hit.y)
    });
    assert_eq!(picker.menu.as_ref().unwrap().target, child);
    assert_eq!(picker.browser().cwd, root);
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.menu.is_none());
    picker.handle_mouse(MouseEvent {
        modifiers: KeyModifiers::CONTROL,
        ..mouse(MouseEventKind::Down(MouseButton::Right), area.x, area.y)
    });
    assert_eq!(picker.menu.as_ref().unwrap().target, root.join("item-00"));
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    picker.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), hit.x, hit.y));
    assert_eq!(picker.browser().cwd, child);
    terminal
        .draw(|frame| picker.render(Rect::new(2, 5, 90, 15), frame))
        .unwrap();
    // Another sibling in the parent column navigates to it.
    let sibling = root.join("item-00/sibling");
    std::fs::create_dir_all(&sibling).unwrap();
    picker.browser().refresh();
    terminal
        .draw(|frame| picker.render(Rect::new(2, 5, 90, 15), frame))
        .unwrap();
    let (hit, _) = picker
        .mouse_paths
        .iter()
        .find(|(_, path)| path == &sibling)
        .unwrap()
        .clone();
    picker.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), hit.x, hit.y));
    assert_eq!(picker.browser().cwd, sibling);
    // The tabs do not start at the first column: the navigation
    // buttons sit in front of them in browse mode.
    let header = picker.mouse_header;
    picker.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        picker.mouse_modes_x,
        header.y,
    ));
    assert_eq!(picker.mode, Mode::Dirs);
    drop(picker);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[cfg(windows)]
fn network_scan_finishes_with_an_error_and_no_candidates() {
    for mode in [Mode::Dirs, Mode::Files] {
        let mut source = Source::start(
            mode,
            Path::new(r"\\unreachable.invalid\share"),
            &Config::default(),
            0,
        );
        source.finish_scan();
        assert!(source.scan_error.as_ref().unwrap().contains("blocked"));
        assert!(source.scan_done.load(Ordering::Acquire));
        assert_eq!(source.matcher.snapshot().item_count(), 0);
    }
}

#[test]
#[cfg(windows)]
fn the_tree_says_why_a_network_folder_was_not_searched() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-treenet-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.tree_view = true;
    picker.tree();
    // A search already started on a share, which is refused before the
    // server is contacted.
    let mut source = Source::start(
        Mode::Browse,
        Path::new(r"\\unreachable.invalid\share"),
        &Config::default(),
        0,
    );
    source.finish_scan();
    picker.tree_search = Some(source);
    picker.tree_query = "notes".into();
    picker.tick_tree_search();
    let mut terminal = Terminal::new(TestBackend::new(160, 12)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let screen: String = (0..12u16)
        .flat_map(|y| (0..160u16).map(move |x| (x, y)))
        .map(|(x, y)| buffer[(x, y)].symbol().to_string())
        .collect();
    assert!(
        screen.contains("Not searched: Recursive scan blocked"),
        "{screen}"
    );
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn escape_clears_active_filter_before_exit_and_ctrl_c_exits_immediately() {
    for mode in [Mode::Browse, Mode::Dirs] {
        let root = std::env::temp_dir().join("tadoru-escape-nonexistent-root");
        let mut picker = test_picker(root, mode);
        picker.set_query("ss");
        let escape = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        assert!(matches!(picker.handle_key(escape), Action::Continue));
        assert!(if mode == Mode::Browse {
            picker.browser().filter.is_empty()
        } else {
            picker.query.is_empty()
        });
        assert!(matches!(picker.handle_key(escape), Action::Cancel));
        picker.set_query("ss");
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Action::Cancel
        ));
    }
}

#[test]
fn history_errors_are_visible_on_entry_and_mode_switch_but_empty_history_is_distinct() {
    use ratatui::backend::TestBackend;
    for via_tab in [false, true] {
        for error in [
            Some("cannot run zoxide: missing"),
            Some("zoxide query failed: fixture error"),
            None,
        ] {
            let root = std::env::temp_dir().join("tadoru-nonexistent-history-test-root");
            let mut picker = test_picker(root.clone(), Mode::Browse);
            let mut source = Source::start(
                Mode::Dirs,
                &root,
                &Config::default(),
                Config::default().scan_limit,
            );
            source.finish_scan();
            source.mode = Mode::Recent;
            source.scanner = Some(std::thread::spawn(move || {
                error.map_or(Ok(Vec::new()), |error| Err(error.to_string()))
            }));
            source.finish_scan();
            picker.sources[mode_index(Mode::Recent)] = Some(source);
            if via_tab {
                picker.mode = Mode::Files;
            }
            picker.places = Some(Mode::Recent);
            let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
            terminal
                .draw(|frame| picker.render(frame.area(), frame))
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            if let Some(error) = error {
                assert!(text.contains(error), "{text}");
                assert!(text.contains("F5: retry"));
                assert!(!text.contains("No history yet"));
            } else {
                assert!(text.contains("No history yet"));
            }
            // Esc closes the list and leaves the screen under it alone.
            picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert!(picker.places.is_none());
            assert_eq!(
                picker.mode,
                if via_tab { Mode::Files } else { Mode::Browse }
            );
        }
    }
}

/// What browsing costs, as a mode switch and a walk would do it.
#[test]
#[ignore = "local memory measurement; set TADORU_BENCH_ROOT and run in release mode"]
fn benchmark_browse_memory() {
    let root = std::env::var_os("TADORU_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let mib = || -> f64 {
        let output = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Process -Id {}).WorkingSet64", std::process::id()),
            ])
            .output()
            .expect("powershell");
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<f64>()
            .unwrap_or(0.0)
            / 1048576.0
    };
    eprintln!("baseline mib={:.1}", mib());

    // Open the way c does, let the scan finish, then Tab across to browse.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    eprintln!("dirs_scanned mib={:.1}", mib());

    picker.toggle_browse();
    assert_eq!(picker.mode, Mode::Browse);
    eprintln!("entered_browse mib={:.1}", mib());

    // Walk down into the first directory at each level, then back up.
    for step in 1..=6 {
        let before = picker.browser().cwd.clone();
        picker.browser().enter();
        let cwd = picker.browser().cwd.clone();
        eprintln!("descend_{step} mib={:.1} cwd={}", mib(), cwd.display());
        if cwd == before {
            break;
        }
    }
    for _ in 0..6 {
        picker.browser().up();
    }
    eprintln!(
        "back_up mib={:.1} cwd={}",
        mib(),
        picker.browser().cwd.display()
    );

    // Tab out: the browse location becomes the scan root, so every list
    // starts again from there.
    picker.toggle_browse();
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    let items = picker.source().matcher.snapshot().item_count();
    eprintln!(
        "left_browse_and_rescanned mode={} items={items} root={} mib={:.1}",
        picker.mode.label(),
        picker.root.display(),
        mib()
    );
}

/// What a scanned list costs to keep. Every mode visited keeps its own,
/// so the total is what the reader sees in the task manager.
#[test]
#[ignore = "local memory measurement; set TADORU_BENCH_ROOT and run in release mode"]
fn benchmark_memory() {
    let root = std::env::var_os("TADORU_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let config = Config::default();
    let working_set = || -> f64 {
        let output = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Process -Id {}).WorkingSet64", std::process::id()),
            ])
            .output()
            .expect("powershell");
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<f64>()
            .unwrap_or(0.0)
            / 1024.0
            / 1024.0
    };
    eprintln!("baseline_mib={:.1}", working_set());

    let ready = |mode: Mode| {
        // Sample while the walk runs, so the peak shows as well as the
        // resting size. The sort keys the walk builds live only until the
        // order is handed over, and would not show in a later reading.
        let peak = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let sampler = {
            let stop = stop.clone();
            let peak = peak.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let output = std::process::Command::new("powershell")
                        .args([
                            "-NoProfile",
                            "-Command",
                            &format!("(Get-Process -Id {}).WorkingSet64", std::process::id()),
                        ])
                        .output()
                        .expect("powershell");
                    let now: u64 = String::from_utf8_lossy(&output.stdout)
                        .trim()
                        .parse()
                        .unwrap_or(0);
                    peak.fetch_max(now, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(15));
                }
            })
        };
        let mut source = Source::start(mode, &root, &config, config.scan_limit);
        source.finish_scan();
        while source.matcher.tick(TICK_MS).running {}
        source.refresh_browse_order();
        let count = source.matcher.snapshot().item_count();
        stop.store(true, Ordering::Relaxed);
        let _ = sampler.join();
        eprintln!(
            "after_{}_items={count} mib={:.1} peak_mib={:.1}",
            mode.label(),
            working_set(),
            peak.load(Ordering::Relaxed) as f64 / 1024.0 / 1024.0
        );
        source
    };
    let dirs = ready(Mode::Dirs);
    let files = ready(Mode::Files);
    eprintln!("both_alive_mib={:.1}", working_set());

    // What the paths themselves weigh, against what the process holds.
    let snapshot = files.matcher.snapshot();
    let mut display = 0usize;
    let mut path = 0usize;
    let mut column = 0usize;
    let mut ascii = 0usize;
    for i in 0..snapshot.item_count() {
        let Some(item) = snapshot.get_item(i) else {
            continue;
        };
        display += item.data.display.len();
        if item.data.exact_path_kept() {
            path += 1;
        }
        let text = item.matcher_columns[0].slice(..);
        column += match text {
            nucleo::Utf32Str::Ascii(bytes) => {
                ascii += 1;
                bytes.len()
            }
            nucleo::Utf32Str::Unicode(chars) => chars.len() * 4,
        };
    }
    let mib = |bytes: usize| bytes as f64 / 1024.0 / 1024.0;
    eprintln!(
        "files display={:.1} match_column={:.1} MiB, ascii_rows={ascii} exact_paths_kept={path}",
        mib(display),
        mib(column)
    );
    drop(dirs);
    drop(files);
    eprintln!("after_drop_mib={:.1}", working_set());
}

/// Mode switching used to stall: leaving browse threw away every cached
/// source on the drawing thread, and finishing a scan sorted its result
/// there too. Both are measured here so a regression is visible.
#[test]
#[ignore = "local performance measurement; set TADORU_BENCH_ROOT and run in release mode"]
fn benchmark_mode_switch() {
    use std::time::Instant;
    let root = std::env::var_os("TADORU_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let config = Config::default();

    let mut source = Source::start(Mode::Files, &root, &config, config.scan_limit);
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    let count = source.matcher.snapshot().item_count();
    let start = Instant::now();
    source.refresh_browse_order();
    assert!(source.browse_order.is_some());
    eprintln!(
        "take_browse_order items={count} ms={:.3}",
        start.elapsed().as_secs_f64() * 1000.0
    );

    for wait_ms in [0, 60] {
        let source = Source::start(Mode::Files, &root, &config, config.scan_limit);
        std::thread::sleep(Duration::from_millis(wait_ms));
        let start = Instant::now();
        source.retire();
        eprintln!(
            "retire_mid_scan_after_{wait_ms}ms ms={:.3}",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }

    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.source().finish_scan();
    picker.mode = Mode::Files;
    picker.source().finish_scan();
    picker.mode = Mode::Browse;
    picker.browser().enter();
    let start = Instant::now();
    picker.toggle_browse();
    eprintln!(
        "switch_out_of_browse ms={:.3}",
        start.elapsed().as_secs_f64() * 1000.0
    );
}

#[test]
#[ignore = "local performance measurement; set TADORU_BENCH_ROOT and run in release mode"]
fn benchmark_local_tree() {
    use ratatui::backend::TestBackend;
    use std::time::Instant;
    let root = std::env::var_os("TADORU_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    assert!(root.is_dir());
    eprintln!(
        "root={} OS={} arch={} profile={} excludes={:?}",
        root.display(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        Config::default().exclude
    );
    for mode in [Mode::Dirs, Mode::Files] {
        for trial in 1..=3 {
            let start = Instant::now();
            let mut source = Source::start(
                mode,
                &root,
                &Config::default(),
                Config::default().scan_limit,
            );
            source.finish_scan();
            assert!(source.scan_error.is_none());
            let scan = start.elapsed();
            while source.matcher.tick(TICK_MS).running {}
            source.refresh_browse_order();
            let ready = start.elapsed();
            let count = source.matcher.snapshot().item_count();
            let filter_start = Instant::now();
            source.set_query("src", false);
            while source.matcher.tick(TICK_MS).running {}
            let filter = filter_start.elapsed();
            eprintln!(
                "mode={} trial={trial} items={count} scan_ms={:.3} ready_ms={:.3} filter_ms={:.3}",
                mode.label(),
                scan.as_secs_f64() * 1000.0,
                ready.as_secs_f64() * 1000.0,
                filter.as_secs_f64() * 1000.0
            );
        }
    }
    let start = Instant::now();
    let mut picker = test_picker(root, Mode::Browse);
    picker.browser();
    let load = start.elapsed();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let mut samples = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        samples.push(start.elapsed());
    }
    samples.sort();
    eprintln!(
        "browse_load_ms={:.3} cached_render_p50_ms={:.3} cached_render_p95_ms={:.3} (TestBackend, excludes terminal I/O and process startup)",
        load.as_secs_f64() * 1000.0,
        samples[49].as_secs_f64() * 1000.0,
        samples[94].as_secs_f64() * 1000.0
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

#[test]
fn shift_tab_steps_through_the_searches_and_skips_browse() {
    assert_eq!(next_search(Mode::Dirs), Mode::Files);
    assert_eq!(next_search(Mode::Files), Mode::Dirs);
    assert_eq!(first_search(Mode::Files), Mode::Files);
    assert_eq!(first_search(Mode::Browse), Mode::Dirs);
    assert_eq!(first_search(Mode::Recent), Mode::Dirs);
}

#[test]
fn the_tab_hints_stay_on_a_narrow_screen() {
    let root = crate::testing::temp_dir().join(format!("tadoru-hints-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for width in [80u16, 120] {
        for (mode, wanted) in [(Mode::Dirs, "Tab: browse"), (Mode::Browse, "Tab: dirs")] {
            let mut picker = test_picker(root.clone(), mode);
            let mut terminal =
                Terminal::new(ratatui::backend::TestBackend::new(width, 12)).unwrap();
            terminal
                .draw(|frame| picker.render(frame.area(), frame))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let bottom: String = (0..width).map(|x| buffer[(x, 11)].symbol()).collect();
            // Whole, and first: what does not fit is left off the end
            // rather than cut from the start of the line. Nothing but
            // border comes before it, however much or little of that
            // the hints leave room for.
            let (before, _) = bottom
                .split_once(&format!(" {wanted}  "))
                .unwrap_or_else(|| panic!("{width} {mode:?}: {bottom}"));
            assert!(
                before.chars().all(|ch| ch == '╰' || ch == '─'),
                "{width} {mode:?}: {bottom}"
            );
        }
    }
    crate::testing::remove_tree(&root);
}

#[test]
fn tab_goes_between_the_search_and_browse() {
    let root = crate::testing::temp_dir().join(format!("tadoru-tab-{}", std::process::id()));
    std::fs::create_dir_all(root.join("inner")).unwrap();
    let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    let back_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
    // The key hints on the bottom border, wide enough not to be cut.
    let hints = |picker: &mut Picker| {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..160)
            .map(|x| buffer[(x, 11)].symbol())
            .collect::<String>()
    };

    // Opened as cf: Tab pairs browse with files, not with dirs, so a
    // file search is not lost to a look around.
    let mut picker = test_picker(root.clone(), Mode::Files);
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Browse);
    // Browse says where Tab goes back to.
    let shown = hints(&mut picker);
    assert!(shown.contains("Tab: files"), "{shown}");
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Files);
    // The search names both ways out: browse, and the next search.
    let shown = hints(&mut picker);
    assert!(shown.contains("Tab: browse"), "{shown}");
    assert!(shown.contains("S-Tab: dirs"), "{shown}");

    // Shift-Tab picks the other search, and Tab then pairs browse with that.
    picker.handle_key(back_tab);
    assert_eq!(picker.mode, Mode::Dirs);
    picker.handle_key(back_tab);
    assert_eq!(picker.mode, Mode::Files);
    picker.handle_key(back_tab);
    assert_eq!(picker.mode, Mode::Dirs, "Shift-Tab stopped in browse");
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Browse);
    // In browse, Shift-Tab switches between the columns and the tree,
    // and each names where it leads.
    assert!(hints(&mut picker).contains("S-Tab: tree"));
    picker.handle_key(back_tab);
    assert!(picker.in_tree(), "Shift-Tab did not open the tree");
    assert!(hints(&mut picker).contains("S-Tab: browse"));
    picker.handle_key(back_tab);
    assert!(picker.mode == Mode::Browse && !picker.tree_view);
    // Tab still goes back to the search, from either.
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Dirs);

    // Opened straight into browse, Tab starts the directory search.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let shown = hints(&mut picker);
    assert!(shown.contains("Tab: dirs"), "{shown}");
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Dirs);

    // A click on a tab goes to that mode, and a search reached that way
    // is the one Tab comes back to.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.switch_to(Mode::Files);
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Browse);
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Files);

    crate::testing::remove_tree(&root);
}

#[test]
fn list_dir_puts_directories_first() {
    let tmp = std::env::temp_dir().join(format!("tadoru-preview-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("zeta")).unwrap();
    std::fs::write(tmp.join("Alpha.txt"), "").unwrap();
    std::fs::write(tmp.join("beta.txt"), "").unwrap();
    let names = list_dir(&tmp);
    std::fs::remove_dir_all(&tmp).unwrap();
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(
        names,
        vec![
            format!("zeta{sep}"),
            "Alpha.txt".to_string(),
            "beta.txt".to_string()
        ]
    );
}
