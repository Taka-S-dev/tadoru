//! What reaches the screen, and what drawing is not allowed to do.

use super::*;

#[test]
fn drawing_never_reads_a_directory_so_a_scroll_burst_costs_nothing() {
    use ratatui::backend::TestBackend;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let root =
        crate::testing::temp_dir().join(format!("tadoru-preview-idle-{}", std::process::id()));
    std::fs::create_dir_all(root.join("child")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = reads.clone();
    let reader: Reader = Arc::new(move |dir: &std::path::Path| {
        counter.fetch_add(1, Ordering::SeqCst);
        super::super::preview::read(dir)
    });
    picker.preview = Preview::new(reader);
    let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();

    // Every frame drawn while input is still queued must leave the listing
    // alone, otherwise a fast scroll queues one directory read per notch.
    for _ in 0..5 {
        terminal
            .draw(|frame| picker.render(Rect::new(0, 0, 90, 20), frame))
            .unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 0, "rendering read a folder");
        assert!(picker.preview.listing(&root.join("child")).is_none());
    }

    // Once the queue drains the update phase asks for it, once.
    picker.refresh_preview();
    picker.refresh_preview();
    assert_eq!(
        picker.preview.listing(&root.join("child")),
        Some(&Listing::Ready(Vec::new().into()))
    );
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    std::fs::remove_dir_all(&root).unwrap();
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
        picker.notice.problem("Cannot open it: denied".into());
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

/// The cells of `row`, one string per cell, a wide character's second cell
/// left out so the row reads as its text.
fn row_cells(buffer: &ratatui::buffer::Buffer, row: u16) -> Vec<(u16, String)> {
    use unicode_width::UnicodeWidthStr;
    let mut cells = Vec::new();
    let mut x = 0;
    while x < buffer.area.width {
        let symbol = buffer[(x, row)].symbol().to_string();
        let width = symbol.width().max(1) as u16;
        cells.push((x, symbol));
        x += width;
    }
    cells
}

fn row_text(buffer: &ratatui::buffer::Buffer, row: u16) -> String {
    row_cells(buffer, row).into_iter().map(|(_, s)| s).collect()
}

#[test]
fn a_long_row_loses_its_start_and_keeps_its_name_and_matches() {
    use ratatui::backend::TestBackend;
    let base = crate::testing::temp_dir().join(format!("tadoru-long-row-{}", std::process::id()));
    let root = base.join("tree");
    let leaf = "表示モード_vba";
    let deep = root
        .join("linux")
        .join("drivers")
        .join("gpu")
        .join("drm")
        .join("amd")
        .join("display")
        .join("dc")
        .join("dml")
        .join(leaf);
    std::fs::create_dir_all(&deep).unwrap();
    let _config = crate::testing::config_dir(&base.join("config"));

    for icons in [false, true] {
        let mut picker = test_picker(root.clone(), Mode::Dirs);
        picker.config.icons = icons;
        picker.set_query("vba");
        picker.source().settle();
        let (width, height) = (40u16, 10u16);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let buffer = terminal.backend().buffer();

        // The first row of the list, under the frame, prompt, counts and path.
        let row = 4;
        let text = row_text(buffer, row);
        let inside = text
            .trim_start_matches('│')
            .trim_end_matches('│')
            .trim_end();
        assert!(inside.ends_with(leaf), "icons {icons}: {text}");
        assert!(inside.contains('…'), "icons {icons}: {text}");
        assert!(!inside.contains("linux"), "icons {icons}: {text}");
        let sep = std::path::MAIN_SEPARATOR;
        assert!(
            inside.contains(&format!("{sep}dml{sep}")),
            "icons {icons}: {text}"
        );

        // The typed letters are still the ones coloured, now that the text
        // has moved under them.
        let matched = theme::MATCH.fg.unwrap();
        let drawn: Vec<(u16, String)> = row_cells(buffer, row)
            .into_iter()
            .filter(|(x, symbol)| (1..width - 1).contains(x) && symbol != " ")
            .collect();
        let (rest, end) = drawn.split_at(drawn.len() - 3);
        let end: String = end.iter().map(|(_, s)| s.as_str()).collect();
        assert_eq!(end, "vba", "icons {icons}: {text}");
        for (at, (x, symbol)) in drawn.iter().enumerate() {
            let hit = buffer[(*x, row)].fg == matched;
            assert_eq!(
                hit,
                at >= rest.len(),
                "icons {icons}: {symbol:?} at {x} in {text}"
            );
        }
    }

    // The preview's title names the same folder, and is cut the same way.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("vba");
    picker.source().settle();
    let mut terminal = Terminal::new(TestBackend::new(80, 10)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let top = row_text(terminal.backend().buffer(), 0);
    let title = top.rsplit('╭').next().unwrap();
    assert!(title.contains('…'), "{top}");
    assert!(title.contains(&format!("{leaf} ")), "{top}");
    assert!(!title.contains("linux"), "{top}");
    crate::testing::remove_tree(&base);
}

#[test]
fn a_long_location_keeps_the_drive_and_the_folder_in_view() {
    use ratatui::backend::TestBackend;
    use ratatui::style::Modifier;
    let base = crate::testing::temp_dir().join(format!("tadoru-long-crumb-{}", std::process::id()));
    let here = "現在のフォルダ";
    let root = base
        .join("とても長い名前のフォルダ")
        .join("もうひとつ深いところ")
        .join("dc")
        .join(here);
    std::fs::create_dir_all(&root).unwrap();
    let _config = crate::testing::config_dir(&base.join("config"));

    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.source().settle();
    let width = 44u16;
    let mut terminal = Terminal::new(TestBackend::new(width, 10)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    // Under the tabs, the prompt and the counts.
    let row = 3;
    let text = row_text(buffer, row);
    let drive = root.ancestors().last().unwrap().display().to_string();
    let sep = std::path::MAIN_SEPARATOR;
    let trimmed = text.trim_end_matches('│').trim_end();
    // The drive, then as many steps from the end as fit: here the short
    // one above the folder, but not the long one above that.
    assert!(
        trimmed.ends_with(&format!(" {drive}…{sep}dc{sep}{here}")),
        "{text}"
    );

    // The folder in view is the bold one, as on a row wide enough for it all.
    for (x, symbol) in row_cells(buffer, row) {
        let bold = buffer[(x, row)].modifier.contains(Modifier::BOLD);
        if here.contains(symbol.as_str()) && symbol != " " {
            assert!(bold, "{symbol:?} at {x} in {text}");
        }
    }

    // Every step left on the row answers clicks where it is drawn, and the
    // steps that were dropped answer none.
    let targets = picker.hits.crumbs.clone();
    assert_eq!(
        targets.last().map(|(_, dir)| dir),
        Some(&root),
        "{targets:?}"
    );
    for (rect, dir) in &targets {
        let drawn: String = row_cells(buffer, rect.y)
            .into_iter()
            .filter(|(x, _)| (rect.x..rect.right()).contains(x))
            .map(|(_, s)| s)
            .collect();
        let name = match dir.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => dir.display().to_string(),
        };
        assert_eq!(drawn, name, "{text}");
    }
    assert_eq!(
        targets.len(),
        3,
        "the drive, dc and the folder: {targets:?}"
    );
    crate::testing::remove_tree(&base);
}

#[test]
fn a_long_notice_keeps_what_happened_and_why() {
    use ratatui::backend::TestBackend;
    let base =
        crate::testing::temp_dir().join(format!("tadoru-long-notice-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let _config = crate::testing::config_dir(&base.join("config"));

    let mut picker = test_picker(base.clone(), Mode::Dirs);
    picker.notice.problem(
        "Cannot open 長い長い名前のとても深いフォルダの中の資料.xlsx: アクセスが拒否されました"
            .into(),
    );
    let (width, height) = (50u16, 10u16);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let bottom = row_text(terminal.backend().buffer(), height - 1);
    assert!(bottom.contains(" Cannot open"), "{bottom}");
    assert!(bottom.contains('…'), "{bottom}");
    // Whole on the border, the reason at its end, nothing run off the edge.
    assert!(bottom.ends_with("拒否されました ╯"), "{bottom}");
    assert!(bottom.starts_with('╰'), "{bottom}");
    crate::testing::remove_tree(&base);
}

/// The screen drawn at `width` by `height`, one string per row.
fn screen_rows(picker: &mut Picker, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

#[test]
fn a_search_that_found_nothing_says_where_to_look_instead() {
    let root = crate::testing::temp_dir().join(format!("tadoru-nomatch-{}", std::process::id()));
    std::fs::create_dir_all(root.join("openssl")).unwrap();
    let parent = root.parent().unwrap().display().to_string();
    for (mode, other) in [
        (Mode::Dirs, "^F    look for files"),
        (Mode::Files, "^D    look for folders"),
    ] {
        let mut picker = test_picker(root.clone(), mode);
        picker.set_query("opnsslq");
        picker.source().settle();
        let rows = screen_rows(&mut picker, 160, 14);
        let text = rows.join("\n");
        let at = rows
            .iter()
            .position(|row| row.contains("No match for \"opnsslq\" under "))
            .unwrap_or_else(|| panic!("{mode:?}:\n{text}"));
        assert!(
            rows[at + 1].contains(&format!("Left  search {parent} instead")),
            "{text}"
        );
        assert!(rows[at + 2].contains(other), "{text}");
        assert!(rows[at + 3].contains("Esc   clear"), "{text}");
        // The lines are not rows of the list: nothing to select or click,
        // and Enter still has nothing to cd to.
        assert_eq!(picker.hits.rows.count, 0);
        assert!(picker.source().selected_entry().is_none());
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: at as u16,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(picker.mode, mode);
        assert!(picker.source().selected_entry().is_none());

        // Nothing typed, nothing said; and a match brings the list back.
        picker.set_query("");
        picker.source().settle();
        let text = screen_rows(&mut picker, 160, 14).join("\n");
        assert!(!text.contains("No match"), "{text}");
    }
    crate::testing::remove_tree(&root);
}

#[test]
fn the_no_match_lines_keep_the_end_of_a_long_path() {
    let root = std::path::PathBuf::from("C:/Users/someone/projects/tools/app");
    let lines = super::super::render::no_match_lines("opnssl", &root, Mode::Dirs, 40);
    let text: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
    assert!(
        text[0].starts_with(" No match for \"opnssl\" under …"),
        "{text:?}"
    );
    assert!(text[0].ends_with("tools/app"), "{text:?}");
    assert!(text[1].ends_with("tools instead"), "{text:?}");
    use unicode_width::UnicodeWidthStr;
    assert!(text.iter().all(|line| line.width() <= 40), "{text:?}");
    assert_eq!(lines[0].style, theme::MUTED);
}

#[test]
fn a_folder_that_shows_nothing_says_why_without_a_row_for_it() {
    let root = crate::testing::temp_dir().join(format!("tadoru-blank-{}", std::process::id()));
    let empty = root.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    std::fs::write(root.join("file.txt"), "").unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);

    // The preview column of browse, with the empty folder selected. Nothing
    // there can be clicked as if it were a name inside it.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    assert_eq!(picker.browser().selected_path(), Some(empty.clone()));
    picker.refresh_preview();
    let text = screen_rows(&mut picker, 100, 12).join("\n");
    assert!(text.contains("(empty)"), "{text}");
    assert!(
        !picker
            .hits
            .paths
            .iter()
            .any(|(_, path)| path.starts_with(&empty)),
        "{:?}",
        picker.hits.paths
    );

    // The middle column, once inside: no row to select.
    picker.handle_key(key(KeyCode::Right));
    assert_eq!(picker.browser().cwd, empty);
    let text = screen_rows(&mut picker, 100, 12).join("\n");
    assert!(text.contains("(empty)"), "{text}");
    assert_eq!(picker.hits.rows.count, 0);

    // Gone since it was listed: F5 says so rather than showing it empty.
    std::fs::remove_dir(&empty).unwrap();
    picker.handle_key(key(KeyCode::F(5)));
    let text = screen_rows(&mut picker, 100, 12).join("\n");
    assert!(text.contains("(no longer exists)"), "{text}");
    drop(picker);
    std::fs::create_dir_all(&empty).unwrap();

    // The tree says it on the folder's own row, which adds no row.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.tree_view.shown = true;
    let rows = picker.tree().nodes().len();
    picker.tree().selected = 1;
    assert_eq!(picker.tree().selected_node().path, empty);
    picker.handle_key(key(KeyCode::Right));
    assert!(picker.tree().nodes()[1].open);
    assert_eq!(picker.tree().nodes().len(), rows);
    let screen = screen_rows(&mut picker, 100, 12);
    assert!(
        screen
            .iter()
            .any(|row| row.contains("empty") && row.contains("(empty)")),
        "{}",
        screen.join("\n")
    );
    // A search's preview pane says it too.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("empty");
    picker.source().settle();
    picker.refresh_preview();
    let text = screen_rows(&mut picker, 100, 12).join("\n");
    assert!(text.contains("(empty)"), "{text}");
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn the_hints_name_the_history_keys_short_and_where_left_leads() {
    let parent = crate::testing::temp_dir().join(format!("tadoru-lefthint-{}", std::process::id()));
    let root = parent.join("inner");
    std::fs::create_dir_all(&root).unwrap();
    let bottom = |picker: &mut Picker, width: u16| screen_rows(picker, width, 12)[11].clone();

    for tree in [false, true] {
        let mut picker = test_picker(root.clone(), Mode::Browse);
        picker.tree_view.shown = tree;
        let line = bottom(&mut picker, 200);
        assert!(line.contains("  ^←/→: history  "), "{line}");
        assert!(!line.contains("Ctrl/Alt"), "{line}");
    }

    // A search names the folder Left widens it to.
    let name = parent.file_name().unwrap().to_string_lossy().into_owned();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    let line = bottom(&mut picker, 240);
    assert!(
        line.contains(&format!("  Enter: cd  Left: {name}  ")),
        "{line}"
    );
    // On a narrow screen it is one of the hints dropped whole, and the
    // first ones stay.
    let line = bottom(&mut picker, 60);
    assert!(line.contains(" Tab: browse  "), "{line}");
    assert!(!line.contains("Left:"), "{line}");
    drop(picker);
    crate::testing::remove_tree(&parent);
}

#[test]
fn plain_symbols_leave_nothing_a_terminal_could_draw_too_wide() {
    use ratatui::backend::TestBackend;
    use unicode_width::UnicodeWidthStr;
    let root = crate::testing::temp_dir().join(format!("tadoru-plain-{}", std::process::id()));
    std::fs::create_dir_all(root.join("a/deep/folder")).unwrap();
    for i in 0..60 {
        std::fs::write(root.join(format!("a/file-{i}-{}", "x".repeat(90))), "").unwrap();
    }
    // Outside the folder browsed, so no scan of it meets the favorites.
    let config = root.with_extension("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let file = crate::favorites::path().unwrap();
    crate::favorites::pin(&file, &root.join("a"), Some(true), None).unwrap();
    let press = |picker: &mut Picker, code, modifiers| {
        picker.handle_key(KeyEvent::new(code, modifiers));
    };
    let ctrl = KeyModifiers::CONTROL;
    let draw = |picker: &mut Picker, plain| {
        picker.config.plain_symbols = plain;
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        terminal.backend().buffer().clone()
    };
    let check = |picker: &mut Picker, screen: &str| {
        let (before, after) = (draw(picker, false), draw(picker, true));
        assert_ne!(before, after, "{screen}: borders at least are replaced");
        for (was, is) in before.content.iter().zip(&after.content) {
            assert_eq!(is.symbol().width_cjk(), is.symbol().width(), "{screen}");
            assert_eq!(was.style(), is.style(), "{screen}");
            // No name here has one, so a "?" is a mark without a stand-in.
            if is.symbol() == "?" {
                assert_eq!(was.symbol(), "?", "{screen}: {:?}", was.symbol());
            }
        }
    };

    for mode in [Mode::Dirs, Mode::Files, Mode::Browse] {
        let mut picker = test_picker(root.join("a"), mode);
        if mode != Mode::Browse {
            picker.source().settle();
        }
        picker.refresh_preview();
        check(&mut picker, &format!("{mode:?}"));
        press(&mut picker, KeyCode::F(1), KeyModifiers::NONE);
        check(&mut picker, "keys");
        press(&mut picker, KeyCode::Esc, KeyModifiers::NONE);
        press(&mut picker, KeyCode::Char('p'), ctrl);
        check(&mut picker, "actions");
        press(&mut picker, KeyCode::Esc, KeyModifiers::NONE);
        press(&mut picker, KeyCode::Char('n'), ctrl);
        check(&mut picker, "naming");
        press(&mut picker, KeyCode::Esc, KeyModifiers::NONE);
        picker.open_places(Mode::Favorites);
        picker.source_for(Mode::Favorites).settle();
        check(&mut picker, "favorites");
    }
    let mut picker = test_picker(root.clone(), Mode::Browse);
    press(&mut picker, KeyCode::BackTab, KeyModifiers::SHIFT);
    assert!(picker.in_tree());
    check(&mut picker, "tree");
    drop(_config);
    crate::testing::remove_tree(&root);
    crate::testing::remove_tree(&config);
}
