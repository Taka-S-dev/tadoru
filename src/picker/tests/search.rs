//! A search's list: its ceiling, its window and its header.

use super::*;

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
    assert!(source.truncated(), "found {found}");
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
    assert!(!source.truncated());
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
    assert!(picker.source().truncated());

    // Without this the only way past the ceiling is to edit a file and
    // start the picker again, in the middle of looking for something.
    picker.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    assert_eq!(picker.source().matcher.snapshot().item_count(), 40);
    assert!(!picker.source().truncated());
    // The filter is still the one that was typed before asking.
    assert_eq!(picker.query, "folder");

    // The next mode entered collects in full too, without asking again.
    picker.mode = Mode::Files;
    picker.source().finish_scan();
    assert!(!picker.source().truncated());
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
        .hits
        .crumbs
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
fn the_rows_drawn_are_the_rows_clicked_and_chosen_and_the_same_every_time() {
    let root = crate::testing::temp_dir().join(format!("tadoru-order-{}", std::process::id()));
    for name in [
        "src",
        "a/src",
        "b/src",
        "c/src",
        "B2/src",
        "d/e/src",
        "lib/src/x",
        "srcs",
    ] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let draw = |picker: &mut Picker| -> Vec<String> {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(60, 16)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let ListArea { area, count, .. } = picker.hits.rows;
        let buffer = terminal.backend().buffer();
        (area.y..area.y + (count as u16).min(area.height))
            .map(|y| {
                (area.x..area.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    };
    let open = || {
        let mut picker = test_picker(root.clone(), Mode::Dirs);
        picker.set_query("src");
        picker.source().settle();
        picker
    };

    // Two walks of the same tree hand their folders in at different times;
    // the list drawn is the same both times.
    let mut picker = open();
    let shown = draw(&mut picker);
    assert_eq!(shown, draw(&mut open()));
    assert_eq!(shown.len(), 9, "{shown:?}");

    // Every row drawn is the item a click on it selects and Enter hands over.
    let area = picker.hits.rows.area;
    for (row, line) in shown.iter().enumerate() {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x + 4,
            row: area.y + row as u16,
            modifiers: KeyModifiers::NONE,
        });
        let path = picker.selected_path().expect("a row");
        let chosen = path.strip_prefix(&root).unwrap().display().to_string();
        assert!(
            line.ends_with(&format!(" {chosen}")),
            "{line:?} vs {chosen}"
        );
    }
    // The match through a folder above comes last.
    assert!(shown.last().unwrap().ends_with("x"), "{shown:?}");
    // A page up from the last row reaches the first.
    picker.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
    assert_eq!(picker.source().selected, 0);
    picker.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    assert_eq!(picker.source().selected, 8, "stops at the last row");
    drop(picker);
    crate::testing::remove_tree(&root);
}
